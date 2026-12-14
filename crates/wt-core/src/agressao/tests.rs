use super::*;
use crate::flow::Aggressor::{Buy, Sell, Unknown};

const TICK: i64 = 10;
const P0: i64 = 100_000;

fn stream() -> Stream {
    Stream {
        symbol: "TESTE".into(),
        source: "sintetico".into(),
        session: "s1".into(),
    }
}

fn params() -> Params {
    Params {
        large_pct: 80,
        large_lookback: 20,
        large_min_ref: 5,
        horizon_ms: 1_000,
        burst_move_ticks: 2,
        sweep_levels: 3,
        trend_windows_ms: [60_000, 300_000],
        trend_min_score: 20,
        trend_move_ticks: 2,
        min_bursts: 3,
        trend_ref_pct: 0,
        trend_ref_step_ms: 60_000,
        trend_ref_samples: 240,
        trend_ref_min_samples: 30,
        trend_ref_floor: 5,
    }
}

fn leitor() -> Leitor {
    Leitor::new(stream(), Rules::demo(TICK), params()).unwrap()
}

/// Fita de teste: cada chamada gera o próximo `seq`.
struct Fita {
    l: Leitor,
    seq: u64,
}
impl Fita {
    fn new() -> Self {
        Self { l: leitor(), seq: 0 }
    }
    fn t(&mut self, time: i64, ticks: i64, qty: u64, side: Aggressor) -> Outcome {
        self.seq += 1;
        self.l
            .push(Trade {
                stream: stream(),
                trade_id: format!("n{}", self.seq),
                seq: self.seq,
                time_ms: time,
                received_ms: time,
                price_micros: P0 + ticks * TICK,
                quantity: qty,
                aggressor: side,
                buy_agent: None,
                sell_agent: None,
                trade_type: None,
            })
            .unwrap()
    }
    fn fechadas(&self) -> Vec<&Rajada> {
        self.l.history.iter().collect()
    }
}

#[test]
fn parametros_invalidos_sao_recusados() {
    let mut p = params();
    p.trend_windows_ms = [60_000, 90_000];
    assert!(Leitor::new(stream(), Rules::demo(TICK), p).is_err());
    let mut p = params();
    p.large_min_ref = 30; // maior que o lookback
    assert!(Leitor::new(stream(), Rules::demo(TICK), p).is_err());
    let mut p = params();
    p.sweep_levels = 1;
    assert!(Leitor::new(stream(), Rules::demo(TICK), p).is_err());
}

#[test]
fn rajada_agrupa_so_mesmo_ms_lado_sequencia_e_direcao() {
    let mut f = Fita::new();
    // compra varrendo três preços no mesmo ms
    f.t(1_000, 0, 1, Buy);
    f.t(1_000, 0, 2, Buy);
    f.t(1_000, 1, 1, Buy);
    f.t(1_000, 2, 3, Buy);
    // preço volta no mesmo ms: nova rajada
    f.t(1_000, 1, 1, Buy);
    // mesmo lado, outro ms: nova rajada
    f.t(1_001, 1, 1, Buy);
    // venda descendo no mesmo ms: uma rajada
    f.t(1_002, 1, 1, Sell);
    f.t(1_002, 0, 1, Sell);
    // desconhecido quebra a rajada e não forma outra
    f.t(1_002, 0, 5, Unknown);
    f.t(1_002, 0, 1, Sell);
    let r = f.fechadas();
    let resumo: Vec<_> = r
        .iter()
        .map(|b| (b.lado, b.time_ms, b.quantidade, b.negocios, b.precos))
        .collect();
    assert_eq!(
        resumo,
        vec![
            (Buy, 1_000, 7, 4, 3),
            (Buy, 1_000, 1, 1, 1),
            (Buy, 1_001, 1, 1, 1),
            (Sell, 1_002, 2, 2, 2),
        ]
    );
    let aberta = f.l.open.as_ref().unwrap();
    assert_eq!((aberta.lado, aberta.quantidade, aberta.primeiro_seq), (Sell, 1, 10));
}

#[test]
fn duplicata_nao_soma_na_rajada() {
    let mut f = Fita::new();
    f.t(1_000, 0, 2, Buy);
    let dup = Trade {
        stream: stream(),
        trade_id: "n1".into(),
        seq: 1,
        time_ms: 1_000,
        received_ms: 1_500,
        price_micros: P0,
        quantity: 2,
        aggressor: Buy,
        buy_agent: None,
        sell_agent: None,
        trade_type: None,
    };
    assert_eq!(f.l.push(dup).unwrap(), Outcome::Duplicate);
    assert_eq!(f.l.open.as_ref().unwrap().quantidade, 2);
}

#[test]
fn falha_do_motor_trava_a_leitura() {
    let mut f = Fita::new();
    f.t(1_000, 0, 1, Buy);
    let mut salto = Trade {
        stream: stream(),
        trade_id: "x".into(),
        seq: 5,
        time_ms: 1_001,
        received_ms: 1_001,
        price_micros: P0,
        quantity: 1,
        aggressor: Buy,
        buy_agent: None,
        sell_agent: None,
        trade_type: None,
    };
    assert_eq!(f.l.push(salto.clone()), Err(Fault::Gap));
    salto.seq = 2;
    assert_eq!(f.l.push(salto), Err(Fault::Gap));
    assert_eq!(f.l.snapshot(2_000).err(), Some(Fault::Gap));
    let mut f = Fita::new();
    f.t(1_000, 0, 1, Buy);
    f.l.disconnect();
    assert!(f.l.snapshot(2_000).is_err());
}

#[test]
fn percentil_sem_olhar_o_futuro() {
    let mut f = Fita::new();
    // cinco rajadas de referência: 1, 2, 3, 4, 5 (cada uma em um ms)
    for (i, q) in [1, 2, 3, 4, 5].into_iter().enumerate() {
        f.t(1_000 + i as i64, 0, q, Buy);
    }
    f.t(1_010, 0, 4, Sell); // fecha a de 5
    f.t(1_020, 0, 5, Sell); // fecha a de 4 (referência 1..5, percentil 4)
    f.t(1_030, 0, 3, Buy); // fecha a de 5
    f.t(1_040, 0, 1, Sell); // fecha a de 3
    let r = f.fechadas();
    let tamanhos: Vec<_> = r.iter().map(|b| (b.quantidade, b.tamanho, b.limiar_grande)).collect();
    assert_eq!(
        tamanhos,
        vec![
            (1, Some(Tamanho::SemReferencia), None),
            (2, Some(Tamanho::SemReferencia), None),
            (3, Some(Tamanho::SemReferencia), None),
            (4, Some(Tamanho::SemReferencia), None),
            (5, Some(Tamanho::SemReferencia), None),
            // posto mais próximo: ceil(5 * 0,8) = 4º menor de [1,2,3,4,5] = 4;
            // empate com o percentil não é grande
            (4, Some(Tamanho::Comum), Some(4)),
            // referência [1,2,3,4,4,5]: ceil(6 * 0,8) = 5º = 4; 5 passa
            (5, Some(Tamanho::Grande), Some(4)),
            // referência [1,2,3,4,4,5,5]: ceil(7 * 0,8) = 6º = 5
            (3, Some(Tamanho::Comum), Some(5)),
        ]
    );
}

#[test]
fn janela_de_referencia_descarta_as_antigas() {
    let mut f = Fita::new();
    // 20 rajadas grandes (100) e depois 20 pequenas (1): a referência passa
    // a ser só as pequenas e 2 vira grande.
    let mut t = 1_000;
    for q in std::iter::repeat_n(100, 20).chain(std::iter::repeat_n(1, 20)) {
        f.t(t, 0, q, Buy);
        t += 1;
    }
    f.t(t, 0, 2, Buy);
    f.t(t + 1, 0, 1, Sell);
    let ult = f.fechadas().last().copied().unwrap().clone();
    assert_eq!((ult.quantidade, ult.tamanho, ult.limiar_grande), (2, Some(Tamanho::Grande), Some(1)));
}

/// Cinco rajadas de referência pequenas e depois a rajada em teste.
fn com_referencia() -> Fita {
    let mut f = Fita::new();
    for i in 0..5 {
        f.t(1_000 + i, 0, 1, if i % 2 == 0 { Buy } else { Sell });
    }
    f
}

#[test]
fn grande_que_avanca_e_iniciativa() {
    let mut f = com_referencia();
    f.t(2_000, 0, 10, Buy);
    f.t(2_500, 1, 1, Sell); // dentro do horizonte
    f.t(3_000, 3, 1, Buy); // exatamente no fim do horizonte: conta
    assert!(f.l.drain_resolved().iter().all(|b| b.time_ms < 2_000));
    f.t(3_001, 9, 1, Buy); // depois do horizonte: fecha, mas não entra
    let r: Vec<_> = f.l.drain_resolved().into_iter().filter(|b| b.time_ms == 2_000).collect();
    assert_eq!(r.len(), 1);
    let b = &r[0];
    assert_eq!(b.tipo, Some(Tipo::Iniciativa));
    let res = b.resultado.unwrap();
    assert_eq!(res.desfecho, Desfecho::Avancou);
    assert_eq!(res.movimento_final_ticks, 3);
    assert_eq!(res.maximo_a_favor_ticks, 3);
    assert_eq!(res.maximo_contra_ticks, 0);
    assert_eq!((res.volume_mesmo_lado, res.volume_lado_oposto, res.negocios_no_horizonte), (1, 1, 2));
}

#[test]
fn grande_vendedora_que_para_e_absorvida() {
    let mut f = com_referencia();
    f.t(2_000, 0, 10, Sell);
    f.t(2_400, -1, 3, Sell);
    f.t(2_800, 0, 4, Buy);
    f.t(3_500, -5, 1, Sell);
    let b = f.fechadas().into_iter().find(|b| b.time_ms == 2_000).unwrap().clone();
    assert_eq!(b.tipo, Some(Tipo::Absorvida));
    let res = b.resultado.unwrap();
    assert_eq!(res.desfecho, Desfecho::Parou);
    assert_eq!((res.movimento_final_ticks, res.maximo_a_favor_ticks), (0, 1));
    assert_eq!((res.volume_mesmo_lado, res.volume_lado_oposto), (3, 4));
}

#[test]
fn grande_compradora_que_volta_e_absorvida() {
    let mut f = com_referencia();
    f.t(2_000, 0, 10, Buy);
    f.t(2_100, 1, 10, Buy); // outra rajada grande, avança 1 e depois cai
    f.t(2_900, -2, 1, Sell);
    f.t(3_200, -2, 1, Sell);
    let rs = f.l.drain_resolved();
    let b = rs.iter().find(|b| b.time_ms == 2_000).unwrap();
    assert_eq!(b.resultado.unwrap().desfecho, Desfecho::Voltou);
    assert_eq!(b.tipo, Some(Tipo::Absorvida));
    assert_eq!(b.resultado.unwrap().maximo_a_favor_ticks, 1);
    assert_eq!(b.resultado.unwrap().maximo_contra_ticks, 2);
    // a de 2_100 ainda está pendente (horizonte até 3_100 < 3_200: fecha)
    let b2 = rs.iter().find(|b| b.time_ms == 2_100).unwrap();
    assert_eq!(b2.resultado.unwrap().movimento_final_ticks, -3);
}

#[test]
fn varredura_e_comum() {
    let mut f = Fita::new();
    for i in 0..5 {
        f.t(1_000 + i, 0, 10, Buy);
    }
    // não grande (3 < 10), três preços: varredura
    f.t(2_000, 0, 1, Sell);
    f.t(2_000, -1, 1, Sell);
    f.t(2_000, -2, 1, Sell);
    // não grande, um preço: comum
    f.t(2_500, -2, 1, Buy);
    f.t(4_000, -2, 1, Buy);
    let rs = f.l.drain_resolved();
    let tipos: Vec<_> = rs.iter().filter(|b| b.time_ms >= 2_000).map(|b| (b.time_ms, b.tipo)).collect();
    assert_eq!(tipos, vec![(2_000, Some(Tipo::Varredura)), (2_500, Some(Tipo::Comum))]);
}

/// 400 s com um negócio por segundo; `lado(i)` e `preco(i)` definem a fita.
fn cenario(lado: impl Fn(i64) -> Aggressor, preco: impl Fn(i64) -> i64) -> Fita {
    let mut f = Fita::new();
    for i in 0..400 {
        f.t(1_000 + i * 1_000, preco(i), 1, lado(i));
    }
    f
}

fn estados(f: &Fita, now: i64) -> (Estado, Estado, Tendencia) {
    let s = f.l.snapshot(now).unwrap().unwrap();
    let e = (s.janelas[0].estado, s.janelas[1].estado);
    (e.0, e.1, s.tendencia)
}

#[test]
fn tendencia_de_alta_e_baixa_confirmadas() {
    let fim = 1_000 + 399 * 1_000;
    let f = cenario(|_| Buy, |i| i / 10);
    let (c, l, t) = estados(&f, fim);
    assert_eq!((c, l, t.estado, t.confirmada), (Estado::Alta, Estado::Alta, Estado::Alta, true));
    let f = cenario(|_| Sell, |i| -i / 10);
    let (_, _, t) = estados(&f, fim);
    assert_eq!((t.estado, t.confirmada), (Estado::Baixa, true));
}

#[test]
fn divergencia_sem_avanco_e_lateral() {
    let fim = 1_000 + 399 * 1_000;
    let f = cenario(|_| Buy, |i| -i / 10);
    assert_eq!(estados(&f, fim).2.estado, Estado::CompraContraQueda);
    let f = cenario(|_| Sell, |i| i / 10);
    assert_eq!(estados(&f, fim).2.estado, Estado::VendaContraAlta);
    let f = cenario(|_| Buy, |_| 0);
    let (c, l, t) = estados(&f, fim);
    assert_eq!((c, l, t.confirmada), (Estado::CompraSemAvanco, Estado::CompraSemAvanco, false));
    let f = cenario(|i| if i % 2 == 0 { Buy } else { Sell }, |i| i / 10);
    assert_eq!(estados(&f, fim).2.estado, Estado::Lateral);
}

#[test]
fn leitura_suspensa_tem_motivo() {
    let fim = 1_000 + 399 * 1_000;
    let f = cenario(|_| Buy, |i| i / 10);
    let (_, _, t) = estados(&f, fim + 6_000);
    assert_eq!((t.estado, t.motivo), (Estado::Indefinido, Some(Motivo::Parado)));
    let f = cenario(|i| if i % 2 == 0 { Buy } else { Unknown }, |i| i / 10);
    let (_, _, t) = estados(&f, fim);
    assert_eq!((t.estado, t.motivo), (Estado::Indefinido, Some(Motivo::PoucaCobertura)));
    let mut f = Fita::new();
    for i in 0..30 {
        f.t(1_000 + i * 1_000, i, 1, Buy);
    }
    let s = f.l.snapshot(30_000).unwrap().unwrap();
    assert_eq!(s.tendencia.motivo, Some(Motivo::Aquecendo));
}

#[test]
fn poucas_rajadas_suspendem_a_direcao() {
    let mut f = Fita::new();
    // 60 rajadas em 60 s, abaixo do mínimo configurado de 100.
    f.l.params.min_bursts = 100;
    for i in 0..400 {
        f.t(1_000 + i * 1_000, i / 10, 1, Buy);
    }
    let s = f.l.snapshot(400_000).unwrap().unwrap();
    assert_eq!(s.janelas[0].motivo, Some(Motivo::PoucasRajadas));
}

#[test]
fn pontuacao_segue_a_formula_inteira() {
    // Rajadas grandes e absorções num cenário misto.
    let mut f = Fita::new();
    let mut x: u64 = 7;
    let mut preco = 0i64;
    for i in 0..400 {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let side = if (x >> 33) % 3 == 0 { Sell } else { Buy };
        let q = 1 + ((x >> 40) % 9) as u64;
        preco += ((x >> 20) % 3) as i64 - 1;
        f.t(1_000 + i * 700, preco, q, side);
    }
    let now = 1_000 + 399 * 700;
    let s = f.l.snapshot(now).unwrap().unwrap();
    for (j, w) in s.janelas.iter().zip([1usize, 2]) {
        let fw = &s.fluxo.windows[w];
        assert_eq!(j.duration_ms, fw.duration_ms);
        let ident = (fw.volume.buy + fw.volume.sell) as i128;
        if let Some(p) = j.pontuacao {
            let num = 50 * fw.delta.unwrap() as i128
                + 30 * j.grandes.saldo()
                + 20 * (j.absorvidas.venda as i128 - j.absorvidas.compra as i128);
            assert_eq!(p as i128, num / ident);
            assert!((-100..=100).contains(&p));
        }
        assert!(j.grandes.compra + j.grandes.venda <= ident as u64);
    }
}

#[test]
fn rajadas_cobrem_exatamente_o_volume_identificado() {
    // Invariante: soma das rajadas (fechadas + aberta) por lado na janela é
    // igual ao volume identificado do motor na mesma janela.
    let mut f = Fita::new();
    let mut x: u64 = 99;
    let mut preco = 0i64;
    let mut t = 1_000;
    for _ in 0..3_000 {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let side = match (x >> 33) % 5 {
            0 | 1 => Buy,
            2 | 3 => Sell,
            _ => Unknown,
        };
        if (x >> 50) % 3 != 0 {
            t += ((x >> 10) % 400) as i64;
        }
        preco += ((x >> 20) % 3) as i64 - 1;
        f.t(t, preco, 1 + ((x >> 40) % 5) as u64, side);
    }
    let s = f.l.snapshot(t).unwrap().unwrap();
    for (k, fw) in s.fluxo.windows.iter().enumerate() {
        let start = t - fw.duration_ms;
        let mut soma = PorLado::default();
        for b in f.l.history.iter().chain(f.l.open.iter()) {
            if b.time_ms > start && b.time_ms <= t {
                soma.add(b.lado, b.quantidade);
            }
        }
        assert_eq!((soma.compra, soma.venda), (fw.volume.buy, fw.volume.sell), "janela {k}");
    }
}

#[test]
fn replay_repetido_da_o_mesmo_resultado() {
    let run = || {
        let mut f = cenario(|i| if i % 3 == 0 { Sell } else { Buy }, |i| (i % 17) - 8);
        let mut out = String::new();
        for b in f.l.drain_resolved() {
            out += &serde_json::to_string(&b).unwrap();
        }
        out += &serde_json::to_string(&f.l.snapshot(400_000).unwrap().unwrap()).unwrap();
        out
    };
    assert_eq!(run(), run());
}

#[test]
fn negocio_acima_de_u32_satoshi_conta_inteiro() {
    // 57 BTC em satoshi não cabe em u32: o saldo e a rajada levam o valor todo.
    let mut f = Fita::new();
    let grande: u64 = 5_712_345_678;
    f.t(1_000, 0, grande, Buy);
    let q = f.l.snapshot(1_000).unwrap().unwrap();
    assert_eq!(q.rajada_aberta.map(|r| r.quantidade), Some(grande));
}

/// Fita contínua (um negócio a cada 400 ms) em que a compra domina com
/// força `forca(i)` de 10 (3 compras e 1 venda por bloco de 4).
fn fita_relativa(p: Params, quadros: bool, ate_ms: i64) -> (Leitor, usize) {
    let mut l = Leitor::new(stream(), Rules::demo(TICK), p).unwrap();
    let mut pedidos = 0;
    let mut seq = 0u64;
    let mut time = 1_000;
    while time <= ate_ms {
        seq += 1;
        let lado = if seq % 4 == 0 { Sell } else { Buy };
        let ticks = (seq as i64 / 4) % 40;
        l.push(Trade {
            stream: stream(),
            trade_id: format!("r{seq}"),
            seq,
            time_ms: time,
            received_ms: time,
            price_micros: P0 + ticks * TICK,
            quantity: 1 + (seq % 3),
            aggressor: lado,
            buy_agent: None,
            sell_agent: None,
            trade_type: None,
        })
        .unwrap();
        if quadros {
            l.snapshot(time).unwrap();
            pedidos += 1;
        }
        time += 400;
    }
    (l, pedidos)
}

fn relativa() -> Params {
    Params {
        trend_ref_pct: 50,
        trend_ref_step_ms: 10_000,
        trend_ref_samples: 50,
        trend_ref_min_samples: 5,
        trend_ref_floor: 5,
        ..params()
    }
}

#[test]
fn pontuacao_relativa_usa_o_fixo_ate_ter_amostras() {
    let (l, _) = fita_relativa(relativa(), false, 30_000);
    let q = l.snapshot(30_000).unwrap().unwrap();
    for j in &q.janelas {
        assert!((j.amostras_referencia as usize) < 5);
        assert_eq!(j.limiar_pontuacao, 20);
    }
}

#[test]
fn pontuacao_relativa_segue_o_percentil_do_dia_com_piso() {
    let (l, _) = fita_relativa(relativa(), false, 900_000);
    let q = l.snapshot(900_000).unwrap().unwrap();
    for (k, j) in q.janelas.iter().enumerate() {
        assert!(j.amostras_referencia >= 5, "janela {k}");
        let s = &l.ref_sorted[k];
        let rank = (s.len() * 50).div_ceil(100);
        assert_eq!(j.limiar_pontuacao, s[rank - 1].max(5), "janela {k}");
        // a referência vem do próprio dia, não do fixo 20
        assert!(s.iter().all(|&v| (0..=100).contains(&v)));
    }
    // a pontuação do quadro é comparada com o limiar relativo
    let longa = &q.janelas[1];
    let lateral = longa.pontuacao.unwrap().abs() < longa.limiar_pontuacao;
    assert_eq!(longa.estado == Estado::Lateral, lateral);
}

#[test]
fn referencia_nao_depende_de_quantos_quadros_a_tela_pede() {
    let (a, n) = fita_relativa(relativa(), true, 400_000);
    let (b, _) = fita_relativa(relativa(), false, 400_000);
    assert!(n > 900);
    assert_eq!(a.ref_fifo, b.ref_fifo);
    let qa = serde_json::to_string(&a.snapshot(400_000).unwrap().unwrap()).unwrap();
    let qb = serde_json::to_string(&b.snapshot(400_000).unwrap().unwrap()).unwrap();
    assert_eq!(qa, qb);
}

#[test]
fn fita_parada_nao_gera_amostra_e_desligado_fica_no_fixo() {
    let mut p = relativa();
    p.trend_ref_min_samples = 1;
    let (mut l, _) = fita_relativa(p, false, 100_000);
    let antes = l.ref_fifo[1].len();
    // 10 minutos sem negócio: nenhuma marca do intervalo vira amostra
    l.push(Trade {
        stream: stream(),
        trade_id: "depois".into(),
        seq: (100_000 - 1_000) / 400 + 2,
        time_ms: 700_000,
        received_ms: 700_000,
        price_micros: P0,
        quantity: 1,
        aggressor: Buy,
        buy_agent: None,
        sell_agent: None,
        trade_type: None,
    })
    .unwrap();
    assert_eq!(l.ref_fifo[1].len(), antes);
    let (l0, _) = fita_relativa(params(), false, 400_000);
    let q = l0.snapshot(400_000).unwrap().unwrap();
    assert!(q.janelas.iter().all(|j| j.amostras_referencia == 0 && j.limiar_pontuacao == 20));
}

#[test]
fn parametros_relativos_invalidos_sao_recusados() {
    for mude in [
        |p: &mut Params| p.trend_ref_pct = 100,
        |p: &mut Params| p.trend_ref_step_ms = 0,
        |p: &mut Params| p.trend_ref_min_samples = 0,
        |p: &mut Params| p.trend_ref_samples = 2,
        |p: &mut Params| p.trend_ref_floor = 0,
    ] {
        let mut p = relativa();
        mude(&mut p);
        assert!(Leitor::new(stream(), Rules::demo(TICK), p).is_err());
    }
}
