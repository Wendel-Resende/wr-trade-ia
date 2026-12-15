//! Renko (parte 2): tijolos pela regra "NR" do Tryd/Profit (Nelogica),
//! documentada em ajuda.nelogica.com.br/hc/pt-br/articles/360050333071.
//!
//! Com `N` = número antes do R (≥ 2; 1 vira 2) e `t` = passo de preço:
//! - corpo de cada tijolo = `(N − 1)·t`, igual nos dois sentidos;
//! - mesmo sentido: o próximo fecha quando o preço anda `N·t` a partir do
//!   fechamento anterior (abre `t` além desse fechamento);
//! - reversão: quando o preço anda `(2N − 1)·t` contra o sentido, a partir do
//!   fechamento anterior; o tijolo abre `t` além da abertura anterior.
//!
//! Volume: todo negócio entra no tijolo em formação; o negócio que fecha
//! tijolos entra no primeiro que fecha, e os seguintes fechados pelo mesmo
//! negócio saem como `salto` (o preço passou ali, nenhum negócio aconteceu
//! neles), com volume zero. Agressor só o oficial; desconhecido no volume e
//! fora do saldo; reenvio exato (`conta == false`) fora. Máxima e mínima de
//! cada tijolo são as negociadas enquanto ele se formou (a sombra do Tryd).

use serde::Serialize;

use crate::fita_mesa::LinhaNegocio;
use crate::indicadores_fluxo::FaixaDelta;

pub const N_MIN: i64 = 2;
pub const N_MAX: i64 = 100_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tijolo {
    pub ini_ms: i64,
    pub fim_ms: i64,
    pub o: i64,
    pub c: i64,
    pub max: i64,
    pub min: i64,
    pub alta: bool,
    pub salto: bool,
    pub parcial: bool,
    pub vol_sats: u64,
    pub compra_sats: u64,
    pub venda_sats: u64,
    pub desconhecido_sats: u64,
    pub n: u64,
    /// compra − venda acumulado da sessão no último negócio do tijolo
    pub saldo_acum_sats: i64,
    /// maior e menor delta dentro do tijolo, a partir de zero no início dele
    pub delta_max_sats: i64,
    pub delta_min_sats: i64,
    /// VWAP da sessão no último negócio do tijolo (None sem volume)
    pub vwap_micros: Option<i64>,
}

impl Tijolo {
    pub fn saldo_sats(&self) -> i64 {
        self.compra_sats as i64 - self.venda_sats as i64
    }
}

/// Negócios do tijolo em formação.
#[derive(Debug, Clone, Default)]
struct Formacao {
    vazia: bool,
    ini_ms: i64,
    fim_ms: i64,
    max: i64,
    min: i64,
    vol: u64,
    compra: u64,
    venda: u64,
    desc: u64,
    n: u64,
    faixa: FaixaDelta,
}

#[derive(Debug, Clone)]
pub struct Renko {
    pub n: i64,
    pub tick_micros: i64,
    pub feitos: usize,
    pub tijolos: Vec<Tijolo>,
    /// fechamento e abertura do último tijolo, em passos; sentido 1, −1 ou 0
    fech: Option<i64>,
    abertura: i64,
    sentido: i8,
    form: Formacao,
    soma_pq: i128,
    soma_q: i128,
    saldo_acum: i64,
    vwap: Option<i64>,
}

impl Renko {
    pub fn novo(n: i64, tick_micros: i64) -> Result<Self, String> {
        let n = if n == 1 { 2 } else { n };
        if !(N_MIN..=N_MAX).contains(&n) {
            return Err(format!("Renko fora de {N_MIN}R..{N_MAX}R: {n}R"));
        }
        if tick_micros <= 0 {
            return Err(format!("passo de preço inválido: {tick_micros}"));
        }
        Ok(Self {
            n, tick_micros, feitos: 0, tijolos: Vec::new(),
            fech: None, abertura: 0, sentido: 0,
            form: Formacao { vazia: true, ..Default::default() },
            soma_pq: 0, soma_q: 0, saldo_acum: 0, vwap: None,
        })
    }

    pub fn alimentar(&mut self, neg: &LinhaNegocio) {
        if !neg.conta {
            return;
        }
        // VWAP e saldo da sessão até este negócio
        self.soma_pq += neg.preco_micros as i128 * neg.qtd_sats as i128;
        self.soma_q += neg.qtd_sats as i128;
        self.vwap = if self.soma_q > 0 { Some((self.soma_pq / self.soma_q) as i64) } else { None };
        self.saldo_acum = neg.saldo_compra_sats as i64 - neg.saldo_venda_sats as i64;
        self.somar(neg);
        let p = neg.preco_micros.div_euclid(self.tick_micros);
        let Some(mut fech) = self.fech else {
            // primeiro negócio: referência do primeiro tijolo
            self.fech = Some(p);
            self.abertura = p;
            self.parcial(neg.preco_micros);
            return;
        };
        let (n, rev) = (self.n, 2 * self.n - 1);
        let mut primeiro = true;
        loop {
            let (abre, fecha, alta) = if (self.sentido >= 0) && p >= fech + n {
                (fech + 1, fech + n, true)
            } else if (self.sentido <= 0) && p <= fech - n {
                (fech - 1, fech - n, false)
            } else if self.sentido == 1 && p <= fech - rev {
                (self.abertura - 1, fech - rev, false)
            } else if self.sentido == -1 && p >= fech + rev {
                (self.abertura + 1, fech + rev, true)
            } else {
                break;
            };
            let (o, c) = (abre * self.tick_micros, fecha * self.tick_micros);
            let t = if primeiro {
                let f = std::mem::replace(&mut self.form, Formacao { vazia: true, ..Default::default() });
                // a sombra não passa do fechamento no sentido do tijolo (além
                // dele o negócio já é do tijolo seguinte)
                let (max, min) = if alta { (f.max.min(c), f.min.min(o)) } else { (f.max.max(o), f.min.max(c)) };
                Tijolo {
                    ini_ms: f.ini_ms, fim_ms: f.fim_ms, o, c, max, min, alta, salto: false, parcial: false,
                    vol_sats: f.vol, compra_sats: f.compra, venda_sats: f.venda, desconhecido_sats: f.desc, n: f.n,
                    saldo_acum_sats: self.saldo_acum, vwap_micros: self.vwap,
                    delta_max_sats: f.faixa.max, delta_min_sats: f.faixa.min,
                }
            } else {
                Tijolo {
                    ini_ms: neg.recep_ms, fim_ms: neg.recep_ms, o, c, max: o.max(c), min: o.min(c), alta,
                    salto: true, parcial: false, vol_sats: 0, compra_sats: 0, venda_sats: 0, desconhecido_sats: 0,
                    n: 0, saldo_acum_sats: self.saldo_acum, vwap_micros: self.vwap,
                    delta_max_sats: 0, delta_min_sats: 0,
                }
            };
            if matches!(self.tijolos.last(), Some(x) if x.parcial) {
                self.tijolos.pop();
            }
            self.tijolos.push(t);
            fech = fecha;
            self.fech = Some(fecha);
            self.abertura = abre;
            self.sentido = if alta { 1 } else { -1 };
            primeiro = false;
        }
        if !self.form.vazia {
            self.parcial(neg.preco_micros);
        }
    }

    fn somar(&mut self, neg: &LinhaNegocio) {
        let f = &mut self.form;
        if f.vazia {
            *f = Formacao { vazia: false, ini_ms: neg.recep_ms, max: neg.preco_micros, min: neg.preco_micros, ..Default::default() };
        }
        f.fim_ms = f.fim_ms.max(neg.recep_ms);
        f.max = f.max.max(neg.preco_micros);
        f.min = f.min.min(neg.preco_micros);
        f.vol += neg.qtd_sats;
        f.n += 1;
        f.faixa.somar(neg.agressor, neg.qtd_sats);
        match neg.agressor {
            "buy" => f.compra += neg.qtd_sats,
            "sell" => f.venda += neg.qtd_sats,
            _ => f.desc += neg.qtd_sats,
        }
    }

    /// tijolo em formação: do fechamento anterior até o último preço
    fn parcial(&mut self, preco: i64) {
        if matches!(self.tijolos.last(), Some(x) if x.parcial) {
            self.tijolos.pop();
        }
        let f = &self.form;
        let o = self.fech.unwrap_or(0) * self.tick_micros;
        self.tijolos.push(Tijolo {
            ini_ms: f.ini_ms, fim_ms: f.fim_ms, o, c: preco, max: f.max.max(o), min: f.min.min(o),
            alta: preco >= o, salto: false, parcial: true,
            vol_sats: f.vol, compra_sats: f.compra, venda_sats: f.venda, desconhecido_sats: f.desc, n: f.n,
            saldo_acum_sats: self.saldo_acum, vwap_micros: self.vwap,
            delta_max_sats: f.faixa.max, delta_min_sats: f.faixa.min,
        });
    }

    /// Lê os negócios da lista a partir de `feitos`. Se a lista encolheu
    /// (sessão nova), recomeça do zero.
    pub fn atualizar(&mut self, negocios: &[LinhaNegocio]) {
        if negocios.len() < self.feitos {
            *self = Renko::novo(self.n, self.tick_micros).expect("configuração já validada");
        }
        for neg in &negocios[self.feitos..] {
            self.alimentar(neg);
        }
        self.feitos = negocios.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// mini índice: passo de 5 pontos; preços em pontos × 1e6 (micros)
    const T: i64 = 5_000_000;
    const P: i64 = 1_000_000;

    fn neg(i: u64, pontos: i64, qtd: u64, ag: &'static str, sc: u64, sv: u64) -> LinhaNegocio {
        LinhaNegocio {
            linha: i, t: i as i64, preco_micros: pontos * P, qtd_sats: qtd, agressor: ag,
            e_ms: None, t_ms: None, recep_ms: 1_000 + i as i64 * 10,
            saldo_compra_sats: sc, saldo_venda_sats: sv, conta: true,
            compradora: None, vendedora: None,
        }
    }
    fn fechados(r: &Renko) -> Vec<&Tijolo> {
        r.tijolos.iter().filter(|t| !t.parcial).collect()
    }
    fn oc(t: &Tijolo) -> (i64, i64) {
        (t.o / P, t.c / P)
    }

    #[test]
    fn cinco_r_corpo_vinte_novo_a_vinte_e_cinco() {
        let mut r = Renko::novo(5, T).unwrap();
        r.atualizar(&[neg(1, 100000, 1, "buy", 1, 0), neg(2, 100025, 1, "buy", 2, 0)]);
        let f = fechados(&r);
        assert_eq!(f.len(), 1);
        assert_eq!(oc(f[0]), (100005, 100025));
        assert!(f[0].alta);
        let mut negs = vec![neg(1, 100000, 1, "buy", 1, 0), neg(2, 100025, 1, "buy", 2, 0), neg(3, 100049, 1, "buy", 3, 0)];
        let mut r = Renko::novo(5, T).unwrap();
        r.atualizar(&negs);
        assert_eq!(fechados(&r).len(), 1, "100049 não chega a 25 pontos do fechamento");
        negs.push(neg(4, 100050, 1, "buy", 4, 0));
        r.atualizar(&negs);
        let f = fechados(&r);
        assert_eq!(f.len(), 2);
        assert_eq!(oc(f[1]), (100030, 100050));
    }

    #[test]
    fn reversao_a_quarenta_e_cinco() {
        let mut negs = vec![neg(1, 100000, 1, "buy", 1, 0), neg(2, 100025, 1, "buy", 2, 0)];
        negs.push(neg(3, 99985, 1, "sell", 2, 1));
        let mut r = Renko::novo(5, T).unwrap();
        r.atualizar(&negs);
        assert_eq!(fechados(&r).len(), 1, "40 pontos contra não revertem");
        negs.push(neg(4, 99980, 1, "sell", 2, 2));
        r.atualizar(&negs);
        let f = fechados(&r);
        assert_eq!(f.len(), 2);
        assert_eq!(oc(f[1]), (100000, 99980));
        assert!(!f[1].alta);
    }

    #[test]
    fn um_r_vira_dois() {
        assert_eq!(Renko::novo(1, T).unwrap().n, 2);
        assert!(Renko::novo(0, T).is_err());
        assert!(Renko::novo(5, 0).is_err());
        assert!(Renko::novo(N_MAX + 1, T).is_err());
    }

    #[test]
    fn volume_vai_para_o_tijolo_que_fecha_e_salto_sem_volume() {
        let mut r = Renko::novo(5, T).unwrap();
        r.atualizar(&[
            neg(1, 100000, 3, "buy", 3, 0),
            neg(2, 100010, 2, "sell", 3, 2),
            neg(3, 100075, 1, "buy", 4, 2), // anda 75 = 3 tijolos de uma vez
        ]);
        let f = fechados(&r);
        assert_eq!(f.len(), 3);
        assert_eq!((f[0].compra_sats, f[0].venda_sats, f[0].salto), (4, 2, false));
        for t in &f[1..] {
            assert!(t.salto);
            assert_eq!(t.vol_sats, 0);
        }
        assert_eq!(oc(f[2]), (100055, 100075));
        assert!(r.tijolos.iter().all(|t| !t.parcial), "o negócio que fechou não deixa formação");
    }

    #[test]
    fn agressor_oficial_e_desconhecido() {
        let mut r = Renko::novo(5, T).unwrap();
        let mut reenvio = neg(4, 100010, 50, "buy", 99, 99);
        reenvio.conta = false;
        r.atualizar(&[
            neg(1, 100000, 3, "buy", 3, 0),
            neg(2, 100005, 2, "sell", 3, 2),
            neg(3, 100010, 7, "unknown", 3, 2),
            reenvio,
            neg(5, 100025, 1, "buy", 4, 2),
        ]);
        let t = fechados(&r)[0];
        assert_eq!((t.compra_sats, t.venda_sats, t.desconhecido_sats, t.vol_sats, t.n), (4, 2, 7, 13, 4));
        assert_eq!(t.saldo_sats(), 2);
    }

    #[test]
    fn saldo_acum_e_vwap_no_fim_do_tijolo() {
        let mut r = Renko::novo(5, T).unwrap();
        r.atualizar(&[neg(1, 100000, 1, "buy", 10, 4), neg(2, 100025, 3, "sell", 10, 7)]);
        let t = fechados(&r)[0];
        assert_eq!(t.saldo_acum_sats, 3);
        // (100000·1 + 100025·3) / 4 = 100018,75 pontos → piso em micros
        assert_eq!(t.vwap_micros, Some((100000 * P + 100025 * 3 * P) / 4));
    }

    #[test]
    fn delta_maximo_e_minimo_dentro_do_tijolo() {
        let mut r = Renko::novo(5, T).unwrap();
        r.atualizar(&[
            neg(1, 100000, 10, "buy", 10, 0),
            neg(2, 100005, 30, "sell", 10, 30),
            neg(3, 100010, 99, "unknown", 10, 30),
            neg(4, 100075, 25, "buy", 35, 30), // fecha um tijolo e dois de salto
            neg(5, 100080, 4, "sell", 35, 34), // formação nova: recomeça de zero
        ]);
        let f = fechados(&r);
        assert_eq!((f[0].saldo_sats(), f[0].delta_max_sats, f[0].delta_min_sats), (5, 10, -20));
        assert!(f[1..].iter().all(|t| t.salto && t.delta_max_sats == 0 && t.delta_min_sats == 0 && t.saldo_acum_sats == 5));
        let p = r.tijolos.last().unwrap();
        assert!(p.parcial);
        assert_eq!((p.saldo_sats(), p.delta_max_sats, p.delta_min_sats, p.saldo_acum_sats), (-4, 0, -4, 1));
    }

    #[test]
    fn preco_fora_da_grade_arredonda() {
        let mut r = Renko::novo(5, T).unwrap();
        r.atualizar(&[neg(1, 100000, 1, "buy", 1, 0), neg(2, 100027, 1, "buy", 2, 0)]);
        assert_eq!(oc(fechados(&r)[0]), (100005, 100025));
    }

    #[test]
    fn sombra_e_a_maxima_e_minima_negociadas() {
        let mut r = Renko::novo(5, T).unwrap();
        r.atualizar(&[neg(1, 100000, 1, "buy", 1, 0), neg(2, 99990, 1, "sell", 1, 1), neg(3, 100025, 1, "buy", 2, 1)]);
        let t = fechados(&r)[0];
        assert_eq!((t.min / P, t.max / P), (99990, 100025));
    }

    #[test]
    fn trocar_n_refaz_desde_o_inicio() {
        let negs: Vec<_> = (0..200).map(|i| neg(i, 100000 + ((i as i64 * 37) % 200) - 100, 1, if i % 3 == 0 { "sell" } else { "buy" }, i, i / 3)).collect();
        let mut a = Renko::novo(5, T).unwrap();
        a.atualizar(&negs);
        let mut b = Renko::novo(10, T).unwrap();
        b.atualizar(&negs);
        let mut a2 = Renko::novo(5, T).unwrap();
        a2.atualizar(&negs);
        assert_eq!(a.tijolos, a2.tijolos, "determinístico");
        assert_ne!(a.tijolos.len(), b.tijolos.len());
        a.atualizar(&negs[..10]); // lista menor = sessão nova: recomeça
        let mut c = Renko::novo(5, T).unwrap();
        c.atualizar(&negs[..10]);
        assert_eq!(a.tijolos, c.tijolos);
    }

    #[test]
    fn soma_dos_tijolos_bate_com_a_fita() {
        let negs: Vec<_> = (0..300).map(|i| neg(i, 100000 + ((i as i64 * 53) % 400) - 200, 1 + i % 4, ["buy", "sell", "unknown"][i as usize % 3], 0, 0)).collect();
        let mut r = Renko::novo(3, T).unwrap();
        r.atualizar(&negs);
        let c: u64 = r.tijolos.iter().map(|t| t.compra_sats).sum();
        let v: u64 = r.tijolos.iter().map(|t| t.venda_sats).sum();
        let ec: u64 = negs.iter().filter(|n| n.agressor == "buy").map(|n| n.qtd_sats).sum();
        let ev: u64 = negs.iter().filter(|n| n.agressor == "sell").map(|n| n.qtd_sats).sum();
        assert_eq!((c, v), (ec, ev));
    }
}
