//! Limites de execução checados no núcleo imediatamente antes de cada envio.
//!
//! Diferente do `RiskPolicy` (que avalia a proposta), estes limites olham o
//! estado da conta no momento do envio: posição atual, resultado do dia,
//! ritmo de ordens e horário. Tudo determinístico e fail-closed: dado
//! ausente ou configuração inválida = não envia.
//!
//! Configuração em JSON (ver `docs/LIMITES-EXECUCAO.md`). Quantidades na
//! mesma unidade da intenção (contratos ou ações).

use chrono::{DateTime, Datelike, FixedOffset, NaiveTime, Timelike, Utc, Weekday};
use serde::{Deserialize, Serialize};

use crate::governance::types::{GovernanceError, Side};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionLimits {
    /// Quantidade máxima por ordem.
    pub max_qty_per_order: i64,
    /// Posição líquida máxima por ativo, em módulo, depois da ordem.
    pub max_position_per_symbol: i64,
    /// Perda máxima do dia em micros (positivo). Atingiu, para de enviar.
    pub max_daily_loss_micros: i64,
    /// Envios máximos nos últimos 60 segundos.
    pub max_orders_per_minute: u32,
    /// Ativos permitidos. Lista vazia = nenhum (fail-closed).
    pub allowed_symbols: Vec<String>,
    /// Janela de envio no horário local do pregão, "HH:MM".
    pub session_start: String,
    pub session_end: String,
    /// Fuso do pregão em minutos em relação ao UTC (B3: -180).
    #[serde(default = "default_offset")]
    pub utc_offset_minutes: i32,
    /// Libera sábado e domingo (mercados 24/7, como cripto; backtest da
    /// gravação Binance). Padrão: bloqueado, como a B3.
    #[serde(default)]
    pub allow_weekends: bool,
}

fn default_offset() -> i32 {
    -180
}

impl Default for ExecutionLimits {
    /// Padrão conservador: 1 contrato, nenhum ativo liberado. O operador
    /// precisa configurar a lista de ativos para qualquer envio acontecer.
    fn default() -> Self {
        Self {
            max_qty_per_order: 1,
            max_position_per_symbol: 1,
            max_daily_loss_micros: 200_000_000, // R$ 200
            max_orders_per_minute: 2,
            allowed_symbols: Vec::new(),
            session_start: "09:05".into(),
            session_end: "17:50".into(),
            utc_offset_minutes: default_offset(),
            allow_weekends: false,
        }
    }
}

/// Estado da conta no momento do envio.
#[derive(Debug, Clone)]
pub struct SendContext {
    pub symbol: String,
    pub side: Side,
    pub quantity: i64,
    /// Posição líquida atual no ativo (compra positiva, venda negativa).
    pub current_position: i64,
    /// Resultado do dia em micros (negativo = perda).
    pub day_pnl_micros: i64,
    /// Envios nos últimos 60 s, já registrados.
    pub orders_last_minute: u32,
    pub now: DateTime<Utc>,
}

impl ExecutionLimits {
    pub fn from_json(text: &str) -> Result<Self, GovernanceError> {
        let l: Self =
            serde_json::from_str(text).map_err(|e| GovernanceError::BadLimits(e.to_string()))?;
        l.validate()?;
        Ok(l)
    }

    /// Lê do arquivo; sem arquivo, usa o padrão conservador.
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, GovernanceError> {
        match std::fs::read_to_string(path.as_ref()) {
            Ok(t) => Self::from_json(&t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(GovernanceError::BadLimits(e.to_string())),
        }
    }

    pub fn validate(&self) -> Result<(), GovernanceError> {
        let bad = |m: &str| Err(GovernanceError::BadLimits(m.into()));
        if self.max_qty_per_order <= 0 {
            return bad("max_qty_per_order deve ser > 0");
        }
        if self.max_position_per_symbol <= 0 {
            return bad("max_position_per_symbol deve ser > 0");
        }
        if self.max_daily_loss_micros <= 0 {
            return bad("max_daily_loss_micros deve ser > 0");
        }
        if self.max_orders_per_minute == 0 {
            return bad("max_orders_per_minute deve ser > 0");
        }
        let (s, e) = (self.parse_time(&self.session_start)?, self.parse_time(&self.session_end)?);
        if s >= e {
            return bad("session_start deve ser antes de session_end");
        }
        if !(-720..=840).contains(&self.utc_offset_minutes) {
            return bad("utc_offset_minutes fora de -720..840");
        }
        Ok(())
    }

    fn parse_time(&self, t: &str) -> Result<NaiveTime, GovernanceError> {
        NaiveTime::parse_from_str(t, "%H:%M")
            .map_err(|_| GovernanceError::BadLimits(format!("horário inválido: {t}")))
    }

    fn offset(&self) -> FixedOffset {
        FixedOffset::east_opt(self.utc_offset_minutes * 60)
            .unwrap_or_else(|| FixedOffset::west_opt(3 * 3600).unwrap())
    }

    /// Data local do pregão (chave da perda diária).
    pub fn trading_day(&self, now: DateTime<Utc>) -> String {
        now.with_timezone(&self.offset()).format("%Y-%m-%d").to_string()
    }

    /// Todas as violações; vazio = pode enviar.
    pub fn check(&self, ctx: &SendContext) -> Vec<String> {
        let mut v = Vec::new();
        if let Err(e) = self.validate() {
            v.push(e.to_string());
            return v;
        }

        if ctx.quantity <= 0 {
            v.push(format!("quantidade {} inválida", ctx.quantity));
        }
        if ctx.quantity > self.max_qty_per_order {
            v.push(format!(
                "quantidade {} acima do máximo por ordem {}",
                ctx.quantity, self.max_qty_per_order
            ));
        }

        let signed = if ctx.side == Side::Buy { ctx.quantity } else { -ctx.quantity };
        let after = ctx.current_position.saturating_add(signed);
        // Ordem que só reduz a posição passa mesmo acima do teto (zerar
        // tem que ser possível); ordem que aumenta respeita o teto.
        let increases = after.abs() > ctx.current_position.abs();
        if increases && after.abs() > self.max_position_per_symbol {
            v.push(format!(
                "posição em {} iria para {} (máximo {})",
                ctx.symbol, after, self.max_position_per_symbol
            ));
        }

        if ctx.day_pnl_micros <= -self.max_daily_loss_micros {
            v.push(format!(
                "perda do dia {} atingiu o limite {}",
                ctx.day_pnl_micros, self.max_daily_loss_micros
            ));
        }

        if ctx.orders_last_minute >= self.max_orders_per_minute {
            v.push(format!(
                "{} ordens no último minuto (máximo {})",
                ctx.orders_last_minute, self.max_orders_per_minute
            ));
        }

        if !self.allowed_symbols.iter().any(|s| s.eq_ignore_ascii_case(&ctx.symbol)) {
            v.push(format!("ativo {} fora da lista permitida", ctx.symbol));
        }

        let local = ctx.now.with_timezone(&self.offset());
        let weekend = !self.allow_weekends && matches!(local.weekday(), Weekday::Sat | Weekday::Sun);
        let t = NaiveTime::from_hms_opt(local.hour(), local.minute(), local.second())
            .unwrap_or(NaiveTime::MIN);
        let start = self.parse_time(&self.session_start).unwrap_or(NaiveTime::MIN);
        let end = self.parse_time(&self.session_end).unwrap_or(NaiveTime::MIN);
        if weekend || t < start || t >= end {
            v.push(format!(
                "fora do horário de envio ({}–{} local, agora {})",
                self.session_start,
                self.session_end,
                local.format("%a %H:%M")
            ));
        }

        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn limits() -> ExecutionLimits {
        ExecutionLimits {
            max_qty_per_order: 2,
            max_position_per_symbol: 3,
            max_daily_loss_micros: 500_000_000,
            max_orders_per_minute: 3,
            allowed_symbols: vec!["WDOF27".into(), "WINZ26".into()],
            session_start: "09:05".into(),
            session_end: "17:50".into(),
            utc_offset_minutes: -180,
            allow_weekends: false,
        }
    }

    /// Segunda, 14/12/2026, 11:00 em Brasília = 14:00 UTC.
    fn pregao() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 14, 14, 0, 0).unwrap()
    }

    fn ctx() -> SendContext {
        SendContext {
            symbol: "WDOF27".into(),
            side: Side::Buy,
            quantity: 1,
            current_position: 0,
            day_pnl_micros: 0,
            orders_last_minute: 0,
            now: pregao(),
        }
    }

    #[test]
    fn dentro_dos_limites_passa() {
        assert!(limits().check(&ctx()).is_empty());
    }

    #[test]
    fn quantidade_por_ordem() {
        let v = limits().check(&SendContext { quantity: 3, ..ctx() });
        assert!(v.iter().any(|r| r.contains("máximo por ordem")), "{v:?}");
    }

    #[test]
    fn posicao_maxima_por_ativo() {
        let v = limits().check(&SendContext { current_position: 2, quantity: 2, ..ctx() });
        assert!(v.iter().any(|r| r.contains("posição")), "{v:?}");
        // reduzir posição acima do teto é permitido
        let v = limits().check(&SendContext {
            current_position: 5,
            side: Side::Sell,
            quantity: 2,
            ..ctx()
        });
        assert!(v.iter().all(|r| !r.contains("posição")), "{v:?}");
        // de +2 vendendo 2 vai a 0: reduz, passa
        let v = limits().check(&SendContext {
            current_position: 2,
            side: Side::Sell,
            quantity: 2,
            ..ctx()
        });
        assert!(v.is_empty(), "{v:?}");
    }

    #[test]
    fn perda_diaria() {
        let v = limits().check(&SendContext { day_pnl_micros: -500_000_000, ..ctx() });
        assert!(v.iter().any(|r| r.contains("perda do dia")), "{v:?}");
        let v = limits().check(&SendContext { day_pnl_micros: -499_999_999, ..ctx() });
        assert!(v.is_empty(), "{v:?}");
    }

    #[test]
    fn ordens_por_minuto() {
        let v = limits().check(&SendContext { orders_last_minute: 3, ..ctx() });
        assert!(v.iter().any(|r| r.contains("último minuto")), "{v:?}");
    }

    #[test]
    fn lista_de_ativos() {
        let v = limits().check(&SendContext { symbol: "PETR4".into(), ..ctx() });
        assert!(v.iter().any(|r| r.contains("fora da lista")), "{v:?}");
        let vazio = ExecutionLimits { allowed_symbols: vec![], ..limits() };
        assert!(!vazio.check(&ctx()).is_empty(), "lista vazia = nada passa");
    }

    #[test]
    fn horario_do_pregao() {
        let l = limits();
        // 09:04 local = 12:04 UTC
        let cedo = Utc.with_ymd_and_hms(2026, 12, 14, 12, 4, 0).unwrap();
        assert!(!l.check(&SendContext { now: cedo, ..ctx() }).is_empty());
        // 09:05 local abre
        let abre = Utc.with_ymd_and_hms(2026, 12, 14, 12, 5, 0).unwrap();
        assert!(l.check(&SendContext { now: abre, ..ctx() }).is_empty());
        // 17:50 local fecha
        let fecha = Utc.with_ymd_and_hms(2026, 12, 14, 20, 50, 0).unwrap();
        assert!(!l.check(&SendContext { now: fecha, ..ctx() }).is_empty());
        // sábado 11:00
        let sabado = Utc.with_ymd_and_hms(2026, 12, 12, 14, 0, 0).unwrap();
        assert!(!l.check(&SendContext { now: sabado, ..ctx() }).is_empty());
    }

    #[test]
    fn padrao_nao_libera_nada() {
        let v = ExecutionLimits::default().check(&ctx());
        assert!(v.iter().any(|r| r.contains("fora da lista")), "{v:?}");
    }

    #[test]
    fn json_configuravel_e_validado() {
        let ok = r#"{"max_qty_per_order":5,"max_position_per_symbol":10,
            "max_daily_loss_micros":1000000000,"max_orders_per_minute":4,
            "allowed_symbols":["WDOF27"],"session_start":"09:00","session_end":"18:00"}"#;
        let l = ExecutionLimits::from_json(ok).unwrap();
        assert_eq!(l.utc_offset_minutes, -180);
        let ruim = ok.replace("\"max_qty_per_order\":5", "\"max_qty_per_order\":0");
        assert!(ExecutionLimits::from_json(&ruim).is_err());
        let campo_errado = ok.replace("max_orders_per_minute", "max_ordens");
        assert!(ExecutionLimits::from_json(&campo_errado).is_err());
        let horario = ok.replace("\"09:00\"", "\"19:00\"");
        assert!(ExecutionLimits::from_json(&horario).is_err());
    }

    #[test]
    fn dia_do_pregao_no_fuso_local() {
        // 01:00 UTC de 15/12 ainda é 14/12 em Brasília
        let t = Utc.with_ymd_and_hms(2026, 12, 15, 1, 0, 0).unwrap();
        assert_eq!(limits().trading_day(t), "2026-12-14");
    }

    #[test]
    fn fim_de_semana_liberado_so_quando_pedido() {
        use chrono::TimeZone;
        // sábado 12/12/2026, 11:00 em Brasília
        let sabado = chrono::Utc.with_ymd_and_hms(2026, 12, 12, 14, 0, 0).unwrap();
        let ctx = SendContext {
            symbol: "WDOF27".into(),
            side: Side::Buy,
            quantity: 1,
            current_position: 0,
            day_pnl_micros: 0,
            orders_last_minute: 0,
            now: sabado,
        };
        assert!(limits().check(&ctx).iter().any(|m| m.contains("horário")));
        let l = ExecutionLimits { allow_weekends: true, ..limits() };
        assert!(l.check(&ctx).is_empty());
    }
}
