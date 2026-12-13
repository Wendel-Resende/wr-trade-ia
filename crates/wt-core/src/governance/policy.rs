//! Motor de risco determinístico — regras portadas da WR Trade Pro.
//! Sem LLM: só aritmética e limites. Fail-closed em qualquer ambiguidade.

use crate::governance::types::{Side, TradeProposal};

#[derive(Debug, Clone)]
pub struct RiskPolicy {
    /// Teto de nocional por operação (micros).
    pub max_notional_micros: i64,
    /// Teto de concentração: nocional da proposta / valor da carteira (%).
    pub max_concentration_pct: f64,
    /// Máximo de propostas por hora (rate limit).
    pub max_proposals_per_hour: u32,
    /// Allowlist opcional de símbolos. `None` = qualquer símbolo (decisão
    /// de ago/2026 da WR: sem trava B3 fixa). `Some(vec![])` = rejeita tudo.
    pub allowed_symbols: Option<Vec<String>>,
}

impl Default for RiskPolicy {
    fn default() -> Self {
        Self {
            max_notional_micros: 10_000_000_000, // R$ 10.000
            max_concentration_pct: 20.0,
            max_proposals_per_hour: 10,
            allowed_symbols: None,
        }
    }
}

/// Contexto de portfólio fornecido pelo chamador (Etapa 4: vem do broker).
#[derive(Debug, Clone, Copy)]
pub struct PortfolioContext {
    /// Valor total da carteira em micros.
    pub portfolio_value_micros: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Evaluation {
    pub approved: bool,
    pub reasons: Vec<String>,
}

impl RiskPolicy {
    /// Avalia uma proposta. `recent_proposals_1h` já vem do store.
    pub fn evaluate(
        &self,
        proposal: &TradeProposal,
        portfolio: PortfolioContext,
        recent_proposals_1h: u32,
    ) -> Evaluation {
        let mut reasons = Vec::new();
        let notional = proposal.notional_micros();

        // 1. tamanho da operação
        if notional > self.max_notional_micros {
            reasons.push(format!(
                "rejeitado: nocional {} excede teto {}",
                notional, self.max_notional_micros
            ));
        }

        // 2. concentração (fail-closed: carteira zero ou negativa reprova)
        if portfolio.portfolio_value_micros <= 0 {
            reasons.push("rejeitado: valor de carteira indisponível ou não positivo".into());
        } else {
            let pct = notional as f64 / portfolio.portfolio_value_micros as f64 * 100.0;
            if pct > self.max_concentration_pct {
                reasons.push(format!(
                    "rejeitado: concentração {pct:.1}% excede teto {}%",
                    self.max_concentration_pct
                ));
            }
        }

        // 3. rate limit
        if recent_proposals_1h >= self.max_proposals_per_hour {
            reasons.push(format!(
                "rejeitado: rate limit ({}/{}/h)",
                recent_proposals_1h, self.max_proposals_per_hour
            ));
        }

        // 4. allowlist opcional de símbolos
        if let Some(allow) = &self.allowed_symbols {
            if !allow.iter().any(|s| s.eq_ignore_ascii_case(&proposal.symbol)) {
                reasons.push(format!("rejeitado: símbolo {} fora da allowlist", proposal.symbol));
            }
        }

        // 5. sanidade básica
        if proposal.quantity <= 0 {
            reasons.push("rejeitado: quantidade não positiva".into());
        }
        if proposal.ref_price_micros <= 0 {
            reasons.push("rejeitado: preço de referência inválido".into());
        }
        let _ = Side::Buy; // Side validado na serialização

        Evaluation { approved: reasons.is_empty(), reasons }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proposal(notional: i64) -> TradeProposal {
        TradeProposal {
            spec: Default::default(),
            id: "p1".into(),
            symbol: "WDOF27".into(),
            side: Side::Buy,
            quantity: 1,
            ref_price_micros: notional,
            contract_multiplier: 1.0,
            rationale: "teste".into(),
            source: "ai-local".into(),
            created_at: "2026-12-10T12:00:00".into(),
        }
    }

    fn portfolio() -> PortfolioContext {
        PortfolioContext { portfolio_value_micros: 100_000_000_000 } // R$ 100k
    }

    #[test]
    fn proposta_pequena_aprova() {
        let p = RiskPolicy::default();
        let e = p.evaluate(&proposal(10_000_000), portfolio(), 0); // R$ 10
        assert!(e.approved, "{:?}", e.reasons);
    }

    #[test]
    fn nocional_acima_do_teto_rejeita() {
        let p = RiskPolicy { max_notional_micros: 1_000_000_000, ..Default::default() };
        let e = p.evaluate(&proposal(2_000_000_000), portfolio(), 0);
        assert!(!e.approved);
        assert!(e.reasons[0].contains("nocional"));
    }

    #[test]
    fn concentracao_acima_rejeita() {
        let p = RiskPolicy { max_concentration_pct: 20.0, ..Default::default() };
        // R$ 30k em carteira de R$ 100k = 30%
        let e = p.evaluate(&proposal(30_000_000_000), portfolio(), 0);
        assert!(!e.approved);
        assert!(e.reasons.iter().any(|r| r.contains("concentração")));
    }

    #[test]
    fn carteira_zero_fail_closed() {
        let p = RiskPolicy::default();
        let e = p.evaluate(&proposal(1_000_000), PortfolioContext { portfolio_value_micros: 0 }, 0);
        assert!(!e.approved);
    }

    #[test]
    fn rate_limit() {
        let p = RiskPolicy { max_proposals_per_hour: 2, ..Default::default() };
        let e = p.evaluate(&proposal(1_000_000), portfolio(), 2);
        assert!(!e.approved);
        assert!(e.reasons.iter().any(|r| r.contains("rate limit")));
    }

    #[test]
    fn allowlist_opcional() {
        let p = RiskPolicy { allowed_symbols: Some(vec!["PETR4".into()]), ..Default::default() };
        assert!(!p.evaluate(&proposal(1_000_000), portfolio(), 0).approved);
        let p2 = RiskPolicy { allowed_symbols: None, ..Default::default() };
        assert!(p2.evaluate(&proposal(1_000_000), portfolio(), 0).approved);
    }
}