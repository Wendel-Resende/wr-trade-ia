//! Fita de negócios da B3 pela ProfitDLL, SÓ DADOS (sem roteamento).
//!
//! Serve para conferir no Windows, com a DLL real, se o agressor oficial,
//! os agentes e a sequência chegam certos. Não envia ordem: usa
//! `DLLInitializeMarketLogin`, que não dá acesso a roteamento.
//!
//! Uso (PowerShell):
//!   $env:PROFIT_ACTIVATION_KEY="..."; $env:PROFIT_USER="..."; $env:PROFIT_PASSWORD="..."
//!   cargo run -p wt-core --bin wt_profit_tape -- WDOF27 F [caminho\ProfitDLL.dll]

#[cfg(not(windows))]
fn main() {
    eprintln!("wt_profit_tape só roda no Windows x64 com a ProfitDLL instalada.");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    use std::time::{Duration, Instant};

    use wt_core::connectors::profit::ffi::{ProfitCredentials, ProfitDll};
    use wt_core::connectors::profit::{ProfitConfig, ProfitConnector, ProfitMode, ProfitSymbol};
    use wt_core::events::MarketEvent;
    use wt_core::flow::Aggressor;
    use wt_core::model::from_micros;

    let args: Vec<String> = std::env::args().collect();
    let ticker = args.get(1).cloned().unwrap_or_else(|| "WDOF27".into());
    let exchange = args.get(2).cloned().unwrap_or_else(|| "F".into());
    let dll_path = args.get(3).cloned().unwrap_or_else(|| "ProfitDLL.dll".into());

    let cred = match ProfitCredentials::from_env(ProfitMode::MarketOnly) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let (dll, source) = match ProfitDll::start(&dll_path, ProfitMode::MarketOnly, &cred, 1 << 16) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    drop(cred);
    let cfg = ProfitConfig {
        mode: ProfitMode::MarketOnly,
        symbols: vec![ProfitSymbol { ticker: ticker.clone(), exchange, value_per_point: 1.0 }],
        ..ProfitConfig::default()
    };
    let conn = ProfitConnector::new(dll, source, cfg, None);

    eprintln!("aguardando market data...");
    let t0 = Instant::now();
    while !conn.conn_state().market_ok() {
        conn.pump();
        if t0.elapsed() > Duration::from_secs(60) {
            eprintln!("market data não conectou em 60 s: {:?}", conn.conn_state());
            std::process::exit(1);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if let Err(e) = conn.subscribe_all() {
        eprintln!("{e}");
        std::process::exit(1);
    }
    eprintln!("inscrito em {ticker}. Ctrl+C para sair.");
    println!("hora_utc_ms;negocio;preco;qtd;agressor;agente_compra;agente_venda;tipo;saldo");

    let mut saldo: i64 = 0;
    let mut last_stats = Instant::now();
    loop {
        for ev in conn.pump() {
            match ev {
                MarketEvent::Trade(t) => {
                    match t.aggressor {
                        Aggressor::Buy => saldo += t.quantity as i64,
                        Aggressor::Sell => saldo -= t.quantity as i64,
                        Aggressor::Unknown => {}
                    }
                    println!(
                        "{};{};{};{};{:?};{};{};{};{}",
                        t.time_ms,
                        t.trade_id,
                        from_micros(t.price_micros),
                        t.quantity,
                        t.aggressor,
                        t.buy_agent.unwrap_or(-1),
                        t.sell_agent.unwrap_or(-1),
                        t.trade_type.unwrap_or(0),
                        saldo
                    );
                }
                MarketEvent::TradeCorrection(t) => eprintln!("correção da bolsa no negócio {}", t.trade_id),
                MarketEvent::FeedGap { reason, .. } => eprintln!("LACUNA: {reason} (saldo deixa de ser confiável)"),
                _ => {}
            }
        }
        if last_stats.elapsed() > Duration::from_secs(60) {
            eprintln!("estatísticas: {}", serde_json::to_string(&conn.stats()).unwrap_or_default());
            last_stats = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
