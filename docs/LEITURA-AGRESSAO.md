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
| lateral | módulo da pontuação abaixo de `trend_min_score` |
| alta / baixa | pontuação e deslocamento do preço na janela, de pelo menos `trend_move_ticks`, no mesmo sentido |
| compra_sem_avanco / venda_sem_avanco | pontuação sem deslocamento mínimo |
| compra_contra_queda / venda_contra_alta | pontuação contra o deslocamento (divergência) |

A tendência é o estado da janela longa; `confirmada` quando a curta dá a mesma alta ou baixa. Cada janela também diz se o saldo está `intensificando` (maior em módulo que o da janela anterior e com o mesmo sinal).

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

Arquivo `BTCUSDT-trades-AAAA-MM-DD.zip`: id, preço, quantidade, quantidade cotada, hora, comprador é maker, melhor preço. Agressor pela marca de maker, como no canal ao vivo (`true` = agressor vendeu). Desde 2025 a hora vem em microssegundos; a conferência trunca para milissegundos, igual ao canal ao vivo. Sem hora de recebimento: `received_ms` = hora do negócio. Negócio com quantidade acima do limite `u32` em satoshi (cerca de 42,95 BTC) vai para quarentena e corta a fita ali, porque o motor exige sequência contínua.

## O que foi testado nesta entrega

- 17 testes no Rust: agrupamento (mesmo ms, lado, sequência, direção, desconhecido), duplicata, falha que trava, percentil sem olhar o futuro e janela de referência, iniciativa, absorvida que para e que volta, varredura, alta e baixa confirmadas, divergências, lateral, motivos de suspensão, fórmula da pontuação, rajadas cobrindo exatamente o volume identificado do motor e replay repetido idêntico. `wt-core` inteiro: 172 testes.
- 9 casos da conferência em fita sintética no formato do arquivo diário: fita íntegra sem divergência, saída do Rust adulterada (tipo, rajada omitida, pontuação, soma de absorção, tendência) acusada como FAIL, quantidade acima do limite e lacuna de id cortando a fita no ponto exato. Também a entrada por gravação (`--raw`) e o recorte por hora.
- **Ainda não rodado com dados reais da Binance.** O ambiente onde foi feito não alcança os servidores da Binance. Falta rodar o `--baixar` no PC e olhar o relatório antes de usar qualquer leitura.

## Na mesa (r21)

A mesa (`wt-mesa`) mostra a leitura num painel à direita da fita e num item do cabeçalho (“fluxo”). É o mesmo `Leitor`, com `Params::btc_spot()` (os mesmos valores do script), alimentado pelos negócios que a mesa já processou: replay e ao vivo passam pelo mesmo caminho.

- **Relógio:** hora da bolsa. `T` do negócio é a hora da rajada; `E` é a recepção para o motor. O instante da leitura é o maior `E` já processado, de negócio ou de livro. Se os negócios param e o livro anda, a janela vira “sem negócios recentes”.
- **Painel:** tendência da janela longa (com “janela curta confirma” quando as duas apontam o mesmo lado), tabela das janelas de 60 s e 300 s (pontuação, saldo, deslocamento, absorvida, iniciativa e varredura por lado), as últimas rajadas grandes e varreduras com o que aconteceu em 5 s, e a contagem por tipo no trecho.
- **Lacuna ou negócio acima de 42,9 BTC:** o motor trava por regra. A mesa abre um trecho novo a partir dali e mostra quantas vezes isso aconteceu e por quê. Nada da leitura anterior atravessa a lacuna.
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

## Limites

1. Rajada não é ordem original. Na B3 (ProfitDLL) o agrupamento por milissegundo tem outro significado e precisa ser conferido com a fita autorizada.
2. Absorção é hipótese. O cruzamento com o livro (r22) mostra se havia parede, reposição ou nível consumido, mas não prova intenção de quem estava parado.
3. Correção de negócio (`TradeCorrection`) ou perda (`FeedGap`) exige `disconnect()` e reconstrução a partir de fita íntegra, como no motor.
4. Na mesa e no MCP (`flow.aggression`, só sessões gravadas). O MCP ainda não lê a sessão ao vivo da mesa.
5. Resultado de cripto não valida WIN nem WDO.
