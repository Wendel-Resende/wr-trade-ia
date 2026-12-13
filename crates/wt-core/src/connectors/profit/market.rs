//! Negócios da B3 vindos da ProfitDLL → [`crate::flow::Trade`].
//!
//! O agressor vem do campo oficial `TradeType` do negócio (manual da
//! ProfitDLL): 2 = compra agressão, 3 = venda agressão. Qualquer outro tipo
//! (cross, leilão, RLP, desconhecido...) fica como agressor desconhecido.
//! Nada é deduzido por regra de preço.
//!
//! Agentes comprador e vendedor e o tipo do negócio seguem junto no
//! `Trade`. A sequência é contínua por ativo e pregão, na ordem em que a DLL
//! entregou; o número do negócio da bolsa fica em `trade_id`.

use std::collections::HashMap;

use chrono::{NaiveDate, TimeZone};

use super::abi::{SystemTime, TC_IS_EDIT};
use super::queue::RawTrade;
use crate::events::MarketEvent;
use crate::flow::{Aggressor, Stream, Trade};
use crate::model::to_micros;

pub const SOURCE: &str = "profitdll";

/// Tipo do negócio no manual da ProfitDLL.
pub fn aggressor(trade_type: u8) -> Aggressor {
    match trade_type {
        2 => Aggressor::Buy,
        3 => Aggressor::Sell,
        _ => Aggressor::Unknown,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct MarketStats {
    pub trades: u64,
    pub duplicates: u64,
    pub corrections: u64,
    pub invalid: u64,
    /// Negócio com horário da bolsa à frente do relógio local.
    pub clock_skew: u64,
    pub gaps: u64,
}

#[derive(Debug, Clone, PartialEq)]
struct Print {
    seq: u64,
    time_ms: i64,
    price_micros: i64,
    quantity: u32,
    trade_type: u8,
    buy_agent: i32,
    sell_agent: i32,
}

#[derive(Default)]
struct StreamState {
    seq: u64,
    seen: HashMap<u32, Print>,
}

pub struct TradeNormalizer {
    utc_offset_minutes: i32,
    streams: HashMap<(String, String), StreamState>,
    pub stats: MarketStats,
}

impl TradeNormalizer {
    pub fn new(utc_offset_minutes: i32) -> Self {
        Self { utc_offset_minutes, streams: HashMap::new(), stats: MarketStats::default() }
    }

    /// Horário da bolsa (local, sem fuso) → ms UTC.
    pub fn to_utc_ms(&self, t: &SystemTime) -> Option<(i64, String)> {
        let d = NaiveDate::from_ymd_opt(t.wYear as i32, t.wMonth as u32, t.wDay as u32)?;
        let naive = d.and_hms_milli_opt(t.wHour as u32, t.wMinute as u32, t.wSecond as u32, t.wMilliseconds as u32)?;
        let tz = chrono::FixedOffset::east_opt(self.utc_offset_minutes * 60)?;
        let at = tz.from_local_datetime(&naive).single()?;
        Some((at.timestamp_millis(), d.format("%Y-%m-%d").to_string()))
    }

    /// Converte um negócio copiado. `None` = duplicado ou inválido (contado
    /// em `stats`).
    pub fn on_trade(&mut self, r: &RawTrade) -> Option<MarketEvent> {
        let Some((time_ms, session)) = self.to_utc_ms(&r.date) else {
            self.stats.invalid += 1;
            return None;
        };
        let price_micros = to_micros(r.price);
        if r.ticker.is_empty() || price_micros <= 0 || r.quantity <= 0 || r.quantity > u32::MAX as i64 {
            self.stats.invalid += 1;
            return None;
        }
        let received_ms = if r.received_ms < time_ms {
            self.stats.clock_skew += 1;
            time_ms
        } else {
            r.received_ms
        };
        let print = Print {
            seq: 0,
            time_ms,
            price_micros,
            quantity: r.quantity as u32,
            trade_type: r.trade_type,
            buy_agent: r.buy_agent,
            sell_agent: r.sell_agent,
        };
        let st = self.streams.entry((r.ticker.clone(), session.clone())).or_default();
        let edit = r.flags & TC_IS_EDIT != 0;
        let previous = st.seen.get(&r.number).cloned();
        let (event_seq, correction) = match previous {
            Some(prev) => {
                let same = Print { seq: prev.seq, ..print.clone() } == prev;
                if same {
                    self.stats.duplicates += 1;
                    return None;
                }
                (prev.seq, true)
            }
            None if edit => (0, true), // edição de negócio que não vimos
            None => {
                st.seq += 1;
                (st.seq, false)
            }
        };
        st.seen.insert(r.number, Print { seq: event_seq, ..print });
        let trade = Trade {
            stream: Stream { symbol: r.ticker.clone(), source: SOURCE.into(), session },
            trade_id: r.number.to_string(),
            seq: event_seq,
            time_ms,
            received_ms,
            price_micros,
            quantity: r.quantity as u64,
            aggressor: aggressor(r.trade_type),
            buy_agent: Some(r.buy_agent),
            sell_agent: Some(r.sell_agent),
            trade_type: Some(r.trade_type),
        };
        if correction {
            self.stats.corrections += 1;
            Some(MarketEvent::TradeCorrection(trade))
        } else {
            self.stats.trades += 1;
            Some(MarketEvent::Trade(trade))
        }
    }

    /// Eventos perdidos na fila ou queda do market data: a contagem de
    /// agressão deixa de ser confiável até a próxima sessão.
    pub fn gap(&mut self, reason: &str) -> MarketEvent {
        self.stats.gaps += 1;
        MarketEvent::FeedGap { source: SOURCE.into(), symbol: None, reason: reason.into() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(number: u32, sec: u16, tt: u8) -> RawTrade {
        RawTrade {
            ticker: "WDOF27".into(),
            exchange: "F".into(),
            date: SystemTime { wYear: 2026, wMonth: 12, wDay: 14, wHour: 10, wMinute: 0, wSecond: sec, ..Default::default() },
            number,
            price: 5012.5,
            quantity: 2,
            volume: 0.0,
            buy_agent: 3,
            sell_agent: 72,
            trade_type: tt,
            flags: 0,
            received_ms: i64::MAX / 2,
        }
    }

    fn trade(ev: Option<MarketEvent>) -> Trade {
        match ev {
            Some(MarketEvent::Trade(t)) | Some(MarketEvent::TradeCorrection(t)) => t,
            other => panic!("esperava negócio: {other:?}"),
        }
    }

    #[test]
    fn agressor_pelo_tipo_oficial() {
        let mut n = TradeNormalizer::new(-180);
        assert_eq!(trade(n.on_trade(&raw(10, 0, 2))).aggressor, Aggressor::Buy);
        assert_eq!(trade(n.on_trade(&raw(20, 1, 3))).aggressor, Aggressor::Sell);
        // leilão e cross não são agressão
        assert_eq!(trade(n.on_trade(&raw(30, 2, 4))).aggressor, Aggressor::Unknown);
        assert_eq!(trade(n.on_trade(&raw(40, 3, 1))).aggressor, Aggressor::Unknown);
    }

    #[test]
    fn horario_da_bolsa_vira_utc_e_sessao() {
        let mut n = TradeNormalizer::new(-180);
        let t = trade(n.on_trade(&raw(10, 5, 2)));
        // 10:00:05 em Brasília = 13:00:05 UTC
        assert_eq!(t.time_ms, chrono::Utc.with_ymd_and_hms(2026, 12, 14, 13, 0, 5).unwrap().timestamp_millis());
        assert_eq!(t.stream.session, "2026-12-14");
        assert_eq!(t.stream.source, "profitdll");
    }

    #[test]
    fn sequencia_continua_agentes_e_duplicados() {
        let mut n = TradeNormalizer::new(-180);
        let a = trade(n.on_trade(&raw(100, 0, 2)));
        let b = trade(n.on_trade(&raw(110, 1, 3)));
        assert_eq!((a.seq, b.seq), (1, 2));
        assert_eq!((b.buy_agent, b.sell_agent, b.trade_type), (Some(3), Some(72), Some(3)));
        assert_eq!(b.trade_id, "110");
        assert!(n.on_trade(&raw(110, 1, 3)).is_none());
        assert_eq!(n.stats.duplicates, 1);
        assert_eq!(trade(n.on_trade(&raw(120, 2, 2))).seq, 3);
    }

    #[test]
    fn edicao_da_bolsa_sai_como_correcao_sem_andar_a_sequencia() {
        let mut n = TradeNormalizer::new(-180);
        n.on_trade(&raw(100, 0, 2));
        let mut e = raw(100, 0, 2);
        e.flags = TC_IS_EDIT;
        e.quantity = 1;
        match n.on_trade(&e) {
            Some(MarketEvent::TradeCorrection(t)) => assert_eq!((t.seq, t.quantity), (1, 1)),
            other => panic!("{other:?}"),
        }
        assert_eq!(trade(n.on_trade(&raw(110, 1, 3))).seq, 2);
        assert_eq!(n.stats.corrections, 1);
    }

    #[test]
    fn invalidos_e_relogio_atrasado() {
        let mut n = TradeNormalizer::new(-180);
        let mut z = raw(1, 0, 2);
        z.quantity = 0;
        assert!(n.on_trade(&z).is_none());
        let mut d = raw(2, 0, 2);
        d.date.wMonth = 13;
        assert!(n.on_trade(&d).is_none());
        assert_eq!(n.stats.invalid, 2);
        let mut c = raw(3, 0, 2);
        c.received_ms = 0;
        let t = trade(n.on_trade(&c));
        assert_eq!(t.received_ms, t.time_ms);
        assert_eq!(n.stats.clock_skew, 1);
    }

    #[test]
    fn negocios_alimentam_o_motor_de_fluxo() {
        use crate::flow::{Engine, Outcome, Rules};
        let mut n = TradeNormalizer::new(-180);
        let first = trade(n.on_trade(&raw(100, 0, 2)));
        let mut eng = Engine::new(first.stream.clone(), Rules::demo(500_000)).unwrap();
        assert!(matches!(eng.push(first), Ok(Outcome::Accepted)));
        for (i, tt) in [(110u32, 3u8), (120, 2), (130, 4)] {
            let t = trade(n.on_trade(&raw(i, (i / 10 - 9) as u16, tt)));
            assert!(eng.push(t).is_ok());
        }
    }
}
