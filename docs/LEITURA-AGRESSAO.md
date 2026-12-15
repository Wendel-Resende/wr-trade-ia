# WR Trade IA | Leitura de agressão: tipos e sinal de tendência

13/12/2026 · primeira versão · ramo `claude/leitura-fluxo` · base `b832b5f`

O motor de fluxo (`flow.rs`) já dava o saldo de agressão por janela e acumulado. Este passo acrescenta, sobre a MESMA fita e com as mesmas regras de falha, três coisas: rajadas de agressão, o tipo de cada rajada e um sinal de tendência tirado do fluxo. Tudo descreve o que já aconteceu. Nada aqui é previsão, recomendação ou ordem.

Código: `crates/wt-core/src/agressao.rs` (`Leitor`), replay `wt_agressao`, conferência `scripts/binance_agressao_check.py`, testes da conferência `scripts/binance_agressao_testes.py`.

## Regras

**Rajada.** Negócios com sequência contínua, mesmo lado agressor, mesmo milissegundo e preço andando só na direção da agressão (compra para cima ou igual, venda para baixo ou igual). É uma heurística para aproximar a ordem a mercado que varreu o livro. A fonte não informa a ordem original, e duas ordens diferentes no mesmo milissegundo podem cair na mesma rajada. Lado desconhecido não forma rajada: entra no volume do motor e fica fora do saldo.

**Tamanho.** No fechamento da rajada, compara-se a quantidade com o percentil `large_pct` das `large_lookback` rajadas anteriores (posto mais próximo). Grande é estritamente acima do percentil, para que tamanhos repetidos não virem todos grandes. Antes de `large_min_ref` rajadas de referência, o tamanho fica `sem_referencia`. A rajada não entra na própria referência.

**Desfecho.** Mede o preço a partir do último preço da rajada, só com negócios de hora em (t, t + `horizon_ms`]. O desfecho fecha quando chega o primeiro negócio depois do horizonte, nunca antes. `avancou` se o último preço do horizonte andou pelo menos `burst_move_ticks` a favor, `voltou` se andou isso contra, `parou` no resto. Também ficam registrados o máximo a favor, o máximo contra e o volume dos dois lados no horizonte.

**Tipo.**

| tipo | regra |
|---|---|
| iniciativa | grande e avançou |
| absorvida | grande e parou ou voltou |
| varredura | não grande e atravessou `sweep_levels` preços ou mais |
| comum | o resto, com referência de tamanho |
| sem_referencia | o resto, antes da referência |

"Absorvida" é hipótese. Sem o livro, a WR não prova que ordens passivas seguraram o preço; só mostra que muito volume agressor não moveu o preço no horizonte.

**Sinal de tendência.** Para cada janela de `trend_windows_ms` (precisam existir no motor: 15 s, 60 s ou 300 s):

```
pontuação = (50 × saldo + 30 × saldo das grandes + 20 × (absorvida de venda − absorvida de compra)) ÷ volume identificado
```

Inteiro, truncado em direção a zero, entre −100 e 100. Absorção de compra pesa para baixo e absorção de venda pesa para cima. Rajadas grandes e absorções contam só depois de fechadas; a rajada aberta fica fora.

| estado | condição |
|---|---|
| indefinido | o motor suspendeu a janela (aquecendo, parado, esparso, pouca cobertura) ou há menos de `min_bursts` rajadas fechadas; o motivo vem junto |
| lateral | módulo da pontuação abaixo do limiar da janela: relativo ao dia (veja abaixo) ou `trend_min_score` enquanto o dia aquece |
| alta / baixa | pontuação e deslocamento do preço na janela, de pelo menos `trend_move_ticks`, no mesmo sentido |
| compra_sem_avanco / venda_sem_avanco | pontuação sem deslocamento mínimo |
| compra_contra_queda / venda_contra_alta | pontuação contra o deslocamento (divergência) |

A tendência é o estado da janela longa; `confirmada` quando a curta dá a mesma alta ou baixa. Cada janela também diz se o saldo está `intensificando` (maior em módulo que o da janela anterior e com o mesmo sinal).

## Pontuação relativa ao dia (r40)

Com pontuação fixa 20, a parte de `lateral` mudou demais de um dia para outro
nos quatro dias conferidos no PC (14/11 69,8%, 26/11 54,3%, 05/12 93,7%,
12/12 45,6%). A pontuação mede o desequilíbrio do volume, e o desequilíbrio
típico muda com o dia. Agora o limiar de lateral é **relativo ao próprio
dia**:

- A cada marca de 60 s no relógio dos negócios (múltiplos de 60 s), antes do
  primeiro negócio que passa da marca, o leitor calcula a pontuação de cada
  janela (60 s e 300 s) só com o que já foi aceito e guarda o módulo, se a
  janela não estiver indefinida. Marca com a fita parada (mais de 5 s sem
  negócio) não vira amostra.
- O limiar de cada janela é o percentil `trend_ref_pct` (50, a mediana) das
  últimas `trend_ref_samples` (240, quatro horas) amostras dela, com piso
  `trend_ref_floor` (5).
- Antes de `trend_ref_min_samples` (30, meia hora de fita) vale o fixo
  `trend_min_score` (20). A tela mostra “pontuação / limiar” e escreve
  “fixo” enquanto isso.
- A amostragem só depende da fita, não de quantas vezes a tela pede leitura:
  replay e ao vivo dão o mesmo limiar (teste no Rust e na conferência).
- `trend_ref_pct: 0` desliga e volta ao comportamento antigo.

Com a mediana, por construção cerca de metade dos quadros válidos fica em
lateral em qualquer dia. É uma escolha de escala, não de resultado: nada aqui
foi escolhido pelo que o preço fez depois.

A conferência (`binance_agressao_check.py`) refaz a amostragem em Python, sem
o Rust, incluindo a janela do motor de fluxo em cada marca, e compara
`limiar_pontuacao` e `amostras_referencia` quadro a quadro. O relatório traz
também a parte de **indefinido por motivo** (aquecendo, parado, esparso,
pouca cobertura, poucas rajadas). O indefinido que ficou fixo por dia nos
testes do PC (3,5%, 21,8%, 0,3%, 24,9%) não depende dos limiares da
tendência: vem das regras do motor de fluxo (janela sem negócio por mais de
5 s fica esparsa ou parada) e de `min_bursts`; o relatório agora diz qual.

**Ordem dos tipos de agressão nos quatro dias** (a favor em 60 s,
compra/venda): iniciativa 58 a 64%, varredura 50 a 59%, comum 50 a 55%,
absorvida 40 a 44%. A ordem se manteve em todos. Descrição da amostra, não
previsão.

## Parâmetros

`Params::demo()` traz valores para contratos da B3 (poucos passos). Para BTCUSDT a conferência usa: percentil 95 de 2000 rajadas (mínimo 200), horizonte 5 s, avanço de 100 passos (1 USDT), varredura a partir de 3 preços, janelas de 60 s e 300 s, pontuação mínima 20, deslocamento de 500 passos (5 USDT) e 30 rajadas. São hipóteses, não otimizadas contra resultado. Rever por ativo com fita real.

## Rodar no PC

PowerShell, na raiz do projeto:

```powershell
$env:CARGO_PROFILE_DEV_DEBUG='0'
cargo test --locked -p wt-core agressao
cargo build --locked -p wt-core --bin wt_agressao --bin wt_binance
python scripts/binance_agressao_testes.py
# um dia público da Binance (baixa de data.binance.vision e confere o CHECKSUM)
python scripts/binance_agressao_check.py --baixar 2026-12-12
# ou só um trecho, ou uma gravação já feita
python scripts/binance_agressao_check.py --baixar 2026-12-12 --inicio 13:00 --horas 4
python scripts/binance_agressao_check.py --raw data\binance\<sessao>\fita-raw.jsonl
```

A saída fica em `data/agressao/<nome>/`: `relatorio.md` (resumo), `relatorio.json` (completo) e `quadros.jsonl` (estado a cada 10 s). O temporário da entrada também fica nessa pasta e é apagado no fim.

A conferência refaz em Python, sem usar o código Rust, as rajadas, tamanhos, desfechos e tipos, as somas de cada janela, a pontuação, o estado e a tendência de cada quadro, e compara campo a campo. Os volumes das janelas são conferidos contra a fita. O deslocamento e o estado de leitura do motor vêm do quadro (já conferidos pelo `binance_flow_check.py`). Veredito `PASS`, `PASS_COM_NOTAS` (fita cortada) ou `FAIL`.

Depois, o relatório descreve na mesma amostra o que o preço fez 60 s e 300 s depois de cada estado, e 60 s depois de cada tipo de rajada. Os quadros se sobrepõem, então não são observações independentes.

## Fonte diária da Binance

Arquivo `BTCUSDT-trades-AAAA-MM-DD.zip`: id, preço, quantidade, quantidade cotada, hora, comprador é maker, melhor preço. Agressor pela marca de maker, como no canal ao vivo (`true` = agressor vendeu). Desde 2025 a hora vem em microssegundos; a conferência trunca para milissegundos, igual ao canal ao vivo. Sem hora de recebimento: `received_ms` = hora do negócio. A quantidade é `u64` em satoshi: negócios acima de 42,95 BTC entram inteiros. Só vai para quarentena, e corta a fita ali porque o motor exige sequência contínua, o que passar do teto de sanidade (21 milhões de BTC).

## O que foi testado nesta entrega

- 17 testes no Rust: agrupamento (mesmo ms, lado, sequência, direção, desconhecido), duplicata, falha que trava, percentil sem olhar o futuro e janela de referência, iniciativa, absorvida que para e que volta, varredura, alta e baixa confirmadas, divergências, lateral, motivos de suspensão, fórmula da pontuação, rajadas cobrindo exatamente o volume identificado do motor e replay repetido idêntico. `wt-core` inteiro: 172 testes.
- 12 casos da conferência em fita sintética no formato do arquivo diário: fita íntegra sem divergência, saída do Rust adulterada (tipo, rajada omitida, pontuação, soma de absorção, tendência) acusada como FAIL, negócio de 50 BTC entrando inteiro, quantidade acima do teto de sanidade e lacuna de id cortando a fita no ponto exato, varredura de limiares coerente com a contagem dos estados. Também a entrada por gravação (`--raw`) e o recorte por hora.
- **Primeiro teste real (no PC, 13/12):** BTCUSDT de 2026-12-12, 00:05 a 15:20 UTC, 2.008.940 negócios, 198.690 rajadas, 5.490 quadros, 0 divergências entre o Rust e o recálculo em Python. O dia teve dois negócios acima de 42,95 BTC, que o limite antigo em `u32` mandava para quarentena, cortando a fita; isso levou à troca para `u64` (r22b). O dia inteiro rodou depois, sem corte (abaixo).
- O que o teste mostrou, como descrição daquele dia e não como regra: iniciativa seguiu a favor em 60 s em cerca de 63% (compra) e 66% (venda) das rajadas, absorvida só em cerca de 40%, coerente com a ideia de absorção. Depois de `baixa_confirmada` o preço subiu em 71,5% dos quadros nos 300 s seguintes e depois de `venda_contra_alta` em 64%. A convenção de sinal foi conferida de novo no código (marca `m` verdadeira = agressor vendeu; pontuação positiva = compra; deslocamento = último preço menos o do início da janela) e está certa: o estado descreve os 300 s anteriores, e naquele dia o preço voltou depois das quedas. Os quadros se sobrepõem, então não são observações independentes.
- `lateral` ficou com 2.991 de 5.483 quadros. O relatório agora traz a **varredura dos limiares** (`trend_min_score` 10 a 30, `trend_move_ticks` 100 a 800) com a proporção de quadros em cada estado, refeita sem rodar o motor de novo. A ideia é escolher pela proporção, conferir em outro dia, e só então mudar o padrão.
- **Dia inteiro (13/12, commit 87e7563):** BTCUSDT de 2026-12-12, 00:00 a 23:59:58 UTC, 3.122.689 negócios, 303.733 rajadas, 8.640 quadros, PASS com 0 divergências e sem corte de fita. Em 60 s, iniciativa seguiu a favor em 62 a 65%, absorvida em 39 a 40% e comum em cerca de 53%. A tendência pelo fluxo de novo andou ao contrário do preço seguinte: depois de `baixa_confirmada` o preço subiu em 66% dos quadros nos 300 s seguintes, e depois de `alta_confirmada` caiu em 56%. Com a pontuação mínima de 20, 46% dos quadros ficaram em `lateral` e 25% em `indefinido`.
- **Decisão de calibração:** os padrões ficam como estão por enquanto. É um dia só, os quadros se sobrepõem, e escolher limiar pelo que o preço fez depois na mesma amostra seria ajustar ao passado. O estado de tendência continua sendo descrição dos últimos 300 s, não previsão; nesse dia ele foi melhor lido como esticamento do que como continuação. O próximo passo é rodar a varredura em mais dias (de preferência de semanas diferentes) e escolher os limiares pela proporção de quadros em cada estado, conferindo depois num dia que não entrou na escolha.
- As rajadas `sem_referencia` (as primeiras antes de 200 rajadas no trecho) saíram da tabela de tipos e aparecem só contadas: com tão poucas, as médias ficam dominadas pelos primeiros minutos do trecho.

## Na mesa (r21)

A mesa (`wt-mesa`) mostra a leitura num painel à direita da fita e num item do cabeçalho (“fluxo”). É o mesmo `Leitor`, com `Params::btc_spot()` (os mesmos valores do script), alimentado pelos negócios que a mesa já processou: replay e ao vivo passam pelo mesmo caminho.

- **Relógio:** hora da bolsa. `T` do negócio é a hora da rajada; `E` é a recepção para o motor. O instante da leitura é o maior `E` já processado, de negócio ou de livro. Se os negócios param e o livro anda, a janela vira “sem negócios recentes”.
- **Painel:** tendência da janela longa (com “janela curta confirma” quando as duas apontam o mesmo lado), tabela das janelas de 60 s e 300 s (pontuação, saldo, deslocamento, absorvida, iniciativa e varredura por lado), as últimas rajadas grandes e varreduras com o que aconteceu em 5 s, e a contagem por tipo no trecho.
- **Lacuna na sequência:** o motor trava por regra. A mesa abre um trecho novo a partir dali e mostra quantas vezes isso aconteceu e por quê. Nada da leitura anterior atravessa a lacuna.
- **Sem tela:** `wt_mesa verificar --pasta P --pontos L1,L2` traz o bloco `agressao` em cada ponto, só com o que já foi processado até a linha.
- Reenvio exato de negócio fica fora da leitura, como já fica fora do saldo.

## Absorção cruzada com o livro (r22)

A leitura da sessão agora mora em `wt-core` (`agressao::sessao::LeituraSessao`), e a mesa só a alimenta. Para cada rajada `absorvida` ou `iniciativa` já resolvida, a leitura olha o lado passivo do livro no preço final da rajada:

- **antes**: ordens em repouso naquele preço no momento do primeiro negócio da rajada nesse preço;
- **executado**: soma dos negócios do mesmo lado nesse preço, do início da rajada até o fim do horizonte;
- **depois**: ordens em repouso naquele preço quando a rajada é resolvida.

| leitura | regra |
|---|---|
| `parede` | havia repouso antes, sobrou repouso depois e o executado coube no que estava visível |
| `reposicao` | sobrou repouso depois, mas o executado passou do que estava visível (alguém repôs) |
| `nivel_consumido` | depois não há mais repouso naquele preço |
| `sem_livro` | livro inválido, lado vazio ou preço fora da faixa conhecida do livro |

`Livro::repouso_em` devolve `None` (não `0`) quando o preço está além do pior nível conhecido, para não confundir "não sei" com "acabou". O estado ganha `absorvidas_por_livro` e cada rajada ganha o campo `livro`; a mesa mostra a coluna "livro no preço" e a linha "absorvidas pelo livro".

Limites desta parte: livro e negócios chegam em canais separados da Binance, então o "antes" pode estar alguns milissegundos atrasado ou adiantado em relação ao negócio. `reposicao` também aparece quando ordens ocultas ou icebergs executam. Continua sendo hipótese descritiva, não sinal.

## No MCP (r23)

As regras de fita da mesa (validação da gravação, agressor pela marca `m`, reenvio e conflito) saíram da `wt-mesa` para `wt_core::fita_mesa`, e a mesa passou a usá-las de lá. O `wt_mcp` ganhou `flow.sessions` e `flow.aggression`, que leem uma sessão gravada com o mesmo caminho da mesa. Na sessão sintética de 20 minutos, a leitura do MCP saiu idêntica, campo a campo, à da mesa nos quatro pontos do `wt-mesa verificar` (309, 4511, 8458 e 11331 linhas); um teste da mesa guarda essa igualdade.

## No gráfico de candles (r24)

Na visão **gráficos** da mesa, as rajadas já resolvidas aparecem sobre os
candles, no preço final de cada uma:

- ▲ / ▼ iniciativa (compra aponta para cima, venda para baixo);
- ○ absorvida; anel âmbar por fora quando o livro mostrava parede visível,
  âmbar tracejado quando foi reposição;
- ◆ varredura;
- ponto pequeno: rajada grande sem outro tipo;
- marcas maiores são rajadas grandes. Verde é compra agressora, vermelho é
  venda agressora.

Passar o mouse mostra hora, tipo, quantidade, o que o preço fez depois e a
leitura do livro. O botão **marcas de agressão** liga e desliga; desde a r64 o gráfico abre com elas desligadas.

O eixo do gráfico é a hora de recepção local (a mesma dos candles), então a
marca usa a recepção do primeiro negócio da rajada; a hora da bolsa segue no
dado (`hora_ms`). Só entram rajadas que já resolveram (passado o horizonte),
nada do futuro. As marcas atravessam recomeço de trecho porque são fatos já
fechados. A mesa guarda as 5.000 mais recentes e manda até 600 da janela de
velas exibida. O período de 5 min entrou no seletor, junto com 1 s, 5 s,
15 s e 1 min.

## Limites

1. Rajada não é ordem original. Na B3 (ProfitDLL) o agrupamento por milissegundo tem outro significado e precisa ser conferido com a fita autorizada.
2. Absorção é hipótese. O cruzamento com o livro (r22) mostra se havia parede, reposição ou nível consumido, mas não prova intenção de quem estava parado.
3. Correção de negócio (`TradeCorrection`) ou perda (`FeedGap`) exige `disconnect()` e reconstrução a partir de fita íntegra, como no motor.
4. Na mesa e no MCP (`flow.aggression`, só sessões gravadas). O MCP ainda não lê a sessão ao vivo da mesa.
5. Resultado de cripto não valida WIN nem WDO.
