# Mesa de Replay (somente replay, offline)

Primeira fatia desktop da WR Trade IA: carregar uma sessão GRAVADA e
validada do livro Spot BTCUSDT, exibir livro, fita de negócios, relógio
comum, origem, idade e estado, com pausar/retomar. Ramo `feat/mesa-replay`,
a partir de `223820a` (rodada corretiva do livro). **Nenhuma conta, nenhum
sinal, nenhuma ordem, nenhum socket de mercado**: tudo vem da gravação.

## Arquitetura: um motor só

A orquestração do procedimento oficial do provedor foi extraída do binário
`wt_livro` para a biblioteca `wt_core::replay_livro` (commit deste marco):
retenção por ciclo, ponte oficial tudo-ou-nada, invalidação imediata em
abertura de ciclo/perda/queda, idade unificada e contadores. `wt_livro`
(replay e terminal) e `wt-mesa` (janela desktop) consomem a MESMA
biblioteca — critério técnico do AGENTS.md ("usar a mesma lógica no replay
e na leitura ao vivo"). O estado do livro é o motor real
(`connectors::binance_livro`): snapshot + diffs com validação atômica.

- `crates/wt-core/src/replay_livro.rs` — `ReplaySessao` (alimentar/quadro/
  finalizar), `estado_exibido`, ponte e helpers; 3 testes unitários.
- `crates/wt-core/src/bin/wt_livro.rs` — CLI, medição de processamento e
  exibição (quadros JSON / terminal), sobre a biblioteca.
- `crates/wt-mesa/` — janela Tauri (`wt-mesa`), UI em `ui/index.html`,
  sem dependências novas (mesmas versões já travadas do `wt-ui`).

## Portão da sessão (antes de exibir cotações)

`carregar_sessao` + `validar_sessao` bloqueiam, com motivos explícitos,
sessão vazia, fita sem `fim_coleta` (truncada), sem snapshot, metadados
incompletos (`inicio_ms`, `fim_coleta_ms`, `duracao_ms`, `mensagens`,
`depths`, `trades`, `snapshots`), fim incoerente, captura com falha
declarada, intervalo inválido aberto e divergência de contagens brutas
(fita x metadados). Sessão bloqueada NÃO mostra cotação: a UI exibe a
lista de motivos. Testado em `scripts/binance_mesa_testes.py`.

## Processamento: sequencial, sem evento futuro

A thread de feed avança o relógio virtual da mesa (`tempo_replay_ms`) e
processa as linhas DA GRAVAÇÃO em ordem; o estado exposto é sempre o do
ponto já processado (progresso, relógio, quadro e fita até ali). Pausa
congela o relógio; "passo" processa exatamente UM evento e pausa de novo;
velocidades 1×/5×/10×/50×/100×. Nenhum dado é inventado: preço, quantidade,
agressor, horários e ids vêm da fita.

- Agressor OFICIAL pela marca `m` da Binance: `true` = agressor vendeu,
  `false` = agressor comprou, ausente = **desconhecido** (entra no volume,
  fica fora do saldo). Nunca inferido por preço/cor.
- Saldo acumulado: compra − venda em satoshi, pré-computado pela ordem da
  gravação (função pura dos negócios até o ponto).
- Relógio comum = recepção local registrada na gravação; idade e estado
  vêm do mesmo `ReplaySessao` do replay (incluindo livro cruzado nunca
  válido e defasagem por silêncio).
- Unidades exatas: preço em milionésimos de USDT, quantidade em satoshi.

## Testes

- `scripts/binance_mesa_testes.py` — **4/4**: portão (truncada, metadados
  vazios, falha declarada, pasta inexistente), pontos da gravação x cálculo
  independente em Python (melhores ofertas, spread, uid e saldo na linha do
  snapshot COM ponte e em pontos adiante), determinismo headless (duas
  execuções idênticas) e lado desconhecido fora do saldo.
- Sessões de teste são cópias em `data/binance/mesa-testes/` (originais
  preservadas). O modo headless `wt-mesa verificar --pasta P --pontos
  "l1,l2"` existe para os testes e para conferência sem GUI.
- Regressões do marco: `cargo test --locked --offline -p wt-core` 59 lib +
  9 integração; suíte do livro 31/31; negócios 16/16.

## Evidência visual

`data/binance/mesa-evidencia/mesa-151902Z-final.png`: janela da mesa com a
sessão de referência `livro-20261212T151902Z` ao fim do replay (100%):
livro 1.150 compra / 1.041 venda, spread 0,01 USDT, uid 105213454253
(idêntico ao conferido em `pontos-151902Z.json`), fita com agressor
COMPRA/VENDA/DESC e saldo, relógio 2026-12-12 15:19:07, origem
"data-api.binance.vision + data-stream.binance.vision", estado `valido`,
idade de profundidade 1 ms. `pontos-151902Z.json`: estados headless nos
pontos 166 (pré-snapshot: ressincronizando, sem cotação válida), 177
(linha da foto, ponte aplicada), 1.500 e 3.006 (fim).

## Limitações desta fatia

- Somente replay gravado; leitura ao vivo e histórico não estão aqui.
- Sem velas, VWAP, perfil de volume e saldo por intervalo (próximas fatias
  do produto; a prévia `Mesa-WR.html` segue como referência visual com
  dados fictícios).
- Sem sinal de compra/venda nesta fatia (fora de escopo, por decisão).
- A janela usa o WebView2 do sistema; o build não altera a instalação
  existente (app NSIS preservado).
- Relatório de processamento da mesa não inclui latência de rede (não há
  rede nesta fatia).

## Próximo passo

Revisão do PIT; depois, se aprovado, as próximas fatias da mesa (saldo por
intervalo, volume por preço, velas temporais, VWAP) e a leitura ao vivo com
o mesmo motor.
