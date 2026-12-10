"""Leitura do data lake Parquet da WR Trade IA (wt-core)."""
from __future__ import annotations

from pathlib import Path

import pandas as pd

PRICE_COLS = ["open_micros", "high_micros", "low_micros", "close_micros"]


def load_candles(lake_root: str | Path, symbol: str, period: str) -> pd.DataFrame:
    """Lê todos os arquivos bars/<symbol>/<period>/**.parquet e devolve
    DataFrame ordenado por tempo, com preços em float (display/research).

    Colunas: time, open, high, low, close, tick_volume, volume, spread, source.
    """
    root = Path(lake_root) / "bars" / symbol / period
    files = sorted(root.glob("**/*.parquet"))
    if not files:
        raise FileNotFoundError(f"nenhum Parquet em {root}")
    frames = [pd.read_parquet(f) for f in files]
    df = pd.concat(frames, ignore_index=True)
    for col in PRICE_COLS:
        df[col.replace("_micros", "")] = df[col] / 1_000_000
    df = df.drop_duplicates(subset="time").sort_values("time").reset_index(drop=True)
    return df


def prices_df(df: pd.DataFrame) -> pd.DataFrame:
    """Cópia só com OHLCV em float — alvo das mutações do audit."""
    return df[["open", "high", "low", "close", "volume"]].copy()