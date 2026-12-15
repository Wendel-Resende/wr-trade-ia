//! Fita da B3 para a mesa (r35): negócios com agressor OFICIAL e livro.
//!
//! A mesa lê um formato só de fita (o da captura da Binance). Este módulo
//! escreve a gravação de um contrato da B3 (WIN, WDO) no mesmo formato:
//!
//! - cada leitura do livro vira um `snapshot` completo (a fonte entrega o
//!   livro inteiro, não diferenças), com `last_update_id` crescente;
//! - cada negócio vira um `trade` com preço, quantidade em contratos e o
//!   agressor como a fonte informou. Agressor desconhecido fica sem o campo
//!   `m`: entra no volume e fica fora do saldo.
//!
//! O agressor vem só da fonte oficial: as flags do tick no MT5
//! (`TICK_FLAG_BUY` / `TICK_FLAG_SELL`) ou o tipo do negócio na ProfitDLL.
//! Nunca é deduzido de bid/ask, de vela ou de variação de preço.

use std::io::Write;

use serde_json::{json, Value};

use crate::flow::Aggressor;

/// Flags do tick no MT5 (`MqlTick.flags`).
pub const TICK_FLAG_LAST: u64 = 8;
pub const TICK_FLAG_BUY: u64 = 32;
pub const TICK_FLAG_SELL: u64 = 64;

/// Um negócio da B3 já lido da fonte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NegocioB3 {
    /// Hora do negócio na fonte (UTC, ms).
    pub hora_ms: i64,
    pub preco_micros: i64,
    /// Quantidade em contratos.
    pub qtd: i64,
    pub agressor: Aggressor,
}

/// Agressor pelas flags do MT5: só compra ou só venda é oficial; as duas
/// juntas (leilão, cruzamento) ou nenhuma é desconhecido.
pub fn agressor_de_flags(flags: u64) -> Aggressor {
    let c = flags & TICK_FLAG_BUY != 0;
    let v = flags & TICK_FLAG_SELL != 0;
    match (c, v) {
        (true, false) => Aggressor::Buy,
        (false, true) => Aggressor::Sell,
        _ => Aggressor::Unknown,
    }
}

/// Lê um tick do MT5 (`time_ms`, `last`, `volume` ou `volume_real`,
/// `flags`). `Ok(None)` para tick que não é negócio (só mudou bid/ask).
/// Erro quando o tick não traz `flags`: sem elas não dá para separar
/// negócio de cotação nem ler o agressor oficial.
pub fn negocio_de_tick_mt5(t: &Value, hora_ms: i64) -> Result<Option<NegocioB3>, String> {
    let flags = t.get("flags").and_then(Value::as_u64).ok_or_else(|| {
        "o tick do MT5 veio sem flags: sem elas não dá para separar negócio de \
         cotação nem ler o agressor oficial".to_string()
    })?;
    if flags & TICK_FLAG_LAST == 0 {
        return Ok(None);
    }
    let preco = t.get("last").and_then(Value::as_f64).filter(|p| *p > 0.0)
        .ok_or_else(|| "negócio do MT5 sem preço (last)".to_string())?;
    let qtd = t.get("volume_real").and_then(Value::as_f64)
        .or_else(|| t.get("volume").and_then(Value::as_f64))
        .unwrap_or(0.0);
    if qtd <= 0.0 || qtd.fract() != 0.0 {
        return Err(format!("negócio do MT5 com quantidade inválida: {qtd}"));
    }
    Ok(Some(NegocioB3 {
        hora_ms,
        preco_micros: crate::model::to_micros(preco),
        qtd: qtd as i64,
        agressor: agressor_de_flags(flags),
    }))
}

/// Ticks já gravados: a próxima consulta começa no segundo do último tick
/// (a fonte só aceita segundos), então os ticks repetidos daquele instante
/// são pulados pela contagem. A fonte devolve em ordem de hora.
#[derive(Debug, Default, Clone)]
pub struct Dedup {
    ultimo_ms: Option<i64>,
    no_ultimo: usize,
}

impl Dedup {
    /// Recebe as horas da consulta (em ordem) e devolve os índices novos.
    pub fn novos(&mut self, horas: &[i64]) -> Vec<usize> {
        let mut out = Vec::new();
        let mut pular = self.no_ultimo;
        for (i, &h) in horas.iter().enumerate() {
            match self.ultimo_ms {
                Some(u) if h < u => continue,
                Some(u) if h == u && pular > 0 => {
                    pular -= 1;
                    continue;
                }
                _ => {}
            }
            if Some(h) == self.ultimo_ms {
                self.no_ultimo += 1;
            } else {
                self.ultimo_ms = Some(h);
                self.no_ultimo = 1;
            }
            out.push(i);
        }
        out
    }

    /// Início da próxima consulta (ms do último tick, ou None no começo).
    pub fn desde_ms(&self) -> Option<i64> {
        self.ultimo_ms
    }
}

/// Preço em texto decimal (como a fita da Binance grava).
pub fn preco_txt(micros: i64) -> String {
    let neg = micros < 0;
    let a = micros.unsigned_abs();
    let s = format!("{}.{:06}", a / 1_000_000, a % 1_000_000);
    if neg { format!("-{s}") } else { s }
}

/// Escreve a fita da B3 no formato da mesa e conta o que gravou.
pub struct EscritorFita<W: Write> {
    w: W,
    seq_livro: u64,
    seq_negocio: u64,
    pub snapshots: u64,
    pub negocios: u64,
    pub agressor_desconhecido: u64,
    pub inicio_ms: Option<i64>,
    pub ultimo_ms: Option<i64>,
    pub fim_ms: Option<i64>,
}

impl<W: Write> EscritorFita<W> {
    pub fn novo(w: W) -> Self {
        EscritorFita { w, seq_livro: 0, seq_negocio: 0, snapshots: 0, negocios: 0,
                       agressor_desconhecido: 0, inicio_ms: None, ultimo_ms: None, fim_ms: None }
    }

    fn aberta(&self) -> std::io::Result<()> {
        if self.fim_ms.is_some() {
            return Err(std::io::Error::other("fita já encerrada"));
        }
        Ok(())
    }

    fn linha(&mut self, v: &Value, ms: i64) -> std::io::Result<()> {
        self.aberta()?;
        self.inicio_ms.get_or_insert(ms);
        self.ultimo_ms = Some(self.ultimo_ms.map_or(ms, |u| u.max(ms)));
        writeln!(self.w, "{v}")?;
        self.w.flush()
    }

    /// Livro inteiro como a fonte entregou: (preço, contratos) por lado,
    /// melhor preço primeiro.
    pub fn livro(&mut self, recebido_ms: i64, bids: &[(i64, i64)], asks: &[(i64, i64)])
        -> std::io::Result<()> {
        self.aberta()?;
        self.seq_livro += 1;
        let lado = |l: &[(i64, i64)]| -> Vec<Value> {
            l.iter().filter(|(_, q)| *q > 0)
                .map(|(p, q)| json!([preco_txt(*p), q.to_string()])).collect()
        };
        let v = json!({
            "tipo": "snapshot", "received_local_ms": recebido_ms,
            "last_update_id": self.seq_livro, "bids": lado(bids), "asks": lado(asks),
            "fonte": "livro completo da B3",
        });
        self.snapshots += 1;
        self.linha(&v, recebido_ms)
    }

    pub fn negocio(&mut self, recebido_ms: i64, n: &NegocioB3, origem: &str)
        -> std::io::Result<()> {
        self.negocio_com(recebido_ms, n, origem, &[])
    }

    /// Negócio com campos a mais da fonte (corretoras, tipo, número da bolsa).
    pub fn negocio_com(&mut self, recebido_ms: i64, n: &NegocioB3, origem: &str,
                       extras: &[(&str, Value)]) -> std::io::Result<()> {
        self.aberta()?;
        self.seq_negocio += 1;
        let mut raw = json!({
            "e": "trade", "t": self.seq_negocio, "T": n.hora_ms,
            "p": preco_txt(n.preco_micros), "q": n.qtd.to_string(),
            "agressor_fonte": origem,
        });
        // m = comprador é o passivo, isto é, venda agressora
        match n.agressor {
            Aggressor::Buy => raw["m"] = json!(false),
            Aggressor::Sell => raw["m"] = json!(true),
            Aggressor::Unknown => self.agressor_desconhecido += 1,
        }
        let mut v = json!({"tipo": "trade", "received_local_ms": recebido_ms, "raw": raw});
        for (k, x) in extras {
            v[*k] = x.clone();
        }
        self.negocios += 1;
        self.linha(&v, recebido_ms)
    }

    /// Livro deixou de valer (leilão: só há preço teórico). A mesa descarta o
    /// livro até a próxima leitura completa.
    pub fn livro_suspenso(&mut self, ms: i64, motivo: &str) -> std::io::Result<()> {
        let v = json!({"tipo": "decisao", "decisao": "gap_detectado",
                       "received_local_ms": ms, "em_ms": ms, "motivo": motivo});
        self.linha(&v, ms)
    }

    /// Evento guardado só para conferência: não entra em volume nem saldo.
    pub fn ignorado(&mut self, ms: i64, motivo: &str, detalhe: Value) -> std::io::Result<()> {
        let v = json!({"tipo": "ignorado", "received_local_ms": ms,
                       "motivo": motivo, "detalhe": detalhe});
        self.linha(&v, ms)
    }

    /// Fecha a fita (última linha) e devolve a hora do fim.
    pub fn fim(&mut self, ms: i64) -> std::io::Result<i64> {
        let ms = self.ultimo_ms.map_or(ms, |u| u.max(ms));
        let v = json!({"tipo": "fim_coleta", "received_local_ms": ms});
        self.linha(&v, ms)?;
        self.fim_ms = Some(ms);
        Ok(ms)
    }

    /// Metadados (`captura.json`) que a mesa exige, com o ativo da B3.
    pub fn meta(&self, ativo: &AtivoB3, fonte: &str, agressor: &str) -> Value {
        let ini = self.inicio_ms.unwrap_or(0);
        let fim = self.fim_ms.unwrap_or(ini);
        json!({
            "simbolo": ativo.simbolo, "tick": ativo.tick, "base": "contratos",
            "cotacao": "pontos", "valor_ponto": ativo.valor_ponto,
            "moeda_resultado": "BRL", "mercado": "b3",
            "fonte_dados": fonte, "agressor": agressor, "autenticacao": "local",
            "inicio_ms": ini, "fim_coleta_ms": fim, "duracao_ms": fim - ini,
            "mensagens": self.snapshots + self.negocios, "depths": 0,
            "trades": self.negocios, "snapshots": self.snapshots,
            "negocios_agressor_desconhecido": self.agressor_desconhecido,
            "nota": "livro gravado como leituras completas (sem diferenças); \
                     agressor só da fonte oficial, nunca deduzido",
        })
    }

    pub fn into_inner(self) -> W {
        self.w
    }
}

/// Contrato da B3: símbolo, passo e valor do ponto (em texto decimal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtivoB3 {
    pub simbolo: String,
    pub tick: String,
    pub valor_ponto: String,
}

/// Passo e valor do ponto conhecidos dos minicontratos (o resto precisa vir
/// da fonte: nunca se chuta). WIN: 5 pontos, R$ 0,20 por ponto. WDO: 0,5
/// ponto, R$ 10 por ponto.
pub fn ativo_b3_conhecido(simbolo: &str) -> Option<AtivoB3> {
    let s = simbolo.trim().to_ascii_uppercase();
    let (tick, vp) = if s.starts_with("WIN") {
        ("5", "0.2")
    } else if s.starts_with("WDO") {
        ("0.5", "10")
    } else {
        return None;
    };
    Some(AtivoB3 { simbolo: s, tick: tick.into(), valor_ponto: vp.into() })
}

/// Ativo pela informação do símbolo no MT5 (`trade_tick_size`,
/// `trade_tick_value`): valor do ponto = valor do passo / passo.
pub fn ativo_b3_de_info(simbolo: &str, info: &Value) -> Option<AtivoB3> {
    let tick = info.get("trade_tick_size").or_else(|| info.get("tick_size"))
        .and_then(Value::as_f64).filter(|t| *t > 0.0)?;
    let valor_passo = info.get("trade_tick_value").or_else(|| info.get("tick_value"))
        .and_then(Value::as_f64).filter(|t| *t > 0.0)?;
    let fmt = |x: f64| {
        let s = format!("{x:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    Some(AtivoB3 { simbolo: simbolo.trim().to_ascii_uppercase(), tick: fmt(tick),
                   valor_ponto: fmt(valor_passo / tick) })
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn agressor_so_pelas_flags() {
        assert_eq!(agressor_de_flags(TICK_FLAG_LAST | TICK_FLAG_BUY), Aggressor::Buy);
        assert_eq!(agressor_de_flags(TICK_FLAG_LAST | TICK_FLAG_SELL), Aggressor::Sell);
        assert_eq!(agressor_de_flags(TICK_FLAG_LAST | TICK_FLAG_BUY | TICK_FLAG_SELL),
                   Aggressor::Unknown);
        assert_eq!(agressor_de_flags(TICK_FLAG_LAST), Aggressor::Unknown);
    }

    #[test]
    fn tick_do_mt5_vira_negocio_ou_nada() {
        let t = json!({"time_ms": "x", "bid": 5430.0, "ask": 5430.5, "last": 5430.5,
                       "volume": 3, "flags": 8 | 32 | 16});
        let n = negocio_de_tick_mt5(&t, 1000).unwrap().unwrap();
        assert_eq!(n, NegocioB3 { hora_ms: 1000, preco_micros: 5_430_500_000, qtd: 3,
                                  agressor: Aggressor::Buy });
        // só cotação: não é negócio, mesmo com last e volume do anterior
        let q = json!({"bid": 5430.0, "ask": 5430.5, "last": 5430.5, "volume": 3, "flags": 6});
        assert_eq!(negocio_de_tick_mt5(&q, 1000).unwrap(), None);
        // sem flags: erro (nunca adivinha)
        let s = json!({"last": 5430.5, "volume": 3});
        assert!(negocio_de_tick_mt5(&s, 1000).unwrap_err().contains("sem flags"));
        // volume_real tem preferência; fração é inválida
        let r = json!({"last": 5430.5, "volume": 0, "volume_real": 2.5, "flags": 8});
        assert!(negocio_de_tick_mt5(&r, 1000).is_err());
    }

    #[test]
    fn consultas_sobrepostas_nao_repetem_ticks() {
        let mut d = Dedup::default();
        assert_eq!(d.novos(&[1000, 1000, 1500]), vec![0, 1, 2]);
        // a consulta seguinte começa no segundo de 1500 e repete o 1500
        assert_eq!(d.novos(&[1000, 1500, 1500, 1800]), vec![2, 3]);
        assert_eq!(d.desde_ms(), Some(1800));
        assert_eq!(d.novos(&[1800]), Vec::<usize>::new());
        assert_eq!(d.novos(&[1800, 1800, 1800]), vec![1, 2]);
    }

    #[test]
    fn fita_no_formato_da_mesa() {
        let mut e = EscritorFita::novo(Vec::new());
        e.livro(1000, &[(5_430_000_000, 10), (5_429_500_000, 0)], &[(5_430_500_000, 7)]).unwrap();
        e.negocio(1100, &NegocioB3 { hora_ms: 1090, preco_micros: 5_430_500_000, qtd: 2,
                                     agressor: Aggressor::Buy }, "mt5_flags").unwrap();
        e.negocio(1200, &NegocioB3 { hora_ms: 1190, preco_micros: 5_430_000_000, qtd: 1,
                                     agressor: Aggressor::Unknown }, "mt5_flags").unwrap();
        e.fim(1300).unwrap();
        assert!(e.negocio(1400, &NegocioB3 { hora_ms: 0, preco_micros: 1, qtd: 1,
                                             agressor: Aggressor::Buy }, "x").is_err());
        let wdo = ativo_b3_conhecido("wdof27").unwrap();
        let m = e.meta(&wdo, "MT5", "oficial");
        assert_eq!(m["trades"], 2);
        assert_eq!(m["negocios_agressor_desconhecido"], 1);
        assert_eq!(m["fim_coleta_ms"], 1300);
        let texto = String::from_utf8(e.into_inner()).unwrap();
        let linhas: Vec<Value> = texto.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(linhas[0]["bids"], json!([["5430.000000", "10"]]));
        assert_eq!(linhas[1]["raw"]["m"], false);
        assert!(linhas[2]["raw"].get("m").is_none());
        assert_eq!(linhas[3]["tipo"], "fim_coleta");
        let a = crate::ativo::Ativo::da_meta(&m).unwrap();
        assert_eq!(a.tick_micros, 500_000);
        assert_eq!(a.valor_ponto_micros, 10_000_000);
        assert!(a.eh_b3());
        assert_eq!(a.moeda_resultado, "BRL");
    }

    #[test]
    fn ativo_pela_info_do_mt5() {
        let a = ativo_b3_de_info("WINZ26", &json!({"trade_tick_size": 5.0, "trade_tick_value": 1.0}))
            .unwrap();
        assert_eq!(a, AtivoB3 { simbolo: "WINZ26".into(), tick: "5".into(), valor_ponto: "0.2".into() });
        assert!(ativo_b3_de_info("X", &json!({"trade_tick_size": 0.0})).is_none());
        assert_eq!(ativo_b3_conhecido("PETR4"), None);
        assert_eq!(ativo_b3_conhecido("WINZ26").unwrap().tick, "5");
    }
}
