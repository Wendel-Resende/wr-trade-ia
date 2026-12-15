# Conector ProfitDLL (r19)

Data: 2026-12-13. Etapa 4 da camada de execução.

Escrito a partir do manual da ProfitDLL (pt-BR). Nenhum código de outra
plataforma foi copiado.

## O que faz

- **Negócios da B3 com agressor oficial.** O agressor vem do campo
  `TradeType` do próprio negócio: 2 = compra agressão, 3 = venda agressão.
  Cross, leilão, RLP e os demais tipos ficam como agressor desconhecido.
  Nada é deduzido por regra de preço.
- **Agentes preservados.** Cada `flow::Trade` agora carrega `buy_agent`,
  `sell_agent` e `trade_type` (campos opcionais; a Binance deixa vazio).
- **Sequência e horário.** Sequência contínua por ativo e pregão, na ordem
  em que a DLL entregou; o número do negócio da bolsa fica em `trade_id`.
  O horário da DLL é tratado como horário de Brasília (UTC-3) e convertido
  para UTC.
- **Correções da bolsa.** Negócio editado (`TC_IS_EDIT`) sai como
  `MarketEvent::TradeCorrection`, sem andar a sequência.
- **Lacunas.** Fila dos callbacks cheia ou queda do market data geram
  `MarketEvent::FeedGap`: o saldo de agressão deixa de ser confiável em vez de
  ficar errado em silêncio.
- **Livro.** Lido com `GetPriceGroup` depois do aviso do callback, nunca no
  meio de um lote (`Prepare`…`Flush`). Em leilão (preço teórico) o livro não é
  publicado.
- **Corretora.** `ProfitConnector` implementa `Broker`: envio (mercado,
  limite, stop-limite), alteração, cancelamento, cancelar todas, zerar,
  ordens do dia, posição e patrimônio. Tudo continua passando pelo executor
  governado (kill switch, limites, aprovação).

## Regras dos callbacks

A DLL chama os callbacks pela thread dela e o manual pede que nenhuma outra
função da DLL seja usada ali. Por isso:

- cada callback só copia os campos para uma fila limitada e retorna, sem
  esperar;
- **única exceção:** o callback de negócio chama `TranslateTrade`, porque o
  ponteiro do negócio só vale durante o callback e o manual manda traduzi-lo
  com essa função;
- detalhes de ordem (`GetOrderDetails`), livro (`GetPriceGroup`) e posição
  são lidos depois, por `ProfitConnector::pump`, fora do callback.

## Ligação com a mesa (2026-12-15)

A DLL roda num programa separado, `wt_gravar_profit`, que grava no formato de
fita da mesa. Se a DLL travar, a mesa continua. Caminho: callbacks → fila →
gravador → fita → o mesmo motor da Binance.

- **Ao vivo:** menu Arquivo, símbolo WIN ou WDO (ex.: `WINZ26`), "iniciar ao
  vivo". Grava até parar. Parar, fechar ou derrubar a mesa fecha a fita inteira.
- **Pregão passado:** menu Arquivo, "pregão passado": contrato, dia e horário
  de Brasília. Só negócios: a DLL não entrega o livro do passado, então livro,
  simulador de ordens e agente ficam sem dados. A hora de recepção gravada é a
  hora do negócio.
- **Simulada:** `WINSIM` e `WDOSIM` usam uma DLL simulada, com mercado
  inventado, sem assinatura. Só esses dois nomes, que não existem na B3: dado
  inventado nunca leva o nome de um contrato real, e o rodapé avisa.
- **Lacuna:** negócio perdido ou queda do market data encerra a gravação ali,
  com o motivo na tela. O que veio antes continua válido.
- **Leilão:** o livro fica suspenso até haver preço real de novo.
- **Correção da bolsa:** no pregão passado é aplicada; ao vivo fica gravada e
  contada (`correcoes_nao_aplicadas`), mas não muda volume nem saldo.
- `WR_B3_FONTE=mt5` volta ao gravador do MT5. `PROFIT_DLL` muda o caminho da DLL.

Medido com dados simulados (599.159 negócios, 9h30): baixar e abrir em 8 s, ir
ao fim em 8 s, 370 MB de memória no processo da mesa (antes, 1,36 GB). A fita
fica em memória como texto compacto (`wt_core::fita_texto`) e cada linha é
interpretada na hora do uso. Um pregão real pode ter mais negócios.

Conferido em 2026-12-15 sem carregar a DLL: todas as funções usadas pelo
conector existem na tabela de exportação da `ProfitDLL.dll` x64 da pasta.

## Segurança

- Modo padrão: **só dados** (`DLLInitializeMarketLogin`). Nesse modo toda
  ordem é recusada pelo próprio conector. Roteamento exige
  `ProfitMode::Routing` explícito.
- **Chave pela mesa:** menu Arquivo, "chave da ProfitDLL". Chave, usuário e
  senha vão para o Gerenciador de Credenciais do Windows, cifrados com a conta
  do usuário (`cofre.rs`). A tela só sabe se existe, nunca lê de volta; quem lê
  é o gravador, na hora do login, e só para dados. Outro programa aberto na
  mesma conta do Windows consegue ler o cofre: a proteção é contra outras
  contas e contra cópia de arquivo. O preenchimento automático da janela fica
  desligado, para não gravar em disco o que se digita.
- As variáveis de ambiente, quando as três existem, valem mais que o cofre.
- Chave de ativação, usuário, senhas e conta vêm do cofre ou de variáveis de
  ambiente e nunca vão para log, `Debug` ou banco:
  `PROFIT_ACTIVATION_KEY`, `PROFIT_USER`, `PROFIT_PASSWORD` e, só para
  roteamento, `PROFIT_ROUTING_PASSWORD`, `PROFIT_BROKER_ID`,
  `PROFIT_ACCOUNT_ID`, `PROFIT_SUBACCOUNT_ID` (opcional).
- Patrimônio: a DLL não informa. O conector usa um patrimônio de referência
  configurado mais o resultado do dia (médias de compra e venda do dia e o
  aberto marcado no último negócio). Sem patrimônio configurado, ou com
  posição aberta sem último preço, não informa nada e o executor não envia.

## Como conferir no Windows (só dados, sem ordens)

```powershell
$env:PROFIT_ACTIVATION_KEY="..."; $env:PROFIT_USER="..."; $env:PROFIT_PASSWORD="..."
cargo run -p wt-core --bin wt_profit_tape -- WDOF27 F C:\caminho\ProfitDLL.dll
```

Imprime cada negócio com agressor, agentes, tipo e saldo acumulado. Compare
alguns minutos com o Times & Trades do Profit:

1. O agressor bate com o do Profit (compra/venda agressão).
2. Os códigos dos agentes batem com os do Profit (a fita mostra o número;
   o nome da corretora fica para depois).
3. O horário convertido bate com o do Profit (a fita mostra UTC).
4. Nenhuma `LACUNA` em condição normal.
5. As estatísticas a cada minuto mostram `book_errors` e `order_errors`
   zerados.

## O que NÃO foi testado de verdade

Tudo abaixo foi escrito pelo manual e conferido só com uma DLL simulada e
com `cargo check` para Windows x64. Nada rodou contra a ProfitDLL real nem
contra conta.

- Carregar a DLL e o login (`DLLInitializeMarketLogin` e
  `DLLInitializeLogin` com os callbacks antigos nulos).
- Ligar os callbacks V2 depois do login.
- Se `TranslateTrade` devolve `NL_OK` (0) em sucesso.
- Layout dos registros no x64 (o teste confere o que calculamos, não o que a
  DLL usa).
- Leitura de `GetOrderDetails` em duas chamadas (tamanhos, depois textos).
- `EnumerateAllOrders`, `GetPositionV2` (versão 1) e o lado da posição
  (`OpenSide` 1 compra, 2 venda).
- `GetHistoryTrades`: formato das datas, aviso de fim (`TC_LAST_PACKET`),
  ordem de entrega e quantos dias para trás alcança.
- `SendOrder` versão 1, alteração, cancelamento e zeragem.
- Fuso do horário dos negócios (assumido UTC-3).
- Só x64; 32 bits não é suportado.

## Limitações

- Resultado do dia pelas médias do dia vale para day trade (posição que
  começou zerada). Posição carregada de dias anteriores precisa de outra
  fonte.
- Ordem com lado ou tipo fora do manual é ignorada (contada em
  `unparsed_orders`); a reconciliação a marca como desconhecida.
- `cancel_all` não informa quantas ordens cancelou: cada cancelamento chega
  pelo callback.
- A ligação com o MCP fica para depois do teste com a DLL real.
- Só o login de dados usa o cofre; o de roteamento continua só por ambiente.

## Testes

`cargo test -p wt-core --lib connectors::profit`: 31 testes, cobrindo
layout, cópia dos callbacks, fila cheia, agressor oficial, horário,
sequência, duplicados, correções, ligação com o motor de fluxo, livro em
lote e em leilão, modo só dados, estado do roteamento, códigos de envio e de
erro, ordem acompanhada até executar, recusa do risco da corretora com
motivo, alteração, resultado do dia, patrimônio fail-closed e envio pelo
executor governado.
