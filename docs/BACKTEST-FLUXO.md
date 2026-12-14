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
`tempo_max_s`, `pausa_s`, `latencia_ms`, `taxa_bps`); campo desconhecido é
erro. A saída é o mesmo JSON do botão da mesa (teste garante que são iguais).
O arquivo diário da Binance só tem negócios, sem livro, então não serve para
este backtest: a estratégia executa contra o livro gravado.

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
