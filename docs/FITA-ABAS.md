# Fita em abas (r59)

A janela da fita de negócios tem seis abas: **Negócios**, **Ordem Original**,
**Compradores**, **Vendedores**, **Saldo** e **Evolução no tempo**. Tudo
descreve o que já foi negociado; nada é previsão nem sinal.

## Filtros (valem para todas as abas)

| Filtro | O que faz |
|---|---|
| negócio | todos, compra, venda ou desconhecido (agressor oficial; nunca deduzido) |
| lote | regra (maior/igual, maior, igual, menor/igual, menor) e quantidade na base do ativo; 0 = sem filtro |
| período | sessão inteira, 60, 30, 15, 5 ou 1 minuto até o relógio da mesa, ou "a partir de agora" |
| corretora | código da corretora; só onde a fonte informa (B3). Na Binance fica vazio |
| realce ≥ | só na aba Negócios: destaca os negócios grandes |
| passo | só na Evolução: 10 s, 1, 5 ou 15 minutos |

Na Ordem Original a regra de lote vale para o total de cada linha; nas
outras abas, para cada negócio.

## As abas

- **Negócios:** a fita de sempre (últimos 140 que passam no filtro). Com
  corretora na fonte aparecem as colunas Compradora e Vendedora.
- **Ordem Original:** negócios seguidos do mesmo agressor, no mesmo segundo
  da bolsa (e da mesma corretora agressora, onde houver), viram uma linha:
  hora, agressor, quantidade total, preço médio, primeiro e último preço,
  número de negócios e financeiro. Um negócio do outro lado no meio separa as
  linhas. Mostra as 300 mais recentes.
- **Compradores / Vendedores:** por corretora (B3): %, volume financeiro,
  volume em quantidade, preço médio e negócios de quem comprou / vendeu.
  **Na Binance**, que não informa corretora, as linhas são faixas de
  tamanho do negócio em USDT (até 100, 100 a 1 mil, 1 mil a 10 mil, 10 mil a
  100 mil, 100 mil ou mais) e cada aba soma os agressores daquele lado.
- **Saldo:** por corretora: agressão compra, agressão venda, agressão
  líquida, passivo líquido (o que comprou e vendeu parado no livro) e saldo
  (comprado − vendido). Por faixa (Binance): agressão compra, venda e
  líquida; sem passivo; agressor desconhecido aparece à parte e fica fora do
  saldo.
- **Evolução no tempo:** o saldo acumulado ao longo da sessão, uma linha por
  corretora em destaque (as de maior saldo, em módulo) ou por faixa de
  tamanho na Binance.

Na B3 as faixas são em contratos (até 2, 2 a 5, 5 a 10, 10 a 50, 50 ou mais)
quando a fonte não traz corretora.

## Corretoras na gravação

Uma linha de negócio da fita pode trazer `"compradora": <código>` e
`"vendedora": <código>` (números). O conector da ProfitDLL é quem vai gravar
esses campos; a Binance não grava. Sem eles, tudo funciona por faixa.

## Para o agente de IA

- `flow.tape` (MCP, só leitura): qualquer aba de uma sessão gravada, com os
  mesmos filtros (`side`, `lot_rule`, `lot`, `window_ms`, `broker`), corte
  (`until_ms`, `until_line`), `step_ms` e `max_rows`.
- `desk.snapshot` traz a aba e o filtro que o operador está vendo.

Comando da mesa: `mesa_fita_abas { aba, filtro: {side, lot_rule, lot,
window_ms, since_ms, broker}, max, passo }`. O motor está em
`wt_core::fita_abas`.
