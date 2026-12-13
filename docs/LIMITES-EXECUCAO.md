# Limites de execução (r16)

Checados no núcleo (`wt_core::governance::limits`) imediatamente antes de
cada envio, depois da aprovação do operador. Diferem do `RiskPolicy`, que
avalia a proposta: aqui entra o estado da conta no momento do envio.

| Campo | O que limita |
|---|---|
| `max_qty_per_order` | quantidade máxima por ordem (mesma unidade da intenção) |
| `max_position_per_symbol` | posição líquida máxima por ativo, em módulo, depois da ordem. Ordem que só reduz passa |
| `max_daily_loss_micros` | perda do dia em micros. Atingiu, para de enviar |
| `max_orders_per_minute` | envios nos últimos 60 s |
| `allowed_symbols` | lista de ativos. Vazia = nada passa |
| `session_start` / `session_end` | janela de envio, `HH:MM` no horário do pregão, seg a sex |
| `utc_offset_minutes` | fuso do pregão (B3 = `-180`, padrão) |

Arquivo: `data/limits.json` (o `wt_mcp` aceita `--limits`, a tela lê
`WR_LIMITS`). Sem arquivo vale o padrão conservador, que não libera nenhum
ativo. Arquivo inválido ou com campo desconhecido impede o programa de subir.

Exemplo:

```json
{
  "max_qty_per_order": 1,
  "max_position_per_symbol": 2,
  "max_daily_loss_micros": 300000000,
  "max_orders_per_minute": 3,
  "allowed_symbols": ["WDOF27", "WINZ26"],
  "session_start": "09:05",
  "session_end": "17:50",
  "utc_offset_minutes": -180
}
```

## Como cada dado é obtido

- **Posição:** `OrderGateway::net_position`. No MT5, soma das posições
  abertas do ativo (`type`/`action`, `volume`). Volume fracionário ou lado
  desconhecido = erro = não envia.
- **Resultado do dia:** patrimônio atual menos o patrimônio de referência do
  dia, gravado na primeira leitura do dia em `governance_day_equity`.
  Limitação: se a primeira leitura acontecer depois de uma perda, a
  referência já nasce menor. O conector da ProfitDLL vai trazer o resultado
  do dia direto da corretora.
- **Roteamento:** `OrderGateway::routing_ok`. No MT5, a conta precisa
  responder e não pode marcar `trade_allowed`/`trade_expert`/`connected` como
  falso. Os nomes desses campos precisam ser conferidos no MCP da XP.

## Envio único

`Approved → Submitting` é gravado de forma atômica, junto com a linha em
`governance_order_sends`, antes de chamar a corretora. Depois:
`Executed` (corretora confirmou) ou `Unknown` (erro no meio; a ordem pode ter
chegado). Nada sai de `Submitting`/`Unknown` sozinho: a reconciliação decide.
O id da intenção vai no comentário da ordem para casar na reconciliação.
