# Backtest com corretora simulada (r18)

Data: 2026-12-13. Etapa 3 da camada de execução.

## O que é

O backtest roda a estratégia pelo **mesmo caminho** da operação real:

```
estratégia → proposta → política de risco → aprovação → executor
  (kill switch, roteamento, limites, envio único) → motor de ordens → corretora
```

A única peça trocada é a corretora: `SimBroker` implementa a mesma interface
`Broker` que o MT5 e, na etapa 4, a ProfitDLL. Tudo roda em memória, com banco
de governança em memória. Nada aqui fala com conta real ou envia ordem.

Como não existe operador durante o replay, o próprio backtest aprova cada
intenção pela mesa do operador (desafio + aprovação). Isso é só no backtest.

## Peças

- `backtest::sim::SimBroker`: corretora simulada.
  - Latência configurável (`latency_ms`) para ativar, alterar e cancelar.
    Uma ordem pode executar enquanto o cancelamento ainda está a caminho.
  - Mercado varre o livro; o que faltar é cancelado. Sem livro válido, recusa.
  - Limite que cruza toma liquidez até o preço e o resto entra na fila.
  - Fila: a ordem entra atrás do que já está no nível. A fila anda só com
    **agressão do lado contrário** no nosso preço. Negócio sem agressor
    conhecido não anda a fila. Negócio que atravessa o preço executa tudo no
    nosso preço. Se o nível encolhe, a fila à frente encolhe junto.
  - Alterar preço perde a prioridade; reduzir quantidade mantém.
  - Stop-limite dispara pelo último negócio.
  - Posição, preço médio, resultado realizado e custo por contrato.
- `backtest::feed::ReplayFeed`: lê a gravação JSONL do replay da Binance
  (`snapshot`, `depth`, `trade`) e gera eventos. O livro só é repassado quando
  o replay o considera válido. O agressor vem do campo oficial `m`
  (`m=true` = vendedor agrediu). Sem `m`, o agressor fica desconhecido; não
  inventamos por regra de preço.
- `backtest::runner::Backtest`: liga tudo. A estratégia implementa
  `Strategy::on_event(evento, contexto)` e devolve ações
  (`Propose` ou `Cancel`). O relatório traz propostas, recusas da política de
  risco, bloqueios do executor com motivo, ordens, execuções, resultado,
  custos, posição final e conflitos da máquina de estados (deveria ser vazio).

Os eventos de negócio já carregam `buy_agent`, `sell_agent` e `trade_type`
para a etapa 4 (ProfitDLL). Na Binance esses campos vêm vazios.

## Uso (Rust)

```rust
let mut bt = Backtest::new(SimConfig::default(), limites)?;
let eventos = ReplayFeed::read_jsonl(BufReader::new(File::open(caminho)?), 10)?;
let relatorio = bt.run(eventos, &mut minha_estrategia).await?;
```

A política de risco do backtest é a padrão da plataforma (R$ 10 mil de
nocional, 20% de concentração), só sem o limite de propostas por hora.
Para testar outra política, altere `bt.policy` antes de rodar.

Para testar estratégias de fluxo na tela da mesa, veja `docs/BACKTEST-FLUXO.md` (r28).

## Limitações conhecidas

- O modelo de fila é uma estimativa. Sem dados por ordem (MBO), não dá para
  saber quem cancelou à frente; assumimos que o cancelamento sai de quem está
  à frente quando o nível encolhe, o que tende a ser otimista.
- Não há impacto de mercado: nossa ordem não muda o livro gravado.
- O limite de ordens por minuto do executor conta tempo real, não o tempo do
  replay. Num replay rápido, ele pode barrar ordens que no mercado não
  seriam barradas.
- A gravação da Binance é cripto. Para mini dólar e mini índice o feed certo
  vem da ProfitDLL (etapa 4).
- `hftbacktest` foi usado só como referência de desenho do modelo de fila.
  Nenhum código foi copiado.

## Testes

`cargo test -p wt-core --lib backtest`: 15 testes, cobrindo varredura a
mercado, fila, negócio que atravessa, fila que encolhe, limite que cruza,
latência de cancelamento, stop-limite, alteração de ordem, resultado e
custos com virada de mão, livro inválido, leitura da gravação, backtest
governado de ponta a ponta, limites e kill switch, roteamento fora e
política de risco padrão.
