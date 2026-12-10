//! Trait de fonte de dados — a fundação agnóstica da plataforma.
//!
//! MT5 MCP é o primeiro conector; ProfitDLL (fita/DOM), Yahoo (histórico)
//! e futuros conectores implementam o mesmo trait. Nada no núcleo
//! conhece um fornecedor específico.

use async_trait::async_trait;

use crate::instruments::InstrumentId;
use crate::model::{BookSnapshot, Candle, Tick};

/// Período de candle (nomes idênticos ao MCP do MT5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    M1, M5, M15, M30, H1, H4, D1, W1, MN1,
}

impl Period {
    pub fn as_str(&self) -> &'static str {
        match self {
            Period::M1 => "M1",
            Period::M5 => "M5",
            Period::M15 => "M15",
            Period::M30 => "M30",
            Period::H1 => "H1",
            Period::H4 => "H4",
            Period::D1 => "D1",
            Period::W1 => "W1",
            Period::MN1 => "MN1",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CandleRequest {
    pub instrument: InstrumentId,
    pub period: Period,
    /// ISO 8601 UTC, incluso ("2026-12-09T13:00:00Z").
    pub from: String,
    /// ISO 8601 UTC, exclusivo.
    pub to: String,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct TickRequest {
    pub instrument: InstrumentId,
    pub from: String,
    pub to: String,
    pub limit: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("transporte: {0}")]
    Transport(String),
    #[error("protocolo: {0}")]
    Protocol(String),
    #[error("resposta inesperada: {0}")]
    Parse(String),
    #[error("símbolo não encontrado na fonte: {0}")]
    NotFound(String),
}

/// Contrato único de fonte de mercado.
#[async_trait]
pub trait MarketDataSource: Send + Sync {
    /// Identificador estável da fonte ("mt5-mcp", "profit-dll", "yahoo").
    fn kind(&self) -> &'static str;

    async fn candles(&self, req: &CandleRequest) -> Result<Vec<Candle>, SourceError>;

    async fn ticks(&self, req: &TickRequest) -> Result<Vec<Tick>, SourceError>;

    /// Livro de ofertas. Conector sem DOM responde `Err(SourceError::Protocol)`.
    async fn book(&self, _symbol: &str) -> Result<BookSnapshot, SourceError> {
        Err(SourceError::Protocol("fonte sem livro de ofertas".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn period_names_match_mt5() {
        // Espelho do enum do MCP do MT5 (build 6230, dez/2026)
        assert_eq!(Period::M5.as_str(), "M5");
        assert_eq!(Period::MN1.as_str(), "MN1");
    }
}