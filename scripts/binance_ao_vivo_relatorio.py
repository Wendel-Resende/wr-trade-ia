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


CICLOS_OK = {"aguardando", "ativo", "pausado", "interrompido", "encerrado",
             "falha"}
TERMINAIS = {"interrompido", "encerrado", "falha"}


def modo_durante(pasta: str) -> int:
    """Compara os registros de observação DURANTE a coleta (gravados na
    instância que alimenta a janela, antes do fim) com o replay nas MESMAS
    linhas registradas. Valida ordem original, ciclos e idades, fila,
    repetições legítimas e registro de fim; a série completa entra UMA vez
    no JSON, o MD leva o resumo."""
    obs_arq = Path(pasta) / "observacoes.jsonl"
    if not obs_arq.exists():
        print(f"sem observacoes.jsonl em {pasta} (coleta sem janela?)")
        return 1
    obs = [json.loads(l) for l in
           obs_arq.read_text(encoding="utf-8").splitlines() if l.strip()]
    if not obs:
        print("observações vazias: nada observado durante a coleta")
        return 1

    def falha(msg: str) -> int:
        print("FALHOU:", msg)
        return 1

    # 1) ciclos conhecidos, recepção nunca antes do instante observado,
    # fila não negativa e terminal só no fim.
    for i, o in enumerate(obs):
        if o.get("ciclo") not in CICLOS_OK:
            return falha(f"obs {i}: ciclo desconhecido {o.get('ciclo')!r}")
        inst, wall = o.get("instante_ms"), o.get("wall_ms")
        if inst is not None and wall is not None and inst > wall:
            return falha(f"obs {i}: instante de recepção {inst} após wall {wall}")
        if (o.get("fila") or 0) < 0:
            return falha(f"obs {i}: fila negativa")
        if o["ciclo"] in TERMINAIS and i != len(obs) - 1:
            return falha(f"obs {i}: ciclo terminal {o['ciclo']} antes do fim")
    if obs[-1]["ciclo"] not in TERMINAIS:
        return falha("sem registro de fim (captura não terminou na janela?)")

    # 2) ordem das linhas na ORDEM ORIGINAL do arquivo; repetição na mesma
    # linha é legítima; recuo de linha só com sinalização de integridade.
    ordem: list[int] = []
    recuos: list[int] = []
    for o in obs:
        l = o["linha"]
        if l <= 0:
            continue
        if not ordem or l > ordem[-1]:
            ordem.append(l)
        elif l == ordem[-1]:
            pass  # repetição legítima (mesma linha, vários ticks)
        elif o.get("bloqueios"):
            recuos.append(l)  # truncamento sinalizado: segmento recomeça
        else:
            return falha(f"ordem de linha quebrada sem sinal: {l} após {ordem[-1]}")
    if not ordem:
        return falha("nenhuma linha observada")

    # 3) replay nos pontos presentes, ordenados e correspondentes.
    ver = rodar("verificar", "--pasta", pasta, "--pontos",
                ",".join(map(str, ordem)))
    pontos_ver = {p["ponto"]: p for p in ver.get("pontos") or []}
    faltam = [l for l in ordem if l not in pontos_ver]
    if faltam:
        return falha(f"pontos presentes: faltam no replay: {faltam[:10]}")

    # 4) igualdade campo a campo na PRIMEIRA observação de cada linha.
    campos = ["uid", "ultimo_update_id", "melhor_compra", "melhor_venda",
              "ultimo_negocio", "saldo_compra_sats", "saldo_venda_sats",
              "vwap_micros", "n_contados", "negocios_vistos", "instante_ms"]
    diffs: list[str] = []
    primeiro: dict[int, dict] = {}
    for o in obs:
        if o["linha"] > 0:
            primeiro.setdefault(o["linha"], o)
    for l in ordem:
        o, pv = primeiro[l], pontos_ver[l]
        for c in campos:
            if o.get(c) != pv.get(c):
                diffs.append(f"linha {l}: {c} difere: observado "
                             f"{o.get(c)!r} vs replay {pv.get(c)!r}")
        if o.get("bloqueios"):
            diffs.append(f"linha {l}: observação com bloqueios "
                         f"{o['bloqueios']}")
        if pv.get("bloqueios"):
            diffs.append(f"linha {l}: replay com bloqueios {pv['bloqueios']}")

    # 5) transições de ciclo registradas mesmo sem linha nova.
    trans = []
    ant = None
    for o in obs:
        if o["ciclo"] != ant:
            trans.append({"wall_ms": o["wall_ms"], "ciclo": o["ciclo"],
                          "linha": o["linha"]})
            ant = o["ciclo"]

    EVID.mkdir(parents=True, exist_ok=True)
    base = f"relatorio-durante-{Path(pasta).name}"
    registro = {
        "tipo": "durante (observado na instância da janela, antes do fim)",
        "gerado_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "pasta": pasta,
        "origem": "Binance Spot BTCUSDT ao vivo (dados públicos; sem conta, "
                  "sem sinal, sem credencial)",
        "observacoes_total": len(obs),
        "linhas_distintas": len(ordem),
        "linhas_em_ordem_original": ordem,
        "recuos_sinalizados": recuos,
        "transicoes_de_ciclo": trans,
        "observacoes": obs,
        "replay_pontos": ver.get("pontos"),
        "igualdade": not diffs,
        "divergencias": diffs,
        "notas": [
            "relógio de observação = parede da instância da janela (recepção "
            "local); no replay o relógio é o da gravação (instante_ms)",
            "captura pública REAL; quedas/lacunas etc. são simulados fora "
            "deste relatório",
        ],
    }
    (EVID / f"{base}.json").write_text(
        json.dumps(registro, indent=1, ensure_ascii=False), encoding="utf-8")
    md = [f"# Relatório DURANTE × replay — {Path(pasta).name}", "",
          f"- Tipo: {registro['tipo']}",
          f"- Gerado: {registro['gerado_utc']}",
          f"- Observações: {len(obs)} em {len(ordem)} linhas distintas",
          f"- Transições de ciclo: "
          f"{' → '.join(t['ciclo'] for t in trans)}",
          f"- Recuos sinalizados (truncamento): {len(recuos)}",
          f"- Igualdade observação × replay: {'SIM' if not diffs else 'NÃO'}",
          ""]
    if diffs:
        md += [f"- divergência: {d}" for d in diffs]
    (EVID / f"{base}.md").write_text("\n".join(md) + "\n", encoding="utf-8")
    print(f"relatório durante: {EVID / (base + '.md')}")
    if diffs:
        for d in diffs[:10]:
            print("DIVERGÊNCIA:", d)
        return 1
    print(f"observação durante × replay idênticos nas {len(ordem)} linhas "
          "registradas; ordem, ciclos e fim validados")
    return 0

def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--pasta", default=None)
    ap.add_argument("--pontos",
                    default="1,250,500,1000,1500,2000,2500,3015,3680")
    ap.add_argument("--durante", default=None,
                    help="compara observações DURANTE a coleta com replay")
    args = ap.parse_args()
    if args.durante:
        return modo_durante(args.durante)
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
        "tipo": "retrospectivo (pós-coleta; o relatório durante usa "
                "--durante)",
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