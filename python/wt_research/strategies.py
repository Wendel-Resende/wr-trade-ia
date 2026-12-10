"""Estratégias de exemplo e o contra-exemplo de aceitação da auditoria."""
from __future__ import annotations

import pandas as pd


class SmaCross:
    """Cruzamento de médias simples — estratégia honesta de referência.

    Recebe apenas o prefixo (contrato do motor): usa exclusivamente dados
    até a barra atual.
    """

    def __init__(self, fast: int = 5, slow: int = 20):
        self.fast = fast
        self.slow = slow

    def on_bar(self, prefix: pd.DataFrame) -> int:
        if len(prefix) < self.slow:
            return 0
        closes = prefix["close"]
        fast_ma = closes.iloc[-self.fast:].mean()
        slow_ma = closes.iloc[-self.slow:].mean()
        prev_fast = closes.iloc[-self.fast - 1:-1].mean()
        prev_slow = closes.iloc[-self.slow - 1:-1].mean()
        if prev_fast <= prev_slow and fast_ma > slow_ma:
            return 1
        if prev_fast >= prev_slow and fast_ma < slow_ma:
            return 0
        return 1 if fast_ma > slow_ma else 0


class BiasedPeeker:
    """CONTRA-EXEMPLO proposital para o teste de aceitação da auditoria.

    Fere o contrato: fecha o dataset inteiro no construtor e espia 5 barras
    à frente em on_bar. A auditoria DEVE reprovar (verdict FAIL).
    """

    def __init__(self, full_df: pd.DataFrame, fast: int = 5, slow: int = 20):
        self.full = full_df
        self.fast = fast
        self.slow = slow
        self.i = 0

    def reset(self) -> None:
        self.i = 0

    def bind(self, df: pd.DataFrame) -> None:
        """Protocolo opcional do audit: permite reposicionar a estratégia
        nos dados mutados (é assim que o future-mutation a apanha)."""
        self.full = df
        self.i = 0

    def on_bar(self, prefix: pd.DataFrame) -> int:
        i = min(self.i + 5, len(self.full) - 1)  # espiando o futuro
        self.i += 1
        if i < self.slow:
            return 0
        closes = self.full["close"]
        fast_ma = closes.iloc[i - self.fast + 1 : i + 1].mean()
        slow_ma = closes.iloc[i - self.slow + 1 : i + 1].mean()
        # sempre em mercado (±1): torna a inversão de sinal determinística
        # no teste de aceitação da auditoria
        return 1 if fast_ma > slow_ma else -1