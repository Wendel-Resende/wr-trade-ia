# WR Trade IA | Motor de fluxo em replay

12/12/2026 · primeira versão offline · base 905f03a

A tela de demonstração mostra os cálculos do Rust em instantes passados do replay. Ela não acessa a bolsa, a DLL, a conta ou o executor. O painel instalado de governança permanece separado, inclusive a estimativa que ele faz a partir das velas.

Tipos de agressão (iniciativa, absorvida, varredura) e sinal de tendência sobre este motor: [Leitura de agressão](LEITURA-AGRESSAO.md).

## Reproduzir

Na raiz do projeto, com Rust, Python 3 e dependências já disponíveis, execute em PowerShell.

```powershell
$env:CARGO_PROFILE_DEV_DEBUG='0'
cargo test --locked --offline -p wt-core
cargo build --locked --offline -p wt-core --bin wt_flow
python -B scripts/flow_demo.py
```

Abra `data/fluxo/Replay-WR.html`. A pasta também guarda as duas fitas e todas as saídas do Rust. Para comparar o mesmo saldo com três reações de preço, selecione WIN e os atalhos de 07:00, 08:00 e 09:00. No último instante, alterne entre um e cinco minutos. As duas leituras descrevem intervalos diferentes. Os tempos são relativos ao início do exemplo.

O Python gera negócios artificiais, chama o executável duas vezes por ativo, compara as saídas byte a byte, confere volumes por lado e preço, saldos, deslocamentos disponíveis e os casos de falha. O navegador exibe os quadros já calculados. Não há previsão, envio de ordem ou comprovação de rentabilidade.

## Integrar outra fonte

- Instanciar um `wt_core::flow::Engine` por fonte, contrato completo e sessão. Usar `MarketEvent::Trade` apenas para execuções regulares validadas. Uma fotografia do livro, uma cotação ou uma vela não identificam um agressor. Se o negócio é conhecido mas o lado é incerto, usar `unknown`.
- A entrada de `wt_flow` é JSONL UTF-8, um objeto por linha. A primeira linha contém a identidade e os parâmetros. As próximas são negócios ou instantes de avaliação. Terminar com um instante de avaliação. Exemplo mínimo sintético que ainda não completa as janelas

```jsonl
{"stream":{"symbol":"WIN","source":"simulator","session":"teste"},"rules":{"tick_micros":5000000,"max_age_ms":5000,"min_coverage_pct":90,"dominance_pct":60,"min_move_ticks":2}}
{"stream":{"symbol":"WIN","source":"simulator","session":"teste"},"seq":1,"trade_id":"a1","time_ms":1000,"received_ms":1001,"price_micros":130000000000,"quantity":2,"aggressor":"buy"}
{"as_of_ms":1001}
```

```powershell
Get-Content -Encoding utf8 data/fluxo/WIN.jsonl | .\target\debug\wt_flow.exe
```

- Preço inteiro em milionésimos de ponto conforme o modelo da WR. Quantidade em contratos. Tempos UTC em milissegundos em ordem não decrescente, com recebimento a partir da execução. Normalizar relógios antes de importar. O lado é `buy`, `sell` ou `unknown`. A sequência deve ser contínua por fluxo, com garantia verificável do adaptador. Não presumir que o número de negócio do provedor é uma sequência sem lacunas. Não renumerar para esconder perdas. Não agrupar execuções por coincidência de horário.
- Reenvio do mesmo ID e conteúdo, com eventual mudança de hora de chegada, não soma volume nem renova o último negócio. ID conflitante, ordem inválida, lacuna, origem incompatível ou negociação inválida travam o motor. Em perda de mensagens do barramento ou desconexão chamar `disconnect()` e reconstruir de histórico íntegro. Se o programa sair com erro, descartar a saída parcial. O controle de sequência não detecta perdas anteriores ao primeiro evento.
- Cada quadro usa apenas os negócios já recebidos. Intervalo aberto à esquerda e fechado à direita. O último preço até o início serve de base. Volume total inclui desconhecidos. O saldo exclui desconhecidos e fica ausente sem volume identificado. O acumulado considera toda a fita recebida, não necessariamente o pregão completo. `by_price` usa chaves em milionésimos. Em pausa, baixa cobertura ou aquecimento, respeitar `reading` antes de exibir uma direção. Valores parciais servem para auditoria.
- Hipóteses da demonstração: janelas de 15, 60 e 300 segundos, cobertura mínima de 90%, predominância a partir de 60% do volume identificado e movimento de pelo menos dois passos. Cinco segundos sem negócio suspendem a leitura por precaução. Isso não prova desconexão. O parâmetro deve ser revisto por ativo. Não interpretar pressão sem avanço como absorção comprovada.

## Limites e próximo teste

1. A WR original tem 45 linhas de cotações WDOF27 nos três lotes verificados, todas com volume zero. Não há fita real identificada de WIN nas amostras encontradas. As repetições de cotação não provam negócios duplicados.
2. Obter fita autorizada de um vencimento de WIN com IDs, data e hora, lado, quantidade e preço. Confirmar continuidade e regras de correção, leilão e negócio direto. Esta versão não trata cancelamentos de negócios, edições ou leilões. Interromper e reconstruir ao detectar correção. Não alimentar com lotes incompletos.
3. Reconciliar uma sessão com a aba de negócios individuais do Tryd no mesmo intervalo e com os mesmos filtros. Conferir quantidade, preço, cobertura de agressor e agrupamento separadamente. Nenhum agrupamento de ordem original foi inferido.
4. Antes do uso contínuo, medir memória, latência e perda sob carga. O índice de IDs cresce com a sessão. O histórico das janelas guarda dez minutos e um preço-base. A cada consulta o motor percorre a faixa e agrupa o perfil por preço. Avaliar agregação incremental conforme medição. Não há integração ao vivo nesta etapa.

Referências locais consultadas: WR Trade Pro X, `src/application/marketdata-core/microstructure.ts`; NautilusTrader, `crates/model/src/data/trade.rs`; exemplo de campos do Data Downloader, `profitdll/Exemplo Python/profitTypes.py`. Não foi usado código interno do Tryd.
