//! Conector ProfitDLL (Nelogica): dados da B3 com agressor oficial e
//! agentes, e corretora para o motor de ordens.
//!
//! Desenho (r19):
//! - Callbacks da DLL só copiam para uma fila ([`queue`]). Única exceção:
//!   o callback de negócio chama `TranslateTrade`, porque o ponteiro do
//!   negócio só vale durante o callback e o manual manda traduzi-lo com essa
//!   função.
//! - [`ProfitConnector::pump`] drena a fila fora do callback: atualiza o
//!   estado da conexão, normaliza negócios ([`market`]), lê o livro com
//!   `GetPriceGroup` e busca detalhes das ordens com `GetOrderDetails`.
//! - [`ProfitConnector`] implementa [`Broker`]. Tudo o que sai para a
//!   corretora continua passando pelo executor governado (kill switch,
//!   limites, aprovação); este módulo não decide nada sozinho.
//! - O modo padrão é só dados de mercado. Roteamento exige configuração
//!   explícita.
//! - A parte que carrega a DLL ([`ffi`]) só existe no Windows x64. O resto
//!   compila e é testado em qualquer sistema com uma DLL simulada.

pub mod abi;
pub mod api;
#[cfg(windows)]
pub mod cofre;
#[cfg(windows)]
pub mod ffi;
pub mod gravador;
pub mod market;
pub mod queue;
pub mod simulada;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

use async_trait::async_trait;
use serde::Serialize;

use self::abi::*;
use self::api::{ProfitApi, ProfitOrder, ProfitPosition, SendArgs};
use self::market::{MarketStats, TradeNormalizer};
use self::queue::{CallbackSource, RawEvent};
use crate::events::{EventBus, MarketEvent};
use crate::flow::Trade;
use crate::model::{from_micros, to_micros, BookLevel, BookSide, BookSnapshot};
use crate::orders::profit_status;
use crate::orders::{
    Broker, BrokerError, ModifyRequest, OrderReport, OrderRequest, OrderType, PositionKind, PositionReport, SubmitAck,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ProfitMode {
    /// `DLLInitializeMarketLogin`: só dados. Toda ordem é recusada aqui.
    MarketOnly,
    /// `DLLInitializeLogin`: dados e roteamento.
    Routing,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProfitSymbol {
    pub ticker: String,
    /// "F" (BMF, futuros) ou "B" (Bovespa, ações).
    pub exchange: String,
    /// Reais por ponto por contrato (WDO 10, WIN 0,20, ação 1).
    pub value_per_point: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfitConfig {
    pub mode: ProfitMode,
    pub symbols: Vec<ProfitSymbol>,
    /// Patrimônio de referência para o limite de perda diária. Sem ele, o
    /// conector não informa patrimônio e o executor não envia (fail-closed).
    pub base_equity_micros: Option<i64>,
    /// Fuso do horário dos negócios da DLL (Brasília = -180).
    pub utc_offset_minutes: i32,
    pub book_depth: usize,
    pub position_type: PositionKind,
}

impl Default for ProfitConfig {
    fn default() -> Self {
        Self {
            mode: ProfitMode::MarketOnly,
            symbols: vec![ProfitSymbol { ticker: "WDOF27".into(), exchange: EXCHANGE_BMF.into(), value_per_point: 10.0 }],
            base_equity_micros: None,
            utc_offset_minutes: -180,
            book_depth: 10,
            position_type: PositionKind::DayTrade,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ConnState {
    pub login: Option<i32>,
    pub routing: Option<i32>,
    pub market: Option<i32>,
    pub market_login: Option<i32>,
}

impl ConnState {
    pub fn market_ok(&self) -> bool {
        self.market == Some(MARKET_CONNECTED)
    }
    pub fn routing_ok(&self) -> bool {
        self.login == Some(LOGIN_CONNECTED) && self.routing == Some(ROTEAMENTO_BROKER_CONNECTED)
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PumpStats {
    pub events: u64,
    pub lost: u64,
    pub books_published: u64,
    pub book_errors: u64,
    pub books_in_auction: u64,
    pub order_lookups: u64,
    pub order_errors: u64,
    pub unparsed_orders: u64,
    pub trade_lost: u64,
    pub market: MarketStats,
}

/// Negócios de pregão passado já recebidos (ver `request_history`).
#[derive(Debug, Clone, Default)]
pub struct History {
    /// Em ordem de horário e número; edições da bolsa já aplicadas.
    pub trades: Vec<Trade>,
    /// A DLL avisou que terminou (`TC_LAST_PACKET`).
    pub done: bool,
    /// Negócios perdidos na tradução: com algum, o pregão está incompleto.
    pub lost: u64,
    pub invalid: u64,
    pub corrections: u64,
}

struct HistoryState {
    normalizer: TradeNormalizer,
    /// posição de cada negócio em `h.trades`, pelo número da bolsa
    pos: HashMap<(String, String), usize>,
    h: History,
}

#[derive(Default)]
struct BookState {
    in_batch: bool,
    dirty: bool,
}

struct State {
    source: CallbackSource,
    conn: ConnState,
    normalizer: TradeNormalizer,
    books: HashMap<(String, String), BookState>,
    pending_orders: BTreeSet<i64>,
    messages: HashMap<i64, String>,
    reports: Vec<OrderReport>,
    last_price: HashMap<String, i64>,
    stats: PumpStats,
    history: Option<HistoryState>,
}

pub struct ProfitConnector<A: ProfitApi> {
    api: A,
    cfg: ProfitConfig,
    bus: Option<EventBus>,
    state: Mutex<State>,
}

/// Lucro do dia de um ativo, em micros de reais.
///
/// Realizado pelo casamento das médias do dia (compra × venda) mais o aberto
/// marcado no último negócio. Vale para posição que começou o dia zerada
/// (day trade); posição carregada de dias anteriores precisa de outra fonte.
pub fn day_pnl_micros(p: &ProfitPosition, last_price_micros: Option<i64>, value_per_point: f64) -> Option<i64> {
    let matched = p.day_buy_qty.min(p.day_sell_qty) as f64;
    let realized = matched * (p.day_avg_sell - p.day_avg_buy) * value_per_point;
    let net = signed_open(p);
    let open = if net == 0 {
        0.0
    } else {
        let last = from_micros(last_price_micros?);
        net as f64 * (last - p.open_avg_price) * value_per_point
    };
    Some(to_micros(realized + open))
}

fn signed_open(p: &ProfitPosition) -> i64 {
    match p.open_side {
        2 => -p.open_qty.abs(),
        _ => p.open_qty.abs(),
    }
}

fn price_opt(v: f64) -> Option<i64> {
    (v > 0.0).then(|| to_micros(v))
}

/// Ordem da DLL → relato normalizado. `None` se lado ou tipo forem códigos
/// que o manual não lista.
pub fn order_report(o: &ProfitOrder, message: Option<&String>) -> Option<OrderReport> {
    let side = profit_status::side(o.side as i32)?;
    let order_type = profit_status::order_type(o.order_type as i32)?;
    let text = if !o.text.is_empty() { Some(o.text.clone()) } else { message.cloned() };
    Some(OrderReport {
        broker_id: Some(o.local_id.to_string()),
        client_id: None,
        symbol: o.ticker.clone(),
        side,
        order_type,
        quantity: o.quantity,
        filled_qty: o.traded_qty,
        leaves_qty: o.leaves_qty,
        limit_price_micros: if order_type == OrderType::Market { None } else { price_opt(o.price) },
        stop_price_micros: if order_type == OrderType::StopLimit { price_opt(o.stop_price) } else { None },
        avg_price_micros: price_opt(o.avg_price),
        status: profit_status::order_status(o.status as i32),
        raw_status: Some(o.status as i32),
        event_seq: (o.event_id > 0).then_some(o.event_id),
        text,
    })
}

/// Código de erro de envio → erro do motor de ordens.
pub fn send_error(code: i64) -> BrokerError {
    let c = code as i32;
    let name = nl_name(code);
    match c {
        NL_NOT_INITIALIZED | NL_NO_LOGIN | NL_MARKET_ONLY | NL_NO_LICENSE => BrokerError::Unavailable(name),
        NL_INVALID_ARGS | NL_INVALID_TICKER | NL_EXCHANGE_UNKNOWN | NL_NO_PASSWORD | NL_VERSION_NOT_SUPPORTED
        | NL_NOT_FOUND => BrokerError::Rejected(name),
        // erro interno ou retorno inesperado: não dá para garantir que nada
        // saiu. O motor marca como desconhecida e a reconciliação confere.
        _ => BrokerError::Transport(name),
    }
}

fn cmd_error(code: i32) -> BrokerError {
    send_error(code as i64)
}

impl<A: ProfitApi> ProfitConnector<A> {
    pub fn new(api: A, source: CallbackSource, cfg: ProfitConfig, bus: Option<EventBus>) -> Self {
        let normalizer = TradeNormalizer::new(cfg.utc_offset_minutes);
        Self {
            api,
            cfg,
            bus,
            state: Mutex::new(State {
                source,
                conn: ConnState::default(),
                normalizer,
                books: HashMap::new(),
                pending_orders: BTreeSet::new(),
                messages: HashMap::new(),
                reports: Vec::new(),
                last_price: HashMap::new(),
                stats: PumpStats::default(),
                history: None,
            }),
        }
    }

    pub fn api(&self) -> &A {
        &self.api
    }

    pub fn config(&self) -> &ProfitConfig {
        &self.cfg
    }

    /// Assina negócios e livro dos ativos configurados.
    pub fn subscribe_all(&self) -> Result<(), String> {
        for s in &self.cfg.symbols {
            self.api
                .subscribe_ticker(&s.ticker, &s.exchange)
                .map_err(|c| format!("{}: SubscribeTicker {}", s.ticker, nl_name(c as i64)))?;
            self.api
                .subscribe_depth(&s.ticker, &s.exchange)
                .map_err(|c| format!("{}: SubscribePriceDepth {}", s.ticker, nl_name(c as i64)))?;
        }
        Ok(())
    }

    /// Pede os negócios de um pregão passado. Datas `DD/MM/YYYY HH:mm:SS` no
    /// horário da bolsa. O andamento sai por [`Self::history_len`] e o
    /// resultado por [`Self::take_history`].
    pub fn request_history(&self, ticker: &str, exchange: &str, start: &str, end: &str) -> Result<(), String> {
        self.state.lock().unwrap().history = Some(HistoryState {
            normalizer: TradeNormalizer::new(self.cfg.utc_offset_minutes),
            pos: HashMap::new(),
            h: History::default(),
        });
        self.api
            .history_trades(ticker, exchange, start, end)
            .map_err(|c| format!("{ticker}: GetHistoryTrades {}", nl_name(c as i64)))
    }

    /// (negócios recebidos até agora, terminou).
    pub fn history_len(&self) -> (usize, bool) {
        self.state.lock().unwrap().history.as_ref().map_or((0, false), |s| (s.h.trades.len(), s.h.done))
    }

    /// Entrega o histórico em ordem de horário e encerra o pedido.
    pub fn take_history(&self) -> Option<History> {
        let mut h = self.state.lock().unwrap().history.take()?.h;
        h.trades.sort_by_key(|t| (t.time_ms, t.trade_id.parse::<u64>().unwrap_or(0)));
        Some(h)
    }

    pub fn conn_state(&self) -> ConnState {
        self.state.lock().unwrap().conn.clone()
    }

    pub fn stats(&self) -> PumpStats {
        let st = self.state.lock().unwrap();
        PumpStats { market: st.normalizer.stats.clone(), ..st.stats.clone() }
    }

    pub fn last_price(&self, ticker: &str) -> Option<i64> {
        self.state.lock().unwrap().last_price.get(ticker).copied()
    }

    fn symbol(&self, ticker: &str) -> Option<&ProfitSymbol> {
        self.cfg.symbols.iter().find(|s| s.ticker == ticker)
    }

    fn exchange_of(&self, ticker: &str) -> Result<&str, BrokerError> {
        self.symbol(ticker)
            .map(|s| s.exchange.as_str())
            .ok_or_else(|| BrokerError::Rejected(format!("{ticker} não está configurado no conector ProfitDLL")))
    }

    fn routing_mode(&self) -> Result<(), BrokerError> {
        match self.cfg.mode {
            ProfitMode::Routing => Ok(()),
            ProfitMode::MarketOnly => Err(BrokerError::Unavailable("conector ProfitDLL em modo só dados".into())),
        }
    }

    /// Drena a fila dos callbacks e faz o trabalho que não pode ser feito
    /// dentro deles. Devolve os eventos de mercado gerados (também
    /// publicados no barramento, se houver).
    pub fn pump(&self) -> Vec<MarketEvent> {
        let mut st = self.state.lock().unwrap();
        let (events, lost) = st.source.drain();
        let mut out = Vec::new();
        st.stats.events += events.len() as u64;
        if lost > 0 {
            st.stats.lost += lost;
            out.push(st.normalizer.gap(&format!("{lost} eventos da DLL descartados (fila cheia)")));
        }
        for ev in events {
            match ev {
                RawEvent::State { kind, result } => {
                    let was_market = st.conn.market_ok();
                    match kind {
                        CONNECTION_STATE_LOGIN => st.conn.login = Some(result),
                        CONNECTION_STATE_ROTEAMENTO => st.conn.routing = Some(result),
                        CONNECTION_STATE_MARKET_DATA => st.conn.market = Some(result),
                        CONNECTION_STATE_MARKET_LOGIN => st.conn.market_login = Some(result),
                        _ => {}
                    }
                    if was_market && !st.conn.market_ok() {
                        out.push(st.normalizer.gap("market data desconectado"));
                    }
                }
                RawEvent::Trade(t) => {
                    if let Some(ev) = st.normalizer.on_trade(&t) {
                        if let MarketEvent::Trade(tr) = &ev {
                            st.last_price.insert(tr.stream.symbol.clone(), tr.price_micros);
                        }
                        out.push(ev);
                    }
                }
                RawEvent::History { trade, code, last } => {
                    let Some(s) = st.history.as_mut() else { continue };
                    match trade.map(|t| s.normalizer.on_trade(&t)) {
                        Some(Some(MarketEvent::Trade(t))) => {
                            s.pos.insert((t.stream.session.clone(), t.trade_id.clone()), s.h.trades.len());
                            s.h.trades.push(t);
                        }
                        Some(Some(MarketEvent::TradeCorrection(t))) => {
                            s.h.corrections += 1;
                            let k = (t.stream.session.clone(), t.trade_id.clone());
                            match s.pos.get(&k) {
                                Some(&i) => s.h.trades[i] = t,
                                None => {
                                    s.pos.insert(k, s.h.trades.len());
                                    s.h.trades.push(t);
                                }
                            }
                        }
                        None if code != NL_OK => s.h.lost += 1,
                        _ => {}
                    }
                    s.h.invalid = s.normalizer.stats.invalid;
                    s.h.done |= last;
                }
                RawEvent::TradeLost { ticker, code } => {
                    st.stats.trade_lost += 1;
                    out.push(MarketEvent::FeedGap {
                        source: market::SOURCE.into(),
                        symbol: Some(ticker),
                        reason: format!("TranslateTrade falhou: {}", nl_name(code as i64)),
                    });
                }
                RawEvent::Depth { ticker, exchange, update_type, .. } => {
                    let b = st.books.entry((ticker, exchange)).or_default();
                    match update_type {
                        UT_PREPARE => b.in_batch = true,
                        UT_FLUSH => {
                            b.in_batch = false;
                            b.dirty = true;
                        }
                        _ => b.dirty = true,
                    }
                }
                RawEvent::OrderChanged { local_id, .. } => {
                    if local_id > 0 {
                        st.pending_orders.insert(local_id);
                    }
                }
                RawEvent::Message { local_id, code, text, .. } => {
                    if local_id > 0 {
                        if !text.is_empty() {
                            st.messages.insert(local_id, format!("[{code}] {text}"));
                        }
                        st.pending_orders.insert(local_id);
                    }
                }
            }
        }

        // livro: lido só fora do callback, e nunca no meio de um lote
        let ready: Vec<(String, String)> =
            st.books.iter().filter(|(_, b)| b.dirty && !b.in_batch).map(|(k, _)| k.clone()).collect();
        for (ticker, exchange) in ready {
            if let Some(b) = st.books.get_mut(&(ticker.clone(), exchange.clone())) {
                b.dirty = false;
            }
            match self.read_book(&ticker, &exchange) {
                Ok(Some(book)) => {
                    st.stats.books_published += 1;
                    out.push(MarketEvent::Book { symbol: ticker, book });
                }
                Ok(None) => st.stats.books_in_auction += 1,
                Err(_) => st.stats.book_errors += 1,
            }
        }

        // ordens: detalhes buscados fora do callback
        let ids: Vec<i64> = std::mem::take(&mut st.pending_orders).into_iter().collect();
        for id in ids {
            st.stats.order_lookups += 1;
            match self.api.order_details(id) {
                Ok(o) => {
                    let msg = st.messages.get(&id).cloned();
                    match order_report(&o, msg.as_ref()) {
                        Some(r) => st.reports.push(r),
                        None => st.stats.unparsed_orders += 1,
                    }
                }
                Err(_) => {
                    st.stats.order_errors += 1;
                    // tenta de novo no próximo pump
                    st.pending_orders.insert(id);
                }
            }
        }
        drop(st);

        if let Some(bus) = &self.bus {
            for ev in &out {
                bus.publish(ev.clone());
            }
        }
        out
    }

    /// Livro dos dois lados. `None` em leilão (preço teórico no topo).
    fn read_book(&self, ticker: &str, exchange: &str) -> Result<Option<BookSnapshot>, i32> {
        let mut levels = Vec::new();
        for (side, book_side) in [(BS_BUY, BookSide::Bid), (BS_SELL, BookSide::Ask)] {
            let n = self.api.depth_count(ticker, exchange, side)?.max(0) as usize;
            for pos in 0..n.min(self.cfg.book_depth) {
                let g = self.api.price_group(ticker, exchange, side, pos as i32)?;
                if g.theoric {
                    return Ok(None);
                }
                levels.push(BookLevel { price_micros: to_micros(g.price), quantity: g.quantity, side: book_side });
            }
        }
        Ok(Some(BookSnapshot { symbol: ticker.into(), depth: Some(self.cfg.book_depth as i64), levels }))
    }

    fn send_args(&self, req: &OrderRequest) -> Result<SendArgs, BrokerError> {
        let exchange = self.exchange_of(&req.symbol)?.to_string();
        let (price, stop) = match req.spec.order_type {
            OrderType::Market => (-1.0, -1.0),
            OrderType::Limit => (from_micros(req.spec.limit_price_micros.unwrap_or(0)), -1.0),
            OrderType::StopLimit => (
                from_micros(req.spec.limit_price_micros.unwrap_or(0)),
                from_micros(req.spec.stop_price_micros.unwrap_or(0)),
            ),
        };
        Ok(SendArgs {
            ticker: req.symbol.clone(),
            exchange,
            side: profit_status::side_code(req.side) as u8,
            order_type: profit_status::order_type_code(req.spec.order_type) as u8,
            price,
            stop_price: stop,
            quantity: req.quantity,
        })
    }

    fn local_id(broker_id: &str) -> Result<i64, BrokerError> {
        broker_id
            .parse::<i64>()
            .ok()
            .filter(|v| *v > 0)
            .ok_or_else(|| BrokerError::Rejected(format!("id de ordem ProfitDLL inválido: {broker_id}")))
    }

    fn position_type(&self, kind: PositionKind) -> u8 {
        match kind {
            PositionKind::DayTrade => CPT_DAY_TRADE,
            PositionKind::Consolidated => CPT_CONSOLIDATED,
        }
    }

    fn raw_position(&self, ticker: &str) -> Result<ProfitPosition, BrokerError> {
        let exchange = self.exchange_of(ticker)?;
        match self.api.position(ticker, exchange, self.position_type(self.cfg.position_type)) {
            Ok(p) => Ok(p),
            Err(NL_NO_POSITION) => Ok(ProfitPosition::default()),
            Err(c) => Err(BrokerError::Transport(format!("GetPositionV2 {}", nl_name(c as i64)))),
        }
    }
}

#[async_trait]
impl<A: ProfitApi> Broker for ProfitConnector<A> {
    fn name(&self) -> &str {
        "profitdll"
    }

    fn supports(&self, _order_type: OrderType) -> bool {
        true
    }

    async fn routing_ok(&self) -> Result<(), BrokerError> {
        self.routing_mode()?;
        self.pump();
        let c = self.conn_state();
        if c.routing_ok() {
            Ok(())
        } else {
            Err(BrokerError::Unavailable(format!(
                "roteamento ProfitDLL fora (login {:?}, roteamento {:?})",
                c.login, c.routing
            )))
        }
    }

    async fn check(&self, req: &OrderRequest) -> Result<(), BrokerError> {
        self.routing_mode()?;
        self.send_args(req).map(|_| ())
    }

    async fn submit(&self, req: &OrderRequest) -> Result<SubmitAck, BrokerError> {
        self.routing_mode()?;
        let args = self.send_args(req)?;
        let ret = self.api.send_order(&args);
        if ret > 0 {
            Ok(SubmitAck { broker_id: Some(ret.to_string()), report: None })
        } else {
            Err(send_error(ret))
        }
    }

    async fn modify(&self, broker_id: &str, m: &ModifyRequest) -> Result<(), BrokerError> {
        self.routing_mode()?;
        let id = Self::local_id(broker_id)?;
        // a DLL pede preço, stop e quantidade juntos: completa com o atual
        let cur = self
            .api
            .order_details(id)
            .map_err(|c| BrokerError::Transport(format!("GetOrderDetails {}", nl_name(c as i64))))?;
        let price = m.limit_price_micros.map(from_micros).unwrap_or(cur.price);
        let stop = m.stop_price_micros.map(from_micros).unwrap_or(if cur.order_type == 4 { cur.stop_price } else { -1.0 });
        let qty = m.quantity.unwrap_or(cur.quantity);
        self.api.change_order(id, price, stop, qty).map_err(cmd_error)
    }

    async fn cancel(&self, broker_id: &str) -> Result<(), BrokerError> {
        self.routing_mode()?;
        let id = Self::local_id(broker_id)?;
        self.api.cancel_order(id).map_err(cmd_error)
    }

    async fn cancel_all(&self, symbol: Option<&str>) -> Result<u32, BrokerError> {
        self.routing_mode()?;
        match symbol {
            Some(t) => {
                let ex = self.exchange_of(t)?;
                self.api.cancel_orders(t, ex).map_err(cmd_error)?;
            }
            None => self.api.cancel_all_orders().map_err(cmd_error)?,
        }
        // a DLL não informa quantas: cada cancelamento chega pelo callback
        Ok(0)
    }

    async fn zero_position(&self, symbol: &str, kind: PositionKind) -> Result<SubmitAck, BrokerError> {
        self.routing_mode()?;
        let ex = self.exchange_of(symbol)?;
        let ret = self.api.zero_position(symbol, ex, self.position_type(kind));
        if ret > 0 {
            Ok(SubmitAck { broker_id: Some(ret.to_string()), report: None })
        } else {
            Err(send_error(ret))
        }
    }

    async fn orders(&self) -> Result<Vec<OrderReport>, BrokerError> {
        self.routing_mode()?;
        let all = self
            .api
            .all_orders()
            .map_err(|c| BrokerError::Transport(format!("EnumerateAllOrders {}", nl_name(c as i64))))?;
        Ok(all.iter().filter_map(|o| order_report(o, None)).collect())
    }

    async fn position(&self, symbol: &str) -> Result<PositionReport, BrokerError> {
        self.routing_mode()?;
        let p = self.raw_position(symbol)?;
        let net = signed_open(&p);
        Ok(PositionReport { net_qty: net, avg_price_micros: if net == 0 { None } else { price_opt(p.open_avg_price) } })
    }

    async fn equity_micros(&self) -> Result<i64, BrokerError> {
        self.routing_mode()?;
        let base = self.cfg.base_equity_micros.ok_or_else(|| {
            BrokerError::Unsupported("ProfitDLL não informa patrimônio: defina o patrimônio de referência".into())
        })?;
        self.pump();
        let mut total = base;
        for s in &self.cfg.symbols {
            let p = self.raw_position(&s.ticker)?;
            let pnl = day_pnl_micros(&p, self.last_price(&s.ticker), s.value_per_point).ok_or_else(|| {
                BrokerError::Unavailable(format!("{}: posição aberta sem último preço para marcar", s.ticker))
            })?;
            total += pnl;
        }
        Ok(total)
    }

    async fn poll_updates(&self) -> Result<Vec<OrderReport>, BrokerError> {
        self.pump();
        Ok(std::mem::take(&mut self.state.lock().unwrap().reports))
    }
}
