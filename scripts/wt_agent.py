"""Agente de IA de referência da WR Trade IA (AI-first, ponta a ponta).

Fluxo: lê candles do mercado -> calcula sinal de estratégia (cruzamento de
médias) -> se houver sinal e o kill switch estiver ligado, PROPÕE a operação
pelo workflow governado. Nunca aprova nem executa: a aprovação humana (código
de 6 dígitos) fica com você, pelo painel ou passando o código.

Este script é o modelo de como a sua IA local se conecta: fala com o wt_mcp
por stdio (MESMO protocolo MCP que qualquer cliente usa). Troque a estratégia
em `signal()` pela sua; o trilho risco -> aprovação -> recibo é o mesmo.

Uso:
    set WR_MT5_MCP_KEY=<token>
    python scripts/wt_agent.py --symbol WDOF27 --period M5 --fast 9 --slow 21
"""
import argparse
import json
import os
import subprocess
import sys
from datetime import datetime, timedelta, timezone

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN_CANDIDATES = [
    os.path.join(ROOT, "target", "release", "wt_mcp.exe"),
    os.path.join(ROOT, "target", "debug", "wt_mcp.exe"),
]


def sma(vals, n):
    if len(vals) < n:
        return None
    return sum(vals[-n:]) / n


def signal(closes, fast, slow):
    """Cruzamento de médias: retorna 'buy', 'sell' ou None (sem ação).

    Convenção t+1 honesta: usa só o prefixo fechado dos closes; compara a
    relação rápida/lenta atual com a anterior para detectar o cruzamento.
    """
    if len(closes) < slow + 1:
        return None, "dados insuficientes"
    f_now, s_now = sma(closes, fast), sma(closes, slow)
    f_prev, s_prev = sma(closes[:-1], fast), sma(closes[:-1], slow)
    if None in (f_now, s_now, f_prev, s_prev):
        return None, "médias indisponíveis"
    if f_prev <= s_prev and f_now > s_now:
        return "buy", f"rápida {f_now:.2f} cruzou acima da lenta {s_now:.2f}"
    if f_prev >= s_prev and f_now < s_now:
        return "sell", f"rápida {f_now:.2f} cruzou abaixo da lenta {s_now:.2f}"
    return None, f"sem cruzamento (r={f_now:.2f} s={s_now:.2f})"


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--symbol", default="WDOF27")
    ap.add_argument("--period", default="M5")
    ap.add_argument("--fast", type=int, default=9)
    ap.add_argument("--slow", type=int, default=21)
    ap.add_argument("--quantity", type=int, default=1)
    ap.add_argument("--multiplier", type=float, default=10.0, help="WDO=10, ação=1")
    ap.add_argument("--hours", type=int, default=24, help="janela de candles a buscar")
    ap.add_argument("--loop", action="store_true", help="reavalia a cada 60s")
    args = ap.parse_args()

    key = os.environ.get("WR_MT5_MCP_KEY", "")
    if not key:
        print("defina WR_MT5_MCP_KEY (token do MCP do MT5)", file=sys.stderr)
        sys.exit(1)
    binp = next((b for b in BIN_CANDIDATES if os.path.exists(b)), None)
    if not binp:
        print("wt_mcp.exe não encontrado; rode 'cargo build -p wt-core --bin wt_mcp'", file=sys.stderr)
        sys.exit(1)

    proc = subprocess.Popen(
        [binp, "--db", os.path.join(ROOT, "data", "governance.db")],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        env={**os.environ, "WR_MT5_MCP_KEY": key}, text=True, encoding="utf-8",
    )

    _id = 0
    def call(method, params=None, notify=False):
        nonlocal _id
        msg = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            msg["params"] = params
        if not notify:
            _id += 1
            msg["id"] = _id
        proc.stdin.write(json.dumps(msg) + "\n")
        proc.stdin.flush()
        return None if notify else json.loads(proc.stdout.readline())

    def tool(name, arguments):
        r = call("tools/call", {"name": name, "arguments": arguments})
        return json.loads(r["result"]["content"][0]["text"])

    call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                        "clientInfo": {"name": "wt-agent", "version": "0"}})
    call("notifications/initialized", notify=True)

    def evaluate_once():
        ks = tool("killswitch.get", {})
        if not ks.get("enabled"):
            print("[agente] kill switch DESLIGADO — não opero (fail-closed). Ligue pelo painel.")
            return
        now = datetime.now(timezone.utc)
        c = tool("market.candles", {
            "symbol": args.symbol, "period": args.period,
            "from": (now - timedelta(hours=args.hours)).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "to": now.strftime("%Y-%m-%dT%H:%M:%SZ"),
        })
        if "error" in c or not c.get("candles"):
            print(f"[agente] sem candles para {args.symbol} {args.period}: {c.get('error', 'vazio')}")
            return
        closes = [x["close_micros"] / 1_000_000 for x in c["candles"]]
        side, why = signal(closes, args.fast, args.slow)
        print(f"[agente] {args.symbol} {args.period}: {len(closes)} barras — {why}")
        if side is None:
            return
        last = closes[-1]
        p = tool("trade.propose", {
            "symbol": args.symbol, "side": side, "quantity": args.quantity,
            "ref_price_micros": int(last * 1_000_000),
            "contract_multiplier": args.multiplier,
            "rationale": f"SMA{args.fast}/{args.slow}: {why}",
            "source": "wt-agent-local",
        })
        if p.get("status") == "pending_approval":
            print(f"[agente] PROPUESTA {side} {args.quantity}x {args.symbol} @ {last:.2f}")
            print(f"[agente]   intent={p['intent_id']} código={p['approval_code']} (15 min)")
            print(f"[agente]   aprovar pelo painel (WR Trade IA) ou com o código; eu NÃO executo.")
        else:
            print(f"[agente] risco recusou: {p.get('reasons', p)}")

    try:
        if args.loop:
            while True:
                evaluate_once()
                import time
                time.sleep(60)
        else:
            evaluate_once()
    except KeyboardInterrupt:
        pass
    finally:
        proc.stdin.close()
        proc.wait(timeout=5)


if __name__ == "__main__":
    main()