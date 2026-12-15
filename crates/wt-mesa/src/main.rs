//! wt-mesa — mesa de replay SOMENTE REPLAY, offline (primeira fatia desktop).
//!
//! Janela nativa (Tauri) sobre a MESMA orquestração do replay
//! (`wt_core::replay_livro`): sessão gravada da Binance Spot BTCUSDT, livro
//! com melhores ofertas e spread, fita de negócios com agressor e saldo,
//! relógio comum, origem, idade e estado visíveis, pausar e retomar.
//!
//! Regras desta fatia (rodada do PIT sobre 0f770f5):
//! - somente dados gravados: nenhum socket, nenhuma conta, nenhum sinal;
//! - processamento sequencial pela gravação: o estado exposto é sempre o do
//!   ponto já processado (não se olha evento futuro);
//! - sessões incompletas/truncadas/sem sincronização são BLOQUEADAS antes
//!   de exibir cotações (portão com motivos);
//! - agressor pela marca `m` da Binance (true = agressor vendeu, false =
//!   agressor comprou, ausente = desconhecido: entra no volume e fica fora
//!   do saldo); nunca inferido por preço/cor;
//! - preço em milionésimos de USDT, quantidade em satoshi (inteiros exatos);
//! - relógio comum = recepção local registrada na gravação; idade e estado
//!   vêm do mesmo motor do replay.
//!
//! Uso:
//!   wt_mesa                                   (janela desktop)
//!   wt_mesa --carregar PASTA [--velocidade N] [--parar-em-linha L]
//!     (abre já com a sessão; velocidade em % (100 = tempo real) e pausa
//!     automática na linha L para evidência em ponto intermediário)
//!   wt_mesa verificar --pasta P [--pontos "166,500"] [--profundidade N]
//!     (modo headless para testes: estado da mesa em pontos da
//!     gravação, em JSON)
#![recursion_limit = "256"]

mod agente;
mod calor;
mod conferir;
mod dom;
mod exportar;
mod ordens;
mod profit;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{Emitter, Manager, State};
use wt_core::connectors::binance_livro::{
    EstadoLivro, Livro,
};
use wt_core::fita_texto::{Fita, Linhas};
use wt_core::replay_livro::{formatar_preco, ReplaySessao};

use wt_core::agressao::alertas::{Alertas, Regras as RegrasAlerta};
use wt_core::ativo::Ativo;
use wt_core::agressao::sessao::LeituraSessao;
use wt_core::backtest::fluxo::{backtest_fita, Params as ParamsBacktest};
use wt_core::fita_mesa::{
    hora_linha, raw_e, Validador, AcumuladorNegocios, LinhaNegocio,
};

const PROFUNDIDADE_MESA: usize = 12;
/// r33: níveis por lado que o simulador de ordens enxerga (o livro todo
/// aplicado até essa profundidade; ordem a mercado não come além dele).
const ORDENS_NIVEIS: usize = 200;
const FITA_EXIBIDA: usize = 140; // linhas de negócios exibidas na fita
/// Com filtro, a fita procura para trás no máximo este tanto de negócios
/// (o que passar disso aparece como "limite de busca" na tela).
const FITA_BUSCA_MAX: usize = 200_000;

/// Filtro da fita (Times & Trades): só exibição; saldo, métricas e leitura
/// continuam com todos os negócios.
#[derive(Debug, Clone, PartialEq)]
struct FiltroFita {
    qtd_min_sats: u64,
    /// "todos" | "buy" | "sell" | "unknown"
    lado: String,
    /// Realce de negócio grande (0 = sem realce).
    realce_sats: u64,
    /// r59: regra do lote (igual, menor, menor_igual, maior, maior_igual);
    /// só vale com `qtd_min_sats` > 0.
    regra: wt_core::fita_abas::RegraLote,
    /// r59: só os últimos N ms até o relógio da mesa (0 = sessão inteira).
    janela_ms: i64,
}
impl Default for FiltroFita {
    fn default() -> Self {
        Self { qtd_min_sats: 0, lado: "todos".into(), realce_sats: 0,
               regra: wt_core::fita_abas::RegraLote::MaiorIgual, janela_ms: 0 }
    }
}
impl FiltroFita {
    fn ativo(&self) -> bool {
        self.qtd_min_sats > 0 || self.lado != "todos" || self.janela_ms > 0
    }
    fn passa(&self, n: &LinhaNegocio, agora: i64) -> bool {
        (self.qtd_min_sats == 0 || self.regra.passa(n.qtd_sats, self.qtd_min_sats))
            && (self.lado == "todos" || self.lado == n.agressor)
            && (self.janela_ms == 0 || n.recep_ms > agora - self.janela_ms)
    }
}

/// Últimos `FITA_EXIBIDA` negócios vistos que passam no filtro, em ordem de
/// chegada, e quantos negócios foram percorridos.
fn fita_filtrada<'a>(negs: &'a [LinhaNegocio], f: &FiltroFita, agora: i64) -> (Vec<&'a LinhaNegocio>, usize, bool) {
    let busca = if f.ativo() { FITA_BUSCA_MAX } else { FITA_EXIBIDA };
    let mut out = Vec::new();
    let mut vistos = 0;
    for n in negs.iter().rev().take(busca) {
        vistos += 1;
        if f.passa(n, agora) {
            out.push(n);
            if out.len() == FITA_EXIBIDA {
                break;
            }
        }
    }
    let limite = out.len() < FITA_EXIBIDA && vistos == busca && negs.len() > busca;
    out.reverse();
    (out, vistos, limite)
}
/// r47: candles de range enviados à tela (as mais recentes).
const RANGE_EXIBIDAS: usize = 2000;
/// parte 2: tijolos de Renko enviados à tela (os mais recentes)
const RENKO_EXIBIDAS: usize = 2000;
const MARCAS_EXIBIDAS: usize = 600; // marcas de rajada no gráfico de candles
const CALOR_LINHAS: usize = 60; // r27: linhas de preço do mapa de calor
const CALOR_COLUNAS: usize = 150; // r27: colunas de tempo do mapa de calor
/// Níveis por lado gravados no footprint de ordens em repouso (estado por
/// vela de 1 s): profundidade suficiente para a grade sem explodir a
/// memória em sessões longas. Limite EXPLÍCITO (exibido no bloco); fora
/// dele o repouso não é inventado.
const REPOUSO_NIVEIS: usize = 60;

/// Leitura pública ao vivo: o processo de captura gravado pelo procedimento
/// oficial escreve a fita; a mesa lê (tail) com o MESMO motor — sem lógica
/// paralela, sem evento futuro, sem credencial, sem ordem, sem sinal.
struct VivoEstado {
    dir: String,
    remn: String, // sobra de linha incompleta do tail
    byte: u64,    // offset do PRIMEIRO byte não consumido da fita-raw.jsonl
    acc: AcumuladorNegocios,
    linha: usize,      // última linha alimentada (1-based)
    child: Option<std::process::Child>,
    inicio_ms: i64,
    // ciclo da captura: aguardando | ativo | pausado | encerrado (fim
    // confirmado) | interrompido (parada manual) | falha
    ciclo: String,
    parado: bool,      // botão “parar ao vivo”
    suspeito: bool,    // truncamento/corrompimento: estado sem prova íntegra
    invalidas: usize,  // linhas JSON inválidas descartadas (sinalizadas)
    invalidas_exemplo: Vec<String>, // amostras das inválidas (evidência)
    truncamentos: usize, // fita encolheu sob o cursor (sinalizado)
    truncos_exemplo: Vec<String>, // eventos de truncamento (evidência)
    falta: bool,       // fita indisponível nesta leitura (sinalizado)
    incompleto: Option<bool>, // captura sem fim_coleta (parada/falha)
    // observação DURANTE a coleta (registrada na instância da janela)
    obs_pos: usize,
    obs_ms: i64,
    obs_ciclo: String, // último ciclo registrado (transições também se gravam)
    /// r34: ativo da captura ainda não lido (`ativo.json` da captura);
    /// a fita só é consumida depois, com o passo de preço certo.
    ativo_pendente: bool,
}

fn wall_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

struct SessaoCarregada {
    pasta: String,
    /// Texto compacto; `Arc` para o backtest ler sem copiar.
    fita: Arc<Fita>,
    negocios: Vec<LinhaNegocio>,
    meta: Value,
    origem: String,
    simbolo: String,
    max_hora_ms: i64, // maior horário da fita (teto do relógio no fim)
    /// r34: ativo da sessão (símbolo, moedas, passo de preço).
    ativo: Ativo,
}

/// r57: opções da Força de Agressão e do saldo acumulado na tela.
#[derive(Clone, Copy)]
struct FluxoOpcoes {
    tipo: wt_core::indicadores_fluxo::TipoVolume,
    acumulo: wt_core::indicadores_fluxo::Acumulo,
    media: Option<(wt_core::indicadores_fluxo::TipoMedia, usize)>,
}

impl Default for FluxoOpcoes {
    fn default() -> Self {
        // padrão do estudo de referência: quantidade, acúmulo automático
        // (zera por dia em velas menores que um dia)
        Self { tipo: wt_core::indicadores_fluxo::TipoVolume::Quantidade,
               acumulo: wt_core::indicadores_fluxo::Acumulo::Automatico, media: None }
    }
}

fn fluxo_opcoes(tipo: &str, acumulo: &str, media_tipo: &str, media_n: i64) -> Result<FluxoOpcoes, String> {
    use wt_core::indicadores_fluxo::{Acumulo, TipoMedia, TipoVolume};
    let tipo = TipoVolume::de(tipo).ok_or_else(|| format!("tipo de volume desconhecido: {tipo}"))?;
    let acumulo = Acumulo::de(acumulo).ok_or_else(|| format!("acúmulo desconhecido: {acumulo}"))?;
    let media = if media_tipo.is_empty() || media_tipo == "nenhuma" {
        None
    } else {
        let t = TipoMedia::de(media_tipo).ok_or_else(|| format!("média desconhecida: {media_tipo}"))?;
        if !(2..=500).contains(&media_n) {
            return Err("períodos da média: de 2 a 500".into());
        }
        Some((t, media_n as usize))
    };
    Ok(FluxoOpcoes { tipo, acumulo, media })
}

/// Vela temporal agregada (OHLCV + saldo do intervalo), por bucket de tempo.
#[derive(Default)]
struct CandleAgg {
    o: i64,
    h: i64,
    l: i64,
    c: i64,
    vol_sats: u64,      // volume total (desconhecido incluído)
    vol_buy_sats: u64,
    vol_sell_sats: u64,
    liq: i128,          // saldo líquido do intervalo (desconhecido fora)
    n: u64,
    n_buy: u64,         // negócios por lado (r57: Força de Agressão)
    n_sell: u64,
    fin_buy: i128,      // financeiro por lado, em micros da moeda de cotação
    fin_sell: i128,
    /// caminho do delta dentro da vela (candles do Cumulative Delta)
    faixa: wt_core::indicadores_fluxo::FaixaDelta,
}

/// Métricas dos negócios JÁ PROCESSADOS: cada negócio conta UMA vez
/// (reenvio exato fora); ordens do livro não entram (só negócios).
/// Footprint descritivo: volume EXECUTADO por preço dentro de cada vela.
/// Sem ordens em repouso, sem duplicidade (só negócios contados uma vez),
/// sem futuro (bucket pela recepção local do negócio). Lado desconhecido
/// fica separado (entra no volume, fora do saldo, igual ao resto).
#[derive(Default)]
struct FootprintVela {
    por_preco: std::collections::BTreeMap<i64, (i128, i128, i128)>, // preco -> (buy, sell, unk) sats
    buy: i128,
    sell: i128,
    unk: i128,
    n: usize,
}

#[derive(Default)]
struct Footprint {
    velas: std::collections::BTreeMap<i64, FootprintVela>,
    total_buy: i128,
    total_sell: i128,
    total_unk: i128,
}

/// Ordens EM REPOUSO no livro na última atualização EFETIVAMENTE aplicada
/// dentro de uma vela de 1 s (bucket pela recepção local da linha): por
/// preço, (compra sats, venda sats). Sobrescrever dentro do bucket = estado
/// ao fim da vela; velas sem atualização aplicada ficam AUSENTES (nunca se
/// inventa estado). Distingue do footprint executado: aqui entra o que está
/// no livro, não o que negociou.
#[derive(Default, Clone)]
struct RepousoVela {
    por_preco: std::collections::BTreeMap<i64, (u64, u64)>, // preco -> (bid, ask) sats
    as_of_ms: Option<i64>,     // recepção local da linha que aplicou o estado
    update_id: Option<u64>,    // último update id aplicado (auditoria)
}

/// Metade dos pontos (um sim, um não), mantendo o último.
fn decimar(v: &mut Vec<(i64, i64)>) {
    let Some(&last) = v.last() else { return };
    let mut out: Vec<(i64, i64)> = v.iter().copied().step_by(2).collect();
    if out.last() != Some(&last) {
        out.push(last);
    }
    *v = out;
}

struct Metricas {
    periodo_ms: i64,
    candles: std::collections::BTreeMap<i64, CandleAgg>,
    foot: Footprint,
    /// Footprint de ordens em repouso, bucket de 1 s (r15).
    repouso: std::collections::BTreeMap<i64, RepousoVela>,
    vwap_num: i128, // Σ preço_micros * qtd_sats
    vwap_den: i128, // Σ qtd_sats
    vol_preco: std::collections::BTreeMap<i64, (u64, u64, u64)>, // tick -> (tot, buy, sell) sats
    n_contados: u64,
    /// Série cumulativa do VWAP: (instante, micros) após cada negócio
    /// contado — cada ponto usa SOMENTE o que já foi processado.
    vwap_serie: Vec<(i64, i64)>,
    /// r31: desvio padrão do preço ponderado por volume, para as bandas da
    /// VWAP. Somas em relação ao primeiro preço contado (`vwap_ref`), para
    /// não estourar: Σ q·d e Σ q·d², d = preço − ref.
    vwap_ref: Option<i64>,
    vwap_d1: i128,
    vwap_d2: i128,
    /// Mesmos instantes de `vwap_serie` (decimada junto): desvio em micros.
    vwap_desvio_serie: Vec<(i64, i64)>,
    /// r21: leitura de agressão (rajadas, tipos, tendência) pelo mesmo
    /// motor do wt-core; só leitura.
    agressao: LeituraSessao,
    /// r26: alertas de fluxo sobre a leitura acima; só leitura.
    alertas: Alertas,
    /// r27: mapa de calor do livro (repouso por faixa ao longo do tempo).
    calor: calor::HistoricoCalor,
}

impl Metricas {
    /// Desvio padrão (micros) do preço dos negócios contados, ponderado
    /// pela quantidade: √(E[d²] − E[d]²).
    fn vwap_desvio(&self) -> i64 {
        if self.vwap_den <= 0 {
            return 0;
        }
        let den = self.vwap_den as f64;
        let m1 = self.vwap_d1 as f64 / den;
        let m2 = self.vwap_d2 as f64 / den;
        (m2 - m1 * m1).max(0.0).sqrt().round() as i64
    }

    fn novo(periodo_ms: i64) -> Self {
        Metricas { periodo_ms, candles: Default::default(), foot: Default::default(),
                   repouso: Default::default(),
                   vwap_num: 0, vwap_den: 0,
                   vol_preco: Default::default(), n_contados: 0, vwap_serie: Vec::new(),
                   vwap_ref: None, vwap_d1: 0, vwap_d2: 0, vwap_desvio_serie: Vec::new(),
                   agressao: LeituraSessao::btc_spot("mesa"),
                   alertas: Alertas::default(),
                   calor: Default::default() }
    }

    /// Candles agregados pelo período pedido (1/5/15/60 s): os buckets de
    /// 1 s são fundidos pela ordem de recepção (o = primeiro, c = último,
    /// h/l extremos, volume e contagem somados). Sem futuro, sem duplicidade:
    /// a mesma acumulação dos candles de 1 s.
    fn candles_periodo(&self, periodo: i64) -> Vec<(i64, CandleAgg)> {
        let mut out: Vec<(i64, CandleAgg)> = Vec::new();
        for (b, c) in self.candles.iter() {
            let bucket = (b * self.periodo_ms) / periodo;
            match out.last_mut() {
                Some((lb, lc)) if *lb == bucket => {
                    lc.h = lc.h.max(c.h);
                    lc.l = lc.l.min(c.l);
                    lc.c = c.c;
                    lc.vol_sats += c.vol_sats;
                    lc.vol_buy_sats += c.vol_buy_sats;
                    lc.vol_sell_sats += c.vol_sell_sats;
                    lc.liq += c.liq;
                    lc.n += c.n;
                    lc.n_buy += c.n_buy;
                    lc.n_sell += c.n_sell;
                    lc.fin_buy += c.fin_buy;
                    lc.fin_sell += c.fin_sell;
                    lc.faixa.juntar(&c.faixa);
                }
                _ => out.push((bucket, CandleAgg {
                    o: c.o, h: c.h, l: c.l, c: c.c,
                    vol_sats: c.vol_sats, vol_buy_sats: c.vol_buy_sats,
                    vol_sell_sats: c.vol_sell_sats, liq: c.liq, n: c.n,
                    n_buy: c.n_buy, n_sell: c.n_sell,
                    fin_buy: c.fin_buy, fin_sell: c.fin_sell, faixa: c.faixa })),
            }
        }
        out
    }

    /// Footprint fundido pelo período (mesma regra dos candles): células
    /// por preço somadas, totais da vela por lado.
    fn foot_periodo(&self, periodo: i64) -> Vec<(i64, FootprintVela)> {
        let mut out: Vec<(i64, FootprintVela)> = Vec::new();
        for (b, f) in self.foot.velas.iter() {
            let bucket = (b * self.periodo_ms) / periodo;
            match out.last_mut() {
                Some((lb, lf)) if *lb == bucket => {
                    for (p, (buy, sell, unk)) in f.por_preco.iter() {
                        let e = lf.por_preco.entry(*p).or_insert((0, 0, 0));
                        e.0 += buy;
                        e.1 += sell;
                        e.2 += unk;
                    }
                    lf.buy += f.buy;
                    lf.sell += f.sell;
                    lf.unk += f.unk;
                    lf.n += f.n;
                }
                _ => out.push((bucket, FootprintVela {
                    por_preco: f.por_preco.clone(),
                    buy: f.buy, sell: f.sell, unk: f.unk, n: f.n })),
            }
        }
        out
    }

    /// `livro`: o livro da mesa ao processar o negócio (negócio não altera
    /// o livro); usado só no cruzamento da leitura de agressão (r22).
    fn registrar(&mut self, n: &LinhaNegocio, livro: Option<&Livro>) {
        if !n.conta {
            return; // reenvio exato: uma única vez
        }
        self.agressao.registrar(&n.para_sessao(), livro);
        self.alertas.avaliar(&self.agressao, n.recep_ms);
        let b = n.recep_ms.div_euclid(self.periodo_ms);
        let e = self.candles.entry(b).or_insert(CandleAgg {
            o: n.preco_micros, h: n.preco_micros, l: n.preco_micros,
            c: n.preco_micros, ..Default::default()
        });
        e.h = e.h.max(n.preco_micros);
        e.l = e.l.min(n.preco_micros);
        e.c = n.preco_micros;
        e.vol_sats += n.qtd_sats;
        e.n += 1;
        let fin = (n.preco_micros as i128) * (n.qtd_sats as i128) / 100_000_000;
        let delta = match n.agressor {
            "buy" => {
                e.vol_buy_sats += n.qtd_sats;
                e.n_buy += 1;
                e.fin_buy += fin;
                n.qtd_sats as i128
            }
            "sell" => {
                e.vol_sell_sats += n.qtd_sats;
                e.n_sell += 1;
                e.fin_sell += fin;
                -(n.qtd_sats as i128)
            }
            _ => 0, // desconhecido: entra no volume e no VWAP, fora do saldo
        };
        e.liq += delta;
        e.faixa.somar(n.agressor, n.qtd_sats);
        self.vwap_num += (n.preco_micros as i128) * (n.qtd_sats as i128);
        self.vwap_den += n.qtd_sats as i128;
        let r = *self.vwap_ref.get_or_insert(n.preco_micros);
        let d = (n.preco_micros - r) as i128;
        self.vwap_d1 += d * n.qtd_sats as i128;
        self.vwap_d2 += d * d * n.qtd_sats as i128;
        if self.vwap_den > 0 {
            self.vwap_serie.push((n.recep_ms, (self.vwap_num / self.vwap_den) as i64));
            self.vwap_desvio_serie.push((n.recep_ms, self.vwap_desvio()));
            // Sessão longa: decima a série in-place (mantém forma e
            // extremos, sem salto grande); o ACUMULADO da sessão vive em
            // vwap_num/vwap_den e nunca se perde. As duas séries decimam
            // juntas e ficam com os mesmos instantes.
            while self.vwap_serie.len() > 8192 {
                decimar(&mut self.vwap_serie);
                decimar(&mut self.vwap_desvio_serie);
            }
        }
        // Footprint: executado por preço dentro da vela (mesmo bucket do
        // candle); desconhecido separado.
        let fv = self.foot.velas.entry(b).or_default();
        let cell = fv.por_preco.entry(n.preco_micros).or_insert((0, 0, 0));
        match n.agressor {
            "buy" => {
                cell.0 += n.qtd_sats as i128;
                fv.buy += n.qtd_sats as i128;
                self.foot.total_buy += n.qtd_sats as i128;
            }
            "sell" => {
                cell.1 += n.qtd_sats as i128;
                fv.sell += n.qtd_sats as i128;
                self.foot.total_sell += n.qtd_sats as i128;
            }
            _ => {
                cell.2 += n.qtd_sats as i128;
                fv.unk += n.qtd_sats as i128;
                self.foot.total_unk += n.qtd_sats as i128;
            }
        }
        fv.n += 1;
        let tick = n.preco_micros.div_euclid(10_000); // 0,01 USDT
        let v = self.vol_preco.entry(tick).or_insert((0, 0, 0));
        v.0 += n.qtd_sats;
        match n.agressor {
            "buy" => v.1 += n.qtd_sats,
            "sell" => v.2 += n.qtd_sats,
            _ => {}
        }
        self.n_contados += 1;
    }
}

struct EstadoFeed {
    sessao: Option<SessaoCarregada>,
    bloqueios: Vec<String>,
    replay: ReplaySessao,
    pos: usize,          // próxima linha a processar (0-based)
    negocios_vistos: usize,
    tempo_replay_ms: i64, // relógio do AGENDADOR (pacing interno, não exibido)
    instante_ms: Option<i64>, // instante exibido: último evento processado
    base_evento_ms: Option<i64>,
    pausado: bool,
    passo_pendente: bool,
    carga_requisitada: bool, // --carregar explícito: auto-carga da UI não substitui
    // Identidade da carga da sessão: incrementa a cada sessão NOVA
    // (carregar, iniciar ao vivo, reinício por truncamento). A UI compara
    // e reinicia recorte/seleção: nenhum segmento antigo se mistura com
    // o novo na tela (critério r14 C4).
    carga_seq: u64,
    // Idades REAIS (relógio de parede) por fonte, ao vivo: profundidade
    // só renova com atualização de livro EFETIVAMENTE aplicada; negócios
    // com o último negócio; bolsa com qualquer evento recebido.
    last_prof_ms: Option<i64>,
    last_neg_ms: Option<i64>,
    last_evt_ms: Option<i64>,
    ultimo_uid: Option<String>,
    metricas: Metricas,
    // Período exibido na janela (1/5/15/60 s): visão agregada de candles,
    // volume, saldo e footprint pela recepção; VWAP acumulado e totais da
    // sessão NÃO mudam com o período.
    periodo_ui: i64,
    /// Agrupamento do Super DOM em ticks (r25).
    dom_passo: i64,
    /// r60: centralização da escada do Super DOM.
    dom_centro: dom::CentroDom,
    /// r61: agente de IA no simulador (fila de pedidos da sessão, modo e
    /// limites escolhidos só na tela).
    agente: agente::Agente,
    agente_ultimo_ms: i64,
    /// Filtro da fita de negócios (Times & Trades).
    fita_filtro: FiltroFita,
    /// r27: mapa de calor ligado na tela (só então entra no estado).
    calor_on: bool,
    /// r57: opções da Força de Agressão e do saldo acumulado (tipo de
    /// volume, quando zera, média). Só mudam a tela.
    fluxo_op: FluxoOpcoes,
    /// r47: candles de range (None = desligado). RefCell porque o estado é
    /// montado com `&EstadoFeed` e o construtor é incremental.
    range: std::cell::RefCell<Option<wt_core::grafico_range::VelasRange>>,
    /// parte 2: Renko "NR" do gráfico (um por vez, do desktop aberto)
    renko: std::cell::RefCell<Option<wt_core::grafico_renko::Renko>>,
    velocidade_pct: i64, // 100 = tempo real; 1000 = 10x
    parar_em: Option<usize>, // pausa automática nesta linha (evidência)
    terminou: bool,
    ultimo_tick: Instant,
    vivo: Option<VivoEstado>, // leitura pública ao vivo (explícita; replay é o padrão)
    /// r33: ordens SIMULADAS propostas pelo DOM e aprovadas na tela.
    ordens: ordens::OrdensSim,
    /// r34: ativo da sessão e preço de referência dos limiares (primeiro
    /// negócio). Ao vivo, a referência chega com o primeiro negócio.
    ativo: Ativo,
    preco_ref: Option<i64>,
}

impl EstadoFeed {
    fn novo() -> Self {
        EstadoFeed {
            sessao: None,
            bloqueios: Vec::new(),
            replay: ReplaySessao::novo(usize::MAX, PROFUNDIDADE_MESA),
            pos: 0,
            negocios_vistos: 0,
            tempo_replay_ms: 0,
            instante_ms: None,
            base_evento_ms: None,
            pausado: false,
            passo_pendente: false,
            carga_requisitada: false,
            carga_seq: 0,
            last_prof_ms: None,
            last_neg_ms: None,
            last_evt_ms: None,
            ultimo_uid: None,
            metricas: Metricas::novo(1000),
            periodo_ui: 1000,
            dom_passo: dom::PASSO_PADRAO,
            dom_centro: dom::CentroDom::default(),
            agente: agente::Agente::novo("BTCUSDT", ordens::SATS),
            agente_ultimo_ms: 0,
            fita_filtro: FiltroFita::default(),
            range: std::cell::RefCell::new(None),
            renko: std::cell::RefCell::new(None),
            calor_on: false,
            fluxo_op: FluxoOpcoes::default(),
            velocidade_pct: 1000,
            parar_em: None,
            terminou: false,
            ultimo_tick: Instant::now(),
            vivo: None,
            ordens: ordens::OrdensSim::novo(&Ativo::btcusdt()),
            ativo: Ativo::btcusdt(),
            preco_ref: None,
        }
    }
}


/// Epoch ms -> "AAAA-MM-DD HH:MM:SS.mmm" (UTC), algoritmo civil sem deps.
fn utc_hms_millis(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000);
    let (h, m, s, mi) = (rem / 3_600_000, (rem / 60_000) % 60,
                         (rem / 1000) % 60, rem % 1000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y0 = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mth = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mth <= 2 { y0 + 1 } else { y0 };
    format!("{y:04}-{mth:02}-{d:02} {h:02}:{m:02}:{s:02}.{mi:03}")
}

/// BTC com até 8 casas decimais e zeros à direita aparados: não trunca
/// valores pequenos (1 sat = 0.00000001 BTC).
fn btc_fmt(sats: u64) -> String {
    let whole = sats / 100_000_000;
    let frac = sats % 100_000_000;
    if frac == 0 {
        return format!("{whole}");
    }
    let s = format!("{frac:08}");
    format!("{whole}.{}", s.trim_end_matches('0'))
}

/// BTC com sinal: saldo negativo aparece com menos, nunca zerado.
fn btc_signed(diff: i128) -> String {
    if diff < 0 {
        format!("-{}", btc_fmt(diff.unsigned_abs() as u64))
    } else {
        btc_fmt(diff as u64)
    }
}

/// Lê fita + metadados da pasta da sessão e monta a sessão carregada
/// (negócios com agressor e saldo acumulado pré-computados pela ordem da
/// gravação — saldo é função pura dos negócios até o ponto).
fn carregar_sessao(pasta: &str) -> Result<(SessaoCarregada, Vec<String>), String> {
    let dir = std::path::Path::new(pasta);
    let arq_fita = dir.join("fita-raw.jsonl");
    let arq_meta = dir.join("captura.json");
    if !arq_fita.exists() {
        return Err(format!("fita não encontrada: {}", arq_fita.display()));
    }
    let meta: Value = if arq_meta.exists() {
        std::fs::read_to_string(&arq_meta).ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    // r34: ativo da captura; sem passo de preço gravado (fora BTCUSDT) a
    // sessão é bloqueada com o motivo, nunca lida com passo chutado.
    let (ativo, erro_ativo) = match Ativo::da_meta(&meta) {
        Ok(a) => (a, None),
        Err(e) => (Ativo::btcusdt(), Some(e)),
    };
    // Campos numéricos inválidos ou ausentes na gravação bloqueiam a sessão:
    // não se exibe cotação nem saldo a partir de dado malformado.
    let mut negocios = Vec::new();
    let mut acc = AcumuladorNegocios::com_tick(ativo.tick_micros);
    let mut max_hora_ms: i64 = 0;
    let (mut val, mut n) = (Validador::default(), 0usize);
    let mut dos_negocios = Vec::new();
    let fita = Fita::ler(&arq_fita, |v| {
        n += 1;
        val.ver(v);
        max_hora_ms = max_hora_ms.max(hora_linha(v).unwrap_or(0));
        if let Some(nrow) = acc.acumular(v, n, &mut dos_negocios) {
            negocios.push(nrow);
        }
    }).map_err(|e| format!("leitura da fita: {e}"))?;
    negocios.shrink_to_fit();
    let mut bloqueios = val.motivos(&meta);
    bloqueios.extend(erro_ativo);
    bloqueios.append(&mut dos_negocios);
    let origem = meta.get("fonte_dados").and_then(|x| x.as_str()).unwrap_or("origem não registrada").to_string();
    let simbolo = meta.get("simbolo").and_then(|x| x.as_str()).unwrap_or("?").to_string();
    Ok((SessaoCarregada {
        pasta: pasta.to_string(),
        fita: Arc::new(fita),
        negocios,
        meta,
        origem,
        simbolo,
        max_hora_ms,
        ativo,
    }, bloqueios))
}

/// Estado atual da mesa para a interface: sempre o ponto JÁ PROCESSADO
/// (nunca evento futuro), com relógio comum, origem, idade e estado.
/// Footprint para a tela/relatório: `velas_lim` últimas velas (0 = todas),
/// `rows_lim` linhas de preço por vela (0 = todas). Totais da sessão sempre
/// explícitos; período (vela) explícito.
/// `recorte` (r14, C6): quando presente, a grade traz EXATAMENTE as velas
/// que intersectam [t0, t1) pelo critério único dos gráficos
/// (`ini < t1 && ini+período > t0`, bordas incluídas), em vez das últimas
/// `velas_lim`. Totais da sessão não mudam com o recorte.
/// Registra o estado do livro em repouso na vela de 1 s da linha que
/// EFETIVAMENTE aplicou uma atualização (snapshot/depth com mudança de
/// update id). Só com livro válido; `hora` é a recepção local da linha.
/// Mesmo caminho no replay e no ao vivo (única fonte de registro).
fn registrar_repouso(metricas: &mut Metricas, livro: &Livro, hora: Option<i64>) {
    let Some(h) = hora else { return };
    if !livro.utilizavel() {
        return; // livro inválido/ressincronizando: nenhum estado válido
    }
    let b = h.div_euclid(1000);
    let (bids, asks) = livro.profundidade(REPOUSO_NIVEIS);
    let mut por_preco: std::collections::BTreeMap<i64, (u64, u64)> =
        std::collections::BTreeMap::new();
    for &(p, q) in &bids {
        por_preco.entry(p).or_insert((0, 0)).0 += q;
    }
    for &(p, q) in &asks {
        por_preco.entry(p).or_insert((0, 0)).1 += q;
    }
    // r27: mesma atualização efetiva alimenta o mapa de calor
    metricas.calor.registrar(livro, h);
    metricas.repouso.insert(b, RepousoVela {
        por_preco,
        as_of_ms: Some(h),
        update_id: livro.ultimo_update_id(),
    });
}

/// Footprint de repouso fundido pelo período de exibição: cada bucket traz
/// o ÚLTIMO estado registrado dentro dele. NÃO soma velas: ordem em
/// repouso persiste entre velas e somar contaria a mesma ordem várias vezes.
fn repouso_periodo(metricas: &Metricas, periodo: i64) -> Vec<(i64, RepousoVela)> {
    let mut out: Vec<(i64, RepousoVela)> = Vec::new();
    for (b, r) in metricas.repouso.iter() {
        let bucket = (b * 1000) / periodo;
        match out.last_mut() {
            Some((lb, lr)) if *lb == bucket => *lr = r.clone(),
            _ => out.push((bucket, r.clone())),
        }
    }
    out
}

/// Bloco `repouso` do estado/relatório: ordens em repouso por vela, mesma
/// regra de recorte/janela do footprint executado (critério único de
/// interseção da UI). Sem futuro: só buckets já registrados.
fn repouso_json(metricas: &Metricas, velas_lim: usize, periodo: i64,
                agora_ms: Option<i64>, recorte: Option<(i64, i64)>) -> Value {
    let all = repouso_periodo(metricas, periodo);
    let sel: &[(i64, RepousoVela)] = if let Some((t0, t1)) = recorte {
        let mut ini = None;
        let mut fim = None;
        for (i, (bk, _)) in all.iter().enumerate() {
            if bk * periodo < t1 && (bk + 1) * periodo > t0 {
                if ini.is_none() { ini = Some(i); }
                fim = Some(i + 1);
            }
        }
        match (ini, fim) {
            (Some(i), Some(j)) => &all[i..j],
            _ => &all[..0],
        }
    } else if velas_lim > 0 && all.len() > velas_lim {
        &all[all.len() - velas_lim..]
    } else {
        &all[..]
    };
    let velas: Vec<Value> = sel.iter().map(|(b, r)| {
        // linhas por preço, melhor preço primeiro em cada lado (ordem DOM:
        // preço descendente, vendas acima das compras)
        let rows: Vec<Value> = r.por_preco.iter()
            .rev()
            .map(|(p, (bid, ask))| json!({
                "preco_micros": p,
                "preco": formatar_preco(*p).trim().to_string(),
                "bid_sats": bid.to_string(), "ask_sats": ask.to_string(),
                "bid_btc": btc_fmt(*bid), "ask_btc": btc_fmt(*ask),
            }))
            .collect();
        let soma_bid: u64 = r.por_preco.values().map(|x| x.0).sum();
        let soma_ask: u64 = r.por_preco.values().map(|x| x.1).sum();
        json!({
            "ini_ms": b * periodo,
            "parcial": agora_ms.map_or(true, |a| (b + 1) * periodo > a),
            "as_of_ms": r.as_of_ms,
            "update_id": r.update_id,
            "niveis": r.por_preco.len(),
            "soma_compra_sats": soma_bid.to_string(),
            "soma_venda_sats": soma_ask.to_string(),
            "soma_compra_btc": btc_fmt(soma_bid),
            "soma_venda_btc": btc_fmt(soma_ask),
            "rows": rows,
        })
    }).collect();
    json!({
        "periodo_ms": periodo,
        "nota": "ordens em repouso no livro na última atualização aplicada \
                 da vela (recepção local); top níveis por lado; velas sem \
                 atualização ausentes; sem futuro; sem duplicidade",
        "niveis_lim": REPOUSO_NIVEIS,
        "aberta_ms": all.last().filter(|(b, _)| {
            agora_ms.map_or(true, |a| (b + 1) * periodo > a)
        }).map(|(b, _)| b * periodo),
        "janela_modo": if recorte.is_some() { "recorte" } else { "ultimas_velas" },
        "recorte_ms": recorte.map(|(a, b)| json!([a, b])).unwrap_or(Value::Null),
        "velas": velas,
    })
}

/// Drill-down por nível (r15): série do repouso de um preço nas velas já
/// processadas + quantidade atual no livro. Sem futuro: só o registrado.
fn repouso_nivel_json(metricas: &Metricas, livro: &Livro, preco_micros: i64) -> Value {
    let serie: Vec<[i64; 3]> = metricas.repouso.iter()
        .filter(|(_, r)| r.por_preco.contains_key(&preco_micros))
        .map(|(b, r)| {
            let (bid, ask) = r.por_preco.get(&preco_micros).copied().unwrap_or((0, 0));
            [b * 1000, bid as i64, ask as i64]
        })
        .collect();
    // decimação para a UI (mantém forma e extremos, regra do VWAP)
    let serie = if serie.len() > 900 {
        let step = (serie.len() / 900).max(1);
        let mut out: Vec<[i64; 3]> = serie.iter().step_by(step).copied().collect();
        if let Some(last) = serie.last() {
            if out.last() != Some(last) {
                out.push(*last);
            }
        }
        out
    } else {
        serie
    };
    let (bids, asks) = livro.profundidade(usize::MAX);
    let atual = bids.iter().chain(asks.iter())
        .find(|&&(p, _)| p == preco_micros)
        .map(|&(_, q)| q);
    json!({
        "preco_micros": preco_micros,
        "preco": formatar_preco(preco_micros).trim().to_string(),
        "nota": "repouso por vela de 1 s (última atualização aplicada); \
                 serie [ini_ms, bid_sats, ask_sats]; só o já processado",
        "serie": serie,
        "pontos": serie.len(),
        "atual_sats": atual,
        "estado_livro": livro.estado().nome(),
    })
}

fn footprint_json(metricas: &Metricas, velas_lim: usize, rows_lim: usize,
                  periodo: i64, agora_ms: Option<i64>,
                  recorte: Option<(i64, i64)>) -> Value {
    let all: Vec<(i64, FootprintVela)> = metricas.foot_periodo(periodo);
    let sel: &[(i64, FootprintVela)] = if let Some((t0, t1)) = recorte {
        // critério ÚNICO de interseção (o mesmo `interseca` da UI): a vela
        // aparece se [ini, ini+período) cruza [t0, t1). Buckets ordenados:
        // as velas que cruzam formam um bloco contínuo.
        let mut ini = None;
        let mut fim = None;
        for (i, (bk, _)) in all.iter().enumerate() {
            if bk * periodo < t1 && (bk + 1) * periodo > t0 {
                if ini.is_none() { ini = Some(i); }
                fim = Some(i + 1);
            }
        }
        match (ini, fim) {
            (Some(i), Some(j)) => &all[i..j],
            _ => &all[..0],
        }
    } else if velas_lim > 0 && all.len() > velas_lim {
        &all[all.len() - velas_lim..]
    } else {
        &all[..]
    };
    let velas: Vec<Value> = sel.iter().map(|(b, f)| {
        let mut rows: Vec<(i64, &(i128, i128, i128))> =
            f.por_preco.iter().map(|(p, c)| (*p, c)).collect();
        rows.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.0.cmp(&a.1.0)));
        if rows_lim > 0 && rows.len() > rows_lim {
            rows.truncate(rows_lim);
        }
        json!({
            "ini_ms": b * periodo,
            // vela ABERTA: o intervalo [ini, ini+período) ainda não fechou
            // no instante processado — marcada na grade e no título.
            "parcial": agora_ms.map_or(true, |a| (b + 1) * periodo > a),
            "buy": f.buy.to_string(),
            "sell": f.sell.to_string(),
            "unk": f.unk.to_string(),
            "n": f.n,
            "rows": rows.iter().map(|(p, c)| json!({
                "preco_micros": p,
                "buy": c.0.to_string(), "sell": c.1.to_string(),
                "unk": c.2.to_string(),
                "liq_sats": (c.0 - c.1).to_string(),
            })).collect::<Vec<_>>(),
        })
    }).collect();
    json!({
        "periodo_ms": periodo,
        "nota": "negócios executados por preço dentro da vela (recepção \
                 local); lado desconhecido separado; sem ordens em repouso; \
                 sem duplicidade; sem futuro",
        "total_compra_sats": metricas.foot.total_buy.to_string(),
        "total_venda_sats": metricas.foot.total_sell.to_string(),
        "total_desconhecido_sats": metricas.foot.total_unk.to_string(),
        "negocios": metricas.n_contados,
        // qual vela está aberta (ini da última parcial) — computada sobre
        // TODAS as velas da sessão (não só a janela exibida): com recorte
        // que exclude a vela aberta, o título diz que ela está fora
        // (r14 C7), nunca some sem aviso
        "aberta_ms": all.last().filter(|(b, _)| {
            agora_ms.map_or(true, |a| (b + 1) * periodo > a)
        }).map(|(b, _)| b * periodo),
        // janela explícita (r14 C10): recorte pedido ou últimas velas;
        // totais da sessão acima NÃO dependem da janela exibida
        "janela_modo": if recorte.is_some() { "recorte" } else { "ultimas_velas" },
        "recorte_ms": recorte.map(|(a, b)| json!([a, b])).unwrap_or(Value::Null),
        "velas": velas,
    })
}

/// Estado para a tela/relatório sem recorte de footprint (janela padrão).
fn estado_json(st: &EstadoFeed) -> Value {
    estado_json_com(st, None)
}

/// `recorte` (r14, C6): quando presente, o bloco footprint traz exatamente
/// as velas que intersectam [t0, t1) (critério único dos gráficos); a UI
/// pede quando a visão footprint está ativa com recorte explícito.
fn estado_json_com(st: &EstadoFeed, recorte: Option<(i64, i64)>) -> Value {
    let Some(sessao) = &st.sessao else {
        return json!({
            "bloqueado": !st.bloqueios.is_empty(),
            "motivos": st.bloqueios,
            "ao_vivo": st.vivo.is_some(),
            "aviso_ao_vivo": "",
            "carga_seq": st.carga_seq,
            "carga_requisitada": st.carga_requisitada,
            "ciclo_vivo": st.vivo.as_ref().map(|v| v.ciclo.clone()),
            "relogio_ref": match st.vivo.as_ref().map(|v| v.ciclo.as_str()) {
                Some("falha") => "falha_de_leitura_captura_encerrada",
                Some("encerrado") => "encerrado_normal_fim_confirmado",
                Some("interrompido") => "parada_manual_captura_encerrada",
                Some("aguardando") => "aguardando_primeira_leitura",
                Some(_) if st.pausado => "pausado_no_ultimo_evento",
                Some(_) => "recepcao_local_em_andamento",
                None if st.terminou => "fim_coleta",
                None => "recepcao_local_em_andamento",
            },
            "sessao": null,
            // sem sessão os controles continuam atualizados (falha/espera
            // não pode deixar o botão preso em “parar ao vivo”)
            "vivo_parado": st.vivo.as_ref().map(|v| v.parado).unwrap_or(false),
            "vivo_terminal": st.vivo.as_ref()
                .map(|v| matches!(v.ciclo.as_str(),
                    "encerrado" | "falha" | "interrompido"))
                .unwrap_or(false),
        });
    };
    let mut quadro = st.replay.quadro(0, st.pos as u64);
    // pregão passado: a fonte não entrega livro; não é perda de sincronia
    if sessao.meta.get("livro").and_then(|x| x.as_str()) == Some("ausente") {
        quadro["estado_exibido"] = json!("só negócios (pregão passado, sem livro)");
    }
    // Ao vivo: idade REAL (relógio de parede − último evento processado).
    // Livro inválido ou desatualizado continua sendo mostrado como tal
    // (estado/idade do motor), nunca como atual.
    let ao_vivo = st.vivo.is_some();
    let mut aviso_vivo = String::new();
    if ao_vivo {
        let agora = wall_ms();
        // Idades REAIS por fonte: profundidade = última atualização de
        // livro efetivamente aplicada; negócios = último negócio; bolsa =
        // qualquer evento recebido (ou indisponível). Trade/auditoria não
        // renovam o livro.
        let (estado, idade_prof, idade_neg, idade_bolsa) = estado_exibido_vivo(st);
        // no terminal, idade que cresce é artefato de relógio: não exibir
        let terminal_v = st
            .vivo
            .as_ref()
            .map(|v| {
                matches!(v.ciclo.as_str(),
                    "encerrado" | "falha" | "interrompido")
            })
            .unwrap_or(false);
        let (idade_prof, idade_neg, idade_bolsa) = if terminal_v {
            (None, None, None)
        } else {
            (idade_prof, idade_neg, idade_bolsa)
        };
        quadro["idade_recepcao_ms"] = json!(idade_prof);
        quadro["ultimos_negocios_ms"] = json!(idade_neg);
        quadro["idade_bolsa_ms"] = json!(idade_bolsa);
        quadro["fase"] = json!("ao_vivo");
        quadro["estado_exibido"] = json!(estado);
        let mut avisos: Vec<String> = Vec::new();
        if let Some(v) = st.vivo.as_ref() {
            if v.invalidas > 0 {
                avisos.push(format!(
                    "{} linhas JSON inválidas descartadas (fora da contagem)",
                    v.invalidas));
            }
            if v.truncamentos > 0 {
                avisos.push(format!(
                    "{} truncamento(s) da fita sob o cursor (cursor reiniciado)",
                    v.truncamentos));
            }
            if v.falta {
                avisos.push("fita-raw.jsonl indisponível para leitura".into());
            }
        }
        if let Some(inst) = idade_prof.or(idade_bolsa) {
            if inst > 15_000 {
                avisos.push(format!(
                    "sem updates de profundidade há {} s (possível desconexão); \
                     idade real exibida; nada exibido como atual sem estado",
                    inst / 1000));
            }
        }
        // terminal: nenhum aviso antigo (desconexão/silêncio) no painel final
        aviso_vivo = if terminal_v {
            String::new()
        } else {
            avisos.join("; ")
        };
    }
    let total = sessao.fita.len();
    // Relógio EXIBIDO = instante do último evento processado (o relógio do
    // agendador, `tempo_replay_ms`, nunca aparece na tela nem nos indicadores).
    let relogio_ms = st.instante_ms;
    let ini = (0..st.pos.min(total)).find_map(|i| sessao.fita.hora(i));
    // r47: candles de range com os negócios já processados (só o novo é lido)
    let range_json = match st.range.borrow_mut().as_mut() {
        None => Value::Null,
        Some(r) => {
            r.atualizar(&sessao.negocios[..st.negocios_vistos.min(sessao.negocios.len())]);
            let n = r.velas.len();
            let ini = n.saturating_sub(RANGE_EXIBIDAS);
            // saldo da sessão: parte das velas que ficaram antes das exibidas
            let mut acum: i64 = r.velas[..ini].iter().map(|v| v.saldo_sats()).sum();
            json!({
                "passos": r.passos,
                "faixa_micros": r.passos * r.tick_micros,
                "total": n,
                "velas": r.velas[ini..].iter().enumerate().map(|(i, v)| { acum += v.saldo_sats(); json!({
                    "ini_ms": v.ini_ms, "fim_ms": v.fim_ms,
                    "o": v.o, "h": v.h, "l": v.l, "c": v.c,
                    "vol_sats": v.vol_sats, "compra_sats": v.compra_sats,
                    "venda_sats": v.venda_sats, "desconhecido_sats": v.desconhecido_sats,
                    "saldo_sats": v.saldo_sats(), "n": v.n,
                    "saldo_acum_sats": acum,
                    "delta_max_sats": v.delta_max_sats, "delta_min_sats": v.delta_min_sats,
                    "parcial": ini + i + 1 == n,
                }) }).collect::<Vec<_>>(),
            })
        }
    };
    // parte 2: Renko NR com os negócios já processados (só o novo é lido)
    let renko_json = match st.renko.borrow_mut().as_mut() {
        None => Value::Null,
        Some(r) => {
            r.atualizar(&sessao.negocios[..st.negocios_vistos.min(sessao.negocios.len())]);
            let n = r.tijolos.len();
            let ini = n.saturating_sub(RENKO_EXIBIDAS);
            json!({
                "n": r.n,
                "tick_micros": r.tick_micros,
                "corpo_micros": (r.n - 1) * r.tick_micros,
                "total": n,
                "tijolos": r.tijolos[ini..].iter().map(|t| json!({
                    "ini_ms": t.ini_ms, "fim_ms": t.fim_ms, "o": t.o, "c": t.c, "max": t.max, "min": t.min,
                    "alta": t.alta, "salto": t.salto, "parcial": t.parcial,
                    "vol_sats": t.vol_sats, "compra_sats": t.compra_sats, "venda_sats": t.venda_sats,
                    "desconhecido_sats": t.desconhecido_sats, "saldo_sats": t.saldo_sats(), "n": t.n,
                    "saldo_acum_sats": t.saldo_acum_sats, "vwap_micros": t.vwap_micros,
                    "delta_max_sats": t.delta_max_sats, "delta_min_sats": t.delta_min_sats,
                })).collect::<Vec<_>>(),
            })
        }
    };
    let (fita_sel, fita_varridos, fita_limite) =
        fita_filtrada(&sessao.negocios[..st.negocios_vistos.min(sessao.negocios.len())], &st.fita_filtro,
                      st.instante_ms.or_else(|| sessao.negocios[..st.negocios_vistos.min(sessao.negocios.len())].last().map(|n| n.recep_ms)).unwrap_or(0));
    let negocio_rows: Vec<Value> = fita_sel
        .into_iter()
        .map(|n| json!({
            "grande": st.fita_filtro.realce_sats > 0 && n.qtd_sats >= st.fita_filtro.realce_sats,
            "linha": n.linha,
            "t": n.t,
            "hora_recep": utc_hms_millis(n.recep_ms),
            "preco_micros": n.preco_micros,
            "preco": formatar_preco(n.preco_micros).trim().to_string(),
            "qtd_btc": btc_fmt(n.qtd_sats),
            "agressor": n.agressor,
            "compradora": n.compradora,
            "vendedora": n.vendedora,
            "saldo_compra_btc": btc_fmt(n.saldo_compra_sats),
            "saldo_venda_btc": btc_fmt(n.saldo_venda_sats),
            "saldo_liquido_btc": btc_signed(
                n.saldo_compra_sats as i128 - n.saldo_venda_sats as i128),
        }))
        .collect();
    // Contagem zero NÃO consulta o negócio 1 (seria dado futuro).
    let ultimo_neg = if st.negocios_vistos == 0 {
        None
    } else {
        sessao.negocios.get(st.negocios_vistos - 1)
    };
    let agora_ms = st.instante_ms;
    // Janela visível de velas no estado (últimas 900): gráfico de tempo
    // legível sem carregar sessões longas inteiras; o acumulado da sessão
    // (VWAP num/den, n_contados) permanece completo no estado.
    let velas_all_owned = st.metricas.candles_periodo(st.periodo_ui);
    let corte = velas_all_owned.len().saturating_sub(900);
    let velas_all: &[(i64, CandleAgg)] = &velas_all_owned[corte..];
    // r50: saldo de agressão acumulado da SESSÃO no fim de cada vela (delta
    // cumulativo): parte do que ficou antes da janela exibida, não de zero.
    let mut acum: i128 = velas_all_owned[..corte].iter().map(|(_, c)| c.liq).sum();
    // r57: Força de Agressão e saldo acumulado pelas opções da tela, com as
    // mesmas funções do núcleo que o MCP usa (flow.indicators).
    let fop = st.fluxo_op;
    let fuso_ms = if st.ativo.eh_b3() { -3 * 3_600_000 } else { 0 };
    let vf: Vec<wt_core::indicadores_fluxo::VelaFluxo> = velas_all_owned.iter().map(|(b, c)| {
        wt_core::indicadores_fluxo::VelaFluxo {
            ini_ms: b * st.periodo_ui, o: c.o, h: c.h, l: c.l, c: c.c, qtd_total: c.vol_sats,
            compra_qtd: c.vol_buy_sats, venda_qtd: c.vol_sell_sats,
            compra_fin: c.fin_buy, venda_fin: c.fin_sell, compra_n: c.n_buy, venda_n: c.n_sell, n: c.n,
        }
    }).collect();
    let f_acc = wt_core::indicadores_fluxo::saldo_acumulado(&vf, fop.tipo, fop.acumulo, st.periodo_ui, fuso_ms);
    // Cumulative Delta: sempre em quantidade, com a mesma regra de zerar
    let f_acc_qtd = wt_core::indicadores_fluxo::saldo_acumulado(
        &vf, wt_core::indicadores_fluxo::TipoVolume::Quantidade, fop.acumulo, st.periodo_ui, fuso_ms);
    let (f_c, f_v): (Vec<f64>, Vec<f64>) = vf.iter()
        .map(|v| { let (a, b) = wt_core::indicadores_fluxo::lados(v, fop.tipo); (a as f64, b as f64) }).unzip();
    let f_s: Vec<f64> = f_c.iter().zip(&f_v).map(|(a, b)| a - b).collect();
    let f_med = fop.media.map(|(t, n)| (
        wt_core::indicadores_fluxo::media_movel(&f_c, t, n),
        wt_core::indicadores_fluxo::media_movel(&f_v, t, n),
        wt_core::indicadores_fluxo::media_movel(&f_s, t, n)));
    // r58: resumo da sessão inteira para o monitor de cotações (todas as
    // velas, não só as 900 da janela)
    let resumo_sessao = match (velas_all_owned.first(), velas_all_owned.last()) {
        (Some((_, a)), Some((_, z))) => json!({
            "abertura_micros": a.o, "ultimo_micros": z.c,
            "maximo_micros": velas_all_owned.iter().map(|(_, c)| c.h).max(),
            "minimo_micros": velas_all_owned.iter().map(|(_, c)| c.l).min(),
            "volume_sats": velas_all_owned.iter().map(|(_, c)| c.vol_sats).sum::<u64>(),
            "financeiro_agressor_micros": velas_all_owned.iter().map(|(_, c)| c.fin_buy + c.fin_sell).sum::<i128>() as i64,
        }),
        _ => Value::Null,
    };
    let fluxo_op_json = json!({
        "tipo": fop.tipo.nome(), "acumulo": fop.acumulo.nome(),
        "acumulo_efetivo": fop.acumulo.efetivo(st.periodo_ui).nome(),
        "media_tipo": fop.media.map(|m| m.0.nome()), "media_n": fop.media.map(|m| m.1),
        "fuso_ms": fuso_ms,
    });
    let mut idx_f = corte;
    let velas: Vec<Value> = velas_all.iter().map(|(b, c)| {
        let i = idx_f;
        idx_f += 1;
        let mut fx = json!({"c": f_c[i], "v": f_v[i], "acum": f_acc[i] as f64});
        if let Some((mc, mv, ms)) = &f_med {
            fx["mc"] = json!(mc[i]); fx["mv"] = json!(mv[i]); fx["ms"] = json!(ms[i]);
        }
            let parcial = agora_ms.map_or(true, |a| (b + 1) * st.periodo_ui > a);
            acum += c.liq;
            json!({
                "ini_ms": b * st.periodo_ui,
                "o": formatar_preco(c.o).trim().to_string(),
                "h": formatar_preco(c.h).trim().to_string(),
                "l": formatar_preco(c.l).trim().to_string(),
                "c": formatar_preco(c.c).trim().to_string(),
                "o_micros": c.o, "h_micros": c.h, "l_micros": c.l, "c_micros": c.c,
                "vol_btc": btc_fmt(c.vol_sats),
                "vol_compra_btc": btc_fmt(c.vol_buy_sats),
                "vol_venda_btc": btc_fmt(c.vol_sell_sats),
                // Contrato numérico da janela: gráficos usam os sats;
                // as tabelas usam as strings btc acima.
                "vol_sats": c.vol_sats, "vol_buy_sats": c.vol_buy_sats,
                "vol_sell_sats": c.vol_sell_sats,
                "liq_btc": btc_signed(c.liq),
                "liq_sats": c.liq,
                "saldo_acum_sats": acum,
                "acum_qtd_sats": f_acc_qtd[i] as i64,
                "delta_max_sats": c.faixa.max, "delta_min_sats": c.faixa.min,
                "n": c.n,
                // r57: negócios e financeiro por lado (Força de Agressão,
                // saldo por tipo de volume). Financeiro em micros.
                "n_buy": c.n_buy, "n_sell": c.n_sell,
                "fin_buy_micros": c.fin_buy as i64,
                "fin_sell_micros": c.fin_sell as i64,
                "fluxo": fx,
                "parcial": parcial,
            })
        }).collect();
    // Volume por preço completo (tabela fatia o top 10; perfil usa todos).
    let mut vp: Vec<(i64, (u64, u64, u64))> =
        st.metricas.vol_preco.iter().map(|(k, v)| (*k, *v)).collect();
    vp.sort_by(|a, b| a.0.cmp(&b.0));
    let vol_preco: Vec<Value> = vp.iter().map(|(k, v)| json!({
        "preco_micros": k * 10_000,
        "preco": formatar_preco(k * 10_000).trim().to_string(),
        "vol_btc": btc_fmt(v.0),
        "compra_btc": btc_fmt(v.1),
        "venda_btc": btc_fmt(v.2),
        "tot_sats": v.0, "buy_sats": v.1, "sell_sats": v.2,
    })).collect();
    // Lacunas de tempo na janela exibida: intervalos entre o fim de uma
    // vela e o início da seguinte sem negócio recebido (silêncio).
    let mut lacunas: Vec<[i64; 2]> = Vec::new();
    for w in velas_all.windows(2) {
        let fim = w[0].0 * st.periodo_ui + st.periodo_ui;
        let ini = w[1].0 * st.periodo_ui;
        if ini > fim {
            lacunas.push([fim, ini]);
        }
    }
    let vwap_micros = if st.metricas.vwap_den > 0 {
        Some(st.metricas.vwap_num / st.metricas.vwap_den)
    } else {
        None
    };
    // Série do VWAP para o gráfico: reduzida a ~400 pontos para o estado
    // (o headless `verificar` emite a série completa).
    let serie_all = &st.metricas.vwap_serie;
    let reduzir = |all: &[(i64, i64)]| -> Vec<[i64; 2]> {
        if all.len() <= 400 {
            all.iter().map(|&(t, v)| [t, v]).collect()
        } else {
            let step = (all.len() / 400).max(1);
            let mut out: Vec<[i64; 2]> = (0..all.len()).step_by(step)
                .map(|i| [all[i].0, all[i].1]).collect();
            if let Some(last) = all.last() {
                out.push([last.0, last.1]);
            }
            out
        }
    };
    let serie = reduzir(serie_all);
    // r31: desvio nos mesmos instantes da série (bandas da VWAP na tela)
    let desvio_serie = reduzir(&st.metricas.vwap_desvio_serie);
    let saldo_compra = ultimo_neg.map(|n| n.saldo_compra_sats).unwrap_or(0);
    let saldo_venda = ultimo_neg.map(|n| n.saldo_venda_sats).unwrap_or(0);
    // r24: marcas das rajadas resolvidas na mesma janela das velas, pela
    // hora de recepção (o eixo do gráfico). Só o que já resolveu: nada do
    // futuro entra.
    let marcas_agressao = match (velas_all.first(), velas_all.last()) {
        (Some(a), Some(b)) => st.metricas.agressao.marcas_json(
            a.0 * st.periodo_ui, b.0 * st.periodo_ui + st.periodo_ui - 1, MARCAS_EXIBIDAS),
        _ => json!([]),
    };
    // r27: mapa de calor na mesma janela e faixa de preço das velas; só
    // quando ligado na tela (a grade pesa no estado).
    let mapa_calor = match (st.calor_on, velas_all.first(), velas_all.last()) {
        (true, Some(a), Some(b)) => {
            let (mut lo, mut hi) = (i64::MAX, i64::MIN);
            for (_, v) in velas_all.iter() {
                lo = lo.min(v.l);
                hi = hi.max(v.h);
            }
            for &(_, w) in serie_all.iter() {
                lo = lo.min(w);
                hi = hi.max(w);
            }
            let pad = ((hi - lo) / 12).max(st.metricas.calor.banda());
            st.metricas.calor.mapa_json(
                a.0 * st.periodo_ui, b.0 * st.periodo_ui + st.periodo_ui,
                lo - pad, hi + pad, CALOR_LINHAS, CALOR_COLUNAS, st.instante_ms)
        }
        (true, _, _) => json!({ "celulas": [] }),
        _ => Value::Null,
    };
    let mut out = json!({
        "bloqueado": !st.bloqueios.is_empty(),
        "motivos": st.bloqueios,
        "ao_vivo": ao_vivo,
        "vivo_parado": st.vivo.as_ref().map(|v| v.parado).unwrap_or(false),
        "ciclo_vivo": st.vivo.as_ref().map(|v| v.ciclo.clone()),
        "vivo_terminal": st
            .vivo
            .as_ref()
            .map(|v| {
                matches!(v.ciclo.as_str(),
                    "encerrado" | "falha" | "interrompido")
            })
            .unwrap_or(false),
        "suspeito_vivo": st.vivo.as_ref().map(|v| v.suspeito).unwrap_or(false),
        "captura_incompleta": st.vivo.as_ref().and_then(|v| v.incompleto),
        "atraso_ms": st.last_evt_ms.map(|e| wall_ms().saturating_sub(e)),
        "fila": sessao.fita.len().saturating_sub(st.pos),
        "ultimo_uid": st.ultimo_uid,
        "aviso_ao_vivo": aviso_vivo,
        "sessao": {
            "pasta": sessao.pasta,
            "simbolo": sessao.simbolo,
            "origem": sessao.origem,
            "mensagens": sessao.meta.get("mensagens"),
            "depths": sessao.meta.get("depths"),
            "trades": sessao.meta.get("trades"),
            "snapshots": sessao.meta.get("snapshots"),
            "inicio_utc": sessao.meta.get("inicio_utc"),
            "fim_utc": sessao.meta.get("fim_utc"),
        },
        "progresso": {
            "processado": st.pos,
            "total": total,
            "pct": if total > 0 { (st.pos as f64 * 10000.0 / total as f64).round() / 100.0 } else { 0.0 },
            "terminou": st.terminou,
        },
        "relogio_ms": relogio_ms,
        "relogio_utc": relogio_ms.map(utc_hms_millis),
        "pausado": st.pausado,
        "velocidade_pct": st.velocidade_pct,
        "carga_requisitada": st.carga_requisitada,
        // fila drenada não é fim: no ao vivo o ref vem do ciclo da captura
        // (persistente), não do esvaziamento da fila.
        "fila_drenada": st
            .sessao
            .as_ref()
            .map(|s| st.pos >= s.fita.len())
            .unwrap_or(false),
        "relogio_ref": match st.vivo.as_ref().map(|v| v.ciclo.as_str()) {
            Some("falha") => "falha_de_leitura_captura_encerrada",
            Some("encerrado") => "encerrado_normal_fim_confirmado",
            Some("interrompido") => "parada_manual_captura_encerrada",
            Some("aguardando") => "aguardando_primeira_leitura",
            Some(_) if st.pausado => "pausado_no_ultimo_evento",
            Some(_) => "recepcao_local_em_andamento",
            None if st.terminou => "fim_coleta",
            None => "recepcao_local_em_andamento",
        },
        "quadro": quadro,
        "negocios": negocio_rows,
        "saldo": {
            "compra_btc": btc_fmt(saldo_compra),
            "venda_btc": btc_fmt(saldo_venda),
            "liquido_btc": btc_signed(saldo_compra as i128 - saldo_venda as i128),
            "liquido_sats": (saldo_compra as i128) - (saldo_venda as i128),
            "negocios_vistos": st.negocios_vistos,
        },
        "ini_observado_ms": ini,
        "periodo_exibido_ms": st.periodo_ui,
        "lacunas": lacunas,
        "carga_seq": st.carga_seq,
        "footprint": footprint_json(&st.metricas, 12, 0, st.periodo_ui,
                                    st.instante_ms, recorte),
        // r15: ordens em repouso por vela (mesmo recorte/janela do footprint)
        "repouso": repouso_json(&st.metricas, 12, st.periodo_ui,
                                st.instante_ms, recorte),
        // r21: leitura de agressão (só leitura; não é previsão)
        "agressao": st.metricas.agressao.json(20),
        "metricas": {
            // período EXIBIDO (o acumulador de 1 s não é o período da grade)
            "periodo_ms": st.periodo_ui,
            "fonte_horario": "recepcao_local",
            "vwap_micros": vwap_micros,
            "vwap": vwap_micros.map(|x| formatar_preco(i64::try_from(x).unwrap_or(0)).trim().to_string()),
            "n_contados": st.metricas.n_contados,
            "velas": velas,
            // r57: opções em uso da Força de Agressão / saldo acumulado
            "fluxo_op": fluxo_op_json,
            "resumo_sessao": resumo_sessao,
            "vwap_serie": serie,
            "volume_preco": vol_preco,
            "marcas_agressao": marcas_agressao,
        },
    });
    // r27: mapa de calor do livro, junto das velas (null quando desligado)
    out["metricas"]["vwap_desvio_serie"] = json!(desvio_serie);
    // r32: linha do tempo do replay (início e fim da gravação; null ao vivo)
    out["ordens_sim"] = st.ordens.json();
    out["agente"] = st.agente.json(&st.ordens, st.instante_ms);
    out["range"] = range_json;
    out["renko"] = renko_json;
    out["fita_filtro"] = json!({
        "qtd_min_sats": st.fita_filtro.qtd_min_sats,
        "lado": st.fita_filtro.lado,
        "realce_sats": st.fita_filtro.realce_sats,
        "regra": st.fita_filtro.regra.nome(),
        "janela_ms": st.fita_filtro.janela_ms,
        "ativo": st.fita_filtro.ativo(),
        "varridos": fita_varridos,
        "limite_busca": fita_limite,
    });
    out["ativo"] = json!({
        "simbolo": st.ativo.simbolo,
        "base": st.ativo.base,
        "cotacao": st.ativo.cotacao,
        "tick_micros": st.ativo.tick_micros,
        "casas_preco": st.ativo.casas_preco(),
        "mercado": st.ativo.mercado,
        "valor_ponto_micros": st.ativo.valor_ponto_micros,
        "moeda_resultado": st.ativo.moeda_resultado,
    });
    out["linha_tempo"] = match (&st.sessao, st.vivo.is_none()) {
        (Some(s), true) => json!({
            "inicio_ms": inicio_sessao_ms(s), "fim_ms": s.max_hora_ms,
            "linhas": s.fita.len(), "pos": st.pos,
        }),
        _ => Value::Null,
    };
    out["metricas"]["mapa_calor"] = mapa_calor;
    // r25: Super DOM com fluxo (só leitura)
    out["dom"] = dom_estado(st);
    // r26: alertas de fluxo (só leitura; não é sinal de entrada)
    out["alertas"] = st.metricas.alertas.json(50);
    out
}

/// Processa a próxima linha da gravação (sequencial, sem olhar o futuro).
fn processar_proxima(st: &mut EstadoFeed) -> bool {
    let Some(sessao) = &st.sessao else { return false };
    if st.pos >= sessao.fita.len() {
        st.terminou = true;
        return false;
    }
    let v = &*sessao.fita.linha(st.pos);
    let hora = hora_linha(v);
    if st.base_evento_ms.is_none() {
        if let Some(h) = hora {
            st.base_evento_ms = Some(h);
        }
    }
    // Instante exibido: monótono, igual ao último evento processado
    // (pausa/passo/silêncio/fim congelam aqui; nada de tempo adiantado).
    if let Some(h) = hora {
        st.instante_ms = Some(st.instante_ms.map_or(h, |a| a.max(h)));
    }
    let tipo = v.get("tipo").and_then(|t| t.as_str()).unwrap_or("");
    let antes_prof = st.replay.livro.ultimo_update_id();
    st.replay.alimentar(v, (st.pos + 1) as u64);
    // Idades pela RECEPÇÃO real da linha (não pelo processamento): um lote
    // atrasado entregue agora NÃO rejuvenesce o livro. Auditoria não renova
    // cotação: bolsa só com snapshot/depth/trade.
    if matches!(tipo, "snapshot" | "depth" | "trade") {
        if let Some(r) = hora {
            st.last_evt_ms = Some(r);
        }
    }
    if matches!(tipo, "snapshot" | "depth")
        && st.replay.livro.ultimo_update_id() != antes_prof
    {
        if let Some(r) = hora {
            st.last_prof_ms = Some(r);
            // r15: ordens em repouso na vela da atualização EFETIVAMENTE
            // aplicada (mesmo caminho no replay e no ao vivo)
            registrar_repouso(&mut st.metricas, &st.replay.livro, Some(r));
            // r33: o simulador vê o mesmo livro aplicado que a tela
            let (b, a) = st.replay.livro.profundidade(ORDENS_NIVEIS);
            let valido = st.replay.livro.utilizavel();
            st.ordens.livro(r, valido, &b, &a);
        }
    }
    // r21: relógio da bolsa da leitura de agressão anda com o livro também
    if matches!(tipo, "snapshot" | "depth") {
        if let Some(e) = raw_e(v) {
            st.metricas.agressao.relogio(e);
        }
    }
    if tipo == "trade" {
        if let Some(r) = hora {
            st.last_neg_ms = Some(r);
        }
        st.negocios_vistos += 1;
        if let Some(nrow) = sessao.negocios.get(st.negocios_vistos - 1) {
            if st.preco_ref.is_none() && nrow.conta {
                // r34 (ao vivo): o primeiro negócio dá a referência dos
                // limiares; nenhum negócio foi lido antes dele
                st.preco_ref = Some(nrow.preco_micros);
                if !st.ativo.eh_btcusdt() {
                    st.metricas.agressao = st.ativo.leitura("mesa", nrow.preco_micros);
                }
                st.ordens.trocar_ativo(&st.ativo, st.preco_ref);
            }
            st.metricas.registrar(nrow, Some(&st.replay.livro)); // só negócios processados, uma vez
            if nrow.conta {
                // r33: mesmo negócio, uma vez, para a fila do simulador
                st.ordens.negocio(nrow.recep_ms, nrow.preco_micros, nrow.qtd_sats, nrow.agressor);
            }
        }
    }
    st.ultimo_uid = v.get("t")
        .or_else(|| v.get("raw").and_then(|r| r.get("u")))
        .or_else(|| v.get("last_update_id"))
        .map(|x| x.to_string());
    st.pos += 1;
    if st.pos >= sessao.fita.len() {
        st.terminou = true;
        // O relógio virtual nunca avança além do fim da fita.
        if let (Some(b), Some(mh)) = (st.base_evento_ms, Some(sessao.max_hora_ms)) {
            st.tempo_replay_ms = st.tempo_replay_ms.min(mh - b);
        }
    }
    if let Some(parar) = st.parar_em {
        if st.pos >= parar {
            st.pausado = true; // pausa automática para evidência em ponto
        }
    }
    true
}

/// Fila de eventos disponível para o pacing atual?
fn pode_processar(st: &EstadoFeed) -> bool {
    let Some(sessao) = &st.sessao else { return false };
    if st.pausado && !st.passo_pendente {
        return false; // pausado: nenhum evento avança
    }
    if st.pos >= sessao.fita.len() {
        return false;
    }
    if st.passo_pendente {
        return true; // passo: uma linha, sem esperar o relógio
    }
    if st.vivo.is_some() {
        return true; // ao vivo: sem ritmo artificial de replay; atraso e
        // fila são registrados na execução real, não escondidos por pacing
    }
    match (sessao.fita.hora(st.pos), st.base_evento_ms) {
        (None, _) => true, // linha sem hora (auditoria): processa imediato
        (Some(h), Some(base)) => (h - base) <= st.tempo_replay_ms,
        (Some(_), None) => true,
    }
}

/// Um tick do feed: avança o relógio virtual conforme o pacing e processa
/// eventos em ordem. Separado da thread para testes dirigidos.
fn tick(st: &mut EstadoFeed, agora: Instant) {
    // no ao vivo, “terminou” é transitório (a fita cresce a cada poll);
    // só encerra o tick quando não há leitura viva.
    if st.sessao.is_none() || (st.terminou && st.vivo.is_none()) {
        st.ultimo_tick = agora;
        return;
    }
    if st.pausado && !st.passo_pendente {
        st.ultimo_tick = agora; // pausado: relógio não avança
        return;
    }
    if !st.pausado && !st.passo_pendente {
        let dt = agora.duration_since(st.ultimo_tick).as_millis() as i64;
        st.tempo_replay_ms += dt * st.velocidade_pct / 100;
    }
    st.ultimo_tick = agora;
    let mut processados = 0;
    while pode_processar(&st) {
        if st.pausado {
            break;
        }
        if st.passo_pendente {
            st.passo_pendente = false;
            st.pausado = true; // passo avança UM evento e pausa
        }
        processar_proxima(st);
        processados += 1;
        if processados > 5000 {
            break; // proteção: nunca travar a thread
        }
    }
}

/// Thread de feed: chama tick a cada 25 ms; com leitura ao vivo ativa,
/// faz o tail da fita do processo de captura antes do tick e registra a
/// observação DURANTE a coleta (instância que alimenta a janela).
fn thread_feed(estado: Arc<Mutex<EstadoFeed>>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(25));
        let mut st = estado.lock().unwrap();
        if st.vivo.is_some() {
            vivo_tail(&mut st);
        }
        tick(&mut st, Instant::now());
        vivo_observar(&mut st);
        agente_ciclo(&mut st, wall_ms());
    });
}

/// r61: queda dos dados para o agente: leitura ao vivo parada, sem eventos
/// há 15 s, ou fim da gravação no replay.
fn agente_queda(st: &EstadoFeed, parede: i64) -> Option<String> {
    match st.vivo.as_ref() {
        Some(v) if v.parado || matches!(v.ciclo.as_str(), "encerrado" | "falha" | "interrompido") =>
            Some("leitura ao vivo parou".into()),
        Some(_) => match st.last_evt_ms {
            Some(e) if parede - e > 15_000 => Some("sem dados há mais de 15 s".into()),
            _ => None,
        },
        None if st.terminou => Some("fim da gravação".into()),
        None => None,
    }
}

fn agente_contexto(st: &EstadoFeed, parede: i64) -> (String, Option<String>, bool) {
    let livro_ok = st.replay.livro.utilizavel();
    (st.ativo.simbolo.clone(), agente_queda(st, parede), livro_ok)
}

/// r61: lê a fila de pedidos do agente, decide e publica as respostas
/// (no máximo a cada 200 ms do relógio de parede).
fn agente_ciclo(st: &mut EstadoFeed, parede: i64) {
    let pasta = st.sessao.as_ref().map(|s| std::path::PathBuf::from(&s.pasta));
    if pasta.as_deref() != st.agente.pasta() {
        st.agente.abrir_sessao(pasta.as_deref());
        st.agente_ultimo_ms = 0;
    }
    if pasta.is_none() || (parede - st.agente_ultimo_ms).abs() < 200 {
        return;
    }
    st.agente_ultimo_ms = parede;
    let (simbolo, queda, livro_ok) = agente_contexto(st, parede);
    let ctx = agente::Contexto { simbolo: &simbolo, instante_ms: st.instante_ms, parede_ms: parede, queda, livro_ok };
    st.agente.ciclo(&mut st.ordens, &ctx);
    let _ = st.agente.publicar(&st.ordens, &simbolo, st.instante_ms, parede);
}

fn agente_resp(st: &EstadoFeed, r: Result<Value, String>) -> Result<Value, String> {
    r.map(|extra| json!({"ok": true, "resultado": extra, "agente": st.agente.json(&st.ordens, st.instante_ms),
                          "ordens_sim": st.ordens.json()}))
}

/// r61: liga ou desliga o modo "sozinho com limites". Só existe na tela:
/// o servidor MCP não tem caminho para este comando.
fn cmd_agente_modo(st: &mut EstadoFeed, autonomo: bool, parede: i64) -> Result<Value, String> {
    if autonomo {
        let (simbolo, queda, livro_ok) = agente_contexto(st, parede);
        let ctx = agente::Contexto { simbolo: &simbolo, instante_ms: st.instante_ms, parede_ms: parede, queda, livro_ok };
        st.agente.ligar(&st.ordens, &ctx)?;
    } else {
        st.agente.desligar("desligado pelo operador");
    }
    Ok(json!({"autonomo": st.agente.autonomo}))
}

/// r61: parada geral: desliga o modo autônomo, cancela todas as ordens
/// simuladas abertas e recusa as propostas do agente que esperavam.
fn cmd_agente_parar(st: &mut EstadoFeed) -> Value {
    st.agente.desligar("parada geral");
    let canceladas = st.ordens.cancelar_todas();
    let recusadas = st.ordens.recusar_do_agente();
    json!({"canceladas": canceladas, "propostas_recusadas": recusadas})
}

#[tauri::command]
fn mesa_agente_modo(estado: State<'_, Arc<Mutex<EstadoFeed>>>, autonomo: bool) -> Result<Value, String> {
    let mut st = estado.lock().map_err(|e| e.to_string())?;
    let r = cmd_agente_modo(&mut st, autonomo, wall_ms());
    agente_resp(&st, r)
}

#[tauri::command]
fn mesa_agente_limites(estado: State<'_, Arc<Mutex<EstadoFeed>>>, limites: agente::LimitesAgente)
    -> Result<Value, String> {
    let mut st = estado.lock().map_err(|e| e.to_string())?;
    let r = st.agente.definir_limites(limites).map(|_| Value::Null);
    agente_resp(&st, r)
}

#[tauri::command]
fn mesa_agente_parar(estado: State<'_, Arc<Mutex<EstadoFeed>>>) -> Result<Value, String> {
    let mut st = estado.lock().map_err(|e| e.to_string())?;
    let r = Ok(cmd_agente_parar(&mut st));
    agente_resp(&st, r)
}

/// Registro de observação DURANTE a captura pública: relógio de parede,
/// linha processada, fila, origem, ciclo, IDs, ofertas, último negócio,
/// contagens, saldo, VWAP e estado — gravado ANTES do fim, na pasta da
/// coleta, para comparação posterior com o replay nas mesmas linhas.
fn vivo_observar(st: &mut EstadoFeed) {
    // transições de ciclo também se gravam mesmo sem linha nova (inclusive
    // a final). Ciclo terminal (encerrado/falha/interrompido): só o registro
    // de transição, uma vez — sem série periódica após o fim.
    let Some(v0) = st.vivo.as_ref() else { return };
    let ativo = matches!(v0.ciclo.as_str(), "aguardando" | "ativo" | "pausado");
    let transicao = v0.ciclo != v0.obs_ciclo;
    if !ativo && !transicao {
        return;
    }
    let dir = v0.dir.clone();
    let agora = wall_ms();
    { 
        let v = st.vivo.as_mut().unwrap();
        if !transicao && st.pos == v.obs_pos && agora - v.obs_ms < 5_000 {
            return;
        }
        v.obs_pos = st.pos;
        v.obs_ms = agora;
        v.obs_ciclo = v.ciclo.clone();
    }
    let ciclo = st.vivo.as_ref().map(|v| v.ciclo.clone()).unwrap_or_default();
    let Some(sessao) = &st.sessao else { return };
    let quadro = st.replay.quadro(0, st.pos as u64);
    let ult = if st.negocios_vistos == 0 {
        None
    } else {
        sessao.negocios.get(st.negocios_vistos - 1)
    };
    let fila = sessao.fita.len().saturating_sub(st.pos);
    // Idades por fonte pela recepção real (mesma base do estado da UI)
    let idade_prof = st.last_prof_ms.map(|p| agora.saturating_sub(p));
    let idade_neg = st.last_neg_ms.map(|p| agora.saturating_sub(p));
    let idade_bolsa = st.last_evt_ms.map(|p| agora.saturating_sub(p));
    let reg = json!({
        "wall_ms": agora,
        "linha": st.pos,
        "uid": st.ultimo_uid,
        "fila": fila,
        "origem": sessao.origem,
        "instante_ms": st.instante_ms,
        "ciclo": ciclo,
        "idade_prof_ms": idade_prof,
        "idade_neg_ms": idade_neg,
        "idade_bolsa_ms": idade_bolsa,
        "melhor_compra": quadro.get("melhor_compra"),
        "melhor_venda": quadro.get("melhor_venda"),
        "ultimo_update_id": quadro.get("ultimo_update_id"),
        "ultimo_negocio": ult.map(|n| json!({
            "linha": n.linha, "preco_micros": n.preco_micros,
            "qtd_sats": n.qtd_sats, "agressor": n.agressor })),
        "negocios_vistos": st.negocios_vistos,
        "n_contados": st.metricas.n_contados,
        "saldo_compra_sats": ult.map(|x| x.saldo_compra_sats).unwrap_or(0),
        "saldo_venda_sats": ult.map(|x| x.saldo_venda_sats).unwrap_or(0),
        "vwap_micros": if st.metricas.vwap_den > 0 {
            Value::String((st.metricas.vwap_num / st.metricas.vwap_den).to_string())
        } else { Value::Null },
        "estado_exibido": estado_exibido_vivo(st).0,
        "bloqueios": st.bloqueios,
    });
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true).append(true)
        .open(std::path::Path::new(&dir).join("observacoes.jsonl"))
    {
        let _ = writeln!(f, "{reg}");
    }
}

/// Alimenta o estado com uma linha nova da captura ao vivo (mesmo motor:
/// normalização do acumulador + replay). Sem validação de fim_coleta: a
/// sessão ao vivo não termina enquanto a captura rodar.
fn vivo_alimentar(st: &mut EstadoFeed, v: Value, linha: usize) {
    let dir = st.vivo.as_ref().map(|x| x.dir.clone()).unwrap_or_default();
    let sessao = st.sessao.get_or_insert_with(|| SessaoCarregada {
        pasta: dir,
        fita: Arc::default(),
        negocios: Vec::new(),
        meta: Value::Null,
        origem: "Binance Spot ao vivo (dados públicos; sem conta, sem sinal)".into(),
        simbolo: st.ativo.simbolo.clone(),
        max_hora_ms: 0,
        ativo: st.ativo.clone(),
    });
    if let Some(h) = hora_linha(&v) {
        if h > sessao.max_hora_ms {
            sessao.max_hora_ms = h;
        }
    }
    let Some(vivo) = st.vivo.as_mut() else { return };
    if let Some(nrow) = vivo.acc.acumular(&v, linha, &mut st.bloqueios) {
        sessao.negocios.push(nrow);
    }
    Arc::make_mut(&mut sessao.fita).guardar(&v.to_string(), &v);
    // a fita viva voltou a crescer: o fim é transitório
    st.terminou = false;
    vivo.linha = vivo.linha.max(linha);
}

/// Tail da fita do processo de captura + sinalização: ciclo da captura
/// (aguardando/ativo/pausado/encerrado/interrompido/falha), truncamento e
/// corrupção sem misturar segmentos. A observação DURANTE fica em
/// vivo_observar (thread_feed).
fn vivo_tail(st: &mut EstadoFeed) {
    if st.vivo.is_none() {
        return;
    }
    // 1) ciclo do processo filho. Terminal (encerrado/falha/interrompido)
    // PERSISTE até ação nova (iniciar/limpar/carregar): leituras seguintes
    // sem linha nova não sobrescrevem o estado final.
    let terminal = st
        .vivo
        .as_ref()
        .map(|v| matches!(v.ciclo.as_str(), "encerrado" | "falha" | "interrompido"))
        .unwrap_or(false);
    if terminal {
        return; // ciclo terminal persiste até ação nova
    }
    let mut falha_motivo: Option<String> = None;
    let mut novo_ciclo: Option<String> = None;
    {
        let vivo = st.vivo.as_mut().unwrap();
        if let Some(child) = vivo.child.as_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                vivo.child = None;
                let mut completo =
                    status.success() && !vivo.parado && captura_completa(&vivo.dir);
                if !completo && status.success() && !vivo.parado {
                    // o script de captura grava fim_coleta/captura.json logo
                    // após fechar o socket: espera um pouco e reconfirma
                    // antes de declarar falha.
                    for _ in 0..40 {
                        std::thread::sleep(Duration::from_millis(50));
                        if captura_completa(&vivo.dir) {
                            completo = true;
                            break;
                        }
                    }
                }
                if vivo.parado {
                    // parada manual: fim normal nunca vira interrupção nem falha
                    novo_ciclo = Some("interrompido".to_string());
                    vivo.incompleto = Some(true);
                } else if completo {
                    novo_ciclo = Some("encerrado".to_string());
                    vivo.incompleto = Some(false);
                } else {
                    vivo.incompleto = Some(true);
                    falha_motivo = Some(if let Some(m) = profit::falha(&vivo.dir) {
                        m
                    } else if status.success() {
                        "captura encerrou sem fim_coleta; nada exibido como \
                         atual"
                            .to_string()
                    } else {
                        format!("captura ao vivo encerrou com falha (código {}); \
                                 leitura parada, nada exibido como atual",
                                status.code().unwrap_or(-1))
                    });
                }
            }
        }
    }
    if let Some(m) = falha_motivo {
        st.bloqueios.push(m);
        st.vivo.as_mut().unwrap().ciclo = "falha".to_string();
    } else if let Some(c) = novo_ciclo {
        st.vivo.as_mut().unwrap().ciclo = c;
    }
    let terminal_now = st
        .vivo
        .as_ref()
        .map(|v| matches!(v.ciclo.as_str(), "encerrado" | "falha" | "interrompido"))
        .unwrap_or(false);
    if terminal_now {
        // última leitura + fila pendente (inclusive pausado) antes de
        // considerar o painel final; o ciclo terminal persiste.
        vivo_ler_fita(st);
        let mut n = 0;
        while n < 200_000 {
            let ha_fila = st
                .sessao
                .as_ref()
                .map(|s| st.pos < s.fita.len())
                .unwrap_or(false);
            if !ha_fila {
                break;
            }
            processar_proxima(st);
            n += 1;
        }
        return;
    }
    let vivo = st.vivo.as_mut().unwrap();
    vivo.ciclo = if vivo.parado {
        "interrompido".to_string()
    } else if st.pausado {
        "pausado".to_string()
    } else if st.pos == 0 && vivo.linha == 0 {
        "aguardando".to_string()
    } else {
        "ativo".to_string()
    };
    if vivo.parado {
        return;
    }
    vivo_ler_fita(st);
}

/// Leitura incremental da fita com cursor único (parte 2 do tail):
/// bytes novos, inválidas/truncamento sinalizados e alimentação da
/// sessão. Separada para o dreno final do terminal usar a mesma rotina.
fn vivo_ler_fita(st: &mut EstadoFeed) {
    // r34: a captura de outro ativo grava `ativo.json` antes da fita; sem
    // ele não se lê nada (o passo de preço decide o que é válido).
    if st.vivo.as_ref().is_some_and(|v| v.ativo_pendente) {
        let dir = st.vivo.as_ref().map(|v| v.dir.clone()).unwrap_or_default();
        let arq = std::path::Path::new(&dir).join("ativo.json");
        let Some(j) = std::fs::read_to_string(&arq).ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
            // a captura saiu sem gravar o ativo (símbolo inexistente,
            // rede): motivo visível, nada exibido como atual
            let saiu = st.vivo.as_mut()
                .and_then(|v| v.child.as_mut())
                .is_some_and(|c| matches!(c.try_wait(), Ok(Some(_))));
            if saiu {
                let msg = profit::falha(&dir).unwrap_or_else(|| {
                    "a captura ao vivo terminou sem gravar o ativo \
                     (símbolo inexistente ou sem rede); veja a saída do \
                     capturador".to_string()
                });
                if !st.bloqueios.contains(&msg) {
                    st.bloqueios.push(msg);
                }
                if let Some(v) = st.vivo.as_mut() {
                    v.ciclo = "falha".into();
                    v.ativo_pendente = false;
                    v.parado = true;
                }
            }
            return;
        };
        match Ativo::da_meta(&j) {
            Ok(a) => {
                st.ativo = a;
                st.preco_ref = None;
                aplicar_ativo(st);
                let tick = st.ativo.tick_micros;
                if let Some(v) = st.vivo.as_mut() {
                    v.acc = AcumuladorNegocios::com_tick(tick);
                    v.ativo_pendente = false;
                }
            }
            Err(e) => {
                let msg = format!("ativo da captura ao vivo: {e}");
                if !st.bloqueios.contains(&msg) {
                    st.bloqueios.push(msg);
                }
                return;
            }
        }
    }
    // 2) bytes novos: cursor = EOF da leitura anterior; truncamento relê
    // do zero (segmento novo não se mistura com o anterior).
    let (dir, remn, linha0, byte0) = {
        let v = st.vivo.as_ref().unwrap();
        (v.dir.clone(), v.remn.clone(), v.linha, v.byte)
    };
    use std::io::{Read, Seek, SeekFrom};
    let arq = std::path::Path::new(&dir).join("fita-raw.jsonl");
    let lido = std::fs::File::open(&arq).and_then(|mut f| {
        let tam = f.metadata().map(|m| m.len()).unwrap_or(0);
        let truncado = tam < byte0;
        let start = if truncado { 0 } else { byte0 };
        f.seek(SeekFrom::Start(start))?;
        let mut t = String::new();
        f.read_to_string(&mut t)?;
        let fim = f.seek(SeekFrom::Current(0))?;
        Ok((t, tam, fim, truncado))
    });
    let (texto, tam, fim, truncado) = match lido {
        Ok(x) => x,
        Err(_) => {
            // arquivo indisponível nesta leitura: sinalizado, nunca silencioso
            if let Some(v) = st.vivo.as_mut() {
                v.falta = true;
            }
            return;
        }
    };
    if let Some(v) = st.vivo.as_mut() {
        v.falta = false;
    }
    let (pend, resto, invalidas, _trunc_int, exemplos) =
        vivo_consome(byte0, &remn, &texto, tam, linha0);
    // primeira ocorrência de cada evento (sinalização, não repetição)
    let inv_primeira = invalidas > 0 && st.vivo.as_ref()
        .map(|v| v.invalidas_exemplo.is_empty()).unwrap_or(false);
    let trunc_primeiro = truncado && st.vivo.as_ref()
        .map(|v| v.truncos_exemplo.is_empty()).unwrap_or(false);
    {
        let v = st.vivo.as_mut().unwrap();
        v.remn = resto;
        v.byte = fim; // o que já foi lido não se lê de novo
        v.invalidas += invalidas;
        for x in exemplos {
            if v.invalidas_exemplo.len() < 5 {
                v.invalidas_exemplo.push(x);
            }
        }
        if truncado {
            v.truncamentos += 1;
            if v.truncos_exemplo.is_empty() {
                v.truncos_exemplo.push(format!("cursor {byte0} > fim {tam}"));
            }
        }
        if invalidas > 0 || truncado {
            v.suspeito = true;
        }
        v.linha = linha0 + pend.len() + invalidas;
    }
    if inv_primeira {
        let amostra = st.vivo.as_ref().unwrap()
            .invalidas_exemplo.first().cloned().unwrap_or_default();
        st.bloqueios.push(format!(
            "{} linha(s) corrompida(s) na fita descartada(s); estado não é \
             íntegro sem prova (amostra: {amostra})",
            invalidas));
    }
    if trunc_primeiro {
        st.bloqueios.push(
            "fita truncada sob o cursor: segmento anterior perdido; leitura \
             reiniciada do zero; estado não é íntegro sem prova".into());
        reiniciar_sessao_viva(st);
    }
    for (n, v) in pend {
        vivo_alimentar(st, v, n);
    }
    // Silêncio: informativo via estado_json (aviso_ao_vivo); o estado/idade
    // do motor já mostra livro inválido ou desatualizado como tal.
}

/// Consome bytes novos da fita com cursor ÚNICO (offset do primeiro byte
/// não consumido). Devolve linhas válidas numeradas, a sobra incompleta,
/// o novo offset (byte0 + remn + texto − sobra, para nunca repetir
/// fragmento nem perder linha), as linhas JSON inválidas e se o arquivo
/// truncou sob o cursor (truncamento reinicia o cursor e é contado).
fn vivo_consome(byte0: u64, remn: &str, texto: &str, tam: u64, linha0: usize)
    -> (Vec<(usize, Value)>, String, usize, bool, Vec<String>)
{
    let truncado = tam < byte0;
    let mut combined = if truncado { String::new() } else { remn.to_string() };
    combined.push_str(texto);
    let mut partes = combined.split('\n');
    // última parcela sem \n fica para a próxima leitura
    let resto = partes.next_back().unwrap_or("").to_string();
    let mut pend: Vec<(usize, Value)> = Vec::new();
    let mut linha = linha0;
    let mut invalidas = 0;
    let mut exemplos: Vec<String> = Vec::new();
    for lin in partes {
        if lin.trim().is_empty() {
            continue;
        }
        linha += 1;
        if let Ok(v) = serde_json::from_str::<Value>(lin) {
            pend.push((linha, v));
        } else {
            invalidas += 1; // inválida é contada e sinalizada, nunca silenciosa
            if exemplos.len() < 3 {
                exemplos.push(lin.chars().take(60).collect());
            }
        }
    }
    (pend, resto, invalidas, truncado, exemplos)
}

/// A captura terminou com fim_coleta? Sem ele, a fita é INCOMPLETA
/// (parada manual ou falha): sinalizado, nunca parecido com coleta completa.
fn captura_completa(dir: &str) -> bool {
    // fim efetivo: metadados (captura.json) COM instante real E a última
    // linha da fita (fim_coleta) com o MESMO instante — chave nula ou
    // divergente não é fim confirmado.
    let raiz = std::path::Path::new(dir);
    let meta_ms = std::fs::read_to_string(raiz.join("captura.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|m| {
            m.get("fim_coleta_ms")
                .and_then(|x| x.as_i64())
                .or_else(|| m.get("fim_coleta").and_then(|x| x.as_i64()))
        });
    let meta = meta_ms.is_some();
    let fita = std::fs::read_to_string(raiz.join("fita-raw.jsonl"))
        .ok()
        .map(|t| {
            t.lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .map(|l| {
                    serde_json::from_str::<Value>(l).ok().map(|v| {
                        v.get("tipo").and_then(|t| t.as_str()) == Some("fim_coleta")
                            && hora_linha(&v) == meta_ms
                    }).unwrap_or(false)
                })
                .unwrap_or(false)
        })
        .unwrap_or(false);
    meta && fita
}

/// Inicia a captura pública (processo filho, sem credencial) e passa a
/// ler a fita gravada por ela. `--ao-vivo` é explícito: sem a flag, a
/// mesa segue somente replay.
fn raiz_projeto() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent().and_then(|p| p.parent()).map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

fn vivo_iniciar(st: &mut EstadoFeed, pasta: Option<&str>, duracao_s: f64, simbolo: &str)
    -> Result<(), String> {
    if st.vivo.is_some() {
        return Ok(());
    }
    // r34: símbolo validado aqui também (vai como argumento do processo)
    let simbolo = simbolo_valido(simbolo)?;
    let raiz = raiz_projeto();
    // WIN/WDO vêm da ProfitDLL (agressor oficial pelo tipo do negócio);
    // WR_B3_FONTE=mt5 volta ao gravador do MT5 (r35). O resto, da Binance.
    let b3 = wt_core::fita_b3::ativo_b3_conhecido(&simbolo).is_some();
    let pasta: String = match pasta {
        Some(p) => p.to_string(),
        None => raiz.join("data").join(if b3 { "b3" } else { "binance" })
            .join(format!("ao-vivo-{}", wall_ms()))
            .to_string_lossy().into_owned(),
    };
    let mt5 = std::env::var("WR_B3_FONTE").is_ok_and(|v| v.eq_ignore_ascii_case("mt5"));
    let comando = if b3 && !mt5 {
        match profit::comando(&raiz, &simbolo, &pasta) {
            Ok(mut c) => {
                // 0 = sem limite: grava até parar
                c.arg("--segundos").arg(format!("{}", duracao_s.max(0.0) as u64));
                c
            }
            Err(msg) => {
                st.bloqueios.push(msg.clone());
                return Err(msg);
            }
        }
    } else if b3 {
        let exe = std::env::current_exe().ok()
            .and_then(|e| e.parent().map(|d| d.join(format!("wt_gravar_b3{}",
                                                            std::env::consts::EXE_SUFFIX))))
            .filter(|p| p.exists());
        let Some(exe) = exe else {
            let msg = "gravador da B3 não encontrado ao lado da mesa; compile com \
                       cargo build -p wt-core --bin wt_gravar_b3".to_string();
            st.bloqueios.push(msg.clone());
            return Err(msg);
        };
        let mut c = std::process::Command::new(exe);
        c.arg("--simbolo").arg(&simbolo)
            .arg("--saida").arg(&pasta)
            .arg("--segundos").arg(format!("{}", duracao_s.max(1.0) as u64));
        c
    } else {
        let script = raiz.join("scripts").join("binance_livro_capture.py");
        let mut c = std::process::Command::new("python");
        c.arg(script)
            .arg("--outdir").arg(&pasta)
            .arg("--seconds").arg(format!("{duracao_s}"))
            .arg("--simbolo").arg(&simbolo);
        c
    };
    let mut comando = comando;
    let child = match comando.spawn()
    {
        Ok(c) => c,
        Err(e) => {
            // falha de partida visível mesmo sem sessão (portão com motivo)
            st.bloqueios.push(format!(
                "falha ao iniciar captura ao vivo: {e}; nada será exibido \
                 como atual"));
            return Err(format!("falha ao iniciar captura ao vivo: {e}"));
        }
    };
    st.velocidade_pct = 100; // ao vivo: tempo real (1×)
    let mut v = vivo_novo(pasta.clone(), Some(child));
    // r34: a fita só é lida depois do `ativo.json` da captura
    v.ativo_pendente = true;
    st.vivo = Some(v);
    Ok(())
}

/// r34: símbolo de mercado à vista da Binance: letras e números, até 20,
/// em maiúsculas (ex.: BTCUSDT, ETHUSDT, SOLUSDT).
fn simbolo_valido(s: &str) -> Result<String, String> {
    let s = s.trim().to_ascii_uppercase();
    if s.is_empty() || s.len() > 20 || !s.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("símbolo inválido: {s:?} (use letras e números, ex.: ETHUSDT)"));
    }
    Ok(s)
}

/// Sessão viva zero: bloqueios, acúmulo e ciclo não atravessam a troca.
fn vivo_novo(dir: String, child: Option<std::process::Child>) -> VivoEstado {
    VivoEstado {
        dir,
        remn: String::new(),
        byte: 0,
        acc: AcumuladorNegocios::novo(),
        linha: 0,
        child,
        inicio_ms: wall_ms(),
        ciclo: "aguardando".to_string(),
        parado: false,
        suspeito: false,
        invalidas: 0,
        invalidas_exemplo: Vec::new(),
        truncamentos: 0,
        truncos_exemplo: Vec::new(),
        falta: false,
        incompleto: None,
        obs_pos: 0,
        obs_ms: 0,
        obs_ciclo: String::new(),
        ativo_pendente: false,
    }
}

// ---- comandos Tauri ---------------------------------------------------------

/// Carrega a sessão no estado (comando e auto-load do `--carregar`).
/// Falha na carga (arquivo ilegível, pasta errada) LIMPA o estado: a mesa
/// nunca continua exibindo cotações de uma sessão antiga.
fn limpar_estado(st: &mut EstadoFeed) {
    // sessão nova: identidade avança (a UI reinicia recorte/seleção)
    st.carga_seq += 1;
    st.sessao = None;
    st.dom_centro.soltar();
    st.replay = ReplaySessao::novo(usize::MAX, PROFUNDIDADE_MESA);
    let regras = st.metricas.alertas.regras(); // regras valem entre sessões
    st.metricas = Metricas::novo(1000);
    st.metricas.alertas.definir_regras(regras);
    st.pos = 0;
    st.negocios_vistos = 0;
    st.tempo_replay_ms = 0;
    st.instante_ms = None;
    st.base_evento_ms = None;
    st.pausado = false;
    st.passo_pendente = false;
    st.terminou = false;
    st.ultimo_tick = Instant::now();
    st.last_prof_ms = None;
    st.last_neg_ms = None;
    st.last_evt_ms = None;
    st.ultimo_uid = None;
    // sessão nova: bloqueios antigos não atravessam a troca
    st.bloqueios = Vec::new();
    // r33: ordens simuladas não atravessam sessão nem volta no tempo
    aplicar_ativo(st);
}

/// r34: livro, leitura de agressão, mapa de calor e ordens simuladas com o
/// ativo da sessão (`st.ativo`, `st.preco_ref`). Chamar com a sessão vazia
/// (início, volta no tempo, troca de sessão).
fn aplicar_ativo(st: &mut EstadoFeed) {
    let a = st.ativo.clone();
    // quantidades do filtro são da base do ativo anterior: voltam ao padrão
    if st.fita_filtro.qtd_min_sats > 0 || st.fita_filtro.realce_sats > 0 {
        st.fita_filtro = FiltroFita { lado: st.fita_filtro.lado.clone(), ..FiltroFita::default() };
    }
    st.replay = ReplaySessao::novo(usize::MAX, PROFUNDIDADE_MESA).com_ativo(a.clone());
    st.metricas.agressao = a.leitura("mesa", st.preco_ref.unwrap_or(0));
    st.metricas.calor = calor::HistoricoCalor::com_tick(a.tick_micros);
    st.ordens.trocar_ativo(&a, st.preco_ref);
    // r61: ordens recomeçaram: o modo autônomo desliga
    st.agente.ordens_zeradas();
    st.agente.ativo_da_sessao(&a.simbolo, st.ordens.limites.max_ordem_sats);
    // r47: o tamanho em passos fica; as velas recomeçam no passo do ativo
    let mut r = st.range.borrow_mut();
    if let Some(passos) = r.as_ref().map(|x| x.passos) {
        *r = wt_core::grafico_range::VelasRange::novo(passos, a.tick_micros).ok();
    }
    drop(r);
    // parte 2: o Renko também recomeça no passo do ativo novo
    let mut k = st.renko.borrow_mut();
    if let Some(n) = k.as_ref().map(|x| x.n) {
        *k = wt_core::grafico_renko::Renko::novo(n, a.tick_micros).ok();
    }
}

/// Zera a sessão viva mantendo o leitor (truncamento): a fita é relida do
/// zero e nenhum segmento antigo se mistura com o novo.
fn reiniciar_sessao_viva(st: &mut EstadoFeed) {
    // reinício por truncamento: sessão NOVA, identidade avança
    st.carga_seq += 1;
    st.sessao = None;
    st.dom_centro.soltar();
    st.replay = ReplaySessao::novo(usize::MAX, PROFUNDIDADE_MESA);
    let regras = st.metricas.alertas.regras(); // regras valem entre sessões
    st.metricas = Metricas::novo(1000);
    st.metricas.alertas.definir_regras(regras);
    st.preco_ref = None; // a referência volta com o primeiro negócio relido
    st.pos = 0;
    st.negocios_vistos = 0;
    st.tempo_replay_ms = 0;
    st.instante_ms = None;
    st.base_evento_ms = None;
    st.terminou = false;
    st.last_prof_ms = None;
    st.last_neg_ms = None;
    st.last_evt_ms = None;
    st.ultimo_uid = None;
    aplicar_ativo(st);
    let tick = st.ativo.tick_micros;
    if let Some(v) = st.vivo.as_mut() {
        v.acc = AcumuladorNegocios::com_tick(tick);
        v.obs_pos = 0;
        v.obs_ms = 0;
    }
}

fn carregar_no_estado(st: &mut EstadoFeed, pasta: &str) -> Result<(), String> {
    // carregar replay derruba a leitura viva parada: modos isolados nos
    // dois sentidos (a fita ao vivo continua preservada no disco)
    st.vivo = None;
    let (sessao, bloqueios) = match carregar_sessao(pasta) {
        Ok(x) => x,
        Err(e) => {
            st.ativo = Ativo::btcusdt();
            st.preco_ref = None;
            limpar_estado(st);
            st.bloqueios = vec![format!("falha na troca de sessão: {e}")];
            return Ok(());
        }
    };
    st.ativo = sessao.ativo.clone();
    st.preco_ref = sessao.negocios.iter().find(|n| n.conta).map(|n| n.preco_micros);
    limpar_estado(st);
    st.bloqueios = bloqueios;
    if st.bloqueios.is_empty() {
        st.sessao = Some(sessao);
        st.dom_centro.soltar();
        st.pausado = false;
    }
    // bloqueada: sessao continua None (limpar_estado) -> nada de cotação.
    Ok(())
}

/// Caminho do botão “carregar sessão” (e do gancho CLI): recusa com ao
/// vivo ativo; após parar, o replay carrega SEM manter o vivo.
fn cmd_carregar(st: &mut EstadoFeed, pasta: &str) -> Result<(), String> {
    if let Some(v) = st.vivo.as_ref() {
        if !v.parado
            && !matches!(v.ciclo.as_str(),
                "encerrado" | "falha" | "interrompido")
        {
            return Err("leitura ao vivo ativa: replay não sobrescreve a \
                        leitura pública (pare o ao vivo para carregar replay)"
                .into());
        }
    }
    carregar_no_estado(st, pasta)
}

#[tauri::command]
fn mesa_carregar(estado: State<'_, Arc<Mutex<EstadoFeed>>>, pasta: String) -> Result<Value, String> {
    let mut st = estado.lock().unwrap();
    cmd_carregar(&mut st, &pasta)?;
    Ok(estado_json(&st))
}

/// Períodos aceitos para candles, volume/saldo e footprint (ms).
macro_rules! PERIODOS_MS {
    () => {
        1000 | 5000 | 15000 | 60000 | 300000
    };
}

fn validar_periodo(periodo: i64) -> Result<i64, String> {
    if matches!(periodo, PERIODOS_MS!()) {
        Ok(periodo)
    } else {
        Err(format!("período inválido: {periodo} (1 s, 5 s, 15 s, 1 min ou 5 min)"))
    }
}

/// Mesma rotina de alteração de período usada pelo seletor da UI:
/// validação + atribuição num único ponto (botões, seletor e CLI não
/// divergem).
fn set_periodo_ui(st: &mut EstadoFeed, periodo: i64) -> Result<(), String> {
    let periodo = validar_periodo(periodo)?;
    st.periodo_ui = periodo;
    Ok(())
}

#[tauri::command]
fn mesa_set_periodo(estado: State<'_, Arc<Mutex<EstadoFeed>>>, periodo: i64) -> Result<Value, String> {
    let mut st = estado.lock().unwrap();
    set_periodo_ui(&mut st, periodo)?;
    Ok(estado_json(&st))
}

/// Super DOM no instante exibido: livro atual, repouso guardado há
/// `dom::DELTA_MS` (último estado com recepção até lá) e negócios/marcas
/// já processados.
fn dom_estado(st: &EstadoFeed) -> Value {
    let negocios: &[LinhaNegocio] = match &st.sessao {
        Some(s) => &s.negocios[..st.negocios_vistos.min(s.negocios.len())],
        None => &[],
    };
    let antes = st.instante_ms.and_then(|agora| {
        let alvo = agora - dom::DELTA_MS;
        st.metricas
            .repouso
            .range(..=alvo.div_euclid(1000))
            .rev()
            .find(|(_, r)| r.as_of_ms.is_some_and(|h| h <= alvo))
            .map(|(_, r)| dom::RepousoAntes { por_preco: &r.por_preco, as_of_ms: r.as_of_ms })
    });
    let marcas = match st.instante_ms {
        Some(a) => st.metricas.agressao.marcas_json(a - dom::JANELA_MS, a, 2_000),
        None => json!([]),
    };
    let vwap = if st.metricas.vwap_den > 0 {
        i64::try_from(st.metricas.vwap_num / st.metricas.vwap_den).ok()
    } else {
        None
    };
    let natural = dom::centro_natural(&st.replay.livro, negocios);
    let centro = st.dom_centro.escolher(natural, st.instante_ms);
    let mut v = dom::dom_json(&dom::EntradaDom {
        livro: &st.replay.livro,
        negocios,
        agora_ms: st.instante_ms,
        repouso_antes: antes,
        marcas: &marcas,
        vwap_micros: vwap,
        passo_ticks: st.dom_passo,
        tick: st.ativo.tick_micros,
        centro_micros: centro,
    });
    // r60: o preço atual pode ter saído da escada parada
    let fora = match (natural, v["topo_micros"].as_i64(), v["fundo_micros"].as_i64(), v["passo_micros"].as_i64()) {
        (Some(n), Some(t), Some(f), Some(w)) => {
            if n >= t + w { "acima" } else if n < f { "abaixo" } else { "dentro" }
        }
        _ => "dentro",
    };
    v["centralizar"] = json!({
        "modo": st.dom_centro.modo.nome(),
        "segundos": st.dom_centro.modo.segundos(),
        "natural_micros": natural,
        "preco_atual": fora,
    });
    v
}

#[tauri::command]
fn mesa_set_alertas(estado: State<'_, Arc<Mutex<EstadoFeed>>>, regras: RegrasAlerta) -> Result<Value, String> {
    if !(0..=600_000).contains(&regras.intervalo_ms) {
        return Err(format!("intervalo inválido: {} ms (0 a 600000)", regras.intervalo_ms));
    }
    let mut st = estado.lock().unwrap();
    st.metricas.alertas.definir_regras(regras);
    Ok(estado_json(&st))
}

/// r28: estratégia de fluxo testada na gravação carregada, pelo mesmo
/// caminho governado do backtest (corretora simulada; nada sai da máquina).
/// Só numa gravação fechada: no ao vivo a fita ainda não terminou.
fn backtest_sessao(st: &EstadoFeed) -> Result<(Arc<Fita>, Value), String> {
    if st.vivo.is_some() {
        return Err("o backtest roda numa gravação carregada; no ao vivo, carregue a gravação depois do fim da captura".into());
    }
    let s = st.sessao.as_ref().ok_or("sem sessão carregada")?;
    Ok((s.fita.clone(), s.meta.clone()))
}

#[tauri::command]
fn mesa_backtest(estado: State<'_, Arc<Mutex<EstadoFeed>>>, params: ParamsBacktest) -> Value {
    let dados = backtest_sessao(&estado.lock().unwrap());
    let r = dados.and_then(|(fita, meta)| {
        // em outra thread: o backtest monta o próprio executor e não pode
        // segurar a trava da mesa nem a thread da tela
        std::thread::spawn(move || backtest_fita(&*fita, &meta, None, &params))
            .join()
            .unwrap_or_else(|_| Err("backtest interrompido".into()))
    });
    match r {
        Ok(v) => v,
        Err(e) => json!({ "estado": "erro", "erro": e }),
    }
}

#[tauri::command]
fn mesa_set_calor(estado: State<'_, Arc<Mutex<EstadoFeed>>>, ligado: bool) -> Value {
    let mut st = estado.lock().unwrap();
    st.calor_on = ligado;
    estado_json(&st)
}

fn set_fita_filtro(st: &mut EstadoFeed, qtd_min_sats: u64, lado: &str, realce_sats: u64) -> Result<(), String> {
    set_fita_filtro_r59(st, qtd_min_sats, lado, realce_sats, "maior_igual", 0)
}

fn set_fita_filtro_r59(st: &mut EstadoFeed, qtd_min_sats: u64, lado: &str, realce_sats: u64,
                       regra: &str, janela_ms: i64) -> Result<(), String> {
    if !matches!(lado, "todos" | "buy" | "sell" | "unknown") {
        return Err(format!("lado inválido: {lado}"));
    }
    let regra = wt_core::fita_abas::RegraLote::de(regra).ok_or_else(|| format!("regra de lote inválida: {regra}"))?;
    if !(0..=86_400_000).contains(&janela_ms) {
        return Err("período inválido".into());
    }
    st.fita_filtro = FiltroFita { qtd_min_sats, lado: lado.to_string(), realce_sats, regra, janela_ms };
    Ok(())
}

/// r59: uma aba da fita (Ordem Original, Compradores, Vendedores, Saldo,
/// Evolução) com o que a mesa já processou. Só leitura.
fn fita_abas_json(st: &EstadoFeed, aba: &str, filtro: &Value, max: usize, passo_ms: i64) -> Result<Value, String> {
    let sessao = st.sessao.as_ref().ok_or("nenhuma sessão aberta")?;
    let f = wt_core::fita_abas::FiltroAbas::de_json(filtro)?;
    let negs = &sessao.negocios[..st.negocios_vistos.min(sessao.negocios.len())];
    let faixas = wt_core::fita_abas::Faixas::padrao(&st.ativo.mercado, &st.ativo.cotacao);
    let agora = st.instante_ms.or_else(|| negs.last().map(|n| n.recep_ms)).unwrap_or(0);
    wt_core::fita_abas::aba_json(negs, aba, &f, agora, &faixas, max, passo_ms)
}

#[tauri::command]
fn mesa_fita_abas(estado: State<'_, Arc<Mutex<EstadoFeed>>>, aba: String, filtro: Value,
                  max: Option<usize>, passo: Option<i64>) -> Result<Value, String> {
    let st = estado.lock().unwrap();
    fita_abas_json(&st, &aba, &filtro, max.unwrap_or(300), passo.unwrap_or(60_000))
}

/// r47: liga (passos > 0) ou desliga (0) os candles de range.
/// parte 2: liga (N ≥ 1; 1 vira 2) ou desliga (0) o Renko "NR"; refeito
/// desde o início da sessão com a fita já processada.
fn set_renko(st: &mut EstadoFeed, n: i64) -> Result<(), String> {
    let novo = if n == 0 { None } else { Some(wt_core::grafico_renko::Renko::novo(n, st.ativo.tick_micros)?) };
    *st.renko.borrow_mut() = novo;
    Ok(())
}

fn set_range(st: &mut EstadoFeed, passos: i64) -> Result<(), String> {
    let novo = if passos == 0 {
        None
    } else {
        Some(wt_core::grafico_range::VelasRange::novo(passos, st.ativo.tick_micros)?)
    };
    *st.range.borrow_mut() = novo;
    Ok(())
}

/// r57: tamanho máximo do retrato da tela para o agente.
const TELA_AGENTE_MAX: usize = 512 * 1024;

/// r57: grava `<sessão>/agente-mesa.json` com o que está na tela do
/// operador (desenhos, níveis, pivot, coloração, alertas de preço, opções do
/// fluxo), para o servidor MCP ler com `desk.snapshot`. Só a mesa grava; o
/// agente só lê. Troca atômica (arquivo temporário e rename).
fn publicar_tela(st: &EstadoFeed, dados: &Value) -> Result<std::path::PathBuf, String> {
    let sessao = st.sessao.as_ref().ok_or("nenhuma sessão carregada")?;
    if !dados.is_object() {
        return Err("retrato da tela inválido".into());
    }
    let mut v = dados.clone();
    v["escrito_por"] = json!("wt-mesa: tela do operador (só leitura para o agente)");
    v["sessao_simbolo"] = json!(sessao.simbolo);
    v["gravado_em_ms"] = json!(wall_ms());
    let texto = v.to_string();
    if texto.len() > TELA_AGENTE_MAX {
        return Err(format!("retrato da tela passa de {} KB", TELA_AGENTE_MAX / 1024));
    }
    let pasta = std::path::Path::new(&sessao.pasta);
    let tmp = pasta.join("agente-mesa.json.tmp");
    let dest = pasta.join("agente-mesa.json");
    std::fs::write(&tmp, texto).map_err(|e| format!("não gravou o retrato: {e}"))?;
    std::fs::rename(&tmp, &dest).map_err(|e| format!("não gravou o retrato: {e}"))?;
    Ok(dest)
}

#[tauri::command]
fn mesa_publicar_tela(estado: State<'_, Arc<Mutex<EstadoFeed>>>, dados: Value) -> Result<(), String> {
    let st = estado.lock().unwrap();
    publicar_tela(&st, &dados).map(|_| ())
}

/// r58: cotações públicas de 24 h da Binance para o monitor (sem conta).
#[tauri::command]
async fn mesa_cotacoes(simbolos: Vec<String>) -> Result<Value, String> {
    let (c, avisos) = wt_core::cotacoes::buscar_binance(wt_core::cotacoes::BINANCE_API, &simbolos).await?;
    Ok(wt_core::cotacoes::resposta_json(&c, &avisos))
}

#[tauri::command]
fn mesa_set_fluxo(estado: State<'_, Arc<Mutex<EstadoFeed>>>, tipo: String, acumulo: String,
                  media: String, periodos: i64) -> Result<Value, String> {
    let mut st = estado.lock().unwrap();
    st.fluxo_op = fluxo_opcoes(&tipo, &acumulo, &media, periodos)?;
    Ok(estado_json(&st))
}

#[tauri::command]
fn mesa_set_renko(estado: State<'_, Arc<Mutex<EstadoFeed>>>, n: i64) -> Result<Value, String> {
    let mut st = estado.lock().unwrap();
    set_renko(&mut st, n)?;
    Ok(estado_json(&st))
}

#[tauri::command]
fn mesa_set_range(estado: State<'_, Arc<Mutex<EstadoFeed>>>, passos: i64) -> Result<Value, String> {
    let mut st = estado.lock().unwrap();
    set_range(&mut st, passos)?;
    Ok(estado_json(&st))
}

/// r49: arquivos CSV do que a mesa já processou (negócios, velas do
/// período na tela e volume por preço). Só leitura do estado.
fn exportar_csv(st: &EstadoFeed, agora_ms: i64) -> Result<Value, String> {
    let sessao = st.sessao.as_ref().ok_or("nenhuma sessão carregada")?;
    let negs = &sessao.negocios[..st.negocios_vistos.min(sessao.negocios.len())];
    if negs.is_empty() {
        return Err("nada processado ainda para exportar".into());
    }
    let hora = |ms: i64| utc_hms_millis(ms);
    let periodo = st.periodo_ui;
    let velas: Vec<exportar::VelaCsv> = st.metricas.candles_periodo(periodo).into_iter()
        .map(|(b, c)| exportar::VelaCsv {
            ini_ms: b * periodo, o: c.o, h: c.h, l: c.l, c: c.c, vol_sats: c.vol_sats,
            compra_sats: c.vol_buy_sats, venda_sats: c.vol_sell_sats, n: c.n,
        })
        .collect();
    let vp: std::collections::BTreeMap<i64, (u64, u64, u64)> = st.metricas.vol_preco.iter()
        .map(|(k, v)| (k * 10_000, *v))
        .collect();
    let arquivos = [
        ("negocios.csv", exportar::csv_negocios(negs, &hora)),
        ("velas.csv", exportar::csv_velas(&velas, periodo, &hora)),
        ("volume_preco.csv", exportar::csv_volume_preco(&vp)),
    ];
    let carimbo = exportar::nome_pasta(agora_ms, &hora);
    let destino = exportar::gravar(std::path::Path::new(&sessao.pasta), &carimbo, &arquivos)?;
    Ok(json!({
        "pasta": destino.display().to_string(),
        "arquivos": arquivos.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        "negocios": negs.len(),
        "velas": velas.len(),
        "periodo_ms": periodo,
        "niveis_preco": vp.len(),
        "ate_utc": negs.last().map(|n| utc_hms_millis(n.recep_ms)),
    }))
}

#[tauri::command]
fn mesa_exportar(estado: State<'_, Arc<Mutex<EstadoFeed>>>) -> Result<Value, String> {
    let st = estado.lock().unwrap();
    exportar_csv(&st, wall_ms())
}

#[derive(serde::Deserialize)]
struct ArgsFiltroFita {
    qtd_min_sats: u64,
    lado: String,
    realce_sats: u64,
    #[serde(default)]
    regra: Option<String>,
    #[serde(default)]
    janela_ms: Option<i64>,
}

#[tauri::command]
fn mesa_set_fita_filtro(
    estado: State<'_, Arc<Mutex<EstadoFeed>>>,
    filtro: ArgsFiltroFita,
) -> Result<Value, String> {
    let mut st = estado.lock().unwrap();
    set_fita_filtro_r59(&mut st, filtro.qtd_min_sats, &filtro.lado, filtro.realce_sats,
                        filtro.regra.as_deref().unwrap_or("maior_igual"), filtro.janela_ms.unwrap_or(0))?;
    Ok(estado_json(&st))
}

/// r60: modo de centralização do Super DOM e ações de centralizar/rolar.
fn set_dom_centro(st: &mut EstadoFeed, modo: Option<&str>, segundos: Option<i64>, acao: Option<&str>, linhas: i64) -> Result<(), String> {
    if let Some(m) = modo {
        st.dom_centro.definir(dom::ModoCentro::de(m, segundos.unwrap_or(5))?);
    }
    match acao {
        None => Ok(()),
        Some("centralizar") => {
            st.dom_centro.soltar();
            Ok(())
        }
        Some("rolar") => st.dom_centro.rolar(linhas, st.dom_passo * st.ativo.tick_micros.max(1)),
        Some(a) => Err(format!("ação inválida: {a} (centralizar ou rolar)")),
    }
}

#[tauri::command]
fn mesa_dom_centro(
    estado: State<'_, Arc<Mutex<EstadoFeed>>>,
    modo: Option<String>,
    segundos: Option<i64>,
    acao: Option<String>,
    linhas: Option<i64>,
) -> Result<Value, String> {
    let mut st = estado.lock().unwrap();
    set_dom_centro(&mut st, modo.as_deref(), segundos, acao.as_deref(), linhas.unwrap_or(0))?;
    Ok(estado_json(&st))
}

#[tauri::command]
fn mesa_set_dom_passo(estado: State<'_, Arc<Mutex<EstadoFeed>>>, passo: i64) -> Result<Value, String> {
    let mut st = estado.lock().unwrap();
    st.dom_passo = dom::validar_passo(passo)?;
    Ok(estado_json(&st))
}

/// Drill-down por nível (r15): clique num preço da grade de repouso pede a
/// série daquele nível nas velas já processadas + quantidade atual.
#[tauri::command]
fn repouso_nivel(estado: State<'_, Arc<Mutex<EstadoFeed>>>, preco_micros: i64) -> Value {
    let st = estado.lock().unwrap();
    if st.sessao.is_none() {
        return json!({ "erro": "sem sessão carregada" });
    }
    repouso_nivel_json(&st.metricas, &st.replay.livro, preco_micros)
}

#[tauri::command]
fn mesa_estado(estado: State<'_, Arc<Mutex<EstadoFeed>>>,
               recorte: Option<Vec<i64>>) -> Value {
    let st = estado.lock().unwrap();
    // recorte do footprint pedido pela UI (visão footprint + zoom/arrasto
    // explícito): [t0, t1] em ms; inválido é ignorado (janela padrão)
    let r = recorte.and_then(|v| {
        if v.len() == 2 && v[0] < v[1] { Some((v[0], v[1])) } else { None }
    });
    estado_json_com(&st, r)
}

fn cmd_pausar(st: &mut EstadoFeed) {
    st.pausado = true;
    st.passo_pendente = false;
}

fn cmd_retomar(st: &mut EstadoFeed) {
    st.pausado = false;
    st.passo_pendente = false;
    st.ultimo_tick = Instant::now(); // retomada não pula relógio
}

fn cmd_passo(st: &mut EstadoFeed) -> Result<(), String> {
    if st.terminou || st.sessao.is_none() {
        return Err("sem sessão ou fim da gravação".into());
    }
    st.passo_pendente = true;
    st.pausado = false; // a thread processa UM evento e volta a pausar
    Ok(())
}

/// Primeiro horário de recepção da fita (início da linha do tempo do replay).
fn inicio_sessao_ms(s: &SessaoCarregada) -> Option<i64> {
    (0..s.fita.len()).find_map(|i| s.fita.hora(i))
}

/// r32: replay — ir para um instante da sessão gravada (hora local de
/// recepção). Para trás, refaz a sessão do começo com as mesmas regras; para
/// frente, processa as linhas até o alvo de uma vez. Nos dois casos só entra
/// o que tem hora até o alvo (nada do futuro) e a mesa fica pausada ali.
/// Período, agrupamento do DOM, mapa de calor, velocidade e regras de alerta
/// ficam como estavam.
fn cmd_ir_para(st: &mut EstadoFeed, alvo_ms: i64) -> Result<i64, String> {
    if st.vivo.is_some() {
        return Err("ir para um instante só no replay (pare a leitura ao vivo)".into());
    }
    let Some(sessao) = st.sessao.as_ref() else {
        return Err("nenhuma sessão carregada".into());
    };
    let ini = inicio_sessao_ms(sessao).ok_or("sessão sem horário de recepção")?;
    let alvo = alvo_ms.clamp(ini, sessao.max_hora_ms.max(ini));
    let voltar = st.instante_ms.is_some_and(|a| alvo < a);
    if voltar {
        let sessao = st.sessao.take();
        limpar_estado(st);
        st.sessao = sessao;
        st.dom_centro.soltar();
    }
    st.parar_em = None;
    loop {
        let Some(s) = st.sessao.as_ref() else { break };
        if st.pos >= s.fita.len() {
            break;
        }
        if s.fita.hora(st.pos).is_some_and(|h| h > alvo) {
            break;
        }
        processar_proxima(st);
    }
    // relógio virtual no alvo: retomar segue dali, no ritmo escolhido
    if let Some(b) = st.base_evento_ms {
        st.tempo_replay_ms = alvo - b;
    }
    st.pausado = true;
    st.passo_pendente = false;
    st.ultimo_tick = Instant::now();
    Ok(alvo)
}

// ---- r33: ordens simuladas (proposta no DOM, aprovação na tela) ----

fn ordens_resp(st: &EstadoFeed, r: Result<Value, String>) -> Result<Value, String> {
    r.map(|extra| json!({"ok": true, "resultado": extra, "ordens_sim": st.ordens.json()}))
}

#[tauri::command]
fn mesa_ordem_propor(estado: State<'_, Arc<Mutex<EstadoFeed>>>, pedido: ordens::Pedido)
    -> Result<Value, String> {
    let mut st = estado.lock().map_err(|e| e.to_string())?;
    if st.sessao.is_none() {
        return Err("carregue uma sessão (replay ou ao vivo) antes de propor".into());
    }
    let r = st.ordens.propor(&pedido).map(|id| json!({"proposta": id}));
    ordens_resp(&st, r)
}

#[tauri::command]
fn mesa_ordem_aprovar(estado: State<'_, Arc<Mutex<EstadoFeed>>>, id: u64) -> Result<Value, String> {
    let mut st = estado.lock().map_err(|e| e.to_string())?;
    let r = st.ordens.aprovar(id).map(|o| json!({"ordem": o}));
    ordens_resp(&st, r)
}

#[tauri::command]
fn mesa_ordem_recusar(estado: State<'_, Arc<Mutex<EstadoFeed>>>, id: u64) -> Result<Value, String> {
    let mut st = estado.lock().map_err(|e| e.to_string())?;
    let r = st.ordens.recusar(id).map(|_| Value::Null);
    ordens_resp(&st, r)
}

#[tauri::command]
fn mesa_ordem_cancelar(estado: State<'_, Arc<Mutex<EstadoFeed>>>, ordem: Option<String>)
    -> Result<Value, String> {
    let mut st = estado.lock().map_err(|e| e.to_string())?;
    let r = match ordem {
        Some(o) => st.ordens.cancelar(&o).map(|_| json!({"canceladas": 1})),
        None => Ok(json!({"canceladas": st.ordens.cancelar_todas()})),
    };
    ordens_resp(&st, r)
}

#[tauri::command]
fn mesa_ordem_zerar(estado: State<'_, Arc<Mutex<EstadoFeed>>>) -> Result<Value, String> {
    let mut st = estado.lock().map_err(|e| e.to_string())?;
    let r = st.ordens.propor_zerar().map(|id| json!({"proposta": id}));
    ordens_resp(&st, r)
}

#[tauri::command]
fn mesa_ordem_limites(estado: State<'_, Arc<Mutex<EstadoFeed>>>, limites: ordens::Limites)
    -> Result<Value, String> {
    let mut st = estado.lock().map_err(|e| e.to_string())?;
    let r = st.ordens.definir_limites(limites).map(|_| Value::Null);
    ordens_resp(&st, r)
}

#[tauri::command]
fn mesa_ir_para(estado: State<'_, Arc<Mutex<EstadoFeed>>>, alvo: i64) -> Result<Value, String> {
    let mut st = estado.lock().unwrap();
    cmd_ir_para(&mut st, alvo)?;
    Ok(estado_json(&st))
}

fn cmd_velocidade(st: &mut EstadoFeed, pct: i64) {
    st.velocidade_pct = pct.clamp(1, 10_000);
}

#[tauri::command]
fn mesa_pausar(estado: State<'_, Arc<Mutex<EstadoFeed>>>) -> Value {
    let mut st = estado.lock().unwrap();
    cmd_pausar(&mut st);
    json!({ "pausado": true })
}

#[tauri::command]
fn mesa_retomar(estado: State<'_, Arc<Mutex<EstadoFeed>>>) -> Value {
    let mut st = estado.lock().unwrap();
    cmd_retomar(&mut st);
    // Retomar explícito corre até o fim: limpa o ponto de parada de
    // evidência (--parar-em-linha), que é só de abertura.
    st.parar_em = None;
    json!({ "pausado": false })
}

#[tauri::command]
fn mesa_passo(estado: State<'_, Arc<Mutex<EstadoFeed>>>) -> Value {
    let mut st = estado.lock().unwrap();
    match cmd_passo(&mut st) {
        Ok(()) => json!({ "ok": true }),
        Err(motivo) => json!({ "ok": false, "motivo": motivo }),
    }
}

// ---- r55: janelas soltas (outro monitor). Cada uma é uma janela do
// sistema com a mesma página, que lê o mesmo estado da mesa. A tela
// principal diz quais devem existir; o resto é fechado. Só arrumação.
#[derive(serde::Deserialize)]
struct SoltaPedido {
    label: String,
    titulo: String,
    abas: Vec<String>,
    ativa: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(serde::Serialize, Debug, PartialEq)]
struct SoltaGeo {
    label: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn rotulo_solta_ok(l: &str) -> bool {
    l.len() > 6 && l.len() <= 46 && l.starts_with("solta-")
        && l[6..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn painel_ok(p: &str) -> bool {
    !p.is_empty() && p.len() <= 16 && p.bytes().all(|b| b.is_ascii_lowercase())
}

/// Confere o pedido de uma janela solta. Devolve (abas, ativa, título,
/// x, y, w, h) já limpos; None se o pedido não serve.
fn limpar_solta(p: &SoltaPedido) -> Option<(Vec<String>, String, String, f64, f64, f64, f64)> {
    if !rotulo_solta_ok(&p.label) || p.abas.is_empty() || p.abas.len() > 16 {
        return None;
    }
    if !p.abas.iter().all(|a| painel_ok(a)) {
        return None;
    }
    let ativa = if p.abas.contains(&p.ativa) { p.ativa.clone() } else { p.abas[0].clone() };
    let titulo: String = p.titulo.chars().filter(|c| !c.is_control()).take(80).collect();
    let num = |v: f64, min: f64, max: f64, padrao: f64| {
        if v.is_finite() { v.clamp(min, max) } else { padrao }
    };
    Some((p.abas.clone(), ativa, titulo,
          num(p.x, -20000.0, 20000.0, 80.0), num(p.y, -20000.0, 20000.0, 80.0),
          num(p.w, 240.0, 8000.0, 640.0), num(p.h, 160.0, 8000.0, 480.0)))
}

/// Algum monitor mostra pelo menos um pedaço de 80x40 da barra da janela?
/// Se não (monitor desligado), a janela volta para o monitor principal.
fn ponto_visivel(app: &tauri::AppHandle, x: f64, y: f64, w: f64) -> bool {
    let Ok(mons) = app.available_monitors() else { return true };
    if mons.is_empty() {
        return true;
    }
    mons.iter().any(|m| {
        let s = m.scale_factor();
        let p = m.position().to_logical::<f64>(s);
        let z = m.size().to_logical::<f64>(s);
        x + w - 80.0 > p.x && x + 80.0 < p.x + z.width && y + 10.0 > p.y && y + 40.0 < p.y + z.height
    })
}

#[tauri::command]
async fn mesa_soltas(app: tauri::AppHandle, lista: Vec<SoltaPedido>, reposicionar: bool) -> Result<(), String> {
    let mut pedidos = Vec::new();
    for p in lista.iter().take(32) {
        if let Some(l) = limpar_solta(p) {
            pedidos.push((p.label.clone(), l));
        }
    }
    let querem: Vec<&String> = pedidos.iter().map(|(l, _)| l).collect();
    for (label, w) in app.webview_windows() {
        if label.starts_with("solta-") && !querem.contains(&&label) {
            let _ = w.destroy();
        }
    }
    for (label, (abas, ativa, titulo, mut x, mut y, w, h)) in pedidos {
        if !ponto_visivel(&app, x, y, w) {
            x = 80.0;
            y = 80.0;
        }
        if let Some(win) = app.get_webview_window(&label) {
            if reposicionar {
                let _ = win.set_position(tauri::LogicalPosition::new(x, y));
                let _ = win.set_size(tauri::LogicalSize::new(w, h));
            }
            continue;
        }
        let cfg = json!({ "label": label, "abas": abas, "ativa": ativa });
        let titulo = if titulo.is_empty() { "WR Trade IA".to_string() } else { format!("{titulo} — WR Trade IA") };
        tauri::WebviewWindowBuilder::new(&app, &label, tauri::WebviewUrl::App("index.html".into()))
            .initialization_script(&format!("window.__SOLTA__ = {cfg};"))
            .title(titulo)
            .inner_size(w, h)
            .position(x, y)
            .resizable(true)
            // o navegador embutido guardaria em disco o que se digita (usuário, chave)
            .general_autofill_enabled(false)
            .build()
            .map_err(|e| format!("abrir janela solta: {e}"))?;
    }
    Ok(())
}

/// Posição e tamanho atuais das janelas soltas (para guardar no layout).
/// Janela minimizada fica de fora: a posição dela não vale.
#[tauri::command]
fn mesa_soltas_geo(app: tauri::AppHandle) -> Vec<SoltaGeo> {
    let mut v: Vec<SoltaGeo> = app.webview_windows().into_iter()
        .filter(|(l, _)| l.starts_with("solta-"))
        .filter_map(|(l, w)| {
            if w.is_minimized().unwrap_or(false) {
                return None;
            }
            let s = w.scale_factor().ok()?;
            let p = w.outer_position().ok()?.to_logical::<f64>(s);
            let z = w.inner_size().ok()?.to_logical::<f64>(s);
            Some(SoltaGeo { label: l, x: p.x.round(), y: p.y.round(), w: z.width.round(), h: z.height.round() })
        })
        .collect();
    v.sort_by(|a, b| a.label.cmp(&b.label));
    v
}

/// Põe a janela solta na frente (menu Janela, lista das soltas).
#[tauri::command]
fn mesa_solta_frente(app: tauri::AppHandle, label: String) {
    if rotulo_solta_ok(&label) {
        if let Some(w) = app.get_webview_window(&label) {
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
    }
}


#[tauri::command]
/// Configuração para a UI: sequência automática de troca de sessão
/// (--auto-troca INVALIDA,VALIDA) para verificar válida→inválida→válida
/// na janela com o handler real do botão.
fn mesa_config(auto: tauri::State<'_, Option<(String, String)>>,
               visao: tauri::State<'_, String>,
               ao_vivo: tauri::State<'_, bool>) -> Value {
    let v = auto.inner().clone();
    json!({ "auto_troca": v.map(|(a, b)| json!([a, b])),
            "visao": visao.inner().clone(),
            "ao_vivo": *ao_vivo })
}

/// Para a leitura ao vivo com segurança (caminho do botão e do gancho
/// CLI de evidência): mata o processo de captura e espera, preserva a
/// fita e indica se a captura ficou INCOMPLETA (sem fim_coleta).
fn parar_vivo(st: &mut EstadoFeed) -> Option<bool> {
    let mut incompleto = None;
    if let Some(v) = st.vivo.as_mut() {
        v.parado = true;
        if let Some(mut c) = v.child.take() {
            profit::encerrar(&mut c); // espera o processo sair: captura encerrada
        }
        incompleto = Some(!captura_completa(&v.dir));
        v.incompleto = incompleto;
    }
    incompleto
}

#[tauri::command]
/// Para a leitura ao vivo. O replay nunca é afetado por este comando.
fn mesa_ao_vivo_parar(estado: State<'_, Arc<Mutex<EstadoFeed>>>) -> Value {
    let mut st = estado.lock().unwrap();
    let incompleto = parar_vivo(&mut st);
    json!({ "ok": true, "captura_incompleta": incompleto })
}

#[tauri::command]
/// Inicia (ou reinicia, após parada) a leitura pública ao vivo. Com ao
/// vivo ativo, carregar replay é recusado: nunca se sobrepõe fitas.
/// Caminho do botão “iniciar/reiniciar ao vivo” (e do gancho CLI): isola
/// os modos nos DOIS sentidos — a sessão anterior (replay incluído), os
/// bloqueios e os acumuladores são zerados antes da captura nova.
fn cmd_ao_vivo_iniciar(st: &mut EstadoFeed, pasta: Option<&str>, dur: f64, simbolo: &str)
    -> Result<(), String>
{
    let simbolo = simbolo_valido(simbolo)?;
    if let Some(v) = st.vivo.as_ref() {
        if !v.parado
            && !matches!(v.ciclo.as_str(),
                "encerrado" | "falha" | "interrompido")
        {
            return Err("leitura ao vivo já ativa; pare antes de reiniciar".into());
        }
    }
    // r34: o ativo anterior (replay de outro símbolo) não atravessa; o
    // da captura chega pelo `ativo.json`
    st.ativo = Ativo::btcusdt();
    st.preco_ref = None;
    limpar_estado(st);
    st.vivo = None;
    st.carga_requisitada = true;
    vivo_iniciar(st, pasta, dur, &simbolo)
}

#[tauri::command]
fn mesa_ao_vivo_iniciar(estado: State<'_, Arc<Mutex<EstadoFeed>>>,
                        pasta: Option<String>,
                        duracao: Option<f64>,
                        simbolo: Option<String>) -> Result<Value, String> {
    let mut st = estado.lock().unwrap();
    cmd_ao_vivo_iniciar(&mut st, pasta.as_deref(), duracao.unwrap_or(90.0),
                        simbolo.as_deref().unwrap_or("BTCUSDT"))?;
    Ok(estado_json(&st))
}

/// Chave da ProfitDLL: só diz se está guardada, nunca o conteúdo.
#[tauri::command]
fn mesa_chave_situacao() -> Value {
    profit::chave::situacao()
}

#[tauri::command]
fn mesa_chave_guardar(chave: String, usuario: String, senha: String) -> Result<Value, String> {
    profit::chave::guardar(&chave, &usuario, &senha)?;
    Ok(profit::chave::situacao())
}

#[tauri::command]
fn mesa_chave_apagar() -> Result<Value, String> {
    profit::chave::apagar()?;
    Ok(profit::chave::situacao())
}

/// Pregão passado da B3: pede ao gravador da ProfitDLL; a tela acompanha
/// por `mesa_pregao_situacao` e abre a pasta quando fica pronta.
#[tauri::command]
fn mesa_pregao_pedir(pregao: State<'_, profit::Pregao>, simbolo: String, dia: String,
                     de: String, ate: String) -> Result<(), String> {
    pregao.pedir(&raiz_projeto(), &simbolo_valido(&simbolo)?, &dia, &de, &ate)
}

#[tauri::command]
fn mesa_pregao_situacao(pregao: State<'_, profit::Pregao>) -> Value {
    pregao.situacao()
}

#[tauri::command]
fn mesa_pregao_cancelar(pregao: State<'_, profit::Pregao>) {
    pregao.cancelar()
}

#[tauri::command]
fn mesa_velocidade(estado: State<'_, Arc<Mutex<EstadoFeed>>>, pct: i64) -> Value {
    let mut st = estado.lock().unwrap();
    cmd_velocidade(&mut st, pct);
    json!({ "velocidade_pct": st.velocidade_pct })
}

// ---- modo headless (testes): estado da mesa em pontos da gravação ----------

/// Evidência CLI: pausa intermediária, passos, troca de período pelo
/// comando real (mesmo handler do seletor da janela) e retomada. Grava o
/// estado em cada ponto para conferência independente; consome eventos
/// somente pela recepção da fita, sem futuro e sem duplicidade.
fn modo_pausa_passos(args: &[String]) -> ! {
    fn get(args: &[String], name: &str) -> Option<String> {
        args.iter().position(|a| a == name)
            .and_then(|i| args.get(i + 1).cloned())
    }
    let pasta = get(args, "--pasta")
        .unwrap_or_else(|| { eprintln!("--pasta obrigatória"); std::process::exit(1) });
    let passos: usize = get(args, "--passos").and_then(|s| s.parse().ok()).unwrap_or(0);
    let p1: i64 = get(args, "--periodo").and_then(|s| s.parse().ok()).unwrap_or(1000);
    let saida1 = get(args, "--saida-antes")
        .unwrap_or_else(|| { eprintln!("--saida-antes obrigatória"); std::process::exit(1) });
    let saida2 = get(args, "--saida-depois")
        .unwrap_or_else(|| { eprintln!("--saida-depois obrigatória"); std::process::exit(1) });
    let passos2: usize = get(args, "--passos2").and_then(|s| s.parse().ok()).unwrap_or(0);
    let p2: i64 = get(args, "--periodo2").and_then(|s| s.parse().ok()).unwrap_or(5000);
    let saida3 = get(args, "--saida-retomada");
    let mut st = EstadoFeed::novo();
    if let Err(e) = carregar_no_estado(&mut st, &pasta) {
        println!("{}", json!({ "erro": e }));
        std::process::exit(1);
    }
    // pausa intermediária PELO COMANDO REAL (mesmo handler do botão)
    cmd_pausar(&mut st);
    for _ in 0..passos {
        if !processar_proxima(&mut st) { break; }
    }
    // ANTES: ponto pausado com o período corrente
    std::fs::write(&saida1, estado_json(&st).to_string()).unwrap_or_else(|e| {
        eprintln!("{e}"); std::process::exit(1)
    });
    // DEPOIS: MESMO ponto, período trocado pela MESMA rotina do seletor
    if let Err(e) = set_periodo_ui(&mut st, p1) {
        eprintln!("{e}"); std::process::exit(1)
    }
    std::fs::write(&saida2, estado_json(&st).to_string()).unwrap_or_else(|e| {
        eprintln!("{e}"); std::process::exit(1)
    });
    let Some(saida3) = saida3 else { std::process::exit(0) };
    // RETOMADA PELO COMANDO REAL (mesmo handler do botão retomar): não
    // pula relógio, limpa o ponto de parada de evidência
    cmd_retomar(&mut st);
    for _ in 0..passos2 {
        if !processar_proxima(&mut st) { break; }
    }
    if let Err(e) = set_periodo_ui(&mut st, p2) {
        eprintln!("{e}"); std::process::exit(1)
    }
    std::fs::write(saida3, estado_json(&st).to_string()).unwrap();
    std::process::exit(0)
}

/// Backtest sem tela numa gravação fechada:
/// `wt_mesa backtest --pasta P [--params '{"estrategia":"iniciativa",...}']`.
/// Os campos omitidos ficam no padrão da tela. Imprime o resultado em JSON.
/// Mesmo `backtest_fita` do botão da mesa: só simulação, nada sai da máquina.
fn modo_backtest(args: &[String]) -> ! {
    let mut pasta = None;
    let mut extra = None;
    let mut estrategia: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pasta" => { i += 1; pasta = args.get(i).cloned(); }
            "--params" => { i += 1; extra = args.get(i).cloned(); }
            // atalho sem aspas (o PowerShell 5 come as aspas do JSON)
            "--estrategia" => { i += 1; estrategia = args.get(i).cloned(); }
            other => { eprintln!("wt_mesa backtest: argumento desconhecido {other}"); std::process::exit(2); }
        }
        i += 1;
    }
    let pasta = pasta.unwrap_or_else(|| { eprintln!("--pasta obrigatória"); std::process::exit(2); });
    let extra = match (extra, estrategia) {
        (Some(_), Some(_)) => {
            eprintln!("use --params ou --estrategia, não os dois");
            std::process::exit(2);
        }
        (None, Some(e)) => Some(json!({ "estrategia": e }).to_string()),
        (x, None) => x,
    };
    match backtest_pasta(&pasta, extra.as_deref()) {
        Ok(v) => {
            println!("{v}");
            std::process::exit(0)
        }
        Err(e) => {
            println!("{}", json!({ "estado": "erro", "erro": e, "pasta": pasta }));
            std::process::exit(1)
        }
    }
}

fn backtest_pasta(pasta: &str, extra: Option<&str>) -> Result<Value, String> {
    let mut p = serde_json::to_value(ParamsBacktest::default()).map_err(|e| e.to_string())?;
    if let Some(txt) = extra {
        let v: Value = serde_json::from_str(txt).map_err(|e| format!("--params inválido: {e}"))?;
        let obj = v.as_object().ok_or("--params precisa ser um objeto JSON")?;
        let alvo = p.as_object_mut().expect("params é objeto");
        for (k, val) in obj {
            if !alvo.contains_key(k) {
                return Err(format!("--params: campo desconhecido {k}"));
            }
            alvo.insert(k.clone(), val.clone());
        }
    }
    let params: ParamsBacktest =
        serde_json::from_value(p).map_err(|e| format!("--params inválido: {e}"))?;
    let (sessao, bloqueios) = carregar_sessao(pasta)?;
    if !bloqueios.is_empty() {
        return Err(format!("sessão bloqueada: {}", bloqueios.join("; ")));
    }
    backtest_fita(&*sessao.fita, &sessao.meta, None, &params)
}

fn modo_verificar(args: &[String]) -> ! {
    let mut pasta = None;
    let mut pontos = Vec::new();
    let mut periodo_ver: i64 = 1000;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pasta" => { i += 1; pasta = args.get(i).cloned(); }
            "--periodo" => {
                i += 1;
                if let Some(s) = args.get(i).and_then(|x| x.parse().ok()) {
                    if matches!(s, PERIODOS_MS!()) {
                        periodo_ver = s;
                    } else {
                        eprintln!("período inválido: {s}");
                        std::process::exit(2);
                    }
                }
            }
            "--pontos" => {
                i += 1;
                if let Some(s) = args.get(i) {
                    pontos = s.split(',').filter_map(|x| x.trim().parse::<u64>().ok()).collect();
                }
            }
            other => { eprintln!("wt_mesa verificar: argumento desconhecido {other}"); std::process::exit(1); }
        }
        i += 1;
    }
    let pasta = pasta.unwrap_or_else(|| { eprintln!("--pasta obrigatória"); std::process::exit(1); });
    let (sessao, bloqueios) = match carregar_sessao(&pasta) {
        Ok(x) => x,
        Err(e) => {
            println!("{}", json!({ "erro": e }));
            std::process::exit(1);
        }
    };
    if !bloqueios.is_empty() {
        println!("{}", json!({ "bloqueado": true, "motivos": bloqueios, "pasta": pasta }));
        std::process::exit(0);
    }
    let mut replay = ReplaySessao::novo(usize::MAX, PROFUNDIDADE_MESA);
    let mut negocio_idx = 0usize;
    let mut metricas = Metricas::novo(1000);
    let mut instante: Option<i64> = None; // mesmo instante exibido da UI
    let mut saida = Vec::new();
    for n in 0..sessao.fita.len() {
        let v = &*sessao.fita.linha(n);
        let antes_prof_v = replay.livro.ultimo_update_id();
        replay.alimentar(v, (n + 1) as u64);
        if let Some(h) = hora_linha(v) {
            instante = Some(instante.map_or(h, |a| a.max(h)));
        }
        let tipo_v = v.get("tipo").and_then(|t| t.as_str()).unwrap_or("");
        // r15: mesmo registro de repouso do caminho da UI (processar_proxima)
        if matches!(tipo_v, "snapshot" | "depth")
            && replay.livro.ultimo_update_id() != antes_prof_v
        {
            registrar_repouso(&mut metricas, &replay.livro, hora_linha(v));
        }
        if matches!(tipo_v, "snapshot" | "depth") {
            if let Some(e) = raw_e(v) {
                metricas.agressao.relogio(e);
            }
        }
        if v.get("tipo").and_then(|t| t.as_str()) == Some("trade") {
            negocio_idx += 1;
            metricas.registrar(&sessao.negocios[negocio_idx - 1], Some(&replay.livro));
        }
        let linha = (n + 1) as u64;
        if pontos.contains(&linha) {
            let quadro = replay.quadro(negocio_idx as u64, linha);
            let ult = if negocio_idx == 0 {
                None
            } else {
                sessao.negocios.get(negocio_idx - 1)
            };
            saida.push(json!({
                "ponto": linha,
                "modo": "replay",
                "instante_ms": instante,
                // no replay o relógio é o da gravação; idade real é do vivo
                "idade_real_ms": null,
                "uid": v.get("t")
                    .or_else(|| v.get("raw").and_then(|r| r.get("u")))
                    .or_else(|| v.get("last_update_id"))
                    .map(|x| x.to_string()),
                "ultimo_negocio": ult.map(|n| json!({
                    "linha": n.linha, "preco_micros": n.preco_micros,
                    "qtd_sats": n.qtd_sats, "agressor": n.agressor,
                })),
                "fila": 0,
                "bloqueios": bloqueios,
                "n_contados": metricas.n_contados,
                "vwap_micros": if metricas.vwap_den > 0 {
                    Some((metricas.vwap_num / metricas.vwap_den).to_string())
                } else {
                    None
                },
                "melhor_compra": quadro.get("melhor_compra"),
                "melhor_venda": quadro.get("melhor_venda"),
                "spread_micros": quadro.get("spread_micros"),
                "ultimo_update_id": quadro.get("ultimo_update_id"),
                "estado_exibido": quadro.get("estado_exibido"),
                "idade_recepcao_ms": quadro.get("idade_recepcao_ms"),
                "saldo_compra_sats": ult.map(|x| x.saldo_compra_sats).unwrap_or(0),
                "saldo_venda_sats": ult.map(|x| x.saldo_venda_sats).unwrap_or(0),
                "saldo_liquido_sats": ult
                    .map(|x| x.saldo_compra_sats as i128 - x.saldo_venda_sats as i128)
                    .unwrap_or(0),
                "negocios_vistos": negocio_idx,
                // r21: leitura de agressão no ponto (só o que já passou)
                "agressao": metricas.agressao.json(20),
                // r15: repouso vigente no instante do ponto (última vela
                // registrada até aqui; sem futuro)
                "repouso_atual": metricas.repouso.iter()
                    .filter(|&(b, _)| {
                        instante.map_or(true, |h| b * 1000 <= h)
                    })
                    .next_back()
                    .map(|(b, r)| json!({
                        "vela_ms": b * 1000,
                        "as_of_ms": r.as_of_ms,
                        "update_id": r.update_id,
                        "niveis": r.por_preco.len(),
                        "soma_compra_sats": r.por_preco.values().map(|x| x.0).sum::<u64>().to_string(),
                        "soma_venda_sats": r.por_preco.values().map(|x| x.1).sum::<u64>().to_string(),
                    })),
                // formato COMPLETO padrão (consumido por binance_mesa_testes.py):
                // o relatório é que limita a saída compacta, não o verificar.
                "metricas": {
                    "vwap_num": metricas.vwap_num.to_string(),
                    "vwap_den": metricas.vwap_den.to_string(),
                    "vwap_micros": if metricas.vwap_den > 0 {
                        Some((metricas.vwap_num / metricas.vwap_den).to_string())
                    } else {
                        None
                    },
                    "n_contados": metricas.n_contados,
                    "velas": metricas.candles.iter().map(|(b, c)| json!({
                        "b": b, "o_micros": c.o, "h_micros": c.h, "l_micros": c.l,
                        "c_micros": c.c, "vol_sats": c.vol_sats,
                        "vol_buy_sats": c.vol_buy_sats, "vol_sell_sats": c.vol_sell_sats,
                        "liq_sats": c.liq, "n": c.n,
                        "parcial": instante.map_or(true, |h| (b + 1) * 1000 > h),
                    })).collect::<Vec<_>>(),
                    "vol_preco": metricas.vol_preco.iter().map(|(k, v)| json!({
                        "tick": k, "tot_sats": v.0, "buy_sats": v.1, "sell_sats": v.2,
                    })).collect::<Vec<_>>(),
                    "vwap_serie": metricas.vwap_serie.iter()
                        .map(|&(t, v)| json!([t, v])).collect::<Vec<_>>(),
                },
            }));
        }
    }
    let (quadro_final, relatorio) = replay.finalizar(json!({ "nota": "modo verificar" }));
    println!("{}", json!({
        "bloqueado": false,
        "pasta": pasta,
        "pontos": saida,
        "quadro_final": quadro_final,
        "periodo_ms": periodo_ver,
        "agregado": {
            "candles": metricas.candles_periodo(periodo_ver).iter().map(|(b, c)| json!({
                "b": b, "ini_ms": b * periodo_ver,
                "o_micros": c.o, "h_micros": c.h, "l_micros": c.l, "c_micros": c.c,
                "vol_sats": c.vol_sats, "vol_buy_sats": c.vol_buy_sats,
                "vol_sell_sats": c.vol_sell_sats, "liq_sats": c.liq, "n": c.n,
            })).collect::<Vec<_>>(),
            "foot": footprint_json(&metricas, 0, 0, periodo_ver, instante, None),
        },
        "footprint": footprint_json(&metricas, 0, 0, metricas.periodo_ms,
                                    instante, None),
        // r15: footprint de ordens em repouso (1 s e período de verificação)
        "repouso": repouso_json(&metricas, 0, periodo_ver, instante, None),
        "repouso_1s": repouso_json(&metricas, 0, 1000, instante, None),
        "vwap_serie": metricas.vwap_serie.iter()
            .map(|&(t, v)| json!([t, v])).collect::<Vec<_>>(),
        "relatorio": {
            "linhas": relatorio.get("linhas"),
            "snapshots": relatorio.get("snapshots"),
            "depths_vistos": relatorio.get("depths_vistos"),
            "trades_vistos": relatorio.get("trades_vistos"),
            "resincronizacoes": relatorio.get("resincronizacoes"),
            "pontes_falha": relatorio.get("pontes_falha"),
            "estado_final": relatorio.get("estado_final"),
        },
    }));
    std::process::exit(0);
}

/// Modo headless de reconciliação: processa TODA a fita pelo caminho
/// ao vivo (mesmo acumulador + mesmo replay) e imprime o resumo final.
/// Comparar com `verificar` (caminho replay) nos mesmos eventos.
/// Estado exibido do caminho ao vivo, reavaliado em tempo real: idades
/// reais por fonte (profundidade/negócio/bolsa) + prefixos inequívocos
/// (parada manual, falha de leitura, erro de integridade, pausado).
/// Compartilhado entre a janela (estado_json) e o headless (registro_ponto).
fn estado_exibido_vivo(st: &EstadoFeed)
    -> (String, Option<i64>, Option<i64>, Option<i64>)
{
    let agora = wall_ms();
    let idade_prof = st.last_prof_ms.map(|p| agora.saturating_sub(p));
    let idade_neg = st.last_neg_ms.map(|p| agora.saturating_sub(p));
    let idade_bolsa = st.last_evt_ms.map(|p| agora.saturating_sub(p));
    let base = wt_core::replay_livro::estado_exibido(
        &st.replay.livro, idade_prof, idade_neg);
    let estado = match st.vivo.as_ref() {
        Some(v) if v.ciclo == "falha" => {
            "falha_de_leitura (captura encerrou fora do normal; nada exibido como atual)"
                .to_string()
        }
        Some(v) if v.ciclo == "aguardando" => {
            "aguardando_leitura (captura iniciando; nenhum dado da captura ainda; \
             estado da sessão passada não é exibido)"
                .to_string()
        }
        Some(v) if v.ciclo == "interrompido" => format!(
            "parada_manual ({})",
            if v.incompleto.unwrap_or(true) {
                "captura encerrada; fita preservada; captura INCOMPLETA (sem fim_coleta)"
            } else {
                "captura encerrada; fita preservada"
            }),
        _ if !st.bloqueios.is_empty() => {
            "erro_integridade (erro de integridade; ver motivos)".to_string()
        }
        _ if st.pausado => format!("pausado — {base}"),
        Some(v) if v.ciclo == "encerrado" => {
            // painel final sem aviso velho (desconexão/defasado): o livro
            // fica congelado como no último evento (idades None); idade que
            // cresce depois do fim é artefato de relógio, não estado.
            let base_fim = wt_core::replay_livro::estado_exibido(
                &st.replay.livro, None, None);
            format!(
                "final_captura ({base_fim}; captura encerrada normalmente; \
                 fim confirmado na fita e nos metadados; estado final da \
                 captura — fila drenada não é fim)"
            )
        }
        _ => base,
    };
    (estado, idade_prof, idade_neg, idade_bolsa)
}

/// Registro do estado da mesa no ponto P (mesmo formato dos dois lados
/// para o relatório comparável vivo × replay): linha, uid, melhores
/// ofertas, negócio, contagens, saldo, VWAP, motivos, idade (real vs
/// relógio) e fila.
fn registro_ponto(st: &EstadoFeed, p: u64, modo: &str) -> Value {
    let quadro = st.replay.quadro(0, p);
    let ult = if st.negocios_vistos == 0 {
        None
    } else {
        st.sessao.as_ref().and_then(|s| s.negocios.get(st.negocios_vistos - 1))
    };
    let ultimo_neg = ult.map(|n| json!({
        "linha": n.linha, "preco_micros": n.preco_micros,
        "qtd_sats": n.qtd_sats, "agressor": n.agressor,
    }));
    let vwap = if st.metricas.vwap_den > 0 {
        Value::String((st.metricas.vwap_num / st.metricas.vwap_den).to_string())
    } else {
        Value::Null
    };
    let fila = st.sessao.as_ref()
        .map(|s| s.fita.len().saturating_sub(st.pos)).unwrap_or(0);
    json!({
        "ponto": p,
        "modo": modo,
        "uid": st.ultimo_uid,
        "instante_ms": st.instante_ms,
        // idade REAL (relógio de parede) no caminho vivo; no replay o
        // relógio é o da gravação — o relatório distingue os dois
        "idade_real_ms": if modo == "vivo" {
            st.instante_ms
                .map(|i| Value::from(wall_ms().saturating_sub(i)))
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        },
        "melhor_compra": quadro.get("melhor_compra"),
        "melhor_venda": quadro.get("melhor_venda"),
        "spread_micros": quadro.get("spread_micros"),
        "ultimo_update_id": quadro.get("ultimo_update_id"),
        "estado_exibido": if modo == "vivo" {
            Value::String(estado_exibido_vivo(st).0)
        } else {
            quadro.get("estado_exibido").cloned().unwrap_or(Value::Null)
        },
        "saldo_compra_sats": ult.map(|x| x.saldo_compra_sats).unwrap_or(0),
        "saldo_venda_sats": ult.map(|x| x.saldo_venda_sats).unwrap_or(0),
        "saldo_liquido_sats": ult
            .map(|x| x.saldo_compra_sats as i128 - x.saldo_venda_sats as i128)
            .unwrap_or(0),
        "negocios_vistos": st.negocios_vistos,
        "n_contados": st.metricas.n_contados,
        "vwap_micros": vwap,
        "fila": fila,
        "bloqueios": st.bloqueios,
        "ultimo_negocio": ultimo_neg,
    })
}

/// Modo headless do caminho AO VIVO: lê a fita INCREMENTALMENTE (mesmo
/// cursor do tail da janela) e processa sem ritmo artificial, tirando o
/// registro em cada ponto pedido. Comparar com `verificar --pontos`.
fn modo_vivo(args: &[String]) -> ! {
    let mut pasta = None;
    let mut pontos = Vec::new();
    let mut silencio_saida_ms: i64 = 1_000;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pasta" => { i += 1; pasta = args.get(i).cloned(); }
            "--pontos" => {
                i += 1;
                if let Some(s) = args.get(i) {
                    pontos = s.split(',').filter_map(|x| x.trim().parse::<u64>().ok()).collect();
                }
            }
            // tempo sem linhas novas que encerra a leitura (testes de
            // silêncio/defasagem; padrão 1 s)
            "--silencio-saida" => {
                i += 1;
                if let Some(s) = args.get(i) {
                    silencio_saida_ms = s.parse().unwrap_or(1_000);
                }
            }
            other => { eprintln!("vivo: argumento desconhecido: {other}"); std::process::exit(2); }
        }
        i += 1;
    }
    let pasta = pasta.unwrap_or_else(|| { eprintln!("vivo: --pasta obrigatório"); std::process::exit(2); });
    let mut st = EstadoFeed::novo();
    st.vivo = Some(vivo_novo(pasta.clone(), None));
    let mut restantes: Vec<u64> = pontos.clone();
    let mut saida = Vec::new();
    let mut quiet: u32 = 0;
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(60) {
        let antes = st.vivo.as_ref().map(|v| v.linha).unwrap_or(0);
        vivo_tail(&mut st); // leitura incremental com cursor único
        // processa UMA linha por vez para o registro cair exatamente no ponto
        loop {
            if !processar_proxima(&mut st) {
                break;
            }
            while let Some(&p) = restantes.first() {
                if (st.pos as u64) >= p {
                    saida.push(registro_ponto(&st, p, "vivo"));
                    restantes.remove(0);
                } else {
                    break;
                }
            }
        }
        let depois = st.vivo.as_ref().map(|v| v.linha).unwrap_or(0);
        if depois == antes { quiet += 1; } else { quiet = 0; }
        std::thread::sleep(Duration::from_millis(20));
        if restantes.is_empty()
            && (quiet as i64) * 20 >= silencio_saida_ms.max(1_000)
        {
            break; // fita estável (arquivo já completo ou pausa de escrita)
        }
    }
    let final_reg = registro_ponto(&st, st.pos as u64, "vivo");
    let (sc, ss) = st.vivo.as_ref()
        .map(|v| v.acc.saldos()).unwrap_or((0, 0));
    let vivo = st.vivo.as_ref();
    println!("{}", json!({
        "pasta": pasta,
        "pontos": saida,
        "linhas": st.pos,
        "negocios_contados": st.metricas.n_contados,
        "saldo_compra_sats": sc,
        "saldo_venda_sats": ss,
        "vwap_micros": if st.metricas.vwap_den > 0 {
            Value::String((st.metricas.vwap_num / st.metricas.vwap_den).to_string())
        } else { Value::Null },
        "bloqueios": st.bloqueios,
        "invalidas": vivo.map(|v| v.invalidas).unwrap_or(0),
        "invalidas_exemplo": vivo.map(|v| v.invalidas_exemplo.clone()).unwrap_or_default(),
        "truncamentos": vivo.map(|v| v.truncamentos).unwrap_or(0),
        "truncos_exemplo": vivo.map(|v| v.truncos_exemplo.clone()).unwrap_or_default(),
        "falta_arquivo": vivo.map(|v| v.falta).unwrap_or(false),
        "fila_final": st.sessao.as_ref()
            .map(|s| s.fita.len().saturating_sub(st.pos)).unwrap_or(0),
        "estado_final": st.replay.estado_exibido(),
        "ponto_final": final_reg,
    }));
    std::process::exit(0);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(|s| s.as_str()) == Some("verificar") {
        modo_verificar(&args[1..]);
    }
    if args.first().map(|s| s.as_str()) == Some("vivo") {
        modo_vivo(&args[1..]);
    }
    if args.first().map(|s| s.as_str()) == Some("backtest") {
        modo_backtest(&args[1..]);
    }
    if args.first().map(|s| s.as_str()) == Some("conferir") {
        conferir::modo_conferir(&args[1..]);
    }
    if args.first().map(|s| s.as_str()) == Some("pausa-passos") {
        modo_pausa_passos(&args[1..]);
    }
    // Auto-load opcional: wt-mesa --carregar PASTA abre já com a sessão
    // carregada (demonstração e evidência visual; o portão vale igual).
    let auto = args.iter().position(|a| a == "--carregar")
        .and_then(|i| args.get(i + 1).cloned());
    let vel = args.iter().position(|a| a == "--velocidade")
        .and_then(|i| args.get(i + 1).cloned())
        .and_then(|s| s.parse::<i64>().ok());
    let parar = args.iter().position(|a| a == "--parar-em-linha")
        .and_then(|i| args.get(i + 1).cloned())
        .and_then(|s| s.parse::<usize>().ok());
    // Visão inicial da UI (tabelas|gráficos|footprint|repouso) para
    // evidência visual de cada visão. Sem `--visao`, vazio: a tela volta
    // ao último layout usado (r29).
    let visao = args.iter().position(|a| a == "--visao")
        .and_then(|i| args.get(i + 1).cloned())
        .filter(|v| v == "tabelas" || v == "graficos" || v == "footprint"
                 || v == "repouso")
        .unwrap_or_default();
    // Troca automática na janela (verificação válida→inválida→válida):
    // a UI dispara o handler real do botão nos dois passos.
    // Leitura pública ao vivo: EXPLÍCITA (--ao-vivo). Sem a flag, a mesa
    // segue somente replay. --duracao passa o orçamento ao capturador.
    let ao_vivo = args.iter().any(|a| a == "--ao-vivo");
    // r34: --simbolo ETHUSDT escolhe o ativo da leitura ao vivo
    let simbolo_vivo: String = args.iter().position(|a| a == "--simbolo")
        .and_then(|i| args.get(i + 1).cloned())
        .unwrap_or_else(|| "BTCUSDT".into());
    let duracao_vivo: f64 = args.iter().position(|a| a == "--duracao")
        .and_then(|i| args.get(i + 1).cloned())
        .and_then(|s| s.parse().ok())
        .unwrap_or(90.0);
    let pasta_vivo: Option<String> = args.iter().position(|a| a == "--pasta-ao-vivo")
        .and_then(|i| args.get(i + 1).cloned());
    // Gancho de evidência: para o ao vivo (mesma lógica do botão) após
    // S segundos, para capturar o estado “parada manual” na janela.
    let parar_vivo_apos: Option<f64> = args.iter().position(|a| a == "--parar-ao-vivo-apos")
        .and_then(|i| args.get(i + 1).cloned())
        .and_then(|s| s.parse().ok());
    // Período exibido na mesa (1 s padrão): 1000/5000/15000/60000/300000.
    let periodo_gui: i64 = args.iter().position(|a| a == "--periodo")
        .and_then(|i| args.get(i + 1).and_then(|x| x.parse().ok()))
        .filter(|p| matches!(p, PERIODOS_MS!()))
        .unwrap_or(1000);
    let auto_troca: Option<(String, String)> = args
        .iter().position(|a| a == "--auto-troca")
        .and_then(|i| args.get(i + 1).cloned())
        .map(|s| {
            let mut it = s.split(',');
            (it.next().unwrap_or("").to_string(),
             it.next().unwrap_or("").to_string())
        })
        .filter(|(a, b)| !a.is_empty() && !b.is_empty());

    if auto.is_some() && ao_vivo {
        eprintln!("wt-mesa: --carregar e --ao-vivo não podem juntos: a \n\
                   leitura pública ao vivo é explícita e não se sobrepõe replay");
        std::process::exit(1);
    }
    let estado = Arc::new(Mutex::new(EstadoFeed::novo()));
    estado.lock().unwrap().periodo_ui = periodo_gui;
    if auto.is_some() || ao_vivo {
        // ao vivo: a auto-carga da UI (pasta padrão) não pode sobrescrever
        // a sessão de leitura pública.
        estado.lock().unwrap().carga_requisitada = true;
    }
    if let Some(v) = vel {
        estado.lock().unwrap().velocidade_pct = v.clamp(1, 10_000);
    }
    if let Some(p) = parar {
        estado.lock().unwrap().parar_em = Some(p);
    }
    thread_feed(estado.clone());
    if ao_vivo {
        let mut st = estado.lock().unwrap();
        if let Err(e) = vivo_iniciar(&mut st, pasta_vivo.as_deref(), duracao_vivo, &simbolo_vivo) {
            eprintln!("wt-mesa: {e}");
        }
    }
    if let Some(s) = parar_vivo_apos {
        let estado2 = estado.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(s));
            let mut st = estado2.lock().unwrap();
            parar_vivo(&mut st);
        });
    }
    // Ganchos de evidência de transição (mesma rotina dos botões; nunca
    // se declara clique): iniciar vivo, parar e carregar replay em S.
    // Ocorrências repetidas em ordem de tempo (iniciar→parar→carregar→
    // reiniciar). Gancho de footprint: chama o handler REAL da janela
    // (mostrarDetalheCelula) via eval — método identificado aqui; sem
    // Computer Use nesta rodada não há clique de ponteiro em janela nativa.
    static APP_HANDLE: std::sync::OnceLock<tauri::AppHandle> =
        std::sync::OnceLock::new();
    enum Gancho { Iniciar(f64), Parar(f64), Carregar(f64, String),
                   FootDet(f64, String, String), Zoom(f64, String),
                   Evento(f64, String) }
    let mut ganchos: Vec<Gancho> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--gancho-iniciar-vivo" => {
                if let Some(v) = args.get(i + 1).and_then(|x| x.parse().ok()) {
                    ganchos.push(Gancho::Iniciar(v));
                }
                i += 1;
            }
            "--gancho-parar-vivo" => {
                if let Some(v) = args.get(i + 1).and_then(|x| x.parse().ok()) {
                    ganchos.push(Gancho::Parar(v));
                }
                i += 1;
            }
            "--gancho-carregar" => {
                if let Some((a, b)) = args.get(i + 1).and_then(|x| x.split_once(','))
                    .and_then(|(a, b)| a.parse::<f64>().ok().map(|a| (a, b.to_string())))
                {
                    ganchos.push(Gancho::Carregar(a, b));
                }
                i += 1;
            }
            "--gancho-evento" => {
            if let Some(v) = args.get(i + 1) {
                let mut it = v.splitn(2, ',');
                if let (Some(t), Some(a)) = (it.next().and_then(|s| s.parse::<f64>().ok()),
                                              it.next()) {
                    ganchos.push(Gancho::Evento(t, a.to_string()));
                }
            }
        }
        "--gancho-zoom" => {
            if let Some(v) = args.get(i + 1) {
                let mut it = v.splitn(2, ',');
                if let (Some(t), Some(a)) = (it.next().and_then(|s| s.parse::<f64>().ok()),
                                              it.next()) {
                    ganchos.push(Gancho::Zoom(t, a.to_string()));
                }
            }
        }
        "--gancho-foot-det" => {
                // formato: S,preco_micros,ini_ms  (ex.: 12,90000000000,1500)
                if let Some((a, (b, c))) = args.get(i + 1)
                    .and_then(|x| {
                        let mut it = x.splitn(3, ',');
                        match (it.next(), it.next(), it.next()) {
                            (Some(a), Some(b), Some(c)) => {
                                a.parse::<f64>().ok()
                                    .map(|a| (a, (b.to_string(), c.to_string())))
                            }
                            _ => None,
                        }
                    })
                {
                    ganchos.push(Gancho::FootDet(a, b, c));
                }
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    ganchos.sort_by_key(|g| match g {
        Gancho::Iniciar(t) | Gancho::Parar(t) | Gancho::FootDet(t, _, _)
        | Gancho::Zoom(t, _) | Gancho::Evento(t, _) => *t as i64,
        Gancho::Carregar(t, _) => *t as i64,
    });
    for g in ganchos {
        let estado2 = estado.clone();
        std::thread::spawn(move || {
            match g {
                Gancho::Iniciar(t) => {
                    std::thread::sleep(Duration::from_secs_f64(t));
                    let mut st = estado2.lock().unwrap();
                    let _ = cmd_ao_vivo_iniciar(&mut st, None, 90.0, "BTCUSDT");
                }
                Gancho::Parar(t) => {
                    std::thread::sleep(Duration::from_secs_f64(t));
                    let mut st = estado2.lock().unwrap();
                    parar_vivo(&mut st);
                }
                Gancho::Carregar(t, p) => {
                    std::thread::sleep(Duration::from_secs_f64(t));
                    let mut st = estado2.lock().unwrap();
                    let _ = cmd_carregar(&mut st, &p);
                }
                Gancho::Evento(t, acao) => {
                    std::thread::sleep(Duration::from_secs_f64(t));
                    // EVENTOS SINTÉTICOS explícitos nos elementos da UI
                    // (roda, arrasto, movimento): percorrem os MESMOS
                    // listeners registrados dos ponteiros reais. Sem
                    // Computer Use não há ponteiro nativo nesta janela;
                    // a alternativa é explícita, nunca um gancho direto
                    // que pula os listeners.
                    let js = match acao.as_str() {
                        "wheel-in" => "var b=document.getElementById('ch-candles'),r=b.getBoundingClientRect();b.dispatchEvent(new WheelEvent('wheel',{deltaY:-100,clientX:r.left+r.width/2,clientY:r.top+r.height/2,cancelable:true,bubbles:true}));".to_string(),
                        "wheel-out" => "var b=document.getElementById('ch-candles'),r=b.getBoundingClientRect();b.dispatchEvent(new WheelEvent('wheel',{deltaY:100,clientX:r.left+r.width/2,clientY:r.top+r.height/2,cancelable:true,bubbles:true}));".to_string(),
                        _ if acao.starts_with("move:") => {
                            let f: f64 = acao[5..].parse().unwrap_or(0.5);
                            format!("var b=document.getElementById('ch-candles'),r=b.getBoundingClientRect();b.dispatchEvent(new MouseEvent('mousemove',{{clientX:r.left+r.width*{f},clientY:r.top+r.height/2,bubbles:true}}));")
                        }
                        _ if acao.starts_with("drag:") => {
                            let dx: f64 = acao[5..].parse().unwrap_or(0.0);
                            format!("var b=document.getElementById('ch-candles'),r=b.getBoundingClientRect(),cx=r.left+r.width/2,cy=r.top+r.height/2;\
                                     b.dispatchEvent(new MouseEvent('mousedown',{{clientX:cx,clientY:cy,bubbles:true}}));\
                                     dispatchEvent(new MouseEvent('mousemove',{{clientX:cx+{dx},clientY:cy,bubbles:true}}));\
                                     dispatchEvent(new MouseEvent('mouseup',{{clientX:cx+{dx},clientY:cy,bubbles:true}}));")
                        }
                        "scrollfoot" => "var s=document.getElementById('sec-foot'); var m=document.querySelector('main'); if (s && m) { m.scrollTop = Math.max(0, s.offsetTop - 8); } var g=document.querySelector('.foot-grid'); if (g) { g.scrollTop = 0; }".to_string(),
                        _ if acao.starts_with("per:") => {
                            // troca de período pelo MESMO handler do seletor
                            // (onchange real), para evidência de C8 com recorte
                            let p = acao[4..].to_string();
                            format!("var s=document.getElementById('sel-periodo'); s.value='{p}'; s.dispatchEvent(new Event('change'));")
                        },
                        "gridtop" => "var g=document.querySelector('.foot-grid');var m=document.querySelector('main');if(g&&m){m.scrollTop += g.getBoundingClientRect().top - 4;}".to_string(),
                        "redhead" => "document.querySelectorAll('.foot thead th').forEach(function(t){t.style.background='red';t.style.color='white';});".to_string(),
                        "nosticky" => "document.querySelectorAll('.foot thead th').forEach(function(t){t.style.position='relative';});".to_string(),
                        "footstate" => "(function(){var h=document.querySelector('h1');var s0=document.getElementById('sec-foot');var s=document.getElementById('dbg-span');if(!s){s=document.createElement('span');s.id='dbg-span';s.style.cssText='color:#58a6ff;font-size:11px;margin-left:12px';h.appendChild(s);}setInterval(function(){var g=document.querySelector('.foot-grid');var m=document.querySelector('main');var t=document.querySelector('.foot thead th');var th0=document.querySelector('.foot thead th');var cs=th0?getComputedStyle(th0):null;var oh=document.querySelector('.foot thead');s.textContent='dbg disp='+(cs?cs.display+' vis='+(cs.visibility||'-')+' op='+(cs.opacity||'-'):'-')+' oh='+(oh?oh.outerHTML.slice(0,90):'-');},100);})();".to_string(),
                        _ if acao.starts_with("btn:") => {
                            let id = acao[4..].to_string();
                            format!("var b=document.getElementById('{id}'); if (b) b.click();")
                        }
                        "dumpvis" => "var f=function(id){var e=document.getElementById(id);return e?getComputedStyle(e).display:'?';};setInterval(function(){var d=document.getElementById('zoom-chip');if(d){d.textContent='dumpvis tela='+telaAtual().id+' janelas='+document.querySelectorAll('#painel .janela').length+' foot='+f('sec-foot')+' foot visivel='+visivel('foot');}},100);".to_string(),

                        _ => "".to_string(),
                    };
                    if !js.is_empty() {
                        if let Some(app) = APP_HANDLE.get() {
                            if let Some(w) = app.get_webview_window("main") {
                                let _ = w.eval(&format!(
                                    "(function() {{ try {{ {js}; }} catch (e) {{}} }})();"));
                            }
                        }
                    }
                }
                Gancho::Zoom(t, acao) => {
                    std::thread::sleep(Duration::from_secs_f64(t));
                    // MESMAS funções nomedadas dos botões da UI (zoomPor,
                    // deslocarPor, irAoFim, tooltipEm); sem Computer Use
                    // não há clique de ponteiro em janela nativa.
                    let js = match acao.as_str() {
                        "zoomin" => "zoomPor(0.5)".to_string(),
                        "zoomout" => "zoomPor(2)".to_string(),
                        "pan-esq" =>
                            "var tr=trechoAtual(e_ultimo); if (tr) deslocarPor(-(tr[1]-tr[0])/4);".to_string(),
                        "pan-dir" =>
                            "var tr=trechoAtual(e_ultimo); if (tr) deslocarPor((tr[1]-tr[0])/4);".to_string(),
                        "fim" => "irAoFim()".to_string(),
                        _ if acao.starts_with("tooltip:") => {
                            let ini: i64 = acao[8..].parse().unwrap_or(0);
                            format!("tooltipEm({ini})")
                        }
                        _ => "".to_string(),
                    };
                    if !js.is_empty() {
                        if let Some(app) = APP_HANDLE.get() {
                            if let Some(w) = app.get_webview_window("main") {
                                let _ = w.eval(&format!(
                                    "(function() {{ try {{ {js}; }} catch (e) {{}} }})();"));
                            }
                        }
                    }
                }
                Gancho::FootDet(t, p, ini) => {
                    std::thread::sleep(Duration::from_secs_f64(t));
                    // handler REAL da janela: mesmo listener de clique
                    if let Some(app) = APP_HANDLE.get() {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.eval(&format!(
                                "(function() {{ \
                                 var d = document.getElementById('foot-det'); \
                                 if (typeof mostrarDetalheCelula !== 'function') {{ \
                                   if (d) d.textContent = 'gancho: handler ausente'; return; }} \
                                 try {{ mostrarDetalheCelula('{}', '{}'); }} \
                                 catch (e) {{ if (d) d.textContent = 'gancho: ' + e; }} \
                                 if (d && d.textContent.indexOf('clique numa célula') === 0) \
                                   d.textContent = 'gancho: célula não encontrada na janela'; \
                                 var sf = document.getElementById('sec-foot'); \
                                 if (sf) sf.scrollIntoView({{block: 'start'}}); \
                                 window.addEventListener('resize', function () {{ \
                                   var s2 = document.getElementById('sec-foot'); \
                                   if (s2) s2.scrollIntoView({{block: 'start'}}); \
                                 }}); \
                                 }})();", p, ini));
                        }
                    }
                }
            }
        });
    }

    let auto_load = auto.clone();
    let estado_setup = estado.clone();
    tauri::Builder::default()
        .manage(estado)
        .manage(profit::Pregao::default())
        .setup(move |app| {
            let _ = APP_HANDLE.set(app.handle().clone());
            if let (Some(pasta), Some(_)) = (&auto_load, app.get_webview_window("main")) {
                let mut st = estado_setup.lock().unwrap();
                let _ = carregar_no_estado(&mut st, pasta);
            }
            Ok(())
        })
        .manage(auto_troca)
        .manage(visao)
        .manage(ao_vivo)
        .on_window_event(|win, ev| {
            // r55: janela solta fechada pelo usuário: a tela principal põe
            // os painéis dela de volta. Só a janela principal encerra a
            // captura e leva as soltas junto.
            if win.label() != "main" {
                if matches!(ev, tauri::WindowEvent::Destroyed) && win.label().starts_with("solta-") {
                    let _ = win.app_handle().emit_to("main", "solta-fechada", win.label().to_string());
                }
                return;
            }
            if matches!(ev, tauri::WindowEvent::CloseRequested { .. }) {
                for (label, w) in win.app_handle().webview_windows() {
                    if label.starts_with("solta-") {
                        let _ = w.destroy();
                    }
                }
            }
            // fechar a janela encerra a captura com segurança: fita
            // preservada, processo morto e esperado
            if matches!(ev,
                tauri::WindowEvent::CloseRequested { .. }
                | tauri::WindowEvent::Destroyed)
            {
                if let Some(st) = win.app_handle().try_state::<Arc<Mutex<EstadoFeed>>>() {
                    if let Ok(mut s) = st.lock() {
                        if let Some(v) = s.vivo.as_mut() {
                            v.parado = true;
                            if let Some(mut c) = v.child.take() {
                                profit::encerrar(&mut c);
                            }
                            if v.incompleto.is_none() {
                                v.incompleto = Some(!captura_completa(&v.dir));
                            }
                        }
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            mesa_carregar,
            mesa_set_fluxo,
            mesa_publicar_tela,
            mesa_cotacoes,
            mesa_fita_abas,
            mesa_estado,
            mesa_pausar,
            mesa_retomar,
            mesa_passo,
            mesa_velocidade,
            mesa_ir_para,
            mesa_ordem_propor,
            mesa_ordem_aprovar,
            mesa_ordem_recusar,
            mesa_ordem_cancelar,
            mesa_ordem_zerar,
            mesa_ordem_limites,
            mesa_set_periodo,
            mesa_set_dom_passo,
            mesa_dom_centro,
            mesa_agente_modo,
            mesa_agente_limites,
            mesa_agente_parar,
            mesa_set_fita_filtro,
            mesa_set_range,
            mesa_set_renko,
            mesa_exportar,
            mesa_set_calor,
            mesa_backtest,
            mesa_set_alertas,
            repouso_nivel,
            mesa_config,
            mesa_ao_vivo_parar,
            mesa_ao_vivo_iniciar,
            mesa_chave_situacao,
            mesa_chave_guardar,
            mesa_chave_apagar,
            mesa_pregao_pedir,
            mesa_pregao_situacao,
            mesa_pregao_cancelar,
            mesa_soltas,
            mesa_soltas_geo,
            mesa_solta_frente,
        ])
        .run(tauri::generate_context!())
        .expect("wt-mesa: executar");
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn solta_pedido_confere_rotulo_paineis_e_numeros() {
        let base = || SoltaPedido { label: "solta-ab12".into(), titulo: "Livro\u{7}".into(),
            abas: vec!["livro".into(), "fita".into()], ativa: "fita".into(),
            x: 100.0, y: 50.0, w: 600.0, h: 400.0 };
        let (abas, ativa, titulo, x, y, w, h) = limpar_solta(&base()).unwrap();
        assert_eq!(abas, vec!["livro", "fita"]);
        assert_eq!(ativa, "fita");
        assert_eq!(titulo, "Livro");
        assert_eq!((x, y, w, h), (100.0, 50.0, 600.0, 400.0));
        let mut p = base(); p.label = "main".into(); assert!(limpar_solta(&p).is_none());
        let mut p = base(); p.label = "solta-a/b".into(); assert!(limpar_solta(&p).is_none());
        let mut p = base(); p.label = "solta-".into(); assert!(limpar_solta(&p).is_none());
        let mut p = base(); p.abas = vec![]; assert!(limpar_solta(&p).is_none());
        let mut p = base(); p.abas = vec!["Livro".into()]; assert!(limpar_solta(&p).is_none());
        let mut p = base(); p.abas = vec!["x\"});alert(1);//".into()]; assert!(limpar_solta(&p).is_none());
        let mut p = base(); p.ativa = "dom".into(); assert_eq!(limpar_solta(&p).unwrap().1, "livro");
        let mut p = base(); p.w = f64::NAN; p.h = 5.0; p.x = 1e9;
        let l = limpar_solta(&p).unwrap();
        assert_eq!((l.3, l.5, l.6), (20000.0, 640.0, 160.0));
    }

    #[test]
    fn utc_formata_epoch_ms() {
        // 2026-12-12T15:19:02Z = 1797088742000 ms (referência da sessão real)
        assert_eq!(utc_hms_millis(1_797_088_742_000), "2026-12-12 15:19:02.000");
        assert_eq!(utc_hms_millis(0), "1970-01-01 00:00:00.000");
    }

    #[test]
    fn portao_bloqueia_sessao_incompleta() {
        let fita = vec![
            json!({"tipo": "snapshot", "last_update_id": 1, "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]}),
            json!({"tipo": "depth", "received_local_ms": 10, "raw": {}}),
        ];
        let meta = json!({"mensagens": 2, "depths": 1, "trades": 0, "snapshots": 1});
        let motivos = wt_core::fita_mesa::validar_sessao(&fita, &meta);
        assert!(motivos.iter().any(|m| m.contains("fim_coleta")));
        assert!(motivos.iter().any(|m| m.contains("metadados incompletos")));
    }

    #[test]
    fn agressor_pela_marca_m() {
        let v = json!({"tipo": "trade", "received_local_ms": 5,
                       "raw": {"e": "trade", "t": 1, "p": "90000.00", "q": "0.00100000", "m": true}});
        let (s, _) = carregar_sessao_na_memoria(&[v]).unwrap();
        assert_eq!(s.negocios[0].agressor, "sell");
        assert_eq!(s.negocios[0].saldo_venda_sats, 100_000);
    }

    fn carregar_sessao_na_memoria(fita: &[Value]) -> Option<(SessaoCarregada, Vec<String>)> {
        // Reaproveita a mesma lógica de carga sem disco: grava em pasta temporária.
        let dir = std::env::temp_dir().join(format!("wt-mesa-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
        let texto: String = fita.iter().map(|v| format!("{v}\n")).collect();
        std::fs::write(dir.join("fita-raw.jsonl"), texto).ok()?;
        carregar_sessao(dir.to_str()?).ok()
    }

    /// Sessão sintética VÁLIDA (portão limpo) em pasta nova: fita + meta
    /// coerentes com as contagens da própria fita.
    fn sessao_sintetica(nome: &str, linhas: &[Value]) -> std::path::PathBuf {
        // tudo em D: (target/test-tmp), nunca no C:
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("wt-mesa-test-{nome}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let texto: String = linhas.iter().map(|v| format!("{v}\n")).collect();
        std::fs::write(dir.join("fita-raw.jsonl"), texto).unwrap();
        let conta = |t: &str| linhas.iter()
            .filter(|v| v.get("tipo").and_then(|x| x.as_str()) == Some(t)).count();
        let horas: Vec<i64> = linhas.iter().filter_map(hora_linha).collect();
        let meta = json!({
            "inicio_ms": horas.iter().min().copied().unwrap_or(0),
            "fim_coleta_ms": horas.iter().max().copied().unwrap_or(0),
            "duracao_ms": horas.iter().max().copied().unwrap_or(0)
                - horas.iter().min().copied().unwrap_or(0),
            "mensagens": conta("depth") + conta("trade") + conta("snapshot"),
            "depths": conta("depth"),
            "trades": conta("trade"),
            "snapshots": conta("snapshot"),
        });
        std::fs::write(dir.join("captura.json"), meta.to_string()).unwrap();
        dir
    }

    fn trade(linha_t: i64, hora: i64, p: &str, q: &str, m: Option<bool>) -> Value {
        let mut raw = json!({"e": "trade", "t": linha_t, "p": p, "q": q});
        match m {
            Some(b) => raw["m"] = json!(b),
            None => {}
        }
        json!({"tipo": "trade", "received_local_ms": hora, "raw": raw})
    }

    fn snapshot(linha_t: i64) -> Value {
        json!({"tipo": "snapshot", "received_local_ms": linha_t, "last_update_id": 1,
               "bids": [["90000.00", "1.0"]], "asks": [["90001.00", "1.0"]]})
    }

    fn estado_com(pasta: &std::path::Path) -> EstadoFeed {
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, pasta.to_str().unwrap()).unwrap();
        st
    }

    #[test]
    fn formato_btc_com_sinal_sem_truncar() {
        assert_eq!(btc_signed(-550_232_000), "-5.50232"); // 2,17555 − 7,67787
        assert_eq!(btc_signed(217_555_000), "2.17555");
        assert_eq!(btc_signed(0), "0");
        assert_eq!(btc_fmt(1), "0.00000001"); // 1 sat não vira zero
        assert_eq!(btc_signed(-1), "-0.00000001");
        assert_eq!(btc_fmt(100_000_000), "1");
    }

    #[test]
    fn passo_avanca_um_evento_com_horarios_iguais() {
        let dir = sessao_sintetica("passo", &[
            snapshot(1000),
            trade(1, 1010, "90000.50", "0.50000000", Some(false)),
            trade(2, 1010, "90000.50", "0.25000000", Some(true)), // MESMA hora
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let mut st = estado_com(&dir);
        assert!(st.bloqueios.is_empty(), "{:?}", st.bloqueios);
        cmd_passo(&mut st).unwrap(); // snapshot
        tick(&mut st, Instant::now());
        assert_eq!(st.pos, 1);
        cmd_passo(&mut st).unwrap(); // trade 1 (hora 1010)
        tick(&mut st, Instant::now());
        assert_eq!(st.pos, 2, "passo avança exatamente um evento");
        assert_eq!(st.tempo_replay_ms, 0, "passo não avança o relógio");
        cmd_passo(&mut st).unwrap(); // trade 2, mesma hora do anterior
        tick(&mut st, Instant::now());
        assert_eq!(st.pos, 3, "horários iguais não causam pulo");
    }

    #[test]
    fn pausa_congela_relógio_e_retomada_nao_pula() {
        let dir = sessao_sintetica("pausa", &[
            snapshot(1000),
            trade(1, 1500, "90000.50", "0.50000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let mut st = estado_com(&dir);
        st.velocidade_pct = 100;
        let t0 = Instant::now();
        tick(&mut st, t0); // base=1000, tempo=0; trade em 1500 não cabe ainda
        assert_eq!(st.pos, 1);
        cmd_pausar(&mut st);
        tick(&mut st, t0 + Duration::from_secs(60));
        assert_eq!(st.tempo_replay_ms, 0, "pausado: relógio não avança");
        assert_eq!(st.pos, 1, "pausado: nenhum evento avança");
        cmd_retomar(&mut st); // ultimo_tick resetado: sem pulo de 60 s
        let t1 = Instant::now();
        tick(&mut st, t1);
        assert!(st.tempo_replay_ms <= 500, "retomada não pula relógio");
    }

    #[test]
    fn relógio_nao_avança_além_do_fim_da_fita() {
        let dir = sessao_sintetica("fim", &[
            snapshot(1000),
            trade(1, 1200, "90000.50", "0.50000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let mut st = estado_com(&dir);
        st.velocidade_pct = 10_000;
        st.tempo_replay_ms = 10_000; // relógio virtual já adiantado
        tick(&mut st, Instant::now());
        assert!(st.terminou);
        let antes = st.tempo_replay_ms;
        tick(&mut st, Instant::now() + Duration::from_secs(3600));
        assert_eq!(st.tempo_replay_ms, antes, "fim da fita: relógio parado");
        assert!(antes <= 2000 - 1000, "teto = maior horário da fita");
    }

    #[test]
    fn troca_de_sessao_falhas_limpa_estado_antigo() {
        let dir = sessao_sintetica("troca", &[
            snapshot(1000),
            trade(1, 1010, "90000.50", "0.50000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let mut st = estado_com(&dir);
        st.velocidade_pct = 10_000;
        for _ in 0..10 {
            tick(&mut st, Instant::now());
        }
        assert!(st.sessao.is_some());
        // Troca para pasta inexistente: estado limpo, sem cotação antiga.
        carregar_no_estado(&mut st, "pasta-que-nao-existe").unwrap();
        assert!(st.sessao.is_none(), "falha na troca não mantém cotação");
        assert_eq!(st.pos, 0);
        assert!(st.bloqueios.iter().any(|m| m.contains("troca de sessão")));
    }

    #[test]
    fn duplicata_exata_nao_soma_saldo() {
        let dir = sessao_sintetica("duplicata", &[
            snapshot(1000),
            trade(1, 1010, "90000.50", "0.50000000", Some(false)),
            trade(1, 1011, "90000.50", "0.50000000", Some(false)), // reenvio exato
            trade(2, 1012, "90000.50", "0.25000000", Some(true)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let (s, bloqueios) = carregar_sessao(dir.to_str().unwrap()).unwrap();
        assert!(bloqueios.is_empty(), "{:?}", bloqueios);
        assert_eq!(s.negocios.len(), 3); // a fita mostra o reenvio (3 linhas de trade)
        let ultimo = s.negocios.last().unwrap();
        assert_eq!(ultimo.saldo_compra_sats, 50_000_000, "reenvio não soma");
        assert_eq!(ultimo.saldo_venda_sats, 25_000_000);
    }

    #[test]
    fn campo_numerico_invalido_bloqueia_sessao() {
        let dir = sessao_sintetica("invalido", &[
            snapshot(1000),
            trade(1, 1010, "abc", "0.50000000", Some(false)), // p inválido
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let (_, bloqueios) = carregar_sessao(dir.to_str().unwrap()).unwrap();
        assert!(bloqueios.iter().any(|m| m.contains("numérico")), "{:?}", bloqueios);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        assert!(st.sessao.is_none(), "campo inválido não exibe cotação");
    }

    #[test]
    fn contrato_fim_coleta_e_mensagens() {
        // (a) dois fim_coleta: bloqueia
        let dir = sessao_sintetica("fim-dup", &[
            snapshot(1000),
            trade(1, 1010, "90000.50", "0.50000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
            json!({"tipo": "fim_coleta", "received_local_ms": 2100}),
        ]);
        let (_, b) = carregar_sessao(dir.to_str().unwrap()).unwrap();
        assert!(b.iter().any(|m| m.contains("2 linhas")), "{:?}", b);
        // (b) fim_coleta não terminal: bloqueia
        let dir = sessao_sintetica("fim-meio", &[
            snapshot(1000),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
            trade(1, 2100, "90000.50", "0.50000000", Some(false)),
        ]);
        let (_, b) = carregar_sessao(dir.to_str().unwrap()).unwrap();
        assert!(b.iter().any(|m| m.contains("não é terminal")), "{:?}", b);
        // (c) preço zero: bloqueia (preço positivo)
        let dir = sessao_sintetica("preco-zero", &[
            snapshot(1000),
            trade(1, 1010, "0.00", "0.50000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let (_, b) = carregar_sessao(dir.to_str().unwrap()).unwrap();
        assert!(b.iter().any(|m| m.contains("numérico")), "{:?}", b);
        // (d) mensagens fora do contrato: bloqueia
        let dir = sessao_sintetica("mensagens", &[
            snapshot(1000),
            trade(1, 1010, "90000.50", "0.50000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let meta_path = dir.join("captura.json");
        let mut meta: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&meta_path).unwrap()).unwrap();
        meta["mensagens"] = json!(99);
        std::fs::write(&meta_path, meta.to_string()).unwrap();
        let (_, b) = carregar_sessao(dir.to_str().unwrap()).unwrap();
        assert!(b.iter().any(|m| m.contains("mensagens")), "{:?}", b);
    }

    fn conflita_bloqueios(nome: &str, p2: &str, q2: &str, m2: Option<bool>) -> Vec<String> {
        let dir = sessao_sintetica(nome, &[
            snapshot(1000),
            trade(7, 1500, "90000.00", "0.10000000", Some(false)),
            trade(7, 1600, p2, q2, m2),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        carregar_sessao(dir.to_str().unwrap()).unwrap().1
    }

    #[test]
    fn ids_conflitantes_bloqueiam_sessao() {
        // Mesmo `t` com conteúdo diferente NÃO são dois negócios: a sessão
        // conflante bloqueia com motivo e linha, antes de exibir qualquer
        // dado (variações de preço, quantidade e lado).
        for (nome, p2, q2, m2) in [
            ("conflito-preco", "90002.00", "0.10000000", Some(false)),
            ("conflito-qtd", "90000.00", "0.20000000", Some(false)),
            ("conflito-lado", "90000.00", "0.10000000", Some(true)),
        ] {
            let bloqueios = conflita_bloqueios(nome, p2, q2, m2);
            assert!(!bloqueios.is_empty(), "{nome} não bloqueou");
            assert!(
                bloqueios.iter().any(|m| m.contains("conflita") && m.contains("linha 3")),
                "{nome}: {bloqueios:?}");
        }
        // Reenvio EQUIVALENTE (preço/quantidade/lado normalizados iguais)
        // conta uma única vez, mesmo com hora de recepção diferente.
        let dir = sessao_sintetica("reenvio-equivalente", &[
            snapshot(1000),
            trade(7, 1500, "90000.00", "0.10000000", Some(false)),
            trade(7, 1600, "90000.00", "0.10000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let (s, bloqueios) = carregar_sessao(dir.to_str().unwrap()).unwrap();
        assert!(bloqueios.is_empty(), "{bloqueios:?}");
        let contam: Vec<&LinhaNegocio> = s.negocios.iter().filter(|n| n.conta).collect();
        assert_eq!(contam.len(), 1, "reenvio equivalente conta uma vez");
        assert_eq!(contam[0].saldo_compra_sats, 10_000_000);
    }

    #[test]
    fn fim_coleta_hora_contra_meta_e_eventos() {
        // Hora do fim_coleta na fita deve bater com a meta.
        let dir = sessao_sintetica("fim-meta", &[
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let arq = dir.join("captura.json");
        let mut meta: Value =
            serde_json::from_str(&std::fs::read_to_string(&arq).unwrap()).unwrap();
        meta["fim_coleta_ms"] = json!(9999);
        std::fs::write(&arq, meta.to_string()).unwrap();
        let (_, bloqueios) = carregar_sessao(dir.to_str().unwrap()).unwrap();
        assert!(bloqueios.iter().any(|m| m.contains("divergente da meta")),
                "{bloqueios:?}");
        // Fim não pode anteceder o último evento processado.
        let dir2 = sessao_sintetica("fim-antigo", &[
            snapshot(1000),
            trade(1, 5000, "90000.00", "0.10000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let (_, bloqueios2) = carregar_sessao(dir2.to_str().unwrap()).unwrap();
        assert!(bloqueios2.iter().any(|m| m.contains("anterior ao último evento")),
                "{bloqueios2:?}");
    }

    #[test]
    fn vwap_serie_cumulativa_sem_futuro() {
        let dir = sessao_sintetica("serie", &[
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)),
            trade(2, 2000, "90002.00", "0.30000000", Some(true)),
            trade(2, 2100, "90002.00", "0.30000000", Some(true)), // reenvio
            trade(3, 2600, "90001.00", "0.10000000", None),
            json!({"tipo": "fim_coleta", "received_local_ms": 9000}),
        ]);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        for _ in 0..3 {
            cmd_passo(&mut st).unwrap();
            tick(&mut st, Instant::now());
        }
        assert_eq!(st.metricas.vwap_serie.len(), 2, "reenvio não entra na série");
        assert_eq!(st.metricas.vwap_serie[0].0, 1500);
        assert_eq!(st.metricas.vwap_serie[1].0, 2000);
        assert_eq!(st.metricas.vwap_serie[1].1,
                   (st.metricas.vwap_num / st.metricas.vwap_den) as i64,
                   "último ponto = VWAP cumulativo do instante");
        cmd_passo(&mut st).unwrap(); // reenvio
        tick(&mut st, Instant::now());
        assert_eq!(st.metricas.vwap_serie.len(), 2);
        cmd_passo(&mut st).unwrap(); // desconhecido entra
        tick(&mut st, Instant::now());
        assert_eq!(st.metricas.vwap_serie.len(), 3);
        assert_eq!(st.metricas.vwap_serie[2].0, 2600);
        let e = estado_json(&st);
        assert_eq!(e["metricas"]["vwap_serie"].as_array().unwrap().len(), 3);
        // r31: desvio nos mesmos instantes; 0,1 a 90000 e 0,3 a 90002:
        // média 90001,5 e variância 0,75 → σ = 0,866025 USDT
        let d = &st.metricas.vwap_desvio_serie;
        assert_eq!(d.iter().map(|x| x.0).collect::<Vec<_>>(), vec![1500, 2000, 2600]);
        assert_eq!(d[0].1, 0);
        assert_eq!(d[1].1, 866_025);
        assert_eq!(e["metricas"]["vwap_desvio_serie"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn ordem_simulada_so_executa_depois_de_aprovada_e_pela_fita() {
        let linhas = [
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.60000000", Some(true)),  // venda agressora
            trade(2, 2000, "90000.00", "0.60000000", Some(true)),
            trade(3, 2600, "90000.00", "0.30000000", None),        // agressor desconhecido
            json!({"tipo": "fim_coleta", "received_local_ms": 9000}),
        ];
        let dir = sessao_sintetica("ordens-sim", &linhas);
        let mut st = estado_com(&dir);
        processar_proxima(&mut st); // snapshot: 1,0 BTC na compra em 90000
        let pedido = ordens::Pedido { lado: "compra".into(), qtd_sats: 20_000_000,
                                      tipo: ordens::Tipo::Limite,
                                      preco_micros: Some(90_000_000_000) };
        let id = st.ordens.propor(&pedido).unwrap();
        // sem aprovação: a fita passa e nada executa
        let mut sem = estado_com(&dir);
        processar_proxima(&mut sem);
        sem.ordens.propor(&pedido).unwrap();
        while processar_proxima(&mut sem) {}
        assert_eq!(estado_json(&sem)["ordens_sim"]["posicao_sats"], 0);
        assert_eq!(estado_json(&sem)["ordens_sim"]["aguardando"], 1);
        // aprovada: entra no fim da fila (1,0 BTC na frente)
        st.ordens.aprovar(id).unwrap();
        processar_proxima(&mut st); // 0,6 vendido: só fila
        assert_eq!(estado_json(&st)["ordens_sim"]["posicao_sats"], 0);
        processar_proxima(&mut st); // mais 0,6: 0,4 de fila e 0,2 nossos
        let e = estado_json(&st);
        assert_eq!(e["ordens_sim"]["posicao_sats"], 20_000_000);
        assert_eq!(e["ordens_sim"]["simulado"], true);
        assert_eq!(e["ordens_sim"]["execucoes"][0]["preco_micros"], 90_000_000_000i64);
        // voltar no tempo zera o simulador (não desfaz execução: recomeça)
        cmd_ir_para(&mut st, 1000).unwrap();
        let e = estado_json(&st);
        assert_eq!(e["ordens_sim"]["posicao_sats"], 0);
        assert!(e["ordens_sim"]["propostas"].as_array().unwrap().is_empty());
    }

    #[test]
    fn agente_pela_fila_da_sessao() {
        use std::io::Write;
        let dir = sessao_sintetica("agente-fila", &[
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.60000000", Some(true)),
            json!({"tipo": "fim_coleta", "received_local_ms": 9000}),
        ]);
        let fila = dir.join(agente::PEDIDOS);
        std::fs::write(&fila, "{\"id\":\"antigo\"}\n").unwrap();
        let mut st = estado_com(&dir);
        processar_proxima(&mut st);
        let t = 2_000_000_000_000i64;
        agente_ciclo(&mut st, t);
        assert_eq!(st.agente.pasta(), Some(dir.as_path()));
        let pedido = |id: &str, extra: &str| format!(
            "{{\"id\":\"{id}\",\"acao\":\"ordem\",\"simbolo\":\"BTCUSDT\",\"lado\":\"compra\",\"qtd_sats\":10000000,\
             \"razao\":\"teste\",\"dados\":{{}},\"enviado_ms\":{t}{extra}}}\n");
        let mut f = std::fs::OpenOptions::new().append(true).open(&fila).unwrap();
        f.write_all(pedido("p1", ",\"tipo\":\"limite\",\"preco_micros\":89990000000").as_bytes()).unwrap();
        agente_ciclo(&mut st, t + 300);
        let e = estado_json(&st);
        let reg = e["agente"]["registro"].as_array().unwrap();
        assert_eq!(reg.len(), 1, "a linha de antes da sessão não vale: {reg:?}");
        assert_eq!(reg[0]["decisao"], "aguardando aprovação do operador");
        assert_eq!(e["ordens_sim"]["aguardando"], 1);
        let resp: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(agente::RESPOSTA)).unwrap()).unwrap();
        assert_eq!(resp["modo"], "aprovacao");
        assert_eq!(resp["registro"][0]["pedido"], "p1");
        // só a tela liga o modo autônomo; daí o pedido vai direto
        cmd_agente_modo(&mut st, true, t + 400).unwrap();
        f.write_all(pedido("p2", ",\"tipo\":\"limite\",\"preco_micros\":89980000000").as_bytes()).unwrap();
        agente_ciclo(&mut st, t + 700);
        let e = estado_json(&st);
        assert_eq!(e["agente"]["registro"][0]["decisao"], "enviada ao simulador sozinho (dentro dos limites)");
        assert_eq!(e["agente"]["modo"], "autonomo");
        // parada geral: desliga, cancela e recusa o que esperava
        let r = cmd_agente_parar(&mut st);
        assert_eq!(r["propostas_recusadas"], 1);
        assert_eq!(r["canceladas"], 1);
        let e = estado_json(&st);
        assert_eq!(e["agente"]["autonomo"], false);
        assert_eq!(e["agente"]["desligado_motivo"], "parada geral");
        // voltar no tempo desliga de novo
        processar_proxima(&mut st);
        cmd_agente_modo(&mut st, true, t + 800).unwrap();
        cmd_ir_para(&mut st, 1000).unwrap();
        assert!(!st.agente.autonomo);
        assert!(st.agente.desligado.as_deref().unwrap().contains("volta no tempo"));
        // fim da gravação: não liga
        while processar_proxima(&mut st) {}
        st.terminou = true;
        assert!(cmd_agente_modo(&mut st, true, t + 900).unwrap_err().contains("fim da gravação"));
    }

    #[test]
    fn forca_de_agressao_segue_as_opcoes_da_tela() {
        let dir = sessao_sintetica("fluxo", &[
            snapshot(1000),
            trade(1, 1010, "90000.50", "0.50000000", Some(false)),
            trade(2, 1500, "90000.50", "0.25000000", Some(true)),
            trade(3, 2100, "90001.00", "0.10000000", Some(false)),
            trade(4, 2200, "90001.00", "1.00000000", None), // desconhecido
            json!({"tipo": "fim_coleta", "received_local_ms": 3000}),
        ]);
        let mut st = estado_com(&dir);
        assert!(st.bloqueios.is_empty(), "{:?}", st.bloqueios);
        for _ in 0..6 { processar_proxima(&mut st); }
        let e = estado_json(&st);
        let v = e["metricas"]["velas"].as_array().unwrap();
        assert_eq!(v.len(), 2, "{v:?}");
        // padrão: quantidade, automático (diário em velas de 1 s); na
        // mesma data é igual ao saldo antigo da sessão
        assert_eq!(e["metricas"]["fluxo_op"]["acumulo"], "automatico");
        assert_eq!(e["metricas"]["fluxo_op"]["acumulo_efetivo"], "diario");
        assert_eq!(v[1]["fluxo"]["acum"].as_f64().unwrap() as i64, v[1]["saldo_acum_sats"].as_i64().unwrap());
        assert_eq!(v[0]["n_buy"], 1);
        assert_eq!(v[0]["n_sell"], 1);
        assert_eq!(v[0]["fin_buy_micros"], 45_000_250_000i64);
        assert_eq!(v[1]["n_buy"], 1);
        assert_eq!(v[1]["n_sell"], 0, "desconhecido fora dos lados");
        st.fluxo_op = fluxo_opcoes("negocios", "diario", "aritmetica", 2).unwrap();
        let e = estado_json(&st);
        let v = e["metricas"]["velas"].as_array().unwrap();
        assert_eq!(v[0]["fluxo"]["acum"], 0.0);
        assert_eq!(v[1]["fluxo"]["acum"], 1.0);
        assert!(v[0]["fluxo"]["ms"].is_null());
        assert_eq!(v[1]["fluxo"]["ms"], 0.5);
        assert_eq!(e["metricas"]["fluxo_op"]["media_n"], 2);
        assert_eq!(e["metricas"]["fluxo_op"]["fuso_ms"], 0);
        let r = &e["metricas"]["resumo_sessao"];
        assert_eq!(r["abertura_micros"], 90_000_500_000i64);
        assert_eq!(r["ultimo_micros"], 90_001_000_000i64);
        assert_eq!(r["maximo_micros"], 90_001_000_000i64);
        assert_eq!(r["volume_sats"], 185_000_000);
        for (t, a, m, n) in [("x", "total", "", 0), ("quantidade", "semanal", "", 0),
                             ("quantidade", "total", "wilder", 1), ("quantidade", "total", "?", 9)] {
            assert!(fluxo_opcoes(t, a, m, n).is_err(), "{t} {a} {m} {n}");
        }
    }

    #[test]
    fn retrato_da_tela_vai_para_a_pasta_da_sessao() {
        let dir = sessao_sintetica("retrato", &[
            snapshot(1000),
            trade(1, 1010, "90000.50", "0.50000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 3000}),
        ]);
        let st = estado_com(&dir);
        let dest = publicar_tela(&st, &json!({"versao": 1, "niveis_micros": [90000000000i64]})).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&dest).unwrap()).unwrap();
        assert_eq!(v["niveis_micros"][0], 90_000_000_000i64);
        assert!(v["escrito_por"].as_str().unwrap().contains("só leitura"));
        assert!(!dir.join("agente-mesa.json.tmp").exists());
        assert!(publicar_tela(&st, &json!([1, 2])).is_err());
        let grande = json!({"x": "a".repeat(TELA_AGENTE_MAX + 1)});
        assert!(publicar_tela(&st, &grande).is_err());
        assert!(publicar_tela(&EstadoFeed::novo(), &json!({})).is_err());
        // a sessão continua válida com o arquivo novo na pasta
        let st2 = estado_com(&dir);
        assert!(st2.bloqueios.is_empty(), "{:?}", st2.bloqueios);
    }

    /// Gera o estado da tela de uma sessão gravada para os testes da página
    /// (fora do repositório). Uso: WT_SESSAO=<pasta> WT_ESTADO_SAIDA=<arq>
    /// [WT_FLUXO=tipo,acumulo,media,n] cargo test -- --ignored gerar_estado
    #[test]
    #[ignore]
    fn gerar_estado_para_testes_da_tela() {
        let pasta = std::env::var("WT_SESSAO").expect("WT_SESSAO");
        let saida = std::env::var("WT_ESTADO_SAIDA").expect("WT_ESTADO_SAIDA");
        let mut st = estado_com(std::path::Path::new(&pasta));
        assert!(st.bloqueios.is_empty(), "{:?}", st.bloqueios);
        if let Ok(f) = std::env::var("WT_FLUXO") {
            let p: Vec<&str> = f.split(',').collect();
            st.fluxo_op = fluxo_opcoes(p[0], p[1], p.get(2).copied().unwrap_or(""),
                                       p.get(3).and_then(|x| x.parse().ok()).unwrap_or(0)).unwrap();
        }
        let total = st.sessao.as_ref().unwrap().fita.len();
        for _ in 0..total + 1 { processar_proxima(&mut st); }
        std::fs::write(saida, estado_json(&st).to_string()).unwrap();
    }

    fn fita_doge() -> Vec<Value> {
        vec![
            json!({"tipo": "snapshot", "received_local_ms": 1000, "last_update_id": 1,
                   "bids": [["0.12344", "100000.0"]], "asks": [["0.12345", "100000.0"]]}),
            trade(1, 1500, "0.12345", "5000.0", Some(false)),
            trade(2, 2000, "0.12344", "3000.0", Some(true)),
            json!({"tipo": "fim_coleta", "received_local_ms": 9000}),
        ]
    }

    #[test]
    fn outro_ativo_na_mesa_com_passo_gravado() {
        let dir = sessao_sintetica("doge", &fita_doge());
        // sem passo de preço gravado: sessão bloqueada com o motivo
        let meta_txt = std::fs::read_to_string(dir.join("captura.json")).unwrap();
        let mut meta: Value = serde_json::from_str(&meta_txt).unwrap();
        meta["simbolo"] = json!("DOGEUSDT");
        std::fs::write(dir.join("captura.json"), meta.to_string()).unwrap();
        let mut st = EstadoFeed::novo();
        let _ = carregar_no_estado(&mut st, dir.to_str().unwrap());
        assert!(st.bloqueios.iter().any(|b| b.contains("passo de preço")), "{:?}", st.bloqueios);
        // com o passo: lê na grade de 0,00001
        meta["tick"] = json!("0.00001000");
        std::fs::write(dir.join("captura.json"), meta.to_string()).unwrap();
        let mut st = estado_com(&dir);
        assert!(st.bloqueios.is_empty(), "{:?}", st.bloqueios);
        while processar_proxima(&mut st) {}
        let e = estado_json(&st);
        assert_eq!(e["ativo"]["simbolo"], "DOGEUSDT");
        assert_eq!(e["ativo"]["base"], "DOGE");
        assert_eq!(e["ativo"]["tick_micros"], 10);
        assert_eq!(e["ativo"]["casas_preco"], 5);
        assert_eq!(e["dom"]["passo_micros"], dom::PASSO_PADRAO * 10);
        assert_eq!(st.metricas.n_contados, 2);
        // limites padrão: o valor de 1 BTC a 90 mil (~729 mil DOGE → 700 mil)
        assert_eq!(e["ordens_sim"]["base"], "DOGE");
        assert_eq!(e["ordens_sim"]["limites"]["max_ordem_sats"], 700_000i64 * 100_000_000);
        // volta no tempo mantém o ativo
        cmd_ir_para(&mut st, 1500).unwrap();
        assert_eq!(estado_json(&st)["ativo"]["simbolo"], "DOGEUSDT");
        // sessão BTC depois: tudo volta ao BTC
        let dir_btc = sessao_sintetica("doge-btc", &[
            snapshot(1000),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        carregar_no_estado(&mut st, dir_btc.to_str().unwrap()).unwrap();
        let e = estado_json(&st);
        assert_eq!(e["ativo"]["simbolo"], "BTCUSDT");
        assert_eq!(e["ordens_sim"]["limites"]["max_ordem_sats"], 100_000_000);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir_btc);
    }

    #[test]
    fn ao_vivo_so_le_a_fita_depois_do_ativo() {
        let dir = sessao_sintetica("vivo-doge", &fita_doge());
        let mut st = EstadoFeed::novo();
        let mut v = vivo_novo(dir.to_str().unwrap().to_string(), None);
        v.ativo_pendente = true;
        st.vivo = Some(v);
        vivo_ler_fita(&mut st);
        assert_eq!(st.vivo.as_ref().unwrap().linha, 0, "sem ativo.json nada é lido");
        std::fs::write(dir.join("ativo.json"),
                       json!({"simbolo": "DOGEUSDT", "tick": "0.00001000",
                              "base": "DOGE", "cotacao": "USDT"}).to_string()).unwrap();
        vivo_ler_fita(&mut st);
        assert!(st.vivo.as_ref().unwrap().linha > 0);
        assert_eq!(st.ativo.simbolo, "DOGEUSDT");
        assert!(st.bloqueios.is_empty(), "{:?}", st.bloqueios);
        assert!(simbolo_valido("eth-usdt").is_err());
        assert_eq!(simbolo_valido(" ethusdt ").unwrap(), "ETHUSDT");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pregao_passado_abre_sem_livro_e_diz_isso() {
        let dir = sessao_sintetica("pregao-sem-livro", &fita_doge());
        // só negócios, como a ProfitDLL entrega o passado
        let fita: Vec<Value> = std::fs::read_to_string(dir.join("fita-raw.jsonl")).unwrap().lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|v| matches!(v["tipo"].as_str(), Some("trade" | "fim_coleta"))).collect();
        std::fs::write(dir.join("fita-raw.jsonl"),
                       fita.iter().map(|v| format!("{v}\n")).collect::<String>()).unwrap();
        let mut meta: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join("captura.json")).unwrap()).unwrap();
        meta["simbolo"] = json!("DOGEUSDT");
        meta["tick"] = json!("0.00001000");
        meta["depths"] = json!(0);
        meta["snapshots"] = json!(0);
        meta["mensagens"] = meta["trades"].clone();
        let abrir = |m: &Value| {
            std::fs::write(dir.join("captura.json"), m.to_string()).unwrap();
            let mut st = EstadoFeed::novo();
            let _ = carregar_no_estado(&mut st, dir.to_str().unwrap());
            estado_json(&st)
        };
        assert!(abrir(&meta)["motivos"].to_string().contains("sem snapshot"), "sem declarar, continua bloqueada");
        meta["livro"] = json!("ausente");
        let e = abrir(&meta);
        assert_eq!(e["quadro"]["estado_exibido"], "só negócios (pregão passado, sem livro)", "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn falha_do_gravador_da_profitdll_aparece_com_o_motivo() {
        let dir = sessao_sintetica("vivo-profit", &fita_doge());
        std::fs::write(dir.join("falha.txt"), "ProfitDLL ainda não configurada").unwrap();
        // processo que já saiu com erro, sem gravar o ativo
        let mut c = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--opcao-invalida").stderr(std::process::Stdio::null()).spawn().unwrap();
        let _ = c.wait();
        let mut st = EstadoFeed::novo();
        let mut v = vivo_novo(dir.to_str().unwrap().to_string(), Some(c));
        v.ativo_pendente = true; // falhou antes de gravar o ativo
        st.vivo = Some(v);
        vivo_tail(&mut st);
        assert_eq!(st.vivo.as_ref().unwrap().ciclo, "falha");
        assert_eq!(st.bloqueios, vec!["ProfitDLL ainda não configurada".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wdo_do_mt5_com_agressor_oficial_e_resultado_em_reais() {
        use wt_core::fita_b3::{ativo_b3_conhecido, EscritorFita, NegocioB3};
        use wt_core::flow::Aggressor;
        let mut f = EscritorFita::novo(Vec::new());
        let p = |x: f64| (x * 1e6) as i64;
        f.livro(1000, &[(p(5430.0), 50)], &[(p(5430.5), 40)]).unwrap();
        let n = |h, preco, qtd, ag| NegocioB3 { hora_ms: h, preco_micros: p(preco), qtd, agressor: ag };
        f.negocio(1500, &n(1490, 5430.5, 3, Aggressor::Buy), "mt5_flags").unwrap();
        f.negocio(2000, &n(1990, 5430.0, 2, Aggressor::Sell), "mt5_flags").unwrap();
        f.negocio(2500, &n(2490, 5430.0, 4, Aggressor::Unknown), "mt5_flags").unwrap();
        f.livro(3000, &[(p(5431.0), 30)], &[(p(5431.5), 20)]).unwrap();
        f.fim(4000).unwrap();
        let meta = f.meta(&ativo_b3_conhecido("WDOF27").unwrap(), "teste", "oficial");
        let texto = String::from_utf8(f.into_inner()).unwrap();
        let linhas: Vec<Value> = texto.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let dir = sessao_sintetica("wdo", &linhas);
        std::fs::write(dir.join("captura.json"), meta.to_string()).unwrap();
        let mut st = estado_com(&dir);
        assert!(st.bloqueios.is_empty(), "{:?}", st.bloqueios);
        processar_proxima(&mut st); // livro
        // compra 1 contrato a mercado (aprovada): pega 5430,5
        let id = st.ordens.propor(&ordens::Pedido { lado: "compra".into(), qtd_sats: 100_000_000,
            tipo: ordens::Tipo::Mercado, preco_micros: None }).unwrap();
        st.ordens.aprovar(id).unwrap();
        assert!(st.ordens.propor(&ordens::Pedido { lado: "compra".into(), qtd_sats: 50_000_000,
            tipo: ordens::Tipo::Mercado, preco_micros: None }).unwrap_err().contains("inteiros"));
        while processar_proxima(&mut st) {}
        let e = estado_json(&st);
        assert_eq!(e["ativo"]["mercado"], "b3");
        assert_eq!(e["ativo"]["moeda_resultado"], "BRL");
        assert_eq!(e["ativo"]["tick_micros"], 500_000);
        // saldo: +3 −2 = 1 contrato; o desconhecido só no volume
        assert_eq!(st.metricas.n_contados, 3);
        assert_eq!(e["ordens_sim"]["posicao_sats"], 100_000_000);
        assert_eq!(e["ordens_sim"]["moeda_resultado"], "BRL");
        // meio dos 5431,0/5431,5 = 5431,25: +0,75 ponto × R$ 10 = R$ 7,50
        assert_eq!(e["ordens_sim"]["resultado_aberto_micros"], 7_500_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ir_para_instante_igual_a_tocar_ate_ali() {
        let linhas = [
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)),
            trade(2, 2000, "90002.00", "0.30000000", Some(true)),
            trade(3, 2600, "90001.00", "0.20000000", Some(false)),
            trade(4, 3000, "90003.00", "0.40000000", Some(true)),
            json!({"tipo": "fim_coleta", "received_local_ms": 9000}),
        ];
        let dir = sessao_sintetica("ir-para", &linhas);
        let mut st = EstadoFeed::novo();
        assert!(cmd_ir_para(&mut st, 2000).is_err(), "sem sessão");
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        // referência: tocar linha a linha até 2600
        let mut ref_ = EstadoFeed::novo();
        carregar_no_estado(&mut ref_, dir.to_str().unwrap()).unwrap();
        while ref_.sessao.as_ref().unwrap().fita.hora(ref_.pos).is_some_and(|h| h <= 2600) {
            processar_proxima(&mut ref_);
        }
        assert_eq!(cmd_ir_para(&mut st, 2600).unwrap(), 2600);
        assert!(st.pausado);
        assert_eq!((st.pos, st.negocios_vistos), (ref_.pos, ref_.negocios_vistos));
        assert_eq!((st.metricas.vwap_num, st.metricas.vwap_den),
                   (ref_.metricas.vwap_num, ref_.metricas.vwap_den));
        assert_eq!(st.instante_ms, Some(2600));
        assert_eq!(st.tempo_replay_ms, 1600, "relógio no alvo");
        // para frente não recarrega; para trás refaz do começo
        let seq = st.carga_seq;
        cmd_ir_para(&mut st, 3000).unwrap();
        assert_eq!((st.negocios_vistos, st.carga_seq), (4, seq));
        cmd_ir_para(&mut st, 1700).unwrap();
        assert_eq!(st.negocios_vistos, 1, "só o primeiro negócio");
        assert_eq!(st.metricas.vwap_num, 90_000_000_000i128 * 10_000_000);
        assert!(st.carga_seq > seq);
        // fora da gravação: prende no início e no fim
        assert_eq!(cmd_ir_para(&mut st, 0).unwrap(), 1000);
        assert_eq!(st.negocios_vistos, 0);
        assert_eq!(cmd_ir_para(&mut st, i64::MAX).unwrap(), 9000);
        assert!(st.terminou);
        let e = estado_json(&st);
        assert_eq!(e["linha_tempo"]["inicio_ms"], 1000);
        assert_eq!(e["linha_tempo"]["fim_ms"], 9000);
        // retomar segue do alvo no ritmo escolhido
        cmd_ir_para(&mut st, 1500).unwrap();
        st.pausado = false;
        st.velocidade_pct = 100;
        let t0 = Instant::now();
        st.ultimo_tick = t0;
        tick(&mut st, t0 + Duration::from_millis(600));
        assert_eq!(st.negocios_vistos, 2, "600 ms depois de 1500 chega o de 2000");
    }

    #[test]
    fn desvio_da_vwap_decima_junto_com_a_serie() {
        let mut m = Metricas::novo(1000);
        for i in 0..9000i64 {
            let preco = 90_000_000_000 + (i % 7) * 10_000;
            m.vwap_num += preco as i128;
            m.vwap_den += 1;
            m.vwap_serie.push((i, (m.vwap_num / m.vwap_den) as i64));
            m.vwap_desvio_serie.push((i, i));
            while m.vwap_serie.len() > 8192 {
                decimar(&mut m.vwap_serie);
                decimar(&mut m.vwap_desvio_serie);
            }
        }
        assert_eq!(m.vwap_serie.len(), m.vwap_desvio_serie.len());
        assert!(m.vwap_serie.iter().zip(&m.vwap_desvio_serie).all(|(a, b)| a.0 == b.0));
        assert_eq!(m.vwap_desvio_serie.last().unwrap().0, 8999);
    }

    #[test]
    fn caminho_ao_vivo_igual_ao_replay() {
        // A leitura ao vivo usa o MESMO acumulador e o MESMO replay: nos
        // mesmos eventos, saldo/VWAP/contados/bloqueios são idênticos.
        let dir = sessao_sintetica("vivo-vs-replay", &[
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)),
            trade(2, 1600, "90001.00", "0.05000000", Some(true)),
            trade(2, 1700, "90001.00", "0.05000000", Some(true)), // reenvio equivalente
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let mut st_r = EstadoFeed::novo();
        carregar_no_estado(&mut st_r, dir.to_str().unwrap()).unwrap();
        while processar_proxima(&mut st_r) {}

        let mut st_v = EstadoFeed::novo();
        st_v.vivo = Some({
            let mut v = vivo_novo(dir.to_str().unwrap().to_string(), None);
            v.ciclo = "encerrado".into();
            v.parado = true;
            v
        });
        let texto = std::fs::read_to_string(dir.join("fita-raw.jsonl")).unwrap();
        for lin in texto.lines() {
            if lin.trim().is_empty() { continue; }
            st_v.vivo.as_mut().unwrap().linha += 1;
            let n = st_v.vivo.as_ref().unwrap().linha;
            if let Ok(v) = serde_json::from_str::<Value>(lin) {
                vivo_alimentar(&mut st_v, v, n);
            }
        }
        while processar_proxima(&mut st_v) {}

        assert_eq!(st_r.metricas.n_contados, st_v.metricas.n_contados);
        assert_eq!(st_r.metricas.vwap_num, st_v.metricas.vwap_num);
        assert_eq!(st_r.metricas.vwap_den, st_v.metricas.vwap_den);
        let ur = st_r.sessao.as_ref().unwrap().negocios.last().unwrap();
        let uv = st_v.sessao.as_ref().unwrap().negocios.last().unwrap();
        assert_eq!(ur.saldo_compra_sats, uv.saldo_compra_sats);
        assert_eq!(ur.saldo_venda_sats, uv.saldo_venda_sats);
        assert_eq!(st_r.bloqueios, st_v.bloqueios);
        assert_eq!(ur.conta, uv.conta);
        // r21: a leitura de agressão também é a mesma nos dois caminhos
        assert_eq!(st_r.metricas.agressao.json(20), st_v.metricas.agressao.json(20));
    }

    #[test]
    fn agressao_no_estado_da_mesa() {
        // negócios com T/E da bolsa; o reenvio fica fora da leitura
        let tr = |t: i64, hora: i64, p: &str, q: &str, m: bool| json!({
            "tipo": "trade", "received_local_ms": hora + 30,
            "raw": {"e": "trade", "E": hora + 2, "t": t, "p": p, "q": q, "T": hora, "m": m}});
        let dir = sessao_sintetica("agressao-estado", &[
            snapshot(1000),
            tr(10, 1500, "90000.00", "0.10000000", false),
            tr(11, 1500, "90000.01", "0.20000000", false), // mesma rajada (mesma hora, subindo)
            tr(12, 1600, "90000.00", "0.05000000", true),
            tr(12, 1600, "90000.00", "0.05000000", true), // reenvio exato
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let mut st = estado_com(&dir);
        assert!(st.bloqueios.is_empty(), "{:?}", st.bloqueios);
        while processar_proxima(&mut st) {}
        let e = estado_json(&st);
        let a = &e["agressao"];
        assert_eq!(a["estado"], "ok", "{a}");
        assert_eq!(a["trecho"], 1);
        assert_eq!(a["negocios_no_trecho"], 3);
        assert_eq!(a["saldo_trecho_sats"], 30_000_000 - 5_000_000);
        assert_eq!(a["as_of_ms"], 1602); // maior E processado (hora da bolsa)
        assert_eq!(a["tendencia"]["motivo"], "aquecendo");
        assert_eq!(a["rajada_aberta"]["lado"], "venda");
        assert_eq!(a["rajadas_fechadas"], 1); // a rajada de compra com 2 negócios
        // r23: a leitura só de leitura do núcleo (usada pelo MCP) dá o mesmo bloco
        let mut nucleo = wt_core::fita_mesa::leitura_agressao_pasta(&dir, Default::default(), 20).unwrap();
        nucleo.as_object_mut().unwrap().remove("fonte");
        assert_eq!(&nucleo, a);
        // recorte no meio da fita: igual à mesa parada no mesmo ponto
        let mut st2 = estado_com(&dir);
        while st2.pos < 3 { processar_proxima(&mut st2); }
        let mut meio = wt_core::fita_mesa::leitura_agressao_pasta(
            &dir, wt_core::fita_mesa::Corte { ate_ms: Some(1530), ate_linha: None }, 20).unwrap();
        assert_eq!(meio["fonte"]["linhas_lidas"], 3);
        meio.as_object_mut().unwrap().remove("fonte");
        assert_eq!(meio, st2.metricas.agressao.json(20));
        let mut por_linha = wt_core::fita_mesa::leitura_agressao_pasta(
            &dir, wt_core::fita_mesa::Corte { ate_ms: None, ate_linha: Some(3) }, 20).unwrap();
        por_linha.as_object_mut().unwrap().remove("fonte");
        assert_eq!(por_linha, meio);
    }

    #[test]
    fn marcas_de_agressao_no_grafico_pela_recepcao() {
        // 300 rajadas pequenas montam a referência de tamanho; depois uma
        // compra grande e negócios até passar o horizonte de 5 s
        let tr = |t: i64, hora: i64, p: &str, q: &str, m: bool| json!({
            "tipo": "trade", "received_local_ms": hora + 30,
            "raw": {"e": "trade", "E": hora + 2, "t": t, "p": p, "q": q, "T": hora, "m": m}});
        let mut linhas = vec![snapshot(1000)];
        let (mut t, mut hora) = (1i64, 1_000_000i64);
        for i in 0..300 {
            let (p, m) = if i % 2 == 0 { ("90000.00", false) } else { ("89999.99", true) };
            linhas.push(tr(t, hora, p, "0.00001000", m));
            t += 1;
            hora += 50;
        }
        let hora_grande = hora;
        linhas.push(tr(t, hora, "90000.00", "1.50000000", false));
        t += 1;
        for _ in 0..120 {
            hora += 50;
            linhas.push(tr(t, hora, "89999.99", "0.00001000", true));
            t += 1;
        }
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": hora + 1000}));
        let dir = sessao_sintetica("marcas-grafico", &linhas);
        let mut st = estado_com(&dir);
        assert!(st.bloqueios.is_empty(), "{:?}", st.bloqueios);
        while processar_proxima(&mut st) {}
        let e = estado_json(&st);
        let marcas = e["metricas"]["marcas_agressao"].as_array().expect("marcas").clone();
        let grande = marcas.iter()
            .find(|k| k["lado"] == "compra" && k["grande"] == true)
            .unwrap_or_else(|| panic!("sem marca da compra grande: {marcas:?}"));
        // eixo do gráfico = recepção local (30 ms depois do T no teste)
        assert_eq!(grande["recep_ms"], hora_grande + 30);
        assert_eq!(grande["hora_ms"], hora_grande);
        assert_eq!(grande["quantidade_sats"], 150_000_000);
        // tudo dentro da janela das velas exibidas
        let vel = e["metricas"]["velas"].as_array().unwrap();
        let per = e["metricas"]["periodo_ms"].as_i64().unwrap();
        let ini = vel.first().unwrap()["ini_ms"].as_i64().unwrap();
        let fim = vel.last().unwrap()["ini_ms"].as_i64().unwrap() + per;
        assert!(marcas.iter().all(|k| {
            let r = k["recep_ms"].as_i64().unwrap();
            r >= ini && r < fim
        }));
        // r25: Super DOM no mesmo instante: só o que já passou
        let d = &e["dom"];
        assert_eq!(d["linhas"].as_array().unwrap().len(), 2 * dom::LINHAS + 1, "{d}");
        assert_eq!(d["ultimo"]["lado"], "venda");
        assert_eq!(d["agora_ms"], e["relogio_ms"]);
        // janela de 60 s: a compra grande (6 s antes do fim) entra inteira
        assert!(d["exec_janela"]["compra_sats"].as_u64().unwrap() >= 150_000_000);
        st.dom_passo = dom::validar_passo(1).unwrap();
        assert_eq!(estado_json(&st)["dom"]["passo_micros"], 10_000);
        // r60: escada parada, rolada 3 linhas para cima, e centralizar de novo
        assert_eq!(d["centralizar"]["modo"], "sempre");
        set_dom_centro(&mut st, Some("nunca"), None, None, 0).unwrap();
        let c0 = estado_json(&st)["dom"]["centro_micros"].as_i64().unwrap();
        set_dom_centro(&mut st, None, None, Some("rolar"), 3).unwrap();
        let d2 = estado_json(&st)["dom"].clone();
        assert_eq!(d2["centro_micros"].as_i64().unwrap(), c0 + 3 * 10_000);
        assert_eq!(d2["centralizar"]["modo"], "nunca");
        set_dom_centro(&mut st, None, None, Some("rolar"), 100).unwrap();
        assert_eq!(estado_json(&st)["dom"]["centralizar"]["preco_atual"], "abaixo");
        set_dom_centro(&mut st, None, None, Some("centralizar"), 0).unwrap();
        assert_eq!(estado_json(&st)["dom"]["centralizar"]["preco_atual"], "dentro");
        assert!(set_dom_centro(&mut st, Some("cada"), Some(0), None, 0).is_err());
        assert!(set_dom_centro(&mut st, None, None, Some("pular"), 0).is_err());
        set_dom_centro(&mut st, Some("sempre"), None, None, 0).unwrap();
        assert!(set_dom_centro(&mut st, None, None, Some("rolar"), 1).is_err());
        // r26: a compra grande vira alerta, com o aviso de que não é sinal
        let al = &e["alertas"];
        assert!(al["lista"].as_array().unwrap().iter()
            .any(|x| x["lado"] == "compra" && x["quantidade_sats"] == 150_000_000), "{al}");
        assert!(al["aviso"].as_str().unwrap().contains("não sinal de entrada"));
        // r27: mapa de calor só entra no estado quando ligado; o livro do
        // snapshot (antes das velas) vale desde o início da janela
        assert!(e["metricas"]["mapa_calor"].is_null());
        st.calor_on = true;
        let ec = estado_json(&st);
        let mc = &ec["metricas"]["mapa_calor"];
        let cel = mc["celulas"].as_array().expect("celulas");
        assert_eq!(cel.len(), 1, "{mc}");
        assert_eq!(cel[0][0], ini);
        assert_eq!(cel[0][1], ec["relogio_ms"]);
        assert_eq!(cel[0][2], 90_000_000_000i64);
        assert_eq!(cel[0][3], 100_000_000); // 1 BTC de compra em 90000,00
        assert_eq!(cel[0][4], 0); // venda em 90001,00: faixa além do pior nível, fora
        st.calor_on = false;
        // período de 5 min aceito pela mesma rotina do seletor
        set_periodo_ui(&mut st, 300_000).unwrap();
        let e5 = estado_json(&st);
        assert_eq!(e5["metricas"]["periodo_ms"], 300_000);
        assert_eq!(e5["metricas"]["marcas_agressao"], e["metricas"]["marcas_agressao"]);
        assert!(set_periodo_ui(&mut st, 120_000).is_err());
    }

    #[test]
    fn backtest_na_gravacao_carregada() {
        let tr = |t: i64, hora: i64, p: &str, q: &str, m: bool| json!({
            "tipo": "trade", "received_local_ms": hora,
            "raw": {"e": "trade", "E": hora, "t": t, "p": p, "q": q, "T": hora, "m": m}});
        let mut linhas = vec![snapshot(1000)];
        for i in 0..40 {
            linhas.push(tr(i + 1, 1100 + i * 100, "90001.00", "0.50000000", false));
        }
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": 9000}));
        let dir = sessao_sintetica("backtest", &linhas);
        let st = estado_com(&dir);
        assert!(st.bloqueios.is_empty(), "{:?}", st.bloqueios);
        let (fita, meta) = backtest_sessao(&st).unwrap();
        let p = ParamsBacktest { limiar_sats: 500_000_000, latencia_ms: 0, sem_entrada_no_fim: false, ..Default::default() };
        let r = backtest_fita(&*fita, &meta, None, &p).unwrap();
        // saldo comprador de 5 BTC: uma compra a mercado no ask da gravação
        assert_eq!(r["resumo"]["propostas"], 1, "{r}");
        assert_eq!(r["execucoes"][0]["lado"], "compra");
        assert_eq!(r["execucoes"][0]["preco_micros"], 90_001_000_000i64);
        assert_eq!(r["resumo"]["conflitos"], 0);
        // sem sessão: erro claro, sem rodar nada
        assert!(backtest_sessao(&EstadoFeed::novo()).is_err());
    }

    #[test]
    fn fita_filtra_por_tamanho_e_lado_sem_mexer_no_saldo() {
        let tr = |t: i64, hora: i64, q: &str, m: bool| json!({
            "tipo": "trade", "received_local_ms": hora,
            "raw": {"e": "trade", "E": hora, "t": t, "p": "90001.00", "q": q, "T": hora, "m": m}});
        let mut linhas = vec![snapshot(1000)];
        for i in 0..300 {
            // a cada 50, um negócio grande de venda (2 BTC); o resto 0,01 de compra
            let (q, m) = if i % 50 == 0 { ("2.00000000", true) } else { ("0.01000000", false) };
            linhas.push(tr(i + 1, 1100 + i * 10, q, m));
        }
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": 9000}));
        let dir = sessao_sintetica("fita-filtro", &linhas);
        let mut st = estado_com(&dir);
        while processar_proxima(&mut st) {}
        let sem = estado_json(&st);
        assert_eq!(sem["negocios"].as_array().unwrap().len(), FITA_EXIBIDA);
        assert_eq!(sem["fita_filtro"]["ativo"], false);
        // só os grandes: os 6 aparecem, mesmo fora das últimas 140 linhas
        set_fita_filtro(&mut st, 100_000_000, "todos", 0).unwrap();
        let e = estado_json(&st);
        let rows = e["negocios"].as_array().unwrap();
        assert_eq!(rows.len(), 6);
        assert!(rows.iter().all(|r| r["agressor"] == "sell"), "{rows:?}");
        assert_eq!(e["fita_filtro"]["varridos"], 300);
        assert_eq!(e["fita_filtro"]["limite_busca"], false);
        // saldo da linha e totais não mudam com o filtro
        assert_eq!(e["metricas"], sem["metricas"]);
        // só compra, com realce a partir de 0,01
        set_fita_filtro(&mut st, 0, "buy", 1_000_000).unwrap();
        let e = estado_json(&st);
        let rows = e["negocios"].as_array().unwrap();
        assert_eq!(rows.len(), FITA_EXIBIDA);
        assert!(rows.iter().all(|r| r["agressor"] == "buy" && r["grande"] == true));
        assert!(set_fita_filtro(&mut st, 0, "qualquer", 0).is_err());
        // ordem de chegada preservada (mais antigo primeiro)
        let ts: Vec<i64> = rows.iter().map(|r| r["t"].as_i64().unwrap()).collect();
        assert!(ts.windows(2).all(|w| w[0] < w[1]));
        // r59: regra "menor que 1": nenhum dos 6 grandes; corretora vazia na Binance
        set_fita_filtro_r59(&mut st, 100_000_000, "todos", 0, "menor", 0).unwrap();
        let e = estado_json(&st);
        let rows = e["negocios"].as_array().unwrap();
        assert!(!rows.is_empty() && rows.iter().all(|r| r["agressor"] != "sell" || r["qtd_btc"] != "1.00000000"));
        assert!(rows.iter().all(|r| r["compradora"].is_null() && r["vendedora"].is_null()));
        assert_eq!(e["fita_filtro"]["regra"], "menor");
        assert!(set_fita_filtro_r59(&mut st, 0, "todos", 0, "quase", 0).is_err());
        assert!(set_fita_filtro_r59(&mut st, 0, "todos", 0, "igual", -1).is_err());
        // período curto: só o fim da fita
        set_fita_filtro_r59(&mut st, 0, "todos", 0, "maior_igual", 1).unwrap();
        let n = estado_json(&st)["negocios"].as_array().unwrap().len();
        assert!(n < FITA_EXIBIDA, "{n}");
        // abas: Ordem Original e Saldo por faixa com o que já foi processado
        let o = fita_abas_json(&st, "ordem_original", &json!({"side": "sell", "lot": 100_000_000}), 50, 60_000).unwrap();
        assert_eq!(o["total"], 6, "{o}");
        let sd = fita_abas_json(&st, "saldo", &json!({}), 50, 60_000).unwrap();
        assert_eq!(sd["agrupado"]["por"], "faixa");
        assert!(fita_abas_json(&st, "x", &json!({}), 50, 60_000).is_err());
    }

    #[test]
    fn range_segue_a_fita_e_recomeca_na_sessao_nova() {
        let tr = |t: i64, hora: i64, p: &str, m: bool| json!({
            "tipo": "trade", "received_local_ms": hora,
            "raw": {"e": "trade", "E": hora, "t": t, "p": p, "q": "0.10000000", "T": hora, "m": m}});
        let mut linhas = vec![snapshot(1000)];
        // sobe de 0,01 em 0,01 por 40 negócios: com 10 passos, 4 velas
        for i in 0..40 {
            let p = format!("{:.2}", 90001.00 + i as f64 * 0.01);
            linhas.push(tr(i + 1, 1100 + i * 10, &p, i % 4 == 0));
        }
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": 9000}));
        let dir = sessao_sintetica("range", &linhas);
        let mut st = estado_com(&dir);
        assert!(estado_json(&st)["range"].is_null());
        set_range(&mut st, 10).unwrap();
        for _ in 0..21 {
            processar_proxima(&mut st);
        }
        let meio = estado_json(&st)["range"].clone();
        while processar_proxima(&mut st) {}
        let e = estado_json(&st);
        let v = e["range"]["velas"].as_array().unwrap();
        assert_eq!(e["range"]["passos"], 10);
        assert_eq!(v.len(), 4, "{v:?}");
        assert!(v.iter().all(|x| x["h"].as_i64().unwrap() - x["l"].as_i64().unwrap() <= 100_000));
        assert_eq!(v.iter().map(|x| x["n"].as_u64().unwrap()).sum::<u64>(), 40);
        assert_eq!(v[3]["parcial"], true);
        assert_eq!(v[0]["parcial"], false);
        // sem futuro: no meio só os negócios já processados
        let n_meio: u64 = meio["velas"].as_array().unwrap().iter().map(|x| x["n"].as_u64().unwrap()).sum();
        assert_eq!(n_meio as usize, st_negocios_ate(&linhas, 21));
        // desligar e valores inválidos
        assert!(set_range(&mut st, -1).is_err());
        set_range(&mut st, 0).unwrap();
        assert!(estado_json(&st)["range"].is_null());
    }


    #[test]
    fn renko_segue_a_fita_e_recomeca_na_sessao_nova() {
        let tr = |t: i64, hora: i64, p: &str, m: bool| json!({
            "tipo": "trade", "received_local_ms": hora,
            "raw": {"e": "trade", "E": hora, "t": t, "p": p, "q": "0.10000000", "T": hora, "m": m}});
        let mut linhas = vec![snapshot(1000)];
        // sobe de 0,01 em 0,01 por 40 negócios: com 5R (novo tijolo a 5 passos), 7 tijolos
        for i in 0..40 {
            let p = format!("{:.2}", 90001.00 + i as f64 * 0.01);
            linhas.push(tr(i + 1, 1100 + i * 10, &p, i % 4 == 0));
        }
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": 9000}));
        let dir = sessao_sintetica("renko", &linhas);
        let mut st = estado_com(&dir);
        assert!(estado_json(&st)["renko"].is_null());
        set_renko(&mut st, 5).unwrap();
        while processar_proxima(&mut st) {}
        let e = estado_json(&st);
        assert_eq!(e["renko"]["n"], 5);
        assert_eq!(e["renko"]["corpo_micros"], 40_000);
        let t = e["renko"]["tijolos"].as_array().unwrap();
        let fechados: Vec<_> = t.iter().filter(|x| x["parcial"] == false).collect();
        assert_eq!(fechados.len(), 7, "{t:?}");
        assert!(fechados.iter().all(|x| x["alta"] == true));
        // compra + venda + desconhecido de todos os tijolos = volume da fita
        let vol: u64 = t.iter().map(|x| x["vol_sats"].as_u64().unwrap()).sum();
        assert_eq!(vol, 40 * 10_000_000);
        // 1R vira 2R; desligar e valores inválidos
        set_renko(&mut st, 1).unwrap();
        assert_eq!(estado_json(&st)["renko"]["n"], 2);
        assert!(set_renko(&mut st, -1).is_err());
        set_renko(&mut st, 0).unwrap();
        assert!(estado_json(&st)["renko"].is_null());
    }
    #[test]
    fn exportar_so_o_que_foi_processado() {
        let tr = |t: i64, hora: i64, p: &str, m: bool| json!({
            "tipo": "trade", "received_local_ms": hora,
            "raw": {"e": "trade", "E": hora, "t": t, "p": p, "q": "0.10000000", "T": hora, "m": m}});
        let mut linhas = vec![snapshot(1000)];
        for i in 0..10 {
            linhas.push(tr(i + 1, 1100 + i * 300, "90001.00", i % 2 == 0));
        }
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": 9000}));
        let dir = sessao_sintetica("exportar", &linhas);
        let mut st = estado_com(&dir);
        assert!(exportar_csv(&st, 0).is_err(), "nada processado não exporta");
        for _ in 0..5 {
            processar_proxima(&mut st);
        }
        let r = exportar_csv(&st, 1_765_674_123_004).unwrap();
        let pasta = std::path::PathBuf::from(r["pasta"].as_str().unwrap());
        assert!(pasta.starts_with(std::path::Path::new(&dir).join("exportacoes")));
        let neg = std::fs::read_to_string(pasta.join("negocios.csv")).unwrap();
        // 5 linhas processadas = snapshot + 4 negócios; nada adiante
        assert_eq!(neg.lines().count(), 1 + st_negocios_ate(&linhas, 5));
        assert_eq!(r["negocios"], st_negocios_ate(&linhas, 5));
        let velas = std::fs::read_to_string(pasta.join("velas.csv")).unwrap();
        let soma: u64 = velas.lines().skip(1)
            .map(|l| l.split(',').last().unwrap().parse::<u64>().unwrap()).sum();
        assert_eq!(soma as usize, st_negocios_ate(&linhas, 5));
        let vp = std::fs::read_to_string(pasta.join("volume_preco.csv")).unwrap();
        assert!(vp.lines().nth(1).unwrap().starts_with("90001,90001000000,0.4,"), "{vp}");
        // segunda exportação no mesmo instante vai para outra pasta
        let r2 = exportar_csv(&st, 1_765_674_123_004).unwrap();
        assert_ne!(r["pasta"], r2["pasta"]);
    }

    #[test]
    fn saldo_acumulado_parte_da_sessao_nao_da_janela() {
        let tr = |t: i64, hora: i64, m: bool| json!({
            "tipo": "trade", "received_local_ms": hora,
            "raw": {"e": "trade", "E": hora, "t": t, "p": "90001.00", "q": "0.10000000", "T": hora, "m": m}});
        let mut linhas = vec![snapshot(1000)];
        // 1000 velas de 1 s: compra nas 100 primeiras, depois alterna
        for i in 0..1000i64 {
            linhas.push(tr(i + 1, 2_000 + i * 1000, i >= 100 && i % 2 == 1));
        }
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": 2_000_000}));
        let dir = sessao_sintetica("cvd", &linhas);
        let mut st = estado_com(&dir);
        while processar_proxima(&mut st) {}
        let e = estado_json(&st);
        let v = e["metricas"]["velas"].as_array().unwrap();
        assert_eq!(v.len(), 900);
        let soma: i128 = v.iter().map(|x| x["liq_sats"].as_i64().unwrap() as i128).sum();
        let ult = v.last().unwrap()["saldo_acum_sats"].as_i64().unwrap() as i128;
        // 100 compras fora da janela entram no acumulado
        assert_eq!(ult, soma + 100 * 10_000_000);
        assert_eq!(ult, (100 + 450 - 450) * 10_000_000);
        let pri = &v[0];
        assert_eq!(pri["saldo_acum_sats"].as_i64().unwrap() as i128,
                   100 * 10_000_000 + pri["liq_sats"].as_i64().unwrap() as i128);
    }

    #[test]
    fn cumulative_delta_no_tempo_e_no_range() {
        let tr = |t: i64, hora: i64, p: &str, q: &str, m: bool| json!({
            "tipo": "trade", "received_local_ms": hora,
            "raw": {"e": "trade", "E": hora, "t": t, "p": p, "q": q, "T": hora, "m": m}});
        let dir = sessao_sintetica("cumdelta", &[
            snapshot(1000),
            tr(1, 2_000, "90001.00", "0.10000000", false), // +10
            tr(2, 2_500, "90001.00", "0.30000000", true),  // −20
            tr(3, 3_000, "90001.00", "0.50000000", false), // +30
            tr(4, 6_000, "90001.00", "0.40000000", true),  // −10
            json!({"tipo": "fim_coleta", "received_local_ms": 9_000}),
        ]);
        let mut st = estado_com(&dir);
        st.range.replace(Some(wt_core::grafico_range::VelasRange::novo(5, 10_000).unwrap()));
        while processar_proxima(&mut st) {}
        let le = |x: &Value| ["delta_max_sats", "delta_min_sats"].map(|k| x[k].as_i64().unwrap() / 1_000_000);
        st.periodo_ui = 1000;
        let e = estado_json(&st);
        let v = e["metricas"]["velas"].as_array().unwrap();
        assert_eq!(v.iter().map(le).collect::<Vec<_>>(), vec![[10, -20], [50, 0], [0, -40]]);
        assert_eq!(v.iter().map(|x| x["acum_qtd_sats"].as_i64().unwrap() / 1_000_000).collect::<Vec<_>>(), vec![-20, 30, -10]);
        // 5 s: junta as velas de 1 s sem perder o fundo de −20
        st.periodo_ui = 5000;
        let e = estado_json(&st);
        let v = e["metricas"]["velas"].as_array().unwrap();
        assert_eq!(v.iter().map(le).collect::<Vec<_>>(), vec![[30, -20], [0, -40]]);
        let rg = &e["range"]["velas"][0];
        assert_eq!(le(rg), [30, -20]);
        assert_eq!(rg["saldo_acum_sats"].as_i64(), Some(-10_000_000));
    }

    fn st_negocios_ate(linhas: &[Value], n: usize) -> usize {
        linhas[..n].iter().filter(|v| v["tipo"] == "trade").count()
    }

    #[test]
    fn backtest_sem_tela_igual_ao_da_mesa() {
        let tr = |t: i64, hora: i64, p: &str, q: &str, m: bool| json!({
            "tipo": "trade", "received_local_ms": hora,
            "raw": {"e": "trade", "E": hora, "t": t, "p": p, "q": q, "T": hora, "m": m}});
        let mut linhas = vec![snapshot(1000)];
        for i in 0..40 {
            linhas.push(tr(i + 1, 1100 + i * 100, "90001.00", "0.50000000", false));
        }
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": 9000}));
        let dir = sessao_sintetica("backtest-sem-tela", &linhas);
        let pasta = dir.to_str().unwrap();
        let st = estado_com(&dir);
        let (fita, meta) = backtest_sessao(&st).unwrap();
        let p = ParamsBacktest { limiar_sats: 500_000_000, latencia_ms: 0, sem_entrada_no_fim: false, ..Default::default() };
        let tela = backtest_fita(&*fita, &meta, None, &p).unwrap();
        let cli = backtest_pasta(pasta, Some(r#"{"limiar_sats":500000000,"latencia_ms":0,"sem_entrada_no_fim":false}"#)).unwrap();
        assert_eq!(cli, tela);
        assert_eq!(cli["resumo"]["propostas"], 1);
        // campo desconhecido ou JSON inválido: erro, sem rodar
        assert!(backtest_pasta(pasta, Some(r#"{"alavancagem":10}"#)).unwrap_err().contains("desconhecido"));
        assert!(backtest_pasta(pasta, Some("{")).is_err());
        // gravação sem fim de coleta: bloqueada pelo mesmo portão
        let aberta = sessao_sintetica("backtest-sem-fim", &linhas[..linhas.len() - 1]);
        assert!(backtest_pasta(aberta.to_str().unwrap(), None).is_err());
    }

    #[test]
    fn cursor_vivo_consome_parcial_invalida_truncamento() {
        // linha parcial entra em duas leituras sem duplicar nem perder
        let (p1, r1, i1, t1, _) = vivo_consome(0, "", "{\"a\":1}\n{\"b\":", 8, 0);
        assert_eq!(p1.len(), 1);
        assert_eq!(r1, "{\"b\":");
        assert_eq!((i1, t1), (0, false));
        // segunda leitura só dos bytes novos (cursor = EOF anterior = 8)
        let (p2, r2, i2, _, _) = vivo_consome(8, &r1, "2}\n", 11, 1);
        assert_eq!(p2.len(), 1);
        assert_eq!(p2[0].1, json!({"b": 2}));
        assert_eq!(r2, "");
        assert_eq!(i2, 0);
        // linha inválida é contada (nunca silenciosa)
        let (_, _, i3, _, e3) = vivo_consome(11, "", "lixo\n", 16, 2);
        assert_eq!(i3, 1);
        assert_eq!(e3.len(), 1);
        // truncamento sob o cursor reinicia e é contado
        let (p4, _, _, t4, _) =
            vivo_consome(11, "resto_guardado", "{\"x\":1}\n", 9, 9);
        assert!(t4);
        assert_eq!(p4.len(), 1); // relê do zero sem o lixo da sobra antiga
    }

    #[test]
    fn idades_pela_recepcao_lote_atrasado() {
        // Lote ATRASADO entregue agora não rejuvenesce o livro: as idades
        // vêm da RECEPÇÃO registrada na linha, não do processamento.
        let velho = wall_ms() - 60_000;
        let dir = sessao_sintetica("vivo-recep-atrasada", &[
            json!({"tipo": "snapshot", "received_local_ms": velho,
                   "last_update_id": 1,
                   "bids": [["90000.00", "1.0"]],
                   "asks": [["90001.00", "1.0"]]}),
            json!({"tipo": "trade", "received_local_ms": velho + 10,
                   "raw": {"t": 1, "p": "90000.00", "q": "0.1",
                           "m": false}}),
            // auditoria não renova cotação
            json!({"tipo": "decisao", "received_local_ms": wall_ms(),
                   "decisao": "teste"}),
            json!({"tipo": "fim_coleta", "received_local_ms": wall_ms()}),
        ]);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        while processar_proxima(&mut st) {}
        assert_eq!(st.last_prof_ms, Some(velho));
        assert_eq!(st.last_neg_ms, Some(velho + 10));
        // bolsa = último evento de bolsa (o trade), não a auditoria de agora
        assert_eq!(st.last_evt_ms, Some(velho + 10));
        let agora = wall_ms();
        assert!(agora - st.last_prof_ms.unwrap() >= 60_000);
    }

    #[test]
    fn encerrado_e_falha_persistem_sem_linha_nova() {
        // fila drenada não é fim: capturas encerrada/falha não podem ser
        // sobrescritas por leituras seguintes sem linha nova.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("wt-mesa-persist-{}", wall_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("fita-raw.jsonl"),
            "{\"tipo\":\"fim_coleta\",\"received_local_ms\":1}\n",
        ).unwrap();
        std::fs::write(dir.join("captura.json"), "{\"fim_coleta_ms\":1}").unwrap();
        assert!(captura_completa(dir.to_str().unwrap()));
        // instante divergente não é fim confirmado
        std::fs::write(dir.join("captura.json"), "{\"fim_coleta_ms\":2}").unwrap();
        assert!(!captura_completa(dir.to_str().unwrap()));
        std::fs::write(dir.join("captura.json"), "{\"fim_coleta_ms\":1}").unwrap();

        let mut st = EstadoFeed::novo();
        let mut v = vivo_novo(dir.to_str().unwrap().to_string(), None);
        v.ciclo = "encerrado".to_string();
        st.vivo = Some(v);
        st.terminou = true; // fila drenada
        for _ in 0..5 {
            vivo_tail(&mut st);
        }
        assert_eq!(st.vivo.as_ref().unwrap().ciclo, "encerrado");
        assert_eq!(
            estado_json(&st)["relogio_ref"],
            Value::from("encerrado_normal_fim_confirmado")
        );
        // falha também persiste até ação nova
        st.vivo.as_mut().unwrap().ciclo = "falha".to_string();
        for _ in 0..5 {
            vivo_tail(&mut st);
        }
        assert_eq!(st.vivo.as_ref().unwrap().ciclo, "falha");
        // no replay, fila drenada continua sendo o fim da gravação
        let mut st_r = EstadoFeed::novo();
        st_r.terminou = true;
        assert_eq!(
            estado_json(&st_r)["relogio_ref"],
            Value::from("fim_coleta")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn footprint_executado_pausa_retomada_troca_sessao() {
        let dir = sessao_sintetica("foot", &[
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)),
            trade(2, 1550, "90000.50", "0.05000000", Some(true)),
            trade(3, 1600, "90001.00", "0.02000000", None),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let dir2 = sessao_sintetica("foot-troca", &[
            snapshot(1000),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        // pausa/retomada: processa em dois blocos, pausa no meio — o total
        // não duplica e não perde evento
        assert!(processar_proxima(&mut st)); // snapshot
        assert!(processar_proxima(&mut st)); // compra
        st.pausado = true;
        st.pausado = false;
        while processar_proxima(&mut st) {}
        let fp = footprint_json(&st.metricas, 0, 0, 1000, None, None);
        assert_eq!(fp["total_compra_sats"], Value::from("10000000"));
        assert_eq!(fp["total_venda_sats"], Value::from("5000000"));
        assert_eq!(fp["total_desconhecido_sats"], Value::from("2000000"));
        let vela = &fp["velas"][0];
        assert_eq!(vela["n"], Value::from(3));
        assert_eq!(vela["rows"].as_array().unwrap().len(), 3);
        // troca de sessão: footprint zera, nada da sessão passada persiste
        carregar_no_estado(&mut st, dir2.to_str().unwrap()).unwrap();
        let fp2 = footprint_json(&st.metricas, 0, 0, 1000, None, None);
        assert_eq!(fp2["total_compra_sats"], Value::from("0"));
        assert!(fp2["velas"].as_array().unwrap().is_empty());
    }

    #[test]
    fn footprint_sem_truncamento_pausa_parcial_reenvio() {
        // 70 níveis de preço (>60), um reenvio equivalente e um lado
        // desconhecido: sem truncamento, pausa suspensa mesmo, parcial sem
        // futuro e reenvio contado uma vez.
        let mut linhas: Vec<Value> = vec![snapshot(1000)];
        for i in 0..70 {
            let preco = format!("{:.2}", 90000.0 + i as f64 * 0.01);
            linhas.push(trade(i + 1, 1500 + i as i64, &preco,
                              "0.00100000", Some(false)));
        }
        linhas.push(trade(71, 1580, "90000.70", "0.00200000", Some(true)));
        linhas.push(trade(72, 1590, "90000.80", "0.00300000", None));
        // reenvio equivalente do primeiro negócio (mesmo t, mesmo conteúdo)
        linhas.push(trade(1, 1500, "90000.00", "0.00100000", Some(false)));
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": 2000}));
        let dir = sessao_sintetica("foot-niveis", &linhas);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        // parcial sem futuro: após 10 negócios, totais = só os 10 primeiros
        for _ in 0..11 {
            processar_proxima(&mut st);
        }
        let fp10 = footprint_json(&st.metricas, 0, 0, 1000, None, None);
        assert_eq!(fp10["total_compra_sats"], Value::from("1000000"));
        assert_eq!(fp10["total_venda_sats"], Value::from("0"));
        // pausa suspende mesmo o processamento
        st.pausado = true;
        let pos_pausa = st.pos;
        tick(&mut st, Instant::now());
        assert_eq!(st.pos, pos_pausa, "pausado não pode processar");
        st.pausado = false;
        while processar_proxima(&mut st) {}
        let fp = footprint_json(&st.metricas, 0, 0, 1000, None, None);
        // reenvio contado uma vez: compra = 70 × 100000 sats
        assert_eq!(fp["total_compra_sats"], Value::from("7000000"));
        assert_eq!(fp["total_venda_sats"], Value::from("200000"));
        assert_eq!(fp["total_desconhecido_sats"], Value::from("300000"));
        assert_eq!(fp["negocios"], Value::from(72));
        // sem truncamento: todos os 72 preços distintos presentes na vela
        let vela = &fp["velas"][0];
        let rows = vela["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 72);
        // validação PELO PREÇO (não pela posição): 90000.80 é o topo
        // (desconhecido, saldo zero); 90000.70 vendedor; 90000.00 comprador
        // com reenvio contado uma única vez na própria célula.
        let por_preco = |p: i64| {
            rows.iter().find(|r| r["preco_micros"].as_i64() == Some(p)).unwrap()
        };
        let topo = por_preco(90_000_800_000);
        assert_eq!(topo["buy"], Value::from("0"));
        assert_eq!(topo["unk"], Value::from("300000"));
        assert_eq!(topo["liq_sats"], Value::from("0"));
        let vend = por_preco(90_000_700_000);
        assert_eq!(vend["sell"], Value::from("200000"));
        assert_eq!(vend["liq_sats"], Value::from("-200000"));
        let comp = por_preco(90_000_000_000);
        assert_eq!(comp["buy"], Value::from("100000"),
                   "reenvio contado uma única vez na célula");
        assert_eq!(comp["liq_sats"], Value::from("100000"));
        // estado REAL da janela (12 velas × 0 linhas cortadas): 72 níveis
        let est = estado_json(&st);
        let rows_est = est["footprint"]["velas"][0]["rows"]
            .as_array().unwrap().len();
        assert_eq!(rows_est, 72, "estado da janela sem truncamento");
    }

    fn depth(t: i64, U: u64, u: u64, bids: &[(&str, &str)], asks: &[(&str, &str)]) -> Value {
        json!({"tipo": "depth", "received_local_ms": t, "raw": {
            "e": "depthUpdate", "s": "BTCUSDT", "E": t, "U": U, "u": u,
            "b": bids.iter().map(|(p, q)| json!([p, q])).collect::<Vec<_>>(),
            "a": asks.iter().map(|(p, q)| json!([p, q])).collect::<Vec<_>>(),
        }})
    }

    #[test]
    fn repouso_ultimo_estado_aplicado_por_vela() {
        // r15: cada vela de 1 s traz o estado do livro na ÚLTIMA atualização
        // efetivamente aplicada; velas sem aplicação ficam ausentes.
        let dir = sessao_sintetica("repouso-1", &[
            snapshot(1000), // luid 1: bid 90000.00=1.0, ask 90001.00=1.0
            depth(1200, 2, 2, &[("90000.00", "2.0")], &[("90001.00", "1.0")]),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)),
            depth(2400, 3, 3, &[("89999.99", "1.5")], &[]),
            json!({"tipo": "fim_coleta", "received_local_ms": 3000}),
        ]);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        while processar_proxima(&mut st) {}
        let rep = repouso_json(&st.metricas, 0, 1000, None, None);
        let velas = rep["velas"].as_array().unwrap();
        assert_eq!(velas.len(), 2, "duas velas com atualização aplicada");
        // vela 1 (ini 1000): estado final do bucket = diff de 1200 ms
        // (bid 90000.00=2.0 substitui 1.0 do snapshot; ask permanece)
        let v1 = &velas[0];
        assert_eq!(v1["ini_ms"], Value::from(1000));
        assert_eq!(v1["soma_compra_sats"], Value::from("200000000"));
        assert_eq!(v1["soma_venda_sats"], Value::from("100000000"));
        assert_eq!(v1["niveis"], Value::from(2));
        let rows1 = v1["rows"].as_array().unwrap();
        let r1 = rows1.iter().find(|r| r["preco_micros"].as_i64() == Some(90_000_000_000)).unwrap();
        assert_eq!(r1["bid_sats"], Value::from("200000000"));
        // vela 2 (ini 2000): diff só toca 89999.99; o resto persiste
        let v2 = &velas[1];
        assert_eq!(v2["ini_ms"], Value::from(2000));
        assert_eq!(v2["niveis"], Value::from(3));
        assert_eq!(v2["soma_compra_sats"], Value::from("350000000"),
                   "2.0 + 1.5 BTC em repouso");
        assert_eq!(v2["soma_venda_sats"], Value::from("100000000"));
        // negócios NÃO entram no repouso (só o livro)
        assert!(rep["nota"].as_str().unwrap().contains("repouso"));
    }

    #[test]
    fn repouso_periodo_ultimo_estado_nao_soma_e_recorte() {
        // período maior funde velas: úLTIMO estado vence, sem somar a mesma
        // ordem em repouso várias vezes; recorte usa o critério único.
        let dir = sessao_sintetica("repouso-2", &[
            snapshot(1000),
            depth(1200, 2, 2, &[("90000.00", "2.0")], &[("90001.00", "1.0")]),
            depth(2400, 3, 3, &[("89999.99", "1.5")], &[]),
            json!({"tipo": "fim_coleta", "received_local_ms": 3000}),
        ]);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        while processar_proxima(&mut st) {}
        let rep5 = repouso_json(&st.metricas, 0, 5000, None, None);
        let velas = rep5["velas"].as_array().unwrap();
        assert_eq!(velas.len(), 1, "um único bucket de 5 s");
        assert_eq!(velas[0]["soma_compra_sats"], Value::from("350000000"),
                   "último estado, não soma (seria 550000000)");
        // recorte [2000, 3000): só a vela de 1 s que cruza (critério único)
        let repc = repouso_json(&st.metricas, 0, 1000, None, Some((2000, 3000)));
        let velasc = repc["velas"].as_array().unwrap();
        assert_eq!(velasc.len(), 1);
        assert_eq!(velasc[0]["ini_ms"], Value::from(2000));
        assert_eq!(repc["janela_modo"], Value::from("recorte"));
    }

    #[test]
    fn repouso_drilldown_por_nivel_so_processado() {
        let dir = sessao_sintetica("repouso-3", &[
            snapshot(1000),
            depth(1200, 2, 2, &[("90000.00", "2.0")], &[("90001.00", "1.0")]),
            depth(2400, 3, 3, &[("89999.99", "1.5")], &[]),
            json!({"tipo": "fim_coleta", "received_local_ms": 3000}),
        ]);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        // sem futuro: antes de processar nada, série vazia
        let d0 = repouso_nivel_json(&st.metricas, &st.replay.livro, 90_000_000_000);
        assert_eq!(d0["pontos"], Value::from(0));
        assert!(d0["serie"].as_array().unwrap().is_empty());
        // processa até a vela 2: preço 90000.00 aparece nas duas velas
        while processar_proxima(&mut st) {}
        let d = repouso_nivel_json(&st.metricas, &st.replay.livro, 90_000_000_000);
        let serie = d["serie"].as_array().unwrap();
        assert_eq!(serie.len(), 2);
        assert_eq!(serie[0], json!([1000, 200000000, 0]));
        assert_eq!(serie[1], json!([2000, 200000000, 0]));
        // quantidade ATUAL no livro (não depende da janela)
        assert_eq!(d["atual_sats"], Value::from(200000000));
        // preço que só existe numa vela: série de 1 ponto
        let d2 = repouso_nivel_json(&st.metricas, &st.replay.livro, 89_999_990_000);
        assert_eq!(d2["pontos"], Value::from(1));
        assert_eq!(d2["serie"][0], json!([2000, 150000000, 0]));
        // preço inexistente: série vazia, atual null
        let d3 = repouso_nivel_json(&st.metricas, &st.replay.livro, 91_000_000_000);
        assert_eq!(d3["pontos"], Value::from(0));
        assert_eq!(d3["atual_sats"], Value::Null);
    }

    #[test]
    fn repouso_zera_em_troca_de_sessao() {
        let dir = sessao_sintetica("repouso-troca", &[
            snapshot(1000),
            depth(1200, 2, 2, &[("90000.00", "2.0")], &[]),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let dir2 = sessao_sintetica("repouso-troca2", &[
            snapshot(5000),
            json!({"tipo": "fim_coleta", "received_local_ms": 6000}),
        ]);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        while processar_proxima(&mut st) {}
        assert!(!st.metricas.repouso.is_empty());
        // troca de sessão: nenhum repouso da sessão passada persiste
        carregar_no_estado(&mut st, dir2.to_str().unwrap()).unwrap();
        assert!(st.metricas.repouso.is_empty());
        let est = estado_json(&st);
        assert!(est["repouso"]["velas"].as_array().unwrap().is_empty());
    }

    #[test]
    fn carga_seq_incrementa_em_troca_e_reinicio() {
        // r14 C4: identidade da carga avança em toda sessão NOVA; a UI
        // compara e reinicia recorte/seleção (nenhum segmento antigo
        // atravessa a troca na tela)
        let dir = sessao_sintetica("carga-seq", &[
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let mut st = EstadoFeed::novo();
        assert_eq!(estado_json(&st)["carga_seq"], Value::from(0));
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        assert_eq!(estado_json(&st)["carga_seq"], Value::from(1),
                   "carregar sessão nova incrementa carga_seq");
        reiniciar_sessao_viva(&mut st);
        assert_eq!(estado_json(&st)["carga_seq"], Value::from(2),
                   "reinício por truncamento incrementa carga_seq");
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        assert_eq!(estado_json(&st)["carga_seq"], Value::from(3));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn footprint_estado_recorte_interseccao_bordas() {
        // r14 C6/C10: recorte pedido traz EXATAMENTE as velas que
        // intersectam [t0, t1) pelo critério único (bordas incluídas);
        // totais da sessão NÃO mudam; sem recorte, janela padrão
        // (últimas 12 velas) segue compatível
        let mut linhas: Vec<Value> = vec![snapshot(900)];
        for i in 0..5 {
            // buckets de 1 s: recep 1500, 2500, 3500, 4500, 5500
            linhas.push(trade(i + 1, 1500 + i * 1000, "90000.00",
                              "0.10000000", Some(false)));
        }
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": 6000}));
        let dir = sessao_sintetica("foot-recorte", &linhas);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        while processar_proxima(&mut st) {}
        // recorte [2000, 4000): buckets 2 e 3 (velas [1000,2000) e
        // [4000,5000) NÃO intersectam: borda colada exclui)
        let est = estado_json_com(&st, Some((2000, 4000)));
        let fp = &est["footprint"];
        let velas = fp["velas"].as_array().unwrap();
        assert_eq!(velas.len(), 2, "só as velas que intersectam o recorte");
        assert_eq!(velas[0]["ini_ms"], Value::from(2000));
        assert_eq!(velas[1]["ini_ms"], Value::from(3000));
        assert_eq!(fp["janela_modo"], Value::from("recorte"));
        assert_eq!(fp["recorte_ms"], json!([2000, 4000]));
        // totais da sessão intactos (independem do recorte)
        assert_eq!(fp["total_compra_sats"], Value::from("50000000"));
        assert_eq!(fp["negocios"], Value::from(5));
        // recorte fora de tudo: grade vazia, totais da sessão continuam
        let est2 = estado_json_com(&st, Some((99000, 100000)));
        assert!(est2["footprint"]["velas"].as_array().unwrap().is_empty());
        assert_eq!(est2["footprint"]["total_compra_sats"],
                   Value::from("50000000"));
        // sem recorte: janela padrão (últimas 12 velas) — compatibilidade
        let est3 = estado_json(&st);
        assert_eq!(est3["footprint"]["janela_modo"],
                   Value::from("ultimas_velas"));
        assert_eq!(est3["footprint"]["velas"].as_array().unwrap().len(), 5);
        assert!(est3["footprint"]["recorte_ms"].is_null());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reentrada_pos_terminal_e_dreno_da_fila_final() {
        let dir = sessao_sintetica("reentrada", &[
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)),
            trade(2, 1501, "90000.10", "0.20000000", Some(true)),
            trade(3, 1502, "90000.20", "0.30000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let mut st = EstadoFeed::novo();
        // fluxo real do vivo: a sessão nasce pela leitura da fita pela
        // instância da janela; o processo filho encerra e o tail detecta
        let child = std::process::Command::new("cmd")
            .args(["/C", "exit", "0"]).spawn().unwrap();
        st.vivo = Some(vivo_novo(dir.to_str().unwrap().to_string(), Some(child)));
        // captura sintética sem fim_coleta_ms nos metadados: o terminais
        // honesto é falha (captura incompleta) — e mesmo assim a fila
        // pendente é drenada antes do painel final.
        for _ in 0..100 {
            vivo_tail(&mut st);
            if matches!(st.vivo.as_ref().unwrap().ciclo.as_str(),
                "encerrado" | "falha" | "interrompido") {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let ciclo = st.vivo.as_ref().unwrap().ciclo.clone();
        assert!(matches!(ciclo.as_str(), "encerrado" | "falha"),
                "terminais esperado (falha: metadados sem fim_coleta_ms), veio {ciclo}");
        let total = st.sessao.as_ref().unwrap().fita.len();
        assert_eq!(total, 5);
        assert_eq!(st.pos, total, "terminal drena a fila pendente");
        // ciclo terminal persiste leituras seguintes
        vivo_tail(&mut st);
        assert_eq!(st.vivo.as_ref().unwrap().ciclo, ciclo);
        // reentrada: carregar sessão nova direto do estado terminal
        let dir2 = sessao_sintetica("reentrada-2", &[
            snapshot(2000),
            trade(4, 2500, "90001.00", "0.40000000", Some(true)),
        ]);
        carregar_no_estado(&mut st, dir2.to_str().unwrap()).unwrap();
        assert_eq!(st.pos, 0);
        assert!(st.vivo.is_none(), "sessão nova limpa o estado vivo");
    }

    #[test]
    fn periodo_agrega_limites_silencio_reenvio_troca() {
        // fronteira a 5000 ms; silêncio entre 10 s e 20 s; reenvio exato
        // do negócio 1; troca de período preserva VWAP/totais/posição.
        let mut linhas = vec![snapshot(500)];
        linhas.push(trade(1, 1000, "90000.00", "0.10000000", Some(false)));
        linhas.push(trade(2, 4999, "90000.10", "0.10000000", Some(true)));
        linhas.push(trade(3, 5000, "90000.20", "0.10000000", Some(false)));
        linhas.push(trade(1, 9000, "90000.00", "0.10000000", Some(false)));
        linhas.push(trade(4, 20000, "90001.00", "0.20000000", Some(true)));
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": 21000}));
        let dir = sessao_sintetica("periodo", &linhas);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        while processar_proxima(&mut st) {}
        // 1 s: buckets 1, 4, 5, 20 (reenvio fora)
        let c1 = st.metricas.candles_periodo(1000);
        assert_eq!(c1.iter().map(|(b, _)| *b).collect::<Vec<_>>(),
                   vec![1, 4, 5, 20]);
        // 5 s: bucket 0 (1000 e 4999), 1 (5000), 4 (20000)
        let c5 = st.metricas.candles_periodo(5000);
        assert_eq!(c5.iter().map(|(b, _)| *b).collect::<Vec<_>>(), vec![0, 1, 4]);
        let c0 = &c5[0].1;
        assert_eq!(c0.n, 2, "reenvio contado uma única vez");
        assert_eq!(c0.vol_sats, 20_000_000); // 0,1 BTC = 10^7 sats, dois negócios
        assert_eq!(c0.o, 90_000_000_000);
        assert_eq!(c0.c, 90_000_100_000);
        assert_eq!(c0.h, 90_000_100_000);
        assert_eq!(c0.l, 90_000_000_000);
        // troca de período: VWAP, totais e posição inalterados
        let (vn, vd, nc, pos) =
            (st.metricas.vwap_num, st.metricas.vwap_den,
             st.metricas.n_contados, st.pos);
        st.periodo_ui = 5000;
        assert_eq!((st.metricas.vwap_num, st.metricas.vwap_den), (vn, vd));
        assert_eq!(st.metricas.n_contados, nc);
        assert_eq!(st.pos, pos);
        let est = estado_json(&st);
        assert_eq!(est["periodo_exibido_ms"], Value::from(5000));
        // lacunas de tempo: bucket 1 termina em 10000, bucket 4 começa em
        // 20000 → 1 intervalo sem negócio (silêncio)
        assert_eq!(est["lacunas"].as_array().unwrap().len(), 1);
        // parcial na última vela (instante 21000 < 25000)
        let velas = est["metricas"]["velas"].as_array().unwrap();
        assert_eq!(velas.last().unwrap()["parcial"], Value::from(true));
        // troca de período EM PAUSA e retomada: pausa preserva acumulado,
        // posição e agregado; retomar não duplica nem avança nada.
        st.pausado = true;
        st.periodo_ui = 15000;
        assert_eq!((st.metricas.vwap_num, st.metricas.vwap_den), (vn, vd));
        assert_eq!(st.metricas.n_contados, nc);
        assert_eq!(st.pos, pos);
        let c15 = st.metricas.candles_periodo(15000);
        assert_eq!(c15.iter().map(|(b, _)| *b).collect::<Vec<_>>(), vec![0, 1]);
        assert_eq!(c15.iter().map(|(_, c)| c.n).sum::<u64>(), 4); // reenvio (uid repetido) fora; 4 efetivos
        st.pausado = false; // retomada
        let c15b = st.metricas.candles_periodo(15000);
        assert_eq!(c15b.iter().map(|(b, c)| (*b, c.vol_sats)).collect::<Vec<_>>(),
                   c15.iter().map(|(b, c)| (*b, c.vol_sats)).collect::<Vec<_>>());
        assert_eq!((st.metricas.vwap_num, st.metricas.vwap_den), (vn, vd));
    }

    #[test]
    fn reentrada_fim_normal_e_falha_comandos_reais() {
        // FIM NORMAL: filho sai com 0 e captura completa (fim_coleta na
        // fita E nos metadados, mesmo instante) → ciclo encerrado; sem
        // botão parar intermediário (parado nunca toca). Reentrada pelo
        // comando REAL de carregar sessão: vivo limpo, replay do zero.
        let linhas = vec![
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)),
            trade(2, 1600, "90000.10", "0.10000000", Some(true)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ];
        let dir = sessao_sintetica("reentrada-normal", &linhas);
        // captura completa: metadados com o MESMO instante da última linha
        let meta = json!({"inicio_ms": 1000, "duracao_ms": 1000,
                          "mensagens": 3, "depths": 0, "trades": 2,
                          "snapshots": 1, "fim_coleta_ms": 2000});
        std::fs::write(dir.join("captura.json"), meta.to_string()).unwrap();
        let mut st = EstadoFeed::novo();
        let child = std::process::Command::new("cmd")
            .args(["/C", "exit", "0"]).spawn().unwrap();
        st.vivo = Some(vivo_novo(dir.to_str().unwrap().to_string(), Some(child)));
        for _ in 0..100 {
            vivo_tail(&mut st);
            if matches!(st.vivo.as_ref().unwrap().ciclo.as_str(),
                "encerrado" | "falha" | "interrompido") {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(st.vivo.as_ref().unwrap().ciclo, "encerrado",
                   "fim normal com captura completa");
        assert!(!st.vivo.as_ref().unwrap().parado,
                "sem botão parar intermediário");
        let dir2 = sessao_sintetica("reentrada-normal-2", &[
            snapshot(3000),
            trade(5, 3500, "90002.00", "0.10000000", Some(false)),
        ]);
        cmd_carregar(&mut st, dir2.to_str().unwrap()).unwrap();
        assert!(st.vivo.is_none(), "comando real limpa o estado vivo");
        assert_eq!(st.pos, 0);
        // FALHA: filho sai com código ≠ 0 → ciclo falha (captura sem
        // prova); dreno da fila; reentrada pelo comando real também vale.
        let dir3 = sessao_sintetica("reentrada-falha", &[
            snapshot(4000),
            trade(6, 4500, "90003.00", "0.10000000", Some(true)),
            json!({"tipo": "fim_coleta", "received_local_ms": 5000}),
        ]);
        let mut st2 = EstadoFeed::novo();
        let child2 = std::process::Command::new("cmd")
            .args(["/C", "exit", "1"]).spawn().unwrap();
        st2.vivo = Some(vivo_novo(dir3.to_str().unwrap().to_string(),
                                  Some(child2)));
        for _ in 0..100 {
            vivo_tail(&mut st2);
            if matches!(st2.vivo.as_ref().unwrap().ciclo.as_str(),
                "encerrado" | "falha" | "interrompido") {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(st2.vivo.as_ref().unwrap().ciclo, "falha",
                   "filho com erro não encerra com sucesso");
        let total = st2.sessao.as_ref().unwrap().fita.len();
        assert_eq!(st2.pos, total, "falha também drena a fila pendente");
        let dir4 = sessao_sintetica("reentrada-falha-2", &[
            snapshot(6000),
        ]);
        cmd_carregar(&mut st2, dir4.to_str().unwrap()).unwrap();
        assert!(st2.vivo.is_none());
        assert_eq!(st2.pos, 0);
    }

    #[test]
    fn estado_ao_vivo_bloqueio_idades_e_parada() {
        let dir = sessao_sintetica("vivo-estado", &[
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)),
        ]);
        let texto = std::fs::read_to_string(dir.join("fita-raw.jsonl")).unwrap();
        let mut st = EstadoFeed::novo();
        st.vivo = Some({
            let mut v = vivo_novo(dir.to_str().unwrap().to_string(), None);
            v.ciclo = "ativo".into();
            v
        });
        for (n, lin) in texto.lines().enumerate() {
            if let Ok(v) = serde_json::from_str::<Value>(lin) {
                vivo_alimentar(&mut st, v, n + 1);
            }
        }
        while processar_proxima(&mut st) {}
        // trade não renova o livro: profundidade fica atrás do negócio
        assert!(st.last_prof_ms.unwrap() <= st.last_neg_ms.unwrap());
        let e = estado_json(&st);
        assert_eq!(e["bloqueado"], json!(false));
        // profundidade parada há mais de 5 s → defasado, mesmo com negócio
        st.last_prof_ms = Some(wall_ms() - 6_000);
        let e2 = estado_json(&st);
        let est = e2["quadro"]["estado_exibido"].as_str().unwrap().to_string();
        assert!(est.starts_with("defasado"), "estado inesperado: {est}");
        assert!(e2["quadro"]["idade_recepcao_ms"].as_i64().unwrap() >= 6_000);
        // bloqueio com sessão existente não some do estado
        st.bloqueios.push("conflito de integridade após estado válido".into());
        let e3 = estado_json(&st);
        assert_eq!(e3["bloqueado"], json!(true));
        assert_eq!(e3["motivos"].as_array().unwrap().len(), 1);
        // parada manual indica captura incompleta
        st.vivo.as_mut().unwrap().parado = true;
        st.vivo.as_mut().unwrap().ciclo = "interrompido".into();
        st.vivo.as_mut().unwrap().incompleto = Some(true);
        let e4 = estado_json(&st);
        let est4 = e4["quadro"]["estado_exibido"].as_str().unwrap().to_string();
        assert!(est4.starts_with("parada_manual"), "estado inesperado: {est4}");
        assert!(est4.contains("INCOMPLETA"));
        assert_eq!(e4["captura_incompleta"], json!(true));
    }

    #[test]
    fn contrato_numerico_janela_e_sessao_longa() {
        // Contrato da janela: estado expõe vol_sats NUMÉRICOS (o gráfico
        // de volume usa sats, não as strings btc das tabelas).
        let dir = sessao_sintetica("contrato", &[
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        cmd_passo(&mut st).unwrap();
        tick(&mut st, Instant::now());
        cmd_passo(&mut st).unwrap();
        tick(&mut st, Instant::now());
        let e = estado_json(&st);
        let v = &e["metricas"]["velas"][0];
        assert_eq!(v["vol_sats"].as_u64(), Some(10_000_000));
        assert_eq!(v["vol_buy_sats"].as_u64(), Some(10_000_000));
        assert_eq!(v["vol_sell_sats"].as_u64(), Some(0));
        assert_eq!(v["liq_sats"].as_i64(), Some(10_000_000));

        // Sessão longa (8500 negócios): série decimada in-place (sem salto
        // grande de 4096 pontos) e o ACUMULADO da sessão preservado exato.
        let mut m = Metricas::novo(1000);
        let mut num: i128 = 0;
        let mut den: i128 = 0;
        for i in 0..8500i64 {
            let p = 90_000_000_000 + (i % 7) * 100_000;
            let q: u64 = 1_000_000;
            num += (p as i128) * (q as i128);
            den += q as i128;
            m.registrar(&LinhaNegocio {
                linha: (i + 2) as u64, t: i, preco_micros: p, qtd_sats: q,
                agressor: if i % 2 == 0 { "buy" } else { "sell" },
                e_ms: None, t_ms: None, recep_ms: 1000 + i * 1000,
                saldo_compra_sats: 0, saldo_venda_sats: 0, conta: true,
                compradora: None, vendedora: None,
            }, None);
        }
        assert!(m.vwap_serie.len() <= 8192, "série com teto");
        assert!(m.vwap_serie.len() > 2000, "decimação gradual");
        assert_eq!(m.vwap_num, num, "acumulado da sessão preservado");
        assert_eq!(m.vwap_den, den);
        assert_eq!(m.vwap_serie.last().unwrap().1, (num / den) as i64);
        assert_eq!(m.candles.len(), 8500);
    }

    #[test]
    fn instante_unificado_congela_velas() {
        // Relógio exibido, indicadores e velas usam o instante do último
        // evento processado (não o agendador): bucket 1 só fecha quando o
        // instante passa de 2000 ms.
        let dir = sessao_sintetica("instante", &[
            snapshot(1000),
            trade(1, 1500, "90000.50", "0.10000000", Some(false)),
            trade(2, 2500, "90001.00", "0.10000000", Some(true)),
            json!({"tipo": "fim_coleta", "received_local_ms": 9000}),
        ]);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        cmd_passo(&mut st).unwrap();
        tick(&mut st, Instant::now());
        cmd_passo(&mut st).unwrap();
        tick(&mut st, Instant::now());
        let e1 = estado_json(&st);
        assert_eq!(e1["relogio_ms"].as_i64(), Some(1500), "relógio = último evento");
        let velas1 = e1["metricas"]["velas"].as_array().unwrap();
        assert_eq!(velas1[0]["parcial"], true, "bucket 1 parcial no instante 1500");
        cmd_passo(&mut st).unwrap();
        tick(&mut st, Instant::now());
        let e2 = estado_json(&st);
        assert_eq!(e2["relogio_ms"].as_i64(), Some(2500));
        let velas2 = e2["metricas"]["velas"].as_array().unwrap();
        assert_eq!(velas2[0]["ini_ms"], 1000);
        assert_eq!(velas2[0]["parcial"], false, "bucket 1 fechado com instante 2500");
        assert_eq!(velas2[1]["parcial"], true);
    }

    #[test]
    fn metricas_ohlcv_vwap_volume_por_preco() {
        let dir = sessao_sintetica("metricas", &[
            snapshot(1000),
            trade(1, 1500, "90000.00", "0.10000000", Some(false)), // bucket 1
            trade(2, 1900, "90002.00", "0.20000000", Some(true)),  // bucket 1
            trade(3, 2500, "90001.00", "0.00000001", None),        // bucket 2 desconhecido
            trade(3, 2600, "90001.00", "0.00000001", None),        // reenvio exato
            trade(4, 2999, "90003.00", "0.10000000", Some(true)),  // limite bucket 2
            json!({"tipo": "fim_coleta", "received_local_ms": 9000}),
        ]);
        let (s, bloqueios) = carregar_sessao(dir.to_str().unwrap()).unwrap();
        assert!(bloqueios.is_empty(), "{:?}", bloqueios);
        let mut m = Metricas::novo(1000);
        for n in &s.negocios {
            m.registrar(n, None);
        }
        assert_eq!(m.n_contados, 4, "reenvio exato conta uma única vez");
        let c1 = m.candles.get(&1).unwrap();
        assert_eq!((c1.o, c1.h, c1.l, c1.c),
                   (90_000_000_000, 90_002_000_000, 90_000_000_000, 90_002_000_000));
        assert_eq!(c1.vol_sats, 30_000_000);
        assert_eq!(c1.liq, 10_000_000 - 20_000_000);
        assert_eq!(c1.n, 2);
        let c2 = m.candles.get(&2).unwrap();
        assert_eq!((c2.o, c2.h, c2.l, c2.c),
                   (90_001_000_000, 90_003_000_000, 90_001_000_000, 90_003_000_000));
        assert_eq!(c2.vol_sats, 10_000_001, "desconhecido entra no volume");
        assert_eq!(c2.liq, -10_000_000, "desconhecido fora do saldo");
        assert_eq!(c2.n, 2);
        let esperado_num = 90_000_000_000i128 * 10_000_000
            + 90_002_000_000 * 20_000_000
            + 90_001_000_000 * 1
            + 90_003_000_000 * 10_000_000;
        assert_eq!(m.vwap_den, 40_000_001);
        assert_eq!(m.vwap_num, esperado_num, "desconhecido entra no VWAP");
        assert_eq!(m.vol_preco.get(&9_000_000).unwrap().0, 10_000_000);
        assert_eq!(m.vol_preco.get(&9_000_100).unwrap().0, 1);
        assert_eq!(m.vol_preco.get(&9_000_300).unwrap().2, 10_000_000);
    }

    #[test]
    fn metricas_estaveis_em_pausa_e_passo() {
        let dir = sessao_sintetica("metricas-pausa", &[
            snapshot(1000),
            trade(1, 1010, "90000.50", "0.50000000", Some(false)),
            trade(2, 5010, "90000.50", "0.25000000", Some(true)),
            json!({"tipo": "fim_coleta", "received_local_ms": 9000}),
        ]);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, dir.to_str().unwrap()).unwrap();
        cmd_passo(&mut st).unwrap(); // snapshot
        tick(&mut st, Instant::now());
        cmd_passo(&mut st).unwrap(); // trade 1
        tick(&mut st, Instant::now());
        assert_eq!(st.metricas.n_contados, 1);
        cmd_pausar(&mut st);
        tick(&mut st, Instant::now() + Duration::from_secs(3600));
        assert_eq!(st.metricas.n_contados, 1, "pausa não antecipa evento");
        assert_eq!(st.metricas.candles.len(), 1);
    }

    #[test]
    fn ciclo_valida_invalida_valida_sem_dados_antigos() {
        let bom = sessao_sintetica("ciclo-bom", &[
            snapshot(1000),
            trade(1, 1010, "90000.50", "0.50000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let ruim = sessao_sintetica("ciclo-ruim", &[
            snapshot(1000),
            trade(1, 1010, "xyz", "0.50000000", Some(false)),
            json!({"tipo": "fim_coleta", "received_local_ms": 2000}),
        ]);
        let mut st = EstadoFeed::novo();
        carregar_no_estado(&mut st, bom.to_str().unwrap()).unwrap();
        st.velocidade_pct = 10_000;
        st.tempo_replay_ms = 10_000;
        tick(&mut st, Instant::now());
        let e1 = estado_json(&st);
        assert!(!e1["sessao"].is_null());
        assert!(e1["saldo"]["liquido_sats"].as_i64().unwrap_or(0) > 0);
        // Sessão inválida no meio: estado limpo, sem saldo/cotação antiga.
        carregar_no_estado(&mut st, ruim.to_str().unwrap()).unwrap();
        let e2 = estado_json(&st);
        assert!(e2["sessao"].is_null());
        assert_eq!(e2["bloqueado"], true);
        assert!(e2.get("saldo").is_none(), "saldo antigo vazaria no bloqueio");
        // Volta a sessão válida: recomeça limpa.
        carregar_no_estado(&mut st, bom.to_str().unwrap()).unwrap();
        let e3 = estado_json(&st);
        assert!(!e3["sessao"].is_null());
        assert_eq!(e3["progresso"]["processado"], 0);
        assert_eq!(e3["saldo"]["liquido_sats"], 0);
    }

    #[test]
    fn r63_livro_cruzado_nao_serve_para_dom_simulador_agente() {
        let dir = sessao_sintetica("r63-cruzado", &[
            snapshot(1000),
            trade(1, 1010, "90000.50", "0.50000000", Some(false)),
            // compra em 90002 com a venda ainda em 90001: livro cruzado
            depth(1100, 2, 2, &[("90002.00", "1.0")], &[]),
            trade(2, 1200, "90001.00", "0.25000000", Some(true)),
            trade(3, 5000, "90001.00", "0.25000000", Some(true)),
            json!({"tipo": "fim_coleta", "received_local_ms": 6000}),
        ]);
        let mut st = estado_com(&dir);
        assert!(st.bloqueios.is_empty(), "{:?}", st.bloqueios);
        while st.pos < 3 { processar_proxima(&mut st); }
        assert!(st.replay.livro.cruzado());
        let d = dom_estado(&st);
        assert_eq!(d["livro_valido"], false, "DOM não mostra profundidade de livro cruzado");
        assert_eq!(d["melhor_compra_micros"], Value::Null);
        let (_, _, livro_ok) = agente_contexto(&st, wall_ms());
        assert!(!livro_ok, "agente não opera com livro cruzado");
        let id = st.ordens.propor(&ordens::Pedido { lado: "compra".into(), qtd_sats: 1_000_000,
                                                    tipo: ordens::Tipo::Mercado, preco_micros: None }).unwrap();
        st.ordens.aprovar(id).unwrap();
        while processar_proxima(&mut st) {}
        let o = st.ordens.json();
        assert_eq!(o["ordens"][0]["executado_sats"], 0, "simulador não executa contra livro cruzado: {o}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Gravação sintética coerente: livro que não cruza, negócios na melhor
    /// oferta, um reenvio, um agressor desconhecido e um buraco no número.
    fn sessao_coerente(nome: &str, passos: usize) -> std::path::PathBuf {
        let mut semente: u64 = 42;
        let mut rnd = move |n: u64| { semente = semente.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (semente >> 33) % n };
        let px = |c: i64| format!("{}.{:02}", c / 100, c % 100);
        let q8 = |x: u64| format!("{}.{:08}", x / 100_000_000, x % 100_000_000);
        let t0 = 1_765_600_000_000i64;
        let mut linhas = vec![json!({"tipo": "snapshot", "received_local_ms": t0, "last_update_id": 100,
            "bids": (1..20).map(|k| json!([px(9_000_000 - k), "1.0"])).collect::<Vec<_>>(),
            "asks": (1..20).map(|k| json!([px(9_000_000 + k), "1.0"])).collect::<Vec<_>>()})];
        let (mut bb, mut ba) = (9_000_000 - 1, 9_000_000 + 1);
        let (mut uid, mut tid, mut t) = (100u64, 5000i64, t0);
        for passo in 0..passos {
            t += 100;
            let drift = rnd(3) as i64 - 1;
            let (nb, na) = (bb + drift, bb + drift + 1 + rnd(2) as i64);
            let mut b = Vec::new();
            let mut a = Vec::new();
            for p in (nb + 1)..=(bb.max(nb) + 1) { b.push(json!([px(p), "0"])); }
            for p in (ba.min(na) - 1)..na { a.push(json!([px(p), "0"])); }
            for k in 0..20 {
                b.push(json!([px(nb - k), q8(1_000_000 * (1 + rnd(300)))]));
                a.push(json!([px(na + k), q8(1_000_000 * (1 + rnd(300)))]));
            }
            bb = nb; ba = na;
            uid += 1;
            linhas.push(json!({"tipo": "depth", "received_local_ms": t + 3, "raw": {"e": "depthUpdate",
                "E": t, "s": "BTCUSDT", "U": uid, "u": uid, "b": b, "a": a}}));
            for k in 0..rnd(4) as i64 {
                tid += if passo == passos / 3 && k == 0 { 2 } else { 1 };
                let compra = rnd(2) == 0;
                let mut raw = json!({"e": "trade", "E": t + 5 + k, "s": "BTCUSDT", "t": tid,
                    "p": px(if compra { ba } else { bb }), "q": q8(1_000 * (1 + rnd(5_000))),
                    "T": t + 4 + k, "m": !compra});
                if passo == passos / 2 && k == 0 { raw.as_object_mut().unwrap().remove("m"); }
                let l = json!({"tipo": "trade", "received_local_ms": t + 8 + k, "raw": raw});
                linhas.push(l.clone());
                if passo == passos / 4 && k == 0 { linhas.push(l); }
            }
        }
        linhas.push(json!({"tipo": "fim_coleta", "received_local_ms": t + 500}));
        sessao_sintetica(nome, &linhas)
    }

    #[test]
    fn r63_conferencia_passa_numa_gravacao_coerente() {
        let dir = sessao_coerente("r63-conferir", 1500);
        let (v, texto) = conferir::conferir_pasta(dir.to_str().unwrap(), 10).unwrap();
        assert_eq!(v["resultado"], "PASS", "{texto}");
        let chaves: Vec<&str> = v["conferencias"].as_array().unwrap().iter()
            .map(|c| c["chave"].as_str().unwrap()).collect();
        for k in ["saldo", "fita", "desconhecido", "resumo", "vwap", "velas", "volpreco", "footprint",
                  "fita_abas", "dom", "livro", "agressao", "tendencia", "alertas", "range", "calor",
                  "ordens_mercado", "ordens_limite", "ordens_cancelar", "agente_aprovacao", "agente_autonomo",
                  "agente_recusas", "agente_parada", "agente_fim", "leitor", "exportar", "backtest"] {
            assert!(chaves.contains(&k), "faltou a conferência {k}: {chaves:?}");
        }
        assert!(texto.contains("Reenvios (contados uma vez): 1"), "{texto}");
        assert!(texto.contains("buracos no número do negócio): 1"), "{texto}");
        // só lê a gravação: nada novo na pasta da sessão
        let mut arquivos: Vec<String> = std::fs::read_dir(&dir).unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        arquivos.sort();
        assert_eq!(arquivos, vec!["captura.json", "fita-raw.jsonl"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn r63_conferencia_acusa_gravacao_inexistente() {
        assert!(conferir::conferir_pasta("/caminho/que/nao/existe", 5).is_err());
    }
}
