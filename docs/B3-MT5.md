# WIN e WDO pelo MT5 (só agressor oficial)

A mesa lê minicontratos da B3 (WIN, WDO) a partir do MetaTrader 5 que já
roda no PC, pelo servidor MCP local do MT5. É leitura apenas: nenhuma ordem
é enviada ao MT5 e nenhuma conta de corretora é usada pela mesa.

## Regra do agressor

O lado agressor vem **só** das flags do tick do MT5:

| Flags do tick | Agressor |
|---|---|
| LAST (8) e BUY (32), sem SELL | compra |
| LAST (8) e SELL (64), sem BUY | venda |
| LAST com BUY e SELL, ou sem nenhum dos dois | desconhecido |
| sem LAST | não é negócio (só mudou bid/ask), fica de fora |

O desconhecido entra no volume e fica fora do saldo de agressão, como no
resto da mesa. Nunca se deduz o lado pela vela, pelo bid/ask ou pelo preço.
Se o servidor MCP devolver ticks **sem** o campo `flags`, o gravador para na
hora com o motivo escrito em `captura.json`, em vez de adivinhar. Nesse caso,
aponte uma ferramenta que traga as flags com `--ferramenta-ticks <nome>`.

## Gravar uma sessão (PowerShell, no PC)

```powershell
cd "D:\WR Trade IA\wr-trade-ia"
cargo build -p wt-core --bin wt_gravar_b3
$env:WR_MT5_MCP_KEY = Get-Content C:\WR\.mt5_mcp_token
cargo run -p wt-core --bin wt_gravar_b3 -- --simbolo WDOF27 --segundos 600
```

A chave fica só na variável de ambiente; nada dela vai para o repositório.
A pasta padrão é `data/b3/<símbolo>-<UTC>` (fora do git). Opções:
`--saida`, `--segundos` (0 = até Ctrl+C), `--livro-ms`, `--ticks-ms`,
`--endpoint` (padrão `http://127.0.0.1:22346/mcp` ou `WR_MT5_ENDPOINT`),
`--tick` e `--valor-ponto` (obrigatórios para contratos fora de WIN/WDO).

Arquivos gravados: `ativo.json`, `fita-raw.jsonl` (livro em fotos completas
e negócios, uma linha por evento) e `captura.json` (resumo e falhas). A fita
tem o mesmo formato da Binance, então replay, backtest, Super DOM, mapa de
calor e alertas abrem a gravação sem mudança.

## Ao vivo pela mesa

Com `wt_gravar_b3` compilado (fica ao lado do executável da mesa), digite o
símbolo, por exemplo `WDOF27`, no campo ao lado de **Ao vivo** e clique. A
mesa usa o gravador do MT5 para WIN/WDO e a captura da Binance para os
demais símbolos. Se o gravador não estiver compilado, a mesa mostra um
bloqueio com o comando de compilação.

## O que muda na tela para a B3

| Parte | B3 |
|---|---|
| Preço | em pontos, passo do contrato (WIN 5, WDO 0,5) |
| Quantidade | contratos inteiros; o simulador recusa frações |
| Resultado simulado | em reais: pontos × valor do ponto (WIN R$ 0,20, WDO R$ 10) |
| Limiares de leitura | os padrões de demonstração, sem reescala pelo BTC |

## Limites

- Sem acesso ao MT5 na nuvem: a gravação real só roda no PC.
- O livro do MT5 vem em fotos completas a cada `--livro-ms`; não é
  incremental como o da Binance.
- Nada de ordens reais nem conta de corretora.
