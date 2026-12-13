//! Tradução dos códigos da ProfitDLL para o modelo normalizado.
//!
//! Fonte: manual da ProfitDLL (pt-BR), tipos `TConnectorOrderStatus`,
//! `TConnectorOrderType`, `TConnectorOrderSide` e
//! `TConnectorTradingMessageResultCode`. Código próprio; nenhum trecho de
//! outra plataforma foi copiado.

use super::model::{OrderStatus, OrderType};
use crate::governance::types::Side;

/// `TConnectorOrderStatus` → estado normalizado. Código que o manual não
/// lista vira `Unknown` (conferir), nunca um estado otimista.
pub fn order_status(code: i32) -> OrderStatus {
    use OrderStatus::*;
    match code {
        0 => Accepted,          // cosNew
        1 => PartiallyFilled,   // cosPartiallyFilled
        2 => Filled,            // cosFilled
        3 => Expired,           // cosDoneForDay
        4 => Canceled,          // cosCanceled
        5 => Accepted,          // cosReplaced (continua aberta com novos dados)
        6 => PendingCancel,     // cosPendingCancel
        7 => Accepted,          // cosStopped (preço garantido, segue aberta)
        8 => Rejected,          // cosRejected
        9 => Accepted,          // cosSuspended (aberta, sem negociar agora)
        10 => Submitted,        // cosPendingNew
        11 => Accepted,         // cosCalculated
        12 => Expired,          // cosExpired
        13 => Accepted,         // cosAcceptedForBidding
        14 => PendingReplace,   // cosPendingReplace
        15 => Canceled,         // cosPartiallyFilledCanceled
        16 => Submitted,        // cosReceived
        17 => Expired,          // cosPartiallyFilledExpired
        18 => Rejected,         // cosPartiallyFilledRejected
        200 => Unknown,         // cosUnknown
        201 => Submitted,       // cosHadesCreated
        202 => Submitted,       // cosBrokerSent
        203 => Submitted,       // cosClientCreated
        204 => Rejected,        // cosOrderNotCreated
        205 => Canceled,        // cosCanceledByAdmin
        206 => Submitted,       // cosDelayFixGateway
        207 => Accepted,        // cosScheduledOrder
        _ => Unknown,
    }
}

/// `TConnectorOrderType` (1 mercado, 2 limite, 4 stop-limite).
pub fn order_type(code: i32) -> Option<OrderType> {
    match code {
        1 => Some(OrderType::Market),
        2 => Some(OrderType::Limit),
        4 => Some(OrderType::StopLimit),
        _ => None,
    }
}

pub fn order_type_code(t: OrderType) -> i32 {
    match t {
        OrderType::Market => 1,
        OrderType::Limit => 2,
        OrderType::StopLimit => 4,
    }
}

/// `TConnectorOrderSide` (1 compra, 2 venda).
pub fn side(code: i32) -> Option<Side> {
    match code {
        1 => Some(Side::Buy),
        2 => Some(Side::Sell),
        _ => None,
    }
}

pub fn side_code(s: Side) -> i32 {
    match s {
        Side::Buy => 1,
        Side::Sell => 2,
    }
}

/// O que um `TConnectorTradingMessageResultCode` diz sobre o envio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageOutcome {
    /// Ainda caminhando (iniciando, enviado ao roteador, à corretora, ao
    /// mercado).
    InFlight,
    /// Aceita pelo mercado.
    Accepted,
    /// Recusada em algum ponto: a ordem não existe.
    Rejected,
    /// Sem conexão de roteamento: nada saiu.
    NotConnected,
    /// Código que este núcleo não conhece: tratar como desconhecido.
    Other,
}

pub fn message_outcome(code: i32) -> MessageOutcome {
    match code {
        0 | 2 | 4 | 6 | 8 => MessageOutcome::InFlight,
        1 => MessageOutcome::NotConnected,
        3 | 5 | 7 | 9 => MessageOutcome::Rejected,
        10 => MessageOutcome::Accepted,
        24 => MessageOutcome::Rejected, // bloqueada pelo risco da corretora
        _ => MessageOutcome::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn todos_os_codigos_do_manual_tem_traducao() {
        let conhecidos = (0..=18).chain(200..=207);
        for c in conhecidos {
            // nenhum código conhecido pode cair no "não sei" por engano,
            // exceto o próprio cosUnknown (200)
            if c != 200 {
                assert_ne!(order_status(c), OrderStatus::Unknown, "código {c}");
            }
        }
        assert_eq!(order_status(999), OrderStatus::Unknown);
        assert_eq!(order_status(-1), OrderStatus::Unknown);
    }

    #[test]
    fn parciais_terminais_ficam_terminais() {
        for c in [15, 17, 18] {
            assert!(order_status(c).is_terminal(), "código {c}");
        }
        assert_eq!(order_status(15), OrderStatus::Canceled);
        assert_eq!(order_status(17), OrderStatus::Expired);
        assert_eq!(order_status(18), OrderStatus::Rejected);
    }

    #[test]
    fn tipos_e_lados_vao_e_voltam() {
        for t in [OrderType::Market, OrderType::Limit, OrderType::StopLimit] {
            assert_eq!(order_type(order_type_code(t)), Some(t));
        }
        assert_eq!(order_type(3), None);
        for s in [Side::Buy, Side::Sell] {
            assert_eq!(side(side_code(s)), Some(s));
        }
        assert_eq!(side(0), None);
    }

    #[test]
    fn resultado_de_mensagem() {
        assert_eq!(message_outcome(10), MessageOutcome::Accepted);
        assert_eq!(message_outcome(7), MessageOutcome::Rejected);
        assert_eq!(message_outcome(24), MessageOutcome::Rejected);
        assert_eq!(message_outcome(1), MessageOutcome::NotConnected);
        assert_eq!(message_outcome(6), MessageOutcome::InFlight);
        assert_eq!(message_outcome(99), MessageOutcome::Other);
    }
}
