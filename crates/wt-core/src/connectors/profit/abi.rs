//! Estruturas binárias da ProfitDLL, escritas a partir do manual (pt-BR).
//!
//! Os registros Delphi do manual usam alinhamento natural (não `packed`),
//! que é o mesmo do C: `#[repr(C)]` reproduz o layout. Só x64 é suportado:
//! no x64 do Windows, registro maior que 8 bytes passado como `const` chega
//! por referência, e é assim que os callbacks abaixo recebem os registros.
//!
//! Este arquivo só descreve dados. Não chama a DLL e compila em qualquer
//! sistema, para que a cópia feita nos callbacks possa ser testada fora do
//! Windows.

#![allow(non_snake_case)]

use std::ffi::c_void;

/// Códigos de retorno (`NL_*`). Sucesso é `NL_OK`.
pub const NL_OK: i32 = 0;
pub const NL_INTERNAL_ERROR: i32 = 0x8000_0001u32 as i32;
pub const NL_NOT_INITIALIZED: i32 = 0x8000_0002u32 as i32;
pub const NL_INVALID_ARGS: i32 = 0x8000_0003u32 as i32;
pub const NL_WAITING_SERVER: i32 = 0x8000_0004u32 as i32;
pub const NL_NO_LOGIN: i32 = 0x8000_0005u32 as i32;
pub const NL_NO_LICENSE: i32 = 0x8000_0006u32 as i32;
pub const NL_MARKET_ONLY: i32 = 0x8000_000Au32 as i32;
pub const NL_NO_POSITION: i32 = 0x8000_000Bu32 as i32;
pub const NL_NOT_FOUND: i32 = 0x8000_000Cu32 as i32;
pub const NL_VERSION_NOT_SUPPORTED: i32 = 0x8000_000Du32 as i32;
pub const NL_EXCHANGE_UNKNOWN: i32 = 0x8000_000Fu32 as i32;
pub const NL_NO_PASSWORD: i32 = 0x8000_001Cu32 as i32;
pub const NL_INVALID_TICKER: i32 = 0x8000_001Fu32 as i32;

/// Nome legível de um código `NL_*` (para mensagens e auditoria).
pub fn nl_name(code: i64) -> String {
    let c = code as i32;
    let n = match c {
        NL_OK => "NL_OK",
        NL_INTERNAL_ERROR => "NL_INTERNAL_ERROR",
        NL_NOT_INITIALIZED => "NL_NOT_INITIALIZED",
        NL_INVALID_ARGS => "NL_INVALID_ARGS",
        NL_WAITING_SERVER => "NL_WAITING_SERVER",
        NL_NO_LOGIN => "NL_NO_LOGIN",
        NL_NO_LICENSE => "NL_NO_LICENSE",
        NL_MARKET_ONLY => "NL_MARKET_ONLY",
        NL_NO_POSITION => "NL_NO_POSITION",
        NL_NOT_FOUND => "NL_NOT_FOUND",
        NL_VERSION_NOT_SUPPORTED => "NL_VERSION_NOT_SUPPORTED",
        NL_EXCHANGE_UNKNOWN => "NL_EXCHANGE_UNKNOWN",
        NL_NO_PASSWORD => "NL_NO_PASSWORD",
        NL_INVALID_TICKER => "NL_INVALID_TICKER",
        _ => return format!("código {c:#x}"),
    };
    n.to_string()
}

/// Tipos de conexão do `TStateCallback`.
pub const CONNECTION_STATE_LOGIN: i32 = 0;
pub const CONNECTION_STATE_ROTEAMENTO: i32 = 1;
pub const CONNECTION_STATE_MARKET_DATA: i32 = 2;
pub const CONNECTION_STATE_MARKET_LOGIN: i32 = 3;
pub const LOGIN_CONNECTED: i32 = 0;
pub const ROTEAMENTO_BROKER_CONNECTED: i32 = 5;
pub const MARKET_CONNECTED: i32 = 4;
pub const CONNECTION_ACTIVATE_VALID: i32 = 0;

/// `TConnectorTradeCallback.Flags`.
pub const TC_IS_EDIT: u32 = 1;
pub const TC_LAST_PACKET: u32 = 2;

/// `TConnectorBookSideType`.
pub const BS_BUY: u8 = 0;
pub const BS_SELL: u8 = 1;

/// `TConnectorUpdateType`.
pub const UT_PREPARE: u8 = 5;
pub const UT_FLUSH: u8 = 6;

/// `TConnectorPriceGroup.PriceGroupFlags`: preço teórico (leilão).
pub const PG_IS_THEORIC: u32 = 1;

/// `TConnectorPositionType`.
pub const CPT_DAY_TRADE: u8 = 1;
pub const CPT_CONSOLIDATED: u8 = 2;

/// Bolsas: B (Bovespa) e F (BMF), como texto de um caractere.
pub const EXCHANGE_BOVESPA: &str = "B";
pub const EXCHANGE_BMF: &str = "F";

pub type PWideChar = *const u16;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemTime {
    pub wYear: u16,
    pub wMonth: u16,
    pub wDayOfWeek: u16,
    pub wDay: u16,
    pub wHour: u16,
    pub wMinute: u16,
    pub wSecond: u16,
    pub wMilliseconds: u16,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AccountIdentifier {
    pub Version: u8,
    pub BrokerID: i32,
    pub AccountID: PWideChar,
    pub SubAccountID: PWideChar,
    pub Reserved: i64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AccountIdentifierOut {
    pub Version: u8,
    pub BrokerID: i32,
    pub AccountID: *mut u16,
    pub AccountIDLength: i32,
    pub SubAccountID: *mut u16,
    pub SubAccountIDLength: i32,
    pub Reserved: i64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AssetIdentifier {
    pub Version: u8,
    pub Ticker: PWideChar,
    pub Exchange: PWideChar,
    pub FeedType: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AssetIdentifierOut {
    pub Version: u8,
    pub Ticker: *mut u16,
    pub TickerLength: i32,
    pub Exchange: *mut u16,
    pub ExchangeLength: i32,
    pub FeedType: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct PriceGroup {
    pub Version: u8,
    pub Price: f64,
    pub Count: u32,
    pub Quantity: i64,
    pub PriceGroupFlags: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OrderIdentifier {
    pub Version: u8,
    pub LocalOrderID: i64,
    pub ClOrderID: PWideChar,
}

#[repr(C)]
pub struct SendOrder {
    pub Version: u8,
    pub AccountID: AccountIdentifier,
    pub AssetID: AssetIdentifier,
    pub Password: PWideChar,
    pub OrderType: u8,
    pub OrderSide: u8,
    pub Price: f64,
    pub StopPrice: f64,
    pub Quantity: i64,
    pub MessageID: i64,
}

#[repr(C)]
pub struct ChangeOrder {
    pub Version: u8,
    pub AccountID: AccountIdentifier,
    pub OrderID: OrderIdentifier,
    pub Password: PWideChar,
    pub Price: f64,
    pub StopPrice: f64,
    pub Quantity: i64,
    pub MessageID: i64,
}

#[repr(C)]
pub struct CancelOrder {
    pub Version: u8,
    pub AccountID: AccountIdentifier,
    pub OrderID: OrderIdentifier,
    pub Password: PWideChar,
    pub MessageID: i64,
}

#[repr(C)]
pub struct CancelOrders {
    pub Version: u8,
    pub AccountID: AccountIdentifier,
    pub AssetID: AssetIdentifier,
    pub Password: PWideChar,
}

#[repr(C)]
pub struct CancelAllOrders {
    pub Version: u8,
    pub AccountID: AccountIdentifier,
    pub Password: PWideChar,
}

#[repr(C)]
pub struct ZeroPosition {
    pub Version: u8,
    pub AccountID: AccountIdentifier,
    pub AssetID: AssetIdentifier,
    pub Password: PWideChar,
    pub Price: f64,
    pub PositionType: u8,
    pub MessageID: i64,
}

#[repr(C)]
pub struct TradingAccountPosition {
    pub Version: u8,
    pub AccountID: AccountIdentifier,
    pub AssetID: AssetIdentifier,
    pub OpenQuantity: i64,
    pub OpenAveragePrice: f64,
    pub OpenSide: u8,
    pub DailyAverageSellPrice: f64,
    pub DailySellQuantity: i64,
    pub DailyAverageBuyPrice: f64,
    pub DailyBuyQuantity: i64,
    pub DailyQuantityD1: i64,
    pub DailyQuantityD2: i64,
    pub DailyQuantityD3: i64,
    pub DailyQuantityBlocked: i64,
    pub DailyQuantityPending: i64,
    pub DailyQuantityAlloc: i64,
    pub DailyQuantityProvision: i64,
    pub DailyQuantity: i64,
    pub DailyQuantityAvailable: i64,
    pub PositionType: u8,
    pub EventID: i64,
}

/// Ordem entregue por `EnumerateAllOrders` (strings da própria DLL, válidas
/// só durante a chamada).
#[repr(C)]
pub struct ConnectorOrder {
    pub Version: u8,
    pub OrderID: OrderIdentifier,
    pub AccountID: AccountIdentifier,
    pub AssetID: AssetIdentifier,
    pub Quantity: i64,
    pub TradedQuantity: i64,
    pub LeavesQuantity: i64,
    pub Price: f64,
    pub StopPrice: f64,
    pub AveragePrice: f64,
    pub OrderSide: u8,
    pub OrderType: u8,
    pub OrderStatus: u8,
    pub ValidityType: u8,
    pub Date: SystemTime,
    pub LastUpdate: SystemTime,
    pub CloseDate: SystemTime,
    pub ValidityDate: SystemTime,
    pub TextMessage: PWideChar,
    pub EventID: i64,
}

/// Entrada e saída de `GetOrderDetails`. Os campos de texto são buffers do
/// chamador: primeira chamada com ponteiros nulos devolve os tamanhos, a
/// segunda preenche.
#[repr(C)]
pub struct OrderOut {
    pub Version: u8,
    pub OrderID: OrderIdentifier,
    pub AccountID: AccountIdentifierOut,
    pub AssetID: AssetIdentifierOut,
    pub Quantity: i64,
    pub TradedQuantity: i64,
    pub LeavesQuantity: i64,
    pub Price: f64,
    pub StopPrice: f64,
    pub AveragePrice: f64,
    pub OrderSide: u8,
    pub OrderType: u8,
    pub OrderStatus: u8,
    pub ValidityType: u8,
    pub Date: SystemTime,
    pub LastUpdate: SystemTime,
    pub CloseDate: SystemTime,
    pub ValidityDate: SystemTime,
    pub TextMessage: *mut u16,
    pub TextMessageLength: i32,
    pub EventID: i64,
}

/// Negócio traduzido por `TranslateTrade`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ConnectorTrade {
    pub Version: u8,
    pub TradeDate: SystemTime,
    pub TradeNumber: u32,
    pub Price: f64,
    pub Quantity: i64,
    pub Volume: f64,
    pub BuyAgent: i32,
    pub SellAgent: i32,
    pub TradeType: u8,
}

#[repr(C)]
pub struct TradingMessageResult {
    pub Version: u8,
    pub BrokerID: i32,
    pub OrderID: OrderIdentifier,
    pub MessageID: i64,
    pub ResultCode: u8,
    pub Message: PWideChar,
    pub MessageLength: i32,
}

/// Lê uma string UTF-16 terminada em zero (até `max` unidades).
///
/// # Safety
/// `p` nulo ou apontando para memória válida até o zero ou `max`.
pub unsafe fn wide_to_string(p: *const u16, max: usize) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < max && *p.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

/// Texto Rust → UTF-16 terminado em zero. O `Vec` precisa viver durante a
/// chamada que usa o ponteiro.
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Ponteiro opaco que os callbacks de negócio recebem.
pub type TradePtr = *const c_void;

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};

    // Layouts esperados no x64, calculados pelas regras de alinhamento do
    // Delphi/C a partir dos campos do manual.
    #[test]
    fn layouts_x64() {
        if size_of::<usize>() != 8 {
            return;
        }
        assert_eq!(size_of::<SystemTime>(), 16);
        assert_eq!(offset_of!(AccountIdentifier, BrokerID), 4);
        assert_eq!(offset_of!(AccountIdentifier, AccountID), 8);
        assert_eq!(size_of::<AccountIdentifier>(), 32);
        assert_eq!(size_of::<AssetIdentifier>(), 32);
        assert_eq!(size_of::<OrderIdentifier>(), 24);
        assert_eq!(offset_of!(ConnectorTrade, TradeDate), 2);
        assert_eq!(offset_of!(ConnectorTrade, TradeNumber), 20);
        assert_eq!(offset_of!(ConnectorTrade, Price), 24);
        assert_eq!(offset_of!(ConnectorTrade, TradeType), 56);
        assert_eq!(offset_of!(SendOrder, AccountID), 8);
        assert_eq!(offset_of!(SendOrder, AssetID), 40);
        assert_eq!(offset_of!(SendOrder, Password), 72);
        assert_eq!(offset_of!(SendOrder, OrderType), 80);
        assert_eq!(offset_of!(SendOrder, Price), 88);
        assert_eq!(align_of::<PriceGroup>(), 8);
    }

    #[test]
    fn texto_ida_e_volta() {
        let w = to_wide("WDOF27");
        assert_eq!(unsafe { wide_to_string(w.as_ptr(), 64) }, "WDOF27");
        assert_eq!(unsafe { wide_to_string(std::ptr::null(), 64) }, "");
        assert_eq!(unsafe { wide_to_string(w.as_ptr(), 3) }, "WDO");
    }

    #[test]
    fn nomes_dos_codigos() {
        assert_eq!(nl_name(NL_MARKET_ONLY as i64), "NL_MARKET_ONLY");
        assert_eq!(nl_name(-2147483645), "NL_INVALID_ARGS");
    }
}
