# Fita de negócios com filtro (Times & Trades)

A fita da mesa mostra os últimos 140 negócios. Acima da tabela há três
controles:

| Controle | O que faz |
|---|---|
| qtd mín | mostra só negócios com quantidade igual ou maior (na base do ativo: BTC, contratos...) |
| lado | todos, compra, venda ou desconhecido (agressor oficial; desconhecido nunca é deduzido) |
| realce ≥ | destaca em âmbar os negócios a partir desse tamanho (0 = sem realce) |

O filtro é só de exibição. Saldo acumulado da linha, métricas, velas, leitura
de agressão, alertas e backtest continuam usando todos os negócios. Com
filtro ligado, a fita procura para trás até 200 mil negócios para achar os
140 que passam; se chegar nesse limite, a nota ao lado diz até onde procurou.
Trocar de ativo zera as quantidades do filtro, porque a unidade muda.

Comando da mesa: `mesa_set_fita_filtro { filtro: { qtd_min_sats, lado,
realce_sats } }`; o estado traz `fita_filtro` (valores, `varridos` e
`limite_busca`) e cada linha da fita traz `grande`.

Desde a r59 a fita tem abas (Ordem Original, Compradores, Vendedores, Saldo,
Evolução), regra de lote (maior/igual, maior, igual, menor/igual, menor) e
período (60 a 1 minuto, ou a partir de agora). O filtro aceita também
`regra` e `janela_ms`. Detalhe em `docs/FITA-ABAS.md`.
