# Parte 1: base da mesa (molde de janela, tema e desktop Day Trade)

Data: 2026-12-14. Ramo: `feat/mesa-base`, a partir de `feat/mesa-repouso` (00485b2).
Origem: conversa com o usuário e mockups aprovados em
`D:\WR Trade IA\mesa-design\.superpowers\brainstorm\976-1797287439\content\`
(fora do repositório): `dom-visual.html` (opção B) e `desktop-daytrade.html`. Referência funcional: Tryd Pro (print do usuário e
`D:\WR Trade IA\referencia-tryd.md`), sem copiar código, textos ou marca.

## Intenção

Hoje a mesa (`crates/wt-mesa`) tem quase todas as ferramentas de uma
plataforma profissional, mas a tela é difícil de operar e de entender: muitos
dados, controles espalhados, cada ferramenta com um jeito próprio de mostrar
cabeçalho, opções e cores. Três rodadas de "tela no estilo da referência"
(r62, r65a, r65b) mexeram só no estilo dentro do arquivo único
`ui/index.html` (cerca de 5.800 linhas) e não resolveram.

A parte 1 cria a **base** em que todas as ferramentas se apoiam: um tema, um
molde de janela comum e um arquivo por ferramenta. As ferramentas que já
existem passam para essa base uma a uma. As partes seguintes (fluxo,
gráficos, indicadores, ações e opções, ProfitDLL) vão usar a mesma base.

## O que o usuário decidiu

- **Mesa densa, estilo Tryd, e dinâmica.** Várias janelas visíveis ao mesmo
  tempo. Qualquer ferramenta pode ir para qualquer janela.
- **Desktops do usuário.** Ele monta, salva com um nome e escolhe qual usar
  (Day Trade, Ações, Opções…). Os de fábrica são só um ponto de partida.
- **Visual B do Super DOM:** fundo escuro neutro; preço em azul (compra) ou
  vermelho (venda) só no texto; barra proporcional à quantidade de cada
  nível; último preço em laranja com contorno; boleta presa embaixo do DOM
  (Compra, C Merc., Zerar, Inverter, V Merc., Venda; Qtd e Preço; linha de
  posição, médio e resultado), com a marca "SIMULADO" numa linha curta.
- **Padrão para todas as ferramentas** (mockup "desktop-daytrade", aprovado):
  cabeçalho de uma linha (nome, ativo, variação, ícones + ⚙ ⇱ ✕); colunas
  curtas; azul e vermelho só no texto e nas barras; laranja no último preço;
  abas de visão no rodapé da janela; opções extras atrás da ⚙; alertas como
  tabela de frases curtas; barra de estado sempre com a origem e a idade do
  dado.
- **Abordagem B** (ver abaixo): dividir a interface em módulos, ferramenta a
  ferramenta, sem framework.
- **Ordem das partes:** 1 base → 2 fluxo → 3 gráficos e desenhos →
  4 indicadores → 5 ações e opções. A ProfitDLL fica para o final.
- **Cores de compra e venda à escolha do usuário.** Azul e vermelho são só
  o padrão. Em **Aparência** o usuário escolhe a cor de compra, de venda e
  do último preço (seletor de cor livre, além dos pares prontos que já
  existem: azul e vermelho, verde e vermelho). A escolha vale para tudo:
  texto e barras do DOM, livro, fita, volume por preço, candles, saldo,
  alertas e janelas soltas, porque todas leem as mesmas variáveis
  (`--compra`, `--venda`, `--ultimo`). Os tons das barras e fundos são
  derivados da cor escolhida (transparência), sem segunda escolha. A
  escolha é global (não por desktop) e fica em `wt-mesa.aparencia`; cor
  inválida volta ao padrão. Os botões da boleta seguem as mesmas cores.
- **Desktops guardam sozinhos.** Qualquer mudança (mover ou redimensionar
  janela, juntar abas, trocar período, indicadores, opções da ⚙) fica no
  desktop na hora e volta igual na próxima abertura. "Salvar como…" cria
  uma cópia com outro nome. Mexer num desktop de fábrica cria uma cópia do
  usuário com o mesmo nome; o original volta por "voltar aos de fábrica". A
  opção atual "guardar sozinho no layout em uso" deixa de ser opção e vira
  o comportamento.
- Indicadores continuam **à escolha** (o gráfico abre limpo); a ampliação do
  catálogo é da parte 4.

## Objetivos

1. `ui/tema.css` com as cores e medidas aprovadas, em variáveis (`--compra`,
   `--venda`, `--ultimo`, `--fundo`, `--janela`, `--titulo`, `--linha`,
   `--texto`, `--apagado`…). É o tema padrão. O seletor de aparência atual
   continua e passa a trocar apenas essas variáveis.
2. **Molde de janela** comum (`ui/nucleo/molde.js`): cabeçalho de uma linha,
   corpo, rodapé de abas opcional e painel da ⚙ que abre sobre o corpo. Toda
   ferramenta é desenhada dentro dele; nenhuma desenha o próprio cabeçalho.
3. **Um arquivo por ferramenta** em `ui/ferramentas/<id>.js`, com o mesmo
   contrato (abaixo). `index.html` fica só com a casca: menus, barra de
   ferramentas, área de trabalho, barra de estado e o carregamento dos
   módulos.
4. **Redesenho no visual novo** das ferramentas do desktop Day Trade: Super
   DOM com boleta, Livro de ofertas, Times & Trades (com as abas que já
   existem), Monitor de cotações, Candles + Saldo acumulado, Volume por preço
   e Alertas de fluxo.
5. As **demais ferramentas** (leitura de agressão, força de agressão, pivot,
   regras de coloração, agente de IA, volume e saldo, perfil, range,
   footprint, repouso, tabela de velas, backtest, ordens simuladas) passam
   para o molde e o tema **sem redesenho**. O redesenho delas é da parte 2
   em diante.
6. **Desktop "Day Trade" de fábrica** com a geometria do mockup aprovado:
   Livro | Super DOM com boleta (duas linhas de altura) | Monitor | Gráfico
   com saldo acumulado; embaixo Times & Trades | Volume por preço | Alertas.
   Os outros de fábrica (Fluxo, Gráficos, Footprint, Repouso, Backtest)
   continuam disponíveis.
7. **Desktops à vista:** abas de desktops na barra de ferramentas, ao lado
   do ativo, com "+" (desktop novo) e "salvar como…"; a barra de estado
   mostra o desktop em uso. O menu Desktops continua com
   gerenciar, renomear, duplicar, favorito, excluir e voltar aos de fábrica.
8. **Barra de estado** sempre com origem (replay da gravação, Binance
   pública, MT5), idade do dado e motivo de leitura suspensa, como já exige
   o projeto.

## Fora do escopo

- Ferramentas novas e mudanças de cálculo (partes 2 a 5).
- ProfitDLL ligada à mesa.
- Ampliar o catálogo de indicadores.
- Qualquer mudança no Rust (`crates/wt-core`, `crates/wt-mesa/src`), nos
  comandos do Tauri ou no que é gravado. Se algo no Rust se mostrar
  necessário, para e volta ao usuário.
- Ordem real, conta ou corretora.

## Anti-objetivos (falha mesmo se "funcionar")

- Perder uma função que existe hoje: atalhos, janelas soltas, abas, desenhos,
  alertas de preço, centralizar do DOM, filtro da fita, exportar CSV,
  publicação da tela para o MCP (`mesa_publicar_tela`), agente de IA,
  backtest, replay e ao vivo.
- Fazer a boleta parecer real: a marca "SIMULADO" fica sempre visível e o
  fluxo de aprovação atual (proposta → risco → aprovação → simulador) não
  muda.
- Esconder origem, idade ou motivo de bloqueio do dado.
- Mostrar dado inventado. Janela de ferramenta que depende de uma fonte
  ausente diz qual fonte falta.
- Apagar desktops ou preferências que o usuário já salvou.

## Restrições

- Sem framework e sem dependência nova: HTML, CSS e JavaScript em
  arquivos de script separados (clássicos, carregados em ordem fixa e
  dividindo o mesmo escopo global, como o script único de hoje; módulos ES
  exigiriam reescrever as importações de 4.600 linhas de uma vez), servidos
  pelo Tauri a partir de `ui/` como hoje (`frontendDist: "ui"`,
  `withGlobalTauri: true`, `invoke` por `window.__TAURI__`).
- As janelas soltas (`solta-*`) carregam o mesmo `index.html`; os módulos
  têm de funcionar nas duas.
- Sem rede: fontes do sistema (Segoe UI e Consolas, já usadas).
- Identificadores de painel (`livro`, `fita`, `dom`, `sim`, `candles`,
  `cvd`…) **não mudam**, porque os desktops salvos dependem deles.
- Chaves do `localStorage` (`wt-mesa.*`) continuam lidas. Se o formato de
  desktops mudar, há uma migração que roda uma vez e mantém uma cópia do
  formato antigo (`wt-mesa.layouts.v1-backup`).
- Regras do `AGENTS.md`: trabalho em D:, ramo próprio, diff revisado,
  arquivos selecionados um a um, sem gravações de mercado nem builds no
  commit.

## Abordagens consideradas

| | Abordagem | Prós | Contras |
|---|---|---|---|
| A | Repaginar dentro do `index.html` | Mais rápido | Repete r62/r65, que não resolveram; cada ferramenta continua com seu jeito; partes 2 a 5 inflam o mesmo arquivo |
| **B** | **Dividir em módulos com molde comum, ferramenta a ferramenta (escolhida)** | Coerência garantida pelo molde; migração gradual com a mesa sempre usável; partes futuras viram um arquivo novo; sem instalação | Custa mais que a A |
| C | Refazer em React ou Svelte | Código organizado | Node, build e reescrita de 4.600 linhas de uma vez; muito tempo sem tela utilizável; risco de perder funções |

O usuário escolheu a **B**.

## Como fica

### Arquivos

```
crates/wt-mesa/ui/
  index.html            casca: menus, barra, área, estado, <script type="module" src="principal.js">
  tema.css              variáveis e estilos comuns (tabela, botões, abas, barras)
  principal.js          inicia: lê estado, monta desktops, liga eventos, laço de atualização
  nucleo/
    tauri.js            invoke e eventos (único lugar que toca window.__TAURI__)
    estado.js           último estado recebido (e_ultimo), ativo, origem e idade
    formatos.js         preço, quantidade, hora, sinais (funções puras)
    molde.js            janela: cabeçalho, corpo, rodapé de abas, ⚙
    janelas.js          área de trabalho: mover, redimensionar, juntar abas, soltar (r54/r55)
    desktops.js         desktops de fábrica, salvar, migrar formato antigo
    menus.js            barra de menus e atalhos
    registro.js         catálogo de ferramentas (id → módulo)
  ferramentas/
    dom.js livro.js fita.js cotacoes.js candles.js cvd.js volpreco.js alertas.js
    agressao.js forca.js pivot.js coloracao.js agente.js volliq.js perfil.js
    range.js foot.js repouso.js velas.js bt.js sim.js
```

Os nomes dos arquivos de ferramenta seguem os ids do `CATALOGO` atual.

### Contrato de uma ferramenta

```js
export default {
  id: "dom",                    // igual ao id atual do painel
  nome: "Super DOM",
  abas: null,                   // ou [{ id: "negocios", nome: "Negócios" }, …] no rodapé
  montar(corpo, ctx) {},        // cria o DOM interno uma vez
  atualizar(estado, ctx) {},    // recebe o estado novo; desenha só se mudou
  opcoes(painel, ctx) {},       // opcional: preenche o painel da ⚙
  sair(ctx) {},                 // opcional: limpa timers e ouvintes
};
```

`ctx` dá acesso a `invoke`, formatos, preferências da ferramenta (lidas e
salvas em `wt-mesa.<id>.*`) e ao ativo da janela. O cabeçalho (nome, ativo,
último preço e variação) é desenhado pelo molde, nunca pela ferramenta.

### Ordem da migração (cada passo deixa a mesa usável)

1. Casca, `tema.css`, núcleo e molde. As ferramentas antigas entram no molde
   por um adaptador que embrulha a seção `sec-*` existente: a mesa funciona
   igual, só com o cabeçalho e as cores novas.
2. Desktop Day Trade de fábrica, abas de desktops, guardar sozinho e
   "salvar como…".
3. Redesenho, uma ferramenta por vez e um commit por ferramenta: Super DOM +
   boleta → Livro → Times & Trades → Monitor → Candles + Saldo acumulado →
   Volume por preço → Alertas.
4. As demais passam do adaptador para o próprio módulo, sem redesenho.
5. Sai o adaptador e o código morto do `index.html`.

### Verificação

- `cargo test` e os testes Python existentes continuam passando sem
  mudança (nada no Rust muda).
- `node --test crates/wt-mesa/ui/testes/`: testes das funções puras
  (formatos; validação das cores escolhidas e derivação dos tons;
  migração de desktops antigos → novos sem perder janela; todo id
  do catálogo tem módulo; contrato completo em cada módulo). O Node 24 já
  está instalado; nenhum pacote é baixado.
- **Conferência visual** a cada passo: abrir a mesa no replay
  (`data\binance\livro-backtest`), print do desktop Day Trade e de cada
  ferramenta redesenhada, comparando com o mockup aprovado.
- **Lista de funções que não podem sumir** (anti-objetivos), conferida à mão
  no fim: trocar a cor de compra e de venda (ex.: verde e roxo) e ver a
  mudança em todas as ferramentas e numa janela solta; soltar e prender janela, juntar abas, salvar, trocar e voltar
  desktop, centralizar DOM, filtro da fita, desenhos, alertas de preço,
  exportar CSV, agente, backtest, ao vivo da Binance.
- Os números mostrados não mudam: os totais da fita, do saldo e do perfil
  no replay são iguais antes e depois (mesma gravação, mesmo instante).

## O que fica para quem constrói

- Detalhes de espaçamento, tamanhos de fonte e ícones, desde que fiquem no
  padrão aprovado e em `tema.css`.
- Como o adaptador embrulha as seções antigas.
- A divisão exata das funções do `index.html` entre os módulos do núcleo.

## Escolhas feitas por Claude (para o usuário conferir)

- **"Telas" e "layouts" viram uma coisa só: "desktop".** Hoje a mesa tem
  telas (abas) e layouts com nome (conjuntos de telas). Para o usuário isso
  é um conceito só: um desktop é uma tela com janelas, salvo com um nome.
  - **Migração:** as telas em uso (`wt-mesa.layout-ultimo`) viram os
    desktops, com o mesmo id e nome. Os layouts com nome
    (`wt-mesa.layouts`) não viram desktops sozinhos, para não multiplicar
    abas: ficam no backup `wt-mesa.layouts.v1-backup` e aparecem em
    **Desktops › importar layout antigo**, que traz as telas daquele layout
    como desktops (nome repetido ganha " (2)", " (3)"…).
  - **Ajustes por desktop:** período, indicadores, marcas, mapa de calor e
    agrupamento do DOM passam a ser de cada desktop, como no Tryd, onde
    cada desktop guarda a configuração das suas janelas. Na migração, cada
    desktop recebe os ajustes que estavam valendo.
  - **Abas da barra:** mostram todos os desktops do usuário, na ordem do
    gerenciador. Apagar fica no gerenciador, com confirmação.
- **Abas no molde:** ferramentas juntas numa janela ficam em abas no
  **cabeçalho** (como as abas de ativo do Tryd); abas de **visão** da
  própria ferramenta (Negócios, Ordem Original…; Favoritos, Ações…) ficam
  no **rodapé**. A opção atual "abas embaixo" deixa de existir.
- **Gráfico com saldo:** `candles` ganha a opção "saldo acumulado embaixo"
  (subpainel no mesmo eixo de tempo), ligada no desktop Day Trade. `cvd`
  continua como ferramenta própria para quem quer janela separada. Nenhum
  id novo.
- **Desktops de fábrica:** Day Trade (id `operacao`, que substitui
  "Operação" com a geometria nova), Leitura do fluxo (`leitura`), Gráficos
  (`graficos`), Footprint (`footprint`), Repouso e livro (`repouso`) e
  Backtest (`backtest`). Ids mantidos, então `--visao operacao` abre o Day
  Trade.
- **Aparência:** o visual aprovado vira o tema padrão "WR" e é aplicado uma
  vez na primeira abertura depois da mudança, mesmo com aparência salva (a
  antiga fica em `wt-mesa.aparencia.v1-backup`). Os temas e paletas
  existentes continuam como conjuntos de variáveis em `tema.css`; as cores
  dos gráficos em canvas passam a ler as mesmas variáveis (fim do `COR`
  fixo no JavaScript). Nenhum tema esconde mais a boleta do DOM.
- **A boleta continua com o fluxo de aprovação atual.** Clicar em Compra ou
  Venda cria uma proposta, que aparece como "aguardando aprovação" na linha
  da posição, como hoje. Ordem com um clique seria uma decisão à parte.
- **A lista de ordens e propostas** continua numa ferramenta própria
  ("Ordens simuladas", id `sim`), fora do DOM, para não encher a boleta.
- **O caminho com espaço** (`D:\WR Trade IA\...`) não é defeito da mesa: o
  bloqueio que apareceu veio do `Start-Process` do PowerShell, que não pôs
  aspas no argumento. Nada a corrigir.
