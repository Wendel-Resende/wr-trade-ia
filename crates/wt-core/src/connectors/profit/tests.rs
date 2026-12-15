//! Conector ProfitDLL contra uma DLL simulada. Os eventos entram pela mesma
//! cópia que os callbacks reais usam (`queue::copy`), com registros montados
//! no layout do manual.

use std::collections::HashMap;
use std::sync::Mutex;

use super::abi::*;
use super::api::*;
use super::queue::{self, copy, CallbackSink};
use super::*;
use crate::executor::GovernedExecutor;
use crate::flow::Aggressor;
use crate::governance::limits::ExecutionLimits;
use crate::governance::store::{GovernanceStore, Role};
use crate::governance::types::*;
use crate::orders::{OrderEngine, OrderSpec, OrderStatus};

const P: i64 = 1_000_000;

#[derive(Default)]
struct MockDll {
    sent: Mutex<Vec<SendArgs>>,
    changed: Mutex<Vec<(i64, f64, f64, i64)>>,
    cancelled: Mutex<Vec<i64>>,
    orders: Mutex<HashMap<i64, ProfitOrder>>,
    position: Mutex<ProfitPosition>,
    bids: Mutex<Vec<DepthLevel>>,
    asks: Mutex<Vec<DepthLevel>>,
    next_id: Mutex<i64>,
    send_result: Mutex<Option<i64>>,
}

impl ProfitApi for MockDll {
    fn subscribe_ticker(&self, _t: &str, _e: &str) -> NlResult<()> {
        Ok(())
    }
    fn subscribe_depth(&self, _t: &str, _e: &str) -> NlResult<()> {
        Ok(())
    }
    fn history_trades(&self, _t: &str, _e: &str, _a: &str, _b: &str) -> NlResult<()> {
        Ok(())
    }
    fn depth_count(&self, _t: &str, _e: &str, side: u8) -> NlResult<i32> {
        Ok(if side == BS_BUY { self.bids.lock().unwrap().len() } else { self.asks.lock().unwrap().len() } as i32)
    }
    fn price_group(&self, _t: &str, _e: &str, side: u8, pos: i32) -> NlResult<DepthLevel> {
        let v = if side == BS_BUY { self.bids.lock().unwrap() } else { self.asks.lock().unwrap() };
        v.get(pos as usize).copied().ok_or(NL_OUT_OF_RANGE_TEST)
    }
    fn send_order(&self, a: &SendArgs) -> i64 {
        if let Some(r) = *self.send_result.lock().unwrap() {
            return r;
        }
        self.sent.lock().unwrap().push(a.clone());
        let mut n = self.next_id.lock().unwrap();
        *n += 1;
        let id = 1000 + *n;
        self.orders.lock().unwrap().insert(
            id,
            ProfitOrder {
                local_id: id,
                cl_ord_id: format!("CL{id}"),
                ticker: a.ticker.clone(),
                exchange: a.exchange.clone(),
                quantity: a.quantity,
                leaves_qty: a.quantity,
                price: a.price,
                stop_price: a.stop_price,
                side: a.side,
                order_type: a.order_type,
                status: 10, // cosPendingNew
                event_id: 1,
                ..Default::default()
            },
        );
        id
    }
    fn change_order(&self, id: i64, price: f64, stop: f64, qty: i64) -> NlResult<()> {
        self.changed.lock().unwrap().push((id, price, stop, qty));
        Ok(())
    }
    fn cancel_order(&self, id: i64) -> NlResult<()> {
        self.cancelled.lock().unwrap().push(id);
        Ok(())
    }
    fn cancel_orders(&self, _t: &str, _e: &str) -> NlResult<()> {
        Ok(())
    }
    fn cancel_all_orders(&self) -> NlResult<()> {
        Ok(())
    }
    fn zero_position(&self, _t: &str, _e: &str, _pt: u8) -> i64 {
        9001
    }
    fn position(&self, _t: &str, _e: &str, _pt: u8) -> NlResult<ProfitPosition> {
        let p = *self.position.lock().unwrap();
        if p == ProfitPosition::default() {
            Err(NL_NO_POSITION)
        } else {
            Ok(p)
        }
    }
    fn order_details(&self, id: i64) -> NlResult<ProfitOrder> {
        self.orders.lock().unwrap().get(&id).cloned().ok_or(NL_NOT_FOUND)
    }
    fn all_orders(&self) -> NlResult<Vec<ProfitOrder>> {
        Ok(self.orders.lock().unwrap().values().cloned().collect())
    }
}

const NL_OUT_OF_RANGE_TEST: i32 = 0x8000_0009u32 as i32;

impl MockDll {
    fn set(&self, id: i64, f: impl FnOnce(&mut ProfitOrder)) {
        f(self.orders.lock().unwrap().get_mut(&id).unwrap())
    }
}

/// Callbacks simulados: mesma cópia dos callbacks reais.
struct Dll {
    sink: CallbackSink,
}

impl Dll {
    fn state(&self, kind: i32, result: i32) {
        self.sink.push(RawEvent::State { kind, result });
    }
    fn trade(&self, number: u32, sec: u16, price: f64, qty: i64, tt: u8, buy: i32, sell: i32, flags: u32) {
        let tk = to_wide("WDOF27");
        let ex = to_wide("F");
        let a = AssetIdentifier { Version: 0, Ticker: tk.as_ptr(), Exchange: ex.as_ptr(), FeedType: 0 };
        let t = ConnectorTrade {
            Version: 0,
            TradeDate: SystemTime { wYear: 2026, wMonth: 12, wDay: 14, wHour: 10, wMinute: 0, wSecond: sec, ..Default::default() },
            TradeNumber: number,
            Price: price,
            Quantity: qty,
            Volume: price * qty as f64 * 10.0,
            BuyAgent: buy,
            SellAgent: sell,
            TradeType: tt,
        };
        self.sink.push(unsafe { copy::trade(&a, &t, flags, queue::now_ms()) });
    }
    fn order(&self, id: i64) {
        let o = OrderIdentifier { Version: 0, LocalOrderID: id, ClOrderID: std::ptr::null() };
        self.sink.push(unsafe { copy::order(&o) });
    }
    fn depth(&self, update_type: u8) {
        let tk = to_wide("WDOF27");
        let ex = to_wide("F");
        let a = AssetIdentifier { Version: 0, Ticker: tk.as_ptr(), Exchange: ex.as_ptr(), FeedType: 0 };
        self.sink.push(unsafe { copy::depth(&a, BS_BUY, 0, update_type) });
    }
    fn message(&self, id: i64, code: u8, text: &str) {
        let m = to_wide(text);
        let r = TradingMessageResult {
            Version: 0,
            BrokerID: 1,
            OrderID: OrderIdentifier { Version: 0, LocalOrderID: id, ClOrderID: std::ptr::null() },
            MessageID: 0,
            ResultCode: code,
            Message: m.as_ptr(),
            MessageLength: text.encode_utf16().count() as i32,
        };
        self.sink.push(unsafe { copy::message(&r) }.unwrap());
    }
    fn routing_up(&self) {
        self.state(CONNECTION_STATE_LOGIN, LOGIN_CONNECTED);
        self.state(CONNECTION_STATE_ROTEAMENTO, ROTEAMENTO_BROKER_CONNECTED);
        self.state(CONNECTION_STATE_MARKET_DATA, MARKET_CONNECTED);
    }
}

fn conector(mode: ProfitMode, capacity: usize) -> (ProfitConnector<MockDll>, Dll) {
    let (sink, src) = queue::channel(capacity);
    let cfg = ProfitConfig { mode, base_equity_micros: Some(100_000 * P), ..ProfitConfig::default() };
    (ProfitConnector::new(MockDll::default(), src, cfg, None), Dll { sink })
}

fn trades(evs: &[MarketEvent]) -> Vec<&crate::flow::Trade> {
    evs.iter().filter_map(|e| if let MarketEvent::Trade(t) = e { Some(t) } else { None }).collect()
}

#[test]
fn negocios_chegam_com_agressor_oficial_e_agentes() {
    let (c, dll) = conector(ProfitMode::MarketOnly, 64);
    dll.trade(10, 0, 5012.5, 3, 2, 3, 72, 0); // compra agressão: XP compra de BTG
    dll.trade(20, 1, 5012.0, 1, 3, 72, 3, 0); // venda agressão
    dll.trade(30, 2, 5012.0, 5, 4, 0, 0, 0); // leilão
    let evs = c.pump();
    let t = trades(&evs);
    assert_eq!(t.len(), 3);
    assert_eq!((t[0].aggressor, t[0].buy_agent, t[0].sell_agent), (Aggressor::Buy, Some(3), Some(72)));
    assert_eq!(t[1].aggressor, Aggressor::Sell);
    assert_eq!(t[2].aggressor, Aggressor::Unknown);
    assert_eq!(t.iter().map(|x| x.seq).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(c.last_price("WDOF27"), Some(5012 * P));
}

#[test]
fn fila_cheia_marca_lacuna_em_vez_de_saldo_errado() {
    let (c, dll) = conector(ProfitMode::MarketOnly, 2);
    for n in 0..5 {
        dll.trade(10 + n, n as u16, 5012.0, 1, 2, 3, 72, 0);
    }
    let evs = c.pump();
    assert!(matches!(&evs[0], MarketEvent::FeedGap { reason, .. } if reason.contains("3 eventos")));
    assert_eq!(trades(&evs).len(), 2);
    assert_eq!(c.stats().lost, 3);
}

#[test]
fn queda_do_market_data_marca_lacuna() {
    let (c, dll) = conector(ProfitMode::MarketOnly, 16);
    dll.state(CONNECTION_STATE_MARKET_DATA, MARKET_CONNECTED);
    dll.state(CONNECTION_STATE_MARKET_DATA, 0);
    let evs = c.pump();
    assert!(evs.iter().any(|e| matches!(e, MarketEvent::FeedGap { reason, .. } if reason.contains("desconectado"))));
}

#[test]
fn livro_lido_fora_do_callback_e_so_depois_do_lote() {
    let (c, dll) = conector(ProfitMode::MarketOnly, 16);
    *c.api().bids.lock().unwrap() = vec![DepthLevel { price: 5012.0, quantity: 40, count: 3, theoric: false }];
    *c.api().asks.lock().unwrap() = vec![DepthLevel { price: 5012.5, quantity: 25, count: 2, theoric: false }];
    dll.depth(UT_PREPARE);
    dll.depth(0);
    assert!(c.pump().is_empty(), "no meio do lote não lê");
    dll.depth(UT_FLUSH);
    let evs = c.pump();
    match &evs[..] {
        [MarketEvent::Book { book, .. }] => {
            assert_eq!(book.levels.len(), 2);
            assert_eq!(book.levels[0].price_micros, 5012 * P);
            assert_eq!(book.levels[1].quantity, 25);
        }
        other => panic!("{other:?}"),
    }
    // leilão: topo teórico não vira livro
    c.api().bids.lock().unwrap()[0].theoric = true;
    dll.depth(0);
    assert!(c.pump().is_empty());
    assert_eq!(c.stats().books_in_auction, 1);
}

#[tokio::test]
async fn modo_so_dados_recusa_qualquer_ordem() {
    let (c, dll) = conector(ProfitMode::MarketOnly, 16);
    dll.routing_up();
    let req = OrderRequest {
        client_id: "x".into(),
        symbol: "WDOF27".into(),
        side: Side::Buy,
        quantity: 1,
        spec: OrderSpec::market(),
    };
    assert!(matches!(c.routing_ok().await, Err(BrokerError::Unavailable(_))));
    assert!(matches!(c.submit(&req).await, Err(BrokerError::Unavailable(_))));
    assert!(matches!(c.cancel_all(None).await, Err(BrokerError::Unavailable(_))));
    assert!(c.api().sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn roteamento_so_com_login_e_corretora_conectados() {
    let (c, dll) = conector(ProfitMode::Routing, 16);
    assert!(c.routing_ok().await.is_err());
    dll.state(CONNECTION_STATE_LOGIN, LOGIN_CONNECTED);
    dll.state(CONNECTION_STATE_ROTEAMENTO, 2); // servidor ok, corretora não
    assert!(c.routing_ok().await.is_err());
    dll.state(CONNECTION_STATE_ROTEAMENTO, ROTEAMENTO_BROKER_CONNECTED);
    assert!(c.routing_ok().await.is_ok());
}

#[tokio::test]
async fn envio_traduz_codigos_do_manual() {
    let (c, dll) = conector(ProfitMode::Routing, 16);
    dll.routing_up();
    let e = OrderEngine::new(&GovernanceStore::open(":memory:", Role::Operator).unwrap(), &c).broker().name().to_string();
    assert_eq!(e, "profitdll");
    let mk = |id: &str, side, spec| OrderRequest { client_id: id.into(), symbol: "WDOF27".into(), side, quantity: 2, spec };
    c.submit(&mk("a", Side::Buy, OrderSpec::market())).await.unwrap();
    c.submit(&mk("b", Side::Sell, OrderSpec::limit(5013 * P))).await.unwrap();
    c.submit(&mk("c", Side::Buy, OrderSpec::stop_limit(5015 * P, 5016 * P))).await.unwrap();
    let s = c.api().sent.lock().unwrap().clone();
    assert_eq!((s[0].side, s[0].order_type, s[0].price, s[0].stop_price), (1, 1, -1.0, -1.0));
    assert_eq!((s[1].side, s[1].order_type, s[1].price, s[1].stop_price), (2, 2, 5013.0, -1.0));
    assert_eq!((s[2].order_type, s[2].price, s[2].stop_price), (4, 5016.0, 5015.0));
    assert_eq!(s[0].exchange, "F");
    // ativo fora da configuração não sai
    let fora = OrderRequest { symbol: "WINF27".into(), ..mk("d", Side::Buy, OrderSpec::market()) };
    assert!(matches!(c.submit(&fora).await, Err(BrokerError::Rejected(_))));
}

#[tokio::test]
async fn erros_de_envio_viram_estado_certo() {
    let (c, dll) = conector(ProfitMode::Routing, 16);
    dll.routing_up();
    let req = OrderRequest {
        client_id: "x".into(),
        symbol: "WDOF27".into(),
        side: Side::Buy,
        quantity: 1,
        spec: OrderSpec::market(),
    };
    for (code, want) in [
        (NL_MARKET_ONLY, "Unavailable"),
        (NL_INVALID_ARGS, "Rejected"),
        (NL_INTERNAL_ERROR, "Transport"),
    ] {
        *c.api().send_result.lock().unwrap() = Some(code as i64);
        let got = match c.submit(&req).await {
            Err(BrokerError::Unavailable(_)) => "Unavailable",
            Err(BrokerError::Rejected(_)) => "Rejected",
            Err(BrokerError::Transport(_)) => "Transport",
            other => panic!("{other:?}"),
        };
        assert_eq!(got, want, "código {}", nl_name(code as i64));
    }
}

#[tokio::test]
async fn ordem_segue_pelos_callbacks_ate_executar() {
    let (c, dll) = conector(ProfitMode::Routing, 64);
    dll.routing_up();
    let store = GovernanceStore::open(":memory:", Role::Operator).unwrap();
    let eng = OrderEngine::new(&store, &c);
    let req = OrderRequest {
        client_id: "oi-1".into(),
        symbol: "WDOF27".into(),
        side: Side::Buy,
        quantity: 4,
        spec: OrderSpec::limit(5010 * P),
    };
    let o = eng.submit(&req, None).await.unwrap();
    let id: i64 = o.broker_id.clone().unwrap().parse().unwrap();

    c.api().set(id, |o| {
        o.status = 0; // cosNew
        o.event_id = 2;
    });
    dll.order(id);
    eng.poll().await.unwrap();
    assert_eq!(store.order_get("oi-1").unwrap().unwrap().status, OrderStatus::Accepted);

    c.api().set(id, |o| {
        o.status = 1;
        o.traded_qty = 1;
        o.leaves_qty = 3;
        o.avg_price = 5010.0;
        o.event_id = 3;
    });
    dll.order(id);
    // callback repetido do mesmo estado: um relato só
    dll.order(id);
    eng.poll().await.unwrap();
    let s = store.order_get("oi-1").unwrap().unwrap();
    assert_eq!((s.status, s.filled_qty), (OrderStatus::PartiallyFilled, 1));

    c.api().set(id, |o| {
        o.status = 2;
        o.traded_qty = 4;
        o.leaves_qty = 0;
        o.event_id = 4;
    });
    dll.order(id);
    eng.poll().await.unwrap();
    assert_eq!(store.order_get("oi-1").unwrap().unwrap().status, OrderStatus::Filled);
    assert_eq!(c.stats().order_lookups, 3);
}

#[tokio::test]
async fn recusa_do_risco_da_corretora_traz_o_motivo() {
    let (c, dll) = conector(ProfitMode::Routing, 64);
    dll.routing_up();
    let store = GovernanceStore::open(":memory:", Role::Operator).unwrap();
    let eng = OrderEngine::new(&store, &c);
    let req = OrderRequest {
        client_id: "oi-2".into(),
        symbol: "WDOF27".into(),
        side: Side::Sell,
        quantity: 1,
        spec: OrderSpec::market(),
    };
    let id: i64 = eng.submit(&req, None).await.unwrap().broker_id.unwrap().parse().unwrap();
    c.api().set(id, |o| {
        o.status = 8;
        o.event_id = 2;
    });
    dll.message(id, 24, "Limite operacional excedido");
    eng.poll().await.unwrap();
    let s = store.order_get("oi-2").unwrap().unwrap();
    assert_eq!(s.status, OrderStatus::Rejected);
    let hist = store.order_history("oi-2").unwrap();
    assert!(format!("{hist:?}").contains("Limite operacional"), "{hist:?}");
}

#[tokio::test]
async fn alteracao_completa_com_os_dados_atuais() {
    let (c, dll) = conector(ProfitMode::Routing, 16);
    dll.routing_up();
    let req = OrderRequest {
        client_id: "m".into(),
        symbol: "WDOF27".into(),
        side: Side::Buy,
        quantity: 5,
        spec: OrderSpec::limit(5010 * P),
    };
    let id = c.submit(&req).await.unwrap().broker_id.unwrap();
    c.modify(&id, &ModifyRequest { quantity: Some(3), ..Default::default() }).await.unwrap();
    c.modify(&id, &ModifyRequest { limit_price_micros: Some(5011 * P), ..Default::default() }).await.unwrap();
    let ch = c.api().changed.lock().unwrap().clone();
    let n: i64 = id.parse().unwrap();
    assert_eq!(ch[0], (n, 5010.0, -1.0, 3));
    assert_eq!(ch[1], (n, 5011.0, -1.0, 5));
    c.cancel(&id).await.unwrap();
    assert_eq!(*c.api().cancelled.lock().unwrap(), vec![n]);
    assert!(matches!(c.cancel("abc").await, Err(BrokerError::Rejected(_))));
}

#[test]
fn resultado_do_dia_com_aberto_marcado_no_ultimo() {
    // comprou 3 a 5000, vendeu 2 a 5010: 2 casados (+20 pts × R$10 × 2 = R$200)
    // e 1 comprado aberto a 5000 marcado em 5004 (+R$40)
    let p = ProfitPosition {
        open_qty: 1,
        open_avg_price: 5000.0,
        open_side: 1,
        day_avg_buy: 5000.0,
        day_buy_qty: 3,
        day_avg_sell: 5010.0,
        day_sell_qty: 2,
    };
    assert_eq!(day_pnl_micros(&p, Some(5004 * P), 10.0), Some(240 * P));
    assert_eq!(day_pnl_micros(&p, None, 10.0), None, "aberto sem preço não é marcado");
    let vendido = ProfitPosition { open_side: 2, open_avg_price: 5010.0, open_qty: 1, ..Default::default() };
    assert_eq!(day_pnl_micros(&vendido, Some(5004 * P), 10.0), Some(60 * P));
}

#[tokio::test]
async fn patrimonio_posicao_e_falha_fechada() {
    let (c, dll) = conector(ProfitMode::Routing, 16);
    dll.routing_up();
    assert_eq!(c.position("WDOF27").await.unwrap().net_qty, 0);
    assert_eq!(c.equity_micros().await.unwrap(), 100_000 * P);
    *c.api().position.lock().unwrap() =
        ProfitPosition { open_qty: 2, open_side: 2, open_avg_price: 5010.0, day_avg_sell: 5010.0, day_sell_qty: 2, ..Default::default() };
    assert_eq!(c.position("WDOF27").await.unwrap().net_qty, -2);
    // vendido sem último preço: não informa patrimônio (executor não envia)
    assert!(matches!(c.equity_micros().await, Err(BrokerError::Unavailable(_))));
    dll.trade(10, 0, 5000.0, 1, 2, 3, 72, 0);
    assert_eq!(c.equity_micros().await.unwrap(), 100_000 * P + 200 * P);
    // sem patrimônio de referência configurado: não informa
    let (sem, _d) = {
        let (sink, src) = queue::channel(4);
        let cfg = ProfitConfig { mode: ProfitMode::Routing, ..ProfitConfig::default() };
        (ProfitConnector::new(MockDll::default(), src, cfg, None), sink)
    };
    assert!(matches!(sem.equity_micros().await, Err(BrokerError::Unsupported(_))));
}

#[tokio::test]
async fn executor_governado_envia_pela_profitdll() {
    let (c, dll) = conector(ProfitMode::Routing, 64);
    dll.routing_up();
    dll.trade(10, 0, 5010.0, 1, 2, 3, 72, 0);
    let s = GovernanceStore::open(":memory:", Role::Operator).unwrap();
    s.kill_switch_release().unwrap();
    s.insert_intent(&OrderIntent {
        id: "oi-p".into(),
        proposal_id: "p".into(),
        symbol: "WDOF27".into(),
        side: Side::Buy,
        quantity: 2,
        notional_micros: 1,
        status: IntentStatus::Approved,
        created_at: "2026-12-14T14:00:00Z".into(),
        spec: OrderSpec::limit(5009 * P),
    })
    .unwrap();
    let limits = ExecutionLimits::from_json(
        r#"{"max_qty_per_order":10,"max_position_per_symbol":10,"max_daily_loss_micros":1000000000,
            "max_orders_per_minute":10,"allowed_symbols":["WDOF27"],
            "session_start":"00:00","session_end":"23:59"}"#,
    )
    .unwrap();
    use chrono::TimeZone;
    let when = chrono::Utc.with_ymd_and_hms(2026, 12, 14, 14, 0, 0).unwrap();
    let ex = GovernedExecutor::new(&s, &c, limits);
    let r = ex.execute_at("oi-p", when).await.unwrap();
    assert!(matches!(r, ExecutionResult::Submitted { .. }), "{r:?}");
    let sent = c.api().sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].order_type, sent[0].price, sent[0].quantity), (2, 5009.0, 2));
}
