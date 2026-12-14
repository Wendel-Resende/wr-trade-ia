//! r59: análises da fita em abas (Times & Trades): Ordem Original,
//! Compradores, Vendedores, Saldo e Evolução no tempo, com filtros de lado,
//! regra de lote, período e corretora.
//!
//! Corretora só existe onde a fonte informa (B3 pela ProfitDLL). Na Binance
//! o campo fica vazio e as abas agrupam pelo **tamanho do negócio** (faixas
//! de financeiro), sempre dizendo isso na resposta. Nada aqui é previsão:
//! descreve o que já foi negociado. Agressor desconhecido entra no volume e
//! fica fora de agressão e saldo de agressão; nunca é inferido.

use crate::fita_mesa::LinhaNegocio;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Regra de lote dos filtros (Igual à, Menor que, Menor/Igual à, Maior que,
/// Maior/Igual à).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegraLote { Igual, Menor, MenorIgual, Maior, MaiorIgual }

impl RegraLote {
    pub fn de(s: &str) -> Option<Self> {
        Some(match s {
            "igual" => Self::Igual,
            "menor" => Self::Menor,
            "menor_igual" => Self::MenorIgual,
            "maior" => Self::Maior,
            "maior_igual" => Self::MaiorIgual,
            _ => return None,
        })
    }
    pub fn nome(self) -> &'static str {
        match self {
            Self::Igual => "igual",
            Self::Menor => "menor",
            Self::MenorIgual => "menor_igual",
            Self::Maior => "maior",
            Self::MaiorIgual => "maior_igual",
        }
    }
    pub fn passa(self, qtd: u64, lote: u64) -> bool {
        match self {
            Self::Igual => qtd == lote,
            Self::Menor => qtd < lote,
            Self::MenorIgual => qtd <= lote,
            Self::Maior => qtd > lote,
            Self::MaiorIgual => qtd >= lote,
        }
    }
}

/// Filtros das abas. Tudo opcional; sem filtro, a sessão inteira.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FiltroAbas {
    /// "buy", "sell" ou "unknown"; None = todos.
    pub lado: Option<&'static str>,
    /// Regra e lote (quantidade × 1e8). Na Ordem Original vale para o total
    /// do grupo; nas outras abas, para cada negócio.
    pub lote: Option<(RegraLote, u64)>,
    /// Só os últimos N ms até o relógio da mesa (60, 30, 15, 5, 1 minuto).
    pub janela_ms: Option<i64>,
    /// "A partir de agora": só negócios recebidos a partir desta hora.
    pub desde_ms: Option<i64>,
    /// Corretora (compradora ou vendedora). Só onde a fonte informa.
    pub corretora: Option<u32>,
}

impl FiltroAbas {
    /// Lê `{side, lot_rule, lot, window_ms, since_ms, broker}` (todas
    /// opcionais). Lote em unidades × 1e8.
    pub fn de_json(v: &Value) -> Result<Self, String> {
        let mut f = Self::default();
        match v.get("side").and_then(|x| x.as_str()).unwrap_or("todos") {
            "todos" | "all" => {}
            "buy" | "compra" => f.lado = Some("buy"),
            "sell" | "venda" => f.lado = Some("sell"),
            "unknown" | "desconhecido" => f.lado = Some("unknown"),
            o => return Err(format!("lado inválido: {o} (use todos, buy, sell ou unknown)")),
        }
        if let Some(l) = v.get("lot") {
            let lote = l.as_u64().ok_or("lote deve ser inteiro (quantidade × 1e8)")?;
            if lote > 0 {
                let r = v.get("lot_rule").and_then(|x| x.as_str()).unwrap_or("maior_igual");
                let regra = RegraLote::de(r).ok_or_else(|| format!(
                    "regra de lote inválida: {r} (igual, menor, menor_igual, maior, maior_igual)"))?;
                f.lote = Some((regra, lote));
            }
        }
        if let Some(j) = v.get("window_ms") {
            let j = j.as_i64().filter(|x| (0..=86_400_000 * 7).contains(x))
                .ok_or("janela deve ser de 0 a 7 dias em ms")?;
            if j > 0 { f.janela_ms = Some(j); }
        }
        if let Some(d) = v.get("since_ms") {
            let d = d.as_i64().ok_or("since_ms deve ser inteiro (epoch ms)")?;
            if d > 0 { f.desde_ms = Some(d); }
        }
        if let Some(c) = v.get("broker") {
            if !c.is_null() {
                let c = c.as_u64().filter(|x| *x <= u32::MAX as u64)
                    .ok_or("corretora deve ser o código numérico")?;
                f.corretora = Some(c as u32);
            }
        }
        Ok(f)
    }

    pub fn json(&self) -> Value {
        json!({
            "side": self.lado.unwrap_or("todos"),
            "lot_rule": self.lote.map(|l| l.0.nome()),
            "lot": self.lote.map(|l| l.1),
            "window_ms": self.janela_ms,
            "since_ms": self.desde_ms,
            "broker": self.corretora,
        })
    }

    fn no_tempo(&self, n: &LinhaNegocio, agora: i64) -> bool {
        self.janela_ms.map_or(true, |j| n.recep_ms > agora - j)
            && self.desde_ms.map_or(true, |d| n.recep_ms >= d)
    }
    fn da_corretora(&self, n: &LinhaNegocio) -> bool {
        self.corretora.map_or(true, |c| n.compradora == Some(c) || n.vendedora == Some(c))
    }
    fn lado_ok(&self, ag: &str) -> bool { self.lado.map_or(true, |l| l == ag) }
    fn lote_ok(&self, q: u64) -> bool { self.lote.map_or(true, |(r, l)| r.passa(q, l)) }

    /// Negócio passa em todos os filtros (aba Negócios, Compradores...).
    pub fn passa(&self, n: &LinhaNegocio, agora: i64) -> bool {
        self.no_tempo(n, agora) && self.da_corretora(n) && self.lado_ok(n.agressor) && self.lote_ok(n.qtd_sats)
    }
}

/// Hora da execução na bolsa (`T` da Binance); sem ela, a de recepção.
pub fn hora_bolsa(n: &LinhaNegocio) -> i64 { n.t_ms.unwrap_or(n.recep_ms) }

/// Financeiro do negócio em milionésimos da moeda de cotação.
pub fn financeiro(n: &LinhaNegocio) -> i128 { n.preco_micros as i128 * n.qtd_sats as i128 / 100_000_000 }

/// Corretora do lado agressor (compradora numa compra, vendedora numa venda).
fn corretora_agressora(n: &LinhaNegocio) -> Option<u32> {
    match n.agressor { "buy" => n.compradora, "sell" => n.vendedora, _ => None }
}

/// Ordem Original: negócios seguidos do mesmo agressor, no mesmo segundo da
/// bolsa (e, onde houver, da mesma corretora agressora), viram uma linha.
#[derive(Clone, Debug, PartialEq)]
pub struct GrupoOrdem {
    pub ini_ms: i64,
    pub fim_ms: i64,
    pub recep_ms: i64,
    pub agressor: &'static str,
    pub corretora: Option<u32>,
    pub n: u32,
    pub qtd_sats: u64,
    pub fin_micros: i128,
    pub preco_ini: i64,
    pub preco_fim: i64,
    pub preco_min: i64,
    pub preco_max: i64,
    pub linha_ini: u64,
    pub linha_fim: u64,
}

impl GrupoOrdem {
    pub fn preco_medio_micros(&self) -> i64 {
        if self.qtd_sats == 0 { 0 } else { (self.fin_micros * 100_000_000 / self.qtd_sats as i128) as i64 }
    }
    pub fn json(&self) -> Value {
        json!({
            "ini_ms": self.ini_ms, "fim_ms": self.fim_ms, "recep_ms": self.recep_ms,
            "agressor": self.agressor, "corretora": self.corretora, "n": self.n,
            "qtd_sats": self.qtd_sats, "fin_micros": self.fin_micros as i64,
            "preco_ini_micros": self.preco_ini, "preco_fim_micros": self.preco_fim,
            "preco_min_micros": self.preco_min, "preco_max_micros": self.preco_max,
            "preco_medio_micros": self.preco_medio_micros(),
            "linha_ini": self.linha_ini, "linha_fim": self.linha_fim,
        })
    }
}

/// Grupos formados na sequência completa (no período e corretora pedidos);
/// lado e regra de lote filtram os grupos prontos, para um negócio do
/// outro lado no meio sempre separar.
pub fn ordem_original(negs: &[LinhaNegocio], f: &FiltroAbas, agora: i64) -> Vec<GrupoOrdem> {
    let mut grupos: Vec<GrupoOrdem> = Vec::new();
    for n in negs.iter().filter(|n| n.conta && f.no_tempo(n, agora) && f.da_corretora(n)) {
        let h = hora_bolsa(n);
        let corr = corretora_agressora(n);
        let fin = financeiro(n);
        if let Some(g) = grupos.last_mut() {
            if g.agressor == n.agressor && g.corretora == corr && g.ini_ms.div_euclid(1000) == h.div_euclid(1000) {
                g.fim_ms = g.fim_ms.max(h);
                g.recep_ms = n.recep_ms;
                g.n += 1;
                g.qtd_sats += n.qtd_sats;
                g.fin_micros += fin;
                g.preco_fim = n.preco_micros;
                g.preco_min = g.preco_min.min(n.preco_micros);
                g.preco_max = g.preco_max.max(n.preco_micros);
                g.linha_fim = n.linha;
                continue;
            }
        }
        grupos.push(GrupoOrdem {
            ini_ms: h, fim_ms: h, recep_ms: n.recep_ms, agressor: n.agressor, corretora: corr, n: 1,
            qtd_sats: n.qtd_sats, fin_micros: fin, preco_ini: n.preco_micros, preco_fim: n.preco_micros,
            preco_min: n.preco_micros, preco_max: n.preco_micros, linha_ini: n.linha, linha_fim: n.linha,
        });
    }
    grupos.retain(|g| f.lado_ok(g.agressor) && f.lote_ok(g.qtd_sats));
    grupos
}

/// Faixas de tamanho do negócio, usadas quando a fonte não informa
/// corretora. Limites em financeiro (milionésimos da cotação) ou em
/// quantidade (× 1e8, contratos na B3).
#[derive(Clone, Debug, PartialEq)]
pub struct Faixas {
    pub por_financeiro: bool,
    pub limites: Vec<i128>,
    pub unidade: String,
}

impl Faixas {
    /// Binance: 100, 1 mil, 10 mil e 100 mil da moeda de cotação. B3:
    /// 1, 5, 10 e 50 contratos.
    pub fn padrao(mercado: &str, cotacao: &str) -> Self {
        if mercado == "b3" {
            Self { por_financeiro: false, limites: vec![2, 5, 10, 50].into_iter().map(|c| c * 100_000_000).collect(),
                   unidade: "contratos".into() }
        } else {
            Self { por_financeiro: true, limites: vec![100, 1_000, 10_000, 100_000].into_iter().map(|v| v * 1_000_000).collect(),
                   unidade: cotacao.to_string() }
        }
    }
    fn valor(&self, n: &LinhaNegocio) -> i128 {
        if self.por_financeiro { financeiro(n) } else { n.qtd_sats as i128 }
    }
    pub fn indice(&self, n: &LinhaNegocio) -> usize {
        let v = self.valor(n);
        self.limites.iter().position(|l| v < *l).unwrap_or(self.limites.len())
    }
    fn fmt(&self, v: i128) -> String {
        let escala = if self.por_financeiro { 1_000_000 } else { 100_000_000 };
        let u = v / escala;
        if u >= 1_000_000 { format!("{} mi", u / 1_000_000) } else if u >= 1_000 { format!("{} mil", u / 1_000) } else { u.to_string() }
    }
    pub fn nomes(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (i, l) in self.limites.iter().enumerate() {
            out.push(if i == 0 { format!("até {}", self.fmt(*l)) } else { format!("{} a {}", self.fmt(self.limites[i - 1]), self.fmt(*l)) });
        }
        if let Some(l) = self.limites.last() { out.push(format!("{} ou mais", self.fmt(*l))); }
        out
    }
}

/// Grupo das abas Compradores, Vendedores, Saldo e Evolução: corretora,
/// onde a fonte informa, ou faixa de tamanho do negócio.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Chave { Corretora(u32), Faixa(usize) }

#[derive(Clone, Debug, Default)]
struct Soma { qtd: u64, fin: i128, n: u64 }
impl Soma {
    fn add(&mut self, n: &LinhaNegocio) { self.qtd += n.qtd_sats; self.fin += financeiro(n); self.n += 1; }
    fn medio(&self) -> i64 { if self.qtd == 0 { 0 } else { (self.fin * 100_000_000 / self.qtd as i128) as i64 } }
}

#[derive(Clone, Debug, Default)]
struct Conta {
    compra: Soma,          // comprou (corretora) ou agrediu comprando (faixa)
    venda: Soma,           // vendeu (corretora) ou agrediu vendendo (faixa)
    agr_compra: u64,
    agr_venda: u64,
    pas_compra: u64,       // comprou parado no livro (só corretora)
    pas_venda: u64,
    desconhecido: u64,     // agressor desconhecido (só faixa)
}

/// A fonte informa corretora em algum negócio desta fatia?
pub fn tem_corretora(negs: &[LinhaNegocio]) -> bool {
    negs.iter().any(|n| n.compradora.is_some() || n.vendedora.is_some())
}

fn contas(negs: &[LinhaNegocio], f: &FiltroAbas, agora: i64, faixas: &Faixas, por_corretora: bool)
          -> (BTreeMap<Chave, Conta>, u64, u64) {
    let mut m: BTreeMap<Chave, Conta> = BTreeMap::new();
    let (mut tot_c, mut tot_v) = (0u64, 0u64);
    for n in negs.iter().filter(|n| n.conta && f.passa(n, agora)) {
        if por_corretora {
            if let Some(c) = n.compradora {
                let e = m.entry(Chave::Corretora(c)).or_default();
                e.compra.add(n);
                match n.agressor { "buy" => e.agr_compra += n.qtd_sats, "sell" => e.pas_compra += n.qtd_sats, _ => {} }
                tot_c += n.qtd_sats;
            }
            if let Some(c) = n.vendedora {
                let e = m.entry(Chave::Corretora(c)).or_default();
                e.venda.add(n);
                match n.agressor { "sell" => e.agr_venda += n.qtd_sats, "buy" => e.pas_venda += n.qtd_sats, _ => {} }
                tot_v += n.qtd_sats;
            }
        } else {
            let e = m.entry(Chave::Faixa(faixas.indice(n))).or_default();
            match n.agressor {
                "buy" => { e.compra.add(n); e.agr_compra += n.qtd_sats; tot_c += n.qtd_sats; }
                "sell" => { e.venda.add(n); e.agr_venda += n.qtd_sats; tot_v += n.qtd_sats; }
                _ => e.desconhecido += n.qtd_sats,
            }
        }
    }
    (m, tot_c, tot_v)
}

fn pct(parte: u64, total: u64) -> f64 {
    if total == 0 { 0.0 } else { (parte as f64 * 10_000.0 / total as f64).round() / 100.0 }
}

fn nome_chave(k: Chave, nomes: &[String]) -> Value {
    match k {
        Chave::Corretora(c) => json!({ "corretora": c }),
        Chave::Faixa(i) => json!({ "faixa": nomes.get(i).cloned().unwrap_or_default(), "faixa_i": i }),
    }
}

/// Abas pedidas pela tela e pelo agente.
pub const ABAS: [&str; 5] = ["ordem_original", "compradores", "vendedores", "saldo", "evolucao"];

/// Resposta de uma aba. `max` limita as linhas (as mais recentes na Ordem
/// Original). `passo_ms` é o passo da Evolução no tempo.
pub fn aba_json(negs: &[LinhaNegocio], aba: &str, f: &FiltroAbas, agora: i64, faixas: &Faixas,
                max: usize, passo_ms: i64) -> Result<Value, String> {
    let por_corretora = tem_corretora(negs);
    let nomes = faixas.nomes();
    let agrupado = if por_corretora {
        json!({ "por": "corretora", "nota": "Corretoras como a fonte informa." })
    } else {
        json!({ "por": "faixa", "unidade": faixas.unidade, "por_financeiro": faixas.por_financeiro,
                "nota": "A fonte não informa corretora (Binance): as abas agrupam pelo tamanho do negócio. \
                         Compradores e Vendedores são os agressores de cada faixa." })
    };
    let max = max.clamp(1, 5000);
    let mut out = match aba {
        "ordem_original" => {
            let g = ordem_original(negs, f, agora);
            let ini = g.len().saturating_sub(max);
            json!({ "total": g.len(), "linhas": g[ini..].iter().map(GrupoOrdem::json).collect::<Vec<_>>(),
                    "nota": "Negócios seguidos do mesmo agressor no mesmo segundo da bolsa viram uma linha. \
                             Mostra o que já foi negociado; não é previsão." })
        }
        "compradores" | "vendedores" => {
            let (m, tc, tv) = contas(negs, f, agora, faixas, por_corretora);
            let compra = aba == "compradores";
            let tot = if compra { tc } else { tv };
            let mut linhas: Vec<(Chave, &Soma)> = m.iter()
                .map(|(k, c)| (*k, if compra { &c.compra } else { &c.venda }))
                .filter(|(_, s)| s.n > 0).collect();
            if por_corretora { linhas.sort_by(|a, b| b.1.qtd.cmp(&a.1.qtd)); }
            json!({ "total_qtd_sats": tot, "linhas": linhas.iter().take(max).map(|(k, s)| {
                let mut v = nome_chave(*k, &nomes);
                v["pct"] = json!(pct(s.qtd, tot));
                v["fin_micros"] = json!(s.fin as i64);
                v["qtd_sats"] = json!(s.qtd);
                v["n"] = json!(s.n);
                v["preco_medio_micros"] = json!(s.medio());
                v
            }).collect::<Vec<_>>() })
        }
        "saldo" => {
            let (m, _, _) = contas(negs, f, agora, faixas, por_corretora);
            let mut linhas: Vec<(Chave, &Conta)> = m.iter().map(|(k, c)| (*k, c)).collect();
            let saldo = |c: &Conta| c.compra.qtd as i128 - c.venda.qtd as i128;
            if por_corretora { linhas.sort_by(|a, b| saldo(b.1).abs().cmp(&saldo(a.1).abs())); }
            json!({ "linhas": linhas.iter().take(max).map(|(k, c)| {
                let mut v = nome_chave(*k, &nomes);
                v["agressao_compra_sats"] = json!(c.agr_compra);
                v["agressao_venda_sats"] = json!(c.agr_venda);
                v["agressao_liquida_sats"] = json!(c.agr_compra as i64 - c.agr_venda as i64);
                if por_corretora {
                    v["passivo_liquido_sats"] = json!(c.pas_compra as i64 - c.pas_venda as i64);
                    v["saldo_sats"] = json!(saldo(c) as i64);
                } else {
                    v["passivo_liquido_sats"] = Value::Null;
                    v["saldo_sats"] = json!(c.agr_compra as i64 - c.agr_venda as i64);
                    v["desconhecido_sats"] = json!(c.desconhecido);
                }
                v
            }).collect::<Vec<_>>(),
            "nota": if por_corretora { "Saldo = comprado − vendido; agressão é quando a corretora tomou a oferta; passivo, quando estava parada no livro." }
                    else { "Saldo da faixa = agressão compradora − vendedora. Sem corretora não há passivo. Agressor desconhecido fica fora do saldo." } })
        }
        "evolucao" => evolucao(negs, f, agora, faixas, por_corretora, &nomes, passo_ms, max.min(10)),
        o => return Err(format!("aba desconhecida: {o} (use {})", ABAS.join(", "))),
    };
    out["aba"] = json!(aba);
    out["agrupado"] = agrupado;
    out["filtro"] = f.json();
    out["relogio_ms"] = json!(agora);
    Ok(out)
}

/// Saldo acumulado ao longo do tempo para os grupos em destaque (maiores
/// saldos em módulo no fim; todas as faixas quando não há corretora).
fn evolucao(negs: &[LinhaNegocio], f: &FiltroAbas, agora: i64, faixas: &Faixas, por_corretora: bool,
            nomes: &[String], passo_ms: i64, destaque: usize) -> Value {
    let passo = passo_ms.clamp(1_000, 86_400_000);
    let sel: Vec<&LinhaNegocio> = negs.iter().filter(|n| n.conta && f.passa(n, agora)).collect();
    // efeito de um negócio no saldo de cada grupo
    let efeitos = |n: &LinhaNegocio| -> Vec<(Chave, i64)> {
        let q = n.qtd_sats as i64;
        if por_corretora {
            let mut v = Vec::new();
            if let Some(c) = n.compradora { v.push((Chave::Corretora(c), q)); }
            if let Some(c) = n.vendedora { v.push((Chave::Corretora(c), -q)); }
            v
        } else {
            match n.agressor {
                "buy" => vec![(Chave::Faixa(faixas.indice(n)), q)],
                "sell" => vec![(Chave::Faixa(faixas.indice(n)), -q)],
                _ => vec![],
            }
        }
    };
    let mut fim: BTreeMap<Chave, i64> = BTreeMap::new();
    for n in &sel { for (k, d) in efeitos(n) { *fim.entry(k).or_default() += d; } }
    let mut chaves: Vec<Chave> = fim.keys().copied().collect();
    if por_corretora {
        chaves.sort_by(|a, b| fim[b].abs().cmp(&fim[a].abs()));
        chaves.truncate(destaque.max(1));
    }
    let mut acum: BTreeMap<Chave, i64> = chaves.iter().map(|k| (*k, 0)).collect();
    let mut pontos: Vec<(i64, Vec<i64>)> = Vec::new();
    for n in &sel {
        let ini = n.recep_ms.div_euclid(passo) * passo;
        for (k, d) in efeitos(n) { if let Some(a) = acum.get_mut(&k) { *a += d; } }
        let valores: Vec<i64> = chaves.iter().map(|k| acum[k]).collect();
        match pontos.last_mut() {
            Some(p) if p.0 == ini => p.1 = valores,
            _ => pontos.push((ini, valores)),
        }
    }
    // até 2000 pontos (os mais recentes)
    let ini = pontos.len().saturating_sub(2000);
    json!({
        "passo_ms": passo,
        "series": chaves.iter().map(|k| nome_chave(*k, nomes)).collect::<Vec<_>>(),
        "pontos": pontos[ini..].iter().map(|(t, v)| json!({ "ms": t, "saldo_sats": v })).collect::<Vec<_>>(),
        "nota": if por_corretora { "Saldo (comprado − vendido) acumulado das corretoras em destaque." }
                else { "Saldo de agressão acumulado por faixa de tamanho do negócio. Não é previsão." },
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    fn neg(linha: u64, recep: i64, t_ms: i64, preco: i64, qtd: u64, ag: &'static str) -> LinhaNegocio {
        LinhaNegocio { linha, t: linha as i64, preco_micros: preco, qtd_sats: qtd, agressor: ag, e_ms: None,
                       t_ms: Some(t_ms), recep_ms: recep, saldo_compra_sats: 0, saldo_venda_sats: 0, conta: true,
                       compradora: None, vendedora: None }
    }
    const P: i64 = 100_000_000; // 100,00
    const U: u64 = 100_000_000; // 1 unidade

    #[test]
    fn regra_de_lote() {
        assert!(RegraLote::Igual.passa(5, 5) && !RegraLote::Igual.passa(4, 5));
        assert!(RegraLote::Menor.passa(4, 5) && !RegraLote::Menor.passa(5, 5));
        assert!(RegraLote::MenorIgual.passa(5, 5) && RegraLote::Maior.passa(6, 5) && RegraLote::MaiorIgual.passa(5, 5));
        for r in ["igual", "menor", "menor_igual", "maior", "maior_igual"] { assert_eq!(RegraLote::de(r).unwrap().nome(), r); }
        assert!(RegraLote::de("x").is_none());
    }

    #[test]
    fn filtros_validados() {
        let f = FiltroAbas::de_json(&json!({"side": "compra", "lot": 300, "lot_rule": "maior", "window_ms": 60000, "broker": 72})).unwrap();
        assert_eq!(f.lado, Some("buy"));
        assert_eq!(f.lote, Some((RegraLote::Maior, 300)));
        assert_eq!((f.janela_ms, f.corretora), (Some(60_000), Some(72)));
        assert_eq!(FiltroAbas::de_json(&json!({"lot": 0})).unwrap(), FiltroAbas::default());
        for ruim in [json!({"side": "x"}), json!({"lot": -1}), json!({"lot": 5, "lot_rule": "quase"}),
                     json!({"window_ms": -5}), json!({"broker": "XP"})] {
            assert!(FiltroAbas::de_json(&ruim).is_err(), "{ruim}");
        }
    }

    #[test]
    fn ordem_original_junta_mesmo_agressor_no_mesmo_segundo() {
        let negs = vec![
            neg(1, 1_000, 10_100, P, U, "buy"),
            neg(2, 1_001, 10_100, P + 10_000, 2 * U, "buy"),     // mesma ordem
            neg(3, 1_002, 10_900, P + 20_000, U, "buy"),         // mesmo segundo
            neg(4, 1_003, 11_000, P + 20_000, U, "buy"),         // outro segundo
            neg(5, 1_004, 11_100, P, 3 * U, "sell"),
            neg(6, 1_005, 11_200, P, U, "buy"),                  // venda no meio separa
            neg(7, 1_006, 11_300, P, U, "unknown"),
        ];
        let g = ordem_original(&negs, &FiltroAbas::default(), 2_000);
        assert_eq!(g.len(), 5);
        assert_eq!((g[0].n, g[0].qtd_sats, g[0].linha_ini, g[0].linha_fim), (3, 4 * U, 1, 3));
        assert_eq!((g[0].preco_ini, g[0].preco_fim, g[0].preco_max), (P, P + 20_000, P + 20_000));
        // médio = (100 + 2×100,01 + 100,02) / 4
        assert_eq!(g[0].preco_medio_micros(), (P * 4 + 40_000) / 4);
        assert_eq!((g[2].agressor, g[2].qtd_sats), ("sell", 3 * U));
        // filtros nos grupos prontos: compra com total ≥ 2
        let f = FiltroAbas { lado: Some("buy"), lote: Some((RegraLote::MaiorIgual, 2 * U)), ..Default::default() };
        let g2 = ordem_original(&negs, &f, 2_000);
        assert_eq!(g2.len(), 1);
        assert_eq!(g2[0].qtd_sats, 4 * U);
        // reenvio não entra
        let mut d: Vec<LinhaNegocio> = (1..=7).map(|i| { let x = &negs[i - 1];
            neg(x.linha, x.recep_ms, x.t_ms.unwrap(), x.preco_micros, x.qtd_sats, x.agressor) }).collect();
        d[1].conta = false;
        assert_eq!(ordem_original(&d, &FiltroAbas::default(), 2_000)[0].qtd_sats, 2 * U);
        // janela: só o último segundo de recepção
        let f = FiltroAbas { janela_ms: Some(3), ..Default::default() };
        assert_eq!(ordem_original(&negs, &f, 1_006).iter().map(|g| g.n).sum::<u32>(), 3);
    }

    #[test]
    fn sem_corretora_agrupa_por_faixa() {
        let fx = Faixas::padrao("binance_spot", "USDT");
        assert_eq!(fx.nomes(), vec!["até 100", "100 a 1 mil", "1 mil a 10 mil", "10 mil a 100 mil", "100 mil ou mais"]);
        let negs = vec![
            neg(1, 1_000, 1_000, P, U / 2, "buy"),        // 50 USDT → faixa 0
            neg(2, 1_001, 1_001, P, 5 * U, "buy"),        // 500 → faixa 1
            neg(3, 1_002, 1_002, P, 20 * U, "sell"),      // 2000 → faixa 2
            neg(4, 1_003, 1_003, P, 2 * U, "sell"),       // 200 → faixa 1
            neg(5, 1_004, 1_004, P, U, "unknown"),        // 100 → faixa 1, fora do saldo
        ];
        let c = aba_json(&negs, "compradores", &FiltroAbas::default(), 2_000, &fx, 100, 60_000).unwrap();
        assert_eq!(c["agrupado"]["por"], "faixa");
        assert_eq!(c["total_qtd_sats"], 11 * U / 2);
        let l = c["linhas"].as_array().unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!((l[1]["faixa"].as_str().unwrap(), l[1]["qtd_sats"].as_u64().unwrap()), ("100 a 1 mil", 5 * U));
        assert_eq!(l[1]["pct"], 90.91);
        let s = aba_json(&negs, "saldo", &FiltroAbas::default(), 2_000, &fx, 100, 60_000).unwrap();
        let f1 = &s["linhas"].as_array().unwrap()[1];
        assert_eq!((f1["saldo_sats"].as_i64().unwrap(), f1["desconhecido_sats"].as_u64().unwrap()), (3 * U as i64, U));
        assert!(f1["passivo_liquido_sats"].is_null());
        let e = aba_json(&negs, "evolucao", &FiltroAbas::default(), 2_000, &fx, 100, 1_000).unwrap();
        assert_eq!(e["series"].as_array().unwrap().len(), 3);
        assert_eq!(e["pontos"].as_array().unwrap().len(), 1);
        assert!(aba_json(&negs, "outra", &FiltroAbas::default(), 0, &fx, 10, 1000).is_err());
        let b3 = Faixas::padrao("b3", "BRL");
        assert_eq!(b3.nomes()[0], "até 2");
    }

    #[test]
    fn com_corretora_soma_por_corretora() {
        let fx = Faixas::padrao("b3", "BRL");
        let mut a = neg(1, 1_000, 1_000, P, 10 * U, "buy");
        a.compradora = Some(3); a.vendedora = Some(72);
        let mut b = neg(2, 1_001, 1_001, P, 4 * U, "sell");
        b.compradora = Some(72); b.vendedora = Some(3);
        let mut c = neg(3, 1_002, 1_002, P, 5 * U, "sell");
        c.compradora = Some(8); c.vendedora = Some(3);
        let negs = vec![a, b, c];
        let s = aba_json(&negs, "saldo", &FiltroAbas::default(), 2_000, &fx, 100, 60_000).unwrap();
        assert_eq!(s["agrupado"]["por"], "corretora");
        let l = s["linhas"].as_array().unwrap();
        // 72: comprou 4 (passivo), vendeu 10 (passivo) → saldo −6
        let c72 = l.iter().find(|x| x["corretora"] == 72).unwrap();
        assert_eq!(c72["saldo_sats"], -6 * U as i64);
        assert_eq!(c72["passivo_liquido_sats"], -6 * U as i64);
        assert_eq!(c72["agressao_liquida_sats"], 0);
        // 3: comprou 10 agredindo, vendeu 9 agredindo → agressão +1
        let c3 = l.iter().find(|x| x["corretora"] == 3).unwrap();
        assert_eq!((c3["agressao_compra_sats"].as_u64().unwrap(), c3["agressao_venda_sats"].as_u64().unwrap()), (10 * U, 9 * U));
        assert_eq!(c3["saldo_sats"], U as i64);
        let v = aba_json(&negs, "vendedores", &FiltroAbas::default(), 2_000, &fx, 100, 60_000).unwrap();
        assert_eq!(v["linhas"][0]["corretora"], 72); // vendeu 10, a 3 vendeu 9
        // filtro de corretora
        let f = FiltroAbas { corretora: Some(8), ..Default::default() };
        let o = aba_json(&negs, "ordem_original", &f, 2_000, &fx, 100, 60_000).unwrap();
        assert_eq!(o["total"], 1);
        assert_eq!(o["linhas"][0]["corretora"], 3); // agressora da venda
        let e = aba_json(&negs, "evolucao", &FiltroAbas::default(), 2_000, &fx, 2, 1_000).unwrap();
        assert_eq!(e["series"].as_array().unwrap().len(), 2);
    }
}
