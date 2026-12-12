#!/usr/bin/env python3
"""Captura pública do livro de ofertas BTCUSDT Spot (Binance).

Grava em uma pasta de sessão em D::

- snapshot REST inicial de profundidade (data-api.binance.vision/api/v3/depth);
- stream combinado `btcusdt@trade` + `btcusdt@depth@100ms`
  (data-stream.binance.vision), negócio a negócio e atualização a
  atualização de profundidade.

Cada linha da fita tem `tipo` (`snapshot`, `depth` ou `trade`), hora local
de recepção e o payload bruto como veio do provedor. Nenhuma conta é feita
na captura: a verificação independente é do verificador (binance_livro_check.py)
e o replay determinístico é do wt_livro.

Protocolo oficial de continuidade (web-socket-streams, "How to manage a
local order book correctly"):

1. Snapshot REST define o livro (lastUpdateId).
2. Diffs são aplicados em ordem: `u` < id do livro -> ignorar; `U` > id + 1
   -> eventos perdidos, descartar o livro e RESSINCRONIZAR (novo snapshot).
3. Esta captura guarda a continuidade ao vivo: se chegar um diff com
   `U` > último `u` + 1, ou se a conexão cair e voltar, um novo snapshot é
   buscado e gravado (a fita registra o reinício; o replay refaz o mesmo).

Limites declarados: snapshot com até 1000 níveis por lado (parâmetro
`limit`); uma linha gravada por mensagem, sem fila além do disco; quedas
de conexão deixam lacuna REAL registrada em `quedas` (o canal ao vivo não
tem histórico; a recuperação é o ressincronismo gravado na própria fita).

Uso (PowerShell, na raiz do projeto):
    python scripts/binance_livro_capture.py --seconds 100
"""
from __future__ import annotations

import argparse
import asyncio
import json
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
SNAPSHOT_URL = f"https://data-api.binance.vision/api/v3/depth?symbol={SIMBOLO}&limit=1000"
URL_PADRAO = ("wss://data-stream.binance.vision/stream?streams="
              "btcusdt@trade/btcusdt@depth@100ms")
SILENCIO_AVISO_MS = 5_000
NIVEIS_SNAPSHOT = 1000  # limite por lado no snapshot REST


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
    desfecho. Fila limitada: cada mensagem é gravada e flushada na hora."""

    def __init__(self, url: str, segundos: float, arquivo, max_reconnects: int,
                 fabrica_conexao=None, fabrica_snapshot=None):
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
        self.ultimo_u: int | None = None  # continuidade ao vivo dos diffs
        self.ressincronizacoes = 0
        self.ultima_recepcao_ms: int | None = None
        self.maior_silencio_ms = 0
        self.meta: dict = {
            "simbolo": SIMBOLO,
            "canal": "livro: snapshot REST + stream combinado trade/depth@100ms",
            "fonte_dados": "Binance Spot, dados públicos "
                           "(data-api.binance.vision + data-stream.binance.vision)",
            "autenticacao": "nenhuma",
            "url": url,
            "snapshot_url": SNAPSHOT_URL,
            "niveis_snapshot": NIVEIS_SNAPSHOT,
            "arquivo": str(getattr(arquivo, "name", "<fluxo>")),
            "conexoes_tentadas": 0,
            "conexoes_bem_sucedidas": 0,
            "mensagens": 0,
            "quedas": [],
            "nota": "captura ao vivo; quedas deixam lacuna real em `quedas` e "
                    "ressincronismo gravado na própria fita",
        }

    def gravar(self, linha: dict, agora: int) -> None:
        self.arquivo.write(json.dumps(linha, ensure_ascii=False) + "\n")
        self.arquivo.flush()

    def registrar_snapshot(self, motivo: str | None = None) -> None:
        agora = agora_ms()
        snap = self.fabrica_snapshot()
        linha = {"tipo": "snapshot", "received_local_ms": agora,
                 "last_update_id": snap["last_update_id"],
                 "bids": snap["bids"], "asks": snap["asks"]}
        if motivo is not None:
            linha["motivo"] = motivo
        self.gravar(linha, agora)
        self.snapshots += 1
        self.ultimo_u = snap["last_update_id"]
        self.ultima_recepcao_ms = agora
        self._conta_mensagem()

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
            self.meta.setdefault("mensagens_ignoradas", []).append(
                {"em_ms": agora, "stream": stream,
                 "motivo": "evento não é trade nem depthUpdate"})
            self.gravar({"tipo": "ignorado", "stream": stream,
                         "received_local_ms": agora, "raw": texto}, agora)
            self._conta_mensagem()
            return
        # Guardião de continuidade ao vivo (regra oficial):
        if tipo == "depth" and isinstance(payload, dict):
            U = payload.get("U")
            u = payload.get("u")
            if isinstance(U, int) and self.ultimo_u is not None and U > self.ultimo_u + 1:
                # eventos perdidos: ressincroniza com novo snapshot
                self.meta.setdefault("ressincronizacoes", []).append(
                    {"em_ms": agora, "esperado_ate": self.ultimo_u + 1, "recebido_U": U})
                self.ressincronizacoes += 1
                self.registrar_snapshot(motivo="ressincronizacao_ao_vivo")
            if isinstance(u, int):
                self.ultimo_u = max(self.ultimo_u or 0, u)
        if tipo == "depth":
            self.depths += 1
        else:
            self.trades += 1
        self.gravar({"tipo": tipo, "stream": stream,
                     "received_local_ms": agora, "raw": payload}, agora)
        self._conta_mensagem()

    def _conta_mensagem(self) -> None:
        self.mensagens += 1
        self.meta["mensagens"] = self.mensagens

    def finalizar(self) -> None:
        fim = agora_ms()
        meta = self.meta
        meta["fim_ms"] = fim
        meta["fim_utc"] = utc_iso(fim)
        fim_coleta = meta.get("fim_coleta_ms", fim)
        meta["fechamento_ms"] = fim - fim_coleta
        meta["duracao_ms"] = fim - meta.get("inicio_ms", fim)
        meta["maior_silencio_ms"] = self.maior_silencio_ms
        # Silêncio final medido até o fim da COLETA, não até o fechamento.
        silencio = fim_coleta - (self.ultima_recepcao_ms or fim_coleta)
        meta["silencio_final_ms"] = max(0, silencio)
        queda_perto = any(q["em_ms"] >= fim - silencio - 2_000 for q in meta["quedas"])
        if silencio > SILENCIO_AVISO_MS and not queda_perto and self.mensagens > 0:
            meta["aviso_silencio_final"] = (
                f"{silencio} ms sem mensagens antes do fechamento e sem queda "
                "registrada por trás; revisar antes de tratar a sessão como completa")
        elif silencio > SILENCIO_AVISO_MS and queda_perto:
            meta["silencio_final_explicado_por_queda"] = True

    async def executar(self) -> None:
        inicio = agora_ms()
        self.meta["inicio_ms"] = inicio
        self.meta["inicio_utc"] = utc_iso(inicio)
        enquanto = inicio + self.orcamento_ms
        ws = None
        tentativas = 0
        try:
            # Passo 1 do procedimento oficial: snapshot define o livro.
            try:
                self.registrar_snapshot(motivo=None)
            except Exception as exc:
                self.meta["falha"] = f"snapshot inicial falhou: {exc}"
                return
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
                        # Reconexão: o canal ao vivo não tem histórico; a
                        # recuperação oficial é novo snapshot.
                        if tentativas > 1:
                            try:
                                self.registrar_snapshot(motivo="reconexao")
                            except Exception as exc:
                                self.meta.setdefault("falhas_de_snapshot", []).append(
                                    {"em_ms": agora_ms(), "motivo": str(exc)})
                    except Exception as exc:  # inclui timeout de conexão
                        self.meta.setdefault("erros_de_conexao", []).append(
                            {"em_ms": agora_ms(), "motivo": str(exc)})
                        if agora_ms() >= enquanto:
                            break
                        await asyncio.sleep(min(2.0, max(0.1, (enquanto - agora_ms()) / 1000)))
                        continue
                try:
                    bruto = await asyncio.wait_for(ws.recv(), timeout=restante_ms / 1000)
                except asyncio.TimeoutError:
                    break  # orçamento de tempo cumprido: fechamento normal
                except Exception as exc:
                    agora = agora_ms()
                    self.meta["quedas"].append(
                        {"em_ms": agora, "em_utc": utc_iso(agora), "motivo": str(exc)})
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
            if ws is not None:
                try:
                    await ws.close()
                except Exception:
                    pass
            self.finalizar()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--seconds", type=float, default=100.0,
                        help="orçamento de coleta em segundos (>= 65)")
    parser.add_argument("--url", default=URL_PADRAO,
                        help="stream combinado (padrão: data-stream.binance.vision)")
    parser.add_argument("--outdir", default=None,
                        help="pasta da sessão (padrão: data/binance/livro-<UTC>)")
    parser.add_argument("--max-reconnects", type=int, default=2,
                        help="reconexões além da inicial")
    args = parser.parse_args()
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

    cap = None
    try:
        with open(raw_path, "w", encoding="utf-8") as arq:
            cap = CapturaLivro(args.url, args.seconds, arq, args.max_reconnects)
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