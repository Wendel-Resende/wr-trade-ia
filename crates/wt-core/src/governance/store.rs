//! Persistência governada: proposals, decisões, receipts, intents e trilha
//! de auditoria append-only. O código de aprovação NUNCA é gravado.

use rusqlite::Connection;

use crate::governance::killswitch::KillSwitch;
use crate::governance::types::*;

/// Quem abriu o store. O servidor MCP (agentes de IA) abre como `Agent`;
/// só a tela da WR (Tauri) abre como `Operator`. Aprovar, rejeitar e religar
/// o kill switch exigem `Operator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Agent,
    Operator,
}

pub struct GovernanceStore {
    pub(crate) conn: Connection,
    role: Role,
}

impl GovernanceStore {
    /// Abre (criando se preciso) e aplica o schema idempotente.
    pub fn open(path: impl AsRef<std::path::Path>, role: Role) -> Result<Self, GovernanceError> {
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
CREATE TABLE IF NOT EXISTS governance_order_sends (
                intent_id  TEXT PRIMARY KEY,
                symbol     TEXT NOT NULL,
                side       TEXT NOT NULL,
                quantity   INTEGER NOT NULL,
                sent_at    TEXT NOT NULL,
                outcome    TEXT NOT NULL DEFAULT 'pending',
                broker_ref TEXT
            );
            CREATE TABLE IF NOT EXISTS governance_day_equity (
                day           TEXT PRIMARY KEY,
                equity_micros INTEGER NOT NULL,
                captured_at   TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS governance_audit (
                seq    INTEGER PRIMARY KEY AUTOINCREMENT,
                event  TEXT NOT NULL,
                detail TEXT NOT NULL,
                at     TEXT NOT NULL DEFAULT (datetime('now'))
            );
            "#,
        )?;
        conn.execute_batch(crate::orders::journal::SCHEMA)?;
        // r17: tipo de ordem e preços aprovados junto da proposta/intenção.
        for table in ["governance_proposals", "governance_order_intents"] {
            Self::add_column(&conn, table, "order_type", "TEXT NOT NULL DEFAULT 'market'")?;
            Self::add_column(&conn, table, "limit_price_micros", "INTEGER")?;
            Self::add_column(&conn, table, "stop_price_micros", "INTEGER")?;
        }
        // Códigos de aprovação não ficam mais no banco (o agente poderia
        // lê-los). Apaga qualquer desafio antigo gravado por versões < r16.
        conn.execute("DELETE FROM governance_approval_challenges", [])?;
        Ok(Self { conn, role })
    }

    /// Migração idempotente: adiciona a coluna se ainda não existe.
    fn add_column(conn: &Connection, table: &str, col: &str, ddl: &str) -> Result<(), GovernanceError> {
        let exists: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"),
            [col],
            |r| r.get(0),
        )?;
        if exists == 0 {
            conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {col} {ddl}"), [])?;
        }
        Ok(())
    }

    pub fn role(&self) -> Role {
        self.role
    }

    /// Falha com `OperatorOnly` se o store não foi aberto pela tela.
    pub fn require_operator(&self, action: &'static str) -> Result<(), GovernanceError> {
        if self.role != Role::Operator {
            self.audit("operator-only-denied", action)?;
            return Err(GovernanceError::OperatorOnly(action));
        }
        Ok(())
    }

    // ---------- kill switch ----------

    pub fn kill_switch_enabled(&self) -> Result<bool, GovernanceError> {
        KillSwitch::new(&self.conn).is_enabled()
    }

    /// Libera a operação. Só o operador, na tela.
    pub fn kill_switch_release(&self) -> Result<(), GovernanceError> {
        self.require_operator("religar o kill switch")?;
        KillSwitch::new(&self.conn).set_enabled(true)?;
        self.audit("kill-switch-released", "operador")
    }

    /// Bloqueia a operação. Parar é sempre permitido (direção segura); o
    /// cancelamento das ordens abertas fica em `executor::trip_kill_switch`.
    pub fn kill_switch_block(&self, reason: &str) -> Result<(), GovernanceError> {
        KillSwitch::new(&self.conn).set_enabled(false)?;
        self.audit("kill-switch-blocked", reason)
    }

    // ---------- envio único por intenção ----------

    /// Passa a intenção de Approved para Submitting de forma atômica e grava
    /// o envio. Retorna `AlreadySubmitted` se outra chamada chegou antes.
    pub fn claim_for_send(
        &self,
        intent_id: &str,
        symbol: &str,
        side: Side,
        quantity: i64,
    ) -> Result<(), GovernanceError> {
        let approved = serde_json::to_string(&IntentStatus::Approved).unwrap_or_default();
        let submitting = serde_json::to_string(&IntentStatus::Submitting).unwrap_or_default();
        let tx = self.conn.unchecked_transaction()?;
        let changed = tx.execute(
            "UPDATE governance_order_intents SET status = ?1 WHERE id = ?2 AND status = ?3",
            rusqlite::params![submitting, intent_id, approved],
        )?;
        if changed != 1 {
            drop(tx);
            return Err(GovernanceError::AlreadySubmitted(intent_id.to_string()));
        }
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO governance_order_sends (intent_id, symbol, side, quantity, sent_at)
             VALUES (?1, ?2, ?3, ?4, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
            rusqlite::params![
                intent_id, symbol,
                if side == Side::Buy { "buy" } else { "sell" },
                quantity
            ],
        )?;
        if inserted != 1 {
            drop(tx);
            return Err(GovernanceError::AlreadySubmitted(intent_id.to_string()));
        }
        tx.execute(
            "INSERT INTO governance_audit (event, detail, at) VALUES ('intent-submitting', ?1, datetime('now'))",
            [intent_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Registra o desfecho do envio. Só sai de `Submitting` (o executor é o
    /// dono da intenção depois da marca atômica; não exige operador porque
    /// a recusa aqui vem da corretora, não de quem chamou).
    pub fn finish_send(
        &self,
        intent_id: &str,
        status: IntentStatus,
        broker_ref: Option<&str>,
    ) -> Result<(), GovernanceError> {
        let outcome = match status {
            IntentStatus::Executed => "executed",
            IntentStatus::Rejected => "rejected",
            _ => "unknown",
        };
        self.conn.execute(
            "UPDATE governance_order_sends SET outcome = ?1, broker_ref = ?2 WHERE intent_id = ?3",
            rusqlite::params![outcome, broker_ref, intent_id],
        )?;
        self.move_intent(intent_id, IntentStatus::Submitting, status)
    }

    /// A reconciliação achou a ordem de uma intenção que ficou em dúvida.
    pub fn resolve_unknown_intent(&self, intent_id: &str, status: IntentStatus) -> Result<(), GovernanceError> {
        self.conn.execute(
            "UPDATE governance_order_sends SET outcome = ?1 WHERE intent_id = ?2",
            rusqlite::params![
                if status == IntentStatus::Executed { "executed" } else { "rejected" },
                intent_id
            ],
        )?;
        self.move_intent(intent_id, IntentStatus::Unknown, status)
    }

    fn move_intent(&self, id: &str, from: IntentStatus, to: IntentStatus) -> Result<(), GovernanceError> {
        let f = serde_json::to_string(&from).unwrap_or_default();
        let t = serde_json::to_string(&to).unwrap_or_default();
        let n = self.conn.execute(
            "UPDATE governance_order_intents SET status = ?1 WHERE id = ?2 AND status = ?3",
            rusqlite::params![t, id, f],
        )?;
        if n != 1 {
            return Err(GovernanceError::OrderState(format!("intenção {id} não está em {f}")));
        }
        self.audit("intent-status", &format!("{id}:{t}"))
    }

    /// Como a intenção deve ir para a corretora (tipo e preços aprovados).
    pub fn intent_spec(&self, id: &str) -> Result<crate::orders::OrderSpec, GovernanceError> {
        let (t, l, st): (String, Option<i64>, Option<i64>) = self.conn.query_row(
            "SELECT order_type, limit_price_micros, stop_price_micros
             FROM governance_order_intents WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(crate::orders::OrderSpec {
            order_type: crate::orders::OrderType::parse(&t)
                .ok_or_else(|| GovernanceError::OrderState(format!("tipo de ordem {t} desconhecido")))?,
            limit_price_micros: l,
            stop_price_micros: st,
        })
    }

    /// Envios nos últimos 60 s (limite de ordens por minuto).
    pub fn sends_last_minute(&self) -> Result<u32, GovernanceError> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM governance_order_sends
             WHERE sent_at >= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-60 seconds')",
            [],
            |r| r.get(0),
        )?;
        Ok(n as u32)
    }

    // ---------- patrimônio de abertura do dia (perda diária) ----------

    /// Patrimônio de referência do dia `day` (data local do pregão). Na
    /// primeira leitura do dia grava `current_micros` como referência.
    pub fn day_start_equity(&self, day: &str, current_micros: i64) -> Result<i64, GovernanceError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO governance_day_equity (day, equity_micros, captured_at)
             VALUES (?1, ?2, datetime('now'))",
            rusqlite::params![day, current_micros],
        )?;
        let v: i64 = self.conn.query_row(
            "SELECT equity_micros FROM governance_day_equity WHERE day = ?1",
            [day],
            |r| r.get(0),
        )?;
        Ok(v)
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
                (id, symbol, side, quantity, ref_price_micros, rationale, source, created_at,
                 order_type, limit_price_micros, stop_price_micros)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            rusqlite::params![
                p.id, p.symbol,
                if p.side == Side::Buy { "buy" } else { "sell" },
                p.quantity, p.ref_price_micros, p.rationale, p.source, p.created_at,
                p.spec.order_type.as_str(), p.spec.limit_price_micros, p.spec.stop_price_micros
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
        // Intenção só nasce em Draft, salvo pelo operador (testes e
        // ferramentas da tela). Impede o agente de criar uma já aprovada.
        if i.status != IntentStatus::Draft {
            self.require_operator("criar intenção fora de Draft")?;
        }
        self.conn.execute(
            "INSERT INTO governance_order_intents
                (id, proposal_id, symbol, side, quantity, notional_micros, status, created_at,
                 order_type, limit_price_micros, stop_price_micros)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            rusqlite::params![
                i.id, i.proposal_id, i.symbol,
                if i.side == Side::Buy { "buy" } else { "sell" },
                i.quantity, i.notional_micros,
                serde_json::to_string(&i.status).unwrap_or_default(),
                i.created_at,
                i.spec.order_type.as_str(), i.spec.limit_price_micros, i.spec.stop_price_micros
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
                    p.ref_price_micros, p.rationale, p.source,
                    i.order_type, i.limit_price_micros, i.stop_price_micros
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
                    "order_type": r.get::<_, String>(10)?,
                    "limit_price_micros": r.get::<_, Option<i64>>(11)?,
                    "stop_price_micros": r.get::<_, Option<i64>>(12)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn set_intent_status(&self, id: &str, status: IntentStatus) -> Result<(), GovernanceError> {
        match status {
            IntentStatus::Approved => self.require_operator("aprovar intenção")?,
            IntentStatus::Rejected => self.require_operator("rejeitar intenção")?,
            _ => {}
        }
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