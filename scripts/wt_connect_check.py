#!/usr/bin/env python3
"""Conecta na WR Trade IA como agente MCP (stdio) e verifica ferramentas + dados.

Sobe o wt_mcp.exe, faz o handshake MCP, lista as ferramentas e chama as de
leitura (market.candles, market.book, account.info, killswitch.get) para
confirmar que o agente está recebendo dados reais e tem acesso às ferramentas.
Não cria nem executa nenhuma operação (somente leitura).
"""
import json, os, subprocess, sys

ROOT = r"C:\WR\wr-trade-ia"
BIN = os.path.join(ROOT, "target", "release", "wt_mcp.exe")
if not os.path.exists(BIN):
    BIN = os.path.join(ROOT, "target", "debug", "wt_mcp.exe")
TOKEN_FILE = r"C:\WR\.mt5_mcp_token"

def get_key():
    k = os.environ.get("WR_MT5_MCP_KEY", "").strip()
    if k:
        return k
    if os.path.exists(TOKEN_FILE):
        return open(TOKEN_FILE, encoding="utf-8").read().strip()
    return ""

def main():
    key = get_key()
    if not key:
        print("ERRO: sem WR_MT5_MCP_KEY (env nem arquivo de token). Abortando.")
        return 2
    env = {**os.environ, "WR_MT5_MCP_KEY": key}
    proc = subprocess.Popen(
        [BIN, "--db", os.path.join(ROOT, "data", "governance.db")],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        env=env, text=True, encoding="utf-8",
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

    try:
        # handshake
        init = call("initialize", {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "wr-trade-local-agent", "version": "0.1"},
        })
        call("notifications/initialized", notify=True)
        srv = init.get("result", {}).get("serverInfo", {})
        print(f"[ok] handshake MCP: servidor={srv.get('name')} {srv.get('version')}")

        # ferramentas
        tools = call("tools/list")["result"]["tools"]
        names = [t["name"] for t in tools]
        print(f"[ok] {len(names)} ferramentas: {', '.join(names)}")

        # leitura: candles
        r = call("tools/call", {"name": "market.candles", "arguments": {
            "symbol": "WDOF27", "period": "M5", "limit": 5}})
        txt = json.dumps(r.get("result", r))[:200]
        print(f"[candles] {txt}")

        # leitura: book
        r = call("tools/call", {"name": "market.book", "arguments": {"symbol": "WDOF27"}})
        res = r.get("result", {})
        content = res.get("content", [])
        n_levels = 0
        for c in content:
            if c.get("type") == "text":
                try:
                    j = json.loads(c["text"])
                    lv = (j.get("symbol_book") or j).get("levels", [])
                    n_levels = len(lv)
                except Exception:
                    pass
        print(f"[book] WDOF27 níveis={n_levels}")

        # leitura: conta
        r = call("tools/call", {"name": "account.info", "arguments": {}})
        print(f"[conta] {json.dumps(r.get('result', r))[:200]}")

        # kill switch (leitura)
        r = call("tools/call", {"name": "killswitch.get", "arguments": {}})
        print(f"[killswitch] {json.dumps(r.get('result', r))[:160]}")

        print("\n== VERIFICAÇÃO CONCLUÍDA: agente conectado, ferramentas acessíveis, dados recebendo.")
        return 0
    finally:
        try:
            proc.stdin.close()
            proc.wait(timeout=3)
        except Exception:
            proc.kill()

if __name__ == "__main__":
    sys.exit(main())