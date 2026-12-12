//! wt-mesa — mesa de replay SOMENTE REPLAY, offline (primeira fatia desktop).
//!
//! Janela nativa (Tauri) sobre a MESMA orquestração do replay
//! (`wt_core::replay_livro`): sessão gravada da Binance Spot BTCUSDT, livro
//! com melhores ofertas e spread, fita de negócios com agressor e saldo,
//! relógio comum, origem, idade e estado visíveis, pausar e retomar.
//!
//! Regras desta fatia (rodada do PIT sobre 0f770f5):
//! - somente dados gravados: nenhum socket, nenhuma conta, nenhum sinal;
//! - processamento sequencial pela gravação: o estado exposto é sempre o do
//!   ponto já processado (não se olha evento futuro);
//! - sessões incompletas/truncadas/sem sincronização são BLOQUEADAS antes
//!   de exibir cotações (portão com motivos);
//! - agressor pela marca `m` da Binance (true = agressor vendeu, false =
//!   agressor comprou, ausente = desconhecido: entra no volume e fica fora
//!   do saldo); nunca inferido por preço/cor;
//! - preço em milionésimos de USDT, quantidade em satoshi (inteiros exatos);
//! - relógio comum = recepção local registrada na gravação; idade e estado
//!   vêm do mesmo motor do replay.
//!
//! Uso:
//!   wt_mesa                                   (janela desktop)
//!   wt_mesa verificar --pasta P [--pontos "166,500"] [--profundidade N]
//!     (modo headless para testes: estado da mesa em pontos da
//!     gravação, em JSON)

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{Manager, State};
use wt_core::connectors::binance_livro::{parse_preco_micros, parse_qtd_sats};
use wt_core::replay_livro::{formatar_preco, ReplaySessao};

const PROFUNDIDADE_MESA: usize = 12;
const FITA_EXIBIDA: usize = 140; // linhas de negócios exibidas na fita

/// Um negócio da gravação, com agressor oficial e saldo acumulado até ele.
struct LinhaNegocio {
    linha: u64,
    t: i64,
    preco_micros: i64,
    qtd_sats: u64,
    agressor: &'static str, // "buy" | "sell" | "unknown"
    e_ms: Option<i64>,
    recep_ms: i64,
    saldo_compra_sats: u64, // acumulado até e incluindo este negócio
    saldo_venda_sats: u64,
}

struct SessaoCarregada {
    pasta: String,
    fita: Vec<Value>,
    negocios: Vec<LinhaNegocio>,
    meta: Value,
    origem: String,
    simbolo: String,
}

struct EstadoFeed {
    sessao: Option<SessaoCarregada>,
    bloqueios: Vec<String>,
    replay: ReplaySessao,
    pos: usize,          // próxima linha a processar (0-based)
    negocios_vistos: usize,
    tempo_replay_ms: i64, // relógio virtual da mesa (ms desde o 1º evento)
    base_evento_ms: Option<i64>,
    pausado: bool,
    passo_pendente: bool,
    velocidade_pct: i64, // 100 = tempo real; 1000 = 10x
    terminou: bool,
    ultimo_tick: Instant,
}

impl EstadoFeed {
    fn novo() -> Self {
        EstadoFeed {
            sessao: None,
            bloqueios: Vec::new(),
            replay: ReplaySessao::novo(usize::MAX, PROFUNDIDADE_MESA),
            pos: 0,
            negocios_vistos: 0,
            tempo_replay_ms: 0,
            base_evento_ms: None,
            pausado: false,
            passo_pendente: false,
            velocidade_pct: 1000,
            terminou: false,
            ultimo_tick: Instant::now(),
        }
    }
}

/// Hora observada da linha (mesma ordem do replay).
fn hora_linha(v: &Value) -> Option<i64> {
    v.get("received_local_ms").and_then(|x| x.as_i64())
        .or_else(|| v.get("em_ms").and_then(|x| x.as_i64()))
        .or_else(|| v.get("recebido_ms").and_then(|x| x.as_i64()))
        .or_else(|| v.get("ate_ms").and_then(|x| x.as_i64()))
}

/// Epoch ms -> "AAAA-MM-DD HH:MM:SS.mmm" (UTC), algoritmo civil sem deps.
fn utc_hms_millis(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let (h, m, s, mi) = (rem / 3_600_000, (rem / 60_000) % 60,
                         (rem / 1000) % 60, rem % 1000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y0 = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mth = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mth <= 2 { y0 + 1 } else { y0 };
    format!("{y:04}-{mth:02}-{d:02} {h:02}:{m:02}:{s:02}.{mi:03}")
}

fn btc_str(sats: u64) -> String {
    format!("{:>9}.{:05}", sats / 100_000_000, (sats % 100_000_000) / 1_000)
}

/// Porta de entrada da sessão: valida a gravação ANTES de exibir cotações.
/// Sessão incompleta/truncada/sem sincronização é bloqueada com motivos.
fn validar_sessao(fita: &[Value], meta: &Value) -> Vec<String> {
    let mut motivos = Vec::new();
    if fita.is_empty() {
        motivos.push("fita vazia: nenhuma linha gravada".into());
        return motivos;
    }
    let tem_fim = fita.iter().any(|v| v.get("tipo").and_then(|t| t.as_str()) == Some("fim_coleta"));
    if !tem_fim {
        motivos.push("fita sem fim_coleta: sessão incompleta ou truncada".into());
    }
    let snapshots = fita.iter()
        .filter(|v| v.get("tipo").and_then(|t| t.as_str()) == Some("snapshot")).count();
    if snapshots == 0 {
        motivos.push("sem snapshot na fita: o livro nunca foi sincronizado".into());
    }
    let obrigatorios = ["inicio_ms", "fim_coleta_ms", "duracao_ms",
                        "mensagens", "depths", "trades", "snapshots"];
    let faltam: Vec<&str> = obrigatorios.iter()
        .filter(|k| !meta.get(**k).and_then(|x| x.as_i64()).is_some()).copied().collect();
    if !faltam.is_empty() {
        motivos.push(format!("metadados incompletos: {}", faltam.join(", ")));
    }
    if let (Some(ini), Some(fim), Some(dur)) = (meta.get("inicio_ms").and_then(|x| x.as_i64()),
                                                meta.get("fim_coleta_ms").and_then(|x| x.as_i64()),
                                                meta.get("duracao_ms").and_then(|x| x.as_i64())) {
        if fim < ini || dur < (fim - ini) {
            motivos.push(format!("metadados com fim incoerente: inicio={ini} \
                                  fim_coleta={fim} duracao={dur}"));
        }
    }
    if let Some(f) = meta.get("falha").and_then(|x| x.as_str()) {
        motivos.push(format!("captura terminou com falha declarada: {f}"));
    }
    if meta.get("intervalo_invalido_aberto").is_some() {
        motivos.push("sessão terminou sem recuperação confirmada (intervalo inválido aberto)".into());
    }
    // Contagens brutas: fita x metadados.
    let d_fit = fita.iter().filter(|v| v.get("tipo").and_then(|t| t.as_str()) == Some("depth")).count();
    let t_fit = fita.iter().filter(|v| v.get("tipo").and_then(|t| t.as_str()) == Some("trade")).count();
    for (campo, na_fita) in [("depths", d_fit), ("trades", t_fit), ("snapshots", snapshots)] {
        if let Some(m) = meta.get(campo).and_then(|x| x.as_i64()) {
            if m as usize != na_fita {
                motivos.push(format!("contagem divergente ({campo}): fita={na_fita} metadados={m}"));
            }
        }
    }
    motivos
}

/// Lê fita + metadados da pasta da sessão e monta a sessão carregada
/// (negócios com agressor e saldo acumulado pré-computados pela ordem da
/// gravação — saldo é função pura dos negócios até o ponto).
fn carregar_sessao(pasta: &str) -> Result<(SessaoCarregada, Vec<String>), String> {
    let dir = std::path::Path::new(pasta);
    let arq_fita = dir.join("fita-raw.jsonl");
    let arq_meta = dir.join("captura.json");
    if !arq_fita.exists() {
        return Err(format!("fita não encontrada: {}", arq_fita.display()));
    }
    let texto = std::fs::read_to_string(&arq_fita)
        .map_err(|e| format!("leitura da fita: {e}"))?;
    let fita: Vec<Value> = texto.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let meta: Value = if arq_meta.exists() {
        std::fs::read_to_string(&arq_meta).ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let bloqueios = validar_sessao(&fita, &meta);
    // Negócios da gravação (agressor pela marca `m`; saldo acumulado).
    let mut negocios = Vec::new();
    let mut sc = 0u64;
    let mut ss = 0u64;
    for (n, v) in fita.iter().enumerate() {
        if v.get("tipo").and_then(|t| t.as_str()) != Some("trade") {
            continue;
        }
        let raw = match v.get("raw") {
            Some(p) if p.is_object() => p.clone(),
            Some(p) if p.is_string() => serde_json::from_str(p.as_str().unwrap_or("")).unwrap_or(Value::Null),
            _ => Value::Null,
        };
        let t = raw.get("t").and_then(|x| x.as_i64()).unwrap_or(0);
        let preco = raw.get("p").and_then(|x| x.as_str())
            .and_then(parse_preco_micros).unwrap_or(0);
        let qtd = raw.get("q").and_then(|x| x.as_str())
            .and_then(parse_qtd_sats).unwrap_or(0);
        // Agressor OFICIAL pela marca `m`: nunca inferido por preço/cor.
        let agressor = match raw.get("m") {
            Some(Value::Bool(true)) => "sell",
            Some(Value::Bool(false)) => "buy",
            _ => "unknown",
        };
        match agressor {
            "buy" => sc += qtd,
            "sell" => ss += qtd,
            _ => {} // desconhecido: entra no volume, fora do saldo
        }
        negocios.push(LinhaNegocio {
            linha: (n + 1) as u64,
            t,
            preco_micros: preco,
            qtd_sats: qtd,
            agressor,
            e_ms: raw.get("E").and_then(|x| x.as_i64()),
            recep_ms: v.get("received_local_ms").and_then(|x| x.as_i64()).unwrap_or(0),
            saldo_compra_sats: sc,
            saldo_venda_sats: ss,
        });
    }
    let origem = meta.get("fonte_dados").and_then(|x| x.as_str()).unwrap_or("origem não registrada").to_string();
    let simbolo = meta.get("simbolo").and_then(|x| x.as_str()).unwrap_or("?").to_string();
    Ok((SessaoCarregada {
        pasta: pasta.to_string(),
        fita,
        negocios,
        meta,
        origem,
        simbolo,
    }, bloqueios))
}

/// Estado atual da mesa para a interface: sempre o ponto JÁ PROCESSADO
/// (nunca evento futuro), com relógio comum, origem, idade e estado.
fn estado_json(st: &EstadoFeed) -> Value {
    let Some(sessao) = &st.sessao else {
        return json!({
            "bloqueado": !st.bloqueios.is_empty(),
            "motivos": st.bloqueios,
            "sessao": null,
        });
    };
    let quadro = st.replay.quadro(0, st.pos as u64);
    let total = sessao.fita.len();
    let base = st.base_evento_ms.unwrap_or(0);
    let relogio_ms = if st.base_evento_ms.is_some() { Some(base + st.tempo_replay_ms) } else { None };
    let ini = sessao.fita.iter().take(st.pos)
        .find_map(hora_linha);
    let negocio_rows: Vec<Value> = sessao.negocios
        .iter()
        .take(st.negocios_vistos)
        .rev()
        .take(FITA_EXIBIDA)
        .rev()
        .map(|n| json!({
            "linha": n.linha,
            "t": n.t,
            "hora_recep": utc_hms_millis(n.recep_ms),
            "preco_micros": n.preco_micros,
            "preco": formatar_preco(n.preco_micros).trim().to_string(),
            "qtd_btc": btc_str(n.qtd_sats).trim().to_string(),
            "agressor": n.agressor,
            "saldo_compra_btc": btc_str(n.saldo_compra_sats).trim().to_string(),
            "saldo_venda_btc": btc_str(n.saldo_venda_sats).trim().to_string(),
            "saldo_liquido_btc": btc_str(
                n.saldo_compra_sats.saturating_sub(n.saldo_venda_sats)).trim().to_string(),
        }))
        .collect();
    let ultimo_neg = sessao.negocios.get(st.negocios_vistos.saturating_sub(1));
    let saldo_compra = ultimo_neg.map(|n| n.saldo_compra_sats).unwrap_or(0);
    let saldo_venda = ultimo_neg.map(|n| n.saldo_venda_sats).unwrap_or(0);
    json!({
        "bloqueado": false,
        "motivos": [],
        "sessao": {
            "pasta": sessao.pasta,
            "simbolo": sessao.simbolo,
            "origem": sessao.origem,
            "mensagens": sessao.meta.get("mensagens"),
            "depths": sessao.meta.get("depths"),
            "trades": sessao.meta.get("trades"),
            "snapshots": sessao.meta.get("snapshots"),
            "inicio_utc": sessao.meta.get("inicio_utc"),
            "fim_utc": sessao.meta.get("fim_utc"),
        },
        "progresso": {
            "processado": st.pos,
            "total": total,
            "pct": if total > 0 { (st.pos as f64 * 10000.0 / total as f64).round() / 100.0 } else { 0.0 },
            "terminou": st.terminou,
        },
        "relogio_ms": relogio_ms,
        "relogio_utc": relogio_ms.map(utc_hms_millis),
        "pausado": st.pausado,
        "velocidade_pct": st.velocidade_pct,
        "quadro": quadro,
        "negocios": negocio_rows,
        "saldo": {
            "compra_btc": btc_str(saldo_compra).trim().to_string(),
            "venda_btc": btc_str(saldo_venda).trim().to_string(),
            "liquido_btc": btc_str(saldo_compra.saturating_sub(saldo_venda)).trim().to_string(),
            "negocios_vistos": st.negocios_vistos,
        },
        "ini_observado_ms": ini,
    })
}

/// Processa a próxima linha da gravação (sequencial, sem olhar o futuro).
fn processar_proxima(st: &mut EstadoFeed) -> bool {
    let Some(sessao) = &st.sessao else { return false };
    if st.pos >= sessao.fita.len() {
        st.terminou = true;
        return false;
    }
    let v = &sessao.fita[st.pos];
    let hora = hora_linha(v);
    if st.base_evento_ms.is_none() {
        if let Some(h) = hora {
            st.base_evento_ms = Some(h);
        }
    }
    st.replay.alimentar(v, (st.pos + 1) as u64);
    if v.get("tipo").and_then(|t| t.as_str()) == Some("trade") {
        st.negocios_vistos += 1;
    }
    st.pos += 1;
    if st.pos >= sessao.fita.len() {
        st.terminou = true;
    }
    true
}

/// Fila de eventos disponível para o pacing atual?
fn pode_processar(st: &EstadoFeed) -> bool {
    let Some(sessao) = &st.sessao else { return false };
    if st.pos >= sessao.fita.len() {
        return false;
    }
    if st.passo_pendente {
        return true; // passo: uma linha, sem esperar o relógio
    }
    let v = &sessao.fita[st.pos];
    match (hora_linha(v), st.base_evento_ms) {
        (None, _) => true, // linha sem hora (auditoria): processa imediato
        (Some(h), Some(base)) => (h - base) <= st.tempo_replay_ms,
        (Some(_), None) => true,
    }
}

/// Thread de feed: avança o relógio virtual e processa eventos em ordem.
fn thread_feed(estado: Arc<Mutex<EstadoFeed>>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(25));
        let mut st = estado.lock().unwrap();
        let agora = Instant::now();
        if st.sessao.is_none() || st.terminou {
            st.ultimo_tick = agora;
            continue;
        }
        if st.pausado && !st.passo_pendente {
            st.ultimo_tick = agora;
            continue;
        }
        if !st.pausado {
            let dt = agora.duration_since(st.ultimo_tick).as_millis() as i64;
            st.tempo_replay_ms += dt * st.velocidade_pct / 100;
        }
        st.ultimo_tick = agora;
        let mut processados = 0;
        while pode_processar(&st) {
            if st.passo_pendente {
                st.passo_pendente = false;
                st.pausado = true; // passo avança UM evento e pausa
            }
            processar_proxima(&mut st);
            processados += 1;
            if processados > 5000 {
                break; // proteção: nunca travar a thread
            }
        }
    });
}

// ---- comandos Tauri ---------------------------------------------------------

/// Carrega a sessão no estado (comando e auto-load do `--carregar`).
fn carregar_no_estado(st: &mut EstadoFeed, pasta: &str) -> Result<(), String> {
    let (sessao, bloqueios) = carregar_sessao(pasta)
        .map_err(|e| format!("não foi possível carregar: {e}"))?;
    st.bloqueios = bloqueios;
    if st.bloqueios.is_empty() {
        st.replay = ReplaySessao::novo(usize::MAX, PROFUNDIDADE_MESA);
        st.sessao = Some(sessao);
        st.pos = 0;
        st.negocios_vistos = 0;
        st.tempo_replay_ms = 0;
        st.base_evento_ms = None;
        st.pausado = false;
        st.passo_pendente = false;
        st.terminou = false;
        st.ultimo_tick = Instant::now();
    } else {
        st.sessao = None; // bloqueada: nada de cotação
    }
    Ok(())
}

#[tauri::command]
fn mesa_carregar(estado: State<'_, Arc<Mutex<EstadoFeed>>>, pasta: String) -> Result<Value, String> {
    let mut st = estado.lock().unwrap();
    carregar_no_estado(&mut st, &pasta)?;
    Ok(estado_json(&st))
}

#[tauri::command]
fn mesa_estado(estado: State<'_, Arc<Mutex<EstadoFeed>>>) -> Value {
    let st = estado.lock().unwrap();
    estado_json(&st)
}

#[tauri::command]
fn mesa_pausar(estado: State<'_, Arc<Mutex<EstadoFeed>>>) -> Value {
    let mut st = estado.lock().unwrap();
    st.pausado = true;
    st.passo_pendente = false;
    json!({ "pausado": true })
}

#[tauri::command]
fn mesa_retomar(estado: State<'_, Arc<Mutex<EstadoFeed>>>) -> Value {
    let mut st = estado.lock().unwrap();
    st.pausado = false;
    st.passo_pendente = false;
    st.ultimo_tick = Instant::now();
    json!({ "pausado": false })
}

#[tauri::command]
fn mesa_passo(estado: State<'_, Arc<Mutex<EstadoFeed>>>) -> Value {
    let mut st = estado.lock().unwrap();
    if st.terminou || st.sessao.is_none() {
        return json!({ "ok": false, "motivo": "sem sessão ou fim da gravação" });
    }
    st.passo_pendente = true;
    st.pausado = false; // a thread processa UM evento e volta a pausar
    json!({ "ok": true })
}

#[tauri::command]
fn mesa_velocidade(estado: State<'_, Arc<Mutex<EstadoFeed>>>, pct: i64) -> Value {
    let mut st = estado.lock().unwrap();
    st.velocidade_pct = pct.clamp(1, 10_000);
    json!({ "velocidade_pct": st.velocidade_pct })
}

// ---- modo headless (testes): estado da mesa em pontos da gravação ----------

fn modo_verificar(args: &[String]) -> ! {
    let mut pasta = None;
    let mut pontos = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pasta" => { i += 1; pasta = args.get(i).cloned(); }
            "--pontos" => {
                i += 1;
                if let Some(s) = args.get(i) {
                    pontos = s.split(',').filter_map(|x| x.trim().parse::<u64>().ok()).collect();
                }
            }
            other => { eprintln!("wt_mesa verificar: argumento desconhecido {other}"); std::process::exit(1); }
        }
        i += 1;
    }
    let pasta = pasta.unwrap_or_else(|| { eprintln!("--pasta obrigatória"); std::process::exit(1); });
    let (sessao, bloqueios) = match carregar_sessao(&pasta) {
        Ok(x) => x,
        Err(e) => {
            println!("{}", json!({ "erro": e }));
            std::process::exit(1);
        }
    };
    if !bloqueios.is_empty() {
        println!("{}", json!({ "bloqueado": true, "motivos": bloqueios, "pasta": pasta }));
        std::process::exit(0);
    }
    let mut replay = ReplaySessao::novo(usize::MAX, PROFUNDIDADE_MESA);
    let mut negocio_idx = 0usize;
    let mut saida = Vec::new();
    for (n, v) in sessao.fita.iter().enumerate() {
        replay.alimentar(v, (n + 1) as u64);
        if v.get("tipo").and_then(|t| t.as_str()) == Some("trade") {
            negocio_idx += 1;
        }
        let linha = (n + 1) as u64;
        if pontos.contains(&linha) {
            let quadro = replay.quadro(negocio_idx as u64, linha);
            let ult = sessao.negocios.get(negocio_idx.saturating_sub(1));
            saida.push(json!({
                "ponto": linha,
                "melhor_compra": quadro.get("melhor_compra"),
                "melhor_venda": quadro.get("melhor_venda"),
                "spread_micros": quadro.get("spread_micros"),
                "ultimo_update_id": quadro.get("ultimo_update_id"),
                "estado_exibido": quadro.get("estado_exibido"),
                "idade_recepcao_ms": quadro.get("idade_recepcao_ms"),
                "saldo_compra_sats": ult.map(|x| x.saldo_compra_sats).unwrap_or(0),
                "saldo_venda_sats": ult.map(|x| x.saldo_venda_sats).unwrap_or(0),
                "negocios_vistos": negocio_idx,
            }));
        }
    }
    let (quadro_final, relatorio) = replay.finalizar(json!({ "nota": "modo verificar" }));
    println!("{}", json!({
        "bloqueado": false,
        "pasta": pasta,
        "pontos": saida,
        "quadro_final": quadro_final,
        "relatorio": {
            "linhas": relatorio.get("linhas"),
            "snapshots": relatorio.get("snapshots"),
            "depths_vistos": relatorio.get("depths_vistos"),
            "trades_vistos": relatorio.get("trades_vistos"),
            "resincronizacoes": relatorio.get("resincronizacoes"),
            "pontes_falha": relatorio.get("pontes_falha"),
            "estado_final": relatorio.get("estado_final"),
        },
    }));
    std::process::exit(0);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(|s| s.as_str()) == Some("verificar") {
        modo_verificar(&args[1..]);
    }
    // Auto-load opcional: wt-mesa --carregar PASTA abre já com a sessão
    // carregada (demonstração e evidência visual; o portão vale igual).
    let auto = args.iter().position(|a| a == "--carregar")
        .and_then(|i| args.get(i + 1).cloned());

    let estado = Arc::new(Mutex::new(EstadoFeed::novo()));
    thread_feed(estado.clone());

    let auto_load = auto.clone();
    let estado_setup = estado.clone();
    tauri::Builder::default()
        .manage(estado)
        .setup(move |app| {
            if let (Some(pasta), Some(_)) = (&auto_load, app.get_webview_window("main")) {
                let mut st = estado_setup.lock().unwrap();
                let _ = carregar_no_estado(&mut st, pasta);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            mesa_carregar,
            mesa_estado,
            mesa_pausar,
            mesa_retomar,
            mesa_passo,
            mesa_velocidade,
        ])
        .run(tauri::generate_context!())
        .expect("wt-mesa: executar");
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn utc_formata_epoch_ms() {
        // 2026-12-12T15:19:02Z = 1797088742000 ms (referência da sessão real)
        assert_eq!(utc_hms_millis(1_797_088_742_000), "2026-12-12 15:19:02.000");
        assert_eq!(utc_hms_millis(0), "1970-01-01 00:00:00.000");
    }

    #[test]
    fn portao_bloqueia_sessao_incompleta() {
        let fita = vec![
            json!({"tipo": "snapshot", "last_update_id": 1, "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]}),
            json!({"tipo": "depth", "received_local_ms": 10, "raw": {}}),
        ];
        let meta = json!({"mensagens": 2, "depths": 1, "trades": 0, "snapshots": 1});
        let motivos = validar_sessao(&fita, &meta);
        assert!(motivos.iter().any(|m| m.contains("fim_coleta")));
        assert!(motivos.iter().any(|m| m.contains("metadados incompletos")));
    }

    #[test]
    fn agressor_pela_marca_m() {
        let v = json!({"tipo": "trade", "received_local_ms": 5,
                       "raw": {"e": "trade", "t": 1, "p": "90000.00", "q": "0.00100000", "m": true}});
        let (s, _) = carregar_sessao_na_memoria(&[v]).unwrap();
        assert_eq!(s.negocios[0].agressor, "sell");
        assert_eq!(s.negocios[0].saldo_venda_sats, 100_000);
    }

    fn carregar_sessao_na_memoria(fita: &[Value]) -> Option<(SessaoCarregada, Vec<String>)> {
        // Reaproveita a mesma lógica de carga sem disco: grava em pasta temporária.
        let dir = std::env::temp_dir().join(format!("wt-mesa-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
        let texto: String = fita.iter().map(|v| format!("{v}\n")).collect();
        std::fs::write(dir.join("fita-raw.jsonl"), texto).ok()?;
        carregar_sessao(dir.to_str()?).ok()
    }
}
