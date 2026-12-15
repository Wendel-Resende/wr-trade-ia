#!/usr/bin/env python3
"""Testes offline do binance_agressao_check.py, sem internet.

Gera um arquivo diário SINTÉTICO no formato da Binance (não é dado de
mercado), roda a conferência e confirma que ela acusa saída adulterada do
Rust, fita cortada por quarentena e lacuna de id. Exige o wt_agressao
compilado (cargo build --locked -p wt-core --bin wt_agressao).
"""
from __future__ import annotations

import importlib.util
import json
import random
import sys
import tempfile
import zipfile
from pathlib import Path

AQUI = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("chk", AQUI / "binance_agressao_check.py")
chk = importlib.util.module_from_spec(spec)
spec.loader.exec_module(chk)


def gerar_zip(pasta: Path, n=40_000, semente=3, qtd_extra=None, pular_id=None,
              qtd_valor=50 * 100_000_000, pausas=False) -> Path:
    random.seed(semente)
    linhas, tid, t, preco = [], 5_000_000, 1_765_497_600_000_000, 9_000_000
    while len(linhas) < n:
        t += random.choice([0, 0, 1000, 20_000, 200_000, 900_000])
        if pausas and random.random() < 0.004:
            t += random.choice([6_000_000, 70_000_000, 400_000_000])  # fita parada
        vende = random.random() < 0.5
        for k in range(1 if random.random() < 0.8 else random.randint(2, 6)):
            tid += 1
            if tid == pular_id:
                tid += 1
            if k and random.random() < 0.5:
                preco += -1 if vende else 1
            q = random.choice([1000, 5000, 20_000, 100_000]) * (40 if random.random() < 0.03 else 1)
            if qtd_extra and len(linhas) == qtd_extra:
                q = qtd_valor  # padrão 50 BTC: acima de u32 em satoshi
            linhas.append(f"{tid},{preco // 100}.{preco % 100:02d},{q / 1e8:.8f},0,{t},"
                          f"{'true' if vende else 'false'},true")
        preco += random.choice([-40, -5, 0, 0, 5, 40])
    z = pasta / "BTCUSDT-trades-2025-12-12.zip"
    with zipfile.ZipFile(z, "w", zipfile.ZIP_DEFLATED) as f:
        f.writestr(z.stem + ".csv", "\n".join(linhas) + "\n")
    return z


def rodar(zip_path: Path, saida: Path, adulterar=None) -> tuple[int, dict]:
    original = chk.rodar_rust

    def rodar_adulterado(entrada):
        rc, erro, rajadas, quadros = original(entrada)
        if adulterar:
            adulterar(rajadas, quadros)
        return rc, erro, rajadas, quadros

    chk.rodar_rust = rodar_adulterado
    sys.argv = ["chk", "--zip", str(zip_path), "--saida", str(saida)]
    try:
        rc = chk.main()
    finally:
        chk.rodar_rust = original
    return rc, json.loads((saida / "relatorio.json").read_text("utf-8"))


def main() -> int:
    falhas, total = [], [0]

    def caso(nome, cond, detalhe=""):
        total[0] += 1
        print(("ok    " if cond else "FALHA ") + nome + (f" ({detalhe})" if detalhe and not cond else ""))
        if not cond:
            falhas.append(nome)

    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        z = gerar_zip(tmp)
        rc, rel = rodar(z, tmp / "limpo")
        caso("fita sintética íntegra: PASS sem divergência",
             rc == 0 and rel["veredito"] == "PASS" and not rel["divergencias"], rel["divergencias"][:2])
        caso("houve rajadas grandes, absorvidas e varreduras para conferir",
             any(k.startswith("absorvida") for k in rel["depois_de_cada_tipo"])
             and any(k.startswith("varredura") for k in rel["depois_de_cada_tipo"]),
             list(rel["depois_de_cada_tipo"]))

        def tipo_trocado(rajadas, quadros):
            r = next(r for r in rajadas if r["tipo"] == "comum")
            r["tipo"] = "absorvida"
        rc, rel = rodar(z, tmp / "a1", tipo_trocado)
        caso("tipo de rajada adulterado: FAIL", rc == 1 and any(
            d["item"] == "rajada.tipo" for d in rel["divergencias"]))

        def rajada_sumida(rajadas, quadros):
            del rajadas[len(rajadas) // 2]
        rc, rel = rodar(z, tmp / "a2", rajada_sumida)
        caso("rajada omitida: FAIL", rc == 1 and rel["veredito"] == "FAIL")

        def pontuacao_trocada(rajadas, quadros):
            q = next(q for q in quadros if q["janelas"][0]["pontuacao"] is not None)
            q["janelas"][0]["pontuacao"] += 1
        rc, rel = rodar(z, tmp / "a3", pontuacao_trocada)
        caso("pontuação adulterada: FAIL", rc == 1 and any(
            d["item"] == "janela.estado" for d in rel["divergencias"]))

        def absorcao_trocada(rajadas, quadros):
            q = next(q for q in quadros if q["janelas"][1]["absorvidas"]["compra"] > 0)
            q["janelas"][1]["absorvidas"]["compra"] -= 1
        rc, rel = rodar(z, tmp / "a4", absorcao_trocada)
        caso("soma de absorção adulterada: FAIL", rc == 1 and any(
            d["item"] == "janela.absorvidas" for d in rel["divergencias"]))

        def tendencia_trocada(rajadas, quadros):
            quadros[-1]["tendencia"]["confirmada"] = not quadros[-1]["tendencia"]["confirmada"]
        rc, rel = rodar(z, tmp / "a5", tendencia_trocada)
        caso("tendência adulterada: FAIL", rc == 1 and any(
            d["item"] == "tendencia" for d in rel["divergencias"]))

        def limiar_trocado(rajadas, quadros):
            quadros[-1]["janelas"][1]["limiar_pontuacao"] += 1
        rc, rel = rodar(z, tmp / "a6", limiar_trocado)
        caso("limiar relativo adulterado: FAIL", rc == 1 and any(
            d["item"] == "janela.referencia" for d in rel["divergencias"]))

        (tmp / "p").mkdir()
        zp = gerar_zip(tmp / "p", semente=11, pausas=True)
        rc, rel = rodar(zp, tmp / "p-out")
        caso("fita com pausas: referência e motivos batem com o núcleo",
             rc == 0 and rel["veredito"] == "PASS"
             and rel["indefinido_por_motivo"].get("parado", 0) > 0, (rel["veredito"],
             rel["divergencias"][:2], rel["indefinido_por_motivo"]))

        (tmp / "q").mkdir()
        z2 = gerar_zip(tmp / "q", qtd_extra=25_000)
        rc, rel = rodar(z2, tmp / "q-out")
        caso("negócio de 50 BTC (acima de u32 satoshi) entra inteiro, sem corte",
             rc == 0 and rel["veredito"] == "PASS" and not rel["corte"] and not rel["quarentena"]
             and rel["negocios"] >= 40_000, (rel["veredito"], rel["corte"], rel["negocios"]))
        caso("varredura de limiares e rajadas sem referência fora da tabela",
             len(rel["varredura_limiares_tendencia"]) == 25
             and not any(k.startswith("sem_referencia") for k in rel["depois_de_cada_tipo"])
             and sum(rel["sem_referencia_fora_da_tabela"].values()) > 0)
        regra = rel["params"]
        base = next(v for v in rel["varredura_limiares_tendencia"]
                    if v["trend_min_score"] == regra["trend_min_score"]
                    and v["trend_move_ticks"] == regra["trend_move_ticks"])
        n_q = rel["quadros"]
        cont = rel["estados_contagem"]
        ind = rel["indefinido_por_motivo"]
        caso("indefinido não depende do limiar e vem separado por motivo",
             sum(ind.values()) == cont.get("indefinido", 0)
             and abs(base["pct"].get("indefinido", 0) - round(100 * cont.get("indefinido", 0) / n_q, 1)) < 0.05,
             (ind, base))
        lat_rel = round(100 * cont.get("lateral", 0) / n_q, 1)
        caso("pontuação relativa ao dia tira o excesso de lateral da pontuação fixa",
             regra["trend_ref_pct"] == 50 and rel["limiar_relativo_longa"]["n"] == n_q
             and lat_rel < base["pct"].get("lateral", 0), (lat_rel, base["pct"]))

        (tmp / "q2").mkdir()
        z2 = gerar_zip(tmp / "q2", qtd_extra=25_000, qtd_valor=21_000_001 * 100_000_000)
        rc, rel = rodar(z2, tmp / "q2-out")
        caso("quantidade acima do teto de sanidade: corta a fita e avisa",
             rc == 0 and rel["veredito"] == "PASS_COM_NOTAS" and rel["corte"] == "negócio em quarentena"
             and rel["quarentena"] and rel["negocios"] == 25_000, (rel["veredito"], rel["corte"], rel["negocios"]))

        (tmp / "g").mkdir()
        z3 = gerar_zip(tmp / "g", pular_id=5_010_000)
        rc, rel = rodar(z3, tmp / "g-out")
        caso("lacuna de id: corta a fita no ponto exato",
             rel["veredito"] == "PASS_COM_NOTAS" and "lacuna de id entre 5009999 e 5010001" == rel["corte"],
             rel["corte"])

    print(f"{total[0] - len(falhas)}/{total[0]} casos")
    return 1 if falhas else 0


if __name__ == "__main__":
    sys.exit(main())
