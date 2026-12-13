//! Tipos do workflow governado (portados do schema da WR Trade Pro).

use serde::{Deserialize, Serialize};

pub use crate::orders::OrderSpec;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Buy,
    Sell,
}

fn default_multiplier() -> f64 {
    1.0
}

/// Proposta de operação — quem propõe pode ser a IA local, um agente ou humano.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeProposal {
    pub id: String,
    pub symbol: String,
    pub side: Side,
    pub quantity: i64,
    /// Preço de referência em micros (i64, escala 1e6).
    pub ref_price_micros: i64,
    /// Valor do ponto/contrato da unidade (WDO = 10 BRL/ponto; ação = 1).
    #[serde(default = "default_multiplier")]
    pub contract_multiplier: f64,
    /// Por que a operação está sendo proposta (a IA explica aqui).
    pub rationale: String,
    /// Origem: "ai-local", "agente", "humano".
    pub source: String,
    pub created_at: String,
    /// Tipo de ordem e preços (padrão: a mercado). O operador aprova
    /// exatamente isto.
    #[serde(flatten, default)]
    pub spec: OrderSpec,
}

impl TradeProposal {
    pub fn notional_micros(&self) -> i64 {
        ((self.ref_price_micros as f64) * (self.quantity as f64) * self.contract_multiplier)
            .abs() as i64
    }
}

/// Decisão do motor de risco (determinística, sem LLM).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskDecision {
    pub proposal_id: String,
    pub approved: bool,
    pub reasons: Vec<String>,
    pub evaluated_at: String,
}

/// Recibo de aprovação humana (o código em si NUNCA é persistido).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HumanApprovalReceipt {
    pub intent_id: String,
    pub approved_at: String,
}

/// Estado do kill switch no momento de uma decisão.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KillSwitchSnapshot {
    pub enabled: bool,
    pub captured_at: String,
}

/// Intenção de ordem — só nasce de proposta APROVADA por risco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IntentStatus {
    Draft,
    Approved,
    Rejected,
    /// Envio em curso: marcado de forma atômica ANTES de chamar a corretora,
    /// para que a mesma intenção nunca gere duas ordens.
    Submitting,
    Executed,
    /// O envio falhou depois de sair do núcleo (ex.: tempo esgotado). A ordem
    /// pode ou não ter chegado à corretora: não reenvia; exige reconciliação.
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrderIntent {
    pub id: String,
    pub proposal_id: String,
    pub symbol: String,
    pub side: Side,
    pub quantity: i64,
    pub notional_micros: i64,
    pub status: IntentStatus,
    pub created_at: String,
    #[serde(flatten, default)]
    pub spec: OrderSpec,
}

/// Resultado de execução (Etapa 4 preenche de verdade; aqui é o contrato).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ExecutionResult {
    Submitted { intent_id: String, broker_ref: String },
    Failed { intent_id: String, reason: String },
}

#[derive(Debug, thiserror::Error)]
pub enum GovernanceError {
    #[error("kill switch desligado: nenhuma operação permitida")]
    KillSwitchOff,
    #[error("proposta duplicada: {0}")]
    DuplicateProposal(String),
    #[error("proposta rejeitada pelo risco: {}", .0.join("; "))]
    Rejected(Vec<String>),
    #[error("código de aprovação inválido")]
    BadApprovalCode,
    #[error("nenhum desafio de aprovação pendente para {0} (restart invalida; repropor)")]
    NoPendingChallenge(String),
    #[error("intenção {0} não está em Draft")]
    NotDraft(String),
    #[error("persistência: {0}")]
    Storage(String),
    #[error("gateway de execução: {0}")]
    Gateway(String),
    #[error("ação reservada ao operador na tela da WR: {0}")]
    OperatorOnly(&'static str),
    #[error("limite de execução: {}", .0.join("; "))]
    LimitBreached(Vec<String>),
    #[error("roteamento indisponível: {0}")]
    RoutingDown(String),
    #[error("intenção {0} já saiu para a corretora (envio único)")]
    AlreadySubmitted(String),
    #[error("configuração de limites inválida: {0}")]
    BadLimits(String),
    #[error("ordem: {0}")]
    OrderState(String),
    #[error("ordem {0} não encontrada")]
    UnknownOrder(String),
}

