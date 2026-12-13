//! Conector de leitura Binance Spot BTCUSDT — normalização de negócios individuais.
//!
//! Entrada: linhas gravadas pelo `scripts/binance_capture.py`, cada uma com
//! `received_local_ms` (relógio local na recepção) e `raw` (texto exato do
//! quadro `@trade` da Binance). Saída: fita JSONL no formato aceito por
//! `wt_core::flow` (mesmo formato do `wt_flow`), quarentena e relatório.
//!
//! Decisões de unidade e semântica (ver docs/BINANCE-SPOT-FLUXO.md):
//! - Preço em milionésimos de USDT (`price_micros`), parse exato de string,
//!   sem ponto flutuante. Tick do BTCUSDT à vista: 0,01 USDT = 10 000 micros.
//! - Quantidade em satoshis (1 BTC = 100 000 000 satoshi), unidade explícita
//!   e exata para até 8 casas decimais. Fração de BTC não é contrato.
//! - Agressor pela marca `m` da Binance ("is the buyer the market maker?"):
//!   `m = true`  -> comprador é maker, vendedor é taker -> agressor `sell`;
//!   `m = false` -> comprador é taker -> agressor `buy`;
//!   ausente     -> `unknown` (entra no volume, fora do saldo). Nunca inferir
//!   pelo preço nem pela cor da vela.
//! - `time_ms` = `T` (hora da execução, UTC ms); `received_ms` = `E` (hora do
//!   evento na Binance). O atraso `E - T` fica no relatório.
//! - `seq` = identificador próprio do negócio (`t`). A Binance não publica
//!   garantia de sequência sem lacunas; saltos de `t` são registrados como
//!   lacuna e travam o replay no ponto exato. Nunca renumerar.
//! - Campo `M` da Binance está marcado como "Ignore" na documentação e é
//!   descartado.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::flow::{Aggressor, Rules, Stream};

/// Quantidades do BTCUSDT à vista têm até 8 casas decimais; satoshi é a
/// unidade inteira exata.
pub const SATS_PER_BTC: i64 = 100_000_000;
/// Tick do BTCUSDT à vista: 0,01 USDT, em milionésimos.
pub const BTCUSDT_TICK_MICROS: i64 = 10_000;
/// Limite do campo `quantity` do motor (`u32`), em satoshi.
/// Teto de sanidade por negócio: 21 milhões de BTC (oferta total) em
/// satoshi. Acima disso o dado é inválido com certeza.
pub const MAX_QTY_SATS: u64 = 21_000_000 * 100_000_000;

/// Um quadro cru, como veio do barramento de gravação.
/// `raw` aceita o texto exato do quadro (string) ou o objeto já embutido.
#[derive(Debug, Deserialize)]
pub struct RawLine {
    #[serde(default)]
    pub received_local_ms: Option<i64>,
    pub raw: serde_json::Value,
}

/// Carga `@trade` da Binance Spot (documentação: web-socket-streams.md).
/// Campos desconhecidos são tolerados (deriva de esquema não derruba a fita);
/// campos obrigatórios ausentes levam à quarentena. Os nomes `E`, `T`, `m` e
/// `M` são os da fonte e não podem ser renomeados.
#[derive(Debug, Deserialize)]
#[allow(non_snake_case)]
struct TradePayload {
    e: Option<String>,
    E: Option<i64>,
    s: Option<String>,
    t: Option<u64>,
    p: Option<String>,
    q: Option<String>,
    T: Option<i64>,
    #[serde(default)]
    m: Option<bool>,
    // M: marcado "Ignore" pela própria Binance; lido e descartado.
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Json,
    Esquema,
    EventoEsperadoTrade,
    SimboloDivergente,
    CampoAusente,
    NumeroInvalido,
    PrecoForaDoTick,
    QuantidadeZero,
    QuantidadeAcimaDoLimite,
    RelogioEventoAntesDaExecucao,
    SequenciaRegressiva,
    TempoRegressivo,
    EventoRegressivo,
    IdConflitante,
}

#[derive(Debug, Serialize)]
pub struct Quarantined {
    pub line: usize,
    pub reason: Reason,
    pub detail: String,
}

/// Um negócio normalizado, pronto para o motor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedTrade {
    pub trade_id: String,
    pub seq: u64,
    pub time_ms: i64,
    pub received_ms: i64,
    pub price_micros: i64,
    pub quantity_sats: u64,
    pub aggressor: Aggressor,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub symbol: String,
    pub source: String,
    pub session: String,
    pub tick_micros: i64,
    pub rules: Rules,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            symbol: "BTCUSDT".into(),
            source: "binance-spot-data-stream".into(),
            session: "s1".into(),
            tick_micros: BTCUSDT_TICK_MICROS,
            rules: Rules::demo(BTCUSDT_TICK_MICROS),
        }
    }
}

/// Decimal fixo exato: string "123.4500" em `scale` casas -> inteiro 1234500.
/// Recusa signo negativo, mais casas que `scale`, não dígito e estouro.
pub fn fixed_decimal(text: &str, scale: u32) -> Option<i64> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let rest = match t.as_bytes()[0] {
        b'+' => &t[1..],
        b'-' => return None, // preço/quantidade negativos não existem na fonte
        _ => t,
    };
    let (int_part, frac_part) = match rest.find('.') {
        Some(i) => (&rest[..i], &rest[i + 1..]),
        None => (rest, ""),
    };
    if int_part.is_empty() && frac_part.is_empty() {
        return None;
    }
    if !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    if frac_part.len() as u32 > scale {
        return None; // mais precisão que a unidade: não seria exato
    }
    let mut frac = frac_part.to_string();
    while frac.len() < scale as usize {
        frac.push('0');
    }
    let digits = format!("{int_part}{frac}");
    if digits.is_empty() || digits.len() > 19 {
        return None; // vazio ou estouro de i64
    }
    let value = digits.parse::<i64>().ok()?;
    Some(value)
}

/// Resultado do processamento de uma linha crua.
#[derive(Debug)]
pub enum LineOutcome {
    /// Negócio emitido; `gap_after` informa salto de IDs vindo ANTES dele.
    Emitted {
        trade: NormalizedTrade,
        gap_after: Option<(u64, u64, u64)>,
    },
    /// Mesmo ID e mesmo conteúdo: passa para o motor contar como duplicata.
    Duplicate(NormalizedTrade),
    Quarantined(Quarantined),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Signature {
    time: i64,
    price: i64,
    qty: u64,
    side: Aggressor,
}

/// Máquina de normalização linha a linha. Mantém estado mínimo para detectar
/// regressão de sequência/tempo e conflito de ID sem esconder perda.
#[derive(Debug)]
pub struct Normalizer {
    opts: Options,
    seen: HashMap<u64, Signature>,
    last_seq: Option<u64>,
    last_time: Option<i64>,
    last_received: Option<i64>,
    pub emitted: u64,
    pub duplicates: u64,
    pub quarantined: Vec<Quarantined>,
    pub gaps: Vec<(u64, u64, u64)>,
    /// Atraso recepção local menos hora do evento (E), quando a gravação traz
    /// `received_local_ms`. Referência de recepção: o relógio local não é
    /// verificado por NTP e este valor não é, por si, causa comprovada de
    /// atraso de rede nem de descalibração.
    pub local_lags: Vec<i64>,
}

impl Normalizer {
    pub fn new(opts: Options) -> Self {
        Self {
            opts,
            seen: HashMap::new(),
            last_seq: None,
            last_time: None,
            last_received: None,
            emitted: 0,
            duplicates: 0,
            quarantined: Vec::new(),
            gaps: Vec::new(),
            local_lags: Vec::new(),
        }
    }

    fn quarantine(&mut self, line: usize, reason: Reason, detail: impl Into<String>) -> LineOutcome {
        let detail = detail.into();
        self.quarantined.push(Quarantined { line, reason: reason.clone(), detail: detail.clone() });
        LineOutcome::Quarantined(Quarantined { line, reason, detail })
    }

    pub fn push_line(&mut self, line_no: usize, line: &str) -> LineOutcome {
        if line.trim().is_empty() {
            return self.quarantine(line_no, Reason::Json, "linha vazia");
        }
        let wrapper: RawLine = match serde_json::from_str(line) {
            Ok(w) => w,
            Err(e) => return self.quarantine(line_no, Reason::Json, e.to_string()),
        };
        let payload: TradePayload = match &wrapper.raw {
            serde_json::Value::String(text) => match serde_json::from_str(text) {
                Ok(p) => p,
                Err(e) => return self.quarantine(line_no, Reason::Esquema, e.to_string()),
            },
            serde_json::Value::Object(_) => match serde_json::from_value(wrapper.raw.clone()) {
                Ok(p) => p,
                Err(e) => return self.quarantine(line_no, Reason::Esquema, e.to_string()),
            },
            _ => return self.quarantine(line_no, Reason::Esquema, "raw não é texto nem objeto"),
        };
        self.push_payload(line_no, wrapper.received_local_ms, payload)
    }

    fn push_payload(
        &mut self,
        line_no: usize,
        received_local_ms: Option<i64>,
        p: TradePayload,
    ) -> LineOutcome {
        let TradePayload { e, E, s, t, p: price_s, q: qty_s, T, m, .. } = p;
        if e.as_deref() != Some("trade") {
            return self.quarantine(line_no, Reason::EventoEsperadoTrade, format!("e={e:?}"));
        }
        let symbol = s.unwrap_or_default();
        if !symbol.eq_ignore_ascii_case(&self.opts.symbol) {
            return self.quarantine(
                line_no,
                Reason::SimboloDivergente,
                format!("s={symbol} esperado={}", self.opts.symbol),
            );
        }
        let (Some(t), Some(event_ms), Some(trade_ms), Some(price_s), Some(qty_s)) =
            (t, E, T, price_s, qty_s)
        else {
            return self.quarantine(line_no, Reason::CampoAusente, "t/E/T/p/q obrigatórios");
        };
        if trade_ms <= 0 || event_ms <= 0 {
            return self.quarantine(line_no, Reason::NumeroInvalido, format!("T={trade_ms} E={event_ms}"));
        }
        if event_ms < trade_ms {
            return self.quarantine(
                line_no,
                Reason::RelogioEventoAntesDaExecucao,
                format!("E={event_ms} < T={trade_ms}"),
            );
        }
        // A Binance manda o preço com até 8 casas (zeros à direita além do
        // tick). Lê-se em 1e-8 USDT e converte-se para milionésimos com
        // exatidão verificada: 0,01 USDT = 100 unidades de 1e-8.
        let price_e8 = match fixed_decimal(&price_s, 8) {
            Some(v) if v > 0 => v,
            _ => return self.quarantine(line_no, Reason::NumeroInvalido, format!("p={price_s}")),
        };
        if price_e8 % 100 != 0 {
            return self.quarantine(
                line_no,
                Reason::NumeroInvalido,
                format!("p={price_s} com precisão além de milionésimos"),
            );
        }
        let price_micros = price_e8 / 100;
        if price_micros % self.opts.tick_micros != 0 {
            return self.quarantine(
                line_no,
                Reason::PrecoForaDoTick,
                format!("p={price_s} tick={} micros", self.opts.tick_micros),
            );
        }
        let qty = match fixed_decimal(&qty_s, 8) {
            None => return self.quarantine(line_no, Reason::NumeroInvalido, format!("q={qty_s}")),
            Some(v) if v == 0 => {
                return self.quarantine(line_no, Reason::QuantidadeZero, format!("q={qty_s}"))
            }
            Some(v) if v < 0 => {
                return self.quarantine(line_no, Reason::NumeroInvalido, format!("q={qty_s}"))
            }
            Some(v) => v,
        };
        if qty > MAX_QTY_SATS as i64 {
            return self.quarantine(
                line_no,
                Reason::QuantidadeAcimaDoLimite,
                format!("q={qty_s} acima do teto de sanidade"),
            );
        }
        let aggressor = match m {
            Some(true) => Aggressor::Sell,  // comprador é maker -> vendedor agressor
            Some(false) => Aggressor::Buy,  // comprador é taker -> comprador agressor
            None => Aggressor::Unknown,
        };
        let sig = Signature { time: trade_ms, price: price_micros, qty: qty as u64, side: aggressor };
        if let Some(prev) = self.seen.get(&t) {
            if *prev != sig {
                return self.quarantine(line_no, Reason::IdConflitante, format!("id={t} com dados diferentes"));
            }
            self.duplicates += 1;
            return LineOutcome::Duplicate(NormalizedTrade {
                trade_id: t.to_string(),
                seq: t,
                time_ms: trade_ms,
                received_ms: event_ms,
                price_micros,
                quantity_sats: qty as u64,
                aggressor,
            });
        }
        if let Some(last) = self.last_seq {
            if t <= last {
                return self.quarantine(
                    line_no,
                    Reason::SequenciaRegressiva,
                    format!("t={t} <= último={last}"),
                );
            }
            if t > last + 1 {
                self.gaps.push((last, t, t - last - 1));
            }
        }
        if let Some(lt) = self.last_time {
            if trade_ms < lt {
                return self.quarantine(line_no, Reason::TempoRegressivo, format!("T={trade_ms} < {lt}"));
            }
        }
        if let Some(lr) = self.last_received {
            if event_ms < lr {
                return self.quarantine(line_no, Reason::EventoRegressivo, format!("E={event_ms} < {lr}"));
            }
        }
        self.seen.insert(t, sig);
        self.last_seq = Some(t);
        self.last_time = Some(trade_ms);
        self.last_received = Some(event_ms);
        self.emitted += 1;
        if let Some(local) = received_local_ms {
            self.local_lags.push(local - event_ms);
        }
        let trade = NormalizedTrade {
            trade_id: t.to_string(),
            seq: t,
            time_ms: trade_ms,
            received_ms: event_ms,
            price_micros,
            quantity_sats: qty as u64,
            aggressor,
        };
        let mut gap_after = None;
        if let Some(&(from, to, missing)) = self.gaps.last() {
            // Salto de IDs vem antes deste negócio; reportado junto dele.
            if to == trade.seq {
                gap_after = Some((from, to, missing));
            }
        }
        LineOutcome::Emitted { trade, gap_after }
    }

    pub fn tape_header(&self) -> String {
        serde_json::to_string(&serde_json::json!({
            "stream": Stream {
                symbol: self.opts.symbol.clone(),
                source: self.opts.source.clone(),
                session: self.opts.session.clone(),
            },
            "rules": self.opts.rules,
        }))
        .expect("cabeçalho serializa")
    }
}

/// Linha da fita no formato aceito por `wt_core::flow` (JSONL do `wt_flow`).
pub fn tape_line(stream: &Stream, t: &NormalizedTrade) -> String {
    serde_json::to_string(&serde_json::json!({
        "stream": stream,
        "seq": t.seq,
        "trade_id": t.trade_id,
        "time_ms": t.time_ms,
        "received_ms": t.received_ms,
        "price_micros": t.price_micros,
        "quantity": t.quantity_sats,
        "aggressor": t.aggressor,
    }))
    .expect("negócio serializa")
}
#[cfg(test)]
mod testes {
    use super::*;
    use crate::flow::Engine;

    fn opts() -> Options {
        Options::default()
    }

    fn raw(t: u64, e_ms: i64, t_ms: i64, p: &str, q: &str, m: Option<bool>) -> String {
        let extra = match m {
            Some(true) => ",\"m\":true",
            Some(false) => ",\"m\":false",
            None => "",
        };
        let payload = format!(
            "{{\"e\":\"trade\",\"E\":{},\"s\":\"BTCUSDT\",\"t\":{},\"p\":\"{}\",\"q\":\"{}\",\"T\":{}{},\"M\":true}}",
            e_ms, t, p, q, t_ms, extra
        );
        let escaped = serde_json::to_string(&payload).expect("escape válido");
        format!(
            "{{\"received_local_ms\":{},\"raw\":{}}}",
            e_ms + 5,
            escaped
        )
    }

    #[test]
    fn decimal_exato_sem_ponto_flutuante() {
        assert_eq!(fixed_decimal("1", 6), Some(1_000_000));
        assert_eq!(fixed_decimal("0.001", 6), Some(1_000));
        assert_eq!(fixed_decimal(".5", 6), Some(500_000));
        assert_eq!(fixed_decimal("123.45", 6), Some(123_450_000));
        assert_eq!(fixed_decimal("0.00000001", 8), Some(1));
        assert_eq!(fixed_decimal("42.94967295", 8), Some(4_294_967_295));
        // Mais casas que a unidade: não é exato.
        assert_eq!(fixed_decimal("1.0000001", 6), None);
        assert_eq!(fixed_decimal("0.000000001", 8), None);
        assert_eq!(fixed_decimal("abc", 6), None);
        assert_eq!(fixed_decimal("", 6), None);
        assert_eq!(fixed_decimal("-1", 6), None);
        assert_eq!(fixed_decimal("1e3", 6), None);
        assert_eq!(fixed_decimal("99999999999999999999", 6), None); // estouro
    }

    #[test]
    fn agressor_pela_marca_m_nunca_pelo_preco() {
        let mut n = Normalizer::new(opts());
        // Preço SUBINDO com m=true deve ser agressor de VENDA.
        let o = n.push_line(1, &raw(100, 1_000, 1_000, "90000.01", "0.001", Some(true)));
        match o {
            LineOutcome::Emitted { trade, .. } => assert_eq!(trade.aggressor, Aggressor::Sell),
            _ => panic!("esperava emitido"),
        }
        // Preço CAINDO com m=false deve ser agressor de COMPRA.
        let o = n.push_line(2, &raw(101, 2_000, 2_000, "89999.99", "0.002", Some(false)));
        match o {
            LineOutcome::Emitted { trade, .. } => assert_eq!(trade.aggressor, Aggressor::Buy),
            _ => panic!("esperava emitido"),
        }
        // m ausente: unknown, não inventado.
        let o = n.push_line(3, &raw(102, 3_000, 3_000, "90000.00", "0.001", None));
        match o {
            LineOutcome::Emitted { trade, .. } => assert_eq!(trade.aggressor, Aggressor::Unknown),
            _ => panic!("esperava emitido"),
        }
        assert_eq!(n.emitted, 3);
    }

    #[test]
    fn trilha_de_recepcao_local_registrada() {
        let mut n = Normalizer::new(opts());
        // raw() grava received_local_ms = E + 5 -> atraso de referência 5 ms.
        n.push_line(1, &raw(1, 1_000, 1_000, "90000.00", "0.001", Some(true)));
        n.push_line(2, &raw(2, 2_000, 2_000, "90000.01", "0.001", Some(false)));
        assert_eq!(n.local_lags, vec![5, 5]);
        // Quarentena não entra na trilha (só negócios aceitos).
        let mut n2 = Normalizer::new(opts());
        n2.push_line(1, "{\"received_local_ms\":9,\"raw\":{\"e\":\"depthUpdate\",\"E\":1,\"s\":\"BTCUSDT\",\"t\":1,\"p\":\"1.00\",\"q\":\"1\",\"T\":1}}");
        assert!(n2.local_lags.is_empty());
    }

    #[test]
    fn preco_com_zeros_a_direita_além_do_tick() {
        // A Binance manda "47696.09000000": 8 casas com zeros além do tick.
        let mut n = Normalizer::new(opts());
        let o = n.push_line(1, &raw(1, 5_000, 5_000, "47696.09000000", "0.00100000", Some(false)));
        match o {
            LineOutcome::Emitted { trade, .. } => {
                assert_eq!(trade.price_micros, 47_696_090_000);
                assert_eq!(trade.quantity_sats, 100_000);
            }
            _ => panic!("esperava emitido"),
        }
        // Precisão real além de milionésimos: quarentena, sem inventar valor.
        let o = n.push_line(2, &raw(2, 6_000, 6_000, "47696.09512345", "0.001", Some(false)));
        assert!(matches!(o, LineOutcome::Quarantined(_)));
    }

    #[test]
    fn negocio_acima_de_42_95_btc_entra_inteiro() {
        // O dia 2026-12-12 teve negócios acima de u32 satoshi; eles entram
        // inteiros, sem cortar a fita nem truncar a quantidade.
        let mut n = Normalizer::new(opts());
        let o = n.push_line(1, &raw(1, 5_000, 5_000, "90000.00", "57.12345678", Some(true)));
        match o {
            LineOutcome::Emitted { trade, .. } => assert_eq!(trade.quantity_sats, 5_712_345_678),
            _ => panic!("esperava emitido"),
        }
        let o = n.push_line(2, &raw(2, 5_001, 5_001, "90000.00", "21000000.00000001", Some(true)));
        assert!(matches!(o, LineOutcome::Quarantined(_)), "acima da oferta total de BTC");
    }

    #[test]
    fn unidades_exatas_preco_e_quantidade() {
        let mut n = Normalizer::new(opts());
        let o = n.push_line(1, &raw(7, 5_000, 4_998, "104321.09", "0.00012345", Some(false)));
        match o {
            LineOutcome::Emitted { trade, .. } => {
                assert_eq!(trade.price_micros, 104_321_090_000);
                assert_eq!(trade.quantity_sats, 12_345);
                assert_eq!(trade.received_ms - trade.time_ms, 2); // atraso E-T preservado
            }
            _ => panic!("esperava emitido"),
        }
    }

    #[test]
    fn quarentenas_com_motivo() {
        let mut n = Normalizer::new(opts());
        // Evento que não é trade.
        n.push_line(1, "{\"received_local_ms\":1,\"raw\":{\"e\":\"depthUpdate\",\"E\":1,\"s\":\"BTCUSDT\",\"t\":1,\"p\":\"1\",\"q\":\"1\",\"T\":1}}");
        // Símbolo divergente.
        n.push_line(2, "{\"received_local_ms\":2,\"raw\":{\"e\":\"trade\",\"E\":2000,\"s\":\"ETHUSDT\",\"t\":1,\"p\":\"1.00\",\"q\":\"1\",\"T\":2000,\"m\":false}}");
        // Evento antes da execução.
        n.push_line(3, &raw(1, 900, 1_000, "90000.00", "0.001", Some(true)));
        // Preço fora do tick.
        n.push_line(4, &raw(2, 3_000, 3_000, "90000.005", "0.001", Some(true)));
        // Quantidade zero.
        n.push_line(5, &raw(3, 4_000, 4_000, "90000.00", "0.00000000", Some(true)));
        // JSON inválido.
        n.push_line(6, "{lixo");
        assert_eq!(n.emitted, 0);
        let reasons: Vec<Reason> = n.quarantined.iter().map(|q| q.reason.clone()).collect();
        assert!(reasons.contains(&Reason::EventoEsperadoTrade));
        assert!(reasons.contains(&Reason::SimboloDivergente));
        assert!(reasons.contains(&Reason::RelogioEventoAntesDaExecucao));
        assert!(reasons.contains(&Reason::PrecoForaDoTick));
        assert!(reasons.contains(&Reason::QuantidadeZero));
        assert!(reasons.contains(&Reason::Json));
    }

    #[test]
    fn duplicata_identica_passa_conflito_trava() {
        let mut n = Normalizer::new(opts());
        n.push_line(1, &raw(10, 1_000, 1_000, "90000.00", "0.001", Some(true)));
        // Mesmo ID, mesmo conteúdo: duplicata.
        let o = n.push_line(2, &raw(10, 1_500, 1_000, "90000.00", "0.001", Some(true)));
        assert!(matches!(o, LineOutcome::Duplicate(_)));
        // Mesmo ID, conteúdo diferente: conflito.
        let o = n.push_line(3, &raw(10, 1_600, 1_000, "90000.01", "0.001", Some(true)));
        assert!(matches!(o, LineOutcome::Quarantined(_)));
        // Sequência regressiva.
        let o = n.push_line(4, &raw(9, 2_000, 2_000, "90000.00", "0.001", Some(true)));
        assert!(matches!(o, LineOutcome::Quarantined(_)));
        assert_eq!(n.duplicates, 1);
        assert_eq!(n.emitted, 1);
    }

    #[test]
    fn lacuna_de_ids_fica_visível() {
        let mut n = Normalizer::new(opts());
        n.push_line(1, &raw(100, 1_000, 1_000, "90000.00", "0.001", Some(true)));
        let o = n.push_line(2, &raw(103, 2_000, 2_000, "90000.01", "0.001", Some(false)));
        match o {
            LineOutcome::Emitted { gap_after, .. } => {
                assert_eq!(gap_after, Some((100, 103, 2)));
            }
            _ => panic!("esperava emitido com gap"),
        }
        assert_eq!(n.gaps, vec![(100, 103, 2)]);
    }

    #[test]
    fn fita_normalizada_alimenta_o_motor() {
        // Fita sintética de 30 negócios contíguos, dois lados e um desconhecido.
        let mut n = Normalizer::new(opts());
        let mut trades = Vec::new();
        let base_id = 50_000_000_000u64;
        let mut buy = 0i128;
        let mut sell = 0i128;
        let mut unknown = 0i128;
        for i in 0..30u64 {
            let m = if i % 3 == 0 { None } else if i % 3 == 1 { Some(false) } else { Some(true) };
            let price = 90_000 + (i as i64 % 5) * 10; // micros inteiros via string
            let qty_sats: i64 = 100_000 + 10 * i as i64; // satoshi exato
            let q_str = format!("{}.{:08}", qty_sats / SATS_PER_BTC, qty_sats % SATS_PER_BTC);
            let p_str = format!("{:.2}", price as f64 / 100.0);
            let line = raw(base_id + i, 1_000 + i as i64, 999 + i as i64, &p_str, &q_str, m);
            match n.push_line(i as usize + 1, &line) {
                LineOutcome::Emitted { trade, .. } => {
                    match trade.aggressor {
                        Aggressor::Buy => buy += trade.quantity_sats as i128,
                        Aggressor::Sell => sell += trade.quantity_sats as i128,
                        Aggressor::Unknown => unknown += trade.quantity_sats as i128,
                    }
                    trades.push(crate::flow::Trade {
                        stream: Stream { symbol: "BTCUSDT".into(), source: opts().source, session: opts().session },
                        trade_id: trade.trade_id,
                        seq: trade.seq,
                        time_ms: trade.time_ms,
                        received_ms: trade.received_ms,
                        price_micros: trade.price_micros,
                        quantity: trade.quantity_sats,
                        aggressor: trade.aggressor,
                        buy_agent: None,
                        sell_agent: None,
                        trade_type: None,
                    });
                }
                other => panic!("linha {} inesperada: {:?}", i, other),
            }
        }
        let mut engine = Engine::new(
            Stream { symbol: "BTCUSDT".into(), source: opts().source, session: opts().session },
            opts().rules,
        )
        .unwrap();
        for t in trades {
            engine.push(t).unwrap();
        }
        let snap = engine.snapshot(1_000 + 30).unwrap().unwrap();
        assert_eq!(snap.accumulated.buy as i128, buy);
        assert_eq!(snap.accumulated.sell as i128, sell);
        assert_eq!(snap.accumulated.unknown as i128, unknown);
        assert_eq!(snap.accepted, 30);
        assert_eq!(snap.duplicates, 0);
    }

}
