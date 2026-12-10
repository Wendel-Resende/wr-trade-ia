//! WR Trade IA — painel de governança (Etapa 5).
//!
//! Janela nativa sobre a mesma biblioteca do servidor MCP: intenções,
//! aprovação humana com código de desafio, kill switch, posições e DOM.
//! A IA propõe via `wt_mcp`; o humano aprova/executa aqui.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde_json::{json, Value};
use tauri::State;
use wt_core::connectors::Mt5McpConnector;
use wt_core::executor::{GovernedExecutor, Mt5OrderGateway};
use wt_core::governance::killswitch::KillSwitch;
use wt_core::governance::policy::RiskPolicy;
use wt_core::governance::store::GovernanceStore;
use wt_core::governance::types::IntentStatus;
use wt_core::governance::workflow::GovernedWorkflow;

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
            book
        ])
        .run(tauri::generate_context!())
        .expect("wt-ui: executar");
}