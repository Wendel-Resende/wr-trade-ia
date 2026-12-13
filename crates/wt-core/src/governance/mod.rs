//! Governança de ordens — porta do workflow da WR Trade Pro:
//! `TradeProposal → RiskDecision → HumanApprovalReceipt → OrderIntent`.
//!
//! Princípios portados (vault, princípios não negociáveis):
//! - LLM forma opinião; nunca controla risco nem executa sem recibo;
//! - fail-closed: sem config/chave/kill switch ligado, nada passa;
//! - trilha de auditoria append-only;
//! - nenhuma trava de símbolo fixa (decisão de ago/2026: qualquer ativo
//!   cotado pela fonte; allowlist é opcional e explícita).

pub mod killswitch;
pub mod limits;
pub mod operator;
pub mod policy;
pub mod store;
pub mod types;
pub mod workflow;

pub use limits::ExecutionLimits;
pub use operator::OperatorDesk;
pub use policy::RiskPolicy;
pub use store::{GovernanceStore, Role};
pub use types::*;
pub use workflow::GovernedWorkflow;