"""Testes do motor de backtest e da auditoria de lookahead.

Critérios de aceite da spec (wr-lookahead-analysis-spec):
1. Estratégia com viés proposital é REPROVADA com ponto exato.
2. Estratégia limpa passa.
3. Execuções repetidas produzem resultado idêntico (determinismo).
"""
import sys
import unittest
from pathlib import Path

import numpy as np
import pandas as pd

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from wt_research.backtest import Costs, run_backtest  # noqa: E402
from wt_research.lookahead import audit_lookahead  # noqa: E402
from wt_research.strategies import BiasedPeeker, SmaCross  # noqa: E402


def synthetic_df(n: int = 400, seed: int = 42) -> pd.DataFrame:
    """Série sintética determinística (random walk com tendência)."""
    rng = np.random.default_rng(seed)
    rets = rng.normal(0.0002, 0.004, n)
    close = 5700 * np.cumprod(1 + rets)
    open_ = np.roll(close, 1)
    open_[0] = close[0]
    high = np.maximum(open_, close) * 1.001
    low = np.minimum(open_, close) * 0.999
    return pd.DataFrame({
        "time": [f"2026-01-01T{i:04d}" for i in range(n)],
        "open": open_, "high": high, "low": low, "close": close,
        "volume": rng.integers(100, 1000, n).astype(float),
    })


def df_downtrend(n: int = 400, seed: int = 42) -> pd.DataFrame:
    """Random walk com tendência de QUEDA no terço final.

    Garante que, perto do corte (metade), médias rápidas < lentas:
    uma mutação de alta no futuro inverte o sinal do espião de forma
    determinística (critério de aceite 1 da spec)."""
    df = synthetic_df(n, seed)
    start = (2 * n) // 5
    drift = np.full(n, 1.0)
    drift[start:] = 0.992 ** np.arange(n - start)
    for col in ("open", "high", "low", "close"):
        df[col] = df[col].to_numpy() * drift
    return df


class TestBacktest(unittest.TestCase):
    def test_determinismo(self):
        df = synthetic_df()
        r1 = run_backtest(SmaCross(), df, Costs(2.0, 1.0))
        r2 = run_backtest(SmaCross(), df, Costs(2.0, 1.0))
        self.assertEqual(r1.to_dict(), r2.to_dict())

    def test_estrategia_limpa_audita_passa(self):
        df = synthetic_df()
        report = audit_lookahead(SmaCross(), df, Costs(2.0, 1.0))
        self.assertEqual(report.verdict, "PASS", report.to_markdown())

    def test_estrategia_viciada_reprovada_com_ponto(self):
        df = df_downtrend()
        peeker = BiasedPeeker(df)
        report = audit_lookahead(peeker, df, Costs(2.0, 1.0))
        self.assertEqual(report.verdict, "FAIL", report.to_markdown())
        # ponto exato apontado em pelo menos uma das provas
        bars = [c.first_divergence_bar for c in report.checks if not c.passed]
        self.assertTrue(any(b is not None for b in bars))

    def test_custos_reduzem_retorno(self):
        df = synthetic_df()
        free = run_backtest(SmaCross(), df, Costs(0, 0))
        costly = run_backtest(SmaCross(), df, Costs(5.0, 3.0))
        # sinal: custo sempre piora o resultado (não usar abs: um free
        # positivo e costly negativo satisfaz a intenção mas falharia no abs)
        self.assertLess(costly.total_return, free.total_return + 1e-12)


if __name__ == "__main__":
    unittest.main(verbosity=2)