# Monitor de cotações (r58)

Painel **Monitor de cotações** (Ferramentas › abrir na tela). Mostra, em abas,
listas de ativos da Binance à vista com a janela pública das últimas 24 h, e
em cima, separada, a sessão que está aberta na mesa.

## O que cada linha é

- **Linha de cima (fundo mais escuro):** a sessão aberta na mesa, gravada ou ao
  vivo. Os números saem só do que a mesa já processou: abertura, máxima,
  mínima e último da sessão inteira, volume de todos os negócios, financeiro
  dos negócios com agressor conhecido, negócios contados, VWAP da sessão e as
  melhores ofertas do livro. A variação é desde a abertura da sessão. Não tem
  fechamento anterior.
- **Linhas da aba:** cotações públicas da Binance (`GET /api/v3/ticker/24hr`,
  sem conta e sem chave): último, variação em 24 h, hora, volume, financeiro,
  negócios, máxima, mínima, abertura, fechamento anterior, melhores ofertas e
  VWAP. A busca roda a cada N segundos (padrão 5, entre 2 e 120) só enquanto o
  painel está na tela e a opção "cotações da Binance" está ligada.

As duas fontes nunca se misturam: a linha da sessão não usa a Binance e as
linhas da Binance não usam a mesa.

## Como usar

- **Abas:** **+ aba** cria uma aba (o nome vem do campo ao lado, se tiver).
  Clique duplo no nome renomeia; **×** fecha. Até 20 abas, 50 ativos por aba.
- **Ativos:** escreva um ou mais símbolos (ex.: `ADAUSDT, LINKUSDT`) e clique
  em **+ ativo**. Símbolo que a Binance não conhece aparece com traços e conta
  em "Não encontrados".
- **Colunas:** o menu **colunas** mostra e esconde cada uma.
- **Ordenar:** clique no título da coluna (sobe, desce, volta à ordem da aba).
  A linha da sessão fica sempre em cima.
- **Botão direito numa linha:**
  - no ativo da sessão: abre gráfico, livro de ofertas, Super DOM ou fita;
  - em outro ativo: **ler ao vivo na mesa**, que troca a sessão aberta pela
    leitura ao vivo daquele ativo (dados públicos, sem conta);
  - **tirar desta aba**.
- Clique duplo na linha da sessão abre o gráfico.

Sem internet, a nota do painel diz o erro e os valores da última busca boa
ficam na tela.

## Para o agente de IA

- `market.quotes` (MCP, só leitura): as mesmas cotações públicas para até 50
  símbolos.
- `desk.snapshot`: o retrato da tela inclui `monitor`, com as abas, as
  cotações da aba aberta e a linha da sessão.

Nada aqui é previsão nem recomendação.
