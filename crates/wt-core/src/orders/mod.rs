//! Motor de ordens (etapa 2): modelo independente de corretora, máquina de
//! estados, tradução dos códigos da ProfitDLL, interface de corretora,
//! persistência e reconciliação.

pub mod broker;
pub mod engine;
pub(crate) mod journal;
pub mod model;
pub mod profit_status;
pub mod state;

#[cfg(test)]
mod tests;

pub use broker::{Broker, BrokerError, GatewayBroker, SubmitAck};
pub use engine::{OrderEngine, ReconcileReport, ReportOutcome};
pub use model::*;
pub use state::{Applied, Order};
