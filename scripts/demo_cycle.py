"""Ciclo demo da Etapa 4: propose -> risco -> aprovação humana -> execução.

Fala com wt_mcp (stdio) num único processo, para que o desafio de
aprovação (memória) sobreviva entre as chamadas.
"""
import json
import os
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = os.path.join(ROOT, "target", "release", "wt_mcp.exe")

key = os.environ.get("WR_MT5_MCP_KEY", "")
if not key:
    print("defina WR_MT5_MCP_KEY", file=sys.stderr)
    sys.exit(1)

proc = subprocess.Popen(
    [BIN, "--db", os.path.join(ROOT, "data", "governance.db")],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=subprocess.DEVNULL,
    env={**os.environ, "WR_MT5_MCP_KEY": key},
    text=True,
    encoding="utf-8",
)

_id = 0
def call(method, params=None, notify=False):
    global _id
    msg = {"jsonrpc": "2.0", "method": method}
    if params is not None:
        msg["params"] = params
    if not notify:
        _id += 1
        msg["id"] = _id
    proc.stdin.write(json.dumps(msg) + "\n")
    proc.stdin.flush()
    if notify:
        return None
    line = proc.stdout.readline()
    return json.loads(line)

def tool(name, args):
    r = call("tools/call", {"name": name, "arguments": args})
    txt = r["result"]["content"][0]["text"]
    return json.loads(txt)

call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": {"name": "wt-demo-cycle", "version": "0"}})
call("notifications/initialized", notify=True)

# 1. o kill switch é liberado só na tela da WR (o MCP não tem essa porta)
ks = tool("killswitch.get", {})
print("killswitch:", ks)
if not ks.get("enabled"):
    print("libere a operação na tela da WR antes de rodar o ciclo"); sys.exit(1)

# 2. preço de referência: último close M5 de PETR4 hoje
from datetime import datetime, timezone
now = datetime.now(timezone.utc)
c = tool("market.candles", {
    "symbol": "PETR4", "period": "M5",
    "from": now.strftime("%Y-%m-%dT00:00:00Z"),
    "to": now.strftime("%Y-%m-%dT23:59:59Z"),
})
if "error" in c:
    print("candles erro:", c["error"]); sys.exit(1)
last_close = c["candles"][-1]["close_micros"] / 1_000_000
print(f"preco PETR4 ref: R$ {last_close:.2f} ({c['count']} candles)")

# 3. proposta (100 centilotes = 1,00 lote)
p = tool("trade.propose", {
    "symbol": "PETR4", "side": "buy", "quantity": 100,
    "ref_price_micros": int(last_close * 1_000_000),
    "contract_multiplier": 1.0,
    "rationale": "ciclo demo etapa 4",
    "source": "wt-demo-cycle",
})
print("proposta:", json.dumps(p, ensure_ascii=False))
if p.get("status") != "pending_approval":
    sys.exit(1)
intent_id = p["intent_id"]

# 4. aprovação humana: só na tela da WR. Aguarda o operador aprovar.
import time
print(f"aprove {intent_id} na tela da WR (aguardando até 5 min)...")
for _ in range(100):
    st = tool("trade.status", {"intent_id": intent_id}).get("status", "")
    if st.lower() == "approved":
        break
    if st.lower() == "rejected":
        print("rejeitada na tela"); sys.exit(1)
    time.sleep(3)
else:
    print("sem aprovação; encerrando"); sys.exit(1)

# 5. execução demo
e = tool("trade.execute", {"intent_id": intent_id})
print("execucao:", json.dumps(e, ensure_ascii=False))

# 6. estado final
print("status:", tool("trade.status", {"intent_id": intent_id}))

proc.stdin.close()
proc.wait(timeout=5)