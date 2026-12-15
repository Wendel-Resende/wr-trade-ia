# Indicadores e tipos de gráfico (parte 2, 2026-12-14)

**O gráfico abre sem indicador nenhum.** Os indicadores entram pela **janela de
indicadores** (botão **ƒx** do gráfico ou Ferramentas › indicadores…), no
modelo do Tryd: busca, categorias, "Mais utilizados" e, à direita, **No
gráfico**, com parâmetros, cor, esconder (👁) e remover (✕). Um ou mais; o
mesmo indicador pode entrar mais de uma vez; até 12. Tudo fica guardado no
desktop. Calculados sobre as barras da periodicidade em uso (tempo, Renko ou
Range); descrevem o que já aconteceu, não são previsão.

| Indicador | Onde | Padrão | Como é calculado |
|---|---|---|---|
| Keltner Channels | sobre o preço | E [20], multiplicador 1, só as bandas | centro = média (exponencial ou simples) do preço típico (máx + mín + fech) ÷ 3; bandas = centro ± multiplicador × média da amplitude (máx − mín) ou ATR de Wilder. Definição publicada pela Nelogica; o multiplicador padrão não é publicado: conferir com o Tryd quando houver dado da B3 |
| HiLo Activator | sobre o preço | [7] | médias das máximas e das mínimas das N barras anteriores; fechamento acima da média das máximas = alta (mostra a das mínimas, cor de compra); abaixo da média das mínimas = baixa (mostra a das máximas, cor de venda); em escada |
| TR - Volume de Agressão | painel | saldo | por barra: compra, venda, saldo (compra − venda) ou compra e venda; quantidade na base do ativo; desconhecido fora do saldo (aparece no título) |
| TR - Saldo Acumulado de Agressão | painel | — | área na cor de compra acima de zero e de venda abaixo; no tempo, o acumulado do motor (opções do fluxo); no Renko e no Range, o saldo da sessão no fim de cada barra |
| Cumulative Delta | painel | na sessão | um candle do saldo (compra − venda, em quantidade) por barra: abre no saldo de antes do primeiro negócio da barra, fecha no saldo do último. Só o corpo, como no Tryd; a opção **sombra** mostra até onde o saldo chegou dentro da barra, negócio a negócio. Cor de compra se o saldo subiu, de venda se caiu. "Em cada barra": todo candle parte de zero. No tempo, zera pela mesma regra do Saldo Acumulado (opções do fluxo). Desconhecido fora do saldo (aparece no título). A escala segue as barras visíveis; a linha do zero só aparece quando está na faixa |
| TR - Histograma de Agressão | painel | — | soma o delta (compra − venda, em quantidade) das barras seguidas do mesmo lado e recomeça quando o lado vira. Colunas sempre para cima: cor de compra ou de venda conforme o lado que agride. O lado é o do delta, não o da cor da barra de preço. Delta zero mantém a sequência. Regra medida num print do Tryd (WINZ26 12R, 2026-12-14, 250 barras, erro mediano de meio pixel); a aba Parâmetros e a "interpolação" do Tryd não foram reproduzidas |
| MME, MMA, Bollinger, VWAP, bandas da VWAP | sobre o preço | como antes | como antes; as bandas da VWAP só no eixo de tempo |

**Estilo × periodicidade.** Estilo: Candlestick, Barras (OHLC) ou Linha.
Periodicidade: 1 s a 5 min, **Renko NR** (2R, 3R, 4R, 5R, 6R, 10R, 12R, 15R,
20R, 30R, 50R ou N livre; em ativo de passo muito miúdo os prontos vêm × 10,
× 100…, ex.: 200R a 5000R no BTC) ou **Range** (N passos). Renko pela regra da Nelogica: corpo
`N − 1` passos, novo tijolo a `N` passos do fechamento, reversão a `2N − 1`;
com sombra (máxima e mínima negociadas). Ao lado do N aparece o tamanho do
tijolo em preço. **No BTC o passo é 0,01 USDT**: 12R dá tijolo de 0,11 USDT e
a maioria dos tijolos nasce "de salto" (o preço anda mais de um tijolo entre
negócios); a tela avisa. Para um tamanho parecido com o 12R do mini índice
(55 pontos ≈ 0,03% do preço), use algo como 1200R no BTC (≈ 12 USDT). No
Renko e no Range o eixo é pela ordem das barras, com a hora de cada uma e uma
linha quando o dia muda; valem as linhas horizontais de preço (níveis e
alertas); os desenhos presos ao tempo aparecem só na periodicidade de tempo.

O texto abaixo descreve a versão anterior (r31/r64).

# Indicadores no gráfico (r31, sob demanda desde r64)

O gráfico abre **limpo**: sem médias, sem VWAP e sem marcas de agressão.
Cada indicador entra só quando o operador adicionar, pelo botão
**indicadores** acima dos candles ou pelo menu **Ferramentas › indicadores**
(os dois mostram a mesma lista). Tudo é desenhado sobre os candles e descreve
o que já aconteceu: não é previsão nem sinal de entrada.

- **Adicionar:** escolha o tipo na lista e clique em **adicionar**. Dá para
  pôr o mesmo tipo mais de uma vez (por exemplo MME 9 e MME 21), até 12
  indicadores.
- **Configurar:** períodos, desvios e cor de cada um, direto na linha dele.
- **Remover:** botão **remover** na linha.

| Tipo | Ao adicionar | Linha | De onde vem |
|---|---|---|---|
| MME | 9 períodos | contínua, cor livre da paleta | fechamento das velas |
| MMA | 50 períodos | contínua, cor livre da paleta | fechamento das velas |
| Bollinger | 20 períodos, 2 desvios | bandas tracejadas e média contínua | fechamento das velas |
| VWAP | — | azul, contínua | todos os negócios contados da sessão, até cada instante |
| Bandas da VWAP | 1 e 2 desvios | azul tracejado | todos os negócios contados da sessão |

A escala de preço só abre espaço para a VWAP quando ela (ou as bandas) está
no gráfico.

## Como é calculado

- **Velas:** as do período escolhido (1 s a 5 min), só as que tiveram negócio.
  Intervalo sem negócio não vira vela nem conta na média. A vela aberta entra
  e muda até fechar.
- **Aquecimento:** a linha só aparece depois de juntar as velas pedidas (uma
  MME de 21 começa na 21ª vela). A conta usa as últimas 900 velas que a mesa
  mantém na tela; em sessões longas, a média do começo dessa janela parte do
  que está nela, não da sessão inteira.
- **MME:** começa na média simples das primeiras n velas e segue com peso
  2/(n+1).
- **Bollinger:** média simples de n velas ± k desvios padrão (populacional)
  das mesmas n velas.
- **Bandas da VWAP:** desvio padrão do preço de cada negócio contado, pesado
  pela quantidade, desde o início da sessão, nos mesmos instantes da linha da
  VWAP. Calculado no núcleo da mesa com somas em relação ao primeiro preço
  (sem estouro em sessão longa) e reduzido junto com a série da VWAP.
  Negócio com agressor desconhecido entra, como na VWAP.

## Guardar

A lista (tipo, períodos, desvios e cor de cada um) entra no layout de cada
desktop e no último layout usado. Valores fora da faixa (períodos 2 a 500,
desvios 0,5 a 5, cor em #rrggbb) são ignorados.

Layout de antes da r64: se ele só tinha o padrão antigo (MME 9 e 21 ligadas),
abre limpo, porque aquilo não foi escolha do operador. Se o operador tinha
mudado algo, os indicadores ligados viram itens da lista. O último layout
guardado antes da r64 também não religa as marcas de agressão.

## A IA vê o mesmo gráfico (r64)

O retrato da tela (`desk.snapshot` no MCP) traz `grafico.indicadores` (tipo,
períodos e desvios de cada um), `grafico.marcas_agressao` e
`grafico.mapa_calor`. A IA só lê.

## Níveis de preço no gráfico (r43)

Acima dos candles: digite um preço (vírgula ou ponto) e clique em
**+ nível**; com o campo vazio, entra o último preço. O nível é arredondado
ao passo do ativo e desenhado como linha tracejada âmbar. Clique no nível da
lista para remover. Até 20 níveis por ativo, guardados no armazenamento
local da mesa (cada símbolo tem os seus).

Quando o último preço passa por um nível entre um quadro e o seguinte da
mesma sessão, a tela escreve ao lado "preço passou por ..." com a hora. Desde
a r57 isso vira um **alerta de preço**: entra na lista "alertas de preço" do
painel Alertas (com subindo ou descendo) e toca o aviso curto se o som estiver
ligado. A caixa "avisar" desliga. Não cria ordem, não entra no motor de
alertas de fluxo e não é sinal.

## Candles de range (r47)

Na visão **gráficos**, o painel **candles de range** desenha velas que
fecham pelo tamanho do movimento, não pelo relógio. Marque **ligar** e
escolha os **passos** (1 a 100 000 passos de preço do ativo; no BTCUSDT,
10 passos = 0,10 USDT).

- Uma vela aceita negócios enquanto máxima − mínima ≤ N passos. O negócio
  que passaria disso fecha a vela e abre a próxima no próprio preço.
- Um salto maior que N passos vira uma vela só: nenhuma vela é desenhada
  sem negócio.
- A vela em formação aparece em âmbar.
- Abaixo de cada vela, o saldo de agressão dela (compra − venda). O lado
  desconhecido entra no volume e fica fora do saldo.
- O eixo horizontal é a ordem das velas; passe o mouse para ver início,
  fim, volume e saldo de cada uma.
- São enviadas à tela as 300 velas mais recentes; o total aparece ao lado
  dos controles. Só entram negócios já processados (sem futuro no replay).
- Trocar de sessão ou de ativo recomeça as velas com o mesmo número de
  passos.

Teste: `cargo test -p wt-core grafico_range` e
`cargo test -p wt-mesa range_segue_a_fita`.

## Desenhos no gráfico (r48, barra completa em r56)

A barra à esquerda dos candles segue a das plataformas profissionais. Cada
botão liga uma ferramenta; o número de cliques no gráfico depende dela:

| Botão | Ferramenta | Cliques |
|---|---|---|
| ↖ | cursor: rola e dá zoom; clique num desenho seleciona, arrastar move | — |
| ∩ | ímã: o ponto gruda na máxima, mínima, abertura ou fechamento da vela daquele instante | liga/desliga |
| ─ | nível de preço (com aviso de cruzamento) | 1 |
| ╱ | segmento de reta | 2 |
| ↗ | linha estendida à direita, mesma inclinação até a borda | 2 |
| │ | linha vertical | 1 |
| ▭ | zona de preço e tempo (retângulo) | 2 |
| ◯ | elipse | 2 |
| T | texto (escrito no campo acima do gráfico) | 1 |
| ▲ ▼ | setas para cima e para baixo | 1 |
| F% | Fibonacci de preço: 0% no ponto final, 100% no inicial; linhas até a borda | 2 |
| Fp | projeção de Fibonacci: sai do 3º ponto (C) com a distância do 1º ao 2º (A a B) | 3 |
| ⫽ | canal: reta pelos dois primeiros pontos e paralela pelo terceiro | 3 |
| R | regressão linear dos fechamentos das velas entre os dois instantes | 2 |
| σ | canal de desvio padrão: a regressão ± 2 desvios dos fechamentos | 2 |
| Ψ | pitchfork: mediana do 1º ponto pelo meio do 2º e 3º, com paralelas | 3 |

- Depois de cada desenho a barra volta ao cursor, com o desenho novo
  selecionado (em amarelo). **manter ferramenta** deixa a ferramenta ligada.
- **Delete** apaga o selecionado; **Esc** cancela o que está em andamento e
  volta ao cursor (sem cancelar ordem simulada). Com um texto selecionado,
  mudar o campo de texto edita ele.
- Níveis do Fibonacci: menu **Ferramentas › Fibonacci**. Padrão do preço 0;
  38,2; 50; 61,8; 100 e da projeção 0; 38,2; 50; 61,8; 100; 161,8. Até 12
  níveis entre −500 e 1000. O texto da linha fica à direita, à esquerda ou
  escondido; **padrão** volta ao de fábrica.
- Regressão e desvio usam só as velas do período escolhido que caem entre os
  dois instantes; sem vela no trecho, aparece só a guia tracejada com o aviso.

Cada ponto vira tempo (ms) e preço no passo do ativo. Clique fora da área útil
não marca nada. Com uma ferramenta ligada, o clique não rola o gráfico; a roda
continua dando zoom.

Os desenhos ficam guardados por ativo no armazenamento local da mesa (até
60), conferidos campo a campo ao carregar. A lista acima do gráfico mostra cada
um; clique para remover, ou use **⌫** na barra para apagar todos. Trocar de
ativo carrega os desenhos daquele ativo.

São só desenho na tela: não viram ordem, não viram alerta e não entram no
backtest nem no MCP. Fibonacci, canais e regressão descrevem o que já
aconteceu; não são previsão.

## Saldo de agressão acumulado (r50, opções em r57)

Painel **saldo de agressão acumulado** na visão gráficos, na mesma escala de tempo e no mesmo zoom dos candles. Cada degrau é o saldo (compra agressora menos venda agressora) somado desde o início da sessão até o fim daquela vela. É o que outras plataformas chamam de delta cumulativo.

- Conta desde o início da sessão, não do começo da janela exibida: as velas que saíram da janela continuam no acumulado.
- Agressor desconhecido fica fora, como no saldo da tela; reenvio exato não conta duas vezes.
- O valor da última vela exibida aparece no topo; se a vela ainda está em formação, o painel avisa.
- `velas.csv` da exportação traz a mesma coluna (`saldo_acumulado`, `saldo_acumulado_sats`).

Descreve o que já aconteceu na fita. Preço subindo com acumulado caindo (ou o contrário) é uma divergência para conferir no livro, não um sinal.

### Opções do saldo acumulado (r57)

No topo do painel:

- **tipo de volume**: quantidade (padrão), financeiro (preço × quantidade, na moeda de cotação) ou negócios (contagem).
- **zerar**: automático (padrão), todo dia, todo ano ou nunca. O delta de cada vela é compradores menos vendedores; o acumulado começa no delta da primeira vela e soma os seguintes, voltando ao delta da vela quando o dia (ou o ano) muda. No automático, velas menores que um dia zeram por dia e velas de um dia ou mais zeram por ano. O dia vira no fuso do mercado: B3 em −3 h, Binance em UTC.

"Nunca" é o antigo saldo da sessão inteira. As velas que saíram da janela continuam na conta. O cálculo é do núcleo (`wt_core::indicadores_fluxo`), o mesmo que a IA lê em `flow.indicators`.

## Força de Agressão (r57)

Painel **Força de Agressão** (Ferramentas › abrir na tela, ou Janela). Em cada vela, barra verde para cima com o que os compradores agressores negociaram e barra vermelha para baixo com o que os vendedores agressores negociaram; a linha clara é o saldo da vela (compradores − vendedores).

- **tipo de volume**: o mesmo do saldo acumulado (quantidade, financeiro ou negócios).
- **média**: nenhuma, aritmética, exponencial, Welles Wilder ou ponderada, com 2 a 500 períodos (padrão 9). Aparecem três linhas tracejadas: média dos compradores, dos vendedores e do saldo. A média só aparece depois de juntar o número de velas pedido; exponencial e Wilder começam pela média aritmética das primeiras.
- Agressor desconhecido entra no volume da vela mas fica fora dos dois lados.

Descreve o que já foi negociado em cada vela. Não é previsão.

## Calculadora Pivot (r57)

Painel **Calculadora Pivot**: abertura, máxima, mínima e fechamento de um pregão. **usar a sessão até agora** preenche com as velas que a mesa guarda na tela (até as últimas 900). Fórmulas:

| nível | cálculo |
|---|---|
| PP | (máx + mín + fech) / 3, ou (abe + máx + mín + fech) / 4 |
| R1 / S1 | 2·PP − mín / 2·PP − máx |
| R2 / S2 | PP + (máx − mín) / PP − (máx − mín) |
| R3 / S3 | máx + 2·(PP − mín) / mín − 2·(máx − PP) |

**mostrar no gráfico** desenha as sete linhas pontilhadas nos candles (resistências em vermelho, PP em amarelo, suportes em verde). Guardado por ativo. São níveis de referência calculados de preços passados, não previsão.

## Regras de coloração dos candles (r57)

Painel **Regras de coloração**, colorir por:

- **alta e baixa** (padrão): verde quando fecha acima ou igual à abertura, vermelho abaixo.
- **saldo de agressão da vela**: verde quando os compradores passam os vendedores, vermelho no contrário, cinza no empate.
- **regras**: até 6 regras na ordem da lista; a primeira que bater pinta a vela, e sem nenhuma vale alta e baixa. Cada regra compara um campo com ≥ ou ≤ e um valor: saldo da vela, % de compradores, % de vendedores ou volume dividido pela média das 20 velas anteriores. ↑ sobe a prioridade, × tira.

Saldo e percentuais usam o tipo de volume da Força de Agressão. Só muda a cor na tela.

## A IA lê a mesma tela (r57)

A mesa grava `agente-mesa.json` na pasta da sessão sempre que níveis, desenhos, Fibonacci, pivot, coloração, alertas de preço ou opções do fluxo mudam (só a janela principal grava, até 512 KB). O servidor MCP entrega esse retrato em `desk.snapshot`, e os indicadores em `flow.indicators`. A IA só lê: nada disso cria ordem.
