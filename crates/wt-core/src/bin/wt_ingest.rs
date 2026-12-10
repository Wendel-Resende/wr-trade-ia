//! wt-ingest — CLI da Etapa 1: ingere candles/ticks de uma fonte
//! (hoje: MT5 MCP) para o data lake Parquet + SQLite de proveniência.
//!
//! Uso:
//!   wt-ingest --symbol WDOF27 --period M5 --from 2026-12-09T13:00:00Z \
//!             --to 2026-12-09T14:00:00Z [--endpoint http://127.0.0.1:22346/mcp]
//!
//! A chave vem de WR_MT5_MCP_KEY (nunca em argv, nunca logada).

use std::path::PathBuf;

use wt_core::connectors::Mt5McpConnector;
use wt_core::datasource::{CandleRequest, MarketDataSource, Period};
use wt_core::instruments::InstrumentId;
use wt_core::store::{ParquetStore, SqliteStore};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str, default: &str| -> String {
        args.windows(2)
            .find(|w| w[0] == format!("--{name}"))
            .map(|w| w[1].clone())
            .unwrap_or_else(|| default.to_string())
    };

    let symbol = arg("symbol", "");
    if symbol.is_empty() {
        eprintln!("uso: wt-ingest --symbol <TICKER> [--period M5] [--from ISO] [--to ISO] [--endpoint URL] [--out DIR]");
        std::process::exit(2);
    }
    let period_str = arg("period", "M5");
    let period = match period_str.as_str() {
        "M1" => Period::M1, "M5" => Period::M5, "M15" => Period::M15, "M30" => Period::M30,
        "H1" => Period::H1, "H4" => Period::H4, "D1" => Period::D1, "W1" => Period::W1,
        "MN1" => Period::MN1,
        other => { eprintln!("período inválido: {other}"); std::process::exit(2); }
    };
    let from = arg("from", "");
    let to = arg("to", "");
    if from.is_empty() || to.is_empty() {
        eprintln!("informe --from e --to em ISO 8601 UTC");
        std::process::exit(2);
    }
    let endpoint = arg("endpoint", "http://127.0.0.1:22346/mcp");
    let out = PathBuf::from(arg("out", "./data"));

    let key = std::env::var("WR_MT5_MCP_KEY").unwrap_or_default();
    if key.trim().is_empty() {
        eprintln!("defina WR_MT5_MCP_KEY (chave do MCP do terminal)");
        std::process::exit(2);
    }

    let connector = match Mt5McpConnector::new(&endpoint, &key) {
        Ok(c) => c,
        Err(e) => { eprintln!("conector: {e}"); std::process::exit(1); }
    };

    let instrument = InstrumentId::new(symbol.clone(), "B3");
    let req = CandleRequest {
        instrument,
        period,
        from: from.clone(),
        to: to.clone(),
        limit: None,
    };

    match connector.candles(&req).await {
        Ok(candles) => {
            println!("candles recebidos: {}", candles.len());
            if !candles.is_empty() {
                let first = &candles[0];
                let last = &candles[candles.len() - 1];
                println!("janela: {} → {}", first.time, last.time);
                println!(
                    "primeiro: O={} H={} L={} C={} vol={}",
                    fmt_price(first.open_micros),
                    fmt_price(first.high_micros),
                    fmt_price(first.low_micros),
                    fmt_price(first.close_micros),
                    first.volume
                );
            }
            let lake = ParquetStore::new(out.join("lake"));
            match lake.write_candles(&symbol, period.as_str(), connector.kind(), &candles) {
                Ok(file) => {
                    println!("parquet: {}", file.display());
                    let meta_dir = out.join("meta");
                    std::fs::create_dir_all(&meta_dir).expect("cria dir meta");
                    let meta = SqliteStore::open(meta_dir.join("wt.db")).expect("sqlite");
                    meta.upsert_instrument(&symbol, "B3").expect("upsert");
                    meta.record_ingestion(
                        connector.kind(), &symbol, period.as_str(),
                        &from, &to, candles.len() as i64,
                        file.to_str().unwrap_or("?"),
                    ).expect("registro");
                    println!("proveniência registrada em {}", out.join("meta").join("wt.db").display());
                }
                Err(e) => { eprintln!("gravação: {e}"); std::process::exit(1); }
            }
        }
        Err(e) => { eprintln!("ingestão falhou: {e}"); std::process::exit(1); }
    }
}

/// Formatação só para exibição humana (nunca em cálculo/gravação).
pub fn fmt_price(micros: i64) -> String {
    let sign = if micros < 0 { "-" } else { "" };
    let abs = micros.unsigned_abs();
    format!("{sign}{whole}.{frac:06}", whole = abs / 1_000_000, frac = abs % 1_000_000)
}