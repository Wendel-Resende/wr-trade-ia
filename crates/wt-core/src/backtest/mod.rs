//! Backtest (etapa 3): corretora simulada que implementa a mesma interface
//! `Broker` da corretora real, eventos de mercado vindos da gravação do
//! replay e um executor de backtest que passa pelo mesmo caminho governado.

pub mod feed;
pub mod fluxo;
pub mod runner;
pub mod sim;

#[cfg(test)]
mod tests;

pub use feed::{ReplayFeed, SimEvent};
pub use runner::{Action, Backtest, BacktestReport, Strategy, StrategyCtx};
pub use sim::{Level, SimBroker, SimConfig, SimFill};
