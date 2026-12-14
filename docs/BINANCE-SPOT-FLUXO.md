# WR Trade IA | Conector Binance Spot BTCUSDT — negócios individuais

12/12/2026 · primeira entrega · ramo `feat/binance-spot-fluxo` · base `2379c76`

Leitura de dados públicos de mercado da Binance Spot (BTCUSDT à vista), sem
credencial, sem conta e sem ordem. O objetivo é validar o caminho completo
**gravação → normalização → replay → conferência independente** antes de
qualquer visualização ao vivo, livro de ofertas ou dashboard.

## Como executar

Na raiz do projeto (`D:\IA\WRTradeIA\motor-fluxo`), PowerShell:

```powershell
# 1. Gravar negócios individuais ao vivo (dados públicos, sem autenticação).
#    Padrão: 75 s em data/binance/capture-<data-hora>/fita-raw.jsonl
python scripts/binance_capture.py --seconds 75

# 2. Compilar (se necessário)
$env:CARGO_PROFILE_DEV_DEBUG='0'
cargo build --locked --offline -p wt-core --bins
cargo test  --locked --offline -p wt-core

# 3. Normalizar + reproduzir + conferir, num só passo
python scripts/binance_flow_check.py --raw data\binance\<sessao>\fita-raw.jsonl
```

O passo 3 gera na pasta da gravação: `fita-normalizada.jsonl` (entrada do
`wt_flow`), `normalizacao.json` (o que passou, o que foi para quarentena e
por quê, incluindo a trilha de recepção local) e `verificacao.json`
(conferência independente quadro a quadro: esperado e obtido lado a lado,
veredito PASS, PASS_COM_NOTAS ou FAIL).

Testes negativos offline (servidor WebSocket falso em localhost, sem internet):

```powershell
python scripts/binance_testes_negativos.py
```

Cobre falha ao reconectar, queda com retomada e IDs descontínuos, janela
omitida no quadro e linha inválida na gravação, além da recusa de sobrescrever
sessão existente.

Passos separados, quando quiser inspecionar cada peça:

```powershell
.\target\debug\wt_binance.exe normalize --raw <fita-raw.jsonl> --out <fita.jsonl> --report <relatorio.json> --secao <id>
Get-Content -Encoding utf8 <fita.jsonl> | .\target\debug\wt_flow.exe
```

## Fontes consultadas

- Binance Spot WebSocket Streams (carga `@trade`, campos `e E s t p q T m M`):
  https://developers.binance.com/docs/binance-spot-api-docs/web-socket-streams
- Market Data Only (URL pública sem autenticação `data-stream.binance.vision`):
  https://developers.binance.com/docs/binance-spot-api-docs/faqs/market_data_only
- Cópias locais das seções usadas: `data/refs-binance/` (não versionadas).

## Semântica dos dados (decisões desta entrega)

| Campo | Decisão |
|---|---|
| Preço | string decimal lida com exatidão inteira em milionésimos de USDT. A Binance manda 8 casas com zeros à direita; zeros além do tick são tolerados, precisão real além de milionésimos vai para quarentena. Tick do BTCUSDT: 0,01 USDT = 10 000 micros. |
| Quantidade | satoshi (1 BTC = 100 000 000 satoshi), unidade explícita e exata para até 8 casas. Fração de BTC **não** é contrato. O motor guarda em `u64` desde a r22b (antes era `u32`, que cortava negócios acima de ≈ 42,95 BTC); acima de 21 milhões de BTC o negócio é inválido. |
| Agressor | marca `m` ("is the buyer the market maker?"): `m=true` → comprador é maker → agressor `sell`; `m=false` → comprador é taker → agressor `buy`; ausente → `unknown` (entra no volume, fora do saldo). **Nunca** inferido do preço ou da cor da vela. Campo `M` é "Ignore" na documentação da própria Binance e é descartado. |
| Horários | `time_ms` = `T` (execução, UTC ms), `received_ms` = `E` (evento na Binance), `received_local_ms` (relógio local na recepção) formam a trilha de auditoria; os três ficam distintos no relatório de normalização. `E - T` é a diferença entre hora do evento e hora da execução na Binance, **não** é atraso de rede. `recepção local - E` é referência de recepção: o relógio local não é verificado por NTP e o valor não é, por si, causa comprovada de atraso nem de descalibração. |
| Identificação e sequência | `trade_id`/`seq` = ID próprio do negócio (`t`). A Binance **não** publica garantia de sequência sem lacunas; saltos de `t` são listados no relatório e travam o replay no ponto exato. Nada é renumerado; duplicata idêntica passa adiante e o motor conta sem somar volume. |

## Evidência da primeira captura real (12/12/2026 12:23–12:25 UTC)

Sessão `capture-20261212T122358Z`, uma conexão, zero quedas:

- 2 098 negócios em 80 s, IDs 7 019 788 761 → 7 019 790 858, **sem lacuna**
- 0 duplicatas, 0 quarentenas, 2 098 aceitos pelo motor
- Volumes conferidos com `Decimal` independente (mesma fronteira de janela):
  compra 162 896 000 sats, venda 784 348 000 sats, desconhecido 0
- Janelas de 15 s e 60 s terminando no último quadro: conferidas, sem divergência
- `E - T` (hora do evento menos hora da execução na Binance): 0–1 ms
  (mediana 1 ms). Não é atraso de rede.
- Recepção local menos `E`: ~4,8 s quase constantes. Uma medição pontual via
  endpoint público `/api/v3/time` (RTT ~1,5 s) sugiu relógio local ~4 s
  adiantado face ao servidor, o que é **hipótese coerente**, não causa
  comprovada; a gravação preserva `T`, `E` e recepção local separados para
  que isso possa ser reavaliado sem depender de nenhuma das hipóteses.
- Replay anterior (WIN/WDO sintético) revalidado: 2 163 negócios e 146 quadros
  por ativo, byte a byte, sem regressão
- Testes: 46 na lib (7 novos do conector) + 9 de integração, todos verdes

## Rodada corretiva (mesma data, após revisão do PIT)

1. **Verificação quadro a quadro sem PASS silencioso**: a conferência agora
   exige janelas de 15 s e 60 s em cada ponto solicitado, compara horários
   (alvo versus `as_of` real, com desvio registrado), volumes, acumulados,
   preço último e hora do último negócio contra a fita bruta até aquele
   ponto, e grava esperado e obtido no relatório. Saída incompleta de quadros,
   ponto sem posição válida, erro de esquema, quarentena, queda registrada,
   aviso de silêncio e replay travado impedem PASS limpo (vereditos
   PASS_COM_NOTAS ou FAIL, com motivo).
2. **Captura robusta**: `captura.json` é gravado em qualquer desfecho
   (sucesso, falha de conexão, interrupção); tentativas limitadas com motivo
   nos metadados; fita parcial preservada; sessão existente não é
   sobrescrita (recusa com exit 2); queda é distinguida de silêncio, com aviso
   quando o silêncio final não tem queda registrada por trás.
3. **Contagem de lacunas**: `wt_binance` mostrava `ausentes + 1` quando o
   campo já era a contagem de ausentes; corrigido e coberto pelos testes.
4. **Trilha de auditoria T / E / recepção local**: a normalização registra o
   atraso recepção local menos `E` dos negócios aceitos (estatísticas no
   relatório); a quarentena continua fora da trilha.
5. **Testes negativos offline** (`scripts/binance_testes_negativos.py`,
   6 casos, todos em localhost): falha ao reconectar com metadados preservados;
   queda com retomada e IDs saltados (lacuna real listada, replay trava no
   ponto exato, sem PASS); IDs descontínuos direto na gravação; janela omitida
   detectada; linha inválida com quarentena contada; recusa de sobrescrita.
6. **Revalidação da sessão original** `capture-20261212T122358Z` com o
   verificador novo: PASS quadro a quadro (5 pontos, 0 divergências). A
   gravação crua original foi preservada; a verificação da primeira versão
   ficou guardada como `verificacao-v1-da4373d.json`.

Números de testes conferidos pelo resultado: `cargo test --locked -p wt-core`
47 testes na lib (9 do conector) + 9 de integração, 0 falhas; replay
WIN/WDO anterior revalidado (2 163 negócios e 146 quadros por ativo);
6/6 casos negativos.

## Segunda rodada corretiva (achados específicos do PIT sobre 487a560)

1. **Teste de sobrescrita corrigido**: usava duração inválida (1 s) e saía
   pela validação de argumentos, nunca alcançando a recusa. Agora usa duração
   válida, exige a mensagem específica de sessão existente, usa pastas de
   teste exclusivas em D: e não apaga nada pré-existente.
2. **Verificação sem deduplicação prematura**: a lista bruta, os IDs únicos,
   as repetições idênticas e as conflitantes são separadas no relatório. As
   duplicatas do motor comparam com as repetições idênticas da gravação;
   conflito de ID tem veredito próprio. Esperado e obtido por janela ficam no
   relatório; `as_of_ms` solicitado e real do motor são gravados lado a lado
   com o desvio. O último negócio da gravação não pode ser descartado em
   silêncio (precisa estar na fita ou justificar quarentena). Erro de
   metadados, interrupção, falha de escrita e silêncio antigo medido após o
   fechamento impedem PASS limpo.
3. **Correção no `wt_flow` exposta pelo teste de duplicata**: o replay
   recusava reenvio antigo com "recebimento anterior ou igual ao último
   quadro", contradizendo a semântica documentada do motor ("reenvio do
   mesmo ID e conteúdo não soma volume nem renova o último negócio"). A regra
   do relógio de quadro agora vale só para negócio NOVO; reenvio é contado
   pelo motor sem renovar recebimento. Replay WIN/WDO anterior revalidado sem
   mudança.
4. **Captura: silêncio medido antes do fechamento**: `fim_coleta_ms` é
   marcado antes de fechar o socket e `fechamento_ms` é medido à parte;
   conexões bem-sucedidas contam separadamente das tentativas. A sessão
   antiga `capture-20261212T122358Z` (5 835 ms de silêncio final medidos
   após o fechamento) é tratada como **inconclusiva nesse aspecto** por nota
   da verificação, sem alterar seus metadados originais.
5. **Testes negativos ampliados para 11 casos, todos em localhost/D:**
   fechamento lento medido à parte (unidade, conexão injetada), falha ao
   abrir reconexão após mensagens (fita parcial preservada, captura marcada
   como falha), silêncio real sem queda falsa, duplicata idêntica com 5
   quadros (PASS com duplicata contada e volumes sem dupla contagem) e ID
   conflitante (quarentena, sem PASS limpo).

### Evidência da segunda rodada

- Nova amostra pública `capture-20261212T131058Z`: 826 negócios em 75 s,
  uma conexão, zero quedas, IDs 7 019 887 054 → 7 019 887 879 sem lacuna,
  0 duplicatas, 0 quarentenas, **PASS limpo**; 5 quadros verificados com
  esperado e obtido iguais (199/301/402/554/826 aceitos) e desvio de
  `as_of` registrado por quadro.
- O fechamento do socket da Binance levou 5 009 ms nessa sessão: na medição
  antiga isso inflaria o silêncio final para ~5,2 s e dispararia aviso
  falso; na medição nova o silêncio final fica em 210 ms e o fechamento fica
  registrado à parte.
- Sessão antiga revalidada: PASS_COM_NOTAS com a nota de silêncio
  inconclusivo e zero divergências (2 098 negócios, IDs sem lacuna).
- Testes: `cargo test --locked --offline -p wt-core` 47 lib + 9 integração
  verdes; `flow_demo.py` WIN/WDO ok; `binance_testes_negativos.py` 11/11.

## Terceira rodada (achados do PIT sobre 4213ca4, antes do livro)

1. **Três valores de horário gravados separadamente**: alvo do ponto,
   `as_of_ms` ENVIADO ao motor e `as_of_ms` RETORNADO. Se o retornado
   divergir do enviado, é FAIL — inclusive no quadro final (alvo `None`). O
   desvio frente ao alvo continua registrado. Antes, o campo
   "solicitado" gravava o alvo embora o envio usasse o relógio ajustado.
2. **Fontes de duplicatas nunca se misturam**: repetições idênticas da
   gravação bruta, contagem do normalizador e contagem do motor (quadro
   final) são comparadas em três verificações separadas. O campo
   `duplicatas_motor` do relatório passou a ser a contagem do MOTOR
   (antes trazia a do normalizador).
3. **Rejeições específicas por linha**: o último negócio da gravação só
   pode faltar à fita se a própria linha dele estiver em quarentena (não
   qualquer quarentena). IDs da fita contra os brutos: nenhum ID fora dos
   brutos; todo ID bruto válido na fita ou com quarentena da linha exata;
   volume único da fita contra o total deduplicado dos brutos.
4. **Seam `--frames`**: o verificador aceita quadros de motor já gravados
   (saída possivelmente adulterada) sem executar o replay; toda execução
   normal grava `quadros-motor.jsonl` como evidência.
5. **Testes dirigidos com saída adulterada** (novos casos 12–14): horário
   adulterado no meio E no quadro final (FAIL explícito), duplicatas do
   motor adulteradas (FAIL motor x brutos e motor x normalizador), ID
   omitido via aceitos rebaixados (FAIL na contagem).
6. **Regressão nas duas capturas** (casos 15–16): pastas copiadas para
   teste, veredito idêntico ao original e hash dos arquivos originais
   conferido antes/depois (nada é alterado). Suíte agora com 16/16 casos.

## Limitações (ditas antes de qualquer uso)

1. O canal ao vivo não tem histórico: queda de conexão deixa lacuna real na
   gravação, registrada em `captura.json` (`quedas`). A lacuna de IDs trava o
   replay no ponto exato; a recuperação é recapturar, não reconstruir por fora.
2. Quantidade em `u64` satoshi. Só vai para quarentena acima do teto de
   sanidade (21 milhões de BTC, a oferta total). Até a r22 o limite era `u32`
   (≈ 42,95 BTC) e cortava a fita nesses negócios; o dia 2026-12-12 teve dois.
3. O relógio local não é NTP-verificado; `received_local_ms` é referência de
   recepção, nunca hora do negócio.
4. Sem livro de ofertas, sem vela, sem dashboard nesta etapa. Sem validação
   preditiva. Resultados de cripto não validam WIN nem WDO.
5. O índice de IDs do motor cresce com a sessão (já anotado no guia do motor).

## Próximo passo

Livro sincronizado (fotografia inicial + atualizações sequenciais com
ressincronização) e dashboard de preço e fluxo sobre a mesma fita gravada.
Antes disso, medir memória, latência e vazão com carga descrita.