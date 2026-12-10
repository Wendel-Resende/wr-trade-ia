//! Persistência governada: proposals, decisões, receipts, intents e trilha
//! de auditoria append-only. O código de aprovação NUNCA é gravado.

use rusqlite::Connection;

use crate::governance::types::*;

pub struct GovernanceStore {
    pub conn: Connection,
}

impl GovernanceStore {
    /// Abre (criando se preciso) e aplica o schema idempotente.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, GovernanceError> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS governance_proposals (
                id                 TEXT PRIMARY KEY,
                symbol             TEXT NOT NULL,
                side               TEXT NOT NULL,
                quantity           INTEGER NOT NULL,
                ref_price_micros   INTEGER NOT NULL,
                rationale          TEXT NOT NULL DEFAULT '',
                source             TEXT NOT NULL DEFAULT '',
                created_at         TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS governance_risk_decisions (
                id           INTEGER PRIMARY KEY AUTOINCREMENT,
                proposal_id  TEXT NOT NULL,
                approved     INTEGER NOT NULL,
                reasons_json TEXT NOT NULL,
                evaluated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS governance_order_intents (
                id               TEXT PRIMARY KEY,
                proposal_id      TEXT NOT NULL,
                symbol           TEXT NOT NULL,
                side             TEXT NOT NULL,
                quantity         INTEGER NOT NULL,
                notional_micros  INTEGER NOT NULL,
                status           TEXT NOT NULL,
                created_at       TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS governance_approvals (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                intent_id   TEXT NOT NULL,
                success     INTEGER NOT NULL,
                approved_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS governance_kill_switch (
                id      INTEGER PRIMARY KEY,
                enabled INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS governance_approval_challenges (
    intent_id  TEXT PRIMARY KEY,
    code       TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    used       INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS governance_audit (
                seq    INTEGER PRIMARY KEY AUTOINCREMENT,
                event  TEXT NOT NULL,
                detail TEXT NOT NULL,
                at     TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        )?;
        Ok(Self { conn })
    }

    /// Trilha de auditoria append-only (uso interno e do workflow).
    pub fn audit_public(&self, event: &str, detail: &str) -> Result<(), GovernanceError> {
        self.audit(event, detail)
    }

    fn audit(&self, event: &str, detail: &str) -> Result<(), GovernanceError> {
        self.conn.execute(
            "INSERT INTO governance_audit (event, detail, at) VALUES (?1, ?2, datetime('now'))",
            rusqlite::params![event, detail],
        )?;
        Ok(())
    }

    pub fn insert_proposal(&self, p: &TradeProposal) -> Result<(), GovernanceError> {
        self.conn.execute(
            "INSERT INTO governance_proposals
                (id, symbol, side, quantity, ref_price_micros, rationale, source, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                p.id, p.symbol,
                if p.side == Side::Buy { "buy" } else { "sell" },
                p.quantity, p.ref_price_micros, p.rationale, p.source, p.created_at
            ],
        )?;
        self.audit("proposal", &p.id)?;
        Ok(())
    }

    pub fn proposal_exists(&self, id: &str) -> Result<bool, GovernanceError> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM governance_proposals WHERE id = ?1", [id], |r| {
                r.get(0)
            })?;
        Ok(n > 0)
    }

    pub fn recent_proposals_1h(&self) -> Result<u32, GovernanceError> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM governance_proposals
             WHERE created_at >= datetime('now', '-1 hour')",
            [],
            |r| r.get(0),
        )?;
        Ok(n as u32)
    }

    pub fn record_decision(&self, d: &RiskDecision) -> Result<(), GovernanceError> {
        self.conn.execute(
            "INSERT INTO governance_risk_decisions (proposal_id, approved, reasons_json, evaluated_at)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                d.proposal_id,
                i64::from(d.approved),
                serde_json::to_string(&d.reasons).unwrap_or_default(),
                d.evaluated_at
            ],
        )?;
        self.audit(
            if d.approved { "risk-approved" } else { "risk-rejected" },
            &d.proposal_id,
        )?;
        Ok(())
    }

    pub fn insert_intent(&self, i: &OrderIntent) -> Result<(), GovernanceError> {
        self.conn.execute(
            "INSERT INTO governance_order_intents
                (id, proposal_id, symbol, side, quantity, notional_micros, status, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                i.id, i.proposal_id, i.symbol,
                if i.side == Side::Buy { "buy" } else { "sell" },
                i.quantity, i.notional_micros,
                serde_json::to_string(&i.status).unwrap_or_default(),
                i.created_at
            ],
        )?;
        self.audit("intent-created", &i.id)?;
        Ok(())
    }

    pub fn intent_status(&self, id: &str) -> Result<IntentStatus, GovernanceError> {
        let s: String = self
            .conn
            .query_row("SELECT status FROM governance_order_intents WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .map_err(|_| GovernanceError::NotDraft(id.to_string()))?;
        Ok(serde_json::from_str(&s).unwrap_or(IntentStatus::Draft))
    }

    /// Todas as intenções para reconciliação: (id, símbolo, lado, quantidade, status).
    pub fn list_intents(&self) -> Result<Vec<(String, String, String, i64, String)>, GovernanceError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, symbol, side, quantity, status FROM governance_order_intents")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<Result<Vec<_>, rusqlite::Error>>()?;
        Ok(rows)
    }

    /// Intenções com detalhes da proposta para a UI (mais recentes primeiro).
    pub fn intent_details(&self, limit: i64) -> Result<Vec<serde_json::Value>, GovernanceError> {
        let mut stmt = self.conn.prepare(
            "SELECT i.id, i.symbol, i.side, i.quantity, i.status, i.notional_micros, i.created_at,
                    p.ref_price_micros, p.rationale, p.source
             FROM governance_order_intents i
             LEFT JOIN governance_proposals p ON p.id = i.proposal_id
             ORDER BY i.created_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([limit], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "symbol": r.get::<_, String>(1)?,
                    "side": r.get::<_, String>(2)?,
                    "quantity": r.get::<_, i64>(3)?,
                    "status": r.get::<_, String>(4)?.trim_matches('"'),
                    "notional_micros": r.get::<_, i64>(5)?,
                    "created_at": r.get::<_, String>(6)?,
                    "ref_price_micros": r.get::<_, Option<i64>>(7)?,
                    "rationale": r.get::<_, Option<String>>(8)?,
                    "source": r.get::<_, Option<String>>(9)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Desafio de aprovação: código de uso único com expiração, compartilhado
    /// entre processos (wt-mcp, wt-ui, CLI) via o mesmo SQLite local.
    pub fn set_challenge(&self, intent_id: &str, code: &str, expires_at: &str) -> Result<(), GovernanceError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO governance_approval_challenges (intent_id, code, expires_at, used) VALUES (?1, ?2, ?3, 0)",
            rusqlite::params![intent_id, code, expires_at],
        )?;
        Ok(())
    }

    pub fn get_challenge(&self, intent_id: &str) -> Result<Option<(String, String)>, GovernanceError> {
        let row = self
            .conn
            .query_row(
                "SELECT code, expires_at FROM governance_approval_challenges WHERE intent_id = ?1",
                [intent_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        Ok(row)
    }

    pub fn clear_challenge(&self, intent_id: &str) -> Result<(), GovernanceError> {
        self.conn
            .execute("DELETE FROM governance_approval_challenges WHERE intent_id = ?1", [intent_id])?;
        Ok(())
    }

    pub fn set_intent_status(&self, id: &str, status: IntentStatus) -> Result<(), GovernanceError> {
        let s = serde_json::to_string(&status).unwrap_or_default();
        self.conn.execute(
            "UPDATE governance_order_intents SET status = ?1 WHERE id = ?2",
            rusqlite::params![s, id],
        )?;
        self.audit("intent-status", &format!("{id}:{s}"))?;
        Ok(())
    }

    pub fn record_approval(&self, intent_id: &str, success: bool) -> Result<(), GovernanceError> {
        self.conn.execute(
            "INSERT INTO governance_approvals (intent_id, success, approved_at)
             VALUES (?1, ?2, datetime('now'))",
            rusqlite::params![intent_id, i64::from(success)],
        )?;
        self.audit(
            if success { "human-approved" } else { "human-rejected" },
            intent_id,
        )?;
        Ok(())
    }

    pub fn audit_trail(&self) -> Result<Vec<(String, String)>, GovernanceError> {
        let mut stmt = self
            .conn
            .prepare("SELECT event, detail FROM governance_audit ORDER BY seq")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

impl From<rusqlite::Error> for GovernanceError {
    fn from(e: rusqlite::Error) -> Self {
        GovernanceError::Storage(e.to_string())
    }
}