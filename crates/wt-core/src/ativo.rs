//! Ativo da sessão gravada (r34): símbolo, moedas e passo de preço.
//!
//! A captura grava em `captura.json` o símbolo e o passo de preço que a
//! bolsa informou (`tickSize` do `exchangeInfo`). Sessões antigas de
//! BTCUSDT não têm o passo gravado e usam 0,01 USDT, que é o valor
//! conhecido desde o começo do projeto. Para qualquer outro símbolo o passo
//! precisa estar gravado: a mesa não chuta passo de preço.
//!
//! Os limiares da leitura de agressão foram pensados para BTCUSDT
//! (hipóteses). Para outro ativo os limiares de movimento em passos são
//! convertidos para o mesmo tamanho relativo ao preço; continuam hipóteses.

use serde::Serialize;
use serde_json::Value;

use crate::agressao::sessao::LeituraSessao;
use crate::agressao::Params;
use crate::connectors::binance_livro::{parse_1e8, TICK_MICROS};
use crate::flow::{Rules, Stream};

/// Preço de referência em que os limiares de BTCUSDT foram pensados
/// (90 000 USDT, em micros).
const PRECO_REF_BTC: i128 = 90_000_000_000;

/// Moedas de cotação conhecidas, para separar base e cotação do símbolo
/// quando a captura não gravou as duas.
const COTACOES: [&str; 8] = ["USDT", "FDUSD", "USDC", "TUSD", "BRL", "EUR", "BTC", "ETH"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ativo {
    pub simbolo: String,
    pub base: String,
    pub cotacao: String,
    /// Passo de preço em milionésimos da moeda de cotação.
    pub tick_micros: i64,
    /// r35: valor de 1,0 de preço por 1 unidade da base, em milionésimos da
    /// moeda do resultado (1,0 na Binance; R$ 10 no WDO, R$ 0,20 no WIN).
    pub valor_ponto_micros: i64,
    /// r35: moeda em que o resultado das ordens simuladas é contado.
    pub moeda_resultado: String,
    /// r35: "binance_spot" ou "b3" (limiares da leitura e textos).
    pub mercado: String,
}

impl Default for Ativo {
    fn default() -> Self {
        Self::btcusdt()
    }
}

impl Ativo {
    pub fn btcusdt() -> Self {
        Ativo { simbolo: "BTCUSDT".into(), base: "BTC".into(), cotacao: "USDT".into(),
                tick_micros: TICK_MICROS, valor_ponto_micros: 1_000_000,
                moeda_resultado: "USDT".into(), mercado: "binance_spot".into() }
    }

    /// Ativo a partir da meta da captura. Sem meta (ou sem símbolo) é
    /// BTCUSDT, como nas sessões antigas.
    pub fn da_meta(meta: &Value) -> Result<Self, String> {
        let simbolo = meta.get("simbolo").and_then(|x| x.as_str()).unwrap_or("BTCUSDT")
            .trim().to_ascii_uppercase();
        let mut a = Self::novo(&simbolo, meta.get("tick").and_then(|x| x.as_str()),
                               meta.get("base").and_then(|x| x.as_str()),
                               meta.get("cotacao").and_then(|x| x.as_str()))?;
        // r35: B3 (gravação do MT5 ou da ProfitDLL) traz mercado, valor do
        // ponto e moeda do resultado; sem eles, Binance à vista (1,0)
        if let Some(m) = meta.get("mercado").and_then(|x| x.as_str()) {
            match m {
                "binance_spot" | "b3" => a.mercado = m.to_string(),
                _ => return Err(format!("mercado desconhecido na gravação: {m}")),
            }
        }
        if let Some(v) = meta.get("valor_ponto").and_then(|x| x.as_str()) {
            let x = parse_1e8(v).ok_or_else(|| format!("valor do ponto ilegível: {v}"))?;
            if x <= 0 || x % 100 != 0 {
                return Err(format!("valor do ponto inválido: {v}"));
            }
            a.valor_ponto_micros = (x / 100) as i64;
        } else if a.mercado == "b3" {
            return Err(format!("a gravação B3 de {} não tem o valor do ponto", a.simbolo));
        }
        if let Some(m) = meta.get("moeda_resultado").and_then(|x| x.as_str()) {
            a.moeda_resultado = m.to_string();
        }
        Ok(a)
    }

    pub fn eh_b3(&self) -> bool {
        self.mercado == "b3"
    }

    /// `tick` é o `tickSize` como a bolsa escreve ("0.01000000").
    pub fn novo(simbolo: &str, tick: Option<&str>, base: Option<&str>, cotacao: Option<&str>)
        -> Result<Self, String> {
        let simbolo = simbolo.trim().to_ascii_uppercase();
        if simbolo.is_empty() || simbolo.len() > 20 || !simbolo.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(format!("símbolo inválido: {simbolo:?}"));
        }
        let tick_micros = match tick {
            Some(t) => {
                let v = parse_1e8(t).ok_or_else(|| format!("passo de preço ilegível: {t}"))?;
                if v <= 0 {
                    return Err(format!("passo de preço precisa ser positivo: {t}"));
                }
                if v % 100 != 0 {
                    return Err(format!("passo de preço {t} é menor que um milionésimo; \
                                        a mesa trabalha em milionésimos"));
                }
                (v / 100) as i64
            }
            None if simbolo == "BTCUSDT" => TICK_MICROS,
            None => return Err(format!("a captura de {simbolo} não gravou o passo de preço; \
                                        capture de novo com a versão atual")),
        };
        let (b, c) = match (base, cotacao) {
            (Some(b), Some(c)) => (b.to_ascii_uppercase(), c.to_ascii_uppercase()),
            _ => COTACOES.iter()
                .find(|q| simbolo.len() > q.len() && simbolo.ends_with(*q))
                .map(|q| (simbolo[..simbolo.len() - q.len()].to_string(), q.to_string()))
                .unwrap_or_else(|| (simbolo.clone(), "?".into())),
        };
        Ok(Ativo { simbolo, base: b, cotacao: c.clone(), tick_micros,
                   valor_ponto_micros: 1_000_000, moeda_resultado: c,
                   mercado: "binance_spot".into() })
    }

    /// Casas decimais do preço (as do passo).
    pub fn casas_preco(&self) -> u32 {
        let mut t = self.tick_micros;
        let mut casas = 6;
        while casas > 0 && t % 10 == 0 {
            t /= 10;
            casas -= 1;
        }
        casas
    }

    pub fn eh_btcusdt(&self) -> bool {
        self.simbolo == "BTCUSDT" && self.tick_micros == TICK_MICROS
    }

    /// Converte um limiar em passos de BTCUSDT para este ativo, mantendo o
    /// mesmo tamanho relativo ao preço de referência (mínimo 1 passo).
    pub fn passos_equivalentes(&self, passos_btc: u32, preco_ref_micros: i64) -> u32 {
        if self.eh_btcusdt() || preco_ref_micros <= 0 {
            return passos_btc;
        }
        let num = passos_btc as i128 * TICK_MICROS as i128 * preco_ref_micros as i128;
        let den = PRECO_REF_BTC * self.tick_micros as i128;
        ((num + den / 2) / den).clamp(1, u32::MAX as i128) as u32
    }

    /// Limiares da leitura de agressão para este ativo.
    pub fn params(&self, preco_ref_micros: i64) -> Params {
        if self.eh_b3() {
            // r35: contratos da B3 andam poucos passos: hipóteses de B3
            return Params::demo();
        }
        let mut p = Params::btc_spot();
        p.burst_move_ticks = self.passos_equivalentes(p.burst_move_ticks, preco_ref_micros);
        p.trend_move_ticks = self.passos_equivalentes(p.trend_move_ticks, preco_ref_micros);
        p
    }

    /// Leitura de agressão da sessão. BTCUSDT fica exatamente como antes.
    pub fn leitura(&self, sessao: &str, preco_ref_micros: i64) -> LeituraSessao {
        if self.eh_btcusdt() {
            return LeituraSessao::btc_spot(sessao);
        }
        LeituraSessao::nova(
            Stream { symbol: self.simbolo.clone(),
                     source: if self.eh_b3() { "b3-mesa".into() } else { "binance-spot-mesa".into() },
                     session: sessao.to_string() },
            Rules::demo(self.tick_micros),
            self.params(preco_ref_micros),
        )
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;

    #[test]
    fn meta_antiga_e_btcusdt() {
        assert_eq!(Ativo::da_meta(&Value::Null).unwrap(), Ativo::btcusdt());
        assert_eq!(Ativo::da_meta(&json!({"simbolo": "BTCUSDT"})).unwrap(), Ativo::btcusdt());
        assert_eq!(Ativo::btcusdt().casas_preco(), 2);
        assert!(Ativo::btcusdt().eh_btcusdt());
    }

    #[test]
    fn outro_ativo_exige_passo_gravado() {
        assert!(Ativo::da_meta(&json!({"simbolo": "ETHUSDT"})).is_err());
        let a = Ativo::da_meta(&json!({"simbolo": "ethusdt", "tick": "0.01000000"})).unwrap();
        assert_eq!((a.base.as_str(), a.cotacao.as_str(), a.tick_micros), ("ETH", "USDT", 10_000));
        let d = Ativo::da_meta(&json!({"simbolo": "DOGEUSDT", "tick": "0.00001000"})).unwrap();
        assert_eq!((d.tick_micros, d.casas_preco()), (10, 5));
        assert!(Ativo::da_meta(&json!({"simbolo": "SHIBUSDT", "tick": "0.00000001"})).is_err());
        assert!(Ativo::da_meta(&json!({"simbolo": "X/Y", "tick": "0.01"})).is_err());
        let g = Ativo::novo("ETHBTC", Some("0.00001"), None, None).unwrap();
        assert_eq!((g.base.as_str(), g.cotacao.as_str()), ("ETH", "BTC"));
    }

    #[test]
    fn limiares_relativos_ao_preco() {
        let btc = Ativo::btcusdt();
        assert_eq!(btc.passos_equivalentes(100, 3_000_000_000), 100, "BTC não muda");
        let eth = Ativo::novo("ETHUSDT", Some("0.01"), None, None).unwrap();
        // 100 passos de 0,01 a 90 000 = 1 USDT; a 3 000 equivale a 0,0333 USDT = 3 passos
        assert_eq!(eth.passos_equivalentes(100, 3_000_000_000), 3);
        assert_eq!(eth.passos_equivalentes(500, 3_000_000_000), 17);
        assert_eq!(eth.passos_equivalentes(1, 3_000_000_000), 1, "mínimo 1 passo");
        let p = eth.params(3_000_000_000);
        assert_eq!((p.burst_move_ticks, p.trend_move_ticks), (3, 17));
    }
}
