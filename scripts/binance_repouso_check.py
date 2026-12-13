#!/usr/bin/env python3
"""Verificação independente do footprint de ordens em repouso (r15).

NÃO confia na saída do Rust: reconstrói o livro pela simulação independente
(decimal.Decimal, mesmo procedimento oficial de binance_livro_check) e gera
o repouso ESPERADO por vela de 1 s: o estado do livro na última atualização
EFETIVAMENTE aplicada (mudança de update id) dentro de cada bucket, pela
recepção local da linha. Só com livro válido; velas sem aplicação ausentes.

Exige do `wt-mesa verificar` exatamente a mesma grade nos dois blocos
(`repouso` no período de verificação e `repouso_1s`): mesmas velas, mesmo
`as_of_ms`, mesmo `update_id`, mesmos níveis (top 60 por lado), mesmas somas
de compra/venda em sats. Omissão, duplicação ou adulteração é FAIL.

Uso (PowerShell, na raiz do projeto):
    python scripts/binance_repouso_check.py \
        --raw data/binance/livro-<sessao>/fita-raw.jsonl \
        --verificar data/binance/mesa-evidencia/r15-verificar-<sessao>.json \
        [--periodo 1000]

Gera `verificacao-repouso.json` na pasta da gravação.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(BASE / "scripts"))
from binance_livro_check import Simulacao  # noqa: E402

REPOUSO_NIVEIS = 60


def hora_linha(v: dict):
    for campo in ("received_local_ms", "em_ms", "recebido_ms", "ate_ms"):
        x = v.get(campo)
        if isinstance(x, (int, float)):
            return int(x)
    return None


def simular_repouso(linhas: list[dict]) -> dict[int, dict]:
    """Repouso esperado por bucket de 1 s, pela simulação independente."""
    sim = Simulacao(quadros_every=10**9, profundidade=REPOUSO_NIVEIS)
    repouso: dict[int, dict] = {}
    for n, v in enumerate(linhas):
        antes = sim.livro.id_livro
        sim.alimentar(n + 1, v)
        tipo = v.get("tipo")
        if tipo in ("snapshot", "depth") and sim.livro.id_livro != antes:
            h = sim._hora_linha(v)
            if h is None or sim.livro.estado != "valido":
                continue
            b = h // 1000
            bids = sorted(sim.livro.bids.items(), key=lambda kv: -kv[0])[:REPOUSO_NIVEIS]
            asks = sorted(sim.livro.asks.items(), key=lambda kv: kv[0])[:REPOUSO_NIVEIS]
            por: dict[int, list[int]] = {}
            for p, q in bids:
                por[p] = [q, 0]
            for p, q in asks:
                por.setdefault(p, [0, 0])[1] += q
            repouso[b] = {
                "por_preco": por,
                "as_of_ms": h,
                "update_id": sim.livro.id_livro,
            }
    return repouso


def fundir_por_periodo(repouso: dict[int, dict], periodo: int) -> list[tuple[int, dict]]:
    """Mesma fusão do Rust: cada bucket de exibição traz o ÚLTIMO estado
    registrado dentro dele (ordem em repouso persiste; não soma)."""
    out: list[tuple[int, dict]] = []
    for b in sorted(repouso):
        bucket = (b * 1000) // periodo
        if out and out[-1][0] == bucket:
            out[-1] = (bucket, repouso[b])
        else:
            out.append((bucket, repouso[b]))
    return out


def comparar(bloco_rust: dict, esperado: list[tuple[int, dict]], rotulo: str) -> list[str]:
    falhas: list[str] = []
    velas = bloco_rust.get("velas", [])
    if len(velas) != len(esperado):
        falhas.append(f"{rotulo}: velas Rust={len(velas)} esperado={len(esperado)}")
        return falhas
    for (b, r), vr in zip(esperado, velas):
        if vr.get("ini_ms") != b * 1000:
            falhas.append(f"{rotulo} vela {b * 1000}: ini_ms {vr.get('ini_ms')}")
        if vr.get("as_of_ms") != r["as_of_ms"]:
            falhas.append(f"{rotulo} vela {b * 1000}: as_of {vr.get('as_of_ms')} != {r['as_of_ms']}")
        if vr.get("update_id") != r["update_id"]:
            falhas.append(f"{rotulo} vela {b * 1000}: update_id {vr.get('update_id')} != {r['update_id']}")
        por = r["por_preco"]
        soma_bid = sum(v[0] for v in por.values())
        soma_ask = sum(v[1] for v in por.values())
        if vr.get("soma_compra_sats") != str(soma_bid):
            falhas.append(f"{rotulo} vela {b * 1000}: soma_compra {vr.get('soma_compra_sats')} != {soma_bid}")
        if vr.get("soma_venda_sats") != str(soma_ask):
            falhas.append(f"{rotulo} vela {b * 1000}: soma_venda {vr.get('soma_venda_sats')} != {soma_ask}")
        if vr.get("niveis") != len(por):
            falhas.append(f"{rotulo} vela {b * 1000}: niveis {vr.get('niveis')} != {len(por)}")
        rows = {row["preco_micros"]: row for row in vr.get("rows", [])}
        if len(rows) != len(por):
            falhas.append(f"{rotulo} vela {b * 1000}: linhas {len(rows)} != {len(por)}")
            continue
        for p, (bid, ask) in por.items():
            row = rows.get(p)
            if row is None:
                falhas.append(f"{rotulo} vela {b * 1000}: falta preço {p}")
                continue
            if row.get("bid_sats") != str(bid) or row.get("ask_sats") != str(ask):
                falhas.append(
                    f"{rotulo} vela {b * 1000} preço {p}: "
                    f"({row.get('bid_sats')}, {row.get('ask_sats')}) != ({bid}, {ask})")
    return falhas


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--raw", required=True, help="fita-raw.jsonl da gravação")
    ap.add_argument("--verificar", required=True,
                    help="JSON do wt-mesa verificar (com repouso e repouso_1s)")
    ap.add_argument("--periodo", type=int, default=1000)
    args = ap.parse_args()

    raw = Path(args.raw)
    linhas = [json.loads(l) for l in raw.read_text(encoding="utf-8").splitlines() if l.strip()]
    verif = json.loads(Path(args.verificar).read_text(encoding="utf-8"))
    if verif.get("bloqueado"):
        print("FAIL: sessão bloqueada no verificar:", verif.get("motivos"))
        return 1
    if verif.get("periodo_ms") != args.periodo:
        print(f"FAIL: período do verificar {verif.get('periodo_ms')} != {args.periodo}")
        return 1

    repouso = simular_repouso(linhas)
    falhas = []
    falhas += comparar(verif["repouso"], fundir_por_periodo(repouso, args.periodo),
                       f"repouso/{args.periodo}ms")
    falhas += comparar(verif["repouso_1s"], fundir_por_periodo(repouso, 1000),
                       "repouso/1s")

    saida = {
        "ok": not falhas,
        "raw": str(raw),
        "verificar": str(args.verificar),
        "periodo_ms": args.periodo,
        "velas_1s_esperadas": len(repouso),
        "falhas": falhas,
    }
    out = raw.parent / "verificacao-repouso.json"
    out.write_text(json.dumps(saida, indent=2, ensure_ascii=False), encoding="utf-8")
    print(json.dumps(saida, indent=2, ensure_ascii=False))
    return 0 if not falhas else 1


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    sys.exit(main())