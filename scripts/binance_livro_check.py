#!/usr/bin/env python3
"""Verificação independente do livro de ofertas BTCUSDT Spot.

NÃO confia na saída do Rust: gera a grade de quadros ESPERADA por conta
própria (simulação independente do procedimento oficial sobre a fita crua,
em `decimal.Decimal`) e EXIGE do replay (`wt_livro replay`) exatamente
aquela grade: mesma quantidade de quadros, mesma ordem, mesma linha,
mesmo `as_of`, mesmo estado, mesmos níveis exatos, totais e contadores.
Omissão, duplicação ou adulteração de qualquer quadro é FAIL.

Sessão sem evidência válida (captura.json ausente ou corrompido) também é
FAIL, com o motivo marcado. O relatório final do replay é conferido campo
a campo contra a simulação.

Mede e registra (sem frase automática de interpretação):
- inicialização: instante da SOLICITAÇÃO e do RECEBIMENTO efetivo do
  snapshot, latência e primeiro evento aplicado na ponte (por IDs e
  horários);
- silêncios durante a sessão e no fim, POR CANAL (negócios e
  profundidade separados);
- reconciliação: ressincronismos da captura vs replay vs simulação e
  snapshots gravados na fita.

Uso (PowerShell, na raiz do projeto):
    python scripts/binance_livro_check.py --raw data\\binance\\livro-<sessao>\\fita-raw.jsonl
    [--quadros ARQUIVO]   # teste dirigido: quadros já gravados (adulterados?)

Gera `verificacao-livro.json` e `quadros-livro.jsonl` na pasta da gravação.
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
from collections import Counter
from decimal import Decimal
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
APP_LIVRO = BASE / "target" / "debug" / ("wt_livro.exe" if sys.platform == "win32" else "wt_livro")
TICK_MICROS = 10_000


def dec_int(texto: str, escala: int):
    try:
        d = Decimal(texto)
    except Exception:
        return None
    if not d.is_finite():
        return None
    shifted = d * (10 ** escala)
    if shifted != shifted.to_integral_value():
        return None
    return int(shifted)


def parse_preco(texto: str):
    v = dec_int(texto, 8)
    if v is None or v % 100 != 0:
        return None
    micros = v // 100
    return micros if micros % TICK_MICROS == 0 else None


def parse_qtd(texto: str):
    v = dec_int(texto, 8)
    if v is None or v < 0 or v > 2**64 - 1:
        return None
    return v


def ler_niveis(pares):
    out, recusados = [], 0
    for par in pares or []:
        if not isinstance(par, (list, tuple)) or len(par) != 2:
            recusados += 1
            continue
        p, q = parse_preco(str(par[0])), parse_qtd(str(par[1]))
        if p is None or q is None:
            recusados += 1
            continue
        out.append((p, q))
    return out, recusados


class LivroPy:
    """Reconstrução independente com as regras oficiais."""

    def __init__(self):
        self.bids: dict[int, int] = {}
        self.asks: dict[int, int] = {}
        self.id_livro = None
        self.estado = "ressincronizando"
        self.ultimo_evento = None  # as_of: E do último aplicado ou recebido do snapshot
        self.aplicados = 0
        self.descartados = 0
        self.resincronizacoes = 0
        self.estado = "ressincronizando"
        self.motivo = "sem snapshot"

    def snapshot(self, agora_ms, last_update_id, bids, asks):
        self.bids, self.asks = {}, {}
        for d, mapa in ((bids, self.bids), (asks, self.asks)):
            for p, q in d:
                if q == 0:
                    mapa.pop(p, None)
                else:
                    mapa[p] = q
        self.id_livro = last_update_id
        self.ultimo_evento = agora_ms
        self.estado = "valido"
        self.motivo = None

    def invalidar(self, motivo="ponte_falha"):
        self.bids, self.asks = {}, {}
        self.id_livro = None
        self.resincronizacoes += 1
        self.estado = "ressincronizando"
        self.motivo = motivo

    def diff(self, U, u, E, bids, asks):
        if self.id_livro is None:
            return "ressincronizar"
        if u < self.id_livro:
            self.descartados += 1
            self.estado = "defasado"
            self.motivo = (f"evento antigo descartado: u={u} < id do livro "
                           f"{self.id_livro}")
            return "ignorado"
        if U > self.id_livro + 1:
            self.invalidar(f"lacuna de update IDs: esperado U<={self.id_livro + 1}, "
                           f"recebido U={U} (livro id={self.id_livro})")
            return "ressincronizar"
        for d, mapa in ((bids, self.bids), (asks, self.asks)):
            for p, q in d:
                if q == 0:
                    mapa.pop(p, None)
                else:
                    mapa[p] = q
        self.id_livro = u
        self.ultimo_evento = E
        self.estado = "valido"
        self.motivo = None
        self.aplicados += 1
        return "aplicado"

    def melhor(self, mapa, compra: bool):
        if not mapa:
            return None
        k = max(mapa) if compra else min(mapa)
        return [k, mapa[k]]

    def spread(self):
        c, v = self.melhor(self.bids, True), self.melhor(self.asks, False)
        return (v[0] - c[0]) if c and v else None

    def top(self, n):
        bids = sorted(self.bids.items(), key=lambda kv: -kv[0])[:n]
        asks = sorted(self.asks.items(), key=lambda kv: kv[0])[:n]
        return bids, asks


class Simulacao:
    """Grade de quadros esperada, gerada sem tocar no Rust."""

    def __init__(self, quadros_every: int, profundidade: int):
        self.livro = LivroPy()
        self.hold: list[tuple] = []  # (U, u, payload, recepção, linha da fita)
        self.em_ciclo = False        # ciclo de sincronização aberto
        self.quadros_every = quadros_every
        self.profundidade = profundidade
        self.esperados: list[dict] = []
        self.desde_ultimo = 0
        self.snapshots = 0
        self.depths = 0
        self.trades = 0
        self.aplicados = 0
        self.descartados = 0
        self.resinc = 0
        self.eventos_invalidos = 0
        self.eventos_ignorados = 0
        self.linhas_invalidas = 0
        self.periodos_invalidos = 0
        self.eventos_fita = 0  # linhas de evento (para reconciliação bruta)
        self.decisoes: Counter = Counter()
        self.recuperacoes = 0
        self.pontes_falha = 0
        self.fim_coleta = None
        self.agora = None                 # relógio do replay: última hora observada
        self.ultima_depth_recep = None
        self.ultima_depth_valida = None   # só diff APLICADO renova
        self.ultima_trade_recep = None
        self.ultimo_E_visto = None
        self.ponte: dict | None = None    # ponte_inicial (primeira ponte)
        self.primeiro_aplicado: dict | None = None

    def _hora_linha(self, v: dict):
        for campo in ("received_local_ms", "em_ms", "recebido_ms", "ate_ms"):
            x = v.get(campo)
            if isinstance(x, int):
                return x
        return None

    def _referencia(self):
        return self.fim_coleta if self.fim_coleta is not None else self.agora

    def _estado_exibido(self) -> str:
        l = self.livro
        ref = self._referencia()
        idade = None
        if ref is not None and self.ultima_depth_valida is not None:
            idade = max(0, ref - self.ultima_depth_valida)
        neg = None
        if ref is not None and self.ultima_trade_recep is not None:
            neg = max(0, ref - self.ultima_trade_recep)
        if l.estado == "valido":
            # Livro cruzado (melhor compra > melhor venda) não sai como válido.
            cb, cv = l.melhor(l.bids, True)
            vb, vv = l.melhor(l.asks, False)
            if cb is not None and vb is not None and cb > vb:
                fc = f"{cb // 1_000_000:>12}.{(cb % 1_000_000) // 10_000:02d}"
                fv = f"{vb // 1_000_000:>12}.{(vb % 1_000_000) // 10_000:02d}"
                return f"defasado (livro cruzado: melhor compra {fc} > melhor venda {fv})"
            if idade is not None and idade > 5000:
                nparte = ", negócios continuaram" if neg is not None else ""
                nneg = f"{neg} ms" if neg is not None else "n/d"
                return (f"defasado (profundidade sem updates há {idade} ms{nparte}; "
                        f"últimos negócios há {nneg})")
            return "valido"
        return f"{l.estado} ({l.motivo})"

    def _quadro(self, linha: int, idx: int = 0) -> dict:
        l = self.livro
        bids, asks = l.top(self.profundidade)
        nb, tb = len(l.bids), sum(l.bids.values())
        na, ta = len(l.asks), sum(l.asks.values())
        ref = self._referencia()
        idade_recepcao = None
        if ref is not None and self.ultima_depth_valida is not None:
            idade_recepcao = max(0, ref - self.ultima_depth_valida)
        ultimos_negocios = None
        if ref is not None and self.ultima_trade_recep is not None:
            ultimos_negocios = max(0, ref - self.ultima_trade_recep)
        idade_bolsa = None
        if self.ultimo_E_visto is not None and l.ultimo_evento is not None:
            idade_bolsa = max(0, self.ultimo_E_visto - l.ultimo_evento)
        if ref is None or self.ultima_depth_valida is None:
            idade_fonte = "sem_evidencia"
        elif self.fim_coleta is not None:
            idade_fonte = "fim_coleta"
        else:
            idade_fonte = "recepcao_quadro"
        return {
            "quadro": idx,
            "linha": linha,
            "as_of_ms": l.ultimo_evento,
            "estado": l.estado,
            "estado_exibido": self._estado_exibido(),
            "ultimo_update_id": l.id_livro,
            "melhor_compra": l.melhor(l.bids, True),
            "melhor_venda": l.melhor(l.asks, False),
            "spread_micros": l.spread(),
            "bids": [list(x) for x in bids],
            "asks": [list(x) for x in asks],
            "profundidade": {"compra_niveis": nb, "compra_sats": tb,
                             "venda_niveis": na, "venda_sats": ta},
            "idade_recepcao_ms": idade_recepcao,
            "idade_fonte": idade_fonte,
            "ultimos_negocios_ms": ultimos_negocios,
            "idade_bolsa_ms": idade_bolsa,
        }

    def _validar_diff(self, payload: dict):
        if payload.get("e") != "depthUpdate" or payload.get("s") != "BTCUSDT":
            return None
        U, u = payload.get("U"), payload.get("u")
        if not isinstance(U, int) or not isinstance(u, int) or U > u:
            return None
        bids, rb = ler_niveis(payload.get("b"))
        asks, ra = ler_niveis(payload.get("a"))
        if rb or ra:
            return None  # atômico: nível inválido quarentena o evento inteiro
        E = payload.get("E")
        if not isinstance(E, int):
            return None
        return U, u, E, bids, asks

    def alimentar(self, n: int, v: dict):
        hora = self._hora_linha(v)
        if hora is not None:
            self.agora = hora
        tipo = v.get("tipo")
        if tipo in ("depth", "trade", "snapshot", "ignorado"):
            self.eventos_fita += 1
        if tipo == "snapshot":
            luid = v.get("last_update_id")
            bids, rb = ler_niveis(v.get("bids"))
            asks, ra = ler_niveis(v.get("asks"))
            if not isinstance(luid, int) or rb or ra:
                self.linhas_invalidas += 1
                return
            agora = v.get("recebido_ms") or v.get("received_local_ms") or 0
            self.snapshots += 1
            self.livro.snapshot(agora, luid, bids, asks)
            # Ponte em CADA ciclo de snapshot (não só no primeiro).
            self._ponte(n, luid)
            self.em_ciclo = False  # ciclo concluído (espelha o replay)
        elif tipo == "depth":
            self.depths += 1
            payload = v.get("raw")
            if isinstance(payload, str):
                try:
                    payload = json.loads(payload)
                except Exception:
                    payload = None
            if not isinstance(payload, dict):
                self.eventos_invalidos += 1
                return
            recep = v.get("received_local_ms") or 0
            self.ultima_depth_recep = recep
            if isinstance(payload.get("E"), int):
                self.ultimo_E_visto = payload.get("E")  # relógio da bolsa visto
            if self.em_ciclo or self.snapshots == 0:
                # Ciclo de sincronização aberto (ou antes do 1º snapshot):
                # retido para a ponte, NÃO aplicado ao livro velho.
                U = payload.get("U")
                u = payload.get("u")
                self.hold.append((U if isinstance(U, int) else 0,
                                  u if isinstance(u, int) else 0, payload, recep, n))
                return
            val = self._validar_diff(payload)
            if val is None:
                self.eventos_invalidos += 1
                return
            U, u, E, bids, asks = val
            acao = self.livro.diff(U, u, E, bids, asks)
            if acao == "aplicado":
                self.aplicados += 1
                self.desde_ultimo += 1
                self.ultima_depth_valida = recep  # só aplicado renova a idade
                if self.primeiro_aplicado is None:
                    self.primeiro_aplicado = {"U": U, "u": u, "E": E, "linha": n}
            elif acao == "ignorado":
                pass
            else:
                self.resinc += 1
        elif tipo == "trade":
            self.trades += 1
            self.ultima_trade_recep = v.get("received_local_ms") or 0
            payload = v.get("raw")
            if isinstance(payload, dict) and isinstance(payload.get("E"), int):
                self.ultimo_E_visto = payload.get("E")
        elif tipo == "decisao":
            nome = v.get("decisao", "?")
            self.decisoes[nome] += 1
            if nome == "snapshot_solicitado":
                # Novo ciclo: retenção em cada ciclo (espelha o replay).
                # Abertura de ciclo invalida o livro velho e limpa a
                # referência antiga IMEDIATAMENTE.
                self.em_ciclo = True
                self.hold.clear()
                if self.livro.id_livro is not None:
                    self.livro.invalidar("ciclo_novo: livro velho descartado "
                                         "na abertura do ciclo")
                self.ultima_depth_valida = None
            elif nome == "buffer_cheio":
                self.hold.clear()
                if self.livro.id_livro is not None:
                    self.livro.invalidar("buffer_cheio: eventos retidos perdidos")
                self.ultima_depth_valida = None
            elif nome in ("gap_detectado", "queda_de_conexao"):
                # Perda ou queda: invalidação imediata (espelha o replay).
                if self.livro.id_livro is not None:
                    self.livro.invalidar(f"{nome}: livro descartado imediatamente")
                self.ultima_depth_valida = None
            elif nome == "recuperacao_concluida":
                self.recuperacoes += 1
        elif tipo == "periodo_invalido":
            self.periodos_invalidos += 1
        elif tipo == "ignorado":
            self.eventos_ignorados += 1
        elif tipo == "fim_coleta":
            self.fim_coleta = v.get("received_local_ms")
        else:
            self.linhas_invalidas += 1
        if self.desde_ultimo >= self.quadros_every:
            self.esperados.append(self._quadro(n, len(self.esperados)))
            self.desde_ultimo = 0

    def _registra_ponte(self, ponte: dict) -> None:
        if self.ponte is None:
            self.ponte = ponte  # ponte_inicial: a primeira ponte da fita
        if ponte["status"] == "falha":
            self.pontes_falha += 1
        if self.primeiro_aplicado is None and ponte["primeiro"] is not None:
            self.primeiro_aplicado = ponte["primeiro"]

    def _ponte(self, n: int, luid: int):
        """Ponte oficial em cada ciclo: pré-checagem de continuidade antes de
        aprovar; tudo ou nada; origem (linha do snapshot) separada da
        aplicação (linha de cada diff retido)."""
        total_retidos = len(self.hold)
        # Passo 3 oficial POR CICLO: ao reconectar, a referência é a do NOVO
        # procedimento (docs oficiais, "restart") — o primeiro evento retido
        # do ciclo atual, não um registro global da sessão. Snapshot mais
        # antigo que ele -> falha (repete com snapshot novo).
        if self.hold and luid < self.hold[0][0]:
            self.hold.clear()
            self.livro.invalidar("ponte_falha: snapshot mais antigo que o "
                                 "primeiro evento do ciclo")
            self._registra_ponte({
                "status": "falha", "motivo": "snapshot_antigo_vs_buffer",
                "retidos": total_retidos, "superados": 0, "aplicados": 0,
                "snapshot_linha": n, "primeiro": None})
            return
        superados = sum(1 for (U, u, _, _, _) in self.hold if u <= luid)
        remanescentes = [(U, u, p, r, l) for (U, u, p, r, l) in self.hold
                         if u > luid]
        # Pré-checagem: NÃO aprova ponte sem confirmar continuidade
        # (primeiro U <= luid + 1; cadeia U <= u anterior + 1).
        continuo = True
        prev_u = None
        for i, (U, u, _, _, _) in enumerate(remanescentes):
            limite = luid + 1 if i == 0 else (prev_u if prev_u is not None else 0) + 1
            if U > limite:
                continuo = False
                break
            prev_u = u
        if not continuo:
            self.hold.clear()
            self.livro.invalidar("ponte_falha: continuidade do buffer retido "
                                 "não confirmada")
            self._registra_ponte({
                "status": "falha", "motivo": "lacuna_entre_snapshot_e_stream",
                "retidos": total_retidos, "superados": superados, "aplicados": 0,
                "snapshot_linha": n, "primeiro": None})
            return
        status = "ok" if (remanescentes or superados) else "sem_eventos"
        aplicados = 0
        primeiro = None
        for (U, u, p, r, l) in remanescentes:
            val = self._validar_diff(p)
            if val is None:
                # diff inválido no buffer retido: a sequência não pode ser
                # provada -> ponte falha (diff inválido NÃO confirma ponte).
                self.hold.clear()
                self.livro.invalidar("ponte_falha: diff inválido no buffer retido")
                self._registra_ponte({
                    "status": "falha", "motivo": "diff_invalido_na_ponte",
                    "retidos": total_retidos, "superados": superados,
                    "aplicados": aplicados, "snapshot_linha": n,
                    "primeiro": primeiro})
                return
            _, _, E, bids, asks = val
            acao = self.livro.diff(U, u, E, bids, asks)
            if acao == "aplicado":
                aplicados += 1
                self.aplicados += 1
                # idade de profundidade: diff aplicado pela ponte também renova.
                self.ultima_depth_valida = r
                if primeiro is None:
                    primeiro = {"U": U, "u": u, "E": E, "linha": l}
            else:
                status = "falha"
                self.livro.invalidar("ponte_falha: lacuna interna no buffer retido")
                break
        self.hold.clear()
        self._registra_ponte({
            "status": status, "motivo": None, "retidos": total_retidos,
            "superados": superados, "aplicados": aplicados,
            "snapshot_linha": n, "primeiro": primeiro})


def rodar_replay(raw: Path, profundidade: int, quadros_every: int):
    proc = subprocess.run(
        [str(APP_LIVRO), "replay", "--raw", str(raw),
         "--profundidade", str(profundidade), "--quadros-every", str(quadros_every)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=300)
    if proc.returncode != 0:
        raise RuntimeError(f"wt_livro replay falhou ({proc.returncode}): "
                           f"{proc.stderr.decode('utf-8', 'replace')[:400]}")
    texto = proc.stdout.decode("utf-8", "replace")
    linhas = [json.loads(l) for l in texto.splitlines() if l.strip()]
    quadros = [x for x in linhas if x.get("tipo") == "quadro"]
    relatorio = next((x for x in linhas if x.get("tipo") == "relatorio"), None)
    return quadros, relatorio, texto.strip()


def normalizar_estado(v):
    if isinstance(v, dict):
        return v.get("estado")
    return v


def silencias_por_canal(fita):
    """Maior silêncio DURANTE a sessão e no FIM, por canal (recepção local).
    Medição neutra: sem interpretação automática."""
    fim_coleta = None
    por_canal = {"trade": [], "depth": []}
    ultimo = {"trade": None, "depth": None}
    for v in fita:
        if v.get("tipo") == "fim_coleta":
            fim_coleta = v.get("received_local_ms")
            continue
        canal = v.get("tipo")
        if canal not in por_canal:
            continue
        recep = v.get("received_local_ms")
        if not isinstance(recep, int):
            continue
        if ultimo[canal] is not None:
            por_canal[canal].append(recep - ultimo[canal])
        ultimo[canal] = recep
    saida = {}
    for canal, gaps in por_canal.items():
        saida[canal] = {
            "maior_durante_ms": max(gaps) if gaps else None,
            "silencio_final_ms": (fim_coleta - ultimo[canal])
                                 if fim_coleta is not None and ultimo[canal] is not None else None,
        }
    return saida, fim_coleta


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--raw", required=True, help="fita-raw.jsonl da captura do livro")
    parser.add_argument("--profundidade", type=int, default=5)
    parser.add_argument("--quadros-every", type=int, default=50)
    parser.add_argument("--quadros", default=None,
                        help="arquivo com quadros do replay já gravados (teste "
                             "dirigido com saída possivelmente adulterada)")
    args = parser.parse_args()

    raw_path = Path(args.raw)
    if not raw_path.exists():
        print(f"arquivo não encontrado: {raw_path}", file=sys.stderr)
        return 2
    pasta = raw_path.parent

    # ---- metadados da captura: evidência obrigatória
    notas: list[str] = []
    divergencias: list[dict] = []
    meta_path = pasta / "captura.json"
    captura_meta = {}
    if not meta_path.exists():
        divergencias.append({"item": "metadados.ausentes",
                             "detalhe": "captura.json ausente: sessão sem evidência válida"})
    else:
        try:
            captura_meta = json.loads(meta_path.read_text(encoding="utf-8"))
        except Exception as exc:
            divergencias.append({"item": "metadados.corrompidos",
                                 "detalhe": f"captura.json ilegível: {exc}"})

    # ---- leitura da fita + simulação independente
    fita = []
    with open(raw_path, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            if not line.strip():
                continue
            try:
                fita.append((n, json.loads(line)))
            except Exception as exc:
                fita.append((n, {"tipo": "?invalida", "erro": str(exc)}))
    sim = Simulacao(args.quadros_every, args.profundidade)
    for n, v in fita:
        sim.alimentar(n, v)
    esperado_final = sim._quadro(len(fita), len(sim.esperados))
    sim.esperados.append(esperado_final)

    # ---- quadros do Rust: executa o replay ou usa arquivo dirigido
    if args.quadros:
        qpath = Path(args.quadros)
        if not qpath.exists():
            print(f"arquivo de quadros não encontrado: {qpath}", file=sys.stderr)
            return 2
        quadros = [json.loads(l) for l in
                   qpath.read_text(encoding="utf-8").splitlines() if l.strip()]
        relatorio = quadros[-1] if quadros and quadros[-1].get("tipo") == "relatorio" else None
        quadros = [q for q in quadros if q.get("tipo") == "quadro"]
    else:
        try:
            quadros, relatorio, texto = rodar_replay(
                raw_path, args.profundidade, args.quadros_every)
        except RuntimeError as exc:
            divergencias.append({"item": "replay.falhou", "detalhe": str(exc)})
            quadros, relatorio, texto = [], None, ""
        if texto:
            (pasta / "quadros-livro.jsonl").write_text(texto + "\n", encoding="utf-8")

    # ---- grade exigida: quantidade, ordem, linha, as_of, estado, níveis, totais
    if len(quadros) != len(sim.esperados):
        divergencias.append({
            "item": "grade.quantidade",
            "esperado": len(sim.esperados), "obtido": len(quadros),
            "detalhe": ("omissão de quadros" if len(quadros) < len(sim.esperados)
                        else "duplicação de quadros")})
    campos = ["quadro", "linha", "as_of_ms", "estado", "estado_exibido",
              "ultimo_update_id", "melhor_compra", "melhor_venda",
              "spread_micros", "bids", "asks", "profundidade",
              "idade_recepcao_ms", "idade_fonte", "ultimos_negocios_ms",
              "idade_bolsa_ms"]
    for i, esp in enumerate(sim.esperados):
        if i >= len(quadros):
            break
        obt = quadros[i]
        for campo in campos:
            valor_obt = obt.get(campo)
            if campo == "estado":
                valor_obt = normalizar_estado(valor_obt)
            if esp[campo] != valor_obt:
                divergencias.append({
                    "quadro": i, "item": campo,
                    "esperado": esp[campo], "obtido": valor_obt})

    # ---- relatório do replay contra a simulação
    if relatorio is not None:
        pares = [("diffs_aplicados", sim.aplicados),
                 ("descartados_antigos", sim.livro.descartados),
                 ("resincronizacoes", sim.livro.resincronizacoes),
                 ("snapshots", sim.snapshots),
                 ("depths_vistos", sim.depths),
                 ("trades_vistos", sim.trades),
                 ("eventos_invalidos", sim.eventos_invalidos),
                 ("linhas_invalidas", sim.linhas_invalidas),
                 ("periodos_invalidos", sim.periodos_invalidos),
                 ("pontes_falha", sim.pontes_falha)]
        for nome, esper in pares:
            obt = relatorio.get(nome)
            if obt != esper:
                divergencias.append({"item": f"relatorio.{nome}",
                                     "esperado": esper, "obtido": obt})
        if sim.ponte is not None:
            pi_obs = relatorio.get("ponte_inicial") or {}
            for campo in ("status", "superados", "aplicados", "snapshot_linha"):
                if pi_obs.get(campo) != sim.ponte[campo]:
                    divergencias.append({"item": f"relatorio.ponte_inicial.{campo}",
                                         "esperado": sim.ponte[campo],
                                         "obtido": pi_obs.get(campo)})
            # Primeiro evento APLICADO: linha da aplicação, não a do snapshot.
            prim_esperado = sim.ponte["primeiro"]
            prim_obtido = pi_obs.get("primeiro")
            if prim_esperado is not None:
                if not isinstance(prim_obtido, list) or len(prim_obtido) != 4:
                    divergencias.append({
                        "item": "relatorio.ponte_inicial.primeiro",
                        "esperado": prim_esperado, "obtido": prim_obtido})
                else:
                    for chave, valor in zip(("U", "u", "E", "linha"), prim_obtido):
                        if prim_esperado[chave] != valor:
                            divergencias.append({
                                "item": f"relatorio.ponte_inicial.primeiro.{chave}",
                                "esperado": prim_esperado[chave], "obtido": valor})
            elif prim_obtido is not None:
                divergencias.append({
                    "item": "relatorio.ponte_inicial.primeiro",
                    "esperado": None, "obtido": prim_obtido})
    else:
        divergencias.append({"item": "relatorio.ausente",
                             "detalhe": "replay sem relatório final"})

    # ---- validação da sessão: incompleta, truncada, sem sincronização ou
    # só com metadados vazios são FAIL.
    if sim.fim_coleta is None:
        divergencias.append({
            "item": "sessao.sem_fim_coleta",
            "detalhe": "fita sem linha fim_coleta: sessão incompleta ou truncada"})
    if sim.snapshots == 0:
        divergencias.append({
            "item": "sessao.sem_sincronizacao",
            "detalhe": "nenhum snapshot na fita: o livro nunca foi sincronizado"})
    if sim.depths == 0 and sim.trades == 0 and sim.snapshots == 0:
        divergencias.append({
            "item": "sessao.so_metadados",
            "detalhe": "fita sem eventos: apenas decisões/metadados"})
    ivi = captura_meta.get("intervalo_invalido_aberto")
    if ivi:
        divergencias.append({
            "item": "sessao.intervalo_invalido_aberto",
            "detalhe": f"sessão terminou sem recuperação confirmada: {ivi}"})
    # Metadados obrigatórios da captura: um {} ou metadados parciais não
    # podem escapar da validação.
    if captura_meta:
        obrigatorios = ("inicio_ms", "fim_coleta_ms", "duracao_ms",
                        "mensagens", "depths", "trades", "snapshots")
        faltam = [k for k in obrigatorios
                  if not isinstance(captura_meta.get(k), int)]
        if faltam:
            divergencias.append({
                "item": "metadados.obrigatorios_ausentes",
                "detalhe": f"campos obrigatórios ausentes/inválidos: {faltam}"})
        ini_m = captura_meta.get("inicio_ms")
        fim_m = captura_meta.get("fim_coleta_ms")
        dur_m = captura_meta.get("duracao_ms")
        if all(isinstance(x, int) for x in (ini_m, fim_m, dur_m)):
            if fim_m < ini_m or dur_m < (fim_m - ini_m):
                divergencias.append({
                    "item": "metadados.fim_incoerente",
                    "detalhe": f"inicio={ini_m} fim_coleta={fim_m} duracao={dur_m}"})
        if captura_meta.get("falha"):
            divergencias.append({
                "item": "encerramento.com_falha",
                "detalhe": f"captura terminou com falha declarada: "
                           f"{captura_meta['falha']}"})
    # Sincronização realmente concluída: o livro não pode terminar
    # ressincronizando (queda/lacuna sem recuperação).
    if sim.snapshots >= 1 and sim.livro.estado == "ressincronizando":
        divergencias.append({
            "item": "sincronizacao.nao_concluida",
            "detalhe": f"livro terminou ressincronizando ({sim.livro.motivo})"})

    # ---- reconciliação das contagens brutas (fita x metadados da captura)
    if captura_meta:
        pares_brutos = [("mensagens", sim.eventos_fita, captura_meta.get("mensagens")),
                        ("depths", sim.depths, captura_meta.get("depths")),
                        ("trades", sim.trades, captura_meta.get("trades")),
                        ("snapshots", sim.snapshots, captura_meta.get("snapshots"))]
        for nome, na_fita, na_meta in pares_brutos:
            if na_meta is not None and na_meta != na_fita:
                divergencias.append({
                    "item": f"reconciliacao.contagens.{nome}",
                    "esperado_fita": na_fita, "obtido_meta": na_meta})

    # ---- evidência da primeira ponte (IDs e horários)
    snap_linha = next((v for (_, v) in fita if v.get("tipo") == "snapshot"), None)
    ponte_evidencia = {
        "snapshot": ({
            "solicitado_ms": snap_linha.get("solicitado_ms"),
            "recebido_ms": snap_linha.get("recebido_ms"),
            "latencia_ms": snap_linha.get("latencia_ms"),
            "last_update_id": snap_linha.get("last_update_id"),
        } if snap_linha else None),
        "ponte_simulacao": sim.ponte,
        "primeiro_evento_aplicado": sim.primeiro_aplicado,
    }

    # ---- silêncios por canal e reconciliação (medições, sem interpretação)
    silencias, fim_coleta = silencias_por_canal([v for (_, v) in fita])
    reconciliacao = {
        "captura_ressincronizacoes_ao_vivo": captura_meta.get("ressincronizacoes_ao_vivo"),
        "replay_resincronizacoes": sim.livro.resincronizacoes,
        "snapshots_na_fita": sim.snapshots,
        "captura_snapshots": captura_meta.get("snapshots"),
        "decisoes_na_fita": dict(sim.decisoes),
    }
    if reconciliacao["captura_ressincronizacoes_ao_vivo"] is not None \
            and reconciliacao["captura_ressincronizacoes_ao_vivo"] != sim.resinc \
            and sim.ponte and sim.ponte["status"] != "falha":
        notas.append("ressincronizações da captura divergem do replay; revisar a fita")
    if reconciliacao["captura_snapshots"] is not None \
            and reconciliacao["captura_snapshots"] != sim.snapshots:
        notas.append("contagem de snapshots diverge entre captura e fita")

    # ---- notas (anomalias reais; sem frase automática de stall)
    if sim.livro.resincronizacoes:
        notas.append(f"{sim.livro.resincronizacoes} ressincronização(ões) na simulação")
    if sim.livro.descartados:
        notas.append(f"{sim.livro.descartados} evento(s) antigo(s) descartado(s)")
    if sim.eventos_invalidos:
        notas.append(f"{sim.eventos_invalidos} evento(s) inválido(s) em quarentena")
    if sim.periodos_invalidos:
        notas.append(f"{sim.periodos_invalidos} período(s) inválido(s) na fita")
    if sim.ponte and sim.ponte["status"] == "falha":
        notas.append("ponte inicial FALHOU (livro ressincronizando)")
    if captura_meta.get("aviso_silencio_final"):
        notas.append(captura_meta["aviso_silencio_final"])
    if captura_meta.get("quedas"):
        notas.append(f"{len(captura_meta['quedas'])} queda(s) de conexão registrada(s)")
    if captura_meta.get("falha"):
        notas.append(f"captura incompleta: {captura_meta['falha']}")

    veredito = "FAIL" if divergencias else ("PASS_COM_NOTAS" if notas else "PASS")
    resultado = {
        "veredito": veredito,
        "notas": notas,
        "divergencias": divergencias,
        "sessao": pasta.name,
        "arquivo_raw": str(raw_path),
        "fonte": "Binance Spot BTCUSDT, dados públicos "
                 "(data-api.binance.vision + data-stream.binance.vision)",
        "unidades": {"preco": "milionésimos de USDT (tick 0,01 = 10.000 micros)",
                     "quantidade": "satoshi (1e-8 BTC), níveis em u64"},
        "quadros_esperados": len(sim.esperados),
        "quadros_verificados": len(quadros),
        "ponte_inicial": ponte_evidencia,
        "silencios_por_canal": silencias,
        "reconciliacao": reconciliacao,
        "contadores_simulacao": {
            "aplicados": sim.aplicados, "descartados": sim.livro.descartados,
            "ressincronizacoes": sim.livro.resincronizacoes,
            "snapshots": sim.snapshots, "depths": sim.depths,
            "trades": sim.trades, "eventos_invalidos": sim.eventos_invalidos,
            "linhas_invalidas": sim.linhas_invalidas},
        "estado_final_esperado": esperado_final,
        "captura": {k: captura_meta.get(k) for k in
                    ("inicio_utc", "fim_utc", "duracao_ms", "mensagens", "trades",
                     "depths", "snapshots", "ressincronizacoes_ao_vivo",
                     "conexoes_tentadas", "conexoes_bem_sucedidas", "quedas",
                     "silencio_final_ms", "silencio_final_profundidade_ms",
                     "silencio_final_negocios_ms", "aviso_silencio_final",
                     "falha") if k in captura_meta},
    }
    saida = pasta / "verificacao-livro.json"
    saida.write_text(json.dumps(resultado, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({k: resultado[k] for k in
                      ("veredito", "notas", "divergencias",
                       "quadros_esperados", "quadros_verificados")},
                     ensure_ascii=False, indent=2))
    print(f"\nverificacao-livro.json gravado em {saida}")
    return 0 if veredito != "FAIL" else 1


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    sys.exit(main())
