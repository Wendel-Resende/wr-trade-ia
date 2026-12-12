#!/usr/bin/env python3
"""Relatório comparável vivo × replay nos MESMOS pontos processados.

Roda os dois caminhos headless da mesa sobre uma pasta de captura pública
(real, sem credencial) e grava o relatório em D: (JSON + Markdown), com:

  - linha, uid, melhores ofertas, último negócio, contagens, saldo, VWAP,
    motivos, idade (real no vivo; relógio da gravação no replay) e fila;
  - verificação de igualdade campo a campo entre os dois caminhos;
  - distinção explícita entre o que foi real (captura pública observada)
    e o que é simulado (testes controlados em scripts/binance_ao_vivo_testes.py).

Uso: python scripts/binance_ao_vivo_relatorio.py [--pasta DIR]
     [--pontos "1,250,..."]
Código 1 se algum campo divergir entre os caminhos.
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import subprocess
import sys
import time
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
MESA = BASE / "target" / "debug" / "wt-mesa.exe"
EVID = BASE / "data" / "binance" / "mesa-evidencia"


def carregar_mod(nome: str, arq: Path):
    spec = importlib.util.spec_from_file_location(nome, arq)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def rodar(*args: str) -> dict:
    proc = subprocess.run([str(MESA), *args], stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, timeout=180)
    if proc.returncode != 0:
        raise RuntimeError(f"wt-mesa {' '.join(args)} falhou: "
                           f"{proc.stderr.decode('utf-8', 'replace')[:300]}")
    return json.loads(proc.stdout.decode("utf-8", "replace").splitlines()[-1])


def btc(sats) -> str:
    return f"{sats / 1e8:+.5f}"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--pasta", default=None)
    ap.add_argument("--pontos",
                    default="1,250,500,1000,1500,2000,2500,3015,3680")
    args = ap.parse_args()
    pasta = args.pasta
    if not pasta:
        dirs = sorted((BASE / "data" / "binance").glob("ao-vivo-*"))
        if not dirs:
            print("sem pasta ao-vivo; use --pasta")
            return 1
        pasta = str(dirs[-1])
    pasta_p = Path(pasta)
    suite = carregar_mod("baot", BASE / "scripts" / "binance_ao_vivo_testes.py")
    vivo = rodar("vivo", "--pasta", pasta, "--pontos", args.pontos)
    ver = rodar("verificar", "--pasta", pasta, "--pontos", args.pontos)
    dif = suite.comparar_pontos(vivo, ver)

    EVID.mkdir(parents=True, exist_ok=True)
    base = f"relatorio-ao-vivo-replay-{pasta_p.name}"
    registro = {
        "gerado_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "pasta": pasta,
        "origem": "Binance Spot BTCUSDT ao vivo (dados públicos; sem conta, "
                  "sem sinal, sem credencial)",
        "pontos": args.pontos,
        "vivo": {k: vivo.get(k) for k in
                 ("linhas", "negocios_contados", "vwap_micros", "saldo_compra_sats",
                  "saldo_venda_sats", "invalidas", "truncamentos", "fila_final",
                  "estado_final", "pontos")},
        "replay": {"relatorio": ver.get("relatorio"), "pontos": ver.get("pontos")},
        "igualdade_campo_a_campo": dif is None,
        "divergencia": dif,
        "notas": [
            "idade_real_ms existe só no caminho vivo (relógio de parede); "
            "no replay o relógio é o da gravação",
            "captura pública REAL observada durante a execução; queda/lacuna/"
            "silêncio/conflito são SIMULADOS em scripts/binance_ao_vivo_testes.py",
            "negócio só é contado; agressor pela marca m oficial; saldo em "
            "satoshi; VWAP em milionésimos de USDT",
        ],
    }
    (EVID / f"{base}.json").write_text(
        json.dumps(registro, indent=1, ensure_ascii=False), encoding="utf-8")

    linhas_md = [
        f"# Relatório vivo × replay — {pasta_p.name}",
        "",
        f"- Gerado: {registro['gerado_utc']}",
        f"- Origem: {registro['origem']}",
        f"- Pontos processados: {args.pontos}",
        f"- Linhas: vivo {vivo.get('linhas')} / replay "
        f"{(ver.get('relatorio') or {}).get('linhas')}",
        f"- Negócios contados: vivo {vivo.get('negocios_contados')} / replay "
        f"{(ver.get('relatorio') or {}).get('trades_vistos')}",
        f"- VWAP final (micros): vivo {vivo.get('vwap_micros')}",
        f"- Igualdade campo a campo (uid, ofertas, negócio, contagens, saldo, "
        f"VWAP, motivos): **{'SIM' if dif is None else 'NÃO — ' + dif}**",
        "",
        "| ponto | uid | melhor compra | melhor venda | último negócio | contados | "
        "saldo líquido BTC | VWAP (micros) | estado | idade real (ms) | fila |",
        "|---|---|---|---|---|---|---|---|---|---|---|",
    ]
    for pa, pb in zip(vivo.get("pontos") or [], ver.get("pontos") or []):
        un = pa.get("ultimo_negocio") or {}
        linhas_md.append(
            f"| {pa.get('ponto')} | {pa.get('uid')} | {pa.get('melhor_compra')} | "
            f"{pa.get('melhor_venda')} | {un.get('preco_micros')}×{un.get('qtd_sats')} "
            f"{un.get('agressor')} | {pa.get('n_contados')} | "
            f"{btc(pa.get('saldo_liquido_sats', 0))} | {pa.get('vwap_micros')} | "
            f"{(pa.get('estado_exibido') or '')[:40]} | "
            f"{pa.get('idade_real_ms')} (replay: {pb.get('idade_real_ms')}) | "
            f"{pa.get('fila')} |")
    linhas_md += [
        "",
        "## Real vs simulado",
        "- REAL: esta pasta é uma captura pública real da Binance Spot "
        "(dados públicos, sem credencial); os números acima foram observados "
        "durante a captura e reconciliados nos dois caminhos.",
        "- SIMULADO: queda de conexão, lacuna de update IDs, silêncio, "
        "trades sem profundidade, conflito após estado válido e recuperação "
        "— todos em conexões falsas (scripts/binance_ao_vivo_testes.py).",
        "- Limites: leitura incremental com cursor único (linha parcial, "
        "inválida e truncamento sinalizados); parada manual encerra a "
        "captura com segurança e indica INCOMPLETA sem fim_coleta; o modo "
        "ao vivo é explícito (--ao-vivo), o replay continua o padrão.",
    ]
    (EVID / f"{base}.md").write_text("\n".join(linhas_md) + "\n",
                                     encoding="utf-8")
    print(f"relatório: {EVID / (base + '.md')}")
    print(f"json:      {EVID / (base + '.json')}")
    if dif:
        print(f"DIVERGÊNCIA: {dif}")
        return 1
    print("vivo × replay idênticos campo a campo nos pontos pedidos")
    return 0


if __name__ == "__main__":
    sys.exit(main())