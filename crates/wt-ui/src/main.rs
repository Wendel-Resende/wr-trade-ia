//! WR Trade IA — painel de governança (Etapa 5).
//!
//! Janela nativa sobre a mesma biblioteca do servidor MCP: intenções,
//! aprovação humana com código de desafio, kill switch, posições e DOM.
//! A IA propõe via `wt_mcp`; o humano aprova/executa aqui.
//!
//! Esta é a ÚNICA porta de aprovação e do kill switch: o store é aberto
//! como `Role::Operator` e o código de confirmação vive só na memória deste
//! processo (`OperatorDesk`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde_json::{json, Value};
use tauri::State;
use wt_core::connectors::Mt5McpConnector;
use wt_core::datasource::{MarketDataSource, TickRequest, CandleRequest, Period};
use wt_core::executor::{trip_kill_switch, GovernedExecutor, Mt5OrderGateway, OrderGateway};
use wt_core::governance::limits::ExecutionLimits;
use wt_core::governance::operator::OperatorDesk;
use wt_core::governance::policy::{PortfolioContext, RiskPolicy};
use wt_core::governance::store::{GovernanceStore, Role};
use wt_core::governance::types::{Side, TradeProposal};
use wt_core::governance::workflow::{GovernedWorkflow, Submission};
use wt_core::orders::{GatewayBroker, OrderEngine};
use wt_core::store::parquet_store::ParquetStore;

struct AppState {
    store: std::sync::Mutex<GovernanceStore>,
    connector: Mt5McpConnector,
    desk: OperatorDesk,
    limits: ExecutionLimits,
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

/// Gera o código de confirmação (2 min, uso único) para o operador digitar.
#[tauri::command]
fn approval_challenge(state: State<'_, AppState>, intent_id: String) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    let code = state.desk.issue_challenge(&s, &intent_id).map_err(|e| e.to_string())?;
    Ok(json!({ "intent_id": intent_id, "code": code, "expires_seconds": 120 }))
}

#[tauri::command]
fn approve(state: State<'_, AppState>, intent_id: String, code: String) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    let receipt = state.desk.approve(&s, &intent_id, &code).map_err(|e| e.to_string())?;
    Ok(json!({ "receipt": { "intent_id": receipt.intent_id, "approved_at": receipt.approved_at } }))
}

#[tauri::command]
fn reject(state: State<'_, AppState>, intent_id: String) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    state.desk.reject(&s, &intent_id).map_err(|e| e.to_string())?;
    Ok(json!({ "ok": true }))
}

#[tauri::command]
fn execute(state: State<'_, AppState>, intent_id: String) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    let gw = Mt5OrderGateway::new(state.connector.clone());
    let br = GatewayBroker::new(&gw);
    let ex = GovernedExecutor::new(&s, &br, state.limits.clone());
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
    s.kill_switch_enabled()
        .map(|e| json!({ "enabled": e }))
        .map_err(|e| e.to_string())
}

/// Aciona o kill switch: bloqueia a operação e cancela as ordens abertas.
#[tauri::command]
fn killswitch_trip(state: State<'_, AppState>) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    let gw = Mt5OrderGateway::new(state.connector.clone());
    let rep = local_rt()?
        .block_on(trip_kill_switch(&s, &GatewayBroker::new(&gw), "operador na tela"))
        .map_err(|e| e.to_string())?;
    Ok(json!(rep))
}

/// Libera a operação. Só daqui; o servidor MCP não tem esta porta.
#[tauri::command]
fn killswitch_release(state: State<'_, AppState>) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    s.kill_switch_release().map_err(|e| e.to_string())?;
    Ok(json!({ "enabled": true }))
}

/// Ordens como o núcleo as conhece (estado, executado, preço médio).
#[tauri::command]
fn orders(state: State<'_, AppState>) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    Ok(json!(s.orders_recent(50).map_err(|e| e.to_string())?))
}

/// Pede o cancelamento de uma ordem aberta.
#[tauri::command]
fn order_cancel(state: State<'_, AppState>, client_id: String) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    let gw = Mt5OrderGateway::new(state.connector.clone());
    let br = GatewayBroker::new(&gw);
    let o = local_rt()?
        .block_on(OrderEngine::new(&s, &br).cancel(&client_id))
        .map_err(|e| e.to_string())?;
    Ok(json!(o))
}

/// Confere ordens, posições e intenções em dúvida contra a corretora.
#[tauri::command]
fn orders_reconcile(state: State<'_, AppState>) -> Result<Value, String> {
    let s = state.store.lock().unwrap();
    let gw = Mt5OrderGateway::new(state.connector.clone());
    let br = GatewayBroker::new(&gw);
    let symbols = state.limits.allowed_symbols.clone();
    let refs: Vec<&str> = symbols.iter().map(String::as_str).collect();
    let rep = local_rt()?
        .block_on(OrderEngine::new(&s, &br).reconcile(&refs))
        .map_err(|e| e.to_string())?;
    Ok(json!(rep))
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
        spec: Default::default(),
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
        Submission::PendingApproval { intent } => Ok(json!({
            "status": "pending_approval",
            "intent_id": intent.id,
            "symbol": intent.symbol,
            "side": intent.side,
            "quantity": intent.quantity,
            "notional_micros": intent.notional_micros,
        })),
    }
}

/// Fita (Times & Trades). Fonte primária: ticks ao vivo do MT5 (últimos 15 min);
/// fallback: ticks gravados no lake. Agressor pela tick rule: último negócio
/// acima do anterior = agressor comprador; abaixo = vendedor. Volume do tick
/// do MT5 é 0 até a fita completa da ProfitDLL (anotado na UI).
#[tauri::command]
fn tape(state: State<'_, AppState>, symbol: String, limit: Option<usize>) -> Result<Value, String> {
    let n = limit.unwrap_or(120);
    let rt = local_rt()?;
    let to = chrono::Utc::now();
    let from = to - chrono::TimeDelta::minutes(15);
    let req = TickRequest {
        instrument: wt_core::instruments::InstrumentId::new(&symbol, "B3"),
        from: from.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        to: to.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        limit: Some(n as i64),
    };
    let live = rt.block_on(state.connector.ticks(&req)).unwrap_or_default();
    let mut ticks = live;
    let mut source = "mt5-mcp (ao vivo)".to_string();
    if ticks.is_empty() {
        let lake = std::env::var("WR_LAKE")
            .unwrap_or_else(|_| "C:/WR/wr-trade-ia/data/lake".into());
        ticks = ParquetStore::new(lake).read_ticks(&symbol, n)?;
        source = "lake (gravado)".to_string();
    }
    let price_of = |t: &wt_core::model::Tick| t.last_micros.unwrap_or(0);
    let mut rows = Vec::new();
    let mut buyers = 0i64;
    let mut sellers = 0i64;
    for (i, t) in ticks.iter().enumerate() {
        let p = price_of(t);
        let (aggressor, diff) = if i == 0 {
            ("-".to_string(), 0i64)
        } else {
            let d = p - price_of(&ticks[i - 1]);
            match d.cmp(&0) {
                std::cmp::Ordering::Greater => { buyers += 1; ("buy".to_string(), d) }
                std::cmp::Ordering::Less => { sellers += 1; ("sell".to_string(), d) }
                std::cmp::Ordering::Equal => ("-".to_string(), 0),
            }
        };
        let ts = chrono::DateTime::from_timestamp_millis(t.time_ms)
            .map(|d| d.format("%H:%M:%S%.3f").to_string())
            .unwrap_or_default();
        rows.push(json!({
            "time": ts,
            "price_micros": p,
            "diff_micros": diff,
            "aggressor": aggressor,
            "volume": t.volume.unwrap_or(0),
            "source": source,
        }));
    }
    Ok(json!({ "symbol": symbol, "rows": rows, "buyers": buyers, "sellers": sellers }))
}

/// Candles para o gráfico: primeiro tenta o MT5 ao vivo (janela recente);
/// fallback para o lake gravado. Retorna série ordenada por tempo.
#[tauri::command]
fn candles(state: State<'_, AppState>, symbol: String, period: Option<String>, limit: Option<usize>) -> Result<Value, String> {
    let n = limit.unwrap_or(200);
    let period = period.unwrap_or_else(|| "M5".into());
    let rt = local_rt()?;
    let to = chrono::Utc::now();
    let from = to - chrono::TimeDelta::hours(24);
    let req = CandleRequest {
        instrument: wt_core::instruments::InstrumentId::new(&symbol, "B3"),
        period: match period.as_str() { "M1" => Period::M1, _ => Period::M5 },
        from: from.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        to: to.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        limit: Some(n as i64),
    };
    let mut live = rt.block_on(state.connector.candles(&req)).unwrap_or_default();
    let mut source = "mt5-mcp (ao vivo)".to_string();
    if live.is_empty() {
        let lake = std::env::var("WR_LAKE").unwrap_or_else(|_| "C:/WR/wr-trade-ia/data/lake".into());
        live = ParquetStore::new(lake).read_candles(&symbol, &period, n)?;
        source = "lake (gravado)".to_string();
    }
    let rows: Vec<Value> = live.iter().map(|c| json!({
        "time": c.time,
        "open": c.open_micros, "high": c.high_micros, "low": c.low_micros, "close": c.close_micros,
        "volume": c.volume, "tick_volume": c.tick_volume,
    })).collect();
    Ok(json!({ "symbol": symbol, "period": period, "source": source, "candles": rows }))
}

fn main() {
    let db = std::env::var("WR_UI_DB")
        .unwrap_or_else(|_| "C:/WR/wr-trade-ia/data/governance.db".into());
    let endpoint = std::env::var("WR_MT5_ENDPOINT")
        .unwrap_or_else(|_| "http://127.0.0.1:22346/mcp".into());
    // Chave do MT5 MCP: variável de ambiente, com fallback de arquivo de token
    // (mesmo padrão do wt_mcp, commit 065f477) para o painel funcionar sem env.
    let key = match std::env::var("WR_MT5_MCP_KEY") {
        Ok(k) if !k.trim().is_empty() => k,
        _ => {
            let path = std::env::var("WR_MT5_KEY_FILE")
                .unwrap_or_else(|_| r"C:\WR\.mt5_mcp_token".to_string());
            std::fs::read_to_string(path).unwrap_or_default().trim().to_string()
        }
    };

    let store = GovernanceStore::open(&db, Role::Operator).expect("wt-ui: abrir governance.db");
    let connector = Mt5McpConnector::new(&endpoint, &key).expect("wt-ui: conector MT5");
    let limits_path = std::env::var("WR_LIMITS")
        .unwrap_or_else(|_| "C:/WR/wr-trade-ia/data/limits.json".into());
    let limits = ExecutionLimits::load(&limits_path).expect("wt-ui: limites de execução inválidos");

    tauri::Builder::default()
        .manage(AppState {
            store: std::sync::Mutex::new(store),
            connector,
            desk: OperatorDesk::new(),
            limits,
        })
        .invoke_handler(tauri::generate_handler![
            intents,
            approval_challenge,
            approve,
            reject,
            execute,
            killswitch_get,
            killswitch_trip,
            killswitch_release,
            orders,
            order_cancel,
            orders_reconcile,
            positions,
            book,
            propose,
            tape,
            candles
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
