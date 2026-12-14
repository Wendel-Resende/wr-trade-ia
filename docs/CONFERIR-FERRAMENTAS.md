# Conferência das ferramentas numa gravação (r63)

`wt-mesa conferir` passa uma gravação inteira pelo mesmo caminho do replay da
tela e confere cada ferramenta contra uma recontagem feita à parte, direto das
linhas brutas da fita (preço, quantidade e a marca `m` da Binance, que diz
quem agrediu). Serve para testar a plataforma toda com dados públicos da
Binance, sem precisar da ProfitDLL.

```powershell
cargo build --release -p wt-mesa
.\target\release\wt-mesa.exe conferir --pasta data\binance\livro-AAAAMMDDTHHMMSSZ --relatorio conferencia.json
```

- `--pasta`: a pasta da gravação (`fita-raw.jsonl` e `captura.json`).
- `--pontos N`: em quantos pontos da gravação as ferramentas são conferidas
  (padrão 20, distribuídos do começo ao fim).
- `--relatorio arquivo.json`: grava o resultado completo em JSON.

O resumo sai na tela em texto. O código de saída é 0 quando tudo passa e 1
quando alguma conferência falha (a tela diz qual e mostra a primeira falha).

## O que é conferido

Em cada ponto da gravação:

| Ferramenta | Confere |
|---|---|
| Saldo de agressão | compra, venda e saldo iguais à recontagem |
| Fita (Times & Trades) | saldo acumulado da última linha e número de negócios |
| Agressor desconhecido | entra no volume e fica fora do saldo |
| Resumo da sessão | abertura, máxima, mínima, último e volume |
| VWAP | soma preço × quantidade sobre a quantidade |
| Negócios contados | reenvio da mesma mensagem conta uma vez |
| Candles | 1 s, 5 s, 1 min e 5 min: volume, compra, venda e número de negócios de cada vela; abertura, máxima, mínima e fechamento coerentes |
| Volume por preço | cada nível de preço |
| Footprint | totais da sessão, de cada vela e de cada célula |
| Fita em abas | Compradores, Vendedores, Saldo e Ordem Original somam o mesmo que a fita |
| Super DOM | executado na janela de 60 s, escada em ordem, último negócio |
| Livro de ofertas | livro marcado válido nunca aparece cruzado |
| Tipos de agressão | rajadas nunca passam do volume do lado; marcas nunca no futuro |
| Tendência | sempre com estado e rótulo |
| Alertas | só depois do fato, sem repetição |
| Gráfico de range | soma das velas igual ao total; cada vela dentro da faixa |
| Mapa de calor | preenchido depois do primeiro livro aplicado |

Uma vez, no meio da gravação:

- **Simulador de ordens:** ordem a mercado aprovada executa num preço que a
  fita teve; ordem limitada longe do preço fica aberta sem executar e é
  cancelada; resultado total = realizado + aberto.
- **Agente de IA (simulado):** no modo aprovação o pedido vira proposta na
  tela; ligado "sozinho com limites", envia dentro dos limites e recusa acima
  do tamanho, acima do número de ordens no período, sem motivo, com outro
  ativo e pedido repetido; a parada geral desliga o modo. No fim da gravação o
  modo não liga (sem dados).

No fim:

- **Leitor da fita:** cada negócio da mesa igual ao lido da linha bruta.
- **Exportar CSV:** uma linha por negócio e uma por vela.
- **Backtest:** roda na mesma gravação sem erro.

## Dados da gravação

O relatório também mostra, sem ser falha: período, negócios contados,
reenvios, compra, venda e desconhecido, saldo de agressão, negócios faltando
na captura (buracos no número do negócio da Binance), eventos do livro, quantos
ficaram sem livro utilizável e quantos cruzados, alertas e velas de range.

## Regras

- Só lê a gravação: nada é gravado na pasta da sessão. A fila do agente usa uma
  pasta temporária que é apagada no fim.
- Nenhuma ordem sai do simulador; não há conexão com corretora.
- É conferência do que a mesa mostra; não é previsão nem recomendação.

## Livro cruzado (r63)

Quando a melhor compra passa da melhor venda, o livro técnico pode seguir
válido, mas a profundidade não serve. Desde a r63 esse livro não entra na
escada do Super DOM, no simulador, no agente, no repouso, no mapa de calor nem
no backtest (vira "livro inválido: cruzado"), como já acontecia no estado
exibido do quadro.
