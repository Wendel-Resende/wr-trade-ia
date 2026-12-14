//! Leitura de agressão de uma sessão (mesa, MCP, relatórios).
//!
//! Envolve o [`Leitor`] com o que uma sessão gravada ou ao vivo precisa:
//! relógio da bolsa, recomeço depois de lacuna e o cruzamento das rajadas
//! grandes com as ordens em repouso do livro. Só leitura: nada aqui envia
//! ordem, abre conta ou dá sinal de entrada. Absorção é hipótese; movimento
//! passado não é previsão.
//!
//! Relógio: hora da bolsa. `time_ms` = `T` do negócio, `received_ms` = `E`
//! (como o normalizador da Binance). O instante da leitura é o maior `E` já
//! processado (negócio ou livro), então a leitura fica “parada” quando os
//! negócios param e o livro continua andando.
//!
//! Lacuna na sequência ou ordem regressiva travam o motor por regra. Começa então um trecho novo a
//! partir do negócio seguinte, com o motivo registrado; nada da leitura
//! anterior atravessa a lacuna.
//!
//! Cruzamento com o livro (r22). Para cada rajada grande (iniciativa ou
//! absorvida) compara, no preço final da rajada e do lado passivo:
//! - `repouso_antes`: o que estava em repouso quando a agressão chegou
//!   naquele preço (livro no momento do primeiro negócio da rajada nele);
//! - `executado`: o que foi agredido do mesmo lado naquele preço, da rajada
//!   até o fim do horizonte;
//! - `repouso_depois`: o que sobrou em repouso quando o horizonte fechou.
//!
//! Leituras: `parede` (agressão menor ou igual ao que estava visível e o
//! nível ficou), `reposicao` (agrediu mais do que estava visível e o nível
//! continuou: reposição ou ordem oculta, hipótese), `nivel_consumido` (o
//! nível acabou) e `sem_livro` (livro inválido ou preço fora da profundidade
//! mantida). Limite: livro e negócios chegam por canais separados da bolsa;
//! a ordem entre eles é a da recepção local.

use std::collections::VecDeque;

use serde::Serialize;
use serde_json::{json, Value};

use super::{Desfecho, Estado, Leitor, Motivo, Params, PorLado, Rajada, Tamanho, Tipo};
use crate::connectors::binance_livro::Livro;
use crate::flow::{Aggressor, Fault, Outcome, Reading, Rules, Stream, Trade};

/// 0,01 USDT em micros.
pub const TICK_BTCUSDT: i64 = 10_000;
/// Rajadas resolvidas guardadas para a fita de rajadas.
const ULTIMAS: usize = 60;
/// Motivos de recomeço guardados (os mais recentes).
const MOTIVOS: usize = 5;
/// Marcas de rajada guardadas para o gráfico (as mais recentes).
const MARCAS: usize = 5_000;

/// O que a sessão sabe de um negócio, já com agressor oficial (`m`).
pub struct NegocioSessao {
    pub t: i64,
    pub preco_micros: i64,
    pub qtd_sats: u64,
    /// "buy" | "sell" | outro (desconhecido).
    pub agressor: &'static str,
    /// `T` da Binance (hora da execução).
    pub hora_negocio_ms: Option<i64>,
    /// `E` da Binance (hora do evento).
    pub e_ms: Option<i64>,
    pub recep_ms: i64,
}

/// Como o livro se comportou no preço final de uma rajada grande.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeituraLivro {
    SemLivro,
    Parede,
    Reposicao,
    NivelConsumido,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CruzamentoLivro {
    pub preco_micros: i64,
    pub repouso_antes_sats: Option<u64>,
    pub executado_sats: u64,
    pub repouso_depois_sats: Option<u64>,
    pub leitura: LeituraLivro,
}

/// Regra pura do cruzamento (testável sem livro).
pub fn cruzar(preco: i64, antes: Option<u64>, executado: u64, depois: Option<u64>) -> CruzamentoLivro {
    let leitura = match (antes, depois) {
        (Some(_), Some(0)) => LeituraLivro::NivelConsumido,
        (Some(a), Some(_)) if executado <= a => LeituraLivro::Parede,
        (Some(_), Some(_)) => LeituraLivro::Reposicao,
        _ => LeituraLivro::SemLivro,
    };
    CruzamentoLivro {
        preco_micros: preco,
        repouso_antes_sats: antes,
        executado_sats: executado,
        repouso_depois_sats: depois,
        leitura,
    }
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
    // absorvidas por leitura do livro: [compra, venda]
    abs_parede: [u64; 2],
    abs_reposicao: [u64; 2],
    abs_consumido: [u64; 2],
    abs_sem_livro: [u64; 2],
}

fn idx(lado: Aggressor) -> Option<usize> {
    match lado {
        Aggressor::Buy => Some(0),
        Aggressor::Sell => Some(1),
        Aggressor::Unknown => None,
    }
}

impl Contagem {
    fn somar(&mut self, r: &Rajada, livro: Option<&CruzamentoLivro>) {
        let Some(lado) = idx(r.lado) else { return };
        let alvo = match r.tipo {
            Some(Tipo::Iniciativa) => &mut self.iniciativa,
            Some(Tipo::Absorvida) => &mut self.absorvida,
            Some(Tipo::Varredura) => &mut self.varredura,
            Some(Tipo::Comum) => &mut self.comum,
            Some(Tipo::SemReferencia) | None => &mut self.sem_referencia,
        };
        alvo[lado].rajadas += 1;
        alvo[lado].volume += r.quantidade;
        if r.tipo == Some(Tipo::Absorvida) {
            let c = match livro.map(|x| x.leitura) {
                Some(LeituraLivro::Parede) => &mut self.abs_parede,
                Some(LeituraLivro::Reposicao) => &mut self.abs_reposicao,
                Some(LeituraLivro::NivelConsumido) => &mut self.abs_consumido,
                _ => &mut self.abs_sem_livro,
            };
            c[lado] += 1;
        }
    }
}

/// Negócio recente guardado para o cruzamento com o livro.
#[derive(Clone, Copy)]
struct Recente {
    seq: u64,
    time: i64,
    price: i64,
    qty: u64,
    side: Aggressor,
    /// Repouso do lado passivo no preço do negócio, no momento dele.
    repouso: Option<u64>,
    /// Hora da recepção local (a mesma dos candles da mesa).
    recep: i64,
}

/// Rajada relevante resolvida, pronta para marcar no gráfico de candles.
///
/// O gráfico da mesa agrupa por hora de recepção local, então a marca leva
/// `recep_ms` (recepção do primeiro negócio da rajada) além da hora da bolsa.
/// Relevante: iniciativa, absorvida, varredura ou tamanho grande.
#[derive(Debug, Clone, Serialize)]
pub struct Marca {
    pub recep_ms: i64,
    pub hora_ms: i64,
    pub primeiro_t: u64,
    pub lado: &'static str,
    pub tipo: Option<&'static str>,
    pub grande: bool,
    pub preco_micros: i64,
    pub quantidade_sats: u64,
    pub desfecho: Option<&'static str>,
    /// Leitura do livro no preço final (só iniciativa e absorvida).
    pub livro: Option<LeituraLivro>,
    pub trecho: u32,
}

struct RajadaLida {
    rajada: Rajada,
    livro: Option<CruzamentoLivro>,
}

pub struct LeituraSessao {
    stream: Stream,
    rules: Rules,
    params: Params,
    leitor: Option<Leitor>,
    /// Trecho atual (1 = sessão inteira sem recomeço).
    trecho: u32,
    inicio_trecho_t: Option<i64>,
    motivos: VecDeque<String>,
    relogio_ms: Option<i64>,
    ultimas: VecDeque<RajadaLida>,
    contagem: Contagem,
    negocios: u64,
    recentes: VecDeque<Recente>,
    marcas: VecDeque<Marca>,
    /// Marcas já criadas na sessão (contador que não volta; a fila corta).
    marcas_total: u64,
    /// Última diferença recepção − hora da bolsa, para marcar uma rajada
    /// cujo primeiro negócio já saiu da memória curta.
    desloc_recep: i64,
    falha_config: Option<String>,
}

impl LeituraSessao {
    /// Sessão BTCUSDT spot com `Rules::demo(0,01)` e `Params::btc_spot()`.
    pub fn btc_spot(sessao: &str) -> Self {
        Self::nova(
            Stream {
                symbol: "BTCUSDT".into(),
                source: "binance-spot-mesa".into(),
                session: sessao.to_string(),
            },
            Rules::demo(TICK_BTCUSDT),
            Params::btc_spot(),
        )
    }

    pub fn nova(stream: Stream, rules: Rules, params: Params) -> Self {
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
            recentes: VecDeque::new(),
            marcas: VecDeque::new(),
            marcas_total: 0,
            desloc_recep: 0,
            falha_config,
        }
    }

    /// Hora da bolsa (`E`) de qualquer linha processada (negócio ou livro).
    pub fn relogio(&mut self, e_ms: i64) {
        self.relogio_ms = Some(self.relogio_ms.map_or(e_ms, |a| a.max(e_ms)));
    }

    fn novo_leitor(&mut self) {
        self.leitor = Leitor::new(self.stream.clone(), self.rules, self.params).ok();
        self.negocios = 0;
        // o cruzamento com o livro também não atravessa a lacuna
        self.recentes.clear();
    }

    fn recomecar(&mut self, motivo: String, a_partir_t: i64) {
        self.trecho += 1;
        self.inicio_trecho_t = Some(a_partir_t);
        if self.motivos.len() == MOTIVOS {
            self.motivos.pop_front();
        }
        self.motivos.push_back(motivo);
        // as rajadas já resolvidas continuam na fita (fatos do trecho
        // anterior); o leitor e as janelas começam do zero
        self.novo_leitor();
    }

    /// Um negócio contado (reenvio exato fica de fora, como no saldo).
    /// `livro` é o livro como estava ao processar o negócio (negócio não
    /// altera o livro); `None` quando a fonte não tem livro.
    pub fn registrar(&mut self, n: &NegocioSessao, livro: Option<&Livro>) {
        if self.falha_config.is_some() {
            return;
        }
        let time_ms = n.hora_negocio_ms.or(n.e_ms).unwrap_or(n.recep_ms);
        let received_ms = n.e_ms.unwrap_or(time_ms).max(time_ms);
        self.relogio(received_ms);
        let quantidade = n.qtd_sats;
        let aggressor = match n.agressor {
            "buy" => Aggressor::Buy,
            "sell" => Aggressor::Sell,
            _ => Aggressor::Unknown,
        };
        let seq = u64::try_from(n.t).unwrap_or(0);
        let trade = Trade {
            stream: self.stream.clone(),
            trade_id: n.t.to_string(),
            seq,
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
        let mut aceito = matches!(resultado, Ok(Outcome::Accepted));
        if let Err(f) = resultado {
            let motivo = match f {
                Fault::Gap => format!("lacuna antes do negócio t={}", n.t),
                Fault::Order => format!("hora ou sequência regressiva no negócio t={}", n.t),
                Fault::Invalid => format!("negócio t={} inválido para o motor", n.t),
                outra => format!("negócio t={}: {outra}", n.t),
            };
            self.recomecar(motivo, n.t);
            match self.leitor.as_mut().map(|l| l.push(trade)) {
                Some(Ok(Outcome::Accepted)) => aceito = true,
                Some(Ok(Outcome::Duplicate)) => {}
                _ => {
                    // nem sozinho o negócio passa: trecho novo começa no seguinte
                    self.novo_leitor();
                    self.inicio_trecho_t = Some(n.t + 1);
                }
            }
        }
        if aceito {
            self.negocios += 1;
            // repouso do lado PASSIVO no preço do negócio (compra agride as
            // vendas e vice-versa), com o livro de antes do negócio aparecer
            let repouso = match aggressor {
                Aggressor::Buy => livro.and_then(|l| l.repouso_em(false, n.preco_micros)),
                Aggressor::Sell => livro.and_then(|l| l.repouso_em(true, n.preco_micros)),
                Aggressor::Unknown => None,
            };
            self.recentes.push_back(Recente {
                seq,
                time: time_ms,
                price: n.preco_micros,
                qty: n.qtd_sats,
                side: aggressor,
                repouso,
                recep: n.recep_ms,
            });
            self.desloc_recep = n.recep_ms - time_ms;
            // a rajada só resolve depois de t+H: guarda 3H para trás
            let corte = time_ms - 3 * self.params.horizon_ms;
            while self.recentes.front().is_some_and(|r| r.time < corte) {
                self.recentes.pop_front();
            }
        }
        let resolvidas = match self.leitor.as_mut() {
            Some(l) => l.drain_resolved(),
            None => Vec::new(),
        };
        for r in resolvidas {
            let cruz = if matches!(r.tipo, Some(Tipo::Iniciativa) | Some(Tipo::Absorvida)) {
                Some(self.cruzar_rajada(&r, livro))
            } else {
                None
            };
            self.contagem.somar(&r, cruz.as_ref());
            self.marcar(&r, cruz.as_ref());
            if self.ultimas.len() == ULTIMAS {
                self.ultimas.pop_front();
            }
            self.ultimas.push_back(RajadaLida { rajada: r, livro: cruz });
        }
    }

    fn marcar(&mut self, r: &Rajada, livro: Option<&CruzamentoLivro>) {
        let grande = r.tamanho == Some(Tamanho::Grande);
        let relevante = matches!(
            r.tipo,
            Some(Tipo::Iniciativa) | Some(Tipo::Absorvida) | Some(Tipo::Varredura)
        );
        if !(grande || relevante) || idx(r.lado).is_none() {
            return;
        }
        let recep_ms = self
            .recentes
            .iter()
            .find(|x| x.seq == r.primeiro_seq)
            .map_or(r.time_ms + self.desloc_recep, |x| x.recep);
        if self.marcas.len() == MARCAS {
            self.marcas.pop_front();
        }
        self.marcas_total += 1;
        self.marcas.push_back(Marca {
            recep_ms,
            hora_ms: r.time_ms,
            primeiro_t: r.primeiro_seq,
            lado: lado_txt(r.lado),
            tipo: r.tipo.map(tipo_txt),
            grande,
            preco_micros: r.preco_final_micros,
            quantidade_sats: r.quantidade,
            desfecho: r.resultado.map(|x| desfecho_txt(x.desfecho)),
            livro: livro.map(|x| x.leitura),
            trecho: self.trecho,
        });
    }

    /// Marcas com recepção em `[t0, t1]` (as mais recentes, até `max`), em
    /// ordem de tempo. Atravessam recomeços: são fatos já resolvidos.
    pub fn marcas_json(&self, t0: i64, t1: i64, max: usize) -> Value {
        let mut v: Vec<&Marca> = self
            .marcas
            .iter()
            .rev()
            .filter(|m| m.recep_ms >= t0 && m.recep_ms <= t1)
            .take(max)
            .collect();
        v.reverse();
        json!(v)
    }

    /// Marcas criadas depois das primeiras `desde` da sessão, e o total
    /// atual (para quem acompanha a sessão em ordem, como os alertas).
    pub fn marcas_desde(&self, desde: u64) -> (impl Iterator<Item = &Marca>, u64) {
        let novas = self.marcas_total.saturating_sub(desde).min(self.marcas.len() as u64) as usize;
        (self.marcas.iter().skip(self.marcas.len() - novas), self.marcas_total)
    }

    /// Tendência no relógio atual: (estado, confirmada, rótulo). `None`
    /// sem leitura (sem negócios, falha ou configuração inválida).
    pub fn tendencia(&self) -> Option<(&'static str, bool, String)> {
        let (l, agora) = (self.leitor.as_ref()?, self.relogio_ms?);
        let leitura = l.snapshot(agora).ok()??;
        let t = leitura.tendencia;
        Some((estado_txt(t.estado), t.confirmada, rotulo_tendencia(t.estado, t.motivo, t.confirmada)))
    }

    /// Quantas marcas estão guardadas (para testes e diagnóstico).
    pub fn marcas_guardadas(&self) -> usize {
        self.marcas.len()
    }

    fn cruzar_rajada(&self, r: &Rajada, livro: Option<&Livro>) -> CruzamentoLivro {
        let preco = r.preco_final_micros;
        let fim = r.time_ms + self.params.horizon_ms;
        let mesmo = |x: &&Recente| x.side == r.lado && x.price == preco;
        // primeiro negócio da rajada naquele preço: o livro de quando a
        // agressão chegou ao nível
        let antes = self
            .recentes
            .iter()
            .filter(|x| x.seq >= r.primeiro_seq && x.seq <= r.ultimo_seq)
            .find(mesmo)
            .and_then(|x| x.repouso);
        let executado: u64 = self
            .recentes
            .iter()
            .filter(|x| x.seq >= r.primeiro_seq && x.time <= fim)
            .filter(mesmo)
            .map(|x| x.qty)
            .sum();
        let depois = livro.and_then(|l| l.repouso_em(r.lado == Aggressor::Sell, preco));
        cruzar(preco, antes, executado, depois)
    }

    /// Bloco `agressao` para tela e relatório. `max_rajadas` limita a fita.
    pub fn json(&self, max_rajadas: usize) -> Value {
        let mut out = json!({
            "fonte_horario": "bolsa (T do negócio, E do evento)",
            "trecho": self.trecho,
            "inicio_trecho_t": self.inicio_trecho_t,
            "recomecos": self.motivos.iter().collect::<Vec<_>>(),
            "negocios_no_trecho": self.negocios,
            "params": self.params,
            "aviso": "leitura descritiva do fluxo; absorção é hipótese; \
                      não é previsão nem recomendação",
        });
        if let Some(e) = &self.falha_config {
            out["estado"] = json!("falha_config");
            out["falha"] = json!(e);
            return out;
        }
        let c = &self.contagem;
        out["contagem"] = json!({
            "iniciativa": lados(&c.iniciativa),
            "absorvida": lados(&c.absorvida),
            "varredura": lados(&c.varredura),
            "comum": lados(&c.comum),
            "sem_referencia": lados(&c.sem_referencia),
        });
        out["absorvidas_por_livro"] = json!({
            "parede": dois(&c.abs_parede),
            "reposicao": dois(&c.abs_reposicao),
            "nivel_consumido": dois(&c.abs_consumido),
            "sem_livro": dois(&c.abs_sem_livro),
        });
        out["rajadas"] = json!(self
            .ultimas
            .iter()
            .rev()
            .filter(|r| !matches!(r.rajada.tipo, Some(Tipo::Comum) | Some(Tipo::SemReferencia)))
            .take(max_rajadas)
            .map(|r| {
                let mut v = rajada_json(&r.rajada);
                v["livro"] = r.livro.map_or(Value::Null, |x| json!(x));
                v
            })
            .collect::<Vec<_>>());
        let (Some(l), Some(agora)) = (self.leitor.as_ref(), self.relogio_ms) else {
            out["estado"] = json!("sem_negocios");
            return out;
        };
        match l.snapshot(agora) {
            Ok(None) => out["estado"] = json!("sem_negocios"),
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
                        "limiar_pontuacao": j.limiar_pontuacao,
                        "limiar_relativo": j.amostras_referencia
                            >= leitura.params.trend_ref_min_samples
                            && leitura.params.trend_ref_pct > 0,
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

fn dois(c: &[u64; 2]) -> Value {
    json!({ "compra": c[0], "venda": c[1] })
}

fn por_lado(p: &PorLado) -> Value {
    json!({ "compra_sats": p.compra, "venda_sats": p.venda, "saldo_sats": p.saldo() })
}

fn rajada_json(r: &Rajada) -> Value {
    json!({
        "primeiro_t": r.primeiro_seq,
        "ultimo_t": r.ultimo_seq,
        "hora_ms": r.time_ms,
        "lado": lado_txt(r.lado),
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
        "desfecho": r.resultado.map(|x| desfecho_txt(x.desfecho)),
        "movimento_final_passos": r.resultado.map(|x| x.movimento_final_ticks),
        "maximo_a_favor_passos": r.resultado.map(|x| x.maximo_a_favor_ticks),
        "maximo_contra_passos": r.resultado.map(|x| x.maximo_contra_ticks),
    })
}

fn lado_txt(l: Aggressor) -> &'static str {
    match l {
        Aggressor::Buy => "compra",
        Aggressor::Sell => "venda",
        Aggressor::Unknown => "desconhecido",
    }
}

fn desfecho_txt(d: Desfecho) -> &'static str {
    match d {
        Desfecho::Avancou => "avancou",
        Desfecho::Parou => "parou",
        Desfecho::Voltou => "voltou",
    }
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

/// Texto curto para painel (português simples).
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
    use crate::connectors::binance_livro::{DiffDepth, SnapshotLivro};

    fn neg(t: i64, preco: i64, qtd: u64, lado: &'static str, hora: i64) -> NegocioSessao {
        NegocioSessao {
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
        let mut m = LeituraSessao::btc_spot("teste");
        let mut preco = 100_000_000_000i64;
        for i in 0..400i64 {
            let lado = if i % 3 == 0 { "sell" } else { "buy" };
            if lado == "buy" {
                preco += TICK_BTCUSDT * 5;
            }
            m.registrar(&neg(i + 1, preco, 100_000, lado, 1_000_000 + i * 1000), None);
        }
        let v = m.json(10);
        assert_eq!(v["estado"], "ok");
        assert_eq!(v["trecho"], 1);
        assert_eq!(v["negocios_no_trecho"], 400);
        assert_eq!(v["janelas"].as_array().unwrap().len(), 2);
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
        let mut m = LeituraSessao::btc_spot("teste");
        let p = 100_000_000_000i64;
        m.registrar(&neg(1, p, 1000, "buy", 1000), None);
        m.registrar(&neg(2, p, 1000, "buy", 2000), None);
        m.registrar(&neg(5, p, 1000, "sell", 3000), None); // lacuna 3..4
        let v = m.json(10);
        assert_eq!(v["trecho"], 2);
        assert_eq!(v["inicio_trecho_t"], 5);
        assert_eq!(v["negocios_no_trecho"], 1); // só o trecho novo
        assert_eq!(v["estado"], "ok");
        assert_eq!(v["saldo_trecho_sats"], -1000);
        assert!(v["recomecos"][0].as_str().unwrap().contains("lacuna"));
    }

    #[test]
    fn negocio_acima_de_42_95_btc_entra_inteiro() {
        let mut m = LeituraSessao::btc_spot("teste");
        let p = 100_000_000_000i64;
        m.registrar(&neg(1, p, 1000, "buy", 1000), None);
        m.registrar(&neg(2, p, 5_000_000_000, "buy", 2000), None); // 50 BTC
        m.registrar(&neg(3, p, 1000, "sell", 3000), None);
        let v = m.json(10);
        assert_eq!(v["trecho"], 1);
        assert_eq!(v["saldo_trecho_sats"], 5_000_000_000i64);
    }

    #[test]
    fn relogio_do_livro_deixa_leitura_parada() {
        let mut m = LeituraSessao::btc_spot("teste");
        let p = 100_000_000_000i64;
        for i in 0..50 {
            m.registrar(&neg(i + 1, p, 1000, "buy", 1000 + i * 100), None);
        }
        m.relogio(1000 + 50 * 100 + 60_000); // livro andou 60 s sem negócio
        let v = m.json(10);
        assert_eq!(v["janelas"][0]["fluxo"], "parado");
    }

    #[test]
    fn regra_do_cruzamento() {
        use LeituraLivro::*;
        assert_eq!(cruzar(1, Some(10), 8, Some(2)).leitura, Parede);
        assert_eq!(cruzar(1, Some(10), 10, Some(1)).leitura, Parede);
        assert_eq!(cruzar(1, Some(10), 30, Some(5)).leitura, Reposicao);
        assert_eq!(cruzar(1, Some(0), 30, Some(5)).leitura, Reposicao);
        assert_eq!(cruzar(1, Some(10), 10, Some(0)).leitura, NivelConsumido);
        assert_eq!(cruzar(1, None, 10, Some(4)).leitura, SemLivro);
        assert_eq!(cruzar(1, Some(4), 10, None).leitura, SemLivro);
    }

    #[test]
    fn repouso_em_respeita_faixa_e_validade() {
        let mut l = Livro::novo();
        assert_eq!(l.repouso_em(true, 100), None); // sem snapshot
        l.definir_snapshot(0, &SnapshotLivro {
            last_update_id: 1,
            bids: vec![(100, 5), (98, 7)],
            asks: vec![(101, 3), (104, 9)],
        });
        assert_eq!(l.repouso_em(true, 100), Some(5));
        assert_eq!(l.repouso_em(true, 99), Some(0)); // dentro da faixa, sem nível
        assert_eq!(l.repouso_em(true, 97), None); // além do pior nível conhecido
        assert_eq!(l.repouso_em(true, 102), Some(0)); // acima do melhor: nada lá
        assert_eq!(l.repouso_em(false, 104), Some(9));
        assert_eq!(l.repouso_em(false, 105), None);
        assert_eq!(l.repouso_em(false, 100), Some(0));
    }

    /// Venda grande em repouso segurando uma compra grande: com a referência
    /// de tamanho montada, a rajada vira absorvida e o livro diz `parede`.
    /// Agredindo mais do que estava visível e o nível continuando lá:
    /// `reposicao`.
    fn cenario(reposto: bool) -> Value {
        cenario_sessao(reposto).0.json(20)
    }

    /// A sessão do cenário e a hora da bolsa da compra grande.
    fn cenario_sessao(reposto: bool) -> (LeituraSessao, i64) {
        let mut m = LeituraSessao::btc_spot("teste");
        let p = 100_000_000_000i64;
        let tick = TICK_BTCUSDT;
        let mut livro = Livro::novo();
        livro.definir_snapshot(0, &SnapshotLivro {
            last_update_id: 1,
            bids: vec![(p - tick, 50_000_000), (p - 300 * tick, 1)],
            asks: vec![(p, 200_000_000), (p + 300 * tick, 1)],
        });
        // 300 rajadas pequenas (referência de tamanho), uma por ms diferente
        let mut t = 1;
        let mut hora = 1_000_000;
        for i in 0..300 {
            let (preco, lado) = if i % 2 == 0 { (p, "buy") } else { (p - tick, "sell") };
            m.registrar(&neg(t, preco, 1_000, lado, hora), Some(&livro));
            t += 1;
            hora += 50;
        }
        // compra grande no nível que tem 2 BTC em repouso
        let hora_grande = hora;
        let q = if reposto { 300_000_000 } else { 150_000_000 };
        m.registrar(&neg(t, p, q, "buy", hora), Some(&livro));
        t += 1;
        // o livro mostra o nível ainda lá depois da agressão
        let sobra = if reposto { 100_000_000 } else { 50_000_000 };
        livro.aplicar_diff(&DiffDepth {
            event_ms: hora + 10,
            first_update_id: 2,
            last_update_id: 2,
            bids: vec![],
            asks: vec![(p, sobra)],
        });
        // negócios pequenos até passar o horizonte de 5 s
        for _ in 0..120 {
            hora += 50;
            m.registrar(&neg(t, p - tick, 1_000, "sell", hora), Some(&livro));
            t += 1;
        }
        (m, hora_grande)
    }

    #[test]
    fn marca_da_absorvida_vai_para_o_grafico_na_hora_de_recepcao() {
        let (m, hora) = cenario_sessao(false);
        let todas = m.marcas_json(i64::MIN, i64::MAX, 1000);
        let marcas = todas.as_array().unwrap();
        let abs = marcas.iter().find(|x| x["tipo"] == "absorvida").expect("marca absorvida");
        // neg() recebe 30 ms depois da hora da bolsa
        assert_eq!(abs["recep_ms"], hora + 30);
        assert_eq!(abs["hora_ms"], hora);
        assert_eq!(abs["lado"], "compra");
        assert_eq!(abs["grande"], true);
        assert_eq!(abs["livro"], "parede");
        assert_eq!(abs["quantidade_sats"], 150_000_000);
        // nenhuma marca de rajada comum ou sem referência pequena
        assert!(marcas.iter().all(|x| x["grande"] == true
            || matches!(x["tipo"].as_str(), Some("iniciativa" | "absorvida" | "varredura"))));
        // em ordem de recepção
        let r: Vec<i64> = marcas.iter().map(|x| x["recep_ms"].as_i64().unwrap()).collect();
        assert!(r.windows(2).all(|w| w[0] <= w[1]));
        // recorte por tempo e limite
        let so = m.marcas_json(hora + 30, hora + 30, 10);
        assert!(so.as_array().unwrap().iter().any(|x| x["tipo"] == "absorvida"));
        assert!(m.marcas_json(0, hora, 10).as_array().unwrap().iter().all(|x| x["recep_ms"].as_i64().unwrap() <= hora));
        assert_eq!(m.marcas_json(i64::MIN, i64::MAX, 1).as_array().unwrap().len(), 1);
    }

    #[test]
    fn marcas_atravessam_recomeco() {
        let (mut m, _) = cenario_sessao(false);
        let antes = m.marcas_guardadas();
        assert!(antes > 0);
        // lacuna: trecho novo, as marcas resolvidas ficam
        m.registrar(&neg(10_000, 100_000_000_000, 1_000, "buy", 9_000_000), None);
        assert_eq!(m.json(1)["trecho"], 2);
        assert_eq!(m.marcas_guardadas(), antes);
    }

    #[test]
    fn absorvida_com_parede_visivel() {
        let v = cenario(false);
        let r = v["rajadas"].as_array().unwrap().iter()
            .find(|r| r["tipo"] == "absorvida").expect("rajada absorvida");
        assert_eq!(r["lado"], "compra");
        assert_eq!(r["livro"]["leitura"], "parede", "{r}");
        assert_eq!(r["livro"]["repouso_antes_sats"], 200_000_000);
        assert_eq!(r["livro"]["executado_sats"], 150_000_000);
        assert_eq!(r["livro"]["repouso_depois_sats"], 50_000_000);
        assert_eq!(v["absorvidas_por_livro"]["parede"]["compra"], 1);
    }

    #[test]
    fn absorvida_com_reposicao() {
        let v = cenario(true);
        let r = v["rajadas"].as_array().unwrap().iter()
            .find(|r| r["tipo"] == "absorvida").expect("rajada absorvida");
        assert_eq!(r["livro"]["leitura"], "reposicao", "{r}");
        assert_eq!(r["livro"]["executado_sats"], 300_000_000);
        assert_eq!(v["absorvidas_por_livro"]["reposicao"]["compra"], 1);
    }

    #[test]
    fn sem_livro_fica_sem_livro() {
        let mut m = LeituraSessao::btc_spot("teste");
        let p = 100_000_000_000i64;
        let mut t = 1;
        let mut hora = 1_000_000;
        for i in 0..300 {
            let (preco, lado) = if i % 2 == 0 { (p, "buy") } else { (p - TICK_BTCUSDT, "sell") };
            m.registrar(&neg(t, preco, 1_000, lado, hora), None);
            t += 1;
            hora += 50;
        }
        m.registrar(&neg(t, p, 150_000_000, "buy", hora), None);
        t += 1;
        for _ in 0..120 {
            hora += 50;
            m.registrar(&neg(t, p - TICK_BTCUSDT, 1_000, "sell", hora), None);
            t += 1;
        }
        let v = m.json(20);
        assert_eq!(v["absorvidas_por_livro"]["sem_livro"]["compra"], 1);
    }
}
