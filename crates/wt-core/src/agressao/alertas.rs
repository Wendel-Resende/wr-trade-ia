//! Alertas de fluxo (r26): avisos na tela quando a leitura de agressão vê
//! algo que vale olhar. Só leitura: alerta não é sinal de entrada, não envia
//! ordem e não fala com corretora.
//!
//! Cada alerta nasce de um fato já resolvido, em ordem de chegada:
//! - rajada grande resolvida (iniciativa, absorvida, absorvida com parede no
//!   livro, varredura), lida das marcas da [`LeituraSessao`];
//! - mudança da tendência pelo fluxo para um estado direcional confirmado
//!   pela janela curta, avaliada no máximo uma vez por segundo de recepção.
//!
//! Para não inundar a tela, o mesmo tipo e lado só repete depois de
//! `intervalo_ms` (os que caem dentro contam como suprimidos). A tendência
//! descreve os 300 s anteriores; no teste de 12/12 o preço andou contra ela
//! na maior parte das vezes, então o alerta de tendência é um aviso de
//! leitura, não de direção.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::sessao::{LeituraLivro, LeituraSessao, Marca};

/// Alertas guardados (os mais recentes).
const GUARDADOS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Regras {
    pub iniciativa_grande: bool,
    pub absorcao_grande: bool,
    pub absorcao_parede: bool,
    pub varredura_grande: bool,
    pub tendencia: bool,
    /// Mesmo tipo e lado não repetem antes disto (ms de recepção).
    pub intervalo_ms: i64,
}

impl Default for Regras {
    fn default() -> Self {
        Regras {
            iniciativa_grande: true,
            absorcao_grande: true,
            absorcao_parede: true,
            varredura_grande: true,
            tendencia: true,
            intervalo_ms: 10_000,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Alerta {
    /// Número do alerta na sessão (1, 2, ...), para a tela saber o que é novo.
    pub n: u64,
    pub recep_ms: i64,
    pub tipo: &'static str,
    pub lado: Option<&'static str>,
    pub preco_micros: Option<i64>,
    pub quantidade_sats: Option<u64>,
    pub texto: String,
}

pub struct Alertas {
    regras: Regras,
    lista: VecDeque<Alerta>,
    n: u64,
    marcas_vistas: u64,
    /// Último (estado, confirmada) visto na tendência.
    ultima_tendencia: Option<(&'static str, bool)>,
    ultimo_segundo: Option<i64>,
    /// Último alerta por (tipo, lado), para o intervalo.
    ultimos: Vec<(&'static str, Option<&'static str>, i64)>,
    suprimidos: u64,
}

fn btc(s: u64) -> String {
    let t = format!("{}.{:08}", s / 100_000_000, s % 100_000_000);
    let t = t.trim_end_matches('0').trim_end_matches('.').to_string();
    t.replace('.', ",")
}

fn preco(m: i64) -> String {
    format!("{:.2}", m as f64 / 1e6).replace('.', ",")
}

fn lado_nome(l: &str) -> &'static str {
    if l == "compra" {
        "Compra"
    } else {
        "Venda"
    }
}

impl Default for Alertas {
    fn default() -> Self {
        Self::novo(Regras::default())
    }
}

impl Alertas {
    pub fn novo(regras: Regras) -> Self {
        Alertas {
            regras,
            lista: VecDeque::new(),
            n: 0,
            marcas_vistas: 0,
            ultima_tendencia: None,
            ultimo_segundo: None,
            ultimos: Vec::new(),
            suprimidos: 0,
        }
    }

    pub fn regras(&self) -> Regras {
        self.regras
    }

    /// Troca as regras; vale para o que acontecer daqui em diante.
    pub fn definir_regras(&mut self, r: Regras) {
        self.regras = r;
    }

    fn emitir(&mut self, recep_ms: i64, tipo: &'static str, lado: Option<&'static str>,
              preco_micros: Option<i64>, quantidade_sats: Option<u64>, texto: String) {
        let int = self.regras.intervalo_ms;
        if let Some(u) = self.ultimos.iter_mut().find(|u| u.0 == tipo && u.1 == lado) {
            if recep_ms - u.2 < int {
                self.suprimidos += 1;
                return;
            }
            u.2 = recep_ms;
        } else {
            self.ultimos.push((tipo, lado, recep_ms));
        }
        self.n += 1;
        if self.lista.len() == GUARDADOS {
            self.lista.pop_front();
        }
        self.lista.push_back(Alerta { n: self.n, recep_ms, tipo, lado, preco_micros, quantidade_sats, texto });
    }

    fn da_marca(&self, m: &Marca) -> Option<(&'static str, String)> {
        if !m.grande {
            return None;
        }
        let r = &self.regras;
        let q = btc(m.quantidade_sats);
        let p = preco(m.preco_micros);
        let quem = lado_nome(m.lado);
        match m.tipo {
            Some("iniciativa") if r.iniciativa_grande => Some((
                "iniciativa_grande",
                format!("{quem} grande de {q} BTC em {p} e o preço seguiu"),
            )),
            Some("absorvida") if m.livro == Some(LeituraLivro::Parede) && r.absorcao_parede => Some((
                "absorcao_parede",
                format!("{quem} grande de {q} BTC absorvida em {p}, com parede visível no livro"),
            )),
            Some("absorvida") if m.livro != Some(LeituraLivro::Parede) && r.absorcao_grande => Some((
                "absorcao_grande",
                format!("{quem} grande de {q} BTC absorvida em {p} (preço não seguiu)"),
            )),
            Some("varredura") if r.varredura_grande => Some((
                "varredura_grande",
                format!("{quem} grande de {q} BTC varreu níveis até {p}"),
            )),
            _ => None,
        }
    }

    /// Avalia o que mudou na sessão até a recepção `recep_ms` (chamar depois
    /// de cada negócio registrado, em ordem).
    pub fn avaliar(&mut self, s: &LeituraSessao, recep_ms: i64) {
        let (novas, total) = s.marcas_desde(self.marcas_vistas);
        let achados: Vec<_> = novas
            .filter_map(|m| self.da_marca(m).map(|(t, x)| (t, m.lado, m.preco_micros, m.quantidade_sats, x)))
            .collect();
        self.marcas_vistas = total;
        for (tipo, lado, p, q, texto) in achados {
            // hora do alerta = quando a rajada resolveu (agora), não quando começou
            self.emitir(recep_ms, tipo, Some(lado), Some(p), Some(q), texto);
        }
        let seg = recep_ms.div_euclid(1000);
        if self.ultimo_segundo == Some(seg) {
            return;
        }
        self.ultimo_segundo = Some(seg);
        let Some((estado, confirmada, rotulo)) = s.tendencia() else { return };
        let agora = (estado, confirmada);
        let antes = self.ultima_tendencia.replace(agora);
        let direcional = !matches!(estado, "lateral" | "indefinido");
        if self.regras.tendencia && confirmada && direcional && antes != Some(agora) && antes.is_some() {
            let lado = match estado {
                "alta" | "compra_sem_avanco" | "compra_contra_queda" => Some("compra"),
                _ => Some("venda"),
            };
            self.emitir(recep_ms, "tendencia", lado, None, None,
                        format!("Tendência pelo fluxo: {rotulo}"));
        }
    }

    /// Bloco `alertas` para a tela: regras, contagens e os `max` mais recentes
    /// (mais recente primeiro).
    pub fn json(&self, max: usize) -> Value {
        json!({
            "regras": self.regras,
            "total": self.n,
            "suprimidos": self.suprimidos,
            "lista": self.lista.iter().rev().take(max).collect::<Vec<_>>(),
            "aviso": "alerta é leitura do que já aconteceu, não sinal de entrada; \
                      absorção é hipótese; a tendência descreve os últimos 300 s",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agressao::sessao::{NegocioSessao, TICK_BTCUSDT};

    fn neg(t: i64, preco: i64, qtd: u64, lado: &'static str, hora: i64) -> NegocioSessao {
        NegocioSessao {
            t, preco_micros: preco, qtd_sats: qtd, agressor: lado,
            hora_negocio_ms: Some(hora), e_ms: Some(hora + 1), recep_ms: hora + 30,
        }
    }

    /// Referência de tamanho com rajadas pequenas, depois `grandes` compras
    /// grandes espaçadas de `passo_ms`, e negócios até passar o horizonte.
    fn rodar(regras: Regras, grandes: usize, passo_ms: i64) -> Alertas {
        let mut s = LeituraSessao::btc_spot("teste");
        let mut a = Alertas::novo(regras);
        let p = 100_000_000_000i64;
        let (mut t, mut hora) = (1i64, 1_000_000i64);
        let mut passo = |s: &mut LeituraSessao, a: &mut Alertas, preco: i64, q: u64, lado: &'static str, h: i64, t: &mut i64| {
            let n = neg(*t, preco, q, lado, h);
            s.registrar(&n, None);
            a.avaliar(s, n.recep_ms);
            *t += 1;
        };
        for i in 0..300 {
            let (pr, lado) = if i % 2 == 0 { (p, "buy") } else { (p - TICK_BTCUSDT, "sell") };
            passo(&mut s, &mut a, pr, 1_000, lado, hora, &mut t);
            hora += 50;
        }
        for _ in 0..grandes {
            passo(&mut s, &mut a, p, 150_000_000, "buy", hora, &mut t);
            for _ in 0..(passo_ms / 50) {
                hora += 50;
                passo(&mut s, &mut a, p - TICK_BTCUSDT, 1_000, "sell", hora, &mut t);
            }
        }
        for _ in 0..120 {
            hora += 50;
            passo(&mut s, &mut a, p - TICK_BTCUSDT, 1_000, "sell", hora, &mut t);
        }
        a
    }

    #[test]
    fn rajada_grande_vira_alerta_uma_vez() {
        let a = rodar(Regras::default(), 1, 50);
        let v = a.json(50);
        let l = v["lista"].as_array().unwrap();
        let g: Vec<_> = l.iter().filter(|x| x["tipo"] != "tendencia").collect();
        assert_eq!(g.len(), 1, "{v}");
        assert_eq!(g[0]["lado"], "compra");
        assert_eq!(g[0]["quantidade_sats"], 150_000_000);
        assert!(g[0]["texto"].as_str().unwrap().contains("1,5 BTC"), "{}", g[0]["texto"]);
        assert!(g[0]["texto"].as_str().unwrap().contains("100000,00"));
        assert!(v["aviso"].as_str().unwrap().contains("não sinal de entrada"));
    }

    #[test]
    fn intervalo_suprime_repeticao_do_mesmo_tipo_e_lado() {
        // 5 compras grandes a cada 2 s: com intervalo de 10 s só a primeira sai
        let a = rodar(Regras::default(), 5, 2_000);
        let v = a.json(50);
        let g: Vec<_> = v["lista"].as_array().unwrap().iter()
            .filter(|x| x["tipo"] != "tendencia").collect();
        assert!(!g.is_empty());
        let por_tipo = |t: &str| g.iter().filter(|x| x["tipo"] == t).count();
        for t in ["iniciativa_grande", "absorcao_grande", "absorcao_parede", "varredura_grande"] {
            assert!(por_tipo(t) <= 1, "{t}: {v}");
        }
        assert!(v["suprimidos"].as_u64().unwrap() >= 1, "{v}");
        // sem intervalo, todas saem
        let b = rodar(Regras { intervalo_ms: 0, ..Regras::default() }, 5, 2_000);
        let nb = b.json(50)["lista"].as_array().unwrap().iter()
            .filter(|x| x["tipo"] != "tendencia").count();
        assert!(nb > g.len(), "{nb} vs {}", g.len());
    }

    #[test]
    fn regra_desligada_nao_alerta() {
        let r = Regras {
            iniciativa_grande: false, absorcao_grande: false, absorcao_parede: false,
            varredura_grande: false, tendencia: false, intervalo_ms: 0,
        };
        let a = rodar(r, 3, 2_000);
        assert_eq!(a.json(50)["total"], 0);
    }

    #[test]
    fn numeracao_e_ordem_mais_recente_primeiro() {
        let a = rodar(Regras { intervalo_ms: 0, ..Regras::default() }, 4, 2_000);
        let v = a.json(2);
        let l = v["lista"].as_array().unwrap();
        assert_eq!(l.len(), 2.min(v["total"].as_u64().unwrap() as usize));
        if l.len() == 2 {
            assert!(l[0]["n"].as_u64() > l[1]["n"].as_u64());
            assert!(l[0]["recep_ms"].as_i64() >= l[1]["recep_ms"].as_i64());
        }
    }

    #[test]
    fn formato_brasileiro() {
        assert_eq!(btc(150_000_000), "1,5");
        assert_eq!(btc(100_000_000), "1");
        assert_eq!(btc(1), "0,00000001");
        assert_eq!(preco(90_000_010_000), "90000,01");
    }
}

#[cfg(test)]
mod tests_tendencia {
    use super::*;
    use crate::agressao::sessao::{NegocioSessao, TICK_BTCUSDT};

    #[test]
    fn tendencia_confirmada_alerta_na_mudanca() {
        let mut s = LeituraSessao::btc_spot("teste");
        let mut a = Alertas::novo(Regras::default());
        let mut preco = 100_000_000_000i64;
        // 10 min de fluxo comprador com o preço subindo
        for i in 0..3000i64 {
            let lado = if i % 5 == 0 { "sell" } else { "buy" };
            if lado == "buy" {
                preco += TICK_BTCUSDT * 5;
            }
            let hora = 1_000_000 + i * 200;
            let n = NegocioSessao {
                t: i + 1, preco_micros: preco, qtd_sats: 100_000 + (i as u64 % 7) * 10_000,
                agressor: lado, hora_negocio_ms: Some(hora), e_ms: Some(hora + 1), recep_ms: hora + 30,
            };
            s.registrar(&n, None);
            a.avaliar(&s, n.recep_ms);
        }
        let (estado, conf, _) = s.tendencia().expect("leitura");
        let v = a.json(500);
        let t: Vec<_> = v["lista"].as_array().unwrap().iter().filter(|x| x["tipo"] == "tendencia").collect();
        assert_eq!((estado, conf), ("alta", true));
        {
            assert!(!t.is_empty(), "{v}");
            assert_eq!(t.last().unwrap()["lado"], "compra");
            assert!(t.last().unwrap()["texto"].as_str().unwrap().starts_with("Tendência pelo fluxo:"));
        }
        // a mesma leitura repetida não gera outro alerta
        let antes = a.json(500)["total"].clone();
        let r = 1_000_000 + 3000 * 200 + 30;
        a.avaliar(&s, r);
        a.avaliar(&s, r + 1);
        assert_eq!(a.json(500)["total"], antes);
    }
}
