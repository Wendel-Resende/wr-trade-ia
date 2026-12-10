//! Tipos de dados de mercado — agnósticos de fonte.
//!
//! Preços em micros (i64, escala 1e6): determinístico, sem float em
//! cálculo, mesmo espírito do `BigInt + scalePow` da WR Trade Pro.
//! 6 casas cobrem qualquer ponto do mercado B3 (mín. 0.000001).

use serde::{Deserialize, Serialize};

pub const PRICE_SCALE: i64 = 1_000_000;

/// Converte Decimal-like (f64 da fonte) para micros, com arredondamento.
pub fn to_micros(value: f64) -> i64 {
    (value * PRICE_SCALE as f64).round() as i64
}

/// Converte micros de volta para f64 (apresentação only; cálculo usa i64).
pub fn from_micros(micros: i64) -> f64 {
    micros as f64 / PRICE_SCALE as f64
}

/// Candle OHLCV. `time` em UTC (ISO 8601, segundos).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candle {
    pub time: String,
    pub open_micros: i64,
    pub high_micros: i64,
    pub low_micros: i64,
    pub close_micros: i64,
    pub tick_volume: i64,
    pub volume: i64,
    pub spread: Option<i64>,
}

/// Tick (book atualizado). time_ms em milissegundos UTC.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tick {
    pub time_ms: i64,
    pub bid_micros: Option<i64>,
    pub ask_micros: Option<i64>,
    pub last_micros: Option<i64>,
    pub volume: Option<i64>,
}

/// Lado do book.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BookSide {
    Bid,
    Ask,
}

/// Nível do livro de ofertas (tape/DOM — ferramenta prioritária do usuário).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookLevel {
    pub price_micros: i64,
    pub quantity: i64,
    pub side: BookSide,
}

/// Snapshot do livro de ofertas.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookSnapshot {
    pub symbol: String,
    pub depth: Option<i64>,
    pub levels: Vec<BookLevel>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_scale_roundtrip() {
        assert_eq!(to_micros(5699.5), 5_699_500_000);
        assert_eq!(to_micros(0.01), 10_000);
        assert_eq!(from_micros(5_699_500_000), 5699.5);
        // 3 casas do WDO e 2 das ações cabem sem perda
        assert_eq!(to_micros(5699.501), 5_699_501_000);
    }
}