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
| `--sessoes` | `./data/sessoes` | raiz das sessões gravadas da mesa (uma pasta por sessão com `fita-raw.jsonl` e `captura.json`), lida por `flow.*` |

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
- `orders.list` — ordens como o núcleo as conhece: estado, executado, preço médio (r17)
- `flow.sessions` — sessões gravadas da mesa disponíveis na raiz `--sessoes` (r23)
- `flow.aggression` — leitura de agressão de uma sessão gravada: saldo, rajadas
  por tipo, absorção cruzada com o livro e tendência pelo fluxo (r23). Argumentos:
  `session` (nome da pasta), `until_ms` ou `until_line` (corte opcional) e
  `max_bursts`. Usa as mesmas regras da mesa (`wt_core::fita_mesa`): sessão
  bloqueada na mesa volta como erro aqui. Caminho fora da raiz é recusado,
  inclusive por link. É leitura descritiva: absorção é hipótese, não é
  previsão nem recomendação, e nenhuma dessas ferramentas propõe ou envia ordem.
- `flow.alerts` — alertas de fluxo de uma sessão gravada (r30): os mesmos avisos
  da mesa (iniciativa grande, absorção, absorção com parede no livro, varredura,
  mudança de tendência pelo fluxo), recalculados da fita na ordem de chegada.
  Argumentos: `session`, `until_ms` ou `until_line`, `max_alerts` (padrão 50,
  máximo 500) e `rules` (opcional; liga ou desliga cada alerta e o intervalo
  entre repetições; o que faltar fica no padrão da mesa). Cada alerta tem a hora
  em que a rajada resolveu, nunca antes. Alerta é leitura do que já aconteceu,
  não sinal de entrada.
- `flow.indicators` — indicadores de fluxo de uma sessão gravada (r57): Força de
  Agressão por vela (compradores, vendedores e delta), saldo acumulado e médias
  móveis. Argumentos: `session`, `period_ms` (1000 a 86400000, padrão 60000),
  `volume_type` (`quantidade`, `financeiro` ou `negocios`), `reset`
  (`automatico`, `diario`, `anual` ou `total`), `average` (`{type, n}` com
  `aritmetica`, `exponencial`, `wilder` ou `ponderada` e n de 2 a 500),
  `timezone_offset_ms` (padrão: o do mercado, B3 −3 h e Binance UTC),
  `until_ms`/`until_line` e `max_candles` (padrão 100, máximo 2000). Mesmo
  cálculo que a mesa mostra (`wt_core::indicadores_fluxo`); agressor
  desconhecido fica fora do saldo.
- `desk.snapshot` — o que está na tela do operador nessa sessão (r57): níveis e
  desenhos do gráfico, Fibonacci, Calculadora Pivot, regras de coloração,
  alertas de preço disparados e as opções da Força de Agressão. A mesa grava
  `<sessão>/agente-mesa.json` quando algo muda; o MCP só lê. Sem o arquivo, a
  resposta pede para abrir a sessão na mesa. Não é ordem nem sinal. Desde a r58 traz também
  `monitor` (abas do Monitor de cotações, cotações da aba aberta e a linha da
  sessão). Desde a r60 traz `super_dom` (modo de centralização, colunas
  visíveis e regra de destaque por lote).
- `flow.tape` — fita em abas de uma sessão gravada (r59): `tab` =
  `ordem_original`, `compradores`, `vendedores`, `saldo` ou `evolucao`;
  filtros `side`, `lot_rule` + `lot` (quantidade × 1e8), `window_ms`,
  `broker`; corte `until_ms`/`until_line`; `step_ms` (evolução) e `max_rows`
  (padrão 100, máximo 5000). Agrupa por corretora onde a fonte informa (B3) e
  por tamanho do negócio na Binance, dizendo isso em `agrupado`. Não é
  previsão nem sinal.
- `market.quotes` — cotações públicas das últimas 24 h na Binance à vista (r58):
  `symbols` com 1 a 50 símbolos. Devolve último, variação, abertura,
  fechamento anterior, máxima, mínima, VWAP, melhores ofertas, volume,
  financeiro (como texto, em unidades × 10⁸) e negócios. Sem conta e sem
  chave; precisa de internet na máquina do MCP. Não é previsão nem
  recomendação.

**Simulador da mesa** (r61; nunca sai da mesa, nunca vai a corretora):
- `sim.order` — pede uma ordem ao simulador da sessão aberta na mesa.
  Argumentos: `session`, `action` (`order`, `cancel` ou `flatten`), `symbol`,
  `side` (`buy`/`sell`), `qty` (inteiro × 1e8), `type` (`market`, `limit` ou
  `stop`), `price_micros` (limite e stop), `order` (id a cancelar, ex. `S3`),
  `reason` (**obrigatório**, até 1000 caracteres) e `data` (objeto com os
  dados que embasaram o pedido, até 4000 caracteres). Volta o id do pedido.
  Precisa da sessão aberta na mesa. No modo padrão o pedido vira proposta
  que o operador aprova na tela; no modo *sozinho com limites*, que só se
  liga na tela, vai direto ao simulador se passar nos limites da tela.
- `sim.status` — decisão de um pedido (`request_id`) ou, sem id, o modo, os
  limites, a perda do dia e o registro do agente.
- Detalhe: `docs/AGENTE-SIMULADOR.md`.

**Operação governada** (o trilho de segurança é fixo):
- `killswitch.get` — só leitura. Liberar e acionar o kill switch é na tela da WR
- `trade.propose` — propõe uma operação (IA/cientista podem; **nunca executa**).
  Desde a r17 aceita `order_type` (`market`, `limit`, `stop_limit`),
  `limit_price_micros` e `stop_price_micros`; o operador aprova exatamente
  esse tipo e esses preços
- `trade.status` — consulta o estado de uma intenção e da ordem que ela gerou
- `trade.execute` — envia só o que o operador já aprovou na tela

Não existem `trade.approve` nem `killswitch.set` no MCP (r16). O servidor abre
o banco de governança como **agente** e não consegue aprovar, rejeitar nem
religar a operação, nem recebe código de aprovação.

## O contrato de segurança (não negociável)

```
IA propõe  →  risco decide  →  operador aprova NA TELA  →  limites no núcleo  →  envio único  →  recibo
```

- A IA **lê tudo** sem restrição.
- A IA **propõe**; ela **não aprova**. Quem aprova é o operador na tela da WR
  (Tauri): a tela gera um código de confirmação de 2 minutos, que fica só na
  memória dela, e o operador digita de volta.
- Antes de cada envio o núcleo confere kill switch, roteamento e os limites
  de `docs/LIMITES-EXECUCAO.md`. Qualquer dado ausente = **nada passa**.
- Cada intenção aprovada vira no máximo uma ordem. Se o envio falhar no meio,
  a intenção fica `unknown` e precisa ser conferida na corretora.
- Acionar o kill switch na tela bloqueia novos envios e cancela as ordens
  abertas.
- Tudo vai para trilha de auditoria append-only.

**Limite conhecido:** o papel de agente é aplicado pelo código. Um agente com
acesso direto ao arquivo `governance.db` ou ao terminal ainda conseguiria
editá-lo. Para isolamento real, rode o `wt_mcp` com um usuário do Windows que
só tenha leitura na pasta da tela, ou separe os bancos.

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