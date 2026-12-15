//! O que os callbacks da DLL fazem: copiar e enfileirar. Nada mais.
//!
//! A DLL chama os callbacks pela thread dela (ConnectorThread) e o manual
//! pede que nenhuma outra função da DLL seja usada ali dentro. Por isso cada
//! callback só copia os campos para um [`RawEvent`] e tenta pôr na fila, sem
//! esperar. Quem lê a fila, consulta a DLL e normaliza é o
//! [`super::ProfitConnector`], fora do callback.
//!
//! A fila é limitada. Se encher, o evento é descartado e o contador
//! `dropped` sobe; o normalizador trata isso como lacuna (o fluxo de
//! agressão fica marcado como interrompido em vez de mostrar um saldo
//! errado).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::Arc;

use super::abi::*;

/// Negócio copiado (já traduzido pelo `TranslateTrade`).
#[derive(Debug, Clone, PartialEq)]
pub struct RawTrade {
    pub ticker: String,
    pub exchange: String,
    pub date: SystemTime,
    pub number: u32,
    pub price: f64,
    pub quantity: i64,
    pub volume: f64,
    pub buy_agent: i32,
    pub sell_agent: i32,
    pub trade_type: u8,
    pub flags: u32,
    /// Relógio local (ms UTC) na hora da cópia.
    pub received_ms: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RawEvent {
    /// `TStateCallback`.
    State { kind: i32, result: i32 },
    Trade(RawTrade),
    /// `SetHistoryTradeCallbackV2`: negócio de pregão passado. `trade` vem
    /// vazio quando a tradução falhou (`code`) ou quando o aviso de fim veio
    /// sem negócio (`code` = 0). `last` é a flag `TC_LAST_PACKET`.
    History { trade: Option<RawTrade>, code: i32, last: bool },
    /// `TConnectorOrderCallback`: só o identificador; detalhes são lidos
    /// depois com `GetOrderDetails`.
    OrderChanged { local_id: i64, cl_ord_id: String },
    /// `TConnectorPriceDepthCallback`: o livro mudou; os níveis são lidos
    /// depois com `GetPriceGroup`.
    Depth { ticker: String, exchange: String, side: u8, position: i32, update_type: u8 },
    /// `TConnectorTradingMessageResultCallback`.
    Message {
        broker_id: i32,
        local_id: i64,
        cl_ord_id: String,
        message_id: i64,
        code: u8,
        text: String,
    },
    /// `TranslateTrade` falhou dentro do callback: o negócio se perdeu.
    TradeLost { ticker: String, code: i32 },
}

#[derive(Clone)]
pub struct CallbackSink {
    tx: SyncSender<RawEvent>,
    dropped: Arc<AtomicU64>,
}

pub struct CallbackSource {
    rx: Receiver<RawEvent>,
    dropped: Arc<AtomicU64>,
    seen_dropped: u64,
}

pub fn channel(capacity: usize) -> (CallbackSink, CallbackSource) {
    let (tx, rx) = sync_channel(capacity);
    let dropped = Arc::new(AtomicU64::new(0));
    (CallbackSink { tx, dropped: dropped.clone() }, CallbackSource { rx, dropped, seen_dropped: 0 })
}

impl CallbackSink {
    /// Nunca bloqueia a thread da DLL.
    pub fn push(&self, ev: RawEvent) {
        match self.tx.try_send(ev) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

impl CallbackSink {
    /// Espera por espaço na fila. Só para a fonte simulada; a DLL de verdade
    /// usa [`CallbackSink::push`], que nunca espera.
    pub(super) fn push_wait(&self, ev: RawEvent) -> bool {
        self.tx.send(ev).is_ok()
    }
}

impl CallbackSource {
    /// Tudo o que chegou até agora, e quantos eventos se perderam desde a
    /// última leitura.
    pub fn drain(&mut self) -> (Vec<RawEvent>, u64) {
        let evs: Vec<RawEvent> = self.rx.try_iter().collect();
        let total = self.dropped.load(Ordering::Relaxed);
        let lost = total - self.seen_dropped;
        self.seen_dropped = total;
        (evs, lost)
    }
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

const MAX_TEXT: usize = 4096;

/// Cópias usadas pelos callbacks. Ficam aqui, fora do código só-Windows,
/// para serem testadas com registros montados à mão.
///
/// # Safety
/// Os ponteiros vêm da DLL e só valem durante o callback; estas funções
/// copiam tudo para memória própria antes de retornar.
pub mod copy {
    use super::*;

    pub unsafe fn asset(a: *const AssetIdentifier) -> (String, String) {
        if a.is_null() {
            return (String::new(), String::new());
        }
        let a = &*a;
        (wide_to_string(a.Ticker, 64), wide_to_string(a.Exchange, 16))
    }

    pub unsafe fn trade(a: *const AssetIdentifier, t: &ConnectorTrade, flags: u32, received_ms: i64) -> RawEvent {
        let (ticker, exchange) = asset(a);
        RawEvent::Trade(RawTrade {
            ticker,
            exchange,
            date: t.TradeDate,
            number: t.TradeNumber,
            price: t.Price,
            quantity: t.Quantity,
            volume: t.Volume,
            buy_agent: t.BuyAgent,
            sell_agent: t.SellAgent,
            trade_type: t.TradeType,
            flags,
            received_ms,
        })
    }

    /// Negócio do histórico: mesma cópia do negócio ao vivo.
    pub unsafe fn history(a: *const AssetIdentifier, t: &ConnectorTrade, flags: u32) -> RawEvent {
        let last = flags & TC_LAST_PACKET != 0;
        match trade(a, t, flags, now_ms()) {
            RawEvent::Trade(t) => RawEvent::History { trade: Some(t), code: 0, last },
            _ => RawEvent::History { trade: None, code: 0, last },
        }
    }

    pub unsafe fn order(id: *const OrderIdentifier) -> RawEvent {
        if id.is_null() {
            return RawEvent::OrderChanged { local_id: 0, cl_ord_id: String::new() };
        }
        let id = &*id;
        RawEvent::OrderChanged { local_id: id.LocalOrderID, cl_ord_id: wide_to_string(id.ClOrderID, 128) }
    }

    pub unsafe fn depth(a: *const AssetIdentifier, side: u8, position: i32, update_type: u8) -> RawEvent {
        let (ticker, exchange) = asset(a);
        RawEvent::Depth { ticker, exchange, side, position, update_type }
    }

    pub unsafe fn message(r: *const TradingMessageResult) -> Option<RawEvent> {
        if r.is_null() {
            return None;
        }
        let r = &*r;
        let max = if r.MessageLength > 0 { (r.MessageLength as usize).min(MAX_TEXT) } else { MAX_TEXT };
        Some(RawEvent::Message {
            broker_id: r.BrokerID,
            local_id: r.OrderID.LocalOrderID,
            cl_ord_id: wide_to_string(r.OrderID.ClOrderID, 128),
            message_id: r.MessageID,
            code: r.ResultCode,
            text: wide_to_string(r.Message, max),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fila_cheia_descarta_e_conta_sem_travar() {
        let (sink, mut src) = channel(2);
        for k in 0..5 {
            sink.push(RawEvent::State { kind: k, result: 0 });
        }
        let (evs, lost) = src.drain();
        assert_eq!(evs.len(), 2);
        assert_eq!(lost, 3);
        let (evs, lost) = src.drain();
        assert!(evs.is_empty());
        assert_eq!(lost, 0);
    }

    #[test]
    fn copia_negocio_preserva_agentes_e_tipo() {
        let tk = to_wide("WDOF27");
        let ex = to_wide("F");
        let a = AssetIdentifier { Version: 0, Ticker: tk.as_ptr(), Exchange: ex.as_ptr(), FeedType: 0 };
        let t = ConnectorTrade {
            Version: 0,
            TradeDate: SystemTime { wYear: 2026, wMonth: 12, wDay: 14, wHour: 10, ..Default::default() },
            TradeNumber: 4521,
            Price: 5012.5,
            Quantity: 3,
            Volume: 150375.0,
            BuyAgent: 3,
            SellAgent: 72,
            TradeType: 3,
        };
        let ev = unsafe { copy::trade(&a, &t, TC_IS_EDIT, 99) };
        drop((tk, ex)); // a cópia não depende mais da memória da DLL
        match ev {
            RawEvent::Trade(r) => {
                assert_eq!((r.ticker.as_str(), r.exchange.as_str()), ("WDOF27", "F"));
                assert_eq!((r.buy_agent, r.sell_agent, r.trade_type, r.number), (3, 72, 3, 4521));
                assert_eq!(r.flags, TC_IS_EDIT);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn copia_mensagem_respeita_tamanho() {
        let msg = to_wide("Bloqueado pelo risco");
        let cl = to_wide("ABC");
        let r = TradingMessageResult {
            Version: 0,
            BrokerID: 1,
            OrderID: OrderIdentifier { Version: 0, LocalOrderID: 77, ClOrderID: cl.as_ptr() },
            MessageID: 5,
            ResultCode: 24,
            Message: msg.as_ptr(),
            MessageLength: 9,
        };
        match unsafe { copy::message(&r) }.unwrap() {
            RawEvent::Message { local_id, code, text, cl_ord_id, .. } => {
                assert_eq!((local_id, code), (77, 24));
                assert_eq!(text, "Bloqueado");
                assert_eq!(cl_ord_id, "ABC");
            }
            _ => panic!(),
        }
        assert!(unsafe { copy::message(std::ptr::null()) }.is_none());
    }
}
