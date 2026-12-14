# Mesa de operação e layouts (r29)

Só arrumação da tela. Nada aqui muda o motor, a leitura ou o que é gravado.

## Mesa de operação

Botão **operação**: candles (com marcas de agressão, mapa de calor e
execuções do backtest, quando ligados) e o Super DOM lado a lado na linha de
baixo, que fica mais alta nessa visão. Volume e perfil saem para dar espaço.
O DOM volta ao lugar dele quando se troca de visão.

## Painéis de cima

No menu **layout**, escolha quais painéis aparecem em cima: livro, fita,
agressão e alertas. As colunas se ajustam ao que ficou. Sem nenhum painel em
cima, a linha de baixo ocupa a tela toda. Janela estreita (até 1100 px)
continua empilhando tudo numa coluna.

## Layouts guardados

Um layout guarda visão, período das velas, marcas, mapa de calor,
agrupamento do DOM e painéis de cima. Fica no armazenamento local da janela,
só neste computador.

- Três prontos: leitura completa, mesa de operação, DOM e fita.
- **guardar o atual** com um nome; **usar** e **apagar** pelo menu. Os
  prontos não se apagam.
- A tela abre no último layout usado. Com `--visao` na linha de comando, a
  visão pedida vale e o último layout não é aplicado.
- O que vier do armazenamento é conferido campo a campo; valor inválido é
  ignorado.

## Correções de arrumação (nos PRs 11, 12 e 14)

- Super DOM, repouso e backtest ocupam a largura inteira da linha de baixo
  (antes ficavam espremidos numa coluna).
- Alertas ganharam coluna própria em cima (antes empurravam a linha de baixo).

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
