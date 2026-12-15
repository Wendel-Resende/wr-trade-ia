# Alertas de fluxo (r26)

A mesa avisa quando a leitura de agressão vê algo que vale olhar. O alerta é
leitura do que já aconteceu, **não é sinal de entrada**. Não envia ordem e não
fala com corretora.

## O que gera alerta

| tipo | quando |
|---|---|
| iniciativa grande | rajada grande que resolveu com o preço seguindo |
| absorção grande | rajada grande que resolveu sem o preço seguir |
| absorção com parede | absorção grande em que o livro mostrava parede visível no preço |
| varredura grande | rajada grande que atravessou vários níveis |
| tendência confirmada | a tendência pelo fluxo passou a alta ou baixa com a janela curta confirmando |

Rajada grande e tipos seguem as regras de `docs/LEITURA-AGRESSAO.md`: o alerta
sai quando a rajada **resolve** (passado o horizonte de 5 s), nunca antes. A
tendência é avaliada no máximo uma vez por segundo de recepção e só alerta na
mudança.

## Na tela

- Painel **alertas de fluxo**, visível em todas as visões, com os 15 mais
  recentes (mais novo em cima) e caixas para ligar e desligar cada tipo.
- **Repetir após:** o mesmo tipo e lado não repetem dentro do intervalo
  (padrão 10 s); os que caem dentro aparecem como "repetidos" no contador.
- Contador no topo, em âmbar quando chegou alerta novo.
- **Som:** desligado por padrão; ligado, toca um aviso curto a cada alerta
  novo.

As regras valem para o que acontecer depois da troca e continuam ao carregar
outra sessão.

## Limites

1. A tendência descreve os últimos 300 s. No teste do dia 12/12 o preço andou
   contra ela na maior parte das vezes (depois de baixa confirmada, alta em
   66% dos quadros nos 300 s seguintes), então o alerta de tendência é um
   aviso de leitura, não de direção.
2. Absorção é hipótese.
3. Os alertas ainda não aparecem no MCP.
