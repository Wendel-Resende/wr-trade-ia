//! Testes da corretora simulada, do adaptador do replay e do backtest
//! governado de ponta a ponta. Tudo em memória.

use serde_json::json;

use super::*;
use crate::executor::trip_kill_switch;
use crate::governance::limits::ExecutionLimits;
use crate::governance::types::*;
use crate::orders::*;

const P: i64 = 1_000_000; // 1 ponto em micros

fn cfg(latency: i64) -> SimConfig {
    SimConfig { latency_ms: latency, fee_per_contract_micros: 500_000, ..SimConfig::default() }
}

fn book(sim: &SimBroker, ts: i64, bids: &[Level], asks: &[Level]) {
    sim.on_book(ts, Some((bids, asks)));
}

fn req(id: &str, side: Side, qty: i64, spec: OrderSpec) -> OrderRequest {
    OrderRequest { client_id: id.into(), symbol: "WDOF27".into(), side, quantity: qty, spec }
}

async fn last(sim: &SimBroker, broker_id: &str) -> OrderReport {
    sim.orders().await.unwrap().into_iter().find(|r| r.broker_id.as_deref() == Some(broker_id)).unwrap()
}

#[tokio::test]
async fn mercado_varre_o_livro_e_cancela_o_que_faltar() {
    let sim = SimBroker::new(cfg(0));
    book(&sim, 1, &[(5000 * P, 3)], &[(5001 * P, 2), (5002 * P, 1)]);
    let ack = sim.submit(&req("m1", Side::Buy, 5, OrderSpec::market())).await.unwrap();
    let id = ack.broker_id.unwrap();
    let r = last(&sim, &id).await;
    assert_eq!(r.filled_qty, 3);
    assert_eq!(r.status, OrderStatus::Canceled);
    // médio: (2×5001 + 1×5002) / 3
    assert_eq!(r.avg_price_micros, Some((2 * 5001 * P + 5002 * P) / 3));
    assert!(sim.fills().iter().all(|f| f.taker));
}

#[tokio::test]
async fn limite_espera_a_fila_andar() {
    let sim = SimBroker::new(cfg(0));
    book(&sim, 1, &[(5000 * P, 10)], &[(5001 * P, 5)]);
    let id = sim.submit(&req("l1", Side::Buy, 4, OrderSpec::limit(5000 * P))).await.unwrap().broker_id.unwrap();
    // 10 na frente: vendedor agride 6 no nosso preço, ainda não chega em nós
    sim.on_trade(2, 5000 * P, 6, Some(Side::Sell));
    assert_eq!(last(&sim, &id).await.filled_qty, 0);
    // agressão de comprador no nosso preço não nos executa
    sim.on_trade(3, 5000 * P, 50, Some(Side::Buy));
    assert_eq!(last(&sim, &id).await.filled_qty, 0);
    // negócio sem agressor conhecido não anda a fila
    sim.on_trade(4, 5000 * P, 50, None);
    assert_eq!(last(&sim, &id).await.filled_qty, 0);
    // mais 7 vendidos: 4 da fila, 3 para nós
    sim.on_trade(5, 5000 * P, 7, Some(Side::Sell));
    let r = last(&sim, &id).await;
    assert_eq!(r.filled_qty, 3);
    assert_eq!(r.status, OrderStatus::PartiallyFilled);
    assert!(!sim.fills()[0].taker);
}

#[tokio::test]
async fn negocio_que_atravessa_executa_tudo_no_nosso_preco() {
    let sim = SimBroker::new(cfg(0));
    book(&sim, 1, &[(5000 * P, 100)], &[(5001 * P, 5)]);
    let id = sim.submit(&req("l1", Side::Buy, 4, OrderSpec::limit(5000 * P))).await.unwrap().broker_id.unwrap();
    sim.on_trade(2, 4999 * P, 1, Some(Side::Sell));
    let r = last(&sim, &id).await;
    assert_eq!(r.status, OrderStatus::Filled);
    assert_eq!(r.avg_price_micros, Some(5000 * P));
}

#[tokio::test]
async fn fila_encolhe_quando_o_nivel_encolhe() {
    let sim = SimBroker::new(cfg(0));
    book(&sim, 1, &[(5000 * P, 10)], &[(5001 * P, 5)]);
    let id = sim.submit(&req("l1", Side::Buy, 2, OrderSpec::limit(5000 * P))).await.unwrap().broker_id.unwrap();
    // cancelaram à frente: nível caiu para 1 (fila estimada vira 1)
    book(&sim, 2, &[(5000 * P, 1)], &[(5001 * P, 5)]);
    sim.on_trade(3, 5000 * P, 2, Some(Side::Sell));
    assert_eq!(last(&sim, &id).await.filled_qty, 1);
}

#[tokio::test]
async fn limite_que_cruza_toma_liquidez_e_o_resto_descansa() {
    let sim = SimBroker::new(cfg(0));
    book(&sim, 1, &[(5000 * P, 10)], &[(5001 * P, 2), (5003 * P, 5)]);
    let id = sim.submit(&req("l1", Side::Buy, 5, OrderSpec::limit(5002 * P))).await.unwrap().broker_id.unwrap();
    let r = last(&sim, &id).await;
    assert_eq!(r.filled_qty, 2);
    assert_eq!(r.leaves_qty, 3);
    assert_eq!(r.status, OrderStatus::PartiallyFilled);
    // livro passa a vender a 5002: cruza o nosso preço e executa no nosso preço
    book(&sim, 2, &[(5000 * P, 10)], &[(5002 * P, 9)]);
    assert_eq!(last(&sim, &id).await.status, OrderStatus::Filled);
}

#[tokio::test]
async fn latencia_cancelamento_chega_depois_da_execucao() {
    let sim = SimBroker::new(cfg(10));
    book(&sim, 0, &[(5000 * P, 0)], &[(5001 * P, 5)]);
    let id = sim.submit(&req("l1", Side::Buy, 2, OrderSpec::limit(5000 * P))).await.unwrap().broker_id.unwrap();
    // antes da latência a ordem nem está no livro
    sim.on_trade(5, 4990 * P, 1, Some(Side::Sell));
    assert_eq!(last(&sim, &id).await.filled_qty, 0);
    sim.on_trade(10, 5000 * P, 0, None); // relógio chega em 10: ativa
    assert_eq!(last(&sim, &id).await.status, OrderStatus::Accepted);
    sim.cancel(&id).await.unwrap(); // vale em 20
    sim.on_trade(15, 4999 * P, 1, Some(Side::Sell)); // atravessa antes do cancelamento
    sim.on_trade(25, 5000 * P, 0, None);
    let r = last(&sim, &id).await;
    assert_eq!(r.status, OrderStatus::Filled, "executou antes do cancelamento valer");
}

#[tokio::test]
async fn stop_limite_dispara_pelo_ultimo_negocio() {
    let sim = SimBroker::new(cfg(0));
    book(&sim, 1, &[(5000 * P, 5)], &[(5001 * P, 5)]);
    let id = sim
        .submit(&req("s1", Side::Buy, 1, OrderSpec::stop_limit(5005 * P, 5006 * P)))
        .await
        .unwrap()
        .broker_id
        .unwrap();
    sim.on_trade(2, 5004 * P, 1, Some(Side::Buy));
    assert_eq!(last(&sim, &id).await.filled_qty, 0);
    book(&sim, 3, &[(5004 * P, 5)], &[(5006 * P, 5)]);
    sim.on_trade(4, 5005 * P, 1, Some(Side::Buy)); // dispara; vira limite 5006 e cruza
    let r = last(&sim, &id).await;
    assert_eq!(r.status, OrderStatus::Filled);
    assert_eq!(r.avg_price_micros, Some(5006 * P));
}

#[tokio::test]
async fn alterar_preco_perde_prioridade_reduzir_mantem() {
    let sim = SimBroker::new(cfg(0));
    book(&sim, 1, &[(5000 * P, 3), (4999 * P, 8)], &[(5001 * P, 5)]);
    let id = sim.submit(&req("l1", Side::Buy, 4, OrderSpec::limit(5000 * P))).await.unwrap().broker_id.unwrap();
    sim.modify(&id, &ModifyRequest { quantity: Some(2), ..Default::default() }).await.unwrap();
    sim.on_trade(2, 5000 * P, 4, Some(Side::Sell)); // 3 na frente + 1 nosso
    assert_eq!(last(&sim, &id).await.filled_qty, 1);
    sim.modify(&id, &ModifyRequest { limit_price_micros: Some(4999 * P), ..Default::default() }).await.unwrap();
    sim.on_trade(3, 4999 * P, 8, Some(Side::Sell)); // 8 na frente no preço novo
    assert_eq!(last(&sim, &id).await.filled_qty, 1);
    sim.on_trade(4, 4999 * P, 1, Some(Side::Sell));
    assert_eq!(last(&sim, &id).await.status, OrderStatus::Filled);
}

#[tokio::test]
async fn resultado_custos_e_virada_de_mao() {
    let sim = SimBroker::new(cfg(0));
    book(&sim, 1, &[(5000 * P, 50)], &[(5001 * P, 50)]);
    sim.submit(&req("a", Side::Buy, 2, OrderSpec::market())).await.unwrap(); // 2 a 5001
    book(&sim, 2, &[(5011 * P, 50)], &[(5012 * P, 50)]);
    sim.submit(&req("b", Side::Sell, 3, OrderSpec::market())).await.unwrap(); // fecha 2 a 5011, vende 1
    let (realized, fees) = sim.pnl();
    assert_eq!(realized, 2 * 10 * 10 * P); // 2 contratos × 10 pontos × R$ 10
    assert_eq!(fees, 5 * 500_000);
    let pos = sim.position("WDOF27").await.unwrap();
    assert_eq!(pos.net_qty, -1);
    assert_eq!(pos.avg_price_micros, Some(5011 * P));
    // zerar compra 1 a mercado
    sim.zero_position("WDOF27", PositionKind::DayTrade).await.unwrap();
    assert_eq!(sim.position("WDOF27").await.unwrap().net_qty, 0);
}

#[tokio::test]
async fn livro_invalido_nao_executa_mercado() {
    let sim = SimBroker::new(cfg(0));
    book(&sim, 1, &[(5000 * P, 5)], &[(5001 * P, 5)]);
    sim.on_book(2, None);
    let id = sim.submit(&req("m", Side::Buy, 1, OrderSpec::market())).await.unwrap().broker_id.unwrap();
    let r = last(&sim, &id).await;
    assert_eq!(r.status, OrderStatus::Rejected);
    assert!(sim.fills().is_empty());
}

#[test]
fn gravacao_do_replay_vira_eventos_com_agressor_oficial() {
    let lines = [
        json!({"tipo": "snapshot", "received_local_ms": 1000, "last_update_id": 10,
               "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "2.0"]]}),
        json!({"tipo": "depth", "received_local_ms": 1100,
               "raw": {"e": "depthUpdate", "s": "BTCUSDT", "U": 11, "u": 11, "E": 100,
                       "b": [["90000.00", "3.0"]], "a": []}}),
        json!({"tipo": "trade", "received_local_ms": 1200,
               "raw": {"e": "trade", "t": 7, "p": "90001.00", "q": "0.50000000", "m": false}}),
        json!({"tipo": "trade", "received_local_ms": 1300,
               "raw": {"e": "trade", "t": 8, "p": "90000.00", "q": "0.10000000"}}),
    ];
    let text: String = lines.iter().map(|l| l.to_string() + "\n").collect();
    let evs = ReplayFeed::read_jsonl(std::io::Cursor::new(text), 5).unwrap();
    let books: Vec<_> = evs.iter().filter(|e| matches!(e, SimEvent::Book { .. })).collect();
    assert!(!books.is_empty(), "livro válido gera evento: {evs:?}");
    match books.last().unwrap() {
        SimEvent::Book { bids, asks, .. } => {
            assert_eq!(bids[0], (90_000 * P, 300_000_000));
            assert_eq!(asks[0], (90_001 * P, 200_000_000));
        }
        _ => unreachable!(),
    }
    let trades: Vec<_> = evs
        .iter()
        .filter_map(|e| match e {
            SimEvent::Trade { aggressor, qty, trade_id, .. } => Some((*aggressor, *qty, *trade_id)),
            _ => None,
        })
        .collect();
    assert_eq!(trades, vec![(Some(Side::Buy), 50_000_000, Some(7)), (None, 10_000_000, Some(8))]);
}

// ---------- backtest governado de ponta a ponta ----------

/// Backtest com política de risco larga: os testes daqui exercitam os
/// limites de execução e o kill switch; a política padrão (R$ 10 mil de
/// nocional) é testada na governança.
fn novo_bt(c: SimConfig, l: ExecutionLimits) -> Backtest {
    let mut bt = Backtest::new(c, l).unwrap();
    bt.policy.max_notional_micros = i64::MAX;
    bt.policy.max_concentration_pct = 1.0e9;
    bt
}

fn limites() -> ExecutionLimits {
    ExecutionLimits {
        max_qty_per_order: 5,
        max_position_per_symbol: 5,
        max_daily_loss_micros: 1_000_000_000,
        max_orders_per_minute: 1000,
        allowed_symbols: vec!["WDOF27".into()],
        session_start: "00:00".into(),
        session_end: "23:59".into(),
        utc_offset_minutes: -180,
        allow_weekends: true,
    }
}

/// Estratégia de teste guiada pelo saldo de agressão: compra no bid quando
/// o saldo das últimas agressões passa de +3 e vende a mercado depois de
/// executada.
struct SaldoAgressao {
    saldo: i64,
    comprou: bool,
    vendeu: bool,
}

impl Strategy for SaldoAgressao {
    fn on_event(&mut self, ev: &SimEvent, ctx: &StrategyCtx) -> Vec<Action> {
        if let SimEvent::Trade { qty, aggressor: Some(a), .. } = ev {
            self.saldo += if *a == Side::Buy { *qty } else { -*qty };
        }
        if !self.comprou && self.saldo >= 3 {
            if let Some(bid) = ctx.best_bid {
                self.comprou = true;
                return vec![Action::Propose {
                    side: Side::Buy,
                    quantity: 2,
                    spec: OrderSpec::limit(bid),
                    rationale: "saldo de agressão comprador".into(),
                }];
            }
        }
        if self.comprou && !self.vendeu && ctx.position == 2 && ctx.open_orders.is_empty() {
            self.vendeu = true;
            return vec![Action::Propose {
                side: Side::Sell,
                quantity: 2,
                spec: OrderSpec::market(),
                rationale: "saída".into(),
            }];
        }
        Vec::new()
    }
}

fn eventos() -> Vec<SimEvent> {
    let b = |ts, bid: i64, ask: i64| SimEvent::Book { ts, bids: vec![(bid * P, 4)], asks: vec![(ask * P, 4)] };
    let t = |ts, px: i64, q, a| SimEvent::Trade {
        ts, price: px * P, qty: q, aggressor: Some(a), trade_id: None, buy_agent: Some(3), sell_agent: Some(72), trade_type: None,
    };
    // segunda 14/12/2026 ~11h em Brasília
    let t0 = 1_797_253_200_000i64;
    vec![
        b(t0, 5000, 5001),
        t(t0 + 1, 5001, 2, Side::Buy),
        t(t0 + 2, 5001, 2, Side::Buy),       // saldo 4: propõe compra a 5000
        b(t0 + 3, 5000, 5001),
        t(t0 + 10, 5000, 4, Side::Sell),     // fila de 4 na frente
        t(t0 + 11, 5000, 2, Side::Sell),     // executa os 2
        b(t0 + 12, 5004, 5005),              // mercado sobe; vende a 5004
        b(t0 + 20, 5004, 5005),
    ]
}

#[tokio::test]
async fn backtest_passa_pelo_mesmo_caminho_da_operacao_real() {
    let mut bt = novo_bt(SimConfig { latency_ms: 2, ..cfg(0) }, limites());
    let mut s = SaldoAgressao { saldo: 0, comprou: false, vendeu: false };
    let rep = bt.run(eventos(), &mut s).await.unwrap();
    assert!(rep.blocked.is_empty(), "{:?}", rep.blocked);
    assert!(rep.conflicts.is_empty(), "{:?}", rep.conflicts);
    assert_eq!(rep.proposals, 2);
    assert_eq!(rep.final_position, 0);
    // comprou 2 a 5000 (passiva), vendeu 2 a 5004: 4 pontos × 2 × R$ 10 = R$ 80
    assert_eq!(rep.realized_micros, 80 * P);
    assert_eq!(rep.fees_micros, 4 * 500_000);
    assert_eq!(rep.fills.len(), 2);
    // cada intenção virou uma ordem executada, registrada no banco
    assert_eq!(rep.orders.len(), 2);
    assert!(rep.orders.iter().all(|o| o.status == OrderStatus::Filled));
    for o in &rep.orders {
        assert_eq!(bt.store.intent_status(&o.client_id).unwrap(), IntentStatus::Executed);
    }
}

#[tokio::test]
async fn limites_e_kill_switch_valem_no_backtest() {
    let mut bt = novo_bt(cfg(0), ExecutionLimits { max_qty_per_order: 1, ..limites() });
    for ev in eventos().into_iter().take(1) {
        bt.feed(&ev).await.unwrap();
    }
    let compra = |q| Action::Propose { side: Side::Buy, quantity: q, spec: OrderSpec::limit(4990 * P), rationale: "t".into() };
    bt.act(compra(2)).await.unwrap(); // passa do limite por ordem
    assert!(bt.finish().await.unwrap().blocked.iter().any(|b| b.contains("máximo por ordem")));
    bt.act(compra(1)).await.unwrap();
    assert_eq!(bt.store.orders_working().unwrap().len(), 1);
    // kill switch: bloqueia e cancela a ordem aberta
    let rep = trip_kill_switch(&bt.store, &bt.broker, "teste").await.unwrap();
    assert_eq!(rep.cancelled, Some(1));
    bt.act(compra(1)).await.unwrap();
    let fim = bt.finish().await.unwrap();
    assert!(fim.blocked.iter().any(|b| b.contains("kill switch")), "{:?}", fim.blocked);
    assert!(fim.orders.iter().all(|o| o.status == OrderStatus::Canceled));
}

#[tokio::test]
async fn roteamento_fora_bloqueia_no_backtest() {
    let mut bt = novo_bt(cfg(0), limites());
    bt.feed(&eventos()[0]).await.unwrap();
    bt.broker.set_routing_down(true);
    bt.act(Action::Propose { side: Side::Buy, quantity: 1, spec: OrderSpec::market(), rationale: "t".into() })
        .await
        .unwrap();
    let r = bt.finish().await.unwrap();
    assert!(r.blocked.iter().any(|b| b.contains("roteamento")), "{:?}", r.blocked);
    assert!(r.orders.is_empty());
}

#[tokio::test]
async fn politica_padrao_de_risco_vale_no_backtest() {
    let mut bt = Backtest::new(cfg(0), limites()).unwrap();
    bt.feed(&eventos()[0]).await.unwrap();
    bt.act(Action::Propose { side: Side::Buy, quantity: 1, spec: OrderSpec::market(), rationale: "t".into() })
        .await
        .unwrap();
    let r = bt.finish().await.unwrap();
    assert_eq!(r.rejected_by_risk, 1);
    assert!(r.orders.is_empty());
}
