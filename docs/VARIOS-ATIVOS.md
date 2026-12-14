# Vários ativos na mesa (r34)

A mesa, o replay, o backtest de fluxo, os alertas e as ordens simuladas
leem qualquer mercado à vista da Binance, não só BTCUSDT. O ativo vem da
gravação: símbolo, moeda base, cotação e **passo de preço** (o menor
avanço de preço permitido no ativo). Sem passo gravado, a sessão de outro
ativo é bloqueada com o motivo; nunca se chuta o passo.

## Gravar outro ativo

```powershell
python scripts/binance_livro_capture.py --seconds 100 --simbolo ETHUSDT
```

Antes da coleta, o capturador lê a lista pública de ativos da Binance
(`exchangeInfo`, sem conta) e grava `ativo.json` e os campos `tick`, `base`
e `cotacao` em `captura.json`. Símbolo inexistente, fora de negociação ou
sem rede: a coleta não começa e `captura.json` traz a falha. BTCUSDT sem
rede para a lista segue com o passo conhecido de 0,01.

Gravações antigas de BTCUSDT continuam valendo sem mudança.

## Ao vivo

- Na mesa: a caixa de símbolo ao lado de **parar ao vivo** vale no próximo
  iniciar (ex.: `SOLUSDT`).
- Linha de comando: `wt-mesa --ao-vivo --simbolo ETHUSDT`.

A fita ao vivo só começa a ser lida depois que o `ativo.json` da captura
aparece. Se a captura terminar sem ele, a mesa mostra o bloqueio com o
motivo e não exibe nada como atual.

## O que muda por ativo

| Parte | Como se ajusta |
|---|---|
| Livro e negócios | preço validado na grade do passo do ativo |
| Leitura de agressão | os limiares de movimento (rajada, tendência) em passos são reescalados pelo preço de referência da sessão (primeiro negócio), para valerem o mesmo deslocamento relativo que no BTC a 90 mil; BTCUSDT fica igual |
| Super DOM | agrupamento em passos do ativo (1, 10, 100, 1000 passos) |
| Mapa de calor | faixa de 100 passos de preço |
| Perfil de volume | faixa de 5 passos |
| Ordens simuladas | limites padrão: 1 e 2 unidades da base; em ativo cotado em dólar, a quantidade que vale o mesmo que 1 BTC a 90 mil (arredondada para baixo). Teto: 100 vezes o limite padrão por ordem. Trocar de ativo volta aos limites padrão dele |
| Tela | casas de preço pelo passo; nomes da base e da cotação em todos os rótulos |

O preço de referência é só uma escala para os limiares. Não é previsão,
alvo nem recomendação.

## Limites

- Quantidades seguem em 1e-8 da base (como o satoshi), o que cobre o passo
  de quantidade dos mercados à vista da Binance.
- Uma sessão é sempre de um ativo só; sessões e ativos não se misturam.
- Leitura pública apenas: sem conta, sem ordens reais.

## B3 (WIN e WDO)

Minicontratos da B3 entram pelo MT5 do PC, só com o agressor oficial das
flags do tick. Quantidade em contratos inteiros e resultado em reais. Veja
[B3-MT5.md](B3-MT5.md).
