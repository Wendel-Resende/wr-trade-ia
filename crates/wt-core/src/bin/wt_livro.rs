//! wt_livro — livro de ofertas local BTCUSDT Spot: replay determinístico e
//! exibição no terminal.
//!
//! Uso:
//!   wt_livro replay  --raw FITA.jsonl [--quadros-every N] [--profundidade N]
//!   wt_livro display --raw FITA.jsonl [--quadros-every N] [--profundidade N]
//!
//! A orquestração do procedimento oficial vive na biblioteca
//! `wt_core::replay_livro` (fonte única com a mesa de replay e a futura
//! leitura ao vivo). Aqui ficam o CLI, a leitura da fita, a medição de
//! processamento e a exibição (quadros JSON ou visão compacta no terminal).
//!
//! A fita é a gravação bruta do conector do livro. Linhas possíveis:
//! `snapshot` (REST, com solicitado_ms/recebido_ms), `depth`, `trade`,
//! `decisao`, `periodo_invalido`, `ignorado` e `fim_coleta`.
//!
//! Saída: uma linha JSON por quadro em stdout; a última linha é o
//! relatório final (`tipo: "relatorio"`). `display` imprime visão
//! compacta no terminal (melhores ofertas, spread, profundidade, estado e
//! idade) sem sinal de compra/venda.

use std::io::{self, BufRead, Write};
use std::time::Instant;

use wt_core::replay_livro::{formatar_preco, ReplaySessao};

fn fail(msg: impl AsRef<str>) -> ! {
    eprintln!("wt_livro: {}", msg.as_ref());
    std::process::exit(1);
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

/// Visão compacta no terminal (modo display): melhores ofertas com barras,
/// spread, totais, estado exibido e idades — mesmos números dos quadros.
fn emitir_texto(out: &mut impl Write, s: &ReplaySessao, quadro_n: u64,
                profundidade: usize) {
    let livro = &s.livro;
    let (bids, asks) = livro.profundidade(5.min(profundidade.max(1)));
    let (nb, tb, na, ta) = livro.totais();
    let idade_recepcao = s.idade_recepcao();
    let ultimos_negocios = s.ultimos_negocios();
    let idade_bolsa = s.idade_bolsa();
    let estado = s.estado_exibido();
    let spread = match livro.spread_micros() {
        Some(sp) => format!("{sp} micros ({})", formatar_preco(sp)),
        None => "sem dois lados".to_string(),
    };
    let max_b = bids.iter().map(|(_, q)| *q).max().unwrap_or(0);
    let max_a = asks.iter().map(|(_, q)| *q).max().unwrap_or(0);
    let _ = writeln!(out, "── quadro {} · fase {} · estado {} · uid {} · idade prof. {} ms (recepção) · bolsa {} ms",
                     quadro_n, s.fase, estado,
                     livro.ultimo_update_id().map(|u| u.to_string()).unwrap_or("n/d".into()),
                     idade_recepcao.map(|x| x.to_string()).unwrap_or("n/d".into()),
                     idade_bolsa.map(|x| x.to_string()).unwrap_or("n/d".into()));
    for (p, q) in &bids {
        let _ = writeln!(out, "   compra {}  {} BTC  {}", formatar_preco(*p), formatar_btc(*q), barra(*q, max_b, 24));
    }
    let _ = writeln!(out, "   spread {} · níveis {} compra / {} venda · totais {} / {} BTC",
                     spread, nb, na, formatar_btc(tb), formatar_btc(ta));
    for (p, q) in &asks {
        let _ = writeln!(out, "   venda  {}  {} BTC  {}", formatar_preco(*p), formatar_btc(*q), barra(*q, max_a, 24));
    }
    let _ = writeln!(out, "   negócios últimos {} ms · idade fonte {}",
                     ultimos_negocios.map(|x| x.to_string()).unwrap_or("n/d".into()),
                     s.idade_fonte());
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        fail("use: wt_livro <replay|display> --raw FITA.jsonl [--quadros-every N] [--profundidade N]");
    }
    let modo = args[1].as_str();
    if modo != "replay" && modo != "display" {
        fail("modo inválido: use replay ou display");
    }
    let mut raw: Option<String> = None;
    let mut quadros_every = 50usize;
    let mut profundidade = 5usize;
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--raw" => { i += 1; raw = args.get(i).cloned(); }
            "--quadros-every" => { i += 1; quadros_every = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(quadros_every); }
            "--profundidade" => { i += 1; profundidade = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(profundidade); }
            other => fail(format!("argumento desconhecido: {other}")),
        }
        i += 1;
    }
    let raw = raw.unwrap_or_else(|| fail("--raw obrigatório"));

    let arq = std::fs::File::open(&raw).unwrap_or_else(|e| fail(format!("{raw}: {e}")));
    let reader = io::BufReader::new(arq);
    let mut out = io::BufWriter::new(io::stdout().lock());

    let mut sessao = ReplaySessao::novo(quadros_every, profundidade);
    let mut quadro_n = 0u64;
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
        let v: serde_json::Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => { sessao.linhas_invalidas += 1; continue; }
        };
        let quadro = sessao.alimentar(&v, (n + 1) as u64);
        let dt = t0.elapsed().as_nanos();
        processamento_ns += dt as u128;
        processamento_max_ns = processamento_max_ns.max(dt);
        if let Some(q) = quadro {
            quadro_n = q.get("quadro").and_then(|x| x.as_u64()).unwrap_or(quadro_n + 1);
            if modo == "replay" {
                let _ = writeln!(out, "{q}");
            } else {
                emitir_texto(&mut out, &sessao, quadro_n, profundidade);
            }
        }
    }
    let duracao = inicio.elapsed();
    let processamento = serde_json::json!({
        "total_ms": duracao.as_millis() as u64,
        "por_evento_micros_media": if sessao.linhas > 0 { processamento_ns / sessao.linhas as u128 / 1000 } else { 0 },
        "por_evento_micros_max": processamento_max_ns / 1000,
    });
    let (quadro_final, relatorio) = sessao.finalizar(processamento);
    quadro_n = quadro_final.get("quadro").and_then(|x| x.as_u64()).unwrap_or(quadro_n + 1);
    if modo == "replay" {
        let _ = writeln!(out, "{quadro_final}");
    } else {
        emitir_texto(&mut out, &sessao, quadro_n, profundidade);
    }
    if modo == "replay" {
        let _ = writeln!(out, "{relatorio}");
    } else {
        eprintln!("{relatorio}");
    }
    let _ = out.flush();
}
