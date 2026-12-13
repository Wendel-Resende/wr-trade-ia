//! Interface única de corretora.
//!
//! Tudo que envia, altera ou cancela ordem passa por `Broker`. Implementam:
//! - `GatewayBroker`: adaptador do MCP do MT5 (só ordem a mercado hoje);
//! - corretora simulada do backtest (etapa 3);
//! - conector ProfitDLL (etapa 4).
//!
//! Erros separam o que é certo do que é dúvida: `Rejected` garante que a
//! ordem não existe; `Transport` quer dizer que não dá para saber, e a ordem
//! vira `Unknown` até a reconciliação.

use async_trait::async_trait;

use super::model::*;
use crate::executor::{OrderGateway, Mt5OrderGateway};
use crate::governance::types::Side;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BrokerError {
    /// Recusa clara: nada foi criado na corretora.
    #[error("corretora recusou: {0}")]
    Rejected(String),
    /// Falha de comunicação depois de sair do núcleo: estado incerto.
    #[error("sem confirmação da corretora: {0}")]
    Transport(String),
    /// Roteamento fora do ar: nada saiu.
    #[error("roteamento indisponível: {0}")]
    Unavailable(String),
    /// A corretora (ou este conector) não faz isso.
    #[error("não suportado por este conector: {0}")]
    Unsupported(String),
}

/// Confirmação imediata do envio.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubmitAck {
    /// Id da corretora devolvido na hora (ProfitDLL: retorno do SendOrder).
    pub broker_id: Option<String>,
    /// Retrato da ordem, se a corretora já mandou junto.
    pub report: Option<OrderReport>,
}

#[async_trait]
pub trait Broker: Send + Sync {
    /// Nome curto para auditoria ("mt5", "profitdll", "sim").
    fn name(&self) -> &str;

    /// Tipos de ordem que este conector envia.
    fn supports(&self, order_type: OrderType) -> bool;

    async fn routing_ok(&self) -> Result<(), BrokerError>;

    /// Checagem seca, sem enviar. Padrão: nada a conferir.
    async fn check(&self, _req: &OrderRequest) -> Result<(), BrokerError> {
        Ok(())
    }

    async fn submit(&self, req: &OrderRequest) -> Result<SubmitAck, BrokerError>;

    async fn modify(&self, broker_id: &str, m: &ModifyRequest) -> Result<(), BrokerError>;

    async fn cancel(&self, broker_id: &str) -> Result<(), BrokerError>;

    /// Cancela todas as ordens abertas (do ativo, ou da conta com `None`).
    /// Devolve quantas foram pedidas, quando a corretora informa.
    async fn cancel_all(&self, symbol: Option<&str>) -> Result<u32, BrokerError>;

    /// Zera a posição do ativo na própria corretora (ProfitDLL
    /// `SendZeroPositionV2`, a mercado).
    async fn zero_position(&self, symbol: &str, kind: PositionKind) -> Result<SubmitAck, BrokerError>;

    /// Todas as ordens do dia que a corretora conhece (reconciliação).
    async fn orders(&self) -> Result<Vec<OrderReport>, BrokerError>;

    async fn position(&self, symbol: &str) -> Result<PositionReport, BrokerError>;

    async fn equity_micros(&self) -> Result<i64, BrokerError>;

    /// Relatos acumulados desde a última chamada (os callbacks só copiam
    /// para uma fila; quem drena é o motor, fora do callback).
    async fn poll_updates(&self) -> Result<Vec<OrderReport>, BrokerError>;
}

/// Adaptador do gateway MT5 (MCP) para a interface de corretora.
///
/// Limites conhecidos: o MCP do MT5 usado hoje só tem envio a mercado,
/// checagem, posições e conta. Alterar, cancelar uma ordem, listar ordens e
/// zerar respondem `Unsupported` em vez de fingir sucesso.
pub struct GatewayBroker<'a, G: OrderGateway> {
    gateway: &'a G,
}

impl<'a, G: OrderGateway> GatewayBroker<'a, G> {
    pub fn new(gateway: &'a G) -> Self {
        Self { gateway }
    }

    pub fn inner(&self) -> &G {
        self.gateway
    }

    fn side_str(side: Side) -> &'static str {
        if side == Side::Buy { "buy" } else { "sell" }
    }

    fn market_only(req: &OrderRequest) -> Result<(), BrokerError> {
        if req.spec.order_type != OrderType::Market {
            return Err(BrokerError::Unsupported(format!(
                "MT5 via MCP só envia a mercado (pedido {})",
                req.spec.order_type.as_str()
            )));
        }
        Ok(())
    }
}

#[async_trait]
impl<'a, G: OrderGateway> Broker for GatewayBroker<'a, G> {
    fn name(&self) -> &str {
        "mt5"
    }

    fn supports(&self, order_type: OrderType) -> bool {
        order_type == OrderType::Market
    }

    async fn routing_ok(&self) -> Result<(), BrokerError> {
        self.gateway.routing_ok().await.map_err(|e| BrokerError::Unavailable(e.to_string()))
    }

    async fn check(&self, req: &OrderRequest) -> Result<(), BrokerError> {
        Self::market_only(req)?;
        let lots = Mt5OrderGateway::lots_of(req.quantity).map_err(|e| BrokerError::Rejected(e.to_string()))?;
        self.gateway
            .check_market_order(&req.symbol, Self::side_str(req.side), lots)
            .await
            .map(|_| ())
            .map_err(|e| BrokerError::Rejected(e.to_string()))
    }

    async fn submit(&self, req: &OrderRequest) -> Result<SubmitAck, BrokerError> {
        Self::market_only(req)?;
        let lots = Mt5OrderGateway::lots_of(req.quantity).map_err(|e| BrokerError::Rejected(e.to_string()))?;
        // Erro aqui é incerto: a ordem pode ter chegado ao MT5.
        let v = self
            .gateway
            .send_market_order(&req.symbol, Self::side_str(req.side), lots, &req.client_id)
            .await
            .map_err(|e| BrokerError::Transport(e.to_string()))?;
        let broker_id = v
            .pointer("/order")
            .and_then(|o| o.get("ticket").or_else(|| o.get("id")))
            .map(|t| t.as_str().map(str::to_string).unwrap_or_else(|| t.to_string()));
        Ok(SubmitAck { broker_id, report: None })
    }

    async fn modify(&self, _broker_id: &str, _m: &ModifyRequest) -> Result<(), BrokerError> {
        Err(BrokerError::Unsupported("alterar ordem no MT5 via MCP".into()))
    }

    async fn cancel(&self, _broker_id: &str) -> Result<(), BrokerError> {
        Err(BrokerError::Unsupported("cancelar ordem no MT5 via MCP".into()))
    }

    async fn cancel_all(&self, symbol: Option<&str>) -> Result<u32, BrokerError> {
        if symbol.is_some() {
            return Err(BrokerError::Unsupported("cancelar por ativo no MT5 via MCP".into()));
        }
        self.gateway
            .cancel_all_orders()
            .await
            .map_err(|e| BrokerError::Transport(e.to_string()))
    }

    async fn zero_position(&self, _symbol: &str, _kind: PositionKind) -> Result<SubmitAck, BrokerError> {
        Err(BrokerError::Unsupported("zerar posição no MT5 via MCP".into()))
    }

    async fn orders(&self) -> Result<Vec<OrderReport>, BrokerError> {
        Err(BrokerError::Unsupported("listar ordens no MT5 via MCP".into()))
    }

    async fn position(&self, symbol: &str) -> Result<PositionReport, BrokerError> {
        let net = self
            .gateway
            .net_position(symbol)
            .await
            .map_err(|e| BrokerError::Transport(e.to_string()))?;
        Ok(PositionReport { net_qty: net, avg_price_micros: None })
    }

    async fn equity_micros(&self) -> Result<i64, BrokerError> {
        self.gateway
            .account_equity_micros()
            .await
            .map_err(|e| BrokerError::Transport(e.to_string()))
    }

    async fn poll_updates(&self) -> Result<Vec<OrderReport>, BrokerError> {
        Ok(Vec::new())
    }
}
