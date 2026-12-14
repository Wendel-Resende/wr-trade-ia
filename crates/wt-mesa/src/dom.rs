//! Super DOM com fluxo (r25): escada de preços com ordens em repouso,
//! variação do repouso, volume agredido recente e marcas de rajada.
//!
//! Só leitura. Não há botão de ordem nem caminho para corretora: a escada
//! mostra o que o livro e a fita já mostraram até o instante exibido,
//! nada do futuro. Absorção continua sendo hipótese.
//!
//! Horário: recepção local (o mesmo relógio dos candles e do repouso).
//! - `exec_*`: negócios contados (reenvio exato fica fora) com recepção em
//!   `(agora - janela, agora]`, somados por faixa de preço.
//! - `d_*`: repouso agora menos o repouso registrado há `delta` (último
//!   estado do livro guardado até `agora - delta`). Só sai quando a faixa
//!   inteira estava dentro dos níveis guardados nos dois instantes; fora
//!   disso é `null` (desconhecido, não zero).
//! - `rep_*`: soma do livro atual na faixa; `null` além do pior nível
//!   conhecido daquele lado (o livro local não vê o que está além).

use std::collections::BTreeMap;

use serde_json::{json, Value};
use wt_core::connectors::binance_livro::{EstadoLivro, Livro};
use wt_core::fita_mesa::LinhaNegocio;

/// 0,01 USDT em micros (tick do BTCUSDT spot).
pub const TICK: i64 = 10_000;
/// Agrupamentos aceitos, em ticks: 0,01 / 0,10 / 1 / 10 USDT.
pub const PASSOS: [i64; 4] = [1, 10, 100, 1000];
pub const PASSO_PADRAO: i64 = 100;
/// Linhas de cada lado do centro.
pub const LINHAS: usize = 15;
pub const JANELA_MS: i64 = 60_000;
pub const DELTA_MS: i64 = 10_000;

pub fn validar_passo(p: i64) -> Result<i64, String> {
    if PASSOS.contains(&p) {
        Ok(p)
    } else {
        Err(format!("agrupamento inválido: {p} ticks (1, 10, 100 ou 1000)"))
    }
}

/// Estado do livro guardado num instante anterior: preço -> (compra, venda).
pub struct RepousoAntes<'a> {
    pub por_preco: &'a BTreeMap<i64, (u64, u64)>,
    pub as_of_ms: Option<i64>,
}

pub struct EntradaDom<'a> {
    pub livro: &'a Livro,
    /// Negócios já processados, em ordem de chegada.
    pub negocios: &'a [LinhaNegocio],
    pub agora_ms: Option<i64>,
    pub repouso_antes: Option<RepousoAntes<'a>>,
    /// Marcas de rajada (`LeituraSessao::marcas_json`), qualquer janela.
    pub marcas: &'a Value,
    pub vwap_micros: Option<i64>,
    pub passo_ticks: i64,
    /// r34: passo de preço do ativo da sessão (micros).
    pub tick: i64,
    /// r60: centro escolhido pelo modo de centralização (None = centro
    /// natural: meio do livro ou último negócio).
    pub centro_micros: Option<i64>,
}

/// r60: como a escada acompanha o preço.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModoCentro {
    /// Recentraliza a cada atualização (comportamento anterior).
    Sempre,
    /// Fica parada onde está; só o botão "centralizar" ou a rolagem mexem.
    Nunca,
    /// Recentraliza quando passam N ms do instante exibido.
    Cada(i64),
}

impl ModoCentro {
    pub fn de(modo: &str, segundos: i64) -> Result<Self, String> {
        match modo {
            "sempre" => Ok(Self::Sempre),
            "nunca" => Ok(Self::Nunca),
            "cada" if (1..=600).contains(&segundos) => Ok(Self::Cada(segundos * 1000)),
            "cada" => Err(format!("intervalo inválido: {segundos} s (1 a 600)")),
            _ => Err(format!("modo de centralização inválido: {modo} (sempre, nunca ou cada)")),
        }
    }
    pub fn nome(self) -> &'static str {
        match self {
            Self::Sempre => "sempre",
            Self::Nunca => "nunca",
            Self::Cada(_) => "cada",
        }
    }
    pub fn segundos(self) -> Option<i64> {
        match self {
            Self::Cada(ms) => Some(ms / 1000),
            _ => None,
        }
    }
}

/// r60: centro da escada guardado entre atualizações. `Cell` porque o
/// Super DOM é montado com o estado só emprestado (`&EstadoFeed`).
#[derive(Debug)]
pub struct CentroDom {
    pub modo: ModoCentro,
    fixo: std::cell::Cell<Option<i64>>,
    em_ms: std::cell::Cell<Option<i64>>,
}

impl Default for CentroDom {
    fn default() -> Self {
        Self { modo: ModoCentro::Sempre, fixo: Default::default(), em_ms: Default::default() }
    }
}

impl CentroDom {
    pub fn definir(&mut self, modo: ModoCentro) {
        if modo != self.modo {
            self.modo = modo;
            self.soltar();
        }
    }
    /// Esquece o centro guardado: a próxima atualização centraliza.
    pub fn soltar(&self) {
        self.fixo.set(None);
        self.em_ms.set(None);
    }
    /// Desloca o centro guardado em `linhas` faixas (positivo = sobe).
    /// No modo "sempre" não há centro guardado: devolve erro.
    pub fn rolar(&self, linhas: i64, passo_micros: i64) -> Result<(), String> {
        if self.modo == ModoCentro::Sempre {
            return Err("no modo \"sempre\" a escada acompanha o preço; escolha \"nunca\" ou \"a cada N s\" para rolar".into());
        }
        if !(-500..=500).contains(&linhas) {
            return Err(format!("rolagem inválida: {linhas} linhas (-500 a 500)"));
        }
        if let Some(c) = self.fixo.get() {
            self.fixo.set(Some(c + linhas * passo_micros));
        }
        Ok(())
    }
    /// Centro a usar agora, dado o centro natural e o instante exibido.
    pub fn escolher(&self, natural: Option<i64>, agora_ms: Option<i64>) -> Option<i64> {
        match self.modo {
            ModoCentro::Sempre => natural,
            ModoCentro::Nunca => {
                if self.fixo.get().is_none() {
                    self.fixo.set(natural);
                }
                self.fixo.get()
            }
            ModoCentro::Cada(ms) => {
                let vencido = match (self.em_ms.get(), agora_ms) {
                    (Some(em), Some(a)) => a - em >= ms || a < em,
                    (None, _) => true,
                    (Some(_), None) => false,
                };
                if self.fixo.get().is_none() || vencido {
                    if natural.is_some() {
                        self.fixo.set(natural);
                        self.em_ms.set(agora_ms);
                    }
                }
                self.fixo.get().or(natural)
            }
        }
    }
}

/// Centro natural da escada: meio entre melhor compra e melhor venda; sem
/// livro válido, o último negócio contado.
pub fn centro_natural(livro: &Livro, negocios: &[LinhaNegocio]) -> Option<i64> {
    let (b, a) = if matches!(livro.estado(), EstadoLivro::Valido) {
        let (bids, asks) = livro.profundidade(1);
        (bids.first().map(|x| x.0), asks.first().map(|x| x.0))
    } else {
        (None, None)
    };
    match (b, a) {
        (Some(b), Some(a)) => Some((a + b) / 2),
        (Some(b), None) => Some(b),
        (None, Some(a)) => Some(a),
        _ => negocios.iter().rev().find(|n| n.conta).map(|n| n.preco_micros),
    }
}

#[derive(Default, Clone)]
struct Linha {
    rep_compra: u64,
    rep_venda: u64,
    exec_compra: u64,
    exec_venda: u64,
    exec_desc: u64,
    iniciativa: [u32; 2],
    absorvida: [u32; 2],
    parede: [u32; 2],
    varredura: [u32; 2],
    grande: [u32; 2],
}

fn faixa(p: i64, w: i64) -> i64 {
    p.div_euclid(w) * w
}

/// Menor e maior preço com quantidade de um lado do livro guardado.
fn cobertura(niveis: impl Iterator<Item = i64>) -> Option<(i64, i64)> {
    let mut mm: Option<(i64, i64)> = None;
    for p in niveis {
        mm = Some(match mm {
            None => (p, p),
            Some((a, b)) => (a.min(p), b.max(p)),
        });
    }
    mm
}

pub fn dom_json(e: &EntradaDom) -> Value {
    let tick = e.tick.max(1);
    let w = e.passo_ticks * tick;
    let valido = matches!(e.livro.estado(), EstadoLivro::Valido);
    let (bids, asks) = if valido { e.livro.profundidade(usize::MAX) } else { (vec![], vec![]) };
    let melhor_compra = bids.first().map(|x| x.0);
    let melhor_venda = asks.first().map(|x| x.0);
    // último negócio contado até agora
    let ultimo = e.negocios.iter().rev().find(|n| n.conta);
    let centro_preco = e.centro_micros.or_else(|| match (melhor_compra, melhor_venda) {
        (Some(b), Some(a)) => Some((a + b) / 2),
        (Some(b), None) => Some(b),
        (None, Some(a)) => Some(a),
        _ => ultimo.map(|n| n.preco_micros),
    });
    let base = json!({
        "fonte_horario": "recepcao_local",
        "passo_ticks": e.passo_ticks,
        "passo_micros": w,
        "janela_s": JANELA_MS / 1000,
        "delta_s": DELTA_MS / 1000,
        "livro_valido": valido,
        "aviso": "só leitura: o que o livro e a fita já mostraram; absorção é hipótese; \
                  não é previsão nem recomendação",
    });
    let Some(centro_preco) = centro_preco else {
        let mut v = base;
        v["estado"] = json!("sem_dados");
        v["linhas"] = json!([]);
        return v;
    };
    let centro = faixa(centro_preco, w);
    let topo = centro + LINHAS as i64 * w;
    let fundo = centro - LINHAS as i64 * w;
    let mut linhas: BTreeMap<i64, Linha> =
        (0..=2 * LINHAS as i64).map(|i| (fundo + i * w, Linha::default())).collect();

    // repouso atual
    for &(p, q) in &bids {
        if let Some(l) = linhas.get_mut(&faixa(p, w)) {
            l.rep_compra += q;
        }
    }
    for &(p, q) in &asks {
        if let Some(l) = linhas.get_mut(&faixa(p, w)) {
            l.rep_venda += q;
        }
    }
    let pior_compra = bids.last().map(|x| x.0);
    let pior_venda = asks.last().map(|x| x.0);

    // repouso guardado há DELTA (níveis limitados): cobertura por lado
    let antes = e.repouso_antes.as_ref();
    let cob_c = antes.and_then(|a| cobertura(a.por_preco.iter().filter(|(_, v)| v.0 > 0).map(|(p, _)| *p)));
    let cob_v = antes.and_then(|a| cobertura(a.por_preco.iter().filter(|(_, v)| v.1 > 0).map(|(p, _)| *p)));
    let soma_antes = |b: i64, lado: usize| -> u64 {
        antes.map_or(0, |a| {
            a.por_preco
                .range(b..b + w)
                .map(|(_, v)| if lado == 0 { v.0 } else { v.1 })
                .sum()
        })
    };

    // negócios na janela (recepção)
    let mut exec_total = [0u64; 3];
    if let Some(agora) = e.agora_ms {
        for n in e.negocios.iter().rev() {
            if n.recep_ms <= agora - JANELA_MS {
                break;
            }
            if !n.conta || n.recep_ms > agora {
                continue;
            }
            let i = match n.agressor {
                "buy" => 0,
                "sell" => 1,
                _ => 2,
            };
            exec_total[i] += n.qtd_sats;
            if let Some(l) = linhas.get_mut(&faixa(n.preco_micros, w)) {
                match i {
                    0 => l.exec_compra += n.qtd_sats,
                    1 => l.exec_venda += n.qtd_sats,
                    _ => l.exec_desc += n.qtd_sats,
                }
            }
        }
    }

    // marcas de rajada na janela
    if let (Some(agora), Some(ms)) = (e.agora_ms, e.marcas.as_array()) {
        for m in ms {
            let r = m["recep_ms"].as_i64().unwrap_or(i64::MIN);
            if r <= agora - JANELA_MS || r > agora {
                continue;
            }
            let lado = match m["lado"].as_str() {
                Some("compra") => 0,
                Some("venda") => 1,
                _ => continue,
            };
            let Some(l) = m["preco_micros"].as_i64().and_then(|p| linhas.get_mut(&faixa(p, w))) else {
                continue;
            };
            match m["tipo"].as_str() {
                Some("iniciativa") => l.iniciativa[lado] += 1,
                Some("absorvida") => {
                    l.absorvida[lado] += 1;
                    if m["livro"] == "parede" {
                        l.parede[lado] += 1;
                    }
                }
                Some("varredura") => l.varredura[lado] += 1,
                _ => {}
            }
            if m["grande"] == true {
                l.grande[lado] += 1;
            }
        }
    }

    let ultimo_faixa = ultimo.map(|n| faixa(n.preco_micros, w));
    let vwap_faixa = e.vwap_micros.map(|v| faixa(v, w));
    let rows: Vec<Value> = linhas
        .iter()
        .rev()
        .map(|(&b, l)| {
            // Conhecido só dentro do livro visto: compra de [pior compra, ∞)
            // (acima da melhor compra não há compra, zero conhecido); venda
            // de (-∞, pior venda]. Faixa cortando o pior nível é desconhecida.
            let conhece_c = valido && pior_compra.is_some_and(|p| b >= p);
            let conhece_v = valido && pior_venda.is_some_and(|p| b + w - tick <= p);
            let d = |lado: usize, agora: u64, cob: Option<(i64, i64)>, conhece: bool| -> Value {
                let Some((lo, hi)) = cob else { return Value::Null };
                let dentro = if lado == 0 { b >= lo } else { b + w - tick <= hi };
                if !(conhece && dentro) {
                    return Value::Null;
                }
                json!(agora as i128 - soma_antes(b, lado) as i128)
            };
            json!({
                "preco_micros": b,
                "rep_compra": if conhece_c { json!(l.rep_compra) } else { Value::Null },
                "rep_venda": if conhece_v { json!(l.rep_venda) } else { Value::Null },
                "d_compra": d(0, l.rep_compra, cob_c, conhece_c),
                "d_venda": d(1, l.rep_venda, cob_v, conhece_v),
                "exec_compra": l.exec_compra,
                "exec_venda": l.exec_venda,
                "exec_desconhecido": l.exec_desc,
                "melhor_compra": melhor_compra.is_some_and(|p| faixa(p, w) == b),
                "melhor_venda": melhor_venda.is_some_and(|p| faixa(p, w) == b),
                "ultimo": ultimo_faixa == Some(b),
                "vwap": vwap_faixa == Some(b),
                "marcas": {
                    "iniciativa": l.iniciativa, "absorvida": l.absorvida,
                    "parede": l.parede, "varredura": l.varredura, "grande": l.grande,
                },
            })
        })
        .collect();
    let mut v = base;
    v["estado"] = json!(if valido { "ok" } else { "livro_invalido" });
    v["agora_ms"] = json!(e.agora_ms);
    v["repouso_antes_ms"] = json!(antes.and_then(|a| a.as_of_ms));
    v["melhor_compra_micros"] = json!(melhor_compra);
    v["melhor_venda_micros"] = json!(melhor_venda);
    v["ultimo"] = ultimo.map_or(Value::Null, |n| json!({
        "preco_micros": n.preco_micros,
        "lado": match n.agressor { "buy" => "compra", "sell" => "venda", _ => "desconhecido" },
        "recep_ms": n.recep_ms,
    }));
    v["vwap_micros"] = json!(e.vwap_micros);
    v["exec_janela"] = json!({
        "compra_sats": exec_total[0], "venda_sats": exec_total[1],
        "desconhecido_sats": exec_total[2],
        "saldo_sats": exec_total[0] as i128 - exec_total[1] as i128,
    });
    v["centro_micros"] = json!(centro);
    v["topo_micros"] = json!(topo);
    v["fundo_micros"] = json!(fundo);
    v["linhas"] = json!(rows);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use wt_core::connectors::binance_livro::SnapshotLivro;

    const P: i64 = 90_000_000_000; // 90000,00 USDT

    fn livro() -> Livro {
        let mut l = Livro::novo();
        l.definir_snapshot(0, &SnapshotLivro {
            last_update_id: 1,
            bids: vec![(P - TICK, 5), (P - 2 * TICK, 7)],
            asks: vec![(P, 3), (P + TICK, 9)],
        });
        l
    }

    fn neg(recep: i64, preco: i64, q: u64, ag: &'static str, conta: bool) -> LinhaNegocio {
        LinhaNegocio {
            linha: 0, t: 0, preco_micros: preco, qtd_sats: q, agressor: ag,
            e_ms: None, t_ms: None, recep_ms: recep,
            saldo_compra_sats: 0, saldo_venda_sats: 0, conta, compradora: None, vendedora: None,
        }
    }

    fn linha(v: &Value, preco: i64) -> &Value {
        v["linhas"].as_array().unwrap().iter()
            .find(|l| l["preco_micros"] == preco)
            .unwrap_or_else(|| panic!("sem linha {preco}"))
    }

    fn rodar(l: &Livro, negs: &[LinhaNegocio], antes: Option<RepousoAntes>, marcas: &Value, passo: i64) -> Value {
        dom_json(&EntradaDom {
            livro: l, negocios: negs, agora_ms: Some(100_000), repouso_antes: antes,
            marcas, vwap_micros: Some(P - TICK), passo_ticks: passo, tick: TICK,
            centro_micros: None,
        })
    }

    #[test]
    fn repouso_e_cobertura_do_livro() {
        let l = livro();
        let v = rodar(&l, &[], None, &json!([]), 1);
        assert_eq!(v["estado"], "ok");
        assert_eq!(v["linhas"].as_array().unwrap().len(), 2 * LINHAS + 1);
        // em ordem de preço decrescente
        let ps: Vec<i64> = v["linhas"].as_array().unwrap().iter().map(|x| x["preco_micros"].as_i64().unwrap()).collect();
        assert!(ps.windows(2).all(|w| w[0] - w[1] == TICK));
        assert_eq!(linha(&v, P - TICK)["rep_compra"], 5);
        assert_eq!(linha(&v, P - TICK)["melhor_compra"], true);
        assert_eq!(linha(&v, P - TICK)["vwap"], true);
        assert_eq!(linha(&v, P)["rep_venda"], 3);
        assert_eq!(linha(&v, P)["melhor_venda"], true);
        // dentro do livro visto: zero conhecido
        assert_eq!(linha(&v, P)["rep_compra"], 0);
        assert_eq!(linha(&v, P - TICK)["rep_venda"], 0);
        // além do pior nível: desconhecido, não zero
        assert_eq!(linha(&v, P - 3 * TICK)["rep_compra"], Value::Null);
        assert_eq!(linha(&v, P + 2 * TICK)["rep_venda"], Value::Null);
    }

    #[test]
    fn agredido_na_janela_pela_recepcao() {
        let l = livro();
        let negs = vec![
            neg(30_000, P, 100, "buy", true),        // fora da janela (≤ agora - 60 s)
            neg(40_000, P, 1, "buy", true),          // na borda: fora
            neg(40_001, P, 10, "buy", true),
            neg(50_000, P - TICK, 20, "sell", true),
            neg(60_000, P - TICK, 20, "sell", false), // reenvio exato: fora
            neg(70_000, P, 4, "unknown", true),
            neg(99_000, P, 2, "buy", true),
        ];
        let v = rodar(&l, &negs, None, &json!([]), 1);
        assert_eq!(linha(&v, P)["exec_compra"], 12);
        assert_eq!(linha(&v, P)["exec_desconhecido"], 4);
        assert_eq!(linha(&v, P - TICK)["exec_venda"], 20);
        assert_eq!(v["exec_janela"]["saldo_sats"], 12 - 20);
        assert_eq!(v["ultimo"]["preco_micros"], P);
        assert_eq!(v["ultimo"]["lado"], "compra");
        assert_eq!(linha(&v, P)["ultimo"], true);
    }

    #[test]
    fn variacao_do_repouso_so_onde_era_conhecido() {
        let l = livro();
        let mut antes = BTreeMap::new();
        antes.insert(P - TICK, (2u64, 0u64)); // compra tinha 2, agora 5
        antes.insert(P, (0, 8));              // venda tinha 8, agora 3
        antes.insert(P + TICK, (0, 9));
        let v = rodar(&l, &[], Some(RepousoAntes { por_preco: &antes, as_of_ms: Some(90_000) }), &json!([]), 1);
        assert_eq!(v["repouso_antes_ms"], 90_000);
        assert_eq!(linha(&v, P - TICK)["d_compra"], 3);
        assert_eq!(linha(&v, P)["d_venda"], -5);
        assert_eq!(linha(&v, P + TICK)["d_venda"], 0);
        // P-2t: hoje conhecido (7), antes fora dos níveis guardados
        assert_eq!(linha(&v, P - 2 * TICK)["d_compra"], Value::Null);
        // sem estado anterior: tudo desconhecido
        let v2 = rodar(&l, &[], None, &json!([]), 1);
        assert_eq!(linha(&v2, P - TICK)["d_compra"], Value::Null);
    }

    #[test]
    fn agrupamento_soma_a_faixa() {
        let w = 100 * TICK;
        // faixa cortando o pior nível conhecido: desconhecida
        let v0 = rodar(&livro(), &[], None, &json!([]), 100);
        assert_eq!(linha(&v0, P - w)["rep_compra"], Value::Null);
        let mut l = Livro::novo();
        l.definir_snapshot(0, &SnapshotLivro {
            last_update_id: 1,
            bids: vec![(P - TICK, 5), (P - 2 * TICK, 7), (P - 3 * w, 1)],
            asks: vec![(P, 3), (P + TICK, 9), (P + 3 * w, 1)],
        });
        let v = rodar(&l, &[neg(99_000, P + TICK, 7, "buy", true)], None, &json!([]), 100);
        // faixa de 1 USDT: [P - 1 USDT, P) tem as duas compras; [P, P + 1) as duas vendas
        assert_eq!(v["passo_micros"], w);
        assert_eq!(linha(&v, P - w)["rep_compra"], 12);
        assert_eq!(linha(&v, P)["rep_venda"], 12);
        assert_eq!(linha(&v, P - 2 * w)["rep_compra"], 0);
        assert_eq!(linha(&v, P + 2 * w)["rep_venda"], 0);
        // a faixa do pior nível de venda vai além dele: desconhecida
        assert_eq!(linha(&v, P + 3 * w)["rep_venda"], Value::Null);
        assert_eq!(linha(&v, P)["exec_compra"], 7);
        assert_eq!(linha(&v, P - w)["melhor_compra"], true);
        assert_eq!(linha(&v, P)["melhor_venda"], true);
    }

    #[test]
    fn marcas_contam_na_faixa_e_na_janela() {
        let l = livro();
        let m = json!([
            {"recep_ms": 95_000, "lado": "venda", "tipo": "absorvida", "livro": "parede", "grande": true, "preco_micros": P - TICK},
            {"recep_ms": 96_000, "lado": "compra", "tipo": "iniciativa", "livro": null, "grande": false, "preco_micros": P},
            {"recep_ms": 10_000, "lado": "compra", "tipo": "iniciativa", "livro": null, "grande": true, "preco_micros": P},
        ]);
        let v = rodar(&l, &[], None, &m, 1);
        let mc = &linha(&v, P - TICK)["marcas"];
        assert_eq!(mc["absorvida"], json!([0, 1]));
        assert_eq!(mc["parede"], json!([0, 1]));
        assert_eq!(mc["grande"], json!([0, 1]));
        assert_eq!(linha(&v, P)["marcas"]["iniciativa"], json!([1, 0])); // a antiga ficou fora
    }

    #[test]
    fn livro_invalido_centra_no_ultimo_negocio() {
        let l = Livro::novo();
        let v = rodar(&l, &[neg(99_000, P, 2, "sell", true)], None, &json!([]), 1);
        assert_eq!(v["estado"], "livro_invalido");
        assert_eq!(linha(&v, P)["rep_compra"], Value::Null);
        assert_eq!(linha(&v, P)["exec_venda"], 2);
        let vazio = rodar(&l, &[], None, &json!([]), 1);
        assert_eq!(vazio["estado"], "sem_dados");
        assert!(validar_passo(100).is_ok());
        assert!(validar_passo(50).is_err());
    }

    #[test]
    fn centro_fixo_desloca_a_escada() {
        let l = livro();
        let v = dom_json(&EntradaDom {
            livro: &l, negocios: &[], agora_ms: Some(100_000), repouso_antes: None,
            marcas: &json!([]), vwap_micros: None, passo_ticks: 1, tick: TICK,
            centro_micros: Some(P + 40 * TICK),
        });
        assert_eq!(v["centro_micros"], P + 40 * TICK);
        assert_eq!(v["topo_micros"], P + (40 + LINHAS as i64) * TICK);
        // o livro ficou abaixo da escada: nenhuma linha é a melhor compra
        assert!(v["linhas"].as_array().unwrap().iter().all(|x| x["melhor_compra"] == false));
        assert_eq!(centro_natural(&l, &[]), Some(P - TICK / 2));
    }

    #[test]
    fn modos_de_centralizacao() {
        let mut c = CentroDom::default();
        assert_eq!(c.escolher(Some(100), Some(0)), Some(100));
        assert!(c.rolar(1, 10).is_err());
        // nunca: fica no primeiro centro, a rolagem mexe, centralizar solta
        c.definir(ModoCentro::Nunca);
        assert_eq!(c.escolher(Some(100), Some(0)), Some(100));
        assert_eq!(c.escolher(Some(500), Some(9_000)), Some(100));
        c.rolar(2, 10).unwrap();
        assert_eq!(c.escolher(Some(500), Some(9_000)), Some(120));
        c.soltar();
        assert_eq!(c.escolher(Some(500), Some(9_000)), Some(500));
        // a cada 5 s do instante exibido; voltar no replay recentraliza
        c.definir(ModoCentro::de("cada", 5).unwrap());
        assert_eq!(c.escolher(Some(100), Some(10_000)), Some(100));
        assert_eq!(c.escolher(Some(200), Some(14_999)), Some(100));
        assert_eq!(c.escolher(Some(300), Some(15_000)), Some(300));
        assert_eq!(c.escolher(Some(400), Some(1_000)), Some(400));
        // sem dados ainda: não prende um centro vazio
        c.soltar();
        assert_eq!(c.escolher(None, Some(2_000)), None);
        assert_eq!(c.escolher(Some(7), Some(2_001)), Some(7));
        assert!(ModoCentro::de("cada", 0).is_err());
        assert!(ModoCentro::de("x", 1).is_err());
        assert_eq!(ModoCentro::de("cada", 3).unwrap().segundos(), Some(3));
    }
}
