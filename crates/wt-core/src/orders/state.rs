//! Máquina de estados da ordem.
//!
//! Regras (próprias, escritas para os eventos da ProfitDLL, que podem chegar
//! repetidos, fora de ordem ou depois de uma reconexão):
//! - quantidade executada nunca diminui; relato com menos execução é velho;
//! - relato com `event_seq` menor que o último visto é velho;
//! - ordem terminal (executada, cancelada, recusada, vencida) não reabre;
//! - aceita não volta para enviada;
//! - com execução e ainda aberta, o estado é sempre "parcial";
//! - cada aumento de execução gera um `Fill` com o preço deduzido do médio.

use serde::{Deserialize, Serialize};

use super::model::*;
use crate::governance::types::Side;

/// Ordem como o núcleo a conhece.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    pub client_id: String,
    pub broker_id: Option<String>,
    pub symbol: String,
    pub side: Side,
    pub spec: OrderSpec,
    pub quantity: i64,
    pub filled_qty: i64,
    pub avg_price_micros: Option<i64>,
    pub status: OrderStatus,
    pub raw_status: Option<i32>,
    pub last_seq: Option<i64>,
    pub text: Option<String>,
    /// Ordem achada na corretora sem ter saído deste núcleo (outra tela,
    /// celular, mesa da corretora). Não é nossa para alterar sozinho.
    pub external: bool,
}

/// O que um relato fez com a ordem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    /// Mudou estado ou dados; pode trazer execução nova.
    Changed { from: OrderStatus, to: OrderStatus, fill: Option<Fill> },
    /// Relato repetido ou sem novidade.
    Unchanged,
    /// Relato velho (sequência ou execução menor): descartado.
    Stale(String),
    /// Relato contradiz um estado final: descartado e registrado.
    Conflict(String),
}

impl Order {
    pub fn from_request(req: &OrderRequest) -> Self {
        Self {
            client_id: req.client_id.clone(),
            broker_id: None,
            symbol: req.symbol.clone(),
            side: req.side,
            spec: req.spec,
            quantity: req.quantity,
            filled_qty: 0,
            avg_price_micros: None,
            status: OrderStatus::Created,
            raw_status: None,
            last_seq: None,
            text: None,
            external: false,
        }
    }

    /// Ordem que só a corretora conhecia (reconciliação).
    pub fn from_external(r: &OrderReport, client_id: String) -> Self {
        Self {
            client_id,
            broker_id: r.broker_id.clone(),
            symbol: r.symbol.clone(),
            side: r.side,
            spec: OrderSpec {
                order_type: r.order_type,
                limit_price_micros: r.limit_price_micros,
                stop_price_micros: r.stop_price_micros,
            },
            quantity: r.quantity,
            filled_qty: r.filled_qty,
            avg_price_micros: r.avg_price_micros,
            status: r.status,
            raw_status: r.raw_status,
            last_seq: r.event_seq,
            text: r.text.clone(),
            external: true,
        }
    }

    pub fn leaves_qty(&self) -> i64 {
        if self.status.is_terminal() {
            0
        } else {
            (self.quantity - self.filled_qty).max(0)
        }
    }

    /// Marca local de envio (antes de chamar a corretora).
    pub fn mark_submitted(&mut self) {
        if self.status == OrderStatus::Created {
            self.status = OrderStatus::Submitted;
        }
    }

    /// Marca local de pedido de alteração/cancelamento em curso.
    pub fn mark_pending(&mut self, pending: OrderStatus) -> Result<(), String> {
        debug_assert!(matches!(pending, OrderStatus::PendingCancel | OrderStatus::PendingReplace));
        match self.status {
            OrderStatus::Accepted | OrderStatus::PartiallyFilled => {
                self.status = pending;
                Ok(())
            }
            OrderStatus::PendingCancel | OrderStatus::PendingReplace => {
                Err(format!("já existe pedido em curso ({})", self.status.as_str()))
            }
            s => Err(format!("ordem {} não aceita alteração/cancelamento", s.as_str())),
        }
    }

    /// Aplica um relato da corretora.
    pub fn apply(&mut self, r: &OrderReport) -> Applied {
        // 1. sequência velha
        if let (Some(seq), Some(last)) = (r.event_seq, self.last_seq) {
            if seq < last {
                return Applied::Stale(format!("evento {seq} anterior ao {last}"));
            }
        }
        // 2. execução nunca diminui
        if r.filled_qty < self.filled_qty {
            return Applied::Stale(format!(
                "execução {} menor que a já vista {}",
                r.filled_qty, self.filled_qty
            ));
        }
        // 3. terminal não reabre (Unknown pode ir para qualquer lado)
        if self.status.is_terminal() && r.status != self.status {
            return Applied::Conflict(format!(
                "relato {} depois de {}",
                r.status.as_str(),
                self.status.as_str()
            ));
        }
        if r.filled_qty > r.quantity.max(self.quantity) {
            return Applied::Conflict(format!(
                "execução {} maior que a quantidade {}",
                r.filled_qty,
                r.quantity.max(self.quantity)
            ));
        }

        let from = self.status;
        let mut to = r.status;
        // 4. aceita não volta para enviada
        if to == OrderStatus::Submitted
            && !matches!(from, OrderStatus::Created | OrderStatus::Submitted | OrderStatus::Unknown)
        {
            to = from;
        }
        // 5. com execução e aberta = parcial (pedido em curso é mantido)
        if r.filled_qty > 0
            && matches!(to, OrderStatus::Accepted | OrderStatus::Submitted)
            && r.filled_qty < r.quantity
        {
            to = OrderStatus::PartiallyFilled;
        }
        if to == OrderStatus::PartiallyFilled && r.quantity > 0 && r.filled_qty >= r.quantity {
            to = OrderStatus::Filled;
        }

        // 6. execução nova
        let delta = r.filled_qty - self.filled_qty;
        let fill = (delta > 0).then(|| Fill {
            client_id: self.client_id.clone(),
            symbol: self.symbol.clone(),
            side: self.side,
            quantity: delta,
            price_micros: fill_price(self.filled_qty, self.avg_price_micros, r.filled_qty, r.avg_price_micros),
        });

        let before = self.clone();
        self.status = to;
        self.filled_qty = r.filled_qty;
        if r.avg_price_micros.is_some() {
            self.avg_price_micros = r.avg_price_micros;
        }
        if r.quantity > 0 {
            self.quantity = r.quantity; // alteração aceita muda a quantidade
        }
        if r.limit_price_micros.is_some() {
            self.spec.limit_price_micros = r.limit_price_micros;
        }
        if r.stop_price_micros.is_some() {
            self.spec.stop_price_micros = r.stop_price_micros;
        }
        if r.broker_id.is_some() {
            self.broker_id = r.broker_id.clone();
        }
        if r.event_seq.is_some() {
            self.last_seq = r.event_seq;
        }
        self.raw_status = r.raw_status.or(self.raw_status);
        if r.text.is_some() {
            self.text = r.text.clone();
        }

        if *self == before {
            Applied::Unchanged
        } else {
            Applied::Changed { from, to, fill }
        }
    }
}

/// Preço da execução nova a partir do médio antes e depois:
/// (médio_novo × qtd_nova − médio_velho × qtd_velha) ÷ diferença.
fn fill_price(old_qty: i64, old_avg: Option<i64>, new_qty: i64, new_avg: Option<i64>) -> Option<i64> {
    let delta = new_qty - old_qty;
    if delta <= 0 {
        return None;
    }
    let new_avg = new_avg? as i128;
    let old_total = if old_qty == 0 { 0 } else { old_avg? as i128 * old_qty as i128 };
    let px = (new_avg * new_qty as i128 - old_total) / delta as i128;
    (px > 0).then_some(px as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> OrderRequest {
        OrderRequest {
            client_id: "oi-1".into(),
            symbol: "WDOF27".into(),
            side: Side::Buy,
            quantity: 5,
            spec: OrderSpec::limit(5_000_000_000),
        }
    }

    fn rep(status: OrderStatus, filled: i64, avg: Option<i64>, seq: i64) -> OrderReport {
        OrderReport {
            broker_id: Some("777".into()),
            client_id: Some("oi-1".into()),
            symbol: "WDOF27".into(),
            side: Side::Buy,
            order_type: OrderType::Limit,
            quantity: 5,
            filled_qty: filled,
            leaves_qty: 5 - filled,
            limit_price_micros: Some(5_000_000_000),
            stop_price_micros: None,
            avg_price_micros: avg,
            status,
            raw_status: None,
            event_seq: Some(seq),
            text: None,
        }
    }

    #[test]
    fn ciclo_completo_com_parciais() {
        let mut o = Order::from_request(&req());
        o.mark_submitted();
        assert!(matches!(o.apply(&rep(OrderStatus::Accepted, 0, None, 1)), Applied::Changed { .. }));
        match o.apply(&rep(OrderStatus::PartiallyFilled, 2, Some(5_000_000_000), 2)) {
            Applied::Changed { to, fill: Some(f), .. } => {
                assert_eq!(to, OrderStatus::PartiallyFilled);
                assert_eq!(f.quantity, 2);
                assert_eq!(f.price_micros, Some(5_000_000_000));
            }
            other => panic!("{other:?}"),
        }
        // 3 a mais a 5001: médio (2×5000 + 3×5001)/5 = 5000,6
        match o.apply(&rep(OrderStatus::Filled, 5, Some(5_000_600_000), 3)) {
            Applied::Changed { to, fill: Some(f), .. } => {
                assert_eq!(to, OrderStatus::Filled);
                assert_eq!(f.quantity, 3);
                assert_eq!(f.price_micros, Some(5_001_000_000));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(o.leaves_qty(), 0);
    }

    #[test]
    fn relato_repetido_nao_muda_nada() {
        let mut o = Order::from_request(&req());
        o.apply(&rep(OrderStatus::Accepted, 0, None, 1));
        assert_eq!(o.apply(&rep(OrderStatus::Accepted, 0, None, 1)), Applied::Unchanged);
    }

    #[test]
    fn evento_velho_e_execucao_menor_sao_descartados() {
        let mut o = Order::from_request(&req());
        o.apply(&rep(OrderStatus::PartiallyFilled, 3, Some(5_000_000_000), 5));
        assert!(matches!(o.apply(&rep(OrderStatus::Accepted, 0, None, 4)), Applied::Stale(_)));
        // sem sequência, mas com execução menor
        let mut r = rep(OrderStatus::PartiallyFilled, 1, Some(5_000_000_000), 6);
        r.event_seq = None;
        assert!(matches!(o.apply(&r), Applied::Stale(_)));
        assert_eq!(o.filled_qty, 3);
        assert_eq!(o.status, OrderStatus::PartiallyFilled);
    }

    #[test]
    fn terminal_nao_reabre() {
        let mut o = Order::from_request(&req());
        o.apply(&rep(OrderStatus::Canceled, 0, None, 3));
        assert!(matches!(o.apply(&rep(OrderStatus::Accepted, 0, None, 4)), Applied::Conflict(_)));
        assert_eq!(o.status, OrderStatus::Canceled);
    }

    #[test]
    fn aceita_nao_volta_para_enviada() {
        let mut o = Order::from_request(&req());
        o.apply(&rep(OrderStatus::Accepted, 0, None, 2));
        o.apply(&rep(OrderStatus::Submitted, 0, None, 3));
        assert_eq!(o.status, OrderStatus::Accepted);
    }

    #[test]
    fn aceita_com_execucao_vira_parcial() {
        let mut o = Order::from_request(&req());
        o.apply(&rep(OrderStatus::Accepted, 2, Some(5_000_000_000), 2));
        assert_eq!(o.status, OrderStatus::PartiallyFilled);
    }

    #[test]
    fn cancelada_com_parcial_guarda_a_execucao() {
        let mut o = Order::from_request(&req());
        o.apply(&rep(OrderStatus::PartiallyFilled, 2, Some(5_000_000_000), 1));
        o.mark_pending(OrderStatus::PendingCancel).unwrap();
        // ProfitDLL cosPartiallyFilledCanceled (15) → Canceled com 2 executados
        let r = rep(super::super::profit_status::order_status(15), 2, Some(5_000_000_000), 2);
        assert!(matches!(o.apply(&r), Applied::Changed { to: OrderStatus::Canceled, fill: None, .. }));
        assert_eq!(o.filled_qty, 2);
        assert_eq!(o.leaves_qty(), 0);
    }

    #[test]
    fn cancelamento_recusado_volta_para_aberta() {
        let mut o = Order::from_request(&req());
        o.apply(&rep(OrderStatus::Accepted, 0, None, 1));
        o.mark_pending(OrderStatus::PendingCancel).unwrap();
        assert!(o.mark_pending(OrderStatus::PendingReplace).is_err());
        o.apply(&rep(OrderStatus::Accepted, 0, None, 2));
        assert_eq!(o.status, OrderStatus::Accepted);
    }

    #[test]
    fn alteracao_aceita_muda_preco_e_quantidade() {
        let mut o = Order::from_request(&req());
        o.apply(&rep(OrderStatus::Accepted, 0, None, 1));
        o.mark_pending(OrderStatus::PendingReplace).unwrap();
        let mut r = rep(OrderStatus::Accepted, 0, None, 2);
        r.quantity = 3;
        r.limit_price_micros = Some(4_999_000_000);
        o.apply(&r);
        assert_eq!(o.quantity, 3);
        assert_eq!(o.spec.limit_price_micros, Some(4_999_000_000));
    }

    #[test]
    fn execucao_acima_da_quantidade_e_conflito() {
        let mut o = Order::from_request(&req());
        let mut r = rep(OrderStatus::Filled, 9, Some(5_000_000_000), 1);
        r.quantity = 5;
        assert!(matches!(o.apply(&r), Applied::Conflict(_)));
    }

    #[test]
    fn desconhecida_pode_ser_resolvida() {
        let mut o = Order::from_request(&req());
        o.status = OrderStatus::Unknown;
        o.apply(&rep(OrderStatus::Filled, 5, Some(5_000_000_000), 9));
        assert_eq!(o.status, OrderStatus::Filled);
    }

    #[test]
    fn preco_da_execucao_pelo_medio() {
        assert_eq!(fill_price(0, None, 2, Some(100)), Some(100));
        assert_eq!(fill_price(2, Some(100), 4, Some(110)), Some(120));
        assert_eq!(fill_price(2, None, 4, Some(110)), None); // sem médio antigo, não inventa
        assert_eq!(fill_price(2, Some(100), 2, Some(100)), None);
    }
}
