"""Conferência INDEPENDENTE do agregado por período (1 s/5 s/15 s/1 min).

Recomputa em Python puro, a partir da fita gravada, os candles OHLCV, o
volume, o saldo por intervalo e os totais do footprint para cada período,
e compara com a saída do motor (`wt-mesa verificar --periodo P`): mesmo
ponto de inserção (negócios executados pela recepção local), sem futuro,
sem duplicidade (reenvio exato fora), desconhecido separado.

Uso: python scripts/binance_periodo_check.py [--pasta DIR]
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
from decimal import Decimal
from pathlib import Path

AQUI = Path(__file__).resolve().parent
RAIZ = AQUI.parent
EXE = RAIZ / "target" / "debug" / "wt-mesa.exe"
PERIODOS = [1000, 5000, 15000, 60000]


def parse_1e8(texto):
    return int(Decimal(texto) * 10**8)


def linha_negocio(v):
    raw = v.get("raw") or {}
    t, p, q = raw.get("t"), raw.get("p"), raw.get("q")
    if t is None or p is None or q is None:
        return None
    m = raw.get("m")
    lado = None if m is None else ("sell" if m else "buy")
    return t, p, q, m, lado


def agregado(fita, periodo):
    """Candles e totais do footprint pelo período, pela ordem da fita."""
    vistos = set()
    buckets: dict[int, dict] = {}
    ordem: list[int] = []
    tot_c = tot_v = tot_u = 0
    for v in fita:
        if v.get("tipo") != "trade":
            continue
        ln = linha_negocio(v)
        if ln is None:
            continue
        t, p, q, m, lado = ln
        chave = (t, str(p), str(q), m)
        if chave in vistos:
            continue  # reenvio exato: uma única vez
        vistos.add(chave)
        hora = v.get("received_local_ms")
        if hora is None:
            continue
        b1 = int(hora) // 1000
        bp = (b1 * 1000) // periodo
        if bp not in buckets:
            buckets[bp] = {"o": None, "h": None, "l": None, "c": None,
                           "vol": 0, "buy": 0, "sell": 0, "unk": 0, "n": 0}
            ordem.append(bp)
        d = buckets[bp]
        pm = int(Decimal(str(p)) * 10**6)
        qts = parse_1e8(str(q))
        if d["o"] is None:
            d["o"] = d["h"] = d["l"] = d["c"] = pm
        else:
            d["h"] = max(d["h"], pm)
            d["l"] = min(d["l"], pm)
            d["c"] = pm
        d["vol"] += qts
        d["n"] += 1
        if lado == "buy":
            d["buy"] += qts
            tot_c += qts
        elif lado == "sell":
            d["sell"] += qts
            tot_v += qts
        else:
            d["unk"] += qts
            tot_u += qts
    return {b: buckets[b] for b in sorted(ordem)}, tot_c, tot_v, tot_u


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--pasta", default=str(
        RAIZ / "data" / "binance" / "livro-20261212T151902Z"))
    args = ap.parse_args()
    pasta = Path(args.pasta)
    fita = [json.loads(l) for l in
            (pasta / "fita-raw.jsonl").read_text(encoding="utf-8").splitlines()
            if l.strip()]
    falhas = []
    for periodo in PERIODOS:
        cmd = [str(EXE), "verificar", "--pasta", str(pasta),
               "--periodo", str(periodo)]
        r = subprocess.run(cmd, capture_output=True, text=True)
        if r.returncode != 0:
            falhas.append(f"período {periodo}: verificar falhou: {r.stderr[:200]}")
            continue
        out = json.loads(r.stdout)
        esper, tc, tv, tu = agregado(fita, periodo)
        got = {int(c["b"]): c for c in out["agregado"]["candles"]}
        if set(got) != set(esper):
            falhas.append(f"período {periodo}: buckets {sorted(got)} != {sorted(esper)}")
            continue
        for b, e in esper.items():
            g = got[b]
            campos = [("o_micros", e["o"]), ("h_micros", e["h"]),
                      ("l_micros", e["l"]), ("c_micros", e["c"]),
                      ("vol_sats", e["vol"]), ("vol_buy_sats", e["buy"]),
                      ("vol_sell_sats", e["sell"]),
                      ("liq_sats", e["buy"] - e["sell"]), ("n", e["n"])]
            for nome, esp in campos:
                if int(g[nome]) != int(esp):
                    falhas.append(f"período {periodo} bucket {b}: {nome} "
                                  f"{g[nome]} != {esp}")
        foot = out["agregado"]["foot"]
        if (int(foot["total_compra_sats"]) != tc
                or int(foot["total_venda_sats"]) != tv
                or int(foot["total_desconhecido_sats"]) != tu):
            falhas.append(f"período {periodo}: totais footprint "
                          f"{foot['total_compra_sats']}/{foot['total_venda_sats']}/"
                          f"{foot['total_desconhecido_sats']} != {tc}/{tv}/{tu}")
        print(f"período {periodo} ms: {len(esper)} velas conferidas "
              f"(OHLCV, saldo, footprint) — OK")
    if falhas:
        for f in falhas[:10]:
            print("DIVERGÊNCIA:", f)
        return 1
    print("agregado por período idêntico ao cálculo independente nos "
          f"{len(PERIODOS)} períodos (executado; sem futuro, sem duplicidade)")
    return 0


if __name__ == "__main__":
    sys.exit(main())