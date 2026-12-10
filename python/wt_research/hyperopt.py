"""Hyperopt governado (Etapa 2, resto): busca de parâmetros com
re-validação independente e gate estatístico determinístico.

Princípios (portados do estudo open-source, vault
`wr-trade-lab-open-source-architecture.md`):

- **Busca ≠ validação.** O Optuna otimiza apenas no slice de TREINO.
  Cada candidato do topo é re-avaliado no slice de TESTE (holdout temporal
  que nunca viu a busca), partindo flat — avaliação out-of-sample honesta.
- **Gate estatístico, não LLM.** Só passa quem tem evidência mínima no teste:
  trades suficientes, retorno positivo, Sharpe positivo, drawdown contido.
  O veredicto é código determinístico e auditável.
- **Tudo registrado.** Cada study entra em `hyperopt_runs` no meta.db.
"""
from __future__ import annotations

import argparse
import json

import optuna
from optuna.samplers import TPESampler

from .backtest import Costs, run_backtest
from .lake import load_candles
from .store import open_store, record_hyperopt
from .strategies import DonchianBreakout, SmaCross

TRAIN_FRACTION = 0.7

# espaço de busca por família de estratégia
SPACES = {
    "sma_cross": {
        "fast": (5, 30),
        "slow": (30, 120),
    },
    "donchian": {
        "n": (10, 60),
        "m": (5, 30),
    },
}


def build(strategy: str, trial: optuna.Trial):
    p = SPACES[strategy]
    if strategy == "sma_cross":
        fast = trial.suggest_int("fast", *p["fast"])
        slow = trial.suggest_int("slow", max(p["slow"][0], fast * 2), p["slow"][1])
        return SmaCross(fast=fast, slow=slow), {"fast": fast, "slow": slow}
    if strategy == "donchian":
        n = trial.suggest_int("n", *p["n"])
        m = trial.suggest_int("m", max(p["m"][0], n // 3), min(p["m"][1], n))
        return DonchianBreakout(n=n, m=m), {"n": n, "m": m}
    raise ValueError(f"espaço desconhecido: {strategy}")


def objective(strategy: str, train_df):
    def obj(trial: optuna.Trial) -> float:
        strat, _ = build(strategy, trial)
        res = run_backtest(strat, train_df, Costs())
        # sem trades suficientes, Sharpe não é evidence: penaliza
        if res.n_trades < 10:
            return res.sharpe - 2.0 + 0.01 * res.n_trades
        return res.sharpe

    return obj


def gate(train: dict, test: dict) -> tuple[bool, list[str]]:
    """Gate estatístico determinístico sobre a re-validação out-of-sample."""
    reasons = []
    if test["n_trades"] < 15:
        reasons.append(f"evidência insuficiente no teste: {test['n_trades']} trades (< 15)")
    if test["total_return"] <= 0:
        reasons.append(f"retorno de teste negativo: {test['total_return']:.4f}")
    if test["sharpe"] <= 0:
        reasons.append(f"Sharpe de teste negativo: {test['sharpe']:.2f}")
    if test["max_drawdown"] > 0.20:
        reasons.append(f"drawdown de teste alto: {test['max_drawdown']:.2%}")
    return (not reasons), reasons


def run_study(
    df,
    strategy: str,
    trials: int = 60,
    seed: int = 42,
    top_k: int = 5,
) -> dict:
    n = len(df)
    cut = int(n * TRAIN_FRACTION)
    train_df = df.iloc[:cut].reset_index(drop=True)
    test_df = df.iloc[cut:].reset_index(drop=True)

    optuna.logging.set_verbosity(optuna.logging.WARNING)
    study = optuna.create_study(direction="maximize", sampler=TPESampler(seed=seed))
    study.optimize(objective(strategy, train_df), n_trials=trials, show_progress_bar=False)

    # re-validação independente: top-K do treino, medidos no holdout
    ranked = sorted(study.trials, key=lambda t: (t.value or 0), reverse=True)[:top_k]
    candidates = []
    any_pass = False
    for t in ranked:
        strat, params = build(strategy, t)
        train_res = run_backtest(strat, train_df, Costs())
        test_res = run_backtest(strat, test_df, Costs())
        train_m = train_res.to_dict()
        test_m = test_res.to_dict()
        passed, reasons = gate(train_m, test_m)
        any_pass = any_pass or passed
        candidates.append(
            {"params": params, "train": _compact(train_m), "test": _compact(test_m),
             "gate_passed": passed, "gate_reasons": reasons}
        )

    return {
        "strategy": strategy,
        "trials": trials,
        "seed": seed,
        "bars_total": n,
        "bars_train": cut,
        "bars_test": n - cut,
        "verdict": "PASS" if any_pass else "NO_STRATEGY",
        "candidates": candidates,
    }


def _compact(m: dict) -> dict:
    return {
        "n_trades": m["n_trades"],
        "total_return": round(m["total_return"], 4),
        "max_drawdown": round(m["max_drawdown"], 4),
        "sharpe": round(m["sharpe"], 3),
        "win_rate": round(m["win_rate"], 3),
    }


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--symbol", default="WDOF27")
    ap.add_argument("--period", default="M5")
    ap.add_argument("--strategy", default="sma_cross", choices=list(SPACES))
    ap.add_argument("--trials", type=int, default=60)
    ap.add_argument("--db", default="../data/meta/wt.db")
    ap.add_argument("--lake", default="../data/lake")
    args = ap.parse_args()

    df = load_candles(args.lake, args.symbol, args.period)
    report = run_study(df, args.strategy, trials=args.trials)
    print(json.dumps(report, indent=2, ensure_ascii=False))

    conn = open_store(args.db)
    rid = record_hyperopt(
        conn, args.symbol, args.period, args.strategy, args.trials,
        report["verdict"], json.dumps(report, ensure_ascii=False),
    )
    print(f"registrado: hyperopt_run {rid} | verdict {report['verdict']}")


if __name__ == "__main__":
    main()