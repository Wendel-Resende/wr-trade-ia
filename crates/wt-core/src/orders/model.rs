//! Modelo de ordens independente de corretora.
//!
//! A intenção aprovada (`governance::OrderIntent`) diz O QUE o operador
//! liberou. A ordem (`Order`) é o que existe na corretora: tem id próprio,
//! quantidade executada, preço médio e um estado que muda por eventos.
//! Uma intenção gera no máximo uma ordem; zerar posição e cancelar não
//! nascem de intenção, nascem do operador ou do kill switch.

use serde::{Deserialize, Serialize};

use crate::governance::types::Side;

/// Tipos de ordem suportados (os mesmos da ProfitDLL: mercado, limite e
/// stop-limite).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OrderType {
    #[default]
    Market,
    Limit,
    StopLimit,
}

impl OrderType {
    pub fn as_str(&self) -> &'static str {
        match self {
            OrderType::Market => "market",
            OrderType::Limit => "limit",
            OrderType::StopLimit => "stop_limit",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "market" => Some(OrderType::Market),
            "limit" => Some(OrderType::Limit),
            "stop_limit" => Some(OrderType::StopLimit),
            _ => None,
        }
    }
}

/// Como a ordem deve ser enviada. Vai junto da proposta e da intenção,
/// então o operador aprova exatamente este preço.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct OrderSpec {
    #[serde(default)]
    pub order_type: OrderType,
    /// Preço limite em micros (limite e stop-limite).
    #[serde(default)]
    pub limit_price_micros: Option<i64>,
    /// Preço de disparo em micros (só stop-limite).
    #[serde(default)]
    pub stop_price_micros: Option<i64>,
}

impl OrderSpec {
    pub fn market() -> Self {
        Self::default()
    }

    pub fn limit(price_micros: i64) -> Self {
        Self { order_type: OrderType::Limit, limit_price_micros: Some(price_micros), stop_price_micros: None }
    }

    pub fn stop_limit(stop_micros: i64, limit_micros: i64) -> Self {
        Self {
            order_type: OrderType::StopLimit,
            limit_price_micros: Some(limit_micros),
            stop_price_micros: Some(stop_micros),
        }
    }

    /// Confere se os preços batem com o tipo. Lado entra para o stop-limite:
    /// stop de compra dispara para cima, então o limite não pode ficar abaixo
    /// do stop (e o contrário na venda), senão a ordem nasce sem chance.
    pub fn validate(&self, side: Side) -> Result<(), String> {
        let positive = |p: Option<i64>, nome: &str| match p {
            Some(v) if v > 0 => Ok(v),
            Some(v) => Err(format!("{nome} {v} inválido (deve ser > 0)")),
            None => Err(format!("{nome} obrigatório para {}", self.order_type.as_str())),
        };
        match self.order_type {
            OrderType::Market => {
                if self.limit_price_micros.is_some() || self.stop_price_micros.is_some() {
                    return Err("ordem a mercado não leva preço".into());
                }
            }
            OrderType::Limit => {
                positive(self.limit_price_micros, "preço limite")?;
                if self.stop_price_micros.is_some() {
                    return Err("ordem limite não leva stop".into());
                }
            }
            OrderType::StopLimit => {
                let limit = positive(self.limit_price_micros, "preço limite")?;
                let stop = positive(self.stop_price_micros, "preço de stop")?;
                match side {
                    Side::Buy if limit < stop => {
                        return Err("stop de compra com limite abaixo do stop".into())
                    }
                    Side::Sell if limit > stop => {
                        return Err("stop de venda com limite acima do stop".into())
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

/// Pedido de ordem para a corretora.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderRequest {
    /// Id nosso (= id da intenção). Vai para a corretora como ClOrdID/
    /// comentário e é a chave da reconciliação.
    pub client_id: String,
    pub symbol: String,
    pub side: Side,
    pub quantity: i64,
    pub spec: OrderSpec,
}

impl OrderRequest {
    pub fn validate(&self) -> Result<(), String> {
        if self.client_id.trim().is_empty() {
            return Err("ordem sem id".into());
        }
        if self.symbol.trim().is_empty() {
            return Err("ordem sem ativo".into());
        }
        if self.quantity <= 0 {
            return Err(format!("quantidade {} inválida (deve ser > 0)", self.quantity));
        }
        self.spec.validate(self.side)
    }
}

/// Alteração de ordem aberta (ProfitDLL `SendChangeOrderV2`: preço, stop e
/// quantidade). Campo ausente = mantém.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ModifyRequest {
    pub quantity: Option<i64>,
    pub limit_price_micros: Option<i64>,
    pub stop_price_micros: Option<i64>,
}

/// Tipo de posição para zerar (ProfitDLL: day trade ou consolidada).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PositionKind {
    #[default]
    DayTrade,
    Consolidated,
}

/// Estado normalizado da ordem. Cada corretora traduz os seus códigos para
/// estes (ver `profit_status` para a ProfitDLL).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderStatus {
    /// Gravada aqui, ainda não saiu.
    Created,
    /// Saiu do núcleo, sem confirmação da bolsa (inclui os passos internos
    /// da corretora: roteador, Hades, envio ao broker).
    Submitted,
    /// Aceita e aberta no livro.
    Accepted,
    PartiallyFilled,
    /// Pedido de alteração em curso.
    PendingReplace,
    /// Pedido de cancelamento em curso.
    PendingCancel,
    Filled,
    /// Cancelada (pode ter execução parcial antes: ver `filled_qty`).
    Canceled,
    /// Recusada (pode ter execução parcial antes).
    Rejected,
    /// Venceu (fim do dia ou validade).
    Expired,
    /// O núcleo perdeu o fio: conferir na corretora antes de qualquer coisa.
    Unknown,
}

impl OrderStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            OrderStatus::Filled | OrderStatus::Canceled | OrderStatus::Rejected | OrderStatus::Expired
        )
    }

    /// Ordem ainda pode executar no mercado (conta para exposição).
    pub fn is_working(&self) -> bool {
        matches!(
            self,
            OrderStatus::Submitted
                | OrderStatus::Accepted
                | OrderStatus::PartiallyFilled
                | OrderStatus::PendingReplace
                | OrderStatus::PendingCancel
                | OrderStatus::Unknown
        )
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            OrderStatus::Created => "created",
            OrderStatus::Submitted => "submitted",
            OrderStatus::Accepted => "accepted",
            OrderStatus::PartiallyFilled => "partially_filled",
            OrderStatus::PendingReplace => "pending_replace",
            OrderStatus::PendingCancel => "pending_cancel",
            OrderStatus::Filled => "filled",
            OrderStatus::Canceled => "canceled",
            OrderStatus::Rejected => "rejected",
            OrderStatus::Expired => "expired",
            OrderStatus::Unknown => "unknown",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "created" => OrderStatus::Created,
            "submitted" => OrderStatus::Submitted,
            "accepted" => OrderStatus::Accepted,
            "partially_filled" => OrderStatus::PartiallyFilled,
            "pending_replace" => OrderStatus::PendingReplace,
            "pending_cancel" => OrderStatus::PendingCancel,
            "filled" => OrderStatus::Filled,
            "canceled" => OrderStatus::Canceled,
            "rejected" => OrderStatus::Rejected,
            "expired" => OrderStatus::Expired,
            "unknown" => OrderStatus::Unknown,
            _ => return None,
        })
    }
}

/// Retrato de uma ordem vindo da corretora (callback de ordem, consulta de
/// detalhes ou enumeração). Equivale ao `TConnectorOrder` da ProfitDLL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderReport {
    /// Id da corretora (ProfitDLL: LocalOrderID). Pode faltar logo no envio.
    pub broker_id: Option<String>,
    /// Nosso id, quando a corretora devolve (ProfitDLL: ClOrderID).
    pub client_id: Option<String>,
    pub symbol: String,
    pub side: Side,
    pub order_type: OrderType,
    pub quantity: i64,
    pub filled_qty: i64,
    pub leaves_qty: i64,
    pub limit_price_micros: Option<i64>,
    pub stop_price_micros: Option<i64>,
    pub avg_price_micros: Option<i64>,
    pub status: OrderStatus,
    /// Código original da corretora, guardado para auditoria.
    pub raw_status: Option<i32>,
    /// Sequência de evento da corretora (ProfitDLL: EventID). Relato com
    /// sequência menor que a já vista é velho e é ignorado.
    pub event_seq: Option<i64>,
    pub text: Option<String>,
}

/// Execução derivada da mudança de `filled_qty` (a fita com corretora
/// compradora e vendedora vem pelo callback de negócios, não daqui).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fill {
    pub client_id: String,
    pub symbol: String,
    pub side: Side,
    pub quantity: i64,
    /// Preço desta execução, deduzido do preço médio antes e depois.
    pub price_micros: Option<i64>,
}

/// Posição na corretora (ProfitDLL `GetPositionV2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PositionReport {
    /// Compra positiva, venda negativa.
    pub net_qty: i64,
    pub avg_price_micros: Option<i64>,
}
