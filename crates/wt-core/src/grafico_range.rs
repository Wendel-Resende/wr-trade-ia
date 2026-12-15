//! Candles de range (r47): velas que fecham pelo tamanho do movimento, não
//! pelo relógio.
//!
//! Regra: uma vela aceita negócios enquanto máxima − mínima ≤ N passos de
//! preço. O negócio que passaria disso fecha a vela atual e abre a próxima
//! no próprio preço. Um salto maior que N passos não cria velas no meio:
//! nenhuma vela é inventada sem negócio. A vela em formação fica marcada
//! como parcial.
//!
//! Agressor: só o oficial da fita. Desconhecido entra no volume e fica fora
//! do saldo, como no resto da mesa. Reenvio exato (`conta == false`) fica de
//! fora. A construção é incremental e só usa negócios já processados.

use serde::Serialize;

use crate::fita_mesa::LinhaNegocio;
use crate::indicadores_fluxo::FaixaDelta;

/// Passos permitidos para o tamanho da vela.
pub const PASSOS_MIN: i64 = 1;
pub const PASSOS_MAX: i64 = 100_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VelaRange {
    pub ini_ms: i64,
    pub fim_ms: i64,
    pub o: i64,
    pub h: i64,
    pub l: i64,
    pub c: i64,
    pub vol_sats: u64,
    pub compra_sats: u64,
    pub venda_sats: u64,
    pub desconhecido_sats: u64,
    pub n: u64,
    /// maior e menor delta dentro da vela, a partir de zero no início dela
    pub delta_max_sats: i64,
    pub delta_min_sats: i64,
}

impl VelaRange {
    fn nova(n: &LinhaNegocio) -> Self {
        let mut v = VelaRange {
            ini_ms: n.recep_ms, fim_ms: n.recep_ms,
            o: n.preco_micros, h: n.preco_micros, l: n.preco_micros, c: n.preco_micros,
            vol_sats: 0, compra_sats: 0, venda_sats: 0, desconhecido_sats: 0, n: 0,
            delta_max_sats: 0, delta_min_sats: 0,
        };
        v.somar(n);
        v
    }

    fn somar(&mut self, n: &LinhaNegocio) {
        self.h = self.h.max(n.preco_micros);
        self.l = self.l.min(n.preco_micros);
        self.c = n.preco_micros;
        self.fim_ms = self.fim_ms.max(n.recep_ms);
        self.vol_sats += n.qtd_sats;
        let mut f = FaixaDelta { saldo: self.saldo_sats(), max: self.delta_max_sats, min: self.delta_min_sats };
        f.somar(n.agressor, n.qtd_sats);
        (self.delta_max_sats, self.delta_min_sats) = (f.max, f.min);
        match n.agressor {
            "buy" => self.compra_sats += n.qtd_sats,
            "sell" => self.venda_sats += n.qtd_sats,
            _ => self.desconhecido_sats += n.qtd_sats,
        }
        self.n += 1;
    }

    /// Saldo de agressão da vela (compra − venda), sem o desconhecido.
    pub fn saldo_sats(&self) -> i64 {
        self.compra_sats as i64 - self.venda_sats as i64
    }
}

/// Construtor incremental. `feitos` diz quantos negócios da lista já foram
/// lidos, para a mesa alimentar só o que é novo.
#[derive(Debug, Clone)]
pub struct VelasRange {
    pub passos: i64,
    pub tick_micros: i64,
    pub feitos: usize,
    pub velas: Vec<VelaRange>,
}

impl VelasRange {
    pub fn novo(passos: i64, tick_micros: i64) -> Result<Self, String> {
        if !(PASSOS_MIN..=PASSOS_MAX).contains(&passos) {
            return Err(format!("passos fora de {PASSOS_MIN}..{PASSOS_MAX}: {passos}"));
        }
        if tick_micros <= 0 {
            return Err(format!("passo de preço inválido: {tick_micros}"));
        }
        Ok(Self { passos, tick_micros, feitos: 0, velas: Vec::new() })
    }

    fn faixa(&self) -> i64 {
        self.passos * self.tick_micros
    }

    pub fn alimentar(&mut self, n: &LinhaNegocio) {
        if !n.conta {
            return;
        }
        let faixa = self.faixa();
        match self.velas.last_mut() {
            Some(v) if n.preco_micros.max(v.h) - n.preco_micros.min(v.l) <= faixa => v.somar(n),
            _ => self.velas.push(VelaRange::nova(n)),
        }
    }

    /// Lê os negócios da lista a partir de `feitos`. Se a lista encolheu
    /// (sessão nova), recomeça do zero.
    pub fn atualizar(&mut self, negocios: &[LinhaNegocio]) {
        if negocios.len() < self.feitos {
            self.feitos = 0;
            self.velas.clear();
        }
        for n in &negocios[self.feitos..] {
            self.alimentar(n);
        }
        self.feitos = negocios.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TICK: i64 = 10_000; // 0,01

    fn neg(i: u64, preco_cent: i64, qtd: u64, ag: &'static str) -> LinhaNegocio {
        LinhaNegocio {
            linha: i, t: i as i64, preco_micros: preco_cent * TICK, qtd_sats: qtd, agressor: ag,
            e_ms: None, t_ms: None, recep_ms: 1_000 + i as i64 * 10,
            saldo_compra_sats: 0, saldo_venda_sats: 0, conta: true,
            compradora: None, vendedora: None,
        }
    }

    #[test]
    fn fecha_pelo_tamanho_e_nao_inventa_velas_no_salto() {
        let mut r = VelasRange::novo(5, TICK).unwrap();
        let negs = vec![
            neg(1, 100, 10, "buy"),
            neg(2, 103, 10, "sell"),
            neg(3, 105, 10, "buy"),     // faixa 100..105 = 5 passos: cabe
            neg(4, 106, 10, "unknown"), // 100..106 passaria: abre nova vela
            neg(5, 130, 10, "buy"),     // salto de 24 passos: uma vela só, sem velas no meio
        ];
        r.atualizar(&negs);
        assert_eq!(r.velas.len(), 3);
        let v = &r.velas[0];
        assert_eq!((v.o, v.h, v.l, v.c), (100 * TICK, 105 * TICK, 100 * TICK, 105 * TICK));
        assert_eq!((v.compra_sats, v.venda_sats, v.n), (20, 10, 3));
        assert_eq!(v.saldo_sats(), 10);
        // desconhecido: no volume, fora do saldo
        let v = &r.velas[1];
        assert_eq!((v.vol_sats, v.desconhecido_sats, v.saldo_sats()), (10, 10, 0));
        assert_eq!(r.velas[2].o, 130 * TICK);
        assert!(r.velas.iter().all(|v| v.h - v.l <= 5 * TICK));
    }

    #[test]
    fn incremental_igual_ao_de_uma_vez_e_ignora_reenvio() {
        let mut negs: Vec<LinhaNegocio> = (0..200)
            .map(|i| neg(i, 100 + ((i as i64 * 7) % 23) - 11, 1 + i % 5,
                         if i % 3 == 0 { "sell" } else { "buy" }))
            .collect();
        negs[50].conta = false;
        let mut uma = VelasRange::novo(4, TICK).unwrap();
        uma.atualizar(&negs);
        let mut aos_poucos = VelasRange::novo(4, TICK).unwrap();
        for k in [10, 11, 90, 150, 200] {
            aos_poucos.atualizar(&negs[..k]);
        }
        assert_eq!(uma.velas, aos_poucos.velas);
        let n_total: u64 = uma.velas.iter().map(|v| v.n).sum();
        assert_eq!(n_total, 199);
        // sessão nova (lista menor): recomeça
        aos_poucos.atualizar(&negs[..3]);
        assert_eq!(aos_poucos.feitos, 3);
        assert_eq!(aos_poucos.velas.iter().map(|v| v.n).sum::<u64>(), 3);
    }

    #[test]
    fn delta_maximo_e_minimo_dentro_da_vela() {
        let mut r = VelasRange::novo(5, TICK).unwrap();
        r.atualizar(&[
            neg(1, 100, 10, "buy"), neg(2, 101, 30, "sell"), neg(3, 102, 99, "unknown"), neg(4, 103, 25, "buy"),
            neg(5, 130, 7, "sell"), // vela nova: recomeça de zero
        ]);
        let v = &r.velas[0];
        assert_eq!((v.saldo_sats(), v.delta_max_sats, v.delta_min_sats), (5, 10, -20));
        let v = &r.velas[1];
        assert_eq!((v.saldo_sats(), v.delta_max_sats, v.delta_min_sats), (-7, 0, -7));
    }

    #[test]
    fn passos_invalidos() {
        assert!(VelasRange::novo(0, TICK).is_err());
        assert!(VelasRange::novo(PASSOS_MAX + 1, TICK).is_err());
        assert!(VelasRange::novo(5, 0).is_err());
    }
}
