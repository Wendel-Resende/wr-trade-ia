//! WR Trade IA — painel de governança (Etapa 5).
//!
//! Janela nativa sobre a mesma biblioteca do servidor MCP: intenções,
//! aprovação humana com código de desafio, kill switch, posições e DOM.
//! A IA propõe via `wt_mcp`; o humano aprova/executa aqui.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde_json::{json, Value};
use tauri::State;
use wt_core::connectors::Mt5McpConnector;
use wt_core::executor::{GovernedExecutor, Mt5OrderGateway, OrderGateway};
use wt_core::governance::killswitch::KillSwitch;
use wt_core::governance::policy::{PortfolioContext, RiskPolicy};
use wt_core::governance::store::GovernanceStore;
use wt_core::governance::types::{IntentStatus, Side, TradeProposal};
use wt_core::governance::workflow::{GovernedWorkflow, Submission};

struct AppState {
    store: std::sync::Mutex<GovernanceStore>,
    connector: Mt5McpConnector,
}

/// Runtime local para chamadas async do gateway sem atravessar await com
/// o guard do store vivo (o guard não é Send).
fn local_rt() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn intents(state: State<'_, AppState>) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    Ok(json!(s.intent_details(50).map_err(|e| e.to_string())?))
}

#[tauri::command]
fn approve(state: State<'_, AppState>, intent_id: String, code: String) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    let wf = GovernedWorkflow::new(&s, RiskPolicy::default());
    let receipt = wf.approve(&intent_id, &code).map_err(|e| e.to_string())?;
    Ok(json!({ "receipt": { "intent_id": receipt.intent_id, "approved_at": receipt.approved_at } }))
}

#[tauri::command]
fn reject(state: State<'_, AppState>, intent_id: String) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    s.set_intent_status(&intent_id, IntentStatus::Rejected).map_err(|e| e.to_string())?;
    s.audit_public("ui-reject", &intent_id).map_err(|e| e.to_string())?;
    Ok(json!({ "ok": true }))
}

#[tauri::command]
fn execute(state: State<'_, AppState>, intent_id: String) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    let gw = Mt5OrderGateway::new(state.connector.clone());
    let ex = GovernedExecutor::new(&s, &gw);
    match local_rt()?.block_on(ex.execute(&intent_id)).map_err(|e| e.to_string())? {
        wt_core::governance::types::ExecutionResult::Submitted { intent_id, broker_ref } => {
            Ok(json!({ "status": "Submitted", "intent_id": intent_id, "broker_ref": broker_ref }))
        }
        wt_core::governance::types::ExecutionResult::Failed { reason, .. } => Err(reason),
    }
}

#[tauri::command]
fn killswitch_get(state: State<'_, AppState>) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    KillSwitch::new(&s.conn)
        .is_enabled()
        .map(|e| json!({ "enabled": e }))
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn killswitch_set(state: State<'_, AppState>, enabled: bool) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    KillSwitch::new(&s.conn)
        .set_enabled(enabled)
        .map_err(|e| e.to_string())?;
    s.audit_public("kill-switch-set", &enabled.to_string())
        .map_err(|e| e.to_string())?;
    Ok(json!({ "enabled": enabled }))
}

#[tauri::command]
fn positions(state: State<'_, AppState>) -> Result<Value, String> {
    local_rt()?
        .block_on(
            state
                .connector
                .tool("get_trading_open_positions", json!({ "include_orders": false })),
        )
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn book(state: State<'_, AppState>, symbol: String) -> Result<Value, String> {
    let rt = local_rt()?;
    let _ = rt.block_on(
        state
            .connector
            .tool("market_book_subscribe", json!({ "symbol": symbol })),
    );
    rt.block_on(
        state
            .connector
            .tool("market_book_get", json!({ "symbol": symbol })),
    )
    .map_err(|e| e.to_string())
}

/// Melhor preço do book em micros: bid para compra, ask para venda.
fn best_price_micros(book: &Value, side: Side) -> Result<i64, String> {
    let levels = book
        .get("symbol_book")
        .and_then(|b| b.get("levels"))
        .or_else(|| book.get("levels"))
        .and_then(Value::as_array)
        .ok_or_else(|| "book sem níveis".to_string())?;
    let want = match side {
        Side::Buy => "sell",   // compra casa com a melhor oferta (ask)
        Side::Sell => "buy",   // venda casa com a melhor compra (bid)
    };
    let mut best: Option<f64> = None;
    for l in levels {
        if l.get("type").and_then(Value::as_str) != Some(want) {
            continue;
        }
        if let Some(p) = l.get("price").and_then(Value::as_f64) {
            // compra referencia o melhor ask (menor preço entre "sell");
            // venda referencia o melhor bid (maior preço entre "buy")
            best = Some(match best {
                None => p,
                Some(a) if want == "sell" && p < a => p,
                Some(a) if want == "buy" && p > a => p,
                Some(a) => a,
            });
        }
    }
    best.map(|p| (p * 1e6) as i64)
        .ok_or_else(|| format!("sem {} no book", want))
}

/// Fase 5a: proposta manual pela UI (DOM operável). Sempre passa pelo
/// workflow governado: risco decide, humano aprova com código. Nunca executa.
#[tauri::command]
fn propose(
    state: State<'_, AppState>,
    symbol: String,
    side: String,
    quantity: i64,
    multiplier: f64,
) -> Result<Value, String> {
    let side = match side.as_str() {
        "buy" => Side::Buy,
        "sell" => Side::Sell,
        _ => return Err("lado inválido (buy|sell)".into()),
    };
    if quantity <= 0 {
        return Err("quantidade deve ser > 0".into());
    }
    let rt = local_rt()?;
    let _ = rt.block_on(
        state
            .connector
            .tool("market_book_subscribe", json!({ "symbol": symbol })),
    );
    let book = rt
        .block_on(
            state
                .connector
                .tool("market_book_get", json!({ "symbol": symbol })),
        )
        .map_err(|e| e.to_string())?;
    let ref_price_micros = best_price_micros(&book, side)?;

    let s = state.store.lock().unwrap();
    let gw = Mt5OrderGateway::new(state.connector.clone());
    let portfolio = rt.block_on(async {
        match gw.account_equity_micros().await {
            Ok(micros) => PortfolioContext { portfolio_value_micros: micros },
            Err(_) => PortfolioContext { portfolio_value_micros: 0 }, // fail-closed
        }
    });
    let wf = GovernedWorkflow::new(&s, RiskPolicy::default());
    let proposal = TradeProposal {
        id: format!("ui-{}", chrono::Utc::now().timestamp_millis()),
        symbol: symbol.clone(),
        side,
        quantity,
        ref_price_micros,
        contract_multiplier: multiplier,
        rationale: "proposta manual pela UI (DOM operável, fase 5a)".into(),
        source: "humano-ui".into(),
        created_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    };
    match wf.submit(&proposal, portfolio).map_err(|e| e.to_string())? {
        Submission::RejectedByRisk(d) => Ok(json!({
            "status": "rejected_by_risk",
            "proposal_id": d.proposal_id,
            "reasons": d.reasons,
        })),
        Submission::PendingApproval { intent, approval_code } => Ok(json!({
            "status": "pending_approval",
            "intent_id": intent.id,
            "symbol": intent.symbol,
            "side": intent.side,
            "quantity": intent.quantity,
            "notional_micros": intent.notional_micros,
            "approval_code": approval_code,
            "expires_minutes": 15,
        })),
    }
}

fn main() {
    let db = std::env::var("WR_UI_DB")
        .unwrap_or_else(|_| "C:/WR/wr-trade-ia/data/governance.db".into());
    let endpoint = std::env::var("WR_MT5_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:22346/mcp".into());
    let key = std::env::var("WR_MT5_MCP_KEY").unwrap_or_default();

    let store = GovernanceStore::open(&db).expect("wt-ui: abrir governance.db");
    let connector = Mt5McpConnector::new(&endpoint, &key).expect("wt-ui: conector MT5");

    tauri::Builder::default()
        .manage(AppState {
            store: std::sync::Mutex::new(store),
            connector,
        })
        .invoke_handler(tauri::generate_handler![
            intents,
            approve,
            reject,
            execute,
            killswitch_get,
            killswitch_set,
            positions,
            book,
            propose
        ])
        .run(tauri::generate_context!())
        .expect("wt-ui: executar");
}
#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> Value {
        json!({"symbol_book": {"levels": [
            {"type": "buy",  "price": 7000.0, "volume": 100},
            {"type": "buy",  "price": 6999.5, "volume": 200},
            {"type": "sell", "price": 7001.0, "volume": 150},
            {"type": "sell", "price": 7000.5, "volume": 50}
        ]}})
    }

    #[test]
    fn compra_referencia_menor_ask() {
        // compra casa com a melhor oferta: menor preço entre "sell"
        assert_eq!(best_price_micros(&book(), Side::Buy).unwrap(), 7_000_500_000);
    }

    #[test]
    fn venda_referencia_maior_bid() {
        // venda casa com a melhor compra: maior preço entre "buy"
        assert_eq!(best_price_micros(&book(), Side::Sell).unwrap(), 7_000_000_000);
    }

    #[test]
    fn book_vazio_erro_claro() {
        assert!(best_price_micros(&json!({}), Side::Buy).is_err());
    }
}
