//! wt_livro — livro de ofertas local BTCUSDT Spot: replay determinístico e
//! exibição no terminal.
//!
//! Uso:
//!   wt_livro replay  --raw FITA.jsonl [--quadros-every N] [--profundidade N]
//!   wt_livro display --raw FITA.jsonl [--quadros-every N] [--profundidade N]
//!
//! A fita é a gravação bruta do conector (linhas JSON com `tipo`:
//! `snapshot`, `depth` ou `trade`). O replay refaz o procedimento oficial do
//! provedor (snapshot + diffs com critérios de continuidade, descarte de
//! atrasados e ressincronização) de forma DETERMINÍSTICA: mesma fita,
//! mesmos quadros, sempre.
//!
//! Ordens pendentes (livro) são separadas de negócios: linhas `trade` são
//! apenas contadas e nunca tocam o livro.
//!
//! Saída: uma linha JSON por quadro em stdout; a última linha é o
//! relatório final (`tipo: "relatorio"`). `display` imprime uma visão
//! compacta no terminal (melhores ofertas, spread, profundidade, estado e
//! idade) sem sinal de compra/venda.

use std::io::{self, BufRead, Write};
use std::time::Instant;

use wt_core::connectors::binance_livro::{
    parse_preco_micros, parse_qtd_sats, Acao, DiffDepth, Livro, SnapshotLivro,
};

fn fail(msg: &str) -> ! {
    eprintln!("wt_livro: {msg}");
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        fail("use: wt_livro <replay|display> --raw FITA.jsonl [--quadros-every N] [--profundidade N]");
    }
    let modo = args[1].as_str();
    if modo != "replay" && modo != "display" {
        fail("modo desconhecido: use replay ou display");
    }
    let mut raw = None;
    let mut quadros_every = 50usize;
    let mut profundidade = 5usize;
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--raw" => { i += 1; raw = args.get(i).cloned(); }
            "--quadros-every" => { i += 1; quadros_every = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(quadros_every); }
            "--profundidade" => { i += 1; profundidade = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(profundidade); }
            _ => fail(&format!("argumento desconhecido: {}", args[i])),
        }
        i += 1;
    }
    let raw = raw.unwrap_or_else(|| fail("--raw obrigatório"));
    let file = std::fs::File::open(&raw).unwrap_or_else(|e| fail(&format!("{raw}: {e}")));
    let reader = io::BufReader::new(file);
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    let mut livro = Livro::novo();
    let mut quadro_n = 0u64;
    let mut desde_ultimo_quadro = 0u64;
    let mut linhas = 0u64;
    let mut snapshots = 0u64;
    let mut depths_vistos = 0u64;
    let mut trades_vistos = 0u64;
    let mut linhas_invalidas = 0u64;
    let mut niveis_recusados = 0u64;
    let mut invalidas_exemplo: Vec<String> = Vec::new();
    let mut sem_snapshot_ao_fim = false;
    let mut ultimo_E_visto: Option<i64> = None;
    let inicio = Instant::now();
    let mut processamento_ns = 0u128;
    let mut processamento_max_ns = 0u128;

    for (n, line) in reader.lines().enumerate() {
        let line = match line {
            Ok(l) => l,
            Err(e) => fail(&format!("linha {}: leitura: {e}", n + 1)),
        };
        if line.trim().is_empty() {
            continue;
        }
        let t0 = Instant::now();
        linhas += 1;
        let v: serde_json::Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => {
                linhas_invalidas += 1;
                continue;
            }
        };
        let tipo = v.get("tipo").and_then(|t| t.as_str()).unwrap_or("");
        match tipo {
            "snapshot" => {
                let luid = match v.get("last_update_id").and_then(|x| x.as_u64()) {
                    Some(x) => x,
                    None => { linhas_invalidas += 1; continue; }
                };
                let mut parse_lado = |campo: &str| -> Vec<(i64, u64)> {
                    let mut out = Vec::new();
                    if let Some(arr) = v.get(campo).and_then(|x| x.as_array()) {
                        for item in arr {
                            if let (Some(p), Some(q)) = (item.get(0).and_then(|x| x.as_str()),
                                                         item.get(1).and_then(|x| x.as_str())) {
                                if let (Some(pm), Some(qs)) = (parse_preco_micros(p), parse_qtd_sats(q)) {
                                    out.push((pm, qs));
                                } else {
                                    niveis_recusados += 1;
                                }
                            } else {
                                niveis_recusados += 1;
                            }
                        }
                    }
                    out
                };
                let agora = v.get("received_local_ms").and_then(|x| x.as_i64()).unwrap_or(0);
                livro.definir_snapshot(agora, &SnapshotLivro {
                    last_update_id: luid,
                    bids: parse_lado("bids"),
                    asks: parse_lado("asks"),
                });
                snapshots += 1;
            }
            "depth" => {
                depths_vistos += 1;
                let payload = match v.get("raw") {
                    Some(p) if p.is_object() => p.clone(),
                    Some(p) if p.is_string() => {
                        serde_json::from_str::<serde_json::Value>(p.as_str().unwrap_or("")).unwrap_or(serde_json::Value::Null)
                    }
                    _ => serde_json::Value::Null,
                };
                if payload.get("e").and_then(|x| x.as_str()) != Some("depthUpdate") {
                    linhas_invalidas += 1;
                    continue;
                }
                let U = match payload.get("U").and_then(|x| x.as_u64()) { Some(x) => x, None => { linhas_invalidas += 1; continue; } };
                let u = match payload.get("u").and_then(|x| x.as_u64()) { Some(x) => x, None => { linhas_invalidas += 1; continue; } };
                let E = payload.get("E").and_then(|x| x.as_i64()).unwrap_or(0);
                let mut parse_lado = |campo: &str| -> Vec<(i64, u64)> {
                    let mut out = Vec::new();
                    if let Some(arr) = payload.get(campo).and_then(|x| x.as_array()) {
                        for item in arr {
                            if let (Some(p), Some(q)) = (item.get(0).and_then(|x| x.as_str()),
                                                         item.get(1).and_then(|x| x.as_str())) {
                                if let (Some(pm), Some(qs)) = (parse_preco_micros(p), parse_qtd_sats(q)) {
                                    out.push((pm, qs));
                                } else {
                                    niveis_recusados += 1;
                                }
                            } else {
                                niveis_recusados += 1;
                            }
                        }
                    }
                    out
                };
                let diff = DiffDepth {
                    event_ms: E,
                    first_update_id: U,
                    last_update_id: u,
                    bids: parse_lado("b"),
                    asks: parse_lado("a"),
                };
                match livro.aplicar_diff(&diff) {
                    Acao::Aplicado => desde_ultimo_quadro += 1,
                    Acao::Ressincronizar { motivo } => {
                        if invalidas_exemplo.len() < 5 {
                            invalidas_exemplo.push(format!("linha {}: {motivo}", n + 1));
                        }
                    }
                    Acao::IgnoradoAntigo => {}
                }
            }
            "trade" => {
                trades_vistos += 1;
                livro.trades_vistos += 1; // só conta; negócio nunca toca o livro
            }
            _ => {
                linhas_invalidas += 1;
                if invalidas_exemplo.len() < 5 {
                    invalidas_exemplo.push(format!("linha {}: tipo desconhecido {tipo:?}", n + 1));
                }
            }
        }
        let dt = t0.elapsed().as_nanos();
        processamento_ns += dt as u128;
        processamento_max_ns = processamento_max_ns.max(dt as u128);
        if tipo == "depth" {
            if let Some(e) = v.get("raw").and_then(|p| {
                if p.is_object() { Some(p.clone()) }
                else if p.is_string() {
                    serde_json::from_str::<serde_json::Value>(p.as_str().unwrap_or("")).ok()
                } else { None }
            }).and_then(|p| p.get("E").and_then(|x| x.as_i64())) {
                ultimo_E_visto = Some(e);
            }
        }
        if desde_ultimo_quadro >= quadros_every as u64 {
            emitir(&mut out, &livro, quadro_n, (n + 1) as u64, profundidade, modo == "display", ultimo_E_visto);
            quadro_n += 1;
            desde_ultimo_quadro = 0;
        }
    }
    let duracao = inicio.elapsed();
    // Quadro final sempre, mesmo sem diffs aplicados.
    sem_snapshot_ao_fim = !matches!(livro.estado(), wt_core::connectors::binance_livro::EstadoLivro::Valido);
    emitir(&mut out, &livro, quadro_n, linhas, profundidade, modo == "display", ultimo_E_visto);
    quadro_n += 1;

    let (nb, tb, na, ta) = livro.totais();
    let relatorio = serde_json::json!({
        "tipo": "relatorio",
        "linhas": linhas,
        "snapshots": snapshots,
        "depths_vistos": depths_vistos,
        "trades_vistos": trades_vistos,
        "diffs_aplicados": livro.aplicados,
        "descartados_antigos": livro.descartados_antigos,
        "resincronizacoes": livro.resincronizacoes,
        "linhas_invalidas": linhas_invalidas,
        "niveis_recusados": niveis_recusados,
        "invalidas_exemplo": invalidas_exemplo,
        "quadros": quadro_n,
        "estado_final": livro.estado(),
        "sem_snapshot_ao_fim": sem_snapshot_ao_fim,
        "niveis_finais": {"compra": nb, "venda": na},
        "satoshi_finais": {"compra": tb, "venda": ta},
        "processamento": {
            "total_ms": duracao.as_millis() as u64,
            "por_evento_micros_media": if linhas > 0 { processamento_ns / linhas as u128 / 1000 } else { 0 },
            "por_evento_micros_max": processamento_max_ns / 1000,
        },
        "nota": "ordens pendentes (livro) separadas de negócios; negócios só são contados",
    });
    if modo == "replay" {
        let _ = writeln!(out, "{}", relatorio);
    } else {
        eprintln!("{}", relatorio);
    }
    let _ = out.flush();
}

fn formatar_preco(micros: i64) -> String {
    // Tick 0,01: sempre 2 casas decimais, sem ponto flutuante.
    let inteiro = micros.div_euclid(1_000_000);
    let resto = micros.rem_euclid(1_000_000);
    format!("{:>12}.{:02}", inteiro, resto / 10_000)
}

fn formatar_btc(sats: u64) -> String {
    let inteiro = sats / 100_000_000;
    let resto = sats % 100_000_000;
    format!("{:>10}.{:05}", inteiro, resto / 1_000)
}

fn barra(qtd: u64, max: u64, largura: usize) -> String {
    if max == 0 || qtd == 0 {
        return String::new();
    }
    let n = ((qtd as u128 * largura as u128) / max as u128).clamp(1, largura as u128) as usize;
    "█".repeat(n)
}

fn emitir_texto(out: &mut impl Write, livro: &Livro, quadro_n: u64,
                profundidade: usize, ultimo_E_visto: Option<i64>) {
    let (bids, asks) = livro.profundidade(5.min(profundidade.max(1)));
    let (nb, tb, na, ta) = livro.totais();
    let estado = match livro.estado() {
        wt_core::connectors::binance_livro::EstadoLivro::Valido => "valido".to_string(),
        wt_core::connectors::binance_livro::EstadoLivro::Defasado { motivo } =>
            format!("defasado ({motivo})"),
        wt_core::connectors::binance_livro::EstadoLivro::Ressincronizando { motivo } =>
            format!("ressincronizando ({motivo})"),
    };
    let idade = match (ultimo_E_visto, livro.ultimo_evento_ms()) {
        (Some(agora), Some(ult)) => format!("{} ms", (agora - ult).max(0)),
        _ => "n/d".to_string(),
    };
    let spread = match livro.spread_micros() {
        Some(s) => format!("{} micros ({})", s, formatar_preco(s)),
        None => "sem dois lados".to_string(),
    };
    let max_b = bids.iter().map(|(_, q)| *q).max().unwrap_or(0);
    let max_a = asks.iter().map(|(_, q)| *q).max().unwrap_or(0);
    let _ = writeln!(out, "── quadro {} · as_of {} · estado {} · uid {} · idade {}",
                     quadro_n,
                     livro.ultimo_evento_ms().map(|t| t.to_string()).unwrap_or("n/d".into()),
                     estado,
                     livro.ultimo_update_id().map(|u| u.to_string()).unwrap_or("n/d".into()),
                     idade);
    for (p, q) in &bids {
        let _ = writeln!(out, "   compra {}  {} BTC  {}", formatar_preco(*p), formatar_btc(*q), barra(*q, max_b, 24));
    }
    let _ = writeln!(out, "   spread {} · níveis {} compra / {} venda · totais {} / {} BTC",
                     spread, nb, na, formatar_btc(tb), formatar_btc(ta));
    for (p, q) in &asks {
        let _ = writeln!(out, "   venda  {}  {} BTC  {}", formatar_preco(*p), formatar_btc(*q), barra(*q, max_a, 24));
    }
}

fn emitir(out: &mut impl Write, livro: &Livro, quadro_n: u64, linha: u64,
          profundidade: usize, texto: bool, ultimo_E_visto: Option<i64>) {
    if texto {
        emitir_texto(out, livro, quadro_n, profundidade, ultimo_E_visto);
        return;
    }
    let (bids, asks) = livro.profundidade(profundidade);
    let (nb, tb, na, ta) = livro.totais();
    let frame = serde_json::json!({
        "tipo": "quadro",
        "quadro": quadro_n,
        "linha": linha,
        "as_of_ms": livro.ultimo_evento_ms(),
        "estado": livro.estado(),
        "ultimo_update_id": livro.ultimo_update_id(),
        "melhor_compra": livro.melhor_compra(),
        "melhor_venda": livro.melhor_venda(),
        "spread_micros": livro.spread_micros(),
        "bids": bids,
        "asks": asks,
        "profundidade": {"compra_niveis": nb, "compra_sats": tb, "venda_niveis": na, "venda_sats": ta},
    });
    let _ = writeln!(out, "{}", frame);
}
