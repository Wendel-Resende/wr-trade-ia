//! wt_gravar_b3 — grava WIN/WDO pelo MT5 (MCP local) no formato da mesa.
//!
//! Só leitura: lê ticks e o livro do terminal (loopback, chave do MCP no
//! ambiente) e grava `fita-raw.jsonl`, `ativo.json` e `captura.json`. Não
//! envia ordem e não mexe na conta.
//!
//! O agressor vem só das flags do tick (`TICK_FLAG_BUY` / `TICK_FLAG_SELL`).
//! Se o MCP do terminal não mandar as flags, a gravação PARA com o motivo:
//! sem elas não dá para separar negócio de cotação nem ler o agressor.
//!
//! Uso (PowerShell):
//!   $env:WR_MT5_MCP_KEY = Get-Content C:\WR\.mt5_mcp_token
//!   cargo run -p wt-core --bin wt_gravar_b3 -- --simbolo WDOF27 --segundos 600
//!
//! Opções: --saida <pasta> (padrão data/b3/<símbolo>-<UTC>), --segundos N
//! (0 = até Ctrl+C), --livro-ms 500, --ticks-ms 500, --endpoint <url>,
//! --ferramenta-ticks get_chart_ticks_history, --tick <passo> e
//! --valor-ponto <R$> (obrigatórios fora de WIN/WDO).

use std::io::BufWriter;
use std::path::PathBuf;

use chrono::Utc;
use serde_json::{json, Value};
use tokio::time::{interval, Duration, MissedTickBehavior};

use wt_core::connectors::mt5_mcp::{hora_tick_ms, ms_para_servidor};
use wt_core::connectors::Mt5McpConnector;
use wt_core::datasource::MarketDataSource;
use wt_core::fita_b3::{ativo_b3_conhecido, negocio_de_tick_mt5, AtivoB3, Dedup, EscritorFita};
use wt_core::model::BookSide;

fn agora_ms() -> i64 {
    Utc::now().timestamp_millis()
}

fn sair(msg: &str) -> ! {
    eprintln!("wt_gravar_b3: {msg}");
    std::process::exit(1);
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |nome: &str| -> Option<String> {
        args.windows(2).find(|w| w[0] == format!("--{nome}")).map(|w| w[1].clone())
    };
    let simbolo = arg("simbolo").unwrap_or_default().trim().to_ascii_uppercase();
    if simbolo.is_empty() || simbolo.len() > 20
        || !simbolo.chars().all(|c| c.is_ascii_alphanumeric()) {
        sair("--simbolo obrigatório (letras e números, ex.: WDOF27)");
    }
    let ativo = match (arg("tick"), arg("valor-ponto")) {
        (Some(t), Some(v)) => AtivoB3 { simbolo: simbolo.clone(), tick: t, valor_ponto: v },
        _ => ativo_b3_conhecido(&simbolo).unwrap_or_else(|| {
            sair("passo e valor do ponto só são conhecidos para WIN e WDO; \
                  para outro contrato use --tick e --valor-ponto")
        }),
    };
    let segundos: u64 = arg("segundos").and_then(|s| s.parse().ok()).unwrap_or(0);
    let livro_ms: u64 = arg("livro-ms").and_then(|s| s.parse().ok()).unwrap_or(500).max(100);
    let ticks_ms: u64 = arg("ticks-ms").and_then(|s| s.parse().ok()).unwrap_or(500).max(100);
    let ferramenta = arg("ferramenta-ticks").unwrap_or_else(|| "get_chart_ticks_history".into());
    let endpoint = arg("endpoint").or_else(|| std::env::var("WR_MT5_ENDPOINT").ok())
        .unwrap_or_else(|| "http://127.0.0.1:22346/mcp".into());
    let chave = std::env::var("WR_MT5_MCP_KEY").unwrap_or_default();
    let mt5 = Mt5McpConnector::new(&endpoint, &chave)
        .unwrap_or_else(|e| sair(&format!("conector inválido: {e}")));

    let saida: PathBuf = arg("saida").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from("data").join("b3")
            .join(format!("{}-{}", simbolo, Utc::now().format("%Y%m%dT%H%M%SZ")))
    });
    if saida.exists() && saida.read_dir().map(|mut d| d.next().is_some()).unwrap_or(false) {
        sair(&format!("pasta já tem arquivos, não sobrescrevo: {}", saida.display()));
    }
    std::fs::create_dir_all(&saida).unwrap_or_else(|e| sair(&format!("pasta: {e}")));

    // o ativo vem antes da fita (a mesa só lê a fita depois dele)
    let ativo_json = json!({
        "simbolo": ativo.simbolo, "tick": ativo.tick, "base": "contratos",
        "cotacao": "pontos", "valor_ponto": ativo.valor_ponto,
        "moeda_resultado": "BRL", "mercado": "b3",
    });
    std::fs::write(saida.join("ativo.json"), ativo_json.to_string())
        .unwrap_or_else(|e| sair(&format!("ativo.json: {e}")));
    let arq = std::fs::File::create(saida.join("fita-raw.jsonl"))
        .unwrap_or_else(|e| sair(&format!("fita: {e}")));
    let mut fita = EscritorFita::novo(BufWriter::new(arq));

    let _ = mt5.tool("market_book_subscribe", json!({ "symbol": simbolo })).await;
    let inicio = agora_ms();
    let mut dedup = Dedup::default();
    let mut livro_it = interval(Duration::from_millis(livro_ms));
    let mut ticks_it = interval(Duration::from_millis(ticks_ms));
    livro_it.set_missed_tick_behavior(MissedTickBehavior::Skip);
    ticks_it.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let ctrl = tokio::signal::ctrl_c();
    tokio::pin!(ctrl);
    let mut falha: Option<String> = None;
    let mut erros_fonte = 0u64;

    loop {
        if segundos > 0 && agora_ms() - inicio >= segundos as i64 * 1000 {
            break;
        }
        tokio::select! {
            _ = livro_it.tick() => {
                match mt5.book(&simbolo).await {
                    Ok(b) => {
                        let mut bids: Vec<(i64, i64)> = b.levels.iter()
                            .filter(|l| l.side == BookSide::Bid)
                            .map(|l| (l.price_micros, l.quantity)).collect();
                        let mut asks: Vec<(i64, i64)> = b.levels.iter()
                            .filter(|l| l.side == BookSide::Ask)
                            .map(|l| (l.price_micros, l.quantity)).collect();
                        bids.sort_by(|a, b| b.0.cmp(&a.0));
                        asks.sort_by(|a, b| a.0.cmp(&b.0));
                        // mercado fechado devolve livro vazio: não grava
                        if !bids.is_empty() && !asks.is_empty() {
                            if let Err(e) = fita.livro(agora_ms(), &bids, &asks) {
                                falha = Some(format!("escrita da fita: {e}"));
                                break;
                            }
                        }
                    }
                    Err(e) => {
                        erros_fonte += 1;
                        eprintln!("livro: {e}");
                    }
                }
            }
            _ = ticks_it.tick() => {
                let desde = dedup.desde_ms().unwrap_or(inicio);
                let a = json!({
                    "symbol": simbolo,
                    "datetime_from": ms_para_servidor(desde),
                    "datetime_to": ms_para_servidor(agora_ms() + 1000),
                });
                let v = match mt5.tool(&ferramenta, a).await {
                    Ok(v) => v,
                    Err(e) => { erros_fonte += 1; eprintln!("ticks: {e}"); continue; }
                };
                let lista: Vec<Value> = v.get("history").and_then(Value::as_array)
                    .or_else(|| v.as_array()).cloned().unwrap_or_default();
                let horas: Vec<i64> = lista.iter()
                    .map(|t| hora_tick_ms(t.get("time_ms").or_else(|| t.get("time_msc"))))
                    .collect();
                let recebido = agora_ms();
                for i in dedup.novos(&horas) {
                    if horas[i] < inicio {
                        continue; // antes do começo da gravação
                    }
                    match negocio_de_tick_mt5(&lista[i], horas[i]) {
                        Ok(None) => {}
                        Ok(Some(n)) => {
                            if let Err(e) = fita.negocio(recebido, &n, "mt5_flags") {
                                falha = Some(format!("escrita da fita: {e}"));
                                break;
                            }
                        }
                        Err(e) => { falha = Some(e); break; }
                    }
                }
                if falha.is_some() {
                    break;
                }
            }
            _ = &mut ctrl => break,
        }
    }

    let fim = fita.fim(agora_ms()).unwrap_or_else(|e| sair(&format!("fim da fita: {e}")));
    let mut meta = fita.meta(&ativo, "MT5 do terminal local (MCP, só leitura)",
                             "oficial: flags do tick (TICK_FLAG_BUY/SELL)");
    meta["erros_da_fonte"] = json!(erros_fonte);
    meta["fim_coleta_ms"] = json!(fim);
    if let Some(f) = &falha {
        meta["falha"] = json!(f);
    }
    std::fs::write(saida.join("captura.json"),
                   serde_json::to_string_pretty(&meta).unwrap_or_default())
        .unwrap_or_else(|e| sair(&format!("captura.json: {e}")));
    println!("{}", serde_json::to_string_pretty(&meta).unwrap_or_default());
    println!("gravado em {}", saida.display());
    if let Some(f) = falha {
        sair(&f);
    }
}
