"""Persistência de research runs no SQLite de metadados (mesmo db do wt-core)."""
from __future__ import annotations

import sqlite3
from pathlib import Path

SCHEMA = """
CREATE TABLE IF NOT EXISTS backtest_runs (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    symbol      TEXT NOT NULL,
    period      TEXT NOT NULL,
    strategy    TEXT NOT NULL,
    bars        INTEGER NOT NULL,
    n_trades    INTEGER NOT NULL,
    total_return REAL NOT NULL,
    max_drawdown  REAL NOT NULL,
    sharpe      REAL NOT NULL,
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS hyperopt_runs (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    symbol      TEXT NOT NULL,
    period      TEXT NOT NULL,
    strategy    TEXT NOT NULL,
    trials      INTEGER NOT NULL,
    verdict     TEXT NOT NULL,
    report_json TEXT NOT NULL,
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS lookahead_audits (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    symbol      TEXT NOT NULL,
    period      TEXT NOT NULL,
    strategy    TEXT NOT NULL,
    verdict     TEXT NOT NULL,
    report_json TEXT NOT NULL,
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);
"""


def open_store(meta_db: str | Path) -> sqlite3.Connection:
    conn = sqlite3.connect(str(meta_db))
    conn.executescript(SCHEMA)
    return conn


def record_backtest(conn: sqlite3.Connection, symbol: str, period: str,
                    strategy: str, bars: int, result: dict) -> int:
    cur = conn.execute(
        "INSERT INTO backtest_runs (symbol, period, strategy, bars, n_trades,"
        " total_return, max_drawdown, sharpe) VALUES (?,?,?,?,?,?,?,?)",
        (symbol, period, strategy, bars, result["n_trades"],
         result["total_return"], result["max_drawdown"], result["sharpe"]),
    )
    conn.commit()
    return cur.lastrowid


def record_hyperopt(conn: sqlite3.Connection, symbol: str, period: str,
                    strategy: str, trials: int, verdict: str,
                    report_json: str) -> int:
    cur = conn.execute(
        "INSERT INTO hyperopt_runs (symbol, period, strategy, trials, verdict,"
        " report_json) VALUES (?,?,?,?,?,?)",
        (symbol, period, strategy, trials, verdict, report_json),
    )
    conn.commit()
    return cur.lastrowid


def record_audit(conn: sqlite3.Connection, symbol: str, period: str,
                 strategy: str, report_json: str) -> int:
    import json
    verdict = json.loads(report_json)["verdict"]
    cur = conn.execute(
        "INSERT INTO lookahead_audits (symbol, period, strategy, verdict, report_json)"
        " VALUES (?,?,?,?,?)",
        (symbol, period, strategy, verdict, report_json),
    )
    conn.commit()
    return cur.lastrowid