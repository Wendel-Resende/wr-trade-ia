//! Motor de ordens: liga a máquina de estados, a persistência e a corretora.
//!
//! - `submit`: grava a ordem antes de enviar (queda no meio = `Submitted`
//!   no banco, e a reconciliação resolve); recusa clara vira `Rejected`;
//!   dúvida vira `Unknown`, sem reenvio.
//! - `modify` / `cancel`: marcam pedido em curso e esperam o relato.
//! - `on_report`: aplica um relato (callback drenado da fila, consulta ou
//!   enumeração). Não chama a corretora, então pode rodar logo depois de
//!   drenar a fila sem risco de reentrar na DLL.
//! - `reconcile`: ao conectar, compara o que a corretora diz com o banco.
//!
//! Alterar, cancelar e zerar não passam pelo fluxo de intenção, mas o
//! motor exige papel de operador para alterar e zerar (mudam exposição).
//! Cancelar só reduz risco e fica liberado para o kill switch e o agente.

use serde::Serialize;

use super::broker::{Broker, BrokerError};
use super::model::*;
use super::state::{Applied, Order};
use crate::governance::store::GovernanceStore;
use crate::governance::types::{GovernanceError, IntentStatus};

pub struct OrderEngine<'a, B: Broker + ?Sized> {
    store: &'a GovernanceStore,
    broker: &'a B,
}

/// Resultado de aplicar um relato.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReportOutcome {
    Changed { client_id: String, from: OrderStatus, to: OrderStatus, fill: Option<Fill> },
    Unchanged { client_id: String },
    Stale { client_id: String, why: String },
    Conflict { client_id: String, why: String },
    /// Ordem que não saiu daqui (outra tela, mesa da corretora).
    External { client_id: String, broker_id: Option<String> },
}

/// O que a reconciliação encontrou.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ReconcileReport {
    pub broker: String,
    /// Quantas ordens a corretora listou (`None` = conector não lista).
    pub broker_orders: Option<usize>,
    pub updated: Vec<String>,
    pub external: Vec<String>,
    /// Ordens abertas aqui que a corretora não listou: viram `Unknown`.
    pub missing: Vec<String>,
    /// Intenções em `Unknown` resolvidas pela ordem encontrada.
    pub intents_resolved: Vec<String>,
    pub positions: Vec<(String, PositionReport)>,
    pub notes: Vec<String>,
}

fn gw(e: BrokerError) -> GovernanceError {
    GovernanceError::Gateway(e.to_string())
}

impl<'a, B: Broker + ?Sized> OrderEngine<'a, B> {
    pub fn new(store: &'a GovernanceStore, broker: &'a B) -> Self {
        Self { store, broker }
    }

    pub fn broker(&self) -> &B {
        self.broker
    }

    fn load(&self, client_id: &str) -> Result<Order, GovernanceError> {
        self.store
            .order_get(client_id)?
            .ok_or_else(|| GovernanceError::UnknownOrder(client_id.to_string()))
    }

    fn broker_id_of(o: &Order) -> Result<String, GovernanceError> {
        o.broker_id.clone().ok_or_else(|| {
            GovernanceError::OrderState(format!("ordem {} ainda sem id da corretora", o.client_id))
        })
    }

    /// Envia uma ordem nova. Cada `client_id` sai no máximo uma vez.
    pub async fn submit(&self, req: &OrderRequest, intent_id: Option<&str>) -> Result<Order, GovernanceError> {
        req.validate().map_err(GovernanceError::OrderState)?;
        if !self.broker.supports(req.spec.order_type) {
            return Err(GovernanceError::OrderState(format!(
                "{} não envia ordem {}",
                self.broker.name(),
                req.spec.order_type.as_str()
            )));
        }
        let mut o = Order::from_request(req);
        o.mark_submitted();
        // grava ANTES de chamar a corretora; id repetido = AlreadySubmitted
        self.store.order_insert(&o, intent_id)?;

        match self.broker.submit(req).await {
            Ok(ack) => {
                if ack.broker_id.is_some() {
                    o.broker_id = ack.broker_id.clone();
                }
                if let Some(r) = &ack.report {
                    let mut r = r.clone();
                    if r.broker_id.is_none() {
                        r.broker_id = o.broker_id.clone();
                    }
                    self.record(&mut o, &r)?;
                } else {
                    self.store.order_save(&o)?;
                }
                self.store.order_event(&o.client_id, "sent", Some(o.status), None,
                    o.broker_id.as_deref().unwrap_or(""))?;
            }
            Err(BrokerError::Rejected(m)) | Err(BrokerError::Unavailable(m)) | Err(BrokerError::Unsupported(m)) => {
                o.status = OrderStatus::Rejected;
                o.text = Some(m.clone());
                self.store.order_save(&o)?;
                self.store.order_event(&o.client_id, "rejected", Some(o.status), None, &m)?;
            }
            Err(BrokerError::Transport(m)) => {
                o.status = OrderStatus::Unknown;
                o.text = Some(m.clone());
                self.store.order_save(&o)?;
                self.store.order_event(&o.client_id, "unknown", Some(o.status), None, &m)?;
            }
        }
        Ok(o)
    }

    /// Altera preço, stop ou quantidade de uma ordem aberta. Só o operador;
    /// a quantidade não pode passar da que foi aprovada.
    pub async fn modify(&self, client_id: &str, m: &ModifyRequest) -> Result<Order, GovernanceError> {
        self.store.require_operator("alterar ordem")?;
        let mut o = self.load(client_id)?;
        if o.external {
            return Err(GovernanceError::OrderState("ordem externa: alterar na plataforma de origem".into()));
        }
        if let Some(q) = m.quantity {
            if q <= o.filled_qty || q > o.quantity {
                return Err(GovernanceError::OrderState(format!(
                    "quantidade {q} fora do intervalo ({} executados, {} aprovados)",
                    o.filled_qty, o.quantity
                )));
            }
        }
        let mut spec = o.spec;
        if m.limit_price_micros.is_some() {
            spec.limit_price_micros = m.limit_price_micros;
        }
        if m.stop_price_micros.is_some() {
            spec.stop_price_micros = m.stop_price_micros;
        }
        spec.validate(o.side).map_err(GovernanceError::OrderState)?;
        let broker_id = Self::broker_id_of(&o)?;
        o.mark_pending(OrderStatus::PendingReplace).map_err(GovernanceError::OrderState)?;
        let prev = o.clone();
        self.store.order_save(&o)?;
        match self.broker.modify(&broker_id, m).await {
            Ok(()) => {
                self.store.order_event(client_id, "modify-sent", Some(o.status), None, &format!("{m:?}"))?;
                Ok(o)
            }
            Err(e) => self.undo_pending(prev, "modify", e),
        }
    }

    /// Pede o cancelamento de uma ordem aberta.
    pub async fn cancel(&self, client_id: &str) -> Result<Order, GovernanceError> {
        let mut o = self.load(client_id)?;
        let broker_id = Self::broker_id_of(&o)?;
        o.mark_pending(OrderStatus::PendingCancel).map_err(GovernanceError::OrderState)?;
        let prev = o.clone();
        self.store.order_save(&o)?;
        match self.broker.cancel(&broker_id).await {
            Ok(()) => {
                self.store.order_event(client_id, "cancel-sent", Some(o.status), None, "")?;
                Ok(o)
            }
            Err(e) => self.undo_pending(prev, "cancel", e),
        }
    }

    /// Pedido de alteração/cancelamento que não saiu: volta ao estado
    /// anterior se a recusa é clara; vira `Unknown` se é dúvida.
    fn undo_pending(&self, mut o: Order, what: &str, e: BrokerError) -> Result<Order, GovernanceError> {
        let restored = match &e {
            BrokerError::Transport(_) => OrderStatus::Unknown,
            _ => {
                if o.filled_qty > 0 { OrderStatus::PartiallyFilled } else { OrderStatus::Accepted }
            }
        };
        o.status = restored;
        self.store.order_save(&o)?;
        self.store.order_event(&o.client_id, &format!("{what}-failed"), Some(o.status), None, &e.to_string())?;
        Err(gw(e))
    }

    /// Cancela tudo (kill switch) ou tudo de um ativo.
    pub async fn cancel_all(&self, symbol: Option<&str>) -> Result<u32, GovernanceError> {
        let n = self.broker.cancel_all(symbol).await.map_err(gw)?;
        self.store.audit_public("orders-cancel-all", &format!("{} {n}", symbol.unwrap_or("conta")))?;
        Ok(n)
    }

    /// Zera a posição do ativo na corretora. Só o operador.
    pub async fn zero_position(&self, symbol: &str, kind: PositionKind) -> Result<Option<String>, GovernanceError> {
        self.store.require_operator("zerar posição")?;
        let ack = self.broker.zero_position(symbol, kind).await.map_err(gw)?;
        self.store.audit_public("orders-zero-position",
            &format!("{symbol} {}", ack.broker_id.as_deref().unwrap_or("-")))?;
        if let Some(r) = ack.report {
            self.on_report(&r)?;
        }
        Ok(ack.broker_id)
    }

    fn record(&self, o: &mut Order, r: &OrderReport) -> Result<ReportOutcome, GovernanceError> {
        let id = o.client_id.clone();
        Ok(match o.apply(r) {
            Applied::Changed { from, to, fill } => {
                self.store.order_save(o)?;
                self.store.order_event(&id, "report", Some(to), fill.as_ref(),
                    r.text.as_deref().unwrap_or(""))?;
                ReportOutcome::Changed { client_id: id, from, to, fill }
            }
            Applied::Unchanged => ReportOutcome::Unchanged { client_id: id },
            Applied::Stale(why) => ReportOutcome::Stale { client_id: id, why },
            Applied::Conflict(why) => {
                self.store.order_event(&id, "conflict", Some(r.status), None, &why)?;
                ReportOutcome::Conflict { client_id: id, why }
            }
        })
    }

    /// Aplica um relato da corretora. Não chama a corretora.
    pub fn on_report(&self, r: &OrderReport) -> Result<ReportOutcome, GovernanceError> {
        let found = match &r.broker_id {
            Some(b) => self.store.order_by_broker_id(b)?,
            None => None,
        };
        let found = match found {
            Some(o) => Some(o),
            None => match &r.client_id {
                Some(c) => self.store.order_get(c)?,
                None => None,
            },
        };
        match found {
            Some(mut o) => self.record(&mut o, r),
            None => {
                let client_id = match (&r.client_id, &r.broker_id) {
                    (Some(c), _) => c.clone(),
                    (None, Some(b)) => format!("ext-{b}"),
                    (None, None) => {
                        return Err(GovernanceError::OrderState("relato sem id nenhum".into()))
                    }
                };
                let o = Order::from_external(r, client_id.clone());
                self.store.order_insert(&o, None)?;
                self.store.order_event(&client_id, "external", Some(o.status), None, "")?;
                Ok(ReportOutcome::External { client_id, broker_id: r.broker_id.clone() })
            }
        }
    }

    /// Drena a fila da corretora e aplica cada relato.
    pub async fn poll(&self) -> Result<Vec<ReportOutcome>, GovernanceError> {
        let reports = self.broker.poll_updates().await.map_err(gw)?;
        reports.iter().map(|r| self.on_report(r)).collect()
    }

    /// Reconciliação ao conectar: ordens do dia, posições dos ativos
    /// pedidos e intenções que ficaram em `Unknown`.
    pub async fn reconcile(&self, symbols: &[&str]) -> Result<ReconcileReport, GovernanceError> {
        let mut rep = ReconcileReport { broker: self.broker.name().to_string(), ..Default::default() };

        match self.broker.orders().await {
            Ok(list) => {
                rep.broker_orders = Some(list.len());
                let mut seen_broker = std::collections::HashSet::new();
                let mut seen_client = std::collections::HashSet::new();
                for r in &list {
                    if let Some(b) = &r.broker_id {
                        seen_broker.insert(b.clone());
                    }
                    if let Some(c) = &r.client_id {
                        seen_client.insert(c.clone());
                    }
                    match self.on_report(r)? {
                        ReportOutcome::Changed { client_id, .. } => rep.updated.push(client_id),
                        ReportOutcome::External { client_id, .. } => rep.external.push(client_id),
                        ReportOutcome::Conflict { client_id, why } => {
                            rep.notes.push(format!("{client_id}: {why}"))
                        }
                        _ => {}
                    }
                }
                for mut o in self.store.orders_working()? {
                    let listed = o.broker_id.as_ref().is_some_and(|b| seen_broker.contains(b))
                        || seen_client.contains(&o.client_id);
                    if !listed && !o.external {
                        if o.status != OrderStatus::Unknown {
                            o.status = OrderStatus::Unknown;
                            self.store.order_save(&o)?;
                            self.store.order_event(&o.client_id, "missing", Some(o.status), None,
                                "corretora não listou a ordem")?;
                        }
                        rep.missing.push(o.client_id);
                    }
                }
            }
            Err(BrokerError::Unsupported(m)) => rep.notes.push(format!("ordens não conferidas: {m}")),
            Err(e) => return Err(gw(e)),
        }

        // intenções que ficaram em dúvida no envio
        for (id, _, _, _, status) in self.store.list_intents()? {
            if status != serde_json::to_string(&IntentStatus::Unknown).unwrap_or_default() {
                continue;
            }
            if let Some(o) = self.store.order_get(&id)? {
                let resolved = match o.status {
                    OrderStatus::Rejected if o.filled_qty == 0 => Some(IntentStatus::Rejected),
                    OrderStatus::Unknown | OrderStatus::Submitted | OrderStatus::Created => None,
                    _ => Some(IntentStatus::Executed),
                };
                if let Some(s) = resolved {
                    self.store.resolve_unknown_intent(&id, s)?;
                    rep.intents_resolved.push(id);
                }
            }
        }

        for s in symbols {
            match self.broker.position(s).await {
                Ok(p) => rep.positions.push((s.to_string(), p)),
                Err(e) => rep.notes.push(format!("posição {s}: {e}")),
            }
        }
        self.store.audit_public("orders-reconciled", &format!(
            "{} atualizadas, {} externas, {} sumidas, {} intenções resolvidas",
            rep.updated.len(), rep.external.len(), rep.missing.len(), rep.intents_resolved.len()
        ))?;
        Ok(rep)
    }
}
