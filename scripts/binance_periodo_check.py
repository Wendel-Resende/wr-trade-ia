"""Conferência INDEPENDENTE do agregado por período (1 s/5 s/15 s/1 min).

Caminho independente em Python puro, a partir da fita gravada, para cada
período: candles OHLCV, volume, saldo por intervalo e o footprint POR
PREÇO E POR VELA (células, não só totais). Compara com o motor Rust
(`wt-mesa verificar --periodo P`) e, na fase de pausa, com o estado
gravado por `wt-mesa pausa-passos` (pausa intermediária, troca de
período pelo comando e retomada): mesmo ponto de inserção (negócios
executados pela recepção local), sem futuro, sem duplicidade (reenvio
exato conta uma vez), desconhecido separado, vela aberta explícita.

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
sys.path.insert(0, str(AQUI))
import binance_footprint_check as fpc  # regras oficiais de negócio/normalização

EXE = RAIZ / "target" / "debug" / "wt-mesa.exe"
PERIODOS = [1000, 5000, 15000, 60000]
EVID = RAIZ / "data" / "binance" / "mesa-evidencia"


def agregar_1s(linhas):
    """Buckets de 1 s (recepção local) com OHLC, volumes e células por
    preço; reenvio exato (mesmo t) conta uma única vez."""
    vistos = set()
    velas: dict[int, dict] = {}
    for v in linhas:
        if v.get("tipo") != "trade":
            continue
        reg = fpc.linha_negocio(v)
        if reg is None:
            continue
        t, preco, qtd, agressor, recep, _m = reg
        if t in vistos:
            continue
        vistos.add(t)
        b = recep // 1000
        d = velas.setdefault(b, {"o": preco, "h": preco, "l": preco, "c": preco,
                                 "vol": 0, "buy": 0, "sell": 0, "unk": 0,
                                 "n": 0, "cel": {}})
        d["h"] = max(d["h"], preco)
        d["l"] = min(d["l"], preco)
        d["c"] = preco
        d["vol"] += qtd
        d["n"] += 1
        campo = {"buy": "buy", "sell": "sell", "unknown": "unk"}[agressor]
        d[campo] += qtd
        cel = d["cel"].setdefault(preco, [0, 0, 0])
        cel[{"buy": 0, "sell": 1, "unk": 2}[campo]] += qtd
    return velas


def fundir(velas1s, periodo):
    """Funde buckets de 1 s pelo período (ordem de recepção), como o motor."""
    out: dict[int, dict] = {}
    for b in sorted(velas1s):
        d = velas1s[b]
        bp = (b * 1000) // periodo
        o = out.setdefault(bp, {"o": d["o"], "h": d["h"], "l": d["l"],
                                "c": d["c"], "vol": 0, "buy": 0, "sell": 0,
                                "unk": 0, "n": 0, "cel": {}})
        o["h"] = max(o["h"], d["h"])
        o["l"] = min(o["l"], d["l"])
        o["c"] = d["c"]
        o["vol"] += d["vol"]
        o["buy"] += d["buy"]
        o["sell"] += d["sell"]
        o["unk"] += d["unk"]
        o["n"] += d["n"]
        for p, cel in d["cel"].items():
            c = o["cel"].setdefault(p, [0, 0, 0])
            for i in range(3):
                c[i] += cel[i]
    return out


def conf_candle(falhas, rot, esper, got, periodo):
    campos = [("o_micros", esper["o"]), ("h_micros", esper["h"]),
              ("l_micros", esper["l"]), ("c_micros", esper["c"]),
              ("vol_sats", esper["vol"]), ("vol_buy_sats", esper["buy"]),
              ("vol_sell_sats", esper["sell"]),
              ("liq_sats", esper["buy"] - esper["sell"]), ("n", esper["n"])]
    for nome, esp in campos:
        if int(got.get(nome, -1)) != int(esp):
            falhas.append(f"{rot}: {nome} motor {got.get(nome)} != {esp}")


def conf_foot_celulas(falhas, rot, esper, velas_motor, periodo, instante):
    """Células por preço e vela + parcial/aberta, como o motor."""
    velas_motor = {int(v["ini_ms"]) // periodo: v for v in velas_motor}
    if set(esper) != set(velas_motor):
        falhas.append(f"{rot}: buckets {sorted(velas_motor)} != {sorted(esper)}")
        return
    for bp, d in esper.items():
        vm = velas_motor[bp]
        for nome, esp in [("buy", d["buy"]), ("sell", d["sell"]),
                          ("unk", d["unk"]), ("n", d["n"])]:
            if int(vm.get(nome, -1)) != int(esp):
                falhas.append(f"{rot} vela {bp}: {nome} motor {vm.get(nome)} != {esp}")
        parcial = instante is None or (bp + 1) * periodo > instante
        if bool(vm.get("parcial", True)) != parcial:
            falhas.append(f"{rot} vela {bp}: parcial motor {vm.get('parcial')} != {parcial}")
        cells = {int(r["preco_micros"]): r for r in vm.get("rows") or []}
        if set(cells) != set(d["cel"]):
            falhas.append(f"{rot} vela {bp}: preços {sorted(cells)[:4]}… != "
                          f"{sorted(d['cel'])[:4]}…")
            continue
        for p, cel in d["cel"].items():
            r = cells[p]
            for i, nome in enumerate(("buy", "sell", "unk")):
                if int(r.get(nome, -1)) != int(cel[i]):
                    falhas.append(f"{rot} vela {bp} preço {p}: {nome} "
                                  f"motor {r.get(nome)} != {cel[i]}")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--pasta", default=str(
        RAIZ / "data" / "binance" / "livro-20261212T151902Z"))
    ap.add_argument("--passos", type=int, default=500)
    ap.add_argument("--passos2", type=int, default=400)
    args = ap.parse_args()
    pasta = Path(args.pasta)
    fita = [json.loads(l) for l in
            (pasta / "fita-raw.jsonl").read_text(encoding="utf-8").splitlines()
            if l.strip()]
    falhas = []

    # ---- fase 1: verificar --periodo, células por preço e vela ----
    for periodo in PERIODOS:
        r = subprocess.run([str(EXE), "verificar", "--pasta", str(pasta),
                            "--periodo", str(periodo)],
                           capture_output=True, text=True)
        if r.returncode != 0:
            falhas.append(f"período {periodo}: verificar falhou: {r.stderr[:200]}")
            continue
        out = json.loads(r.stdout)
        instante = max((v.get("received_local_ms", 0) for v in fita
                        if isinstance(v.get("received_local_ms"), int)),
                       default=None)
        esper = fundir(agregar_1s(fita), periodo)
        got = {int(c["b"]): c for c in out["agregado"]["candles"]}
        if set(got) != set(esper):
            falhas.append(f"período {periodo}: buckets {sorted(got)} != "
                          f"{sorted(esper)}")
            continue
        for b, e in esper.items():
            conf_candle(falhas, f"período {periodo} bucket {b}", e, got[b], periodo)
        foot = out["agregado"]["foot"]
        tot = {"buy": sum(d["buy"] for d in esper.values()),
               "sell": sum(d["sell"] for d in esper.values()),
               "unk": sum(d["unk"] for d in esper.values())}
        for nome, esp in (("total_compra_sats", tot["buy"]),
                          ("total_venda_sats", tot["sell"]),
                          ("total_desconhecido_sats", tot["unk"])):
            if int(foot[nome]) != int(esp):
                falhas.append(f"período {periodo}: {nome} {foot[nome]} != {esp}")
        conf_foot_celulas(falhas, f"período {periodo}", esper,
                          foot.get("velas") or [], periodo, instante)
        print(f"período {periodo} ms: {len(esper)} velas conferidas "
              f"(OHLCV, saldo, células footprint por preço) — OK")

    # ---- fase 2: comandos REAIS de pausa, período e retomada ----
    # nomes por execução: nunca sobrescreve JSON de outras rodadas
    import time as _t
    ts = int(_t.time())
    EVID.mkdir(parents=True, exist_ok=True)
    a_antes = EVID / f"pausa-passos-r13-{ts}-antes.json"
    a_depois = EVID / f"pausa-passos-r13-{ts}-depois.json"
    a_ret = EVID / f"pausa-passos-r13-{ts}-retomada.json"
    r = subprocess.run([str(EXE), "pausa-passos", "--pasta", str(pasta),
                        "--passos", str(args.passos), "--periodo", "5000",
                        "--saida-antes", str(a_antes),
                        "--saida-depois", str(a_depois),
                        "--passos2", str(args.passos2), "--periodo2", "60000",
                        "--saida-retomada", str(a_ret)],
                       capture_output=True, text=True)
    if r.returncode != 0:
        falhas.append(f"pausa-passos falhou: {r.stderr[:300]}")
    else:
        def conf_est(e, periodo, rot):
            if int(e["metricas"]["periodo_ms"]) != periodo:
                falhas.append(f"{rot}: metricas.periodo_ms "
                              f"{e['metricas']['periodo_ms']} != {periodo}")
            pos = int(e["progresso"]["processado"])
            prefixo = fita[:pos]
            instante = max((v.get("received_local_ms", 0) for v in prefixo
                            if isinstance(v.get("received_local_ms"), int)),
                           default=None)
            esper = fundir(agregar_1s(prefixo), periodo)
            got = {int(c["ini_ms"]) // periodo: c
                   for c in e["metricas"]["velas"]}
            if set(got) != set(esper):
                falhas.append(f"{rot}: velas {sorted(got)} != {sorted(esper)}")
            else:
                for b, d in esper.items():
                    conf_candle(falhas, f"{rot} bucket {b}", d, got[b], periodo)
            fp = e["footprint"]
            esper12 = dict(sorted(esper.items())[-12:])
            conf_foot_celulas(falhas, f"{rot} footprint", esper12,
                              fp.get("velas") or [], periodo, instante)
            aberta = fp.get("aberta_ms")
            parciais = [bp for bp in esper12
                        if instante is None or (bp + 1) * periodo > instante]
            esp_aberta = max(parciais) * periodo if parciais else None
            if aberta != esp_aberta:
                falhas.append(f"{rot}: aberta_ms motor {aberta} != {esp_aberta}")
            return pos
        ea = json.loads(a_antes.read_text(encoding="utf-8"))
        eb = json.loads(a_depois.read_text(encoding="utf-8"))
        pa = conf_est(ea, 1000, "antes")
        pb = conf_est(eb, 5000, "depois")
        # mesmo ponto, período trocado: invariantes da sessão iguais
        if pa != pb:
            falhas.append(f"antes/depois mudaram o ponto: {pa} != {pb}")
        for k in ("vwap_micros", "n_contados"):
            if ea["metricas"].get(k) != eb["metricas"].get(k):
                falhas.append(f"antes/depois divergem em {k}: "
                              f"{ea['metricas'].get(k)} != {eb['metricas'].get(k)}")
        for k in ("total_compra_sats", "total_venda_sats",
                  "total_desconhecido_sats", "negocios"):
            if ea["footprint"].get(k) != eb["footprint"].get(k):
                falhas.append(f"antes/depois divergem em footprint.{k}")
        er = json.loads(a_ret.read_text(encoding="utf-8"))
        pr = conf_est(er, 60000, "retomada")
        if pr <= pb:
            falhas.append(f"retomada não avançou: pos {pr} <= {pb}")
        print(f"pausa-passos r13: antes pos {pa} (1 s), depois pos {pb} "
              f"(5 s, invariantes da sessão iguais), retomada pos {pr} "
              f"(1 min, avanço confirmado) — OK")

    if falhas:
        for f in falhas[:12]:
            print("DIVERGÊNCIA:", f)
        return 1
    print("agregado por período idêntico ao cálculo independente nos "
          f"{len(PERIODOS)} períodos e na pausa/troca/retomada (executado; "
          "sem futuro, sem duplicidade, células por preço conferidas)")
    return 0


if __name__ == "__main__":
    sys.exit(main())