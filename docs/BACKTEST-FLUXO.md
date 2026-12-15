# Backtest de estratégias de fluxo na mesa (r28)

Testa uma estratégia de fluxo na gravação carregada na mesa, pelo mesmo
caminho governado do backtest do r18 (proposta, risco, aprovação em memória,
executor, motor de ordens, corretora simulada). Nada sai da máquina: não há
conta, chave nem envio a corretora.

Resultado sobre gravação passada não é previsão nem recomendação.

## Como usar

Botão **backtest** na barra da mesa. Escolha a estratégia, ajuste os
parâmetros e clique em **rodar na gravação**. O resultado traz:

- quantidade de operações, acertos, resultado bruto, custos e líquido em
  USDT, maior queda da curva, fator de lucro e posição no fim;
- curva do resultado acumulado;
- tabela das operações com o motivo da entrada e da saída;
- as execuções no gráfico de candles (triângulos amarelos), no mesmo eixo de
  recepção local. A caixa "execuções no gráfico" liga e desliga.

Roda só numa gravação fechada (com fim de coleta). No ao vivo, carregue a
gravação depois que a captura terminar.

## Sem tela (r41)

Para rodar no PC sem abrir a mesa, numa gravação com livro e fim de coleta:

```powershell
cd "D:\WR Trade IA\wr-trade-ia"
# 1) gravar uma hora de BTCUSDT com livro (dados públicos, sem conta)
python scripts\binance_livro_capture.py --simbolo BTCUSDT --seconds 3600 --outdir data\binance\livro-backtest
# 2) backtest com os padrões da tela, ou mudando só o que quiser
cargo run --locked -p wt-mesa -- backtest --pasta data\binance\livro-backtest
cargo run --locked -p wt-mesa -- backtest --pasta data\binance\livro-backtest --estrategia iniciativa
cargo run --locked -p wt-mesa -- backtest --pasta data\binance\livro-backtest --estrategia absorcao_reversao
```

`--estrategia` evita aspas. Para mudar outros campos, use `--params` com um
objeto JSON (no PowerShell 5, escape as aspas: `--params '{\"alvo_ticks\":500}'`).

`--params` aceita só os campos da tela (`estrategia` = `seguir_saldo`,
`iniciativa` ou `absorcao_reversao`, `quantidade_sats`, `janela_s`,
`limiar_sats`, `so_grande`, `so_parede`, `alvo_ticks`, `stop_ticks`,
`tempo_max_s`, `pausa_s`, `latencia_ms`, `taxa_bps`, `alvo_min_custo_pct`,
`stop_min_custo_pct`, `sem_entrada_no_fim`); campo desconhecido é
erro. A saída é o mesmo JSON do botão da mesa (teste garante que são iguais).
O arquivo diário da Binance só tem negócios, sem livro, então não serve para
este backtest: a estratégia executa contra o livro gravado.

## Custo e posição aberta no fim (r46)

A primeira hora gravada no PC (14/12, BTCUSDT, 274 mil negócios) mostrou que
com alvo e stop de 10 USDT por BTC nenhuma operação dava lucro líquido: em
0,01 BTC o alvo rendia 0,10 USDT e a ida e volta custava perto de 1 USDT.
Duas mudanças tratam isso:

- **Alvo e stop acima do custo.** O custo de ida e volta em passos de preço
  é 2 × taxa por lado × preço do primeiro negócio. O alvo usado fica em pelo
  menos `alvo_min_custo_pct` desse custo (padrão 200, ou seja 2×) e o stop
  em pelo menos `stop_min_custo_pct` (padrão 100). Com 0 o valor digitado
  vale como está. O resumo traz `custo_ida_volta_ticks`, `alvo_efetivo_ticks`
  e `stop_efetivo_ticks`, e a lista `avisos` diz quando o alvo subiu ou
  quando ele não cobre o custo. Na tela: caixa **alvo e stop acima do custo**.
- **Fim da gravação.** Com `sem_entrada_no_fim` (padrão ligado; caixa **sem
  entrada perto do fim**), a estratégia não abre posição quando falta menos
  que `tempo_max_s` para o fim da gravação. Se mesmo assim sobrar posição,
  ela sai em `operacao_aberta`, avaliada no último negócio com o custo de
  saída estimado, fora de `operacoes` e de `acertos`. O resumo traz também
  `resultado_liquido_com_aberta_micros`.

Isto só corrige a conta; não diz que alguma estratégia ganha dinheiro.

## Estratégias

Todas entram e saem a mercado, varrendo o livro gravado, com uma posição por
vez e a quantidade escolhida.

- **Seguir o saldo de agressão**: soma a agressão de compra menos a de venda
  na janela (só agressor oficial; desconhecido fica fora). Saldo acima do
  mínimo compra; abaixo do mínimo negativo vende.
- **Seguir a iniciativa grande**: entra no lado da rajada marcada como
  iniciativa (o preço andou com a agressão).
- **Contra a agressão absorvida**: entra contra a rajada marcada como
  absorvida. Opção de exigir parede visível no livro. Absorção é hipótese.

As marcas são as mesmas do gráfico e dos alertas (r24 a r26). A estratégia
só vê a marca quando a rajada resolve, nunca antes.

Saída pelo que vier primeiro: alvo, stop (em USDT pelo último negócio contra
o preço médio) ou tempo máximo. Depois de cada saída, a pausa evita entrar
de novo na mesma hora.

## Como funciona por dentro

- `wt_core::backtest::fluxo::backtest_fita(fita, meta, ate, params)`: valida
  a sessão com o mesmo portão da mesa, lê a fita linha a linha, alimenta a
  leitura de agressão e a corretora simulada e decide a cada negócio contado.
- Ordem pendente sem resposta em 2 s é dada como resolvida. Entrada sem
  execução não vira operação. Marcas que resolvem enquanto há ordem pendente
  são descartadas, para não entrar atrasado.
- As operações são montadas pelas execuções reais da simulação (preço médio
  quando a varredura pega mais de um nível) e fecham quando a posição volta
  a zero.
- Custo: pontos-base por lado sobre o primeiro preço da gravação (10 bps é a
  taxa padrão do spot da Binance).
- Na mesa, o comando `mesa_backtest` roda numa thread separada, sem segurar
  a tela nem o replay.

## Limites

- Fila, latência, custo e varredura são estimativas do modelo do r18. A
  ordem simulada não mexe no livro gravado.
- Uma gravação é um período só. Antes de tirar qualquer conclusão, rode em
  mais dias e confira num dia que ficou de fora.
- O executor barra envios no último minuto do dia UTC (janela 00:00–23:59);
  aparece como pedido barrado.
- Um dia inteiro (milhões de negócios) pode levar alguns minutos.
- Não há otimização automática de parâmetros, de propósito: escolher pelo
  melhor resultado da mesma gravação engana.

## Por que as operações saíram (r53)

O resumo traz `saidas_por_motivo` (alvo, stop, tempo, outro) e `avanco_mediano_ticks`. Cada operação traz `maior_avanco_ticks` e `maior_recuo_ticks`: até onde o preço foi a favor e contra antes da saída, medido pelo último negócio contra o preço médio, em passos do ativo. A tela mostra os dois cartões e a coluna **a favor / contra**.

Quando 80% ou mais das operações (com pelo menos 5) saem pelo tempo máximo, aparece um aviso: o resultado então mede sobretudo o `tempo_max_s`, não o alvo. Foi o caso na hora gravada de 14/12 com os padrões do r46: alvo de 2× o custo de ida e volta e 60 s de tempo máximo, quase todas as saídas foram por tempo.

Isso só descreve o que aconteceu na gravação. Não ajusta parâmetro nenhum sozinho.
