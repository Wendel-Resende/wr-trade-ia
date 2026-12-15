//! Monitor de cotações (r58): cotações públicas de 24 h da Binance à vista
//! (`GET /api/v3/ticker/24hr`), sem conta e sem chave. Só leitura.
//!
//! Valores em inteiros × 10^8 (`_e8`), como a Binance publica (até 8 casas),
//! para não perder preço de ativos baratos. Variação em % × 10^8.

use crate::connectors::binance_livro::parse_1e8;
use serde_json::{json, Value};

/// Base pública da API à vista.
pub const BINANCE_API: &str = "https://api.binance.com";
/// Máximo de símbolos por pedido (a lista de cada aba).
pub const MAX_SIMBOLOS: usize = 50;

/// Cotação de 24 h de um símbolo.
#[derive(Debug, Clone, PartialEq)]
pub struct Cotacao {
    pub simbolo: String,
    pub ultimo_e8: i64,
    pub variacao_pct_e8: i64,
    pub abertura_e8: i64,
    pub fech_anterior_e8: i64,
    pub maximo_e8: i64,
    pub minimo_e8: i64,
    pub vwap_e8: i64,
    pub oferta_compra_e8: i64,
    pub oferta_venda_e8: i64,
    /// Volume na moeda base (quantidade) e na de cotação (financeiro).
    /// i128: moedas baratas passam de 10^11 unidades por dia (texto no JSON).
    pub volume_e8: i128,
    pub financeiro_e8: i128,
    pub negocios: i64,
    /// Hora do fim da janela de 24 h (epoch ms, relógio da Binance).
    pub hora_ms: i64,
}

/// Símbolo aceito: 2 a 20 letras maiúsculas ou dígitos.
pub fn simbolo_valido(s: &str) -> bool {
    (2..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// Lista de símbolos limpa: maiúsculas, sem repetidos, validada.
pub fn limpar_simbolos(lista: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for s in lista {
        let s = s.trim().to_ascii_uppercase();
        if !simbolo_valido(&s) {
            return Err(format!("símbolo inválido: {s}"));
        }
        if !out.contains(&s) {
            out.push(s);
        }
    }
    if out.is_empty() {
        return Err("nenhum símbolo".into());
    }
    if out.len() > MAX_SIMBOLOS {
        return Err(format!("no máximo {MAX_SIMBOLOS} símbolos por aba"));
    }
    Ok(out)
}

/// Decimal sem sinal em inteiro × 10^8, sem limite de i64.
fn e8_grande(v: &Value, campo: &str) -> Result<i128, String> {
    let t = v.get(campo).and_then(|x| x.as_str()).ok_or_else(|| format!("{campo} ausente"))?;
    parse_1e8(t).ok_or_else(|| format!("{campo} inválido: {t}"))
}

/// Decimal com sinal opcional em inteiro × 10^8.
fn e8(v: &Value, campo: &str) -> Result<i64, String> {
    let t = v.get(campo).and_then(|x| x.as_str()).ok_or_else(|| format!("{campo} ausente"))?;
    let (neg, num) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let x = parse_1e8(num).ok_or_else(|| format!("{campo} inválido: {t}"))?;
    let x = i64::try_from(x).map_err(|_| format!("{campo} grande demais"))?;
    Ok(if neg { -x } else { x })
}

/// Uma cotação do formato de `ticker/24hr`.
pub fn de_ticker_binance(v: &Value) -> Result<Cotacao, String> {
    let simbolo = v.get("symbol").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if !simbolo_valido(&simbolo) {
        return Err(format!("símbolo inválido na resposta: {simbolo}"));
    }
    let c = Cotacao {
        ultimo_e8: e8(v, "lastPrice")?,
        variacao_pct_e8: e8(v, "priceChangePercent")?,
        abertura_e8: e8(v, "openPrice")?,
        fech_anterior_e8: e8(v, "prevClosePrice")?,
        maximo_e8: e8(v, "highPrice")?,
        minimo_e8: e8(v, "lowPrice")?,
        vwap_e8: e8(v, "weightedAvgPrice")?,
        oferta_compra_e8: e8(v, "bidPrice")?,
        oferta_venda_e8: e8(v, "askPrice")?,
        volume_e8: e8_grande(v, "volume")?,
        financeiro_e8: e8_grande(v, "quoteVolume")?,
        negocios: v.get("count").and_then(|x| x.as_i64()).ok_or("count ausente")?,
        hora_ms: v.get("closeTime").and_then(|x| x.as_i64()).ok_or("closeTime ausente")?,
        simbolo,
    };
    if c.ultimo_e8 < 0 || c.minimo_e8 > c.maximo_e8 || c.negocios < 0 {
        return Err(format!("cotação incoerente para {}", c.simbolo));
    }
    Ok(c)
}

/// Resposta inteira (lista). Símbolo com erro fica de fora e vai para a
/// lista de avisos; a resposta só falha se não for uma lista.
pub fn de_resposta_binance(v: &Value) -> Result<(Vec<Cotacao>, Vec<String>), String> {
    let lista = match v {
        Value::Array(a) => a.as_slice(),
        Value::Object(o) if o.contains_key("symbol") => std::slice::from_ref(v),
        Value::Object(o) => {
            let msg = o.get("msg").and_then(|x| x.as_str()).unwrap_or("resposta inesperada");
            return Err(format!("a Binance recusou: {msg}"));
        }
        _ => return Err("resposta inesperada da Binance".into()),
    };
    let mut ok = Vec::new();
    let mut avisos = Vec::new();
    for x in lista {
        match de_ticker_binance(x) {
            Ok(c) => ok.push(c),
            Err(e) => avisos.push(e),
        }
    }
    Ok((ok, avisos))
}

/// Endereço do pedido para a lista de símbolos (já limpa).
pub fn url_binance(base: &str, simbolos: &[String]) -> String {
    let lista: Vec<String> = simbolos.iter().map(|s| format!("%22{s}%22")).collect();
    format!("{base}/api/v3/ticker/24hr?symbols=%5B{}%5D", lista.join(","))
}

/// Busca as cotações públicas (sem conta). Até 5 s.
pub async fn buscar_binance(base: &str, simbolos: &[String]) -> Result<(Vec<Cotacao>, Vec<String>), String> {
    let simbolos = limpar_simbolos(simbolos)?;
    let cli = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .user_agent("wt-trade-ia")
        .build()
        .map_err(|e| e.to_string())?;
    let resp = cli.get(url_binance(base, &simbolos)).send().await
        .map_err(|e| format!("sem conexão com a Binance: {e}"))?;
    let status = resp.status();
    let texto = resp.text().await.map_err(|e| format!("resposta cortada: {e}"))?;
    let v: Value = serde_json::from_str(&texto)
        .map_err(|_| format!("resposta ilegível da Binance (HTTP {})", status.as_u16()))?;
    de_resposta_binance(&v)
}

impl Cotacao {
    pub fn json(&self) -> Value {
        json!({
            "simbolo": self.simbolo,
            "ultimo_e8": self.ultimo_e8, "variacao_pct_e8": self.variacao_pct_e8,
            "abertura_e8": self.abertura_e8, "fech_anterior_e8": self.fech_anterior_e8,
            "maximo_e8": self.maximo_e8, "minimo_e8": self.minimo_e8, "vwap_e8": self.vwap_e8,
            "oferta_compra_e8": self.oferta_compra_e8, "oferta_venda_e8": self.oferta_venda_e8,
            "volume_e8": self.volume_e8.to_string(), "financeiro_e8": self.financeiro_e8.to_string(),
            "negocios": self.negocios, "hora_ms": self.hora_ms,
        })
    }
}

/// JSON da resposta do monitor.
pub fn resposta_json(cotacoes: &[Cotacao], avisos: &[String]) -> Value {
    json!({
        "fonte": "Binance à vista, dados públicos de 24 h (sem conta)",
        "cotacoes": cotacoes.iter().map(Cotacao::json).collect::<Vec<_>>(),
        "avisos": avisos,
        "nota": "Janela móvel das últimas 24 h na Binance. Não é previsão nem recomendação.",
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../tests/dados/ticker24h_binance.json")).unwrap()
    }

    #[test]
    fn le_a_resposta_e_separa_o_que_nao_presta() {
        let (c, avisos) = de_resposta_binance(&fixture()).unwrap();
        assert_eq!(c.len(), 2, "{avisos:?}");
        assert_eq!(avisos.len(), 1);
        let btc = &c[0];
        assert_eq!(btc.simbolo, "BTCUSDT");
        assert_eq!(btc.ultimo_e8, 10_425_001_000_000);
        assert_eq!(btc.variacao_pct_e8, -123_400_000);
        assert_eq!(btc.negocios, 2_514_773);
        assert_eq!(btc.vwap_e8, 10_388_734_123_456);
        let pepe = &c[1];
        assert_eq!(pepe.ultimo_e8, 1_234, "preço de 8 casas não vira zero");
        assert_eq!(pepe.variacao_pct_e8, 512_000_000);
        assert_eq!(pepe.volume_e8, 91_234_567_890_100_000_000);
        let j = resposta_json(&c, &avisos);
        assert_eq!(j["cotacoes"][0]["oferta_venda_e8"], 10_425_002_000_000i64);
        assert_eq!(j["cotacoes"][1]["volume_e8"], "91234567890100000000");
    }

    #[test]
    fn simbolos_e_endereco() {
        let s = limpar_simbolos(&["btcusdt".into(), "BTCUSDT".into(), " ethusdt ".into()]).unwrap();
        assert_eq!(s, vec!["BTCUSDT", "ETHUSDT"]);
        assert_eq!(url_binance("https://x", &s),
                   "https://x/api/v3/ticker/24hr?symbols=%5B%22BTCUSDT%22,%22ETHUSDT%22%5D");
        for ruim in [vec!["BTC/USDT".to_string()], vec![], vec!["A".into()], vec!["X\"]".into()]] {
            assert!(limpar_simbolos(&ruim).is_err(), "{ruim:?}");
        }
        let muitos: Vec<String> = (0..51).map(|i| format!("S{i}USDT")).collect();
        assert!(limpar_simbolos(&muitos).is_err());
    }

    #[test]
    fn erro_da_binance_vira_mensagem() {
        let e = de_resposta_binance(&json!({"code": -1121, "msg": "Invalid symbol."})).unwrap_err();
        assert!(e.contains("Invalid symbol"), "{e}");
        assert!(de_resposta_binance(&json!(3)).is_err());
    }

    /// Servidor local de uma resposta só, no lugar da Binance.
    async fn servidor(corpo: String, status: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let h = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = s.read(&mut buf).await.unwrap();
            let pedido = String::from_utf8_lossy(&buf[..n]).to_string();
            let r = format!("HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{corpo}", corpo.len());
            s.write_all(r.as_bytes()).await.unwrap();
            pedido
        });
        (base, h)
    }

    #[tokio::test]
    async fn busca_pelo_endereco_publico_sem_chave() {
        let (base, h) = servidor(fixture().to_string(), "200 OK").await;
        let (c, avisos) = buscar_binance(&base, &["BTCUSDT".into(), "PEPEUSDT".into()]).await.unwrap();
        assert_eq!((c.len(), avisos.len()), (2, 1));
        let pedido = h.await.unwrap();
        assert!(pedido.starts_with("GET /api/v3/ticker/24hr?symbols=%5B%22BTCUSDT%22,%22PEPEUSDT%22%5D "), "{pedido}");
        assert!(!pedido.to_ascii_lowercase().contains("x-mbx-apikey"), "sem chave de API");
        let (base, _h) = servidor(r#"{"code":-1121,"msg":"Invalid symbol."}"#.into(), "400 Bad Request").await;
        let e = buscar_binance(&base, &["XYZUSDT".into()]).await.unwrap_err();
        assert!(e.contains("Invalid symbol"), "{e}");
        let e = buscar_binance("http://127.0.0.1:9", &["BTCUSDT".into()]).await.unwrap_err();
        assert!(e.contains("sem conexão"), "{e}");
    }
}
