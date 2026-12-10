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
pub mod policy;
pub mod store;
pub mod types;
pub mod workflow;

pub use policy::RiskPolicy;
pub use store::GovernanceStore;
pub use types::*;
pub use workflow::GovernedWorkflow;