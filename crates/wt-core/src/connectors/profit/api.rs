//! A ProfitDLL vista pelo núcleo: um trait seguro, sem ponteiros.
//!
//! No Windows quem implementa é [`super::ffi::ProfitDll`], que carrega a DLL
//! de verdade. Nos testes quem implementa é um simulado. A conta, a senha de
//! roteamento e a chave de ativação ficam dentro da implementação; nada
//! disso passa por este trait nem vai para log.
//!
//! Todas as funções são chamadas FORA dos callbacks da DLL.

/// Nível do livro lido com `GetPriceGroup`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthLevel {
    pub price: f64,
    pub quantity: i64,
    pub count: u32,
    /// Preço teórico (leilão).
    pub theoric: bool,
}

/// Ordem como a DLL descreve (`GetOrderDetails` ou `EnumerateAllOrders`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProfitOrder {
    pub local_id: i64,
    pub cl_ord_id: String,
    pub ticker: String,
    pub exchange: String,
    pub quantity: i64,
    pub traded_qty: i64,
    pub leaves_qty: i64,
    pub price: f64,
    pub stop_price: f64,
    pub avg_price: f64,
    pub side: u8,
    pub order_type: u8,
    pub status: u8,
    pub text: String,
    pub event_id: i64,
}

/// Posição (`GetPositionV2`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProfitPosition {
    pub open_qty: i64,
    pub open_avg_price: f64,
    /// 1 comprado, 2 vendido (mesmos valores de `TConnectorOrderSide`).
    pub open_side: u8,
    pub day_avg_buy: f64,
    pub day_buy_qty: i64,
    pub day_avg_sell: f64,
    pub day_sell_qty: i64,
}

/// Pedido de envio, já com os códigos da DLL.
#[derive(Debug, Clone, PartialEq)]
pub struct SendArgs {
    pub ticker: String,
    pub exchange: String,
    /// `TConnectorOrderSide` (1 compra, 2 venda).
    pub side: u8,
    /// `TConnectorOrderType` (1 mercado, 2 limite, 4 stop-limite).
    pub order_type: u8,
    /// -1 para mercado, como pede o manual.
    pub price: f64,
    /// -1 quando não é stop.
    pub stop_price: f64,
    pub quantity: i64,
}

/// Resultado bruto: `Ok` com o valor, ou `Err` com o código `NL_*`.
pub type NlResult<T> = Result<T, i32>;

pub trait ProfitApi: Send + Sync {
    fn subscribe_ticker(&self, ticker: &str, exchange: &str) -> NlResult<()>;
    fn subscribe_depth(&self, ticker: &str, exchange: &str) -> NlResult<()>;
    /// `GetHistoryTrades`: pede os negócios de um período. Datas no formato
    /// do manual, `DD/MM/YYYY HH:mm:SS`, no horário da bolsa. A resposta
    /// chega pelo callback de histórico.
    fn history_trades(&self, ticker: &str, exchange: &str, start: &str, end: &str) -> NlResult<()>;
    fn depth_count(&self, ticker: &str, exchange: &str, side: u8) -> NlResult<i32>;
    fn price_group(&self, ticker: &str, exchange: &str, side: u8, position: i32) -> NlResult<DepthLevel>;

    /// `SendOrder`: id local (> 0) ou código de erro (< 0), como a DLL.
    fn send_order(&self, args: &SendArgs) -> i64;
    fn change_order(&self, local_id: i64, price: f64, stop_price: f64, quantity: i64) -> NlResult<()>;
    fn cancel_order(&self, local_id: i64) -> NlResult<()>;
    fn cancel_orders(&self, ticker: &str, exchange: &str) -> NlResult<()>;
    fn cancel_all_orders(&self) -> NlResult<()>;
    /// `SendZeroPositionV2` a mercado: id local ou código de erro.
    fn zero_position(&self, ticker: &str, exchange: &str, position_type: u8) -> i64;

    fn position(&self, ticker: &str, exchange: &str, position_type: u8) -> NlResult<ProfitPosition>;
    fn order_details(&self, local_id: i64) -> NlResult<ProfitOrder>;
    fn all_orders(&self) -> NlResult<Vec<ProfitOrder>>;
}
