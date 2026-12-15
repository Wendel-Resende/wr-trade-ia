//! ProfitDLL SIMULADA: mesma interface da DLL, com mercado inventado.
//!
//! Serve para testar o caminho inteiro (callbacks → fila → gravador → mesa)
//! antes da assinatura da ProfitDLL. Não é dado de mercado e não serve para
//! estudo. Por isso só atende aos símbolos [`SIMBOLOS`], que não existem na
//! B3: uma gravação simulada nunca leva o nome de um contrato real.
//!
//! Só dados: toda função de ordem responde `NL_MARKET_ONLY`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Datelike, FixedOffset, NaiveDateTime, TimeZone, Timelike, Utc};

use super::abi::*;
use super::api::*;
use super::queue::{self, copy, CallbackSink, CallbackSource, RawEvent};

/// Símbolos que a simulação atende.
pub const SIMBOLOS: [&str; 2] = ["WINSIM", "WDOSIM"];

pub fn eh_simulado(simbolo: &str) -> bool {
    SIMBOLOS.contains(&simbolo.trim().to_ascii_uppercase().as_str())
}

/// Códigos de corretora usados na simulação (só números; sem nomes).
const AGENTES: [i32; 6] = [3, 8, 72, 85, 114, 308];
const NIVEIS: i64 = 20;

/// Mercado determinístico: mesma semente, mesma sequência.
struct Mercado {
    rng: u64,
    passo: f64,
    /// melhor compra, em passos; a melhor venda fica um passo acima
    compra: i64,
    numero: u32,
}

impl Mercado {
    fn novo(ticker: &str, semente: u64) -> Self {
        let (passo, preco) = if ticker.starts_with("WDO") { (0.5, 5500.0) } else { (5.0, 163_700.0) };
        Mercado { rng: semente | 1, passo, compra: (preco / passo) as i64, numero: 0 }
    }

    fn sorteio(&mut self, n: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 11) % n
    }

    fn negocio(&mut self, hora: &NaiveDateTime, leilao: bool) -> ConnectorTrade {
        match self.sorteio(12) {
            0 => self.compra += 1,
            1 => self.compra -= 1,
            _ => {}
        }
        let compra = self.sorteio(2) == 0;
        // 2 compra agressão, 3 venda agressão, 4 leilão, 13 RLP (sem agressor)
        let tipo = if leilao { 4 } else if self.sorteio(50) == 0 { 13 } else if compra { 2 } else { 3 };
        let preco = (self.compra + compra as i64) as f64 * self.passo;
        let qtd = if self.sorteio(40) == 0 { 50 + self.sorteio(200) } else { 1 + self.sorteio(10) } as i64;
        self.numero += 10;
        ConnectorTrade {
            Version: 0,
            TradeDate: SystemTime {
                wYear: hora.year() as u16,
                wMonth: hora.month() as u16,
                wDay: hora.day() as u16,
                wHour: hora.hour() as u16,
                wMinute: hora.minute() as u16,
                wSecond: hora.second() as u16,
                wMilliseconds: (hora.and_utc().timestamp_subsec_millis() % 1000) as u16,
                ..Default::default()
            },
            TradeNumber: self.numero,
            Price: preco,
            Quantity: qtd,
            Volume: preco * qtd as f64,
            BuyAgent: AGENTES[self.sorteio(6) as usize],
            SellAgent: AGENTES[self.sorteio(6) as usize],
            TradeType: tipo,
        }
    }

    fn nivel(&self, side: u8, pos: i64) -> DepthLevel {
        let p = if side == BS_BUY { self.compra - pos } else { self.compra + 1 + pos };
        // quantidade fixa por preço: o livro é o mesmo em duas leituras
        let q = 20 + (p.unsigned_abs().wrapping_mul(2_654_435_761) >> 7) % 400;
        DepthLevel { price: p as f64 * self.passo, quantity: q as i64, count: 1 + (q / 9) as u32, theoric: false }
    }
}

pub struct DllSimulada {
    sink: CallbackSink,
    mercado: Arc<Mutex<Mercado>>,
    ticker: String,
    parar: Arc<AtomicBool>,
}

fn com_ativo<T>(ticker: &str, f: impl FnOnce(&AssetIdentifier) -> T) -> T {
    let (t, e) = (to_wide(ticker), to_wide(EXCHANGE_BMF));
    f(&AssetIdentifier { Version: 0, Ticker: t.as_ptr(), Exchange: e.as_ptr(), FeedType: 0 })
}

impl DllSimulada {
    /// Como a DLL de verdade: devolve a API e a fila dos callbacks, já com o
    /// aviso de market data conectado.
    pub fn start(ticker: &str, semente: u64, capacidade: usize) -> Result<(Self, CallbackSource), String> {
        let ticker = ticker.trim().to_ascii_uppercase();
        if !eh_simulado(&ticker) {
            return Err(format!("a simulação só atende {}; {ticker} precisa da ProfitDLL", SIMBOLOS.join(" e ")));
        }
        let (sink, source) = queue::channel(capacidade);
        sink.push(RawEvent::State { kind: CONNECTION_STATE_MARKET_DATA, result: MARKET_CONNECTED });
        let mercado = Arc::new(Mutex::new(Mercado::novo(&ticker, semente)));
        Ok((Self { sink, mercado, ticker, parar: Arc::new(AtomicBool::new(false)) }, source))
    }

    fn conhece(&self, ticker: &str) -> NlResult<()> {
        if ticker == self.ticker { Ok(()) } else { Err(NL_INVALID_TICKER) }
    }
}

impl Drop for DllSimulada {
    fn drop(&mut self) {
        self.parar.store(true, Ordering::Relaxed);
    }
}

fn brasilia(agora: DateTime<Utc>) -> NaiveDateTime {
    agora.with_timezone(&FixedOffset::west_opt(3 * 3600).unwrap()).naive_local()
}

impl ProfitApi for DllSimulada {
    fn subscribe_ticker(&self, ticker: &str, _e: &str) -> NlResult<()> {
        self.conhece(ticker)?;
        let (sink, mercado, parar, tk) =
            (self.sink.clone(), self.mercado.clone(), self.parar.clone(), self.ticker.clone());
        std::thread::spawn(move || {
            while !parar.load(Ordering::Relaxed) {
                let hora = brasilia(Utc::now());
                {
                    let mut m = mercado.lock().unwrap();
                    for _ in 0..m.sorteio(6) {
                        let t = m.negocio(&hora, false);
                        com_ativo(&tk, |a| sink.push(unsafe { copy::trade(a, &t, 0, queue::now_ms()) }));
                    }
                }
                com_ativo(&tk, |a| {
                    sink.push(unsafe { copy::depth(a, BS_BUY, 0, UT_PREPARE) });
                    sink.push(unsafe { copy::depth(a, BS_BUY, 0, UT_FLUSH) });
                });
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        Ok(())
    }

    fn subscribe_depth(&self, ticker: &str, _e: &str) -> NlResult<()> {
        self.conhece(ticker)
    }

    fn history_trades(&self, ticker: &str, _e: &str, start: &str, end: &str) -> NlResult<()> {
        self.conhece(ticker)?;
        let ler = |s: &str| NaiveDateTime::parse_from_str(s, "%d/%m/%Y %H:%M:%S").map_err(|_| NL_INVALID_ARGS);
        let (ini, fim) = (ler(start)?, ler(end)?);
        if fim <= ini {
            return Err(NL_INVALID_ARGS);
        }
        let (sink, parar, tk) = (self.sink.clone(), self.parar.clone(), self.ticker.clone());
        std::thread::spawn(move || {
            // mercado próprio, com semente do início: o mesmo pedido devolve
            // sempre o mesmo pregão
            let mut m = Mercado::novo(&tk, Utc.from_utc_datetime(&ini).timestamp() as u64);
            let mut hora = ini;
            let mut primeiro = true;
            while hora < fim && !parar.load(Ordering::Relaxed) {
                for _ in 0..m.sorteio(8) {
                    let t = m.negocio(&hora, primeiro);
                    primeiro = false;
                    if !sink.push_wait(com_ativo(&tk, |a| unsafe { copy::history(a, &t, 0) })) {
                        return;
                    }
                }
                hora += chrono::Duration::milliseconds(200);
            }
            sink.push_wait(RawEvent::History { trade: None, code: NL_OK, last: true });
        });
        Ok(())
    }

    fn depth_count(&self, ticker: &str, _e: &str, _side: u8) -> NlResult<i32> {
        self.conhece(ticker).map(|_| NIVEIS as i32)
    }

    fn price_group(&self, ticker: &str, _e: &str, side: u8, position: i32) -> NlResult<DepthLevel> {
        self.conhece(ticker)?;
        Ok(self.mercado.lock().unwrap().nivel(side, position as i64))
    }

    fn send_order(&self, _a: &SendArgs) -> i64 {
        NL_MARKET_ONLY as i64
    }
    fn change_order(&self, _id: i64, _p: f64, _s: f64, _q: i64) -> NlResult<()> {
        Err(NL_MARKET_ONLY)
    }
    fn cancel_order(&self, _id: i64) -> NlResult<()> {
        Err(NL_MARKET_ONLY)
    }
    fn cancel_orders(&self, _t: &str, _e: &str) -> NlResult<()> {
        Err(NL_MARKET_ONLY)
    }
    fn cancel_all_orders(&self) -> NlResult<()> {
        Err(NL_MARKET_ONLY)
    }
    fn zero_position(&self, _t: &str, _e: &str, _pt: u8) -> i64 {
        NL_MARKET_ONLY as i64
    }
    fn position(&self, _t: &str, _e: &str, _pt: u8) -> NlResult<ProfitPosition> {
        Err(NL_MARKET_ONLY)
    }
    fn order_details(&self, _id: i64) -> NlResult<ProfitOrder> {
        Err(NL_MARKET_ONLY)
    }
    fn all_orders(&self) -> NlResult<Vec<ProfitOrder>> {
        Err(NL_MARKET_ONLY)
    }
}
