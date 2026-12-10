# Inventário de Portabilidade — WR Trade IA

Primeiro artefato da Etapa 0. Mapeia o que portar da WR Trade Pro
(`C:\WR\wr_trade_pro_`) para cada etapa do plano. Fonte do mapeamento:
schema Prisma (47 tabelas), código auditado em 10/12/2026 e specs do vault.

Legenda: **P** = portar direto · **A** = adaptar · **N** = não portar (fica no app antigo).

## Etapa 1 — Núcleo de dados

| Ativo | Origem | Ação |
|---|---|---|
| `InstrumentVersion`, `Issuer`, `IngestionRun` | schema Prisma | P (regras SCD-2/proveniência) |
| `VersionedMarketBar` (BigInt+scalePow, knowledgeTime, sourceKey) | schema + spec Item A | P |
| `HistoricalCandle`, `MarketData` | schema | A (viram série no Parquet; SQLite guarda índice/proveniência) |
| Regra de ticker B3 (`src/lib/b3-ticker.ts`, padrão `[A-Z][A-Z0-9]{3}\d{1,2}`) | repo atual | P (fonte única no core) |
| Conector MT5 MCP (106 tools, Bearer, allowlist loopback) | `src/lib/server/mt5-mcp-*.ts` | A (reimplementar em Rust, rmcp/reqwest) |
| Conector Yahoo (histórico de treino) | `python/ml/yahoo_history.py` | P |
| Data lake Parquet (partição ativo/data/timeframe, hashes) | tese do vault + nicksauro/data-downloader | A (novo) |
| `CvmFiling`, `CvmFact`, `ShareCapitalFact` | schema + spec Fase 2 | P (append-only, retificações) |

## Etapa 2 — Pesquisa e backtest

| Ativo | Origem | Ação |
|---|---|---|
| `runDeterministicBacktest` (t+1, custos, Sharpe) | spec Item A + repo | P |
| Lookahead analysis (baseline/future-kill/shift) | `wr-lookahead-analysis-spec` | P (novo, já nasce no contrato) |
| `ResearchRun`, `BacktestRun`, `ModelVersion`, `DatasetSnapshot`, `FeatureValue` | schema | P |
| Gate estatístico de modelo (híbrido vs baseline) | `docs/ML_HYBRID.md` | P |
| Indicadores/fundamentos Python | `python/` (ml/, options/, spread_api.py) | A (selecionar por valor) |

## Etapa 3 — Governança e risco

| Ativo | Origem | Ação |
|---|---|---|
| Workflow `TradeProposal → RiskDecision → HumanApprovalReceipt → KillSwitchSnapshot → OrderIntent → ExecutionResult` | schema + fases 1/3 | P (regras + testes) |
| `RiskDecision`, regras (maxNotional, concentração %, rate limit, `assertTradingEligible`) | `scripts/risk-policy`, repo | P |
| `McpTradeProposal`, `OrderIntent` | schema | P |
| Suíte de testes do trilho (35+ Python/TS) | repo | P (reescrever em Rust/pytest) |

## Etapa 4 — Execução demo

| Ativo | Origem | Ação |
|---|---|---|
| Executor MT5 (ordens market/pending, close, margem via MCP) | `src/app/api/mt5/mcp/order/*` | A (Rust sobre MCP) |
| Reconciliação (`ReconciliationPlan/Report/Row`) | schema + `scripts/reconciliation` | P |
| Aprovação humana por código de 6 dígitos | repo atual | P |

## Etapa 5 — UI

| Ativo | Origem | Ação |
|---|---|---|
| Telas de valor (Dashboard, Posições, Backtest, CVM, Agente) | `src/components` | A (Tauri, reescrever por valor) |
| Gráficos | lightweight-charts, Recharts | P (bibliotecas web dentro do Tauri) |
| Telas administrativas/legadas | repo atual | N (avaliar caso a caso) |

## Não portar

- Stack Next.js/Electron, tRPC, Socket.IO (substituídos por core Rust + MCP)
- `python/mt5_bridge.py` antigo (WebSocket legado; já migrou para MCP)
- Guardas mortas (`WR_TRADING_DEMO_ONLY` aposentada em 12/08/2026)

## Princípios que atravessam todas as etapas

Os 10 princípios não negociáveis da nota `wr-trading-pro-professional-upgrade`
+ o princípio AI-first de 10/12/2026 (leitura irrestrita via MCP; execução
sempre governada).