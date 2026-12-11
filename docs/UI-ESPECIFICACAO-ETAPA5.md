# Especificação da UI — Etapa 5 (wt-ui)

Data: 11/12/2026 · Base: checklist de UX do Tryd (inspeção PIT + Craft Anything
Deep) + capacidades atuais da WR Trade IA.

## Princípios

1. **AI-first**: a IA local lê tudo via MCP (`market.*`, `account.info`); a UI
   é o painel humano de **acompanhamento e aprovação**, não o lugar de decisão
2. **Execução governada**: nenhum botão envia ordem direto; tudo passa por
   `trade.propose` → risco → aprovação com código → `trade.execute`
3. **Espelhar o Tryd no que importa**: DOM operável, fita com agressor, livro
   com profundidade — sem copiar o monolito

## Módulo 1 — SuperDOM (MVP, fase 5a)

Escada de preços central (bid/ask), colunas de compra/venda e ordens, como no
Tryd. Diferença: clicar **propõe**, o código aprova.

| Elemento Tryd | Nossa implementação | Fonte de dados |
|---|---|---|
| Escada de preços (20 níveis) | idem | `market.book` (MCP MT5, já validado) |
| Colunas compra/venda + ordens | idem + coluna "ordem da IA" (propostas pendentes naquele preço) | workflow governance |
| Botões Compra / Venda / C Mercado / V Mercado | propõem market order (noção calculada com `contract_multiplier`) | `trade.propose` |
| Zerar / Inverter | propõem fechar posição / inverter (2 intenções encadeadas) | `trade.propose` + `trade.execute` |
| Campo estratégia | seletor de estratégia da proposta (rastreável no recibo) | `trade.propose` |
| Quantidade / preço | inputs com validação de nocional prévia (regra de risco visível) | motor de risco |

## Módulo 2 — Times & Trades / Fita (fase 5b)

| Elemento Tryd | Nossa implementação | Fonte |
|---|---|---|
| Data, quantidade, valor | de ticks gravados (`wt_record`) | lake ticks Parquet |
| Comprador / vendedor / **agressor** | agressor derivado da direção do tick até ProfitDLL entregar fita completa | ticks → ProfitDLL |
| Abas Negócios / Compradores / Vendedores | agregações por lado e por volume | mesmo lake |
| Indicadores de fita do Tryd ("Fator Boletada", "Ponto X") | backlog de pesquisa; entrar só com evidência no backtest | wt_research |

## Módulo 3 — Livro de ofertas (fase 5c)

Abas Preços / Profundidade / Gráfico / Ofertas.
- **Profundidade**: agregação dos snapshots gravados (volume acumulado por faixa
  de preço) — dado que já temos e o Tryd mostra
- **Gráfico**: candles do lake com marcação de snapshots de book
- **Ofertas**: tabela dos 20 níveis por lado, idêntica ao gravador

## Módulo 4 — Governança (já existe, polir)

Tabela de intenções (Draft pede código, Approved executa), kill switch,
posições abertas. **Novidade inspirada no ProfitAI do Tryd**: painel "Propostas
da IA" mostrando a sugestão vinda do MCP local com seu recibo de auditoria —
o Tryd tem editor de estratégia com IA (NTSL/ProfitAI); nós temos o equivalente
mais forte: a IA inteira rodando fora, propondo pela mesma trilha.

## Achado do Craft Anything Deep (11/12/2026)

Análise do binário (50 mil funções, 200 mil strings, Delphi stripped) revelou:
- **NTSL é a linguagem de estratégia do ProfitAI**: forms `TPROFITAINTSLForm`,
  `JNTSLCodeViewer`, `bProfitAINTSLAdapter` — editor de estratégia com IA
  (Strategy Editor, MyStrategies, feedback like/dislike, sugestões)
- **Tape Reading é módulo de produto nomeado** (`gpRootWrapper.Caption,
  'Tape Reading'`, `Fator Boletada`, `Ponto X Sobrepondo A`)
- **Visualizações de agressor**: `VolumeAgressorAcc`, `AverageAgressor`,
  `TimeAgressor` (unidades EN/ES/PT) — o Tryd já trata agressor como feature
  de UI, não só dado
- Implicação: o mercado de plataformas B3 já migrou para "IA que ajuda a
  escrever estratégia". Nossa aposta (IA completa propondo operações
  governadas) é um passo além, e a UI deve deixar isso visível.

## Critérios de aceite da fase 5a

1. DOM do WDO preenchendo em tempo real via `market.book` (20 níveis)
2. Clique em Compra/Venda cria proposta pendente visível na coluna de ordens
3. Aprovação com código de 6 dígitos funciona pela UI (já validado no painel atual)
4. Kill switch desligado bloqueia tudo com feedback claro
5. Reconciliação após execução reflete posição aberta na UI