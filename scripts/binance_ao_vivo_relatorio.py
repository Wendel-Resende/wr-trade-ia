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


CICLOS_OK = {"aguardando", "ativo", "pausado", "interrompido", "encerrado",
             "falha"}
TERMINAIS = {"interrompido", "encerrado", "falha"}


def validar_observacoes(obs, fim_ms):
    """Critérios da série de observações, com fases separadas por wall_ms
    e metadados: DURANTE (wall < fim_coleta_ms), FECHAMENTO (fim_ms ≤ wall
    < primeiro ciclo terminal) e PÓS (≥ primeiro terminal). Valida ordem
    temporal, repetições legítimas, bloqueios, origem, instantes de recepção
    e uid do livro, fila e registro de fim. Devolve (diffs, info)."""
    diffs: list[str] = []
    if not obs:
        return ["sem observações"], {}
    for i, o in enumerate(obs):
        if o.get("ciclo") not in CICLOS_OK:
            diffs.append(f"obs {i}: ciclo desconhecido {o.get('ciclo')!r}")
        inst, wall = o.get("instante_ms"), o.get("wall_ms")
        if inst is not None and wall is not None and inst > wall:
            diffs.append(f"obs {i}: instante de recepção {inst} após wall {wall}")
        if (o.get("fila") or 0) < 0:
            diffs.append(f"obs {i}: fila negativa")
        if not o.get("origem"):
            diffs.append(f"obs {i}: sem origem")
    for i, o in enumerate(obs):
        if o["ciclo"] in TERMINAIS and i != len(obs) - 1:
            diffs.append(f"obs {i}: ciclo terminal {o['ciclo']} antes do fim")
    if obs[-1]["ciclo"] not in TERMINAIS:
        diffs.append("sem registro de fim (captura não terminou na janela?)")
    # parede monotônica (relógio de recepção não volta atrás)
    for i in range(1, len(obs)):
        if obs[i]["wall_ms"] < obs[i - 1]["wall_ms"]:
            diffs.append(f"obs {i}: wall_ms recuou "
                         f"({obs[i]['wall_ms']} < {obs[i - 1]['wall_ms']})")
    idx_term = next((i for i, o in enumerate(obs)
                     if o["ciclo"] in TERMINAIS), None)
    pre = obs[:idx_term] if idx_term is not None else obs
    pos = obs[idx_term:] if idx_term is not None else []
    dur = [o for o in pre if fim_ms is None or o["wall_ms"] < fim_ms]
    fech = [o for o in pre if fim_ms is not None and o["wall_ms"] >= fim_ms]
    # ordem das linhas em during+fechamento (repetição legítima; recuo só
    # com sinal). Ex.: 1797117761538: a linha 3113 chega no fechamento.
    ordem: list[int] = []
    for o in pre:
        l = o["linha"]
        if l <= 0:
            continue
        if not ordem or l > ordem[-1]:
            ordem.append(l)
        elif l == ordem[-1]:
            pass
        elif o.get("bloqueios"):
            pass
        else:
            diffs.append(f"ordem de linha quebrada sem sinal: {l} após "
                         f"{ordem[-1]}")
    # uid do livro monotônico em pre (ressinc com sinal é exceção).
    # Campo certo é o do LIVRO (ultimo_update_id), não o id do último
    # evento ("uid"): esse recua legitimamente na decisão de ponte (o id
    # do snapshot antecede os updates aplicados depois dele) e mistura
    # ids de negócio com ids de atualização — r14: a captura
    # 1797176010081 sinalizou recuo artefato por isso, com o livro íntegro.
    ant = None
    for o in pre:
        u = o.get("ultimo_update_id")
        if u is None or o.get("bloqueios"):
            continue
        try:
            ui = int(u)
        except (TypeError, ValueError):
            continue
        if ant is not None and ui < ant:
            diffs.append(f"uid do livro regressivo: {ui} após {ant}")
        ant = ui
    # idades por fonte, quando presentes, não podem ser negativas
    for i, o in enumerate(obs):
        for k in ("idade_prof_ms", "idade_neg_ms", "idade_bolsa_ms"):
            v = o.get(k)
            if v is not None and int(v) < 0:
                diffs.append(f"obs {i}: {k} negativo ({v})")
    # pós-fim: compara com o ÚLTIMO PONTO EFETIVO da fita (during+fechamento):
    # linha nova sem sinal é divergência; repetição é legítima.
    pos_novas: list[int] = []
    ultima = ordem[-1] if ordem else None
    for o in pos:
        if o["linha"] != ultima and not o.get("bloqueios"):
            pos_novas.append(o["linha"])
    if pos_novas:
        diffs.append(f"pós-fim com linha nova sem sinal: {pos_novas[:5]}")
    # repetições e terminal: campos invariantes iguais entre todas as
    # observações da mesma linha (uid, contados, saldos, vwap) e mesmos
    # bloqueios — repetição não pode esconder estado alternativo.
    grupos: dict[int, list] = {}
    for o in obs:
        if o["linha"] > 0:
            grupos.setdefault(o["linha"], []).append(o)
    for l, gs in grupos.items():
        if len(gs) < 2:
            continue
        ref = gs[0]
        for o in gs[1:]:
            for k in ("uid", "n_contados", "saldo_compra_sats",
                      "saldo_venda_sats", "vwap_micros"):
                if o.get(k) != ref.get(k):
                    diffs.append(f"linha {l}: repetição com estado alterado "
                                 f"em {k}: {o.get(k)!r} != {ref.get(k)!r}")
            if o.get("bloqueios") != ref.get("bloqueios"):
                diffs.append(f"linha {l}: repetição com bloqueios diferentes")
    idades = [o for o in obs if any(
        o.get(k) is not None for k in
        ("idade_prof_ms", "idade_neg_ms", "idade_bolsa_ms"))]
    info = {"obs_durante": len(dur), "obs_fechamento": len(fech),
            "obs_pos": len(pos),
            "linhas_distintas_durante": len(
                {o["linha"] for o in dur if o["linha"] > 0}),
            "linhas_distintas": len(ordem),
            "ultima_linha_efetiva": ultima,
            "pos_repeticoes": max(0, len(pos) - len(pos_novas)),
            "linhas_repetidas": sum(1 for g in grupos.values() if len(g) > 1),
            "idades_presentes": bool(idades),
            "observacoes": len(obs)}
    return diffs, info


def modo_durante(pasta: str) -> int:
    """Compara as observações DURANTE a coleta (instância da janela) com o
    replay nas mesmas linhas registradas, com fases durante/fechamento/pós
    separadas por wall_ms e metadados. Série completa uma única vez no JSON;
    MD com resumo."""
    obs_arq = Path(pasta) / "observacoes.jsonl"
    if not obs_arq.exists():
        print(f"sem observacoes.jsonl em {pasta} (coleta sem janela?)")
        return 1
    obs = [json.loads(l) for l in
           obs_arq.read_text(encoding="utf-8").splitlines() if l.strip()]
    meta = {}
    cap = Path(pasta) / "captura.json"
    if cap.exists():
        try:
            meta = json.loads(cap.read_text(encoding="utf-8"))
        except Exception:
            meta = {}
    fim_ms = meta.get("fim_coleta_ms")

    def falha(msg: str) -> int:
        print("FALHOU:", msg)
        return 1

    diffs, info = validar_observacoes(obs, fim_ms)

    # replay nos pontos presentes, ordenados e correspondentes: linhas
    # EFETIVAS da fita em during+fechamento (o último ponto efetivo também
    # entra — ex.: 3113 em 1797117761538 chega no fechamento).
    idx_term = next((i for i, o in enumerate(obs)
                     if o["ciclo"] in TERMINAIS), None)
    pre = obs[:idx_term] if idx_term is not None else obs
    dur_linhas: list[int] = []
    for o in pre:
        if o["linha"] > 0 and (not dur_linhas or o["linha"] != dur_linhas[-1]):
            dur_linhas.append(o["linha"])
    ver = None
    pontos_ver: dict[int, dict] = {}
    if dur_linhas:
        ver = rodar("verificar", "--pasta", pasta, "--pontos",
                    ",".join(map(str, dur_linhas)))
        pontos_ver = {p["ponto"]: p for p in ver.get("pontos") or []}
        faltam = [l for l in dur_linhas if l not in pontos_ver]
        if faltam:
            return falha(f"pontos presentes: faltam no replay: {faltam[:10]}")

    campos = ["uid", "ultimo_update_id", "melhor_compra", "melhor_venda",
              "ultimo_negocio", "saldo_compra_sats", "saldo_venda_sats",
              "vwap_micros", "n_contados", "negocios_vistos", "instante_ms"]

    def int_ou(x):
        return None if x is None else int(x)

    primeiro: dict[int, dict] = {}
    for o in pre:
        if o["linha"] > 0:
            primeiro.setdefault(o["linha"], o)
    for l in dur_linhas:
        o, pv = primeiro[l], pontos_ver[l]
        for c in campos:
            va, vb = o.get(c), pv.get(c)
            if c in ("n_contados", "negocios_vistos"):
                va, vb = int(va or 0), int(vb or 0)
            if c in ("saldo_compra_sats", "saldo_venda_sats"):
                va, vb = int_ou(va), int_ou(vb)
            if c == "vwap_micros":
                va = None if va is None else int(va)
                vb = None if vb is None else int(vb)
            if c == "ultimo_update_id":
                va = int(va) if va is not None else None
                vb = int(vb) if vb is not None else None
            if va != vb:
                diffs.append(f"linha {l}: {c} difere: observado {o.get(c)!r} "
                             f"vs replay {pv.get(c)!r}")
        if o.get("bloqueios"):
            diffs.append(f"linha {l}: observação com bloqueios "
                         f"{o['bloqueios']}")
        if pv.get("bloqueios"):
            diffs.append(f"linha {l}: replay com bloqueios {pv['bloqueios']}")

    trans = []
    ant = None
    for o in obs:
        if o["ciclo"] != ant:
            trans.append({"wall_ms": o["wall_ms"], "ciclo": o["ciclo"],
                          "linha": o["linha"]})
            ant = o["ciclo"]

    EVID.mkdir(parents=True, exist_ok=True)
    # nome por revisão: não sobrescreve evidências anteriores
    base = f"relatorio-durante-{Path(pasta).name}-r11"
    # no JSON do relatório: só os campos comparados por ponto + UMA série
    # (o formato completo do verificar fica no headless, não aqui)
    pontos_slim = [
        {"ponto": pv["ponto"], **{c: pv.get(c) for c in campos}}
        for pv in ver.get("pontos") or []
    ]
    registro = {
        "tipo": "durante (observado na instância da janela, antes do fim)",
        "gerado_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "pasta": pasta,
        "origem": "Binance Spot BTCUSDT ao vivo (dados públicos; sem conta, "
                  "sem sinal, sem credencial)",
        "fim_coleta_ms": fim_ms,
        "fases": info,
        "idades_por_fonte": ("presentes" if info["idades_presentes"] else
                             "ausentes (fita antiga gravada antes de r10)"),
        "observacoes_total": len(obs),
        "transicoes_de_ciclo": trans,
        "observacoes": obs,
        "replay_pontos": pontos_slim,
        "vwap_serie": ver.get("vwap_serie") if ver else [],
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
          f"- Fases: durante {info['obs_durante']} obs · fechamento "
          f"{info['obs_fechamento']} · pós {info['obs_pos']} "
          f"(repetições pós {info['pos_repeticoes']})",
          f"- Linhas distintas: {info['linhas_distintas']} no total, "
          f"{info['linhas_distintas_durante']} durante; repetidas "
          f"{info['linhas_repetidas']}; idades por fonte: "
          f"{registro['idades_por_fonte']}",
          f"- Transições: {' → '.join(t['ciclo'] for t in trans)}",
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
    print(f"observação durante × replay idênticos nas {len(dur_linhas)} linhas;"
          f" fases, ordem, ciclos e fim validados")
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