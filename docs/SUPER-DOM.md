# Super DOM com fluxo (r25)

Visão **DOM** da mesa: uma escada de preços com o livro, a agressão recente e as
rajadas, tudo no instante exibido. A leitura não envia nada. Desde a r33 o
painel abaixo da escada propõe ordens **simuladas**, com aprovação na tela
(veja [ORDENS-SIMULADAS.md](ORDENS-SIMULADAS.md)); não existe caminho para
corretora.

## Colunas

| coluna | o que mostra |
|---|---|
| Δ compra 10 s | repouso de compra agora menos o repouso guardado há 10 s |
| repouso compra | soma das ordens de compra em repouso na faixa, agora |
| venda agrediu 60 s | volume de venda agressora (que bate nas compras) nos últimos 60 s |
| preço | início da faixa; verde = melhor compra, vermelho = melhor venda, contorno âmbar = último negócio |
| compra agrediu 60 s | volume de compra agressora (que bate nas vendas) nos últimos 60 s |
| repouso venda | soma das ordens de venda em repouso na faixa, agora |
| Δ venda 10 s | repouso de venda agora menos o de 10 s atrás |
| rajadas 60 s | ▲▼ iniciativa, ○ absorvida, ◎ absorvida com parede no livro, ◆ varredura, VWAP e volume de lado desconhecido (`?`) |

O agrupamento por linha é escolhido na tela: 0,01, 0,10, 1 ou 10 USDT (padrão
1 USDT, porque o BTC anda dólares por minuto e uma escada de centavos sai da
tela). São 15 linhas acima e 15 abaixo do meio entre a melhor compra e a melhor
venda. Sem livro válido, a escada se centra no último negócio.

## Regras

- **Horário:** recepção local, o mesmo relógio dos candles e do repouso.
  Nenhum dado depois do instante exibido entra.
- **Agredido:** negócios contados com recepção em `(agora − 60 s, agora]`.
  Reenvio exato fica de fora. Lado desconhecido aparece separado e fica fora
  do saldo.
- **Repouso desconhecido não é zero.** O livro local só vê até o pior nível
  recebido. Uma faixa que passa desse nível aparece como `·`. Acima da melhor
  compra não há compra (zero conhecido), e o mesmo para a venda abaixo da
  melhor venda.
- **Δ 10 s:** compara com o último estado do livro guardado com recepção até
  `agora − 10 s`. A mesa guarda 60 níveis de cada lado por segundo, então
  longe do topo o Δ fica `·`. Δ negativo num nível que não foi agredido sugere
  ordem cancelada; Δ positivo, ordem nova. É leitura do livro, não intenção
  de quem pôs a ordem.
- **Marcas:** rajadas já resolvidas (passado o horizonte de 5 s), com recepção
  nos últimos 60 s, contadas na faixa do preço final. Absorção é hipótese.

## Centralização, colunas e destaque por lote (r60)

- **Centralizar:** `sempre` (a escada segue o meio do livro a cada
  atualização, como antes), `nunca` (fica parada onde está) ou `a cada N s`
  (volta ao preço quando passam N segundos do instante exibido; de 1 a 600).
  No replay, voltar no tempo recentraliza. O botão **centralizar** leva a
  escada ao preço na hora. Fora do modo `sempre`, a roda do mouse rola a
  escada uma linha por vez. Quando o preço sai da escada parada, aparece
  "↑ preço acima da escada" ou "↓ preço abaixo da escada".
- **Colunas:** o botão **colunas** liga e desliga cada coluna; o preço fica
  sempre. O clique para propor ordem simulada precisa das colunas de repouso.
- **Destaque por lote:** regra (maior/igual, maior, igual, menor/igual, menor
  ou desligado), lote em unidades do ativo (padrão ≥ 10) e cor (padrão
  amarelo). Vale para o repouso; marque **agressão** para destacar também o
  agredido em 60 s. Nível vazio não é destacado pelas regras "menor".
- As opções ficam guardadas neste computador (`wt-mesa.dom-opcoes`). O
  agente lê as opções da tela em `desk.snapshot` (`super_dom`). O estado do
  Super DOM traz `centro_micros`, `topo_micros`, `fundo_micros` e
  `centralizar` (modo, segundos, centro natural e se o preço está dentro,
  acima ou abaixo da escada).
- Comando da mesa: `mesa_dom_centro {modo, segundos, acao: "centralizar" |
  "rolar", linhas}`. Só mexe na visão; não envia nada.

## Limites

1. Livro e negócios chegam por canais separados da bolsa; a ordem entre eles
   é a da recepção local.
2. Spoofing (ordem que some antes de ser agredida) aparece como Δ negativo,
   mas a escada não distingue cancelamento de modificação.
3. Na B3 a regra de agressor e o livro vêm de outra fonte (ProfitDLL ou MT5) e
   precisam de conferência própria antes de usar esta visão lá.
