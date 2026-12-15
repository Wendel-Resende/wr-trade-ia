//! Estratégias de fluxo testadas na gravação da mesa (r28).
//!
//! Lê a mesma fita que a mesa carrega, linha a linha e sem olhar o futuro:
//! a leitura de agressão (rajadas, tipos, absorção) anda junto com a
//! corretora simulada do r18, e a estratégia só vê o que já aconteceu. As
//! ordens passam pelo mesmo caminho governado do backtest (risco, aprovação
//! em memória, executor, motor de ordens); nada fala com conta real.
//!
//! Resultado sobre gravação passada não é previsão nem recomendação: a fila
//! e a latência são estimativas e a nossa ordem não mexe no livro gravado.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::feed::{ReplayFeed, SimEvent};
use super::runner::{Action, Backtest};
use super::sim::{SimConfig, SimFill};
use crate::agressao::sessao::{LeituraLivro, LeituraSessao};
use crate::ativo::Ativo;
use crate::fita_texto::Linhas;
use crate::fita_mesa::{hora_linha, raw_e, validar_sessao, AcumuladorNegocios, LinhaNegocio};
use crate::governance::limits::ExecutionLimits;
use crate::governance::types::Side;
use crate::orders::{Broker, OrderSpec};
use crate::replay_livro::ReplaySessao;

pub const SIMBOLO: &str = "BTCUSDT";
const SATS: i64 = 100_000_000;
const TICK: i64 = 10_000;
const PROF_LIVRO: usize = 50;
const PONTOS_CURVA: usize = 500;
const OPERACOES_EXIBIDAS: usize = 300;
/// Sem confirmação da corretora simulada em 2 s, a ordem pendente é
/// considerada resolvida (recusada ou sem execução) e a estratégia segue.
const PENDENTE_MAX_MS: i64 = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Estrategia {
    /// Segue o saldo de agressão da janela: compra com saldo comprador acima
    /// do limiar, vende com saldo vendedor.
    SeguirSaldo,
    /// Segue a rajada grande de iniciativa (agressão que fez o preço andar).
    Iniciativa,
    /// Vai contra a agressão grande absorvida (hipótese: alguém segurou).
    AbsorcaoReversao,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Params {
    pub estrategia: Estrategia,
    /// Tamanho de cada entrada em satoshi.
    pub quantidade_sats: i64,
    /// Janela do saldo (só seguir_saldo), em segundos.
    pub janela_s: i64,
    /// Saldo mínimo da janela para entrar (só seguir_saldo), em satoshi.
    pub limiar_sats: i64,
    /// Só marcas com tamanho grande (iniciativa e absorção).
    pub so_grande: bool,
    /// Absorção: só com parede visível no livro.
    pub so_parede: bool,
    pub alvo_ticks: i64,
    pub stop_ticks: i64,
    pub tempo_max_s: i64,
    /// Espera depois de cada saída antes de nova entrada.
    pub pausa_s: i64,
    pub latencia_ms: i64,
    /// Custo por lado em pontos-base do nocional (Binance spot: 10).
    pub taxa_bps: i64,
    /// r46: o alvo usado é no mínimo esta porcentagem do custo de ida e
    /// volta (em passos de preço). 200 = alvo de pelo menos 2× o custo;
    /// 0 desliga e usa `alvo_ticks` como veio.
    #[serde(default = "padrao_alvo_custo")]
    pub alvo_min_custo_pct: i64,
    /// r46: o stop usado é no mínimo esta porcentagem do custo de ida e
    /// volta. 100 = stop de pelo menos 1× o custo; 0 desliga.
    #[serde(default = "padrao_stop_custo")]
    pub stop_min_custo_pct: i64,
    /// r46: não abre posição nova quando falta menos de `tempo_max_s` para
    /// o fim da gravação, para não terminar com operação aberta.
    #[serde(default = "padrao_sim")]
    pub sem_entrada_no_fim: bool,
}

fn padrao_alvo_custo() -> i64 { 200 }
fn padrao_stop_custo() -> i64 { 100 }
fn padrao_sim() -> bool { true }

impl Default for Params {
    fn default() -> Self {
        Self {
            estrategia: Estrategia::SeguirSaldo,
            quantidade_sats: 1_000_000, // 0,01 BTC
            janela_s: 10,
            limiar_sats: 500_000_000, // 5 BTC
            so_grande: true,
            so_parede: false,
            alvo_ticks: 1_000, // 10 USDT
            stop_ticks: 1_000,
            tempo_max_s: 60,
            pausa_s: 5,
            latencia_ms: 20,
            taxa_bps: 10,
            alvo_min_custo_pct: padrao_alvo_custo(),
            stop_min_custo_pct: padrao_stop_custo(),
            sem_entrada_no_fim: padrao_sim(),
        }
    }
}

impl Params {
    pub fn validar(&self) -> Result<(), String> {
        let faixa = |nome: &str, v: i64, lo: i64, hi: i64| {
            if v < lo || v > hi { Err(format!("{nome} fora de {lo}..{hi}: {v}")) } else { Ok(()) }
        };
        faixa("quantidade_sats", self.quantidade_sats, 1_000, 10_000_000)?;
        faixa("janela_s", self.janela_s, 1, 600)?;
        faixa("limiar_sats", self.limiar_sats, 1, 100_000 * SATS)?;
        faixa("alvo_ticks", self.alvo_ticks, 1, 1_000_000)?;
        faixa("stop_ticks", self.stop_ticks, 1, 1_000_000)?;
        faixa("tempo_max_s", self.tempo_max_s, 1, 86_400)?;
        faixa("pausa_s", self.pausa_s, 0, 86_400)?;
        faixa("latencia_ms", self.latencia_ms, 0, 5_000)?;
        faixa("taxa_bps", self.taxa_bps, 0, 100)?;
        faixa("alvo_min_custo_pct", self.alvo_min_custo_pct, 0, 10_000)?;
        faixa("stop_min_custo_pct", self.stop_min_custo_pct, 0, 10_000)?;
        Ok(())
    }

    /// Alvo e stop em passos que valem de fato, dado o custo de ida e volta
    /// em passos de preço.
    pub fn efetivos(&self, custo_rt_ticks: i64) -> (i64, i64) {
        let piso = |pct: i64| if pct > 0 { (custo_rt_ticks * pct + 99) / 100 } else { 0 };
        (self.alvo_ticks.max(piso(self.alvo_min_custo_pct)),
         self.stop_ticks.max(piso(self.stop_min_custo_pct)))
    }
}

/// Uma operação pedida pela estratégia (entrada e saída).
#[derive(Debug, Clone)]
struct Pedido {
    entrada_ms: i64,
    motivo_entrada: String,
    saida_ms: Option<i64>,
    motivo_saida: Option<String>,
    /// r53: maior avanço a favor e maior recuo contra, em passos, medidos
    /// pelo último negócio contra o preço médio enquanto a posição esteve aberta.
    melhor_ticks: i64,
    pior_ticks: i64,
}

/// Operação fechada, reconstruída das execuções (preços reais da
/// simulação, com varredura parcial do livro).
#[derive(Debug, Clone, Serialize)]
pub struct Operacao {
    pub lado: &'static str,
    pub entrada_ms: i64,
    pub saida_ms: i64,
    pub qtd_sats: i64,
    pub preco_entrada_micros: i64,
    pub preco_saida_micros: i64,
    pub bruto_micros: i64,
    pub custo_micros: i64,
    pub liquido_micros: i64,
    pub motivo_entrada: String,
    pub motivo_saida: String,
    /// r53: até onde o preço foi a favor e contra antes da saída (passos).
    pub maior_avanco_ticks: i64,
    pub maior_recuo_ticks: i64,
}

fn lado_txt(s: Side) -> &'static str {
    if s == Side::Buy { "compra" } else { "venda" }
}

fn oposto(s: Side) -> Side {
    if s == Side::Buy { Side::Sell } else { Side::Buy }
}

fn fmt_btc(sats: i64) -> String {
    format!("{:.4}", sats as f64 / SATS as f64).replace('.', ",")
}

/// Estado da estratégia durante a leitura.
struct Motor {
    p: Params,
    janela: VecDeque<(i64, i64)>,
    saldo: i64,
    marcas_vistas: u64,
    pendente: Option<(i64, i64)>, // (desde, posição na hora do pedido)
    ultima_saida_ms: Option<i64>,
    pedidos: Vec<Pedido>,
    /// r34: ativo da sessão.
    simbolo: String,
    tick: i64,
    base: String,
    /// r46: alvo e stop efetivos (com o piso do custo) e fim da gravação.
    alvo: i64,
    stop: i64,
    fim_ms: i64,
}

impl Motor {
    fn novo(p: Params) -> Self {
        let (p_alvo, p_stop) = (p.alvo_ticks, p.stop_ticks);
        Self { p, janela: VecDeque::new(), saldo: 0, marcas_vistas: 0, pendente: None,
               ultima_saida_ms: None, pedidos: Vec::new(), simbolo: SIMBOLO.into(), tick: TICK, base: "BTC".into(),
               alvo: p_alvo, stop: p_stop, fim_ms: i64::MAX }
    }

    fn negocio(&mut self, n: &LinhaNegocio) {
        let q = n.qtd_sats as i64;
        let s = match n.agressor {
            "buy" => q,
            "sell" => -q,
            _ => 0, // desconhecido: fora do saldo
        };
        if s != 0 {
            self.janela.push_back((n.recep_ms, s));
            self.saldo += s;
        }
        let corte = n.recep_ms - self.p.janela_s * 1000;
        while let Some(&(t, v)) = self.janela.front() {
            if t > corte {
                break;
            }
            self.saldo -= v;
            self.janela.pop_front();
        }
    }

    /// Sinal de entrada no instante `agora`, com o que já resolveu.
    fn sinal(&mut self, leitura: &LeituraSessao) -> Option<(Side, String)> {
        let (novas, total) = leitura.marcas_desde(self.marcas_vistas);
        let mut sinal = None;
        for m in novas {
            let lado = match m.lado {
                "compra" => Side::Buy,
                "venda" => Side::Sell,
                _ => continue,
            };
            if self.p.so_grande && !m.grande {
                continue;
            }
            match (self.p.estrategia, m.tipo) {
                (Estrategia::Iniciativa, Some("iniciativa")) => {
                    sinal = Some((lado, format!("iniciativa de {} {} {}", lado_txt(lado), fmt_btc(m.quantidade_sats as i64), self.base)));
                }
                (Estrategia::AbsorcaoReversao, Some("absorvida")) => {
                    if self.p.so_parede && m.livro != Some(LeituraLivro::Parede) {
                        continue;
                    }
                    sinal = Some((oposto(lado), format!("{} {} {} absorvida", lado_txt(lado), fmt_btc(m.quantidade_sats as i64), self.base)));
                }
                _ => {}
            }
        }
        self.marcas_vistas = total;
        if self.p.estrategia == Estrategia::SeguirSaldo && self.saldo.abs() >= self.p.limiar_sats {
            let lado = if self.saldo > 0 { Side::Buy } else { Side::Sell };
            sinal = Some((lado, format!("saldo de {} {} em {} s", fmt_btc(self.saldo), self.base, self.p.janela_s)));
        }
        sinal
    }
}

fn limites(p: &Params, simbolo: &str) -> ExecutionLimits {
    ExecutionLimits {
        max_qty_per_order: p.quantidade_sats,
        max_position_per_symbol: p.quantidade_sats,
        max_daily_loss_micros: i64::MAX / 4,
        max_orders_per_minute: u32::MAX,
        allowed_symbols: vec![simbolo.into()],
        session_start: "00:00".into(),
        session_end: "23:59".into(),
        utc_offset_minutes: 0,
        allow_weekends: true,
    }
}

/// Roda a estratégia na fita (até `ate` linhas; `None` = fita inteira).
/// Sessão bloqueada devolve `Err` com os motivos.
pub fn backtest_fita(fita: &(impl Linhas + ?Sized), meta: &Value, ate: Option<usize>, p: &Params) -> Result<Value, String> {
    p.validar()?;
    let mut bloqueios = validar_sessao(fita, meta);
    let ativo = Ativo::da_meta(meta).map_err(|e| format!("sessão bloqueada: {e}"))?;
    let mut acc = AcumuladorNegocios::com_tick(ativo.tick_micros);
    let negocios: Vec<Option<LinhaNegocio>> = (0..fita.total())
        .map(|n| acc.acumular(&fita.linha(n), n + 1, &mut bloqueios))
        .collect();
    if !bloqueios.is_empty() {
        return Err(format!("sessão bloqueada: {}", bloqueios.join("; ")));
    }
    let ate = ate.unwrap_or(fita.total()).min(fita.total());
    // primeiro preço conhecido só para o custo por BTC (taxa sobre nocional)
    let preco_ref = negocios[..ate].iter().flatten().map(|n| n.preco_micros).next();
    let custo_por_btc = preco_ref.map(|x| x / 10_000 * p.taxa_bps).unwrap_or(0);
    // r46: fim da parte lida (hora de recepção da última linha considerada)
    let fim_ms = (0..ate).filter_map(|i| fita.hora(i)).max().unwrap_or(i64::MAX);
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(|e| format!("backtest: {e}"))?;
    rt.block_on(rodar(fita, &negocios, ate, p.clone(), custo_por_btc, ativo, preco_ref.unwrap_or(0), fim_ms))
}

async fn rodar(fita: &(impl Linhas + ?Sized), negocios: &[Option<LinhaNegocio>], ate: usize, p: Params,
               custo_por_btc: i64, ativo: Ativo, preco_ref: i64, fim_ms: i64) -> Result<Value, String> {
    let cfg = SimConfig {
        symbol: ativo.simbolo.clone(),
        latency_ms: p.latencia_ms,
        value_per_point: 1.0,
        qty_scale: SATS,
        fee_per_contract_micros: custo_por_btc,
        initial_equity_micros: 100_000_000_000, // 100 mil USDT simulados
    };
    let mut bt = Backtest::new(cfg, limites(&p, &ativo.simbolo)).map_err(|e| e.to_string())?;
    let mut feed = ReplayFeed::new(PROF_LIVRO).com_ativo(ativo.clone());
    let mut replay = ReplaySessao::novo(usize::MAX, 12).com_ativo(ativo.clone());
    let mut leitura = ativo.leitura("backtest", preco_ref);
    let mut motor = Motor::novo(p.clone());
    motor.simbolo = ativo.simbolo.clone();
    motor.tick = ativo.tick_micros;
    motor.base = ativo.base.clone();
    // r46: custo de ida e volta em passos de preço (taxa sobre o nocional nos
    // dois lados) e piso do alvo e do stop
    let custo_rt_ticks = (2 * custo_por_btc + ativo.tick_micros - 1) / ativo.tick_micros.max(1);
    let (alvo, stop) = p.efetivos(custo_rt_ticks);
    motor.alvo = alvo;
    motor.stop = stop;
    motor.fim_ms = fim_ms;
    let mut curva: Vec<[i64; 2]> = Vec::new();
    let mut ultimo_seg: Option<i64> = None;
    let mut agora = 0i64;
    let mut ultimo_preco: Option<i64> = None;
    for n in 0..ate {
        let v = &*fita.linha(n);
        let tipo = v.get("tipo").and_then(Value::as_str).unwrap_or("");
        replay.alimentar(v, (n + 1) as u64);
        if matches!(tipo, "snapshot" | "depth") {
            if let Some(e) = raw_e(v) {
                leitura.relogio(e);
            }
        }
        if let Some(h) = hora_linha(v) {
            agora = agora.max(h);
        }
        for ev in feed.push_line(v) {
            bt.feed(&ev).await.map_err(|e| e.to_string())?;
            if let SimEvent::Trade { price, .. } = ev {
                ultimo_preco = Some(price);
            }
        }
        let Some(neg) = negocios[n].as_ref().filter(|x| x.conta) else { continue };
        leitura.registrar(&neg.para_sessao(), Some(&replay.livro));
        motor.negocio(neg);
        // curva de patrimônio: um ponto por segundo de recepção
        let seg = agora.div_euclid(1000);
        if ultimo_seg != Some(seg) {
            ultimo_seg = Some(seg);
            let eq = bt.broker.equity_micros().await.unwrap_or(0);
            curva.push([agora, eq]);
        }
        decidir(&mut bt, &mut motor, &leitura, agora, ultimo_preco).await?;
    }
    // r46: posição que sobrou no fim: avaliada a mercado no último negócio,
    // separada das operações fechadas (não entra em acertos)
    let pos = bt.broker.position(&motor.simbolo).await.map_err(|e| e.to_string())?;
    let rel = bt.finish().await.map_err(|e| e.to_string())?;
    let eq_final = rel.final_equity_micros;
    curva.push([agora, eq_final]);
    let ops = operacoes(&rel.fills, &motor.pedidos, custo_por_btc);
    let aberta = aberta_no_fim(&rel.fills, pos.net_qty, ultimo_preco, custo_por_btc,
                               motor.pedidos.last());
    let ef = Efetivos { alvo, stop, custo_rt_ticks };
    Ok(resumo(&p, &rel, ops, curva, ate, fita.total(), custo_por_btc, &ef, aberta))
}

async fn decidir(bt: &mut Backtest, motor: &mut Motor, leitura: &LeituraSessao, agora: i64,
                 ultimo: Option<i64>) -> Result<(), String> {
    let pos = bt.broker.position(&motor.simbolo).await.map_err(|e| e.to_string())?;
    if let Some((desde, pos_pedido)) = motor.pendente {
        if pos.net_qty == pos_pedido && agora - desde < PENDENTE_MAX_MS {
            // ainda esperando a ordem; marcas que resolverem aqui são
            // descartadas para não entrar atrasado
            let _ = motor.sinal(leitura);
            return Ok(());
        }
        motor.pendente = None;
        if pos.net_qty == pos_pedido && pos_pedido == 0 {
            // entrada sem execução: o pedido não vira operação
            if let Some(ult) = motor.pedidos.last() {
                if ult.saida_ms.is_none() {
                    motor.pedidos.pop();
                }
            }
        }
    }
    let sinal = motor.sinal(leitura);
    if pos.net_qty != 0 {
        let (Some(avg), Some(px)) = (pos.avg_price_micros, ultimo) else { return Ok(()) };
        let longo = pos.net_qty > 0;
        let tick = motor.tick;
        let ticks = if longo { (px - avg) / tick } else { (avg - px) / tick };
        let desde = motor.pedidos.last().map(|x| x.entrada_ms).unwrap_or(agora);
        if let Some(ult) = motor.pedidos.last_mut().filter(|x| x.saida_ms.is_none()) {
            ult.melhor_ticks = ult.melhor_ticks.max(ticks);
            ult.pior_ticks = ult.pior_ticks.min(ticks);
        }
        let motivo = if ticks >= motor.alvo {
            Some("alvo")
        } else if -ticks >= motor.stop {
            Some("stop")
        } else if agora - desde >= motor.p.tempo_max_s * 1000 {
            Some("tempo")
        } else {
            None
        };
        if let Some(m) = motivo {
            let lado = if longo { Side::Sell } else { Side::Buy };
            motor.pendente = Some((agora, pos.net_qty));
            if let Some(ult) = motor.pedidos.last_mut() {
                ult.saida_ms = Some(agora);
                ult.motivo_saida = Some(m.into());
            }
            bt.act(Action::Propose {
                side: lado,
                quantity: pos.net_qty.abs(),
                spec: OrderSpec::market(),
                rationale: format!("saída por {m}"),
            })
            .await
            .map_err(|e| e.to_string())?;
            motor.ultima_saida_ms = Some(agora);
        }
        return Ok(());
    }
    if motor.ultima_saida_ms.is_some_and(|t| agora - t < motor.p.pausa_s * 1000) {
        return Ok(());
    }
    // r46: perto do fim da gravação não abre posição que não teria como fechar
    if motor.p.sem_entrada_no_fim && motor.fim_ms - agora < motor.p.tempo_max_s * 1000 {
        let _ = sinal;
        return Ok(());
    }
    if let Some((lado, motivo)) = sinal {
        motor.pendente = Some((agora, 0));
        motor.pedidos.push(Pedido { entrada_ms: agora, motivo_entrada: motivo.clone(),
                                    saida_ms: None, motivo_saida: None,
                                    melhor_ticks: 0, pior_ticks: 0 });
        bt.act(Action::Propose {
            side: lado,
            quantity: motor.p.quantidade_sats,
            spec: OrderSpec::market(),
            rationale: motivo,
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Operações fechadas pelas execuções: a operação fecha quando a posição
/// volta a zero. Os motivos vêm dos pedidos, na mesma ordem.
fn operacoes(fills: &[SimFill], pedidos: &[Pedido], custo_por_btc: i64) -> Vec<Operacao> {
    let mut out = Vec::new();
    let mut pos = 0i64;
    let (mut ent_val, mut ent_q, mut sai_val, mut sai_q) = (0i128, 0i64, 0i128, 0i64);
    let mut ini = 0i64;
    let mut lado = Side::Buy;
    for f in fills {
        let s = if f.side == Side::Buy { f.qty } else { -f.qty };
        if pos == 0 {
            ini = f.ts_ms;
            lado = f.side;
            ent_val = 0;
            ent_q = 0;
            sai_val = 0;
            sai_q = 0;
        }
        if f.side == lado {
            ent_val += f.price_micros as i128 * f.qty as i128;
            ent_q += f.qty;
        } else {
            sai_val += f.price_micros as i128 * f.qty as i128;
            sai_q += f.qty;
        }
        pos += s;
        if pos == 0 && ent_q > 0 && sai_q == ent_q {
            let pe = (ent_val / ent_q as i128) as i64;
            let ps = (sai_val / sai_q as i128) as i64;
            let bruto = if lado == Side::Buy { sai_val - ent_val } else { ent_val - sai_val };
            let bruto = (bruto / SATS as i128) as i64;
            let custo = ((custo_por_btc as i128 * (ent_q + sai_q) as i128) / SATS as i128) as i64;
            let ped = pedidos.get(out.len());
            out.push(Operacao {
                lado: lado_txt(lado),
                entrada_ms: ini,
                saida_ms: f.ts_ms,
                qtd_sats: ent_q,
                preco_entrada_micros: pe,
                preco_saida_micros: ps,
                bruto_micros: bruto,
                custo_micros: custo,
                liquido_micros: bruto - custo,
                motivo_entrada: ped.map(|x| x.motivo_entrada.clone()).unwrap_or_default(),
                motivo_saida: ped.and_then(|x| x.motivo_saida.clone()).unwrap_or_default(),
                maior_avanco_ticks: ped.map(|x| x.melhor_ticks).unwrap_or(0),
                maior_recuo_ticks: ped.map(|x| -x.pior_ticks).unwrap_or(0),
            });
        }
    }
    out
}

/// r46: alvo, stop e custo de ida e volta que valeram, em passos de preço.
struct Efetivos {
    alvo: i64,
    stop: i64,
    custo_rt_ticks: i64,
}

/// r46: posição aberta no fim da gravação, avaliada no último negócio.
#[derive(Debug, Clone, Serialize)]
pub struct Aberta {
    pub lado: &'static str,
    pub entrada_ms: i64,
    pub qtd_sats: i64,
    pub preco_entrada_micros: i64,
    pub ultimo_preco_micros: Option<i64>,
    /// Resultado a mercado, sem custos (None sem negócio para avaliar).
    pub bruto_micros: Option<i64>,
    /// Custo de entrada já pago mais o de saída estimado.
    pub custo_micros: i64,
    pub liquido_micros: Option<i64>,
    pub motivo_entrada: String,
}

fn aberta_no_fim(fills: &[SimFill], net: i64, ultimo: Option<i64>, custo_por_btc: i64,
                 pedido: Option<&Pedido>) -> Option<Aberta> {
    if net == 0 {
        return None;
    }
    // trecho aberto: execuções desde a última vez que a posição zerou
    let mut pos = 0i64;
    let mut ini = 0usize;
    for (i, f) in fills.iter().enumerate() {
        pos += if f.side == Side::Buy { f.qty } else { -f.qty };
        if pos == 0 {
            ini = i + 1;
        }
    }
    let lado = if net > 0 { Side::Buy } else { Side::Sell };
    let (mut val, mut q, mut t0) = (0i128, 0i64, 0i64);
    for f in fills[ini..].iter().filter(|f| f.side == lado) {
        if q == 0 {
            t0 = f.ts_ms;
        }
        val += f.price_micros as i128 * f.qty as i128;
        q += f.qty;
    }
    if q == 0 {
        return None;
    }
    let pe = (val / q as i128) as i64;
    let qtd = net.abs();
    let bruto = ultimo.map(|px| {
        let d = if net > 0 { px - pe } else { pe - px };
        ((d as i128 * qtd as i128) / SATS as i128) as i64
    });
    let custo = ((custo_por_btc as i128 * 2 * qtd as i128) / SATS as i128) as i64;
    Some(Aberta {
        lado: lado_txt(lado),
        entrada_ms: t0,
        qtd_sats: qtd,
        preco_entrada_micros: pe,
        ultimo_preco_micros: ultimo,
        bruto_micros: bruto,
        custo_micros: custo,
        liquido_micros: bruto.map(|b| b - custo),
        motivo_entrada: pedido.filter(|x| x.saida_ms.is_none())
            .map(|x| x.motivo_entrada.clone()).unwrap_or_default(),
    })
}

fn decimar(c: Vec<[i64; 2]>, max: usize) -> Vec<[i64; 2]> {
    if c.len() <= max {
        return c;
    }
    let passo = c.len().div_ceil(max);
    let mut out: Vec<[i64; 2]> = c.iter().step_by(passo).copied().collect();
    if out.last() != c.last() {
        out.push(*c.last().unwrap());
    }
    out
}

fn resumo(p: &Params, rel: &super::runner::BacktestReport, ops: Vec<Operacao>, curva: Vec<[i64; 2]>,
          linhas: usize, total: usize, custo_por_btc: i64, ef: &Efetivos,
          aberta: Option<Aberta>) -> Value {
    let ganhos: i64 = ops.iter().filter(|o| o.liquido_micros > 0).map(|o| o.liquido_micros).sum();
    let perdas: i64 = ops.iter().filter(|o| o.liquido_micros < 0).map(|o| -o.liquido_micros).sum();
    let acertos = ops.iter().filter(|o| o.liquido_micros > 0).count();
    // maior queda da curva de patrimônio (pico a vale)
    let mut pico = i64::MIN;
    let mut queda = 0i64;
    for &[_, e] in &curva {
        pico = pico.max(e);
        queda = queda.max(pico - e);
    }
    let n = ops.len();
    // r46: avisos sobre o que o número não mostra sozinho
    let mut avisos: Vec<String> = Vec::new();
    if ef.alvo > p.alvo_ticks {
        avisos.push(format!("alvo subiu de {} para {} passos para ficar acima do custo de ida e volta \
                             ({} passos)", p.alvo_ticks, ef.alvo, ef.custo_rt_ticks));
    } else if ef.custo_rt_ticks > 0 && ef.alvo <= ef.custo_rt_ticks {
        avisos.push(format!("o alvo ({} passos) não cobre o custo de ida e volta ({} passos): \
                             cada alvo atingido ainda perde dinheiro", ef.alvo, ef.custo_rt_ticks));
    }
    if ef.stop > p.stop_ticks {
        avisos.push(format!("stop subiu de {} para {} passos (piso pelo custo)", p.stop_ticks, ef.stop));
    }
    // r53: por que as operações terminaram, e até onde o preço foi a favor
    let conta = |m: &str| ops.iter().filter(|o| o.motivo_saida == m).count();
    let (por_alvo, por_stop, por_tempo) = (conta("alvo"), conta("stop"), conta("tempo"));
    let mut avancos: Vec<i64> = ops.iter().map(|o| o.maior_avanco_ticks).collect();
    avancos.sort_unstable();
    let avanco_mediano = if avancos.is_empty() { None } else { Some(avancos[avancos.len() / 2]) };
    if n >= 5 && por_tempo * 100 >= n * 80 {
        avisos.push(format!("{por_tempo} de {n} operações saíram pelo tempo máximo ({} s) sem chegar ao alvo \
                             nem ao stop; o avanço a favor mediano foi {} passos, para um alvo de {} passos. \
                             O resultado mede sobretudo o tempo máximo, não o alvo", p.tempo_max_s,
                            avanco_mediano.unwrap_or(0), ef.alvo));
    }
    if let Some(a) = &aberta {
        avisos.push(format!("a gravação terminou com uma {} aberta; ela aparece em separado, \
                             avaliada no último negócio, e não entra em operações nem acertos", a.lado));
    }
    let liq = rel.realized_micros - rel.fees_micros;
    let liq_com_aberta = match &aberta {
        None => Some(liq),
        // custo de entrada já está em fees; falta o de saída (metade)
        Some(a) => a.bruto_micros.map(|b| liq + b - a.custo_micros / 2),
    };
    let marcas: Vec<Value> = rel.fills.iter().rev().take(2_000).rev()
        .map(|f| json!({"ts_ms": f.ts_ms, "lado": lado_txt(f.side), "preco_micros": f.price_micros,
                        "qtd_sats": f.qty, "taker": f.taker}))
        .collect();
    json!({
        "estado": "ok",
        "params": p,
        "linhas_lidas": linhas,
        "linhas_na_fita": total,
        "resumo": {
            "operacoes": n,
            "acertos": acertos,
            "taxa_acerto_pct": if n > 0 { (acertos as f64 * 1000.0 / n as f64).round() / 10.0 } else { 0.0 },
            "resultado_bruto_micros": rel.realized_micros,
            "custos_micros": rel.fees_micros,
            "resultado_liquido_micros": rel.realized_micros - rel.fees_micros,
            "patrimonio_final_micros": rel.final_equity_micros,
            "posicao_final_sats": rel.final_position,
            "maior_queda_micros": queda,
            "fator_lucro": if perdas > 0 { Some((ganhos as f64 / perdas as f64 * 100.0).round() / 100.0) } else { None },
            "custo_por_btc_micros": custo_por_btc,
            "custo_ida_volta_ticks": ef.custo_rt_ticks,
            "alvo_efetivo_ticks": ef.alvo,
            "stop_efetivo_ticks": ef.stop,
            "resultado_liquido_com_aberta_micros": liq_com_aberta,
            "saidas_por_motivo": {"alvo": por_alvo, "stop": por_stop, "tempo": por_tempo,
                                  "outro": n - por_alvo - por_stop - por_tempo},
            "avanco_mediano_ticks": avanco_mediano,
            "propostas": rel.proposals,
            "recusadas_risco": rel.rejected_by_risk,
            "bloqueios": rel.blocked.len(),
            "conflitos": rel.conflicts.len(),
        },
        "avisos": avisos,
        "operacao_aberta": aberta,
        "bloqueios": rel.blocked.iter().take(20).collect::<Vec<_>>(),
        "conflitos": rel.conflicts.iter().take(20).collect::<Vec<_>>(),
        "operacoes": ops.iter().rev().take(OPERACOES_EXIBIDAS).rev().collect::<Vec<_>>(),
        "execucoes": marcas,
        "curva": decimar(curva, PONTOS_CURVA),
        "aviso": "resultado sobre a gravação passada, não é previsão nem recomendação; \
                  fila, latência e custo são estimativas; a ordem simulada não mexe no livro gravado; \
                  nada foi enviado a corretora",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(hora: i64, bid: &str, ask: &str, id: u64) -> Value {
        json!({"tipo": "snapshot", "received_local_ms": hora, "last_update_id": id,
               "bids": [[bid, "50.0"]], "asks": [[ask, "50.0"]]})
    }

    fn meta(f: &[Value]) -> Value {
        let conta = |t: &str| f.iter().filter(|v| v["tipo"] == t).count();
        let horas: Vec<i64> = f.iter().filter_map(hora_linha).collect();
        let (ini, fim) = (*horas.iter().min().unwrap(), *horas.iter().max().unwrap());
        json!({"inicio_ms": ini, "fim_coleta_ms": fim, "duracao_ms": fim - ini,
               "mensagens": conta("depth") + conta("trade") + conta("snapshot"),
               "depths": conta("depth"), "trades": conta("trade"), "snapshots": conta("snapshot")})
    }

    /// Comportamento de antes do r46 (sem piso de custo nem trava do fim),
    /// para os testes que medem a mecânica de entrada e saída.
    fn antigo() -> Params {
        Params { alvo_min_custo_pct: 0, stop_min_custo_pct: 0, sem_entrada_no_fim: false,
                 ..Default::default() }
    }

    fn rodar_t(f: &[Value], ate: Option<usize>, p: &Params) -> Result<Value, String> {
        backtest_fita(f, &meta(f), ate, p)
    }

    fn trade(t: i64, hora: i64, p: &str, q: &str, m: bool) -> Value {
        json!({"tipo": "trade", "received_local_ms": hora,
               "raw": {"e": "trade", "E": hora, "t": t, "p": p, "q": q, "T": hora, "m": m}})
    }

    /// Saldo comprador forte e o preço sobe 20 USDT: seguir_saldo compra e
    /// sai no alvo.
    fn fita_alta() -> Vec<Value> {
        let mut f = vec![snap(1_000_000, "90000.00", "90000.01", 1)];
        let (mut t, mut h) = (1, 1_000_000);
        for i in 0..30 {
            h += 100;
            f.push(trade(t, h, "90000.01", "0.50000000", false));
            t += 1;
            if i % 10 == 9 {
                f.push(snap(h, "90000.00", "90000.01", 1 + t as u64));
            }
        }
        // o preço sobe: livro novo a 90020
        h += 100;
        f.push(snap(h, "90020.00", "90020.01", 1000));
        for _ in 0..5 {
            h += 100;
            f.push(trade(t, h, "90020.00", "0.01000000", true));
            t += 1;
        }
        f.push(json!({"tipo": "fim_coleta", "received_local_ms": h + 1000}));
        f
    }

    #[test]
    fn seguir_saldo_entra_e_sai_no_alvo() {
        let p = Params { limiar_sats: 5 * SATS, latencia_ms: 0, ..antigo() };
        let r = rodar_t(&fita_alta(), None, &p).unwrap();
        let s = &r["resumo"];
        assert_eq!(s["operacoes"], 1, "{r}");
        let op = &r["operacoes"][0];
        assert_eq!(op["lado"], "compra");
        assert_eq!(op["motivo_saida"], "alvo");
        assert!(op["motivo_entrada"].as_str().unwrap().starts_with("saldo de"));
        // entrou no ask (90000,01), saiu no bid novo (90020,00)
        assert_eq!(op["preco_entrada_micros"], 90_000_010_000i64);
        assert_eq!(op["preco_saida_micros"], 90_020_000_000i64);
        // bruto = 19,99 USDT × 0,01 BTC
        assert_eq!(op["bruto_micros"], 199_900);
        assert_eq!(s["resultado_bruto_micros"], op["bruto_micros"]);
        // custo: 10 bps por lado sobre 90000 × 0,01 BTC × 2
        assert_eq!(op["custo_micros"], 1_800_000);
        assert_eq!(s["custos_micros"], op["custo_micros"]);
        assert_eq!(s["posicao_final_sats"], 0);
        assert_eq!(s["conflitos"], 0);
        assert!(r["aviso"].as_str().unwrap().contains("não é previsão"));
    }

    #[test]
    fn sem_saldo_suficiente_nao_entra_e_corte_nao_ve_o_futuro() {
        let p = Params { limiar_sats: 50 * SATS, ..antigo() };
        let r = rodar_t(&fita_alta(), None, &p).unwrap();
        assert_eq!(r["resumo"]["operacoes"], 0);
        assert_eq!(r["resumo"]["propostas"], 0);
        // corte antes da alta: entra mas não sai (posição aberta no fim)
        let p = Params { limiar_sats: 5 * SATS, latencia_ms: 0, ..antigo() };
        let r = rodar_t(&fita_alta(), Some(20), &p).unwrap();
        assert_eq!(r["linhas_lidas"], 20);
        assert_eq!(r["resumo"]["operacoes"], 0);
        assert_eq!(r["resumo"]["posicao_final_sats"], 1_000_000);
    }

    #[test]
    fn stop_e_params_invalidos() {
        // mesma entrada comprada, mas o preço cai 20 USDT: sai no stop
        let mut f = fita_alta();
        for v in f.iter_mut() {
            if v["tipo"] == "snapshot" && v["last_update_id"] == 1000 {
                *v = snap(v["received_local_ms"].as_i64().unwrap(), "89980.00", "89980.01", 1000);
            }
            if v["raw"]["p"] == "90020.00" {
                v["raw"]["p"] = json!("89980.00");
            }
        }
        let p = Params { limiar_sats: 5 * SATS, latencia_ms: 0, alvo_ticks: 100_000, stop_ticks: 500, ..antigo() };
        let r = rodar_t(&f, None, &p).unwrap();
        assert_eq!(r["operacoes"][0]["motivo_saida"], "stop", "{r}");
        assert!(r["resumo"]["resultado_liquido_micros"].as_i64().unwrap() < 0);
        assert!(r["resumo"]["maior_queda_micros"].as_i64().unwrap() > 0);
        let ruim = Params { quantidade_sats: 0, ..Default::default() };
        assert!(rodar_t(&f, None, &ruim).is_err());
    }

    /// Rajada grande de compra no meio de negócios pequenos: as estratégias
    /// de marca entram só quando a rajada resolve (sem olhar o futuro).
    #[test]
    fn estrategias_de_marca_usam_a_rajada_resolvida() {
        let mut f = vec![snap(1_000_000, "89999.99", "90000.00", 1)];
        let (mut t, mut h) = (1i64, 1_000_000i64);
        for i in 0..300 {
            h += 50;
            let (p, m) = if i % 2 == 0 { ("90000.00", false) } else { ("89999.99", true) };
            f.push(trade(t, h, p, "0.00001000", m));
            t += 1;
        }
        h += 50;
        let hora_grande = h;
        f.push(trade(t, h, "90000.00", "1.50000000", false));
        t += 1;
        for _ in 0..200 {
            h += 50;
            f.push(trade(t, h, "89999.99", "0.00001000", true));
            t += 1;
        }
        f.push(json!({"tipo": "fim_coleta", "received_local_ms": h + 1000}));
        let mut entradas = Vec::new();
        for e in [Estrategia::Iniciativa, Estrategia::AbsorcaoReversao] {
            let p = Params { estrategia: e, latencia_ms: 0, tempo_max_s: 1, ..antigo() };
            let r = rodar_t(&f, None, &p).unwrap();
            for op in r["operacoes"].as_array().unwrap() {
                assert!(op["entrada_ms"].as_i64().unwrap() > hora_grande, "{op}");
                entradas.push((e, op["lado"].clone(), op["motivo_entrada"].as_str().unwrap().to_string()));
            }
        }
        // a compra grande vira uma (e só uma) das duas leituras
        assert_eq!(entradas.len(), 1, "{entradas:?}");
        let (e, lado, motivo) = &entradas[0];
        assert!(motivo.contains("1,5000 BTC"), "{motivo}");
        match e {
            Estrategia::Iniciativa => assert_eq!(lado, "compra"),
            _ => assert_eq!(lado, "venda"),
        }
    }

    #[test]
    fn fita_bloqueada_nao_roda() {
        assert!(backtest_fita(&[] as &[Value], &Value::Null, None, &Params::default()).is_err());
    }

    /// r53: preço parado com saldo comprador: as saídas são todas por tempo
    /// e o resumo diz isso, com o avanço a favor que houve.
    #[test]
    fn r53_saidas_por_tempo_viram_aviso() {
        let mut f = vec![snap(1_000_000, "90000.00", "90000.01", 1)];
        let (mut t, mut h) = (1, 1_000_000);
        for i in 0..600 {
            h += 100;
            f.push(trade(t, h, "90000.01", "0.50000000", false));
            t += 1;
            if i % 10 == 9 {
                f.push(snap(h, "90000.00", "90000.01", 1 + t as u64));
            }
        }
        f.push(json!({"tipo": "fim_coleta", "received_local_ms": h + 1000}));
        let p = Params { limiar_sats: 5 * SATS, latencia_ms: 0, tempo_max_s: 1, ..antigo() };
        let r = rodar_t(&f, None, &p).unwrap();
        let s = &r["resumo"];
        let n = s["operacoes"].as_u64().unwrap();
        assert!(n >= 5, "{r}");
        assert_eq!(s["saidas_por_motivo"]["tempo"].as_u64().unwrap(), n, "{s}");
        assert_eq!(s["saidas_por_motivo"]["alvo"], 0);
        assert!(s["avanco_mediano_ticks"].is_i64());
        let av = r["avisos"].to_string();
        assert!(av.contains(&format!("{n} de {n} operações saíram pelo tempo máximo (1 s)")), "{av}");
        assert!(r["operacoes"][0]["maior_avanco_ticks"].is_i64());
    }

    #[test]
    fn operacoes_pelas_execucoes_com_varredura() {
        let f = |ts, side, price, qty| SimFill { ts_ms: ts, broker_id: "S1".into(), side, price_micros: price, qty, taker: true };
        let fills = vec![
            f(1, Side::Sell, 100 * 1_000_000, 50),
            f(1, Side::Sell, 99 * 1_000_000, 50),
            f(5, Side::Buy, 98 * 1_000_000, 100),
        ];
        let peds = vec![Pedido { entrada_ms: 1, motivo_entrada: "x".into(),
                                 saida_ms: Some(5), motivo_saida: Some("alvo".into()),
                                 melhor_ticks: 7, pior_ticks: -3 }];
        let ops = operacoes(&fills, &peds, 0);
        assert_eq!(ops.len(), 1);
        assert_eq!((ops[0].maior_avanco_ticks, ops[0].maior_recuo_ticks), (7, 3));
        assert_eq!(ops[0].lado, "venda");
        assert_eq!(ops[0].preco_entrada_micros, 99_500_000);
        assert_eq!(ops[0].qtd_sats, 100);
        assert_eq!(ops[0].motivo_saida, "alvo");
    }

    #[test]
    fn r46_alvo_e_stop_sobem_ate_o_custo() {
        let p = Params { limiar_sats: 5 * SATS, latencia_ms: 0, sem_entrada_no_fim: false,
                         ..Default::default() };
        let r = rodar_t(&fita_alta(), None, &p).unwrap();
        let s = &r["resumo"];
        // 10 bps por lado a 90000,01: 90,00001 USDT por BTC por lado
        assert_eq!(s["custo_ida_volta_ticks"], 18_001);
        assert_eq!(s["alvo_efetivo_ticks"], 36_002);
        assert_eq!(s["stop_efetivo_ticks"], 18_001);
        let av = r["avisos"].to_string();
        assert!(av.contains("alvo subiu de 1000 para 36002"), "{av}");
        // a alta de 20 USDT não chega ao alvo: a entrada fica aberta no fim
        assert_eq!(s["operacoes"], 0);
        assert_eq!(r["operacao_aberta"]["lado"], "compra");
        // piso desligado e alvo abaixo do custo: só avisa
        let p = Params { alvo_min_custo_pct: 0, stop_min_custo_pct: 0, ..p };
        let r = rodar_t(&fita_alta(), None, &p).unwrap();
        assert_eq!(r["resumo"]["alvo_efetivo_ticks"], 1_000);
        assert!(r["avisos"].to_string().contains("não cobre o custo"), "{}", r["avisos"]);
        assert_eq!(r["operacoes"][0]["motivo_saida"], "alvo");
    }

    #[test]
    fn r46_nao_entra_perto_do_fim_da_gravacao() {
        // a gravação toda dura menos que tempo_max_s: nenhuma entrada
        let p = Params { limiar_sats: 5 * SATS, latencia_ms: 0, alvo_min_custo_pct: 0,
                         stop_min_custo_pct: 0, ..Default::default() };
        let r = rodar_t(&fita_alta(), None, &p).unwrap();
        assert_eq!(r["resumo"]["propostas"], 0, "{r}");
        assert!(r["operacao_aberta"].is_null());
        // com tempo máximo curto, entra e sai normalmente
        let p = Params { tempo_max_s: 1, ..p };
        let r = rodar_t(&fita_alta(), None, &p).unwrap();
        assert_eq!(r["resumo"]["operacoes"], 1, "{r}");
    }

    #[test]
    fn r46_posicao_aberta_no_fim_sai_em_separado() {
        let p = Params { limiar_sats: 5 * SATS, latencia_ms: 0, ..antigo() };
        let r = rodar_t(&fita_alta(), Some(20), &p).unwrap();
        let a = &r["operacao_aberta"];
        assert_eq!(a["lado"], "compra", "{r}");
        assert_eq!(a["qtd_sats"], 1_000_000);
        assert_eq!(a["preco_entrada_micros"], 90_000_010_000i64);
        assert_eq!(a["bruto_micros"], 0);
        // custo de entrada e de saída de 0,01 BTC a 10 bps
        assert_eq!(a["custo_micros"], 1_800_000);
        assert_eq!(a["liquido_micros"], -1_800_000);
        assert_eq!(r["resumo"]["acertos"], 0);
        assert!(r["avisos"].to_string().contains("terminou com uma compra aberta"));
        // líquido com a aberta = líquido fechado − custo de saída estimado
        let liq = r["resumo"]["resultado_liquido_micros"].as_i64().unwrap();
        assert_eq!(r["resumo"]["resultado_liquido_com_aberta_micros"], liq - 900_000);
    }
}
