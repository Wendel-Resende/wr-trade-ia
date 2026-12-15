//! Leitura descritiva, por instrumento, fonte e sessão. Sem relógio, rede ou ordens.
//! O adaptador fornece negócios regulares e sequência contínua por fluxo.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};

pub const WINDOWS_MS: [i64; 3] = [15_000, 60_000, 300_000];
const HISTORY_MS: i64 = 600_000;

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stream {
    pub symbol: String,
    pub source: String,
    pub session: String,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aggressor {
    Buy,
    Sell,
    Unknown,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trade {
    pub stream: Stream,
    pub trade_id: String,
    pub seq: u64,
    pub time_ms: i64,
    pub received_ms: i64,
    pub price_micros: i64,
    /// Quantidade na menor unidade da fonte (contratos na B3, satoshi na
    /// Binance). u64: um negócio de BTC acima de ~42,95 BTC não cabe em u32.
    pub quantity: u64,
    pub aggressor: Aggressor,
    /// Corretora compradora (B3/ProfitDLL). `None` quando a fonte não informa.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buy_agent: Option<i32>,
    /// Corretora vendedora (B3/ProfitDLL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sell_agent: Option<i32>,
    /// Tipo do negócio na fonte (ProfitDLL: 2 compra agressão, 3 venda
    /// agressão, 4 leilão...). Guardado para auditoria.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trade_type: Option<u8>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub tick_micros: i64,
    pub max_age_ms: i64,
    pub min_coverage_pct: u8,
    pub dominance_pct: u8,
    pub min_move_ticks: u32,
}
impl Rules {
    pub fn demo(tick_micros: i64) -> Self {
        Self {
            tick_micros,
            max_age_ms: 5000,
            min_coverage_pct: 90,
            dominance_pct: 60,
            min_move_ticks: 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, thiserror::Error)]
pub enum Fault {
    #[error("configuração ou identificação inválida")]
    Config,
    #[error("ativo, fonte ou sessão divergente")]
    Stream,
    #[error("negócio inválido")]
    Invalid,
    #[error("mesmo identificador com dados conflitantes")]
    Conflict,
    #[error("lacuna na sequência")]
    Gap,
    #[error("tempo ou sequência regressiva")]
    Order,
    #[error("relógio anterior ao recebimento")]
    Clock,
    #[error("volume fora do intervalo suportado")]
    Overflow,
    #[error("perda ou interrupção informada pelo conector")]
    Disconnected,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Volume {
    pub buy: u64,
    pub sell: u64,
    pub unknown: u64,
}
impl Volume {
    pub fn total(self) -> u64 {
        self.buy + self.sell + self.unknown
    }
    pub fn delta(self) -> Option<i64> {
        (self.buy + self.sell > 0).then_some(self.buy as i64 - self.sell as i64)
    }
    fn covered(self, rules: Rules) -> bool {
        self.total() > 0
            && (self.buy + self.sell) as u128 * 100
                >= self.total() as u128 * rules.min_coverage_pct as u128
    }
    fn add(&mut self, p: Print) {
        let field = match p.side {
            Aggressor::Buy => &mut self.buy,
            Aggressor::Sell => &mut self.sell,
            Aggressor::Unknown => &mut self.unknown,
        };
        *field += p.qty;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Reading {
    Warming,
    Stale,
    Sparse,
    LowCoverage,
    Balanced,
    Up,
    Down,
    BuyStalled,
    SellStalled,
    BuyAgainstDrop,
    SellAgainstRise,
}

#[derive(Debug, Serialize)]
pub struct Window {
    pub duration_ms: i64,
    pub volume: Volume,
    pub delta: Option<i64>,
    pub previous_delta: Option<i64>,
    pub move_ticks: Option<i64>,
    pub reading: Reading,
    pub by_price: BTreeMap<i64, Volume>,
}
#[derive(Debug, Serialize)]
pub struct Snapshot<'a> {
    pub stream: &'a Stream,
    pub rules: Rules,
    pub as_of_ms: i64,
    pub last_trade_ms: i64,
    pub last_price_micros: i64,
    pub accepted: usize,
    pub duplicates: u64,
    pub accumulated: Volume,
    pub cumulative_delta: Option<i64>,
    pub windows: [Window; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Print {
    seq: u64,
    time: i64,
    price: i64,
    qty: u64,
    side: Aggressor,
}
impl From<&Trade> for Print {
    fn from(t: &Trade) -> Self {
        Self {
            seq: t.seq,
            time: t.time_ms,
            price: t.price_micros,
            qty: t.quantity,
            side: t.aggressor,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Accepted,
    Duplicate,
}

/// Recriar a partir de um replay íntegro após falha. Nunca retomar sobre uma lacuna.
pub struct Engine {
    stream: Stream,
    rules: Rules,
    seen: HashMap<String, Print>,
    recent: VecDeque<Print>,
    received: i64,
    accumulated: Volume,
    duplicates: u64,
    fault: Option<Fault>,
}
impl Engine {
    pub fn new(stream: Stream, rules: Rules) -> Result<Self, Fault> {
        if [&stream.symbol, &stream.source, &stream.session]
            .iter()
            .any(|s| s.trim().is_empty())
            || rules.tick_micros <= 0
            || rules.max_age_ms <= 0
            || rules.min_move_ticks == 0
            || !(1..=100).contains(&rules.min_coverage_pct)
            || !(51..=100).contains(&rules.dominance_pct)
        {
            return Err(Fault::Config);
        }
        Ok(Self {
            stream,
            rules,
            seen: HashMap::new(),
            recent: VecDeque::new(),
            received: 0,
            accumulated: Volume::default(),
            duplicates: 0,
            fault: None,
        })
    }
    pub fn disconnect(&mut self) {
        self.fault.get_or_insert(Fault::Disconnected);
    }
    pub fn push(&mut self, trade: Trade) -> Result<Outcome, Fault> {
        if let Some(f) = self.fault {
            return Err(f);
        }
        let result = self.accept(trade);
        if let Err(f) = result {
            self.fault = Some(f)
        }
        result
    }
    fn accept(&mut self, t: Trade) -> Result<Outcome, Fault> {
        if t.stream != self.stream {
            return Err(Fault::Stream);
        }
        let p = Print::from(&t);
        if t.trade_id.trim().is_empty()
            || p.time < 0
            || t.received_ms < p.time
            || p.qty == 0
            || p.price <= 0
            || p.price % self.rules.tick_micros != 0
        {
            return Err(Fault::Invalid);
        }
        if let Some(prev) = self.seen.get(&t.trade_id) {
            if *prev != p {
                return Err(Fault::Conflict);
            }
            self.duplicates += 1;
            return Ok(Outcome::Duplicate);
        }
        if let Some(last) = self.recent.back() {
            if p.time < last.time || t.received_ms < self.received || p.seq <= last.seq {
                return Err(Fault::Order);
            }
            if p.seq - last.seq != 1 {
                return Err(Fault::Gap);
            }
        }
        if p.qty > i64::MAX as u64 || self.accumulated.total() > i64::MAX as u64 - p.qty {
            return Err(Fault::Overflow);
        }
        self.seen.insert(t.trade_id, p);
        self.accumulated.add(p);
        self.received = t.received_ms;
        self.recent.push_back(p);
        // Conservar também o último preço no limite esquerdo da janela anterior.
        while self
            .recent
            .get(1)
            .is_some_and(|x| x.time <= p.time - HISTORY_MS)
        {
            self.recent.pop_front();
        }
        Ok(Outcome::Accepted)
    }
    pub fn snapshot(&self, now_ms: i64) -> Result<Option<Snapshot<'_>>, Fault> {
        if let Some(f) = self.fault {
            return Err(f);
        }
        let Some(last) = self.recent.back() else {
            return Ok(None);
        };
        if now_ms < self.received {
            return Err(Fault::Clock);
        }
        Ok(Some(Snapshot {
            stream: &self.stream,
            rules: self.rules,
            as_of_ms: now_ms,
            last_trade_ms: last.time,
            last_price_micros: last.price,
            accepted: self.seen.len(),
            duplicates: self.duplicates,
            accumulated: self.accumulated,
            cumulative_delta: self.accumulated.delta(),
            windows: WINDOWS_MS.map(|len| self.window(now_ms, len)),
        }))
    }
    /// Janela terminando em `end` com os negócios já aceitos (sem checar relógio).
    pub(crate) fn window(&self, end: i64, len: i64) -> Window {
        let start = end - len;
        let ix = self.recent.partition_point(|p| p.time <= start);
        let prev_ix = self.recent.partition_point(|p| p.time <= start - len);
        let base = ix.checked_sub(1).map(|i| self.recent[i]);
        let mut volume = Volume::default();
        let mut by_price = BTreeMap::<i64, Volume>::new();
        let mut prior = base.map_or(start, |b| b.time);
        let mut sparse = false;
        for &p in self.recent.range(ix..) {
            sparse |= p.time - prior > self.rules.max_age_ms;
            prior = p.time;
            volume.add(p);
            by_price.entry(p.price).or_default().add(p);
        }
        let mut prev = Volume::default();
        let mut prior = prev_ix
            .checked_sub(1)
            .map_or(start - len, |i| self.recent[i].time);
        let mut prev_sparse = false;
        for &p in self.recent.range(prev_ix..ix) {
            prev_sparse |= p.time - prior > self.rules.max_age_ms;
            prior = p.time;
            prev.add(p)
        }
        let r = self.rules;
        let last = self.recent.back().expect("snapshot requires a trade");
        let stale = end - last.time > r.max_age_ms;
        let valid_base = base.filter(|p| start - p.time <= r.max_age_ms);
        let move_ticks = valid_base
            .filter(|_| !stale && !sparse && volume.total() > 0)
            .map(|b| (last.price - b.price) / r.tick_micros);
        let previous_delta = if move_ticks.is_some()
            && !prev_sparse
            && volume.covered(r)
            && prev_ix > 0
            && valid_base.is_some()
            && start - len - self.recent[prev_ix - 1].time <= r.max_age_ms
            && prev.covered(r)
        {
            prev.delta()
        } else {
            None
        };
        let reading = if stale {
            Reading::Stale
        } else if base.is_none() {
            Reading::Warming
        } else if let Some(movement) = move_ticks {
            classify(volume, movement, r)
        } else {
            Reading::Sparse
        };
        Window {
            duration_ms: len,
            volume,
            delta: volume.delta(),
            previous_delta,
            move_ticks,
            reading,
            by_price,
        }
    }
}

fn classify(v: Volume, movement: i64, r: Rules) -> Reading {
    use Reading::*;
    if !v.covered(r) {
        return LowCoverage;
    }
    let threshold = (v.buy + v.sell) as u128 * r.dominance_pct as u128;
    let buying = v.buy as u128 * 100 >= threshold;
    if !buying && (v.sell as u128) * 100 < threshold {
        return Balanced;
    }
    if movement.unsigned_abs() < u64::from(r.min_move_ticks) {
        return if buying { BuyStalled } else { SellStalled };
    }
    match (buying, movement > 0) {
        (true, true) => Up,
        (false, false) => Down,
        (true, false) => BuyAgainstDrop,
        (false, true) => SellAgainstRise,
    }
}
