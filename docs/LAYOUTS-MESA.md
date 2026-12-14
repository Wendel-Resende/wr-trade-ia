# Telas, janelas e layouts (r54)

Só arrumação da tela. Nada aqui muda o motor, a leitura ou o que é gravado.

## Telas

A mesa não cabe mais numa tela só: os painéis ficam espalhados em várias
**telas**, escolhidas pelas abas logo abaixo da barra de botões. Vêm seis de
fábrica:

| Tela | O que tem |
|---|---|
| Leitura do fluxo | livro, fita (com velas em aba), leitura de agressão, alertas, candles, saldo acumulado, volume e perfil |
| Gráficos | candles (com range em aba), perfil e volume por preço, saldo acumulado, volume e liquidez |
| Operação | candles, saldo acumulado, Super DOM, boleta simulada, fita e alertas |
| Footprint | footprint, fita e leitura de agressão |
| Repouso e livro | repouso, livro e Super DOM |
| Backtest | backtest |

- **+ tela** cria uma tela vazia. Duplo clique na aba renomeia; o **×** da
  aba apaga com um segundo clique em até 3 segundos.
- As teclas **1** a **9** vão para a tela 1, 2… pela ordem das abas.
- **telas de fábrica** (no menu **layouts**) volta às seis telas acima, com
  um segundo clique de confirmação.

## Janelas e abas

Cada painel fica numa janela solta dentro da tela.

- **Mover:** arraste pela barra de cima da janela. Ao chegar perto da borda
  de outra janela ou da área, ela encaixa.
- **Redimensionar:** pelas bordas e cantos.
- **Abas:** uma janela pode ter vários painéis em abas. Clique na aba para
  trocar; arraste a aba para a barra de outra janela para juntar, ou para um
  espaço vazio para abrir numa janela nova. O **×** da aba tira o painel da
  tela.
- **+** na barra da janela abre um painel que não está nessa tela como nova
  aba; **❐** maximiza e volta; **×** fecha a janela.
- **painéis desta tela:** lista com caixas para ligar e desligar cada
  painel. Um painel aparece uma vez por tela, mas pode estar em várias telas.
- **organizar:** arruma as janelas da tela em grade.
- Os gráficos se redesenham no tamanho da janela.

Os 16 painéis: livro, fita, leitura de agressão, alertas, candles, saldo
acumulado, volume e liquidez, perfil, candles de range, footprint, Super DOM,
boleta simulada, repouso, velas, volume por preço e backtest.

Os painéis que não estão na tela visível não são redesenhados; a leitura
continua igual por trás.

## Layouts guardados

Um layout guarda as telas (com janelas e abas), a tela aberta, período das
velas, marcas, mapa de calor, agrupamento do DOM e indicadores. Fica no
armazenamento local da janela, só neste computador.

- Dois prontos: telas de fábrica e mesa de operação.
- **guardar o atual** com um nome; **usar** e **apagar** pelo menu
  **layouts**. Os prontos não se apagam.
- A mesa abre como foi deixada (a arrumação é guardada sozinha a cada 2 s).
  Com `--visao` na linha de comando, abre na tela correspondente.
- O que vier do armazenamento é conferido campo a campo; valor inválido é
  ignorado. Layouts antigos, de antes das telas, ainda abrem pela visão.

## Vários ativos (ainda não)

A mesa hoje lê uma sessão por vez, de um ativo. Para vários ativos ao mesmo
tempo, cada ativo precisa da própria captura (livro e fita) e do próprio
estado na mesa. O caminho pensado:

1. Captura: um processo por ativo, cada um na sua pasta, com o mesmo
   contrato de fita e metadados.
2. Mesa: um estado por ativo (livro, leitura de agressão, alertas, mapa de
   calor), escolhido por abas; o motor de cada um continua o mesmo.
3. Alertas: lista única com o ativo em cada linha.
4. B3 (mini índice e mini dólar): só com agressor oficial na fonte. Sem ele,
   a leitura de agressão não é feita.

Não foi feito agora porque depende de capturas de mais de um ativo, que só
rodam no PC.
