//! Corretora simulada para backtest (implementa `Broker`, a mesma interface
//! da corretora real). Código próprio; a ideia de estimar a posição na fila
//! do preço vem de leitura sobre backtests de livro (hftbacktest), sem
//! nenhum trecho copiado.
//!
//! Modelo de execução (conservador de propósito):
//! - latência fixa: ordem, alteração e cancelamento só valem `latency_ms`
//!   depois do pedido; execuções que chegam antes continuam valendo;
//! - mercado: consome o livro do lado oposto nível a nível; o que faltar
//!   de livro é cancelado (nada é inventado além do livro gravado);
//! - limite que já cruza: consome o livro até o preço limite e o resto
//!   descansa no preço;
//! - limite descansando: entra no fim da fila com a quantidade que já
//!   estava no preço. Negócio com agressor do outro lado no nosso preço
//!   consome a fila primeiro; o que sobra executa a nossa ordem. Negócio
//!   que atravessa o nosso preço executa tudo. Quando o nível encolhe
//!   abaixo da fila estimada, a fila encolhe junto (cancelamentos à
//!   frente). Negócio sem agressor conhecido não consome fila;
//! - livro que cruza o nosso preço executa no nosso preço;
//! - alterar o preço perde a prioridade; reduzir a quantidade mantém;
//! - stop-limite dispara pelo último negócio e vira limite.

use std::collections::BTreeMap;
use std::sync::Mutex;

use async_trait::async_trait;
use serde::Serialize;

use crate::governance::types::Side;
use crate::orders::*;

/// Nível de preço: (preço em micros, quantidade na unidade do ativo).
pub type Level = (i64, i64);

#[derive(Debug, Clone)]
pub struct SimConfig {
    pub symbol: String,
    pub latency_ms: i64,
    /// Valor de um ponto (1,0 em micros de preço) por contrato: WDO = 10.
    pub value_per_point: f64,
    /// Unidades de quantidade por contrato (1 para B3; 100_000_000 se a
    /// quantidade vier em satoshi).
    pub qty_scale: i64,
    /// Custo por contrato executado, em micros de moeda.
    pub fee_per_contract_micros: i64,
    pub initial_equity_micros: i64,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            symbol: "WDOF27".into(),
            latency_ms: 5,
            value_per_point: 10.0,
            qty_scale: 1,
            fee_per_contract_micros: 0,
            initial_equity_micros: 100_000_000_000,
        }
    }
}

/// Execução simulada (para o relatório do backtest).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SimFill {
    pub ts_ms: i64,
    pub broker_id: String,
    pub side: Side,
    pub price_micros: i64,
    pub qty: i64,
    /// `true` = nossa ordem tomou liquidez (pagou o spread).
    pub taker: bool,
}

#[derive(Debug, Clone)]
struct SimOrder {
    r: OrderReport,
    active_at: i64,
    active: bool,
    queue_ahead: i64,
    triggered: bool,
    cancel_at: Option<i64>,
    modify: Option<(i64, ModifyRequest)>,
}

#[derive(Debug, Default)]
struct Inner {
    now: i64,
    bids: Vec<Level>,
    asks: Vec<Level>,
    book_ok: bool,
    last_trade: Option<i64>,
    orders: BTreeMap<u64, SimOrder>,
    next_id: u64,
    seq: i64,
    queue: Vec<OrderReport>,
    net: i64,
    avg: Option<i64>,
    realized: i128,
    fees: i128,
    routing_down: bool,
    fills: Vec<SimFill>,
}

pub struct SimBroker {
    cfg: SimConfig,
    inner: Mutex<Inner>,
}

fn id_num(broker_id: &str) -> Option<u64> {
    broker_id.strip_prefix('S')?.parse().ok()
}

impl SimBroker {
    pub fn new(cfg: SimConfig) -> Self {
        Self { cfg, inner: Mutex::new(Inner::default()) }
    }

    pub fn config(&self) -> &SimConfig {
        &self.cfg
    }

    pub fn now_ms(&self) -> i64 {
        self.inner.lock().unwrap().now
    }

    pub fn fills(&self) -> Vec<SimFill> {
        self.inner.lock().unwrap().fills.clone()
    }

    /// Resultado realizado e custos, em micros.
    pub fn pnl(&self) -> (i64, i64) {
        let i = self.inner.lock().unwrap();
        (i.realized as i64, i.fees as i64)
    }

    /// Simula queda do roteamento (teste de falha).
    pub fn set_routing_down(&self, down: bool) {
        self.inner.lock().unwrap().routing_down = down;
    }

    /// Livro novo (melhores níveis primeiro). `None` = livro inválido:
    /// nada executa contra ele até voltar.
    pub fn on_book(&self, ts: i64, book: Option<(&[Level], &[Level])>) {
        let mut i = self.inner.lock().unwrap();
        self.advance(&mut i, ts);
        match book {
            None => {
                i.book_ok = false;
                i.bids.clear();
                i.asks.clear();
            }
            Some((b, a)) => {
                i.book_ok = !b.is_empty() && !a.is_empty() && b[0].0 < a[0].0;
                i.bids = b.to_vec();
                i.asks = a.to_vec();
                self.on_book_change(&mut i);
            }
        }
    }

    /// Negócio da fita. `aggressor` = lado de quem agrediu (`None` =
    /// desconhecido). As corretoras compradora e vendedora não mudam a
    /// execução simulada e ficam com quem chama.
    pub fn on_trade(&self, ts: i64, price: i64, qty: i64, aggressor: Option<Side>) {
        let mut i = self.inner.lock().unwrap();
        self.advance(&mut i, ts);
        i.last_trade = Some(price);
        self.trigger_stops(&mut i);
        let ids: Vec<u64> = i.orders.keys().copied().collect();
        for id in ids {
            let (side, limit, leaves, queue) = {
                let o = &i.orders[&id];
                if !o.active || !o.triggered || o.r.status.is_terminal() || o.r.leaves_qty <= 0 {
                    continue;
                }
                let Some(limit) = o.r.limit_price_micros else { continue };
                (o.r.side, limit, o.r.leaves_qty, o.queue_ahead)
            };
            // atravessou o nosso preço: tudo executa no nosso preço
            let through = match side {
                Side::Buy => price < limit,
                Side::Sell => price > limit,
            };
            if through {
                self.fill(&mut i, id, limit, leaves, false);
                continue;
            }
            let hits_us = price == limit
                && matches!((side, aggressor), (Side::Buy, Some(Side::Sell)) | (Side::Sell, Some(Side::Buy)));
            if hits_us {
                let avail = qty - queue;
                i.orders.get_mut(&id).unwrap().queue_ahead = (queue - qty).max(0);
                if avail > 0 {
                    self.fill(&mut i, id, limit, avail.min(leaves), false);
                }
            }
        }
    }

    /// Avança o relógio e aplica o que estava esperando a latência.
    fn advance(&self, i: &mut Inner, ts: i64) {
        if ts > i.now {
            i.now = ts;
        }
        let now = i.now;
        let ids: Vec<u64> = i.orders.keys().copied().collect();
        for id in ids {
            // cancelamento pendente
            let cancel_due = i.orders[&id].cancel_at.is_some_and(|t| t <= now);
            if cancel_due {
                let o = i.orders.get_mut(&id).unwrap();
                o.cancel_at = None;
                if !o.r.status.is_terminal() {
                    o.r.status = OrderStatus::Canceled;
                    o.r.leaves_qty = 0;
                    self.push(i, id);
                }
                continue;
            }
            // alteração pendente
            let modify_due = i.orders[&id].modify.filter(|(t, _)| *t <= now).map(|(_, m)| m);
            if let Some(m) = modify_due {
                let o = i.orders.get_mut(&id).unwrap();
                o.modify = None;
                if !o.r.status.is_terminal() {
                    let price_changed = m.limit_price_micros.is_some_and(|p| Some(p) != o.r.limit_price_micros)
                        || m.stop_price_micros.is_some_and(|p| Some(p) != o.r.stop_price_micros);
                    if let Some(q) = m.quantity {
                        o.r.quantity = q;
                        o.r.leaves_qty = (q - o.r.filled_qty).max(0);
                    }
                    if m.limit_price_micros.is_some() {
                        o.r.limit_price_micros = m.limit_price_micros;
                    }
                    if m.stop_price_micros.is_some() {
                        o.r.stop_price_micros = m.stop_price_micros;
                    }
                    o.r.status = if o.r.filled_qty > 0 { OrderStatus::PartiallyFilled } else { OrderStatus::Accepted };
                    let reset = price_changed;
                    self.push(i, id);
                    if reset {
                        self.enter_queue(i, id);
                    }
                }
            }
            // ativação
            let activate = {
                let o = &i.orders[&id];
                !o.active && o.active_at <= now && !o.r.status.is_terminal()
            };
            if activate {
                let o = i.orders.get_mut(&id).unwrap();
                o.active = true;
                o.r.status = OrderStatus::Accepted;
                self.push(i, id);
                self.trigger_stops(i);
                self.work(i, id);
            }
        }
    }

    fn trigger_stops(&self, i: &mut Inner) {
        let Some(last) = i.last_trade else { return };
        let ids: Vec<u64> = i.orders.keys().copied().collect();
        for id in ids {
            let fire = {
                let o = &i.orders[&id];
                o.active
                    && !o.triggered
                    && !o.r.status.is_terminal()
                    && match (o.r.side, o.r.stop_price_micros) {
                        (Side::Buy, Some(s)) => last >= s,
                        (Side::Sell, Some(s)) => last <= s,
                        _ => false,
                    }
            };
            if fire {
                i.orders.get_mut(&id).unwrap().triggered = true;
                self.work(i, id);
            }
        }
    }

    /// Ordem ativa e disparada: executa o que cruza e põe o resto na fila.
    fn work(&self, i: &mut Inner, id: u64) {
        let (order_type, triggered) = {
            let o = &i.orders[&id];
            (o.r.order_type, o.triggered)
        };
        if !triggered {
            return;
        }
        match order_type {
            OrderType::Market => {
                if !i.book_ok {
                    let o = i.orders.get_mut(&id).unwrap();
                    o.r.status = OrderStatus::Rejected;
                    o.r.leaves_qty = 0;
                    o.r.text = Some("sem livro válido".into());
                    self.push(i, id);
                    return;
                }
                self.sweep(i, id, None);
                let o = i.orders.get_mut(&id).unwrap();
                if o.r.leaves_qty > 0 {
                    // livro gravado acabou: o resto não executa
                    o.r.status = OrderStatus::Canceled;
                    o.r.leaves_qty = 0;
                    o.r.text = Some("livro insuficiente: restante cancelado".into());
                    self.push(i, id);
                }
            }
            OrderType::Limit | OrderType::StopLimit => {
                let limit = i.orders[&id].r.limit_price_micros;
                if i.book_ok {
                    self.sweep(i, id, limit);
                }
                if i.orders[&id].r.leaves_qty > 0 {
                    self.enter_queue(i, id);
                }
            }
        }
    }

    /// Consome o lado oposto até `limit` (ou sem limite, a mercado).
    fn sweep(&self, i: &mut Inner, id: u64, limit: Option<i64>) {
        let side = i.orders[&id].r.side;
        let levels: Vec<Level> = if side == Side::Buy { i.asks.clone() } else { i.bids.clone() };
        let mut used: Vec<(usize, i64)> = Vec::new();
        for (n, (px, q)) in levels.iter().enumerate() {
            let leaves = i.orders[&id].r.leaves_qty;
            if leaves <= 0 {
                break;
            }
            let ok = match (side, limit) {
                (_, None) => true,
                (Side::Buy, Some(l)) => *px <= l,
                (Side::Sell, Some(l)) => *px >= l,
            };
            if !ok {
                break;
            }
            let take = leaves.min(*q);
            if take > 0 {
                self.fill(i, id, *px, take, true);
                used.push((n, take));
            }
        }
        // o livro simulado também perde o que consumimos (até o próximo livro)
        let book = if side == Side::Buy { &mut i.asks } else { &mut i.bids };
        for (n, take) in used {
            book[n].1 -= take;
        }
        book.retain(|l| l.1 > 0);
    }

    fn enter_queue(&self, i: &mut Inner, id: u64) {
        let (side, limit) = {
            let r = &i.orders[&id].r;
            (r.side, r.limit_price_micros)
        };
        let Some(limit) = limit else { return };
        let same = if side == Side::Buy { &i.bids } else { &i.asks };
        let ahead = same.iter().find(|l| l.0 == limit).map(|l| l.1).unwrap_or(0);
        i.orders.get_mut(&id).unwrap().queue_ahead = ahead;
    }

    fn on_book_change(&self, i: &mut Inner) {
        if !i.book_ok {
            return;
        }
        let ids: Vec<u64> = i.orders.keys().copied().collect();
        for id in ids {
            let (side, limit, leaves, queue) = {
                let o = &i.orders[&id];
                if !o.active || !o.triggered || o.r.status.is_terminal() || o.r.leaves_qty <= 0 {
                    continue;
                }
                let Some(l) = o.r.limit_price_micros else { continue };
                (o.r.side, l, o.r.leaves_qty, o.queue_ahead)
            };
            let best_opposite = if side == Side::Buy { i.asks.first() } else { i.bids.first() }.map(|l| l.0);
            let crossed = match (side, best_opposite) {
                (Side::Buy, Some(a)) => a <= limit,
                (Side::Sell, Some(b)) => b >= limit,
                _ => false,
            };
            if crossed {
                self.fill(i, id, limit, leaves, false);
                continue;
            }
            let same = if side == Side::Buy { &i.bids } else { &i.asks };
            let level = same.iter().find(|l| l.0 == limit).map(|l| l.1).unwrap_or(0);
            if level < queue {
                i.orders.get_mut(&id).unwrap().queue_ahead = level;
            }
        }
    }

    fn fill(&self, i: &mut Inner, id: u64, price: i64, qty: i64, taker: bool) {
        let side;
        {
            let o = i.orders.get_mut(&id).unwrap();
            let qty = qty.min(o.r.leaves_qty);
            if qty <= 0 {
                return;
            }
            let prev_total = o.r.avg_price_micros.unwrap_or(0) as i128 * o.r.filled_qty as i128;
            o.r.filled_qty += qty;
            o.r.leaves_qty -= qty;
            o.r.avg_price_micros =
                Some(((prev_total + price as i128 * qty as i128) / o.r.filled_qty as i128) as i64);
            o.r.status = if o.r.leaves_qty == 0 { OrderStatus::Filled } else { OrderStatus::PartiallyFilled };
            side = o.r.side;
        }
        let now = i.now;
        i.fills.push(SimFill { ts_ms: now, broker_id: format!("S{id}"), side, price_micros: price, qty, taker });
        self.book_position(i, side, price, qty);
        self.push(i, id);
    }

    /// Posição líquida, preço médio, resultado realizado e custos.
    fn book_position(&self, i: &mut Inner, side: Side, price: i64, qty: i64) {
        let signed = if side == Side::Buy { qty } else { -qty };
        i.fees += self.cfg.fee_per_contract_micros as i128 * qty as i128 / self.cfg.qty_scale as i128;
        let net = i.net;
        if net == 0 || (net > 0) == (signed > 0) {
            let total = i.avg.unwrap_or(price) as i128 * net.abs() as i128 + price as i128 * qty as i128;
            i.net = net + signed;
            i.avg = Some((total / i.net.abs() as i128) as i64);
            return;
        }
        let closing = qty.min(net.abs());
        let avg = i.avg.unwrap_or(price) as i128;
        let per_unit = if net > 0 { price as i128 - avg } else { avg - price as i128 };
        i.realized += self.money(per_unit * closing as i128);
        i.net = net + signed;
        i.avg = match i.net {
            0 => None,
            n if (n > 0) == (net > 0) => i.avg,
            _ => Some(price), // virou de lado: o resto abre no preço deste negócio
        };
    }

    /// (diferença de preço em micros × quantidade) → micros de moeda.
    fn money(&self, price_x_qty: i128) -> i128 {
        (price_x_qty as f64 * self.cfg.value_per_point / self.cfg.qty_scale as f64) as i128
    }

    fn push(&self, i: &mut Inner, id: u64) {
        i.seq += 1;
        let seq = i.seq;
        let o = i.orders.get_mut(&id).unwrap();
        o.r.event_seq = Some(seq);
        let r = o.r.clone();
        i.queue.push(r);
    }

    fn new_order(&self, i: &mut Inner, req: &OrderRequest, client_id: Option<String>) -> String {
        i.next_id += 1;
        let id = i.next_id;
        let triggered = req.spec.order_type != OrderType::StopLimit;
        let r = OrderReport {
            broker_id: Some(format!("S{id}")),
            client_id,
            symbol: req.symbol.clone(),
            side: req.side,
            order_type: req.spec.order_type,
            quantity: req.quantity,
            filled_qty: 0,
            leaves_qty: req.quantity,
            limit_price_micros: req.spec.limit_price_micros,
            stop_price_micros: req.spec.stop_price_micros,
            avg_price_micros: None,
            status: OrderStatus::Submitted,
            raw_status: None,
            event_seq: None,
            text: None,
        };
        let active_at = i.now + self.cfg.latency_ms;
        i.orders.insert(id, SimOrder { r, active_at, active: false, queue_ahead: 0, triggered, cancel_at: None, modify: None });
        self.push(i, id);
        // latência zero: entra na hora
        let now = i.now;
        self.advance(i, now);
        format!("S{id}")
    }

    fn working(&self, i: &Inner, broker_id: &str) -> Result<u64, BrokerError> {
        let id = id_num(broker_id).ok_or_else(|| BrokerError::Rejected(format!("ordem {broker_id} desconhecida")))?;
        match i.orders.get(&id) {
            None => Err(BrokerError::Rejected(format!("ordem {broker_id} desconhecida"))),
            Some(o) if o.r.status.is_terminal() => Err(BrokerError::Rejected("ordem já encerrada".into())),
            Some(_) => Ok(id),
        }
    }
}

#[async_trait]
impl Broker for SimBroker {
    fn name(&self) -> &str {
        "sim"
    }

    fn supports(&self, _t: OrderType) -> bool {
        true
    }

    async fn routing_ok(&self) -> Result<(), BrokerError> {
        if self.inner.lock().unwrap().routing_down {
            return Err(BrokerError::Unavailable("roteamento simulado fora".into()));
        }
        Ok(())
    }

    async fn check(&self, req: &OrderRequest) -> Result<(), BrokerError> {
        if !req.symbol.eq_ignore_ascii_case(&self.cfg.symbol) {
            return Err(BrokerError::Rejected(format!("simulador só negocia {}", self.cfg.symbol)));
        }
        Ok(())
    }

    async fn submit(&self, req: &OrderRequest) -> Result<SubmitAck, BrokerError> {
        self.check(req).await?;
        let mut i = self.inner.lock().unwrap();
        if i.routing_down {
            return Err(BrokerError::Unavailable("roteamento simulado fora".into()));
        }
        let broker_id = self.new_order(&mut i, req, Some(req.client_id.clone()));
        Ok(SubmitAck { broker_id: Some(broker_id), report: None })
    }

    async fn modify(&self, broker_id: &str, m: &ModifyRequest) -> Result<(), BrokerError> {
        let mut i = self.inner.lock().unwrap();
        let id = self.working(&i, broker_id)?;
        let at = i.now + self.cfg.latency_ms;
        i.orders.get_mut(&id).unwrap().modify = Some((at, *m));
        let now = i.now;
        self.advance(&mut i, now);
        Ok(())
    }

    async fn cancel(&self, broker_id: &str) -> Result<(), BrokerError> {
        let mut i = self.inner.lock().unwrap();
        let id = self.working(&i, broker_id)?;
        let at = i.now + self.cfg.latency_ms;
        i.orders.get_mut(&id).unwrap().cancel_at = Some(at);
        let now = i.now;
        self.advance(&mut i, now);
        Ok(())
    }

    async fn cancel_all(&self, symbol: Option<&str>) -> Result<u32, BrokerError> {
        let mut i = self.inner.lock().unwrap();
        let at = i.now + self.cfg.latency_ms;
        let mut n = 0;
        for o in i.orders.values_mut() {
            let same = symbol.is_none_or(|s| o.r.symbol.eq_ignore_ascii_case(s));
            if same && !o.r.status.is_terminal() && o.cancel_at.is_none() {
                o.cancel_at = Some(at);
                n += 1;
            }
        }
        let now = i.now;
        self.advance(&mut i, now);
        Ok(n)
    }

    async fn zero_position(&self, symbol: &str, _kind: PositionKind) -> Result<SubmitAck, BrokerError> {
        let mut i = self.inner.lock().unwrap();
        if i.net == 0 {
            return Err(BrokerError::Rejected("sem posição para zerar".into()));
        }
        let req = OrderRequest {
            client_id: String::new(),
            symbol: symbol.to_string(),
            side: if i.net > 0 { Side::Sell } else { Side::Buy },
            quantity: i.net.abs(),
            spec: OrderSpec::market(),
        };
        let next = i.next_id + 1;
        let broker_id = self.new_order(&mut i, &req, Some(format!("zero-S{next}")));
        Ok(SubmitAck { broker_id: Some(broker_id), report: None })
    }

    async fn orders(&self) -> Result<Vec<OrderReport>, BrokerError> {
        Ok(self.inner.lock().unwrap().orders.values().map(|o| o.r.clone()).collect())
    }

    async fn position(&self, symbol: &str) -> Result<PositionReport, BrokerError> {
        if !symbol.eq_ignore_ascii_case(&self.cfg.symbol) {
            return Ok(PositionReport::default());
        }
        let i = self.inner.lock().unwrap();
        Ok(PositionReport { net_qty: i.net, avg_price_micros: i.avg })
    }

    async fn equity_micros(&self) -> Result<i64, BrokerError> {
        let i = self.inner.lock().unwrap();
        let mark = match (i.bids.first(), i.asks.first()) {
            (Some(b), Some(a)) if i.book_ok => Some((b.0 + a.0) / 2),
            _ => i.last_trade,
        };
        let unrealized = match (i.avg, mark) {
            (Some(avg), Some(m)) if i.net != 0 => self.money((m as i128 - avg as i128) * i.net as i128),
            _ => 0,
        };
        Ok((self.cfg.initial_equity_micros as i128 + i.realized - i.fees + unrealized) as i64)
    }

    async fn poll_updates(&self) -> Result<Vec<OrderReport>, BrokerError> {
        Ok(std::mem::take(&mut self.inner.lock().unwrap().queue))
    }
}
