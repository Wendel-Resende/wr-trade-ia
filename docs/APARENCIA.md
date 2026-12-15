# Aparência da mesa (r62)

A tela segue o estilo escuro das plataformas de referência (só o
comportamento e o visual foram estudados; o código é nosso).

## O padrão

- **Cores:** grades `#191919`, gráfico `#313131`, menu e barras `#3D3D3D`,
  barra de título das janelas `#333333`.
- **Barra de ferramentas:** ativo da sessão e botões que abrem Gráfico, DOM,
  Livro, Times & Trades, Monitor, Volume por preço e Agente de IA (ou vão para
  a tela onde a janela já está). Logo abaixo, **Desktops:** com as telas.
- **Janelas:** a barra de título mostra o nome da janela e o ativo com a
  variação desde o primeiro negócio da sessão (ex.: `BTCUSDT +0,38%`). Monitor
  de cotações, regras de coloração, Pivot e Agente de IA não levam o ativo.
  Com dois ou mais painéis na mesma janela, as abas de visão ficam **embaixo**.
  Arraste a janela pela barra de título; para juntar um painel, arraste a aba
  até a barra de título ou até a faixa de abas de outra janela.
- **Times & Trades:** a linha inteira na cor do agressor: compra azul
  (`#074C91`), venda vermelha (`#890303`), desconhecido cinza (`#626262`).
  Negócio grande ganha borda âmbar.
- **Super DOM:** preço acima do último em vermelho, abaixo em azul, último em
  laranja; barras de compra azuis e de venda vermelhas.
- **Gráfico:** velas azuis (alta) e vermelhas (baixa), ativo e período em
  marca d'água e, no topo, abertura, máxima, mínima e fechamento da última
  vela exibida.
- **Barra de status** (rodapé): de onde vêm os dados (*replay da gravação* ou
  *dados públicos da Binance ao vivo*) sempre com *sem conexão com corretora*,
  data e hora do mercado (UTC), desktop, quantas janelas (e soltas), o modo do
  agente de IA e avisos (pausado, fim da gravação). Passe o mouse no primeiro
  item para ler a nota sobre os dados.

## Menu Aparência

| Opção | Padrão | Outras |
|---|---|---|
| tema | escuro | clássico (o visual anterior) |
| compra e venda | azul e vermelho | verde e vermelho |
| abas das janelas | embaixo | em cima |
| fita com a linha inteira colorida | ligado | desligado (só a palavra do agressor colorida) |
| ativo e período no fundo do gráfico | ligado | desligado |

Fica guardado neste computador (`wt-mesa.aparencia`) e vale também nas janelas
soltas. Só muda a aparência: leitura, ordens simuladas e o agente não mudam.
Ganho e perda (resultado, variação) continuam em verde e vermelho.
