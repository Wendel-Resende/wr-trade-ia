#!/usr/bin/env python3
"""Reconciliação independente do Footprint (volume executado por preço
dentro da vela de 1 s).

Caminho independente: lê a fita gravada e recompute, em Python puro, o
footprint com as regras oficiais documentadas (agressor pela marca `m`,
preço em milionésimos de USDT na grade do tick, quantidade em satoshi,
bucket pela recepção local div 1000, reenvio equivalente conta uma vez).
Depois compara com o footprint que o motor Rust emite (`wt-mesa verificar`):
totais da sessão, totais por vela e células por preço.

Sem credencial, sem conta, sem ordem, sem sinal: só dados gravados (ou
gravados publicamente) em D:.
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
MESA = RAIZ / "target" / "debug" / "wt-mesa.exe"
TICK_MICROS = 10_000
PERIODO_MS = 1000


def parse_1e8(texto: str):
    """Decimal exato em unidades de 1e-8 (satoshi / milionésimo/100)."""
    try:
        v = Decimal(texto) * 10**8
    except Exception:
        return None
    if v != v.to_integral_value():
        return None
    return int(v)


def linha_negocio(v: dict):
    """Normaliza um trade da fita com as regras oficiais; devolve
    (t, preco_micros, qtd_sats, agressor, recep) ou None se inválido."""
    raw = v.get("raw")
    if isinstance(raw, str):
        try:
            raw = json.loads(raw)
        except Exception:
            raw = {}
    if not isinstance(raw, dict):
        return None
    t = raw.get("t")
    p = raw.get("p")
    q = raw.get("q")
    m = raw.get("m")
    if not isinstance(t, int) or not isinstance(p, str) or not isinstance(q, str):
        return None
    vp, vq = parse_1e8(p), parse_1e8(q)
    if vp is None or vp <= 0 or vp % 100 != 0:
        return None
    preco = vp // 100
    if preco % TICK_MICROS != 0:
        return None
    if vq is None or vq <= 0:
        return None
    agressor = "sell" if m is True else ("buy" if m is False else "unknown")
    recep = v.get("received_local_ms")
    if not isinstance(recep, int):
        return None
    return t, preco, vq, agressor, recep, m


def recomputar(pasta: Path):
    fita = pasta / "fita-raw.jsonl"
    velas: dict[int, dict] = {}
    tot = {"buy": 0, "sell": 0, "unk": 0}
    n = 0
    vistos: dict[int, tuple] = {}
    invalidas = 0
    conflitos = 0
    for linha in fita.read_text(encoding="utf-8").splitlines():
        if not linha.strip():
            continue
        v = json.loads(linha)
        if v.get("tipo") != "trade":
            continue
        reg = linha_negocio(v)
        if reg is None:
            invalidas += 1
            continue
        t, preco, qtd, agressor, recep, m = reg
        norm = (preco, qtd, m)
        if t in vistos:
            if vistos[t] != norm:
                conflitos += 1
            continue  # reenvio equivalente: conta uma vez
        vistos[t] = norm
        b = recep // PERIODO_MS
        fv = velas.setdefault(b, {"buy": 0, "sell": 0, "unk": 0, "n": 0,
                                  "por_preco": {}})
        cell = fv["por_preco"].setdefault(preco, {"buy": 0, "sell": 0, "unk": 0})
        campo = {"buy": "buy", "sell": "sell", "unknown": "unk"}[agressor]
        cell[campo] += qtd
        fv[campo] += qtd
        fv["n"] += 1
        tot[campo] += qtd
        n += 1
    return {"velas": velas, "tot": tot, "n": n, "invalidas": invalidas,
            "conflitos": conflitos}


def rodar_verificar(pasta: Path) -> dict:
    out = subprocess.run([str(MESA), "verificar", "--pasta", str(pasta)],
                         capture_output=True, timeout=120)
    if out.returncode != 0:
        print("verificar falhou:", out.stdout.decode()[:400],
              out.stderr.decode()[:400])
        sys.exit(1)
    return json.loads(out.stdout.decode("utf-8", "replace").splitlines()[-1])


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--pasta",
                    default=str(RAIZ / "data" / "binance"
                                / "livro-20261212T151902Z"))
    args = ap.parse_args()
    pasta = Path(args.pasta)
    if not (pasta / "fita-raw.jsonl").exists():
        print("fita não encontrada:", pasta)
        return 1
    calc = recomputar(pasta)
    ver = rodar_verificar(pasta)
    fp = ver.get("footprint") or {}
    diffs: list[str] = []

    def cmp(campo: str, a, b):
        if a != b:
            diffs.append(f"{campo}: independente {a!r} vs motor {b!r}")

    def int_ou(x):
        return None if x is None else int(x)

    cmp("total_compra_sats", calc["tot"]["buy"],
        int_ou(fp.get("total_compra_sats")))
    cmp("total_venda_sats", calc["tot"]["sell"],
        int_ou(fp.get("total_venda_sats")))
    cmp("total_desconhecido_sats", calc["tot"]["unk"],
        int_ou(fp.get("total_desconhecido_sats")))
    cmp("negocios", calc["n"], fp.get("negocios"))
    cmp("periodo_ms", PERIODO_MS, fp.get("periodo_ms"))

    velas_motor = {int(v["ini_ms"]) // PERIODO_MS: v
                   for v in fp.get("velas") or []}
    if set(calc["velas"]) != set(velas_motor):
        diffs.append(f"velas: {sorted(calc['velas'])} vs "
                     f"{sorted(velas_motor)}")
    for b, fv in calc["velas"].items():
        vm = velas_motor.get(b)
        if vm is None:
            continue
        cmp(f"vela {b} buy", fv["buy"], int_ou(vm.get("buy")))
        cmp(f"vela {b} sell", fv["sell"], int_ou(vm.get("sell")))
        cmp(f"vela {b} unk", fv["unk"], int_ou(vm.get("unk")))
        cmp(f"vela {b} n", fv["n"], vm.get("n"))
        cells = {int(r["preco_micros"]): r for r in vm.get("rows") or []}
        if set(fv["por_preco"]) != set(cells):
            diffs.append(f"vela {b}: preços {sorted(fv['por_preco'])[:5]}…"
                         f" vs {sorted(cells)[:5]}…")
            continue
        for p, cell in fv["por_preco"].items():
            r = cells[p]
            cmp(f"vela {b} preço {p} buy", cell["buy"], int_ou(r.get("buy")))
            cmp(f"vela {b} preço {p} sell", cell["sell"], int_ou(r.get("sell")))
            cmp(f"vela {b} preço {p} unk", cell["unk"], int_ou(r.get("unk")))

    print(f"footprint independente: {calc['n']} negócios, "
          f"compra {calc['tot']['buy']} sats, venda {calc['tot']['sell']} sats, "
          f"desconhecido {calc['tot']['unk']} sats em {len(calc['velas'])} velas; "
          f"inválidas {calc['invalidas']}, conflitos {calc['conflitos']}")
    if diffs:
        for d in diffs[:15]:
            print("DIVERGÊNCIA:", d)
        return 1
    print("footprint: independente × motor idênticos por preço, vela e sessão "
          "(executado; sem ordens em repouso, sem duplicidade, sem futuro)")
    return 0


if __name__ == "__main__":
    sys.exit(main())