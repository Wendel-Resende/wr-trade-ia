//! wt-mcp — servidor MCP (stdio) da WR Trade IA.
//!
//! Interface AI-first: a IA local conecta e usa as ferramentas de leitura
//! e o workflow governado de operação. JSON-RPC 2.0 puro sobre stdio
//! (protocolo MCP, sem dependências extras).
//!
//! Ferramentas:
//!   leitura:   market.candles, market.ticks, market.book, account.info
//!   operação:  killswitch.get, killswitch.set, trade.propose,
//!              trade.status, trade.approve, trade.execute
//!
//! Regra de ouro: leitura irrestrita; execução sempre atrás de
//! RiskDecision + aprovação humana + kill switch.

use std::io::Write;

use chrono::Utc;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use wt_core::connectors::Mt5McpConnector;
use wt_core::datasource::{CandleRequest, MarketDataSource, Period, TickRequest};
use wt_core::executor::{GovernedExecutor, Mt5OrderGateway, OrderGateway};
use wt_core::governance::killswitch::KillSwitch;
use wt_core::governance::policy::{PortfolioContext, RiskPolicy};
use wt_core::governance::store::GovernanceStore;
use wt_core::governance::types::*;
use wt_core::governance::workflow::{GovernedWorkflow, Submission};
use wt_core::instruments::InstrumentId;

const PROTOCOL_VERSION: &str = "2025-06-18";

fn tool(name: &str, description: &str, schema: Value) -> Value {
    json!({ "name": name, "description": description, "inputSchema": schema })
}

fn tools_list() -> Value {
    json!({ "tools": [
        tool("market.candles", "Candles OHLCV do data lake ou da fonte conectada",
             json!({"type":"object","properties":{
                 "symbol":{"type":"string"},"period":{"type":"string","enum":["M1","M5","M15","M30","H1","H4","D1","W1","MN1"]},
                 "from":{"type":"string","description":"ISO 8601"},"to":{"type":"string"}},
               "required":["symbol","period","from","to"]})),
        tool("market.ticks", "Ticks/histórico de preços da fonte",
             json!({"type":"object","properties":{
                 "symbol":{"type":"string"},"from":{"type":"string"},"to":{"type":"string"},
                 "limit":{"type":"integer"}},
               "required":["symbol","from","to"]})),
        tool("market.book", "Livro de ofertas (DOM) da fonte",
             json!({"type":"object","properties":{"symbol":{"type":"string"}},"required":["symbol"]})),
        tool("account.info", "Conta conectada (corretora, tipo, equity)",
             json!({"type":"object","properties":{}})),
        tool("killswitch.get", "Estado do kill switch de operação",
             json!({"type":"object","properties":{}})),
        tool("killswitch.set", "Ligar/desligar o kill switch (admin)",
             json!({"type":"object","properties":{"enabled":{"type":"boolean"}},"required":["enabled"]})),
        tool("trade.propose", "Propor operação (IA/cientista podem; risco decide; nunca executa)",
             json!({"type":"object","properties":{
                 "id":{"type":"string","description":"opcional; gerado se omitido"},
                 "symbol":{"type":"string"},"side":{"type":"string","enum":["buy","sell"]},
                 "quantity":{"type":"integer","description":"centilotes (100 = 1 lote)"},
                 "ref_price_micros":{"type":"integer"},
                 "rationale":{"type":"string"},"source":{"type":"string"}},
               "required":["symbol","side","quantity","ref_price_micros","rationale"]})),
        tool("trade.status", "Estado de uma intenção de ordem",
             json!({"type":"object","properties":{"intent_id":{"type":"string"}},"required":["intent_id"]})),
        tool("trade.approve", "Aprovar intenção com o código de 6 dígitos gerado na proposta",
             json!({"type":"object","properties":{
                 "intent_id":{"type":"string"},"code":{"type":"string"}},
               "required":["intent_id","code"]})),
        tool("trade.execute", "Executar intenção APROVADA na conta demo (exige kill switch ligado)",
             json!({"type":"object","properties":{"intent_id":{"type":"string"}},"required":["intent_id"]})),
    ]})
}

struct Server {
    store: GovernanceStore,
    connector: Mt5McpConnector,
}

impl Server {
    fn workflow(&self) -> GovernedWorkflow<'_> {
        GovernedWorkflow::new(&self.store, RiskPolicy::default())
    }

    async fn portfolio(&self) -> PortfolioContext {
        let gw = Mt5OrderGateway::new(self.connector.clone());
        match gw.account_equity_micros().await {
            Ok(micros) => PortfolioContext { portfolio_value_micros: micros },
            Err(_) => PortfolioContext { portfolio_value_micros: 0 }, // fail-closed
        }
    }

    async fn handle_tool(&mut self, name: &str, args: Value) -> Value {
        match name {
            "market.candles" => {
                let period = match args["period"].as_str().unwrap_or("M5") {
                    "M1" => Period::M1, "M5" => Period::M5, "M15" => Period::M15,
                    "M30" => Period::M30, "H1" => Period::H1, "H4" => Period::H4,
                    "D1" => Period::D1, "W1" => Period::W1, _ => Period::MN1,
                };
                // Janela padrão por período quando from/to não são informados,
                // para não mandar datas vazias ao MT5 (evita resposta não-JSON).
                let now = Utc::now();
                let days_back: i64 = match period {
                    Period::M1 | Period::M5 | Period::M15 | Period::M30 => 5,
                    Period::H1 | Period::H4 => 30,
                    Period::D1 => 400,
                    Period::W1 | Period::MN1 => 1800,
                };
                let from = args["from"].as_str().unwrap_or("").to_string();
                let to = args["to"].as_str().unwrap_or("").to_string();
                let from = if from.is_empty() {
                    (now - chrono::Duration::days(days_back))
                        .format("%Y-%m-%dT%H:%M:%SZ").to_string()
                } else { from };
                let to = if to.is_empty() {
                    now.format("%Y-%m-%dT%H:%M:%SZ").to_string()
                } else { to };
                let limit = args["limit"].as_i64();
                let req = CandleRequest {
                    instrument: InstrumentId::new(args["symbol"].as_str().unwrap_or(""), "B3"),
                    period,
                    from,
                    to,
                    limit,
                };
                match self.connector.candles(&req).await {
                    Ok(candles) => json!({ "count": candles.len(), "candles": candles }),
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "market.ticks" => {
                // Janela padrão (última 1h) quando from/to não são informados.
                let now = Utc::now();
                let from = args["from"].as_str().unwrap_or("").to_string();
                let to = args["to"].as_str().unwrap_or("").to_string();
                let from = if from.is_empty() {
                    (now - chrono::Duration::hours(1))
                        .format("%Y-%m-%dT%H:%M:%SZ").to_string()
                } else { from };
                let to = if to.is_empty() {
                    now.format("%Y-%m-%dT%H:%M:%SZ").to_string()
                } else { to };
                let req = TickRequest {
                    instrument: InstrumentId::new(args["symbol"].as_str().unwrap_or(""), "B3"),
                    from,
                    to,
                    limit: args["limit"].as_i64(),
                };
                match self.connector.ticks(&req).await {
                    Ok(ticks) => json!({ "count": ticks.len(), "ticks": ticks }),
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "market.book" => {
                let symbol = args["symbol"].as_str().unwrap_or("");
                match self.connector.book(symbol).await {
                    Ok(book) => serde_json::to_value(book).unwrap_or(json!({})),
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "account.info" => {
                match self.connector.tool("get_trading_account_info", json!({})).await {
                    Ok(v) => v,
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "killswitch.get" => json!({ "enabled": KillSwitch::new(&self.store.conn).is_enabled().unwrap_or(false) }),
            "killswitch.set" => {
                let enabled = args["enabled"].as_bool().unwrap_or(false);
                match KillSwitch::new(&self.store.conn).set_enabled(enabled) {
                    Ok(()) => {
                        self.store.audit_public("killswitch-set", &enabled.to_string()).ok();
                        json!({ "ok": true, "enabled": enabled })
                    }
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "trade.propose" => {
                let id = args["id"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("tp-{}", chrono::Utc::now().timestamp_millis()));
                let side = if args["side"].as_str() == Some("sell") { Side::Sell } else { Side::Buy };
                let proposal = TradeProposal {
                    id,
                    symbol: args["symbol"].as_str().unwrap_or("").to_string(),
                    side,
                    quantity: args["quantity"].as_i64().unwrap_or(0),
                    ref_price_micros: args["ref_price_micros"].as_i64().unwrap_or(0),
                    contract_multiplier: args["contract_multiplier"].as_f64().unwrap_or(1.0),
                    rationale: args["rationale"].as_str().unwrap_or("").to_string(),
                    source: args["source"].as_str().unwrap_or("ai-local").to_string(),
                    created_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                };
                let portfolio = self.portfolio().await;
                match self.workflow().submit(&proposal, portfolio) {
                    Ok(Submission::RejectedByRisk(d)) => json!({
                        "status": "rejected_by_risk", "reasons": d.reasons,
                    }),
                    Ok(Submission::PendingApproval { intent, approval_code }) => json!({
                        "status": "pending_approval",
                        "intent_id": intent.id,
                        "symbol": intent.symbol, "side": format!("{:?}", intent.side),
                        "quantity": intent.quantity, "notional_micros": intent.notional_micros,
                        "approval_code": approval_code,
                        "note": "mostre o código ao usuário humano; ele aprova via trade.approve",
                    }),
                    Err(e) => json!({ "status": "error", "error": e.to_string() }),
                }
            }
            "trade.status" => {
                let id = args["intent_id"].as_str().unwrap_or("");
                match self.store.intent_status(id) {
                    Ok(status) => json!({ "intent_id": id, "status": format!("{:?}", status) }),
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "trade.approve" => {
                let id = args["intent_id"].as_str().unwrap_or("");
                let code = args["code"].as_str().unwrap_or("");
                // desafio em memória do workflow: precisa do mesmo processo/instância
                match self.workflow().approve(id, code) {
                    Ok(receipt) => json!({ "status": "approved", "receipt": receipt }),
                    Err(e) => json!({ "status": "error", "error": e.to_string() }),
                }
            }
            "trade.execute" => {
                let id = args["intent_id"].as_str().unwrap_or("");
                let gw = Mt5OrderGateway::new(self.connector.clone());
                let ex = GovernedExecutor::new(&self.store, &gw);
                match ex.execute(id).await {
                    Ok(res) => serde_json::to_value(res).unwrap_or(json!({})),
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            other => json!({ "error": format!("ferramenta desconhecida: {other}") }),
        }
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str, default: &str| -> String {
        args.windows(2)
            .find(|w| w[0] == format!("--{name}"))
            .map(|w| w[1].clone())
            .unwrap_or_else(|| default.to_string())
    };
    let endpoint = arg("endpoint", "http://127.0.0.1:22346/mcp");
    // Chave do MT5 MCP: variável de ambiente, com fallback de arquivo de token.
    // O fallback permite registrar o wt_mcp como servidor stdio sem depender de
    // variável de ambiente (o registro automático não seta env).
    let key = match std::env::var("WR_MT5_MCP_KEY") {
        Ok(k) if !k.trim().is_empty() => k,
        _ => {
            let path = std::env::var("WR_MT5_KEY_FILE")
                .unwrap_or_else(|_| r"C:\WR\.mt5_mcp_token".to_string());
            std::fs::read_to_string(path).unwrap_or_default().trim().to_string()
        }
    };
    let db_path = arg("db", "./data/governance.db");
    if let Some(parent) = std::path::Path::new(&db_path).parent() {
        std::fs::create_dir_all(parent).ok();
    }

    let connector = match Mt5McpConnector::new(&endpoint, &key) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("wt-mcp: conector inválido: {e}");
            std::process::exit(1);
        }
    };
    let store = match GovernanceStore::open(&db_path) {
        Ok(s) => s,
        Err(e) => { eprintln!("wt-mcp: banco inválido: {e}"); std::process::exit(1); }
    };

    let mut server = Server {
        store,
        connector,
    };
    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    let mut writer = tokio::io::stdout();

    while let Some(line) = lines.next_line().await.unwrap_or(None) {
        let line = line.trim().to_string();
        if line.is_empty() { continue; }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let method = req["method"].as_str().unwrap_or("");
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let is_notification = req.get("id").is_none();

        let result = match method {
            "initialize" => json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "wt-trade-ia", "version": wt_core::version() },
                "instructions": "Leitura irrestrita de mercado; operação sempre governada (proposta → risco → aprovação humana → execução demo)."
            }),
            "tools/list" => tools_list(),
            "tools/call" => {
                let name = req["params"]["name"].as_str().unwrap_or("");
                let args = req["params"]["arguments"].clone();
                let v = server.handle_tool(name, args).await;
                json!({ "content": [{ "type": "text", "text": v.to_string() }], "isError": v.get("error").is_some() })
            }
            "ping" => json!({}),
            other => {
                if is_notification { Value::Null }
                else { json!({ "error": format!("método desconhecido: {other}") }) }
            }
        };

        if !is_notification {
            let resp = json!({ "jsonrpc": "2.0", "id": id, "result": result });
            let mut out = serde_json::to_string(&resp).unwrap_or_default();
            out.push('\n');
            if writer.write_all(out.as_bytes()).await.is_err() { break; }
            let _ = writer.flush().await;
        }
    }
}