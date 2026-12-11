# Conectar sua IA local à WR Trade IA

A plataforma expõe um **servidor MCP por stdio** (`wt_mcp`). Qualquer cliente
MCP (sua IA local, Claude Desktop, Cursor, um agente próprio) conecta nele e
ganha as mesmas ferramentas — leitura irrestrita de mercado e operação
sempre governada.

## Subir o servidor

O binário é `target/release/wt_mcp.exe` (ou `debug`). Argumentos:

| Flag | Padrão | O que é |
|---|---|---|
| `--endpoint` | `http://127.0.0.1:22346/mcp` | MCP do MT5 da XP (fonte de dados/ordens) |
| `--db` | `./data/governance.db` | banco do workflow governado |

Variável de ambiente **obrigatória**:

| Variável | O que é |
|---|---|
| `WR_MT5_MCP_KEY` | token do MCP do MT5 (o mesmo de `C:\WR\.mt5_mcp_token`) |

Exemplo subindo à mão:

```bash
export WR_MT5_MCP_KEY=<token>
./target/release/wt_mcp.exe --db ./data/governance.db
```

## Configurar num cliente MCP

Exemplo de entrada de servidor MCP (stdio) — serve para Claude Desktop,
Cursor ou cliente próprio:

```json
{
  "mcpServers": {
    "wr-trade-ia": {
      "command": "C:/WR/wr-trade-ia/target/release/wt_mcp.exe",
      "args": ["--db", "C:/WR/wr-trade-ia/data/governance.db"],
      "env": { "WR_MT5_MCP_KEY": "<token>" }
    }
  }
}
```

> O token não vai para o chat nem para o repositório. Leia de um arquivo local
> ou de variável de ambiente do sistema; o `.env` da WR Trade Pro e o
> `C:\WR\.mt5_mcp_token` já o contêm.

## Ferramentas que sua IA recebe

**Leitura irrestrita** (pode usar à vontade):
- `market.candles` — candles por símbolo/período/janela
- `market.ticks` — ticks/histórico de preços
- `market.book` — livro de ofertas (DOM)
- `account.info` — conta conectada (corretora, tipo, equity)

**Operação governada** (o trilho de segurança é fixo):
- `killswitch.get` / `killswitch.set` — liga/desliga (desligado = nada passa)
- `trade.propose` — propõe uma operação (IA/cientista podem; **nunca executa**)
- `trade.status` — consulta o estado de uma intenção
- `trade.approve` — aprovação humana com código de 6 dígitos (15 min, uso único)
- `trade.execute` — executa só o que já está `Approved`

## O contrato de segurança (não negociável)

```
IA propõe  →  motor de risco decide  →  humano aprova (código)  →  executa  →  recibo
```

- A IA **lê tudo** sem restrição.
- A IA **propõe**; ela **não aprova nem executa**. Quem aprova é o humano,
  com o código de 6 dígitos gerado no ato.
- Kill switch desligado, carteira indisponível ou risco reprovado = **nada
  passa** (fail-closed).
- Tudo vai para trilha de auditoria append-only.

## Agente de referência

`scripts/wt_agent.py` é um cliente completo de exemplo: conecta no `wt_mcp`,
lê candles, calcula sinal (SMA cross, trocável em `signal()`), e **propõe** se
houver sinal e o kill switch estiver ligado. Rode:

```bash
export WR_MT5_MCP_KEY=<token>
python scripts/wt_agent.py --symbol WDOF27 --period M5 --fast 8 --slow 50
# ou em loop, reavaliando a cada 60s:
python scripts/wt_agent.py --symbol WDOF27 --period M5 --loop
```

Troque a estratégia em `signal()` pela sua. O trilho risco → aprovação →
recibo é o mesmo, independentemente de quem propõe.