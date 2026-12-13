//! Persistência das ordens no mesmo `governance.db` (a tela e o MCP leem
//! dali). Tabelas novas: `orders` (estado atual) e `order_events` (histórico
//! append-only de cada mudança, execução e recusa).

use rusqlite::{params, OptionalExtension, Row};

use super::model::*;
use super::state::Order;
use crate::governance::store::GovernanceStore;
use crate::governance::types::{GovernanceError, Side};

pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS orders (
    client_id          TEXT PRIMARY KEY,
    broker_id          TEXT,
    intent_id          TEXT,
    symbol             TEXT NOT NULL,
    side               TEXT NOT NULL,
    order_type         TEXT NOT NULL,
    limit_price_micros INTEGER,
    stop_price_micros  INTEGER,
    quantity           INTEGER NOT NULL,
    filled_qty         INTEGER NOT NULL DEFAULT 0,
    avg_price_micros   INTEGER,
    status             TEXT NOT NULL,
    raw_status         INTEGER,
    last_seq           INTEGER,
    text               TEXT,
    external           INTEGER NOT NULL DEFAULT 0,
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS orders_broker_id ON orders(broker_id);
CREATE TABLE IF NOT EXISTS order_events (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    client_id    TEXT NOT NULL,
    kind         TEXT NOT NULL,
    status       TEXT,
    fill_qty     INTEGER,
    fill_price   INTEGER,
    detail       TEXT NOT NULL DEFAULT '',
    at           TEXT NOT NULL
);
"#;

const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

fn side_str(s: Side) -> &'static str {
    if s == Side::Buy { "buy" } else { "sell" }
}

fn row_to_order(r: &Row) -> rusqlite::Result<Order> {
    let side: String = r.get("side")?;
    let ot: String = r.get("order_type")?;
    let st: String = r.get("status")?;
    Ok(Order {
        client_id: r.get("client_id")?,
        broker_id: r.get("broker_id")?,
        symbol: r.get("symbol")?,
        side: if side == "buy" { Side::Buy } else { Side::Sell },
        spec: OrderSpec {
            order_type: OrderType::parse(&ot).unwrap_or_default(),
            limit_price_micros: r.get("limit_price_micros")?,
            stop_price_micros: r.get("stop_price_micros")?,
        },
        quantity: r.get("quantity")?,
        filled_qty: r.get("filled_qty")?,
        avg_price_micros: r.get("avg_price_micros")?,
        status: OrderStatus::parse(&st).unwrap_or(OrderStatus::Unknown),
        raw_status: r.get("raw_status")?,
        last_seq: r.get("last_seq")?,
        text: r.get("text")?,
        external: r.get::<_, i64>("external")? != 0,
    })
}

impl GovernanceStore {
    /// Grava uma ordem nova. Falha se o id já existe (uma ordem por id).
    pub(crate) fn order_insert(&self, o: &Order, intent_id: Option<&str>) -> Result<(), GovernanceError> {
        let n = self.conn.execute(
            &format!(
                "INSERT OR IGNORE INTO orders (client_id, broker_id, intent_id, symbol, side, order_type,
                    limit_price_micros, stop_price_micros, quantity, filled_qty, avg_price_micros,
                    status, raw_status, last_seq, text, external, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, {NOW}, {NOW})"
            ),
            params![
                o.client_id, o.broker_id, intent_id, o.symbol, side_str(o.side),
                o.spec.order_type.as_str(), o.spec.limit_price_micros, o.spec.stop_price_micros,
                o.quantity, o.filled_qty, o.avg_price_micros, o.status.as_str(), o.raw_status,
                o.last_seq, o.text, o.external as i64
            ],
        )?;
        if n != 1 {
            return Err(GovernanceError::AlreadySubmitted(o.client_id.clone()));
        }
        self.order_event(&o.client_id, "created", Some(o.status), None, "")
    }

    pub(crate) fn order_save(&self, o: &Order) -> Result<(), GovernanceError> {
        self.conn.execute(
            &format!(
                "UPDATE orders SET broker_id = ?2, limit_price_micros = ?3, stop_price_micros = ?4,
                    quantity = ?5, filled_qty = ?6, avg_price_micros = ?7, status = ?8,
                    raw_status = ?9, last_seq = ?10, text = ?11, updated_at = {NOW}
                 WHERE client_id = ?1"
            ),
            params![
                o.client_id, o.broker_id, o.spec.limit_price_micros, o.spec.stop_price_micros,
                o.quantity, o.filled_qty, o.avg_price_micros, o.status.as_str(), o.raw_status,
                o.last_seq, o.text
            ],
        )?;
        Ok(())
    }

    pub(crate) fn order_event(
        &self,
        client_id: &str,
        kind: &str,
        status: Option<OrderStatus>,
        fill: Option<&Fill>,
        detail: &str,
    ) -> Result<(), GovernanceError> {
        self.conn.execute(
            &format!(
                "INSERT INTO order_events (client_id, kind, status, fill_qty, fill_price, detail, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, {NOW})"
            ),
            params![
                client_id, kind, status.map(|s| s.as_str()),
                fill.map(|f| f.quantity), fill.and_then(|f| f.price_micros), detail
            ],
        )?;
        Ok(())
    }

    pub fn order_get(&self, client_id: &str) -> Result<Option<Order>, GovernanceError> {
        Ok(self
            .conn
            .query_row("SELECT * FROM orders WHERE client_id = ?1", [client_id], row_to_order)
            .optional()?)
    }

    pub fn order_by_broker_id(&self, broker_id: &str) -> Result<Option<Order>, GovernanceError> {
        Ok(self
            .conn
            .query_row("SELECT * FROM orders WHERE broker_id = ?1", [broker_id], row_to_order)
            .optional()?)
    }

    /// Ordens mais recentes primeiro.
    pub fn orders_recent(&self, limit: i64) -> Result<Vec<Order>, GovernanceError> {
        let mut st = self.conn.prepare("SELECT * FROM orders ORDER BY updated_at DESC LIMIT ?1")?;
        let rows = st.query_map([limit], row_to_order)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Ordens que ainda podem executar.
    pub fn orders_working(&self) -> Result<Vec<Order>, GovernanceError> {
        Ok(self.orders_recent(10_000)?.into_iter().filter(|o| o.status.is_working()).collect())
    }

    /// Histórico de uma ordem: (tipo, estado, qtd executada, preço, detalhe, quando).
    pub fn order_history(
        &self,
        client_id: &str,
    ) -> Result<Vec<(String, Option<String>, Option<i64>, Option<i64>, String, String)>, GovernanceError> {
        let mut st = self.conn.prepare(
            "SELECT kind, status, fill_qty, fill_price, detail, at FROM order_events
             WHERE client_id = ?1 ORDER BY id",
        )?;
        let rows = st.query_map([client_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}
