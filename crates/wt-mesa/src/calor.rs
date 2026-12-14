//! Mapa de calor do livro (r27): ordens em repouso por faixa de preço ao
//! longo do tempo, desenhado por baixo dos candles.
//!
//! Só leitura. A cada `AMOSTRA_MS` de recepção (no máximo), com livro
//! válido, guarda o livro inteiro somado em faixas de `BANDA` (1 USDT), até
//! `BANDAS_LADO` faixas de cada lado do topo. Só entram faixas que o livro
//! local conhece por inteiro: compra a partir do pior nível de compra
//! recebido, venda até o pior nível de venda. O resto fica de fora (vazio na
//! tela, não zero). Guarda as `GUARDAR` amostras mais recentes (2 h com
//! amostra a cada 2 s).

use std::collections::VecDeque;

use serde_json::{json, Value};
use wt_core::connectors::binance_livro::{EstadoLivro, Livro};

use crate::dom::TICK;

pub const BANDA: i64 = 100 * TICK;
pub const AMOSTRA_MS: i64 = 2_000;
pub const BANDAS_LADO: usize = 150;
pub const GUARDAR: usize = 3_600;
/// Limites do pedido da tela.
pub const MAX_COLUNAS: usize = 400;
pub const MAX_LINHAS: usize = 200;

struct Amostra {
    recep_ms: i64,
    /// (início da faixa, compra, venda), em ordem de preço.
    faixas: Vec<(i64, u64, u64)>,
}

pub struct HistoricoCalor {
    amostras: VecDeque<Amostra>,
    ultimo_slot: Option<i64>,
    /// r34: passo de preço do ativo e faixa = 100 passos.
    tick: i64,
    banda: i64,
}

impl Default for HistoricoCalor {
    fn default() -> Self {
        Self::com_tick(TICK)
    }
}

impl HistoricoCalor {
    /// Histórico com faixas de 100 passos do ativo (BTCUSDT: 1 USDT).
    pub fn com_tick(tick: i64) -> Self {
        let tick = tick.max(1);
        HistoricoCalor { amostras: VecDeque::new(), ultimo_slot: None, tick, banda: 100 * tick }
    }

    pub fn banda(&self) -> i64 {
        self.banda
    }

    fn faixa(&self, p: i64) -> i64 {
        p.div_euclid(self.banda) * self.banda
    }

    /// Chamar depois de cada atualização de livro aplicada, com a recepção
    /// da linha. Amostra no máximo uma vez por `AMOSTRA_MS`.
    pub fn registrar(&mut self, livro: &Livro, recep_ms: i64) {
        if !matches!(livro.estado(), EstadoLivro::Valido) {
            return;
        }
        let slot = recep_ms.div_euclid(AMOSTRA_MS);
        if self.ultimo_slot == Some(slot) {
            return;
        }
        let (bids, asks) = livro.profundidade(usize::MAX);
        let (Some(pior_c), Some(pior_v)) = (bids.last().map(|x| x.0), asks.last().map(|x| x.0)) else {
            return;
        };
        self.ultimo_slot = Some(slot);
        let mut faixas: std::collections::BTreeMap<i64, (u64, u64)> = Default::default();
        // compra: do topo para baixo, só faixas inteiras conhecidas
        for &(p, q) in &bids {
            let f = self.faixa(p);
            if f < pior_c {
                break; // a faixa do pior nível vai além do que se conhece
            }
            if faixas.len() >= BANDAS_LADO && !faixas.contains_key(&f) {
                break;
            }
            faixas.entry(f).or_default().0 += q;
        }
        let n_compra = faixas.len();
        for &(p, q) in &asks {
            let f = self.faixa(p);
            if f + self.banda - self.tick > pior_v {
                break;
            }
            if faixas.len() - n_compra >= BANDAS_LADO && !faixas.contains_key(&f) {
                break;
            }
            faixas.entry(f).or_default().1 += q;
        }
        if self.amostras.len() == GUARDAR {
            self.amostras.pop_front();
        }
        self.amostras.push_back(Amostra {
            recep_ms,
            faixas: faixas.into_iter().map(|(f, (c, v))| (f, c, v)).collect(),
        });
    }

    pub fn amostras(&self) -> usize {
        self.amostras.len()
    }

    /// Grade para a tela: tempo `[t0, t1]` em até `colunas`, preço
    /// `[lo, hi]` em até `linhas` (altura múltipla de 1 USDT). Células
    /// esparsas `[t_ini, t_fim, preço_ini, compra, venda]`; cada coluna
    /// guarda a última amostra dentro dela e vale até a próxima amostra
    /// (ou até `agora_ms`).
    pub fn mapa_json(&self, t0: i64, t1: i64, lo: i64, hi: i64, linhas: usize,
                     colunas: usize, agora_ms: Option<i64>) -> Value {
        let linhas = linhas.clamp(1, MAX_LINHAS);
        let colunas = colunas.clamp(1, MAX_COLUNAS);
        let base = json!({
            "banda_micros": self.banda,
            "amostra_ms": AMOSTRA_MS,
            "amostras_guardadas": self.amostras.len(),
            "fonte_horario": "recepcao_local",
            "nota": "ordens em repouso por faixa de 100 passos de preço; vazio = fora do livro conhecido, não zero",
        });
        if t1 <= t0 || hi <= lo {
            let mut v = base;
            v["celulas"] = json!([]);
            return v;
        }
        // altura da linha: múltiplo de BANDA que cobre a faixa em `linhas`
        let por_linha = linhas as i64 * self.banda;
        let altura = (((hi - lo) + por_linha - 1) / por_linha).max(1) * self.banda;
        let lo_a = lo.div_euclid(altura) * altura;
        // amostras que valem dentro da janela: a última antes de t0 também
        let ini = self.amostras.partition_point(|a| a.recep_ms < t0).saturating_sub(1);
        let fim = self.amostras.partition_point(|a| a.recep_ms <= t1);
        let sel: Vec<&Amostra> = self.amostras.range(ini..fim).collect();
        // uma amostra por coluna (a última dentro dela)
        let largura = ((t1 - t0) as f64 / colunas as f64).max(1.0);
        let mut escolhidas: Vec<(&Amostra, i64)> = Vec::new();
        for a in &sel {
            let col = (((a.recep_ms.max(t0) - t0) as f64) / largura) as i64;
            match escolhidas.last_mut() {
                Some((u, c)) if *c == col => *u = a,
                _ => escolhidas.push((a, col)),
            }
        }
        let mut celulas: Vec<[i64; 5]> = Vec::new();
        let (mut max_c, mut max_v) = (0u64, 0u64);
        for (i, (a, _)) in escolhidas.iter().enumerate() {
            let t_ini = a.recep_ms.max(t0);
            let t_fim = escolhidas
                .get(i + 1)
                .map(|(b, _)| b.recep_ms)
                .unwrap_or_else(|| agora_ms.unwrap_or(t1).min(t1).max(t_ini));
            let mut linha_atual: Option<(i64, u64, u64)> = None;
            let fechar = |l: Option<(i64, u64, u64)>, celulas: &mut Vec<[i64; 5]>| {
                if let Some((p, c, v)) = l {
                    if c > 0 || v > 0 {
                        celulas.push([t_ini, t_fim, p, c as i64, v as i64]);
                    }
                }
            };
            for &(f, c, v) in &a.faixas {
                if f < lo_a || f >= hi {
                    continue;
                }
                let r = f.div_euclid(altura) * altura;
                match &mut linha_atual {
                    Some((p, sc, sv)) if *p == r => {
                        *sc += c;
                        *sv += v;
                    }
                    _ => {
                        fechar(linha_atual.take(), &mut celulas);
                        linha_atual = Some((r, c, v));
                    }
                }
            }
            fechar(linha_atual, &mut celulas);
        }
        for c in &celulas {
            max_c = max_c.max(c[3] as u64);
            max_v = max_v.max(c[4] as u64);
        }
        let mut v = base;
        v["altura_micros"] = json!(altura);
        v["t0"] = json!(t0);
        v["t1"] = json!(t1);
        v["max_compra_sats"] = json!(max_c);
        v["max_venda_sats"] = json!(max_v);
        v["celulas"] = json!(celulas);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wt_core::connectors::binance_livro::{DiffDepth, SnapshotLivro};

    const P: i64 = 90_000_000_000;

    fn livro() -> Livro {
        let mut l = Livro::novo();
        l.definir_snapshot(0, &SnapshotLivro {
            last_update_id: 1,
            // compra: 89999,99 (5) e 89999,50 (7) na faixa [89999, 90000);
            // 89997,50 (2) é o pior nível: a faixa [89997, 89998) começa
            // abaixo dele e fica de fora
            bids: vec![(P - TICK, 5), (P - 50 * TICK, 7), (P - 200 * TICK, 3), (P - 250 * TICK, 2)],
            // venda: 90000,00 (3), 90001,00 (9), pior 90003,50
            asks: vec![(P, 3), (P + 100 * TICK, 9), (P + 350 * TICK, 1)],
        });
        l
    }

    #[test]
    fn amostra_por_faixa_e_so_o_conhecido() {
        let mut h = HistoricoCalor::default();
        h.registrar(&livro(), 10_000);
        h.registrar(&livro(), 11_000); // mesmo slot de 2 s: ignora
        assert_eq!(h.amostras(), 1);
        let a = &h.amostras[0];
        let get = |f: i64| a.faixas.iter().find(|x| x.0 == f).copied();
        assert_eq!(get(P - BANDA), Some((P - BANDA, 12, 0)));
        assert_eq!(get(P - 2 * BANDA), Some((P - 2 * BANDA, 3, 0)));
        // faixa do pior nível de compra começa abaixo dele: desconhecida
        assert_eq!(get(P - 3 * BANDA), None);
        assert_eq!(get(P), Some((P, 0, 3)));
        assert_eq!(get(P + BANDA), Some((P + BANDA, 0, 9)));
        // faixa do pior nível de venda vai além dele: fora
        assert_eq!(get(P + 3 * BANDA), None);
        h.registrar(&livro(), 12_000);
        assert_eq!(h.amostras(), 2);
    }

    #[test]
    fn livro_invalido_nao_amostra() {
        let mut h = HistoricoCalor::default();
        h.registrar(&Livro::novo(), 10_000);
        assert_eq!(h.amostras(), 0);
    }

    #[test]
    fn grade_esparsa_na_janela_sem_futuro() {
        let mut h = HistoricoCalor::default();
        let mut l = livro();
        h.registrar(&l, 10_000);
        // a compra em 89999,99 some depois
        l.aplicar_diff(&DiffDepth {
            event_ms: 12_000, first_update_id: 2, last_update_id: 2,
            bids: vec![(P - TICK, 0)], asks: vec![],
        });
        h.registrar(&l, 12_000);
        h.registrar(&l, 30_000); // fora da janela pedida
        let v = h.mapa_json(9_000, 20_000, P - 5 * BANDA, P + 5 * BANDA, 10, 100, Some(20_000));
        let c = v["celulas"].as_array().unwrap();
        assert!(!c.is_empty());
        assert!(c.iter().all(|x| x[0].as_i64().unwrap() >= 9_000 && x[1].as_i64().unwrap() <= 20_000));
        // faixa [89999, 90000): 12 na 1ª amostra, 7 na 2ª
        let f = |t: i64| c.iter().find(|x| x[0] == t && x[2] == P - BANDA).map(|x| x[3].as_i64().unwrap());
        assert_eq!(f(10_000), Some(12));
        assert_eq!(f(12_000), Some(7));
        // a 1ª vale até a 2ª; a última até o fim da janela
        assert!(c.iter().any(|x| x[0] == 10_000 && x[1] == 12_000));
        assert!(c.iter().any(|x| x[0] == 12_000 && x[1] == 20_000));
        assert_eq!(v["max_compra_sats"], 12);
        assert_eq!(v["altura_micros"], BANDA);
    }

    #[test]
    fn linhas_agrupam_faixas_e_colunas_decimam() {
        let mut h = HistoricoCalor::default();
        for i in 0..100 {
            h.registrar(&livro(), 10_000 + i * AMOSTRA_MS);
        }
        // 4 linhas para 10 USDT: altura de 3 USDT
        let v = h.mapa_json(10_000, 10_000 + 100 * AMOSTRA_MS, P - 5 * BANDA, P + 5 * BANDA, 4, 10, None);
        assert_eq!(v["altura_micros"], 3 * BANDA);
        let c = v["celulas"].as_array().unwrap();
        let colunas: std::collections::BTreeSet<i64> = c.iter().map(|x| x[0].as_i64().unwrap()).collect();
        assert!(colunas.len() <= 10, "{}", colunas.len());
        // faixas de compra [89998, 90000) somadas na mesma linha de 3 USDT
        assert!(c.iter().any(|x| x[3].as_i64().unwrap() == 15));
        // pedido inválido não quebra
        assert_eq!(h.mapa_json(5, 5, 0, 1, 0, 0, None)["celulas"], json!([]));
    }
}
