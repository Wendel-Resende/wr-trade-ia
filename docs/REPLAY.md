# Replay de mercado (r32)

A mesa reproduz uma sessão gravada (`fita-raw.jsonl` + `captura.json`) na
ordem em que as linhas foram recebidas. Tudo o que a tela mostra (livro, fita,
candles, agressão, alertas, mapa de calor, Super DOM) é refeito linha a linha,
sem dado do futuro.

## Controles

- **carregar sessão:** abre a pasta da gravação e começa a tocar.
- **pausar / retomar / passo:** o passo avança uma linha e pausa.
- **velocidade:** 1× (tempo real), 5×, 10×, 50× e 100×.
- **linha do tempo (r32):** arraste para escolher um instante da gravação, ou
  use −1 min e +1 min. A mesa vai até ali e fica pausada. Ao retomar, segue do
  instante escolhido na velocidade escolhida.

## Como "ir para" funciona

- **Para frente:** processa as linhas até a última com horário de recepção no
  instante escolhido, de uma vez.
- **Para trás:** refaz a sessão do começo até o instante. Dá o mesmo
  resultado que tocar até ali (testado), só que mais rápido.
- Instante antes do início ou depois do fim da gravação fica preso no início
  ou no fim.
- Período dos candles, agrupamento do DOM, mapa de calor, velocidade,
  indicadores e regras de alerta ficam como estavam. Recorte e seleção do
  gráfico voltam ao padrão quando a sessão é refeita.
- Em sessão muito longa, voltar no tempo pode levar alguns segundos, porque
  tudo é refeito.
- Não existe na leitura ao vivo: lá a linha do tempo some.
