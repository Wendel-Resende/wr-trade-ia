//! Replay offline. Entrada JSONL por stdin, saídas JSONL nos instantes solicitados.
use serde::Deserialize;
use std::io::{self, BufRead, Write};
use wt_core::flow::{Engine, Outcome, Rules, Stream, Trade};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    stream: Stream,
    rules: Rules,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Clock {
    as_of_ms: i64,
}

fn replay(input: impl BufRead, mut out: impl Write) -> Result<(), String> {
    let mut lines = input.lines();
    let header = lines
        .next()
        .ok_or("entrada vazia")?
        .map_err(|e| e.to_string())?;
    let header: Header = serde_json::from_str(&header).map_err(|_| "cabeçalho inválido")?;
    let mut engine = Engine::new(header.stream, header.rules).map_err(|e| e.to_string())?;
    let mut clock = -1;
    let mut dirty = false;
    for (i, line) in lines.enumerate() {
        let n = i + 2;
        let line = line.map_err(|e| e.to_string())?;
        if let Ok(stamp) = serde_json::from_str::<Clock>(&line) {
            if stamp.as_of_ms <= clock {
                return Err(format!("linha {n}: relógio regressivo ou repetido"));
            }
            clock = stamp.as_of_ms;
            let frame = engine
                .snapshot(clock)
                .map_err(|e| format!("linha {n}: {e}"))?
                .ok_or("sem negócios")?;
            serde_json::to_writer(&mut out, &frame).map_err(|e| e.to_string())?;
            writeln!(out).map_err(|e| e.to_string())?;
            dirty = false;
        } else {
            let t: Trade =
                serde_json::from_str(&line).map_err(|_| format!("linha {n}: evento inválido"))?;
            let outcome = engine.push(t.clone()).map_err(|e| format!("linha {n}: {e}"))?;
            // Reenvio do mesmo ID e conteúdo é contado pelo motor sem somar
            // volume e sem renovar o recebimento; pode ser mais antigo que o
            // último quadro. Negócio NOVO não pode preceder o quadro.
            if outcome == Outcome::Accepted && t.received_ms <= clock {
                return Err(format!(
                    "linha {n}: recebimento anterior ou igual ao último quadro"
                ));
            }
            dirty = true;
        }
    }
    if clock < 0 || dirty {
        return Err("falta quadro final as_of_ms".into());
    }
    out.flush().map_err(|e| e.to_string())
}
fn main() -> std::process::ExitCode {
    match replay(io::stdin().lock(), io::BufWriter::new(io::stdout().lock())) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Replay interrompido: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
