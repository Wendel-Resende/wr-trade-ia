//! Kill switch persistente — fail-closed: ausente ou novo = DESLIGADO.
//! Portado da WR Trade Pro (WR_TRADING_ENABLED desligado por padrão).
//!
//! `enabled = true` significa operação liberada. Escrever no kill switch é
//! interno ao núcleo: quem está fora passa por `GovernanceStore`, que exige
//! o papel de operador para religar (ver `store.rs`).

use rusqlite::Connection;

use crate::governance::types::GovernanceError;

pub struct KillSwitch<'a> {
    conn: &'a Connection,
}

impl<'a> KillSwitch<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn is_enabled(&self) -> Result<bool, GovernanceError> {
        let v: Option<i64> = self
            .conn
            .query_row("SELECT enabled FROM governance_kill_switch WHERE id = 1", [], |r| {
                r.get(0)
            })
            .ok();
        // fail-closed: linha ausente = desligado
        Ok(v.map(|x| x == 1).unwrap_or(false))
    }

    pub(crate) fn set_enabled(&self, enabled: bool) -> Result<(), GovernanceError> {
        self.conn.execute(
            "INSERT INTO governance_kill_switch (id, enabled) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET enabled = excluded.enabled",
            [i64::from(enabled)],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ausente_e_desligado() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE governance_kill_switch (id INTEGER PRIMARY KEY, enabled INTEGER);",
        )
        .unwrap();
        let ks = KillSwitch::new(&conn);
        assert!(!ks.is_enabled().unwrap(), "fail-closed: ausente = desligado");
        ks.set_enabled(true).unwrap();
        assert!(ks.is_enabled().unwrap());
        ks.set_enabled(false).unwrap();
        assert!(!ks.is_enabled().unwrap());
    }
}