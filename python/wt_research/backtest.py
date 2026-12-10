"""Motor de backtest determinístico — porta do runDeterministicBacktest da
WR Trade Pro (execução t+1, custos reais) para a WR Trade IA.

Regra de segurança estrutural: a estratégia recebe SOMENTE o prefixo
`df.iloc[:t+1]` (view, sem cópia). Por construção, uma estratégia honesta
não enxerga o futuro. Estratégias que fogem disso (fecham o df inteiro no
construtor) são exatamente o que o audit de lookahead deve reprovar.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from typing import Protocol

import pandas as pd


class Strategy(Protocol):
    """Contrato de estratégia: sinal para a barra atual do prefixo."""

    def on_bar(self, prefix: pd.DataFrame) -> int:
        """Retorna +1 (comprar), -1 (vender/zerar) ou 0 (ficar/zerar).
        `prefix` termina na barra atual; nunca contém barras futuras."""
        ...


@dataclass(frozen=True)
class Costs:
    """Custos em basis points por perna (porta dos custos da WR)."""

    commission_bps: float = 0.0
    slippage_bps: float = 0.0

    def apply_buy(self, price: float) -> float:
        return price * (1 + (self.commission_bps + self.slippage_bps) / 10_000)

    def apply_sell(self, price: float) -> float:
        return price * (1 - (self.commission_bps + self.slippage_bps) / 10_000)


@dataclass
class Trade:
    side: int
    entry_time: str
    entry_price: float
    exit_time: str | None = None
    exit_price: float | None = None
    pnl: float = 0.0


@dataclass
class BacktestResult:
    trades: list[Trade] = field(default_factory=list)
    equity: list[float] = field(default_factory=list)  # mark-to-market por barra
    total_return: float = 0.0
    max_drawdown: float = 0.0
    sharpe: float = 0.0
    n_trades: int = 0
    win_rate: float = 0.0

    def to_dict(self) -> dict:
        return {
            "n_trades": self.n_trades,
            "total_return": round(self.total_return, 10),
            "max_drawdown": round(self.max_drawdown, 10),
            "sharpe": round(self.sharpe, 10),
            "win_rate": round(self.win_rate, 10),
            "trades": [
                {
                    "side": t.side, "entry_time": t.entry_time,
                    "entry_price": round(t.entry_price, 10),
                    "exit_time": t.exit_time,
                    "exit_price": None if t.exit_price is None else round(t.exit_price, 10),
                    "pnl": round(t.pnl, 10),
                }
                for t in self.trades
            ],
        }


def run_backtest(
    strategy: Strategy,
    df: pd.DataFrame,
    costs: Costs | None = None,
    bars_per_year: float = 25_200.0,
) -> BacktestResult:
    """Backtest t+1: sinal na barra t executa na abertura da barra t+1.

    df: colunas open/high/low/close/volume (float), ordenado por tempo.
    Determinístico: mesmo input → mesmo output, byte a byte (arredondamento
    fixo em to_dict).
    """
    costs = costs or Costs()
    if hasattr(strategy, "reset"):
        strategy.reset()
    n = len(df)
    opens = df["open"].tolist()
    closes = df["close"].tolist()

    result = BacktestResult()
    position = 0          # +1/-1/0
    entry_price = 0.0
    entry_time = ""
    cash = 1.0            # equity normalizada
    equity = []
    peak = 1.0
    max_dd = 0.0
    bar_rets = []
    prev_equity = 1.0

    for t in range(n - 1):
        # mark-to-market da barra atual
        mtm = cash * (1 + position * (closes[t] / entry_price - 1)) if position else cash
        equity.append(mtm)
        ret = mtm / prev_equity - 1 if prev_equity else 0.0
        bar_rets.append(ret)
        prev_equity = mtm
        peak = max(peak, mtm)
        max_dd = max(max_dd, (peak - mtm) / peak if peak else 0.0)

        signal = strategy.on_bar(df.iloc[: t + 1])
        # execução na abertura da próxima barra (t+1)
        px = opens[t + 1]
        if signal == 0:
            # sinal flat fecha posição aberta (bug corrigido: antes o
            # continue deixava a posição aberta para sempre)
            if position != 0:
                exit_px = costs.apply_sell(px) if position > 0 else costs.apply_buy(px)
                pnl = position * (exit_px / entry_price - 1)
                cash = cash * (1 + pnl)
                result.trades.append(
                    Trade(side=position, entry_time=entry_time, entry_price=entry_price,
                          exit_time=df.iloc[t + 1]["time"], exit_price=exit_px, pnl=pnl)
                )
                position = 0
            continue
        if position == 0 and signal != 0:
            position = signal
            entry_price = costs.apply_buy(px) if signal > 0 else costs.apply_sell(px)
            entry_time = df.iloc[t + 1]["time"]
        elif position != 0 and signal != position:
            # fecha posição anterior
            exit_px = costs.apply_sell(px) if position > 0 else costs.apply_buy(px)
            pnl = position * (exit_px / entry_price - 1)
            cash = cash * (1 + pnl)
            result.trades.append(
                Trade(side=position, entry_time=entry_time, entry_price=entry_price,
                      exit_time=df.iloc[t + 1]["time"], exit_price=exit_px, pnl=pnl)
            )
            position = 0
            # reabre na direção nova
            position = signal
            entry_price = costs.apply_buy(px) if signal > 0 else costs.apply_sell(px)
            entry_time = df.iloc[t + 1]["time"]

    # fecha posição remanescente no último fechamento
    if position != 0:
        exit_px = costs.apply_sell(closes[-1]) if position > 0 else costs.apply_buy(closes[-1])
        pnl = position * (exit_px / entry_price - 1)
        cash = cash * (1 + pnl)
        result.trades.append(
            Trade(side=position, entry_time=entry_time, entry_price=entry_price,
                  exit_time=df.iloc[-1]["time"], exit_price=exit_px, pnl=pnl)
        )
        position = 0

    result.equity = equity + [cash]
    result.total_return = cash - 1
    result.max_drawdown = max_dd
    mean_ret = sum(bar_rets) / len(bar_rets) if bar_rets else 0.0
    var = sum((r - mean_ret) ** 2 for r in bar_rets) / len(bar_rets) if bar_rets else 0.0
    std = var ** 0.5
    result.sharpe = (mean_ret / std) * (bars_per_year ** 0.5) if std > 0 else 0.0
    result.n_trades = len(result.trades)
    wins = sum(1 for t in result.trades if t.pnl > 0)
    result.win_rate = wins / len(result.trades) if result.trades else 0.0
    return result