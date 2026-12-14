#!/usr/bin/env python3
"""Leitura de agressão da WR Trade IA com dados públicos da Binance Spot BTCUSDT.

Roda o `wt_agressao` (Rust) sobre uma fita de negócios individuais, refaz em
Python, de forma independente, as rajadas, tamanhos, desfechos, tipos, somas
por janela, pontuação e estado de cada quadro, e compara campo a campo.
Depois descreve, na mesma amostra, o que o preço fez depois de cada estado e
de cada tipo de agressão.

A descrição é do passado desta amostra. Não é previsão, não é recomendação e
resultado de cripto não valida WIN nem WDO.

Fontes aceitas (uma por vez):
  --baixar AAAA-MM-DD   baixa o arquivo diário público de negócios do BTCUSDT
                        (data.binance.vision, sem chave nem conta) e confere o
                        CHECKSUM publicado ao lado
  --zip ARQUIVO.zip     arquivo diário já baixado
  --raw fita-raw.jsonl  gravação do binance_capture.py (normaliza com wt_binance)
  --fita fita.jsonl     fita já normalizada (cabeçalho + negócios do wt_flow)

Exemplos (PowerShell, na raiz do projeto):
  cargo build --locked -p wt-core --bin wt_agressao --bin wt_binance
  python scripts/binance_agressao_check.py --baixar 2026-12-12 --horas 6
  python scripts/binance_agressao_check.py --raw data\\binance\\<sessao>\\fita-raw.jsonl

Saída em data/agressao/<nome>/: relatorio.json, relatorio.md e quadros.jsonl.
Código de saída 0 só com conferência sem divergência.
"""
from __future__ import annotations

import argparse
import csv
import hashlib
import io
import json
import statistics
import subprocess
import sys
import tempfile
import urllib.request
import zipfile
from bisect import bisect_left, bisect_right, insort
from collections import deque
from datetime import datetime, timezone
from pathlib import Path

BASE = Path(__file__).resolve().parent.parent
EXE = ".exe" if sys.platform == "win32" else ""
APP = BASE / "target" / "debug" / f"wt_agressao{EXE}"
APP_BINANCE = BASE / "target" / "debug" / f"wt_binance{EXE}"
URL_DIARIO = "https://data.binance.vision/data/spot/daily/trades/BTCUSDT/BTCUSDT-trades-{dia}.zip"

TICK = 10_000  # 0,01 USDT em milionésimos
# Teto de sanidade por negócio: oferta total de BTC em satoshi (igual ao núcleo).
MAX_QTY_SATS = 21_000_000 * 100_000_000
STREAM = {"symbol": "BTCUSDT", "source": "binance-spot-diario", "session": "s1"}
RULES = {"tick_micros": TICK, "max_age_ms": 5000, "min_coverage_pct": 90,
         "dominance_pct": 60, "min_move_ticks": 2}
# Hipóteses para BTCUSDT, não otimizadas: 1 passo = 0,01 USDT.
PARAMS = {
    "large_pct": 95,
    "large_lookback": 2000,
    "large_min_ref": 200,
    "horizon_ms": 5000,
    "burst_move_ticks": 100,    # 1 USDT em 5 s
    "sweep_levels": 3,
    "trend_windows_ms": [60_000, 300_000],
    "trend_min_score": 20,
    "trend_move_ticks": 500,    # 5 USDT na janela
    "min_bursts": 30,
    # Pontuação relativa ao dia: lateral abaixo da mediana do módulo das
    # pontuações anteriores da mesma janela (marcas de 60 s, últimas 240), com
    # piso 5; antes de 30 amostras vale trend_min_score.
    "trend_ref_pct": 50,
    "trend_ref_step_ms": 60_000,
    "trend_ref_samples": 240,
    "trend_ref_min_samples": 30,
    "trend_ref_floor": 5,
}
HORIZONTES_S = (60, 300)


# ------------------------------------------------------------------ leitura
def dec_int(texto: str, casas: int) -> int | None:
    t = texto.strip()
    if not t or t.startswith("-"):
        return None
    inteiro, _, frac = t.partition(".")
    frac = frac.rstrip("0")
    if not (inteiro or frac) or not (inteiro + frac).isdigit() or len(frac) > casas:
        return None
    return int((inteiro or "0") + frac.ljust(casas, "0"))


def baixar(dia: str, destino: Path) -> Path:
    destino.mkdir(parents=True, exist_ok=True)
    url = URL_DIARIO.format(dia=dia)
    zip_path = destino / url.rsplit("/", 1)[1]
    if not zip_path.exists():
        print(f"baixando {url}")
        urllib.request.urlretrieve(url, zip_path)
    with urllib.request.urlopen(url + ".CHECKSUM") as r:
        esperado = r.read().decode().split()[0].lower()
    obtido = hashlib.sha256(zip_path.read_bytes()).hexdigest()
    if obtido != esperado:
        raise SystemExit(f"CHECKSUM não confere para {zip_path.name}: {obtido} != {esperado}")
    return zip_path


def ler_zip(caminho: Path):
    """Arquivo diário: id, preço, qtd, qtd cotada, hora, comprador é maker, melhor preço."""
    negocios, quarentena = [], []
    with zipfile.ZipFile(caminho) as z:
        nome = next(n for n in z.namelist() if n.endswith(".csv"))
        with z.open(nome) as f:
            for linha, row in enumerate(csv.reader(io.TextIOWrapper(f, "utf-8")), 1):
                if not row or not row[0].strip().isdigit():
                    continue  # cabeçalho, se houver
                tid, preco, qtd, _, hora, maker = row[:6]
                t = int(hora)
                if t > 10**14:  # a Binance passou a publicar microssegundos em 2025
                    t //= 1000
                p = dec_int(preco, 6)
                q = dec_int(qtd, 8)
                lado = {"true": "sell", "false": "buy"}.get(maker.strip().lower(), "unknown")
                motivo = None
                if p is None or p <= 0 or p % TICK:
                    motivo = "preço inválido ou fora do passo"
                elif q is None or q == 0:
                    motivo = "quantidade inválida"
                elif q > MAX_QTY_SATS:
                    motivo = "quantidade acima do teto de sanidade"
                if motivo:
                    quarentena.append({"linha": linha, "id": tid, "motivo": motivo})
                    negocios.append(None)  # marca o ponto: a fita para aqui
                    continue
                negocios.append({"id": int(tid), "t": t, "r": t, "p": p, "q": q, "s": lado})
    return negocios, quarentena


def ler_fita(caminho: Path):
    negocios = []
    with open(caminho, encoding="utf-8") as f:
        cab = json.loads(f.readline())
        for linha in f:
            v = json.loads(linha)
            negocios.append({"id": v["seq"], "tid": v["trade_id"], "t": v["time_ms"],
                             "r": v["received_ms"], "p": v["price_micros"],
                             "q": v["quantity"], "s": v["aggressor"]})
    return cab, negocios


def normalizar_raw(raw: Path, pasta: Path) -> Path:
    fita = pasta / "fita-normalizada.jsonl"
    cmd = [str(APP_BINANCE), "normalize", "--raw", str(raw), "--out", str(fita),
           "--report", str(pasta / "normalizacao.json")]
    proc = subprocess.run(cmd, capture_output=True, text=True)
    if proc.returncode != 0:
        raise SystemExit(f"wt_binance falhou: {proc.stderr.strip()}")
    return fita


def trecho_continuo(negocios):
    """Para no primeiro negócio em quarentena, lacuna de id ou ordem quebrada.
    Duplicata exata segue (o motor conta e não soma); conflito para."""
    saida, vistos, motivo = [], {}, None
    for n in negocios:
        if n is None:
            motivo = "negócio em quarentena"
            break
        ant = vistos.get(n["id"])
        if ant is not None:
            if (ant["t"], ant["p"], ant["q"], ant["s"]) != (n["t"], n["p"], n["q"], n["s"]):
                motivo = f"id {n['id']} repetido com dados diferentes"
                break
            saida.append({**n, "dup": True})
            continue
        if saida:
            u = next(x for x in reversed(saida) if not x.get("dup"))
            if n["id"] != u["id"] + 1:
                motivo = f"lacuna de id entre {u['id']} e {n['id']}"
                break
            if n["t"] < u["t"] or n["r"] < u["r"]:
                motivo = f"hora regressiva no id {n['id']}"
                break
        vistos[n["id"]] = n
        saida.append(n)
    return saida, motivo


# ------------------------------------------------------- entrada do Rust
def montar_entrada(negocios, passo_ms: int, arquivo):
    """Quadros nas fronteiras múltiplas de `passo_ms`, logo antes do primeiro
    negócio novo recebido depois da fronteira, e um quadro final."""
    cab = {"stream": STREAM, "rules": RULES, "params": PARAMS}
    arquivo.write(json.dumps(cab) + "\n")
    quadros = []  # (as_of_ms, quantos negócios já entregues)
    prox = None
    ultimo_r = None
    for i, n in enumerate(negocios):
        if not n.get("dup"):
            if prox is None:
                prox = (n["r"] // passo_ms + 1) * passo_ms
            while n["r"] > prox:
                if ultimo_r is not None and prox >= ultimo_r:
                    quadros.append((prox, i))
                    arquivo.write(json.dumps({"as_of_ms": prox}) + "\n")
                prox += passo_ms
            ultimo_r = n["r"]
        arquivo.write(json.dumps({
            "stream": STREAM, "trade_id": str(n.get("tid", n["id"])), "seq": n["id"],
            "time_ms": n["t"], "received_ms": n["r"], "price_micros": n["p"],
            "quantity": n["q"], "aggressor": n["s"]}) + "\n")
    fim = max(ultimo_r + 1, (quadros[-1][0] + 1) if quadros else 0)
    quadros.append((fim, len(negocios)))
    arquivo.write(json.dumps({"as_of_ms": fim}) + "\n")
    return quadros


def rodar_rust(entrada: Path):
    rajadas, quadros = [], []
    with open(entrada, "rb") as fin:
        proc = subprocess.Popen([str(APP), "--sem-perfil"], stdin=fin,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        for linha in proc.stdout:
            v = json.loads(linha)
            if "rajada" in v:
                rajadas.append(v["rajada"])
            else:
                quadros.append(v["quadro"])
        erro = proc.stderr.read()
        rc = proc.wait()
    return rc, erro.strip(), rajadas, quadros


# -------------------------------------------- recálculo independente
def rajadas_python(neg):
    """Agrupa, classifica tamanho no fechamento e mede desfecho."""
    P = PARAMS
    fifo, ordenado = deque(), []
    fechadas = []  # cada uma com índice do último negócio e do negócio que fechou
    aberta = None

    def fechar(b, idx_fechou):
        n = len(ordenado)
        lim = None
        if n >= P["large_min_ref"]:
            rank = max(1, -(-n * P["large_pct"] // 100))
            lim = ordenado[rank - 1]
        b["limiar_grande"] = lim
        b["tamanho"] = ("sem_referencia" if lim is None
                        else "grande" if b["quantidade"] > lim else "comum")
        insort(ordenado, b["quantidade"])
        fifo.append(b["quantidade"])
        if len(fifo) > P["large_lookback"]:
            velho = fifo.popleft()
            del ordenado[bisect_left(ordenado, velho)]
        b["fechou_em"] = idx_fechou
        fechadas.append(b)

    for i, n in enumerate(neg):
        dirc = 1 if n["s"] == "buy" else -1
        if aberta is not None:
            cabe = (n["s"] == aberta["lado"] and n["t"] == aberta["time_ms"]
                    and n["id"] == aberta["ultimo_seq"] + 1
                    and (n["p"] - aberta["preco_final_micros"]) * aberta["dir"] >= 0)
            if cabe:
                aberta["ultimo_seq"] = n["id"]
                aberta["preco_final_micros"] = n["p"]
                aberta["quantidade"] += n["q"]
                aberta["negocios"] += 1
                aberta["ultimo_idx"] = i
                continue
            fechar(aberta, i)
            aberta = None
        if n["s"] in ("buy", "sell"):
            aberta = {"primeiro_seq": n["id"], "ultimo_seq": n["id"], "time_ms": n["t"],
                      "lado": n["s"], "dir": dirc, "preco_inicial_micros": n["p"],
                      "preco_final_micros": n["p"], "quantidade": n["q"], "negocios": 1,
                      "ultimo_idx": i}
    for b in fechadas:
        b["precos"] = abs(b["preco_final_micros"] - b["preco_inicial_micros"]) // TICK + 1
    return fechadas, aberta


def desfechos_python(fechadas, neg):
    tempos = [n["t"] for n in neg]
    precos = [n["p"] for n in neg]
    acum = {"buy": [0], "sell": [0]}
    for n in neg:
        for lado in ("buy", "sell"):
            acum[lado].append(acum[lado][-1] + (n["q"] if n["s"] == lado else 0))
    H = PARAMS["horizon_ms"]
    for b in fechadas:
        fim = b["time_ms"] + H
        e = bisect_right(tempos, fim)
        if e >= len(neg):
            b["resolvida_em"] = None  # nenhum negócio depois do horizonte
            continue
        b["resolvida_em"] = e  # índice do negócio que fecha o desfecho
        a = bisect_right(tempos, b["time_ms"])
        pf, d = b["preco_final_micros"], b["dir"]
        if a == e:
            final = favor = contra = 0
        else:
            hi, lo = max(precos[a:e]), min(precos[a:e])
            final = (precos[e - 1] - pf) // TICK * d
            favor = max(0, ((hi - pf) if d > 0 else (pf - lo)) // TICK)
            contra = max(0, ((pf - lo) if d > 0 else (hi - pf)) // TICK)
        oposto = "sell" if b["lado"] == "buy" else "buy"
        need = PARAMS["burst_move_ticks"]
        desf = "avancou" if final >= need else "voltou" if final <= -need else "parou"
        b["resultado"] = {
            "desfecho": desf, "movimento_final_ticks": final,
            "maximo_a_favor_ticks": favor, "maximo_contra_ticks": contra,
            "volume_mesmo_lado": acum[b["lado"]][e] - acum[b["lado"]][a],
            "volume_lado_oposto": acum[oposto][e] - acum[oposto][a],
            "negocios_no_horizonte": e - a,
        }
        if b["tamanho"] == "grande":
            b["tipo"] = "iniciativa" if desf == "avancou" else "absorvida"
        elif b["precos"] >= PARAMS["sweep_levels"]:
            b["tipo"] = "varredura"
        else:
            b["tipo"] = b["tamanho"]


CAMPOS_RAJADA = ("primeiro_seq", "ultimo_seq", "time_ms", "lado", "preco_inicial_micros",
                 "preco_final_micros", "quantidade", "negocios", "precos", "tamanho",
                 "limiar_grande", "resultado", "tipo")


def trunc_div(a: int, b: int) -> int:
    q = abs(a) // abs(b)
    return q if (a >= 0) == (b > 0) else -q


def janela_python(quadro_fluxo_w, fechadas, idx_tempo, now, entregues, tempos_neg):
    """Somas da janela com o estado das rajadas no instante do quadro."""
    dur = quadro_fluxo_w["duration_ms"]
    ini = now - dur
    ult_t = tempos_neg[entregues - 1]
    c = {k: {"compra": 0, "venda": 0} for k in
         ("rajadas", "grandes", "varreduras", "iniciativas", "absorvidas")}
    pend = 0
    lo = bisect_right(idx_tempo, ini)
    hi = bisect_right(idx_tempo, now)
    for b in fechadas[lo:hi]:
        if b["fechou_em"] >= entregues:
            continue  # ainda aberta neste quadro
        lado = "compra" if b["lado"] == "buy" else "venda"
        c["rajadas"][lado] += 1
        if b["tamanho"] == "grande":
            c["grandes"][lado] += b["quantidade"]
        resolvida = b.get("resolvida_em") is not None and ult_t > b["time_ms"] + PARAMS["horizon_ms"]
        if not resolvida:
            pend += 1
            continue
        chave = {"iniciativa": "iniciativas", "absorvida": "absorvidas",
                 "varredura": "varreduras"}.get(b["tipo"])
        if chave:
            c[chave][lado] += b["quantidade"]
    return c, pend


def estado_python(w, c, limiar=None):
    motivo = {"Warming": "aquecendo", "Stale": "parado", "Sparse": "esparso",
              "LowCoverage": "pouca_cobertura"}.get(w["reading"])
    if motivo is None and c["rajadas"]["compra"] + c["rajadas"]["venda"] < PARAMS["min_bursts"]:
        motivo = "poucas_rajadas"
    ident = w["volume"]["buy"] + w["volume"]["sell"]
    if motivo or w["delta"] is None or w["move_ticks"] is None or ident == 0:
        return None, "indefinido", motivo or "esparso"
    num = (50 * w["delta"] + 30 * (c["grandes"]["compra"] - c["grandes"]["venda"])
           + 20 * (c["absorvidas"]["venda"] - c["absorvidas"]["compra"]))
    score = max(-100, min(100, trunc_div(num, ident)))
    mv, need = w["move_ticks"], PARAMS["trend_move_ticks"]
    if abs(score) < (PARAMS["trend_min_score"] if limiar is None else limiar):
        e = "lateral"
    elif score > 0:
        e = "alta" if mv >= need else "compra_contra_queda" if mv <= -need else "compra_sem_avanco"
    else:
        e = "baixa" if mv <= -need else "venda_contra_alta" if mv >= need else "venda_sem_avanco"
    return score, e, None


def fluxo_em(tempos, precos, acum, saltos, entregues, end, dur):
    """Janela do motor de fluxo terminando em `end`, só com os `entregues`
    primeiros negócios (todos com hora antes de `end`). Mesma regra do núcleo."""
    mx = RULES["max_age_ms"]
    ini = end - dur
    ix = min(bisect_right(tempos, ini), entregues)
    base = ix - 1 if ix > 0 else None
    v = volumes_tape(acum, tempos, entregues, ini)
    sparse = False
    if ix < entregues:
        anterior = tempos[base] if base is not None else ini
        sparse = tempos[ix] - anterior > mx
        # saltos[k] = índice i com tempos[i] - tempos[i-1] > mx
        a = bisect_right(saltos, ix)
        sparse = sparse or (a < len(saltos) and saltos[a] < entregues)
    ult = entregues - 1
    stale = end - tempos[ult] > mx
    base_ok = base is not None and ini - tempos[base] <= mx
    total = v["buy"] + v["sell"] + v["unknown"]
    mv = None
    if base_ok and not stale and not sparse and total > 0:
        mv = trunc_div(precos[ult] - precos[base], TICK)
    coberto = total > 0 and (v["buy"] + v["sell"]) * 100 >= total * RULES["min_coverage_pct"]
    if stale:
        leitura = "Stale"
    elif base is None:
        leitura = "Warming"
    elif mv is not None:
        leitura = "Ok" if coberto else "LowCoverage"
    else:
        leitura = "Sparse"
    delta = v["buy"] - v["sell"] if v["buy"] + v["sell"] > 0 else None
    return {"duration_ms": dur, "reading": leitura, "delta": delta, "move_ticks": mv,
            "volume": v}


class Referencia:
    """Pontuação de referência por janela, amostrada nas marcas k × passo antes
    de cada negócio entregue (igual ao núcleo; não depende dos quadros)."""

    def __init__(self, tempos, precos, acum, fechadas, tempos_raj):
        self.t, self.p, self.acum = tempos, precos, acum
        self.fechadas, self.tempos_raj = fechadas, tempos_raj
        mx = RULES["max_age_ms"]
        self.saltos = [i for i in range(1, len(tempos)) if tempos[i] - tempos[i - 1] > mx]
        self.fifo = [deque(), deque()]
        self.ord = [[], []]
        self.prox = None
        self.feitos = 0  # negócios cujas marcas já foram processadas

    def _add(self, k, v):
        insort(self.ord[k], v)
        self.fifo[k].append(v)
        if len(self.fifo[k]) > PARAMS["trend_ref_samples"]:
            velho = self.fifo[k].popleft()
            del self.ord[k][bisect_left(self.ord[k], velho)]

    def avancar(self, entregues):
        """Processa as marcas disparadas pelos negócios de índice < entregues."""
        P, passo, mx = PARAMS, PARAMS["trend_ref_step_ms"], RULES["max_age_ms"]
        if P["trend_ref_pct"] == 0:
            return
        while self.feitos < entregues:
            i = self.feitos
            self.feitos += 1
            t = self.t[i]
            if self.prox is None:
                self.prox = (t // passo + 1) * passo
                continue
            marca = self.prox
            while marca <= t:
                if marca - self.t[i - 1] > mx:
                    marca = (t // passo + 1) * passo
                    break
                for k, dur in enumerate(P["trend_windows_ms"]):
                    w = fluxo_em(self.t, self.p, self.acum, self.saltos, i, marca, dur)
                    c, _ = janela_python(w, self.fechadas, self.tempos_raj, marca, i, self.t)
                    score, _, _ = estado_python(w, c)
                    if score is not None:
                        self._add(k, abs(score))
                marca += passo
            self.prox = marca

    def limiar(self, k):
        P, o = PARAMS, self.ord[k]
        if P["trend_ref_pct"] == 0 or len(o) < P["trend_ref_min_samples"]:
            return P["trend_min_score"]
        rank = max(1, -(-len(o) * P["trend_ref_pct"] // 100))
        return max(o[rank - 1], P["trend_ref_floor"])


def estado_limiares(score, mv, min_score, need):
    """Estado da janela para outros limiares, com a mesma regra do núcleo."""
    if score is None or mv is None:
        return "indefinido"
    if abs(score) < min_score:
        return "lateral"
    if score > 0:
        return "alta" if mv >= need else "compra_contra_queda" if mv <= -need else "compra_sem_avanco"
    return "baixa" if mv <= -need else "venda_contra_alta" if mv >= need else "venda_sem_avanco"


def acumulados(neg):
    """Somas acumuladas por lado, para volume de janela em tempo constante."""
    acum = {"buy": [0], "sell": [0], "unknown": [0]}
    for n in neg:
        for lado in acum:
            acum[lado].append(acum[lado][-1] + (n["q"] if n["s"] == lado else 0))
    return acum


def volumes_tape(acum, tempos, entregues, ini):
    """Volume por lado dos negócios entregues com hora em (ini, quadro]. Todo
    negócio entregue tem hora até o quadro (o quadro vem depois do recebimento)."""
    a = min(bisect_right(tempos, ini), entregues)
    return {lado: acum[lado][entregues] - acum[lado][a] for lado in acum}


# --------------------------------------------------- descrição da amostra
def preco_em(tempos, precos, t):
    """Último preço com hora até t, se houver negócio depois de t (cobertura)."""
    i = bisect_right(tempos, t)
    if i == 0 or i >= len(tempos):
        return None
    return precos[i - 1]


def resumo(vals):
    if not vals:
        return {"n": 0}
    return {"n": len(vals), "media_ticks": round(statistics.fmean(vals), 1),
            "mediana_ticks": statistics.median(vals),
            "pct_subiu": round(100 * sum(v > 0 for v in vals) / len(vals), 1),
            "pct_caiu": round(100 * sum(v < 0 for v in vals) / len(vals), 1)}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    fonte = ap.add_mutually_exclusive_group(required=True)
    fonte.add_argument("--baixar", metavar="AAAA-MM-DD")
    fonte.add_argument("--zip", type=Path)
    fonte.add_argument("--raw", type=Path)
    fonte.add_argument("--fita", type=Path)
    ap.add_argument("--inicio", default=None, help="hora UTC HH:MM para começar (arquivo diário)")
    ap.add_argument("--horas", type=float, default=None, help="duração do trecho em horas")
    ap.add_argument("--passo-s", type=int, default=10, help="intervalo entre quadros")
    ap.add_argument("--saida", type=Path, default=None)
    ap.add_argument("--dados", type=Path, default=BASE / "data" / "binance" / "diario")
    a = ap.parse_args()

    for exe in (APP,) + ((APP_BINANCE,) if a.raw else ()):
        if not exe.exists():
            print(f"falta {exe}; rode: cargo build --locked -p wt-core --bin wt_agressao "
                  "--bin wt_binance", file=sys.stderr)
            return 2

    quarentena = []
    if a.baixar or a.zip:
        z = baixar(a.baixar, a.dados) if a.baixar else a.zip
        nome = z.stem
        brutos, quarentena = ler_zip(z)
    else:
        nome = (a.raw or a.fita).parent.name or "fita"
        with tempfile.TemporaryDirectory(dir=BASE / "data" if (BASE / "data").is_dir() else None) as tmp:
            fita = normalizar_raw(a.raw, Path(tmp)) if a.raw else a.fita
            cab, brutos = ler_fita(fita)
        STREAM.update(cab["stream"])
        RULES.update(cab["rules"])

    if a.inicio or a.horas:
        validos = [n for n in brutos if n]
        dia0 = (validos[0]["t"] // 86_400_000) * 86_400_000
        hh, mm = (a.inicio or "00:00").split(":")
        ini = dia0 + (int(hh) * 60 + int(mm)) * 60_000
        fim = ini + int((a.horas or 24) * 3_600_000)
        brutos = [n for n in brutos if n is None or ini <= n["t"] < fim]
        # descarta marcas de quarentena antes do trecho
        while brutos and brutos[0] is None:
            brutos.pop(0)
        nome += f"-{(a.inicio or '0000').replace(':', '')}-{a.horas or 24}h"

    neg, motivo_corte = trecho_continuo(brutos)
    if len(neg) < 1000:
        print(f"trecho contínuo curto demais ({len(neg)} negócios; {motivo_corte})", file=sys.stderr)
        return 2
    pasta = a.saida or (BASE / "data" / "agressao" / nome)
    pasta.mkdir(parents=True, exist_ok=True)

    # Temporário na pasta de saída (no PC do Wendel fica em D:, junto dos dados).
    with tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False, encoding="utf-8",
                                     dir=pasta) as f:
        entrada = Path(f.name)
        quadros_pedidos = montar_entrada(neg, a.passo_s * 1000, f)
    try:
        rc, erro, rajadas_rs, quadros_rs = rodar_rust(entrada)
    finally:
        entrada.unlink(missing_ok=True)
    if rc != 0:
        print(f"wt_agressao parou ({rc}): {erro}", file=sys.stderr)
        return 1

    # Recálculo independente sobre os negócios sem duplicatas (o motor ignora reenvio).
    unicos = [n for n in neg if not n.get("dup")]
    pos_unico = []  # quantos únicos já entregues até cada posição da fita completa
    k = 0
    for n in neg:
        if not n.get("dup"):
            k += 1
        pos_unico.append(k)
    fechadas, aberta_final = rajadas_python(unicos)
    desfechos_python(fechadas, unicos)
    resolvidas_py = [b for b in fechadas if b.get("resolvida_em") is not None]
    resolvidas_py.sort(key=lambda b: (b["resolvida_em"], b["time_ms"], b["primeiro_seq"]))

    divergencias = []

    def div(item, obtido, esperado, onde=None):
        if len(divergencias) < 200:
            divergencias.append({"item": item, "obtido": obtido, "esperado": esperado,
                                 "onde": onde})

    if len(rajadas_rs) != len(resolvidas_py):
        div("rajadas.quantidade", len(rajadas_rs), len(resolvidas_py))
    for r, p in zip(rajadas_rs, resolvidas_py):
        for campo in CAMPOS_RAJADA:
            if r.get(campo) != p.get(campo):
                div(f"rajada.{campo}", r.get(campo), p.get(campo), p["primeiro_seq"])
                break

    tempos_raj = [b["time_ms"] for b in fechadas]
    tempos_neg = [n["t"] for n in unicos]
    precos_neg = [n["p"] for n in unicos]
    acum = acumulados(unicos)
    if len(quadros_rs) != len(quadros_pedidos):
        div("quadros.quantidade", len(quadros_rs), len(quadros_pedidos))
    linhas_quadro = []
    ref = Referencia(tempos_neg, precos_neg, acum, fechadas, tempos_raj)
    for q, (as_of, pos) in zip(quadros_rs, quadros_pedidos):
        entregues = pos_unico[pos - 1] if pos else 0
        ref.avancar(entregues)
        if q["fluxo"]["as_of_ms"] != as_of:
            div("quadro.as_of_ms", q["fluxo"]["as_of_ms"], as_of)
        janelas_fluxo = {w["duration_ms"]: w for w in q["fluxo"]["windows"]}
        estados = {}
        for k, j in enumerate(q["janelas"]):
            w = janelas_fluxo[j["duration_ms"]]
            limiar, amostras = ref.limiar(k), len(ref.fifo[k])
            if (j["limiar_pontuacao"], j["amostras_referencia"]) != (limiar, amostras):
                div("janela.referencia", [j["limiar_pontuacao"], j["amostras_referencia"]],
                    [limiar, amostras], as_of)
            v = volumes_tape(acum, tempos_neg, entregues, as_of - j["duration_ms"])
            if (w["volume"]["buy"], w["volume"]["sell"], w["volume"]["unknown"]) != (
                    v["buy"], v["sell"], v["unknown"]):
                div("janela.volume", w["volume"], v, as_of)
            c, pend = janela_python(w, fechadas, tempos_raj, as_of, entregues, tempos_neg)
            for chave, val in c.items():
                if j[chave] != val:
                    div(f"janela.{chave}", j[chave], val, as_of)
            if j["pendentes"] != pend:
                div("janela.pendentes", j["pendentes"], pend, as_of)
            score, estado, motivo = estado_python(w, c, limiar)
            if (j["pontuacao"], j["estado"], j["motivo"]) != (score, estado, motivo):
                div("janela.estado", [j["pontuacao"], j["estado"], j["motivo"]],
                    [score, estado, motivo], as_of)
            estados[j["duration_ms"]] = (estado, score, w["move_ticks"], limiar)
        curta, longa = estados[PARAMS["trend_windows_ms"][0]], estados[PARAMS["trend_windows_ms"][1]]
        conf = longa[0] in ("alta", "baixa") and curta[0] == longa[0]
        t = q["tendencia"]
        if (t["estado"], t["confirmada"]) != (longa[0], conf):
            div("tendencia", [t["estado"], t["confirmada"]], [longa[0], conf], as_of)
        linhas_quadro.append({"as_of_ms": as_of, "tendencia": t["estado"],
                              "confirmada": t["confirmada"], "motivo": t["motivo"],
                              "curta": curta[0], "pontuacao_longa": longa[1],
                              "pontuacao_curta": curta[1],
                              "desloc_longa": longa[2], "desloc_curta": curta[2],
                              "limiar_longa": longa[3]})

    # ---- descrição: o que o preço fez depois (mesma amostra, sem otimizar nada)
    for lq in linhas_quadro:
        agora = preco_em(tempos_neg, precos_neg, lq["as_of_ms"])
        for h in HORIZONTES_S:
            futuro = preco_em(tempos_neg, precos_neg, lq["as_of_ms"] + h * 1000)
            lq[f"depois_{h}s_ticks"] = (None if agora is None or futuro is None
                                        else (futuro - agora) // TICK)
    por_estado = {}
    for h in HORIZONTES_S:
        chave = f"depois_{h}s_ticks"
        base = [lq[chave] for lq in linhas_quadro if lq[chave] is not None]
        grupos = {"todos_os_quadros": resumo(base)}
        for e in sorted({lq["tendencia"] for lq in linhas_quadro}):
            grupos[e] = resumo([lq[chave] for lq in linhas_quadro
                                if lq["tendencia"] == e and lq[chave] is not None])
            grupos[e + "_confirmada"] = resumo([lq[chave] for lq in linhas_quadro
                                               if lq["tendencia"] == e and lq["confirmada"]
                                               and lq[chave] is not None])
        por_estado[f"{h}s"] = {k: v for k, v in grupos.items() if v["n"]}
    # ---- varredura dos dois limiares da tendência: a pontuação e o
    # deslocamento não dependem deles, então o estado de cada quadro pode ser
    # refeito sem rodar o motor de novo. Só proporções; escolher limiar pelo
    # que o preço fez depois, na mesma amostra, seria ajuste ao passado.
    varredura = []
    for min_score in (10, 15, 20, 25, 30):
        for need in (100, 200, 300, 500, 800):
            cont = {}
            for lq in linhas_quadro:
                e = estado_limiares(lq["pontuacao_longa"], lq["desloc_longa"], min_score, need)
                cont[e] = cont.get(e, 0) + 1
            total = sum(cont.values()) or 1
            varredura.append({"trend_min_score": min_score, "trend_move_ticks": need,
                              "pct": {e: round(100 * n / total, 1) for e, n in sorted(cont.items())}})
    por_tipo = {}
    sem_ref = {"compra": 0, "venda": 0}
    for b in resolvidas_py:
        if b["tipo"] == "sem_referencia":
            # primeiras rajadas do trecho, antes de haver referência de tamanho:
            # fora da tabela de tipos, só contadas
            sem_ref["compra" if b["lado"] == "buy" else "venda"] += 1
            continue
        chave = f"{b['tipo']}_{'compra' if b['lado'] == 'buy' else 'venda'}"
        fut = preco_em(tempos_neg, precos_neg, b["time_ms"] + 60_000)
        mov60 = None if fut is None else (fut - b["preco_final_micros"]) // TICK * b["dir"]
        g = por_tipo.setdefault(chave, {"rajadas": 0, "quantidade_sats": 0, "fim_horizonte": [],
                                        "a_favor_60s": []})
        g["rajadas"] += 1
        g["quantidade_sats"] += b["quantidade"]
        g["fim_horizonte"].append(b["resultado"]["movimento_final_ticks"])
        if mov60 is not None:
            g["a_favor_60s"].append(mov60)
    for g in por_tipo.values():
        g["fim_horizonte"] = resumo(g["fim_horizonte"])
        g["a_favor_60s"] = resumo(g["a_favor_60s"])

    veredito = "PASS" if not divergencias else "FAIL"
    if motivo_corte and veredito == "PASS":
        veredito = "PASS_COM_NOTAS"
    hora = lambda ms: datetime.fromtimestamp(ms / 1000, timezone.utc).strftime("%Y-%m-%d %H:%M:%S")
    rel = {
        "veredito": veredito,
        "fonte": str(a.baixar or a.zip or a.raw or a.fita),
        "trecho_utc": [hora(unicos[0]["t"]), hora(unicos[-1]["t"])],
        "negocios": len(unicos),
        "duplicatas_exatas": len(neg) - len(unicos),
        "corte": motivo_corte,
        "quarentena": quarentena[:20],
        "volume_sats": {lado: sum(n["q"] for n in unicos if n["s"] == lado)
                        for lado in ("buy", "sell", "unknown")},
        "rajadas_fechadas": len(fechadas),
        "rajadas_com_desfecho": len(resolvidas_py),
        "quadros": len(quadros_rs),
        "params": PARAMS,
        "rules": RULES,
        "divergencias": divergencias,
        "estados_contagem": {e: sum(lq["tendencia"] == e for lq in linhas_quadro)
                             for e in sorted({lq["tendencia"] for lq in linhas_quadro})},
        # De que regra vem o indefinido (parado, esparso, aquecendo...): não
        # depende dos limiares da tendência, só da fita e das regras do fluxo.
        "indefinido_por_motivo": {m: sum(lq["tendencia"] == "indefinido" and lq["motivo"] == m
                                         for lq in linhas_quadro)
                                  for m in sorted({lq["motivo"] for lq in linhas_quadro
                                                   if lq["tendencia"] == "indefinido"})},
        "limiar_relativo_longa": resumo([lq["limiar_longa"] for lq in linhas_quadro]),
        "depois_de_cada_estado": por_estado,
        "depois_de_cada_tipo": dict(sorted(por_tipo.items())),
        "sem_referencia_fora_da_tabela": sem_ref,
        "varredura_limiares_tendencia": varredura,
        "aviso": ("Descrição do passado desta amostra. Quadros a cada "
                  f"{a.passo_s} s se sobrepõem nos horizontes de 60 s e 300 s, então "
                  "não são observações independentes. Não é previsão nem recomendação; "
                  "cripto não valida WIN ou WDO."),
    }
    (pasta / "relatorio.json").write_text(json.dumps(rel, ensure_ascii=False, indent=1), "utf-8")
    with open(pasta / "quadros.jsonl", "w", encoding="utf-8") as f:
        for lq in linhas_quadro:
            f.write(json.dumps(lq) + "\n")
    (pasta / "relatorio.md").write_text(markdown(rel), "utf-8")
    print(f"{veredito}: {len(unicos)} negócios, {len(fechadas)} rajadas, "
          f"{len(quadros_rs)} quadros, {len(divergencias)} divergências -> {pasta}")
    return 0 if veredito != "FAIL" else 1


def markdown(rel) -> str:
    L = [f"# Leitura de agressão BTCUSDT: {rel['veredito']}", "",
         f"Trecho UTC {rel['trecho_utc'][0]} a {rel['trecho_utc'][1]}, "
         f"{rel['negocios']} negócios, {rel['rajadas_fechadas']} rajadas, "
         f"{rel['quadros']} quadros, {len(rel['divergencias'])} divergências.", ""]
    if rel["corte"]:
        L += [f"Fita cortada: {rel['corte']}.", ""]
    cont = rel.get("estados_contagem") or {}
    tot = sum(cont.values()) or 1
    L += ["## Estados com a pontuação relativa ao dia", "",
          "| estado | quadros | % |", "|---|---:|---:|"]
    for e, n in cont.items():
        L.append(f"| {e} | {n} | {round(100 * n / tot, 1)} |")
    ind = rel.get("indefinido_por_motivo") or {}
    if ind:
        L += ["", "Indefinido por motivo: " + ", ".join(
            f"{m} {round(100 * n / tot, 1)}%" for m, n in ind.items()) + "."]
    lim = rel.get("limiar_relativo_longa") or {}
    if lim.get("n"):
        L += ["", f"Limiar de lateral da janela longa: média {lim['media_ticks']}, "
              f"mediana {lim['mediana_ticks']} (pontos de pontuação)."]
    L += [""]
    L += [rel["aviso"], "", "## Estado da tendência (janela longa) e o preço depois", ""]
    for h, grupos in rel["depois_de_cada_estado"].items():
        L += [f"### Depois de {h}", "", "| estado | quadros | média (passos) | mediana | subiu % | caiu % |",
              "|---|---:|---:|---:|---:|---:|"]
        for e, r in grupos.items():
            L.append(f"| {e} | {r['n']} | {r['media_ticks']} | {r['mediana_ticks']} | "
                     f"{r['pct_subiu']} | {r['pct_caiu']} |")
        L.append("")
    L += ["## Tipos de agressão", "",
          "Movimento a favor da agressão (passos de 0,01 USDT).", "",
          "| tipo | rajadas | média no horizonte | média a favor em 60 s | a favor em 60 s % |",
          "|---|---:|---:|---:|---:|"]
    for t, g in rel["depois_de_cada_tipo"].items():
        f60 = g["a_favor_60s"]
        L.append(f"| {t} | {g['rajadas']} | {g['fim_horizonte'].get('media_ticks')} | "
                 f"{f60.get('media_ticks')} | {f60.get('pct_subiu')} |")
    sr = rel.get("sem_referencia_fora_da_tabela") or {}
    if sum(sr.values()):
        L += ["", f"Fora da tabela: {sr['compra']} rajadas de compra e {sr['venda']} de venda "
              "sem referência de tamanho (início do trecho, antes de 200 rajadas)."]
    estados = ["lateral", "alta", "baixa", "compra_sem_avanco", "venda_sem_avanco",
               "compra_contra_queda", "venda_contra_alta", "indefinido"]
    L += ["", "## Varredura dos limiares da tendência (janela longa)", "",
          "Proporção dos quadros em cada estado. Só descreve a amostra: escolha o limiar "
          "pela proporção e confira em outro dia, não pelo que o preço fez depois.", "",
          "| pontuação mín. | deslocamento mín. (passos) | " + " | ".join(estados) + " |",
          "|---:|---:|" + "---:|" * len(estados)]
    for v in rel.get("varredura_limiares_tendencia", []):
        L.append(f"| {v['trend_min_score']} | {v['trend_move_ticks']} | "
                 + " | ".join(str(v["pct"].get(e, 0)) for e in estados) + " |")
    return "\n".join(L) + "\n"


if __name__ == "__main__":
    sys.exit(main())
