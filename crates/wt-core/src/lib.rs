//! wt-core — núcleo da WR Trade IA.
//!
//! Etapa 1 do plano (vault: wr-trade-core-plano-migracao-rust):
//! event bus, catálogo de instrumentos, ingestão MT5 MCP,
//! gravação Parquet + SQLite versionado.

/// Versão do núcleo (smoke test da Etapa 0).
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
