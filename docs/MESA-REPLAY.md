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

- `scripts/binance_mesa_testes.py` — **10/10** na rodada 2 (portão
  (truncada, metadados
  vazios, falha declarada, pasta inexistente), pontos da gravação x cálculo
  independente em Python (melhores ofertas, spread, uid e saldo na linha do
  snapshot COM ponte e em pontos adiante), determinismo headless (duas
  execuções idênticas), lado desconhecido fora do saldo, saldo assinado
  151902Z (final −5,50232 BTC), saldo sintético (positivo/zero/negativo/troca
  de sinal/1 sat/reenvio exato/desconhecido), ausência de dado futuro antes
  do 1º negócio, campos inválidos/divergência bloqueando, e métricas
  (VWAP/velas/volume por preço) x cálculo independente em 151902Z e em
  sessão sintética com silêncio/limite/reenvio.
- Testes unitários Rust do `wt-mesa`: **15/15** (formato com sinal sem
  truncar, passo = 1 evento com horários iguais, pausa congela relógio,
  retomada sem pulo, teto do relógio no fim da fita, troca de sessão falha
  limpa estado, duplicata fora do saldo, campo inválido bloqueia).
- Sessões de teste são cópias em `data/binance/mesa-testes/` (originais
  preservadas). O modo headless `wt-mesa verificar --pasta P --pontos
  "l1,l2"` existe para os testes e para conferência sem GUI.
- Regressões do marco: `cargo test --locked --offline -p wt-core` 59 lib +
  9 integração; suíte do livro 31/31; negócios 16/16.

### Rodada corretiva 1 (revisão do PIT sobre 05b8c2b)

- **Saldo assinado**: o total e o saldo por linha saem com sinal
  (`i128`, nada de `saturating_sub` que zerava negativos); formato até 8
  casas decimais sem zeros à direita — 1 sat aparece como 0.00000001, não
  como zero. Reenvio EXATO (t, p, q, m) entra na fita mas não soma saldo
  (mesma regra da verificação de negócios). Tela e JSON conferidos contra
  cálculo independente: 151902Z final −5,50232 BTC (2,17555 − 7,67787).
- **Sem dado futuro**: contagem zero não consulta o negócio 1 (o
  `saturating_sub(1)` antigo vazava o primeiro negócio antes de qualquer
  negócio ser processado — achado do PIT, corrigido no JSON e no headless).
- **Validação numérica**: `t`, `p`, `q` e `received_local_ms` inválidos ou
  ausentes num negócio bloqueiam a sessão (motivo por linha); fim
  incoerente, contagens divergentes e falha declarada seguem bloqueando.
- **Troca de sessão**: falha na carga (pasta errada/ilegível) LIMPA o
  estado; a mesa nunca continua exibindo cotação de sessão antiga.
- **Relógio**: passo avança exatamente UM evento mesmo com horários
  iguais e não avança o relógio; pausa congela; retomada não pula;
  silêncio avança pelo pacing; no fim o relógio tem teto (maior horário da
  fita). `--velocidade N` e `--parar-em-linha L` no CLI; o seletor da UI
  espelha a velocidade efetiva.
- **Evidência visual só da janela** (sem área de trabalho privada):
  `mesa-151902Z-intermediario.png` (1500/3006, 49,9%, PAUSADO, saldo
  −3,10437 BTC / 969 negócios == headless −310437000 sats) e
  `mesa-151902Z-final.png` (3006/3006, 100%, fim, saldo −5,50232 BTC /
  2027 negócios, idade 54 ms fim_coleta). Capturas via
  `captura_mesa.ps1` (recorte pelo retângulo da janela). Capturas de tela
  cheia antigas removidas. `pontos-151902Z.json` regenerado com
  `saldo_liquido_sats`.
- Limitação observada: a vazão da thread de feed depende da carga da
  máquina (capturas de evidência usam 100× e pausa automática para serem
  determinísticas).

### Rodada corretiva 2 (revisão do PIT sobre 7153d0f): métricas e legibilidade

- **Métricas no replay offline**: velas temporais OHLCV + saldo por
  intervalo (período 1 s), VWAP da sessão e volume negociado por preço
  (top 10 ticks de 0,01 USDT), em painéis da própria mesa. Só negócios
  JÁ PROCESSADOS, cada um uma vez (reenvio exato fora); ordens do livro
  não entram nas métricas; lado desconhecido entra no volume e no VWAP,
  fora do saldo.
- Cada painel indica **período** (1 s), **fonte de horário** (recepção
  local) e **vela parcial** (marcação "parcial" em âmbar até o bucket
  fechar no relógio virtual).
- **Legibilidade**: topo do livro destacado (melhor compra/venda em fundo
  mais forte); fita rola até o negócio mais recente (e para quando o
  usuário sobe a fita para inspecionar).
- **Referência de tempo explícita** dos indicadores: `relogio_ref` no
  estado e chip "ref" na UI (em andamento / pausado no último evento /
  fim_coleta); passo e pausa não antecipam evento (teste unitário).
- **Testes**: `binance_mesa_testes.py` **10/10** (novos: métricas da
  151902Z nos pontos 177/1500/3006 contra cálculo independente — VWAP
  num/den exatos, todas as velas, volume por preço; métricas sintéticas:
  silêncio sem bucket, limite de bucket 2999 ms, reenvio e desconhecido);
  unitários wt-mesa **15/15** (OHLCV/VWAP/volume por preço, pausa/passo
  estáveis); regressões wt-core 59 lib + 9 integração, livro 31/31,
  negócios 16/16.
- **Evidência**: capturas da área cliente com os painéis
  (`mesa-151902Z-intermediario.png`: 1500/3006 PAUSADO, −3,10437 BTC/969;
  `mesa-151902Z-final.png`: 3006/3006 fim, −5,50232 BTC/2027, VWAP
  48085,40 USDT). Conferidas antes de entregar.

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
