//! Identificação canônica de instrumentos.
//!
//! Porta da regra de ticker B3 da WR Trade Pro (`src/lib/b3-ticker.ts`):
//! padrão `[A-Z][A-Z0-9]{3}\d{1,2}` — aceita B3SA3 (raiz com dígito),
//! rejeita número puro. Mais a validação geral de símbolos (3–12
//! alfanuméricos), que é o que o MCP de trading da WR usava.

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InstrumentId {
    /// Ex.: "PETR4", "WDOF27", "EURUSD".
    pub ticker: String,
    /// Bolsa/mercado. Ex.: "B3", "FX". Default informacional.
    pub exchange: String,
}

impl InstrumentId {
    pub fn new(ticker: impl Into<String>, exchange: impl Into<String>) -> Self {
        Self { ticker: ticker.into(), exchange: exchange.into() }
    }
}

/// Regra canônica B3 (fonte única, portada da WR Trade Pro).
pub fn b3_ticker_ok(ticker: &str) -> bool {
    let b = ticker.as_bytes();
    if b.len() < 5 || b.len() > 6 {
        return false;
    }
    if !b[0].is_ascii_uppercase() {
        return false;
    }
    for &c in &b[1..4] {
        if !(c.is_ascii_uppercase() || c.is_ascii_digit()) {
            return false;
        }
    }
    b[4..].iter().all(|c| c.is_ascii_digit())
}

/// Símbolo geral (qualquer mercado cotado pelo conector).
pub fn general_symbol_ok(symbol: &str) -> bool {
    let len = symbol.len();
    len >= 3 && len <= 12 && symbol.chars().all(|c| c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b3_canonical() {
        assert!(b3_ticker_ok("PETR4"));
        assert!(b3_ticker_ok("B3SA3")); // raiz com dígito: o bug histórico da WR
        assert!(b3_ticker_ok("VALE3"));
        assert!(!b3_ticker_ok("12345")); // número puro
        assert!(!b3_ticker_ok("petr4")); // minúscula
        // padrão canônico aceita 1–2 dígitos finais (PETR54 passa, como na WR)
        assert!(b3_ticker_ok("PETR54"));
        assert!(!b3_ticker_ok("PET")); // curto demais
        assert!(!b3_ticker_ok("PETR444")); // longo demais
    }

    #[test]
    fn general_symbol() {
        assert!(general_symbol_ok("WDOF27"));
        assert!(general_symbol_ok("EURUSD"));
        assert!(general_symbol_ok("XAUUSD"));
        assert!(!general_symbol_ok("AB")); // curto
        assert!(!general_symbol_ok("PETR 4")); // espaço
        assert!(!general_symbol_ok("SÍMBOLO")); // não-ASCII
    }
}