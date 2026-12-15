# Exportar em CSV (r49)

O botão **exportar CSV** da barra de cima grava o que a mesa já processou, para análise fora da plataforma. Funciona no replay e no ao vivo.

## O que sai

Os arquivos vão para `<pasta da sessão>/exportacoes/AAAAMMDD-HHMMSS-mmm/` (horário UTC do clique). Uma segunda exportação nunca sobrescreve a anterior.

| Arquivo | Uma linha por | Colunas |
|---|---|---|
| `negocios.csv` | negócio processado | linha da fita, recepção (ms e UTC), execução na bolsa (ms), preço, quantidade, agressor (`buy`, `sell`, `unknown`), `conta`, saldo acumulado de compra, venda e líquido |
| `velas.csv` | vela do período escolhido na tela (1, 5, 15 ou 60 s) | início (ms e UTC), abertura, máxima, mínima, fechamento, volume, compra, venda, desconhecido, saldo, saldo acumulado da sessão, negócios |
| `volume_preco.csv` | preço com negócio | preço, volume, compra, venda, desconhecido, saldo |

Regras, as mesmas da tela:

- Só o que já foi processado até o instante da mesa. Nada adiante na fita.
- Agressor desconhecido entra no volume e fica fora do saldo.
- `conta = 0` marca um reenvio exato do mesmo negócio: fica na fita e fora do saldo e das métricas.
- Preço e quantidade saem em decimal e também como inteiros (`preco_micros`, `qtd_sats`, `saldo_liquido_sats`), para a conta não depender de arredondamento.
- Separador vírgula, ponto decimal, horários em UTC.

## Ler no Python

```python
import pandas as pd

pasta = r"D:\WR Trade IA\gravacoes\minha-sessao\exportacoes\20261214-011100-000"
neg = pd.read_csv(f"{pasta}\\negocios.csv", parse_dates=["recep_utc"])
velas = pd.read_csv(f"{pasta}\\velas.csv", parse_dates=["ini_utc"])

# saldo por minuto, só negócios que contam e com agressor conhecido
neg = neg[(neg.conta == 1) & (neg.agressor != "unknown")]
neg["lado"] = neg.agressor.map({"buy": 1, "sell": -1})
por_min = (neg.qtd * neg.lado).groupby(neg.recep_utc.dt.floor("min")).sum()
```

A exportação não manda nada para fora do computador e não muda a sessão.
