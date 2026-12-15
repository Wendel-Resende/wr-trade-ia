//! Indicadores de fluxo por vela (r57): saldo de agressão por tipo de
//! volume, saldo acumulado com regra de zerar, Força de Agressão com médias
//! e calculadora de pivot.
//!
//! Regras (comportamento estudado nas plataformas profissionais, código
//! próprio):
//! - delta da vela = compra − venda no tipo de volume escolhido
//!   (Financeiro, Quantidade ou Negócios). Agressor desconhecido fica fora
//!   do delta (entra só no volume total). Nunca inferido por candle.
//! - saldo acumulado: começa no delta da primeira vela e soma o delta de
//!   cada vela seguinte; zera quando muda o dia (Diário), o ano (Anual) ou
//!   nunca (Total). Automático: gráfico intradiário zera por dia, diário ou
//!   maior zera por ano. O dia é contado no fuso informado.
//! - Força de Agressão: compradores, vendedores e saldo por vela, com média
//!   opcional (Aritmética, Exponencial, Welles Wilder, Ponderada).
//!
//! Tudo descreve o que já aconteceu; não é previsão nem recomendação.

use chrono::{Datelike, TimeZone, Utc};
use serde_json::{json, Value};

use crate::fita_mesa::LinhaNegocio;

/// Satoshis (ou unidades × 10⁸) por unidade de quantidade.
const UNIDADE_QTD: i128 = 100_000_000;
const DIA_MS: i64 = 86_400_000;

/// Vela com o fluxo separado por lado do agressor.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VelaFluxo {
    pub ini_ms: i64,
    pub o: i64,
    pub h: i64,
    pub l: i64,
    pub c: i64,
    pub qtd_total: u64,
    pub compra_qtd: u64,
    pub venda_qtd: u64,
    /// Financeiro em micros da moeda de cotação (preço × quantidade).
    pub compra_fin: i128,
    pub venda_fin: i128,
    pub compra_n: u64,
    pub venda_n: u64,
    pub n: u64,
}

/// Caminho do delta (compra − venda) DENTRO de uma barra, negócio a negócio,
/// partindo de zero no início dela: saldo no fim, máximo (≥ 0) e mínimo
/// (≤ 0). É o que dá a sombra dos candles do Cumulative Delta; não pode ser
/// deduzido da compra e da venda totais da barra.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FaixaDelta {
    pub saldo: i64,
    pub max: i64,
    pub min: i64,
}

impl FaixaDelta {
    /// Soma um negócio; agressor desconhecido não mexe no delta.
    pub fn somar(&mut self, agressor: &str, qtd_sats: u64) {
        match agressor {
            "buy" => self.saldo += qtd_sats as i64,
            "sell" => self.saldo -= qtd_sats as i64,
            _ => return,
        }
        self.max = self.max.max(self.saldo);
        self.min = self.min.min(self.saldo);
    }

    /// Junta a barra seguinte (ex.: velas de 1 s formando a de 1 min).
    pub fn juntar(&mut self, seguinte: &FaixaDelta) {
        self.max = self.max.max(self.saldo + seguinte.max);
        self.min = self.min.min(self.saldo + seguinte.min);
        self.saldo += seguinte.saldo;
    }
}

/// Velas do período pela hora de recepção de cada negócio (mesmo critério
/// dos candles da mesa). Reenvio exato (`conta == false`) fica fora.
pub fn velas_da_fita(negocios: &[LinhaNegocio], periodo_ms: i64) -> Vec<VelaFluxo> {
    let periodo = periodo_ms.max(1);
    let mut out: Vec<VelaFluxo> = Vec::new();
    for n in negocios.iter().filter(|n| n.conta) {
        let ini = n.recep_ms.div_euclid(periodo) * periodo;
        if out.last().map_or(true, |v| v.ini_ms != ini) {
            // a fita vem na ordem de recepção; se voltar no tempo, junta na vela certa
            if let Some(i) = out.iter().position(|v| v.ini_ms == ini) {
                somar(&mut out[i], n);
                continue;
            }
            out.push(VelaFluxo { ini_ms: ini, o: n.preco_micros, h: n.preco_micros, l: n.preco_micros,
                                 c: n.preco_micros, ..Default::default() });
            out.sort_by_key(|v| v.ini_ms);
            let i = out.iter().position(|v| v.ini_ms == ini).unwrap_or(0);
            somar(&mut out[i], n);
            continue;
        }
        let i = out.len() - 1;
        somar(&mut out[i], n);
    }
    out
}

fn somar(v: &mut VelaFluxo, n: &LinhaNegocio) {
    v.h = v.h.max(n.preco_micros);
    v.l = v.l.min(n.preco_micros);
    v.c = n.preco_micros;
    v.qtd_total += n.qtd_sats;
    v.n += 1;
    let fin = n.preco_micros as i128 * n.qtd_sats as i128 / UNIDADE_QTD;
    match n.agressor {
        "buy" => { v.compra_qtd += n.qtd_sats; v.compra_fin += fin; v.compra_n += 1; }
        "sell" => { v.venda_qtd += n.qtd_sats; v.venda_fin += fin; v.venda_n += 1; }
        _ => {} // desconhecido: volume sim, saldo não
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoVolume { Financeiro, Quantidade, Negocios }

impl TipoVolume {
    pub fn de(s: &str) -> Option<Self> {
        match s {
            "financeiro" => Some(Self::Financeiro),
            "quantidade" => Some(Self::Quantidade),
            "negocios" => Some(Self::Negocios),
            _ => None,
        }
    }
    pub fn nome(self) -> &'static str {
        match self { Self::Financeiro => "financeiro", Self::Quantidade => "quantidade", Self::Negocios => "negocios" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acumulo { Automatico, Diario, Anual, Total }

impl Acumulo {
    pub fn de(s: &str) -> Option<Self> {
        match s {
            "automatico" => Some(Self::Automatico),
            "diario" => Some(Self::Diario),
            "anual" => Some(Self::Anual),
            "total" => Some(Self::Total),
            _ => None,
        }
    }
    /// Regra efetiva: Automático vira Diário no intradiário e Anual no
    /// diário ou maior.
    pub fn efetivo(self, periodo_ms: i64) -> Self {
        match self {
            Self::Automatico if periodo_ms < DIA_MS => Self::Diario,
            Self::Automatico => Self::Anual,
            x => x,
        }
    }
    pub fn nome(self) -> &'static str {
        match self { Self::Automatico => "automatico", Self::Diario => "diario", Self::Anual => "anual", Self::Total => "total" }
    }
}

/// (compradores, vendedores) da vela no tipo de volume.
pub fn lados(v: &VelaFluxo, tipo: TipoVolume) -> (i128, i128) {
    match tipo {
        TipoVolume::Financeiro => (v.compra_fin, v.venda_fin),
        TipoVolume::Quantidade => (v.compra_qtd as i128, v.venda_qtd as i128),
        TipoVolume::Negocios => (v.compra_n as i128, v.venda_n as i128),
    }
}

pub fn delta(v: &VelaFluxo, tipo: TipoVolume) -> i128 {
    let (c, s) = lados(v, tipo);
    c - s
}

/// Chave do período de acúmulo no fuso: dia (epoch-dia local) ou ano.
fn chave_acumulo(ini_ms: i64, regra: Acumulo, fuso_ms: i64) -> i64 {
    let local = ini_ms + fuso_ms;
    match regra {
        Acumulo::Diario => local.div_euclid(DIA_MS),
        Acumulo::Anual => Utc.timestamp_millis_opt(local).single().map_or(0, |d| d.year() as i64),
        _ => 0,
    }
}

/// Saldo acumulado de agressão vela a vela, zerando conforme a regra.
pub fn saldo_acumulado(velas: &[VelaFluxo], tipo: TipoVolume, acumulo: Acumulo,
                       periodo_ms: i64, fuso_ms: i64) -> Vec<i128> {
    let regra = acumulo.efetivo(periodo_ms);
    let mut out = Vec::with_capacity(velas.len());
    let mut acc: i128 = 0;
    let mut chave_ant: Option<i64> = None;
    for v in velas {
        let k = chave_acumulo(v.ini_ms, regra, fuso_ms);
        let zera = regra != Acumulo::Total && chave_ant.is_some_and(|a| a != k);
        acc = if chave_ant.is_none() || zera { delta(v, tipo) } else { acc + delta(v, tipo) };
        chave_ant = Some(k);
        out.push(acc);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoMedia { Aritmetica, Exponencial, Wilder, Ponderada }

impl TipoMedia {
    pub fn de(s: &str) -> Option<Self> {
        match s {
            "aritmetica" => Some(Self::Aritmetica),
            "exponencial" => Some(Self::Exponencial),
            "wilder" => Some(Self::Wilder),
            "ponderada" => Some(Self::Ponderada),
            _ => None,
        }
    }

    pub fn nome(self) -> &'static str {
        match self {
            Self::Aritmetica => "aritmetica",
            Self::Exponencial => "exponencial",
            Self::Wilder => "wilder",
            Self::Ponderada => "ponderada",
        }
    }
}

/// Média móvel da série; `None` até juntar `n` valores. Exponencial e
/// Wilder começam pela média aritmética das `n` primeiras.
pub fn media_movel(serie: &[f64], tipo: TipoMedia, n: usize) -> Vec<Option<f64>> {
    let n = n.max(1);
    let mut out = vec![None; serie.len()];
    if serie.len() < n {
        return out;
    }
    match tipo {
        TipoMedia::Aritmetica => {
            let mut s: f64 = serie[..n].iter().sum();
            out[n - 1] = Some(s / n as f64);
            for i in n..serie.len() {
                s += serie[i] - serie[i - n];
                out[i] = Some(s / n as f64);
            }
        }
        TipoMedia::Ponderada => {
            let peso = (n * (n + 1) / 2) as f64;
            for i in n - 1..serie.len() {
                let s: f64 = (0..n).map(|k| serie[i + 1 - n + k] * (k + 1) as f64).sum();
                out[i] = Some(s / peso);
            }
        }
        TipoMedia::Exponencial | TipoMedia::Wilder => {
            let a = if tipo == TipoMedia::Exponencial { 2.0 / (n as f64 + 1.0) } else { 1.0 / n as f64 };
            let mut m = serie[..n].iter().sum::<f64>() / n as f64;
            out[n - 1] = Some(m);
            for i in n..serie.len() {
                m += a * (serie[i] - m);
                out[i] = Some(m);
            }
        }
    }
    out
}

/// Pontos de pivot (suporte e resistência) do período anterior.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pivot { pub pp: f64, pub r1: f64, pub r2: f64, pub r3: f64, pub s1: f64, pub s2: f64, pub s3: f64 }

/// Clássico: PP = (Máx + Mín + Fech)/3, ou (Abe + Máx + Mín + Fech)/4 com
/// `com_abertura`. R1 = 2PP − Mín, S1 = 2PP − Máx, R2 = PP + (Máx − Mín),
/// S2 = PP − (Máx − Mín), R3 = Máx + 2(PP − Mín), S3 = Mín − 2(Máx − PP).
pub fn pivot(o: f64, h: f64, l: f64, c: f64, com_abertura: bool) -> Pivot {
    let pp = if com_abertura { (o + h + l + c) / 4.0 } else { (h + l + c) / 3.0 };
    Pivot {
        pp,
        r1: 2.0 * pp - l, s1: 2.0 * pp - h,
        r2: pp + (h - l), s2: pp - (h - l),
        r3: h + 2.0 * (pp - l), s3: l - 2.0 * (h - pp),
    }
}

/// Opções do pedido de indicadores (MCP `flow.indicators`).
#[derive(Debug, Clone, Copy)]
pub struct OpcoesIndicadores {
    pub periodo_ms: i64,
    pub tipo: TipoVolume,
    pub acumulo: Acumulo,
    pub media: Option<(TipoMedia, usize)>,
    pub fuso_ms: i64,
    pub max_velas: usize,
}

/// JSON das velas com delta, saldo acumulado e Força de Agressão (as
/// `max_velas` mais recentes; o acumulado conta desde a primeira).
pub fn indicadores_json(velas: &[VelaFluxo], op: &OpcoesIndicadores) -> Value {
    let acc = saldo_acumulado(velas, op.tipo, op.acumulo, op.periodo_ms, op.fuso_ms);
    let (cs, vs): (Vec<f64>, Vec<f64>) = velas.iter().map(|v| { let (c, s) = lados(v, op.tipo); (c as f64, s as f64) }).unzip();
    let ss: Vec<f64> = cs.iter().zip(&vs).map(|(c, s)| c - s).collect();
    let medias = op.media.map(|(t, n)| (media_movel(&cs, t, n), media_movel(&vs, t, n), media_movel(&ss, t, n)));
    let ini = velas.len().saturating_sub(op.max_velas);
    let lista: Vec<Value> = (ini..velas.len()).map(|i| {
        let v = &velas[i];
        let (c, s) = lados(v, op.tipo);
        let mut o = json!({
            "ini_ms": v.ini_ms, "o_micros": v.o, "h_micros": v.h, "l_micros": v.l, "c_micros": v.c,
            "volume_total": v.qtd_total, "negocios": v.n,
            "compradores": c.to_string(), "vendedores": s.to_string(),
            "delta": (c - s).to_string(), "saldo_acumulado": acc[i].to_string(),
        });
        if let Some((mc, mv, ms)) = &medias {
            o["media_compradores"] = json!(mc[i]); o["media_vendedores"] = json!(mv[i]); o["media_saldo"] = json!(ms[i]);
        }
        o
    }).collect();
    json!({
        "periodo_ms": op.periodo_ms,
        "tipo_volume": op.tipo.nome(),
        "acumulo": op.acumulo.nome(),
        "acumulo_efetivo": op.acumulo.efetivo(op.periodo_ms).nome(),
        "unidade": match op.tipo {
            TipoVolume::Financeiro => "micros da moeda de cotação",
            TipoVolume::Quantidade => "quantidade × 10^8",
            TipoVolume::Negocios => "negócios",
        },
        "velas_total": velas.len(),
        "velas": lista,
        "nota": "Descreve o fluxo já negociado; agressor desconhecido fica fora do saldo. Não é previsão nem recomendação.",
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    fn neg(recep: i64, preco: i64, qtd: u64, agr: &'static str, conta: bool) -> LinhaNegocio {
        LinhaNegocio { linha: 0, t: recep, preco_micros: preco, qtd_sats: qtd, agressor: agr, e_ms: None, t_ms: None,
                       recep_ms: recep, saldo_compra_sats: 0, saldo_venda_sats: 0, conta,
                       compradora: None, vendedora: None }
    }

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../tests/dados/indicadores_fluxo.json")).unwrap()
    }

    #[test]
    fn velas_por_lado_sem_reenvio_e_desconhecido_fora_do_saldo() {
        let ns = vec![
            neg(1_000, 100_000_000, 200_000_000, "buy", true),
            neg(1_500, 101_000_000, 100_000_000, "sell", true),
            neg(1_600, 101_000_000, 100_000_000, "sell", false), // reenvio
            neg(1_700, 99_000_000, 50_000_000, "unknown", true),
            neg(2_100, 102_000_000, 100_000_000, "buy", true),
        ];
        let v = velas_da_fita(&ns, 1_000);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].o, v[0].h, v[0].l, v[0].c), (100_000_000, 101_000_000, 99_000_000, 99_000_000));
        assert_eq!((v[0].compra_qtd, v[0].venda_qtd, v[0].qtd_total, v[0].n), (200_000_000, 100_000_000, 350_000_000, 3));
        assert_eq!((v[0].compra_fin, v[0].venda_fin), (200_000_000, 101_000_000));
        assert_eq!((v[0].compra_n, v[0].venda_n), (1, 1));
        assert_eq!(delta(&v[0], TipoVolume::Negocios), 0);
        assert_eq!(delta(&v[0], TipoVolume::Quantidade), 100_000_000);
        assert_eq!(v[1].ini_ms, 2_000);
    }

    // a mesma fixture confere a conta da tela (JS) e a do núcleo
    #[test]
    fn faixa_delta_segue_o_caminho_e_junta_igual() {
        let negs = [("buy", 5u64), ("sell", 8), ("unknown", 100), ("buy", 2), ("sell", 4), ("buy", 12)];
        let mut uma = FaixaDelta::default();
        for (a, q) in negs { uma.somar(a, q); }
        // caminho: 5, −3, −3, −1, −5, 7
        assert_eq!(uma, FaixaDelta { saldo: 7, max: 7, min: -5 });
        // partir em qualquer ponto e juntar dá o mesmo
        for k in 0..=negs.len() {
            let (mut a, mut b) = (FaixaDelta::default(), FaixaDelta::default());
            for (g, q) in &negs[..k] { a.somar(g, *q); }
            for (g, q) in &negs[k..] { b.somar(g, *q); }
            a.juntar(&b);
            assert_eq!(a, uma, "corte em {k}");
        }
    }

    #[test]
    fn fixture_saldo_acumulado_e_forca() {
        let f = fixture();
        let velas: Vec<VelaFluxo> = f["velas"].as_array().unwrap().iter().map(|v| VelaFluxo {
            ini_ms: v["ini_ms"].as_i64().unwrap(),
            compra_qtd: v["vol_buy_sats"].as_u64().unwrap(), venda_qtd: v["vol_sell_sats"].as_u64().unwrap(),
            compra_fin: v["fin_buy_micros"].as_i64().unwrap() as i128, venda_fin: v["fin_sell_micros"].as_i64().unwrap() as i128,
            compra_n: v["n_buy"].as_u64().unwrap(), venda_n: v["n_sell"].as_u64().unwrap(), ..Default::default()
        }).collect();
        let fuso = f["fuso_ms"].as_i64().unwrap();
        for caso in f["casos_saldo"].as_array().unwrap() {
            let tipo = TipoVolume::de(caso["tipo"].as_str().unwrap()).unwrap();
            let acu = Acumulo::de(caso["acumulo"].as_str().unwrap()).unwrap();
            let per = caso["periodo_ms"].as_i64().unwrap();
            let esperado: Vec<i128> = caso["esperado"].as_array().unwrap().iter().map(|x| x.as_i64().unwrap() as i128).collect();
            assert_eq!(saldo_acumulado(&velas, tipo, acu, per, fuso), esperado, "{caso}");
        }
        for caso in f["casos_media"].as_array().unwrap() {
            let serie: Vec<f64> = caso["serie"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
            let t = TipoMedia::de(caso["tipo"].as_str().unwrap()).unwrap();
            let m = media_movel(&serie, t, caso["n"].as_u64().unwrap() as usize);
            let esp: Vec<Option<f64>> = caso["esperado"].as_array().unwrap().iter().map(|x| x.as_f64()).collect();
            assert_eq!(m.len(), esp.len());
            for (a, b) in m.iter().zip(&esp) {
                match (a, b) {
                    (None, None) => {}
                    (Some(a), Some(b)) => assert!((a - b).abs() < 1e-6, "{caso}: {a} != {b}"),
                    _ => panic!("{caso}: {m:?}"),
                }
            }
        }
        let p = &f["pivot"];
        let r = pivot(p["o"].as_f64().unwrap(), p["h"].as_f64().unwrap(), p["l"].as_f64().unwrap(), p["c"].as_f64().unwrap(), false);
        let e = &p["esperado"];
        for (k, x) in [("pp", r.pp), ("r1", r.r1), ("r2", r.r2), ("r3", r.r3), ("s1", r.s1), ("s2", r.s2), ("s3", r.s3)] {
            assert!((x - e[k].as_f64().unwrap()).abs() < 1e-9, "{k}");
        }
        let r4 = pivot(p["o"].as_f64().unwrap(), p["h"].as_f64().unwrap(), p["l"].as_f64().unwrap(), p["c"].as_f64().unwrap(), true);
        assert!((r4.pp - p["pp_com_abertura"].as_f64().unwrap()).abs() < 1e-9);
    }

    #[test]
    fn automatico_segue_o_periodo() {
        assert_eq!(Acumulo::Automatico.efetivo(60_000), Acumulo::Diario);
        assert_eq!(Acumulo::Automatico.efetivo(DIA_MS), Acumulo::Anual);
        assert_eq!(Acumulo::Total.efetivo(60_000), Acumulo::Total);
    }

    #[test]
    fn json_traz_as_medias_e_corta_as_mais_recentes() {
        let ns: Vec<LinhaNegocio> = (0..10).map(|k| neg(k * 1_000, 100_000_000, 100_000_000 * (k as u64 + 1), if k % 3 == 0 { "sell" } else { "buy" }, true)).collect();
        let v = velas_da_fita(&ns, 1_000);
        let op = OpcoesIndicadores { periodo_ms: 1_000, tipo: TipoVolume::Quantidade, acumulo: Acumulo::Total,
                                     media: Some((TipoMedia::Aritmetica, 3)), fuso_ms: 0, max_velas: 4 };
        let j = indicadores_json(&v, &op);
        let l = j["velas"].as_array().unwrap();
        assert_eq!(l.len(), 4);
        assert_eq!(j["velas_total"], 10);
        let soma: i128 = v.iter().map(|x| delta(x, TipoVolume::Quantidade)).sum();
        assert_eq!(l[3]["saldo_acumulado"].as_str().unwrap(), soma.to_string());
        assert!(l[0]["media_saldo"].is_number());
    }
}
