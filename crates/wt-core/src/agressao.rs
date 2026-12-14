//! Leitura de agressão sobre a mesma fita do `flow::Engine`.
//!
//! O que este módulo acrescenta ao saldo por janela do motor de fluxo:
//!
//! 1. **Rajadas.** Negócios consecutivos (sequência contínua), do mesmo lado
//!    agressor, no mesmo milissegundo e com preço andando só na direção da
//!    agressão formam uma rajada. É uma HEURÍSTICA para aproximar a ordem a
//!    mercado que varreu o livro: a fonte não informa a ordem original, e duas
//!    ordens diferentes no mesmo milissegundo podem cair na mesma rajada.
//!    Negócio com lado desconhecido não forma rajada (entra no volume do motor
//!    e fica fora do saldo, como no resto da WR).
//! 2. **Tamanho.** A rajada é grande quando a quantidade passa (maior, não
//!    igual) o percentil configurado das rajadas ANTERIORES (janela móvel).
//!    Com tamanhos repetidos, empate no percentil não vira grande. Sem referência
//!    suficiente, o tamanho fica "sem referência". Nenhum valor futuro entra.
//! 3. **Desfecho.** Depois do horizonte configurado, mede-se quanto o preço
//!    andou a partir do último preço da rajada, usando só negócios com hora em
//!    (t, t + horizonte]. O desfecho só é fechado quando chega um negócio com
//!    hora depois do horizonte; até lá fica pendente.
//! 4. **Tipo.** Grande que avançou = iniciativa. Grande que parou ou voltou =
//!    absorvida (HIPÓTESE: sem o livro, não prova que ordens passivas
//!    seguraram o preço). Não grande que atravessou vários preços = varredura.
//! 5. **Sinal de tendência.** Por janela do motor (15 s, 60 s ou 300 s):
//!    pontuação de -100 a 100 com 50% do saldo, 30% do saldo das rajadas
//!    grandes e 20% do saldo das absorções (absorção de compra pesa para
//!    baixo). A direção só vira alta ou baixa quando o preço confirma.
//!    Descreve o que já aconteceu na janela; não é previsão nem recomendação.
//!
//! Sem relógio, rede ou ordens. Mesma lógica no replay e na leitura ao vivo.
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

use crate::flow::{
    Aggressor, Engine, Fault, Outcome, Reading, Rules, Snapshot, Stream, Trade, Window,
    WINDOWS_MS,
};

/// Parâmetros da leitura. Hipóteses a calibrar por ativo; nenhum valor aqui
/// foi otimizado contra resultado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    /// Percentil (50 a 99) das rajadas anteriores; acima dele a rajada é grande.
    pub large_pct: u8,
    /// Quantas rajadas anteriores servem de referência para o percentil.
    pub large_lookback: u32,
    /// Mínimo de rajadas de referência antes de classificar tamanho.
    pub large_min_ref: u32,
    /// Horizonte do desfecho, em ms, a partir da hora da rajada.
    pub horizon_ms: i64,
    /// Avanço mínimo, em passos de preço, para o desfecho ser avanço ou volta.
    pub burst_move_ticks: u32,
    /// Preços distintos (2 ou mais) para uma rajada não grande ser varredura.
    pub sweep_levels: u32,
    /// Janelas do sinal (curta, longa). Precisam existir em `flow::WINDOWS_MS`.
    pub trend_windows_ms: [i64; 2],
    /// Pontuação mínima (1 a 100) para sair de lateral.
    pub trend_min_score: u8,
    /// Deslocamento mínimo do preço na janela, em passos, para confirmar direção.
    pub trend_move_ticks: u32,
    /// Rajadas fechadas mínimas na janela antes de dar uma direção.
    pub min_bursts: u32,
    /// Pontuação relativa ao dia: percentil (1 a 99) do módulo das pontuações
    /// anteriores da mesma janela; abaixo dele é lateral. 0 desliga e usa só
    /// `trend_min_score`.
    #[serde(default)]
    pub trend_ref_pct: u8,
    /// Intervalo entre amostras da pontuação de referência (marcas no relógio
    /// dos negócios, múltiplas deste valor).
    #[serde(default = "padrao_ref_step")]
    pub trend_ref_step_ms: i64,
    /// Quantas amostras anteriores formam a referência.
    #[serde(default = "padrao_ref_amostras")]
    pub trend_ref_samples: u32,
    /// Amostras mínimas; antes disso vale `trend_min_score`.
    #[serde(default = "padrao_ref_min")]
    pub trend_ref_min_samples: u32,
    /// Piso da pontuação relativa (1 a 100), para dia parado não virar tendência.
    #[serde(default = "padrao_ref_piso")]
    pub trend_ref_floor: u8,
}

fn padrao_ref_step() -> i64 {
    60_000
}
fn padrao_ref_amostras() -> u32 {
    240
}
fn padrao_ref_min() -> u32 {
    30
}
fn padrao_ref_piso() -> u8 {
    5
}

impl Params {
    /// Valores de demonstração para contratos da B3 (poucos passos de preço).
    pub fn demo() -> Self {
        Self {
            large_pct: 95,
            large_lookback: 500,
            large_min_ref: 50,
            horizon_ms: 5_000,
            burst_move_ticks: 2,
            sweep_levels: 3,
            trend_windows_ms: [60_000, 300_000],
            trend_min_score: 20,
            trend_move_ticks: 2,
            min_bursts: 10,
            trend_ref_pct: 50,
            trend_ref_step_ms: padrao_ref_step(),
            trend_ref_samples: padrao_ref_amostras(),
            trend_ref_min_samples: padrao_ref_min(),
            trend_ref_floor: padrao_ref_piso(),
        }
    }

    /// Hipóteses para BTCUSDT na Binance Spot (1 passo = 0,01 USDT), as mesmas
    /// de `scripts/binance_agressao_check.py`. Não otimizadas contra resultado.
    pub fn btc_spot() -> Self {
        Self {
            large_pct: 95,
            large_lookback: 2_000,
            large_min_ref: 200,
            horizon_ms: 5_000,
            burst_move_ticks: 100,
            sweep_levels: 3,
            trend_windows_ms: [60_000, 300_000],
            trend_min_score: 20,
            trend_move_ticks: 500,
            min_bursts: 30,
            trend_ref_pct: 50,
            trend_ref_step_ms: padrao_ref_step(),
            trend_ref_samples: padrao_ref_amostras(),
            trend_ref_min_samples: padrao_ref_min(),
            trend_ref_floor: padrao_ref_piso(),
        }
    }

    fn valid(&self) -> bool {
        (50..=99).contains(&self.large_pct)
            && self.large_min_ref >= 1
            && self.large_lookback >= self.large_min_ref
            && self.horizon_ms > 0
            && self.burst_move_ticks > 0
            && self.sweep_levels >= 2
            && self.trend_windows_ms[0] < self.trend_windows_ms[1]
            && self.trend_windows_ms.iter().all(|w| WINDOWS_MS.contains(w))
            && (1..=100).contains(&self.trend_min_score)
            && self.trend_move_ticks > 0
            && self.min_bursts >= 1
            && self.trend_ref_pct <= 99
            && (self.trend_ref_pct == 0
                || (self.trend_ref_step_ms > 0
                    && self.trend_ref_min_samples >= 1
                    && self.trend_ref_samples >= self.trend_ref_min_samples
                    && (1..=100).contains(&self.trend_ref_floor)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tamanho {
    SemReferencia,
    Comum,
    Grande,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Desfecho {
    /// O preço seguiu a agressão pelo menos `burst_move_ticks`.
    Avancou,
    /// Não andou o mínimo para nenhum lado.
    Parou,
    /// Voltou contra a agressão pelo menos `burst_move_ticks`.
    Voltou,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tipo {
    /// Grande e o preço seguiu.
    Iniciativa,
    /// Grande e o preço parou ou voltou (hipótese de absorção).
    Absorvida,
    /// Não grande, mas atravessou `sweep_levels` preços ou mais.
    Varredura,
    Comum,
    /// Ainda sem referência de tamanho e sem varredura.
    SemReferencia,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Resultado {
    pub desfecho: Desfecho,
    /// Último preço dentro do horizonte menos o último preço da rajada, em
    /// passos, com sinal a favor da agressão.
    pub movimento_final_ticks: i64,
    pub maximo_a_favor_ticks: i64,
    pub maximo_contra_ticks: i64,
    /// Volume identificado do mesmo lado e do lado oposto no horizonte.
    pub volume_mesmo_lado: u64,
    pub volume_lado_oposto: u64,
    pub negocios_no_horizonte: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Track {
    last_price: Option<i64>,
    favor: i64,
    contra: i64,
    same: u64,
    opposite: u64,
    trades: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rajada {
    pub primeiro_seq: u64,
    pub ultimo_seq: u64,
    pub time_ms: i64,
    pub lado: Aggressor,
    pub preco_inicial_micros: i64,
    pub preco_final_micros: i64,
    pub quantidade: u64,
    pub negocios: u32,
    pub precos: u32,
    pub tamanho: Option<Tamanho>,
    /// Percentil vigente quando a rajada fechou; grande é estritamente acima.
    pub limiar_grande: Option<u64>,
    pub resultado: Option<Resultado>,
    pub tipo: Option<Tipo>,
    #[serde(skip)]
    track: Track,
}

impl Rajada {
    fn dir(&self) -> i64 {
        match self.lado {
            Aggressor::Sell => -1,
            _ => 1,
        }
    }
    fn fits(&self, t: &Trade) -> bool {
        t.aggressor == self.lado
            && t.time_ms == self.time_ms
            && t.seq == self.ultimo_seq + 1
            && (t.price_micros - self.preco_final_micros) * self.dir() >= 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Estado {
    Alta,
    Baixa,
    Lateral,
    /// Pontuação compradora sem deslocamento mínimo do preço.
    CompraSemAvanco,
    VendaSemAvanco,
    /// Pontuação compradora com o preço caindo o mínimo (divergência).
    CompraContraQueda,
    VendaContraAlta,
    /// Leitura suspensa; o motivo vem em `motivo`.
    Indefinido,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Motivo {
    Aquecendo,
    Parado,
    Esparso,
    PoucaCobertura,
    PoucasRajadas,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct PorLado {
    pub compra: u64,
    pub venda: u64,
}
impl PorLado {
    fn add(&mut self, side: Aggressor, q: u64) {
        match side {
            Aggressor::Buy => self.compra += q,
            Aggressor::Sell => self.venda += q,
            Aggressor::Unknown => {}
        }
    }
    pub fn saldo(&self) -> i128 {
        self.compra as i128 - self.venda as i128
    }
}

#[derive(Debug, Serialize)]
pub struct JanelaAgressao {
    pub duration_ms: i64,
    /// Saldo e deslocamento do motor de fluxo para a mesma janela.
    pub reading: Reading,
    pub delta: Option<i64>,
    pub previous_delta: Option<i64>,
    pub move_ticks: Option<i64>,
    /// Saldo maior em módulo que o da janela anterior e com o mesmo sinal.
    pub intensificando: Option<bool>,
    /// Rajadas fechadas na janela (a rajada aberta fica fora).
    pub rajadas: PorLado,
    pub grandes: PorLado,
    pub varreduras: PorLado,
    pub iniciativas: PorLado,
    pub absorvidas: PorLado,
    /// Rajadas da janela ainda sem desfecho.
    pub pendentes: u32,
    pub pontuacao: Option<i64>,
    /// Módulo mínimo da pontuação para sair de lateral neste quadro: o fixo
    /// (`trend_min_score`) ou o relativo às pontuações anteriores do dia.
    pub limiar_pontuacao: i64,
    /// Amostras da referência relativa desta janela (0 se desligada).
    pub amostras_referencia: u32,
    pub estado: Estado,
    pub motivo: Option<Motivo>,
}

#[derive(Debug, Serialize)]
pub struct Tendencia {
    /// Estado da janela longa.
    pub estado: Estado,
    pub motivo: Option<Motivo>,
    /// A janela curta aponta a mesma direção (alta ou baixa) que a longa.
    pub confirmada: bool,
}

#[derive(Debug, Serialize)]
pub struct Leitura<'a> {
    pub fluxo: Snapshot<'a>,
    pub params: Params,
    pub rajada_aberta: Option<&'a Rajada>,
    pub rajadas_pendentes: usize,
    pub rajadas_fechadas: u64,
    pub janelas: Vec<JanelaAgressao>,
    pub tendencia: Tendencia,
}

/// Motor de fluxo mais leitura de agressão. Mesmas regras de falha do motor:
/// qualquer falha trava a leitura e exige reconstrução a partir de fita íntegra.
pub struct Leitor {
    engine: Engine,
    rules: Rules,
    params: Params,
    open: Option<Rajada>,
    /// Rajadas fechadas em ordem de hora; as pendentes são um sufixo.
    history: VecDeque<Rajada>,
    pending_from: usize,
    sizes_fifo: VecDeque<u64>,
    sizes_sorted: Vec<u64>,
    resolved: Vec<Rajada>,
    closed: u64,
    last_time: i64,
    /// Próxima marca de amostragem da pontuação de referência.
    next_mark: Option<i64>,
    /// Por janela do sinal: módulos das pontuações nas marcas (ordem de
    /// chegada e ordenados).
    ref_fifo: [VecDeque<i64>; 2],
    ref_sorted: [Vec<i64>; 2],
}

impl Leitor {
    pub fn new(stream: Stream, rules: Rules, params: Params) -> Result<Self, Fault> {
        if !params.valid() {
            return Err(Fault::Config);
        }
        Ok(Self {
            engine: Engine::new(stream, rules)?,
            rules,
            params,
            open: None,
            history: VecDeque::new(),
            pending_from: 0,
            sizes_fifo: VecDeque::new(),
            sizes_sorted: Vec::new(),
            resolved: Vec::new(),
            closed: 0,
            next_mark: None,
            ref_fifo: [VecDeque::new(), VecDeque::new()],
            ref_sorted: [Vec::new(), Vec::new()],
            last_time: 0,
        })
    }

    pub fn disconnect(&mut self) {
        self.engine.disconnect();
    }

    /// Entrega um negócio. Duplicata exata é contada pelo motor e ignorada aqui.
    pub fn push(&mut self, t: Trade) -> Result<Outcome, Fault> {
        self.sample_marks(t.time_ms);
        let outcome = self.engine.push(t.clone())?;
        if outcome == Outcome::Accepted {
            self.accept(&t);
        }
        Ok(outcome)
    }

    /// Rajadas cujo desfecho fechou desde a última chamada, em ordem.
    pub fn drain_resolved(&mut self) -> Vec<Rajada> {
        std::mem::take(&mut self.resolved)
    }

    fn accept(&mut self, t: &Trade) {
        let fits = self.open.as_ref().is_some_and(|b| b.fits(t));
        if !fits {
            if let Some(b) = self.open.take() {
                self.close(b);
            }
        }
        self.resolve_until(t.time_ms);
        self.track(t);
        if fits {
            let b = self.open.as_mut().expect("rajada aberta");
            b.ultimo_seq = t.seq;
            b.preco_final_micros = t.price_micros;
            b.quantidade += u64::from(t.quantity);
            b.negocios += 1;
            b.precos = ((b.preco_final_micros - b.preco_inicial_micros).abs()
                / self.rules.tick_micros) as u32
                + 1;
        } else if t.aggressor != Aggressor::Unknown {
            self.open = Some(Rajada {
                primeiro_seq: t.seq,
                ultimo_seq: t.seq,
                time_ms: t.time_ms,
                lado: t.aggressor,
                preco_inicial_micros: t.price_micros,
                preco_final_micros: t.price_micros,
                quantidade: u64::from(t.quantity),
                negocios: 1,
                precos: 1,
                tamanho: None,
                limiar_grande: None,
                resultado: None,
                tipo: None,
                track: Track::default(),
            });
        }
        self.last_time = t.time_ms;
        self.prune();
    }

    /// Amostra a pontuação das janelas do sinal nas marcas `k × passo` que
    /// ficaram para trás antes deste negócio, com o que já tinha sido aceito.
    /// Só depende da fita (não de quantas vezes a tela pede leitura), então
    /// replay e ao vivo dão a mesma referência.
    fn sample_marks(&mut self, time: i64) {
        let step = self.params.trend_ref_step_ms;
        if self.params.trend_ref_pct == 0 {
            return;
        }
        let Some(mut mark) = self.next_mark else {
            self.next_mark = Some((time.div_euclid(step) + 1) * step);
            return;
        };
        while mark <= time {
            if mark - self.last_time > self.rules.max_age_ms {
                // fita parada: esta e as marcas seguintes até o negócio ficam sem amostra
                mark = (time.div_euclid(step) + 1) * step;
                break;
            }
            for k in 0..2 {
                let w = self.engine.window(mark, self.params.trend_windows_ms[k]);
                let j = self.janela(mark, &w, 0, 0);
                if let Some(score) = j.pontuacao {
                    self.add_ref(k, score.abs());
                }
            }
            mark += step;
        }
        self.next_mark = Some(mark);
    }

    fn add_ref(&mut self, k: usize, v: i64) {
        let (fifo, sorted) = (&mut self.ref_fifo[k], &mut self.ref_sorted[k]);
        let at = sorted.partition_point(|&x| x < v);
        sorted.insert(at, v);
        fifo.push_back(v);
        if fifo.len() > self.params.trend_ref_samples as usize {
            let old = fifo.pop_front().expect("fifo");
            let at = sorted.partition_point(|&x| x < old);
            sorted.remove(at);
        }
    }

    /// Limiar de lateral da janela `k`: percentil (posto mais próximo) das
    /// pontuações anteriores, com piso; o fixo enquanto faltam amostras.
    fn limiar(&self, k: usize) -> i64 {
        let p = &self.params;
        let sorted = &self.ref_sorted[k];
        let n = sorted.len();
        if p.trend_ref_pct == 0 || n < p.trend_ref_min_samples as usize {
            return i64::from(p.trend_min_score);
        }
        let rank = (n * p.trend_ref_pct as usize).div_ceil(100);
        sorted[rank.max(1) - 1].max(i64::from(p.trend_ref_floor))
    }

    fn threshold(&self) -> Option<u64> {
        let n = self.sizes_sorted.len();
        if n < self.params.large_min_ref as usize {
            return None;
        }
        // Percentil pelo método do posto mais próximo: menor valor com pelo
        // menos `large_pct`% das referências iguais ou abaixo dele.
        let rank = (n * self.params.large_pct as usize).div_ceil(100);
        Some(self.sizes_sorted[rank.max(1) - 1])
    }

    fn close(&mut self, mut b: Rajada) {
        let limiar = self.threshold();
        b.limiar_grande = limiar;
        b.tamanho = Some(match limiar {
            None => Tamanho::SemReferencia,
            Some(l) if b.quantidade > l => Tamanho::Grande,
            Some(_) => Tamanho::Comum,
        });
        let q = b.quantidade;
        let at = self.sizes_sorted.partition_point(|&x| x < q);
        self.sizes_sorted.insert(at, q);
        self.sizes_fifo.push_back(q);
        if self.sizes_fifo.len() > self.params.large_lookback as usize {
            let old = self.sizes_fifo.pop_front().expect("fifo");
            let at = self.sizes_sorted.partition_point(|&x| x < old);
            self.sizes_sorted.remove(at);
        }
        self.closed += 1;
        self.history.push_back(b);
    }

    /// Fecha o desfecho das rajadas cujo horizonte terminou antes de `time`.
    fn resolve_until(&mut self, time: i64) {
        let tick = self.rules.tick_micros;
        let need = i64::from(self.params.burst_move_ticks);
        let sweep = self.params.sweep_levels;
        while let Some(b) = self.history.get_mut(self.pending_from) {
            if b.time_ms + self.params.horizon_ms >= time {
                break;
            }
            let tr = b.track;
            let end = tr
                .last_price
                .map_or(0, |p| (p - b.preco_final_micros) / tick * b.dir());
            let desfecho = if end >= need {
                Desfecho::Avancou
            } else if end <= -need {
                Desfecho::Voltou
            } else {
                Desfecho::Parou
            };
            b.resultado = Some(Resultado {
                desfecho,
                movimento_final_ticks: end,
                maximo_a_favor_ticks: tr.favor,
                maximo_contra_ticks: tr.contra,
                volume_mesmo_lado: tr.same,
                volume_lado_oposto: tr.opposite,
                negocios_no_horizonte: tr.trades,
            });
            b.tipo = Some(match (b.tamanho.expect("fechada"), desfecho) {
                (Tamanho::Grande, Desfecho::Avancou) => Tipo::Iniciativa,
                (Tamanho::Grande, _) => Tipo::Absorvida,
                _ if b.precos >= sweep => Tipo::Varredura,
                (Tamanho::Comum, _) => Tipo::Comum,
                (Tamanho::SemReferencia, _) => Tipo::SemReferencia,
            });
            self.resolved.push(b.clone());
            self.pending_from += 1;
        }
    }

    fn track(&mut self, t: &Trade) {
        let tick = self.rules.tick_micros;
        for b in self.history.range_mut(self.pending_from..) {
            if t.time_ms <= b.time_ms {
                continue; // mesmo milissegundo da rajada: fora do horizonte
            }
            let mv = (t.price_micros - b.preco_final_micros) / tick * b.dir();
            let tr = &mut b.track;
            tr.last_price = Some(t.price_micros);
            tr.favor = tr.favor.max(mv);
            tr.contra = tr.contra.max(-mv);
            tr.trades += 1;
            let q = u64::from(t.quantity);
            if t.aggressor == b.lado {
                tr.same += q;
            } else if t.aggressor != Aggressor::Unknown {
                tr.opposite += q;
            }
        }
    }

    fn prune(&mut self) {
        let keep = 2 * WINDOWS_MS[WINDOWS_MS.len() - 1] + self.params.horizon_ms;
        while self.pending_from > 0
            && self
                .history
                .front()
                .is_some_and(|b| b.time_ms <= self.last_time - keep)
        {
            self.history.pop_front();
            self.pending_from -= 1;
        }
    }

    pub fn snapshot(&self, now_ms: i64) -> Result<Option<Leitura<'_>>, Fault> {
        let Some(fluxo) = self.engine.snapshot(now_ms)? else {
            return Ok(None);
        };
        let janelas: Vec<JanelaAgressao> = self
            .params
            .trend_windows_ms
            .iter()
            .enumerate()
            .map(|(k, &len)| {
                let w = fluxo
                    .windows
                    .iter()
                    .find(|w| w.duration_ms == len)
                    .expect("janela validada em Params");
                self.janela(now_ms, w, self.limiar(k), self.ref_fifo[k].len() as u32)
            })
            .collect();
        let (curta, longa) = (&janelas[0], &janelas[1]);
        let direcao = |e: Estado| matches!(e, Estado::Alta | Estado::Baixa);
        let tendencia = Tendencia {
            estado: longa.estado,
            motivo: longa.motivo,
            confirmada: direcao(longa.estado) && curta.estado == longa.estado,
        };
        Ok(Some(Leitura {
            params: self.params,
            rajada_aberta: self.open.as_ref(),
            rajadas_pendentes: self.history.len() - self.pending_from,
            rajadas_fechadas: self.closed,
            janelas,
            tendencia,
            fluxo,
        }))
    }

    fn janela(&self, end: i64, w: &Window, limiar: i64, amostras: u32) -> JanelaAgressao {
        let start = end - w.duration_ms;
        let mut j = JanelaAgressao {
            duration_ms: w.duration_ms,
            reading: w.reading,
            delta: w.delta,
            previous_delta: w.previous_delta,
            move_ticks: w.move_ticks,
            intensificando: match (w.delta, w.previous_delta) {
                (Some(d), Some(p)) => Some(d.signum() == p.signum() && d != 0 && d.abs() > p.abs()),
                _ => None,
            },
            rajadas: PorLado::default(),
            grandes: PorLado::default(),
            varreduras: PorLado::default(),
            iniciativas: PorLado::default(),
            absorvidas: PorLado::default(),
            pendentes: 0,
            pontuacao: None,
            limiar_pontuacao: limiar,
            amostras_referencia: amostras,
            estado: Estado::Indefinido,
            motivo: None,
        };
        for b in self.history.iter().filter(|b| b.time_ms > start && b.time_ms <= end) {
            j.rajadas.add(b.lado, 1);
            if b.tamanho == Some(Tamanho::Grande) {
                j.grandes.add(b.lado, b.quantidade);
            }
            match b.tipo {
                Some(Tipo::Iniciativa) => j.iniciativas.add(b.lado, b.quantidade),
                Some(Tipo::Absorvida) => j.absorvidas.add(b.lado, b.quantidade),
                Some(Tipo::Varredura) => j.varreduras.add(b.lado, b.quantidade),
                Some(_) => {}
                None => j.pendentes += 1,
            }
        }
        let motivo = match w.reading {
            Reading::Warming => Some(Motivo::Aquecendo),
            Reading::Stale => Some(Motivo::Parado),
            Reading::Sparse => Some(Motivo::Esparso),
            Reading::LowCoverage => Some(Motivo::PoucaCobertura),
            _ if j.rajadas.compra + j.rajadas.venda < u64::from(self.params.min_bursts) => {
                Some(Motivo::PoucasRajadas)
            }
            _ => None,
        };
        let identified = w.volume.buy + w.volume.sell;
        let (Some(delta), Some(mv), None, true) = (w.delta, w.move_ticks, motivo, identified > 0)
        else {
            j.motivo = motivo.or(Some(Motivo::Esparso));
            return j;
        };
        // Pesos inteiros 50/30/20; cada termo dividido pelo volume identificado
        // fica entre -1 e 1, então a soma fica entre -100 e 100. Truncado em
        // direção a zero.
        let num = 50 * delta as i128
            + 30 * j.grandes.saldo()
            + 20 * (j.absorvidas.venda as i128 - j.absorvidas.compra as i128);
        let score = (num / identified as i128).clamp(-100, 100) as i64;
        j.pontuacao = Some(score);
        let need = i64::from(self.params.trend_move_ticks);
        j.estado = if score.abs() < limiar {
            Estado::Lateral
        } else if score > 0 {
            if mv >= need {
                Estado::Alta
            } else if mv <= -need {
                Estado::CompraContraQueda
            } else {
                Estado::CompraSemAvanco
            }
        } else if mv <= -need {
            Estado::Baixa
        } else if mv >= need {
            Estado::VendaContraAlta
        } else {
            Estado::VendaSemAvanco
        };
        j
    }
}

pub mod alertas;
pub mod sessao;

#[cfg(test)]
mod tests;
