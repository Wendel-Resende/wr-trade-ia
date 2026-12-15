//! wt-mcp — servidor MCP (stdio) da WR Trade IA.
//!
//! Interface AI-first: a IA local conecta e usa as ferramentas de leitura
//! e o workflow governado de operação. JSON-RPC 2.0 puro sobre stdio
//! (protocolo MCP, sem dependências extras).
//!
//! Ferramentas:
//!   leitura:   market.candles, market.ticks, market.book, account.info,
//!              killswitch.get, trade.status, orders.list, flow.aggression,
//!              flow.alerts, flow.indicators, flow.sessions, desk.snapshot,
//!              market.quotes, flow.tape, sim.status
//!   operação:  trade.propose, trade.execute
//!   simulador: sim.order (r61) — só deixa um pedido na fila da sessão; a
//!              mesa decide (aprovação na tela ou "sozinho com limites",
//!              modo e limites escolhidos só na tela). Nada sai da mesa.
//!
//! Regra de ouro: leitura irrestrita; execução sempre atrás de
//! RiskDecision + aprovação humana NA TELA DA WR + kill switch + limites.
//! O store é aberto como `Role::Agent`: este processo não consegue aprovar,
//! rejeitar nem religar o kill switch, nem recebe código de aprovação.

use std::io::Write;

use chrono::Utc;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use wt_core::agressao::alertas::Regras as RegrasAlerta;
use wt_core::connectors::Mt5McpConnector;
use wt_core::datasource::{CandleRequest, MarketDataSource, Period, TickRequest};
use wt_core::executor::{GovernedExecutor, Mt5OrderGateway, OrderGateway};
use wt_core::governance::limits::ExecutionLimits;
use wt_core::governance::policy::{PortfolioContext, RiskPolicy};
use wt_core::governance::store::{GovernanceStore, Role};
use wt_core::governance::types::*;
use wt_core::governance::workflow::{GovernedWorkflow, Submission};
use wt_core::instruments::InstrumentId;
use wt_core::orders::{GatewayBroker, OrderSpec, OrderType};

const PROTOCOL_VERSION: &str = "2025-06-18";

fn tool(name: &str, description: &str, schema: Value) -> Value {
    json!({ "name": name, "description": description, "inputSchema": schema })
}

fn tools_list() -> Value {
    json!({ "tools": [
        tool("market.candles", "Candles OHLCV do data lake ou da fonte conectada",
             json!({"type":"object","properties":{
                 "symbol":{"type":"string"},"period":{"type":"string","enum":["M1","M5","M15","M30","H1","H4","D1","W1","MN1"]},
                 "from":{"type":"string","description":"ISO 8601"},"to":{"type":"string"}},
               "required":["symbol","period","from","to"]})),
        tool("market.ticks", "Ticks/histórico de preços da fonte",
             json!({"type":"object","properties":{
                 "symbol":{"type":"string"},"from":{"type":"string"},"to":{"type":"string"},
                 "limit":{"type":"integer"}},
               "required":["symbol","from","to"]})),
        tool("market.book", "Livro de ofertas (DOM) da fonte",
             json!({"type":"object","properties":{"symbol":{"type":"string"}},"required":["symbol"]})),
        tool("account.info", "Conta conectada (corretora, tipo, equity)",
             json!({"type":"object","properties":{}})),
        tool("killswitch.get", "Estado do kill switch (só leitura; ligar e desligar é na tela da WR)",
             json!({"type":"object","properties":{}})),
        tool("trade.propose", "Propor operação (risco decide; o operador aprova na tela da WR; nunca executa)",
             json!({"type":"object","properties":{
                 "id":{"type":"string","description":"opcional; gerado se omitido"},
                 "symbol":{"type":"string"},"side":{"type":"string","enum":["buy","sell"]},
                 "quantity":{"type":"integer","description":"centilotes (100 = 1 lote)"},
                 "ref_price_micros":{"type":"integer"},
                 "order_type":{"type":"string","enum":["market","limit","stop_limit"],"description":"padrão market"},
                 "limit_price_micros":{"type":"integer","description":"limit e stop_limit"},
                 "stop_price_micros":{"type":"integer","description":"só stop_limit (disparo)"},
                 "rationale":{"type":"string"},"source":{"type":"string"}},
               "required":["symbol","side","quantity","ref_price_micros","rationale"]})),
        tool("trade.status", "Estado de uma intenção de ordem",
             json!({"type":"object","properties":{"intent_id":{"type":"string"}},"required":["intent_id"]})),
        tool("orders.list", "Ordens na corretora como o núcleo as conhece (só leitura): estado, executado, preço médio",
             json!({"type":"object","properties":{"limit":{"type":"integer","description":"padrão 50"}}})),
        tool("flow.aggression", "Leitura de agressão de uma sessão gravada pela mesa (só leitura): saldo, rajadas por tipo, absorção cruzada com o livro e tendência pelo fluxo. Descritiva: absorção é hipótese; não é previsão nem recomendação",
             json!({"type":"object","properties":{
                 "session":{"type":"string","description":"pasta da sessão dentro da raiz --sessoes (ex.: 2026-12-12-btcusdt)"},
                 "until_ms":{"type":"integer","description":"opcional: para na primeira linha recebida depois desta hora local (epoch ms); padrão é a fita inteira"},
                 "until_line":{"type":"integer","description":"opcional: lê só as primeiras N linhas da fita (mesma contagem dos pontos do wt-mesa verificar)"},
                 "max_bursts":{"type":"integer","description":"rajadas devolvidas, padrão 20, máximo 200"}},
               "required":["session"]})),
        tool("flow.alerts", "Alertas de fluxo de uma sessão gravada (só leitura): os mesmos avisos da mesa (rajada grande de iniciativa, absorção, absorção com parede no livro, varredura, mudança de tendência pelo fluxo), recalculados da fita. Alerta é leitura do que já aconteceu, não sinal de entrada; absorção é hipótese",
             json!({"type":"object","properties":{
                 "session":{"type":"string","description":"pasta da sessão dentro da raiz --sessoes"},
                 "until_ms":{"type":"integer","description":"opcional: para na primeira linha recebida depois desta hora local (epoch ms)"},
                 "until_line":{"type":"integer","description":"opcional: lê só as primeiras N linhas da fita"},
                 "max_alerts":{"type":"integer","description":"alertas devolvidos (mais recentes primeiro), padrão 50, máximo 500"},
                 "rules":{"type":"object","description":"opcional: liga ou desliga cada alerta; o que faltar fica no padrão da mesa (tudo ligado, 10000 ms entre repetições do mesmo tipo e lado)",
                     "properties":{
                         "iniciativa_grande":{"type":"boolean"},"absorcao_grande":{"type":"boolean"},
                         "absorcao_parede":{"type":"boolean"},"varredura_grande":{"type":"boolean"},
                         "tendencia":{"type":"boolean"},
                         "intervalo_ms":{"type":"integer","description":"0 a 3600000"}}}},
               "required":["session"]})),
        tool("flow.indicators", "Indicadores de fluxo de uma sessão gravada (só leitura): Força de Agressão por vela (compradores, vendedores, delta), saldo acumulado por tipo de volume com zeramento por dia, ano, nunca ou automático, e média móvel opcional. Descreve o fluxo já negociado; não é previsão nem recomendação",
             json!({"type":"object","properties":{
                 "session":{"type":"string","description":"pasta da sessão dentro da raiz --sessoes"},
                 "period_ms":{"type":"integer","description":"tamanho da vela em ms, padrão 60000, de 1000 a 86400000"},
                 "volume_type":{"type":"string","enum":["quantidade","financeiro","negocios"],"description":"padrão quantidade"},
                 "reset":{"type":"string","enum":["automatico","diario","anual","total"],"description":"quando o saldo acumulado volta a zero; automático = diário em velas menores que um dia, anual nas outras. Padrão automático"},
                 "average":{"type":"object","description":"opcional: média móvel de compradores, vendedores e saldo",
                     "properties":{"type":{"type":"string","enum":["aritmetica","exponencial","wilder","ponderada"]},
                                   "n":{"type":"integer","description":"2 a 500"}}},
                 "timezone_offset_ms":{"type":"integer","description":"opcional: fuso para a virada do dia; padrão é o do mercado (B3 -10800000, Binance 0)"},
                 "until_ms":{"type":"integer","description":"opcional: para na primeira linha recebida depois desta hora local (epoch ms)"},
                 "until_line":{"type":"integer","description":"opcional: lê só as primeiras N linhas da fita"},
                 "max_candles":{"type":"integer","description":"velas devolvidas (as mais recentes), padrão 100, máximo 2000"}},
               "required":["session"]})),
        tool("desk.snapshot", "O que está na tela do operador nesta sessão (só leitura): desenhos e níveis do gráfico, Calculadora Pivot, regras de coloração, alertas de preço disparados, opções da Força de Agressão e os indicadores que o operador adicionou ao gráfico (o gráfico abre sem nenhum). Gravado pela mesa; o agente não altera. Não é ordem nem sinal",
             json!({"type":"object","properties":{
                 "session":{"type":"string","description":"pasta da sessão dentro da raiz --sessoes"}},
               "required":["session"]})),
        tool("flow.tape", "Fita em abas de uma sessão gravada (só leitura): ordem_original (negócios seguidos do mesmo agressor no mesmo segundo viram uma linha), compradores, vendedores, saldo e evolucao. Agrupa por corretora onde a fonte informa (B3); na Binance, por tamanho do negócio. Não é previsão nem sinal",
             json!({"type":"object","properties":{
                 "session":{"type":"string","description":"pasta da sessão dentro da raiz --sessoes"},
                 "tab":{"type":"string","enum":["ordem_original","compradores","vendedores","saldo","evolucao"]},
                 "side":{"type":"string","enum":["todos","buy","sell","unknown"],"description":"lado agressor; padrão todos"},
                 "lot_rule":{"type":"string","enum":["igual","menor","menor_igual","maior","maior_igual"],"description":"regra do lote; padrão maior_igual"},
                 "lot":{"type":"integer","description":"lote em quantidade × 1e8 (0 = sem filtro). Na ordem_original vale para o total da linha"},
                 "window_ms":{"type":"integer","description":"só os últimos N ms antes do fim da leitura (ex.: 300000 = 5 minutos)"},
                 "broker":{"type":"integer","description":"código da corretora (só fontes que informam)"},
                 "step_ms":{"type":"integer","description":"passo da evolucao, padrão 60000"},
                 "until_ms":{"type":"integer","description":"opcional: para na primeira linha recebida depois desta hora local (epoch ms)"},
                 "until_line":{"type":"integer","description":"opcional: lê só as primeiras N linhas da fita"},
                 "max_rows":{"type":"integer","description":"linhas devolvidas, padrão 100, máximo 5000"}},
               "required":["session","tab"]})),
        tool("market.quotes", "Cotações públicas das últimas 24 h na Binance à vista (último, variação, abertura, fechamento anterior, máxima, mínima, VWAP, melhores ofertas, volume, financeiro, negócios). Só leitura, sem conta e sem chave. Não é previsão nem recomendação",
             json!({"type":"object","properties":{
                 "symbols":{"type":"array","items":{"type":"string"},"description":"1 a 50 símbolos da Binance, ex.: [\"BTCUSDT\",\"ETHUSDT\"]"}},
               "required":["symbols"]})),
        tool("flow.sessions", "Sessões gravadas disponíveis para flow.aggression, flow.alerts, flow.indicators e desk.snapshot (só leitura)",
             json!({"type":"object","properties":{}})),
        tool("sim.order", "Pedido ao SIMULADOR da mesa (nunca corretora, nunca conta): ordem, cancelamento de uma ordem que o agente pediu, ou zerar. O pedido entra na fila da sessão e a mesa decide: no modo aprovação (padrão) vira proposta e espera o clique do operador; no modo \"sozinho com limites\", ligado só na tela, vai ao simulador se passar nos limites (tamanho, posição, perda do dia, ordens por período, horário, ativos). O agente não liga o modo, não muda limites e não aprova. Informe sempre o motivo e os dados usados; acompanhe com sim.status. No replay, leia o fluxo só até o relógio da mesa (desk.snapshot ou sim.status: relogio_ms) para não olhar o futuro",
             json!({"type":"object","properties":{
                 "session":{"type":"string","description":"pasta da sessão aberta na mesa, dentro da raiz --sessoes"},
                 "action":{"type":"string","enum":["order","cancel","flatten"],"description":"padrão order"},
                 "symbol":{"type":"string","description":"ativo da sessão, ex.: BTCUSDT"},
                 "side":{"type":"string","enum":["buy","sell"]},
                 "qty":{"type":"integer","description":"quantidade × 1e8 (0,01 BTC = 1000000; na B3, contratos × 1e8)"},
                 "type":{"type":"string","enum":["market","limit","stop"]},
                 "price_micros":{"type":"integer","description":"preço × 1e6 (limite e stop)"},
                 "order":{"type":"string","description":"ordem do simulador a cancelar (ex.: S3), só as pedidas pelo agente"},
                 "reason":{"type":"string","description":"motivo da decisão, em texto (obrigatório, até 1000 caracteres); aparece na tela do operador"},
                 "data":{"type":"object","description":"dados usados na decisão (até 4000 caracteres em JSON), ex.: saldo de agressão, rajadas, níveis"}},
               "required":["session","symbol","reason"]})),
        tool("sim.status", "Respostas da mesa aos pedidos do agente (só leitura): modo (aprovacao ou autonomo), motivo de desligamento, limites, perda do dia, ordens no período, posição e resultado simulados, ordens abertas e o registro de cada pedido com a decisão",
             json!({"type":"object","properties":{
                 "session":{"type":"string","description":"pasta da sessão aberta na mesa"},
                 "request_id":{"type":"string","description":"opcional: só este pedido"}},
               "required":["session"]})),
        tool("trade.execute", "Enviar intenção já aprovada pelo operador (kill switch, roteamento e limites checados no núcleo)",
             json!({"type":"object","properties":{"intent_id":{"type":"string"}},"required":["intent_id"]})),
    ]})
}

struct Server {
    store: GovernanceStore,
    connector: Mt5McpConnector,
    limits: ExecutionLimits,
    /// Raiz das sessões gravadas da mesa (`--sessoes`). Só leitura, fora a
    /// fila de pedidos do simulador (`agente-pedidos.jsonl`, r61).
    sessoes: std::path::PathBuf,
}

/// Resolve `nome` dentro da raiz das sessões, recusando qualquer caminho que
/// saia dela (absoluto, `..`, link para fora). Devolve a pasta canônica.
fn pasta_sessao(raiz: &std::path::Path, nome: &str) -> Result<std::path::PathBuf, String> {
    let rel = std::path::Path::new(nome);
    if nome.trim().is_empty() || rel.is_absolute()
        || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err("sessão inválida: use o nome da pasta dentro da raiz --sessoes".into());
    }
    let raiz_c = raiz.canonicalize()
        .map_err(|e| format!("raiz de sessões indisponível ({}): {e}", raiz.display()))?;
    let alvo = raiz_c.join(rel).canonicalize()
        .map_err(|_| format!("sessão não encontrada: {nome}"))?;
    if !alvo.starts_with(&raiz_c) || !alvo.is_dir() {
        return Err(format!("sessão fora da raiz ou não é pasta: {nome}"));
    }
    Ok(alvo)
}

/// Pastas da raiz que têm `fita-raw.jsonl` (uma por sessão gravada).
fn listar_sessoes(raiz: &std::path::Path) -> Result<Vec<Value>, String> {
    let mut v = Vec::new();
    let it = std::fs::read_dir(raiz)
        .map_err(|e| format!("raiz de sessões indisponível ({}): {e}", raiz.display()))?;
    for ent in it.flatten() {
        let p = ent.path();
        let fita = p.join("fita-raw.jsonl");
        if p.is_dir() && fita.is_file() {
            let meta: Value = std::fs::read_to_string(p.join("captura.json")).ok()
                .and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            v.push(json!({
                "session": ent.file_name().to_string_lossy(),
                "simbolo": meta.get("simbolo").cloned().unwrap_or(Value::Null),
                "inicio_ms": meta.get("inicio_ms").cloned().unwrap_or(Value::Null),
                "fim_coleta_ms": meta.get("fim_coleta_ms").cloned().unwrap_or(Value::Null),
                "bytes_fita": std::fs::metadata(&fita).map(|m| m.len()).unwrap_or(0),
            }));
        }
    }
    v.sort_by(|a, b| a["session"].as_str().cmp(&b["session"].as_str()));
    Ok(v)
}

/// `flow.aggression`: lê a fita com as regras da mesa (wt_core::fita_mesa).
fn flow_aggression(raiz: &std::path::Path, args: &Value) -> Value {
    let nome = args["session"].as_str().unwrap_or("");
    let pasta = match pasta_sessao(raiz, nome) {
        Ok(p) => p,
        Err(e) => return json!({ "error": e }),
    };
    let max = args["max_bursts"].as_u64().unwrap_or(20).clamp(1, 200) as usize;
    let corte = wt_core::fita_mesa::Corte {
        ate_ms: args["until_ms"].as_i64(),
        ate_linha: args["until_line"].as_u64().map(|n| n as usize),
    };
    match wt_core::fita_mesa::leitura_agressao_pasta(&pasta, corte, max) {
        Ok(v) => v,
        Err(e) => json!({ "error": e }),
    }
}

/// Opções de `flow.indicators`, validadas. Devolve as opções e se o fuso
/// veio explícito.
fn opcoes_indicadores(args: &Value) -> Result<(wt_core::indicadores_fluxo::OpcoesIndicadores, bool), String> {
    use wt_core::indicadores_fluxo::{Acumulo, OpcoesIndicadores, TipoMedia, TipoVolume};
    let periodo_ms = args["period_ms"].as_i64().unwrap_or(60_000);
    if !(1_000..=86_400_000).contains(&periodo_ms) {
        return Err("period_ms fora de 1000 a 86400000".into());
    }
    let tipo = match args["volume_type"].as_str() {
        None => TipoVolume::Quantidade,
        Some(t) => TipoVolume::de(t).ok_or_else(|| format!("volume_type desconhecido: {t}"))?,
    };
    let acumulo = match args["reset"].as_str() {
        None => Acumulo::Automatico,
        Some(t) => Acumulo::de(t).ok_or_else(|| format!("reset desconhecido: {t}"))?,
    };
    let media = match args.get("average") {
        None | Some(Value::Null) => None,
        Some(m) => {
            let t = m["type"].as_str().unwrap_or("aritmetica");
            let tm = TipoMedia::de(t).ok_or_else(|| format!("average.type desconhecido: {t}"))?;
            let n = m["n"].as_u64().unwrap_or(9);
            if !(2..=500).contains(&n) {
                return Err("average.n fora de 2 a 500".into());
            }
            Some((tm, n as usize))
        }
    };
    let fuso = args["timezone_offset_ms"].as_i64();
    if fuso.is_some_and(|f| f.abs() > 14 * 3_600_000) {
        return Err("timezone_offset_ms fora de ±14 h".into());
    }
    let max_velas = args["max_candles"].as_u64().unwrap_or(100).clamp(1, 2000) as usize;
    Ok((OpcoesIndicadores { periodo_ms, tipo, acumulo, media, fuso_ms: fuso.unwrap_or(0), max_velas },
        fuso.is_some()))
}

/// `flow.indicators`: Força de Agressão e saldo acumulado da fita gravada.
fn flow_indicators(raiz: &std::path::Path, args: &Value) -> Value {
    let pasta = match pasta_sessao(raiz, args["session"].as_str().unwrap_or("")) {
        Ok(p) => p,
        Err(e) => return json!({ "error": e }),
    };
    let (op, explicito) = match opcoes_indicadores(args) {
        Ok(x) => x,
        Err(e) => return json!({ "error": e }),
    };
    let corte = wt_core::fita_mesa::Corte {
        ate_ms: args["until_ms"].as_i64(),
        ate_linha: args["until_line"].as_u64().map(|n| n as usize),
    };
    match wt_core::fita_mesa::indicadores_fluxo_pasta(&pasta, corte, op, explicito) {
        Ok(v) => v,
        Err(e) => json!({ "error": e }),
    }
}

/// Tamanho máximo aceito do retrato da tela (a mesa grava até 512 KB).
const RETRATO_MAX: u64 = 1024 * 1024;

/// `flow.tape`: uma aba da fita de uma sessão gravada.
fn flow_tape(raiz: &std::path::Path, args: &Value) -> Value {
    let pasta = match pasta_sessao(raiz, args["session"].as_str().unwrap_or("")) {
        Ok(p) => p,
        Err(e) => return json!({ "error": e }),
    };
    let aba = args["tab"].as_str().unwrap_or("");
    if !wt_core::fita_abas::ABAS.contains(&aba) {
        return json!({ "error": format!("tab deve ser uma de: {}", wt_core::fita_abas::ABAS.join(", ")) });
    }
    if args.get("since_ms").is_some() {
        return json!({ "error": "since_ms não vale aqui: use window_ms ou until_ms" });
    }
    let filtro = match wt_core::fita_abas::FiltroAbas::de_json(args) {
        Ok(f) => f,
        Err(e) => return json!({ "error": e }),
    };
    let corte = wt_core::fita_mesa::Corte {
        ate_ms: args["until_ms"].as_i64(),
        ate_linha: args["until_line"].as_u64().map(|n| n as usize),
    };
    let max = args["max_rows"].as_u64().unwrap_or(100).min(5000) as usize;
    let passo = args["step_ms"].as_i64().unwrap_or(60_000);
    match wt_core::fita_mesa::fita_abas_pasta(&pasta, corte, aba, &filtro, max, passo) {
        Ok(v) => v,
        Err(e) => json!({ "error": e }),
    }
}

/// `market.quotes`: cotações públicas de 24 h da Binance (só leitura).
async fn market_quotes(base: &str, args: &Value) -> Value {
    let simbolos: Vec<String> = match args["symbols"].as_array() {
        Some(a) if a.iter().all(|x| x.is_string()) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => return json!({ "error": "symbols deve ser uma lista de textos, ex.: [\"BTCUSDT\"]" }),
    };
    match wt_core::cotacoes::buscar_binance(base, &simbolos).await {
        Ok((c, avisos)) => wt_core::cotacoes::resposta_json(&c, &avisos),
        Err(e) => json!({ "error": e }),
    }
}

/// `desk.snapshot`: lê `<sessão>/agente-mesa.json`, gravado pela mesa.
fn desk_snapshot(raiz: &std::path::Path, args: &Value) -> Value {
    let pasta = match pasta_sessao(raiz, args["session"].as_str().unwrap_or("")) {
        Ok(p) => p,
        Err(e) => return json!({ "error": e }),
    };
    let arq = pasta.join("agente-mesa.json");
    match std::fs::symlink_metadata(&arq) {
        Err(_) => return json!({ "error": "a mesa ainda não publicou a tela desta sessão (abra a sessão na mesa)" }),
        Ok(m) if !m.is_file() => return json!({ "error": "retrato da tela inválido" }),
        Ok(m) if m.len() > RETRATO_MAX => return json!({ "error": "retrato da tela grande demais" }),
        Ok(_) => {}
    }
    let tela: Value = match std::fs::read_to_string(&arq).ok().and_then(|t| serde_json::from_str(&t).ok()) {
        Some(v @ Value::Object(_)) => v,
        _ => return json!({ "error": "retrato da tela ilegível" }),
    };
    json!({
        "tela": tela,
        "nota": "Retrato do que o operador vê na mesa, gravado pela própria mesa. Desenhos, pivot e níveis são marcações do operador; alertas de preço descrevem o que já aconteceu. Não é ordem, sinal nem previsão.",
    })
}

// ---- r61: pedidos ao simulador da mesa (fila da sessão) ----

const FILA_AGENTE: &str = "agente-pedidos.jsonl";
const RESPOSTA_AGENTE: &str = "agente-ordens.json";
const FILA_MAX: u64 = 5 * 1024 * 1024;
static PEDIDO_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn agora_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Monta a linha do pedido (campos da mesa) a partir dos argumentos.
fn pedido_sim(args: &Value, id: &str, agora: i64) -> Result<Value, String> {
    let acao = match args["action"].as_str().unwrap_or("order") {
        "order" => "ordem",
        "cancel" => "cancelar",
        "flatten" => "zerar",
        a => return Err(format!("action inválida: {a} (order, cancel ou flatten)")),
    };
    let simbolo = args["symbol"].as_str().unwrap_or("").trim().to_uppercase();
    if simbolo.is_empty() || simbolo.len() > 20 || !simbolo.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("symbol inválido".into());
    }
    let razao = args["reason"].as_str().unwrap_or("").trim();
    if razao.is_empty() {
        return Err("reason é obrigatório: diga o motivo do pedido".into());
    }
    if razao.chars().count() > 1000 {
        return Err("reason passa de 1000 caracteres".into());
    }
    let dados = match &args["data"] {
        Value::Null => json!({}),
        v @ Value::Object(_) if v.to_string().len() <= 4000 => v.clone(),
        Value::Object(_) => return Err("data passa de 4000 caracteres".into()),
        _ => return Err("data deve ser um objeto".into()),
    };
    let mut v = json!({"v": 1, "id": id, "acao": acao, "simbolo": simbolo, "razao": razao,
                       "dados": dados, "enviado_ms": agora});
    match acao {
        "ordem" => {
            v["lado"] = json!(match args["side"].as_str() {
                Some("buy") => "compra",
                Some("sell") => "venda",
                _ => return Err("side deve ser buy ou sell".into()),
            });
            let q = args["qty"].as_i64().filter(|q| *q > 0).ok_or("qty deve ser inteiro maior que zero (× 1e8)")?;
            v["qtd_sats"] = json!(q);
            let tipo = match args["type"].as_str() {
                Some("market") => "mercado",
                Some("limit") => "limite",
                Some("stop") => "stop",
                _ => return Err("type deve ser market, limit ou stop".into()),
            };
            v["tipo"] = json!(tipo);
            if tipo != "mercado" {
                let p = args["price_micros"].as_i64().filter(|p| *p > 0)
                    .ok_or("price_micros é obrigatório para limit e stop")?;
                v["preco_micros"] = json!(p);
            }
        }
        "cancelar" => {
            let o = args["order"].as_str().unwrap_or("");
            if o.is_empty() || o.len() > 32 || !o.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err("order inválida (ex.: S3)".into());
            }
            v["ordem"] = json!(o);
        }
        _ => {}
    }
    Ok(v)
}

fn sim_order(raiz: &std::path::Path, args: &Value) -> Value {
    let pasta = match pasta_sessao(raiz, args["session"].as_str().unwrap_or("")) {
        Ok(p) => p,
        Err(e) => return json!({ "error": e }),
    };
    if !pasta.join(RESPOSTA_AGENTE).is_file() {
        return json!({ "error": "a mesa não está com esta sessão aberta (abra a sessão na mesa)" });
    }
    let agora = agora_ms();
    let id = format!("ag-{agora}-{}", PEDIDO_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let pedido = match pedido_sim(args, &id, agora) {
        Ok(v) => v,
        Err(e) => return json!({ "error": e }),
    };
    let arq = pasta.join(FILA_AGENTE);
    match std::fs::symlink_metadata(&arq) {
        Ok(m) if !m.is_file() => return json!({ "error": "fila de pedidos inválida" }),
        Ok(m) if m.len() > FILA_MAX => return json!({ "error": "fila de pedidos cheia (5 MB); a mesa precisa de uma sessão nova" }),
        _ => {}
    }
    let linha = format!("{}\n", pedido);
    let r = std::fs::OpenOptions::new().create(true).append(true).open(&arq)
        .and_then(|mut f| f.write_all(linha.as_bytes()));
    if let Err(e) = r {
        return json!({ "error": format!("não gravou o pedido: {e}") });
    }
    json!({
        "queued": true,
        "request_id": id,
        "nota": "Pedido na fila do SIMULADOR da mesa. A mesa decide em até um segundo: no modo aprovação ele espera o operador; no modo sozinho com limites vai ao simulador se passar nos limites. Acompanhe com sim.status. Nada sai para corretora.",
    })
}

fn sim_status(raiz: &std::path::Path, args: &Value) -> Value {
    let pasta = match pasta_sessao(raiz, args["session"].as_str().unwrap_or("")) {
        Ok(p) => p,
        Err(e) => return json!({ "error": e }),
    };
    let arq = pasta.join(RESPOSTA_AGENTE);
    match std::fs::symlink_metadata(&arq) {
        Err(_) => return json!({ "error": "a mesa não está com esta sessão aberta (abra a sessão na mesa)" }),
        Ok(m) if !m.is_file() || m.len() > 2 * RETRATO_MAX => return json!({ "error": "resposta da mesa inválida" }),
        Ok(_) => {}
    }
    let mut v: Value = match std::fs::read_to_string(&arq).ok().and_then(|t| serde_json::from_str(&t).ok()) {
        Some(v @ Value::Object(_)) => v,
        _ => return json!({ "error": "resposta da mesa ilegível" }),
    };
    if let Some(id) = args["request_id"].as_str() {
        let r: Vec<Value> = v["registro"].as_array().map(|a| a.iter()
            .filter(|x| x["pedido"] == id).cloned().collect()).unwrap_or_default();
        if r.is_empty() {
            v["nota_pedido"] = json!("pedido ainda não lido pela mesa (ou já saiu do registro)");
        }
        v["registro"] = json!(r);
    }
    v
}

/// Regras de alerta: padrão da mesa, trocando só os campos informados.
fn regras_alerta(v: &Value) -> Result<RegrasAlerta, String> {
    let mut r = RegrasAlerta::default();
    if v.is_null() {
        return Ok(r);
    }
    let Some(o) = v.as_object() else { return Err("rules deve ser um objeto".into()) };
    for (k, x) in o {
        let b = || x.as_bool().ok_or_else(|| format!("rules.{k} deve ser true ou false"));
        match k.as_str() {
            "iniciativa_grande" => r.iniciativa_grande = b()?,
            "absorcao_grande" => r.absorcao_grande = b()?,
            "absorcao_parede" => r.absorcao_parede = b()?,
            "varredura_grande" => r.varredura_grande = b()?,
            "tendencia" => r.tendencia = b()?,
            "intervalo_ms" => match x.as_i64() {
                Some(n) if (0..=3_600_000).contains(&n) => r.intervalo_ms = n,
                _ => return Err("rules.intervalo_ms deve ser inteiro de 0 a 3600000".into()),
            },
            outro => return Err(format!("regra desconhecida: {outro}")),
        }
    }
    Ok(r)
}

/// `flow.alerts`: alertas de fluxo recalculados da fita (wt_core::fita_mesa).
fn flow_alerts(raiz: &std::path::Path, args: &Value) -> Value {
    let pasta = match pasta_sessao(raiz, args["session"].as_str().unwrap_or("")) {
        Ok(p) => p,
        Err(e) => return json!({ "error": e }),
    };
    let regras = match regras_alerta(&args["rules"]) {
        Ok(r) => r,
        Err(e) => return json!({ "error": e }),
    };
    let max = args["max_alerts"].as_u64().unwrap_or(50).clamp(1, 500) as usize;
    let corte = wt_core::fita_mesa::Corte {
        ate_ms: args["until_ms"].as_i64(),
        ate_linha: args["until_line"].as_u64().map(|n| n as usize),
    };
    match wt_core::fita_mesa::alertas_fluxo_pasta(&pasta, corte, regras, max) {
        Ok(v) => v,
        Err(e) => json!({ "error": e }),
    }
}

impl Server {
    fn workflow(&self) -> GovernedWorkflow<'_> {
        GovernedWorkflow::new(&self.store, RiskPolicy::default())
    }

    async fn portfolio(&self) -> PortfolioContext {
        let gw = Mt5OrderGateway::new(self.connector.clone());
        match gw.account_equity_micros().await {
            Ok(micros) => PortfolioContext { portfolio_value_micros: micros },
            Err(_) => PortfolioContext { portfolio_value_micros: 0 }, // fail-closed
        }
    }

    async fn handle_tool(&mut self, name: &str, args: Value) -> Value {
        match name {
            "market.candles" => {
                let period = match args["period"].as_str().unwrap_or("M5") {
                    "M1" => Period::M1, "M5" => Period::M5, "M15" => Period::M15,
                    "M30" => Period::M30, "H1" => Period::H1, "H4" => Period::H4,
                    "D1" => Period::D1, "W1" => Period::W1, _ => Period::MN1,
                };
                // Janela padrão por período quando from/to não são informados,
                // para não mandar datas vazias ao MT5 (evita resposta não-JSON).
                let now = Utc::now();
                let days_back: i64 = match period {
                    Period::M1 | Period::M5 | Period::M15 | Period::M30 => 5,
                    Period::H1 | Period::H4 => 30,
                    Period::D1 => 400,
                    Period::W1 | Period::MN1 => 1800,
                };
                let from = args["from"].as_str().unwrap_or("").to_string();
                let to = args["to"].as_str().unwrap_or("").to_string();
                let from = if from.is_empty() {
                    (now - chrono::Duration::days(days_back))
                        .format("%Y-%m-%dT%H:%M:%SZ").to_string()
                } else { from };
                let to = if to.is_empty() {
                    now.format("%Y-%m-%dT%H:%M:%SZ").to_string()
                } else { to };
                let limit = args["limit"].as_i64();
                let req = CandleRequest {
                    instrument: InstrumentId::new(args["symbol"].as_str().unwrap_or(""), "B3"),
                    period,
                    from,
                    to,
                    limit,
                };
                match self.connector.candles(&req).await {
                    Ok(candles) => json!({ "count": candles.len(), "candles": candles }),
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "market.ticks" => {
                // Janela padrão (última 1h) quando from/to não são informados.
                let now = Utc::now();
                let from = args["from"].as_str().unwrap_or("").to_string();
                let to = args["to"].as_str().unwrap_or("").to_string();
                let from = if from.is_empty() {
                    (now - chrono::Duration::hours(1))
                        .format("%Y-%m-%dT%H:%M:%SZ").to_string()
                } else { from };
                let to = if to.is_empty() {
                    now.format("%Y-%m-%dT%H:%M:%SZ").to_string()
                } else { to };
                let req = TickRequest {
                    instrument: InstrumentId::new(args["symbol"].as_str().unwrap_or(""), "B3"),
                    from,
                    to,
                    limit: args["limit"].as_i64(),
                };
                match self.connector.ticks(&req).await {
                    Ok(ticks) => json!({ "count": ticks.len(), "ticks": ticks }),
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "market.book" => {
                let symbol = args["symbol"].as_str().unwrap_or("");
                match self.connector.book(symbol).await {
                    Ok(book) => serde_json::to_value(book).unwrap_or(json!({})),
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "account.info" => {
                match self.connector.tool("get_trading_account_info", json!({})).await {
                    Ok(v) => v,
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "flow.aggression" => flow_aggression(&self.sessoes, &args),
            "flow.alerts" => flow_alerts(&self.sessoes, &args),
            "flow.indicators" => flow_indicators(&self.sessoes, &args),
            "desk.snapshot" => desk_snapshot(&self.sessoes, &args),
            "sim.order" => sim_order(&self.sessoes, &args),
            "sim.status" => sim_status(&self.sessoes, &args),
            "flow.tape" => flow_tape(&self.sessoes, &args),
            "market.quotes" => market_quotes(wt_core::cotacoes::BINANCE_API, &args).await,
            "flow.sessions" => match listar_sessoes(&self.sessoes) {
                Ok(v) => json!({ "raiz": self.sessoes.display().to_string(), "sessions": v }),
                Err(e) => json!({ "error": e }),
            },
            "killswitch.get" => json!({ "enabled": self.store.kill_switch_enabled().unwrap_or(false) }),
            "trade.propose" => {
                let id = args["id"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("tp-{}", chrono::Utc::now().timestamp_millis()));
                let side = if args["side"].as_str() == Some("sell") { Side::Sell } else { Side::Buy };
                let order_type = args["order_type"].as_str().unwrap_or("market");
                let Some(order_type) = OrderType::parse(order_type) else {
                    return json!({ "status": "error", "error": format!("order_type {order_type} inválido (market, limit, stop_limit)") });
                };
                let spec = OrderSpec {
                    order_type,
                    limit_price_micros: args["limit_price_micros"].as_i64(),
                    stop_price_micros: args["stop_price_micros"].as_i64(),
                };
                let proposal = TradeProposal {
                    spec,
                    id,
                    symbol: args["symbol"].as_str().unwrap_or("").to_string(),
                    side,
                    quantity: args["quantity"].as_i64().unwrap_or(0),
                    ref_price_micros: args["ref_price_micros"].as_i64().unwrap_or(0),
                    contract_multiplier: args["contract_multiplier"].as_f64().unwrap_or(1.0),
                    rationale: args["rationale"].as_str().unwrap_or("").to_string(),
                    source: args["source"].as_str().unwrap_or("ai-local").to_string(),
                    created_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                };
                let portfolio = self.portfolio().await;
                match self.workflow().submit(&proposal, portfolio) {
                    Ok(Submission::RejectedByRisk(d)) => json!({
                        "status": "rejected_by_risk", "reasons": d.reasons,
                    }),
                    Ok(Submission::PendingApproval { intent }) => json!({
                        "status": "pending_approval",
                        "intent_id": intent.id,
                        "symbol": intent.symbol, "side": format!("{:?}", intent.side),
                        "quantity": intent.quantity, "notional_micros": intent.notional_micros,
                        "note": "aguardando o operador aprovar na tela da WR; acompanhe com trade.status",
                    }),
                    Err(e) => json!({ "status": "error", "error": e.to_string() }),
                }
            }
            "trade.status" => {
                let id = args["intent_id"].as_str().unwrap_or("");
                match self.store.intent_status(id) {
                    Ok(status) => {
                        let order = self.store.order_get(id).ok().flatten();
                        json!({ "intent_id": id, "status": format!("{:?}", status), "order": order })
                    }
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "trade.execute" => {
                let id = args["intent_id"].as_str().unwrap_or("");
                let gw = Mt5OrderGateway::new(self.connector.clone());
                let br = GatewayBroker::new(&gw);
                let ex = GovernedExecutor::new(&self.store, &br, self.limits.clone());
                match ex.execute(id).await {
                    Ok(res) => serde_json::to_value(res).unwrap_or(json!({})),
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            "orders.list" => {
                let limit = args["limit"].as_i64().unwrap_or(50).clamp(1, 500);
                match self.store.orders_recent(limit) {
                    Ok(list) => json!({ "orders": list }),
                    Err(e) => json!({ "error": e.to_string() }),
                }
            }
            other => json!({ "error": format!("ferramenta desconhecida: {other}") }),
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn raiz_teste(nome: &str) -> std::path::PathBuf {
        let r = std::env::temp_dir().join(format!("wt-mcp-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        std::fs::create_dir_all(r.join("s1")).unwrap();
        r
    }

    #[test]
    fn sessao_fora_da_raiz_e_recusada() {
        let r = raiz_teste("raiz");
        assert!(pasta_sessao(&r, "s1").is_ok());
        for ruim in ["", "..", "../s1", "s1/../..", "/etc", "s1/../../x"] {
            assert!(pasta_sessao(&r, ruim).is_err(), "{ruim}");
        }
        assert!(pasta_sessao(&r, "nao-existe").is_err());
    }

    #[test]
    fn leitura_de_sessao_bloqueada_vira_erro_e_lista_mostra_sessao() {
        let r = raiz_teste("bloq");
        std::fs::write(r.join("s1").join("fita-raw.jsonl"),
            "{\"tipo\":\"trade\",\"received_local_ms\":5,\"raw\":{\"t\":1,\"p\":\"1.00\",\"q\":\"1\",\"m\":true}}\n").unwrap();
        let v = flow_aggression(&r, &json!({"session": "s1"}));
        assert!(v["error"].as_str().unwrap().starts_with("sessão bloqueada"), "{v}");
        let l = listar_sessoes(&r).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0]["session"], "s1");
    }

    #[test]
    fn lista_de_ferramentas_tem_leitura_de_fluxo() {
        let t = tools_list();
        let nomes: Vec<&str> = t["tools"].as_array().unwrap().iter()
            .filter_map(|x| x["name"].as_str()).collect();
        assert!(nomes.contains(&"flow.aggression") && nomes.contains(&"flow.sessions"));
        assert!(nomes.contains(&"flow.alerts"));
        assert!(nomes.contains(&"flow.indicators"));
        assert!(nomes.contains(&"desk.snapshot"));
        assert!(nomes.contains(&"market.quotes"));
        assert!(nomes.contains(&"flow.tape"));
        assert!(nomes.contains(&"sim.order") && nomes.contains(&"sim.status"));
    }

    #[test]
    fn pedido_ao_simulador_vai_para_a_fila_da_sessao() {
        let r = std::env::temp_dir().join(format!("wt-mcp-sim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        std::fs::create_dir_all(r.join("s1")).unwrap();
        let base = json!({"session": "s1", "symbol": "btcusdt", "side": "buy", "qty": 1_000_000,
                          "type": "limit", "price_micros": 90_000_000_000i64, "reason": "saldo comprador",
                          "data": {"saldo": 3}});
        // mesa fechada: nada entra
        assert!(sim_order(&r, &base)["error"].as_str().unwrap().contains("abra a sessão"));
        std::fs::write(r.join("s1").join(RESPOSTA_AGENTE),
                       r#"{"modo":"aprovacao","registro":[{"pedido":"x","decisao":"ok"}]}"#).unwrap();
        let ok = sim_order(&r, &base);
        assert_eq!(ok["queued"], true, "{ok}");
        let id = ok["request_id"].as_str().unwrap().to_string();
        let fila = std::fs::read_to_string(r.join("s1").join(FILA_AGENTE)).unwrap();
        let l: Value = serde_json::from_str(fila.lines().next().unwrap()).unwrap();
        assert_eq!(l["id"], id.as_str());
        assert_eq!(l["acao"], "ordem");
        assert_eq!(l["simbolo"], "BTCUSDT");
        assert_eq!(l["lado"], "compra");
        assert_eq!(l["tipo"], "limite");
        assert_eq!(l["razao"], "saldo comprador");
        // validação: sem motivo, preço faltando, ação desconhecida, fora da raiz
        let sem = |k: &str| { let mut a = base.clone(); a.as_object_mut().unwrap().remove(k); sim_order(&r, &a) };
        assert!(sem("reason")["error"].as_str().unwrap().contains("reason"));
        assert!(sem("price_micros")["error"].as_str().unwrap().contains("price_micros"));
        let mut a = base.clone(); a["action"] = json!("approve");
        assert!(sim_order(&r, &a)["error"].as_str().unwrap().contains("action"));
        let mut a = base.clone(); a["session"] = json!("../s1");
        assert!(sim_order(&r, &a)["error"].is_string());
        let mut a = base.clone(); a["action"] = json!("cancel"); a["order"] = json!("S3");
        let c = sim_order(&r, &a);
        assert_eq!(c["queued"], true);
        assert_eq!(std::fs::read_to_string(r.join("s1").join(FILA_AGENTE)).unwrap().lines().count(), 2);
        // status lê a resposta da mesa e filtra pelo pedido
        let st = sim_status(&r, &json!({"session": "s1", "request_id": "x"}));
        assert_eq!(st["registro"].as_array().unwrap().len(), 1);
        let st = sim_status(&r, &json!({"session": "s1", "request_id": "y"}));
        assert!(st["nota_pedido"].is_string());
        let _ = std::fs::remove_dir_all(&r);
    }

    #[tokio::test]
    async fn cotacoes_validam_os_simbolos_antes_de_buscar() {
        // endereço que não existe: se a validação falhasse, a busca daria erro de conexão
        let base = "http://127.0.0.1:9";
        assert!(market_quotes(base, &json!({})).await["error"].as_str().unwrap().contains("lista"));
        assert!(market_quotes(base, &json!({"symbols": [1]})).await["error"].as_str().unwrap().contains("lista"));
        let v = market_quotes(base, &json!({"symbols": ["btc/usdt"]})).await;
        assert!(!v["error"].as_str().unwrap().contains("sem conexão"), "{v}");
        let v = market_quotes(base, &json!({"symbols": ["BTCUSDT"]})).await;
        assert!(v["error"].as_str().unwrap().contains("sem conexão"), "{v}");
    }

    #[test]
    fn fita_em_abas_valida_os_argumentos() {
        let r = raiz_teste("abas");
        assert!(flow_tape(&r, &json!({"session": "s1", "tab": "x"}))["error"].as_str().unwrap().contains("tab deve"));
        assert!(flow_tape(&r, &json!({"session": "s1", "tab": "saldo", "side": "talvez"}))["error"].as_str().unwrap().contains("lado"));
        assert!(flow_tape(&r, &json!({"session": "s1", "tab": "saldo", "since_ms": 5}))["error"].is_string());
        assert!(flow_tape(&r, &json!({"session": "../s1", "tab": "saldo"}))["error"].is_string());
        // sessão sem fita: erro da leitura, não pânico
        assert!(flow_tape(&r, &json!({"session": "s1", "tab": "saldo"}))["error"].is_string());
    }

    #[test]
    fn retrato_da_tela_so_leitura() {
        let r = raiz_teste("tela");
        assert!(desk_snapshot(&r, &json!({"session": "s1"}))["error"].as_str().unwrap().contains("ainda não publicou"));
        std::fs::write(r.join("s1").join("agente-mesa.json"), "{\"niveis_micros\":[1]}").unwrap();
        let v = desk_snapshot(&r, &json!({"session": "s1"}));
        assert_eq!(v["tela"]["niveis_micros"][0], 1, "{v}");
        assert!(v["nota"].as_str().unwrap().contains("Não é ordem"));
        std::fs::write(r.join("s1").join("agente-mesa.json"), "[1]").unwrap();
        assert!(desk_snapshot(&r, &json!({"session": "s1"}))["error"].is_string());
        assert!(desk_snapshot(&r, &json!({"session": "../s1"}))["error"].is_string());
    }

    #[test]
    fn opcoes_de_indicadores_validadas() {
        let (op, explicito) = opcoes_indicadores(&json!({"session": "s1"})).unwrap();
        assert_eq!((op.periodo_ms, op.max_velas, explicito), (60_000, 100, false));
        assert!(op.media.is_none());
        let (op, explicito) = opcoes_indicadores(&json!({"volume_type": "financeiro", "reset": "total",
            "average": {"type": "wilder", "n": 14}, "timezone_offset_ms": -10_800_000,
            "max_candles": 99_999})).unwrap();
        assert_eq!((op.tipo.nome(), op.acumulo.nome(), op.max_velas, explicito, op.fuso_ms),
                   ("financeiro", "total", 2000, true, -10_800_000));
        for ruim in [json!({"period_ms": 10}), json!({"volume_type": "x"}), json!({"reset": "semanal"}),
                     json!({"average": {"type": "wilder", "n": 1}}), json!({"timezone_offset_ms": 99_000_000_000i64})] {
            assert!(opcoes_indicadores(&ruim).is_err(), "{ruim}");
        }
        let r = raiz_teste("ind");
        assert!(flow_indicators(&r, &json!({"session": "../x"}))["error"].is_string());
    }

    #[test]
    fn regras_de_alerta_parciais_e_invalidas() {
        let r = regras_alerta(&json!({"tendencia": false, "intervalo_ms": 0})).unwrap();
        assert!(!r.tendencia && r.iniciativa_grande && r.intervalo_ms == 0);
        assert_eq!(regras_alerta(&Value::Null).unwrap(), RegrasAlerta::default());
        assert!(regras_alerta(&json!({"tendencia": "sim"})).is_err());
        assert!(regras_alerta(&json!({"intervalo_ms": -1})).is_err());
        assert!(regras_alerta(&json!({"outra": true})).is_err());
        assert!(regras_alerta(&json!([1])).is_err());
        let r = raiz_teste("alertas");
        let v = flow_alerts(&r, &json!({"session": "../x"}));
        assert!(v["error"].is_string());
        let v = flow_alerts(&r, &json!({"session": "s1", "rules": {"x": 1}}));
        assert_eq!(v["error"], "regra desconhecida: x");
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str, default: &str| -> String {
        args.windows(2)
            .find(|w| w[0] == format!("--{name}"))
            .map(|w| w[1].clone())
            .unwrap_or_else(|| default.to_string())
    };
    let endpoint = arg("endpoint", "http://127.0.0.1:22346/mcp");
    // Chave do MT5 MCP: variável de ambiente, com fallback de arquivo de token.
    // O fallback permite registrar o wt_mcp como servidor stdio sem depender de
    // variável de ambiente (o registro automático não seta env).
    let key = match std::env::var("WR_MT5_MCP_KEY") {
        Ok(k) if !k.trim().is_empty() => k,
        _ => {
            let path = std::env::var("WR_MT5_KEY_FILE")
                .unwrap_or_else(|_| r"C:\WR\.mt5_mcp_token".to_string());
            std::fs::read_to_string(path).unwrap_or_default().trim().to_string()
        }
    };
    let db_path = arg("db", "./data/governance.db");
    if let Some(parent) = std::path::Path::new(&db_path).parent() {
        std::fs::create_dir_all(parent).ok();
    }

    let connector = match Mt5McpConnector::new(&endpoint, &key) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("wt-mcp: conector inválido: {e}");
            std::process::exit(1);
        }
    };
    let store = match GovernanceStore::open(&db_path, Role::Agent) {
        Ok(s) => s,
        Err(e) => { eprintln!("wt-mcp: banco inválido: {e}"); std::process::exit(1); }
    };
    // Limites de execução: arquivo ausente = padrão conservador (nenhum
    // ativo liberado). Arquivo inválido = não sobe.
    let limits_path = arg("limits", "./data/limits.json");
    let limits = match ExecutionLimits::load(&limits_path) {
        Ok(l) => l,
        Err(e) => { eprintln!("wt-mcp: limites inválidos em {limits_path}: {e}"); std::process::exit(1); }
    };

    let sessoes = std::path::PathBuf::from(arg("sessoes", "./data/sessoes"));
    let mut server = Server {
        store,
        connector,
        limits,
        sessoes,
    };
    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    let mut writer = tokio::io::stdout();

    while let Some(line) = lines.next_line().await.unwrap_or(None) {
        let line = line.trim().to_string();
        if line.is_empty() { continue; }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let method = req["method"].as_str().unwrap_or("");
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let is_notification = req.get("id").is_none();

        let result = match method {
            "initialize" => json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "wt-trade-ia", "version": wt_core::version() },
                "instructions": "Leitura irrestrita de mercado; operação sempre governada (proposta → risco → aprovação do operador na tela da WR → envio com limites no núcleo). Este servidor não aprova ordens nem mexe no kill switch."
            }),
            "tools/list" => tools_list(),
            "tools/call" => {
                let name = req["params"]["name"].as_str().unwrap_or("");
                let args = req["params"]["arguments"].clone();
                let v = server.handle_tool(name, args).await;
                json!({ "content": [{ "type": "text", "text": v.to_string() }], "isError": v.get("error").is_some() })
            }
            "ping" => json!({}),
            other => {
                if is_notification { Value::Null }
                else { json!({ "error": format!("método desconhecido: {other}") }) }
            }
        };

        if !is_notification {
            let resp = json!({ "jsonrpc": "2.0", "id": id, "result": result });
            let mut out = serde_json::to_string(&resp).unwrap_or_default();
            out.push('\n');
            if writer.write_all(out.as_bytes()).await.is_err() { break; }
            let _ = writer.flush().await;
        }
    }
}