//! Eventos de mercado para o backtest e o adaptador da gravação do replay.
//!
//! O livro é reconstruído pela MESMA biblioteca do replay e da leitura ao
//! vivo (`replay_livro::ReplaySessao`), então a validação de livro (ponte,
//! perda, queda, cruzado) vale também no backtest: livro inválido não
//! executa nada.

use std::io::BufRead;

use serde::Serialize;
use serde_json::Value;

use super::sim::Level;
use crate::connectors::binance_livro::{parse_preco_micros_tick, parse_qtd_sats, EstadoLivro};
use crate::governance::types::Side;
use crate::replay_livro::{payload_obj, ReplaySessao};

/// Evento de mercado no relógio comum (recepção local, ms).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SimEvent {
    Book { ts: i64, bids: Vec<Level>, asks: Vec<Level> },
    /// Livro perdeu a validade (gap, queda, ressincronização).
    BookInvalid { ts: i64, reason: String },
    /// Negócio. Os campos de agressão são preservados como vieram: lado do
    /// agressor oficial e, na ProfitDLL, corretora compradora e vendedora e
    /// tipo de negócio.
    Trade {
        ts: i64,
        price: i64,
        qty: i64,
        aggressor: Option<Side>,
        trade_id: Option<i64>,
        buy_agent: Option<i32>,
        sell_agent: Option<i32>,
        trade_type: Option<i32>,
    },
}

impl SimEvent {
    pub fn ts(&self) -> i64 {
        match self {
            SimEvent::Book { ts, .. } | SimEvent::BookInvalid { ts, .. } | SimEvent::Trade { ts, .. } => *ts,
        }
    }
}

/// Converte as linhas gravadas do livro Spot (formato do `wt_livro`) em
/// eventos do backtest.
pub struct ReplayFeed {
    sessao: ReplaySessao,
    depth: usize,
    was_valid: bool,
    n: u64,
}

impl ReplayFeed {
    pub fn new(depth: usize) -> Self {
        Self { sessao: ReplaySessao::novo(usize::MAX, depth), depth: depth.max(1), was_valid: false, n: 0 }
    }

    /// r34: feed para o ativo da sessão (símbolo e passo de preço).
    pub fn com_ativo(mut self, ativo: crate::ativo::Ativo) -> Self {
        self.sessao.ativo = ativo;
        self
    }

    pub fn push_line(&mut self, v: &Value) -> Vec<SimEvent> {
        self.n += 1;
        self.sessao.alimentar(v, self.n);
        let ts = v
            .get("received_local_ms")
            .or_else(|| v.get("recebido_ms"))
            .and_then(Value::as_i64)
            .or(self.sessao.agora_ms)
            .unwrap_or(0);
        let tipo = v.get("tipo").and_then(Value::as_str).unwrap_or("");
        match tipo {
            "trade" => trade_of(v, ts, self.sessao.ativo.tick_micros).into_iter().collect(),
            "snapshot" | "depth" | "decisao" => self.book_event(ts),
            _ => Vec::new(),
        }
    }

    fn book_event(&mut self, ts: i64) -> Vec<SimEvent> {
        match self.sessao.livro.estado() {
            EstadoLivro::Valido if !self.sessao.livro.cruzado() => {
                self.was_valid = true;
                let (b, a) = self.sessao.livro.profundidade(self.depth);
                let conv = |l: Vec<(i64, u64)>| -> Vec<Level> {
                    l.into_iter().map(|(p, q)| (p, i64::try_from(q).unwrap_or(i64::MAX))).collect()
                };
                vec![SimEvent::Book { ts, bids: conv(b), asks: conv(a) }]
            }
            other if self.was_valid => {
                self.was_valid = false;
                let reason = if self.sessao.livro.cruzado() { "cruzado" } else { other.nome() };
                vec![SimEvent::BookInvalid { ts, reason: reason.to_string() }]
            }
            _ => Vec::new(),
        }
    }

    /// Lê uma gravação JSONL inteira.
    pub fn read_jsonl(reader: impl BufRead, depth: usize) -> std::io::Result<Vec<SimEvent>> {
        let mut feed = Self::new(depth);
        let mut out = Vec::new();
        for line in reader.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(&line) {
                Ok(v) => out.extend(feed.push_line(&v)),
                Err(_) => continue, // linha inválida já é contada pelo portão do replay
            }
        }
        Ok(out)
    }
}

/// Negócio Binance: `p` preço, `q` quantidade, `m` = comprador é o passivo
/// (agressor vendeu). Sem `m`, agressor desconhecido (nunca inferido).
fn trade_of(v: &Value, ts: i64, tick: i64) -> Option<SimEvent> {
    let p = payload_obj(v);
    let price = parse_preco_micros_tick(p.get("p")?.as_str()?, tick)?;
    let qty = parse_qtd_sats(p.get("q")?.as_str()?)?;
    let aggressor = match p.get("m").and_then(Value::as_bool) {
        Some(true) => Some(Side::Sell),
        Some(false) => Some(Side::Buy),
        None => None,
    };
    Some(SimEvent::Trade {
        ts,
        price,
        qty: i64::try_from(qty).ok()?,
        aggressor,
        trade_id: p.get("t").and_then(Value::as_i64),
        buy_agent: None,
        sell_agent: None,
        trade_type: None,
    })
}
