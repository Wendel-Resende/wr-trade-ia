# Ordens simuladas no Super DOM (r33)

O painel **Ordens simuladas** fica embaixo do Super DOM (visões **DOM** e
**Operação**). Ele treina a operação pelo DOM com o mesmo livro e a mesma fita
que a tela mostra, no replay ou na leitura pública ao vivo.

**Nada sai daqui.** Não existe corretora, conta, chave nem envio real. A única
"corretora" é o simulador do wt-core (`SimBroker`), dentro da própria mesa.

## Fluxo

1. **Proposta.** Marque *propor clicando no DOM*, escolha a quantidade e o tipo
   (limite ou stop) e clique:
   - na coluna **repouso compra** para propor uma compra naquele preço;
   - na coluna **repouso venda** para propor uma venda naquele preço.

   Os botões *propor compra a mercado*, *propor venda a mercado* e
   *propor zerar* também criam propostas.
2. **Aprovação.** A proposta aparece na tabela com fundo âmbar e os botões
   **aprovar** e **recusar**. Uma proposta parada não executa nada, mesmo com a
   fita andando.
3. **Simulador.** Só depois de aprovada a ordem vai ao simulador. Ela aparece
   na tabela de ordens (com **cancelar** enquanto aberta) e marcada no preço do
   DOM (`C 0.2` em verde, `V 0.2` em vermelho).

Com o DOM agrupado (0,10, 1,00 ou 10,00 USDT por linha), o preço proposto é o
de baixo da linha.

## Limites

- quantidade máxima por ordem (padrão 1 BTC);
- posição máxima em módulo, contando as ordens abertas como se executassem
  (padrão 2 BTC).

Os limites são conferidos na proposta e de novo na aprovação, com o estado
daquele instante. Uma proposta que passaria dos limites na aprovação fica como
*barrada pelos limites*. *Propor zerar* não é barrado pelo limite por ordem
porque só reduz a posição. Os limites aceitam de 0,00000001 a 100 BTC.

## Como o simulador executa

- 5 ms de latência para ordem e cancelamento;
- mercado consome o livro do lado oposto nível a nível, até 200 níveis; o que
  faltar é cancelado (nada é inventado além do livro gravado);
- limite que já cruza consome o livro até o preço e o resto descansa;
- limite descansando entra no **fim da fila** com a quantidade que já estava no
  preço. A fila só anda com agressão do outro lado no nosso preço; agressor
  desconhecido não anda a fila. Negócio que atravessa o preço executa tudo;
- stop dispara pelo último negócio e vira limite no próprio preço;
- livro inválido (lacuna ou ressincronização): nada executa contra ele.

## Resultado

Em USDT, sem custos: posição, preço médio, resultado aberto (marcado no meio do
melhor preço de compra e venda, ou no último negócio sem livro), realizado e
total. A tabela de execuções diz se a ordem **agrediu** (tomou liquidez) ou
executou **passiva** na fila.

## O que zera

Voltar no tempo na linha do tempo, trocar de sessão ou reiniciar a leitura ao
vivo zera as ordens simuladas: o simulador não desfaz execuções, então recomeça
do zero. Os limites ficam.

## Comandos (Tauri)

| comando | argumentos |
|---|---|
| `mesa_ordem_propor` | `pedido: {lado: "compra"\|"venda", qtd_sats, tipo: "limite"\|"mercado"\|"stop", preco_micros}` |
| `mesa_ordem_aprovar` | `id` |
| `mesa_ordem_recusar` | `id` |
| `mesa_ordem_cancelar` | `ordem` (`null` cancela todas) |
| `mesa_ordem_zerar` | — (cria uma proposta) |
| `mesa_ordem_limites` | `limites: {max_ordem_sats, max_posicao_sats}` |

O estado vai em `ordens_sim` de `mesa_estado`. Não há comando de aprovação no
MCP: a IA local não aprova ordem, nem simulada.

## Atalhos de teclado (r44)

Na boleta do Super DOM, a caixa **atalhos C/V/Z/Esc** liga os atalhos
(desligados por padrão). Com o Super DOM na tela e fora de um campo de
texto:

| Tecla | Ação |
|---|---|
| C | propõe compra a mercado com a quantidade da boleta |
| V | propõe venda a mercado |
| Z | propõe zerar a posição |
| Esc | cancela todas as ordens abertas no simulador |

Os atalhos só **propõem**: a aprovação continua sendo o clique em aprovar.
Ctrl, Alt e tecla presa não disparam nada. Tudo continua só no simulador.

## Simulador no gráfico (r52)

Com **simulador no gráfico** marcado (padrão, na linha de desenhos dos candles), o gráfico de candles mostra:

- **Posição:** linha cheia no preço médio, verde comprado e vermelha vendido, com a quantidade.
- **Ordens abertas:** linhas pontilhadas no preço de cada ordem limite ou stop ainda ativa, com lado e quantidade restante.
- **Execuções:** triângulos vazados no instante e no preço de cada execução (para cima compra, para baixo venda); passe o mouse para ver os detalhes.

Tudo tem o prefixo SIM. Nada disso sai da mesa: é o mesmo simulador do DOM, sem corretora e sem conta. Desmarque a caixa para esconder.

## Propostas do agente de IA (r61)

Pedidos da IA local pelo MCP (`sim.order`) entram nesta mesma tabela como
propostas marcadas **IA**; passe o mouse na marca para ver o motivo. Você
aprova ou recusa como qualquer outra. No modo *sozinho com limites* as
ordens do agente vão direto ao simulador. Detalhe:
`docs/AGENTE-SIMULADOR.md`.

