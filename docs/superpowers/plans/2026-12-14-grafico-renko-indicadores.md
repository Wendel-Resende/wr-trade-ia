# Parte 2: tipos de gráfico, janela de indicadores, Renko, Keltner e Volume de Agressão — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** O gráfico da mesa passa a ter tipo à escolha (Candle, Barras, Linha, Renko "NR", Range) e uma janela de indicadores no modelo do Tryd, com Canal de Keltner e TR - Volume de Agressão, tudo guardado no desktop e nada ligado por padrão.

**Architecture:** Renko montado no motor em Rust (`grafico_renko.rs`, no molde de `grafico_range.rs`), ligado à mesa por `mesa_set_renko` e entregue no estado como `renko`. Na tela, um núcleo puro de indicadores (`nucleo/indicadores.js`: catálogo, Keltner, volume de agressão, busca) testado no Node; o desenho dos tipos e dos subpainéis fica em `ferramentas/candles.js` e `legado/10-graficos.js`.

**Tech Stack:** Rust (wt-core, wt-mesa/Tauri 2), JavaScript sem framework, `cargo test`, `node --test`.

**Spec:** `docs/superpowers/specs/2026-12-14-grafico-renko-indicadores-design.md` — o bloco final "Ajuste pelo print do Tryd" prevalece.

> **Ajuste (print do Tryd):** onde este plano fala em "tipo" `candle|barras|linha|renko|range`, leia **estilo** (`candle|barras|linha`) × **periodicidade** (`tempo`|`renko`|`range`): Task 3 guarda `grafico: { estilo, periodo: { tipo, ms?, n?, passos? } }` e `limparGrafico` valida as duas partes; Task 6 tem dois seletores (estilo e periodicidade, com os atalhos NR no seletor de periodicidade) e desenha qualquer estilo sobre qualquer periodicidade, Renko com sombra (`max`/`min`), eixo por ordem com rótulos de hora e linha de troca de dia; Task 7 desenha o Keltner só com as bandas (meio opcional, parâmetro `meio: false`), etiquetas de valor no eixo de preço e no cabeçalho, e o Saldo Acumulado como área verde/vermelha.

> **Ajuste (HiLo e Keltner da Nelogica):** o catálogo ganha `hilo` (Tendência, sobre o preço, `maisUsado`, `n = 7`). Task 4: `keltner(barras, { n = 20, media = "exp", mult = 1, base = "amplitude" | "atr", atr = 10 })` com centro na média do preço típico e bandas ± mult × média da amplitude (ou ATR de Wilder); `hilo(barras, { n = 7 }) -> { valor: (number|null)[], alta: (bool|null)[] }` com médias das N barras anteriores; testes `hilo_exemplo_da_nelogica` (máximas 101990, 101870, 101810 → 101890 na 4ª barra) e `hilo_vira_com_o_fechamento`; o teste de Keltner à mão usa a nova fórmula. Task 7 desenha o HiLo em escada (verde embaixo na alta, vermelho em cima na baixa) com valor no cabeçalho e etiqueta no eixo.

## Global Constraints

- Preço e quantidade inteiros (micros, sats). Agressor só o oficial; `conta == false` fora; desconhecido no volume e fora do saldo.
- Renko "NR" da Nelogica: `N` ≥ 2 (1 vira 2); corpo `(N−1)·t`; mesmo sentido a `N·t` do fechamento anterior (abre `t` além do fechamento); reversão a `(2N−1)·t` do fechamento anterior (abre `t` além da abertura anterior, no sentido novo); sem sombra.
- Nenhum indicador nem subpainel ligado por padrão em nenhum desktop.
- Tipos: `candle`, `barras`, `linha`, `renko`, `range`. Catálogo desta entrega: `mme`, `mma`, `vwap`, `vwapb`, `boll`, `keltner`, `hilo`, `volagr`, `saldoacum`. Nada de item que não funciona.
- Keltner padrão (Nelogica): preço típico, média exponencial 20, bandas ± 1 × média da amplitude. HiLo padrão 7.
- Até 2.000 tijolos/barras de range na tela (`RENKO_EXIBIDAS = RANGE_EXIBIDAS = 2000`).
- Sem dependência nova; scripts clássicos; testes sem rede; commits pequenos com `Co-Authored-By: Claude Opus 5.5 (1M context) <noreply@anthropic.com>`; sem push.
- Comandos: `cargo test -p wt-core grafico_renko`, `cargo test -p wt-mesa renko`, `node --test "crates/wt-mesa/ui/testes/*.test.mjs"`.

## Review Focus

1. **Preço que não é múltiplo do passo** (dado fora da grade): o Renko usa o preço arredondado ao passo para baixo e não cria tijolo a menos. → teste `preco_fora_da_grade_arredonda` (Task 1).
2. **Trocar de N no meio da sessão / sessão nova / troca de ativo**: o Renko recomeça e não mistura tijolos de configurações diferentes. → testes `trocar_n_refaz_desde_o_inicio` (Task 1) e `renko_recomeca_na_sessao_nova_e_no_ativo` (Task 2).
3. **Desktop antigo com `saldo: true`** abre com o indicador TR - Saldo Acumulado e sem a caixa antiga; desktop sem `grafico` abre em Candle. → teste `migra_saldo_e_tipo_padrao` (Task 3).
4. **Poucas barras para o Keltner** (menos que o período): vazio, nunca valor inventado. → teste `keltner_vazio_ate_o_periodo` (Task 4).
5. **Tijolo de salto e barra só com desconhecido** no Volume de Agressão: compra/venda zero, saldo zero, detalhe mostra o desconhecido. → teste `volagr_salto_e_desconhecido` (Task 4).

---

### Task 1: Renko no motor (`grafico_renko.rs`)

**Files:**
- Create: `crates/wt-core/src/grafico_renko.rs`
- Modify: `crates/wt-core/src/lib.rs` (`pub mod grafico_renko;`)

**Interfaces:**
- Produces:
  - `pub const N_MIN: i64 = 2; pub const N_MAX: i64 = 100_000;`
  - `pub struct Tijolo { pub ini_ms: i64, pub fim_ms: i64, pub o: i64, pub c: i64, pub max: i64, pub min: i64, pub alta: bool, pub salto: bool, pub parcial: bool, pub vol_sats: u64, pub compra_sats: u64, pub venda_sats: u64, pub desconhecido_sats: u64, pub n: u64, pub saldo_acum_sats: i64, pub vwap_micros: Option<i64> }` (+ `pub fn saldo_sats(&self) -> i64`)
  - `pub struct Renko { pub n: i64, pub tick_micros: i64, pub feitos: usize, pub tijolos: Vec<Tijolo>, /* estado privado: referência, sentido, formação, somas da VWAP */ }`
  - `impl Renko { pub fn novo(n: i64, tick_micros: i64) -> Result<Self, String> /* n=1 vira 2; fora de 1..=N_MAX ou tick<=0: Err */; pub fn alimentar(&mut self, n: &LinhaNegocio); pub fn atualizar(&mut self, negocios: &[LinhaNegocio]) /* igual ao range: lista encolheu = recomeça */ }`
  - O tijolo em formação é o último de `tijolos` com `parcial: true` (o = fechamento anterior, c = último preço, alta pelo lado em que andou); some quando fecha.

- [ ] **Step 1: Testes** em `grafico_renko.rs` (`#[cfg(test)]`, `neg()` como em `grafico_range.rs`, TICK = 5 pontos do mini índice representado como `5_000_000` micros):
  - `cinco_r_corpo_vinte_novo_a_vinte_e_cinco`: N=5, negócios 100000, 100025 → 1 tijolo de alta `o=100005, c=100025` (em pontos ×1e6), fechado; 100049 não fecha outro; 100050 fecha `o=100030, c=100050`.
  - `reversao_a_quarenta_e_cinco`: depois do tijolo `o=100005,c=100025`, 99985 (40 abaixo) não reverte; 99980 (45 abaixo) fecha tijolo de baixa `o=100000, c=99980`.
  - `um_r_vira_dois`: `Renko::novo(1, T).unwrap().n == 2`; `novo(0,T)` e `novo(5, 0)` dão `Err`.
  - `volume_vai_para_o_tijolo_que_fecha_e_salto_sem_volume`: em formação, compra de 3 e venda de 2 (sem fechar tijolo); depois uma compra de 1 que anda 3 tijolos de uma vez → primeiro tijolo com `compra_sats == 4`, `venda_sats == 2` (o negócio que fecha entra nele), os 2 seguintes com `salto: true` e `vol_sats == 0`.
  - `agressor_oficial_e_desconhecido`: "buy" soma em compra, "sell" em venda, "unknown" só em `desconhecido_sats` e `vol_sats`, fora de `saldo_sats`; `conta == false` ignorado.
  - `saldo_acum_e_vwap_no_fim_do_tijolo`: `saldo_acum_sats` = `saldo_compra_sats − saldo_venda_sats` do último negócio que fechou o tijolo; `vwap_micros` = Σ(preço·qtd)/Σqtd dos negócios com `conta` até ali (inteiro, arredondado para baixo), `None` sem volume.
  - `preco_fora_da_grade_arredonda`: preço 100027 com t=5 conta como 100025.
  - `trocar_n_refaz_desde_o_inicio`: `atualizar` com a mesma lista em `Renko::novo(5)` e em `novo(10)` dão resultados independentes e determinísticos (duas execuções iguais).
  - `soma_dos_tijolos_bate_com_a_fita`: Σ compra e Σ venda de todos os tijolos (incluindo o parcial) = soma da fita com `conta`.
- [ ] **Step 2:** `cargo test -p wt-core grafico_renko` → FAIL (módulo vazio).
- [ ] **Step 3:** implementar (trabalhar em passos inteiros `p = floor(preco/tick)`; laço "enquanto fecha tijolo" para o mesmo sentido e para a reversão).
- [ ] **Step 4:** `cargo test -p wt-core grafico_renko` → PASS; `cargo test -p wt-core` → PASS.
- [ ] **Step 5:** commit `Motor: Renko na regra NR (corpo N−1, novo a N, reversão a 2N−1)`.

### Task 2: Renko ligado à mesa

**Files:** Modify `crates/wt-mesa/src/main.rs` (campo `renko: RefCell<Option<Renko>>` ao lado de `range`, `fn set_renko`, comando `mesa_set_renko(n: i64)` registrado no `invoke_handler`, `renko_json` em `estado_json` ao lado de `range_json`, reinício em `trocar_ativo` como o range, `RANGE_EXIBIDAS` e `RENKO_EXIBIDAS = 2000`).

**Interfaces:**
- Consumes: Task 1.
- Produces: comando `mesa_set_renko { n }` (`0` desliga); estado `renko: null | { n, tick_micros, corpo_micros, total, tijolos: [ {ini_ms, fim_ms, o, c, max, min, alta, salto, parcial, vol_sats, compra_sats, venda_sats, desconhecido_sats, saldo_sats, n, saldo_acum_sats, vwap_micros} ] }`.

- [ ] **Step 1:** teste `renko_segue_a_fita_e_recomeca_na_sessao_nova` em `main.rs` (no molde de `range_segue_a_fita_e_recomeca_na_sessao_nova`): sem `set_renko`, `estado_json(&st)["renko"]` é null; com `set_renko(&mut st, 5)`, aparece com `n == 5`; sessão nova recomeça; `set_renko(&mut st, 0)` volta a null; troca de ativo recomeça.
- [ ] **Step 2:** `cargo test -p wt-mesa renko` → FAIL. **Step 3:** implementar. **Step 4:** PASS; `cargo test` → PASS.
- [ ] **Step 5:** commit `Mesa: Renko no estado e comando mesa_set_renko`.

### Task 3: Ajustes do gráfico no desktop (puro)

**Files:** Modify `crates/wt-mesa/ui/nucleo/desktops.js` (`limparAjustes`), `crates/wt-mesa/ui/legado/20-layouts.js` (`layoutAtual`, `limparLayout`, `aplicarLayout`); Test: `testes/grafico-ajustes.test.mjs`.

**Interfaces:**
- Produces: `ajustes.grafico = { tipo: "candle"|"barras"|"linha"|"renko"|"range", renko: { n: 2..100000 }, range: { passos: 1..100000 } }` validado em `limparAjustes` (inválido → sem `grafico`, que significa Candle com `n = 6` e `passos = 10`); `limparGrafico(g) -> objeto` exportado de `desktops.js`; migração em `limparAjustes`: `saldo === true` sem item `saldoacum` em `ind` → acrescenta `{ tipo: "saldoacum", cor: "#d7e0ea" }` e apaga `saldo`.
- [ ] **Step 1:** testes `migra_saldo_e_tipo_padrao`, `limparGrafico_recusa_tipo_e_n_invalidos` (`tipo: "kagi"`, `n: 1` vira 2, `n: "x"`), `ajustes_com_grafico_sobrevivem_a_sincronizar`.
- [ ] **Step 2:** RED. **Step 3:** implementar; `aplicarLayout` chama `aplicarGrafico(l.grafico)` (definida na Task 6; até lá, `typeof` guarda). **Step 4:** GREEN.
- [ ] **Step 5:** commit `Mesa: tipo de gráfico e Renko guardados no desktop`.

### Task 4: Núcleo de indicadores (puro)

**Files:** Create `crates/wt-mesa/ui/nucleo/indicadores.js` (carregado antes de `legado/10-graficos.js`); Test `testes/indicadores.test.mjs`.

**Interfaces:**
- Produces:
  - `IND_CATALOGO`: `{ id: { nome, categoria: "Tendência"|"Volatilidade"|"Tape Reading"|"Volume", lugar: "preco"|"painel", params: { chave: { nome, padrao, min, max, opcoes? } }, maisUsado: bool } }` com os 8 ids da constraint (`maisUsado`: keltner, volagr, vwap, mme, boll).
  - `buscarIndicadores(texto) -> id[]` (sem acento e sem caixa; vazio = todos, na ordem do catálogo).
  - `keltner(barras, { n = 20, atr = 10, k = 2, media = "exp" }) -> { meio: (number|null)[], sup: [], inf: [] }` — barras `{ h, l, c }` em micros; ATR de Wilder com true range; meio exponencial (`α = 2/(n+1)`, semente = média simples das `n` primeiras) ou simples; `null` até ter `n` barras para o meio e `atr` barras para o ATR.
  - `volumeAgressao(barras, modo) -> { valores: [{ compra, venda, saldo, desconhecido }], unidade }` — `modo` ∈ `compra|venda|saldo|ambos`; `saldo = compra − venda`; barras do Candle (velas do motor), do Renko (tijolos) ou do Range, todas com `compra_sats`, `venda_sats`, `desconhecido_sats`.
  - `novoIndicador(id) -> { tipo, cor, ...padrões }` (substitui `indNovo`, mantendo os campos `n`, `k` dos atuais para os desktops guardados).
- [ ] **Step 1:** testes:
  - `keltner_vazio_ate_o_periodo` (5 barras, n=20 → tudo null);
  - `keltner_confere_com_conta_a_mao` (série de 12 barras com n=3, atr=3, k=2: valores calculados à mão no próprio teste, comparados com tolerância 1e-6);
  - `keltner_media_simples`;
  - `volagr_modos` (compra, venda, saldo, ambos);
  - `volagr_salto_e_desconhecido` (tijolo de salto: tudo zero; barra só com desconhecido: saldo 0 e desconhecido > 0);
  - `buscar_sem_acento` (`"forca"` não acha nada nesta entrega; `"keltner"`, `"agressao"` acham; `"volat"` acha keltner e boll);
  - `catalogo_sem_item_que_nao_funciona` (todo id do catálogo tem desenho registrado: `typeof IND_DESENHO[id] === "function"` — `IND_DESENHO` vem da Task 7; até lá o teste fica marcado `todo`).
- [ ] **Step 2:** RED. **Step 3:** implementar. **Step 4:** GREEN.
- [ ] **Step 5:** commit `Mesa: núcleo de indicadores com Keltner e Volume de Agressão (puro, testado)`.

### Task 5: Janela de indicadores

**Files:** Modify `index.html` (modal `#janela-ind` no fim do `body`; botão ƒx do gráfico e Ferramentas › indicadores abrem), `legado/10-graficos.js` (`renderIndLista` passa a desenhar a lista "No gráfico" da janela; `ind` passa a guardar todos), `tema.css`; Create `ferramentas/janela-ind.js`.

**Interfaces:**
- Consumes: Task 4 (`IND_CATALOGO`, `buscarIndicadores`, `novoIndicador`).
- Produces: `abrirJanelaInd()`, `fecharJanelaInd()`; adicionar/remover/configurar continuam por `indMudou(true)` (que já redesenha e entra na conciliação do desktop).
- Layout (padrão da parte 1): esquerda — busca e categorias; centro — "Mais utilizados" (cartões) ou a lista da categoria/busca; direita — "No gráfico" com cada indicador: nome, parâmetros (campos numéricos dos `params`, select para `opcoes`), cor, olho (esconder), remover. Esc e × fecham.
- [ ] **Step 1:** teste `janela_ind.test.mjs`: carregar scripts, `abrirJanelaInd()` não lança; `adicionarIndicador("keltner")` põe `{tipo:"keltner", n:20, atr:10, k:2, media:"exp"}` em `ind`; segundo Keltner entra (mesmo tipo duas vezes); 13º é recusado (`IND_MAX = 12`).
- [ ] **Step 2:** RED. **Step 3:** implementar. **Step 4:** GREEN.
- [ ] **Step 5:** conferência na janela (DevTools, `cdp.mjs` do scratchpad): abrir, buscar "kelt", inserir, mudar parâmetro, esconder, remover; print.
- [ ] **Step 6:** commit `Mesa: janela de indicadores no modelo do Tryd`.

### Task 6: Seletor de tipo e desenho dos cinco tipos

**Files:** Modify `ferramentas/candles.js` (seletor e `aplicarGrafico`), `legado/10-graficos.js` (`renderCandles` desenha barras OHLC e linha; Renko e Range por eixo ordinal, reaproveitando o desenho de `renderRange`), `index.html` (seletor na barra do gráfico: Candle | Barras | Linha | Renko | Range; para Renko, atalhos 2R 3R 4R 5R 6R 10R 12R 15R 20R e campo N; para Range, passos), `tema.css`.

**Interfaces:**
- Consumes: Tasks 2 e 3.
- Produces: `aplicarGrafico(g)` (valida com `limparGrafico`, chama `invoke("mesa_set_renko", { n })` quando tipo é renko e `{ n: 0 }` quando não; `mesa_set_range` quando tipo é range; atualiza seletor e redesenha); `graficoAtual() -> { tipo, renko: { n }, range: { passos } }`; `barrasDoTipo(e) -> { barras, eixo: "tempo"|"ordem" }` usado pelos indicadores (velas do período, tijolos, ou barras de range).
- Regras de tela: em `eixo === "ordem"` a barra de desenho mostra só o cursor, a linha horizontal e apagar; níveis e alertas de preço desenham; marcas e calor não; período some e aparece o tamanho; tijolo de salto com `stroke-dasharray`; detalhe ao passar o mouse mostra início, fim, compra, venda, desconhecido.
- [ ] **Step 1:** teste `tipos.test.mjs`: `barrasDoTipo` devolve as velas no candle, os tijolos no renko (sem o parcial marcado como fechado), as barras do range no range; `aplicarGrafico({tipo:"renko", renko:{n:1}})` chama `mesa_set_renko` com `n:2` (invoke espionado no contexto).
- [ ] **Step 2:** RED. **Step 3:** implementar. **Step 4:** GREEN.
- [ ] **Step 5:** conferência: replay, os cinco tipos; Renko 6R e 20R; linha horizontal criada sobre o Renko continua no Candle; desenho de tendência some no Renko e volta no Candle; prints.
- [ ] **Step 6:** commit `Mesa: tipo de gráfico à escolha (Candle, Barras, Linha, Renko NR, Range)`.

### Task 7: Indicadores desenhados (Keltner sobre o preço; subpainéis)

**Files:** Modify `legado/10-graficos.js` (desenho dos indicadores de preço passa por `IND_DESENHO`), `ferramentas/candles.js` (subpainéis empilhados no lugar do `#ch-candles-saldo`: um `div.chart-painel` por indicador de painel visível, altura por `dividirAltura`), `ferramentas/forca-cvd.js` (o desenho do saldo vira o do indicador `saldoacum`), `index.html` (remove a caixa "saldo acumulado embaixo").

**Interfaces:**
- Consumes: Tasks 4 e 6 (`keltner`, `volumeAgressao`, `barrasDoTipo`).
- Produces: `IND_DESENHO: { [id]: (ctx) => svg }` para os 8 ids; o teste `catalogo_sem_item_que_nao_funciona` da Task 4 sai de `todo`.
- Volume de Agressão: histograma por barra no mesmo eixo X do gráfico (tempo ou ordem); cabeçalho do subpainel com nome, modo, unidade (`BTC`) e valor da última barra; aviso "sobre as últimas N barras" quando `total > exibidas`.
- Saldo Acumulado no Renko/Range: usa `saldo_acum_sats` de cada barra; no Candle, a série atual do motor.
- [ ] **Step 1:** RED do teste da Task 4 tirado de `todo`; teste `paineis.test.mjs`: dois indicadores de painel → dois subpainéis; nenhum → nenhum.
- [ ] **Step 2:** implementar. **Step 3:** GREEN (`node --test` todo).
- [ ] **Step 4:** conferência: Renko 6R + Keltner + Volume de Agressão (saldo) juntos; trocar para Candle e voltar sem perder; fechar e abrir a mesa: igual; totais do Volume de Agressão somados = fita no mesmo instante (DevTools: somar `compra_sats` dos tijolos e comparar com a soma da fita com `conta`).
- [ ] **Step 5:** commit `Mesa: Keltner e Volume de Agressão no gráfico, subpainéis empilhados`.

### Task 8: Guia, conferência final

**Files:** Modify `docs/INDICADORES.md` (catálogo, Keltner, Volume de Agressão, janela), `docs/GUIA-DA-MESA.md` (tipos de gráfico, Renko NR com a regra e a fonte).

- [ ] `cargo test` → PASS; `node --test "crates/wt-mesa/ui/testes/*.test.mjs"` → PASS.
- [ ] Conferência: nenhum desktop de fábrica com indicador; cores escolhidas valem nos tijolos e no histograma; exportar CSV, alertas de preço e janela solta continuam.
- [ ] Commit `Mesa: guia da parte 2 (tipos de gráfico, Renko NR, indicadores)`.
