//! Teste de integração AO VIVO contra o MT5 MCP (não roda no CI).
//! Requer: terminal MT5 rodando + `WR_MT5_MCP_KEY` + `WR_MT5_ENDPOINT`
//! (default http://127.0.0.1:22346/mcp).
//!
//! Rode com: cargo test --test live_mt5 -- --ignored --nocapture

use wt_core::connectors::Mt5McpConnector;
use wt_core::datasource::{CandleRequest, MarketDataSource, Period, TickRequest};
use wt_core::instruments::InstrumentId;

fn connector() -> Mt5McpConnector {
    let key = std::env::var("WR_MT5_MCP_KEY").expect("defina WR_MT5_MCP_KEY");
    let endpoint = std::env::var("WR_MT5_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:22346/mcp".into());
    Mt5McpConnector::new(&endpoint, &key).expect("endpoint/chave válidos")
}

#[tokio::test]
#[ignore = "ao vivo: exige MT5 MCP rodando"]
async fn candles_wdo_ao_vivo() {
    let c = connector();
    let req = CandleRequest {
        instrument: InstrumentId::new("WDOF27", "B3"),
        period: Period::M5,
        from: "2026-12-09T13:00:00Z".into(),
        to: "2026-12-09T15:00:00Z".into(),
        limit: None,
    };
    let candles = c.candles(&req).await.expect("candles");
    assert!(!candles.is_empty(), "esperava candles do WDOF27");
    // sanidade OHLC
    for cd in &candles {
        assert!(cd.high_micros >= cd.low_micros);
        assert!(cd.high_micros >= cd.open_micros && cd.high_micros >= cd.close_micros);
        assert!(cd.low_micros <= cd.open_micros && cd.low_micros <= cd.close_micros);
    }
    println!("OK: {} candles WDOF27 M5", candles.len());
}

#[tokio::test]
#[ignore = "ao vivo: exige MT5 MCP rodando"]
async fn ticks_pet_ao_vivo() {
    let c = connector();
    let req = TickRequest {
        instrument: InstrumentId::new("PETR4", "B3"),
        from: "2026-12-09T13:00:00Z".into(),
        to: "2026-12-09T13:05:00Z".into(),
        limit: Some(50),
    };
    let ticks = c.ticks(&req).await.expect("ticks");
    println!("OK: {} ticks PETR4 (primeiro: {:?})", ticks.len(), ticks.first().map(|t| t.time_ms));
    assert!(!ticks.is_empty());
}

#[tokio::test]
#[ignore = "ao vivo: exige MT5 MCP rodando"]
async fn book_assina_sem_falhar() {
    // DOM: assina e lê. Mercado fechado → levels vazios é sucesso (canal existe).
    let c = connector();
    let book = c.book("WDOF27").await.expect("book WDOF27");
    println!("OK: book WDOF27 depth={:?} levels={}", book.depth, book.levels.len());
}