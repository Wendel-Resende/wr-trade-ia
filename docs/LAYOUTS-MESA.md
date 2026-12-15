# Telas, janelas e layouts (r54, r55)

Só arrumação da tela. Nada aqui muda o motor, a leitura ou o que é gravado.

## Desktops (parte 1, 2026-12-14)

Telas e layouts viraram uma coisa só: **desktop**. Cada desktop guarda as
janelas (presas e soltas) e os próprios ajustes: período, marcas, mapa de
calor, indicadores, agrupamento do DOM e o saldo acumulado embaixo do
gráfico.

- **Guarda sozinho.** Toda mudança fica no desktop e volta igual na próxima
  abertura (chave `wt-mesa.desktops`).
- **De fábrica:** Day Trade (livro, Super DOM com boleta, monitor, gráfico
  com o saldo à escolha na ⚙, Times & Trades, volume por preço e alertas), Leitura do fluxo,
  Gráficos, Footprint, Repouso e livro, Backtest. Mexer num desktop de
  fábrica cria uma cópia sua com o mesmo nome; **Desktops › voltar aos de
  fábrica** repõe os originais e mantém as cópias.
- **salvar como…** (barra e menu Desktops) cria uma cópia do desktop aberto
  com outro nome, por exemplo Ações ou Opções.
- **Importar layout antigo:** as telas e layouts de antes ficam em
  `wt-mesa.layout-ultimo.v1-backup` e `wt-mesa.layouts.v1-backup`; o menu
  traz um layout antigo como desktops novos.
- `--visao operacao` abre o Day Trade.

Cada janela usa o mesmo molde: cabeçalho de uma linha (ferramentas juntas
em abas, ativo e variação, +, ⚙, ⇱, □, ×), as opções extras atrás da ⚙ e,
embaixo, só as visões da ferramenta (ex.: Negócios e Ordem Original).

O texto abaixo descreve as versões r54 e r55; onde disser "tela" ou
"layout", leia "desktop".

## Barra de menus (r55)

A janela principal segue a organização das plataformas profissionais: menu
em cima, barra de ferramentas, área de trabalho com janelas presas ou soltas,
abas de telas e desktops com nome.

| Menu | O que tem |
|---|---|
| Arquivo | carregar sessão gravada, ao vivo, exportar CSV |
| Exibir | painéis desta tela (ligar e desligar) |
| Desktops | layouts com nome: usar, guardar, renomear, duplicar, favorito, guardar sozinho, telas de fábrica |
| Janela | arrumar, soltar, fechar em grupo, reabrir fechadas, travar, destacar, duplicar tela |
| Ferramentas | indicadores e som dos alertas |
| Ajuda | atalhos e guia |

A barra de ferramentas fica com o replay, período, marcas, mapa de calor,
zoom e notas.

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
- **telas de fábrica** (no menu **Desktops**) volta às seis telas acima, com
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
- **Janela > em grade, lado a lado, empilhar, cascata:** arruma as janelas
  da tela (lado a lado = colunas; empilhar = linhas).
- Os gráficos se redesenham no tamanho da janela.

## Janelas soltas em outro monitor (r55)

- **⇱** na barra da janela solta a janela para fora da mesa: ela vira uma
  janela do sistema, que pode ir para outro monitor. **Janela > soltar a da
  frente** faz o mesmo com a janela de cima.
- Na janela solta, **⇲** prende de volta. Fechar a janela solta pelo **×**
  do sistema também devolve os painéis à tela.
- A janela solta tem as mesmas abas, o **+** para abrir outro painel nela e
  o **×** de cada aba. Um painel aberto nela sai da janela presa onde estava.
- As soltas pertencem à tela: ao trocar de tela, as da tela antiga fecham e
  as da nova abrem nos lugares guardados. Até 8 por tela.
- Posição e tamanho de cada solta vão para o layout (lidos do sistema a cada
  segundo). Ao abrir, se o monitor daquela posição não existir mais, a solta
  aparece no monitor principal.
- Fechar a janela principal fecha as soltas. Fechar uma solta não para a
  captura ao vivo.
- **Janela > soltas desta tela** lista as soltas com **mostrar** (traz para a
  frente) e **prender**.

## Menu Janela (r55)

- **fechar as outras** (fica a da frente) e **fechar todas**.
- **fechadas há pouco:** as 10 últimas janelas fechadas desde que a mesa
  abriu, com **reabrir**.
- **travar as janelas desta tela:** não move, não redimensiona, não fecha e
  não organiza. A aba da tela mostra 🔒.
- **destacar a janela ativa:** contorno azul na janela da frente (ligado de
  fábrica; fica guardado).
- **duplicar esta tela:** cópia com o nome "(cópia)", soltas incluídas.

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
  **Desktops**. Os prontos não se apagam.
- **renomear** troca o nome do layout escolhido pelo nome escrito no campo.
- **duplicar** guarda uma cópia com "(cópia)" no nome; serve também para
  partir de um pronto.
- **★ favorito:** a mesa abre nele. Clique de novo para tirar. Aparece no
  topo da lista com ★.
- **guardar sozinho no layout em uso:** cada mudança nas telas vai para o
  layout que está em uso (o último usado ou guardado). Os prontos nunca mudam.
- Sem favorito, a mesa abre como foi deixada (a arrumação é guardada sozinha
  a cada 2 s). Com `--visao` na linha de comando, abre na tela
  correspondente.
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
