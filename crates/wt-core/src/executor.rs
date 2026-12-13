//! Executor de ordens atrás do workflow governado (Etapa 4).
//!
//! Ordem das checagens antes de cada envio, todas no núcleo e fail-closed:
//! 1. kill switch liberado;
//! 2. intenção em `Approved` (aprovada pelo operador na tela);
//! 3. roteamento da corretora disponível;
//! 4. limites de execução (`ExecutionLimits`) com posição, resultado do dia,
//!    ordens no último minuto, lista de ativos e horário;
//! 5. checagem seca na corretora;
//! 6. marca atômica `Approved → Submitting` (cada intenção vira no máximo
//!    uma ordem) e só então envia.
//!
//! Erro depois do envio deixa a intenção em `Unknown`: a ordem pode ter
//! chegado; nada reenvia sozinho, a reconciliação decide.
//!
//! O kill switch acionado (`trip_kill_switch`) bloqueia a operação e cancela
//! todas as ordens abertas na corretora.

use async_trait::async_trait;
use serde_json::Value;

use crate::connectors::Mt5McpConnector;
use crate::governance::limits::{ExecutionLimits, SendContext};
use crate::governance::store::GovernanceStore;
use crate::governance::types::*;
use crate::orders::{Broker, OrderEngine, OrderRequest, OrderStatus};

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
    /// Roteamento de ordens disponível agora? `Err` = não envia.
    async fn routing_ok(&self) -> Result<(), GatewayError>;
    /// Posição líquida no ativo (compra positiva, venda negativa).
    async fn net_position(&self, symbol: &str) -> Result<i64, GatewayError>;
    /// Cancela todas as ordens abertas (pendentes) na conta. Devolve quantas.
    async fn cancel_all_orders(&self) -> Result<u32, GatewayError>;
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
    pub(crate) fn lots_of(intent_quantity: i64) -> Result<f64, GatewayError> {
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

    async fn routing_ok(&self) -> Result<(), GatewayError> {
        // A conta precisa responder e não pode dizer que a negociação está
        // desligada. Campos conferidos se existirem; ausentes não liberam
        // nada sozinhos, a checagem seca do envio também precisa passar.
        let v = self
            .connector
            .tool("get_trading_account_info", serde_json::json!({}))
            .await
            .map_err(|e| GatewayError::Source(format!("conta sem resposta: {e}")))?;
        for key in ["/account/trade_allowed", "/account/trade_expert", "/terminal/connected"] {
            if v.pointer(key).and_then(Value::as_bool) == Some(false) {
                return Err(GatewayError::Broker(format!("{key} = false")));
            }
        }
        Ok(())
    }

    async fn net_position(&self, symbol: &str) -> Result<i64, GatewayError> {
        let v = self.open_positions().await?;
        let positions = v
            .get("positions")
            .and_then(Value::as_array)
            .ok_or_else(|| GatewayError::Source("posições ausentes na resposta".into()))?;
        net_position_of(positions, symbol)
    }

    async fn cancel_all_orders(&self) -> Result<u32, GatewayError> {
        // Hoje a WR só envia ordem a mercado pelo MT5, então não deixa
        // ordem pendente. O nome da ferramenta de cancelamento do MCP do MT5
        // ainda não foi confirmado: falha alto em vez de fingir sucesso.
        Err(GatewayError::Broker(
            "cancelamento em massa não implementado no conector MT5 (confirmar ferramenta)".into(),
        ))
    }
}

/// Soma a posição líquida de um ativo a partir da lista do MT5
/// (`symbol`, `volume`, `type`/`action` = buy|sell). Item ilegível = erro.
pub fn net_position_of(positions: &[Value], symbol: &str) -> Result<i64, GatewayError> {
    let mut net = 0i64;
    for p in positions {
        let ps = p.get("symbol").and_then(Value::as_str).unwrap_or("");
        if !ps.eq_ignore_ascii_case(symbol) {
            continue;
        }
        let side = p
            .get("type")
            .or_else(|| p.get("action"))
            .and_then(Value::as_str)
            .map(str::to_lowercase)
            .ok_or_else(|| GatewayError::Source(format!("posição sem lado: {p}")))?;
        let vol = p
            .get("volume")
            .and_then(Value::as_f64)
            .ok_or_else(|| GatewayError::Source(format!("posição sem volume: {p}")))?;
        if vol.fract() != 0.0 || vol < 0.0 {
            return Err(GatewayError::Source(format!("volume não inteiro: {vol}")));
        }
        let q = vol as i64;
        net += match side.as_str() {
            s if s.contains("buy") => q,
            s if s.contains("sell") => -q,
            other => return Err(GatewayError::Source(format!("lado desconhecido: {other}"))),
        };
    }
    Ok(net)
}

/// Executor governado: une store + corretora + limites. A intenção aprovada
/// vira uma ordem pelo `OrderEngine`; o estado da ordem segue depois por
/// relatos da corretora, separado do estado da intenção.
pub struct GovernedExecutor<'a, B: Broker + ?Sized> {
    store: &'a GovernanceStore,
    broker: &'a B,
    limits: ExecutionLimits,
}

impl<'a, B: Broker + ?Sized> GovernedExecutor<'a, B> {
    pub fn new(store: &'a GovernanceStore, broker: &'a B, limits: ExecutionLimits) -> Self {
        Self { store, broker, limits }
    }

    fn blocked(&self, event: &str, intent_id: &str, why: &str) -> Result<(), GovernanceError> {
        self.store.audit_public(event, &format!("{intent_id}: {why}"))
    }

    /// Executa uma intenção APROVADA. Nunca envia duas vezes a mesma intenção.
    pub async fn execute(&self, intent_id: &str) -> Result<ExecutionResult, GovernanceError> {
        self.execute_at(intent_id, chrono::Utc::now()).await
    }

    /// Igual a `execute`, com o relógio injetado (testes de horário).
    pub async fn execute_at(
        &self,
        intent_id: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<ExecutionResult, GovernanceError> {
        // 1. kill switch (fail-closed)
        if !self.store.kill_switch_enabled()? {
            self.blocked("exec-blocked-killswitch", intent_id, "kill switch")?;
            return Err(GovernanceError::KillSwitchOff);
        }

        // 2. intenção existe e está Approved
        match self.store.intent_status(intent_id)? {
            IntentStatus::Approved => {}
            IntentStatus::Executed | IntentStatus::Submitting | IntentStatus::Unknown => {
                return Err(GovernanceError::AlreadySubmitted(intent_id.to_string()))
            }
            _ => return Err(GovernanceError::NotDraft(intent_id.to_string())),
        }
        let (symbol, side, quantity) = self.intent_fields(intent_id)?;
        let req = OrderRequest {
            client_id: intent_id.to_string(),
            symbol: symbol.clone(),
            side,
            quantity,
            spec: self.store.intent_spec(intent_id)?,
        };
        req.validate().map_err(GovernanceError::OrderState)?;
        if !self.broker.supports(req.spec.order_type) {
            self.blocked("exec-blocked-type", intent_id, req.spec.order_type.as_str())?;
            return Err(GovernanceError::OrderState(format!(
                "{} não envia ordem {}",
                self.broker.name(),
                req.spec.order_type.as_str()
            )));
        }

        // 3. roteamento
        if let Err(e) = self.broker.routing_ok().await {
            self.blocked("exec-blocked-routing", intent_id, &e.to_string())?;
            return Err(GovernanceError::RoutingDown(e.to_string()));
        }

        // 4. limites com o estado atual da conta (dado ausente = não envia)
        let position = self.broker.position(&symbol).await.map_err(|e| {
            let _ = self.blocked("exec-blocked-no-position", intent_id, &e.to_string());
            GovernanceError::LimitBreached(vec![format!("posição indisponível: {e}")])
        })?;
        let equity = self.broker.equity_micros().await.map_err(|e| {
            let _ = self.blocked("exec-blocked-no-equity", intent_id, &e.to_string());
            GovernanceError::LimitBreached(vec![format!("patrimônio indisponível: {e}")])
        })?;
        let day = self.limits.trading_day(now);
        let day_start = self.store.day_start_equity(&day, equity)?;
        let ctx = SendContext {
            symbol: symbol.clone(),
            side,
            quantity,
            current_position: position.net_qty,
            day_pnl_micros: equity - day_start,
            orders_last_minute: self.store.sends_last_minute()?,
            now,
        };
        let breaches = self.limits.check(&ctx);
        if !breaches.is_empty() {
            self.blocked("exec-blocked-limits", intent_id, &breaches.join("; "))?;
            return Err(GovernanceError::LimitBreached(breaches));
        }

        // 5. checagem seca antes de enviar (intenção continua Approved)
        if let Err(e) = self.broker.check(&req).await {
            self.blocked("exec-check-failed", intent_id, &e.to_string())?;
            return Ok(ExecutionResult::Failed { intent_id: intent_id.to_string(), reason: e.to_string() });
        }

        // 6. envio único: marca atômica antes de chamar a corretora
        self.store.claim_for_send(intent_id, &symbol, side, quantity)?;
        let engine = OrderEngine::new(self.store, self.broker);
        let order = match engine.submit(&req, Some(intent_id)).await {
            Ok(o) => o,
            Err(e) => {
                // falha antes de qualquer envio (ex.: banco); a ordem pode não
                // existir, mas por segurança fica em dúvida e não reenvia
                self.store.finish_send(intent_id, IntentStatus::Unknown, None)?;
                self.store.audit_public("exec-unknown", &format!("{intent_id}: {e}"))?;
                return Err(e);
            }
        };
        let broker_ref = order.broker_id.clone().unwrap_or_else(|| order.client_id.clone());
        match order.status {
            OrderStatus::Rejected => {
                let why = order.text.clone().unwrap_or_default();
                self.store.finish_send(intent_id, IntentStatus::Rejected, None)?;
                self.store.audit_public("exec-rejected", &format!("{intent_id}: {why}"))?;
                Ok(ExecutionResult::Failed {
                    intent_id: intent_id.to_string(),
                    reason: format!("recusada pela corretora: {why}"),
                })
            }
            OrderStatus::Unknown => {
                let why = order.text.clone().unwrap_or_default();
                self.store.finish_send(intent_id, IntentStatus::Unknown, None)?;
                self.store.audit_public("exec-unknown", &format!("{intent_id}: {why}"))?;
                Ok(ExecutionResult::Failed {
                    intent_id: intent_id.to_string(),
                    reason: format!("{why} (estado desconhecido: conferir na corretora, não reenviar)"),
                })
            }
            _ => {
                self.store.finish_send(intent_id, IntentStatus::Executed, Some(&broker_ref))?;
                self.store.audit_public("exec-submitted", &format!("{intent_id}: {broker_ref}"))?;
                Ok(ExecutionResult::Submitted { intent_id: intent_id.to_string(), broker_ref })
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

/// Resultado de acionar o kill switch.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TripReport {
    pub blocked: bool,
    pub cancelled: Option<u32>,
    pub cancel_error: Option<String>,
}

/// Aciona o kill switch: bloqueia primeiro (nada novo sai) e depois cancela
/// todas as ordens abertas. O bloqueio vale mesmo se o cancelamento falhar.
pub async fn trip_kill_switch<B: Broker + ?Sized>(
    store: &GovernanceStore,
    broker: &B,
    reason: &str,
) -> Result<TripReport, GovernanceError> {
    store.kill_switch_block(reason)?;
    match OrderEngine::new(store, broker).cancel_all(None).await {
        Ok(n) => {
            store.audit_public("kill-switch-cancel-all", &n.to_string())?;
            Ok(TripReport { blocked: true, cancelled: Some(n), cancel_error: None })
        }
        Err(e) => {
            store.audit_public("kill-switch-cancel-failed", &e.to_string())?;
            Ok(TripReport { blocked: true, cancelled: None, cancel_error: Some(e.to_string()) })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::governance::store::Role;
    use crate::orders::GatewayBroker;
    use async_trait::async_trait;
    use chrono::TimeZone;
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
    use std::sync::Mutex;

    struct FakeGateway {
        check_ok: bool,
        send_ok: bool,
        routing: AtomicBool,
        position: AtomicI64,
        equity: AtomicI64,
        open_orders: AtomicU32,
        sent: Mutex<Vec<(String, String, f64, String)>>,
    }

    impl FakeGateway {
        fn ok() -> Self {
            Self {
                check_ok: true,
                send_ok: true,
                routing: AtomicBool::new(true),
                position: AtomicI64::new(0),
                equity: AtomicI64::new(100_000_000_000),
                open_orders: AtomicU32::new(0),
                sent: Default::default(),
            }
        }
        fn sent(&self) -> usize {
            self.sent.lock().unwrap().len()
        }
    }

    #[async_trait]
    impl OrderGateway for FakeGateway {
        async fn check_market_order(&self, _s: &str, _side: &str, _l: f64)
            -> Result<Value, GatewayError> {
            if self.check_ok { Ok(serde_json::json!({"ok": true})) }
            else { Err(GatewayError::Broker("trading is not permitted".into())) }
        }
        async fn send_market_order(&self, s: &str, side: &str, l: f64, c: &str)
            -> Result<Value, GatewayError> {
            self.sent.lock().unwrap().push((s.into(), side.into(), l, c.into()));
            if self.send_ok {
                Ok(serde_json::json!({"order": {"ticket": "12345"}}))
            } else { Err(GatewayError::Source("tempo esgotado".into())) }
        }
        async fn open_positions(&self) -> Result<Value, GatewayError> { Ok(serde_json::json!({"positions": []})) }
        async fn close_position(&self, _s: &str, _t: &str) -> Result<Value, GatewayError> { Ok(serde_json::json!({"ok": true})) }
        async fn account_equity_micros(&self) -> Result<i64, GatewayError> { Ok(self.equity.load(Ordering::SeqCst)) }
        async fn routing_ok(&self) -> Result<(), GatewayError> {
            if self.routing.load(Ordering::SeqCst) { Ok(()) }
            else { Err(GatewayError::Source("roteamento desconectado".into())) }
        }
        async fn net_position(&self, _s: &str) -> Result<i64, GatewayError> { Ok(self.position.load(Ordering::SeqCst)) }
        async fn cancel_all_orders(&self) -> Result<u32, GatewayError> {
            Ok(self.open_orders.swap(0, Ordering::SeqCst))
        }
    }

    fn limits() -> ExecutionLimits {
        ExecutionLimits {
            max_qty_per_order: 2,
            max_position_per_symbol: 2,
            max_daily_loss_micros: 500_000_000,
            max_orders_per_minute: 5,
            allowed_symbols: vec!["WDOF27".into()],
            ..ExecutionLimits::default()
        }
    }

    /// Segunda 14/12/2026, 11:00 em Brasília.
    fn pregao() -> chrono::DateTime<chrono::Utc> {
        chrono::Utc.with_ymd_and_hms(2026, 12, 14, 14, 0, 0).unwrap()
    }

    fn intent(id: &str, qty: i64) -> OrderIntent {
        OrderIntent {
            spec: Default::default(),
            id: id.into(),
            proposal_id: format!("p-{id}"),
            symbol: "WDOF27".into(),
            side: Side::Buy,
            quantity: qty,
            notional_micros: 57_000_000_000,
            status: IntentStatus::Approved,
            created_at: "2026-12-14T12:00:00Z".into(),
        }
    }

    fn setup() -> (GovernanceStore, OrderIntent) {
        let store = GovernanceStore::open(":memory:", Role::Operator).unwrap();
        store.kill_switch_release().unwrap();
        let i = intent("oi-teste", 1);
        store.insert_intent(&i).unwrap();
        (store, i)
    }

    #[tokio::test]
    async fn kill_switch_bloqueia_execucao() {
        let (store, intent) = setup();
        store.kill_switch_block("teste").unwrap();
        let gw = FakeGateway::ok();
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        let r = ex.execute_at(&intent.id, pregao()).await;
        assert!(matches!(r, Err(GovernanceError::KillSwitchOff)));
        assert_eq!(gw.sent(), 0);
    }

    #[tokio::test]
    async fn fluxo_feliz_envia_uma_vez() {
        let (store, intent) = setup();
        let gw = FakeGateway::ok();
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        match ex.execute_at(&intent.id, pregao()).await.unwrap() {
            ExecutionResult::Submitted { broker_ref, .. } => assert_eq!(broker_ref, "12345"),
            other => panic!("{other:?}"),
        }
        // segunda chamada não reenvia
        let r = ex.execute_at(&intent.id, pregao()).await;
        assert!(matches!(r, Err(GovernanceError::AlreadySubmitted(_))));
        assert_eq!(gw.sent(), 1);
        assert_eq!(store.intent_status(&intent.id).unwrap(), IntentStatus::Executed);
        // o id da intenção vai no comentário da ordem (reconciliação)
        assert_eq!(gw.sent.lock().unwrap()[0].3, "oi-teste");
    }

    #[tokio::test]
    async fn erro_no_envio_vira_desconhecido_e_nao_reenvia() {
        let (store, intent) = setup();
        let gw = FakeGateway { send_ok: false, ..FakeGateway::ok() };
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        match ex.execute_at(&intent.id, pregao()).await.unwrap() {
            ExecutionResult::Failed { reason, .. } => assert!(reason.contains("desconhecido")),
            other => panic!("{other:?}"),
        }
        assert_eq!(store.intent_status(&intent.id).unwrap(), IntentStatus::Unknown);
        let r = ex.execute_at(&intent.id, pregao()).await;
        assert!(matches!(r, Err(GovernanceError::AlreadySubmitted(_))));
        assert_eq!(gw.sent(), 1);
    }

    #[tokio::test]
    async fn marca_atomica_impede_envio_duplo() {
        let (store, intent) = setup();
        // outra chamada já marcou o envio
        store.claim_for_send(&intent.id, "WDOF27", Side::Buy, 1).unwrap();
        assert!(matches!(
            store.claim_for_send(&intent.id, "WDOF27", Side::Buy, 1),
            Err(GovernanceError::AlreadySubmitted(_))
        ));
        let gw = FakeGateway::ok();
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        assert!(matches!(
            ex.execute_at(&intent.id, pregao()).await,
            Err(GovernanceError::AlreadySubmitted(_))
        ));
        assert_eq!(gw.sent(), 0);
    }

    #[tokio::test]
    async fn intent_draft_nao_executa() {
        let store = GovernanceStore::open(":memory:", Role::Operator).unwrap();
        store.kill_switch_release().unwrap();
        let i = OrderIntent { status: IntentStatus::Draft, ..intent("oi-d", 1) };
        store.insert_intent(&i).unwrap();
        let gw = FakeGateway::ok();
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        let r = ex.execute_at(&i.id, pregao()).await;
        assert!(matches!(r, Err(GovernanceError::NotDraft(_))));
        assert_eq!(gw.sent(), 0);
    }

    #[tokio::test]
    async fn roteamento_caido_nao_envia() {
        let (store, intent) = setup();
        let gw = FakeGateway::ok();
        gw.routing.store(false, Ordering::SeqCst);
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        assert!(matches!(ex.execute_at(&intent.id, pregao()).await, Err(GovernanceError::RoutingDown(_))));
        assert_eq!(gw.sent(), 0);
        // intenção continua Approved para enviar quando voltar
        assert_eq!(store.intent_status(&intent.id).unwrap(), IntentStatus::Approved);
    }

    #[tokio::test]
    async fn limite_de_quantidade_bloqueia() {
        let store = GovernanceStore::open(":memory:", Role::Operator).unwrap();
        store.kill_switch_release().unwrap();
        let i = intent("oi-grande", 3);
        store.insert_intent(&i).unwrap();
        let gw = FakeGateway::ok();
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        match ex.execute_at(&i.id, pregao()).await {
            Err(GovernanceError::LimitBreached(r)) => assert!(r.iter().any(|x| x.contains("por ordem"))),
            other => panic!("{other:?}"),
        }
        assert_eq!(gw.sent(), 0);
    }

    #[tokio::test]
    async fn limite_de_posicao_bloqueia() {
        let (store, intent) = setup();
        let gw = FakeGateway::ok();
        gw.position.store(2, Ordering::SeqCst);
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        assert!(matches!(ex.execute_at(&intent.id, pregao()).await, Err(GovernanceError::LimitBreached(_))));
        assert_eq!(gw.sent(), 0);
    }

    #[tokio::test]
    async fn perda_diaria_bloqueia() {
        let store = GovernanceStore::open(":memory:", Role::Operator).unwrap();
        store.kill_switch_release().unwrap();
        // patrimônio de abertura do dia: R$ 100.000
        store.day_start_equity("2026-12-14", 100_000_000_000).unwrap();
        let i = intent("oi-perda", 1);
        store.insert_intent(&i).unwrap();
        let gw = FakeGateway::ok();
        gw.equity.store(99_400_000_000, Ordering::SeqCst); // -R$ 600
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        match ex.execute_at(&i.id, pregao()).await {
            Err(GovernanceError::LimitBreached(r)) => assert!(r.iter().any(|x| x.contains("perda do dia"))),
            other => panic!("{other:?}"),
        }
        assert_eq!(gw.sent(), 0);
    }

    #[tokio::test]
    async fn ordens_por_minuto_bloqueia() {
        let store = GovernanceStore::open(":memory:", Role::Operator).unwrap();
        store.kill_switch_release().unwrap();
        let l = ExecutionLimits { max_orders_per_minute: 2, ..limits() };
        let gw = FakeGateway::ok();
        for n in 0..3 {
            let i = intent(&format!("oi-{n}"), 1);
            store.insert_intent(&i).unwrap();
            let br = GatewayBroker::new(&gw);
            let ex = GovernedExecutor::new(&store, &br, l.clone());
            let r = ex.execute_at(&i.id, pregao()).await;
            if n < 2 {
                assert!(r.is_ok(), "{r:?}");
                // zera posição para isolar o limite de ritmo
                gw.position.store(0, Ordering::SeqCst);
            } else {
                match r {
                    Err(GovernanceError::LimitBreached(v)) => assert!(v.iter().any(|x| x.contains("minuto"))),
                    other => panic!("{other:?}"),
                }
            }
        }
        assert_eq!(gw.sent(), 2);
    }

    #[tokio::test]
    async fn ativo_fora_da_lista_e_fora_do_horario() {
        let store = GovernanceStore::open(":memory:", Role::Operator).unwrap();
        store.kill_switch_release().unwrap();
        let i = OrderIntent { symbol: "PETR4".into(), ..intent("oi-petr", 1) };
        store.insert_intent(&i).unwrap();
        let gw = FakeGateway::ok();
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        let sabado = chrono::Utc.with_ymd_and_hms(2026, 12, 12, 14, 0, 0).unwrap();
        match ex.execute_at(&i.id, sabado).await {
            Err(GovernanceError::LimitBreached(r)) => {
                assert!(r.iter().any(|x| x.contains("fora da lista")));
                assert!(r.iter().any(|x| x.contains("horário")));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(gw.sent(), 0);
    }

    #[tokio::test]
    async fn checagem_falha_vira_failed_auditable() {
        let (store, intent) = setup();
        let gw = FakeGateway { check_ok: false, ..FakeGateway::ok() };
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        match ex.execute_at(&intent.id, pregao()).await.unwrap() {
            ExecutionResult::Failed { reason, .. } => assert!(reason.contains("not permitted")),
            other => panic!("{other:?}"),
        }
        assert_eq!(gw.sent(), 0);
        assert_eq!(store.intent_status(&intent.id).unwrap(), IntentStatus::Approved);
    }

    #[tokio::test]
    async fn kill_switch_acionado_cancela_ordens_abertas() {
        let (store, intent) = setup();
        let gw = FakeGateway::ok();
        gw.open_orders.store(3, Ordering::SeqCst);
        let rep = trip_kill_switch(&store, &GatewayBroker::new(&gw), "operador").await.unwrap();
        assert!(rep.blocked);
        assert_eq!(rep.cancelled, Some(3));
        assert!(!store.kill_switch_enabled().unwrap());
        // nada sai depois
        let br = GatewayBroker::new(&gw);
        let ex = GovernedExecutor::new(&store, &br, limits());
        assert!(matches!(ex.execute_at(&intent.id, pregao()).await, Err(GovernanceError::KillSwitchOff)));
        assert_eq!(gw.sent(), 0);
    }

    #[tokio::test]
    async fn agente_aciona_kill_switch_mas_nao_religa() {
        let path = std::env::temp_dir().join(format!("wt-exec-ks-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let op = GovernanceStore::open(&path, Role::Operator).unwrap();
        op.kill_switch_release().unwrap();
        let agent = GovernanceStore::open(&path, Role::Agent).unwrap();
        let gw = FakeGateway::ok();
        trip_kill_switch(&agent, &GatewayBroker::new(&gw), "agente").await.unwrap();
        assert!(matches!(agent.kill_switch_release(), Err(GovernanceError::OperatorOnly(_))));
        assert!(!op.kill_switch_enabled().unwrap());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn posicao_liquida_do_mt5() {
        let ps = vec![
            serde_json::json!({"symbol": "WDOF27", "type": "buy", "volume": 3.0}),
            serde_json::json!({"symbol": "WDOF27", "action": "SELL", "volume": 1.0}),
            serde_json::json!({"symbol": "WINZ26", "type": "buy", "volume": 5.0}),
        ];
        assert_eq!(net_position_of(&ps, "wdof27").unwrap(), 2);
        let ruim = vec![serde_json::json!({"symbol": "WDOF27", "volume": 1.0})];
        assert!(net_position_of(&ruim, "WDOF27").is_err());
        let fracao = vec![serde_json::json!({"symbol": "WDOF27", "type": "buy", "volume": 0.5})];
        assert!(net_position_of(&fracao, "WDOF27").is_err());
    }

    #[test]
    fn quantidade_validada() {
        assert!(Mt5OrderGateway::lots_of(100).is_ok());
        assert_eq!(Mt5OrderGateway::lots_of(100).unwrap(), 100.0);
        assert!(Mt5OrderGateway::lots_of(0).is_err());
        assert!(Mt5OrderGateway::lots_of(-100).is_err());
    }
}
