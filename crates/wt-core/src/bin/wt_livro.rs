//! wt_livro — livro de ofertas local BTCUSDT Spot: replay determinístico e
//! exibição no terminal.
//!
//! Uso:
//!   wt_livro replay  --raw FITA.jsonl [--quadros-every N] [--profundidade N]
//!   wt_livro display --raw FITA.jsonl [--quadros-every N] [--profundidade N]
//!
//! A fita é a gravação bruta do conector do livro. Linhas possíveis:
//! `snapshot` (REST, com solicitado_ms/recebido_ms), `depth`, `trade`,
//! `decisao`, `periodo_invalido`, `ignorado` e `fim_coleta`.
//!
//! O replay implementa o procedimento oficial DO PROVEDOR sobre a fita:
//! - eventos de profundidade ANTES do primeiro snapshot ficam retidos;
//! - ao chegar o snapshot, a PONTE é tudo ou nada: eventos com
//!   `u` <= `lastUpdateId` são superados; o primeiro remanescente precisa
//!   ter `lastUpdateId` dentro de [U;u]; sem ponte válida o livro fica
//!   `ressincronizando` (nunca se aplica ponte parcial como válido);
//! - diffs aplicados com validação atômica (símbolo, U<=u, níveis
//!   completos): evento inválido vai para quarentena inteira;
//! - `decisao`/`periodo_invalido`/`ignorado` são auditoria (contados);
//! - `fim_coleta` define a referência de idade no fim da gravação.
//!
//! Idade: relógio da bolsa (E) e recepção local (received_local_ms) são
//! separados; a idade de profundidade no fim usa `fim_coleta` como
//! referência, não o último evento.
//!
//! Saída: uma linha JSON por quadro em stdout; a última linha é o
//! relatório final (`tipo: "relatorio"`). `display` imprime visão
//! compacta no terminal (melhores ofertas, spread, profundidade, estado e
//! idade) sem sinal de compra/venda.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::time::Instant;

use wt_core::connectors::binance_livro::{
    parse_preco_micros, parse_qtd_sats, Acao, DiffDepth, Livro, SnapshotLivro,
};

fn fail(msg: &str) -> ! {
    eprintln!("wt_livro: {msg}");
    std::process::exit(1);
}

/// Payload de um diff já validado atomicamente.
fn payload_obj(v: &serde_json::Value) -> serde_json::Value {
    match v.get("raw") {
        Some(p) if p.is_object() => p.clone(),
        Some(p) if p.is_string() => {
            serde_json::from_str::<serde_json::Value>(p.as_str().unwrap_or("")).unwrap_or(serde_json::Value::Null)
        }
        _ => serde_json::Value::Null,
    }
}

/// Validação atômica de níveis: OU o evento inteiro é aceito OU nenhum
/// nível é aplicado (livro parcial nunca é aplicado como válido).
fn parse_lado_atomico(arr_opt: Option<&Vec<serde_json::Value>>)
    -> Option<Vec<(i64, u64)>> {
    let arr = arr_opt?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let p = item.get(0).and_then(|x| x.as_str())?;
        let q = item.get(1).and_then(|x| x.as_str())?;
        out.push((parse_preco_micros(p)?, parse_qtd_sats(q)?));
    }
    Some(out)
}

struct Ponte {
    status: &'static str, // "ok" | "sem_eventos" | "falha"
    retidos: usize,
    superados: usize,
    aplicados: usize,
    motivo: Option<&'static str>,
    /// Primeiro evento APLICADO: (U, u, E, linha da fita). A linha é a da
    /// aplicação, não a do snapshot (origem): origem e aplicação separadas.
    primeiro: Option<(u64, u64, i64, u64)>,
    /// Linha da fita do snapshot (origem do estado do livro).
    snapshot_linha: u64,
}

fn bridging(livro: &mut Livro, hold: &mut Vec<serde_json::Value>,
            luid: u64, snapshot_linha: u64, ponte: &mut Ponte,
            ultima_depth_valida_recepcao: &mut Option<i64>) {
    ponte.retidos = hold.len();
    ponte.snapshot_linha = snapshot_linha;
    // Passo 3 oficial: se o lastUpdateId do snapshot é estritamente menor que
    // o U do PRIMEIRO evento do PROCEDIMENTO ATUAL (ciclo de retenção), o
    // snapshot é mais antigo que o início do fluxo -> repetir (nada é
    // aplicado; a captura solicita snapshot novo). Ao reconectar, a
    // referência é a do NOVO procedimento (docs oficiais, "restart"): a
    // captura reinicia o buffer, então o primeiro evento retido do ciclo é a
    // referência — não um registro global da sessão.
    let u_primeiro_ciclo = hold.first()
        .and_then(|v| v.get("raw_U").and_then(|x| x.as_u64()));
    if let Some(uf) = u_primeiro_ciclo {
        if luid < uf {
            ponte.status = "falha";
            ponte.motivo = Some("snapshot_antigo_vs_buffer");
            livro.invalidar("ponte_falha: snapshot mais antigo que o primeiro evento do ciclo");
            hold.clear();
            return;
        }
    }
    // Superados: u <= lastUpdateId (o snapshot já os inclui).
    let remanescentes: Vec<serde_json::Value> = hold.iter().cloned()
        .filter(|v| {
            let u = v.get("raw_u").and_then(|x| x.as_u64()).unwrap_or(0);
            u > luid
        })
        .collect();
    ponte.superados = hold.len() - remanescentes.len();
    // Pré-checagem de continuidade: NÃO se aprova ponte sem confirmar.
    // O primeiro remanescente precisa ter lastUpdateId dentro de [U;u]
    // (caso degenerado u == lastUpdateId deixa o próximo com U == luid+1 e
    // continuidade perfeita, aceito; U > luid+1 é perda real) e a cadeia
    // inteira precisa ser contínua (cada U <= u anterior + 1).
    let mut continuo = true;
    let mut prev_u: Option<u64> = None;
    for (i, v) in remanescentes.iter().enumerate() {
        let U = v.get("raw_U").and_then(|x| x.as_u64());
        let u = v.get("raw_u").and_then(|x| x.as_u64());
        match (U, u) {
            (Some(Uv), Some(uv)) => {
                let limite = if i == 0 { luid + 1 } else { prev_u.unwrap_or(0) + 1 };
                if Uv > limite {
                    continuo = false;
                    break;
                }
                prev_u = Some(uv);
            }
            // U/u não verificáveis: ponte não é aprovada.
            _ => {
                continuo = false;
                break;
            }
        }
    }
    if !continuo {
        ponte.status = "falha";
        ponte.motivo = Some("lacuna_entre_snapshot_e_stream");
        livro.invalidar("ponte_falha: continuidade do buffer retido não confirmada");
        hold.clear();
        return;
    }
    // "ok" se houve superados OU remanescentes; "sem_eventos" só sem nada.
    ponte.status = if !remanescentes.is_empty() || ponte.superados > 0 {
        "ok"
    } else {
        "sem_eventos"
    };
    for v in &remanescentes {
        let recebido = v.get("received_local_ms").and_then(|x| x.as_i64()).unwrap_or(0);
        let linha = v.get("linha").and_then(|x| x.as_u64()).unwrap_or(0);
        match diff_de(&v["raw_payload"], recebido) {
            Some(diff) => {
                if livro.aplicar_diff(&diff) == Acao::Aplicado {
                    if ponte.primeiro.is_none() {
                        ponte.primeiro = Some((diff.first_update_id, diff.last_update_id,
                                               diff.event_ms, linha));
                    }
                    ponte.aplicados += 1;
                    // idade de profundidade: diff aplicado pela ponte também
                    // renova (recepção do evento retido, não a do snapshot).
                    *ultima_depth_valida_recepcao = Some(recebido);
                } else {
                    // lacuna interna no buffer retido: ponte falha,
                    // nada parcial é aplicado como válido.
                    ponte.status = "falha";
                    livro.invalidar("ponte_falha: lacuna interna no buffer retido");
                    break;
                }
            }
            None => {
                // diff inválido no buffer retido: a sequência não pode ser
                // provada -> ponte falha; diff inválido NÃO confirma ponte.
                ponte.status = "falha";
                ponte.motivo = Some("diff_invalido_na_ponte");
                livro.invalidar("ponte_falha: diff inválido no buffer retido");
                hold.clear();
                return;
            }
        }
    }
    hold.clear();
}

fn diff_de(payload: &serde_json::Value, recebido_ms: i64) -> Option<DiffDepth> {
    if payload.get("e").and_then(|x| x.as_str()) != Some("depthUpdate") {
        return None;
    }
    if payload.get("s").and_then(|x| x.as_str()) != Some("BTCUSDT") {
        return None; // símbolo validado
    }
    let U = payload.get("U").and_then(|x| x.as_u64())?;
    let u = payload.get("u").and_then(|x| x.as_u64())?;
    if U > u {
        return None; // intervalo inválido
    }
    let bids = parse_lado_atomico(payload.get("b").and_then(|x| x.as_array()))?;
    let asks = parse_lado_atomico(payload.get("a").and_then(|x| x.as_array()))?;
    let E = payload.get("E").and_then(|x| x.as_i64()).unwrap_or(recebido_ms);
    Some(DiffDepth { event_ms: E, first_update_id: U, last_update_id: u, bids, asks })
}

fn snapshot_de(v: &serde_json::Value) -> Option<SnapshotLivro> {
    let luid = v.get("last_update_id").and_then(|x| x.as_u64())?;
    let bids = parse_lado_atomico(v.get("bids").and_then(|x| x.as_array()))?;
    let asks = parse_lado_atomico(v.get("asks").and_then(|x| x.as_array()))?;
    Some(SnapshotLivro { last_update_id: luid, bids, asks })
}

const LIMIAR_DEFASADO_MS: i64 = 5_000;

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
            "--profundidade" => { i += 1; profundidade = args.get(i).and_then(|x| x.parse().ok()).unwrap_or(profundidade); }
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
    let mut hold: Vec<serde_json::Value> = Vec::new(); // retidos do ciclo de sync atual
    let mut em_ciclo = false; // ciclo de sincronização aberto (snapshot_solicitado)
    let mut snapshots_vistos = 0u64;
    let mut ponte_inicial: Option<Ponte> = None;
    let mut pontes_falha = 0u64;
    let mut quadro_n = 0u64;
    let mut desde_ultimo_quadro = 0u64;
    let mut linhas = 0u64;
    let mut depths_vistos = 0u64;
    let mut trades_vistos = 0u64;
    let mut linhas_invalidas = 0u64;
    let mut eventos_invalidos = 0u64;
    let mut eventos_ignorados = 0u64;
    let mut periodos_invalidos = 0u64;
    let mut decisoes: BTreeMap<String, u64> = BTreeMap::new();
    let mut invalidas_exemplo: Vec<String> = Vec::new();
    let mut fim_coleta_ms: Option<i64> = None;
    let mut agora_ms: Option<i64> = None; // relógio do replay: última hora observada
    let mut fase = String::from("conectando");
    let mut ultimo_evento_recepcao: Option<i64> = None;
    let mut ultima_depth_recepcao: Option<i64> = None;
    let mut ultima_depth_valida_recepcao: Option<i64> = None; // só diff APLICADO renova
    let mut ultima_trade_recepcao: Option<i64> = None;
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
            Err(_) => { linhas_invalidas += 1; continue; }
        };
        let tipo = v.get("tipo").and_then(|t| t.as_str()).unwrap_or("");
        if let Some(f) = v.get("fase").and_then(|x| x.as_str()) {
            fase = f.to_string();
        }
        // Relógio do replay: hora observada da linha atual (recepção local,
        // decisão, recebimento do snapshot ou fim do período inválido).
        let agora_linha = v.get("received_local_ms").and_then(|x| x.as_i64())
            .or_else(|| v.get("em_ms").and_then(|x| x.as_i64()))
            .or_else(|| v.get("recebido_ms").and_then(|x| x.as_i64()))
            .or_else(|| v.get("ate_ms").and_then(|x| x.as_i64()));
        if let Some(a) = agora_linha {
            agora_ms = Some(a);
        }
        match tipo {
            "snapshot" => {
                match snapshot_de(&v) {
                    None => linhas_invalidas += 1, // snapshot inválido não define livro
                    Some(snap) => {
                        let recebido = v.get("recebido_ms").and_then(|x| x.as_i64())
                            .or_else(|| v.get("received_local_ms").and_then(|x| x.as_i64()))
                            .unwrap_or(0);
                        livro.definir_snapshot(recebido, &snap);
                        snapshots_vistos += 1;
                        let mut ponte = Ponte { status: "sem_eventos", retidos: 0,
                                                superados: 0, aplicados: 0, motivo: None,
                                                primeiro: None, snapshot_linha: (n + 1) as u64 };
                        let antes = livro.resincronizacoes;
                        bridging(&mut livro, &mut hold, snap.last_update_id,
                                 (n + 1) as u64, &mut ponte,
                                 &mut ultima_depth_valida_recepcao);
                        let falhou = ponte.status == "falha"
                            || livro.resincronizacoes > antes;
                        if snapshots_vistos == 1 {
                            ponte_inicial = Some(ponte);
                        }
                        if falhou {
                            pontes_falha += 1;
                        }
                        em_ciclo = false; // ciclo concluído (sucesso ou falha)
                    }
                }
            }
            "depth" => {
                depths_vistos += 1;
                let payload = payload_obj(&v);
                let recebido = v.get("received_local_ms").and_then(|x| x.as_i64()).unwrap_or(0);
                ultimo_evento_recepcao = Some(recebido);
                ultima_depth_recepcao = Some(recebido);
                if let Some(E) = payload.get("E").and_then(|x| x.as_i64()) {
                    ultimo_E_visto = Some(E);
                }
                if em_ciclo || snapshots_vistos == 0 {
                    // Ciclo de sincronização aberto (ou antes do 1º snapshot):
                    // retido para a ponte oficial, NÃO aplicado ao livro velho.
                    let U = payload.get("U").and_then(|x| x.as_u64()).unwrap_or(0);
                    let u = payload.get("u").and_then(|x| x.as_u64()).unwrap_or(0);
                    hold.push(serde_json::json!({
                        "raw_payload": payload, "raw_U": U, "raw_u": u,
                        "received_local_ms": recebido, "linha": (n + 1) as u64,
                    }));
                } else {
                    match diff_de(&payload, recebido) {
                        None => eventos_invalidos += 1, // quarentena inteira do evento
                        Some(diff) => {
                            match livro.aplicar_diff(&diff) {
                                Acao::Aplicado => {
                                    desde_ultimo_quadro += 1;
                                    // idade de profundidade: só diff APLICADO renova
                                    ultima_depth_valida_recepcao = Some(recebido);
                                }
                                Acao::Ressincronizar { motivo } => {
                                    if invalidas_exemplo.len() < 5 {
                                        invalidas_exemplo.push(format!("linha {}: {motivo}", n + 1));
                                    }
                                }
                                Acao::IgnoradoAntigo => {}
                            }
                        }
                    }
                }
            }
            "trade" => {
                trades_vistos += 1;
                livro.trades_vistos += 1; // negócio nunca toca o livro
                let recebido = v.get("received_local_ms").and_then(|x| x.as_i64()).unwrap_or(0);
                ultimo_evento_recepcao = Some(recebido);
                ultima_trade_recepcao = Some(recebido);
                let payload = payload_obj(&v);
                if let Some(E) = payload.get("E").and_then(|x| x.as_i64()) {
                    ultimo_E_visto = Some(E);
                }
            }
            "decisao" => {
                let nome = v.get("decisao").and_then(|x| x.as_str()).unwrap_or("?").to_string();
                let em_ciclo_novo = nome == "snapshot_solicitado";
                let estouro = nome == "buffer_cheio";
                let perda_ou_queda = nome == "gap_detectado" || nome == "queda_de_conexao";
                let motivo_perda = format!("{nome}: livro descartado imediatamente");
                *decisoes.entry(nome).or_insert(0) += 1;
                if em_ciclo_novo {
                    // Novo ciclo de sincronização: eventos passam a ser retidos
                    // para a ponte (retenção e invalidação em CADA ciclo).
                    // Abertura de ciclo invalida o livro velho e limpa a
                    // referência antiga IMEDIATAMENTE (não espera o snapshot).
                    em_ciclo = true;
                    hold.clear();
                    if livro.ultimo_update_id().is_some() {
                        livro.invalidar("ciclo_novo: livro velho descartado na abertura do ciclo");
                    }
                    ultima_depth_valida_recepcao = None;
                } else if estouro {
                    // Estouro reinicia o procedimento: eventos retidos foram
                    // perdidos -> livro velho descartado imediatamente.
                    hold.clear();
                    if livro.ultimo_update_id().is_some() {
                        livro.invalidar("buffer_cheio: eventos retidos perdidos");
                    }
                    ultima_depth_valida_recepcao = None;
                } else if perda_ou_queda {
                    // Perda ou queda: invalidação imediata (não espera o
                    // snapshot novo para desligar o livro velho).
                    if livro.ultimo_update_id().is_some() {
                        livro.invalidar(&motivo_perda);
                    }
                    ultima_depth_valida_recepcao = None;
                }
            }
            "periodo_invalido" => periodos_invalidos += 1,
            "ignorado" => eventos_ignorados += 1,
            "fim_coleta" => {
                fim_coleta_ms = v.get("received_local_ms").and_then(|x| x.as_i64());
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
        if desde_ultimo_quadro >= quadros_every as u64 {
            let referencia = fim_coleta_ms.or(agora_ms);
            emitir(&mut out, &livro, quadro_n, (n + 1) as u64, profundidade,
                   modo == "display", referencia, fim_coleta_ms.is_some(),
                   ultima_depth_valida_recepcao, ultima_trade_recepcao,
                   ultimo_E_visto, &fase);
            quadro_n += 1;
            desde_ultimo_quadro = 0;
        }
    }
    let duracao = inicio.elapsed();
    let sem_snapshot_ao_fim =
        !matches!(livro.estado(), wt_core::connectors::binance_livro::EstadoLivro::Valido);
    let referencia_final = fim_coleta_ms.or(agora_ms);
    emitir(&mut out, &livro, quadro_n, linhas, profundidade, modo == "display",
           referencia_final, fim_coleta_ms.is_some(),
           ultima_depth_valida_recepcao, ultima_trade_recepcao,
           ultimo_E_visto, &fase);
    quadro_n += 1;

    let (nb, tb, na, ta) = livro.totais();
    let referencia = referencia_final;
    let idade_recepcao_rel = referencia
        .zip(ultima_depth_valida_recepcao)
        .map(|(r, d)| (r - d).max(0));
    let ultimos_negocios_rel = referencia
        .zip(ultima_trade_recepcao)
        .map(|(r, t)| (r - t).max(0));
    let idade_bolsa_rel = ultimo_E_visto.zip(livro.ultimo_evento_ms())
        .map(|(e, u)| (e - u).max(0));
    let idade_fonte = if referencia.is_none() || ultima_depth_valida_recepcao.is_none() {
        "sem_evidencia"
    } else if fim_coleta_ms.is_some() {
        "fim_coleta"
    } else {
        "recepcao_quadro"
    };
    let estado_exibido = estado_exibido(&livro, idade_recepcao_rel, ultimos_negocios_rel);
    let relatorio = serde_json::json!({
        "tipo": "relatorio",
        "linhas": linhas,
        "snapshots": snapshots_vistos,
        "depths_vistos": depths_vistos,
        "trades_vistos": trades_vistos,
        "diffs_aplicados": livro.aplicados,
        "descartados_antigos": livro.descartados_antigos,
        "resincronizacoes": livro.resincronizacoes,
        "linhas_invalidas": linhas_invalidas,
        "eventos_invalidos": eventos_invalidos,
        "eventos_ignorados": eventos_ignorados,
        "periodos_invalidos": periodos_invalidos,
        "pontes_falha": pontes_falha,
        "decisoes": decisoes,
        "ponte_inicial": ponte_inicial.map(|p| serde_json::json!({
            "status": p.status, "retidos": p.retidos, "superados": p.superados,
            "aplicados": p.aplicados, "motivo": p.motivo,
            "snapshot_linha": p.snapshot_linha, "primeiro": p.primeiro,
        })),
        "niveis_recusados": 0u64,
        "invalidas_exemplo": invalidas_exemplo,
        "quadros": quadro_n,
        "estado_final": livro.estado(),
        "sem_snapshot_ao_fim": sem_snapshot_ao_fim,
        "fim_coleta_ms": fim_coleta_ms,
        "referencia_idade_ms": referencia,
        "idade_recepcao_ms": idade_recepcao_rel,
        "ultimos_negocios_ms": ultimos_negocios_rel,
        "idade_bolsa_ms": idade_bolsa_rel,
        "idade_fonte": idade_fonte,
        "estado_exibido": estado_exibido,
        "niveis_finais": {"compra": nb, "venda": na},
        "satoshi_finais": {"compra": tb, "venda": ta},
        "processamento": {
            "total_ms": duracao.as_millis() as u64,
            "por_evento_micros_media": if linhas > 0 { processamento_ns / linhas as u128 / 1000 } else { 0 },
            "por_evento_micros_max": processamento_max_ns / 1000,
        },
        "nota": "ordens pendentes (livro) separadas de negócios; negócio só é contado; idade usa fim_coleta/recepção do quadro como referência e só diff APLICADO renova a idade de profundidade",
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

/// Estado exibido no terminal/quadros/relatório: estado do livro +
/// defasagem por silêncio de profundidade (mostrada mesmo com negócios
/// chegando e sem evento no fim) + livro cruzado nunca sai como válido.
/// Fonte única para os três formatos.
fn estado_exibido(livro: &Livro, idade_recepcao: Option<i64>,
                  ultimos_negocios: Option<i64>) -> String {
    let base = match livro.estado() {
        wt_core::connectors::binance_livro::EstadoLivro::Valido => "valido".to_string(),
        wt_core::connectors::binance_livro::EstadoLivro::Defasado { motivo } =>
            format!("defasado ({motivo})"),
        wt_core::connectors::binance_livro::EstadoLivro::Ressincronizando { motivo } =>
            format!("ressincronizando ({motivo})"),
    };
    if matches!(livro.estado(), wt_core::connectors::binance_livro::EstadoLivro::Valido) {
        // Livro cruzado (melhor compra > melhor venda) não é válido: estado
        // inconsistente para exibição, ainda que o livro técnico siga Valido.
        let (bids, asks) = livro.profundidade(1);
        if let (Some((pb, _)), Some((pa, _))) = (bids.first(), asks.first()) {
            if pb > pa {
                return format!("defasado (livro cruzado: melhor compra {} > melhor venda {})",
                               formatar_preco(*pb), formatar_preco(*pa));
            }
        }
    }
    if matches!(livro.estado(), wt_core::connectors::binance_livro::EstadoLivro::Valido)
        && idade_recepcao.map(|x| x > LIMIAR_DEFASADO_MS).unwrap_or(false)
    {
        return format!(
            "defasado (profundidade sem updates há {} ms{}; últimos negócios há {})",
            idade_recepcao.unwrap(),
            ultimos_negocios.map(|x| format!(", negócios continuaram")).unwrap_or_default(),
            ultimos_negocios.map(|x| format!("{x} ms")).unwrap_or("n/d".into()),
        );
    }
    base
}

#[allow(clippy::too_many_arguments)]
fn emitir_texto(out: &mut impl Write, livro: &Livro, quadro_n: u64,
                profundidade: usize, referencia: Option<i64>,
                ultima_depth_valida: Option<i64>, ultima_trade_recepcao: Option<i64>,
                ultimo_E_visto: Option<i64>, fase: &str) {
    let (bids, asks) = livro.profundidade(5.min(profundidade.max(1)));
    let (nb, tb, na, ta) = livro.totais();
    let idade_recepcao = referencia
        .zip(ultima_depth_valida)
        .map(|(r, d)| (r - d).max(0));
    let ultimos_negocios = referencia
        .zip(ultima_trade_recepcao)
        .map(|(r, t)| (r - t).max(0));
    let idade_bolsa = ultimo_E_visto.zip(livro.ultimo_evento_ms())
        .map(|(e, u)| (e - u).max(0));
    let estado = estado_exibido(livro, idade_recepcao, ultimos_negocios);
    let spread = match livro.spread_micros() {
        Some(s) => format!("{} micros ({})", s, formatar_preco(s)),
        None => "sem dois lados".to_string(),
    };
    let max_b = bids.iter().map(|(_, q)| *q).max().unwrap_or(0);
    let max_a = asks.iter().map(|(_, q)| *q).max().unwrap_or(0);
    let _ = writeln!(out, "── quadro {} · fase {} · estado {} · uid {} · idade prof. {} ms (recepção) · bolsa {} ms",
                     quadro_n, fase, estado,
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
}

#[allow(clippy::too_many_arguments)]
fn emitir(out: &mut impl Write, livro: &Livro, quadro_n: u64, linha: u64,
          profundidade: usize, texto: bool, referencia: Option<i64>,
          fonte_fim_coleta: bool,
          ultima_depth_valida: Option<i64>, ultima_trade_recepcao: Option<i64>,
          ultimo_E_visto: Option<i64>, fase: &str) {
    if texto {
        emitir_texto(out, livro, quadro_n, profundidade, referencia,
                     ultima_depth_valida, ultima_trade_recepcao,
                     ultimo_E_visto, fase);
        return;
    }
    let (bids, asks) = livro.profundidade(profundidade);
    let (nb, tb, na, ta) = livro.totais();
    let idade_recepcao = referencia
        .zip(ultima_depth_valida)
        .map(|(r, d)| (r - d).max(0));
    let ultimos_negocios = referencia
        .zip(ultima_trade_recepcao)
        .map(|(r, t)| (r - t).max(0));
    let idade_bolsa = ultimo_E_visto.zip(livro.ultimo_evento_ms())
        .map(|(e, u)| (e - u).max(0));
    let idade_fonte = if referencia.is_none() || ultima_depth_valida.is_none() {
        "sem_evidencia"
    } else if fonte_fim_coleta {
        "fim_coleta"
    } else {
        "recepcao_quadro"
    };
    let estado_exibido = estado_exibido(livro, idade_recepcao, ultimos_negocios);
    let frame = serde_json::json!({
        "tipo": "quadro",
        "quadro": quadro_n,
        "linha": linha,
        "as_of_ms": livro.ultimo_evento_ms(),
        "fase": fase,
        "estado": livro.estado(),
        "estado_exibido": estado_exibido,
        "ultimo_update_id": livro.ultimo_update_id(),
        "melhor_compra": livro.melhor_compra(),
        "melhor_venda": livro.melhor_venda(),
        "spread_micros": livro.spread_micros(),
        "bids": bids,
        "asks": asks,
        "profundidade": {"compra_niveis": nb, "compra_sats": tb, "venda_niveis": na, "venda_sats": ta},
        "idade_recepcao_ms": idade_recepcao,
        "idade_fonte": idade_fonte,
        "ultimos_negocios_ms": ultimos_negocios,
        "idade_bolsa_ms": idade_bolsa,
    });
    let _ = writeln!(out, "{}", frame);
}
