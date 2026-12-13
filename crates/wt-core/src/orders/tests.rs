//! Testes do motor de ordens com uma corretora falsa em memória.

use std::sync::Mutex;

use async_trait::async_trait;

use super::*;
use crate::executor::GovernedExecutor;
use crate::governance::limits::ExecutionLimits;
use crate::governance::store::{GovernanceStore, Role};
use crate::governance::types::*;

#[derive(Default)]
struct FakeBroker {
    /// próxima resposta do envio
    submit_err: Mutex<Option<BrokerError>>,
    cancel_err: Mutex<Option<BrokerError>>,
    next_id: Mutex<u64>,
    sent: Mutex<Vec<OrderRequest>>,
    cancels: Mutex<Vec<String>>,
    modifies: Mutex<Vec<(String, ModifyRequest)>>,
    book: Mutex<Vec<OrderReport>>,
    queue: Mutex<Vec<OrderReport>>,
    list_unsupported: bool,
    position: i64,
}

#[async_trait]
impl Broker for FakeBroker {
    fn name(&self) -> &str {
        "fake"
    }
    fn supports(&self, _t: OrderType) -> bool {
        true
    }
    async fn routing_ok(&self) -> Result<(), BrokerError> {
        Ok(())
    }
    async fn submit(&self, req: &OrderRequest) -> Result<SubmitAck, BrokerError> {
        self.sent.lock().unwrap().push(req.clone());
        if let Some(e) = self.submit_err.lock().unwrap().take() {
            return Err(e);
        }
        let mut n = self.next_id.lock().unwrap();
        *n += 1;
        Ok(SubmitAck { broker_id: Some(format!("L{}", *n)), report: None })
    }
    async fn modify(&self, id: &str, m: &ModifyRequest) -> Result<(), BrokerError> {
        self.modifies.lock().unwrap().push((id.to_string(), *m));
        Ok(())
    }
    async fn cancel(&self, id: &str) -> Result<(), BrokerError> {
        self.cancels.lock().unwrap().push(id.to_string());
        match self.cancel_err.lock().unwrap().take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
    async fn cancel_all(&self, _s: Option<&str>) -> Result<u32, BrokerError> {
        Ok(2)
    }
    async fn zero_position(&self, _s: &str, _k: PositionKind) -> Result<SubmitAck, BrokerError> {
        Ok(SubmitAck { broker_id: Some("Z1".into()), report: None })
    }
    async fn orders(&self) -> Result<Vec<OrderReport>, BrokerError> {
        if self.list_unsupported {
            return Err(BrokerError::Unsupported("não lista".into()));
        }
        Ok(self.book.lock().unwrap().clone())
    }
    async fn position(&self, _s: &str) -> Result<PositionReport, BrokerError> {
        Ok(PositionReport { net_qty: self.position, avg_price_micros: None })
    }
    async fn equity_micros(&self) -> Result<i64, BrokerError> {
        Ok(100_000_000_000)
    }
    async fn poll_updates(&self) -> Result<Vec<OrderReport>, BrokerError> {
        Ok(std::mem::take(&mut *self.queue.lock().unwrap()))
    }
}

fn store(role: Role) -> GovernanceStore {
    GovernanceStore::open(":memory:", role).unwrap()
}

fn limite(id: &str) -> OrderRequest {
    OrderRequest {
        client_id: id.into(),
        symbol: "WDOF27".into(),
        side: Side::Buy,
        quantity: 5,
        spec: OrderSpec::limit(5_000_000_000),
    }
}

fn relato(broker_id: &str, status: OrderStatus, filled: i64, avg: Option<i64>, seq: i64) -> OrderReport {
    OrderReport {
        broker_id: Some(broker_id.into()),
        client_id: None,
        symbol: "WDOF27".into(),
        side: Side::Buy,
        order_type: OrderType::Limit,
        quantity: 5,
        filled_qty: filled,
        leaves_qty: 5 - filled,
        limit_price_micros: Some(5_000_000_000),
        stop_price_micros: None,
        avg_price_micros: avg,
        status,
        raw_status: None,
        event_seq: Some(seq),
        text: None,
    }
}

#[tokio::test]
async fn envio_grava_e_guarda_id_da_corretora() {
    let s = store(Role::Operator);
    let b = FakeBroker::default();
    let e = OrderEngine::new(&s, &b);
    let o = e.submit(&limite("c1"), None).await.unwrap();
    assert_eq!(o.status, OrderStatus::Submitted);
    assert_eq!(o.broker_id.as_deref(), Some("L1"));
    let salvo = s.order_get("c1").unwrap().unwrap();
    assert_eq!(salvo, o);
    // mesmo id não sai duas vezes
    assert!(matches!(e.submit(&limite("c1"), None).await, Err(GovernanceError::AlreadySubmitted(_))));
    assert_eq!(b.sent.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn pedido_invalido_nao_sai() {
    let s = store(Role::Operator);
    let b = FakeBroker::default();
    let e = OrderEngine::new(&s, &b);
    let mut r = limite("c1");
    r.spec = OrderSpec { order_type: OrderType::Limit, limit_price_micros: None, stop_price_micros: None };
    assert!(matches!(e.submit(&r, None).await, Err(GovernanceError::OrderState(_))));
    let mut r = limite("c2");
    r.side = Side::Buy;
    r.spec = OrderSpec::stop_limit(5_010_000_000, 5_000_000_000); // limite abaixo do stop na compra
    assert!(e.submit(&r, None).await.is_err());
    assert!(b.sent.lock().unwrap().is_empty());
    assert!(s.order_get("c1").unwrap().is_none());
}

#[tokio::test]
async fn recusa_clara_e_duvida_sao_diferentes() {
    let s = store(Role::Operator);
    let b = FakeBroker::default();
    let e = OrderEngine::new(&s, &b);
    *b.submit_err.lock().unwrap() = Some(BrokerError::Rejected("sem margem".into()));
    let o = e.submit(&limite("c1"), None).await.unwrap();
    assert_eq!(o.status, OrderStatus::Rejected);
    *b.submit_err.lock().unwrap() = Some(BrokerError::Transport("tempo esgotado".into()));
    let o = e.submit(&limite("c2"), None).await.unwrap();
    assert_eq!(o.status, OrderStatus::Unknown);
    assert!(o.status.is_working(), "dúvida conta como exposição");
}

#[tokio::test]
async fn relatos_da_fila_geram_execucoes_e_historico() {
    let s = store(Role::Operator);
    let b = FakeBroker::default();
    let e = OrderEngine::new(&s, &b);
    e.submit(&limite("c1"), None).await.unwrap();
    b.queue.lock().unwrap().extend([
        relato("L1", OrderStatus::Accepted, 0, None, 1),
        relato("L1", OrderStatus::PartiallyFilled, 2, Some(5_000_000_000), 2),
        relato("L1", OrderStatus::PartiallyFilled, 2, Some(5_000_000_000), 2), // repetido
        relato("L1", OrderStatus::Accepted, 0, None, 1),                       // velho
        relato("L1", OrderStatus::Filled, 5, Some(5_000_600_000), 3),
    ]);
    let out = e.poll().await.unwrap();
    let fills: Vec<i64> = out
        .iter()
        .filter_map(|o| match o {
            ReportOutcome::Changed { fill: Some(f), .. } => Some(f.quantity),
            _ => None,
        })
        .collect();
    assert_eq!(fills, vec![2, 3]);
    assert!(matches!(out[2], ReportOutcome::Unchanged { .. }));
    assert!(matches!(out[3], ReportOutcome::Stale { .. }));
    let o = s.order_get("c1").unwrap().unwrap();
    assert_eq!(o.status, OrderStatus::Filled);
    assert_eq!(o.avg_price_micros, Some(5_000_600_000));
    let hist = s.order_history("c1").unwrap();
    let precos: Vec<Option<i64>> = hist.iter().filter(|h| h.2.is_some()).map(|h| h.3).collect();
    assert_eq!(precos, vec![Some(5_000_000_000), Some(5_001_000_000)]);
}

#[tokio::test]
async fn relato_de_ordem_que_nao_saiu_daqui_vira_externa() {
    let s = store(Role::Operator);
    let b = FakeBroker::default();
    let e = OrderEngine::new(&s, &b);
    let out = e.on_report(&relato("X9", OrderStatus::Accepted, 0, None, 1)).unwrap();
    assert!(matches!(out, ReportOutcome::External { .. }));
    let o = s.order_get("ext-X9").unwrap().unwrap();
    assert!(o.external);
    // operador não altera ordem externa pela WR
    s.require_operator("x").unwrap();
    assert!(e.modify("ext-X9", &ModifyRequest { quantity: Some(1), ..Default::default() }).await.is_err());
}

#[tokio::test]
async fn alterar_e_zerar_sao_do_operador() {
    let s = store(Role::Agent);
    let b = FakeBroker::default();
    let e = OrderEngine::new(&s, &b);
    e.submit(&limite("c1"), None).await.unwrap();
    e.on_report(&relato("L1", OrderStatus::Accepted, 0, None, 1)).unwrap();
    let m = ModifyRequest { limit_price_micros: Some(4_990_000_000), ..Default::default() };
    assert!(matches!(e.modify("c1", &m).await, Err(GovernanceError::OperatorOnly(_))));
    assert!(matches!(
        e.zero_position("WDOF27", PositionKind::DayTrade).await,
        Err(GovernanceError::OperatorOnly(_))
    ));
    // cancelar reduz risco: liberado
    let o = e.cancel("c1").await.unwrap();
    assert_eq!(o.status, OrderStatus::PendingCancel);
    assert!(b.modifies.lock().unwrap().is_empty());
}

#[tokio::test]
async fn alteracao_nao_aumenta_quantidade_aprovada() {
    let s = store(Role::Operator);
    let b = FakeBroker::default();
    let e = OrderEngine::new(&s, &b);
    e.submit(&limite("c1"), None).await.unwrap();
    e.on_report(&relato("L1", OrderStatus::PartiallyFilled, 2, Some(5_000_000_000), 1)).unwrap();
    for q in [6, 2, 1] {
        let m = ModifyRequest { quantity: Some(q), ..Default::default() };
        assert!(e.modify("c1", &m).await.is_err(), "quantidade {q}");
    }
    let m = ModifyRequest { quantity: Some(4), limit_price_micros: Some(4_995_000_000), ..Default::default() };
    let o = e.modify("c1", &m).await.unwrap();
    assert_eq!(o.status, OrderStatus::PendingReplace);
    assert_eq!(b.modifies.lock().unwrap()[0].0, "L1");
    // segundo pedido com um em curso é recusado
    assert!(e.cancel("c1").await.is_err());
}

#[tokio::test]
async fn cancelamento_que_falha_volta_ou_fica_em_duvida() {
    let s = store(Role::Operator);
    let b = FakeBroker::default();
    let e = OrderEngine::new(&s, &b);
    e.submit(&limite("c1"), None).await.unwrap();
    e.on_report(&relato("L1", OrderStatus::Accepted, 0, None, 1)).unwrap();
    *b.cancel_err.lock().unwrap() = Some(BrokerError::Rejected("já executada".into()));
    assert!(e.cancel("c1").await.is_err());
    assert_eq!(s.order_get("c1").unwrap().unwrap().status, OrderStatus::Accepted);
    *b.cancel_err.lock().unwrap() = Some(BrokerError::Transport("caiu".into()));
    assert!(e.cancel("c1").await.is_err());
    assert_eq!(s.order_get("c1").unwrap().unwrap().status, OrderStatus::Unknown);
}

#[tokio::test]
async fn reconciliacao_atualiza_acha_externas_e_sumidas() {
    let s = store(Role::Operator);
    let b = FakeBroker { position: -3, ..Default::default() };
    let e = OrderEngine::new(&s, &b);
    e.submit(&limite("c1"), None).await.unwrap(); // L1
    e.submit(&limite("c2"), None).await.unwrap(); // L2
    // a corretora conhece L1 (executada) e uma ordem de outra tela; L2 sumiu
    b.book.lock().unwrap().extend([
        relato("L1", OrderStatus::Filled, 5, Some(5_000_000_000), 4),
        relato("Z7", OrderStatus::Accepted, 0, None, 1),
    ]);
    let r = e.reconcile(&["WDOF27"]).await.unwrap();
    assert_eq!(r.broker_orders, Some(2));
    assert_eq!(r.updated, vec!["c1".to_string()]);
    assert_eq!(r.external, vec!["ext-Z7".to_string()]);
    assert_eq!(r.missing, vec!["c2".to_string()]);
    assert_eq!(s.order_get("c2").unwrap().unwrap().status, OrderStatus::Unknown);
    assert_eq!(r.positions[0].1.net_qty, -3);
    // segunda rodada não repete nada
    let r2 = e.reconcile(&[]).await.unwrap();
    assert!(r2.updated.is_empty() && r2.external.is_empty());
    assert_eq!(r2.missing, vec!["c2".to_string()]);
}

#[tokio::test]
async fn reconciliacao_sem_lista_avisa_em_vez_de_inventar() {
    let s = store(Role::Operator);
    let b = FakeBroker { list_unsupported: true, ..Default::default() };
    let e = OrderEngine::new(&s, &b);
    e.submit(&limite("c1"), None).await.unwrap();
    let r = e.reconcile(&[]).await.unwrap();
    assert_eq!(r.broker_orders, None);
    assert!(r.missing.is_empty());
    assert!(r.notes[0].contains("não conferidas"));
}

fn limites_abertos() -> ExecutionLimits {
    ExecutionLimits::from_json(
        r#"{"max_qty_per_order":10,"max_position_per_symbol":10,"max_daily_loss_micros":1000000000,
            "max_orders_per_minute":10,"allowed_symbols":["WDOF27"],
            "session_start":"00:00","session_end":"23:59"}"#,
    )
    .unwrap()
}

fn dia_util() -> chrono::DateTime<chrono::Utc> {
    use chrono::TimeZone;
    chrono::Utc.with_ymd_and_hms(2026, 12, 14, 14, 0, 0).unwrap() // segunda
}

fn intencao_aprovada(s: &GovernanceStore, id: &str, spec: OrderSpec) {
    s.kill_switch_release().unwrap();
    s.insert_intent(&OrderIntent {
        id: id.into(),
        proposal_id: "p".into(),
        symbol: "WDOF27".into(),
        side: Side::Buy,
        quantity: 2,
        notional_micros: 1,
        status: IntentStatus::Approved,
        created_at: "2026-12-14T14:00:00Z".into(),
        spec,
    })
    .unwrap();
}

#[tokio::test]
async fn intencao_aprovada_vira_ordem_limite_separada() {
    let s = store(Role::Operator);
    intencao_aprovada(&s, "oi-lim", OrderSpec::limit(4_990_000_000));
    let b = FakeBroker::default();
    let ex = GovernedExecutor::new(&s, &b, limites_abertos());
    let r = ex.execute_at("oi-lim", dia_util()).await.unwrap();
    assert!(matches!(r, ExecutionResult::Submitted { ref broker_ref, .. } if broker_ref == "L1"));
    let enviado = b.sent.lock().unwrap()[0].clone();
    assert_eq!(enviado.spec, OrderSpec::limit(4_990_000_000));
    assert_eq!(enviado.client_id, "oi-lim");
    // intenção: enviada; ordem: segue sozinha pelos relatos
    assert_eq!(s.intent_status("oi-lim").unwrap(), IntentStatus::Executed);
    let e = OrderEngine::new(&s, &b);
    e.on_report(&relato("L1", OrderStatus::Canceled, 0, None, 2)).unwrap();
    assert_eq!(s.intent_status("oi-lim").unwrap(), IntentStatus::Executed);
    assert_eq!(s.order_get("oi-lim").unwrap().unwrap().status, OrderStatus::Canceled);
}

#[tokio::test]
async fn recusa_da_corretora_fecha_a_intencao() {
    let s = store(Role::Agent);
    // agente não cria intenção aprovada: abre um store de operador no mesmo arquivo
    let path = std::env::temp_dir().join(format!("wt-orders-rec-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let op = GovernanceStore::open(&path, Role::Operator).unwrap();
    intencao_aprovada(&op, "oi-r", OrderSpec::market());
    let agent = GovernanceStore::open(&path, Role::Agent).unwrap();
    let b = FakeBroker::default();
    *b.submit_err.lock().unwrap() = Some(BrokerError::Rejected("ativo bloqueado".into()));
    let ex = GovernedExecutor::new(&agent, &b, limites_abertos());
    let r = ex.execute_at("oi-r", dia_util()).await.unwrap();
    assert!(matches!(r, ExecutionResult::Failed { ref reason, .. } if reason.contains("recusada")));
    assert_eq!(agent.intent_status("oi-r").unwrap(), IntentStatus::Rejected);
    drop(s);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn reconciliacao_resolve_intencao_em_duvida() {
    let s = store(Role::Operator);
    intencao_aprovada(&s, "oi-u", OrderSpec::market());
    let b = FakeBroker::default();
    *b.submit_err.lock().unwrap() = Some(BrokerError::Transport("tempo esgotado".into()));
    let ex = GovernedExecutor::new(&s, &b, limites_abertos());
    ex.execute_at("oi-u", dia_util()).await.unwrap();
    assert_eq!(s.intent_status("oi-u").unwrap(), IntentStatus::Unknown);
    // depois a corretora mostra a ordem, com o nosso id
    let mut r = relato("L5", OrderStatus::Filled, 2, Some(5_000_000_000), 1);
    r.client_id = Some("oi-u".into());
    r.quantity = 2;
    r.leaves_qty = 0;
    r.order_type = OrderType::Market;
    r.limit_price_micros = None;
    b.book.lock().unwrap().push(r);
    let rep = OrderEngine::new(&s, &b).reconcile(&[]).await.unwrap();
    assert_eq!(rep.intents_resolved, vec!["oi-u".to_string()]);
    assert_eq!(s.intent_status("oi-u").unwrap(), IntentStatus::Executed);
    assert_eq!(b.sent.lock().unwrap().len(), 1, "nada é reenviado");
}

#[tokio::test]
async fn mt5_nao_envia_limite() {
    // o adaptador do MT5 só faz mercado; o executor recusa antes de marcar envio
    use crate::executor::OrderGateway;
    struct Mt5Falso;
    #[async_trait]
    impl OrderGateway for Mt5Falso {
        async fn check_market_order(&self, _: &str, _: &str, _: f64) -> Result<serde_json::Value, crate::executor::GatewayError> { Ok(serde_json::json!({})) }
        async fn send_market_order(&self, _: &str, _: &str, _: f64, _: &str) -> Result<serde_json::Value, crate::executor::GatewayError> { panic!("não pode enviar") }
        async fn open_positions(&self) -> Result<serde_json::Value, crate::executor::GatewayError> { Ok(serde_json::json!({"positions": []})) }
        async fn close_position(&self, _: &str, _: &str) -> Result<serde_json::Value, crate::executor::GatewayError> { Ok(serde_json::json!({})) }
        async fn account_equity_micros(&self) -> Result<i64, crate::executor::GatewayError> { Ok(1) }
        async fn routing_ok(&self) -> Result<(), crate::executor::GatewayError> { Ok(()) }
        async fn net_position(&self, _: &str) -> Result<i64, crate::executor::GatewayError> { Ok(0) }
        async fn cancel_all_orders(&self) -> Result<u32, crate::executor::GatewayError> { Ok(0) }
    }
    let s = store(Role::Operator);
    intencao_aprovada(&s, "oi-mt5", OrderSpec::limit(4_990_000_000));
    let gw = Mt5Falso;
    let br = GatewayBroker::new(&gw);
    let ex = GovernedExecutor::new(&s, &br, limites_abertos());
    assert!(matches!(ex.execute_at("oi-mt5", dia_util()).await, Err(GovernanceError::OrderState(_))));
    assert_eq!(s.intent_status("oi-mt5").unwrap(), IntentStatus::Approved);
}
