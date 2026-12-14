//! Conector MT5 via MCP nativo do terminal (StreamableHTTP + JSON-RPC).
//!
//! Porta da segurança da WR Trade Pro: Bearer key só em loopback/privado
//! (allowlist SSRF), nunca logar a chave. Protocolo verificado ao vivo em
//! 10/12/2026 contra XPMT5 build 6230 (106 tools).

use async_trait::async_trait;
use chrono::TimeZone;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

use crate::datasource::{CandleRequest, MarketDataSource, SourceError, TickRequest};
use crate::model::{BookLevel, BookSide, BookSnapshot, Candle, Tick};

/// Allowlist de host (porta da regra SSRF da WR Trade Pro).
pub fn is_allowed_host(hostname: &str) -> bool {
    let h = hostname.trim_start_matches('[').trim_end_matches(']');
    if h == "127.0.0.1" || h == "::1" || h == "localhost" {
        return true;
    }
    // faixa privada do vEthernet WSL (172.16.0.0/12), só para dev
    let parts: Vec<&str> = h.split('.').collect();
    if parts.len() == 4 {
        if let (Ok(a), Ok(b)) = (parts[0].parse::<u16>(), parts[1].parse::<u16>()) {
            if a == 172 && (16..=31).contains(&b) {
                return parts[2..].iter().all(|p| p.parse::<u16>().is_ok());
            }
        }
    }
    false
}

#[derive(Clone)]
pub struct Mt5McpConnector {
    http: reqwest::Client,
    endpoint: String,
    api_key: String,
    session: Arc<Mutex<Option<String>>>,
}

impl Mt5McpConnector {
    /// Cria o conector validando endpoint (allowlist) e chave.
    pub fn new(endpoint: &str, api_key: &str) -> Result<Self, SourceError> {
        let url = reqwest::Url::parse(endpoint)
            .map_err(|e| SourceError::Transport(format!("endpoint inválido: {e}")))?;
        if url.scheme() != "http" || !is_allowed_host(url.host_str().unwrap_or("")) {
            return Err(SourceError::Transport(
                "endpoint fora da allowlist (somente loopback ou 172.16-31.x)".into(),
            ));
        }
        if api_key.trim().is_empty() {
            return Err(SourceError::Transport("api key vazia".into()));
        }
        Ok(Self {
            http: reqwest::Client::new(),
            endpoint: endpoint.trim_end_matches('/').to_string(),
            api_key: api_key.trim().to_string(),
            session: Arc::new(Mutex::new(None)),
        })
    }

    async fn rpc(&self, body: Value) -> Result<Value, SourceError> {
        let headers = self.headers(None).await;
        let resp = self
            .http
            .post(&self.endpoint)
            .headers(headers)
            .json(&body)
            .send()
            .await
            .map_err(|e| SourceError::Transport(e.to_string()))?;
        let status = resp.status();
        let sid = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let text = resp
            .text()
            .await
            .map_err(|e| SourceError::Transport(e.to_string()))?;
        if !status.is_success() {
            return Err(SourceError::Protocol(format!("HTTP {status}: {}", &text[..text.len().min(200)])));
        }
        if let Some(sid) = sid {
            *self.session.lock().unwrap() = Some(sid);
        }
        parse_sse_or_json(&text)
    }

    async fn headers(&self, _unused: Option<()>) -> reqwest::header::HeaderMap {
        let mut h = reqwest::header::HeaderMap::new();
        h.insert(reqwest::header::CONTENT_TYPE, "application/json".parse().unwrap());
        h.insert(
            reqwest::header::ACCEPT,
            "application/json, text/event-stream".parse().unwrap(),
        );
        h.insert(
            "authorization",
            format!("Bearer {}", self.api_key).parse().unwrap(),
        );
        if let Some(sid) = self.session.lock().unwrap().as_ref() {
            if let Ok(v) = sid.parse() {
                h.insert("mcp-session-id", v);
            }
        }
        h
    }

    /// Garante sessão MCP (initialize + initialized).
    async fn ensure_session(&self) -> Result<(), SourceError> {
        if self.session.lock().unwrap().is_some() {
            return Ok(());
        }
        let init = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "wt-core", "version": env!("CARGO_PKG_VERSION") }
            }
        });
        self.rpc(init).await?;
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        self.rpc(note).await?;
        Ok(())
    }

    /// Chama uma ferramenta e retorna o texto cru do primeiro content.
    async fn tool_call_text(&self, name: &str, args: Value) -> Result<String, SourceError> {
        self.ensure_session().await?;
        let req = json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": name, "arguments": args }
        });
        let resp = self.rpc(req).await?;
        if let Some(err) = resp.get("error") {
            return Err(SourceError::Protocol(err.to_string()));
        }
        resp.pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| SourceError::Parse("resposta sem content".into()))
    }

    /// Chama uma ferramenta MCP e retorna o resultado como Value.
    /// Público para o executor e para o servidor wt-mcp.
    pub async fn tool(&self, name: &str, args: Value) -> Result<Value, SourceError> {
        self.tool_call(name, args).await
    }

    /// Chama uma ferramenta e retorna o texto do primeiro content como Value.
    async fn tool_call(&self, name: &str, args: Value) -> Result<Value, SourceError> {
        let content = self.tool_call_text(name, args).await?;
        let v: Value = serde_json::from_str(&content)
            .map_err(|e| SourceError::Parse(format!("content não-JSON: {e}")))?;
        if v.get("ok").and_then(Value::as_bool) == Some(false) {
            return Err(SourceError::NotFound(content.chars().take(200).collect()));
        }
        Ok(v)
    }
}

/// Resposta pode ser JSON puro, SSE ("data: {...}") ou vazia (202 de notificação).
fn parse_sse_or_json(text: &str) -> Result<Value, SourceError> {
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    if let Ok(v) = serde_json::from_str(text) {
        return Ok(v);
    }
    for line in text.lines() {
        if let Some(data) = line.strip_prefix("data: ") {
            if let Ok(v) = serde_json::from_str(data) {
                return Ok(v);
            }
        }
    }
    Err(SourceError::Parse(format!("resposta não parseável: {}", &text[..text.len().min(200)])))
}

fn f64_field(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

/// Offset do servidor MT5 (Brasília, GMT-3). Configurável via
/// `WR_MT5_TZ_OFFSET_HOURS` (ex.: "-3"). Verificado ao vivo 10/12/2026:
/// o servidor ignora o sufixo Z das requisições e devolve times na
/// hora local do servidor; por isso tudo naive aqui é GMT-3.
pub fn server_offset() -> chrono::FixedOffset {
    let h: i32 = std::env::var("WR_MT5_TZ_OFFSET_HOURS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(-3);
    // h = UTC + h; FixedOffset::west assume offset negativo
    chrono::FixedOffset::west_opt(-h * 3600)
        .unwrap_or_else(|| chrono::FixedOffset::west(3 * 3600))
}

/// Interpreta um datetime naive do MT5 (hora do servidor) e devolve em UTC.
fn mt5_naive_to_utc_ms(s: &str) -> Option<i64> {
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(s, fmt) {
            let off = server_offset();
            if let Some(dt) = off.from_local_datetime(&naive).earliest() {
                return Some(dt.with_timezone(&chrono::Utc).timestamp_millis());
            }
        }
    }
    None
}

/// Normaliza um timestamp de resposta para string UTC com Z.
/// Strings com offset explícito passam por UTC sem mudança de valor.
fn normalize_ts_str(s: &str) -> String {
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(s) {
        return d.with_timezone(&chrono::Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string();
    }
    if let Some(ms) = mt5_naive_to_utc_ms(s) {
        return chrono::DateTime::from_timestamp_millis(ms)
            .map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .unwrap_or_else(|| s.to_string());
    }
    s.to_string()
}

/// Converte uma janela de requisição (UTC com Z, ou naive do servidor)
/// para o formato que o servidor entende: naive na hora do servidor.
fn window_to_server_naive(s: &str) -> String {
    let dt = if let Ok(d) = chrono::DateTime::parse_from_rfc3339(s) {
        d.with_timezone(&chrono::Utc)
    } else {
        // sem offset: já é hora do servidor, passa direto
        return s.to_string();
    };
    let server = dt.with_timezone(&server_offset());
    server.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// "time_ms" pode ser número (ms epoch UTC) ou string (formato real do
/// MT5: ISO 8601 sem timezone, hora local do servidor GMT-3).
fn parse_time_ms(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => {
            if let Ok(d) = chrono::DateTime::parse_from_rfc3339(s) {
                return d.timestamp_millis();
            }
            mt5_naive_to_utc_ms(s).unwrap_or(0)
        }
        _ => 0,
    }
}

/// r35: hora de um tick (`time_ms` número ou ISO na hora do servidor) em
/// ms UTC; 0 se ilegível.
pub fn hora_tick_ms(v: Option<&Value>) -> i64 {
    parse_time_ms(v)
}

/// r35: ms UTC para o texto que o servidor entende (hora local dele, em
/// segundos inteiros, arredondado para baixo).
pub fn ms_para_servidor(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms - ms.rem_euclid(1000))
        .map(|d| d.with_timezone(&server_offset()).format("%Y-%m-%dT%H:%M:%S").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod time_tests {
    use super::{normalize_ts_str, parse_time_ms, window_to_server_naive};
    use serde_json::json;

    #[test]
    fn iso_sem_timezone_vira_millis() {
        // naive = hora do servidor (GMT-3): 13:00 local = 16:00 UTC
        let v = parse_time_ms(Some(&json!("2026-12-09T13:00:00.240")));
        let utc16 = chrono::DateTime::parse_from_rfc3339("2026-12-09T16:00:00Z")
            .unwrap()
            .timestamp_millis();
        assert_eq!(v, utc16 + 240);
        let v2 = parse_time_ms(Some(&json!("2026-12-09T13:00:00Z")));
        let utc13 = chrono::DateTime::parse_from_rfc3339("2026-12-09T13:00:00Z")
            .unwrap()
            .timestamp_millis();
        assert_eq!(v2, utc13); // com offset explícito, passa direto
    }

    #[test]
    fn naive_servidor_vira_utc() {
        // 13:00 no servidor GMT-3 = 16:00 UTC
        let v = parse_time_ms(Some(&json!("2026-12-09T13:00:00")));
        let utc = chrono::DateTime::parse_from_rfc3339("2026-12-09T16:00:00Z")
            .unwrap()
            .timestamp_millis();
        assert_eq!(v, utc);
        assert_eq!(normalize_ts_str("2026-12-09T13:00:00"), "2026-12-09T16:00:00Z");
    }

    #[test]
    fn janela_requisicao_vira_naive_servidor() {
        // 16:00 UTC = 13:00 no servidor
        assert_eq!(window_to_server_naive("2026-12-09T16:00:00Z"), "2026-12-09T13:00:00");
        // sem offset passa direto
        assert_eq!(window_to_server_naive("2026-12-09T13:00:00"), "2026-12-09T13:00:00");
    }

    #[test]
    fn ms_vira_hora_do_servidor_em_segundos() {
        let utc16 = chrono::DateTime::parse_from_rfc3339("2026-12-09T16:00:00Z")
            .unwrap().timestamp_millis();
        assert_eq!(super::ms_para_servidor(utc16 + 999), "2026-12-09T13:00:00");
        assert_eq!(super::hora_tick_ms(Some(&json!("2026-12-09T13:00:00.250"))), utc16 + 250);
    }

    #[test]
    fn numero_passa_direto() {
        assert_eq!(parse_time_ms(Some(&json!(123456))), 123456);
        assert_eq!(parse_time_ms(None), 0);
    }
}

#[async_trait]
impl MarketDataSource for Mt5McpConnector {
    fn kind(&self) -> &'static str {
        "mt5-mcp"
    }

    async fn candles(&self, req: &CandleRequest) -> Result<Vec<Candle>, SourceError> {
        let mut args = json!({
            "symbol": req.instrument.ticker,
            "period": req.period.as_str(),
            "datetime_from": window_to_server_naive(&req.from),
            "datetime_to": window_to_server_naive(&req.to),
        });
        if let Some(limit) = req.limit {
            args["limit"] = json!(limit);
        }
        let v = self.tool_call("get_chart_history", args).await?;
        let history = v
            .get("history")
            .and_then(Value::as_array)
            .ok_or_else(|| SourceError::Parse("sem campo history".into()))?;
        let mut out = Vec::with_capacity(history.len());
        for bar in history {
            let (Some(t), Some(o), Some(h), Some(l), Some(c)) = (
                bar.get("time").and_then(Value::as_str),
                f64_field(bar, "open"),
                f64_field(bar, "high"),
                f64_field(bar, "low"),
                f64_field(bar, "close"),
            ) else {
                continue;
            };
            out.push(Candle {
                time: normalize_ts_str(t),
                open_micros: crate::model::to_micros(o),
                high_micros: crate::model::to_micros(h),
                low_micros: crate::model::to_micros(l),
                close_micros: crate::model::to_micros(c),
                tick_volume: bar.get("tick_volume").and_then(Value::as_i64).unwrap_or(0),
                volume: bar.get("volume").and_then(Value::as_i64).unwrap_or(0),
                spread: bar.get("spread").and_then(Value::as_i64),
            });
        }
        Ok(out)
    }

    async fn ticks(&self, req: &TickRequest) -> Result<Vec<Tick>, SourceError> {
        let mut args = json!({
            "symbol": req.instrument.ticker,
            "datetime_from": window_to_server_naive(&req.from),
            "datetime_to": window_to_server_naive(&req.to),
        });
        if let Some(limit) = req.limit {
            args["limit"] = json!(limit);
        }
        let v = self.tool_call("get_chart_ticks_history", args).await?;
        // Formato verificado ao vivo 10/12/2026 (XP build 6230):
        // {symbol, period:"tick", ok, history:[{time_ms: ISO, bid, ask, last, volume}]}
        let arr = v
            .get("history")
            .and_then(Value::as_array)
            .or_else(|| v.as_array())
            .ok_or_else(|| SourceError::Parse("ticks: array não encontrado".into()))?;
        let mut out = Vec::with_capacity(arr.len());
        for t in arr {
            let opt_micros = |k: &str| f64_field(t, k).map(crate::model::to_micros);
            out.push(Tick {
                time_ms: parse_time_ms(t.get("time_ms")),
                bid_micros: opt_micros("bid"),
                ask_micros: opt_micros("ask"),
                last_micros: opt_micros("last"),
                volume: f64_field(t, "volume").map(|v| v as i64),
            });
        }
        Ok(out)
    }

    /// Livro de ofertas via market_book_* (XP build 6230, verificado 10/12/2026).
    /// Requer subscribe prévio; mercado fechado devolve levels vazios.
    async fn book(&self, symbol: &str) -> Result<BookSnapshot, SourceError> {
        // subscribe é idempotente no terminal: "already exists" é sucesso.
        let _ = self.tool_call_text("market_book_subscribe", json!({ "symbol": symbol })).await;
        let v = self.tool_call("market_book_get", json!({ "symbol": symbol })).await?;
        let depth = v.get("symbol_book_depth").and_then(Value::as_i64);
        let mut levels = Vec::new();
        if let Some(arr) = v.get("levels").and_then(Value::as_array) {
            for lv in arr {
                let side = match lv.get("type").or_else(|| lv.get("side")).and_then(Value::as_str) {
                    Some("bid") | Some("buy") => BookSide::Bid,
                    _ => BookSide::Ask,
                };
                let quantity = lv
                    .get("volume")
                    .or_else(|| lv.get("quantity"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                levels.push(BookLevel {
                    price_micros: f64_field(lv, "price").map(crate::model::to_micros).unwrap_or(0),
                    quantity,
                    side,
                });
            }
        }
        Ok(BookSnapshot { symbol: symbol.to_string(), depth, levels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_ssrf() {
        assert!(is_allowed_host("127.0.0.1"));
        assert!(is_allowed_host("localhost"));
        assert!(is_allowed_host("::1"));
        assert!(is_allowed_host("172.20.5.4")); // vEthernet WSL
        assert!(!is_allowed_host("172.32.0.1")); // fora da faixa
        assert!(!is_allowed_host("8.8.8.8"));
        assert!(!is_allowed_host("exemplo.com"));
    }

    #[test]
    fn endpoint_fora_da_allowlist_rejeitado() {
        let r = Mt5McpConnector::new("http://93.184.216.34/mcp", "x");
        assert!(r.is_err());
        let r2 = Mt5McpConnector::new("http://127.0.0.1:22346/mcp", "");
        assert!(r2.is_err());
    }

    #[tokio::test]
    async fn parse_sse() {
        let v = parse_sse_or_json("event: message\ndata: {\"ok\":true}\n\n").unwrap();
        assert_eq!(v["ok"], true);
    }
}