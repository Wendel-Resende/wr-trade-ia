//! Fita gravada da mesa (`fita-raw.jsonl` + `captura.json`): validação da
//! gravação, normalização dos negócios e leitura de agressão só de leitura.
//!
//! Este código saiu da `wt-mesa` (r23) para que a mesa e o servidor MCP
//! usem as MESMAS regras: agressor oficial pela marca `m` (nunca inferido),
//! reenvio equivalente conta uma vez, mesmo `t` com conteúdo diferente é
//! conflito e bloqueia, sessão incompleta é bloqueada com motivos.
//! Nada aqui abre rede, conta ou ordem.

use serde_json::{json, Value};

use crate::agressao::alertas::{Alertas, Regras};
use crate::agressao::sessao::{LeituraSessao, NegocioSessao};
use crate::ativo::Ativo;
use crate::connectors::binance_livro::{parse_preco_micros_tick, parse_qtd_sats, TICK_MICROS};
use crate::fita_texto::{Fita, Linhas};
use crate::replay_livro::ReplaySessao;

/// Um negócio da gravação, com agressor oficial e saldo acumulado até ele.
pub struct LinhaNegocio {
    pub linha: u64,
    pub t: i64,
    pub preco_micros: i64,
    pub qtd_sats: u64,
    pub agressor: &'static str, // "buy" | "sell" | "unknown"
    pub e_ms: Option<i64>,
    pub t_ms: Option<i64>, // `T` da Binance (hora da execução)
    pub recep_ms: i64,
    pub saldo_compra_sats: u64, // acumulado até e incluindo este negócio
    pub saldo_venda_sats: u64,
    pub conta: bool, // false = reenvio exato (entra na fita, fora do saldo/métrica)
    /// r59: corretoras (códigos), só onde a fonte informa (B3 pela
    /// ProfitDLL: campos `compradora`/`vendedora` na linha). Binance: None.
    pub compradora: Option<u32>,
    pub vendedora: Option<u32>,
}


/// `E` (hora do evento na bolsa) do conteúdo bruto da linha, se houver.
pub fn raw_e(v: &Value) -> Option<i64> {
    match v.get("raw") {
        Some(Value::Object(o)) => o.get("E").and_then(|x| x.as_i64()),
        Some(Value::String(t)) => serde_json::from_str::<Value>(t)
            .ok()
            .and_then(|x| x.get("E").and_then(|e| e.as_i64())),
        _ => None,
    }
}

/// Hora observada da linha (mesma ordem do replay).
pub fn hora_linha(v: &Value) -> Option<i64> {
    v.get("received_local_ms").and_then(|x| x.as_i64())
        .or_else(|| v.get("em_ms").and_then(|x| x.as_i64()))
        .or_else(|| v.get("recebido_ms").and_then(|x| x.as_i64()))
        .or_else(|| v.get("ate_ms").and_then(|x| x.as_i64()))
}


/// Porta de entrada da sessão: valida a gravação ANTES de exibir cotações.
/// Sessão incompleta/truncada/sem sincronização é bloqueada com motivos.
pub fn validar_sessao(fita: &(impl Linhas + ?Sized), meta: &Value) -> Vec<String> {
    let mut val = Validador::default();
    for i in 0..fita.total() {
        val.ver(&fita.linha(i));
    }
    val.motivos(meta)
}

/// O que [`validar_sessao`] precisa saber da fita, juntado linha a linha:
/// quem já está lendo a fita confere sem passar por ela outra vez.
#[derive(Default)]
pub struct Validador {
    linhas: usize,
    fins: usize,
    ultima_eh_fim: bool,
    hora_fim: Option<i64>,      // do último fim_coleta
    ultimo_evento: Option<i64>, // maior recepção fora do fim_coleta
    snapshots: usize,
    depths: usize,
    trades: usize,
}

impl Validador {
    pub fn ver(&mut self, v: &Value) {
        let tipo = v.get("tipo").and_then(|t| t.as_str());
        let hora = v.get("received_local_ms").and_then(|x| x.as_i64());
        self.linhas += 1;
        self.ultima_eh_fim = tipo == Some("fim_coleta");
        if self.ultima_eh_fim {
            self.fins += 1;
            self.hora_fim = hora;
            return;
        }
        self.ultimo_evento = self.ultimo_evento.max(hora);
        match tipo {
            Some("snapshot") => self.snapshots += 1,
            Some("depth") => self.depths += 1,
            Some("trade") => self.trades += 1,
            _ => {}
        }
    }

    pub fn motivos(&self, meta: &Value) -> Vec<String> {
        let mut motivos = Vec::new();
        if self.linhas == 0 {
            motivos.push("fita vazia: nenhuma linha gravada".into());
            return motivos;
        }
        if self.fins == 0 {
            motivos.push("fita sem fim_coleta: sessão incompleta ou truncada".into());
        } else {
            if self.fins != 1 {
                motivos.push(format!("fim_coleta: {} linhas na fita (contrato: 1)", self.fins));
            }
            if !self.ultima_eh_fim {
                motivos.push("fim_coleta não é terminal: a última linha da fita não é fim_coleta".into());
            }
            // Horário do fim_coleta na fita x metadados x eventos processados:
            // presença, posição e hora coerentes (o fim não pode anteceder evento).
            if let Some(mf) = meta.get("fim_coleta_ms").and_then(|x| x.as_i64()) {
                if let Some(hf) = self.hora_fim {
                    if hf != mf {
                        motivos.push(format!(
                            "fim_coleta da fita (hora {hf}) divergente da meta (fim_coleta_ms={mf})"));
                    }
                } else {
                    motivos.push("fim_coleta da fita sem received_local_ms: hora não conferível".into());
                }
            }
            if let (Some(hf), Some(he)) = (self.hora_fim, self.ultimo_evento) {
                if hf < he {
                    motivos.push(format!(
                        "fim_coleta (hora {hf}) anterior ao último evento da fita ({he})"));
                }
            }
        }
        let snapshots = self.snapshots;
        // pregão passado da ProfitDLL: a fonte só entrega negócios, e a gravação
        // declara isso
        let sem_livro = meta.get("livro").and_then(|x| x.as_str()) == Some("ausente");
        if snapshots == 0 && !sem_livro {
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
        // Contagens brutas: fita x metadados (mensagens pelo contrato
        // depths + trades + snapshots; linhas de auditoria e fim_coleta fora).
        let (d_fit, t_fit) = (self.depths, self.trades);
        for (campo, na_fita) in [("depths", d_fit), ("trades", t_fit), ("snapshots", snapshots)] {
            if let Some(m) = meta.get(campo).and_then(|x| x.as_i64()) {
                if m as usize != na_fita {
                    motivos.push(format!("contagem divergente ({campo}): fita={na_fita} metadados={m}"));
                }
            }
        }
        if let Some(m) = meta.get("mensagens").and_then(|x| x.as_i64()) {
            let contrato = (d_fit + t_fit + snapshots) as i64;
            if m != contrato {
                motivos.push(format!("contagem divergente (mensagens): meta={m} contrato depth+trade+snapshot={contrato}"));
            }
        }
        motivos
    }
}


/// Acumulador de negócios com as regras oficiais: agressor pela marca `m`,
/// unidades exatas, reenvio EQUIVALENTE (preço/qtd/lado normalizados
/// iguais) conta uma vez e mesmo `t` com conteúdo diferente é CONFLITO
/// (bloqueio com motivo e linha). Compartilhado entre a carga do replay e
/// a leitura ao vivo — mesma semântica nos dois caminhos.
#[derive(Default)]
pub struct AcumuladorNegocios {
    // ID de negócio -> (preço, qtd, lado, primeira linha)
    por_id: std::collections::HashMap<i64, (i64, u64, Option<bool>, usize)>,
    sc: u64,
    ss: u64,
    /// r34: passo de preço do ativo (0 = BTCUSDT, 0,01).
    tick: i64,
}

impl AcumuladorNegocios {
    pub fn novo() -> Self { Self::default() }

    /// Acumulador com o passo de preço do ativo da sessão.
    pub fn com_tick(tick_micros: i64) -> Self {
        Self { tick: tick_micros, ..Self::default() }
    }

    /// Saldos acumulados (compra, venda) em satoshis até o último negócio.
    pub fn saldos(&self) -> (u64, u64) { (self.sc, self.ss) }

    /// Processa uma linha da fita; devolve o negócio normalizado quando a
    /// linha é um trade (não-trade devolve None). `linha` é 1-based.
    pub fn acumular(&mut self, v: &Value, linha: usize,
                bloqueios: &mut Vec<String>) -> Option<LinhaNegocio> {
        if v.get("tipo").and_then(|t| t.as_str()) != Some("trade") {
            return None;
        }
        let raw = match v.get("raw") {
            Some(p) if p.is_object() => p.clone(),
            Some(p) if p.is_string() => {
                serde_json::from_str(p.as_str().unwrap_or("")).unwrap_or(Value::Null)
            }
            _ => Value::Null,
        };
        let t = raw.get("t").and_then(|x| x.as_i64());
        let p_str = raw.get("p").and_then(|x| x.as_str()).unwrap_or("");
        let q_str = raw.get("q").and_then(|x| x.as_str()).unwrap_or("");
        let m = match raw.get("m") {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        };
        let tick = if self.tick > 0 { self.tick } else { TICK_MICROS };
        let preco = parse_preco_micros_tick(p_str, tick).filter(|x| *x > 0);
        let qtd = parse_qtd_sats(q_str).filter(|x| *x > 0);
        let recep = v.get("received_local_ms").and_then(|x| x.as_i64());
        if t.is_none() || preco.is_none() || qtd.is_none() || recep.is_none() {
            let mut campos: Vec<&str> = Vec::new();
            if t.is_none() { campos.push("t"); }
            if preco.is_none() { campos.push("p"); }
            if qtd.is_none() { campos.push("q"); }
            if recep.is_none() { campos.push("received_local_ms"); }
            bloqueios.push(format!(
                "linha {}: negócio com campo numérico inválido ou ausente ({})",
                linha, campos.join(", ")));
        }
        // Agressor OFICIAL pela marca `m`: nunca inferido por preço/cor.
        let agressor = match m {
            Some(true) => "sell",
            Some(false) => "buy",
            _ => "unknown",
        };
        let mut duplicata = false;
        if let Some(tid) = t {
            let novo = (preco.unwrap_or(0), qtd.unwrap_or(0), m);
            match self.por_id.get(&tid).copied() {
                Some((op, oq, om, primeira)) => {
                    duplicata = true;
                    if (op, oq, om) != novo {
                        bloqueios.push(format!(
                            "linha {}: negócio t={tid} conflita com linha {primeira}: \
                             preço/quantidade/lado normalizados diferem \
                             (mesmo ID, conteúdo diferente)",
                            linha));
                    }
                }
                None => {
                    self.por_id.insert(tid, (novo.0, novo.1, novo.2, linha));
                }
            }
        }
        if !duplicata {
            match agressor {
                "buy" => self.sc += qtd.unwrap_or(0),
                "sell" => self.ss += qtd.unwrap_or(0),
                _ => {} // desconhecido: entra no volume, fora do saldo
            }
        }
        Some(LinhaNegocio {
            linha: linha as u64,
            t: t.unwrap_or(0),
            preco_micros: preco.unwrap_or(0),
            qtd_sats: qtd.unwrap_or(0),
            agressor,
            e_ms: raw.get("E").and_then(|x| x.as_i64()),
            t_ms: raw.get("T").and_then(|x| x.as_i64()),
            recep_ms: recep.unwrap_or(0),
            saldo_compra_sats: self.sc,
            saldo_venda_sats: self.ss,
            conta: !duplicata,
            compradora: corretora_da_linha(v, "compradora"),
            vendedora: corretora_da_linha(v, "vendedora"),
        })
    }
}


/// r59: código da corretora gravado na linha (só fontes que informam).
fn corretora_da_linha(v: &Value, campo: &str) -> Option<u32> {
    v.get(campo).and_then(|x| x.as_u64()).filter(|x| *x <= u32::MAX as u64).map(|x| x as u32)
}

/// Profundidade do livro reconstruído para a leitura (igual à da mesa).
const PROFUNDIDADE: usize = 12;

/// Onde parar a leitura da fita. Sem corte, lê a fita inteira.
#[derive(Debug, Clone, Copy, Default)]
pub struct Corte {
    /// Para na primeira linha recebida depois desta hora local (epoch ms).
    pub ate_ms: Option<i64>,
    /// Lê no máximo esta quantidade de linhas (mesma contagem dos pontos
    /// do `wt-mesa verificar`).
    pub ate_linha: Option<usize>,
}

/// Leitura de agressão de uma sessão gravada pela mesa, até o `corte` ou
/// até o fim da fita.
///
/// Mesmo caminho da mesa: valida a gravação, reconstrói o livro na ordem
/// das linhas, alimenta o relógio da leitura com o `E` do livro e registra
/// cada negócio uma única vez com o livro do momento. Sessão bloqueada
/// devolve `Err` com os motivos; nada é exibido a partir de dado inválido.
pub fn leitura_agressao_pasta(pasta: &std::path::Path, corte: Corte,
                              max_rajadas: usize) -> Result<Value, String> {
    let (fita, meta) = ler_pasta(pasta)?;
    leitura_agressao_fita(&fita, &meta, corte, max_rajadas)
}

/// Igual a [`leitura_agressao_pasta`], com a fita já em memória.
pub fn leitura_agressao_fita(fita: &(impl Linhas + ?Sized), meta: &Value, corte: Corte,
                             max_rajadas: usize) -> Result<Value, String> {
    let lida = percorrer(fita, meta, corte, None)?;
    let mut out = lida.leitura.json(max_rajadas);
    if let Value::Object(o) = &mut out {
        o.insert("fonte".into(), lida.fonte);
    }
    Ok(out)
}

/// Alertas de fluxo (r30) de uma sessão gravada pela mesa, até o `corte`:
/// os mesmos alertas que a mesa mostra, recalculados da fita com `regras`.
/// Só leitura; alerta não é sinal de entrada.
pub fn alertas_fluxo_pasta(pasta: &std::path::Path, corte: Corte, regras: Regras,
                           max_alertas: usize) -> Result<Value, String> {
    let (fita, meta) = ler_pasta(pasta)?;
    alertas_fluxo_fita(&fita, &meta, corte, regras, max_alertas)
}

/// Igual a [`alertas_fluxo_pasta`], com a fita já em memória.
pub fn alertas_fluxo_fita(fita: &(impl Linhas + ?Sized), meta: &Value, corte: Corte, regras: Regras,
                          max_alertas: usize) -> Result<Value, String> {
    let lida = percorrer(fita, meta, corte, Some(regras))?;
    let mut out = lida.alertas.map(|a| a.json(max_alertas)).unwrap_or(Value::Null);
    if let Value::Object(o) = &mut out {
        o.insert("fonte".into(), lida.fonte);
        if let Some((estado, confirmada, rotulo)) = lida.leitura.tendencia() {
            o.insert("tendencia_no_fim".into(),
                     json!({ "estado": estado, "confirmada": confirmada, "rotulo": rotulo }));
        }
    }
    Ok(out)
}

/// r57: indicadores de fluxo (Força de Agressão, saldo acumulado por tipo
/// de volume, médias) de uma sessão gravada pela mesa, até o `corte`.
/// Mesma validação da leitura: sessão bloqueada devolve `Err`. Sem
/// `fuso_ms` explícito, usa o do mercado (B3: -3 h; Binance: UTC).
pub fn indicadores_fluxo_pasta(pasta: &std::path::Path, corte: Corte,
                               op: crate::indicadores_fluxo::OpcoesIndicadores,
                               fuso_explicito: bool) -> Result<Value, String> {
    let (fita, meta) = ler_pasta(pasta)?;
    indicadores_fluxo_fita(&fita, &meta, corte, op, fuso_explicito)
}

/// r59: negócios dentro do corte, com a fita inteira validada (como a
/// leitura). Devolve também o ativo, as linhas lidas e a última hora.
pub fn negocios_no_corte(fita: &(impl Linhas + ?Sized), meta: &Value, corte: Corte)
                         -> Result<(Vec<LinhaNegocio>, Ativo, u64, Option<i64>), String> {
    let mut bloqueios = validar_sessao(fita, meta);
    let ativo = Ativo::da_meta(meta).map_err(|e| format!("sessão bloqueada: {e}"))?;
    let mut acc = AcumuladorNegocios::com_tick(ativo.tick_micros);
    let mut negocios = Vec::new();
    let mut linhas = 0u64;
    let mut ultima_hora: Option<i64> = None;
    let mut parado = false;
    for n in 0..fita.total() {
        let v = &*fita.linha(n);
        // acumula a fita inteira para validar (como a leitura), mas só
        // guarda os negócios dentro do corte
        let neg = acc.acumular(v, n + 1, &mut bloqueios);
        if parado || corte.ate_linha.is_some_and(|max| n >= max) {
            parado = true;
            continue;
        }
        let hora = hora_linha(v);
        if let (Some(lim), Some(h)) = (corte.ate_ms, hora) {
            if h > lim {
                parado = true;
                continue;
            }
        }
        if hora.is_some() {
            ultima_hora = hora;
        }
        linhas += 1;
        if let Some(x) = neg {
            negocios.push(x);
        }
    }
    if !bloqueios.is_empty() {
        return Err(format!("sessão bloqueada: {}", bloqueios.join("; ")));
    }
    Ok((negocios, ativo, linhas, ultima_hora))
}

/// r59: uma aba da fita (Ordem Original, Compradores, Vendedores, Saldo,
/// Evolução) de uma sessão gravada, até o corte.
pub fn fita_abas_pasta(pasta: &std::path::Path, corte: Corte, aba: &str,
                       filtro: &crate::fita_abas::FiltroAbas, max: usize, passo_ms: i64) -> Result<Value, String> {
    let (fita, meta) = ler_pasta(pasta)?;
    let (negocios, ativo, linhas, ultima_hora) = negocios_no_corte(&fita, &meta, corte)?;
    let agora = ultima_hora.unwrap_or(0);
    let faixas = crate::fita_abas::Faixas::padrao(&ativo.mercado, &ativo.cotacao);
    let mut out = crate::fita_abas::aba_json(&negocios, aba, filtro, agora, &faixas, max, passo_ms)?;
    out["fonte"] = json!({
        "simbolo": ativo.simbolo,
        "origem": meta.get("fonte_dados").and_then(|x| x.as_str()).unwrap_or("origem não registrada"),
        "linhas_lidas": linhas,
        "linhas_na_fita": fita.total(),
        "ate_recepcao_ms": ultima_hora,
    });
    Ok(out)
}

/// Igual a [`indicadores_fluxo_pasta`], com a fita já em memória.
pub fn indicadores_fluxo_fita(fita: &(impl Linhas + ?Sized), meta: &Value, corte: Corte,
                              mut op: crate::indicadores_fluxo::OpcoesIndicadores,
                              fuso_explicito: bool) -> Result<Value, String> {
    let (negocios, ativo, linhas, ultima_hora) = negocios_no_corte(fita, meta, corte)?;
    if !fuso_explicito {
        op.fuso_ms = if ativo.eh_b3() { -3 * 3_600_000 } else { 0 };
    }
    let velas = crate::indicadores_fluxo::velas_da_fita(&negocios, op.periodo_ms);
    let mut out = crate::indicadores_fluxo::indicadores_json(&velas, &op);
    if let Value::Object(o) = &mut out {
        o.insert("fonte".into(), json!({
            "simbolo": meta.get("simbolo").and_then(|x| x.as_str()).unwrap_or("?"),
            "origem": meta.get("fonte_dados").and_then(|x| x.as_str())
                .unwrap_or("origem não registrada"),
            "linhas_lidas": linhas,
            "linhas_na_fita": fita.total(),
            "ate_recepcao_ms": ultima_hora,
            "fuso_ms": op.fuso_ms,
        }));
    }
    Ok(out)
}

fn ler_pasta(pasta: &std::path::Path) -> Result<(Fita, Value), String> {
    let arq_fita = pasta.join("fita-raw.jsonl");
    let arq_meta = pasta.join("captura.json");
    let fita = Fita::ler(&arq_fita, |_| {})
        .map_err(|e| format!("fita não encontrada ou ilegível ({}): {e}", arq_fita.display()))?;
    let meta: Value = std::fs::read_to_string(&arq_meta).ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    Ok((fita, meta))
}

struct Lida {
    leitura: LeituraSessao,
    alertas: Option<Alertas>,
    fonte: Value,
}

/// Percorre a fita com as regras da mesa: valida a gravação, reconstrói o
/// livro na ordem das linhas, alimenta o relógio da leitura com o `E` do
/// livro e registra cada negócio uma única vez com o livro do momento. Com
/// `regras`, avalia os alertas depois de cada negócio, como a mesa faz.
fn percorrer(fita: &(impl Linhas + ?Sized), meta: &Value, corte: Corte,
             regras: Option<Regras>) -> Result<Lida, String> {
    let mut bloqueios = validar_sessao(fita, meta);
    let ativo = Ativo::da_meta(meta).map_err(|e| format!("sessão bloqueada: {e}"))?;
    let mut acc = AcumuladorNegocios::com_tick(ativo.tick_micros);
    let negocios: Vec<Option<LinhaNegocio>> = (0..fita.total())
        .map(|n| acc.acumular(&fita.linha(n), n + 1, &mut bloqueios))
        .collect();
    if !bloqueios.is_empty() {
        return Err(format!("sessão bloqueada: {}", bloqueios.join("; ")));
    }
    let preco_ref = negocios.iter().flatten().map(|n| n.preco_micros).next().unwrap_or(0);
    let mut leitura = ativo.leitura("mesa", preco_ref);
    let mut replay = ReplaySessao::novo(usize::MAX, PROFUNDIDADE).com_ativo(ativo);
    let mut alertas = regras.map(Alertas::novo);
    let mut linhas = 0u64;
    let mut ultima_hora: Option<i64> = None;
    for n in 0..fita.total() {
        if corte.ate_linha.is_some_and(|max| n >= max) {
            break;
        }
        let v = &*fita.linha(n);
        let hora = hora_linha(v);
        if let (Some(lim), Some(h)) = (corte.ate_ms, hora) {
            if h > lim {
                break;
            }
        }
        if hora.is_some() {
            ultima_hora = hora;
        }
        linhas += 1;
        let tipo = v.get("tipo").and_then(|t| t.as_str()).unwrap_or("");
        replay.alimentar(v, (n + 1) as u64);
        if matches!(tipo, "snapshot" | "depth") {
            if let Some(e) = raw_e(v) {
                leitura.relogio(e);
            }
        }
        if let Some(neg) = &negocios[n] {
            if neg.conta {
                let ns = neg.para_sessao();
                leitura.registrar(&ns, Some(&replay.livro));
                if let Some(a) = alertas.as_mut() {
                    a.avaliar(&leitura, ns.recep_ms);
                }
            }
        }
    }
    let fonte = json!({
        "simbolo": meta.get("simbolo").and_then(|x| x.as_str()).unwrap_or("?"),
        "origem": meta.get("fonte_dados").and_then(|x| x.as_str())
            .unwrap_or("origem não registrada"),
        "linhas_lidas": linhas,
        "linhas_na_fita": fita.total(),
        "ate_recepcao_ms": ultima_hora,
    });
    Ok(Lida { leitura, alertas, fonte })
}

impl LinhaNegocio {
    /// Negócio no formato da leitura de agressão.
    pub fn para_sessao(&self) -> NegocioSessao {
        NegocioSessao {
            t: self.t,
            preco_micros: self.preco_micros,
            qtd_sats: self.qtd_sats,
            agressor: self.agressor,
            hora_negocio_ms: self.t_ms,
            e_ms: self.e_ms,
            recep_ms: self.recep_ms,
        }
    }
}

#[cfg(test)]
mod testes_alertas {
    use super::*;

    fn snap(hora: i64, id: u64) -> Value {
        json!({"tipo": "snapshot", "received_local_ms": hora, "last_update_id": id,
               "bids": [["89999.99", "50.0"]], "asks": [["90000.00", "50.0"]]})
    }

    fn trade(t: i64, hora: i64, p: &str, q: &str, m: bool) -> Value {
        json!({"tipo": "trade", "received_local_ms": hora,
               "raw": {"e": "trade", "E": hora, "t": t, "p": p, "q": q, "T": hora, "m": m}})
    }

    fn meta(f: &[Value]) -> Value {
        let conta = |t: &str| f.iter().filter(|v| v["tipo"] == t).count();
        let horas: Vec<i64> = f.iter().filter_map(hora_linha).collect();
        let (ini, fim) = (*horas.iter().min().unwrap(), *horas.iter().max().unwrap());
        json!({"inicio_ms": ini, "fim_coleta_ms": fim, "duracao_ms": fim - ini,
               "mensagens": conta("depth") + conta("trade") + conta("snapshot"),
               "depths": conta("depth"), "trades": conta("trade"), "snapshots": conta("snapshot")})
    }

    /// Negócios pequenos, uma compra grande de 1,5 BTC e mais negócios
    /// pequenos até a rajada resolver. Devolve a fita e a linha da grande.
    fn fita() -> (Vec<Value>, usize, i64) {
        let mut f = vec![snap(1_000_000, 1)];
        let (mut t, mut h) = (1i64, 1_000_000i64);
        for i in 0..300 {
            h += 50;
            let (p, m) = if i % 2 == 0 { ("90000.00", false) } else { ("89999.99", true) };
            f.push(trade(t, h, p, "0.00001000", m));
            t += 1;
        }
        h += 50;
        let (linha, hora) = (f.len(), h);
        f.push(trade(t, h, "90000.00", "1.50000000", false));
        t += 1;
        for _ in 0..200 {
            h += 50;
            f.push(trade(t, h, "89999.99", "0.00001000", true));
            t += 1;
        }
        f.push(json!({"tipo": "fim_coleta", "received_local_ms": h + 1000}));
        (f, linha, hora)
    }

    #[test]
    fn rajada_grande_vira_um_alerta_depois_de_resolver() {
        let (f, _, hora) = fita();
        let r = alertas_fluxo_fita(&f, &meta(&f), Corte::default(), Regras::default(), 50).unwrap();
        let grandes: Vec<&Value> = r["lista"].as_array().unwrap().iter()
            .filter(|a| a["tipo"] != "tendencia").collect();
        assert_eq!(grandes.len(), 1, "{r}");
        let a = grandes[0];
        assert_eq!(a["lado"], "compra");
        assert_eq!(a["quantidade_sats"], 150_000_000);
        assert!(a["recep_ms"].as_i64().unwrap() > hora, "{a}");
        assert!(r["aviso"].as_str().unwrap().contains("não sinal de entrada"));
        assert_eq!(r["fonte"]["linhas_lidas"], f.len() as u64);
    }

    #[test]
    fn indicadores_da_fita_somam_o_saldo_e_respeitam_o_corte() {
        use crate::indicadores_fluxo::{Acumulo, OpcoesIndicadores, TipoVolume};
        let (f, linha, _) = fita();
        let op = OpcoesIndicadores { periodo_ms: 60_000, tipo: TipoVolume::Quantidade,
            acumulo: Acumulo::Automatico, media: None, fuso_ms: 999, max_velas: 10 };
        let r = indicadores_fluxo_fita(&f, &meta(&f), Corte::default(), op, false).unwrap();
        let v = r["velas"].as_array().unwrap();
        assert_eq!(r["fonte"]["fuso_ms"], 0, "Binance usa UTC sem fuso explícito");
        assert_eq!(v.last().unwrap()["saldo_acumulado"], (150_000_000i64 - 200 * 1000).to_string(), "{r}");
        let negocios: u64 = v.iter().map(|x| x["negocios"].as_u64().unwrap()).sum();
        assert_eq!(negocios, 501);
        // corte antes da compra grande: ela não aparece
        let c = Corte { ate_linha: Some(linha), ..Default::default() };
        let r = indicadores_fluxo_fita(&f, &meta(&f), c, op, true).unwrap();
        assert_eq!(r["fonte"]["fuso_ms"], 999);
        assert_eq!(r["velas"].as_array().unwrap().last().unwrap()["saldo_acumulado"], "0", "{r}");
        assert!(indicadores_fluxo_fita(&[] as &[Value], &Value::Null, Corte::default(), op, false).is_err());
    }

    #[test]
    fn abas_da_fita_pela_gravacao() {
        use crate::fita_abas::{aba_json, Faixas, FiltroAbas};
        let (f, linha, _) = fita();
        let (negs, ativo, _, ultima) = negocios_no_corte(&f, &meta(&f), Corte::default()).unwrap();
        assert!(negs.iter().all(|n| n.compradora.is_none() && n.vendedora.is_none()), "Binance não traz corretora");
        let fx = Faixas::padrao(&ativo.mercado, &ativo.cotacao);
        let r = aba_json(&negs, "ordem_original", &FiltroAbas { lado: Some("buy"), ..Default::default() },
                         ultima.unwrap(), &fx, 5, 60_000).unwrap();
        let g = r["linhas"].as_array().unwrap();
        assert_eq!(g.last().unwrap()["qtd_sats"], 150_000_000);
        let s = aba_json(&negs, "saldo", &FiltroAbas::default(), ultima.unwrap(), &fx, 10, 60_000).unwrap();
        assert_eq!(s["agrupado"]["por"], "faixa");
        // a compra grande (135 mil USDT) cai na última faixa
        assert_eq!(s["linhas"].as_array().unwrap().last().unwrap()["saldo_sats"], 150_000_000);
        // corte antes da grande
        let (negs2, ..) = negocios_no_corte(&f, &meta(&f), Corte { ate_linha: Some(linha), ..Default::default() }).unwrap();
        assert_eq!(negs2.len(), 300);
        // corretoras gravadas na linha (formato da B3 pela ProfitDLL)
        let mut acc = AcumuladorNegocios::novo();
        let mut v = trade(9, 5, "90000.00", "1.00000000", false);
        v["compradora"] = json!(3); v["vendedora"] = json!(72);
        let n = acc.acumular(&v, 1, &mut Vec::new()).unwrap();
        assert_eq!((n.compradora, n.vendedora), (Some(3), Some(72)));
    }

    #[test]
    fn corte_nao_ve_o_futuro_e_regras_desligadas_calam() {
        let (f, linha, _) = fita();
        let c = Corte { ate_linha: Some(linha), ..Default::default() };
        let r = alertas_fluxo_fita(&f, &meta(&f), c, Regras::default(), 50).unwrap();
        assert!(r["lista"].as_array().unwrap().iter().all(|a| a["tipo"] == "tendencia"), "{r}");
        let mudo = Regras { iniciativa_grande: false, absorcao_grande: false, absorcao_parede: false,
                            varredura_grande: false, tendencia: false, intervalo_ms: 10_000 };
        let r = alertas_fluxo_fita(&f, &meta(&f), Corte::default(), mudo, 50).unwrap();
        assert_eq!(r["total"], 0, "{r}");
        assert!(alertas_fluxo_fita(&[] as &[Value], &Value::Null, Corte::default(), Regras::default(), 5).is_err());
    }

    #[test]
    fn outro_ativo_le_com_o_passo_gravado() {
        // DOGEUSDT, passo 0,00001: a mesma rajada grande em outro ativo
        let (f0, _, _) = fita();
        let f: Vec<Value> = f0.iter().map(|v| {
            let mut v = v.clone();
            if v["tipo"] == "snapshot" {
                v["bids"] = json!([["0.12344", "100000.0"]]);
                v["asks"] = json!([["0.12345", "100000.0"]]);
            }
            if v["tipo"] == "trade" {
                let p = if v["raw"]["p"] == "90000.00" { "0.12345" } else { "0.12344" };
                v["raw"]["p"] = json!(p);
            }
            v
        }).collect();
        let mut m = meta(&f);
        // sem símbolo é BTCUSDT: preços fora da grade de 0,01 bloqueiam
        assert!(alertas_fluxo_fita(&f, &m, Corte::default(), Regras::default(), 50).is_err());
        m["simbolo"] = json!("DOGEUSDT");
        let e = alertas_fluxo_fita(&f, &m, Corte::default(), Regras::default(), 50).unwrap_err();
        assert!(e.contains("passo de preço"), "{e}");
        m["tick"] = json!("0.00001000");
        let r = alertas_fluxo_fita(&f, &m, Corte::default(), Regras::default(), 50).unwrap();
        let grandes: Vec<&Value> = r["lista"].as_array().unwrap().iter()
            .filter(|a| a["tipo"] != "tendencia").collect();
        assert_eq!(grandes.len(), 1, "{r}");
        assert_eq!(grandes[0]["lado"], "compra");
        assert_eq!(r["fonte"]["simbolo"], "DOGEUSDT");
    }
}
