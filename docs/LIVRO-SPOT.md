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
- **Captura** (`scripts/binance_livro_capture.py`): snapshot REST + stream
  combinado `btcusdt@trade`/`btcusdt@depth@100ms` gravados linha a linha
  (sem fila além do disco), com guardião de continuidade ao vivo: gap de
  update IDs ou reconexão disparam novo snapshot gravado na própria fita
  (o canal ao vivo não tem histórico; a recuperação é o ressincronismo
  registrado, não renumeração).
- **Replay determinístico** (`wt_livro replay`): mesma fita, mesmos quadros,
  sempre. Quadros JSON com melhores ofertas, spread, níveis, totais, estado e
  id de update; relatório final com contadores e tempo de processamento.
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

- `data/binance/livro-20261212T135204Z` (sessão de referência): 105 s,
  3.239 mensagens (2.304 negócios + 933 atualizações de profundidade +
  2 snapshots), 1 conexão, zero quedas, silêncio final 17 ms. O verificador
  independente reconstruiu o livro quadro a quadro: **PASS_COM_NOTAS**,
  19 quadros verificados, **zero divergências** (notas: 11 eventos antigos
  descartados — reenvios com `u` < id; stream parou 6,5 s em sessão sem
  queda e retomou sem perda de continuidade de update IDs).
- `data/binance/livro-20261212T134907Z` (sessão com stall real no fim):
  105 s, 2.874 mensagens; **PASS_COM_NOTAS**, 15 quadros, zero divergências;
  nota honesta de 12,8 s sem mensagens antes do fechamento, sem queda falsa.
- Em ambas, o resincronismo ao vivo (gap entre snapshot e primeira mensagem
  do stream) foi gravado na própria fita como segundo snapshot — o replay
  refaz o mesmo procedimento e o verificador independente confirma o estado.

### Testes

- Unitários Rust (`binance_livro`): 9/9 — parsing exato e tick, snapshot,
  diffs contínuos, remoção por zero, evento antigo, lacuna com reinício,
  sobreposição, trades fora do livro, ordenação de profundidade.
- Offline (`scripts/binance_livro_testes.py`, fitas sintéticas em D:):
  **7/7** — snapshot+diffs, remoção por zero, perda com ressincronização,
  reconexão com snapshot novo, sobreposição e dados antigos, trades
  separados do livro, determinismo do replay (quadros byte a byte idênticos).
- Regressão: `cargo test --locked --offline -p wt-core` 56 lib + 9
  integração verdes; suíte de negócios 16/16; `flow_demo` WIN/WDO ok.

### Medição (carga descrita em `medicao-livro.json`)

Sessão `livro-20261212T135204Z`: coleta de 105 s com 30,8 msg/s (2.304
negócios + 933 depths + 2 snapshots). Replay da mesma gravação:

| Métrica | Valor |
|---|---|
| Pico de memória (working set do processo) | 5,0 MB (536 amostras em 30 execuções) |
| Vazão do replay | ~33.000 linhas/s (~97 ms pela gravação) |
| Latência de processamento por evento | média 21 µs, máx 3,9 ms (construção do book) |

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
  (observado nas duas sessões); o verificador registra como nota.
- Sem validação preditiva; sem sinal de compra/venda (por decisão de marco).
- Dados de uma corretora/exchange de cripto não validam WIN/WDO.
- Captura em Python e replay/livro em Rust: a gravação é crua (payload do
  provedor como veio); nenhuma conta é feita na captura.