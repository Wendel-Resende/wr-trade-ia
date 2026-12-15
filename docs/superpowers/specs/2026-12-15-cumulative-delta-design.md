# TR - Cumulative Delta (candles do saldo de agressão)

Data: 2026-12-15. Ramo: `feat/mesa-cumulative-delta`, a partir de
`feat/mesa-grafico` (PR #56).

**Pergunta do operador:** dentro desta barra, até onde a compra ou a venda
agredida levou o saldo, e onde ele terminou? O Saldo Acumulado só mostra o fim.

**Decidido pelo usuário:** no Tryd são candles de delta; criar um indicador
novo, separado do Saldo Acumulado.

**Abordagens**
- Completar o Saldo Acumulado com as opções do Tryd: descartada, não dá candles.
- **Indicador novo com máxima e mínima vindas do motor (escolhida).** Elas
  dependem da ordem dos negócios e não saem dos totais da barra.

**Como fica:** `FaixaDelta` em `wt-core/indicadores_fluxo.rs`, usada pelas
velas de tempo, pelo Renko e pelo Range. A tela recebe `delta_max_sats` e
`delta_min_sats` (a partir de zero no início da barra) e o saldo acumulado em
quantidade, e monta abertura, máxima, mínima e fechamento.

**Escolhas de Claude, para conferir com o Tryd**
- Opção "acumular": na sessão (padrão) ou em cada barra.
- Só quantidade; financeiro e número de negócios ficam de fora.
- Cor pelo sentido do candle; escala própria pelas barras visíveis.
- O formato exato do Tryd não foi comparado com um print.

**Verificação:** testes do motor e da tela, e `wt-mesa conferir` (item
`cumdelta`), que refaz o caminho negócio a negócio a partir da gravação.
