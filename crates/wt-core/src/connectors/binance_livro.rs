//! Livro de ofertas local Binance Spot BTCUSDT (diff depth + snapshot REST).
//!
//! Implementa EXATAMENTE o procedimento oficial do provedor
//! ("How to manage a local order book correctly", web-socket-streams):
//!
//! 1. Definir o livro a partir de um snapshot REST (`lastUpdateId`, bids,
//!    asks); os níveis do snapshot são o estado inicial.
//! 2. Aplicar diffs em ordem de chegada:
//!    - `u` < id de update do livro local -> ignorar (evento antigo);
//!    - `U` > id de update do livro local + 1 -> eventos perdidos:
//!      descartar o livro e ressincronizar (novo snapshot);
//!    - caso contrário, aplicar: quantidade nova em cada nível; quantidade
//!      ZERO remove o nível.
//!
//! Unidades exatas: preço em milionésimos de USDT (tick 0,01 = 10.000
//! micros); quantidade em satoshi (1e-8 BTC) em `u64` — níveis do livro
//! podem passar do limite por negócio (~42,95 BTC), por isso `u64` e não
//! `u32` do conector de negócios.
//!
//! Ordens pendentes (o livro) são estritamente separadas de negócios:
//! negócios nunca tocam o livro; são apenas contados.
//!
//! Estados:
//! - `Valido`: livro consistente com o fluxo (snapshot + diffs contínuos);
//! - `Defasado { motivo }`: evento antigo foi descartado (reenvio com
//!   `u` menor que o id do livro); o livro não muda e volta a `Valido` no
//!   próximo diff aplicado;
//! - `Ressincronizando { motivo }`: houve lacuna de update IDs ou o livro
//!   ainda não tem snapshot; níveis descartados até novo snapshot.

use serde::Serialize;
use std::collections::BTreeMap;

pub type PrecoMicros = i64;
pub type QtdSats = u64;

/// Tick do BTCUSDT em milionésimos de USDT (0,01 USDT).
pub const TICK_MICROS: PrecoMicros = 10_000;

/// Decimal fixo exato em escala 1e-8, independente da lógica de negócio.
/// Recusa qualquer caractere não numérico e mais de 8 casas decimais.
pub fn parse_1e8(texto: &str) -> Option<i128> {
    let (inteira, frac) = match texto.split_once('.') {
        Some((i, f)) => (i, f),
        None => (texto, ""),
    };
    if (inteira.is_empty() && frac.is_empty()) // vazio ou só ponto
        || frac.len() > 8
        || (!inteira.is_empty() && !inteira.bytes().all(|b| b.is_ascii_digit()))
        || (!frac.is_empty() && !frac.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let mut valor: i128 = 0;
    for b in inteira.bytes() {
        valor = valor * 10 + (b - b'0') as i128;
    }
    valor *= 100_000_000;
    let mut f: i128 = 0;
    let mut casas = 0usize;
    for b in frac.bytes() {
        f = f * 10 + (b - b'0') as i128;
        casas += 1;
    }
    for _ in casas..8 {
        f *= 10;
    }
    Some(valor + f)
}

/// Preço do nível em milionésimos de USDT. Exige precisão até milionésimos
/// E múltiplo do tick (0,01 USDT = 10.000 micros): fora disso é recusado,
/// não arredondado.
pub fn parse_preco_micros(texto: &str) -> Option<PrecoMicros> {
    parse_preco_micros_tick(texto, TICK_MICROS)
}

/// Mesmo critério com o passo de preço do ativo da sessão (r34).
pub fn parse_preco_micros_tick(texto: &str, tick: PrecoMicros) -> Option<PrecoMicros> {
    let v = parse_1e8(texto)?;
    if v % 100 != 0 {
        return None; // precisão além de milionésimos
    }
    let micros = (v / 100) as PrecoMicros;
    if tick <= 0 || micros % tick != 0 {
        return None; // fora da grade do tick
    }
    Some(micros)
}

/// Quantidade do nível em satoshi. Sem teto de 42,95 BTC: níveis do livro
/// podem ser maiores que um negócio.
pub fn parse_qtd_sats(texto: &str) -> Option<QtdSats> {
    let v = parse_1e8(texto)?;
    if v < 0 || v > u64::MAX as i128 {
        return None;
    }
    Some(v as QtdSats)
}

/// Um nível do livro: (preço em milionésimos de USDT, quantidade em satoshi).
pub type Nivel = (PrecoMicros, QtdSats);

/// Snapshot REST de profundidade (`GET /api/v3/depth`).
#[derive(Debug, Clone)]
pub struct SnapshotLivro {
    pub last_update_id: u64,
    pub bids: Vec<Nivel>,
    pub asks: Vec<Nivel>,
}

/// Evento `depthUpdate` do stream de profundidade.
#[derive(Debug, Clone)]
pub struct DiffDepth {
    /// Hora do evento (campo `E`).
    pub event_ms: i64,
    /// Primeiro id de update do evento (`U`).
    pub first_update_id: u64,
    /// Último id de update do evento (`u`).
    pub last_update_id: u64,
    pub bids: Vec<Nivel>,
    pub asks: Vec<Nivel>,
}

/// Resultado de tentar aplicar um diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "acao", rename_all = "snake_case")]
pub enum Acao {
    /// Diff aplicado ao livro.
    Aplicado,
    /// Evento antigo descartado (`u` < id do livro); livro intacto.
    IgnoradoAntigo,
    /// Eventos perdidos (ou sem snapshot): livro descartado, precisa
    /// ressincronizar com um novo snapshot.
    Ressincronizar { motivo: String },
}

/// Estado do livro, para exibição no terminal e para verificação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "estado", rename_all = "snake_case")]
pub enum EstadoLivro {
    Valido,
    Defasado { motivo: String },
    Ressincronizando { motivo: String },
}

impl EstadoLivro {
    pub fn nome(&self) -> &'static str {
        match self {
            EstadoLivro::Valido => "valido",
            EstadoLivro::Defasado { .. } => "defasado",
            EstadoLivro::Ressincronizando { .. } => "ressincronizando",
        }
    }
}

/// Livro de ofertas local: estado vivo + contadores de auditoria.
#[derive(Debug, Clone)]
pub struct Livro {
    bids: BTreeMap<PrecoMicros, QtdSats>, // chave crescente; melhor = maior
    asks: BTreeMap<PrecoMicros, QtdSats>, // chave crescente; melhor = menor
    ultimo_update_id: Option<u64>,
    ultimo_evento_ms: Option<i64>,
    estado: EstadoLivro,
    pub aplicados: u64,
    pub descartados_antigos: u64,
    pub resincronizacoes: u64,
    /// Negócios vistos no mesmo fluxo: contados, NUNCA aplicados ao livro.
    pub trades_vistos: u64,
}

impl Default for Livro {
    fn default() -> Self {
        Self::novo()
    }
}

impl Livro {
    pub fn novo() -> Self {
        Self {
            bids: BTreeMap::new(),
            asks: BTreeMap::new(),
            ultimo_update_id: None,
            ultimo_evento_ms: None,
            estado: EstadoLivro::Ressincronizando {
                motivo: "sem snapshot".into(),
            },
            aplicados: 0,
            descartados_antigos: 0,
            resincronizacoes: 0,
            trades_vistos: 0,
        }
    }

    /// Define o livro a partir de um snapshot REST. Substitui o estado
    /// anterior por completo (é o reinício do procedimento oficial).
    pub fn definir_snapshot(&mut self, agora_ms: i64, s: &SnapshotLivro) {
        self.bids = BTreeMap::new();
        self.asks = BTreeMap::new();
        for &(preco, qtd) in &s.bids {
            if qtd == 0 {
                self.bids.remove(&preco);
            } else {
                self.bids.insert(preco, qtd);
            }
        }
        for &(preco, qtd) in &s.asks {
            if qtd == 0 {
                self.asks.remove(&preco);
            } else {
                self.asks.insert(preco, qtd);
            }
        }
        self.ultimo_update_id = Some(s.last_update_id);
        self.ultimo_evento_ms = Some(agora_ms);
        self.estado = EstadoLivro::Valido;
    }

    /// Aplica um diff seguindo exatamente as regras oficiais.
    pub fn aplicar_diff(&mut self, d: &DiffDepth) -> Acao {
        let id = match self.ultimo_update_id {
            None => {
                return Acao::Ressincronizar {
                    motivo: "sem snapshot".into(),
                }
            }
            Some(id) => id,
        };
        if d.last_update_id < id {
            self.descartados_antigos += 1;
            self.estado = EstadoLivro::Defasado {
                motivo: format!(
                    "evento antigo descartado: u={} < id do livro {}",
                    d.last_update_id, id
                ),
            };
            return Acao::IgnoradoAntigo;
        }
        if d.first_update_id > id + 1 {
            let motivo = format!(
                "lacuna de update IDs: esperado U<={}, recebido U={} (livro id={})",
                id + 1,
                d.first_update_id,
                id
            );
            self.invalidar(&motivo);
            return Acao::Ressincronizar { motivo };
        }
        self.aplicar_niveis(&d.bids, &d.asks);
        self.ultimo_update_id = Some(d.last_update_id);
        self.ultimo_evento_ms = Some(d.event_ms);
        self.aplicados += 1;
        self.estado = EstadoLivro::Valido;
        Acao::Aplicado
    }

    fn aplicar_niveis(&mut self, bids: &[Nivel], asks: &[Nivel]) {
        for &(preco, qtd) in bids {
            if qtd == 0 {
                self.bids.remove(&preco);
            } else {
                self.bids.insert(preco, qtd);
            }
        }
        for &(preco, qtd) in asks {
            if qtd == 0 {
                self.asks.remove(&preco);
            } else {
                self.asks.insert(preco, qtd);
            }
        }
    }

    /// Descarta o livro por completo (eventos perdidos): precisa de novo
    /// snapshot para voltar a `Valido`.
    pub fn invalidar(&mut self, motivo: &str) {
        self.bids = BTreeMap::new();
        self.asks = BTreeMap::new();
        self.ultimo_update_id = None;
        self.resincronizacoes += 1;
        self.estado = EstadoLivro::Ressincronizando { motivo: motivo.into() };
    }

    pub fn estado(&self) -> &EstadoLivro {
        &self.estado
    }

    /// Melhor compra acima da melhor venda (mesma regra do estado exibido).
    /// O livro técnico pode seguir `Valido`, mas a profundidade não serve.
    pub fn cruzado(&self) -> bool {
        matches!((self.melhor_compra(), self.melhor_venda()), (Some((b, _)), Some((a, _))) if b > a)
    }

    /// r63: válido e sem cruzar. Só assim o livro serve para a escada do
    /// DOM, o simulador, o agente, o repouso e o mapa de calor.
    pub fn utilizavel(&self) -> bool {
        matches!(self.estado, EstadoLivro::Valido) && !self.cruzado()
    }

    pub fn ultimo_update_id(&self) -> Option<u64> {
        self.ultimo_update_id
    }

    /// Idade do último update aplicado, em ms.
    pub fn idade_ms(&self, agora_ms: i64) -> Option<i64> {
        self.ultimo_evento_ms.map(|t| (agora_ms - t).max(0))
    }

    /// Hora do evento (E) do último update aplicado, se houver.
    pub fn ultimo_evento_ms(&self) -> Option<i64> {
        self.ultimo_evento_ms
    }

    pub fn melhor_compra(&self) -> Option<Nivel> {
        self.bids.iter().next_back().map(|(&p, &q)| (p, q))
    }

    pub fn melhor_venda(&self) -> Option<Nivel> {
        self.asks.iter().next().map(|(&p, &q)| (p, q))
    }

    /// Spread em milionésimos de USDT (melhor venda - melhor compra);
    /// `None` se falta um dos lados.
    pub fn spread_micros(&self) -> Option<PrecoMicros> {
        match (self.melhor_compra(), self.melhor_venda()) {
            (Some((_, _)), Some((pa, _))) => Some(pa - self.melhor_compra().unwrap().0),
            _ => None,
        }
    }

    /// Top `n` níveis: compras em ordem descendente (melhor primeiro),
    /// vendas em ordem ascendente.
    pub fn profundidade(&self, n: usize) -> (Vec<Nivel>, Vec<Nivel>) {
        let bids = self.bids.iter().rev().take(n).map(|(&p, &q)| (p, q)).collect();
        let asks = self.asks.iter().take(n).map(|(&p, &q)| (p, q)).collect();
        (bids, asks)
    }

    /// (níveis de compra, satoshi total de compra, níveis de venda,
    /// satoshi total de venda).
    pub fn totais(&self) -> (usize, u64, usize, u64) {
        let tb: u64 = self.bids.values().sum();
        let ta: u64 = self.asks.values().sum();
        (self.bids.len(), tb, self.asks.len(), ta)
    }

    pub fn niveis(&self) -> (usize, usize) {
        (self.bids.len(), self.asks.len())
    }

    /// Quantidade em repouso num preço de um lado (`compra` = bids).
    /// `None` quando o livro não está válido, o lado está vazio ou o preço
    /// fica além do pior nível conhecido daquele lado (fora da profundidade
    /// mantida: não se inventa zero). Dentro da faixa e sem nível: `Some(0)`.
    pub fn repouso_em(&self, compra: bool, preco: PrecoMicros) -> Option<QtdSats> {
        if !matches!(self.estado, EstadoLivro::Valido) {
            return None;
        }
        let lado = if compra { &self.bids } else { &self.asks };
        let (min, max) = (*lado.keys().next()?, *lado.keys().next_back()?);
        // bids: o pior é o menor preço; asks: o pior é o maior preço
        let fora = if compra { preco < min } else { preco > max };
        if fora {
            return None;
        }
        Some(lado.get(&preco).copied().unwrap_or(0))
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn diff(U: u64, u: u64, bids: Vec<Nivel>, asks: Vec<Nivel>) -> DiffDepth {
        DiffDepth { event_ms: 1_000, first_update_id: U, last_update_id: u, bids, asks }
    }

    fn livro_base() -> Livro {
        let mut l = Livro::novo();
        l.definir_snapshot(
            1_000,
            &SnapshotLivro {
                last_update_id: 100,
                bids: vec![(90_000, 500), (89_000, 300)],
                asks: vec![(91_000, 400), (92_000, 700)],
            },
        );
        l
    }

    #[test]
    fn livro_cruzado_nao_e_utilizavel() {
        let mut l = livro_base();
        assert!(l.utilizavel());
        assert!(!l.cruzado());
        // compra acima da melhor venda: técnico segue válido, mas cruzou
        let r = l.aplicar_diff(&DiffDepth { event_ms: 1_100, first_update_id: 101, last_update_id: 101,
                                            bids: vec![(91_500, 10)], asks: vec![] });
        assert!(matches!(r, Acao::Aplicado), "{r:?}");
        assert!(matches!(l.estado(), EstadoLivro::Valido));
        assert!(l.cruzado());
        assert!(!l.utilizavel());
        // a venda que cruzava sai: volta a servir
        l.aplicar_diff(&DiffDepth { event_ms: 1_200, first_update_id: 102, last_update_id: 102,
                                    bids: vec![], asks: vec![(91_000, 0)] });
        assert!(!l.cruzado());
        assert!(l.utilizavel());
    }

    #[test]
    fn parse_preco_exato_e_tick() {
        assert_eq!(parse_preco_micros("47696.09"), Some(47_696_090_000));
        assert_eq!(parse_preco_micros("0.01"), Some(10_000));
        assert_eq!(parse_preco_micros("100"), Some(100_000_000));
        // precisão além de milionésimos é recusada, não arredondada
        assert_eq!(parse_preco_micros("47696.091"), None);
        assert_eq!(parse_preco_micros("abc"), None);
        assert_eq!(parse_preco_micros(""), None);
    }

    #[test]
    fn parse_quantidade_exata_em_satoshi() {
        assert_eq!(parse_qtd_sats("0.00100000"), Some(100_000));
        assert_eq!(parse_qtd_sats("100"), Some(10_000_000_000)); // > limite por negócio
        assert_eq!(parse_qtd_sats("0"), Some(0));
        assert_eq!(parse_qtd_sats("1.000000001"), None);
        assert_eq!(parse_qtd_sats("-1"), None);
    }

    #[test]
    fn snapshot_define_melhores_e_spread() {
        let l = livro_base();
        assert_eq!(l.melhor_compra(), Some((90_000, 500)));
        assert_eq!(l.melhor_venda(), Some((91_000, 400)));
        assert_eq!(l.spread_micros(), Some(1_000));
        assert_eq!(l.estado().nome(), "valido");
        assert_eq!(l.ultimo_update_id(), Some(100));
    }

    #[test]
    fn diff_continuo_aplica_e_quantidade_zero_remove() {
        let mut l = livro_base();
        let a = l.aplicar_diff(&diff(101, 105, vec![(89_000, 0)], vec![]));
        assert_eq!(a, Acao::Aplicado);
        assert_eq!(l.melhor_compra(), Some((90_000, 500)));
        assert_eq!(l.niveis().0, 1); // 89_000 removido por quantidade zero
        let a = l.aplicar_diff(&diff(106, 106, vec![], vec![(91_000, 999)]));
        assert_eq!(a, Acao::Aplicado);
        assert_eq!(l.melhor_venda(), Some((91_000, 999))); // quantidade nova substitui
        assert_eq!(l.aplicados, 2);
    }

    #[test]
    fn evento_antigo_e_descartado_e_marca_defasado() {
        let mut l = livro_base();
        let antes = l.profundidade(10);
        let a = l.aplicar_diff(&diff(50, 90, vec![(95_000, 1)], vec![]));
        assert_eq!(a, Acao::IgnoradoAntigo);
        assert_eq!(l.descartados_antigos, 1);
        assert_eq!(l.estado().nome(), "defasado");
        assert_eq!(l.profundidade(10), antes); // livro intacto
        // próximo diff contínuo devolve o estado a válido
        let a = l.aplicar_diff(&diff(101, 101, vec![], vec![]));
        assert_eq!(a, Acao::Aplicado);
        assert_eq!(l.estado().nome(), "valido");
    }

    #[test]
    fn lacuna_invalida_e_reinicio_com_snapshot_devolve_valido() {
        let mut l = livro_base();
        let a = l.aplicar_diff(&diff(150, 160, vec![], vec![]));
        match a {
            Acao::Ressincronizar { .. } => {}
            outro => panic!("esperava Ressincronizar, veio {:?}", outro),
        }
        assert_eq!(l.estado().nome(), "ressincronizando");
        assert_eq!(l.niveis(), (0, 0)); // níveis descartados
        assert_eq!(l.resincronizacoes, 1);
        // sem snapshot novo, diff não aplica
        let a = l.aplicar_diff(&diff(161, 161, vec![], vec![]));
        assert!(matches!(a, Acao::Ressincronizar { .. }));
        // reinício oficial: novo snapshot e diffs a partir de U <= id+1
        l.definir_snapshot(
            2_000,
            &SnapshotLivro {
                last_update_id: 200,
                bids: vec![(90_500, 10)],
                asks: vec![(90_600, 20)],
            },
        );
        let a = l.aplicar_diff(&diff(201, 205, vec![], vec![]));
        assert_eq!(a, Acao::Aplicado);
        assert_eq!(l.estado().nome(), "valido");
    }

    #[test]
    fn reenvio_sobreposto_e_idempotente() {
        let mut l = livro_base(); // id do livro = 100
        // Reenvio da mesma faixa (U == u == id): aplica sem corromper
        let a = l.aplicar_diff(&diff(100, 100, vec![(90_000, 500)], vec![]));
        assert_eq!(a, Acao::Aplicado);
        assert_eq!(l.melhor_compra(), Some((90_000, 500)));
        // Faixa que inclui o id do livro (U <= id+1) aplica e avança
        let a = l.aplicar_diff(&diff(100, 105, vec![(90_000, 700)], vec![]));
        assert_eq!(a, Acao::Aplicado);
        assert_eq!(l.melhor_compra(), Some((90_000, 700)));
        assert_eq!(l.ultimo_update_id(), Some(105));
        // Antigo: u < id -> ignora, livro intacto
        let a = l.aplicar_diff(&diff(90, 95, vec![(99_000, 1)], vec![]));
        assert_eq!(a, Acao::IgnoradoAntigo);
        assert_eq!(l.melhor_compra(), Some((90_000, 700)));
    }

    #[test]
    fn trades_nao_tocam_o_livro() {
        let mut l = livro_base();
        l.trades_vistos += 1; // o conector só conta negócios
        assert_eq!(l.melhor_compra(), Some((90_000, 500)));
        assert_eq!(l.aplicados, 0);
    }

    #[test]
    fn profundidade_ordena_melhor_primeiro() {
        let mut l = livro_base();
        l.aplicar_diff(&diff(101, 101, vec![(90_500, 1), (91_000, 2)], vec![]));
        let (bids, asks) = l.profundidade(5);
        assert_eq!(bids[0], (91_000, 2)); // melhor compra primeiro (descendente)
        assert_eq!(asks[0], (91_000, 400)); // melhor venda primeiro
        assert!(bids[0].0 > bids[1].0);
    }
}
