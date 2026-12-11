# Plano de Inspeção de Plataformas — WR Trade IA

**Status: concluído (11/12/2026)** · Pedido do usuário: inspecionar o código-fonte de cada plataforma
open source registrada no WR Brain, entender como funcionam e qual engenharia de
software usam, inspecionar o executável do Tryd, e responder: **podemos fazer a
WR Trade IA no estilo Tryd Pro/Profit Pro em Rust + Python?**

## 0. Resposta direta (provisória, refinada pelas inspeções)

**Sim, com uma divisão honesta de papéis.** O Tryd é um ProfitChart
white-label da Nelogica (evidências abaixo): aplicativo **nativo fechado**
(Delphi/C++), não há código-fonte para inspecionar, só artefatos de runtime.
O padrão "plataforma de trading profissional em Rust + Python" já existe e é
open source: **NautilusTrader** (núcleo Rust com crates core/data/backtest/risk/
execution/persistence/network, bindings Python via pyo3, ~5.900 arquivos).
A WR Trade IA já segue esse mesmo desenho (wt-core Rust + wt_research Python).
O que o Profit/Tryd tem a mais é **produto**: velocidade de UI, fita/DOM
renderizados, linguagem de estratégia amigável e fluxo operacional de mesa.
Isso é reconstruível na nossa stack: núcleo em Rust (velocidade), pesquisa e
estratégias em Python, UI em Tauri (WebView2, como o próprio Tryd embute Edge).

## 1. Evidências do Tryd (inspeção local, 11/12/2026)

Instalado em `C:\Users\rwres\AppData\Roaming\Tryd\Tryd` (atalho Tryd.lnk).
Conclusão: **ProfitChart Pro (Nelogica) renomeado**, não é open source.

| Artefato | O que revela |
|---|---|
| `ProfitChart.chm`, `profitchart.cnt`, fontes `ProfitSans*.ttf` | base ProfitChart |
| strings no exe: `IsTrydPro`, `Profit AI`, URLs `*.nelogica.com.br` | white-label oficial Nelogica |
| `tryd.exe` 193 MB, sem Electron | app nativo (Delphi/C++) monolítico |
| `strategy/Tryd/*.src` (ex.: Cruzamento_Medias.src) | linguagem de estratégia Pascal-like própria (TradeServer) |
| `database/ProfitAI/NTSL/` (vazio) | gancho para a nova linguagem NTSL |
| `Edge138.../` (567 MB), `WebView2Loader.dll` | UI web embutida para parte do produto |
| `jdk/` (nelogica-jdk), `LibAV/` (61 MB) | Java embutido e biblioteca de áudio/vídeo |
| `MetaLib.dll`, `ServerAddr*.dat`, `Roteamento/` | camada de conexão com servidores de cotação |
| metadados PE do exe: `CompanyName: Nelogica`, `OriginalFilename: KoT.TRYD_64`, versão 5.5.6.28 (janela: 8.5.6.28) | confirma white-label; duas camadas de versão |
| strings `Vcl.Forms`, `RobotForm`, `TFormType` | **Delphi VCL nativo** (não Electron; Edge 138 embutido só para partes web) |

**O que dá para aprender sem código-fonte**: organização de dados em disco
(database/ por domínio: assets, cotationgrid, strategy, desktops, alarms),
formato dos arquivos de estratégia (.src/.stg), separação roteamento/servidor,
e o modelo de produto (o que o usuário vê e faz).

## 2. Metodologia de inspeção (aplicada a cada plataforma)

Para cada plataforma registrada em `wr-trade-lab-open-source-architecture.md`:

1. **Clonar** shallow em `C:\WR\refs\<nome>` (só leitura; nada roda do repo).
2. **Mapa de engenharia**: linguagem, build, estrutura de pacotes/crates,
   dependências principais, tamanho do core vs. resto.
3. **Arquitetura**: modelo de eventos, fluxo de dados (ingestão → storage →
   engine → execução), modelo de dados (barras/ticks/book), threading/async.
4. **Backtest**: como evita lookahead, custos, execução simulada, métricas.
5. **Risco/execução**: onde vive o risco, como ordens fluem, idempotência.
6. **Testes e qualidade**: o que testam, ferramentas de auditoria.
7. **Extensibilidade**: plugins, adaptadores de corretora/dados, MCP/API.
8. **Veredicto para a WR Trade IA**: portar padrão / adaptar ideia / deixar.

Saída de cada inspeção: uma seção na nota do vault
`wr-trade-ia-inspecao-plataformas.md` + commit com as mudanças que inspirar.

## 3. Ondas de inspeção (ordem por valor para a WR Trade IA)

| Onda | Plataformas | Por quê |
|---|---|---|
| 1 (agora) | **NautilusTrader** (clonado, 1ª passada ok), Tryd (feito acima) | prova de viabilidade Rust+Python; produto de referência |
| 2 | vn.py, QuantConnect Lean, freqtrade | motores completos com execução real e corretoras |
| 3 | vectorbt, PyBroker, backtesting.py, Backtrader, bt, zipline | motores de backtest/pesquisa (padrões anti-lookahead) |
| 4 | pysystemtrade, Qlib, TradingAgents, Vibe-Trading | pesquisa quantitativa e IA multiagente |
| 5 | data-downloader (ProfitDLL), tradingview-mcp, ariadng/metatrader-mcp, QuantDinger, projetos pequenos B3/MT5/NTSL | conectores de dados B3 e camada MCP |

## 4. 1ª passada NautilusTrader (feita, 11/12/2026)

- Workspace Rust v0.70.0 com crates: `core, data, backtest, risk, execution,
  live, persistence, network, event_store, indicators, model, system, pyo3,
  adapters, analysis, cli, testkit, infrastructure, serialization, macros,
  cryptography, plugin`.
- Python em `python/` com bindings pyo3 (`nautilus_trader/core` espelha os
  crates) — exatamente o layout que a WR Trade IA adota (wt-core + wt_research).
- Tem `ADAPTERS.md`, `BENCHMARKING.md`, `test_data/`, `tools.toml` e até
  `CLAUDE.md`/`AI_POLICY.md`: engenharia madura para copiar de postura.

**Inspeção profunda (concluída 11/12):**
- `NautilusKernel` (crate `system`): kernel + `ControllerCommand` (CreateStrategy,
  StartStrategy, RemoveActor...) + `event_store` + `clock_factory` + registration.
  Um único kernel event-driven serve backtest e live ("research-to-live parity")
- `DataEngine` (crate `data`): `BarAggregator`, `BookUpdater`/`BookSnapshotter`,
  `PoolUpdater`, registry, dispatch, streaming, synthetic, time_range
- `BacktestNode` aceita múltiplas configs (builder + `get_engine(id)`)
- Execution: `order_manager`, `matching_engine`, `order_emulator`, `protection`
- Risk separado (engine + sizing); persistence com backend/catalog/writer
- 520 arquivos de teste nos crates + crate `testkit`; ~2,7M linhas Rust totais
- Licença LGPL-3.0: estudar padrões é livre; copiar código exige cautela

## 5. Resultado das inspeções (concluído 11/12/2026)

Detalhe completo na nota do vault `concepts/wr-trade-ia-inspecao-plataformas.md`.
Resumo por onda:

| Onda | Plataformas | Status | Achado-chave |
|---|---|---|---|
| 1 | NautilusTrader, Tryd | ✅ profunda | Kernel único event-driven serve backtest+live (padrão-mestre); Tryd = Delphi VCL nativo Nelogica (KoT.TRYD_64), sem código acessível |
| 2 | vn.py, Lean, freqtrade | ✅ | Adaptadores plugináveis (vn.py/Lean); loop de gestão + optimize (freqtrade) |
| 3 | vectorbt, backtesting.py, Backtrader, bt, zipline, pybroker | ✅ | vectorbt já migrando cálculo para Rust; **pybroker original sumiu do GitHub** (só forks) |
| 4 | pysystemtrade, Qlib, TradingAgents, Vibe-Trading, QuantDinger | ✅ | TradingAgents agora é TypeScript; QuantDinger já tem MCP server (comparativo do wt-mcp) |
| 5 | data-downloader, metatrader-mcp-server, tradingview-mcp | ✅ | data-downloader traz exemplos ProfitDLL em C#/C++/Delphi/Python; mt-mcp-server tem client decomposto limpo |

19 repositórios clonados em `C:\WR\refs` (shallow, somente leitura).

**Veredito final**: a WR Trade IA em Rust + Python no estilo Tryd/Profit é
viável e o desenho atual (kernel event-driven + lake Parquet + MCP + executor
governado) já espelha o padrão profissional (NautilusTrader). O diferencial a
construir é o produto (UX de DOM/fita da seção 6). Alerta: NautilusTrader é
LGPL-3.0 — estudar padrões, não copiar código.

## 6. Inspeção visual do Tryd (PIT, 11/12/2026) + Craft Anything Deep (Local, 11/12)

Inspeção visual/UX do Tryd em execução via Computer Use + tentativa de Craft
Anything (**concluída parcialmente**): o Craft está em clean-room e não abriu
o executável, então a análise interna do binário foi substituída pela inspeção
direta de metadados/strings (seção 1). Tryd aberto e observado via Computer Use
(versão da janela: **8.5.6.28**;
metadados do exe: 5.5.6.28 — não confundir). SuperDOM, Times & Trades e
Livro de ofertas mapeados; sem negociações no ativo/filtro do momento e DOM
com "Senha não validada" (não executou ordens nem exploreu envio/estratégias).
Craft Anything está em clean-room e não abriu o executável: **sem análise
interna do binário**, só referência visual.

| Ferramenta | Colunas/abas observadas | O que a WR Trade IA precisa replicar |
|---|---|---|
| SuperDOM | escada de preços central; colunas compra/venda e ordens; botões Compra, C Mercado, Zerar, Inverter, V Mercado, Venda; campos quantidade, preço, estratégia | DOM operável com 1 clique, botão de mercado, inverter/zerar posição, estratégia por linha |
| Times & Trades | data, quantidade, valor, comprador, vendedor, **agressor**; abas Negócios, Ordem Original, Compradores, Vendedores | fita completa com agressor — nossa aposta é ticks+DOM do MT5 MCP e ProfitDLL para a fita fina |
| Livro (ofertas) | agente, quantidade, compra, venda; abas Preços, Profundidade, Gráfico, Ofertas | já temos os 20 níveis via `market.book`; falta a visão de profundidade/agregação |

Capturas: `D:\IA\Strata-Teste\tryd-superdom-inspecao.png`,
`tryd-times-trades-inspecao.png`, `tryd-livro-inspecao.png`.

**Conclusão da onda 1**: o código-fonte do Tryd permanece fechado, mas com o
Craft em Deep mode o binário foi analisado (abaixo) e a UX está mapeada; o
checklist de produto para a Etapa 5 (UI Tauri) está em
`docs/UI-ESPECIFICACAO-ETAPA5.md`: DOM operável, fita com agressor e livro
com profundidade.

### Craft Anything Deep (feito por Local via CLI, 11/12)

O clean-room era só o padrão: `craft-anything-cli --deep triage <exe>` abriu o
binário. Achados da análise (PE x64, Delphi/C++Builder stripped, 50 mil funções,
200 mil strings, 1,48M instruções):
- **NTSL = linguagem de estratégia do ProfitAI** (TPROFITAINTSLForm,
  JNTSLCodeViewer, bProfitAINTSLAdapter; Strategy Editor, MyStrategies,
  sugestões de estratégia, feedback like/dislike)
- **Tape Reading é módulo nomeado** ("Fator Boletada", "Ponto X Sobrepondo A")
- **Agressor como feature de UI**: VolumeAgressorAcc, AverageAgressor,
  TimeAgressor (unidades EN/ES/PT-BR)
- Especificação derivada: `docs/UI-ESPECIFICACAO-ETAPA5.md`