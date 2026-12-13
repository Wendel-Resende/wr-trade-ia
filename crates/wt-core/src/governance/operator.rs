//! Mesa do operador: aprovação humana e rejeição de intenções.
//!
//! Só funciona num store aberto como `Role::Operator`, ou seja, pela tela
//! da WR (Tauri). O servidor MCP abre o store como `Role::Agent` e por isso
//! não consegue aprovar nada, nem a própria proposta.
//!
//! O código de confirmação nasce aqui, quando o operador clica em aprovar,
//! fica só na memória deste processo e nunca vai para o banco nem para o
//! agente. Serve para o operador digitar de volta e evitar aprovação por
//! clique acidental. Uso único, expira em 2 minutos e morre após 3 erros.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::governance::store::GovernanceStore;
use crate::governance::types::*;

const CHALLENGE_TTL: Duration = Duration::from_secs(120);
const MAX_WRONG: u8 = 3;

struct Challenge {
    code: String,
    issued: Instant,
    wrong: u8,
}

#[derive(Default)]
pub struct OperatorDesk {
    challenges: Mutex<HashMap<String, Challenge>>,
}

impl OperatorDesk {
    pub fn new() -> Self {
        Self::default()
    }

    fn now() -> String {
        chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
    }

    /// Gera o código de confirmação para uma intenção em Draft.
    pub fn issue_challenge(
        &self,
        store: &GovernanceStore,
        intent_id: &str,
    ) -> Result<String, GovernanceError> {
        store.require_operator("gerar código de aprovação")?;
        if store.intent_status(intent_id)? != IntentStatus::Draft {
            return Err(GovernanceError::NotDraft(intent_id.to_string()));
        }
        let code = generate_code();
        self.challenges.lock().unwrap().insert(
            intent_id.to_string(),
            Challenge { code: code.clone(), issued: Instant::now(), wrong: 0 },
        );
        store.audit_public("approval-challenge-issued", intent_id)?;
        Ok(code)
    }

    /// Aprova a intenção com o código digitado pelo operador.
    pub fn approve(
        &self,
        store: &GovernanceStore,
        intent_id: &str,
        code: &str,
    ) -> Result<HumanApprovalReceipt, GovernanceError> {
        store.require_operator("aprovar intenção")?;
        let mut map = self.challenges.lock().unwrap();
        let ch = map
            .get_mut(intent_id)
            .ok_or_else(|| GovernanceError::NoPendingChallenge(intent_id.to_string()))?;
        if ch.issued.elapsed() > CHALLENGE_TTL {
            map.remove(intent_id);
            store.audit_public("approval-challenge-expired", intent_id)?;
            return Err(GovernanceError::NoPendingChallenge(intent_id.to_string()));
        }
        if code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) || code != ch.code {
            ch.wrong += 1;
            if ch.wrong >= MAX_WRONG {
                map.remove(intent_id);
            }
            store.record_approval(intent_id, false)?;
            return Err(GovernanceError::BadApprovalCode);
        }
        map.remove(intent_id);
        drop(map);

        if store.intent_status(intent_id)? != IntentStatus::Draft {
            return Err(GovernanceError::NotDraft(intent_id.to_string()));
        }
        store.set_intent_status(intent_id, IntentStatus::Approved)?;
        store.record_approval(intent_id, true)?;
        Ok(HumanApprovalReceipt { intent_id: intent_id.to_string(), approved_at: Self::now() })
    }

    /// Rejeita uma intenção em Draft ou Approved (antes de sair para a corretora).
    pub fn reject(&self, store: &GovernanceStore, intent_id: &str) -> Result<(), GovernanceError> {
        store.require_operator("rejeitar intenção")?;
        match store.intent_status(intent_id)? {
            IntentStatus::Draft | IntentStatus::Approved => {}
            _ => return Err(GovernanceError::AlreadySubmitted(intent_id.to_string())),
        }
        self.challenges.lock().unwrap().remove(intent_id);
        store.set_intent_status(intent_id, IntentStatus::Rejected)?;
        store.audit_public("operator-reject", intent_id)
    }
}

/// Código de 6 dígitos. Usa o `RandomState` da biblioteca padrão, que é
/// semeado pelo sistema operacional a cada instância.
fn generate_code() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut h = RandomState::new().build_hasher();
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
    );
    format!("{:06}", h.finish() % 1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::governance::policy::{PortfolioContext, RiskPolicy};
    use crate::governance::store::Role;
    use crate::governance::workflow::{GovernedWorkflow, Submission};

    fn proposal(id: &str) -> TradeProposal {
        TradeProposal {
            spec: Default::default(),
            id: id.into(),
            symbol: "WDOF27".into(),
            side: Side::Buy,
            quantity: 1,
            ref_price_micros: 10_000_000,
            contract_multiplier: 1.0,
            rationale: "teste".into(),
            source: "ai-local".into(),
            created_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        }
    }

    fn portfolio() -> PortfolioContext {
        PortfolioContext { portfolio_value_micros: 100_000_000_000 }
    }

    /// Banco em arquivo temporário para abrir o MESMO banco como agente e
    /// como operador (dois processos na vida real).
    fn shared_db(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!(
            "wt-gov-{name}-{}-{}.db",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_file(&p);
        p
    }

    fn intent_from_agent(path: &std::path::Path) -> String {
        let op = GovernanceStore::open(path, Role::Operator).unwrap();
        op.kill_switch_release().unwrap();
        let agent = GovernanceStore::open(path, Role::Agent).unwrap();
        let wf = GovernedWorkflow::new(&agent, RiskPolicy::default());
        match wf.submit(&proposal("p1"), portfolio()).unwrap() {
            Submission::PendingApproval { intent } => intent.id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn operador_aprova_com_codigo() {
        let path = shared_db("aprova");
        let id = intent_from_agent(&path);
        let op = GovernanceStore::open(&path, Role::Operator).unwrap();
        let desk = OperatorDesk::new();
        let code = desk.issue_challenge(&op, &id).unwrap();
        assert_eq!(code.len(), 6);
        desk.approve(&op, &id, &code).unwrap();
        assert_eq!(op.intent_status(&id).unwrap(), IntentStatus::Approved);
        // uso único
        assert!(matches!(desk.approve(&op, &id, &code), Err(GovernanceError::NoPendingChallenge(_))));
        let trail = op.audit_trail().unwrap();
        assert!(trail.iter().any(|(e, _)| e == "human-approved"));
    }

    #[test]
    fn agente_nao_se_autoaprova() {
        let path = shared_db("autoaprova");
        let id = intent_from_agent(&path);
        let agent = GovernanceStore::open(&path, Role::Agent).unwrap();
        let desk = OperatorDesk::new();

        // 1. não consegue nem gerar código
        assert!(matches!(desk.issue_challenge(&agent, &id), Err(GovernanceError::OperatorOnly(_))));
        // 2. nem aprovar com código chutado
        assert!(matches!(desk.approve(&agent, &id, "123456"), Err(GovernanceError::OperatorOnly(_))));
        // 3. nem mudar o estado direto no store
        assert!(matches!(
            agent.set_intent_status(&id, IntentStatus::Approved),
            Err(GovernanceError::OperatorOnly(_))
        ));
        // 4. nem criar uma intenção já aprovada
        let forged = OrderIntent {
            spec: Default::default(),
            id: "oi-forjada".into(),
            proposal_id: "p1".into(),
            symbol: "WDOF27".into(),
            side: Side::Buy,
            quantity: 1,
            notional_micros: 10_000_000,
            status: IntentStatus::Approved,
            created_at: "2026-12-13T12:00:00Z".into(),
        };
        assert!(matches!(agent.insert_intent(&forged), Err(GovernanceError::OperatorOnly(_))));
        // 5. nem rejeitar
        assert!(matches!(desk.reject(&agent, &id), Err(GovernanceError::OperatorOnly(_))));

        assert_eq!(agent.intent_status(&id).unwrap(), IntentStatus::Draft);
        assert!(agent.audit_trail().unwrap().iter().any(|(e, _)| e == "operator-only-denied"));
    }

    #[test]
    fn agente_nao_religa_kill_switch() {
        let path = shared_db("ks");
        let agent = GovernanceStore::open(&path, Role::Agent).unwrap();
        assert!(matches!(agent.kill_switch_release(), Err(GovernanceError::OperatorOnly(_))));
        assert!(!agent.kill_switch_enabled().unwrap());
        // bloquear é sempre permitido (direção segura)
        agent.kill_switch_block("teste").unwrap();
    }

    #[test]
    fn codigo_errado_tres_vezes_invalida() {
        let path = shared_db("errado");
        let id = intent_from_agent(&path);
        let op = GovernanceStore::open(&path, Role::Operator).unwrap();
        let desk = OperatorDesk::new();
        let code = desk.issue_challenge(&op, &id).unwrap();
        let wrong = if code == "000000" { "111111" } else { "000000" };
        for _ in 0..3 {
            assert!(matches!(desk.approve(&op, &id, wrong), Err(GovernanceError::BadApprovalCode)));
        }
        // depois de 3 erros o código certo não vale mais
        assert!(matches!(desk.approve(&op, &id, &code), Err(GovernanceError::NoPendingChallenge(_))));
        assert_eq!(op.intent_status(&id).unwrap(), IntentStatus::Draft);
    }

    #[test]
    fn codigo_nao_vai_para_o_banco() {
        let path = shared_db("banco");
        let id = intent_from_agent(&path);
        let op = GovernanceStore::open(&path, Role::Operator).unwrap();
        let desk = OperatorDesk::new();
        let code = desk.issue_challenge(&op, &id).unwrap();
        // nenhuma tabela contém o código
        let tables: Vec<String> = {
            let mut st = op
                .conn
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
                .unwrap();
            st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
        };
        for t in tables {
            let dump: Vec<String> = {
                let mut st = op.conn.prepare(&format!("SELECT * FROM {t}")).unwrap();
                let cols = st.column_count();
                st.query_map([], |r| {
                    let mut row = String::new();
                    for c in 0..cols {
                        let v: rusqlite::types::Value = r.get(c)?;
                        row.push_str(&format!("{v:?}|"));
                    }
                    Ok(row)
                })
                .unwrap()
                .map(Result::unwrap)
                .collect()
            };
            assert!(dump.iter().all(|row| !row.contains(&code)), "código vazou em {t}");
        }
    }

    #[test]
    fn rejeicao_pela_tela() {
        let path = shared_db("rejeita");
        let id = intent_from_agent(&path);
        let op = GovernanceStore::open(&path, Role::Operator).unwrap();
        let desk = OperatorDesk::new();
        desk.reject(&op, &id).unwrap();
        assert_eq!(op.intent_status(&id).unwrap(), IntentStatus::Rejected);
    }
}
