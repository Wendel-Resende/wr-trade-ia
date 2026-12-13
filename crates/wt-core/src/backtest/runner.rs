//! Backtest pelo MESMO caminho da operação real:
//! estratégia → proposta → risco → aprovação → executor (kill switch,
//! limites, envio único) → motor de ordens → corretora simulada.
//!
//! A única diferença é a aprovação: aqui o próprio backtest faz o papel do
//! operador num banco em memória, porque não existe dinheiro nem corretora.
//! Nada deste módulo fala com conta real.

use serde::Serialize;

use super::feed::SimEvent;
use super::sim::{SimBroker, SimConfig, SimFill};
use crate::executor::GovernedExecutor;
use crate::governance::limits::ExecutionLimits;
use crate::governance::operator::OperatorDesk;
use crate::governance::policy::{PortfolioContext, RiskPolicy};
use crate::governance::store::{GovernanceStore, Role};
use crate::governance::types::*;
use crate::governance::workflow::{GovernedWorkflow, Submission};
use crate::orders::*;

/// O que a estratégia vê a cada evento.
#[derive(Debug, Clone, Serialize)]
pub struct StrategyCtx {
    pub now_ms: i64,
    pub position: i64,
    pub best_bid: Option<i64>,
    pub best_ask: Option<i64>,
    pub open_orders: Vec<Order>,
}

/// O que a estratégia pode pedir.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Propose { side: Side, quantity: i64, spec: OrderSpec, rationale: String },
    Cancel { client_id: String },
}

pub trait Strategy {
    fn on_event(&mut self, ev: &SimEvent, ctx: &StrategyCtx) -> Vec<Action>;
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BacktestReport {
    pub events: u64,
    pub proposals: u64,
    pub rejected_by_risk: u64,
    /// Propostas barradas no executor (limites, kill switch, tipo), com motivo.
    pub blocked: Vec<String>,
    pub orders: Vec<Order>,
    pub fills: Vec<SimFill>,
    pub realized_micros: i64,
    pub fees_micros: i64,
    pub final_equity_micros: i64,
    pub final_position: i64,
    /// Relatos que contradisseram a máquina de estados (deveria ser vazio).
    pub conflicts: Vec<String>,
}

pub struct Backtest {
    pub store: GovernanceStore,
    pub broker: SimBroker,
    pub limits: ExecutionLimits,
    pub policy: RiskPolicy,
    desk: OperatorDesk,
    best: (Option<i64>, Option<i64>),
    seq: u64,
    report: BacktestReport,
}

fn ms_to_utc(ms: i64) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp_millis(ms).unwrap_or_default()
}

impl Backtest {
    /// Banco em memória, kill switch liberado. Os limites por tempo de
    /// relógio de parede (propostas por hora, ordens por minuto) contam
    /// tempo real; em replay acelerado, use valores altos.
    pub fn new(cfg: SimConfig, limits: ExecutionLimits) -> Result<Self, GovernanceError> {
        let store = GovernanceStore::open(":memory:", Role::Operator)?;
        store.kill_switch_release()?;
        let policy = RiskPolicy { max_proposals_per_hour: u32::MAX, ..RiskPolicy::default() };
        Ok(Self {
            store,
            broker: SimBroker::new(cfg),
            limits,
            policy,
            desk: OperatorDesk::new(),
            best: (None, None),
            seq: 0,
            report: BacktestReport::default(),
        })
    }

    fn engine(&self) -> OrderEngine<'_, SimBroker> {
        OrderEngine::new(&self.store, &self.broker)
    }

    /// Aplica um evento de mercado e processa os relatos que ele gerou.
    pub async fn feed(&mut self, ev: &SimEvent) -> Result<(), GovernanceError> {
        self.report.events += 1;
        match ev {
            SimEvent::Book { ts, bids, asks } => {
                self.best = (bids.first().map(|l| l.0), asks.first().map(|l| l.0));
                self.broker.on_book(*ts, Some((bids, asks)));
            }
            SimEvent::BookInvalid { ts, .. } => {
                self.best = (None, None);
                self.broker.on_book(*ts, None);
            }
            SimEvent::Trade { ts, price, qty, aggressor, .. } => {
                self.broker.on_trade(*ts, *price, *qty, *aggressor);
            }
        }
        self.drain().await
    }

    async fn drain(&mut self) -> Result<(), GovernanceError> {
        for out in self.engine().poll().await? {
            if let ReportOutcome::Conflict { client_id, why } = out {
                self.report.conflicts.push(format!("{client_id}: {why}"));
            }
        }
        Ok(())
    }

    pub async fn ctx(&self) -> Result<StrategyCtx, GovernanceError> {
        let pos = self
            .broker
            .position(&self.broker.config().symbol)
            .await
            .map_err(|e| GovernanceError::Gateway(e.to_string()))?;
        Ok(StrategyCtx {
            now_ms: self.broker.now_ms(),
            position: pos.net_qty,
            best_bid: self.best.0,
            best_ask: self.best.1,
            open_orders: self.store.orders_working()?,
        })
    }

    /// Executa uma ação da estratégia pelo caminho governado.
    pub async fn act(&mut self, a: Action) -> Result<(), GovernanceError> {
        match a {
            Action::Cancel { client_id } => {
                if let Err(e) = self.engine().cancel(&client_id).await {
                    self.report.blocked.push(format!("cancelar {client_id}: {e}"));
                }
            }
            Action::Propose { side, quantity, spec, rationale } => {
                self.report.proposals += 1;
                self.seq += 1;
                let now = self.broker.now_ms();
                let cfg = self.broker.config().clone();
                let ref_price = spec
                    .limit_price_micros
                    .or(if side == Side::Buy { self.best.1 } else { self.best.0 })
                    .unwrap_or(0);
                let proposal = TradeProposal {
                    id: format!("bt-{now}-{}", self.seq),
                    symbol: cfg.symbol.clone(),
                    side,
                    quantity,
                    ref_price_micros: ref_price,
                    contract_multiplier: cfg.value_per_point / cfg.qty_scale as f64,
                    rationale,
                    source: "backtest".into(),
                    created_at: ms_to_utc(now).to_rfc3339(),
                    spec,
                };
                let equity = self.broker.equity_micros().await.unwrap_or(0);
                let wf = GovernedWorkflow::new(&self.store, self.policy.clone());
                let intent = match wf.submit(&proposal, PortfolioContext { portfolio_value_micros: equity }) {
                    Ok(Submission::PendingApproval { intent }) => intent,
                    Ok(Submission::RejectedByRisk(d)) => {
                        self.report.rejected_by_risk += 1;
                        self.report.blocked.push(format!("{}: risco: {}", proposal.id, d.reasons.join("; ")));
                        return Ok(());
                    }
                    Err(e) => {
                        self.report.blocked.push(format!("{}: {e}", proposal.id));
                        return Ok(());
                    }
                };
                // o backtest faz o papel do operador (banco em memória)
                let code = self.desk.issue_challenge(&self.store, &intent.id)?;
                self.desk.approve(&self.store, &intent.id, &code)?;
                let ex = GovernedExecutor::new(&self.store, &self.broker, self.limits.clone());
                match ex.execute_at(&intent.id, ms_to_utc(now)).await {
                    Ok(ExecutionResult::Submitted { .. }) => {}
                    Ok(ExecutionResult::Failed { reason, .. }) => {
                        self.report.blocked.push(format!("{}: {reason}", intent.id))
                    }
                    Err(e) => self.report.blocked.push(format!("{}: {e}", intent.id)),
                }
                self.drain().await?;
            }
        }
        Ok(())
    }

    /// Roda a gravação inteira com a estratégia.
    pub async fn run<S: Strategy>(
        &mut self,
        events: impl IntoIterator<Item = SimEvent>,
        strategy: &mut S,
    ) -> Result<BacktestReport, GovernanceError> {
        for ev in events {
            self.feed(&ev).await?;
            let ctx = self.ctx().await?;
            for a in strategy.on_event(&ev, &ctx) {
                self.act(a).await?;
            }
        }
        self.finish().await
    }

    pub async fn finish(&mut self) -> Result<BacktestReport, GovernanceError> {
        self.drain().await?;
        let mut r = self.report.clone();
        r.orders = self.store.orders_recent(100_000)?;
        r.fills = self.broker.fills();
        let (realized, fees) = self.broker.pnl();
        r.realized_micros = realized;
        r.fees_micros = fees;
        r.final_equity_micros = self.broker.equity_micros().await.unwrap_or(0);
        r.final_position = self.ctx().await?.position;
        Ok(r)
    }
}
