//! Workflow governado: proposta → risco → intenção em Draft.
//!
//! A aprovação humana NÃO mora aqui: fica em `operator::OperatorDesk`, que
//! só funciona num store aberto como `Role::Operator` (a tela da WR). Quem
//! propõe (agente via MCP, ou a própria tela) recebe a intenção sem código
//! nenhum de aprovação.
//!
//! Regras de segurança portadas da WR Trade Pro:
//! - kill switch desligado = nada passa (fail-closed);
//! - proposta duplicada é recusada (idempotência);
//! - toda transição vai para a trilha de auditoria append-only.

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
    /// Risco aprovou: intenção em Draft aguardando o operador na tela.
    PendingApproval { intent: OrderIntent },
}

impl<'a> GovernedWorkflow<'a> {
    pub fn new(store: &'a GovernanceStore, policy: RiskPolicy) -> Self {
        Self { store, policy }
    }

    fn now() -> String {
        chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
    }

    /// Proposta → risco → intenção Draft. Não aprova nem executa nada.
    pub fn submit(
        &self,
        proposal: &TradeProposal,
        portfolio: PortfolioContext,
    ) -> Result<Submission, GovernanceError> {
        // 0. kill switch (fail-closed)
        if !self.store.kill_switch_enabled()? {
            self.store.audit_public("kill-switch-off", &proposal.id)?;
            return Err(GovernanceError::KillSwitchOff);
        }

        // 1. idempotência
        if self.store.proposal_exists(&proposal.id)? {
            return Err(GovernanceError::DuplicateProposal(proposal.id.clone()));
        }

        // 1b. tipo de ordem coerente com os preços (antes de gravar nada)
        proposal
            .spec
            .validate(proposal.side)
            .map_err(GovernanceError::OrderState)?;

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

        // 3. intenção Draft, sem código: quem aprova é o operador na tela
        let intent = OrderIntent {
            spec: proposal.spec,
            id: format!("oi-{}", proposal.id),
            proposal_id: proposal.id.clone(),
            symbol: proposal.symbol.clone(),
            side: proposal.side,
            quantity: proposal.quantity,
            notional_micros: proposal.notional_micros(),
            status: IntentStatus::Draft,
            created_at: Self::now(),
        };
        self.store.insert_intent(&intent)?;

        Ok(Submission::PendingApproval { intent })
    }

    /// Snapshot do kill switch para registro em decisões.
    pub fn kill_switch_snapshot(&self) -> Result<KillSwitchSnapshot, GovernanceError> {
        Ok(KillSwitchSnapshot {
            enabled: self.store.kill_switch_enabled()?,
            captured_at: Self::now(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::governance::store::Role;

    fn store() -> GovernanceStore {
        GovernanceStore::open(":memory:", Role::Operator).unwrap()
    }

    fn proposal(id: &str, notional: i64) -> TradeProposal {
        TradeProposal {
            spec: Default::default(),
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
    fn proposta_vira_draft_sem_codigo() {
        let s = store();
        s.kill_switch_release().unwrap();
        let wf = GovernedWorkflow::new(&s, RiskPolicy::default());
        match wf.submit(&proposal("p1", 10_000_000), portfolio()).unwrap() {
            Submission::PendingApproval { intent } => {
                assert_eq!(s.intent_status(&intent.id).unwrap(), IntentStatus::Draft);
                // nenhuma linha de desafio no banco
                let n: i64 = s
                    .conn
                    .query_row("SELECT COUNT(*) FROM governance_approval_challenges", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(n, 0);
            }
            other => panic!("esperava PendingApproval: {other:?}"),
        }
    }

    #[test]
    fn proposta_duplicada_recusada() {
        let s = store();
        s.kill_switch_release().unwrap();
        let wf = GovernedWorkflow::new(&s, RiskPolicy::default());
        wf.submit(&proposal("p1", 10_000_000), portfolio()).unwrap();
        let r = wf.submit(&proposal("p1", 10_000_000), portfolio());
        assert!(matches!(r, Err(GovernanceError::DuplicateProposal(_))));
    }

    #[test]
    fn risco_rejeita_sem_criar_intent() {
        let s = store();
        s.kill_switch_release().unwrap();
        let policy = RiskPolicy { max_notional_micros: 1_000_000, ..Default::default() };
        let wf = GovernedWorkflow::new(&s, policy);
        let sub = wf.submit(&proposal("p1", 9_000_000), portfolio()).unwrap();
        match sub {
            Submission::RejectedByRisk(d) => assert!(!d.approved),
            _ => panic!("esperava RejectedByRisk"),
        }
        assert!(s.audit_trail().unwrap().iter().all(|(e, _)| e != "intent-created"));
    }
}
