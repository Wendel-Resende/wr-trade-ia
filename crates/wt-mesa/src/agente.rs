//! Agente de IA operando o simulador da mesa (r61).
//!
//! O agente (pelo servidor MCP local) só escreve PEDIDOS numa fila da
//! sessão: `<sessão>/agente-pedidos.jsonl`. A mesa lê a fila, decide e
//! responde em `<sessão>/agente-ordens.json`. Nada aqui fala com corretora:
//! o destino é sempre o simulador da mesa (`OrdensSim`).
//!
//! Dois modos, escolhidos SÓ na tela da mesa:
//! - **aprovação** (padrão): todo pedido vira proposta e espera o clique do
//!   operador em aprovar, como as propostas do Super DOM;
//! - **sozinho com limites**: o pedido que passa nos limites do agente e
//!   nos limites da mesa vai direto ao simulador.
//!
//! O agente não liga o modo, não muda limite e não aprova nada: a fila só
//! aceita pedidos de ordem, cancelamento das ordens que ele mesmo pediu e
//! zerar. O modo autônomo desliga sozinho com a perda máxima do dia, com a
//! parada geral, com a queda dos dados, ao trocar de sessão e ao voltar no
//! tempo; só o operador religa. Todo pedido fica registrado com o motivo e
//! os dados que o agente informou.

use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ordens::{OrdensSim, Pedido, Tipo, SATS};

pub const PEDIDOS: &str = "agente-pedidos.jsonl";
pub const RESPOSTA: &str = "agente-ordens.json";
/// Pedido mais velho que isso (relógio de parede) é descartado.
pub const VALIDADE_MS: i64 = 30_000;
const MAX_LINHA: usize = 16 * 1024;
const MAX_LEITURA: u64 = 1024 * 1024;
const MAX_REGISTRO: usize = 500;
const MAX_RAZAO: usize = 1000;
const MAX_DADOS: usize = 4000;
/// Horário de Brasília (UTC-3, sem horário de verão desde 2019).
const FUSO_MIN: i64 = -180;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct LimitesAgente {
    /// Quantidade máxima por ordem (× 1e8).
    pub max_ordem_sats: i64,
    /// Posição máxima em módulo, contando as ordens abertas (× 1e8).
    pub max_posicao_sats: i64,
    /// Perda máxima do dia (micros da moeda do resultado). Atingiu: desliga.
    pub max_perda_dia_micros: i64,
    /// Ordens enviadas sozinho por período.
    pub max_ordens: u32,
    pub periodo_s: i64,
    /// Horário permitido (minutos do dia, Brasília), início e fim inclusive.
    pub inicio_min: u32,
    pub fim_min: u32,
    /// Ativos permitidos.
    pub ativos: Vec<String>,
}

impl LimitesAgente {
    pub fn padrao(simbolo: &str, max_ordem_mesa: i64) -> Self {
        LimitesAgente {
            max_ordem_sats: max_ordem_mesa.max(1),
            max_posicao_sats: max_ordem_mesa.max(1),
            max_perda_dia_micros: 100_000_000,
            max_ordens: 5,
            periodo_s: 60,
            inicio_min: 0,
            fim_min: 1439,
            ativos: vec![simbolo.to_string()],
        }
    }

    pub fn validar(mut self) -> Result<Self, String> {
        if self.max_ordem_sats <= 0 || self.max_posicao_sats <= 0 {
            return Err("tamanho por ordem e posição máxima precisam ser maiores que zero".into());
        }
        if self.max_ordem_sats > 1_000_000 * SATS || self.max_posicao_sats > 1_000_000 * SATS {
            return Err("tamanho acima de 1 milhão de unidades".into());
        }
        if self.max_perda_dia_micros <= 0 {
            return Err("perda máxima do dia precisa ser maior que zero".into());
        }
        if !(1..=1000).contains(&self.max_ordens) {
            return Err("ordens por período: de 1 a 1000".into());
        }
        if !(1..=86_400).contains(&self.periodo_s) {
            return Err("período: de 1 a 86400 s".into());
        }
        if self.inicio_min > 1439 || self.fim_min > 1439 {
            return Err("horário inválido (00:00 a 23:59)".into());
        }
        let mut a: Vec<String> = Vec::new();
        for s in &self.ativos {
            let s = s.trim().to_uppercase();
            if s.is_empty() {
                continue;
            }
            if s.len() > 20 || !s.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err(format!("ativo inválido: {s}"));
            }
            if !a.contains(&s) {
                a.push(s);
            }
        }
        if a.is_empty() || a.len() > 20 {
            return Err("informe de 1 a 20 ativos permitidos".into());
        }
        self.ativos = a;
        Ok(self)
    }

    fn no_horario(&self, instante_ms: i64) -> bool {
        let m = ((instante_ms.div_euclid(60_000) + FUSO_MIN).rem_euclid(1440)) as u32;
        if self.inicio_min <= self.fim_min {
            (self.inicio_min..=self.fim_min).contains(&m)
        } else {
            m >= self.inicio_min || m <= self.fim_min // passa da meia-noite
        }
    }
}

/// Pedido escrito pelo servidor MCP (uma linha JSON por pedido).
#[derive(Debug, Clone, Deserialize)]
pub struct PedidoAgente {
    pub id: String,
    pub acao: String,
    #[serde(default)]
    pub simbolo: String,
    #[serde(default)]
    pub lado: Option<String>,
    #[serde(default)]
    pub qtd_sats: Option<i64>,
    #[serde(default)]
    pub tipo: Option<Tipo>,
    #[serde(default)]
    pub preco_micros: Option<i64>,
    #[serde(default)]
    pub ordem: Option<String>,
    #[serde(default)]
    pub razao: String,
    #[serde(default)]
    pub dados: Value,
    #[serde(default)]
    pub enviado_ms: i64,
}

#[derive(Debug, Clone)]
struct Registro {
    seq: u64,
    pedido: String,
    acao: String,
    modo: &'static str,
    instante_ms: Option<i64>,
    recebido_ms: i64,
    lado: Option<String>,
    qtd_sats: Option<i64>,
    tipo: Option<&'static str>,
    preco_micros: Option<i64>,
    razao: String,
    dados: Value,
    decisao: String,
    aceito: bool,
    proposta: Option<u64>,
    ordem: Option<String>,
}

/// O que a mesa sabe no instante do ciclo.
pub struct Contexto<'a> {
    pub simbolo: &'a str,
    pub instante_ms: Option<i64>,
    pub parede_ms: i64,
    /// Queda dos dados (desliga o modo autônomo): ao vivo parado, sem
    /// eventos, fim da gravação.
    pub queda: Option<String>,
    /// Livro inválido agora (só barra o pedido; não desliga).
    pub livro_ok: bool,
}

pub struct Agente {
    pub autonomo: bool,
    pub limites: LimitesAgente,
    pub desligado: Option<String>,
    registro: VecDeque<Registro>,
    seq: u64,
    pasta: Option<PathBuf>,
    lidos: u64,
    sobra: String,
    envios: VecDeque<i64>,
    /// (dia em Brasília, resultado total no começo do dia)
    ref_dia: Option<(i64, i64)>,
    perda_dia: i64,
    publicado: String,
    /// Limites mexidos pelo operador (senão seguem o ativo da sessão).
    editado: bool,
}

fn dia(instante_ms: i64) -> i64 {
    (instante_ms.div_euclid(60_000) + FUSO_MIN).div_euclid(1440)
}

fn tipo_nome(t: Tipo) -> &'static str {
    match t {
        Tipo::Limite => "limite",
        Tipo::Mercado => "mercado",
        Tipo::Stop => "stop",
    }
}

impl Agente {
    pub fn novo(simbolo: &str, max_ordem_mesa: i64) -> Self {
        Agente {
            autonomo: false,
            limites: LimitesAgente::padrao(simbolo, max_ordem_mesa),
            desligado: None,
            registro: VecDeque::new(),
            seq: 0,
            pasta: None,
            lidos: 0,
            sobra: String::new(),
            envios: VecDeque::new(),
            ref_dia: None,
            perda_dia: 0,
            publicado: String::new(),
            editado: false,
        }
    }

    /// Liga o modo autônomo (só pela tela).
    pub fn ligar(&mut self, ordens: &OrdensSim, ctx: &Contexto) -> Result<(), String> {
        if self.pasta.is_none() {
            return Err("carregue uma sessão antes de ligar o agente".into());
        }
        if let Some(q) = &ctx.queda {
            return Err(format!("sem dados: {q}"));
        }
        if !self.limites.ativos.iter().any(|a| a == ctx.simbolo) {
            return Err(format!("{} não está entre os ativos permitidos", ctx.simbolo));
        }
        self.atualizar_perda(ordens, ctx);
        if self.perda_dia >= self.limites.max_perda_dia_micros {
            return Err("a perda do dia já atingiu o limite; aumente o limite ou espere o próximo dia".into());
        }
        self.autonomo = true;
        self.desligado = None;
        Ok(())
    }

    pub fn desligar(&mut self, motivo: &str) {
        if self.autonomo {
            self.autonomo = false;
            self.desligado = Some(motivo.to_string());
        }
    }

    pub fn definir_limites(&mut self, l: LimitesAgente) -> Result<(), String> {
        self.limites = l.validar()?;
        self.editado = true;
        Ok(())
    }

    /// Limites padrão do ativo da sessão, se o operador ainda não mexeu.
    pub fn ativo_da_sessao(&mut self, simbolo: &str, max_ordem_mesa: i64) {
        if !self.editado {
            self.limites = LimitesAgente::padrao(simbolo, max_ordem_mesa);
        }
    }

    /// Ordens simuladas zeradas (troca de sessão, volta no tempo).
    pub fn ordens_zeradas(&mut self) {
        self.desligar("ordens simuladas recomeçaram (troca de sessão ou volta no tempo)");
        self.envios.clear();
        self.ref_dia = None;
        self.perda_dia = 0;
    }

    /// Sessão nova: só lê pedidos escritos DAQUI em diante.
    pub fn abrir_sessao(&mut self, pasta: Option<&Path>) {
        self.desligar("sessão trocada");
        self.pasta = pasta.map(Path::to_path_buf);
        self.lidos = pasta
            .and_then(|p| std::fs::metadata(p.join(PEDIDOS)).ok())
            .map_or(0, |m| m.len());
        self.sobra.clear();
        self.registro.clear();
        self.envios.clear();
        self.ref_dia = None;
        self.perda_dia = 0;
        self.publicado.clear();
    }

    pub fn pasta(&self) -> Option<&Path> {
        self.pasta.as_deref()
    }

    fn atualizar_perda(&mut self, ordens: &OrdensSim, ctx: &Contexto) {
        let Some(t) = ctx.instante_ms else { return };
        let total = ordens.resultado_total_micros();
        let d = dia(t);
        match self.ref_dia {
            Some((dd, _)) if dd == d => {}
            _ => self.ref_dia = Some((d, total)),
        }
        let base = self.ref_dia.map_or(total, |x| x.1);
        self.perda_dia = (base - total).max(0);
    }

    /// Lê as linhas novas da fila (só linhas completas).
    fn ler_fila(&mut self) -> Vec<String> {
        let Some(p) = self.pasta.as_ref().map(|p| p.join(PEDIDOS)) else { return vec![] };
        let Ok(mut f) = std::fs::File::open(&p) else { return vec![] };
        let tam = f.metadata().map_or(0, |m| m.len());
        if tam < self.lidos {
            // fila apagada ou truncada: recomeça do fim atual
            self.lidos = tam;
            self.sobra.clear();
            return vec![];
        }
        if tam == self.lidos || f.seek(SeekFrom::Start(self.lidos)).is_err() {
            return vec![];
        }
        let mut buf = Vec::new();
        if f.take(MAX_LEITURA).read_to_end(&mut buf).is_err() {
            return vec![];
        }
        self.lidos += buf.len() as u64;
        self.sobra.push_str(&String::from_utf8_lossy(&buf));
        let mut linhas = Vec::new();
        while let Some(i) = self.sobra.find('\n') {
            let l: String = self.sobra.drain(..=i).collect();
            let l = l.trim();
            if !l.is_empty() {
                linhas.push(l.to_string());
            }
        }
        if self.sobra.len() > MAX_LINHA {
            self.sobra.clear(); // linha gigante sem fim: descartada
        }
        linhas
    }

    /// Um ciclo: vigia perda e dados, lê a fila e decide cada pedido.
    pub fn ciclo(&mut self, ordens: &mut OrdensSim, ctx: &Contexto) {
        self.vigiar(ordens, ctx);
        for l in self.ler_fila() {
            self.processar_linha(ordens, ctx, &l);
        }
    }

    pub fn vigiar(&mut self, ordens: &OrdensSim, ctx: &Contexto) {
        self.atualizar_perda(ordens, ctx);
        if !self.autonomo {
            return;
        }
        if let Some(q) = &ctx.queda {
            self.desligar(&format!("dados caíram: {q}"));
        } else if self.perda_dia >= self.limites.max_perda_dia_micros {
            self.desligar("perda máxima do dia atingida");
        }
    }

    fn registrar(&mut self, r: Registro) {
        self.registro.push_back(r);
        while self.registro.len() > MAX_REGISTRO {
            self.registro.pop_front();
        }
    }

    pub fn processar_linha(&mut self, ordens: &mut OrdensSim, ctx: &Contexto, linha: &str) {
        self.seq += 1;
        let modo = if self.autonomo { "sozinho com limites" } else { "aprovação na tela" };
        let mut r = Registro {
            seq: self.seq, pedido: String::new(), acao: String::new(), modo,
            instante_ms: ctx.instante_ms, recebido_ms: ctx.parede_ms, lado: None, qtd_sats: None,
            tipo: None, preco_micros: None, razao: String::new(), dados: Value::Null,
            decisao: String::new(), aceito: false, proposta: None, ordem: None,
        };
        if linha.len() > MAX_LINHA {
            r.decisao = "recusado: pedido grande demais".into();
            return self.registrar(r);
        }
        let p: PedidoAgente = match serde_json::from_str(linha) {
            Ok(p) => p,
            Err(e) => {
                r.decisao = format!("recusado: pedido ilegível ({e})");
                return self.registrar(r);
            }
        };
        r.pedido = p.id.chars().take(64).collect();
        r.acao = p.acao.chars().take(20).collect();
        r.lado = p.lado.clone();
        r.qtd_sats = p.qtd_sats;
        r.tipo = p.tipo.map(tipo_nome);
        r.preco_micros = p.preco_micros;
        r.razao = p.razao.chars().take(MAX_RAZAO).collect();
        let dados_txt = p.dados.to_string();
        r.dados = if dados_txt.len() <= MAX_DADOS { p.dados.clone() } else { json!("(dados grandes demais; cortados)") };
        match self.decidir(ordens, ctx, &p, &mut r) {
            Ok(d) => {
                r.aceito = true;
                r.decisao = d;
            }
            Err(e) => r.decisao = format!("recusado: {e}"),
        }
        self.registrar(r);
    }

    fn decidir(&mut self, ordens: &mut OrdensSim, ctx: &Contexto, p: &PedidoAgente, r: &mut Registro)
        -> Result<String, String> {
        if p.id.is_empty() || p.id.len() > 64 || !p.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err("id do pedido inválido".into());
        }
        if self.registro.iter().any(|x| x.pedido == p.id) {
            return Err("pedido repetido".into());
        }
        if p.razao.trim().is_empty() {
            return Err("o agente precisa dizer o motivo".into());
        }
        if p.razao.chars().count() > MAX_RAZAO {
            return Err(format!("motivo passa de {MAX_RAZAO} caracteres"));
        }
        if p.dados.to_string().len() > MAX_DADOS {
            return Err(format!("dados passam de {MAX_DADOS} caracteres"));
        }
        let idade = ctx.parede_ms - p.enviado_ms;
        if !(-5_000..=VALIDADE_MS).contains(&idade) {
            return Err("pedido vencido (mais de 30 s na fila)".into());
        }
        if p.simbolo != ctx.simbolo {
            return Err(format!("ativo {} diferente do da sessão ({})", p.simbolo, ctx.simbolo));
        }
        let origem = (p.id.clone(), r.razao.clone());
        match p.acao.as_str() {
            "cancelar" => {
                let o = p.ordem.as_deref().ok_or("informe a ordem a cancelar")?;
                if !ordens.ordem_do_agente(o) {
                    return Err(format!("a ordem {o} não foi pedida pelo agente"));
                }
                ordens.cancelar(o)?;
                r.ordem = Some(o.to_string());
                Ok("cancelamento enviado ao simulador".into())
            }
            "zerar" => {
                let id = ordens.propor_zerar_de(Some(origem))?;
                r.proposta = Some(id);
                if self.autonomo {
                    // zerar só reduz a exposição: vale fora do horário e
                    // depois da perda máxima
                    let o = ordens.aprovar(id)?;
                    r.ordem = Some(o);
                    Ok("zerar enviado ao simulador sozinho".into())
                } else {
                    Ok("aguardando aprovação do operador".into())
                }
            }
            "ordem" => {
                let pedido = Pedido {
                    lado: p.lado.clone().ok_or("informe o lado (compra ou venda)")?,
                    qtd_sats: p.qtd_sats.ok_or("informe a quantidade")?,
                    tipo: p.tipo.ok_or("informe o tipo (limite, mercado ou stop)")?,
                    preco_micros: p.preco_micros,
                };
                if !self.autonomo {
                    let id = ordens.propor_de(&pedido, Some(origem))?;
                    r.proposta = Some(id);
                    return Ok("aguardando aprovação do operador".into());
                }
                self.conferir_autonomo(ordens, ctx, &pedido)?;
                let id = ordens.propor_de(&pedido, Some(origem))?;
                r.proposta = Some(id);
                let o = ordens.aprovar(id)?;
                r.ordem = Some(o);
                if let Some(t) = ctx.instante_ms {
                    self.envios.push_back(t);
                }
                Ok("enviada ao simulador sozinho (dentro dos limites)".into())
            }
            a => Err(format!("ação {a} não existe (ordem, cancelar ou zerar)")),
        }
    }

    fn ordens_no_periodo(&self, instante: i64) -> usize {
        let ini = instante - self.limites.periodo_s * 1000;
        self.envios.iter().filter(|&&t| t > ini && t <= instante).count()
    }

    fn conferir_autonomo(&mut self, ordens: &OrdensSim, ctx: &Contexto, p: &Pedido) -> Result<(), String> {
        if let Some(q) = &ctx.queda {
            return Err(format!("sem dados: {q}"));
        }
        if !ctx.livro_ok {
            return Err("livro inválido agora".into());
        }
        if !self.limites.ativos.iter().any(|a| a == ctx.simbolo) {
            return Err(format!("{} não está entre os ativos permitidos", ctx.simbolo));
        }
        let t = ctx.instante_ms.ok_or("sem instante de mercado ainda")?;
        while self.envios.front().is_some_and(|&x| x <= t - 86_400_000 || x > t) {
            self.envios.pop_front();
        }
        if !self.limites.no_horario(t) {
            return Err("fora do horário permitido".into());
        }
        if self.perda_dia >= self.limites.max_perda_dia_micros {
            return Err("perda máxima do dia atingida".into());
        }
        ordens.cabe(p, self.limites.max_ordem_sats, self.limites.max_posicao_sats)?;
        if self.ordens_no_periodo(t) >= self.limites.max_ordens as usize {
            return Err(format!("já foram {} ordens em {} s", self.limites.max_ordens, self.limites.periodo_s));
        }
        Ok(())
    }

    pub fn json(&self, ordens: &OrdensSim, instante_ms: Option<i64>) -> Value {
        let no_periodo = instante_ms.map_or(0, |t| self.ordens_no_periodo(t));
        let registro: Vec<Value> = self.registro.iter().rev().take(100).map(|r| {
            let estado = r.proposta.and_then(|id| ordens.estado_proposta(id));
            json!({
                "seq": r.seq,
                "pedido": r.pedido,
                "acao": r.acao,
                "modo": r.modo,
                "instante_ms": r.instante_ms,
                "recebido_ms": r.recebido_ms,
                "lado": r.lado,
                "qtd_sats": r.qtd_sats,
                "tipo": r.tipo,
                "preco_micros": r.preco_micros,
                "razao": r.razao,
                "dados": r.dados,
                "decisao": r.decisao,
                "aceito": r.aceito,
                "proposta": r.proposta,
                "estado_proposta": estado.as_ref().map(|e| e.0.clone()),
                "ordem": r.ordem.clone().or_else(|| estado.and_then(|e| e.1)),
            })
        }).collect();
        json!({
            "simulado": true,
            "modo": if self.autonomo { "autonomo" } else { "aprovacao" },
            "autonomo": self.autonomo,
            "desligado_motivo": self.desligado,
            "limites": self.limites,
            "perda_dia_micros": self.perda_dia,
            "ordens_no_periodo": no_periodo,
            "fila": self.pasta.as_ref().map(|p| p.join(PEDIDOS).display().to_string()),
            "registro": registro,
        })
    }

    /// Grava `<sessão>/agente-ordens.json` quando muda (troca atômica).
    pub fn publicar(&mut self, ordens: &OrdensSim, simbolo: &str, instante_ms: Option<i64>, parede_ms: i64)
        -> Result<bool, String> {
        let Some(pasta) = self.pasta.clone() else { return Ok(false) };
        let mut v = self.json(ordens, instante_ms);
        let o = ordens.json();
        v["sessao_simbolo"] = json!(simbolo);
        v["relogio_ms"] = json!(instante_ms);
        for k in ["posicao_sats", "preco_medio_micros", "resultado_realizado_micros",
                  "resultado_aberto_micros", "resultado_total_micros", "moeda_resultado", "limites"] {
            v["simulador"][k] = o[k].clone();
        }
        v["simulador"]["ordens_abertas"] = json!(o["ordens"].as_array().map(|a| a.iter()
            .filter(|x| x["ativa"] == true).cloned().collect::<Vec<_>>()).unwrap_or_default());
        v["aviso"] = json!("SIMULADO: nada sai da mesa. O modo e os limites são escolhidos só na tela; \
                            o agente não liga o modo, não muda limite e não aprova.");
        let corpo = v.to_string();
        if corpo == self.publicado {
            return Ok(false);
        }
        v["escrito_por"] = json!("wt-mesa: respostas aos pedidos do agente (só leitura para o agente)");
        v["gravado_em_ms"] = json!(parede_ms);
        let tmp = pasta.join(format!("{RESPOSTA}.tmp"));
        std::fs::write(&tmp, v.to_string()).map_err(|e| format!("não gravou a resposta: {e}"))?;
        std::fs::rename(&tmp, pasta.join(RESPOSTA)).map_err(|e| format!("não gravou a resposta: {e}"))?;
        self.publicado = corpo;
        Ok(true)
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use wt_core::ativo::Ativo;

    const P: i64 = 90_000_000_000;
    const T0: i64 = 1_765_800_000_000; // 2025-12-15 12:00 UTC (09:00 Brasília)

    fn sim() -> OrdensSim {
        let mut o = OrdensSim::novo(&Ativo::btcusdt());
        o.livro(T0, true, &[(P - 10_000, 5 * SATS as u64)], &[(P, 5 * SATS as u64)]);
        o
    }

    fn ctx(t: i64) -> Contexto<'static> {
        Contexto { simbolo: "BTCUSDT", instante_ms: Some(t), parede_ms: 1_000_000, queda: None, livro_ok: true }
    }

    fn linha(id: &str, acao: &str, extra: Value) -> String {
        let mut v = json!({"id": id, "acao": acao, "simbolo": "BTCUSDT", "razao": "saldo comprador forte",
                           "dados": {"saldo_60s": 12}, "enviado_ms": 999_000});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v.to_string()
    }

    fn compra(id: &str, q: i64) -> String {
        linha(id, "ordem", json!({"lado": "compra", "qtd_sats": q, "tipo": "mercado"}))
    }

    fn pasta(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wt-agente-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn ultimo(a: &mut Agente, o: &OrdensSim) -> Value {
        a.json(o, Some(T0))["registro"][0].clone()
    }

    #[test]
    fn aprovacao_e_o_padrao_e_nada_executa_sozinho() {
        let mut o = sim();
        let mut a = Agente::novo("BTCUSDT", SATS);
        assert!(!a.autonomo);
        a.processar_linha(&mut o, &ctx(T0), &compra("a1", SATS / 10));
        let r = ultimo(&mut a, &o);
        assert_eq!(r["decisao"], "aguardando aprovação do operador");
        assert_eq!(r["estado_proposta"], "aguardando aprovação");
        assert_eq!(r["razao"], "saldo comprador forte");
        assert_eq!(r["dados"]["saldo_60s"], 12);
        assert_eq!(o.json()["posicao_sats"], 0);
        assert_eq!(o.json()["propostas"][0]["agente"]["pedido"], "a1");
        // repetido, sem motivo, vencido, outro ativo, ação estranha
        a.processar_linha(&mut o, &ctx(T0), &compra("a1", 1));
        assert_eq!(ultimo(&mut a, &o)["decisao"], "recusado: pedido repetido");
        a.processar_linha(&mut o, &ctx(T0), &linha("a2", "ordem", json!({"razao": " "})));
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("motivo"));
        a.processar_linha(&mut o, &ctx(T0), &linha("a3", "ordem", json!({"enviado_ms": 1})));
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("vencido"));
        a.processar_linha(&mut o, &ctx(T0), &linha("a4", "ordem", json!({"simbolo": "ETHUSDT"})));
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("diferente"));
        a.processar_linha(&mut o, &ctx(T0), &linha("a5", "ligar", json!({})));
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("não existe"));
        a.processar_linha(&mut o, &ctx(T0), "{nada");
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("ilegível"));
    }

    #[test]
    fn sozinho_dentro_dos_limites_e_barrado_fora() {
        let d = pasta("limites");
        let mut o = sim();
        let mut a = Agente::novo("BTCUSDT", SATS);
        a.definir_limites(LimitesAgente { max_ordem_sats: SATS / 2, max_posicao_sats: SATS, max_ordens: 2,
                                          periodo_s: 60, ..LimitesAgente::padrao("BTCUSDT", SATS) }).unwrap();
        assert!(a.ligar(&o, &ctx(T0)).is_err()); // sem sessão
        a.abrir_sessao(Some(&d));
        a.ligar(&o, &ctx(T0)).unwrap();
        a.processar_linha(&mut o, &ctx(T0), &compra("b1", SATS / 2));
        let r = ultimo(&mut a, &o);
        assert_eq!(r["decisao"], "enviada ao simulador sozinho (dentro dos limites)", "{r}");
        assert_eq!(r["modo"], "sozinho com limites");
        assert!(r["ordem"].as_str().is_some());
        o.livro(T0 + 10, true, &[(P - 10_000, 5 * SATS as u64)], &[(P, 5 * SATS as u64)]);
        assert_eq!(o.json()["posicao_sats"], SATS / 2);
        // acima do tamanho por ordem do agente
        a.processar_linha(&mut o, &ctx(T0 + 20), &compra("b2", SATS / 2 + 1));
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("limite por ordem"), "{}", ultimo(&mut a, &o));
        // passaria da posição máxima do agente
        a.processar_linha(&mut o, &ctx(T0 + 30), &compra("b3", SATS / 2));
        a.processar_linha(&mut o, &ctx(T0 + 40), &compra("b4", SATS / 4));
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("posição máxima"));
        // ordens por período: b1 e b3 já foram
        a.processar_linha(&mut o, &ctx(T0 + 50), &linha("b5", "ordem", json!({"lado": "venda", "qtd_sats": 1, "tipo": "mercado"})));
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("2 ordens em 60 s"));
        // passado o período, vale de novo
        a.processar_linha(&mut o, &ctx(T0 + 61_000), &linha("b6", "ordem", json!({"lado": "venda", "qtd_sats": 1, "tipo": "mercado"})));
        assert!(ultimo(&mut a, &o)["aceito"].as_bool().unwrap());
        // livro inválido barra sem desligar
        let mut c = ctx(T0 + 62_000);
        c.livro_ok = false;
        a.processar_linha(&mut o, &c, &linha("b7", "ordem", json!({"lado": "venda", "qtd_sats": 1, "tipo": "mercado"})));
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("livro inválido"));
        assert!(a.autonomo);
        // fora do horário (09:00 Brasília; janela 10:00 a 17:00)
        a.limites.inicio_min = 600;
        a.limites.fim_min = 1020;
        a.processar_linha(&mut o, &ctx(T0 + 63_000), &linha("b8", "ordem", json!({"lado": "venda", "qtd_sats": 1, "tipo": "mercado"})));
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("horário"));
        // zerar vale fora do horário
        a.processar_linha(&mut o, &ctx(T0 + 64_000), &linha("b9", "zerar", json!({})));
        assert_eq!(ultimo(&mut a, &o)["decisao"], "zerar enviado ao simulador sozinho");
        // ativo fora da lista
        a.limites.ativos = vec!["ETHUSDT".into()];
        a.limites.inicio_min = 0;
        a.processar_linha(&mut o, &ctx(T0 + 65_000), &compra("b10", 1));
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("ativos permitidos"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn perda_do_dia_queda_e_troca_desligam() {
        let d = pasta("perda");
        let mut o = sim();
        let mut a = Agente::novo("BTCUSDT", SATS);
        a.limites.max_perda_dia_micros = 50_000_000; // 50 USDT
        a.abrir_sessao(Some(&d));
        a.ligar(&o, &ctx(T0)).unwrap();
        a.processar_linha(&mut o, &ctx(T0), &compra("c1", SATS / 10));
        o.livro(T0 + 10, true, &[(P - 10_000, 5 * SATS as u64)], &[(P, 5 * SATS as u64)]);
        // preço cai 1000 USDT: 0,1 BTC perde 100 USDT
        o.livro(T0 + 20, true, &[(P - 1_000_000_000, 5 * SATS as u64)], &[(P - 999_990_000, 5 * SATS as u64)]);
        a.vigiar(&o, &ctx(T0 + 20));
        assert!(!a.autonomo);
        assert_eq!(a.desligado.as_deref(), Some("perda máxima do dia atingida"));
        assert!(a.ligar(&o, &ctx(T0 + 30)).is_err());
        // depois disso, pedidos viram propostas para aprovação
        a.processar_linha(&mut o, &ctx(T0 + 40), &compra("c2", 1));
        assert_eq!(ultimo(&mut a, &o)["decisao"], "aguardando aprovação do operador");
        // no dia seguinte (Brasília) a perda recomeça
        a.vigiar(&o, &ctx(T0 + 86_400_000));
        assert_eq!(a.perda_dia, 0);
        a.ligar(&o, &ctx(T0 + 86_400_000)).unwrap();
        let mut c = ctx(T0 + 86_400_100);
        c.queda = Some("leitura ao vivo parou".into());
        a.vigiar(&o, &c);
        assert_eq!(a.desligado.as_deref(), Some("dados caíram: leitura ao vivo parou"));
        a.ligar(&o, &ctx(T0 + 86_400_200)).unwrap();
        a.ordens_zeradas();
        assert!(!a.autonomo);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn fila_le_so_o_novo_e_publica_resposta() {
        use std::io::Write;
        let d = pasta("fila");
        std::fs::write(d.join(PEDIDOS), compra("velho", 1) + "\n").unwrap();
        let mut o = sim();
        let mut a = Agente::novo("BTCUSDT", SATS);
        a.abrir_sessao(Some(&d));
        a.ciclo(&mut o, &ctx(T0));
        assert_eq!(a.registro.len(), 0, "pedido de antes de abrir a sessão não vale");
        let mut f = std::fs::OpenOptions::new().append(true).open(d.join(PEDIDOS)).unwrap();
        write!(f, "{}\n{}", compra("n1", 1), &compra("n2", 2)[..10]).unwrap();
        f.flush().unwrap();
        a.ciclo(&mut o, &ctx(T0));
        assert_eq!(a.registro.len(), 1, "linha incompleta espera o resto");
        write!(f, "{}\n", &compra("n2", 2)[10..]).unwrap();
        f.flush().unwrap();
        a.ciclo(&mut o, &ctx(T0));
        assert_eq!(a.registro.len(), 2);
        assert!(a.publicar(&o, "BTCUSDT", Some(T0), 5).unwrap());
        assert!(!a.publicar(&o, "BTCUSDT", Some(T0), 6).unwrap(), "sem mudança não regrava");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(d.join(RESPOSTA)).unwrap()).unwrap();
        assert_eq!(v["modo"], "aprovacao");
        assert_eq!(v["registro"][0]["pedido"], "n2");
        assert_eq!(v["simulador"]["posicao_sats"], 0);
        assert!(v["aviso"].as_str().unwrap().contains("não aprova"));
        // cancelar só o que o agente pediu
        a.processar_linha(&mut o, &ctx(T0), &linha("x1", "cancelar", json!({"ordem": "S99"})));
        assert!(ultimo(&mut a, &o)["decisao"].as_str().unwrap().contains("não foi pedida pelo agente"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn limites_validados() {
        let b = LimitesAgente::padrao("BTCUSDT", SATS);
        assert!(LimitesAgente { max_ordem_sats: 0, ..b.clone() }.validar().is_err());
        assert!(LimitesAgente { max_perda_dia_micros: 0, ..b.clone() }.validar().is_err());
        assert!(LimitesAgente { max_ordens: 0, ..b.clone() }.validar().is_err());
        assert!(LimitesAgente { fim_min: 1440, ..b.clone() }.validar().is_err());
        assert!(LimitesAgente { ativos: vec![" ".into()], ..b.clone() }.validar().is_err());
        assert!(LimitesAgente { ativos: vec!["BTC/USDT".into()], ..b.clone() }.validar().is_err());
        let v = LimitesAgente { ativos: vec!["btcusdt".into(), "BTCUSDT".into(), "ethusdt".into()], ..b.clone() }.validar().unwrap();
        assert_eq!(v.ativos, vec!["BTCUSDT", "ETHUSDT"]);
        // horário que passa da meia-noite
        let n = LimitesAgente { inicio_min: 1320, fim_min: 120, ..b };
        assert!(n.no_horario(T0 - 12 * 3_600_000 + 3 * 3_600_000)); // 00:00 Brasília
        assert!(!n.no_horario(T0)); // 09:00
    }
}
