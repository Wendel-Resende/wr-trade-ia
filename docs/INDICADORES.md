# Indicadores no gráfico (r31)

Menu **indicadores**, na barra de botões. Tudo é desenhado sobre os candles
e descreve o que já aconteceu: não é previsão nem sinal de entrada.

| Indicador | Padrão | Cor | De onde vem |
|---|---|---|---|
| MME rápida | ligada, 9 | roxo | fechamento das velas |
| MME lenta | ligada, 21 | amarelo | fechamento das velas |
| MMA | desligada, 50 | ciano | fechamento das velas |
| Bollinger | desligado, 20 e 2 desvios | cinza (bandas tracejadas) | fechamento das velas |
| Bandas da VWAP | desligadas, 1 e 2 desvios | azul tracejado | todos os negócios contados da sessão |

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

As escolhas (ligado, períodos, desvios) entram nos layouts guardados e no
último layout usado. Valores fora da faixa (períodos 2 a 500, desvios 0,5 a 5)
são ignorados.

## Níveis de preço no gráfico (r43)

Acima dos candles: digite um preço (vírgula ou ponto) e clique em
**+ nível**; com o campo vazio, entra o último preço. O nível é arredondado
ao passo do ativo e desenhado como linha tracejada âmbar. Clique no nível da
lista para remover. Até 20 níveis por ativo, guardados no armazenamento
local da mesa (cada símbolo tem os seus).

Quando o último preço passa por um nível entre um quadro e o seguinte da
mesma sessão, a tela escreve ao lado "preço passou por ..." com a hora. É só
um aviso visual: não cria ordem, não entra no motor de alertas e não é sinal.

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

## Saldo de agressão acumulado (r50)

Painel **saldo de agressão acumulado da sessão** na visão gráficos, na mesma escala de tempo e no mesmo zoom dos candles. Cada degrau é o saldo (compra agressora menos venda agressora) somado desde o início da sessão até o fim daquela vela. É o que outras plataformas chamam de delta cumulativo.

- Conta desde o início da sessão, não do começo da janela exibida: as velas que saíram da janela continuam no acumulado.
- Agressor desconhecido fica fora, como no saldo da tela; reenvio exato não conta duas vezes.
- O valor da última vela exibida aparece no topo; se a vela ainda está em formação, o painel avisa.
- `velas.csv` da exportação traz a mesma coluna (`saldo_acumulado`, `saldo_acumulado_sats`).

Descreve o que já aconteceu na fita. Preço subindo com acumulado caindo (ou o contrário) é uma divergência para conferir no livro, não um sinal.
