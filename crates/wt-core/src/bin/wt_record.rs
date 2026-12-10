//! wt_record — gravador contínuo de ticks e DOM (fita) para o data lake.
//!
//! Durante a sessão de mercado, coleta ticks e snapshots do livro de
//! ofertas e grava Parquet em `data/lake/ticks/` e `data/lake/book/`.
//! Times gravados em UTC (o conector normaliza a hora do servidor MT5).
//!
//! Uso:
//!   WR_MT5_MCP_KEY=*** wt_record.exe --symbol WDOF27 --out ./data \
//!       --book-ms 1000 --ticks-ms 2000 --flush-ms 30000 --seconds 300

use chrono::Utc;
use tokio::time::{interval, timeout, Duration};

use wt_core::connectors::Mt5McpConnector;
use wt_core::datasource::{MarketDataSource, TickRequest};
use wt_core::instruments::InstrumentId;
use wt_core::model::Tick;
use wt_core::store::parquet_store::ParquetStore;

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
    let out = arg("out", "./data");
    let book_ms: u64 = arg("book-ms", "1000").parse().unwrap_or(1000);
    let ticks_ms: u64 = arg("ticks-ms", "2000").parse().unwrap_or(2000);
    let flush_ms: u64 = arg("flush-ms", "30000").parse().unwrap_or(30000);
    let seconds: u64 = arg("seconds", "0").parse().unwrap_or(0); // 0 = até Ctrl+C
    if symbol.is_empty() {
        eprintln!("wt_record: --symbol obrigatório");
        std::process::exit(1);
    }

    let endpoint = arg(
        "endpoint",
        &std::env::var("WR_MT5_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:22346/mcp".into()),
    );
    let key = std::env::var("WR_MT5_MCP_KEY").unwrap_or_default();
    let connector = match Mt5McpConnector::new(&endpoint, &key) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("wt_record: conector inválido: {e}");
            std::process::exit(1);
        }
    };
    let store = ParquetStore::new(std::path::Path::new(&out).join("lake"));
    let instrument = InstrumentId::new(&symbol, "B3");

    // subscribe no book uma única vez (idempotente)
    let _ = connector
        .tool("market_book_subscribe", serde_json::json!({ "symbol": symbol }))
        .await;

    let mut ticks_buf: Vec<Tick> = Vec::new();
    let mut book_buf: Vec<(i64, wt_core::model::BookLevel)> = Vec::new();
    let mut seen: std::collections::HashSet<i64> = std::collections::HashSet::new();
    let started = Utc::now();
    let deadline = if seconds > 0 {
        Some(started + chrono::Duration::seconds(seconds as i64))
    } else {
        None
    };

    let mut tick_it = interval(Duration::from_millis(ticks_ms));
    let mut book_it = interval(Duration::from_millis(book_ms));
    let mut flush_it = interval(Duration::from_millis(flush_ms));
    let ctrl = tokio::signal::ctrl_c();
    tokio::pin!(ctrl);
    let mut total_ticks = 0usize;
    let mut total_book = 0usize;

    loop {
        tokio::select! {
            _ = tick_it.tick() => {
                let now = Utc::now();
                let from = now - chrono::Duration::seconds(30);
                let req = TickRequest {
                    instrument: instrument.clone(),
                    from: from.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                    to: now.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                    limit: None,
                };
                match connector.ticks(&req).await {
                    Ok(ts) => {
                        for t in ts {
                            if seen.insert(t.time_ms) {
                                ticks_buf.push(t);
                            }
                        }
                    }
                    Err(e) => eprintln!("ticks: {e}"),
                }
            }
            _ = book_it.tick() => {
                match connector.book(&symbol).await {
                    Ok(b) => {
                        let now_ms = Utc::now().timestamp_millis();
                        for lv in b.levels {
                            book_buf.push((now_ms, lv));
                        }
                    }
                    Err(e) => eprintln!("book: {e}"),
                }
            }
            _ = flush_it.tick() => {
                (total_ticks, total_book) = flush(
                    &store, &symbol, &mut ticks_buf, &mut book_buf, total_ticks, total_book,
                );
                seen.clear();
            }
            _ = &mut ctrl => {
                println!("ctrl+c: gravando flush final...");
                break;
            }
            _ = async {
                match deadline {
                    Some(d) => {
                        loop {
                            if Utc::now() >= d { break; }
                            tokio::time::sleep(Duration::from_millis(500)).await;
                        }
                    }
                    None => std::future::pending::<()>().await,
                }
            } => {
                println!("tempo esgotado.");
                break;
            }
        }
    }

    (total_ticks, total_book) = flush(&store, &symbol, &mut ticks_buf, &mut book_buf, total_ticks, total_book);
    println!(
        "gravados: {total_ticks} ticks, {total_book} níveis de book em {}/lake",
        out
    );
}

fn flush(
    store: &ParquetStore,
    symbol: &str,
    ticks_buf: &mut Vec<Tick>,
    book_buf: &mut Vec<(i64, wt_core::model::BookLevel)>,
    mut total_ticks: usize,
    mut total_book: usize,
) -> (usize, usize) {
    if !ticks_buf.is_empty() {
        match store.write_ticks(symbol, "mt5-mcp", ticks_buf) {
            Ok(p) => {
                total_ticks += ticks_buf.len();
                println!("ticks → {}", p.display());
            }
            Err(e) => eprintln!("erro ticks: {e}"),
        }
        ticks_buf.clear();
    }
    if !book_buf.is_empty() {
        // agrupa por snapshot para gravar em um arquivo
        let mut by_snap: std::collections::BTreeMap<i64, Vec<wt_core::model::BookLevel>> =
            Default::default();
        for (ms, lv) in book_buf.drain(..) {
            by_snap.entry(ms).or_default().push(lv);
        }
        for (ms, levels) in by_snap {
            match store.write_book(symbol, ms, "mt5-mcp", &levels) {
                Ok(p) => {
                    total_book += levels.len();
                    println!("book → {}", p.display());
                }
                Err(e) => eprintln!("erro book: {e}"),
            }
        }
    }
    (total_ticks, total_book)
}
