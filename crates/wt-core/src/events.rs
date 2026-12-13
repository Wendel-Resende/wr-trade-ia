//! Barramento de eventos do núcleo (padrão message bus, versão simplificada
//! do NautilusTrader: publisher/subscriber sobre broadcast do tokio).

use std::sync::Arc;

use tokio::sync::broadcast;

use crate::model::{BookSnapshot, Candle, Tick};

#[derive(Debug, Clone)]
pub enum MarketEvent {
    /// Negócio efetivo com identificação própria, independente da cotação.
    Trade(crate::flow::Trade),
    Candle { symbol: String, candle: Candle },
    Tick { symbol: String, tick: Tick },
    /// Snapshot do livro de ofertas (tape/DOM).
    Book { symbol: String, book: BookSnapshot },
    /// A bolsa corrigiu um negócio já publicado (mesmo `trade_id`).
    /// Consumidor de saldo de agressão deve recalcular ou marcar a janela.
    TradeCorrection(crate::flow::Trade),
    /// Eventos perdidos ou queda da fonte: o fluxo deixou de ser contínuo.
    FeedGap { source: String, symbol: Option<String>, reason: String },
}

/// Publisher/subscribe interno. Capacidade generosa: consumidor lento
/// perde eventos antigos (lag), nunca trava o produtor.
#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<Arc<MarketEvent>>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { tx }
    }

    pub fn publish(&self, event: MarketEvent) -> usize {
        // 0 receptores não é erro: evento sem inscrito é descartado em silêncio.
        self.tx.send(Arc::new(event)).unwrap_or(0)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<MarketEvent>> {
        self.tx.subscribe()
    }

    pub fn receivers(&self) -> usize {
        self.tx.receiver_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Candle;

    fn sample() -> MarketEvent {
        MarketEvent::Candle {
            symbol: "WDOF27".into(),
            candle: Candle {
                time: "2026-12-09T13:00:00Z".into(),
                open_micros: 1, high_micros: 2, low_micros: 0, close_micros: 1,
                tick_volume: 5386, volume: 28216, spread: Some(500),
            },
        }
    }

    #[tokio::test]
    async fn publish_reaches_subscriber() {
        let bus = EventBus::new(16);
        let mut rx = bus.subscribe();
        assert_eq!(bus.publish(sample()), 1);
        let evt = rx.recv().await.unwrap();
        match &*evt {
            MarketEvent::Candle { symbol, .. } => assert_eq!(symbol, "WDOF27"),
            _ => panic!("evento errado"),
        }
    }

    #[tokio::test]
    async fn publish_without_subscribers_is_silent() {
        let bus = EventBus::new(16);
        assert_eq!(bus.publish(sample()), 0);
    }
}
