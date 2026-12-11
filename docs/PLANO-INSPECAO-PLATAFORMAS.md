# Plano de Inspeção de Plataformas — WR Trade IA

Data: 11/12/2026 · Pedido do usuário: inspecionar o código-fonte de cada plataforma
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
- Inspeção profunda (event bus, message bus, cache de dados, backtest engine)
  entra na Onda 1 completa.

## 5. Ações pedidas a terceiros

- **PIT** (Computer Use + Craft Anything): inspeção visual/UX do Tryd em
  execução — **concluída parcialmente (11/12/2026)**, ver seção 6.

## 6. Inspeção visual do Tryd (PIT, 11/12/2026)

Tryd aberto e observado via Computer Use (versão da janela: **8.5.6.28**;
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

**Conclusão da onda 1**: Tryd não tem código-fonte acessível (Craft em
clean-room), mas a UX está mapeada e vira checklist de produto para a Etapa 5
(UI Tauri): DOM operável, fita com agressor e livro com profundidade.