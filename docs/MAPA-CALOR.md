# Mapa de calor do livro (r27)

Fundo do gráfico de candles que mostra as ordens em repouso no livro ao
longo do tempo: verde para compra, vermelho para venda, mais forte onde há
mais quantidade. Só leitura; não envia ordens nem liga conta.

## Como ligar

Botão **mapa de calor** na barra da mesa (visão gráficos). Desligado por
padrão: a grade só entra no estado da tela quando ligada, porque pesa.

## De onde vem

- Toda atualização de livro que a mesa aplica de fato (snapshot ou depth
  com mudança de update id, livro válido) passa pelo mesmo
  `registrar_repouso` do r15. Dali sai uma amostra do livro inteiro, no
  máximo a cada 2 s de recepção local.
- Cada amostra soma o livro em faixas de 1 USDT, até 150 faixas de cada
  lado do topo. Guarda as 3 600 amostras mais recentes (cerca de 2 h).
- Só entram faixas que o livro local conhece por inteiro: compra a partir
  do pior nível de compra recebido, venda até o pior nível de venda. A
  faixa cortada pelo pior nível fica de fora. Vazio na tela quer dizer
  "fora do livro conhecido", não zero.
- Livro inválido ou ressincronizando: nenhuma amostra.

## Na tela

- Tempo: mesma janela das velas exibidas, pela recepção local (o eixo do
  gráfico). Cada coluna usa a última amostra dentro dela e vale até a
  próxima amostra, ou até o instante exibido. Nada do futuro entra.
- Preço: a faixa das velas e do VWAP com folga; até 60 linhas e 150
  colunas. A altura da linha é múltipla de 1 USDT e cobre a faixa.
- Intensidade pela raiz da quantidade em relação ao maior valor da grade
  de cada lado, para uma parede grande não apagar o resto.
- Zoom e deslocamento recortam a mesma grade (o recorte é feito na tela).

## Limites

- O livro local vê só a profundidade que o snapshot e os diffs trazem. Fora
  disso não há dado, e o mapa não inventa.
- Ordem que aparece e some entre duas amostras de 2 s não aparece no mapa.
  O DOM e a grade de repouso de 1 s continuam sendo a leitura fina.
- O mapa não fica no relatório `verificar` nem no MCP por enquanto.
- Parede no mapa não é previsão: pode ser cancelada a qualquer momento.
