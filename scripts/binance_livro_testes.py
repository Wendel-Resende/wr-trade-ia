#!/usr/bin/env python3
"""Testes offline do livro de ofertas BTCUSDT Spot da WR Trade IA.

Sem internet e sem Binance: fitas sintéticas gravadas em pastas exclusivas
em D: (data/binance/testes-livro/<caso>-<timestamp>), nada pré-existente é
apagado. O replay Rust (`wt_livro replay`) é executado sobre cada fita e os
quadros/relatório conferidos contra o procedimento oficial do provedor.

Cobre:

1. Snapshot + diffs contínuos: melhores ofertas, spread e níveis exatos;
2. Nível removido quando a quantidade vem a zero;
3. Perda de eventos (lacuna de U): livro descartado, estado
   ressincronizando, snapshot novo devolve o estado válido;
4. Reconexão: queda com gap + snapshot de reconexão na fita -> o estado
   final vem do segundo snapshot em diante;
5. Sobreposição e dados antigos: reenvio com u < id descartado (livro
   intacto, estado defasado), reenvio dentro da faixa aplicado sem
   corromper;
6. Negócios (trades) nunca tocam o livro: fita com e sem trades produz o
   mesmo quadro final;
7. Determinismo: mesma fita, replay duas vezes, saída idêntica.

Uso: python scripts/binance_livro_testes.py
Código de saída 0 se todos os casos passarem.
"""
from __future__ import annotations

import json
import subprocess
import sys
import time
from pathlib import Path

BASE = Path(__file__).resolve().parents[1]
APP_LIVRO = BASE / "target" / "debug" / ("wt_livro.exe" if sys.platform == "win32" else "wt_livro")
TESTDIR = BASE / "data" / "binance" / "testes-livro"
T0 = 1797000000000

# Preços em milionésimos de USDT na grade do tick (0,01 = 10.000 micros):
# 90000.00 -> 9_000_000_000_000 micros? não: 90000.00 USDT = 90000*1e6 micros.
P1 = 90_000_000_000   # 90000.00 USDT em milionésimos
P2 = 89_999_000_000   # 89999.00
P3 = 90_001_000_000   # 90001.00
Q1 = 500_000          # 0.005 BTC em satoshi


def pasta_exclusiva(nome: str) -> Path:
    p = TESTDIR / f"{nome}-{time.time_ns()}"
    p.mkdir(parents=True)
    return p


def snap(luid: int, bids, asks, motivo: str | None = None) -> dict:
    d = {"tipo": "snapshot", "received_local_ms": T0, "last_update_id": luid,
         "bids": [[str(p / 1_000_000), str(q / 100_000_000)] for p, q in bids],
         "asks": [[str(p / 1_000_000), str(q / 100_000_000)] for p, q in asks]}
    if motivo:
        d["motivo"] = motivo
    return d


def depth(U: int, u: int, bids=(), asks=(), E: int = 0) -> dict:
    return {"tipo": "depth", "received_local_ms": T0 + E,
            "raw": {"e": "depthUpdate", "E": T0 + E, "s": "BTCUSDT",
                    "U": U, "u": u,
                    "b": [[str(p / 1_000_000), str(q / 100_000_000)] for p, q in bids],
                    "a": [[str(p / 1_000_000), str(q / 100_000_000)] for p, q in asks]}}


def trade(t: int, E: int = 0) -> dict:
    return {"tipo": "trade", "received_local_ms": T0 + E,
            "raw": {"e": "trade", "E": T0 + E, "s": "BTCUSDT", "t": t,
                    "p": "90000.00", "q": "0.00100000", "T": T0 + E, "m": True}}


def gravar_fita(outdir: Path, linhas) -> Path:
    raw = outdir / "fita-raw.jsonl"
    with open(raw, "w", encoding="utf-8") as f:
        for l in linhas:
            f.write(json.dumps(l) + "\n")
    return raw


def rodar_replay(raw: Path, quadros_every: int = 1):
    proc = subprocess.run(
        [str(APP_LIVRO), "replay", "--raw", str(raw),
         "--quadros-every", str(quadros_every), "--profundidade", "5"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
    if proc.returncode != 0:
        raise RuntimeError(f"replay falhou: {proc.stderr.decode('utf-8', 'replace')[:300]}")
    saida = proc.stdout.decode("utf-8", "replace")
    linhas = [json.loads(l) for l in saida.splitlines() if l.strip()]
    quadros = [x for x in linhas if x.get("tipo") == "quadro"]
    relatorio = next((x for x in linhas if x.get("tipo") == "relatorio"), None)
    return quadros, relatorio, saida


def estado_de(q: dict) -> str:
    return (q.get("estado") or {}).get("estado")


# ---------------------------------------------------------------------------
# Casos

def caso_snapshot_e_diffs():
    outdir = pasta_exclusiva("livro-snapshot-diffs")
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1), (P2, 300_000)], [(P3, 400_000), (P3 + 10_000_000, 700_000)]),
        depth(101, 105, bids=[(P2, 0)], asks=[(P3, 999_000)], E=100),
        trade(1, 110),
        trade(2, 120),
    ])
    quadros, rel, _ = rodar_replay(raw)
    if not quadros:
        return False, "replay sem quadros"
    final = quadros[-1]
    if final["melhor_compra"] != [P1, Q1]:
        return False, f"melhor compra errada: {final['melhor_compra']}"
    if final["melhor_venda"] != [P3, 999_000]:
        return False, f"melhor venda errada (diff não aplicado?): {final['melhor_venda']}"
    if final["spread_micros"] != P3 - P1:
        return False, f"spread errado: {final['spread_micros']}"
    if rel["trades_vistos"] != 2:
        return False, f"trades não contados: {rel['trades_vistos']}"
    if rel["diffs_aplicados"] != 1 or rel["snapshots"] != 1:
        return False, f"contadores errados: {rel['diffs_aplicados']}/{rel['snapshots']}"
    return True, "melhores ofertas, spread e contadores exatos; trades só contados"


def caso_remocao_por_zero():
    outdir = pasta_exclusiva("livro-remocao-zero")
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1), (P2, 300_000)], [(P3, 400_000)]),
        depth(101, 101, bids=[(P2, 0)], E=100),
    ])
    quadros, rel, _ = rodar_replay(raw)
    final = quadros[-1]
    niveis = final["profundidade"]["compra_niveis"]
    if niveis != 1:
        return False, f"nível com quantidade zero não foi removido: {niveis} níveis"
    if any(p == P2 for p, _ in final["bids"]):
        return False, "nível removido por zero ainda aparece nos top níveis"
    return True, "quantidade zero removeu o nível (snapshot 2 -> 1 nível de compra)"


def caso_perda_e_ressincronizacao():
    outdir = pasta_exclusiva("livro-perda-ressinc")
    # Lacuna: livro em id 100, chega diff com U=150 -> evento perdido.
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1)], [(P3, 400_000)]),
        depth(150, 160, bids=[(P1, 1)], E=100),
    ])
    quadros, rel, _ = rodar_replay(raw)
    final = quadros[-1]
    if estado_de(final) != "ressincronizando":
        return False, f"estado esperado ressincronizando: {estado_de(final)}"
    if final["profundidade"]["compra_niveis"] != 0 or final["melhor_compra"] is not None:
        return False, "livro não foi descartado após a lacuna"
    if rel["resincronizacoes"] < 1:
        return False, f"ressincronização não contada: {rel['resincronizacoes']}"
    # Snapshot novo devolve o estado válido e os diffs voltam a aplicar.
    (outdir / "recuperacao").mkdir()
    raw2 = gravar_fita(outdir / "recuperacao", [
        snap(100, [(P1, Q1)], [(P3, 400_000)]),
        depth(150, 160, bids=[(P1, 1)], E=100),
        snap(200, [(P1, 700_000)], [(P3, 800_000)], motivo="reconexao"),
        depth(201, 205, asks=[(P3, 0)], E=200),
    ])
    quadros2, rel2, _ = rodar_replay(raw2)
    final2 = quadros2[-1]
    if estado_de(final2) != "valido":
        return False, f"snapshot novo não devolveu estado válido: {estado_de(final2)}"
    if final2["melhor_venda"] is not None:
        return False, "diff pós-ressincronização não removeu o nível de venda"
    if final2["melhor_compra"] != [P1, 700_000]:
        return False, f"estado pós-ressincronização errado: {final2['melhor_compra']}"
    return True, "lacuna -> ressincronizando; snapshot novo -> válido com diffs aplicados"


def caso_reconexao():
    outdir = pasta_exclusiva("livro-reconexao")
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1)], [(P3, 400_000)]),
        depth(101, 101, bids=[(P1, 600_000)], E=100),
        depth(150, 160, E=200),  # gap durante a "queda"
        snap(200, [(P2, 900_000)], [(P1, 100_000)], motivo="reconexao"),
        depth(201, 202, asks=[(P1, 50_000)], E=300),
    ])
    quadros, rel, _ = rodar_replay(raw)
    final = quadros[-1]
    if estado_de(final) != "valido":
        return False, f"estado final deveria ser válido: {estado_de(final)}"
    if final["melhor_compra"] != [P2, 900_000]:
        return False, f"estado final não vem do snapshot de reconexão: {final['melhor_compra']}"
    if final["melhor_venda"] != [P1, 50_000]:
        return False, f"diff pós-reconexão não aplicado: {final['melhor_venda']}"
    if rel["resincronizacoes"] < 1 or rel["snapshots"] != 2:
        return False, f"contadores: resync={rel['resincronizacoes']} snapshots={rel['snapshots']}"
    return True, "queda com gap + snapshot de reconexão; estado final do segundo snapshot"


def caso_sobreposicao_e_dados_antigos():
    outdir = pasta_exclusiva("livro-sobreposicao-antigos")
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1)], [(P3, 400_000)]),
        # Dados antigos: u < id do livro -> descarta, livro intacto
        depth(90, 95, bids=[(P2, 1)], E=100),
        # Sobreposição dentro da faixa: aplica sem corromper
        depth(100, 100, bids=[(P1, Q1)], E=110),
        depth(101, 102, asks=[(P3, 123_456)], E=120),
    ])
    quadros, rel, _ = rodar_replay(raw)
    final = quadros[-1]
    if rel["descartados_antigos"] != 1:
        return False, f"evento antigo não descartado: {rel['descartados_antigos']}"
    if final["melhor_compra"] != [P1, Q1]:
        return False, f"livro corrompido por sobreposição: {final['melhor_compra']}"
    if final["melhor_venda"] != [P3, 123_456]:
        return False, f"diff final não aplicado: {final['melhor_venda']}"
    if estado_de(final) != "valido":
        return False, f"estado final deveria voltar a válido: {estado_de(final)}"
    return True, "antigo descartado (livro intacto) e sobreposição aplicado sem corromper"


def caso_trades_nao_tocam_o_livro():
    base = [snap(100, [(P1, Q1)], [(P3, 400_000)]),
            depth(101, 101, asks=[(P3, 111_111)], E=100)]
    outdir = pasta_exclusiva("livro-trades-separados")
    sem = gravar_fita(outdir, base)
    raw_com = outdir / "com-trades.jsonl"
    with open(raw_com, "w", encoding="utf-8") as f:
        for i, l in enumerate(base):
            f.write(json.dumps(l) + "\n")
            f.write(json.dumps(trade(1000 + i, 50 + i)) + "\n")
    q1, r1, _ = rodar_replay(sem)
    q2, r2, _ = rodar_replay(raw_com)
    if r2["trades_vistos"] != 2:
        return False, f"trades não contados: {r2['trades_vistos']}"
    f1, f2 = q1[-1], q2[-1]
    for campo in ("melhor_compra", "melhor_venda", "spread_micros", "bids", "asks",
                  "profundidade", "ultimo_update_id"):
        if f1[campo] != f2[campo]:
            return False, f"trades alteraram o livro em {campo}"
    return True, "fitas com e sem trades produzem o mesmo livro; trades só contados"


def caso_determinismo():
    outdir = pasta_exclusiva("livro-determinismo")
    raw = gravar_fita(outdir, [
        snap(100, [(P1, Q1), (P2, 200_000)], [(P3, 300_000)]),
        depth(101, 105, bids=[(P2, 0)], E=100),
        depth(106, 106, asks=[(P3, 0)], E=110),
        depth(107, 110, bids=[(P2, 50_000)], asks=[(P3 + 10_000_000, 700_000)], E=120),
        trade(7, 130),
    ])
    _, _, saida1 = rodar_replay(raw)
    _, _, saida2 = rodar_replay(raw)
    linhas1 = [l for l in saida1.splitlines() if l.strip()]
    linhas2 = [l for l in saida2.splitlines() if l.strip()]
    if len(linhas1) != len(linhas2):
        return False, "replay determinístico: saídas com comprimentos diferentes"
    # Os quadros (estado do livro) precisam ser byte a byte idênticos. O
    # relatório final carrega medições de tempo reais (processamento), que
    # variam por execução; os demais campos do relatório também comparam.
    if linhas1[:-1] != linhas2[:-1]:
        return False, "replay determinístico: quadros diferentes para a mesma fita"
    r1 = json.loads(linhas1[-1])
    r2 = json.loads(linhas2[-1])
    r1.pop("processamento", None)
    r2.pop("processamento", None)
    if r1 != r2:
        return False, "replay determinístico: relatório (sem tempo) divergente"
    return True, "mesma fita, duas execuções: quadros idênticos e relatório estável"


CASOS = [
    ("snapshot + diffs contínuos", caso_snapshot_e_diffs),
    ("remoção por quantidade zero", caso_remocao_por_zero),
    ("perda com ressincronização", caso_perda_e_ressincronizacao),
    ("reconexão com snapshot novo", caso_reconexao),
    ("sobreposição e dados antigos", caso_sobreposicao_e_dados_antigos),
    ("trades separados do livro", caso_trades_nao_tocam_o_livro),
    ("determinismo do replay", caso_determinismo),
]


def main() -> int:
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
        sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    TESTDIR.mkdir(parents=True, exist_ok=True)
    falhas = 0
    for nome, fn in CASOS:
        inicio = time.time()
        try:
            ok, detalhe = fn()
        except Exception as exc:
            ok, detalhe = False, f"exceção: {exc}"
        marca = "PASSOU" if ok else "FALHOU"
        print(f"[{marca}] {nome} ({time.time() - inicio:.1f}s): {detalhe}")
        if not ok:
            falhas += 1
    print(f"\n{len(CASOS) - falhas}/{len(CASOS)} casos ok")
    return 1 if falhas else 0


if __name__ == "__main__":
    sys.exit(main())