# Parte 2: tipos de gráfico, janela de indicadores, Renko, Keltner e Volume de Agressão

Data: 2026-12-14. Ramo: `feat/mesa-grafico`, a partir de `feat/mesa-repouso` (4476a1a, PR #54).
Origem: conversa com o usuário. Referências funcionais: janela de indicadores
do Tryd Pro (print do usuário) e a central de ajuda da Nelogica (Plugin Tape
Reading). Nenhum código, texto ou marca do Tryd ou da Nelogica entra no produto.

## Intenção

O usuário opera olhando três coisas juntas: o **gráfico Renko**, o **Canal de
Keltner** sobre ele e o **volume de agressão**, para ver qual lado está
dominando. A mesa não tem Renko nem Keltner, e os indicadores ficam numa lista
simples. A parte 2 entrega esse setup inteiro, montado do jeito do Tryd:

- o **tipo de gráfico** é escolhido pelo usuário no próprio gráfico (Candle,
  Barras OHLC, Linha, Renko, Range) e pode ser trocado a qualquer hora;
- os **indicadores** só entram pela **janela de indicadores**: o gráfico abre
  sem nenhum, e o usuário escolhe um ou mais.

Depois desta parte vêm os outros indicadores de Tape Reading (Histograma,
Cumulative Delta, Tempo de Agressão, Tempo de Candle…) e, por último, os que
dependem dos dados da B3 (PTAX, Pontos de Decisão), já na mesma janela.

## O que o usuário decidiu

- Tipos de gráfico: **Candle, Barras (OHLC), Linha, Renko e Range**. "Esses já
  são o suficiente."
- Tipo e indicadores são **sempre escolha do usuário**; nada vem amarrado nem
  pré-carregado (regra registrada também na parte 1).
- Ordem: primeiro o setup dele (janela de indicadores + Renko + Keltner +
  Volume de Agressão), depois os demais de Tape Reading, por último os da B3.
- **Abordagem A**: Renko montado no motor em Rust (todos os negócios, mesma
  regra no replay e no ao vivo); indicadores calculados na tela sobre as barras
  do tipo escolhido, como os que já existem.
- Cada desktop tem **um** gráfico, e o usuário decide se ele entra ou não
  naquele desktop.

## Objetivos

1. **Seletor de tipo** na barra da janela do gráfico: Candle, Barras, Linha,
   Renko, Range. A troca redesenha na hora, sem perder zoom, desenhos nem
   indicadores. As configurações do tipo ficam na ⚙ do gráfico.
2. **Renko no motor** (`crates/wt-core/src/grafico_renko.rs`), no molde de
   `grafico_range.rs`, entregue no estado da mesa como `renko` e ligado por um
   comando `mesa_set_renko`.
3. **Janela de indicadores** (botão **ƒx** do gráfico e Ferramentas ›
   indicadores): busca, categorias, "Mais utilizados", lista do que está no
   gráfico com configurar e remover. Um ou mais indicadores; o mesmo tipo pode
   entrar mais de uma vez (ex.: dois Keltner com parâmetros diferentes).
4. **Canal de Keltner** (categoria Volatilidade), sobre o preço.
5. **TR - Volume de Agressão** (categoria Tape Reading), em painel embaixo do
   gráfico, com os modos Compra, Venda, Saldo e Compra e Venda.
6. Os indicadores atuais (MME, MMA, Bollinger, VWAP, bandas da VWAP) e o
   "saldo acumulado embaixo" da parte 1 entram na mesma janela; o saldo vira o
   indicador **TR - Saldo Acumulado de Agressão** (mesmo desenho de hoje).
7. Tudo isso é guardado **no desktop** (tipo, configuração de cada tipo,
   indicadores com parâmetros e cores), pela conciliação da parte 1.

## Fora do escopo

- Os demais indicadores de Tape Reading (próxima entrega) e os que dependem da
  B3/ProfitDLL.
- Dois gráficos no mesmo desktop (exige a mesma ferramenta duas vezes na
  tela).
- Outros tipos de gráfico (Heikin-Ashi, Ponto e Figura, Kagi…).
- Volume de agressão em **financeiro** ou **número de negócios**: o motor só
  entrega quantidade por lado em cada barra. Entram quando o motor passar a
  entregar esses totais por lado.
- Ordens, contas, corretora.

## Anti-objetivos

- Indicador ou subpainel ligado por padrão em qualquer desktop.
- Tijolo de Renko inventado com volume que não aconteceu.
- Renko diferente entre replay e ao vivo para a mesma fita.
- Lado desconhecido entrando no saldo de agressão (entra só no volume total).
- Perder o que existe hoje: desenhos, níveis, alertas de preço, marcas,
  mapa de calor, zoom e arrasto, range, indicadores atuais guardados nos
  desktops da parte 1.

## Restrições

- Mesmas da parte 1: sem framework, sem dependência nova, scripts clássicos,
  `node --test` para a interface, `cargo test` para o motor; nada de rede nos
  testes; regras do `AGENTS.md`.
- Preço e quantidade em inteiros exatos (micros e sats), como no motor.
- O Renko segue as regras de agressor do motor: só o agressor oficial; reenvio
  exato (`conta == false`) fora; desconhecido no volume e fora do saldo.

## Abordagens consideradas

| | Abordagem | Prós | Contras |
|---|---|---|---|
| **A** | **Renko no motor em Rust; indicadores na tela (escolhida)** | Renko correto (usa todos os negócios), mesma regra no replay e ao vivo, testado com `cargo test`; indicadores no mesmo lugar dos atuais | Dois lugares de cálculo (motor e tela), como já é hoje |
| B | Tudo na tela | Mais rápido | A tela só recebe barras e parte da fita: Renko montado de barras de 1 s perde o movimento dentro da barra e erra o tijolo |
| C | Tudo no motor, inclusive indicadores | Determinístico de ponta a ponta; o agente leria os mesmos valores pelo MCP | Reescrever em Rust os indicadores atuais; dois padrões até migrar; o agente não precisa disso hoje |

## Como fica

### Renko (motor)

- **Periodicidade "NR", como no Tryd/Profit (decidido pelo usuário: "posso
  escolher 2 renko, 6 renko, 12 renko… deve funcionar como no Tryd Pro").**
  Regra documentada pela Nelogica (dona do Tryd) em "Gráfico Renko"
  (ajuda.nelogica.com.br/hc/pt-br/articles/360050333071):
  - `N` = número antes do R, inteiro ≥ 2 (pedir 1R vira 2R); `t` = passo de
    preço do ativo.
  - **Corpo** de cada tijolo = `(N − 1)·t` (5R no mini índice, `t` = 5 pontos:
    20 pontos). Todos os tijolos têm o mesmo tamanho nos dois sentidos.
  - **Mesmo sentido:** o próximo tijolo se forma quando o preço anda `N·t` a
    partir do fechamento do anterior; ele abre `t` além desse fechamento e
    fecha `N·t` além dele.
  - **Reversão:** quando o preço anda `(2N − 1)·t` contra o sentido, a partir
    do fechamento do tijolo anterior (5R: 9 passos). O tijolo de reversão
    abre `t` além da abertura do anterior, no sentido novo, e fecha
    `(2N − 1)·t` além do fechamento anterior.
  - **Sem sombra** (o Renko não tem pavio); máxima e mínima de cada tijolo
    ficam só no detalhe ao passar o mouse e servem ao ATR do Keltner.
  - **Primeiro tijolo:** o primeiro negócio da sessão é a referência de
    "fechamento anterior"; o primeiro tijolo sai para o lado em que o preço
    andar `N·t` primeiro.
  - A periodicidade é escolhida no seletor do gráfico com atalhos (2R, 3R,
    4R, 5R, 6R, 10R, 12R, 15R, 20R) e um campo para qualquer `N` ≥ 2. Para o
    BTC (`t` = 0,01 USDT) a tela mostra também o tamanho em preço.
  - A Nelogica documenta a regra para o Profit; o Tryd é da mesma empresa.
    Conferir com o Tryd do usuário quando houver dado da B3 no mesmo período.
- **Volume:** todo negócio entra no tijolo em formação. Quando um negócio
  fecha tijolos, o tijolo em formação (com o volume que juntou **e** esse
  negócio) é o primeiro que fecha; se o mesmo negócio fechar mais tijolos, os
  seguintes saem com `salto: true` e volume zero (o preço passou por esses
  níveis, mas nenhum negócio aconteceu neles).
- **Por tijolo o motor informa também** `saldo_acum_sats` (compra − venda
  acumulado da sessão no fim do tijolo) e `vwap_micros` (VWAP da sessão no
  fim do tijolo), para o Saldo Acumulado e a VWAP ficarem exatos no Renko
  mesmo quando a tela recebe só os tijolos mais recentes.
- **Uma configuração por vez no motor:** o motor monta um Renko com o `N` do
  desktop aberto, e só quando o gráfico está em Renko (`N = 0` desliga). Ao abrir um desktop ou mudar a configuração, a mesa
  chama `mesa_set_renko`, e o Renko é refeito desde o início da sessão. O
  tipo Range do gráfico e a ferramenta "Candles de range" usam o mesmo
  `passos` do motor (uma configuração de range por vez, como hoje), agora
  guardado no desktop.
- **Quanto chega à tela:** os 2.000 tijolos mais recentes (o range passa ao
  mesmo limite). Indicadores calculados na tela (Keltner, médias) usam os que
  chegaram; quando houver corte, o cabeçalho do indicador diz "sobre as
  últimas N barras".
- **Volume por tijolo:** `vol_sats`, `compra_sats`, `venda_sats`,
  `desconhecido_sats`, número de negócios `n`, `ini_ms` e `fim_ms` (recepção)
  — os mesmos campos do range, mais `salto`, `alta`, `max`, `min`.
- **Troca de configuração no meio da sessão:** o Renko é refeito desde o
  início da sessão com a fita já processada (como o range faz hoje), sem
  evento futuro.

### Tipos de gráfico (tela)

- **Candle:** como hoje (velas do período escolhido).
- **Barras (OHLC):** mesmas velas, desenhadas como barra com traço de
  abertura à esquerda e de fechamento à direita.
- **Linha:** fechamento de cada vela.
- **Renko:** tijolos do motor, eixo X pela ordem dos tijolos (como o range),
  hora de início e fim no detalhe ao passar o mouse; tijolo de alta na cor de
  compra e de baixa na cor de venda (as cores escolhidas em Aparência), sem
  sombra; tijolos de salto com contorno tracejado.
- **Range:** o gráfico de range que já existe passa a ser um tipo do mesmo
  gráfico (a ferramenta separada "Candles de range" continua, para quem a usa
  em outro desktop).
- O período (1 s a 5 min) só aparece para Candle, Barras e Linha. Renko e
  Range mostram o tamanho na barra.
- **Desenhos no Renko e no Range (decidido pelo usuário: "quando preciso marcar
  preço uso linhas"):** as **linhas horizontais de preço** (níveis, alertas de
  preço e a linha horizontal da barra de desenho) aparecem e funcionam nos
  cinco tipos, porque só dependem do preço; dá para criar, mover e apagar
  linhas também sobre o Renko. Os desenhos presos ao tempo (tendência,
  Fibonacci, canais, retângulo…) continuam guardados e aparecem só em
  Candle, Barras e Linha; no Renko e no Range a barra de desenho mostra só as
  ferramentas que valem ali. Marcas de rajada e mapa de calor também ficam só
  nos gráficos de tempo. O zoom e o arrasto do Renko são pela ordem dos
  tijolos, como o range já faz.

### Janela de indicadores

- Abre pelo **ƒx** do gráfico. Coluna da esquerda: busca e categorias
  (**Tape Reading**, **Tendência**, **Volatilidade**, **Volume**); no centro,
  "Mais utilizados" e a lista da categoria; à direita (ou embaixo), **No
  gráfico**: os indicadores já inseridos, cada um com parâmetros, cor,
  esconder e remover.
- Catálogo desta entrega: MME, MMA, VWAP, bandas da VWAP (Tendência);
  Bollinger, **Keltner** (Volatilidade); **TR - Volume de Agressão**, **TR -
  Saldo Acumulado de Agressão** (Tape Reading). Os demais do Tryd aparecem só
  quando forem feitos — nada de item que não funciona.
- Indicadores **sobre o preço** desenham no gráfico; os **de painel** abrem
  um subpainel embaixo, no mesmo eixo X. Mais de um subpainel empilha. A
  altura de cada subpainel segue `dividirAltura` da parte 1 (30%, mínimo
  60 px) e pode ser arrastada.
- Limite de 12 indicadores por gráfico (o mesmo de hoje).

### Canal de Keltner

- Linha do meio: média do fechamento (**exponencial**, padrão 20 barras; opção
  simples). Bandas: meio ± **multiplicador** (padrão **2**) × **ATR** (padrão
  10 barras, média de Wilder do true range: maior entre máx − mín, |máx −
  fechamento anterior| e |mín − fechamento anterior|).
- Calculado sobre as barras do tipo em uso: no Renko, máxima e mínima de cada
  tijolo.
- Vazio até juntar o número de barras do período (sem valor inventado).

### TR - Volume de Agressão

- Por barra do tipo em uso: **Compra** (barra para cima na cor de compra),
  **Venda** (para baixo, cor de venda), **Saldo** (compra − venda, cor do lado
  que venceu) ou **Compra e Venda** (as duas lado a lado).
- Unidade: quantidade na base do ativo (BTC); o cabeçalho do subpainel mostra a
  unidade e o valor da última barra. Desconhecido fica fora; se a barra tiver
  desconhecido, o detalhe ao passar o mouse mostra quanto.

### Guardado no desktop

`ajustes` ganha `grafico: { tipo, renko: { n }, range:
{ passos } }`; `ind` passa a guardar todos os indicadores (inclusive os de
painel) com parâmetros e cor. Desktops guardados antes desta parte abrem em
**Candle**, com os indicadores que já tinham; quem tinha "saldo acumulado
embaixo" ligado passa a ter o indicador TR - Saldo Acumulado de Agressão.

### Verificação

- `cargo test`: regras do Renko contra cálculo independente em casos
  conhecidos — 5R no mini índice (corpo de 20 pontos, novo tijolo a 25, reversão a 45), 1R virando 2R, salto com tijolos sem
  volume, agressor oficial nas duas direções, desconhecido fora do saldo,
  reenvio fora, troca de configuração refazendo do início, mesmo resultado em
  duas execuções.
- `node --test`: Keltner contra valores calculados à mão; Volume de Agressão
  (modos e desconhecido fora); catálogo e busca; migração dos ajustes antigos.
- Conferência na janela: os cinco tipos no replay; Renko + Keltner + Volume de
  Agressão juntos; trocar de tipo sem perder indicadores e desenhos; fechar e
  abrir a mesa e ver o desktop igual.
- Totais iguais: soma de compra e venda dos tijolos = soma da fita no mesmo
  instante (sem os de reenvio).

## O que fica para quem constrói

- Disposição exata da janela de indicadores e ícones, dentro do padrão visual
  da parte 1.
- Como o desenho dos tipos é dividido entre `legado/10-graficos.js` e
  arquivos novos em `ferramentas/`.
- Como o motor guarda e reconstrói o Renko (seguindo o range).

## Escolhas feitas por Claude (para o usuário conferir)

- **Renko na regra "NR" da Nelogica** (corpo `N − 1` passos, novo tijolo a
  `N` passos, reversão a `2N − 1`), sem opção de reversão nem de pavio, para
  ficar igual ao Tryd.
- **Tijolos de salto** existem (o preço passou por lá) mas saem **sem
  volume** e tracejados.
- **Keltner padrão:** média exponencial de 20, ATR de 10 (Wilder),
  multiplicador 2 — todos configuráveis.
- **Volume de agressão só em quantidade** nesta entrega.
- **"Saldo acumulado embaixo" da parte 1 vira indicador** na janela, para
  ficar uma coisa só.
- **Um gráfico por desktop**; dois gráficos no mesmo desktop ficam para
  depois.

## Ajuste pelo print do Tryd do usuário (2026-12-14, WINZ26 12R com Keltner)

Este bloco **prevalece** sobre o resto do documento onde houver conflito.

- **Estilo × periodicidade (como no Tryd).** O gráfico tem duas escolhas
  separadas: **estilo** — Candlestick, Barras (OHLC) ou Linha — e
  **periodicidade** — 1 s, 5 s, 15 s, 1 min, 5 min, **Renko "NR"** (2R, 3R,
  4R, 5R, 6R, 10R, 12R, 15R, 20R ou N livre) ou **Range** (N passos). Qualquer
  estilo vale com qualquer periodicidade (Renko em Candlestick é o caso do
  usuário). No desktop: `grafico: { estilo, periodo: { tipo: "tempo"|"renko"|
  "range", ms?, n?, passos? } }`.
- **Renko com sombra.** O tijolo mostra máxima e mínima negociadas enquanto
  ele se formou (o print mostra Abr/Máx/Mín/Fch diferentes e pavio). O corpo
  segue a regra NR (abertura e fechamento).
- **Eixo de tempo no Renko e no Range.** O eixo X é pela ordem das barras, mas
  os rótulos mostram a hora de cada barra (início) e há uma linha e um rótulo
  de data quando o dia muda.
- **Keltner** desenha por padrão só as **duas bandas** (azul claro), com a
  linha do meio como opção. O nome com os parâmetros ("Keltner E [20]") e o
  valor das bandas da última barra aparecem no cabeçalho do gráfico, e cada
  valor ganha uma etiqueta no eixo de preço, como o último preço.
- **Cabeçalho do gráfico:** ativo e periodicidade (ex.: "BTCUSDT 12R"), Abr,
  Máx, Mín, Fch e variação da barra sob o mouse (ou da última), seguidos de
  cada indicador sobre o preço com seus valores.
- **TR - Saldo Acumulado de Agressão:** área ("montanha") verde acima de zero
  e vermelha abaixo, com o valor atual no título; zera a cada dia no modo
  automático (a regra de acúmulo do motor que já existe).
- **HiLo Activator [N]** (confirmado pelo usuário: faz parte do setup;
  definição da Nelogica, ajuda.nelogica.com.br/hc/pt-br/articles/360049089112):
  em cada barra, média simples das **máximas** e das **mínimas** das N barras
  **anteriores** (exemplo oficial, N = 3: máximas 101.990, 101.870 e 101.810
  → 101.890 na 4ª barra). Fechamento acima da média das máximas vira para
  alta e mostra a média das mínimas (abaixo, verde); fechamento abaixo da
  média das mínimas vira para baixa e mostra a média das máximas (acima,
  vermelho). Uma linha por vez, em escada. Padrão N = 7 (o print).
- **Keltner pela definição da Nelogica** (ajuda.nelogica.com.br/hc/pt-br/articles/360050360131),
  substitui a do ATR acima: centro = média do **preço típico** (máx + mín +
  fech) ÷ 3; bandas = centro ± multiplicador × média da **amplitude** (máx −
  mín), na mesma janela. Padrão: média **exponencial** de **20** ("Keltner
  Channels E [20]" no print), multiplicador **1**; configuráveis a média
  (exponencial ou simples), o período, o multiplicador e a base da banda
  (amplitude ou ATR). A Nelogica não publica o multiplicador padrão:
  conferir com o Tryd do usuário quando houver dado da B3.
