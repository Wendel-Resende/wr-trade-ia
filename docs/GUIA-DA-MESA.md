# Guia da mesa WR Trade IA

O que a mesa tem hoje, como abrir e como testar cada parte. Os comandos são
para o PowerShell no PC, dentro da pasta do repositório
(`D:\WR Trade IA\wr-trade-ia`). Tudo aqui é leitura e simulação: a mesa não
envia ordem real e não usa conta de corretora.

## Visual da parte 1 (2026-12-14)

- A mesa abre no desktop **Day Trade**. Desktops guardam sozinhos; veja
  `docs/LAYOUTS-MESA.md`.
- **Aparência:** cor de compra, de venda e do último preço à sua escolha
  (azul e vermelho são só o padrão); vale para todas as ferramentas e para
  as janelas soltas. A aparência antiga fica em `wt-mesa.aparencia.v1-backup`.
- **Super DOM:** fundo neutro, preço colorido no texto, barra proporcional à
  quantidade e boleta embaixo (Compra, C Merc., Zerar, Inverter, V Merc.,
  Venda), sempre **SIMULADO** e com aprovação.
- **Livro:** visões Preços e Ofertas; na Binance a visão por oferta avisa
  que a fonte não traz ofertas individuais.
- **Times & Trades:** agressor em texto colorido; abas no rodapé.
- **Alertas de fluxo:** tabela Hora, Evento, Qtd e Preço; o texto completo
  aparece ao passar o mouse.
- Testes da interface, sem internet: `node --test "crates/wt-mesa/ui/testes/*.test.mjs"`.

## Gráfico da parte 2 (2026-12-14)

- No gráfico: botões de tempo, seletor **Renko/Range**, com tamanhos
  prontos para o ativo (2R a 50R no mini índice, 200R a 5000R no BTC) e o
  preço de cada tijolo. O campo ao lado aceita **qualquer tamanho**: digite
  e tecle Enter; maior = tijolos maiores. Depois, o seletor de estilo
  (Candlestick, Barras, Linha).
- **ƒx** abre a janela de indicadores: Keltner, HiLo, TR - Volume de
  Agressão, TR - Saldo Acumulado de Agressão, Cumulative Delta
  (candles do saldo), TR - Histograma de Agressão, médias, Bollinger e VWAP.
  Detalhe em `docs/INDICADORES.md`.
- **Zoom:** roda do mouse sobre o gráfico, botões **−** e **+** ou as teclas
  `-` e `+` mostram mais ou menos barras, em qualquer periodicidade. Afastar
  comprime o gráfico inteiro (largura e altura) e para antes de as barras se
  encostarem; nenhuma é juntada com outra. Para ver mais tempo, arraste ou
  use um Renko ou período maior. Roda
  sobre a **escala de preço** (à direita) achata ou alonga o gráfico;
  duplo clique nela volta ao normal. Arraste para ver o passado; **⇥** (ou
  `F`) volta ao mais recente. Com poucas barras, elas ficam à direita.
- Passe o mouse num tijolo do Renko para ver início, fim, OHLC, compra,
  venda e desconhecido.

## 1. Preparar (uma vez)

```powershell
cd "D:\WR Trade IA\wr-trade-ia"
git checkout feat/mesa-repouso
git pull
cargo build --release -p wt-mesa
cargo build --release -p wt-core --bin wt_gravar_profit --bin wt_gravar_b3 --bin wt_mcp
python -m pip install websockets
```

O executável fica em `target\release\wt-mesa.exe`. O `wt_gravar_profit.exe`
precisa estar na mesma pasta para o ao vivo e os pregões passados de WIN/WDO.

Observação: o atalho `scripts\WR Trade IA.bat` abre o painel antigo
(`wt-ui`, etapa 5) e aponta para `C:\WR\wr-trade-ia`. A mesa de fluxo é o
`wt-mesa.exe`.

## 2. Abrir

| Para quê | Comando |
|---|---|
| Replay de uma gravação | `.\target\release\wt-mesa.exe --carregar data\binance\livro-20261212T151902Z` |
| Ao vivo BTCUSDT (dados públicos) | `.\target\release\wt-mesa.exe --ao-vivo --simbolo BTCUSDT --duracao 3600` |
| Ao vivo outro ativo da Binance | `.\target\release\wt-mesa.exe --ao-vivo --simbolo ETHUSDT` |
| Testar a B3 sem assinatura (mercado inventado) | `.\target\release\wt-mesa.exe --ao-vivo --simbolo WINSIM --duracao 0` |
| Ao vivo WIN/WDO pela ProfitDLL | ver [PROFITDLL.md](PROFITDLL.md) |
| Ao vivo WIN/WDO pelo MT5 | `$env:WR_B3_FONTE = "mt5"; $env:WR_MT5_MCP_KEY = Get-Content C:\WR\.mt5_mcp_token` e depois `.\target\release\wt-mesa.exe --ao-vivo --simbolo WDOF27` |
| Abrir já numa tela | acrescente `--visao graficos`, `operacao`, `footprint`, `repouso` ou `bt` |
| Período da vela | acrescente `--periodo 60000` (1000, 5000, 15000, 60000 ou 300000 ms) |

Sem argumentos, a mesa abre vazia: no menu **Arquivo**, digite a pasta e clique
em **carregar sessão**, ou use **iniciar ao vivo**. Em **pregão passado**,
escolha contrato, dia e horário de Brasília para abrir um pregão da B3
(`WINSIM` e `WDOSIM` são simulados, para teste). Quem assina a ProfitDLL guarda
chave, usuário e senha em **chave da ProfitDLL**, no mesmo menu; ficam no cofre
de senhas do Windows, só naquele computador.

Para gravar uma sessão nova da Binance (livro e negócios):

```powershell
python scripts\binance_livro_capture.py --simbolo BTCUSDT --seconds 3600 --outdir data\binance\livro-backtest
```

## 3. As partes da mesa e como testar cada uma

Cada linha diz onde fica, o que conferir na tela e onde está o detalhe.

Os painéis ficam em janelas soltas, espalhadas em telas que se trocam pelas
abas abaixo da barra de botões (ou pelas teclas 1 a 9). Cada janela se move
pela barra, muda de tamanho pelas bordas e pode juntar vários painéis em
abas. **painéis desta tela** liga e desliga cada painel. Detalhe em
`docs/LAYOUTS-MESA.md`.

### Livro de ofertas e fita de negócios
- **Onde:** tela **Leitura do fluxo**.
- **Conferir:** bid e ask andando, idade e estado do livro no topo, fita com
  o lado agressor oficial (compra, venda ou desconhecido) e saldo
  acumulado. O desconhecido entra no volume e fica fora do saldo.
- **Detalhe:** `docs/MESA-REPLAY.md`, `docs/LIVRO-SPOT.md`.

### Filtro da fita (Times & Trades)
- **Onde:** acima da fita: quantidade mínima, lado e realce de negócios
  grandes.
- **Conferir:** com um mínimo alto, só sobram os negócios grandes; o saldo
  e os candles não mudam, porque o filtro é só da lista.
- **Detalhe:** `docs/TIMES-TRADES.md`.

### Leitura de agressão e tendência
- **Onde:** painel **leitura de agressão**.
- **Conferir:** os tipos de agressão (iniciativa, absorvida, varredura,
  grandes), o estado por janela (compra, venda, lateral, indefinido) e a
  linha "pontuação / limiar". No começo do dia o limiar aparece como
  "fixo"; depois de cerca de 30 minutos passa a ser relativo ao próprio dia.
  Absorção é hipótese, e nada disso é previsão.
- **Detalhe:** `docs/LEITURA-AGRESSAO.md`.

### Alertas de fluxo
- **Onde:** painel **alertas de fluxo**, com o botão **som** (desligado por
  padrão).
- **Conferir:** um alerta novo a cada rajada resolvida que passa dos
  limites; com o som ligado, um aviso curto. Embaixo, **alertas de preço**:
  cada nível marcado no gráfico avisa quando o preço passa por ele.
- **Detalhe:** `docs/ALERTAS-FLUXO.md`.

### Candles, indicadores, níveis e desenhos
- **Onde:** telas **Leitura do fluxo**, **Gráficos** e **Operação**.
- **Conferir:**
  - **Gráfico limpo:** ao abrir, nenhum indicador, nenhuma VWAP e nenhuma
    marca de agressão.
  - **Indicadores:** botão **indicadores** acima dos candles (ou
    **Ferramentas › indicadores**): adicione MME, MMA, Bollinger, VWAP ou
    bandas da VWAP; mude períodos, desvios e cor; **remover** tira. A lista
    fica no layout do desktop. Detalhe em `docs/INDICADORES.md`.
  - **Marcas de agressão:** botão **marcas de agressão** (desligado ao abrir).
  - **Navegação:** zoom e arrasto, e **voltar ao mais recente**.
  - **Níveis de preço:** digite um preço e clique em **+ nível**. A linha
    aparece no gráfico, fica guardada por ativo neste computador e avisa
    quando o preço cruza.
  - **Desenhos:** barra à esquerda do gráfico com nível, segmento, linha
    estendida, vertical, zona, elipse, texto, setas, Fibonacci de preço e
    projeção, canal, regressão, canal de desvio padrão e pitchfork, mais o
    ímã (∩). Com o cursor (↖), clique num desenho para selecionar, arraste
    para mover, **Delete** apaga. Níveis do Fibonacci em **Ferramentas ›
    Fibonacci**. Ficam guardados por ativo.
  - **Simulador no gráfico:** posição, ordens abertas e execuções do
    simulador aparecem nos candles com o prefixo SIM; a caixa
    **simulador** acima do gráfico esconde.
  - **Saldo acumulado:** painel com o saldo de agressão somado vela a vela,
    no mesmo zoom. Escolha o tipo de volume (quantidade, financeiro ou
    negócios) e quando zera (automático, todo dia, todo ano ou nunca).
  - **Força de Agressão:** em **Ferramentas › abrir na tela**. Compradores
    para cima, vendedores para baixo e o saldo de cada vela, com média
    opcional (aritmética, exponencial, Welles Wilder ou ponderada).
  - **Calculadora Pivot:** em **Ferramentas › abrir na tela**. Preencha ou
    use **usar a sessão até agora**, calcule e marque **mostrar no gráfico**.
  - **Regras de coloração:** em **Ferramentas › abrir na tela**. Pinte os
    candles pelo saldo da vela ou por regras (saldo, % de compradores, % de
    vendedores, volume contra a média).
  - **Candles de range:** na aba **candles de range**, marque **ligar** e escolha
    os passos. Cada vela fecha quando o preço anda esse tanto, com o saldo
    de agressão da vela embaixo.
- **Detalhe:** `docs/INDICADORES.md`.

### Atalhos de teclado
- **Onde:** botão **atalhos (?)** ou a tecla **?** abre a lista.
- **Teclas:** **1** a **9** vão para a tela 1, 2… pela ordem das abas;
  **Espaço** pausa ou retoma o replay;
  **.** avança um evento; **+** e **-** dão zoom; **F** volta ao mais
  recente; **E** exporta CSV; **Esc** fecha a lista.
- **Conferir:** com o cursor numa caixa de texto, nenhum atalho age. Com os
  atalhos do simulador ligados e o DOM ou a boleta visível, **C**, **V**, **Z** e **Esc**
  continuam sendo do simulador e só propõem ordem simulada.

### Exportar em CSV
- **Onde:** botão **exportar CSV** na barra de cima.
- **Conferir:** a nota ao lado mostra quantos negócios, velas e preços saíram
  e a pasta `exportacoes` dentro da pasta da sessão.
- **Detalhe:** `docs/EXPORTAR-CSV.md`.

### Mapa de calor do livro
- **Onde:** botão **mapa de calor** sobre os candles.
- **Conferir:** faixas verdes (compra) e vermelhas (venda) com as ordens em
  repouso ao longo do tempo. Espaço vazio quer dizer fora do livro
  conhecido, não zero.
- **Detalhe:** `docs/MAPA-CALOR.md`.

### Footprint
- **Onde:** tela **Footprint**.
- **Conferir:** volume executado por preço dentro de cada vela, com o lado
  desconhecido separado.

### Repouso
- **Onde:** tela **Repouso e livro**.
- **Conferir:** ordens em repouso por vela. Um clique num nível abre a série
  do tempo daquele preço.

### Super DOM e ordens simuladas
- **Onde:** tela **Operação** (candles, Super DOM e boleta simulada lado a
  lado) ou **Repouso e livro**. A boleta é um painel próprio e pode ir para
  qualquer tela.
- **Conferir:**
  - **Leitura do DOM:** repouso por preço, variação em 10 s, agressão em
    60 s e marcas de rajada.
  - **Centralizar:** sempre, nunca ou a cada N s; botão **centralizar** e
    roda do mouse para rolar a escada parada.
  - **Colunas e destaque:** botão **colunas** escolhe o que aparece;
    destaque por lote (regra, lote e cor, padrão ≥ 10 em amarelo).
  - **Ordens:** **propor compra/venda/zerar**. Toda ordem fica pendente
    até você clicar em **aprovar**.
  - **Limites:** **aplicar limites** trava posição e perda.
  - **Atalhos:** com a caixa de atalhos ligada, C propõe compra, V venda,
    Z zerar e Esc cancela. O atalho só propõe e nunca aprova.
  - **Resultado:** em USDT na Binance e em reais na B3.
- **Detalhe:** `docs/SUPER-DOM.md`, `docs/ORDENS-SIMULADAS.md`,
  `docs/LIMITES-EXECUCAO.md`.

### Backtest de estratégia de fluxo
- **Na tela:** tela **Backtest**, escolha a estratégia e clique em **rodar
  na gravação**.
- **Sem tela:**
  ```powershell
  .\target\release\wt-mesa.exe backtest --pasta data\binance\livro-backtest --estrategia seguir_saldo
  .\target\release\wt-mesa.exe backtest --pasta data\binance\livro-backtest --estrategia iniciativa
  .\target\release\wt-mesa.exe backtest --pasta data\binance\livro-backtest --estrategia absorcao_reversao
  ```
- **Conferir:** o resultado sem tela é igual ao da tela na mesma gravação.
  O alvo e o stop usados ficam acima do custo de ida e volta (dá para
  desligar), e uma posição que sobra no fim aparece em separado.
  A gravação precisa ter livro; o arquivo diário da Binance só tem
  negócios.
- **Detalhe:** `docs/BACKTEST-FLUXO.md`.

### Replay
- **Onde:** botões **pausar**, **retomar**, **passo (1 evento)**, ±1 min, a
  barra de tempo e a velocidade.
- **Conferir:** pausar congela o relógio, e passo avança exatamente um
  evento.
- **Detalhe:** `docs/REPLAY.md`.

### Layouts (desktops) e janelas soltas
- **Onde:** menu **Desktops**: **usar**, **guardar o atual**, **renomear**,
  **duplicar**, **★ favorito**, **guardar sozinho**, **apagar** e **telas de
  fábrica**. Menu **Janela**: arrumar, soltar, fechar em grupo, reabrir
  fechadas, travar e destacar.
- **Conferir:** telas, janelas e abas voltam como estavam ao abrir a mesa de
  novo. Solte uma janela com **⇱**, leve para o outro monitor, feche a mesa e
  abra de novo: ela volta no mesmo lugar. **⇲** prende de volta.
- **Detalhe:** `docs/LAYOUTS-MESA.md`.

### Fita em abas
- **Onde:** a janela da fita de negócios.
- **Conferir:**
  - abas Negócios, Ordem Original, Compradores, Vendedores, Saldo e Evolução;
  - filtros de lado, regra de lote, período e corretora valem para todas;
  - na Binance as abas agrupam pelo tamanho do negócio e a nota diz isso.
- **Detalhe:** `docs/FITA-ABAS.md`.

### Monitor de cotações
- **Onde:** Ferramentas › abrir na tela › Monitor de cotações.
- **Conferir:**
  - a linha de cima é a sessão da mesa; as outras são a Binance em 24 h;
  - clique no título de uma coluna ordena; botão direito abre gráfico, livro,
    Super DOM e fita da sessão, ou lê outro ativo ao vivo.
- **Detalhe:** `docs/MONITOR-COTACOES.md`.

### Vários ativos e B3
- **Conferir:**
  - **Binance:** qualquer ativo à vista, como ETHUSDT ou SOLUSDT.
  - **B3:** WIN e WDO, com o lado agressor só pelas flags do tick do MT5.
    A quantidade é em contratos inteiros.
- **Detalhe:** `docs/VARIOS-ATIVOS.md`, `docs/B3-MT5.md`.

### Ligar sua IA local (MCP)
- **Onde:** o servidor `target\release\wt_mcp.exe` dá à IA as ferramentas
  de leitura de fluxo, alertas e indicadores (Força de Agressão, saldo
  acumulado) das sessões gravadas, e o retrato do que está na sua tela
  (níveis, desenhos, pivot, coloração, alertas de preço).
- **Detalhe:** `docs/CONECTAR-IA-LOCAL.md`.

### Aparência (r62)
- **Onde:** menu **Aparência**; barra de status no rodapé.
- **Testar:**
  1. Abra uma sessão: o rodapé mostra *replay da gravação · sem conexão com
     corretora*, a hora do mercado, o desktop e as janelas.
  2. Cada janela mostra o nome e o ativo com a variação na barra de título; numa
     janela com dois painéis, troque pelas abas de baixo.
  3. Na fita, cada linha vem na cor do agressor; no Super DOM, o último em
     laranja, acima vermelho, abaixo azul.
  4. Troque para verde e vermelho, abas em cima ou tema clássico: muda na hora
     e continua assim ao reabrir.
- **Detalhe:** `docs/APARENCIA.md`.

### Tela no estilo da referência (r65)
- **Onde:** tema padrão (Aparência › referência). O tema clássico não muda.
- **O que mudou:**
  1. Topo em duas linhas: menu e atalhos *Ativo · Gráfico · DOM · Livro ·
     Times & Trades · Monitor · Vol. Preço · Footprint · Agente IA*, com os
     desktops (*Desktops:* abas e **+**) na mesma linha.
  2. Replay (pausar, retomar, passo, velocidade, tempo) e o estado da sessão
     ficam na barra de status, embaixo; *sessão* abre para cima.
  3. Janelas sem texto explicativo; os controles de cada janela ficam atrás da
     engrenagem **⚙** na barra de título. **+** ao lado do ativo abre outra
     janela.
  4. Livro, Super DOM, Times & Trades e Vol. Preço têm a faixa de cotação
     (último, variação, máxima, mínima, abertura, volume, negócios, VWAP).
  5. Times & Trades e Livro compactos, linha na cor do agressor, lote grande em
     amarelo no Livro; abas da fita e do monitor embaixo.
  6. Super DOM em colunas de cor cheia, preço no centro, e boleta embaixo
     (Centralizar, Qtd, Preço, Compra, Venda, Zerar, Inverter, Cancelar), só
     simulada. Duplo clique num preço leva o preço à boleta.
  7. Gráfico com eixo de preço à direita e etiqueta do último preço, velas mais
     grossas, abre nas últimas 120 velas e acompanha o fim, períodos em botões
     no topo, marcas de agressão desligadas.
  8. Footprint compacto: *venda × compra* em uma linha, fundo pela cor do saldo,
     maior célula da vela com contorno laranja e linha Δ embaixo; o valor exato
     continua no clique (engrenagem mostra o detalhe).
  9. Vol. Preço em barras horizontais (compra azul, venda vermelho,
     desconhecido cinza), último preço em laranja.
- **Testar:** abra cada janela pelos atalhos e compare com a tela de referência.

### Agente de IA no simulador (r61)
- **Onde:** Ferramentas › **Agente de IA (simulado)**.
- **Testar:**
  1. Abra uma sessão no replay e dê play.
  2. Com a IA ligada pelo MCP, peça uma ordem com `sim.order`: ela aparece
     nas Ordens simuladas marcada **IA**, esperando sua aprovação.
  3. Ajuste os limites, clique **aplicar limites** e marque
     **sozinho com limites** (confirme). Peça de novo: a ordem vai direto ao
     simulador e aparece no registro com o motivo.
  4. Peça uma ordem maior que o limite: fica recusada no registro.
  5. Clique **parada geral**: o modo volta para aprovação e as ordens abertas
     são canceladas.
- **Detalhe:** `docs/AGENTE-SIMULADOR.md`.

### Conferência de todas as ferramentas (r63)
- **Onde:** linha de comando, sobre uma gravação.
- **Testar:**
  1. `.\target\release\wt-mesa.exe conferir --pasta <pasta da gravação>`
  2. O resultado esperado é PASS em todas as ferramentas. Se alguma falhar, a
     tela mostra qual e a primeira falha.
- **Detalhe:** `docs/CONFERIR-FERRAMENTAS.md`.

## 4. Testes automáticos

```powershell
cargo test -p wt-core
cargo test -p wt-mesa
cargo test -p wt-ui
python scripts\binance_agressao_testes.py
python scripts\binance_livro_testes.py
python scripts\binance_mesa_testes.py
python scripts\binance_testes_negativos.py
```

Para conferir a leitura de agressão contra um dia inteiro da Binance:

```powershell
python scripts\binance_agressao_check.py --baixar 2026-12-12
```

O resultado esperado é PASS com 0 divergências. Os testes `reentrada_*` do
`wt-mesa` usam o `cmd` do Windows e só passam no PC.
