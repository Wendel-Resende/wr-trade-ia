//! wt_binance — normaliza gravação crua de negócios `@trade` da Binance Spot
//! para a fita JSONL aceita por `wt_core::flow` (entrada do `wt_flow`).
//!
//! Uso:
//!   wt_binance normalize --raw GRAVACAO.jsonl --out FITA.jsonl
//!                        [--report RELATORIO.json] [--symbol BTCUSDT]
//!                        [--source NOME] [--secao ID] [--tick-micros 10000]
//!
//! Somente leitura de rede: este binário não acessa a internet. A gravação
//! crua é produzida por `scripts/binance_capture.py`.
use std::process::ExitCode;
use std::fs;
use wt_core::connectors::binance_spot::{self, LineOutcome, Normalizer, Options};
use wt_core::flow::Rules;

fn fail(msg: &str) -> ExitCode {
    eprintln!("wt_binance: {msg}");
    ExitCode::FAILURE
}

fn normalize(args: &[String]) -> ExitCode {
    let mut raw_path = None;
    let mut out_path = None;
    let mut report_path = None;
    let mut opts = Options::default();
    let mut max_age_ms = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--raw" => { i += 1; raw_path = args.get(i).cloned(); }
            "--out" => { i += 1; out_path = args.get(i).cloned(); }
            "--report" => { i += 1; report_path = args.get(i).cloned(); }
            "--symbol" => { i += 1; if let Some(v) = args.get(i) { opts.symbol = v.clone(); } }
            "--source" => { i += 1; if let Some(v) = args.get(i) { opts.source = v.clone(); } }
            "--secao" => { i += 1; if let Some(v) = args.get(i) { opts.session = v.clone(); } }
            "--tick-micros" => {
                i += 1;
                if let Some(v) = args.get(i).and_then(|v| v.parse().ok()) { opts.tick_micros = v; }
            }
            "--max-age-ms" => { i += 1; max_age_ms = args.get(i).and_then(|v| v.parse().ok()); }
            other => return fail(&format!("argumento desconhecido: {other}")),
        }
        i += 1;
    }
    let (Some(raw_path), Some(out_path)) = (raw_path, out_path) else {
        return fail("use: wt_binance normalize --raw FILE --out FILE [--report FILE] [...]");
    };
    if opts.tick_micros <= 0 {
        return fail("--tick-micros deve ser positivo");
    }
    if let Some(age) = max_age_ms {
        if age <= 0 {
            return fail("--max-age-ms deve ser positivo");
        }
        opts.rules = Rules { max_age_ms: age, ..opts.rules };
    }
    let content = match fs::read_to_string(&raw_path) {
        Ok(c) => c,
        Err(e) => return fail(&format!("leitura de {}: {e}", raw_path)),
    };
    let mut normalizer = Normalizer::new(opts.clone());
    let stream = wt_core::flow::Stream {
        symbol: opts.symbol.clone(),
        source: opts.source.clone(),
        session: opts.session.clone(),
    };
    let mut tape = String::new();
    tape.push_str(&normalizer.tape_header());
    tape.push('\n');
    let mut raw_lines = 0u64;
    for (idx, line) in content.lines().enumerate() {
        raw_lines += 1;
        match normalizer.push_line(idx + 1, line) {
            LineOutcome::Emitted { trade, gap_after } => {
                if let Some((from, to, missing)) = gap_after {
                    eprintln!(
                        "aviso: lacuna de IDs entre {from} e {to} ({} IDs ausentes) antes da linha {}",
                        missing + 1,
                        idx + 1
                    );
                }
                tape.push_str(&binance_spot::tape_line(&stream, &trade));
                tape.push('\n');
            }
            LineOutcome::Duplicate(trade) => {
                // Passa adiante: o motor conta a duplicata sem somar volume.
                tape.push_str(&binance_spot::tape_line(&stream, &trade));
                tape.push('\n');
            }
            LineOutcome::Quarantined(q) => {
                eprintln!("quarentena linha {}: {:?} — {}", q.line, q.reason, q.detail);
            }
        }
    }
    if let Err(e) = fs::write(&out_path, tape) {
        return fail(&format!("escrita de {}: {e}", out_path));
    }
    let report = serde_json::json!({
        "arquivo_raw": raw_path,
        "arquivo_fita": out_path,
        "symbol": opts.symbol,
        "source": opts.source,
        "session": opts.session,
        "tick_micros": opts.tick_micros,
        "regras": opts.rules,
        "linhas_raw": raw_lines,
        "emitidos": normalizer.emitted,
        "duplicatas": normalizer.duplicates,
        "quarentenados": normalizer.quarantined.len(),
        "detalhe_quarentena": normalizer.quarantined,
        "lacunas_ids": normalizer.gaps.iter().map(|(a, b, m)| {
            serde_json::json!({"de": a, "ate": b, "ausentes": m})
        }).collect::<Vec<_>>(),
        "nota_unidades": {
            "preco": "milionésimos de USDT",
            "quantidade": "satoshi (1 BTC = 100000000 satoshi); fração de BTC não é contrato",
            "tempo": "UTC em milissegundos; time_ms = T (execução), received_ms = E (evento Binance)"
        },
        "nota_sequencia": "seq = ID próprio do negócio (t). A Binance não garante IDs sem lacunas; saltos travam o replay no ponto exato e nunca são renumerados.",
    });
    match report_path {
        Some(path) => {
            if let Err(e) = fs::write(&path, serde_json::to_string_pretty(&report).unwrap()) {
                return fail(&format!("escrita de {}: {e}", path));
            }
        }
        None => println!("{}", serde_json::to_string_pretty(&report).unwrap()),
    }
    println!(
        "wt_binance: {} linhas, {} emitidos, {} duplicatas, {} quarentenados, {} lacunas",
        raw_lines,
        normalizer.emitted,
        normalizer.duplicates,
        normalizer.quarantined.len(),
        normalizer.gaps.len()
    );
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("normalize") => normalize(&args[1..]),
        _ => fail("comando esperado: normalize"),
    }
}