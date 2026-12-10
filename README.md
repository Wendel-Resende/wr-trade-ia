# WR Trade IA

Plataforma de trading AI-first em Rust + Python. Construída para a IA local
usar: leitura irrestrita via MCP, execução sempre governada
(proposta → risco → aprovação humana → execução).

Plano de migração: vault hermes-knowledge, nota
`concepts/wr-trade-core-plano-migracao-rust.md`.

## Estrutura

- `crates/wt-core` — núcleo Rust (event bus, dados, risco, execução)
- `python/wt_research` — pesquisa, ML e backtest (Etapa 2)
- `docs/` — specs e inventários

## Etapa 0 (fundação)

```bash
cargo test        # núcleo Rust
python -m pytest  # pesquisa Python (quando houver testes)
```

## Referência

`C:\WR\wr_trade_pro_` é a plataforma atual (Next.js/Electron), mantida viva
como referência durante a migração.
