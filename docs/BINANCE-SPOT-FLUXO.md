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
por quê) e `verificacao.json` (conferência independente, veredito PASS/FAIL).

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
| Quantidade | satoshi (1 BTC = 100 000 000 satoshi), unidade explícita e exata para até 8 casas. Fração de BTC **não** é contrato. Limite do motor: `u32` satoshi ≈ 42,95 BTC por negócio. |
| Agressor | marca `m` ("is the buyer the market maker?"): `m=true` → comprador é maker → agressor `sell`; `m=false` → comprador é taker → agressor `buy`; ausente → `unknown` (entra no volume, fora do saldo). **Nunca** inferido do preço ou da cor da vela. Campo `M` é "Ignore" na documentação da própria Binance e é descartado. |
| Horários | `time_ms` = `T` (execução, UTC ms), `received_ms` = `E` (evento na Binance). O atraso `E - T` e a recepção local (`received_local_ms`) ficam medidos, não assumidos. Relógio local sem verificação NTP. |
| Identificação e sequência | `trade_id`/`seq` = ID próprio do negócio (`t`). A Binance **não** publica garantia de sequência sem lacunas; saltos de `t` são listados no relatório e travam o replay no ponto exato. Nada é renumerado; duplicata idêntica passa adiante e o motor conta sem somar volume. |

## Evidência da primeira captura real (12/12/2026 12:23–12:25 UTC)

Sessão `capture-20261212T122358Z`, uma conexão, zero quedas:

- 2 098 negócios em 80 s, IDs 7 019 788 761 → 7 019 790 858, **sem lacuna**
- 0 duplicatas, 0 quarentenas, 2 098 aceitos pelo motor
- Volumes conferidos com `Decimal` independente (mesma fronteira de janela):
  compra 162 896 000 sats, venda 784 348 000 sats, desconhecido 0
- Janelas de 15 s e 60 s terminando no último quadro: conferidas, sem divergência
- Atraso `E - T`: 0–1 ms (mediana 1 ms). Recepção local: ~4,8 s constantes,
  explicados em grande parte por relógio local ~4 s adiantado face ao servidor
  Binance (medido via endpoint público `/api/v3/time`, RTT ~1,5 s)
- Replay anterior (WIN/WDO sintético) revalidado: 2 163 negócios e 146 quadros
  por ativo, byte a byte, sem regressão
- Testes: 46 na lib (7 novos do conector) + 9 de integração, todos verdes

## Limitações (ditas antes de qualquer uso)

1. O canal ao vivo não tem histórico: queda de conexão deixa lacuna real na
   gravação, registrada em `captura.json` (`quedas`). A lacuna de IDs trava o
   replay no ponto exato; a recuperação é recapturar, não reconstruir por fora.
2. Quantidade limitada a `u32` satoshi (≈ 42,95 BTC por negócio); acima disso
   o negócio vai para quarentena com motivo, em vez de estourar em silêncio.
3. O relógio local não é NTP-verificado; `received_local_ms` é referência de
   recepção, nunca hora do negócio.
4. Sem livro de ofertas, sem vela, sem dashboard nesta etapa. Sem validação
   preditiva. Resultados de cripto não validam WIN nem WDO.
5. O índice de IDs do motor cresce com a sessão (já anotado no guia do motor).

## Próximo passo

Livro sincronizado (fotografia inicial + atualizações sequenciais com
ressincronização) e dashboard de preço e fluxo sobre a mesma fita gravada.
Antes disso, medir memória, latência e vazão com carga descrita.