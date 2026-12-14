//! replay_livro — procedimento oficial do provedor sobre a fita do livro de
//! ofertas, em biblioteca (fonte única).
//!
//! Extraído do binário `wt_livro` na rodada do PIT sobre 0f770f5 para que
//! replay, mesa de replay e futura leitura ao vivo usem literalmente o MESMO
//! caminho de código (critério técnico do AGENTS.md: "usar a mesma lógica no
//! replay e na leitura ao vivo"). O estado do livro vem de
//! `connectors::binance_livro` (motor real); aqui fica a orquestração:
//! retenção por ciclo, ponte oficial tudo-ou-nada, idade unificada e
//! contadores de auditoria.
//!
//! Linhas possíveis da fita: `snapshot` (REST, com solicitado_ms/recebido_ms),
//! `depth`, `trade`, `decisao`, `periodo_invalido`, `ignorado` e `fim_coleta`.
//!
//! Determinismo: mesma fita -> mesmos quadros, sempre. O relógio do replay é
//! a recepção local registrada na própria linha (received_local_ms/em_ms/
//! recebido_ms/ate_ms); a referência de idade no fim é `fim_coleta_ms` da fita.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::ativo::Ativo;

use crate::connectors::binance_livro::{
    parse_preco_micros_tick, parse_qtd_sats, Acao, DiffDepth, Livro, SnapshotLivro,
};

/// Acima deste silêncio de profundidade, o estado exibido vira "defasado"
/// (mesmo com negócios continuando).
pub const LIMIAR_DEFASADO_MS: i64 = 5000;

/// Payload de um diff já validado atomicamente.
pub fn payload_obj(v: &Value) -> Value {
    match v.get("raw") {
        Some(p) if p.is_object() => p.clone(),
        Some(p) if p.is_string() => {
            serde_json::from_str::<Value>(p.as_str().unwrap_or("")).unwrap_or(Value::Null)
        }
        _ => Value::Null,
    }
}

/// Validação atômica de níveis: OU o evento inteiro é aceito OU nenhum
/// nível é aplicado (livro parcial nunca é aplicado como válido).
fn parse_lado_atomico(arr_opt: Option<&Vec<Value>>, tick: i64) -> Option<Vec<(i64, u64)>> {
    let arr = arr_opt?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let p = item.get(0).and_then(|x| x.as_str())?;
        let q = item.get(1).and_then(|x| x.as_str())?;
        out.push((parse_preco_micros_tick(p, tick)?, parse_qtd_sats(q)?));
    }
    Some(out)
}

/// Resultado da ponte oficial de um ciclo de sincronização.
#[derive(Debug, Clone)]
pub struct Ponte {
    pub status: &'static str, // "ok" | "sem_eventos" | "falha"
    pub retidos: usize,
    pub superados: usize,
    pub aplicados: usize,
    pub motivo: Option<&'static str>,
    /// Primeiro evento APLICADO: (U, u, E, linha da fita). A linha é a da
    /// aplicação, não a do snapshot (origem): origem e aplicação separadas.
    pub primeiro: Option<(u64, u64, i64, u64)>,
    /// Linha da fita do snapshot (origem do estado do livro).
    pub snapshot_linha: u64,
}

/// Ponte oficial (passos 3-5 do procedimento do provedor) sobre o buffer
/// retido do ciclo atual. Tudo ou nada: sem continuidade provada, nada é
/// aplicado como válido.
fn bridging(livro: &mut Livro, hold: &mut Vec<Value>,
            luid: u64, snapshot_linha: u64, ponte: &mut Ponte,
            ultima_depth_valida_recepcao: &mut Option<i64>, ativo: &Ativo) {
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
    let remanescentes: Vec<Value> = hold.iter().cloned()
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
        match diff_de(&v["raw_payload"], recebido, ativo) {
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

fn diff_de(payload: &Value, recebido_ms: i64, ativo: &Ativo) -> Option<DiffDepth> {
    if payload.get("e").and_then(|x| x.as_str()) != Some("depthUpdate") {
        return None;
    }
    if payload.get("s").and_then(|x| x.as_str()) != Some(ativo.simbolo.as_str()) {
        return None; // símbolo validado
    }
    let U = payload.get("U").and_then(|x| x.as_u64())?;
    let u = payload.get("u").and_then(|x| x.as_u64())?;
    if U > u {
        return None; // intervalo inválido
    }
    let bids = parse_lado_atomico(payload.get("b").and_then(|x| x.as_array()), ativo.tick_micros)?;
    let asks = parse_lado_atomico(payload.get("a").and_then(|x| x.as_array()), ativo.tick_micros)?;
    let E = payload.get("E").and_then(|x| x.as_i64()).unwrap_or(recebido_ms);
    Some(DiffDepth { event_ms: E, first_update_id: U, last_update_id: u, bids, asks })
}

fn snapshot_de(v: &Value, tick: i64) -> Option<SnapshotLivro> {
    let luid = v.get("last_update_id").and_then(|x| x.as_u64())?;
    let bids = parse_lado_atomico(v.get("bids").and_then(|x| x.as_array()), tick)?;
    let asks = parse_lado_atomico(v.get("asks").and_then(|x| x.as_array()), tick)?;
    Some(SnapshotLivro { last_update_id: luid, bids, asks })
}

/// Preço em milionésimos de USDT com 2 casas (tick 0,01), sem ponto
/// flutuante; largura 12 para alinhamento de terminal.
pub fn formatar_preco(micros: i64) -> String {
    let inteiro = micros.div_euclid(1_000_000);
    let resto = micros.rem_euclid(1_000_000);
    format!("{:>12}.{:02}", inteiro, resto / 10_000)
}

/// Estado exibido no terminal/quadros/relatório/mesa: estado do livro +
/// defasagem por silêncio de profundidade (mostrada mesmo com negócios
/// chegando e sem evento no fim) + livro cruzado nunca sai como válido.
/// Fonte única para todos os formatos.
pub fn estado_exibido(livro: &Livro, idade_recepcao: Option<i64>,
                      ultimos_negocios: Option<i64>) -> String {
    let base = match livro.estado() {
        crate::connectors::binance_livro::EstadoLivro::Valido => "valido".to_string(),
        crate::connectors::binance_livro::EstadoLivro::Defasado { motivo } =>
            format!("defasado ({motivo})"),
        crate::connectors::binance_livro::EstadoLivro::Ressincronizando { motivo } =>
            format!("ressincronizando ({motivo})"),
    };
    if matches!(livro.estado(), crate::connectors::binance_livro::EstadoLivro::Valido) {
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
    if matches!(livro.estado(), crate::connectors::binance_livro::EstadoLivro::Valido)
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

/// Sessão de replay: estado completo da orquestração sobre a fita.
///
/// Uso típico (replay do binário):
/// ```text
/// let mut s = ReplaySessao::novo(quadros_every, profundidade);
/// for (n, linha) in fita { if let Some(q) = s.alimentar(&linha, n) { emitir(q) } }
/// let (quadro_final, relatorio) = s.finalizar(processamento);
/// ```
/// Uso da mesa: `quadros_every` grande (não emite automático) e `quadro()`
/// sob demanda a cada estado processado.
pub struct ReplaySessao {
    pub livro: Livro,
    hold: Vec<Value>,
    em_ciclo: bool,
    pub snapshots_vistos: u64,
    pub ponte_inicial: Option<Ponte>,
    pub pontes_falha: u64,
    pub quadro_n: u64,
    desde_ultimo_quadro: u64,
    quadros_every: u64,
    profundidade: usize,
    pub linhas: u64,
    pub depths_vistos: u64,
    pub trades_vistos: u64,
    pub linhas_invalidas: u64,
    pub eventos_invalidos: u64,
    pub eventos_ignorados: u64,
    pub periodos_invalidos: u64,
    pub decisoes: BTreeMap<String, u64>,
    invalidas_exemplo: Vec<String>,
    pub fim_coleta_ms: Option<i64>,
    pub agora_ms: Option<i64>,
    pub fase: String,
    pub ultima_depth_valida_recepcao: Option<i64>,
    pub ultima_trade_recepcao: Option<i64>,
    pub ultimo_E_visto: Option<i64>,
    /// r34: ativo da sessão (símbolo validado nas atualizações e passo de
    /// preço da grade). Padrão BTCUSDT.
    pub ativo: Ativo,
}

impl ReplaySessao {
    pub fn novo(quadros_every: usize, profundidade: usize) -> Self {
        ReplaySessao {
            livro: Livro::novo(),
            hold: Vec::new(),
            em_ciclo: false,
            snapshots_vistos: 0,
            ponte_inicial: None,
            pontes_falha: 0,
            quadro_n: 0,
            desde_ultimo_quadro: 0,
            quadros_every: quadros_every as u64,
            profundidade: profundidade.max(1),
            linhas: 0,
            depths_vistos: 0,
            trades_vistos: 0,
            linhas_invalidas: 0,
            eventos_invalidos: 0,
            eventos_ignorados: 0,
            periodos_invalidos: 0,
            decisoes: BTreeMap::new(),
            invalidas_exemplo: Vec::new(),
            fim_coleta_ms: None,
            agora_ms: None,
            fase: "conectando".to_string(),
            ultima_depth_valida_recepcao: None,
            ultima_trade_recepcao: None,
            ultimo_E_visto: None,
            ativo: Ativo::btcusdt(),
        }
    }

    /// Mesma sessão para outro ativo (antes de alimentar).
    pub fn com_ativo(mut self, ativo: Ativo) -> Self {
        self.ativo = ativo;
        self
    }

    /// Relógio do replay: hora observada da linha atual.
    fn hora_linha(v: &Value) -> Option<i64> {
        v.get("received_local_ms").and_then(|x| x.as_i64())
            .or_else(|| v.get("em_ms").and_then(|x| x.as_i64()))
            .or_else(|| v.get("recebido_ms").and_then(|x| x.as_i64()))
            .or_else(|| v.get("ate_ms").and_then(|x| x.as_i64()))
    }

    /// Referência de idade: fim da coleta quando existe, senão a última hora
    /// observada no replay.
    pub fn referencia(&self) -> Option<i64> {
        self.fim_coleta_ms.or(self.agora_ms)
    }

    pub fn idade_recepcao(&self) -> Option<i64> {
        self.referencia()
            .zip(self.ultima_depth_valida_recepcao)
            .map(|(r, d)| (r - d).max(0))
    }

    pub fn ultimos_negocios(&self) -> Option<i64> {
        self.referencia()
            .zip(self.ultima_trade_recepcao)
            .map(|(r, t)| (r - t).max(0))
    }

    pub fn idade_bolsa(&self) -> Option<i64> {
        self.ultimo_E_visto.zip(self.livro.ultimo_evento_ms())
            .map(|(e, u)| (e - u).max(0))
    }

    pub fn idade_fonte(&self) -> &'static str {
        if self.referencia().is_none() || self.ultima_depth_valida_recepcao.is_none() {
            "sem_evidencia"
        } else if self.fim_coleta_ms.is_some() {
            "fim_coleta"
        } else {
            "recepcao_quadro"
        }
    }

    pub fn estado_exibido(&self) -> String {
        estado_exibido(&self.livro, self.idade_recepcao(), self.ultimos_negocios())
    }

    /// Alimenta UMA linha da fita (n = número da linha, 1-based). Retorna
    /// `Some(quadro)` quando a política de quadros (`quadros_every`) manda
    /// emitir quadro após esta linha.
    pub fn alimentar(&mut self, v: &Value, n: u64) -> Option<Value> {
        self.linhas += 1;
        if let Some(f) = v.get("fase").and_then(|x| x.as_str()) {
            self.fase = f.to_string();
        }
        if let Some(a) = Self::hora_linha(v) {
            self.agora_ms = Some(a);
        }
        let tipo = v.get("tipo").and_then(|t| t.as_str()).unwrap_or("");
        match tipo {
            "snapshot" => {
                match snapshot_de(v, self.ativo.tick_micros) {
                    None => self.linhas_invalidas += 1, // snapshot inválido não define livro
                    Some(snap) => {
                        let recebido = v.get("recebido_ms").and_then(|x| x.as_i64())
                            .or_else(|| v.get("received_local_ms").and_then(|x| x.as_i64()))
                            .unwrap_or(0);
                        self.livro.definir_snapshot(recebido, &snap);
                        self.snapshots_vistos += 1;
                        let mut ponte = Ponte { status: "sem_eventos", retidos: 0,
                                                superados: 0, aplicados: 0, motivo: None,
                                                primeiro: None, snapshot_linha: n };
                        let antes = self.livro.resincronizacoes;
                        bridging(&mut self.livro, &mut self.hold, snap.last_update_id,
                                 n, &mut ponte, &mut self.ultima_depth_valida_recepcao,
                                 &self.ativo);
                        let falhou = ponte.status == "falha"
                            || self.livro.resincronizacoes > antes;
                        if self.snapshots_vistos == 1 {
                            self.ponte_inicial = Some(ponte);
                        }
                        if falhou {
                            self.pontes_falha += 1;
                        }
                        self.em_ciclo = false; // ciclo concluído (sucesso ou falha)
                    }
                }
            }
            "depth" => {
                self.depths_vistos += 1;
                let payload = payload_obj(v);
                let recebido = v.get("received_local_ms").and_then(|x| x.as_i64()).unwrap_or(0);
                if let Some(E) = payload.get("E").and_then(|x| x.as_i64()) {
                    self.ultimo_E_visto = Some(E);
                }
                if self.em_ciclo || self.snapshots_vistos == 0 {
                    // Ciclo de sincronização aberto (ou antes do 1º snapshot):
                    // retido para a ponte oficial, NÃO aplicado ao livro velho.
                    let U = payload.get("U").and_then(|x| x.as_u64()).unwrap_or(0);
                    let u = payload.get("u").and_then(|x| x.as_u64()).unwrap_or(0);
                    self.hold.push(json!({
                        "raw_payload": payload, "raw_U": U, "raw_u": u,
                        "received_local_ms": recebido, "linha": n,
                    }));
                } else {
                    match diff_de(&payload, recebido, &self.ativo) {
                        None => self.eventos_invalidos += 1, // quarentena inteira do evento
                        Some(diff) => {
                            match self.livro.aplicar_diff(&diff) {
                                Acao::Aplicado => {
                                    self.desde_ultimo_quadro += 1;
                                    // idade de profundidade: só diff APLICADO renova
                                    self.ultima_depth_valida_recepcao = Some(recebido);
                                }
                                Acao::Ressincronizar { motivo } => {
                                    if self.invalidas_exemplo.len() < 5 {
                                        self.invalidas_exemplo.push(format!("linha {n}: {motivo}"));
                                    }
                                }
                                Acao::IgnoradoAntigo => {}
                            }
                        }
                    }
                }
            }
            "trade" => {
                self.trades_vistos += 1;
                self.livro.trades_vistos += 1; // negócio nunca toca o livro
                let recebido = v.get("received_local_ms").and_then(|x| x.as_i64()).unwrap_or(0);
                self.ultima_trade_recepcao = Some(recebido);
                let payload = payload_obj(v);
                if let Some(E) = payload.get("E").and_then(|x| x.as_i64()) {
                    self.ultimo_E_visto = Some(E);
                }
            }
            "decisao" => {
                let nome = v.get("decisao").and_then(|x| x.as_str()).unwrap_or("?").to_string();
                let em_ciclo_novo = nome == "snapshot_solicitado";
                let estouro = nome == "buffer_cheio";
                let perda_ou_queda = nome == "gap_detectado" || nome == "queda_de_conexao";
                let motivo_perda = format!("{nome}: livro descartado imediatamente");
                *self.decisoes.entry(nome).or_insert(0) += 1;
                if em_ciclo_novo {
                    // Novo ciclo de sincronização: eventos passam a ser retidos
                    // para a ponte (retenção e invalidação em CADA ciclo).
                    // Abertura de ciclo invalida o livro velho e limpa a
                    // referência antiga IMEDIATAMENTE (não espera o snapshot).
                    self.em_ciclo = true;
                    self.hold.clear();
                    if self.livro.ultimo_update_id().is_some() {
                        self.livro.invalidar("ciclo_novo: livro velho descartado na abertura do ciclo");
                    }
                    self.ultima_depth_valida_recepcao = None;
                } else if estouro {
                    // Estouro reinicia o procedimento: eventos retidos foram
                    // perdidos -> livro velho descartado imediatamente.
                    self.hold.clear();
                    if self.livro.ultimo_update_id().is_some() {
                        self.livro.invalidar("buffer_cheio: eventos retidos perdidos");
                    }
                    self.ultima_depth_valida_recepcao = None;
                } else if perda_ou_queda {
                    // Perda ou queda: invalidação imediata (não espera o
                    // snapshot novo para desligar o livro velho).
                    if self.livro.ultimo_update_id().is_some() {
                        self.livro.invalidar(&motivo_perda);
                    }
                    self.ultima_depth_valida_recepcao = None;
                }
            }
            "periodo_invalido" => self.periodos_invalidos += 1,
            "ignorado" => self.eventos_ignorados += 1,
            "fim_coleta" => {
                self.fim_coleta_ms = v.get("received_local_ms").and_then(|x| x.as_i64());
            }
            _ => {
                self.linhas_invalidas += 1;
                if self.invalidas_exemplo.len() < 5 {
                    self.invalidas_exemplo.push(format!("linha {n}: tipo desconhecido {tipo:?}"));
                }
            }
        }
        if self.desde_ultimo_quadro >= self.quadros_every {
            self.desde_ultimo_quadro = 0;
            let q = self.quadro(self.quadro_n, n);
            self.quadro_n += 1;
            return Some(q);
        }
        None
    }

    /// Quadro do estado atual (mesmo formato dos quadros do replay).
    pub fn quadro(&self, quadro_n: u64, linha: u64) -> Value {
        let (bids, asks) = self.livro.profundidade(self.profundidade);
        let (nb, tb, na, ta) = self.livro.totais();
        json!({
            "tipo": "quadro",
            "quadro": quadro_n,
            "linha": linha,
            "as_of_ms": self.livro.ultimo_evento_ms(),
            "fase": self.fase,
            "estado": self.livro.estado(),
            "estado_exibido": self.estado_exibido(),
            "ultimo_update_id": self.livro.ultimo_update_id(),
            "melhor_compra": self.livro.melhor_compra(),
            "melhor_venda": self.livro.melhor_venda(),
            "spread_micros": self.livro.spread_micros(),
            "bids": bids,
            "asks": asks,
            "profundidade": {"compra_niveis": nb, "compra_sats": tb,
                             "venda_niveis": na, "venda_sats": ta},
            "idade_recepcao_ms": self.idade_recepcao(),
            "idade_fonte": self.idade_fonte(),
            "ultimos_negocios_ms": self.ultimos_negocios(),
            "idade_bolsa_ms": self.idade_bolsa(),
        })
    }

    /// Relatório final da sessão. `processamento` é medido pelo chamador
    /// (tempo real da execução, não parte do procedimento). Retorna
    /// (quadro final, relatório): o quadro final usa `quadro_n + 1` e a
    /// última linha da fita, como no replay original.
    pub fn finalizar(&mut self, processamento: Value) -> (Value, Value) {
        let quadro_final = self.quadro(self.quadro_n, self.linhas);
        self.quadro_n += 1;
        let sem_snapshot_ao_fim =
            !matches!(self.livro.estado(),
                      crate::connectors::binance_livro::EstadoLivro::Valido);
        let (nb, tb, na, ta) = self.livro.totais();
        let relatorio = json!({
            "tipo": "relatorio",
            "linhas": self.linhas,
            "snapshots": self.snapshots_vistos,
            "depths_vistos": self.depths_vistos,
            "trades_vistos": self.trades_vistos,
            "diffs_aplicados": self.livro.aplicados,
            "descartados_antigos": self.livro.descartados_antigos,
            "resincronizacoes": self.livro.resincronizacoes,
            "linhas_invalidas": self.linhas_invalidas,
            "eventos_invalidos": self.eventos_invalidos,
            "eventos_ignorados": self.eventos_ignorados,
            "periodos_invalidos": self.periodos_invalidos,
            "pontes_falha": self.pontes_falha,
            "decisoes": self.decisoes,
            "ponte_inicial": self.ponte_inicial.as_ref().map(|p| json!({
                "status": p.status, "retidos": p.retidos, "superados": p.superados,
                "aplicados": p.aplicados, "motivo": p.motivo,
                "snapshot_linha": p.snapshot_linha, "primeiro": p.primeiro,
            })),
            "niveis_recusados": 0u64,
            "invalidas_exemplo": self.invalidas_exemplo,
            "quadros": self.quadro_n,
            "estado_final": self.livro.estado(),
            "sem_snapshot_ao_fim": sem_snapshot_ao_fim,
            "fim_coleta_ms": self.fim_coleta_ms,
            "referencia_idade_ms": self.referencia(),
            "idade_recepcao_ms": self.idade_recepcao(),
            "ultimos_negocios_ms": self.ultimos_negocios(),
            "idade_bolsa_ms": self.idade_bolsa(),
            "idade_fonte": self.idade_fonte(),
            "estado_exibido": self.estado_exibido(),
            "niveis_finais": {"compra": nb, "venda": na},
            "satoshi_finais": {"compra": tb, "venda": ta},
            "processamento": processamento,
            "nota": "ordens pendentes (livro) separadas de negócios; negócio só é contado; idade usa fim_coleta/recepção do quadro como referência e só diff APLICADO renova a idade de profundidade",
        });
        (quadro_final, relatorio)
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn linha_snapshot(luid: u64) -> Value {
        json!({"tipo": "snapshot", "received_local_ms": 1000,
               "last_update_id": luid,
               "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]})
    }

    fn linha_depth(U: u64, u: u64, E: i64) -> Value {
        json!({"tipo": "depth", "received_local_ms": E + 1000,
               "raw": {"e": "depthUpdate", "s": "BTCUSDT", "U": U, "u": u, "E": E,
                       "b": [["90000.00", "2.0"]], "a": []}})
    }

    #[test]
    fn ponte_aplica_retidos_e_renova_idade() {
        let mut s = ReplaySessao::novo(0, 5);
        // Evento antes do 1º snapshot: retido (U=99 <= S=100, u=105 > S).
        s.alimentar(&linha_depth(99, 105, 50), 1);
        s.alimentar(&linha_snapshot(100), 2);
        assert_eq!(s.livro.ultimo_update_id(), Some(105));
        // Idade renovada pela recepção do evento retido (1050), não pela foto.
        s.alimentar(&json!({"tipo": "fim_coleta", "received_local_ms": 2000}), 3);
        assert_eq!(s.idade_recepcao(), Some(2000 - 1050));
        assert_eq!(s.idade_fonte(), "fim_coleta");
    }

    #[test]
    fn ciclo_novo_invalida_livro_velho_imediatamente() {
        let mut s = ReplaySessao::novo(0, 5);
        s.alimentar(&linha_snapshot(100), 1);
        s.alimentar(&linha_depth(101, 101, 50), 2);
        assert!(s.livro.ultimo_update_id().is_some());
        s.alimentar(&json!({"tipo": "decisao", "decisao": "queda_de_conexao",
                            "em_ms": 1500}), 3);
        assert!(s.livro.ultimo_update_id().is_none());
        assert_eq!(s.ultima_depth_valida_recepcao, None);
        assert!(s.estado_exibido().starts_with("ressincronizando"));
    }

    #[test]
    fn estado_exibido_valido_sem_livro_cruzado() {
        let mut s = ReplaySessao::novo(0, 5);
        s.alimentar(&linha_snapshot(100), 1);
        assert_eq!(s.estado_exibido(), "valido");
    }
}
