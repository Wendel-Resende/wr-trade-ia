"""Audit de lookahead — a spec do vault (wr-lookahead-analysis-spec) como código.

Duas provas determinísticas:

1. **future-mutation**: muta TODAS as barras após o corte (preços ×1.3,
   volume ×5) e roda o backtest inteiro. Uma estratégia honesta não pode
   mudar: o resultado até o corte tem de ser idêntico. Divergiu → lookahead
   comprovado, com a primeira barra divergente apontada.
2. **prefix-invariance**: roda com o df truncado no corte e com o df
   completo; o resultado até o corte tem de coincidir.

Verdict: PASS | FAIL | INCONCLUSIVE. Relatório determinístico (JSON e
Markdown), nunca "warning silencioso".
"""
from __future__ import annotations

import json
from dataclasses import dataclass, field

import numpy as np
import pandas as pd

from .backtest import BacktestResult, Costs, Strategy, run_backtest


@dataclass
class AuditCheck:
    name: str
    passed: bool
    detail: str = ""
    first_divergence_bar: int | None = None


@dataclass
class AuditReport:
    verdict: str  # PASS | FAIL | INCONCLUSIVE
    checks: list[AuditCheck] = field(default_factory=list)

    def to_json(self) -> str:
        return json.dumps(
            {
                "verdict": self.verdict,
                "checks": [
                    {
                        "name": c.name, "passed": c.passed, "detail": c.detail,
                        "first_divergence_bar": c.first_divergence_bar,
                    }
                    for c in self.checks
                ],
            },
            sort_keys=True,
            ensure_ascii=False,
        )

    def to_markdown(self) -> str:
        lines = [f"# Auditoria de lookahead — verdict: **{self.verdict}**", ""]
        for c in self.checks:
            mark = "✅" if c.passed else "❌"
            bar = f" (primeira divergência na barra {c.first_divergence_bar})" if (
                c.first_divergence_bar is not None
            ) else ""
            lines.append(f"- {mark} **{c.name}**: {c.detail}{bar}")
        return "\n".join(lines)


def _equity_divergence(a: BacktestResult, b: BacktestResult, cutoff: int) -> int | None:
    """Primeira barra em que as curvas de equity diferem até o corte.

    Compara apenas as marks de barra (0..cutoff-2): o último elemento da
    curva do run truncado é o fechamento forçado, não uma mark comparável.
    """
    for i in range(min(cutoff - 1, len(a.equity), len(b.equity))):
        if abs(a.equity[i] - b.equity[i]) > 1e-12:
            return i
    return None


def _trades_prefix_equal(a: BacktestResult, b: BacktestResult, cut_time: str) -> bool:
    """Compara apenas trades fechados ANTES da última barra do prefixo
    (exit_time < cut_time, estrito). O fechamento forçado na última barra
    do run truncado é artefato do corte, não lookahead."""
    ta = [t for t in a.trades if t.exit_time is not None and t.exit_time < cut_time]
    tb = [t for t in b.trades if t.exit_time is not None and t.exit_time < cut_time]
    if len(ta) != len(tb):
        return False
    return all(
        abs(x.pnl - y.pnl) < 1e-12
        and x.entry_time == y.entry_time
        and x.exit_time == y.exit_time
        and abs((x.exit_price or 0) - (y.exit_price or 0)) < 1e-12
        for x, y in zip(ta, tb)
    )


def audit_lookahead(
    strategy: Strategy,
    df: pd.DataFrame,
    costs: Costs | None = None,
    cutoff: int | None = None,
) -> AuditReport:
    """Roda as duas provas. cutoff padrão: metade do dataset."""
    n = len(df)
    cut = cutoff if cutoff is not None else n // 2
    costs = costs or Costs()

    base = run_backtest(strategy, df, costs)
    checks: list[AuditCheck] = []

    # --- prova 1: future-mutation ---
    # Mutação com SALTO na fronteira (1.5× no primeiro bar mutado, depois
    # decai). Motivos: (a) escala uniforme preservaria relações entre
    # médias e deixaria estratégia viciada passar; (b) rampa suave só
    # afeta espiões de horizonte longo. O salto é sentido por qualquer
    # estratégia que toque o futuro, mesmo de 1 barra.
    mutated = df.copy()
    span = max(1, n - cut)
    idx = np.arange(n - cut)
    factor = np.where(idx == 0, 10.0, 10.0 - 9.0 * (idx / span))
    for col in ("open", "high", "low", "close"):
        loc = mutated.columns.get_loc(col)
        mutated.iloc[cut:, loc] = mutated.iloc[cut:, loc].to_numpy() * factor
    mutated.iloc[cut:, mutated.columns.get_loc("volume")] *= 5
    if hasattr(strategy, "bind"):
        strategy.bind(mutated)
    mut_res = run_backtest(strategy, mutated, costs)
    if hasattr(strategy, "bind"):
        strategy.bind(df)

    cut_time = str(df.iloc[cut - 1]["time"])
    cut_open_time = str(df.iloc[cut]["time"]) if cut < n else cut_time
    div = _equity_divergence(base, mut_res, cut)
    # entradas estritamente ANTES da primeira barra mutada: entrada em
    # open[cut] é legítima para estratégia honesta (sinal vem de dados limpos)
    entries_before = lambda r: [
        (t.entry_time, t.entry_price, t.side)
        for t in r.trades if t.entry_time < cut_open_time
    ]
    trades_ok = entries_before(base) == entries_before(mut_res)
    if div is None and trades_ok:
        checks.append(AuditCheck("future-mutation", True, "resultado até o corte inalterado"))
    else:
        checks.append(AuditCheck(
            "future-mutation", False,
            "estratégia reagiu a dados futuros"
            + ("" if trades_ok else " (entradas antes do corte mudaram)"),
            first_divergence_bar=div,
        ))

    # --- prova 2: prefix-invariance ---
    trunc = df.iloc[:cut].reset_index(drop=True)
    trunc_res = run_backtest(strategy, trunc, costs)
    div2 = _equity_divergence(base, trunc_res, cut)
    if div2 is None and _trades_prefix_equal(base, trunc_res, cut_time):
        checks.append(AuditCheck("prefix-invariance", True, "truncado == completo até o corte"))
    else:
        checks.append(AuditCheck(
            "prefix-invariance", False,
            "resultado mudou ao remover barras futuras", first_divergence_bar=div2,
        ))

    verdict = "PASS" if all(c.passed for c in checks) else "FAIL"
    if n < 100:
        verdict = "INCONCLUSIVE" if verdict == "PASS" else verdict
        checks.append(AuditCheck(
            "amostra", verdict != "FAIL",
            f"apenas {n} barras (<100): auditoria com baixa confiança",
        ))
    return AuditReport(verdict=verdict, checks=checks)