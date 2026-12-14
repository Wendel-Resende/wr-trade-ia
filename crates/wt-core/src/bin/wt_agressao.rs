//! Replay offline da leitura de agressão (rajadas, tipos e sinal de tendência).
//!
//! Entrada JSONL por stdin, no formato do `wt_flow`, com `params` no
//! cabeçalho:
//!   {"stream":{...},"rules":{...},"params":{...}}
//!   {negócio}            (mesmo formato do wt_flow)
//!   {"as_of_ms": N}      (instante de avaliação)
//! Saída JSONL: `{"rajada":{...}}` a cada rajada cujo desfecho fechou e
//! `{"quadro":{...}}` em cada instante pedido. Sem rede, conta ou ordem.
//!
//! `--sem-perfil` tira o volume por preço (`by_price`) dos quadros, para
//! replays longos (um dia de BTCUSDT) não gerarem saída de centenas de MB.
use serde::Deserialize;
use std::io::{self, BufRead, Write};
use wt_core::agressao::{Leitor, Params};
use wt_core::flow::{Outcome, Rules, Stream, Trade};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    stream: Stream,
    rules: Rules,
    params: Params,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Clock {
    as_of_ms: i64,
}

fn emit(out: &mut impl Write, key: &str, value: &impl serde::Serialize) -> Result<(), String> {
    write!(out, "{{\"{key}\":").map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut *out, value).map_err(|e| e.to_string())?;
    writeln!(out, "}}").map_err(|e| e.to_string())
}

fn replay(input: impl BufRead, mut out: impl Write, sem_perfil: bool) -> Result<(), String> {
    let mut lines = input.lines();
    let header = lines
        .next()
        .ok_or("entrada vazia")?
        .map_err(|e| e.to_string())?;
    let header: Header =
        serde_json::from_str(&header).map_err(|e| format!("cabeçalho inválido: {e}"))?;
    let mut leitor =
        Leitor::new(header.stream, header.rules, header.params).map_err(|e| e.to_string())?;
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
            let frame = leitor
                .snapshot(clock)
                .map_err(|e| format!("linha {n}: {e}"))?
                .ok_or("sem negócios")?;
            if sem_perfil {
                let mut v = serde_json::to_value(&frame).map_err(|e| e.to_string())?;
                if let Some(ws) = v.pointer_mut("/fluxo/windows").and_then(|w| w.as_array_mut()) {
                    for w in ws {
                        if let Some(o) = w.as_object_mut() {
                            o.remove("by_price");
                        }
                    }
                }
                emit(&mut out, "quadro", &v)?;
            } else {
                emit(&mut out, "quadro", &frame)?;
            }
            dirty = false;
        } else {
            let t: Trade =
                serde_json::from_str(&line).map_err(|_| format!("linha {n}: evento inválido"))?;
            let received = t.received_ms;
            let outcome = leitor.push(t).map_err(|e| format!("linha {n}: {e}"))?;
            if outcome == Outcome::Accepted && received <= clock {
                return Err(format!(
                    "linha {n}: recebimento anterior ou igual ao último quadro"
                ));
            }
            for b in leitor.drain_resolved() {
                emit(&mut out, "rajada", &b)?;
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let sem_perfil = match args.as_slice() {
        [] => false,
        [a] if a == "--sem-perfil" => true,
        _ => {
            eprintln!("uso: wt_agressao [--sem-perfil] < ENTRADA.jsonl");
            return std::process::ExitCode::from(2);
        }
    };
    match replay(io::stdin().lock(), io::BufWriter::new(io::stdout().lock()), sem_perfil) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Replay interrompido: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
