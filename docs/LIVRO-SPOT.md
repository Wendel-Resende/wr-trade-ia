# Livro de ofertas BTCUSDT Spot — WR Trade IA

Marco do livro de ofertas local: sincronização, gravação, replay determinístico
e exibição no terminal. Ramo `feat/binance-livro` (base `ee059f9` do ramo
`feat/binance-spot-fluxo`). Sem sinal de compra/venda, sem dashboard, sem conta,
chaves, ordens, MT5 ou instalação.

## O que é implementado

- **Livro local sincronizado** (`wt_core::connectors::binance_livro`): estado
  vivo do book BTCUSDT Spot seguindo EXATAMENTE o procedimento oficial do
  provedor ("How to manage a local order book correctly"):
  1. snapshot REST (`data-api.binance.vision/api/v3/depth`, até 1000 níveis
     por lado) define o livro (`lastUpdateId`);
  2. diffs `btcusdt@depth@100ms` aplicados em ordem de chegada:
     - `u` < id do livro → evento antigo, ignorado (estado `defasado`);
     - `U` > id do livro + 1 → eventos perdidos: livro descartado e
       ressincronização (`ressincronizando`) até novo snapshot;
     - caso contrário: quantidade nova em cada nível; **quantidade zero
       remove o nível**.
- **Captura** (`scripts/binance_livro_capture.py`): conecta PRIMEIRO e só
  então solicita o snapshot REST (não bloqueante: negócios e profundidades
  continuam sendo gravados durante a busca, com instante da SOLICITAÇÃO e do
  RECEBIMENTO EFETIVO registrados na fita). A **ponte oficial** é feita na
  captura: eventos retidos com `u` <= `lastUpdateId` são superados pelo
  snapshot; o primeiro remanescente precisa ter o `lastUpdateId` dentro de
  `[U;u]` (caso degenerado `u` == `lastUpdateId` deixa o próximo evento com
  `U` == `lastUpdateId` + 1 e continuidade perfeita — aceito; `U` >
  `lastUpdateId` + 1 é perda real); passo 3 oficial: snapshot estritamente
  mais antigo que o primeiro evento do PROCEDIMENTO ATUAL (ao reconectar, a
  referência é a do NOVO procedimento — docs oficiais, "restart") →
  repetição com snapshot novo. A pré-checagem de continuidade roda antes de
  aprovar qualquer ponte (nada parcial é aplicado como válido). Sem ponte
  válida o livro NÃO é habilitado (nunca se avança por cima de perda ou
  falha do REST). Gap de update IDs, reconexão ou estouro do buffer repetem o
  procedimento com o estado reiniciado por ciclo (`hold`, contador; limite
  efetivo comprovado em estouros repetidos), tudo gravado na fita em ordem
  (`ponte`, `ponte_falha`, `snapshot_solicitado`, `snapshot_recebido`,
  `snapshot_falhou`, `buffer_cheio`, `gap_detectado`, `queda_de_conexao`,
  `recuperacao_concluida`, `periodo_invalido`). Período inválido usa o
  INÍCIO OBSERVADO (última profundidade contínua conhecida), sem período
  artificial; recuperação só é dada como concluída depois que a ponte
  confirma continuidade; queda/lacuna sem recuperação deixa
  `intervalo_invalido_aberto` nos metadados.
- **Replay determinístico** (`wt_livro replay`): mesma fita, mesmos quadros,
  sempre. Retenção e ponte em CADA ciclo de sincronização (eventos recebidos
  durante o REST de um snapshot novo são retidos e aplicados pela ponte, não
  ao livro velho). Quadros JSON com melhores ofertas, spread, níveis, totais,
  estado, idade unificada (`idade_recepcao_ms` com `idade_fonte`, só diff
  aplicado renova; `ultimos_negocios_ms`; `idade_bolsa_ms` com relógio E) e
  `estado_exibido` comum ao terminal; relatório final com contadores, ponte
  inicial (origem: linha do snapshot; aplicação: linha de cada diff) e tempo
  de processamento. Acima de 5 s de silêncio de profundidade o terminal e os
  quadros mostram **defasado com motivo**, mesmo havendo negócios.
- **Verificador independente** (`scripts/binance_livro_check.py`): gera a
  grade de quadros ESPERADA por conta própria (simulação em `Decimal` sobre a
  fita crua, sem tocar no Rust) e exige do replay a mesma quantidade de
  quadros, ordem, linha, `as_of`, estado, níveis exatos, totais e contadores.
  Omissão, duplicação ou adulteração é FAIL; sessão sem `captura.json` (ou
  corrompido) é FAIL com motivo marcado; sessão incompleta/truncada (sem
  `fim_coleta`), sem sincronização, só com metadados ou com intervalo
  inválido aberto também é FAIL; contagens brutas são reconciliadas (fita x
  metadados). Mede inicialização (solicitação, recebimento, latência,
  primeiro evento aplicado por IDs e horários, origem x aplicação),
  silêncios durante/fim POR CANAL e reconcilia captura × replay × simulação,
  sem frase automática de interpretação.
- **Terminal** (`wt_livro display`): melhores ofertas com barras, spread,
  profundidade por lado, estado (`valido`/`defasado`/`ressincronizando`) e
  idade do último update. Sem sinal de compra/venda.
- **Ordens pendentes separadas de negócios**: linhas `trade` da mesma fita
  são apenas contadas e nunca tocam o livro (teste dirigido confirma quadro
  idêntico com e sem trades).

## Unidades exatas

| Grandeza | Unidade | Observação |
|---|---|---|
| Preço do nível | milionésimos de USDT | tick 0,01 = 10.000 micros; fora da grade é recusado, não arredondado |
| Quantidade do nível | satoshi (1e-8 BTC), `u64` | níveis podem passar do limite por negócio (~42,95 BTC) |
| Update ID | inteiro do provedor | `U`/`u` do diff, `lastUpdateId` do snapshot |

Parsing decimal fixo próprio (`parse_1e8`): recusa caracteres não numéricos e
mais de 8 casas; nada é arredondado.

## Estados

- `valido`: snapshot + diffs contínuos aplicados.
- `defasado`: evento antigo descartado (`u` < id); livro intacto; volta a
  `valido` no próximo diff aplicado.
- `ressincronizando`: lacuna de update IDs ou sem snapshot; níveis
  descartados; só volta com novo snapshot.

## Evidência

### Capturas públicas (data-stream.binance.vision, sem credencial)

- `data/binance/livro-20261212T151902Z` (sessão de referência com o
  protocolo corrigido): 100 s, 3.001 mensagens (2.027 negócios + 973
  profundidades + 1 snapshot), 1 conexão, zero quedas, zero
  ressincronismos, silêncio final 54 ms (profundidade) / 1.465 ms (negócios).
  Verificador independente: **PASS limpo**, 20 quadros esperados = 20
  verificados, zero divergências. Evidência da primeira ponte: snapshot
  solicitado às ...744493 e recebido às ...746634 (latência 2.141 ms),
  `lastUpdateId` 105213422084; 22 eventos retidos, 15 superados, 7 aplicados;
  primeiro aplicado `U`=105213422085 = `lastUpdateId` + 1 (caso degenerado
  documentado acima — continuidade perfeita, nenhuma perda). Origem x
  aplicação separadas na evidência: snapshot (origem) na linha 177; primeiro
  diff aplicado na linha 166. Quadros com idade unificada (`idade_fonte`,
  só diff aplicado renova). Medição distingue 100.028 ms de coleta e
  5.003 ms de fechamento.
- `data/binance/livro-20261212T135204Z` (sessão antiga, revalidada com o
  verificador novo): 105 s, 3.239 mensagens, 19 quadros, grade conferida sem
  divergências; **FAIL** no critério novo por `sessao.sem_fim_coleta` (a
  captura antiga não gravava o fim da coleta: evidência truncada). 11 eventos
  antigos descartados; reconciliação mostra a divergência entre a contagem de
  resincronismo da captura antiga e o replay (a captura antiga não fazia
  ponte, o replay sim).
- `data/binance/livro-20261212T134907Z` (sessão com stall real no fim,
  revalidada): 15 quadros, grade conferida sem divergências; **FAIL** no
  critério novo por `sessao.sem_fim_coleta` (mesmo motivo). A nota honesta
  de 12.785 ms sem mensagens antes do fechamento e sem queda por trás segue
  registrada — medição por canal, sem frase automática de "retomou sem
  perda".
- Sessão `livro-20261212T145129Z` (intermediária, com o guardião antigo): 53
  ressincronismos em 1 conexão — loop FALSO do guardião que ignorava os
  eventos retidos durante a busca REST de ~2 s; corrigido pela ponte oficial
  na captura. Preservada como evidência do bug e da correção.

### Testes

- Unitários Rust (`binance_livro`): 9/9 — parsing exato e tick, snapshot,
  diffs contínuos, remoção por zero, evento antigo, lacuna com reinício,
  sobreposição, trades fora do livro, ordenação de profundidade.
- Offline (`scripts/binance_livro_testes.py`, fitas sintéticas em D:):
  **31/31** — snapshot+diffs, remoção por zero, perda com ressincronização,
  reconexão com snapshot novo, sobreposição e dados antigos, trades
  separados do livro, determinismo do replay (quadros byte a byte idênticos),
  ponte inicial por IDs, ponte falha sem avanço, quarentena atômica do
  evento, snapshot inválido não habilita; capturas com fábricas injetadas
  (snapshot lento, falha+repetição do REST, REST sempre falho, buffer cheio,
  queda e reconexão, queda sem recuperação, estouro repetido); verificador
  dirigido (grade completa, omissão, duplicação, níveis adulterados,
  metadados ausentes, metadados corrompidos, mutação de idade/estado/índice);
  reentrada real (evento no REST do 2º snapshot aplicado pela ponte, sem
  quadro válido no intervalo inválido; ponte falha seguida de sucesso);
  idade unificada (quadros com idade, defasagem por silêncio com negócios
  continuando); reentrada pela captura injetada (queda -> reconexão ->
  eventos no REST do 2º snapshot -> replay -> conferência); passo 3 por
  procedimento (primeira mensagem do ciclo U=201 com S=200 repete a foto,
  caso separado); livro cruzado nunca exibido como válido (JSON, relatório
  e terminal).
- Regressão: `cargo test --locked --offline -p wt-core` 56 lib + 9
  integração verdes; suíte de negócios 16/16; `flow_demo` WIN/WDO ok.

### Quinta rodada (revisão do PIT sobre 2beb6d3)

1. **Reentrada real no replay**: retenção e invalidação em CADA ciclo de
   sincronização, não só no primeiro. Marcadores `snapshot_solicitado` e
   `buffer_cheio` na fita abrem/zeram o ciclo; eventos recebidos durante o
   REST de um snapshot novo são retidos e aplicados pela ponte (cenário
   dirigido: 2ª foto S=200, diff 201 alterando o topo, sem outro diff que
   mascare o erro -> topo/ID 201 finais e nenhum quadro válido no intervalo
   inválido). Passo 3 oficial compara o snapshot com o primeiro evento do
   PROCEDIMENTO ATUAL; a continuidade de cada ciclo é verificada pela
   pré-checagem da ponte (não se aprova ponte antes de confirmar
   continuidade). Correção da Sexta rodada: a referência do passo 3 é do
   procedimento atual (por ciclo), não global da sessão — ver abaixo.
2. **Captura**: estado reiniciado por ciclo (`hold`, contador; o estouro do
   buffer não deixa o hold crescer sem fim — limite efetivo comprovado em
   estouros repetidos); período inválido com INÍCIO OBSERVADO (última
   profundidade contínua conhecida), sem período artificial `agora-1`;
   conclusão da recuperação marcada só depois que a ponte confirma
   continuidade (`recuperacao_concluida`); queda/lacuna sem recuperação
   deixa `intervalo_invalido_aberto` nos metadados (incompletude evidente).
3. **Idade unificada** (terminal, quadros e relatório): relógio do replay
   por quadro (recepção da linha atual), referência `fim_coleta_ms` da fita;
   só diff APLICADO renova a idade de profundidade (inválidos e antigos não
   renovam); `idade_fonte` declara a evidência (`fim_coleta`,
   `recepcao_quadro` ou `sem_evidencia` quando falta); defasagem por
   silêncio visível mesmo com negócios continuando (`estado_exibido` comum
   aos três formatos).
4. **Verificador**: sessão incompleta/truncada (sem `fim_coleta`), sem
   sincronização (sem snapshot), só com metadados ou com intervalo inválido
   aberto são FAIL; contagens brutas reconciliadas (fita x metadados);
   evidência da ponte separa ORIGEM (linha do snapshot) e APLICAÇÃO (linha
   de cada diff retido — na sessão de referência, origem 177 e primeiro
   aplicado 166); índice de quadro entra na grade comparada.
5. **Medição**: `duracao_coleta_ms` (início -> fim da coleta) e
   `duracao_fechamento_ms` (encerramento à parte) distinguem 100.028 ms de
   coleta e 5.003 ms de fechamento da sessão `livro-20261212T151902Z`
   (total 105.031 ms), com vazão de gravação sobre a coleta.
6. **Sessões legadas** (`livro-20261212T135204Z` e `livro-20261212T134907Z`)
   passam a FAIL no verificador novo por `sessao.sem_fim_coleta`: a captura
   antiga não gravava o fim da coleta, ou seja, evidência truncada pelo
   critério novo. A grade em si segue conferida sem divergências. Gravações
   originais preservadas (nenhuma alterada).

### Sexta rodada (revisão do PIT sobre 0f770f5)

1. **Passo 3 por procedimento (correção de protocolo)**: PIT conferiu os
   passos 2, 4, 5 e o reinício nos docs oficiais — ao reconectar, a
   referência do primeiro U é a do NOVO procedimento, não global. A
   interpretação global da Quinta rodada estava errada e não deve ser
   chamada de oficial: captura, replay e simulação voltaram à referência
   por ciclo (primeiro evento retido do ciclo atual). Consequência dirigida
   testada separadamente: primeira mensagem do ciclo com U=201 e snapshot
   S=200 implica REPETIR a foto (ponte falha, nada aplicado); fixture da
   reentrada ajustada para reter também evento que termina em 200 antes do
   201.
2. **Idade final correta na reentrada**: o replay só atualizava a referência
   de idade no caminho ao vivo; diff aplicado pela ponte também renova
   (recepção do evento retido). Caso dirigido agora exige idade final de
   250 ms (fim da coleta em T0+900 menos recepção do diff 201 em T0+650)
   nos formatos e no cálculo independente.
3. **Invalidação imediata**: abertura de ciclo (`snapshot_solicitado`),
   estouro do buffer, perda (`gap_detectado`) e queda
   (`queda_de_conexao`) invalidam o livro velho e limpam a referência de
   idade imediatamente — não se espera o snapshot novo. Término <5 s após
   queda testado em terminal, JSON e verificador (livro
   ressincronizando, idade `sem_evidencia`, FAIL
   `sincronizacao.nao_concluida`).
4. **Diff inválido não confirma ponte**: evento inválido no buffer retido
   torna a sequência não provável -> ponte falha
   (`diff_invalido_na_ponte`), nada parcial é aplicado; livro só não é
   liberado por snapshot sem prova de sequência.
5. **Livro cruzado nunca sai como válido**: melhor compra > melhor venda ->
   `estado_exibido` defasado (livro cruzado) no JSON, relatório e terminal
   (o livro técnico segue válido; a exibição não mente). Fixture da
   reentrada sem cruzamento (venda 90501 > topo 90500); cruzamento testado
   separadamente.
6. **Verificador**: metadados obrigatórios da captura exigidos
   (`inicio_ms`, `fim_coleta_ms`, `duracao_ms`, `mensagens`, `depths`,
   `trades`, `snapshots` — um `{}` antes escapava), fim coerente
   (`fim_coleta >= inicio`, `duracao >= coleta`), sincronização realmente
   concluída (livro não termina ressincronizando) e FAIL para encerramento
   com falha declarada. A captura passou a gravar os contadores
   `depths`/`trades`/`snapshots` na meta também em execução in-process.
7. **Reentrada pela captura injetada**: o cenário dirigido roda ponta a
   ponta (captura com fábricas injetadas -> fita -> replay -> conferência
   independente), não só fita escrita à mão.
8. **Regressão da referência**: `livro-20261212T151902Z` revalidada com
   **PASS limpo** (20/20 quadros, zero divergências, zero notas) em pasta
   nova (`data/binance/regressao-0f770f5-*`), sem regravar dados na pasta
   original. Sessões legadas seguem fora da mesa (FAIL por evidência
   truncada).

### Medição (carga descrita em `medicao-livro.json`)

Sessão `livro-20261212T151902Z`: coleta de 100.028 ms com ~30 msg/s (2.027
negócios + 973 depths + 1 snapshot) e fechamento de 5.003 ms à parte. Replay
da mesma gravação:

| Métrica | Valor |
|---|---|
| Pico de memória (working set do processo) | 5,4 MB (574 amostras em 30 execuções) |
| Duração do replay | média 104 ms (mín 96, máx 126) para 3.006 linhas |
| Vazão do replay | ~29.000 linhas/s |

A latência é de processamento interno (não é latência de rede nem da
exchange). Filas limitadas: replay processa linha a linha (sem fila além da
linha atual); o livro guarda só o estado vivo; a captura grava e flusha cada
mensagem na hora.

## Limitações (ditas antes de qualquer uso)

- Snapshot REST com até 1000 níveis por lado; o book completo do BTCUSDT
  pode ter mais níveis — os diffs mantêm o que foi recebido, mas níveis além
  do snapshot só aparecem quando atualizados.
- Canal ao vivo sem histórico: queda deixa lacuna REAL; a recuperação é o
  ressincronismo gravado na fita, nunca renumeração nem preenchimento.
- Relógio local sem verificação NTP: `received_local_ms` é referência de
  recepção, não atraso comprovado.
- Stream combinado do mirror público pode parar por segundos sem queda
  (observado nas duas sessões antigas); o verificador registra como nota
  com medição por canal, sem interpretação automática.
- A busca do snapshot REST no mirror público levou ~2,1 s na sessão de
  referência; durante a busca os eventos continuam sendo gravados e entram
  na ponte (o buffer da inicialização é limitado e o estouro reinicia o
  procedimento, nunca avança por cima).
- Sem validação preditiva; sem sinal de compra/venda (por decisão de marco).
- Dados de uma corretora/exchange de cripto não validam WIN/WDO.
- Captura em Python e replay/livro em Rust: a gravação é crua (payload do
  provedor como veio); nenhuma conta é feita na captura.