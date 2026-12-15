//! wt_gravar_profit — grava WIN/WDO pela ProfitDLL no formato da mesa.
//!
//! SÓ DADOS: usa `DLLInitializeMarketLogin`, que não dá acesso a ordens.
//!
//! Ao vivo:
//!   wt_gravar_profit --simbolo WINZ26 [--saida pasta] [--segundos 0]
//! Pregão passado (horário de Brasília):
//!   wt_gravar_profit --simbolo WINZ26 --dia 2026-12-14 [--de 09:00 --ate 18:30]
//!
//! WINSIM e WDOSIM usam a ProfitDLL simulada (mercado inventado), para testar
//! o caminho sem assinatura. Os outros símbolos precisam da DLL e de
//! PROFIT_ACTIVATION_KEY, PROFIT_USER e PROFIT_PASSWORD no ambiente,
//! ou guardados pela mesa no cofre do Windows (Arquivo > chave da ProfitDLL).
//!
//! Opções: --livro-ms 250, --profundidade 20, --dll <caminho> e
//! --parar-com-a-entrada (a mesa usa: encerra quando a entrada fecha).
//! Se algo falhar, o motivo também fica em `falha.txt` na pasta da gravação.

use std::io::{BufWriter, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{FixedOffset, NaiveDateTime, TimeZone, Utc};
use serde_json::{json, Value};

use wt_core::connectors::profit::api::ProfitApi;
use wt_core::connectors::profit::gravador::{gravar_historico, GravadorVivo};
use wt_core::connectors::profit::simulada::{eh_simulado, DllSimulada};
use wt_core::connectors::profit::{ProfitConfig, ProfitConnector, ProfitSymbol};
use wt_core::fita_b3::{ativo_b3_conhecido, AtivoB3};

const FILA: usize = 1 << 17;
const ESPERA_CONEXAO: Duration = Duration::from_secs(60);
const ESPERA_HISTORICO: Duration = Duration::from_secs(90);

fn agora_ms() -> i64 {
    Utc::now().timestamp_millis()
}

struct Pedido {
    ativo: AtivoB3,
    saida: PathBuf,
    segundos: u64,
    livro_ms: i64,
    profundidade: usize,
    /// (início, fim) no horário de Brasília
    periodo: Option<(NaiveDateTime, NaiveDateTime)>,
    fonte: String,
}

fn escrever(p: &Path, v: &Value) -> Result<(), String> {
    std::fs::write(p, serde_json::to_string_pretty(v).unwrap_or_default())
        .map_err(|e| format!("{}: {e}", p.display()))
}

fn criar_fita(p: &Pedido) -> Result<BufWriter<std::fs::File>, String> {
    // o ativo vem antes da fita (a mesa só lê a fita depois dele)
    escrever(&p.saida.join("ativo.json"), &json!({
        "simbolo": p.ativo.simbolo, "tick": p.ativo.tick, "base": "contratos",
        "cotacao": "pontos", "valor_ponto": p.ativo.valor_ponto,
        "moeda_resultado": "BRL", "mercado": "b3",
    }))?;
    std::fs::File::create(p.saida.join("fita-raw.jsonl")).map(BufWriter::new)
        .map_err(|e| format!("fita: {e}"))
}

fn rodar<A: ProfitApi>(conn: &ProfitConnector<A>, p: &Pedido, parar: &AtomicBool) -> Result<(), String> {
    let t0 = Instant::now();
    while !conn.conn_state().market_ok() {
        conn.pump();
        if parar.load(Ordering::Relaxed) {
            return Err("parada antes de conectar".into());
        }
        if t0.elapsed() > ESPERA_CONEXAO {
            return Err(format!("a ProfitDLL não conectou aos dados em 60 s: {:?}", conn.conn_state()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    match p.periodo {
        Some(periodo) => historico(conn, p, periodo, parar),
        None => ao_vivo(conn, p, parar),
    }
}

fn ao_vivo<A: ProfitApi>(conn: &ProfitConnector<A>, p: &Pedido, parar: &AtomicBool) -> Result<(), String> {
    let io = |e: std::io::Error| format!("escrita da fita: {e}");
    let inicio = agora_ms();
    let mut g = GravadorVivo::novo(criar_fita(p)?, inicio, p.livro_ms);
    conn.subscribe_all()?;
    let mut motivo = None;
    while motivo.is_none() && !parar.load(Ordering::Relaxed)
        && (p.segundos == 0 || agora_ms() - inicio < p.segundos as i64 * 1000) {
        let evs = conn.pump();
        motivo = g.passo(&evs, conn.stats().books_in_auction, agora_ms()).map_err(io)?;
        std::thread::sleep(Duration::from_millis(20));
    }
    let (_, mut meta) = g.fechar(agora_ms(), &p.ativo, &p.fonte).map_err(io)?;
    meta["estatisticas"] = json!(conn.stats());
    escrever(&p.saida.join("captura.json"), &meta)?;
    match motivo {
        Some(m) => Err(format!("a leitura parou: {m}. O que veio antes está gravado e vale; inicie de novo para continuar")),
        None => Ok(()),
    }
}

fn historico<A: ProfitApi>(conn: &ProfitConnector<A>, p: &Pedido,
                           (de, ate): (NaiveDateTime, NaiveDateTime), parar: &AtomicBool) -> Result<(), String> {
    let txt = |d: &NaiveDateTime| d.format("%d/%m/%Y %H:%M:%S").to_string();
    let s = &conn.config().symbols[0];
    conn.request_history(&s.ticker, &s.exchange, &txt(&de), &txt(&ate))?;
    let (mut antes, mut mudou) = (0, Instant::now());
    loop {
        if parar.load(Ordering::Relaxed) {
            return Err("pedido cancelado".into());
        }
        conn.pump();
        if conn.stats().lost > 0 {
            return Err("a fila encheu e negócios se perderam; nada foi gravado. Peça um período menor".into());
        }
        let (n, fim) = conn.history_len();
        if fim {
            break;
        }
        if n != antes {
            (antes, mudou) = (n, Instant::now());
        } else if mudou.elapsed() > ESPERA_HISTORICO {
            return Err(format!("o pregão parou de chegar após {n} negócios; nada foi gravado"));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let h = conn.take_history().unwrap_or_default();
    let tz = FixedOffset::west_opt(3 * 3600).expect("fuso");
    let ms = |d: &NaiveDateTime| tz.from_local_datetime(d).single().map(|x| x.timestamp_millis())
        .ok_or_else(|| "horário inválido".to_string());
    let (_, meta) = gravar_historico(criar_fita(p)?, &h, (ms(&de)?, ms(&ate)?), &p.ativo, &p.fonte)?;
    escrever(&p.saida.join("captura.json"), &meta)
}

#[cfg(windows)]
fn real(p: &Pedido, cfg: ProfitConfig, dll: &str, parar: &AtomicBool) -> Result<(), String> {
    use wt_core::connectors::profit::ffi::{ProfitCredentials, ProfitDll};
    use wt_core::connectors::profit::ProfitMode;
    let cred = ProfitCredentials::para_dados()
        .map_err(|e| format!("ProfitDLL ainda não configurada neste computador ({e}). \
                              Guarde em Arquivo > chave da ProfitDLL. \
                              Para testar sem ela, use WINSIM ou WDOSIM"))?;
    let (api, fonte) = ProfitDll::start(dll, ProfitMode::MarketOnly, &cred, FILA)?;
    drop(cred);
    let conn = ProfitConnector::new(api, fonte, cfg, None);
    let r = rodar(&conn, p, parar);
    conn.api().finalize();
    r
}

#[cfg(not(windows))]
fn real(_: &Pedido, _: ProfitConfig, _: &str, _: &AtomicBool) -> Result<(), String> {
    Err("a ProfitDLL só roda no Windows x64".into())
}

fn executar(args: &[String], saida: &Path, parar: &AtomicBool) -> Result<(), String> {
    let arg = |nome: &str| args.windows(2).find(|w| w[0] == format!("--{nome}")).map(|w| w[1].clone());
    let num = |nome: &str, padrao: u64| match arg(nome) {
        Some(s) => s.parse::<u64>().map_err(|_| format!("--{nome} inválido: {s}")),
        None => Ok(padrao),
    };
    let simbolo = arg("simbolo").unwrap_or_default().trim().to_ascii_uppercase();
    let ativo = ativo_b3_conhecido(&simbolo)
        .filter(|_| simbolo.len() <= 20 && simbolo.chars().all(|c| c.is_ascii_alphanumeric()))
        .ok_or("--simbolo precisa ser um contrato WIN ou WDO (ex.: WINZ26)")?;
    let periodo = match arg("dia") {
        None => None,
        Some(dia) => {
            let ler = |h: String| NaiveDateTime::parse_from_str(&format!("{dia} {h}"), "%Y-%m-%d %H:%M")
                .map_err(|_| format!("dia ou horário inválido: {dia} {h} (use 2026-12-14 e 09:00)"));
            let (de, ate) = (ler(arg("de").unwrap_or_else(|| "09:00".into()))?,
                             ler(arg("ate").unwrap_or_else(|| "18:30".into()))?);
            if ate <= de {
                return Err("o horário final precisa ser depois do inicial".into());
            }
            Some((de, ate))
        }
    };
    let simulado = eh_simulado(&simbolo);
    let p = Pedido {
        saida: saida.to_path_buf(),
        segundos: num("segundos", 0)?,
        livro_ms: num("livro-ms", 250)?.max(50) as i64,
        profundidade: num("profundidade", 20)?.clamp(1, 100) as usize,
        periodo,
        fonte: if simulado { "SIMULADA: mercado inventado para teste, não é a B3".into() }
               else { "ProfitDLL (Nelogica), só dados".into() },
        ativo,
    };
    let cfg = ProfitConfig {
        symbols: vec![ProfitSymbol { ticker: simbolo.clone(), exchange: "F".into(),
                                     value_per_point: p.ativo.valor_ponto.parse().unwrap_or(0.0) }],
        book_depth: p.profundidade,
        ..ProfitConfig::default()
    };
    if simulado {
        let (api, fonte) = DllSimulada::start(&simbolo, agora_ms() as u64, FILA)?;
        return rodar(&ProfitConnector::new(api, fonte, cfg, None), &p, parar);
    }
    let dll = arg("dll").or_else(|| std::env::var("PROFIT_DLL").ok())
        .unwrap_or_else(|| "ProfitDLL/DLLs/Win64/ProfitDLL.dll".into());
    real(&p, cfg, &dll, parar)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let saida = args.windows(2).find(|w| w[0] == "--saida").map(|w| PathBuf::from(&w[1]))
        .unwrap_or_else(|| PathBuf::from("data/b3").join(format!("profit-{}", Utc::now().format("%Y%m%dT%H%M%SZ"))));
    if saida.read_dir().map(|mut d| d.next().is_some()).unwrap_or(false) {
        eprintln!("wt_gravar_profit: pasta já tem arquivos, não sobrescrevo: {}", saida.display());
        std::process::exit(1);
    }
    if let Err(e) = std::fs::create_dir_all(&saida) {
        eprintln!("wt_gravar_profit: pasta: {e}");
        std::process::exit(1);
    }
    let parar = Arc::new(AtomicBool::new(false));
    if args.iter().any(|a| a == "--parar-com-a-entrada") {
        let p = parar.clone();
        std::thread::spawn(move || {
            let mut b = [0u8; 64];
            while matches!(std::io::stdin().read(&mut b), Ok(n) if n > 0) {}
            p.store(true, Ordering::Relaxed);
        });
    }
    let p = parar.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build();
        if let Ok(rt) = rt {
            if rt.block_on(tokio::signal::ctrl_c()).is_ok() {
                p.store(true, Ordering::Relaxed);
            }
        }
    });
    match executar(&args, &saida, &parar) {
        Ok(()) => println!("gravado em {}", saida.display()),
        Err(e) => {
            let _ = std::fs::write(saida.join("falha.txt"), &e);
            eprintln!("wt_gravar_profit: {e}");
            std::process::exit(1);
        }
    }
}
