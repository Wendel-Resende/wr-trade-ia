#!/usr/bin/env python3
"""Captura pública do livro de ofertas Spot da Binance (BTCUSDT ou outro).

Protocolo OFICIAL do provedor ("How to manage a local order book correctly"):

1. Conectar PRIMEIRO ao stream; durante a busca do snapshot REST (não
   bloqueante), negócios e profundidades continuam sendo gravados e os
   eventos de profundidade iniciais ficam retidos para a ponte.
2. Solicitar o snapshot REST (`data-api.binance.vision/api/v3/depth`),
   registrando na fita o instante da SOLICITAÇÃO e o do RECEBIMENTO
   EFETIVO, com tentativas e falhas.
3. Ponte: eventos com `u` <= `lastUpdateId` são descartados (superados
   pelo snapshot); o primeiro evento remanescente precisa ter
   `lastUpdateId` dentro de [U;u]. Sem ponte válida, o livro NÃO é
   habilitado (nunca se avança por cima de perda ou falha do REST).
4. A cada reconexão, lacuna de update IDs ou estouro do buffer, o
   procedimento se repete (novo snapshot); o book só volta a ser válido
   com snapshot novo.

Tudo que o procedimento decide é GRAVADO NA FITA em ordem (eventos,
períodos inválidos, decisões e tentativas) para replay e auditoria:
`tipo` = `snapshot`, `depth`, `trade`, `decisao` ou `periodo_invalido`.

Limites declarados: snapshot até 1000 níveis por lado; buffer de
profundidade da inicialização limitado a `BUF_MAX` eventos (estouro
reinicia o procedimento); uma linha gravada por mensagem, sem fila além
do disco; quedas deixam lacuna REAL (período inválido gravado; a
recuperação é o ressincronismo, nunca renumeração).

Ativo (r34): `--simbolo ETHUSDT` escolhe o mercado à vista. Antes da
coleta, o passo de preço, a moeda base e a cotação são lidos da lista
pública de ativos da Binance (`exchangeInfo`) e gravados em `ativo.json`
e em `captura.json` (`tick`, `base`, `cotacao`). Sem esses dados (símbolo
inexistente, fora de negociação, sem rede) a coleta de outro ativo não
começa; BTCUSDT segue com o passo conhecido de 0,01.

Uso (PowerShell, na raiz do projeto):
    python scripts/binance_livro_capture.py --seconds 100
    python scripts/binance_livro_capture.py --seconds 100 --simbolo ETHUSDT
"""
from __future__ import annotations

import argparse
import asyncio
import json
import re
import sys
import time
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

try:
    import websockets
except ImportError:
    print("instale a dependência: python -m pip install websockets", file=sys.stderr)
    sys.exit(2)

SIMBOLO = "BTCUSDT"
REST = "https://data-api.binance.vision/api/v3"
STREAM = "wss://data-stream.binance.vision/stream?streams="


def simbolo_valido(texto: str) -> str:
    """Símbolo à vista: letras e números, até 20, em maiúsculas."""
    s = (texto or "").strip().upper()
    if not re.fullmatch(r"[A-Z0-9]{1,20}", s):
        raise ValueError(f"símbolo inválido: {texto!r} (use letras e números, ex.: ETHUSDT)")
    return s


def urls_do_simbolo(simbolo: str) -> tuple[str, str]:
    """(snapshot REST, stream combinado negócios + profundidade 100 ms)."""
    s = simbolo_valido(simbolo)
    b = s.lower()
    return (f"{REST}/depth?symbol={s}&limit=1000",
            f"{STREAM}{b}@trade/{b}@depth@100ms")


SNAPSHOT_URL, URL_PADRAO = urls_do_simbolo(SIMBOLO)


def ativo_de_exchange_info(dados: dict, simbolo: str) -> dict:
    """Passo de preço, base e cotação do símbolo na resposta pública de
    `exchangeInfo`. Erro (ValueError) se faltar algo ou se o ativo não
    estiver em negociação: nunca se chuta o passo de preço."""
    s = simbolo_valido(simbolo)
    lista = [x for x in (dados or {}).get("symbols", []) if x.get("symbol") == s]
    if not lista:
        raise ValueError(f"{s} não existe no mercado à vista da Binance")
    info = lista[0]
    status = info.get("status")
    if status != "TRADING":
        raise ValueError(f"{s} não está em negociação (estado {status})")
    tick = None
    for f in info.get("filters", []):
        if f.get("filterType") == "PRICE_FILTER":
            tick = f.get("tickSize")
    if not tick or float(tick) <= 0:
        raise ValueError(f"{s} sem passo de preço na lista de ativos")
    base, cot = info.get("baseAsset"), info.get("quoteAsset")
    if not base or not cot:
        raise ValueError(f"{s} sem moeda base ou cotação na lista de ativos")
    return {"simbolo": s, "tick": str(tick), "base": base, "cotacao": cot,
            "status": status, "fonte": f"{REST}/exchangeInfo?symbol={s}"}


def buscar_ativo(simbolo: str, timeout: float = 10.0) -> dict:
    """Lê o ativo da lista pública. BTCUSDT sem rede segue com o passo
    conhecido (0,01); outro ativo sem os dados é erro."""
    s = simbolo_valido(simbolo)
    try:
        url = f"{REST}/exchangeInfo?symbol={s}"
        with urllib.request.urlopen(url, timeout=timeout) as resp:
            dados = json.loads(resp.read().decode("utf-8"))
        return ativo_de_exchange_info(dados, s)
    except Exception as exc:
        if s == "BTCUSDT":
            return {"simbolo": s, "tick": "0.01000000", "base": "BTC", "cotacao": "USDT",
                    "status": "desconhecido",
                    "fonte": f"passo conhecido (lista de ativos indisponível: {exc})"}
        raise ValueError(f"não consegui ler o ativo {s}: {exc}") from exc


def configurar_simbolo(simbolo: str) -> None:
    """Aponta a captura para o símbolo (URLs e metadados)."""
    global SIMBOLO, SNAPSHOT_URL, URL_PADRAO
    SIMBOLO = simbolo_valido(simbolo)
    SNAPSHOT_URL, URL_PADRAO = urls_do_simbolo(SIMBOLO)
SILENCIO_AVISO_MS = 5_000
NIVEIS_SNAPSHOT = 1000
BUF_MAX = 5_000          # eventos de profundidade retidos na inicialização
MAX_TENTATIVAS_SNAPSHOT = 3


def agora_ms() -> int:
    return time.time_ns() // 1_000_000


def utc_iso(ms: int) -> str:
    return datetime.fromtimestamp(ms / 1000, tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def buscar_snapshot(timeout: float = 10.0) -> dict:
    """Snapshot REST de profundidade, com tipos exatos como vieram."""
    with urllib.request.urlopen(SNAPSHOT_URL, timeout=timeout) as resp:
        dados = json.loads(resp.read().decode("utf-8"))
    return {
        "last_update_id": int(dados["lastUpdateId"]),
        "bids": [[str(p), str(q)] for p, q in dados.get("bids", [])],
        "asks": [[str(p), str(q)] for p, q in dados.get("asks", [])],
    }


class CapturaLivro:
    """Estado da captura do livro. `meta` é sempre gravado, em qualquer
    desfecho. Fila limitada: cada mensagem é gravada e flushada na hora;
    o buffer da inicialização só conta eventos (estouro reinicia o procedimento)."""

    def __init__(self, url: str, segundos: float, arquivo, max_reconnects: int,
                 fabrica_conexao=None, fabrica_snapshot=None,
                 buffer_max: int = BUF_MAX):
        self.url = url
        self.orcamento_ms = int(segundos * 1000)
        self.arquivo = arquivo
        self.max_reconnects = max_reconnects
        # Fábricas injetáveis só para testes offline determinísticos.
        self.fabrica_conexao = fabrica_conexao
        self.fabrica_snapshot = fabrica_snapshot or buscar_snapshot
        self.mensagens = 0
        self.depths = 0
        self.trades = 0
        self.snapshots = 0
        self.fase = "conectando"  # conectando|inicializacao|ao_vivo|ressincronizando
        self.inicial_depths = 0   # eventos de profundidade retidos na ponte
        self.inicial_trades = 0
        self.hold: list[tuple] = []        # (U, u) retidos aguardando a ponte
        self.U_primeiro_evento: int | None = None  # passo 3 oficial (por ciclo)
        self.ponte_falhas = 0
        self.ultimo_depth_continuo_ms: int | None = None  # início observado
        self.intervalo_invalido_aberto: dict | None = None
        self.hold_max_observado = 0
        self.ultimo_u: int | None = None
        self.ressincronizacoes = 0
        self.tentativas_snapshot = 0
        self.ultima_recepcao_ms: int | None = None
        self.ultima_recepcao_depth_ms: int | None = None
        self.ultima_recepcao_trade_ms: int | None = None
        self.maior_silencio_ms = 0
        self._snap_task = None
        self._snap_solicitado_ms = None
        self.buffer_max = buffer_max
        self.meta: dict = {
            "simbolo": SIMBOLO,
            "canal": "livro: snapshot REST + stream combinado trade/depth@100ms",
            "protocolo": "conecta primeiro; REST não bloqueante; ponte por "
                         "lastUpdateId; reconexão/lacuna/estouro repetem o "
                         "procedimento; nunca avança por cima de perda",
            "fonte_dados": "Binance Spot, dados públicos "
                           "(data-api.binance.vision + data-stream.binance.vision)",
            "autenticacao": "nenhuma",
            "url": url,
            "snapshot_url": SNAPSHOT_URL,
            "niveis_snapshot": NIVEIS_SNAPSHOT,
            "buffer_max_inicializacao": BUF_MAX,
            "arquivo": str(getattr(arquivo, "name", "<fluxo>")),
            "conexoes_tentadas": 0,
            "conexoes_bem_sucedidas": 0,
            "mensagens": 0,
            "quedas": [],
            "nota": "captura ao vivo; quedas deixam lacuna real (período "
                    "inválido gravado) e recuperação por ressincronismo",
        }

    # ---- gravação na fita -------------------------------------------------
    def gravar(self, linha: dict) -> None:
        self.arquivo.write(json.dumps(linha, ensure_ascii=False) + "\n")
        self.arquivo.flush()

    def decidir(self, decisao: str, **campos) -> None:
        linha = {"tipo": "decisao", "decisao": decisao,
                 "em_ms": agora_ms(), "em_utc": utc_iso(agora_ms()), "fase": self.fase}
        linha.update(campos)
        self.gravar(linha)

    def periodo_invalido(self, de_ms: int, ate_ms: int, motivo: str) -> None:
        self.gravar({"tipo": "periodo_invalido", "de_ms": de_ms, "ate_ms": ate_ms,
                     "duracao_ms": ate_ms - de_ms, "motivo": motivo})

    # ---- snapshot ----------------------------------------------------------
    def iniciar_snapshot(self, motivo: str) -> None:
        """Registra a SOLICITAÇÃO e dispara a busca em thread (não bloqueia
        a gravação dos eventos que chegam durante a busca)."""
        self.tentativas_snapshot += 1
        self.meta["tentativas_snapshot"] = self.tentativas_snapshot
        self.fase = "inicializacao"
        # Estado reiniciado POR CICLO: o replay espelha com os marcadores
        # buffer_cheio/snapshot_solicitado na fita. U_primeiro_evento também
        # reinicia: ao reconectar, a referência do passo 3 oficial é a do NOVO
        # procedimento (docs oficiais, "restart") — o primeiro evento retido do
        # ciclo atual, não um registro global da sessão.
        self.hold = []
        self.U_primeiro_evento = None
        self.inicial_depths = 0
        self.inicial_trades = 0
        self._snap_solicitado_ms = agora_ms()
        self._snap_processada = False
        self.decidir("snapshot_solicitado", motivo=motivo,
                     tentativa=self.tentativas_snapshot,
                     solicitado_ms=self._snap_solicitado_ms)
        # Busca em thread: NÃO bloqueia a gravação dos eventos que chegam.
        # Uma busca anterior em voo é cancelada (reinicio supersede).
        if self._snap_task is not None and not self._snap_task.done():
            self._snap_task.cancel()
        self._snap_task = asyncio.get_event_loop().run_in_executor(
            None, self.fabrica_snapshot)

    def finalizar_snapshot(self, snap: dict) -> None:
        recebido = agora_ms()
        solicitou = getattr(self, "_snap_solicitado_ms", recebido)
        self.gravar({"tipo": "snapshot", "fase": "inicializacao",
                     "motivo": None,
                     "solicitado_ms": solicitou, "recebido_ms": recebido,
                     "latencia_ms": recebido - solicitou,
                     "last_update_id": snap["last_update_id"],
                     "bids": snap["bids"], "asks": snap["asks"]})
        self.snapshots += 1
        self.ultima_recepcao_ms = recebido
        self._conta_mensagem()
        # Ponte oficial (passos 3-5): passo 3 repete se o snapshot é mais
        # antigo que o primeiro evento retido; descarta retidos com
        # u <= lastUpdateId; o primeiro remanescente precisa ter
        # lastUpdateId dentro de [U;u] (aceita-se u == lastUpdateId como
        # caso degenerado de continuidade perfeita); cadeia contínua.
        luid = snap["last_update_id"]
        rem = [(U, u) for (U, u) in self.hold if u > luid]
        superados = len(self.hold) - len(rem)
        ponte_ok, status, motivo = False, "falha", None
        if self.U_primeiro_evento is not None and luid < self.U_primeiro_evento:
            motivo = "snapshot_antigo_vs_buffer"
        elif not rem:
            ponte_ok, status = True, "sem_eventos"
        else:
            U0 = rem[0][0]
            cadeia_ok = isinstance(U0, int) and U0 <= luid + 1 and all(
                isinstance(rU, int) and rU <= prev_u + 1
                for (rU, _), (_, prev_u) in zip(rem[1:], rem[:-1]))
            if cadeia_ok:
                ponte_ok, status = True, "ok"
            else:
                motivo = "lacuna_entre_snapshot_e_stream"
        if ponte_ok:
            self.ultimo_u = max(luid, rem[-1][1]) if rem else luid
            self.ponte_falhas = 0
            if self.intervalo_invalido_aberto is not None:
                # Conclusão da recuperação: marcada só depois que a ponte
                # confirmou continuidade.
                self.decidir("recuperacao_concluida",
                             de_ms=self.intervalo_invalido_aberto["de_ms"],
                             ate_ms=recebido,
                             motivo=self.intervalo_invalido_aberto["motivo"],
                             last_update_id=luid)
                self.intervalo_invalido_aberto = None
        else:
            self.ponte_falhas += 1  # nunca habilita por cima da falha
        self.decidir("ponte" if ponte_ok else "ponte_falha",
                     status=status, motivo=motivo, last_update_id=luid,
                     superados=superados,
                     aplicados=len(rem) if ponte_ok else 0,
                     primeiro_U=rem[0][0] if rem else None,
                     esperado_ate=(luid + 1) if (rem and not ponte_ok) else None)
        self.decidir("snapshot_recebido", tentativa=self.tentativas_snapshot,
                     solicitado_ms=solicitou, recebido_ms=recebido,
                     latencia_ms=recebido - solicitou,
                     last_update_id=luid, ponte_ok=ponte_ok, ponte_status=status,
                     eventos_inicializacao_retidos=len(self.hold),
                     trades_inicializacao=self.inicial_trades)
        self.hold.clear()
        if ponte_ok:
            self.fase = "ao_vivo"
        elif self.ponte_falhas >= MAX_TENTATIVAS_SNAPSHOT:
            self.meta["falha"] = (f"ponte não fechou após {self.ponte_falhas} "
                                  f"tentativas; livro não habilitado")
        else:
            self.iniciar_snapshot(motivo="ponte_falha")

    def falhar_snapshot(self, motivo: str) -> None:
        self.decidir("snapshot_falhou", tentativa=self.tentativas_snapshot,
                     motivo=motivo)
        if self.tentativas_snapshot >= MAX_TENTATIVAS_SNAPSHOT:
            self.meta["falha"] = (f"snapshot REST falhou {self.tentativas_snapshot} "
                                  f"vezes; livro não habilitado (último: {motivo})")

    # ---- recepção ----------------------------------------------------------
    def registrar_recepcao(self, texto: str, agora: int) -> None:
        if self.ultima_recepcao_ms is not None:
            self.maior_silencio_ms = max(self.maior_silencio_ms,
                                         agora - self.ultima_recepcao_ms)
        self.ultima_recepcao_ms = agora
        try:
            env = json.loads(texto)
            stream = env.get("stream", "")
            payload = env.get("data", env)
        except Exception:
            payload, stream = None, ""
        tipo = None
        if isinstance(payload, dict) and payload.get("e") == "depthUpdate":
            tipo = "depth"
        elif isinstance(payload, dict) and payload.get("e") == "trade":
            tipo = "trade"
        if tipo is None:
            self.decidir("mensagem_ignorada", stream=stream,
                         motivo="evento não é trade nem depthUpdate")
            self.gravar({"tipo": "ignorado", "stream": stream, "fase": self.fase,
                         "received_local_ms": agora, "raw": texto})
            self._conta_mensagem()
            return
        if tipo == "depth":
            self.depths += 1
            self.ultima_recepcao_depth_ms = agora
            U = payload.get("U")
            u = payload.get("u")
            if self.U_primeiro_evento is None and isinstance(U, int):
                self.U_primeiro_evento = U
            if self.fase == "inicializacao":
                # Grava primeiro: a linha pertence ao ciclo atual e a ordem da
                # fita precisa espelhar o que o replay verá (marcadores).
                self.gravar({"tipo": "depth", "stream": stream, "fase": self.fase,
                             "received_local_ms": agora, "raw": payload})
                self._conta_mensagem()
                self.inicial_depths += 1
                if self.inicial_depths > self.buffer_max:
                    # Estouro do buffer: não se avança por cima; reinicia o
                    # procedimento com snapshot novo. O estado do ciclo é
                    # zerado (hold, contador, U primeiro); o replay zera o
                    # hold nos marcadores buffer_cheio/snapshot_solicitado.
                    self.decidir("buffer_cheio", eventos_retidos=self.inicial_depths,
                                 limite=self.buffer_max)
                    self.iniciar_snapshot(motivo="reinicio_por_buffer_cheio")
                    return
                if isinstance(U, int) and isinstance(u, int):
                    self.hold.append((U, u))
                self.hold_max_observado = max(self.hold_max_observado, len(self.hold))
                return
            elif self.fase == "ao_vivo":
                if isinstance(U, int) and isinstance(u, int) and self.ultimo_u is not None \
                        and U > self.ultimo_u + 1:
                    # Perda real: período inválido com INÍCIO OBSERVADO (última
                    # profundidade contínua conhecida); procedimento reiniciado;
                    # o livro nunca avança por cima da perda.
                    de = self.ultimo_depth_continuo_ms or self.ultima_recepcao_ms or agora
                    self.decidir("gap_detectado", esperado_ate=self.ultimo_u + 1,
                                 recebido_U=U, ultimo_u=self.ultimo_u,
                                 inicio_invalido_ms=de)
                    self.periodo_invalido(de, agora, "gap_de_update_ids")
                    self.intervalo_invalido_aberto = {"de_ms": de,
                                                      "motivo": "gap_de_update_ids"}
                    self.ressincronizacoes += 1
                    self.iniciar_snapshot(motivo="gap_de_update_ids")
                elif isinstance(u, int):
                    self.ultimo_u = max(self.ultimo_u or 0, u)
                    self.ultimo_depth_continuo_ms = agora
        else:
            self.trades += 1
            self.ultima_recepcao_trade_ms = agora
            if self.fase == "inicializacao":
                self.inicial_trades += 1
        self.gravar({"tipo": tipo, "stream": stream, "fase": self.fase,
                     "received_local_ms": agora, "raw": payload})
        self._conta_mensagem()

    def _conta_mensagem(self) -> None:
        self.mensagens += 1
        self.meta["mensagens"] = self.mensagens

    # ---- ciclo principal ----------------------------------------------------
    async def executar(self) -> None:
        inicio = agora_ms()
        self.meta["inicio_ms"] = inicio
        self.meta["inicio_utc"] = utc_iso(inicio)
        enquanto = inicio + self.orcamento_ms
        ws = None
        tentativas = 0
        try:
            while True:
                restante_ms = enquanto - agora_ms()
                if restante_ms <= 0:
                    break
                if ws is None:
                    if tentativas > self.max_reconnects:
                        self.meta["falha"] = (
                            f"limite de tentativas atingido ({tentativas} > "
                            f"{self.max_reconnects} + 1 inicial); captura incompleta")
                        break
                    tentativas += 1
                    self.meta["conexoes_tentadas"] = tentativas
                    try:
                        if self.fabrica_conexao is not None:
                            ws = await asyncio.wait_for(
                                self.fabrica_conexao(self.url),
                                timeout=max(5.0, restante_ms / 1000))
                        else:
                            ws = await asyncio.wait_for(
                                websockets.connect(self.url, ping_interval=20,
                                                   ping_timeout=60, close_timeout=5),
                                timeout=max(5.0, restante_ms / 1000))
                        self.meta["conexoes_bem_sucedidas"] += 1
                        if tentativas > 1:
                            self.decidir("reconectado", tentativa=tentativas)
                        else:
                            self.decidir("conectado", tentativa=tentativas)
                        # Passo 1 oficial: conectar primeiro; o snapshot é
                        # solicitado em seguida e buscado SEM bloquear a
                        # gravação dos eventos que chegam. Reconexão repete
                        # o procedimento (nunca avança sem snapshot novo).
                        self.iniciar_snapshot(
                            motivo="conexao" if tentativas == 1 else "reconexao")
                    except Exception as exc:
                        self.meta.setdefault("erros_de_conexao", []).append(
                            {"em_ms": agora_ms(), "motivo": str(exc)})
                        if agora_ms() >= enquanto:
                            break
                        await asyncio.sleep(min(2.0, max(0.1, (enquanto - agora_ms()) / 1000)))
                        continue
                # Concluiu a busca do snapshot? (não bloqueante)
                snap_task = self._snap_task
                if snap_task is not None and snap_task.done() \
                        and not getattr(self, "_snap_processada", False):
                    self._snap_processada = True
                    if snap_task.cancelled():
                        continue  # substituída por reinício; nada a processar
                    snap_task_err = snap_task.exception()
                    if snap_task_err is not None:
                        self.falhar_snapshot(str(snap_task_err))
                        if self.meta.get("falha"):
                            break
                        # tenta de novo dentro do orçamento
                        self._snap_processada = False
                        self.iniciar_snapshot(motivo="nova_tentativa")
                    else:
                        self.finalizar_snapshot(snap_task.result())
                try:
                    bruto = await asyncio.wait_for(ws.recv(),
                                                   timeout=min(0.25, max(0.05, restante_ms / 1000)))
                except asyncio.TimeoutError:
                    continue
                except Exception as exc:
                    agora = agora_ms()
                    self.meta["quedas"].append(
                        {"em_ms": agora, "em_utc": utc_iso(agora), "motivo": str(exc)})
                    de_queda = self.ultimo_depth_continuo_ms or self.ultima_recepcao_ms or inicio
                    self.periodo_invalido(de_queda, agora, "queda_de_conexao")
                    self.intervalo_invalido_aberto = {"de_ms": de_queda,
                                                      "motivo": "queda_de_conexao"}
                    self.decidir("queda_de_conexao", motivo=str(exc))
                    try:
                        await ws.close()
                    except Exception:
                        pass
                    ws = None
                    continue
                texto = bruto if isinstance(bruto, str) else bruto.decode("utf-8", "replace")
                self.registrar_recepcao(texto, agora_ms())
        finally:
            # Fim da coleta ANTES de fechar o socket; fechamento à parte.
            self.meta["fim_coleta_ms"] = agora_ms()
            self.gravar({"tipo": "fim_coleta", "received_local_ms": self.meta["fim_coleta_ms"],
                         "em_utc": utc_iso(self.meta["fim_coleta_ms"])})
            if ws is not None:
                try:
                    await ws.close()
                except Exception:
                    pass
            self.finalizar()

    def finalizar(self) -> None:
        fim = agora_ms()
        meta = self.meta
        # Contadores de eventos na meta (sempre, inclusive execução
        # in-process): a reconciliação bruta do verificador exige.
        meta["snapshots"] = self.snapshots
        meta["depths"] = self.depths
        meta["trades"] = self.trades
        meta["ressincronizacoes_ao_vivo"] = self.ressincronizacoes
        meta["fim_ms"] = fim
        meta["fim_utc"] = utc_iso(fim)
        fim_coleta = meta.get("fim_coleta_ms", fim)
        meta["fechamento_ms"] = fim - fim_coleta
        meta["duracao_ms"] = fim - meta.get("inicio_ms", fim)
        meta["maior_silencio_ms"] = self.maior_silencio_ms
        silencio = fim_coleta - (self.ultima_recepcao_ms or fim_coleta)
        meta["silencio_final_ms"] = max(0, silencio)
        # Silêncio por canal (bolsa vs recepção separados na auditoria).
        meta["silencio_final_profundidade_ms"] = max(
            0, fim_coleta - (self.ultima_recepcao_depth_ms or fim_coleta))
        meta["silencio_final_negocios_ms"] = max(
            0, fim_coleta - (self.ultima_recepcao_trade_ms or fim_coleta))
        meta["hold_max_observado"] = self.hold_max_observado
        if self.intervalo_invalido_aberto is not None:
            # Queda/lacuna sem recuperação confirmada: a sessão termina com
            # intervalo inválido aberto (evidência de incompletude).
            meta["intervalo_invalido_aberto"] = {
                **self.intervalo_invalido_aberto,
                "ate_ms": fim_coleta,
                "duracao_ms": fim_coleta - self.intervalo_invalido_aberto["de_ms"],
            }
            meta["nota_intervalo_invalido"] = (
                "sessão terminou sem recuperação confirmada; intervalo "
                "inválido gravado na fita e nos metadados")
        queda_perto = any(q["em_ms"] >= fim - silencio - 2_000 for q in meta["quedas"])
        if silencio > SILENCIO_AVISO_MS and not queda_perto and self.mensagens > 0:
            meta["aviso_silencio_final"] = (
                f"{silencio} ms sem mensagens antes do fechamento e sem queda "
                "registrada por trás; revisar antes de tratar a sessão como completa")
        elif silencio > SILENCIO_AVISO_MS and queda_perto:
            meta["silencio_final_explicado_por_queda"] = True


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--seconds", type=float, default=100.0,
                        help="orçamento de coleta em segundos (>= 65)")
    parser.add_argument("--url", default=None,
                        help="stream combinado (padrão: data-stream.binance.vision do símbolo)")
    parser.add_argument("--simbolo", default="BTCUSDT",
                        help="mercado à vista da Binance (padrão: BTCUSDT; ex.: ETHUSDT)")
    parser.add_argument("--outdir", default=None,
                        help="pasta da sessão (padrão: data/binance/livro-<UTC>)")
    parser.add_argument("--max-reconnects", type=int, default=2,
                        help="reconexões além da inicial")
    args = parser.parse_args()
    try:
        configurar_simbolo(args.simbolo)
    except ValueError as exc:
        print(str(exc), file=sys.stderr)
        return 2
    url = args.url or URL_PADRAO
    if args.seconds < 65:
        print("duração mínima: 65 segundos (marco do livro pede >= 90 s de "
              "evidência; 65 é o piso aceito)", file=sys.stderr)
        return 2

    base = Path(__file__).resolve().parents[1]
    outdir = Path(args.outdir) if args.outdir else \
        base / "data" / "binance" / f"livro-{datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%SZ')}"
    raw_path = outdir / "fita-raw.jsonl"
    meta_path = outdir / "captura.json"
    if outdir.exists() and any(outdir.iterdir()):
        print(f"sessão existente não será sobrescrita: {outdir}", file=sys.stderr)
        return 2
    outdir.mkdir(parents=True, exist_ok=True)

    # r34: o ativo vem antes da fita; sem ele (fora o BTCUSDT) nada é coletado
    try:
        ativo = buscar_ativo(SIMBOLO)
    except ValueError as exc:
        meta = {"simbolo": SIMBOLO, "falha": str(exc), "arquivo": str(raw_path)}
        with open(meta_path, "w", encoding="utf-8") as f:
            json.dump(meta, f, ensure_ascii=False, indent=2)
        print(str(exc), file=sys.stderr)
        return 1
    with open(outdir / "ativo.json", "w", encoding="utf-8") as f:
        json.dump(ativo, f, ensure_ascii=False, indent=2)

    cap = None
    try:
        with open(raw_path, "w", encoding="utf-8") as arq:
            cap = CapturaLivro(url, args.seconds, arq, args.max_reconnects)
            cap.meta.update({"tick": ativo["tick"], "base": ativo["base"],
                             "cotacao": ativo["cotacao"]})
            asyncio.run(cap.executar())
            meta = cap.meta
    except KeyboardInterrupt:
        meta = cap.meta if cap else {}
        meta["falha"] = "interrompido_pelo_usuario"
        meta["arquivo"] = str(raw_path)
    except Exception as exc:
        meta = cap.meta if cap else {}
        meta["falha"] = f"erro não previsto: {exc}"
        meta["arquivo"] = str(raw_path)

    if cap is not None:
        meta["snapshots"] = cap.snapshots
        meta["depths"] = cap.depths
        meta["trades"] = cap.trades
        meta["ressincronizacoes_ao_vivo"] = cap.ressincronizacoes
    try:
        with open(meta_path, "w", encoding="utf-8") as f:
            json.dump(meta, f, ensure_ascii=False, indent=2)
    except Exception as exc:
        print(f"falha de escrita em captura.json: {exc}", file=sys.stderr)
        meta["falha_de_escrita"] = str(exc)

    print(json.dumps(meta, ensure_ascii=False, indent=2))
    if meta.get("falha") or meta.get("falha_de_escrita"):
        return 1
    return 0


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    sys.exit(main())
