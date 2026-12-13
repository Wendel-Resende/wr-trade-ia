//! wt_reconcile — reconcilia intenções locais × broker (posição/fechadas).
//!
//! Compara cada intenção `Executed` do workflow governado com o que o
//! broker efetivamente tem (posições abertas + histórico de posições).
//! Sinaliza:
//!   - `sem_rastro`: intenção executada sem correspondência no broker;
//!   - `drift_externo`: posição do broker sem intenção local (ex.: trade manual).
//! Tudo auditado; leitura pura, não envia ordem.

use serde_json::{json, Value};

use wt_core::connectors::Mt5McpConnector;
use wt_core::governance::store::{GovernanceStore, Role};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str, default: &str| -> String {
        args.windows(2)
            .find(|w| w[0] == format!("--{name}"))
            .map(|w| w[1].clone())
            .unwrap_or_else(|| default.to_string())
    };
    let db = arg("db", "./data/governance.db");
    let endpoint = arg(
        "endpoint",
        &std::env::var("WR_MT5_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:22346/mcp".into()),
    );
    let key = std::env::var("WR_MT5_MCP_KEY").unwrap_or_default();

    let store = match GovernanceStore::open(&db, Role::Agent) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("wt_reconcile: banco inválido: {e}");
            std::process::exit(1);
        }
    };
    let connector = match Mt5McpConnector::new(&endpoint, &key) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("wt_reconcile: conector inválido: {e}");
            std::process::exit(1);
        }
    };

    // broker: abertas + histórico
    let open: Vec<Value> = connector
        .tool("get_trading_open_positions", json!({ "include_orders": false }))
        .await
        .map(|v| v.get("positions").and_then(Value::as_array).cloned().unwrap_or_default())
        .unwrap_or_default();
    let hist: Vec<Value> = connector
        .tool("get_trading_history_positions", json!({}))
        .await
        .map(|v| v.get("positions").and_then(Value::as_array).cloned().unwrap_or_default())
        .unwrap_or_default();

    // abertas usam "action"/"volume"; histórico usa "type"/"open_volume"
    let side_of = |p: &Value| -> String {
        p.pointer("/type")
            .or_else(|| p.pointer("/action"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase()
    };
    let vol_of = |p: &Value| -> i64 {
        ["volume", "open_volume", "close_volume"]
            .iter()
            .filter_map(|k| p.pointer(&format!("/{}", k)).and_then(Value::as_f64))
            .next()
            .map(|f| f as i64)
            .unwrap_or(0)
    };
    let matches = |p: &Value, symbol: &str, side: &str, qty: i64| -> bool {
        let ps = p.pointer("/symbol").and_then(Value::as_str).unwrap_or("");
        ps.eq_ignore_ascii_case(symbol) && side_of(p) == side && vol_of(p) == qty
    };

    let intents = store.list_intents().expect("list_intents");
    let mut sem_rastro = Vec::new();
    let mut matched = 0usize;
    for (id, symbol, side, qty, status) in &intents {
        let st = status.to_lowercase().trim_matches('"').to_string();
        if st != "executed" {
            continue;
        }
        let side_l = side.to_lowercase();
        let hit = open.iter().any(|p| matches(p, symbol, &side_l, *qty))
            || hist.iter().any(|p| matches(p, symbol, &side_l, *qty));
        if hit {
            matched += 1;
        } else {
            sem_rastro.push(id.clone());
        }
    }

    // drift externo: posição (aberta ou hoje) sem intenção local
    let local_keys: Vec<(String, String, i64)> = intents
        .iter()
        .map(|(_, s, side, q, _)| (s.clone(), side.to_lowercase(), *q))
        .collect();
    // drift = posições ABERTAS sem intenção local (o histórico serve só
    // para casar intenções executadas; trade manual velho não é risco agora)
    let mut drift = Vec::new();
    for p in open.iter() {
        let ps = p.pointer("/symbol").and_then(Value::as_str).unwrap_or("").to_string();
        let pa = side_of(p);
        let pv = vol_of(p);
        if !local_keys.contains(&(ps.clone(), pa.clone(), pv)) {
            drift.push(json!({ "symbol": ps, "side": pa, "volume": pv }));
        }
    }

    let report = json!({
        "intents_executed": matched + sem_rastro.len(),
        "matched_in_broker": matched,
        "sem_rastro": sem_rastro,
        "drift_externo": drift,
        "broker_open": open.len(),
        "broker_history": hist.len(),
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());

    if let Err(e) = store.audit_public(
        "reconcile",
        &format!(
            "executed={} matched={} sem_rastro={} drift={}",
            matched + sem_rastro.len(),
            matched,
            sem_rastro.len(),
            drift.len()
        ),
    ) {
        eprintln!("audit: {e}");
    }
}