# Motor de ordens (r17, etapa 2 da camada de execução)

Data: 2026-12-13. Autor: Claude (branch `claude/motor-ordens`, empilhada
sobre `claude/seguranca-mcp`).

## Decisão

A intenção aprovada e a ordem na corretora passam a ser coisas separadas.

- **Intenção** (`governance_order_intents`): o que o operador liberou na
  tela. Agora guarda também o tipo de ordem e os preços (`order_type`,
  `limit_price_micros`, `stop_price_micros`). Estados: Draft → Approved →
  Submitting → Executed (enviada) | Rejected (recusa clara da corretora) |
  Unknown (sem confirmação).
- **Ordem** (`orders` + histórico `order_events`): o que existe na
  corretora. Tem id da corretora, executado, saldo, preço médio e um estado
  que muda por relatos. Uma intenção gera no máximo uma ordem; o id da
  ordem é o id da intenção (vai como ClOrdID/comentário e é a chave da
  reconciliação).

Código próprio. NautilusTrader e vn.py serviram só de referência de
desenho (separar intenção de ordem, reconciliar ao conectar, gateway por
corretora). Nenhum trecho foi copiado.

## Peças (`crates/wt-core/src/orders/`)

| arquivo | o que faz |
|---|---|
| `model.rs` | tipos: mercado, limite, stop-limite; pedido, alteração, zerar; estados normalizados; relato da corretora |
| `profit_status.rs` | tradução de todos os códigos da ProfitDLL (status 0–18 e 200–207, tipo, lado, resultado de mensagem) |
| `state.rs` | máquina de estados da ordem |
| `broker.rs` | interface `Broker` e o adaptador do MT5 (`GatewayBroker`) |
| `journal.rs` | tabelas `orders` e `order_events` no mesmo `governance.db` |
| `engine.rs` | `OrderEngine`: enviar, alterar, cancelar, cancelar tudo, zerar, aplicar relatos, reconciliar |

## Regras da máquina de estados

- Execução nunca diminui; relato com menos execução ou `EventID` menor é velho e é descartado.
- Estado final (executada, cancelada, recusada, vencida) não reabre; relato contrário vira conflito no histórico.
- Aceita não volta para enviada.
- Com execução e ainda aberta, o estado é parcial. Os parciais finais da DLL
  (15, 17, 18) viram cancelada, vencida ou recusada e guardam o executado.
- Cada aumento de execução gera uma execução com preço deduzido do médio
  antes e depois. Sem médio anterior, o preço fica vazio (não inventa).
- Código da DLL que o manual não lista vira `unknown`, nunca um estado otimista.

## Comandos

| comando | quem | observação |
|---|---|---|
| enviar | executor (intenção aprovada) | grava antes de enviar; recusa clara = `rejected`; dúvida = `unknown`, sem reenvio |
| alterar | só operador | quantidade entre o executado e a aprovada; preços validados |
| cancelar | qualquer papel | só reduz risco |
| cancelar tudo | kill switch | conta inteira ou por ativo |
| zerar posição | só operador | ProfitDLL `SendZeroPositionV2` (etapa 4) |

## Reconciliação ao conectar

`OrderEngine::reconcile(ativos)`:
1. pede à corretora todas as ordens do dia e aplica cada uma;
2. ordem que só a corretora conhece entra como **externa** (`ext-<id>`), e a WR não a altera;
3. ordem aberta aqui que a corretora não listou vira `unknown` (conferir);
4. intenção em `unknown` com ordem encontrada é resolvida (executada ou recusada);
5. lê a posição de cada ativo pedido.

Na tela: botão "conferir com a corretora" no painel de ordens.

## Limites conhecidos

- O MT5 via MCP continua só com ordem a mercado. Limite e stop-limite são
  recusados antes de marcar o envio; alterar, cancelar uma ordem, listar
  ordens e zerar respondem "não suportado" em vez de fingir. Isso muda com
  o conector ProfitDLL (etapa 4).
- O preço de cada execução vem do preço médio. A fita com corretora
  compradora e vendedora (BuyAgent/SellAgent) continua vindo do callback de
  negócios, separado, e não foi alterada.
- A posição local não é recalculada a partir das execuções (falta a posição
  de abertura do dia); a reconciliação mostra a posição da corretora.

## Testes

`cargo test -p wt-core`: 113 testes da biblioteca (30 novos do motor),
9 de fluxo, 2 do MCP real. `cargo test -p wt-ui`: 3. Nada roda contra
corretora real: os testes usam uma corretora falsa em memória.
