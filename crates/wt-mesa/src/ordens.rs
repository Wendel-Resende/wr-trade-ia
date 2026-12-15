//! Ordens SIMULADAS propostas pelo Super DOM, com aprovação na tela (r33).
//!
//! Nada aqui fala com corretora nenhuma: a única "corretora" é a
//! `SimBroker` do wt-core, alimentada pelo mesmo livro e pela mesma fita
//! que a mesa exibe (replay ou leitura pública ao vivo). Não existe conta,
//! chave ou envio real; o caminho é sempre:
//!
//!   proposta (clique no DOM)  →  aprovação do operador na tela  →  simulador
//!
//! Uma proposta parada não executa nada. Recusar descarta a proposta.
//! Os limites (quantidade por ordem e posição máxima, contando as ordens
//! abertas) são conferidos de novo na aprovação, com o estado daquele
//! instante. Voltar no tempo (ir para um instante anterior) ou trocar de
//! sessão zera as ordens simuladas: o simulador não desfaz execuções.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use serde::Deserialize;
use serde_json::{json, Value};
use wt_core::ativo::Ativo;
use wt_core::backtest::{Level, SimBroker, SimConfig};
use wt_core::governance::types::Side;
use wt_core::orders::{Broker, OrderReport, OrderRequest, OrderSpec, OrderStatus, OrderType};

/// 1 BTC em satoshi.
pub const SATS: i64 = 100_000_000;
/// Saldo inicial da conta simulada: 100 mil USDT (micros).
const SALDO_INICIAL: i64 = 100_000 * 1_000_000;
/// Execuções guardadas para a tela (as mais recentes).
const MAX_EXECUCOES: usize = 200;

/// O simulador não espera nada (sem E/S): um `poll` resolve. Executor
/// mínimo, sem dependência nova; se algum dia ficar pendente, é erro.
fn agora<F: Future>(f: F) -> F::Output {
    let mut f = pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    match f.as_mut().poll(&mut cx) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("simulador ficou pendente (não deveria)"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tipo {
    Limite,
    Mercado,
    /// Stop-limite com o limite no próprio preço de disparo.
    Stop,
}

impl Tipo {
    fn nome(self) -> &'static str {
        match self {
            Tipo::Limite => "limite",
            Tipo::Mercado => "mercado",
            Tipo::Stop => "stop",
        }
    }
}

/// Pedido vindo da tela (clique num nível do DOM ou botão a mercado).
#[derive(Debug, Clone, Deserialize)]
pub struct Pedido {
    /// "compra" | "venda"
    pub lado: String,
    pub qtd_sats: i64,
    pub tipo: Tipo,
    /// Obrigatório para limite e stop; ignorado a mercado.
    #[serde(default)]
    pub preco_micros: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct Limites {
    /// Quantidade máxima por ordem (satoshi).
    pub max_ordem_sats: i64,
    /// Posição máxima em módulo, contando as ordens abertas (satoshi).
    pub max_posicao_sats: i64,
}

impl Default for Limites {
    fn default() -> Self {
        Limites { max_ordem_sats: SATS, max_posicao_sats: 2 * SATS }
    }
}

/// r34: limites positivos e no máximo `teto` (100 vezes o limite padrão
/// por ordem do ativo), com o nome da moeda base nas mensagens.
pub fn validar_limites_com(l: Limites, teto: i64, base: &str) -> Result<Limites, String> {
    if l.max_ordem_sats <= 0 || l.max_posicao_sats <= 0 {
        return Err("limites precisam ser maiores que zero".into());
    }
    if l.max_ordem_sats > teto || l.max_posicao_sats > teto {
        return Err(format!("limite acima de {} {base}", fmt_qtd(teto)));
    }
    Ok(l)
}

/// Cotações em dólar: nelas o limite padrão é o equivalente em valor a
/// 1 BTC a 90 mil (referência fixa, não preço do dia).
const COTACOES_DOLAR: [&str; 4] = ["USDT", "FDUSD", "USDC", "TUSD"];
const VALOR_REF_MICROS: i128 = 90_000_000_000;

/// r34: limites padrão do ativo. BTCUSDT (ou sem preço de referência, ou
/// cotação fora do dólar): 1 e 2 unidades da base. Outro ativo em dólar:
/// a quantidade que vale o mesmo que 1 BTC a 90 mil, arredondada para
/// baixo em um algarismo significativo.
pub fn limites_padrao(ativo: &Ativo, preco_ref: Option<i64>) -> Limites {
    let um = match preco_ref {
        Some(p) if p > 0 && !ativo.eh_btcusdt() && COTACOES_DOLAR.contains(&ativo.cotacao.as_str()) => {
            let q = (VALOR_REF_MICROS * SATS as i128 / p as i128).clamp(1, i64::MAX as i128 / 200) as i64;
            let mut mag = 1i64;
            while q / mag >= 10 {
                mag *= 10;
            }
            (q / mag).max(1) * mag
        }
        _ => SATS,
    };
    Limites { max_ordem_sats: um, max_posicao_sats: 2 * um }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Estado {
    Proposta,
    Enviada,
    Recusada,
    Barrada,
}

impl Estado {
    fn nome(self) -> &'static str {
        match self {
            Estado::Proposta => "aguardando aprovação",
            Estado::Enviada => "enviada ao simulador",
            Estado::Recusada => "recusada pelo operador",
            Estado::Barrada => "barrada pelos limites",
        }
    }
}

#[derive(Debug, Clone)]
struct Proposta {
    id: u64,
    lado: Side,
    qtd: i64,
    tipo: Tipo,
    preco: Option<i64>,
    criada_ms: Option<i64>,
    estado: Estado,
    motivo: Option<String>,
    broker_id: Option<String>,
    /// r61: pedido do agente de IA (id do pedido, motivo informado).
    agente: Option<(String, String)>,
}

pub struct OrdensSim {
    simbolo: String,
    /// r34: moedas do ativo (mensagens e painel) e teto dos limites.
    base: String,
    cotacao: String,
    teto_sats: i64,
    /// r35: valor de 1,0 de preço por unidade (micros) e moeda do resultado.
    valor_ponto_micros: i64,
    moeda_resultado: String,
    /// r35: B3 negocia contratos inteiros.
    inteiro: bool,
    broker: SimBroker,
    propostas: Vec<Proposta>,
    seq: u64,
    pub limites: Limites,
    /// Último instante visto (livro ou negócio), para carimbar propostas.
    instante: Option<i64>,
    tick: i64,
}

fn lado_de(s: &str) -> Result<Side, String> {
    match s {
        "compra" | "buy" => Ok(Side::Buy),
        "venda" | "sell" => Ok(Side::Sell),
        _ => Err(format!("lado desconhecido: {s}")),
    }
}

fn lado_nome(s: Side) -> &'static str {
    match s {
        Side::Buy => "compra",
        Side::Sell => "venda",
    }
}

fn status_nome(s: OrderStatus) -> &'static str {
    match s {
        OrderStatus::Created | OrderStatus::Submitted => "a caminho (latência)",
        OrderStatus::Accepted => "aberta no livro",
        OrderStatus::PartiallyFilled => "parcial",
        OrderStatus::PendingReplace => "alterando",
        OrderStatus::PendingCancel => "cancelando",
        OrderStatus::Filled => "executada",
        OrderStatus::Canceled => "cancelada",
        OrderStatus::Rejected => "recusada",
        OrderStatus::Expired => "vencida",
        OrderStatus::Unknown => "desconhecido",
    }
}

impl OrdensSim {
    pub fn novo(ativo: &Ativo) -> Self {
        let mut o = OrdensSim::novo_cru(&ativo.simbolo, ativo.tick_micros,
                                        ativo.valor_ponto_micros);
        o.base = ativo.base.clone();
        o.cotacao = ativo.cotacao.clone();
        o.moeda_resultado = ativo.moeda_resultado.clone();
        o.inteiro = ativo.eh_b3();
        o
    }

    /// r34: troca de ativo (ou chegada do preço de referência ao vivo).
    /// Zera as ordens; mesmo ativo mantém os limites da tela, ativo novo
    /// recebe os limites padrão dele.
    pub fn trocar_ativo(&mut self, ativo: &Ativo, preco_ref: Option<i64>) {
        let mesmo = ativo.simbolo == self.simbolo;
        let limites = self.limites;
        let teto_antigo = self.teto_sats;
        *self = OrdensSim::novo(ativo);
        let padrao = limites_padrao(ativo, preco_ref);
        self.teto_sats = 100 * padrao.max_ordem_sats;
        self.limites = if mesmo && teto_antigo == self.teto_sats { limites } else { padrao };
    }

    pub fn definir_limites(&mut self, l: Limites) -> Result<(), String> {
        self.limites = validar_limites_com(l, self.teto_sats, &self.base)?;
        Ok(())
    }

    fn novo_cru(simbolo: &str, tick: i64, valor_ponto_micros: i64) -> Self {
        let cfg = SimConfig {
            symbol: simbolo.to_string(),
            latency_ms: 5,
            value_per_point: valor_ponto_micros as f64 / 1e6,
            qty_scale: SATS,
            fee_per_contract_micros: 0,
            initial_equity_micros: SALDO_INICIAL,
        };
        OrdensSim {
            simbolo: simbolo.to_string(),
            base: "BTC".into(),
            cotacao: "USDT".into(),
            teto_sats: 100 * SATS,
            valor_ponto_micros,
            moeda_resultado: "USDT".into(),
            inteiro: false,
            broker: SimBroker::new(cfg),
            propostas: Vec::new(),
            seq: 0,
            limites: Limites::default(),
            instante: None,
            tick: tick.max(1),
        }
    }

    /// Zera tudo (sessão nova ou volta no tempo); limites ficam.
    pub fn zerar(&mut self) {
        let limites = self.limites;
        let (base, cotacao, teto) = (self.base.clone(), self.cotacao.clone(), self.teto_sats);
        let moeda = self.moeda_resultado.clone();
        let inteiro = self.inteiro;
        *self = OrdensSim::novo_cru(&self.simbolo.clone(), self.tick, self.valor_ponto_micros);
        self.limites = limites;
        self.base = base;
        self.cotacao = cotacao;
        self.teto_sats = teto;
        self.moeda_resultado = moeda;
        self.inteiro = inteiro;
    }

    pub fn livro(&mut self, ts: i64, valido: bool, bids: &[(i64, u64)], asks: &[(i64, u64)]) {
        self.instante = Some(ts);
        if !valido {
            self.broker.on_book(ts, None);
            return;
        }
        let b: Vec<Level> = bids.iter().map(|&(p, q)| (p, q as i64)).collect();
        let a: Vec<Level> = asks.iter().map(|&(p, q)| (p, q as i64)).collect();
        self.broker.on_book(ts, Some((&b, &a)));
    }

    pub fn negocio(&mut self, ts: i64, preco: i64, qtd: u64, agressor: &str) {
        self.instante = Some(ts);
        let ag = match agressor {
            "buy" => Some(Side::Buy),
            "sell" => Some(Side::Sell),
            _ => None, // desconhecido: não consome fila (regra do simulador)
        };
        self.broker.on_trade(ts, preco, qtd as i64, ag);
    }

    fn posicao(&self) -> (i64, Option<i64>) {
        let p = agora(self.broker.position(&self.simbolo)).unwrap_or_default();
        (p.net_qty, p.avg_price_micros)
    }

    fn ordens(&self) -> Vec<OrderReport> {
        agora(self.broker.orders()).unwrap_or_default()
    }

    /// Exposição no pior caso se tudo que está aberto executar, mais `extra`.
    fn exposicao_com(&self, lado: Side, qtd: i64) -> (i64, i64) {
        let (net, _) = self.posicao();
        let (mut compra, mut venda) = (0i64, 0i64);
        for o in self.ordens() {
            if o.status.is_terminal() {
                continue;
            }
            match o.side {
                Side::Buy => compra += o.leaves_qty,
                Side::Sell => venda += o.leaves_qty,
            }
        }
        match lado {
            Side::Buy => compra += qtd,
            Side::Sell => venda += qtd,
        }
        (net + compra, net - venda)
    }

    fn conferir_limites(&self, lado: Side, qtd: i64) -> Result<(), String> {
        if qtd > self.limites.max_ordem_sats {
            return Err(format!("quantidade acima do limite por ordem ({} {})",
                               fmt_qtd(self.limites.max_ordem_sats), self.base));
        }
        let (alta, baixa) = self.exposicao_com(lado, qtd);
        if alta.abs() > self.limites.max_posicao_sats || baixa.abs() > self.limites.max_posicao_sats {
            return Err(format!("passaria da posição máxima ({} {}), contando as ordens abertas",
                               fmt_qtd(self.limites.max_posicao_sats), self.base));
        }
        Ok(())
    }

    /// Cria a proposta. Não envia nada: fica aguardando a aprovação na tela.
    pub fn propor(&mut self, p: &Pedido) -> Result<u64, String> {
        let lado = lado_de(&p.lado)?;
        if p.qtd_sats <= 0 {
            return Err("quantidade precisa ser maior que zero".into());
        }
        if self.inteiro && p.qtd_sats % SATS != 0 {
            return Err("na B3 a quantidade é em contratos inteiros".into());
        }
        let preco = match p.tipo {
            Tipo::Mercado => None,
            Tipo::Limite | Tipo::Stop => {
                let x = p.preco_micros.ok_or("preço obrigatório para limite e stop")?;
                if x <= 0 {
                    return Err("preço precisa ser positivo".into());
                }
                if x % self.tick != 0 {
                    return Err("preço fora do passo de preço do ativo".into());
                }
                Some(x)
            }
        };
        // Já avisa na proposta; confere de novo na aprovação.
        self.conferir_limites(lado, p.qtd_sats)?;
        self.seq += 1;
        self.propostas.push(Proposta {
            id: self.seq,
            lado,
            qtd: p.qtd_sats,
            tipo: p.tipo,
            preco,
            criada_ms: self.instante,
            estado: Estado::Proposta,
            motivo: None,
            broker_id: None,
            agente: None,
        });
        Ok(self.seq)
    }

    /// r61: proposta vinda do agente (mesmas regras da tela), marcada com
    /// o pedido e o motivo que ele informou.
    pub fn propor_de(&mut self, p: &Pedido, agente: Option<(String, String)>) -> Result<u64, String> {
        let id = self.propor(p)?;
        if let Some(x) = self.propostas.iter_mut().find(|x| x.id == id) {
            x.agente = agente;
        }
        Ok(id)
    }

    pub fn propor_zerar_de(&mut self, agente: Option<(String, String)>) -> Result<u64, String> {
        let id = self.propor_zerar()?;
        if let Some(x) = self.propostas.iter_mut().find(|x| x.id == id) {
            x.agente = agente;
        }
        Ok(id)
    }

    /// r61: a ordem do simulador nasceu de um pedido do agente?
    pub fn ordem_do_agente(&self, broker_id: &str) -> bool {
        self.propostas.iter().any(|p| p.agente.is_some() && p.broker_id.as_deref() == Some(broker_id))
    }

    /// r61: confere um pedido contra limites dados (os do agente), além
    /// dos limites da mesa (que valem de novo na aprovação).
    pub fn cabe(&self, p: &Pedido, max_ordem: i64, max_posicao: i64) -> Result<(), String> {
        let lado = lado_de(&p.lado)?;
        if p.qtd_sats > max_ordem {
            return Err(format!("quantidade acima do limite por ordem do agente ({} {})", fmt_qtd(max_ordem), self.base));
        }
        let (alta, baixa) = self.exposicao_com(lado, p.qtd_sats);
        if alta.abs() > max_posicao || baixa.abs() > max_posicao {
            return Err(format!("passaria da posição máxima do agente ({} {}), contando as ordens abertas",
                               fmt_qtd(max_posicao), self.base));
        }
        Ok(())
    }

    /// r61: resultado total (realizado + aberto, sem custos) em micros.
    pub fn resultado_total_micros(&self) -> i64 {
        agora(self.broker.equity_micros()).unwrap_or(SALDO_INICIAL) - SALDO_INICIAL
    }

    /// r61: estado de uma proposta e a ordem do simulador, se houver.
    pub fn estado_proposta(&self, id: u64) -> Option<(String, Option<String>)> {
        self.propostas.iter().find(|p| p.id == id)
            .map(|p| (p.estado.nome().to_string(), p.broker_id.clone()))
    }

    /// r61: parada geral: recusa as propostas do agente que esperam.
    pub fn recusar_do_agente(&mut self) -> u32 {
        let mut n = 0;
        for p in self.propostas.iter_mut() {
            if p.agente.is_some() && p.estado == Estado::Proposta {
                p.estado = Estado::Recusada;
                p.motivo = Some("parada geral".into());
                n += 1;
            }
        }
        n
    }

    fn pendente(&mut self, id: u64) -> Result<&mut Proposta, String> {
        let p = self.propostas.iter_mut().find(|p| p.id == id)
            .ok_or_else(|| format!("proposta {id} não existe"))?;
        if p.estado != Estado::Proposta {
            return Err(format!("proposta {id} já foi decidida ({})", p.estado.nome()));
        }
        Ok(p)
    }

    /// Aprovação do operador (botão na tela): só então vai ao simulador.
    pub fn aprovar(&mut self, id: u64) -> Result<String, String> {
        let (lado, qtd, tipo, preco) = {
            let p = self.pendente(id)?;
            (p.lado, p.qtd, p.tipo, p.preco)
        };
        if let Err(e) = self.conferir_limites(lado, qtd) {
            let p = self.pendente(id)?;
            p.estado = Estado::Barrada;
            p.motivo = Some(e.clone());
            return Err(e);
        }
        let spec = match (tipo, preco) {
            (Tipo::Mercado, _) => OrderSpec::market(),
            (Tipo::Limite, Some(x)) => OrderSpec::limit(x),
            (Tipo::Stop, Some(x)) => OrderSpec::stop_limit(x, x),
            _ => return Err("proposta sem preço".into()),
        };
        let req = OrderRequest {
            client_id: format!("mesa-{id}"),
            symbol: self.simbolo.clone(),
            side: lado,
            quantity: qtd,
            spec,
        };
        let ack = agora(self.broker.submit(&req)).map_err(|e| format!("simulador: {e}"))?;
        let bid = ack.broker_id.unwrap_or_default();
        let p = self.pendente(id)?;
        p.estado = Estado::Enviada;
        p.broker_id = Some(bid.clone());
        Ok(bid)
    }

    pub fn recusar(&mut self, id: u64) -> Result<(), String> {
        let p = self.pendente(id)?;
        p.estado = Estado::Recusada;
        Ok(())
    }

    /// Cancela uma ordem já no simulador (vale depois da latência).
    pub fn cancelar(&mut self, broker_id: &str) -> Result<(), String> {
        agora(self.broker.cancel(broker_id)).map_err(|e| format!("simulador: {e}"))
    }

    pub fn cancelar_todas(&mut self) -> u32 {
        agora(self.broker.cancel_all(None)).unwrap_or(0)
    }

    /// Zerar a posição também é uma proposta: aparece para aprovação.
    pub fn propor_zerar(&mut self) -> Result<u64, String> {
        let (net, _) = self.posicao();
        if net == 0 {
            return Err("sem posição para zerar".into());
        }
        let lado = if net > 0 { "venda" } else { "compra" };
        // zerar nunca aumenta a exposição; o limite por ordem não se aplica
        let lim = self.limites;
        self.limites.max_ordem_sats = self.limites.max_ordem_sats.max(net.abs());
        let r = self.propor(&Pedido { lado: lado.into(), qtd_sats: net.abs(),
                                      tipo: Tipo::Mercado, preco_micros: None });
        self.limites = lim;
        r
    }

    pub fn json(&self) -> Value {
        let (net, pm) = self.posicao();
        let (realizado, custos) = self.broker.pnl();
        let patrimonio = agora(self.broker.equity_micros()).unwrap_or(SALDO_INICIAL);
        let total = patrimonio - SALDO_INICIAL;
        let aberto = total - (realizado - custos);
        let propostas: Vec<Value> = self.propostas.iter().rev().take(50).map(|p| json!({
            "id": p.id,
            "lado": lado_nome(p.lado),
            "qtd_sats": p.qtd,
            "tipo": p.tipo.nome(),
            "preco_micros": p.preco,
            "criada_ms": p.criada_ms,
            "estado": p.estado.nome(),
            "aguardando": p.estado == Estado::Proposta,
            "motivo": p.motivo,
            "ordem": p.broker_id,
            "agente": p.agente.as_ref().map(|(id, razao)| json!({"pedido": id, "razao": razao})),
        })).collect();
        let mut ordens = self.ordens();
        ordens.sort_by_key(|o| std::cmp::Reverse(o.broker_id.as_deref()
            .and_then(|b| b.strip_prefix('S')).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0)));
        let ordens: Vec<Value> = ordens.iter().take(50).map(|o| json!({
            "ordem": o.broker_id,
            "proposta": o.client_id.as_deref().and_then(|c| c.strip_prefix("mesa-"))
                .and_then(|n| n.parse::<u64>().ok()),
            "lado": lado_nome(o.side),
            "tipo": match o.order_type {
                OrderType::Market => "mercado",
                OrderType::Limit => "limite",
                _ => "stop",
            },
            "qtd_sats": o.quantity,
            "executado_sats": o.filled_qty,
            "restante_sats": o.leaves_qty,
            "preco_micros": o.limit_price_micros,
            "preco_medio_micros": o.avg_price_micros,
            "status": status_nome(o.status),
            "ativa": !o.status.is_terminal(),
        })).collect();
        let fills = self.broker.fills();
        let n = fills.len();
        let execucoes: Vec<Value> = fills.iter().skip(n.saturating_sub(MAX_EXECUCOES)).rev()
            .map(|f| json!({
                "ts_ms": f.ts_ms,
                "ordem": f.broker_id,
                "lado": lado_nome(f.side),
                "preco_micros": f.price_micros,
                "qtd_sats": f.qty,
                "agrediu": f.taker,
            })).collect();
        // Preços das ordens abertas, para marcar no DOM.
        let marcas: Vec<Value> = self.ordens().iter()
            .filter(|o| !o.status.is_terminal())
            .filter_map(|o| o.limit_price_micros.or(o.stop_price_micros).map(|p| json!({
                "preco_micros": p, "lado": lado_nome(o.side), "restante_sats": o.leaves_qty,
            }))).collect();
        json!({
            "simulado": true,
            "aviso": "SIMULADO: nenhuma ordem sai daqui. Sem corretora, sem conta, sem envio real.",
            "simbolo": self.simbolo,
            "base": self.base,
            "cotacao": self.cotacao,
            "teto_sats": self.teto_sats,
            "moeda_resultado": self.moeda_resultado,
            "limites": self.limites,
            "posicao_sats": net,
            "preco_medio_micros": pm,
            "resultado_realizado_micros": realizado - custos,
            "resultado_aberto_micros": aberto,
            "resultado_total_micros": total,
            "propostas": propostas,
            "aguardando": self.propostas.iter().filter(|p| p.estado == Estado::Proposta).count(),
            "ordens": ordens,
            "execucoes": execucoes,
            "marcas_dom": marcas,
        })
    }
}

fn fmt_qtd(sats: i64) -> String {
    let s = format!("{:.8}", sats as f64 / SATS as f64);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod testes {
    use super::*;

    const T: i64 = 10_000; // 0,01 USDT

    fn livro(o: &mut OrdensSim, ts: i64, bid: i64, ask: i64) {
        o.livro(ts, true, &[(bid, 50_000_000)], &[(ask, 50_000_000)]);
    }

    fn pedido(lado: &str, qtd: i64, tipo: Tipo, preco: Option<i64>) -> Pedido {
        Pedido { lado: lado.into(), qtd_sats: qtd, tipo, preco_micros: preco }
    }

    #[test]
    fn proposta_nao_executa_sem_aprovacao() {
        let mut o = OrdensSim::novo(&Ativo::btcusdt());
        livro(&mut o, 1_000, 90_000_000_000, 90_000_010_000);
        let id = o.propor(&pedido("compra", 10_000_000, Tipo::Mercado, None)).unwrap();
        livro(&mut o, 2_000, 90_000_000_000, 90_000_010_000);
        let j = o.json();
        assert_eq!(j["posicao_sats"], 0);
        assert_eq!(j["aguardando"], 1);
        assert!(j["ordens"].as_array().unwrap().is_empty());
        assert_eq!(j["simulado"], true);
        // aprovada: vai ao simulador e executa no ask depois da latência
        o.aprovar(id).unwrap();
        livro(&mut o, 3_000, 90_000_000_000, 90_000_010_000);
        let j = o.json();
        assert_eq!(j["posicao_sats"], 10_000_000);
        assert_eq!(j["preco_medio_micros"], 90_000_010_000i64);
        assert_eq!(j["aguardando"], 0);
        // não aprova duas vezes
        assert!(o.aprovar(id).is_err());
    }

    #[test]
    fn recusar_descarta_e_limite_fica_na_fila() {
        let mut o = OrdensSim::novo(&Ativo::btcusdt());
        livro(&mut o, 1_000, 90_000_000_000, 90_000_010_000);
        let a = o.propor(&pedido("compra", 10_000_000, Tipo::Limite, Some(89_999_990_000))).unwrap();
        o.recusar(a).unwrap();
        assert!(o.aprovar(a).is_err());
        let b = o.propor(&pedido("compra", 10_000_000, Tipo::Limite, Some(90_000_000_000))).unwrap();
        o.aprovar(b).unwrap();
        livro(&mut o, 1_010, 90_000_000_000, 90_000_010_000);
        // 0,5 BTC na frente da fila: agressão de venda de 0,5 só consome a fila
        o.negocio(1_020, 90_000_000_000, 50_000_000, "sell");
        assert_eq!(o.json()["posicao_sats"], 0);
        // agressor desconhecido não consome fila
        o.negocio(1_030, 90_000_000_000, 50_000_000, "unknown");
        assert_eq!(o.json()["posicao_sats"], 0);
        // a próxima venda agressora executa a nossa ordem
        o.negocio(1_040, 90_000_000_000, 20_000_000, "sell");
        let j = o.json();
        assert_eq!(j["posicao_sats"], 10_000_000);
        assert_eq!(j["execucoes"][0]["agrediu"], false);
        assert!(j["marcas_dom"].as_array().unwrap().is_empty());
    }

    #[test]
    fn limites_barram_na_proposta_e_na_aprovacao() {
        let mut o = OrdensSim::novo(&Ativo::btcusdt());
        livro(&mut o, 1_000, 90_000_000_000, 90_000_010_000);
        assert!(o.propor(&pedido("compra", 2 * SATS, Tipo::Mercado, None)).is_err());
        assert!(o.propor(&pedido("compra", 1, Tipo::Limite, Some(90_000_000_001))).is_err());
        assert!(o.propor(&pedido("compra", 1, Tipo::Limite, None)).is_err());
        // duas propostas de 1 BTC cabem cada uma; a segunda limite de
        // compra aberta + a terceira passariam de 2 BTC
        let a = o.propor(&pedido("compra", SATS, Tipo::Limite, Some(89_000_000_000))).unwrap();
        let b = o.propor(&pedido("compra", SATS, Tipo::Limite, Some(89_000_000_000))).unwrap();
        let c = o.propor(&pedido("compra", SATS, Tipo::Limite, Some(89_000_000_000))).unwrap();
        o.aprovar(a).unwrap();
        o.aprovar(b).unwrap();
        assert!(o.aprovar(c).is_err());
        let j = o.json();
        assert_eq!(j["propostas"][0]["estado"], "barrada pelos limites");
        assert_eq!(j["marcas_dom"].as_array().unwrap().len(), 2);
        // cancelar libera espaço
        assert_eq!(o.cancelar_todas(), 2);
        livro(&mut o, 1_100, 90_000_000_000, 90_000_010_000);
        assert!(o.json()["marcas_dom"].as_array().unwrap().is_empty());
    }

    #[test]
    fn resultado_e_zerar_por_proposta() {
        let mut o = OrdensSim::novo(&Ativo::btcusdt());
        livro(&mut o, 1_000, 90_000_000_000, 90_000_010_000);
        let a = o.propor(&pedido("compra", SATS / 2, Tipo::Mercado, None)).unwrap();
        o.aprovar(a).unwrap();
        livro(&mut o, 1_010, 90_000_000_000, 90_000_010_000);
        // mercado sobe 10 USDT: meio BTC ganha 5 USDT em aberto (pelo meio)
        livro(&mut o, 2_000, 90_010_000_000, 90_010_010_000);
        let j = o.json();
        assert_eq!(j["resultado_realizado_micros"], 0);
        assert_eq!(j["resultado_aberto_micros"], 4_997_500i64);
        let z = o.propor_zerar().unwrap();
        assert_eq!(o.json()["posicao_sats"], SATS / 2); // só proposta
        o.aprovar(z).unwrap();
        livro(&mut o, 2_010, 90_010_000_000, 90_010_010_000);
        let j = o.json();
        assert_eq!(j["posicao_sats"], 0);
        // comprou 90000,01 e vendeu 90010,00 meio BTC: 4,995 USDT
        assert_eq!(j["resultado_realizado_micros"], 4_995_000i64);
        assert!(o.propor_zerar().is_err());
    }

    #[test]
    fn livro_invalido_nao_executa() {
        let mut o = OrdensSim::novo(&Ativo::btcusdt());
        livro(&mut o, 1_000, 90_000_000_000, 90_000_010_000);
        o.livro(1_001, false, &[], &[]);
        let a = o.propor(&pedido("compra", 1_000_000, Tipo::Mercado, None)).unwrap();
        o.aprovar(a).unwrap();
        o.livro(1_100, false, &[], &[]);
        assert_eq!(o.json()["posicao_sats"], 0);
    }

    #[test]
    fn limites_padrao_por_ativo() {
        let btc = Ativo::btcusdt();
        assert_eq!(limites_padrao(&btc, Some(90_000_000_000)).max_ordem_sats, SATS);
        let eth = Ativo::novo("ETHUSDT", Some("0.01"), None, None).unwrap();
        // 90 mil / 3 mil = 30 ETH
        let l = limites_padrao(&eth, Some(3_000_000_000));
        assert_eq!(l.max_ordem_sats, 30 * SATS);
        assert_eq!(l.max_posicao_sats, 60 * SATS);
        // sem preço de referência: 1 e 2 unidades
        assert_eq!(limites_padrao(&eth, None).max_ordem_sats, SATS);
        let mut o = OrdensSim::novo(&eth);
        o.trocar_ativo(&eth, Some(3_000_000_000));
        let e = o.propor(&pedido("compra", 31 * SATS, Tipo::Mercado, None)).unwrap_err();
        assert!(e.contains("30 ETH"), "{e}");
        // mesmo ativo: limites da tela ficam
        o.definir_limites(Limites { max_ordem_sats: 5 * SATS, max_posicao_sats: 5 * SATS }).unwrap();
        o.trocar_ativo(&eth, Some(3_000_000_000));
        assert_eq!(o.limites.max_ordem_sats, 5 * SATS);
        // teto: 100 vezes o padrão
        assert!(o.definir_limites(Limites { max_ordem_sats: 3001 * SATS, max_posicao_sats: SATS }).is_err());
    }
}