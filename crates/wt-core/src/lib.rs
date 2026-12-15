//! wt-core — núcleo da WR Trade IA (Etapa 1: núcleo de dados).
//!
//! Princípio: dados agnósticos de fonte. O MT5 MCP é UM conector;
//! tape/DOM (ProfitDLL e outros) entram pelo mesmo trait `MarketDataSource`.
//!
//! Plano: vault hermes-knowledge, `concepts/wr-trade-core-plano-migracao-rust.md`.

pub mod events;
pub mod flow;
pub mod agressao;
pub mod executor;
pub mod governance;
pub mod instruments;
pub mod model;
pub mod orders;
pub mod backtest;
pub mod datasource;
pub mod replay_livro;
pub mod fita_mesa;
pub mod fita_texto;
pub mod ativo;
pub mod fita_b3;
pub mod grafico_range;
pub mod grafico_renko;
pub mod indicadores_fluxo;
pub mod cotacoes;
pub mod fita_abas;

#[path = "connectors/mod.rs"]
pub mod connectors;

#[path = "store/mod.rs"]
pub mod store;

/// Versão do núcleo.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn smoke_version() {
        assert!(!super::version().is_empty());
    }
}
