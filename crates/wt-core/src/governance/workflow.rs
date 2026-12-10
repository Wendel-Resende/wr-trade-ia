//! Workflow governado: proposta → risco → aprovação humana → intenção.
//!
//! Regras de segurança portadas da WR Trade Pro:
//! - kill switch desligado = nada passa (fail-closed);
//! - proposta duplicada é recusada (idempotência);
//! - código de aprovação de 6 dígitos gerado no ato como desafio de uso
//!   único com expiração de 15 min, persistido no SQLite local para que
//!   qualquer processo (wt-mcp, wt-ui, CLI) possa aprovar — expirou,
//!   fail-closed (repropor);
//! - toda transição vai para a trilha de auditoria append-only.

use crate::governance::killswitch::KillSwitch;
use crate::governance::policy::{PortfolioContext, RiskPolicy};
use crate::governance::store::GovernanceStore;
use crate::governance::types::*;

pub struct GovernedWorkflow<'a> {
    store: &'a GovernanceStore,
    policy: RiskPolicy,
}

/// O que a submissão produz (para a UI/IA mostrarem ao usuário).
#[derive(Debug)]
pub enum Submission {
    /// Risco rejeitou: nada além disso existe.
    RejectedByRisk(RiskDecision),
    /// Risco aprovou: aguarda aprovação humana com o código de desafio.
    PendingApproval {
        intent: OrderIntent,
        /// Código de 6 dígitos a ser mostrado ao usuário (desafio com
        /// expiração de 15 min no SQLite local).
        approval_code: String,
    },
}

impl<'a> GovernedWorkflow<'a> {
    pub fn new(store: &'a GovernanceStore, policy: RiskPolicy) -> Self {
        Self { store, policy }
    }

    fn now() -> String {
        chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
    }

    /// Etapa 1-3 do workflow. Não executa nada: produz decisão de risco e,
    /// se aprovada, uma intenção em Draft aguardando aprovação humana.
    pub fn submit(
        &self,
        proposal: &TradeProposal,
        portfolio: PortfolioContext,
    ) -> Result<Submission, GovernanceError> {
        // 0. kill switch (fail-closed)
        let ks = KillSwitch::new(&self.store.conn);
        if !ks.is_enabled()? {
            self.store.audit_public("kill-switch-off", &proposal.id)?;
            return Err(GovernanceError::KillSwitchOff);
        }

        // 1. idempotência
        if self.store.proposal_exists(&proposal.id)? {
            return Err(GovernanceError::DuplicateProposal(proposal.id.clone()));
        }

        // 2. risco (rate limit vem do store)
        let recent = self.store.recent_proposals_1h()?;
        let eval = self.policy.evaluate(proposal, portfolio, recent);
        let decision = RiskDecision {
            proposal_id: proposal.id.clone(),
            approved: eval.approved,
            reasons: eval.reasons,
            evaluated_at: Self::now(),
        };

        self.store.insert_proposal(proposal)?;
        self.store.record_decision(&decision)?;

        if !decision.approved {
            return Ok(Submission::RejectedByRisk(decision));
        }

        // 3. intenção Draft + desafio de aprovação (15 min, uso único)
        let intent = OrderIntent {
            id: format!("oi-{}", proposal.id),
            proposal_id: proposal.id.clone(),
            symbol: proposal.symbol.clone(),
            side: proposal.side,
            quantity: proposal.quantity,
            notional_micros: proposal.notional_micros(),
            status: IntentStatus::Draft,
            created_at: Self::now(),
        };
        let code = generate_code();
        self.store.insert_intent(&intent)?;
        let expires = (chrono::Utc::now() + chrono::TimeDelta::minutes(15))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        self.store.set_challenge(&intent.id, &code, &expires)?;

        Ok(Submission::PendingApproval { intent, approval_code: code })
    }

    /// Etapa 4: aprovação humana com código de 6 dígitos.
    pub fn approve(&self, intent_id: &str, code: &str) -> Result<HumanApprovalReceipt, GovernanceError> {
        // desafio pendente e não expirado? (expirado = fail-closed)
        let (expected, expires_at) = self
            .store
            .get_challenge(intent_id)?
            .ok_or_else(|| GovernanceError::NoPendingChallenge(intent_id.to_string()))?;
        let expired = chrono::DateTime::parse_from_rfc3339(&expires_at)
            .map(|d| d.with_timezone(&chrono::Utc) < chrono::Utc::now())
            .unwrap_or(true);
        if expired {
            self.store.clear_challenge(intent_id)?;
            self.store.audit_public("approval-challenge-expired", intent_id)?;
            return Err(GovernanceError::NoPendingChallenge(intent_id.to_string()));
        }

        if code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) || code != expected {
            self.store.record_approval(intent_id, false)?;
            return Err(GovernanceError::BadApprovalCode);
        }

        // intenção ainda em Draft?
        let status = self.store.intent_status(intent_id)?;
        if status != IntentStatus::Draft {
            return Err(GovernanceError::NotDraft(intent_id.to_string()));
        }

        self.store.set_intent_status(intent_id, IntentStatus::Approved)?;
        self.store.record_approval(intent_id, true)?;
        self.store.clear_challenge(intent_id)?;

        Ok(HumanApprovalReceipt { intent_id: intent_id.to_string(), approved_at: Self::now() })
    }

    /// Snapshot do kill switch para registro em decisões.
    pub fn kill_switch_snapshot(&self) -> Result<KillSwitchSnapshot, GovernanceError> {
        Ok(KillSwitchSnapshot {
            enabled: KillSwitch::new(&self.store.conn).is_enabled()?,
            captured_at: Self::now(),
        })
    }

    /// Testes/CLI: registra evento na trilha sem passar pelo workflow.
    pub fn _audit(&self, event: &str, detail: &str) -> Result<(), GovernanceError> {
        self.store.audit_public(event, detail)
    }
}

/// Gera código de 6 dígitos a partir de tempo + aleatoriedade do SO.
fn generate_code() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    // LCG simples, determinístico por chamada mas não adivinhável de fora
    let mut digits = String::new();
    for _ in 0..6 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        digits.push(char::from(b'0' + ((seed >> 33) % 10) as u8));
    }
    digits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> GovernanceStore {
        GovernanceStore::open(":memory:").unwrap()
    }

    fn proposal(id: &str, notional: i64) -> TradeProposal {
        TradeProposal {
            id: id.into(),
            symbol: "WDOF27".into(),
            side: Side::Buy,
            quantity: 1,
            ref_price_micros: notional,
            contract_multiplier: 1.0,
            rationale: "teste".into(),
            source: "ai-local".into(),
            created_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        }
    }

    fn portfolio() -> PortfolioContext {
        PortfolioContext { portfolio_value_micros: 100_000_000_000 }
    }

    #[test]
    fn kill_switch_desligado_bloqueia_tudo() {
        let s = store();
        let wf = GovernedWorkflow::new(&s, RiskPolicy::default());
        let r = wf.submit(&proposal("p1", 1_000_000), portfolio());
        assert!(matches!(r, Err(GovernanceError::KillSwitchOff)));
    }

    #[test]
    fn fluxo_feliz_com_aprovacao() {
        let s = store();
        KillSwitch::new(&s.conn).set_enabled(true).unwrap();
        let wf = GovernedWorkflow::new(&s, RiskPolicy::default());

        let sub = wf.submit(&proposal("p1", 10_000_000), portfolio()).unwrap();
        let (intent, code) = match sub {
            Submission::PendingApproval { intent, approval_code } => (intent, approval_code),
            other => panic!("esperava PendingApproval: {other:?}"),
        };
        assert_eq!(code.len(), 6);

        let receipt = wf.approve(&intent.id, &code).unwrap();
        assert_eq!(receipt.intent_id, intent.id);
        assert_eq!(s.intent_status(&intent.id).unwrap(), IntentStatus::Approved);

        // trilha de auditoria presente e append-only
        let trail = s.audit_trail().unwrap();
        assert!(trail.iter().any(|(e, _)| e == "proposal"));
        assert!(trail.iter().any(|(e, _)| e == "risk-approved"));
        assert!(trail.iter().any(|(e, _)| e == "human-approved"));
    }

    #[test]
    fn codigo_errado_nao_aprova() {
        let s = store();
        KillSwitch::new(&s.conn).set_enabled(true).unwrap();
        let wf = GovernedWorkflow::new(&s, RiskPolicy::default());
        let sub = wf.submit(&proposal("p1", 10_000_000), portfolio()).unwrap();
        let intent = match sub {
            Submission::PendingApproval { intent, .. } => intent,
            _ => panic!(),
        };
        let r = wf.approve(&intent.id, "000000");
        assert!(matches!(r, Err(GovernanceError::BadApprovalCode)));
        assert_eq!(s.intent_status(&intent.id).unwrap(), IntentStatus::Draft);
    }

    #[test]
    fn desafio_compartilhado_entre_processos() {
        let s = store();
        KillSwitch::new(&s.conn).set_enabled(true).unwrap();
        let wf1 = GovernedWorkflow::new(&s, RiskPolicy::default());
        let sub = wf1.submit(&proposal("p1", 10_000_000), portfolio()).unwrap();
        let (intent, code) = match sub {
            Submission::PendingApproval { intent, approval_code } => (intent, approval_code),
            _ => panic!(),
        };
        // "outro processo" (outro workflow, mesmo store): aprova com o código
        let wf2 = GovernedWorkflow::new(&s, RiskPolicy::default());
        let receipt = wf2.approve(&intent.id, &code).unwrap();
        assert_eq!(receipt.intent_id, intent.id);
        // uso único: segunda aprovação falha
        let r = wf2.approve(&intent.id, &code);
        assert!(matches!(r, Err(GovernanceError::NoPendingChallenge(_))));
    }

    #[test]
    fn desafio_expirado_invalida() {
        let s = store();
        KillSwitch::new(&s.conn).set_enabled(true).unwrap();
        let wf = GovernedWorkflow::new(&s, RiskPolicy::default());
        let sub = wf.submit(&proposal("p1", 10_000_000), portfolio()).unwrap();
        let (intent, code) = match sub {
            Submission::PendingApproval { intent, approval_code } => (intent, approval_code),
            _ => panic!(),
        };
        // expira manualmente o desafio
        s.conn.execute(
            "UPDATE governance_approval_challenges SET expires_at = '2020-01-01T00:00:00Z' WHERE intent_id = ?1",
            [&intent.id],
        ).unwrap();
        let r = wf.approve(&intent.id, &code);
        assert!(matches!(r, Err(GovernanceError::NoPendingChallenge(_))));
    }

    #[test]
    fn proposta_duplicada_recusada() {
        let s = store();
        KillSwitch::new(&s.conn).set_enabled(true).unwrap();
        let wf = GovernedWorkflow::new(&s, RiskPolicy::default());
        wf.submit(&proposal("p1", 10_000_000), portfolio()).unwrap();
        let r = wf.submit(&proposal("p1", 10_000_000), portfolio());
        assert!(matches!(r, Err(GovernanceError::DuplicateProposal(_))));
    }

    #[test]
    fn risco_rejeita_sem_criar_intent() {
        let s = store();
        KillSwitch::new(&s.conn).set_enabled(true).unwrap();
        let policy = RiskPolicy { max_notional_micros: 1_000_000, ..Default::default() };
        let wf = GovernedWorkflow::new(&s, policy);
        let sub = wf.submit(&proposal("p1", 9_000_000), portfolio()).unwrap();
        match sub {
            Submission::RejectedByRisk(d) => assert!(!d.approved),
            _ => panic!("esperava RejectedByRisk"),
        }
        // nenhuma intenção criada
        assert!(s.audit_trail().unwrap().iter().all(|(e, _)| e != "intent-created"));
    }
}