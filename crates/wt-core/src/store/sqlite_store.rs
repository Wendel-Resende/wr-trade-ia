//! SQLite de metadados/proveniência (espelho enxuto do schema da WR Trade
//! Pro; o dado bruto vive no Parquet).

use std::path::Path;

use rusqlite::{params, Connection};

pub struct SqliteStore {
    conn: Connection,
}

impl SqliteStore {
    /// Abre (criando se preciso) e aplica migrações idempotentes.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, rusqlite::Error> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS instruments (
                symbol      TEXT PRIMARY KEY,
                exchange    TEXT NOT NULL DEFAULT '',
                first_seen  TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS ingestion_runs (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                source      TEXT NOT NULL,
                symbol      TEXT NOT NULL,
                period      TEXT NOT NULL,
                ts_from     TEXT NOT NULL,
                ts_to       TEXT NOT NULL,
                rows        INTEGER NOT NULL,
                file        TEXT NOT NULL,
                created_at  TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_ingestion_symbol
                ON ingestion_runs (symbol, period, ts_from);
            "#,
        )?;
        Ok(Self { conn })
    }

    pub fn upsert_instrument(&self, symbol: &str, exchange: &str) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT INTO instruments (symbol, exchange, first_seen)
             VALUES (?1, ?2, datetime('now'))
             ON CONFLICT(symbol) DO UPDATE SET exchange = excluded.exchange",
            params![symbol, exchange],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_ingestion(
        &self,
        source: &str,
        symbol: &str,
        period: &str,
        ts_from: &str,
        ts_to: &str,
        rows: i64,
        file: &str,
    ) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT INTO ingestion_runs
                (source, symbol, period, ts_from, ts_to, rows, file, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, datetime('now'))",
            params![source, symbol, period, ts_from, ts_to, rows, file],
        )?;
        Ok(())
    }

    pub fn ingestion_count(&self) -> Result<i64, rusqlite::Error> {
        self.conn
            .query_row("SELECT COUNT(*) FROM ingestion_runs", [], |r| r.get(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migra_e_grava() {
        let dir = std::env::temp_dir().join(format!("wt-sqlite-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("meta.db");
        {
            let store = SqliteStore::open(&db).unwrap();
            store.upsert_instrument("WDOF27", "B3").unwrap();
            store.upsert_instrument("WDOF27", "B3").unwrap(); // idempotente
            store
                .record_ingestion("mt5-mcp", "WDOF27", "M5", "a", "b", 12, "f.parquet")
                .unwrap();
            assert_eq!(store.ingestion_count().unwrap(), 1);
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}