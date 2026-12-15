//! Carregamento da ProfitDLL no Windows x64.
//!
//! NÃO TESTADO CONTRA A DLL REAL. Escrito a partir do manual; a parte que
//! não depende do Windows (cópia dos callbacks, normalização, corretora) é
//! testada com uma DLL simulada. O que conferir no Windows está em
//! `docs/PROFITDLL.md`.
//!
//! Regras seguidas aqui:
//! - Callbacks só copiam para a fila e retornam. Nenhuma função da DLL é
//!   chamada dentro deles, com uma exceção: `TranslateTrade` no callback de
//!   negócio, porque o ponteiro do negócio só vale durante o callback.
//! - Chave de ativação, usuário e senhas vêm de variáveis de ambiente ou do
//!   cofre do Windows (`cofre`, só dados) e nunca vão para log, `Debug` ou banco.
//! - Toda chamada à DLL fora dos callbacks passa por um `Mutex`, uma de cada
//!   vez.

use std::ffi::c_void;
use std::fmt;
use std::sync::{Mutex, OnceLock};

use super::abi::*;
use super::api::*;
use super::queue::{self, copy, CallbackSink, CallbackSource, RawEvent};
use super::ProfitMode;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

type StateCb = extern "system" fn(i32, i32);
type TradeCb = extern "system" fn(*const AssetIdentifier, TradePtr, u32);
type OrderCb = extern "system" fn(*const OrderIdentifier);
type DepthCb = extern "system" fn(*const AssetIdentifier, u8, i32, u8);
type MessageCb = extern "system" fn(*const TradingMessageResult);
type EnumOrdersCb = extern "system" fn(*const ConnectorOrder, isize) -> i32;
type Null = *const c_void;

#[allow(clippy::type_complexity)]
struct Fns {
    initialize_login: unsafe extern "system" fn(
        PWideChar, PWideChar, PWideChar, Option<StateCb>,
        Null, Null, Null, Null, Null, Null, Null, Null, Null, Null,
    ) -> i32,
    initialize_market_login: unsafe extern "system" fn(
        PWideChar, PWideChar, PWideChar, Option<StateCb>,
        Null, Null, Null, Null, Null, Null, Null,
    ) -> i32,
    finalize: unsafe extern "system" fn() -> i32,
    set_trade_callback_v2: unsafe extern "system" fn(Option<TradeCb>) -> i32,
    set_history_trade_callback_v2: unsafe extern "system" fn(Option<TradeCb>) -> i32,
    get_history_trades: unsafe extern "system" fn(PWideChar, PWideChar, PWideChar, PWideChar) -> i32,
    set_order_callback: unsafe extern "system" fn(Option<OrderCb>) -> i32,
    set_price_depth_callback: unsafe extern "system" fn(Option<DepthCb>) -> i32,
    set_trading_message_result_callback: unsafe extern "system" fn(Option<MessageCb>) -> i32,
    translate_trade: unsafe extern "system" fn(TradePtr, *mut ConnectorTrade) -> i32,
    subscribe_ticker: unsafe extern "system" fn(PWideChar, PWideChar) -> i32,
    subscribe_price_depth: unsafe extern "system" fn(*const AssetIdentifier) -> i32,
    get_price_depth_side_count: unsafe extern "system" fn(*const AssetIdentifier, u8) -> i32,
    get_price_group: unsafe extern "system" fn(*const AssetIdentifier, u8, i32, *mut PriceGroup) -> i32,
    send_order: unsafe extern "system" fn(*const SendOrder) -> i64,
    send_change_order_v2: unsafe extern "system" fn(*const ChangeOrder) -> i32,
    send_cancel_order_v2: unsafe extern "system" fn(*const CancelOrder) -> i32,
    send_cancel_orders_v2: unsafe extern "system" fn(*const CancelOrders) -> i32,
    send_cancel_all_orders_v2: unsafe extern "system" fn(*const CancelAllOrders) -> i32,
    send_zero_position_v2: unsafe extern "system" fn(*const ZeroPosition) -> i64,
    get_position_v2: unsafe extern "system" fn(*mut TradingAccountPosition) -> i32,
    get_order_details: unsafe extern "system" fn(*mut OrderOut) -> i32,
    enumerate_all_orders: unsafe extern "system" fn(*const AccountIdentifier, u8, isize, EnumOrdersCb) -> i32,
}

unsafe fn sym<T: Copy>(module: *mut c_void, name: &str) -> Result<T, String> {
    let mut z = name.as_bytes().to_vec();
    z.push(0);
    let p = GetProcAddress(module, z.as_ptr());
    if p.is_null() {
        return Err(format!("função {name} não encontrada na ProfitDLL"));
    }
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*mut c_void>());
    Ok(std::mem::transmute_copy::<*mut c_void, T>(&p))
}

impl Fns {
    unsafe fn load(path: &str) -> Result<Self, String> {
        let w = to_wide(path);
        let m = LoadLibraryW(w.as_ptr());
        if m.is_null() {
            return Err(format!("não consegui carregar {path}"));
        }
        Ok(Self {
            initialize_login: sym(m, "DLLInitializeLogin")?,
            initialize_market_login: sym(m, "DLLInitializeMarketLogin")?,
            finalize: sym(m, "DLLFinalize")?,
            set_trade_callback_v2: sym(m, "SetTradeCallbackV2")?,
            set_history_trade_callback_v2: sym(m, "SetHistoryTradeCallbackV2")?,
            get_history_trades: sym(m, "GetHistoryTrades")?,
            set_order_callback: sym(m, "SetOrderCallback")?,
            set_price_depth_callback: sym(m, "SetPriceDepthCallback")?,
            set_trading_message_result_callback: sym(m, "SetTradingMessageResultCallback")?,
            translate_trade: sym(m, "TranslateTrade")?,
            subscribe_ticker: sym(m, "SubscribeTicker")?,
            subscribe_price_depth: sym(m, "SubscribePriceDepth")?,
            get_price_depth_side_count: sym(m, "GetPriceDepthSideCount")?,
            get_price_group: sym(m, "GetPriceGroup")?,
            send_order: sym(m, "SendOrder")?,
            send_change_order_v2: sym(m, "SendChangeOrderV2")?,
            send_cancel_order_v2: sym(m, "SendCancelOrderV2")?,
            send_cancel_orders_v2: sym(m, "SendCancelOrdersV2")?,
            send_cancel_all_orders_v2: sym(m, "SendCancelAllOrdersV2")?,
            send_zero_position_v2: sym(m, "SendZeroPositionV2")?,
            get_position_v2: sym(m, "GetPositionV2")?,
            get_order_details: sym(m, "GetOrderDetails")?,
            enumerate_all_orders: sym(m, "EnumerateAllOrders")?,
        })
    }
}

// ---------- callbacks: só copiam ----------

static SINK: OnceLock<CallbackSink> = OnceLock::new();
static TRANSLATE: OnceLock<unsafe extern "system" fn(TradePtr, *mut ConnectorTrade) -> i32> = OnceLock::new();

fn push(ev: RawEvent) {
    if let Some(s) = SINK.get() {
        s.push(ev);
    }
}

extern "system" fn on_state(kind: i32, result: i32) {
    let _ = std::panic::catch_unwind(|| push(RawEvent::State { kind, result }));
}

extern "system" fn on_trade(asset: *const AssetIdentifier, p: TradePtr, flags: u32) {
    let _ = std::panic::catch_unwind(|| unsafe {
        let Some(translate) = TRANSLATE.get() else { return };
        let mut t = ConnectorTrade::default();
        let rc = translate(p, &mut t);
        if rc == NL_OK {
            push(copy::trade(asset, &t, flags, queue::now_ms()));
        } else {
            push(RawEvent::TradeLost { ticker: copy::asset(asset).0, code: rc });
        }
    });
}

extern "system" fn on_history(asset: *const AssetIdentifier, p: TradePtr, flags: u32) {
    let _ = std::panic::catch_unwind(|| unsafe {
        let last = flags & TC_LAST_PACKET != 0;
        if p.is_null() {
            return push(RawEvent::History { trade: None, code: NL_OK, last });
        }
        let Some(translate) = TRANSLATE.get() else { return };
        let mut t = ConnectorTrade::default();
        let rc = translate(p, &mut t);
        push(if rc == NL_OK {
            copy::history(asset, &t, flags)
        } else {
            RawEvent::History { trade: None, code: rc, last }
        });
    });
}

extern "system" fn on_order(id: *const OrderIdentifier) {
    let _ = std::panic::catch_unwind(|| push(unsafe { copy::order(id) }));
}

extern "system" fn on_depth(asset: *const AssetIdentifier, side: u8, position: i32, update_type: u8) {
    let _ = std::panic::catch_unwind(|| push(unsafe { copy::depth(asset, side, position, update_type) }));
}

extern "system" fn on_message(r: *const TradingMessageResult) {
    let _ = std::panic::catch_unwind(|| {
        if let Some(ev) = unsafe { copy::message(r) } {
            push(ev)
        }
    });
}

// ---------- credenciais ----------

/// Lidas do ambiente. `Debug` não mostra nenhum valor.
pub struct ProfitCredentials {
    pub activation_key: String,
    pub user: String,
    pub password: String,
    pub routing_password: Option<String>,
    pub broker_id: i32,
    pub account_id: String,
    pub sub_account_id: Option<String>,
}

impl fmt::Debug for ProfitCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProfitCredentials { .. }")
    }
}

impl ProfitCredentials {
    /// Só dados: variáveis de ambiente, se as três existirem; senão, o que a
    /// mesa guardou no cofre do Windows.
    pub fn para_dados() -> Result<Self, String> {
        if let Ok(c) = Self::from_env(ProfitMode::MarketOnly) {
            return Ok(c);
        }
        let s = super::cofre::ler()?.ok_or("chave não guardada")?;
        Ok(Self {
            activation_key: s.chave,
            user: s.usuario,
            password: s.senha,
            routing_password: None,
            broker_id: 0,
            account_id: String::new(),
            sub_account_id: None,
        })
    }

    /// `PROFIT_ACTIVATION_KEY`, `PROFIT_USER`, `PROFIT_PASSWORD` sempre;
    /// para roteamento também `PROFIT_ROUTING_PASSWORD`, `PROFIT_BROKER_ID`,
    /// `PROFIT_ACCOUNT_ID` e, se houver, `PROFIT_SUBACCOUNT_ID`.
    pub fn from_env(mode: ProfitMode) -> Result<Self, String> {
        let get = |k: &str| std::env::var(k).map_err(|_| format!("variável {k} não definida"));
        let opt = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let mut c = Self {
            activation_key: get("PROFIT_ACTIVATION_KEY")?,
            user: get("PROFIT_USER")?,
            password: get("PROFIT_PASSWORD")?,
            routing_password: None,
            broker_id: 0,
            account_id: String::new(),
            sub_account_id: opt("PROFIT_SUBACCOUNT_ID"),
        };
        if mode == ProfitMode::Routing {
            c.routing_password = Some(get("PROFIT_ROUTING_PASSWORD")?);
            c.broker_id = get("PROFIT_BROKER_ID")?.parse().map_err(|_| "PROFIT_BROKER_ID inválido".to_string())?;
            c.account_id = get("PROFIT_ACCOUNT_ID")?;
        }
        Ok(c)
    }
}

// ---------- a DLL como ProfitApi ----------

pub struct ProfitDll {
    f: Fns,
    lock: Mutex<()>,
    broker_id: i32,
    account: Vec<u16>,
    sub_account: Option<Vec<u16>>,
    routing_password: Vec<u16>,
}

// Ponteiros de função e textos próprios; a DLL é usada uma chamada por vez.
unsafe impl Send for ProfitDll {}
unsafe impl Sync for ProfitDll {}

impl ProfitDll {
    /// Carrega a DLL, liga os callbacks e faz o login. Só pode ser chamado
    /// uma vez por processo.
    pub fn start(
        dll_path: &str,
        mode: ProfitMode,
        cred: &ProfitCredentials,
        queue_capacity: usize,
    ) -> Result<(Self, CallbackSource), String> {
        let (sink, source) = queue::channel(queue_capacity);
        SINK.set(sink).map_err(|_| "ProfitDLL já iniciada neste processo".to_string())?;
        let f = unsafe { Fns::load(dll_path)? };
        let _ = TRANSLATE.set(f.translate_trade);

        let key = to_wide(&cred.activation_key);
        let user = to_wide(&cred.user);
        let pass = to_wide(&cred.password);
        let n: Null = std::ptr::null();
        let rc = unsafe {
            match mode {
                ProfitMode::MarketOnly => (f.initialize_market_login)(
                    key.as_ptr(), user.as_ptr(), pass.as_ptr(), Some(on_state), n, n, n, n, n, n, n,
                ),
                ProfitMode::Routing => (f.initialize_login)(
                    key.as_ptr(), user.as_ptr(), pass.as_ptr(), Some(on_state), n, n, n, n, n, n, n, n, n, n,
                ),
            }
        };
        if rc != NL_OK {
            return Err(format!("login na ProfitDLL falhou: {}", nl_name(rc as i64)));
        }
        // dados: obrigatórios. ordens: só exigidos com roteamento.
        unsafe {
            let data = [
                ("SetTradeCallbackV2", (f.set_trade_callback_v2)(Some(on_trade))),
                ("SetHistoryTradeCallbackV2", (f.set_history_trade_callback_v2)(Some(on_history))),
                ("SetPriceDepthCallback", (f.set_price_depth_callback)(Some(on_depth))),
            ];
            let orders = [
                ("SetOrderCallback", (f.set_order_callback)(Some(on_order))),
                ("SetTradingMessageResultCallback", (f.set_trading_message_result_callback)(Some(on_message))),
            ];
            for (name, rc) in data {
                if rc != NL_OK {
                    return Err(format!("{name} falhou: {}", nl_name(rc as i64)));
                }
            }
            if mode == ProfitMode::Routing {
                for (name, rc) in orders {
                    if rc != NL_OK {
                        return Err(format!("{name} falhou: {}", nl_name(rc as i64)));
                    }
                }
            }
        }
        Ok((
            Self {
                f,
                lock: Mutex::new(()),
                broker_id: cred.broker_id,
                account: to_wide(&cred.account_id),
                sub_account: cred.sub_account_id.as_deref().map(to_wide),
                routing_password: to_wide(cred.routing_password.as_deref().unwrap_or("")),
            },
            source,
        ))
    }

    pub fn finalize(&self) -> i32 {
        let _g = self.lock.lock().unwrap();
        unsafe { (self.f.finalize)() }
    }

    fn account(&self) -> AccountIdentifier {
        AccountIdentifier {
            Version: 0,
            BrokerID: self.broker_id,
            AccountID: self.account.as_ptr(),
            SubAccountID: self.sub_account.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
            Reserved: 0,
        }
    }

    fn password(&self) -> PWideChar {
        self.routing_password.as_ptr()
    }
}

/// Ativo com textos que vivem enquanto o valor existir.
struct Asset {
    _t: Vec<u16>,
    _e: Vec<u16>,
    id: AssetIdentifier,
}

fn asset(ticker: &str, exchange: &str) -> Asset {
    let t = to_wide(ticker);
    let e = to_wide(exchange);
    let id = AssetIdentifier { Version: 0, Ticker: t.as_ptr(), Exchange: e.as_ptr(), FeedType: 0 };
    Asset { _t: t, _e: e, id }
}

fn order_id(local_id: i64) -> OrderIdentifier {
    OrderIdentifier { Version: 0, LocalOrderID: local_id, ClOrderID: std::ptr::null() }
}

fn ok(rc: i32) -> NlResult<()> {
    if rc == NL_OK {
        Ok(())
    } else {
        Err(rc)
    }
}

extern "system" fn collect_order(o: *const ConnectorOrder, param: isize) -> i32 {
    let r = std::panic::catch_unwind(|| unsafe {
        if o.is_null() || param == 0 {
            return;
        }
        let out = &mut *(param as *mut Vec<ProfitOrder>);
        let o = &*o;
        out.push(ProfitOrder {
            local_id: o.OrderID.LocalOrderID,
            cl_ord_id: wide_to_string(o.OrderID.ClOrderID, 128),
            ticker: wide_to_string(o.AssetID.Ticker, 64),
            exchange: wide_to_string(o.AssetID.Exchange, 16),
            quantity: o.Quantity,
            traded_qty: o.TradedQuantity,
            leaves_qty: o.LeavesQuantity,
            price: o.Price,
            stop_price: o.StopPrice,
            avg_price: o.AveragePrice,
            side: o.OrderSide,
            order_type: o.OrderType,
            status: o.OrderStatus,
            text: wide_to_string(o.TextMessage, 4096),
            event_id: o.EventID,
        });
    });
    r.is_ok() as i32 // TRUE = continuar
}

impl ProfitApi for ProfitDll {
    fn subscribe_ticker(&self, ticker: &str, exchange: &str) -> NlResult<()> {
        let _g = self.lock.lock().unwrap();
        let (t, e) = (to_wide(ticker), to_wide(exchange));
        ok(unsafe { (self.f.subscribe_ticker)(t.as_ptr(), e.as_ptr()) })
    }

    fn subscribe_depth(&self, ticker: &str, exchange: &str) -> NlResult<()> {
        let _g = self.lock.lock().unwrap();
        let a = asset(ticker, exchange);
        ok(unsafe { (self.f.subscribe_price_depth)(&a.id) })
    }

    fn history_trades(&self, ticker: &str, exchange: &str, start: &str, end: &str) -> NlResult<()> {
        let _g = self.lock.lock().unwrap();
        let (t, e, a, b) = (to_wide(ticker), to_wide(exchange), to_wide(start), to_wide(end));
        ok(unsafe { (self.f.get_history_trades)(t.as_ptr(), e.as_ptr(), a.as_ptr(), b.as_ptr()) })
    }

    fn depth_count(&self, ticker: &str, exchange: &str, side: u8) -> NlResult<i32> {
        let _g = self.lock.lock().unwrap();
        let a = asset(ticker, exchange);
        let n = unsafe { (self.f.get_price_depth_side_count)(&a.id, side) };
        if n < 0 {
            Err(n)
        } else {
            Ok(n)
        }
    }

    fn price_group(&self, ticker: &str, exchange: &str, side: u8, position: i32) -> NlResult<DepthLevel> {
        let _g = self.lock.lock().unwrap();
        let a = asset(ticker, exchange);
        let mut g = PriceGroup::default();
        ok(unsafe { (self.f.get_price_group)(&a.id, side, position, &mut g) })?;
        Ok(DepthLevel {
            price: g.Price,
            quantity: g.Quantity,
            count: g.Count,
            theoric: g.PriceGroupFlags & PG_IS_THEORIC != 0,
        })
    }

    fn send_order(&self, a: &SendArgs) -> i64 {
        let _g = self.lock.lock().unwrap();
        let asset = asset(&a.ticker, &a.exchange);
        let req = SendOrder {
            Version: 1, // códigos de tipo e lado de TConnectorOrderType/Side
            AccountID: self.account(),
            AssetID: asset.id,
            Password: self.password(),
            OrderType: a.order_type,
            OrderSide: a.side,
            Price: a.price,
            StopPrice: a.stop_price,
            Quantity: a.quantity,
            MessageID: 0,
        };
        unsafe { (self.f.send_order)(&req) }
    }

    fn change_order(&self, local_id: i64, price: f64, stop_price: f64, quantity: i64) -> NlResult<()> {
        let _g = self.lock.lock().unwrap();
        let req = ChangeOrder {
            Version: 0,
            AccountID: self.account(),
            OrderID: order_id(local_id),
            Password: self.password(),
            Price: price,
            StopPrice: stop_price,
            Quantity: quantity,
            MessageID: 0,
        };
        ok(unsafe { (self.f.send_change_order_v2)(&req) })
    }

    fn cancel_order(&self, local_id: i64) -> NlResult<()> {
        let _g = self.lock.lock().unwrap();
        let req = CancelOrder {
            Version: 0,
            AccountID: self.account(),
            OrderID: order_id(local_id),
            Password: self.password(),
            MessageID: 0,
        };
        ok(unsafe { (self.f.send_cancel_order_v2)(&req) })
    }

    fn cancel_orders(&self, ticker: &str, exchange: &str) -> NlResult<()> {
        let _g = self.lock.lock().unwrap();
        let a = asset(ticker, exchange);
        let req = CancelOrders { Version: 0, AccountID: self.account(), AssetID: a.id, Password: self.password() };
        ok(unsafe { (self.f.send_cancel_orders_v2)(&req) })
    }

    fn cancel_all_orders(&self) -> NlResult<()> {
        let _g = self.lock.lock().unwrap();
        let req = CancelAllOrders { Version: 0, AccountID: self.account(), Password: self.password() };
        ok(unsafe { (self.f.send_cancel_all_orders_v2)(&req) })
    }

    fn zero_position(&self, ticker: &str, exchange: &str, position_type: u8) -> i64 {
        let _g = self.lock.lock().unwrap();
        let a = asset(ticker, exchange);
        let req = ZeroPosition {
            Version: 1,
            AccountID: self.account(),
            AssetID: a.id,
            Password: self.password(),
            Price: -1.0, // a mercado
            PositionType: position_type,
            MessageID: 0,
        };
        unsafe { (self.f.send_zero_position_v2)(&req) }
    }

    fn position(&self, ticker: &str, exchange: &str, position_type: u8) -> NlResult<ProfitPosition> {
        let _g = self.lock.lock().unwrap();
        let a = asset(ticker, exchange);
        // SAFETY: registro só com números e ponteiros; zero é válido.
        let mut p: TradingAccountPosition = unsafe { std::mem::zeroed() };
        p.Version = 1;
        p.AccountID = self.account();
        p.AssetID = a.id;
        p.PositionType = position_type;
        ok(unsafe { (self.f.get_position_v2)(&mut p) })?;
        Ok(ProfitPosition {
            open_qty: p.OpenQuantity,
            open_avg_price: p.OpenAveragePrice,
            open_side: p.OpenSide,
            day_avg_buy: p.DailyAverageBuyPrice,
            day_buy_qty: p.DailyBuyQuantity,
            day_avg_sell: p.DailyAverageSellPrice,
            day_sell_qty: p.DailySellQuantity,
        })
    }

    fn order_details(&self, local_id: i64) -> NlResult<ProfitOrder> {
        let _g = self.lock.lock().unwrap();
        // 1ª chamada com textos nulos: a DLL devolve os tamanhos.
        let mut o: OrderOut = unsafe { std::mem::zeroed() };
        o.Version = 1;
        o.OrderID = order_id(local_id);
        ok(unsafe { (self.f.get_order_details)(&mut o) })?;
        let buf = |n: i32| vec![0u16; n.max(0) as usize + 1];
        let mut acc = buf(o.AccountID.AccountIDLength);
        let mut sub = buf(o.AccountID.SubAccountIDLength);
        let mut tk = buf(o.AssetID.TickerLength);
        let mut ex = buf(o.AssetID.ExchangeLength);
        let mut tx = buf(o.TextMessageLength);
        o.AccountID.AccountID = acc.as_mut_ptr();
        o.AccountID.SubAccountID = sub.as_mut_ptr();
        o.AssetID.Ticker = tk.as_mut_ptr();
        o.AssetID.Exchange = ex.as_mut_ptr();
        o.TextMessage = tx.as_mut_ptr();
        ok(unsafe { (self.f.get_order_details)(&mut o) })?;
        let s = |v: &Vec<u16>| unsafe { wide_to_string(v.as_ptr(), v.len()) };
        Ok(ProfitOrder {
            local_id: o.OrderID.LocalOrderID,
            cl_ord_id: unsafe { wide_to_string(o.OrderID.ClOrderID, 128) },
            ticker: s(&tk),
            exchange: s(&ex),
            quantity: o.Quantity,
            traded_qty: o.TradedQuantity,
            leaves_qty: o.LeavesQuantity,
            price: o.Price,
            stop_price: o.StopPrice,
            avg_price: o.AveragePrice,
            side: o.OrderSide,
            order_type: o.OrderType,
            status: o.OrderStatus,
            text: s(&tx),
            event_id: o.EventID,
        })
    }

    fn all_orders(&self) -> NlResult<Vec<ProfitOrder>> {
        let _g = self.lock.lock().unwrap();
        let acc = self.account();
        let mut out: Vec<ProfitOrder> = Vec::new();
        let rc = unsafe {
            (self.f.enumerate_all_orders)(&acc, 1, &mut out as *mut Vec<ProfitOrder> as isize, collect_order)
        };
        ok(rc)?;
        Ok(out)
    }
}
