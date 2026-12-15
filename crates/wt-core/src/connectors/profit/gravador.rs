//! Grava o que a ProfitDLL entrega no formato de fita que a mesa lê.
//!
//! - Ao vivo ([`GravadorVivo`]): negócios e leituras completas do livro.
//!   Perdeu negócio ou caiu o market data? A gravação é fechada ali, com o
//!   motivo: o que veio antes está inteiro, e o saldo nunca segue sobre uma
//!   lacuna.
//! - Pregão passado ([`gravar_historico`]): só negócios (a DLL não entrega o
//!   livro do passado). A hora de recepção gravada é a hora do negócio, e a
//!   gravação declara as duas coisas.

use std::io::{Result, Write};

use serde_json::{json, Value};

use super::History;
use crate::events::MarketEvent;
use crate::fita_b3::{AtivoB3, EscritorFita, NegocioB3};
use crate::flow::Trade;
use crate::model::{BookSide, BookSnapshot};

const ORIGEM: &str = "profitdll_tipo";
const AGRESSOR: &str = "oficial: tipo do negócio na ProfitDLL (2 compra, 3 venda)";
/// Negócio mais velho que isto no começo da leitura é resto do pregão que a
/// DLL reenviou, não fluxo ao vivo.
const TOLERANCIA_INICIO_MS: i64 = 60_000;

fn gravar_negocio<W: Write>(f: &mut EscritorFita<W>, ms: i64, t: &Trade) -> Result<()> {
    let qtd = i64::try_from(t.quantity).map_err(std::io::Error::other)?;
    let n = NegocioB3 { hora_ms: t.time_ms, preco_micros: t.price_micros, qtd, agressor: t.aggressor };
    f.negocio_com(ms, &n, ORIGEM, &[
        ("numero_bolsa", json!(t.trade_id)),
        ("compradora", json!(t.buy_agent)),
        ("vendedora", json!(t.sell_agent)),
        ("tipo_negocio", json!(t.trade_type)),
    ])
}

pub struct GravadorVivo<W: Write> {
    fita: EscritorFita<W>,
    livro_ms: i64,
    inicio_ms: i64,
    /// Última leitura do livro ainda não gravada (só a mais nova interessa).
    livro: Option<BookSnapshot>,
    livro_gravado_ms: Option<i64>,
    leiloes: u64,
    suspenso: bool,
    correcoes: u64,
    antes_do_inicio: u64,
    interrompida: Option<String>,
}

impl<W: Write> GravadorVivo<W> {
    pub fn novo(w: W, inicio_ms: i64, livro_ms: i64) -> Self {
        GravadorVivo {
            fita: EscritorFita::novo(w), livro_ms, inicio_ms, livro: None, livro_gravado_ms: None,
            leiloes: 0, suspenso: false, correcoes: 0, antes_do_inicio: 0, interrompida: None,
        }
    }

    /// Grava os eventos de um `pump`. `leiloes` é o contador
    /// `books_in_auction` do conector. Devolve o motivo quando a leitura
    /// precisa parar.
    pub fn passo(&mut self, eventos: &[MarketEvent], leiloes: u64, agora_ms: i64) -> Result<Option<String>> {
        // a fita é lida em ordem de recepção: o relógio gravado nunca recua
        let mut ms = agora_ms.max(self.fita.ultimo_ms.unwrap_or(agora_ms));
        for ev in eventos {
            match ev {
                MarketEvent::Trade(t) if t.time_ms < self.inicio_ms - TOLERANCIA_INICIO_MS => {
                    self.antes_do_inicio += 1;
                }
                MarketEvent::Trade(t) => gravar_negocio(&mut self.fita, ms, t)?,
                MarketEvent::TradeCorrection(t) => {
                    self.correcoes += 1;
                    self.fita.ignorado(ms, "correcao_da_bolsa", json!(t))?;
                }
                MarketEvent::Book { book, .. } => self.livro = Some(book.clone()),
                MarketEvent::FeedGap { reason, .. } => {
                    self.interrompida = Some(reason.clone());
                    return Ok(self.interrompida.clone());
                }
                _ => {}
            }
            ms = ms.max(self.fita.ultimo_ms.unwrap_or(ms));
        }
        if leiloes > self.leiloes {
            self.leiloes = leiloes;
            self.livro = None;
            if !self.suspenso && self.livro_gravado_ms.is_some() {
                self.fita.livro_suspenso(ms, "leilão: o livro só tem preço teórico")?;
            }
            self.suspenso = true;
        }
        if self.livro_gravado_ms.map_or(true, |u| ms - u >= self.livro_ms) {
            if let Some(b) = self.livro.take() {
                let lado = |s: BookSide| -> Vec<(i64, i64)> {
                    b.levels.iter().filter(|l| l.side == s).map(|l| (l.price_micros, l.quantity)).collect()
                };
                let (mut c, mut v) = (lado(BookSide::Bid), lado(BookSide::Ask));
                c.sort_by(|a, b| b.0.cmp(&a.0));
                v.sort_by(|a, b| a.0.cmp(&b.0));
                // mercado fechado devolve livro vazio: não grava
                if !c.is_empty() && !v.is_empty() {
                    self.fita.livro(ms, &c, &v)?;
                    self.livro_gravado_ms = Some(ms);
                    self.suspenso = false;
                }
            }
        }
        Ok(None)
    }

    /// Fecha a fita e devolve a fita e os metadados (`captura.json`).
    pub fn fechar(mut self, agora_ms: i64, ativo: &AtivoB3, fonte: &str) -> Result<(W, Value)> {
        self.fita.fim(agora_ms)?;
        let mut m = self.fita.meta(ativo, fonte, AGRESSOR);
        m["correcoes_nao_aplicadas"] = json!(self.correcoes);
        m["negocios_antes_do_inicio"] = json!(self.antes_do_inicio);
        if let Some(r) = &self.interrompida {
            m["interrompida"] = json!(r);
        }
        Ok((self.fita.into_inner(), m))
    }
}

/// Grava um pregão passado. Recusa (sem gravar) pregão incompleto ou vazio.
pub fn gravar_historico<W: Write>(
    w: W, h: &History, periodo_ms: (i64, i64), ativo: &AtivoB3, fonte: &str,
) -> std::result::Result<(W, Value), String> {
    if !h.done {
        return Err("a ProfitDLL não terminou de enviar o pregão; nada foi gravado".into());
    }
    if h.lost > 0 || h.invalid > 0 {
        return Err(format!("pregão incompleto: {} negócios perdidos e {} ilegíveis; nada foi gravado",
                           h.lost, h.invalid));
    }
    let dentro: Vec<&Trade> =
        h.trades.iter().filter(|t| t.time_ms >= periodo_ms.0 && t.time_ms <= periodo_ms.1).collect();
    let Some(ultimo) = dentro.last() else {
        return Err("nenhum negócio nesse dia e horário (feriado, fim de semana ou fora do \
                    alcance do histórico)".into());
    };
    let mut f = EscritorFita::novo(w);
    let io = |e: std::io::Error| format!("escrita da fita: {e}");
    for t in &dentro {
        gravar_negocio(&mut f, t.time_ms, t).map_err(io)?;
    }
    f.fim(ultimo.time_ms).map_err(io)?;
    let mut m = f.meta(ativo, fonte, AGRESSOR);
    m["livro"] = json!("ausente");
    m["horario_recepcao"] = json!("hora do negócio na bolsa");
    m["correcoes_aplicadas"] = json!(h.corrections);
    m["fora_do_periodo"] = json!(h.trades.len() - dentro.len());
    m["nota"] = json!("pregão passado: só negócios, sem livro; agressor só da fonte oficial, nunca deduzido");
    Ok((f.into_inner(), m))
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::connectors::profit::simulada::DllSimulada;
    use crate::connectors::profit::{ProfitConfig, ProfitConnector, ProfitSymbol};
    use crate::fita_b3::ativo_b3_conhecido;
    use crate::fita_mesa::validar_sessao;
    use crate::flow::{Aggressor, Stream};
    use crate::model::BookLevel;

    fn conector(t: &str) -> ProfitConnector<DllSimulada> {
        let (dll, src) = DllSimulada::start(t, 7, 1 << 14).unwrap();
        let cfg = ProfitConfig {
            symbols: vec![ProfitSymbol { ticker: t.into(), exchange: "F".into(), value_per_point: 0.2 }],
            ..ProfitConfig::default()
        };
        ProfitConnector::new(dll, src, cfg, None)
    }

    fn linhas(v: &[u8]) -> Vec<Value> {
        std::str::from_utf8(v).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn baixar(c: &ProfitConnector<DllSimulada>) -> History {
        c.request_history("WINSIM", "F", "14/12/2026 09:00:00", "14/12/2026 09:05:00").unwrap();
        for _ in 0..2000 {
            c.pump();
            if c.history_len().1 {
                return c.take_history().unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("histórico não terminou");
    }

    // 14/12/2026 09:00 e 09:05 em Brasília
    const PERIODO: (i64, i64) = (1_797_249_600_000, 1_797_249_900_000);

    #[test]
    fn pregao_passado_vira_sessao_valida_com_saldo_conferido() {
        let h = baixar(&conector("WINSIM"));
        let win = ativo_b3_conhecido("WINSIM").unwrap();
        let (w, meta) = gravar_historico(Vec::new(), &h, PERIODO, &win, "SIMULADA").unwrap();
        let fita = linhas(&w);
        assert_eq!(validar_sessao(&fita, &meta), Vec::<String>::new());
        // recontagem independente, direto do texto da fita
        let (mut fita_saldo, mut n) = (0i64, 0);
        for l in fita.iter().filter(|l| l["tipo"] == "trade") {
            let q: i64 = l["raw"]["q"].as_str().unwrap().parse().unwrap();
            n += 1;
            match l["raw"]["m"].as_bool() {
                Some(false) => fita_saldo += q,
                Some(true) => fita_saldo -= q,
                None => {}
            }
            assert_eq!(l["received_local_ms"], l["raw"]["T"]);
            assert!(l["compradora"].is_u64() && l["vendedora"].is_u64());
        }
        let saldo: i64 = h.trades.iter().map(|t| match t.aggressor {
            Aggressor::Buy => t.quantity as i64,
            Aggressor::Sell => -(t.quantity as i64),
            Aggressor::Unknown => 0,
        }).sum();
        assert_eq!((fita_saldo, n), (saldo, h.trades.len()));
        assert!(n > 1000);
        // o mesmo pedido devolve o mesmo pregão
        let (w2, _) = gravar_historico(Vec::new(), &baixar(&conector("WINSIM")), PERIODO, &win, "SIMULADA").unwrap();
        assert_eq!(w, w2);
    }

    #[test]
    fn pregao_incompleto_ou_vazio_nao_grava() {
        let win = ativo_b3_conhecido("WINSIM").unwrap();
        let g = |h: &History| gravar_historico(Vec::new(), h, PERIODO, &win, "x").unwrap_err();
        assert!(g(&History::default()).contains("não terminou"));
        assert!(g(&History { done: true, lost: 1, ..Default::default() }).contains("incompleto"));
        assert!(g(&History { done: true, ..Default::default() }).contains("nenhum negócio"));
    }

    #[test]
    fn simulacao_recusa_contrato_real_e_ordem() {
        assert!(DllSimulada::start("WINZ26", 1, 8).is_err());
        use crate::connectors::profit::api::{ProfitApi, SendArgs};
        let (d, _s) = DllSimulada::start("WDOSIM", 1, 8).unwrap();
        let a = SendArgs { ticker: "WDOSIM".into(), exchange: "F".into(), side: 1, order_type: 1,
                           price: -1.0, stop_price: -1.0, quantity: 1 };
        assert!(d.send_order(&a) < 0);
    }

    fn negocio(seq: u64, time_ms: i64, lado: Aggressor) -> MarketEvent {
        MarketEvent::Trade(Trade {
            stream: Stream { symbol: "WINSIM".into(), source: "profitdll".into(), session: "s".into() },
            trade_id: (seq * 10).to_string(), seq, time_ms, received_ms: time_ms,
            price_micros: 163_700_000_000, quantity: 2, aggressor: lado,
            buy_agent: Some(3), sell_agent: Some(72), trade_type: Some(2),
        })
    }

    fn livro() -> MarketEvent {
        let n = |p: i64, side| BookLevel { price_micros: p * 1_000_000, quantity: 9, side };
        MarketEvent::Book { symbol: "WINSIM".into(), book: BookSnapshot {
            symbol: "WINSIM".into(), depth: Some(1),
            levels: vec![n(163_700, BookSide::Bid), n(163_705, BookSide::Ask)] } }
    }

    #[test]
    fn lacuna_fecha_a_fita_no_ponto_e_o_que_veio_antes_vale() {
        let win = ativo_b3_conhecido("WINSIM").unwrap();
        let t0 = 1_000_000;
        let mut g = GravadorVivo::novo(Vec::new(), t0, 250);
        assert_eq!(g.passo(&[livro(), negocio(1, t0, Aggressor::Buy)], 0, t0).unwrap(), None);
        // relógio recuou: a fita não recua
        g.passo(&[negocio(2, t0, Aggressor::Sell)], 0, t0 - 500).unwrap();
        // negócio velho reenviado pela DLL fica fora
        g.passo(&[negocio(3, t0 - 3_600_000, Aggressor::Buy)], 0, t0 + 10).unwrap();
        let lacuna = MarketEvent::FeedGap { source: "profitdll".into(), symbol: None, reason: "fila cheia".into() };
        let r = g.passo(&[lacuna, negocio(4, t0 + 20, Aggressor::Buy)], 0, t0 + 20).unwrap();
        assert_eq!(r.as_deref(), Some("fila cheia"));
        let (w, meta) = g.fechar(t0 + 30, &win, "x").unwrap();
        let fita = linhas(&w);
        assert_eq!(validar_sessao(&fita, &meta), Vec::<String>::new());
        assert_eq!((&meta["trades"], &meta["negocios_antes_do_inicio"]), (&json!(2), &json!(1)));
        assert_eq!(meta["interrompida"], "fila cheia");
        let horas: Vec<i64> = fita.iter().map(|l| l["received_local_ms"].as_i64().unwrap()).collect();
        assert!(horas.windows(2).all(|h| h[0] <= h[1]), "{horas:?}");
    }

    #[test]
    fn leilao_suspende_o_livro_uma_vez_ate_a_proxima_leitura() {
        let win = ativo_b3_conhecido("WINSIM").unwrap();
        let mut g = GravadorVivo::novo(Vec::new(), 0, 250);
        g.passo(&[livro()], 0, 1000).unwrap();
        g.passo(&[livro()], 0, 1100).unwrap(); // antes de 250 ms: espera
        g.passo(&[], 1, 1200).unwrap();
        g.passo(&[], 2, 1500).unwrap();
        g.passo(&[livro()], 2, 1600).unwrap();
        let (w, _) = g.fechar(1700, &win, "x").unwrap();
        let tipos: Vec<String> = linhas(&w).iter().map(|l| l["tipo"].as_str().unwrap().into()).collect();
        assert_eq!(tipos, ["snapshot", "decisao", "snapshot", "fim_coleta"]);
    }
}
