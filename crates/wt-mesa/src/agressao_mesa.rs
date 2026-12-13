//! Leitura de agressão na mesa (r21).
//!
//! O mesmo `wt_core::agressao::Leitor` usado no teste com a fita da Binance,
//! alimentado pelos negócios que a mesa já processou (replay e ao vivo pelo
//! mesmo caminho). Só leitura: nada aqui envia ordem, abre conta ou dá sinal
//! de entrada. Absorção é hipótese; movimento passado não é previsão.
//!
//! Relógio: hora da bolsa. `time_ms` = `T` do negócio, `received_ms` = `E`
//! (como o normalizador da Binance em `wt_core`). O instante da leitura é o
//! maior `E` já processado (negócio ou livro), então a leitura fica “parada”
//! quando os negócios param e o livro continua andando.
//!
//! Lacuna na sequência, negócio acima de 42,9 BTC (limite u32 em satoshi) ou
//! ordem regressiva: o motor trava por regra. A mesa então começa um trecho
//! novo a partir do negócio seguinte e mostra quantas vezes isso aconteceu;
//! nada da leitura anterior atravessa a lacuna.

use std::collections::VecDeque;

use serde_json::{json, Value};
use wt_core::agressao::{Desfecho, Estado, Leitor, Motivo, Params, PorLado, Rajada, Tamanho, Tipo};
use wt_core::flow::{Aggressor, Fault, Outcome, Reading, Rules, Stream, Trade};

/// 0,01 USDT em micros.
pub const TICK_BTCUSDT: i64 = 10_000;
/// Rajadas resolvidas guardadas para a fita de rajadas da tela.
const ULTIMAS: usize = 60;
/// Motivos de recomeço guardados (os mais recentes).
const MOTIVOS: usize = 5;

/// O que a mesa sabe de um negócio, já com agressor oficial (`m`).
pub struct NegocioMesa {
    pub t: i64,
    pub preco_micros: i64,
    pub qtd_sats: u64,
    pub agressor: &'static str,
    /// `T` da Binance (hora da execução).
    pub hora_negocio_ms: Option<i64>,
    /// `E` da Binance (hora do evento).
    pub e_ms: Option<i64>,
    pub recep_ms: i64,
}

#[derive(Default, Clone, Copy)]
struct Conta {
    rajadas: u64,
    volume: u64,
}

#[derive(Default)]
struct Contagem {
    // [compra, venda]
    iniciativa: [Conta; 2],
    absorvida: [Conta; 2],
    varredura: [Conta; 2],
    comum: [Conta; 2],
    sem_referencia: [Conta; 2],
}

impl Contagem {
    fn somar(&mut self, r: &Rajada) {
        let lado = match r.lado {
            Aggressor::Buy => 0,
            Aggressor::Sell => 1,
            Aggressor::Unknown => return,
        };
        let alvo = match r.tipo {
            Some(Tipo::Iniciativa) => &mut self.iniciativa,
            Some(Tipo::Absorvida) => &mut self.absorvida,
            Some(Tipo::Varredura) => &mut self.varredura,
            Some(Tipo::Comum) => &mut self.comum,
            Some(Tipo::SemReferencia) | None => &mut self.sem_referencia,
        };
        alvo[lado].rajadas += 1;
        alvo[lado].volume += r.quantidade;
    }
}

pub struct LeituraMesa {
    stream: Stream,
    rules: Rules,
    params: Params,
    leitor: Option<Leitor>,
    /// Trecho atual (1 = sessão inteira sem recomeço).
    trecho: u32,
    inicio_trecho_t: Option<i64>,
    motivos: VecDeque<String>,
    relogio_ms: Option<i64>,
    ultimas: VecDeque<Rajada>,
    contagem: Contagem,
    negocios: u64,
    falha_config: Option<String>,
}

impl LeituraMesa {
    pub fn nova(simbolo: &str, sessao: &str) -> Self {
        let stream = Stream {
            symbol: simbolo.to_string(),
            source: "binance-spot-mesa".into(),
            session: sessao.to_string(),
        };
        let rules = Rules::demo(TICK_BTCUSDT);
        let params = Params::btc_spot();
        let (leitor, falha_config) = match Leitor::new(stream.clone(), rules, params) {
            Ok(l) => (Some(l), None),
            Err(f) => (None, Some(f.to_string())),
        };
        Self {
            stream,
            rules,
            params,
            leitor,
            trecho: 1,
            inicio_trecho_t: None,
            motivos: VecDeque::new(),
            relogio_ms: None,
            ultimas: VecDeque::new(),
            contagem: Contagem::default(),
            negocios: 0,
            falha_config,
        }
    }

    /// Hora da bolsa (`E`) de qualquer linha processada (negócio ou livro).
    pub fn relogio(&mut self, e_ms: i64) {
        self.relogio_ms = Some(self.relogio_ms.map_or(e_ms, |a| a.max(e_ms)));
    }

    fn recomecar(&mut self, motivo: String, a_partir_t: i64) {
        self.trecho += 1;
        self.inicio_trecho_t = Some(a_partir_t);
        if self.motivos.len() == MOTIVOS {
            self.motivos.pop_front();
        }
        self.motivos.push_back(motivo);
        self.negocios = 0;
        // as rajadas já resolvidas continuam na fita (fatos do trecho
        // anterior); o leitor e as janelas começam do zero
        self.leitor = Leitor::new(self.stream.clone(), self.rules, self.params).ok();
    }

    /// Um negócio contado (reenvio exato fica de fora, como no saldo).
    pub fn registrar(&mut self, n: &NegocioMesa) {
        if self.falha_config.is_some() {
            return;
        }
        let time_ms = n.hora_negocio_ms.or(n.e_ms).unwrap_or(n.recep_ms);
        let received_ms = n.e_ms.unwrap_or(time_ms).max(time_ms);
        self.relogio(received_ms);
        let Ok(quantidade) = u32::try_from(n.qtd_sats) else {
            self.recomecar(
                format!(
                    "negócio t={} acima do limite de 42,9 BTC; leitura recomeçou depois dele",
                    n.t
                ),
                n.t + 1,
            );
            return;
        };
        let aggressor = match n.agressor {
            "buy" => Aggressor::Buy,
            "sell" => Aggressor::Sell,
            _ => Aggressor::Unknown,
        };
        let trade = Trade {
            stream: self.stream.clone(),
            trade_id: n.t.to_string(),
            seq: u64::try_from(n.t).unwrap_or(0),
            time_ms,
            received_ms,
            price_micros: n.preco_micros,
            quantity: quantidade,
            aggressor,
            buy_agent: None,
            sell_agent: None,
            trade_type: None,
        };
        if self.inicio_trecho_t.is_none() {
            self.inicio_trecho_t = Some(n.t);
        }
        let resultado = match self.leitor.as_mut() {
            Some(l) => l.push(trade.clone()),
            None => Err(Fault::Config),
        };
        match resultado {
            Ok(Outcome::Accepted) => self.negocios += 1,
            Ok(Outcome::Duplicate) => {}
            Err(f) => {
                let motivo = match f {
                    Fault::Gap => format!("lacuna antes do negócio t={}", n.t),
                    Fault::Order => format!("hora ou sequência regressiva no negócio t={}", n.t),
                    Fault::Invalid => format!("negócio t={} inválido para o motor", n.t),
                    outra => format!("negócio t={}: {outra}", n.t),
                };
                self.recomecar(motivo, n.t);
                if let Some(l) = self.leitor.as_mut() {
                    match l.push(trade) {
                        Ok(Outcome::Accepted) => self.negocios += 1,
                        Ok(Outcome::Duplicate) => {}
                        Err(_) => {
                            // nem sozinho o negócio passa: trecho novo
                            // começa no seguinte
                            self.leitor =
                                Leitor::new(self.stream.clone(), self.rules, self.params).ok();
                            self.inicio_trecho_t = Some(n.t + 1);
                            self.negocios = 0;
                        }
                    }
                }
            }
        }
        if let Some(l) = self.leitor.as_mut() {
            for r in l.drain_resolved() {
                self.contagem.somar(&r);
                if self.ultimas.len() == ULTIMAS {
                    self.ultimas.pop_front();
                }
                self.ultimas.push_back(r);
            }
        }
    }

    /// Bloco `agressao` do estado da mesa. `max_rajadas` limita a fita.
    pub fn json(&self, max_rajadas: usize) -> Value {
        let cab = json!({
            "fonte_horario": "bolsa (T do negócio, E do evento)",
            "trecho": self.trecho,
            "inicio_trecho_t": self.inicio_trecho_t,
            "recomecos": self.motivos.iter().collect::<Vec<_>>(),
            "negocios_no_trecho": self.negocios,
            "params": self.params,
            "aviso": "leitura descritiva do fluxo; absorção é hipótese; \
                      não é previsão nem recomendação",
        });
        let mut out = cab;
        if let Some(e) = &self.falha_config {
            out["estado"] = json!("falha_config");
            out["falha"] = json!(e);
            return out;
        }
        out["contagem"] = json!({
            "iniciativa": lados(&self.contagem.iniciativa),
            "absorvida": lados(&self.contagem.absorvida),
            "varredura": lados(&self.contagem.varredura),
            "comum": lados(&self.contagem.comum),
            "sem_referencia": lados(&self.contagem.sem_referencia),
        });
        out["rajadas"] = json!(self
            .ultimas
            .iter()
            .rev()
            .filter(|r| !matches!(r.tipo, Some(Tipo::Comum) | Some(Tipo::SemReferencia)))
            .take(max_rajadas)
            .map(rajada_json)
            .collect::<Vec<_>>());
        let (Some(l), Some(agora)) = (self.leitor.as_ref(), self.relogio_ms) else {
            out["estado"] = json!("sem_negocios");
            return out;
        };
        match l.snapshot(agora) {
            Ok(None) => {
                out["estado"] = json!("sem_negocios");
            }
            Err(f) => {
                out["estado"] = json!("falha");
                out["falha"] = json!(f.to_string());
            }
            Ok(Some(leitura)) => {
                out["estado"] = json!("ok");
                out["as_of_ms"] = json!(leitura.fluxo.as_of_ms);
                out["ultimo_negocio_ms"] = json!(leitura.fluxo.last_trade_ms);
                out["saldo_trecho_sats"] = json!(leitura.fluxo.cumulative_delta);
                out["tendencia"] = json!({
                    "estado": estado_txt(leitura.tendencia.estado),
                    "motivo": leitura.tendencia.motivo.map(motivo_txt),
                    "confirmada": leitura.tendencia.confirmada,
                    "rotulo": rotulo_tendencia(leitura.tendencia.estado,
                                               leitura.tendencia.motivo,
                                               leitura.tendencia.confirmada),
                });
                out["janelas"] = json!(leitura
                    .janelas
                    .iter()
                    .map(|j| json!({
                        "duracao_s": j.duration_ms / 1000,
                        "pontuacao": j.pontuacao,
                        "estado": estado_txt(j.estado),
                        "motivo": j.motivo.map(motivo_txt),
                        "fluxo": leitura_txt(j.reading),
                        "saldo_sats": j.delta,
                        "saldo_anterior_sats": j.previous_delta,
                        "intensificando": j.intensificando,
                        "deslocamento_passos": j.move_ticks,
                        "rajadas": por_lado(&j.rajadas),
                        "grandes": por_lado(&j.grandes),
                        "iniciativas": por_lado(&j.iniciativas),
                        "absorvidas": por_lado(&j.absorvidas),
                        "varreduras": por_lado(&j.varreduras),
                        "pendentes": j.pendentes,
                    }))
                    .collect::<Vec<_>>());
                out["rajada_aberta"] = json!(leitura.rajada_aberta.map(rajada_json));
                out["rajadas_pendentes"] = json!(leitura.rajadas_pendentes);
                out["rajadas_fechadas"] = json!(leitura.rajadas_fechadas);
            }
        }
        out
    }
}

fn lados(c: &[Conta; 2]) -> Value {
    json!({
        "compra": { "rajadas": c[0].rajadas, "volume_sats": c[0].volume },
        "venda": { "rajadas": c[1].rajadas, "volume_sats": c[1].volume },
    })
}

fn por_lado(p: &PorLado) -> Value {
    json!({ "compra_sats": p.compra, "venda_sats": p.venda, "saldo_sats": p.saldo() })
}

fn rajada_json(r: &Rajada) -> Value {
    json!({
        "primeiro_t": r.primeiro_seq,
        "ultimo_t": r.ultimo_seq,
        "hora_ms": r.time_ms,
        "lado": match r.lado { Aggressor::Buy => "compra", Aggressor::Sell => "venda", Aggressor::Unknown => "desconhecido" },
        "preco_inicial_micros": r.preco_inicial_micros,
        "preco_final_micros": r.preco_final_micros,
        "quantidade_sats": r.quantidade,
        "negocios": r.negocios,
        "precos": r.precos,
        "tamanho": r.tamanho.map(|t| match t {
            Tamanho::SemReferencia => "sem_referencia",
            Tamanho::Grande => "grande",
            Tamanho::Comum => "comum",
        }),
        "limiar_grande_sats": r.limiar_grande,
        "tipo": r.tipo.map(tipo_txt),
        "desfecho": r.resultado.map(|x| match x.desfecho {
            Desfecho::Avancou => "avancou",
            Desfecho::Parou => "parou",
            Desfecho::Voltou => "voltou",
        }),
        "movimento_final_passos": r.resultado.map(|x| x.movimento_final_ticks),
        "maximo_a_favor_passos": r.resultado.map(|x| x.maximo_a_favor_ticks),
        "maximo_contra_passos": r.resultado.map(|x| x.maximo_contra_ticks),
    })
}

fn tipo_txt(t: Tipo) -> &'static str {
    match t {
        Tipo::Iniciativa => "iniciativa",
        Tipo::Absorvida => "absorvida",
        Tipo::Varredura => "varredura",
        Tipo::Comum => "comum",
        Tipo::SemReferencia => "sem_referencia",
    }
}

fn estado_txt(e: Estado) -> &'static str {
    match e {
        Estado::Alta => "alta",
        Estado::Baixa => "baixa",
        Estado::Lateral => "lateral",
        Estado::CompraSemAvanco => "compra_sem_avanco",
        Estado::VendaSemAvanco => "venda_sem_avanco",
        Estado::CompraContraQueda => "compra_contra_queda",
        Estado::VendaContraAlta => "venda_contra_alta",
        Estado::Indefinido => "indefinido",
    }
}

fn motivo_txt(m: Motivo) -> &'static str {
    match m {
        Motivo::Aquecendo => "aquecendo",
        Motivo::Parado => "parado",
        Motivo::Esparso => "esparso",
        Motivo::PoucaCobertura => "pouca_cobertura",
        Motivo::PoucasRajadas => "poucas_rajadas",
    }
}

fn leitura_txt(r: Reading) -> &'static str {
    match r {
        Reading::Warming => "aquecendo",
        Reading::Stale => "parado",
        Reading::Sparse => "esparso",
        Reading::LowCoverage => "pouca_cobertura",
        Reading::Balanced => "equilibrado",
        Reading::Up => "alta",
        Reading::Down => "baixa",
        Reading::BuyStalled => "compra_sem_avanco",
        Reading::SellStalled => "venda_sem_avanco",
        Reading::BuyAgainstDrop => "compra_contra_queda",
        Reading::SellAgainstRise => "venda_contra_alta",
    }
}

/// Texto curto para o painel (português simples).
pub fn rotulo_tendencia(e: Estado, m: Option<Motivo>, confirmada: bool) -> String {
    let base = match e {
        Estado::Alta => "Fluxo comprador com o preço subindo",
        Estado::Baixa => "Fluxo vendedor com o preço caindo",
        Estado::Lateral => "Fluxo equilibrado",
        Estado::CompraSemAvanco => "Compra agredindo, preço não sobe",
        Estado::VendaSemAvanco => "Venda agredindo, preço não cai",
        Estado::CompraContraQueda => "Compra agredindo contra a queda",
        Estado::VendaContraAlta => "Venda agredindo contra a alta",
        Estado::Indefinido => match m {
            Some(Motivo::Aquecendo) => "Juntando histórico",
            Some(Motivo::Parado) => "Sem negócios recentes",
            Some(Motivo::Esparso) => "Negócios muito espaçados",
            Some(Motivo::PoucaCobertura) => "Pouco volume com lado conhecido",
            Some(Motivo::PoucasRajadas) => "Poucas rajadas na janela",
            None => "Sem leitura",
        },
    };
    if confirmada {
        format!("{base} (janela curta confirma)")
    } else {
        base.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn neg(t: i64, preco: i64, qtd: u64, lado: &'static str, hora: i64) -> NegocioMesa {
        NegocioMesa {
            t,
            preco_micros: preco,
            qtd_sats: qtd,
            agressor: lado,
            hora_negocio_ms: Some(hora),
            e_ms: Some(hora + 1),
            recep_ms: hora + 30,
        }
    }

    #[test]
    fn alimenta_e_resolve_rajadas() {
        let mut m = LeituraMesa::nova("BTCUSDT", "teste");
        let mut preco = 100_000_000_000i64;
        for i in 0..400i64 {
            let lado = if i % 3 == 0 { "sell" } else { "buy" };
            if lado == "buy" {
                preco += TICK_BTCUSDT * 5;
            }
            m.registrar(&neg(i + 1, preco, 100_000, lado, 1_000_000 + i * 1000));
        }
        let v = m.json(10);
        assert_eq!(v["estado"], "ok");
        assert_eq!(v["trecho"], 1);
        assert_eq!(v["negocios_no_trecho"], 400);
        assert!(v["janelas"].as_array().unwrap().len() == 2);
        let soma: u64 = ["iniciativa", "absorvida", "varredura", "comum", "sem_referencia"]
            .iter()
            .map(|k| {
                v["contagem"][k]["compra"]["rajadas"].as_u64().unwrap()
                    + v["contagem"][k]["venda"]["rajadas"].as_u64().unwrap()
            })
            .sum();
        assert!(soma > 0);
    }

    #[test]
    fn lacuna_recomeca_trecho_sem_misturar() {
        let mut m = LeituraMesa::nova("BTCUSDT", "teste");
        let p = 100_000_000_000i64;
        m.registrar(&neg(1, p, 1000, "buy", 1000));
        m.registrar(&neg(2, p, 1000, "buy", 2000));
        m.registrar(&neg(5, p, 1000, "sell", 3000)); // lacuna 3..4
        let v = m.json(10);
        assert_eq!(v["trecho"], 2);
        assert_eq!(v["inicio_trecho_t"], 5);
        assert_eq!(v["negocios_no_trecho"], 1); // só o trecho novo
        assert_eq!(v["estado"], "ok");
        assert_eq!(v["saldo_trecho_sats"], -1000); // só o trecho novo
        assert!(v["recomecos"][0].as_str().unwrap().contains("lacuna"));
    }

    #[test]
    fn negocio_grande_demais_recomeca_depois_dele() {
        let mut m = LeituraMesa::nova("BTCUSDT", "teste");
        let p = 100_000_000_000i64;
        m.registrar(&neg(1, p, 1000, "buy", 1000));
        m.registrar(&neg(2, p, 5_000_000_000, "buy", 2000)); // 50 BTC
        m.registrar(&neg(3, p, 1000, "sell", 3000));
        let v = m.json(10);
        assert_eq!(v["trecho"], 2);
        assert_eq!(v["saldo_trecho_sats"], -1000);
    }

    #[test]
    fn relogio_do_livro_deixa_leitura_parada() {
        let mut m = LeituraMesa::nova("BTCUSDT", "teste");
        let p = 100_000_000_000i64;
        for i in 0..50 {
            m.registrar(&neg(i + 1, p, 1000, "buy", 1000 + i * 100));
        }
        m.relogio(1000 + 50 * 100 + 60_000); // livro andou 60 s sem negócio
        let v = m.json(10);
        assert_eq!(v["janelas"][0]["fluxo"], "parado");
    }
}
