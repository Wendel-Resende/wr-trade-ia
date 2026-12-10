//! Executor de ordens atrás do workflow governado (Etapa 4).
//!
//! Regras: só executa intenção `Approved`; kill switch obrigatório;
//! execução única por intenção; tudo auditado. Gateway é um trait para
//! permitir testes sem broker.

use async_trait::async_trait;
use serde_json::Value;

use crate::connectors::Mt5McpConnector;
use crate::governance::killswitch::KillSwitch;
use crate::governance::store::GovernanceStore;
use crate::governance::types::*;

#[derive(Debug, thiserror::Error)]
pub enum GatewayError {
    #[error("fonte: {0}")]
    Source(String),
    #[error("broker recusou: {0}")]
    Broker(String),
}

impl From<GatewayError> for GovernanceError {
    fn from(e: GatewayError) -> Self {
        GovernanceError::Gateway(e.to_string())
    }
}

/// Contrato do executor de ordens (MT5 hoje; outros amanhã).
#[async_trait]
pub trait OrderGateway: Send + Sync {
    /// Checagem seca (não envia nada).
    async fn check_market_order(&self, symbol: &str, side: &str, lots: f64)
        -> Result<Value, GatewayError>;
    async fn send_market_order(&self, symbol: &str, side: &str, lots: f64, comment: &str)
        -> Result<Value, GatewayError>;
    async fn open_positions(&self) -> Result<Value, GatewayError>;
    async fn close_position(&self, symbol: &str, ticket: &str) -> Result<Value, GatewayError>;
    /// Equity da conta em micros (para o contexto de risco).
    async fn account_equity_micros(&self) -> Result<i64, GatewayError>;
}

/// Gateway real via MCP do MT5. `quantity` do intent é em centilotes
/// (100 = 1,00 lote), porta da precisão i64 do domínio.
pub struct Mt5OrderGateway {
    connector: Mt5McpConnector,
}

impl Mt5OrderGateway {
    pub fn new(connector: Mt5McpConnector) -> Self {
        Self { connector }
    }

    /// quantity = unidades (ações/contratos); volume do broker na mesma unidade.
    fn lots_of(intent_quantity: i64) -> Result<f64, GatewayError> {
        if intent_quantity <= 0 {
            return Err(GatewayError::Broker(format!(
                "quantidade {intent_quantity} inválida (deve ser > 0)"
            )));
        }
        Ok(intent_quantity as f64)
    }
}

#[async_trait]
impl OrderGateway for Mt5OrderGateway {
    async fn check_market_order(&self, symbol: &str, side: &str, lots: f64)
        -> Result<Value, GatewayError> {
        self.connector
            .tool("trade_check_market_order", serde_json::json!({
                "symbol": symbol, "type": side, "volume": lots
            }))
            .await
            .map_err(|e| GatewayError::Source(e.to_string()))
    }

    async fn send_market_order(&self, symbol: &str, side: &str, lots: f64, comment: &str)
        -> Result<Value, GatewayError> {
        self.connector
            .tool("trade_send_market_order", serde_json::json!({
                "symbol": symbol, "type": side, "volume": lots,
                "comment": comment.chars().take(31).collect::<String>()
            }))
            .await
            .map_err(|e| GatewayError::Source(e.to_string()))
    }

    async fn open_positions(&self) -> Result<Value, GatewayError> {
        self.connector
            .tool("get_trading_open_positions", serde_json::json!({ "include_orders": false }))
            .await
            .map_err(|e| GatewayError::Source(e.to_string()))
    }

    async fn close_position(&self, symbol: &str, ticket: &str) -> Result<Value, GatewayError> {
        self.connector
            .tool("trade_close_single_position", serde_json::json!({
                "symbol": symbol, "position_ticket": ticket
            }))
            .await
            .map_err(|e| GatewayError::Source(e.to_string()))
    }

    async fn account_equity_micros(&self) -> Result<i64, GatewayError> {
        let v = self
            .connector
            .tool("get_trading_account_info", serde_json::json!({}))
            .await
            .map_err(|e| GatewayError::Source(e.to_string()))?;
        let equity = v
            .pointer("/account/equity")
            .and_then(Value::as_f64)
            .ok_or_else(|| GatewayError::Source("equity ausente".into()))?;
        Ok(crate::model::to_micros(equity))
    }
}

/// Executor governado: une store + gateway + kill switch.
pub struct GovernedExecutor<'a, G: OrderGateway> {
    store: &'a GovernanceStore,
    gateway: &'a G,
}

impl<'a, G: OrderGateway> GovernedExecutor<'a, G> {
    pub fn new(store: &'a GovernanceStore, gateway: &'a G) -> Self {
        Self { store, gateway }
    }

    /// Executa uma intenção previamente APROVADA. Idempotente por estado:
    /// intenção já `Executed` não reexecuta (retorna o resultado gravado).
    pub async fn execute(&self, intent_id: &str) -> Result<ExecutionResult, GovernanceError> {
        // 1. kill switch (fail-closed)
        if !KillSwitch::new(&self.store.conn).is_enabled()? {
            self.store.audit_public("exec-blocked-killswitch", intent_id)?;
            return Err(GovernanceError::KillSwitchOff);
        }

        // 2. intenção existe e está Approved
        let status = self.store.intent_status(intent_id)?;
        match status {
            IntentStatus::Executed => {
                return Ok(ExecutionResult::Submitted {
                    intent_id: intent_id.to_string(),
                    broker_ref: "já executada (idempotente)".into(),
                })
            }
            IntentStatus::Approved => {}
            _ => return Err(GovernanceError::NotDraft(intent_id.to_string())),
        }

        // 3. dados da intenção
        let (symbol, side, quantity) = self.intent_fields(intent_id)?;
        let side_str = if side == Side::Buy { "buy" } else { "sell" };
        let lots = Mt5OrderGateway::lots_of(quantity)?;

        // 4. checagem seca antes de enviar
        if let Err(e) = self.gateway.check_market_order(&symbol, side_str, lots).await {
            self.store.audit_public("exec-check-failed", &format!("{intent_id}: {e}"))?;
            return Ok(ExecutionResult::Failed { intent_id: intent_id.to_string(), reason: e.to_string() });
        }

        // 5. envio
        match self.gateway.send_market_order(&symbol, side_str, lots, "wr-trade-ia").await {
            Ok(v) => {
                let broker_ref = v
                    .pointer("/order")
                    .and_then(|o| o.get("ticket").or_else(|| o.get("id")))
                    .map(|t| {
                        t.as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| t.to_string())
                    })
                    .unwrap_or_else(|| v.to_string().chars().take(80).collect());
                self.store.set_intent_status(intent_id, IntentStatus::Executed)?;
                self.store.audit_public("exec-submitted", &format!("{intent_id}: {broker_ref}"))?;
                Ok(ExecutionResult::Submitted { intent_id: intent_id.to_string(), broker_ref })
            }
            Err(e) => {
                self.store.audit_public("exec-failed", &format!("{intent_id}: {e}"))?;
                Ok(ExecutionResult::Failed { intent_id: intent_id.to_string(), reason: e.to_string() })
            }
        }
    }

    fn intent_fields(&self, intent_id: &str) -> Result<(String, Side, i64), GovernanceError> {
        let (symbol, side, quantity): (String, String, i64) = self
            .store
            .conn
            .query_row(
                "SELECT symbol, side, quantity FROM governance_order_intents WHERE id = ?1",
                [intent_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|_| GovernanceError::NotDraft(intent_id.to_string()))?;
        let side = if side == "buy" { Side::Buy } else { Side::Sell };
        Ok((symbol, side, quantity))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;

    struct FakeGateway {
        check_ok: bool,
        send_ok: bool,
        sent: std::sync::Mutex<Vec<(String, String, f64)>>,
    }

    #[async_trait]
    impl OrderGateway for FakeGateway {
        async fn check_market_order(&self, _s: &str, _side: &str, _l: f64)
            -> Result<Value, GatewayError> {
            if self.check_ok { Ok(serde_json::json!({"ok": true})) }
            else { Err(GatewayError::Broker("trading is not permitted".into())) }
        }
        async fn send_market_order(&self, s: &str, side: &str, l: f64, _c: &str)
            -> Result<Value, GatewayError> {
            if self.send_ok {
                self.sent.lock().unwrap().push((s.into(), side.into(), l));
                Ok(serde_json::json!({"order": {"ticket": "12345"}}))
            } else { Err(GatewayError::Broker("recusado".into())) }
        }
        async fn open_positions(&self) -> Result<Value, GatewayError> { Ok(serde_json::json!({"positions": []})) }
        async fn close_position(&self, _s: &str, _t: &str) -> Result<Value, GatewayError> { Ok(serde_json::json!({"ok": true})) }
        async fn account_equity_micros(&self) -> Result<i64, GatewayError> { Ok(100_000_000_000) }
    }

    fn setup() -> (GovernanceStore, OrderIntent) {
        let store = GovernanceStore::open(":memory:").unwrap();
        KillSwitch::new(&store.conn).set_enabled(true).unwrap();
        let intent = OrderIntent {
            id: "oi-teste".into(),
            proposal_id: "p-teste".into(),
            symbol: "WDOF27".into(),
            side: Side::Buy,
            quantity: 100, // 1,00 lote
            notional_micros: 57_000_000_000,
            status: IntentStatus::Approved,
            created_at: "2026-12-10T12:00:00Z".into(),
        };
        store.insert_intent(&intent).unwrap();
        (store, intent)
    }

    #[tokio::test]
    async fn kill_switch_bloqueia_execucao() {
        let (store, intent) = setup();
        KillSwitch::new(&store.conn).set_enabled(false).unwrap();
        let gw = FakeGateway { check_ok: true, send_ok: true, sent: Default::default() };
        let ex = GovernedExecutor::new(&store, &gw);
        let r = ex.execute(&intent.id).await;
        assert!(matches!(r, Err(GovernanceError::KillSwitchOff)));
        assert!(gw.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn fluxo_feliz_envia_uma_vez() {
        let (store, intent) = setup();
        let gw = FakeGateway { check_ok: true, send_ok: true, sent: Default::default() };
        let ex = GovernedExecutor::new(&store, &gw);
        match ex.execute(&intent.id).await.unwrap() {
            ExecutionResult::Submitted { broker_ref, .. } => assert_eq!(broker_ref, "12345"),
            other => panic!("{other:?}"),
        }
        // idempotente: segunda chamada não reenvia
        ex.execute(&intent.id).await.unwrap();
        assert_eq!(gw.sent.lock().unwrap().len(), 1);
        assert_eq!(store.intent_status(&intent.id).unwrap(), IntentStatus::Executed);
    }

    #[tokio::test]
    async fn intent_draft_nao_executa() {
        let (store, intent) = setup();
        store.set_intent_status(&intent.id, IntentStatus::Draft).unwrap();
        let gw = FakeGateway { check_ok: true, send_ok: true, sent: Default::default() };
        let ex = GovernedExecutor::new(&store, &gw);
        let r = ex.execute(&intent.id).await;
        assert!(matches!(r, Err(GovernanceError::NotDraft(_))));
        assert!(gw.sent.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn checagem_falha_vira_failed_auditable() {
        let (store, intent) = setup();
        let gw = FakeGateway { check_ok: false, send_ok: true, sent: Default::default() };
        let ex = GovernedExecutor::new(&store, &gw);
        match ex.execute(&intent.id).await.unwrap() {
            ExecutionResult::Failed { reason, .. } => assert!(reason.contains("not permitted")),
            other => panic!("{other:?}"),
        }
        assert!(gw.sent.lock().unwrap().is_empty());
        // intenção continua Approved (não queimou)
        assert_eq!(store.intent_status(&intent.id).unwrap(), IntentStatus::Approved);
    }

    #[test]
    fn quantidade_validada() {
        assert!(Mt5OrderGateway::lots_of(100).is_ok());
        assert_eq!(Mt5OrderGateway::lots_of(100).unwrap(), 100.0);
        assert!(Mt5OrderGateway::lots_of(0).is_err());
        assert!(Mt5OrderGateway::lots_of(-100).is_err());
    }
}