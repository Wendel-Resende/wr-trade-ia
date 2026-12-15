//! r63: conferência de todas as ferramentas da mesa numa gravação.
//!
//! `wt-mesa conferir --pasta <sessão>` passa a gravação inteira pelo mesmo
//! caminho do replay da tela (`processar_proxima`) e, em vários pontos,
//! confere cada ferramenta contra uma recontagem feita à parte, direto das
//! linhas brutas da fita (preço, quantidade e a marca `m` da Binance).
//! No fim, exercita o simulador de ordens, o agente de IA (aprovação na
//! tela e "sozinho com limites"), a exportação e o backtest.
//!
//! Só lê a gravação: nada é gravado na pasta da sessão. A fila do agente
//! usa uma pasta temporária própria. Nenhuma ordem sai do simulador.

use super::*;
use std::collections::BTreeMap;

/// Uma conferência (uma ferramenta ou uma regra).
struct Item {
    titulo: &'static str,
    pontos: u64,
    falhas: u64,
    primeira: Option<String>,
}

#[derive(Default)]
struct Relatorio {
    itens: BTreeMap<&'static str, Item>,
    ordem: Vec<&'static str>,
    info: Vec<(String, String)>,
}

impl Relatorio {
    fn checar(&mut self, chave: &'static str, titulo: &'static str, ok: bool, det: impl FnOnce() -> String) {
        if !self.itens.contains_key(chave) {
            self.ordem.push(chave);
            self.itens.insert(chave, Item { titulo, pontos: 0, falhas: 0, primeira: None });
        }
        let it = self.itens.get_mut(chave).expect("item");
        it.pontos += 1;
        if !ok {
            it.falhas += 1;
            if it.primeira.is_none() {
                it.primeira = Some(det());
            }
        }
    }

    fn info(&mut self, nome: &str, valor: impl Into<String>) {
        self.info.push((nome.to_string(), valor.into()));
    }

    fn falhas(&self) -> u64 {
        self.itens.values().map(|i| i.falhas).sum()
    }

    fn json(&self, pasta: &str) -> Value {
        json!({
            "pasta": pasta,
            "resultado": if self.falhas() == 0 { "PASS" } else { "FAIL" },
            "aviso": "conferência da gravação: o que a mesa mostra contra a recontagem das linhas brutas; \
                      não é previsão nem recomendação",
            "conferencias": self.ordem.iter().map(|k| {
                let i = &self.itens[k];
                json!({ "chave": k, "titulo": i.titulo, "pontos": i.pontos, "falhas": i.falhas,
                         "resultado": if i.falhas == 0 { "PASS" } else { "FAIL" },
                         "primeira_falha": i.primeira })
            }).collect::<Vec<_>>(),
            "dados": self.info.iter().map(|(k, v)| json!({ "nome": k, "valor": v })).collect::<Vec<_>>(),
        })
    }

    fn texto(&self, pasta: &str) -> String {
        let mut s = String::new();
        s.push_str(&format!("# Conferência das ferramentas: {}\n\n", if self.falhas() == 0 { "PASS" } else { "FAIL" }));
        s.push_str(&format!("Gravação: {pasta}\n\n## Dados da gravação\n\n"));
        for (k, v) in &self.info {
            s.push_str(&format!("- {k}: {v}\n"));
        }
        s.push_str("\n## Ferramentas\n\n| Ferramenta | Resultado | Pontos | Falhas |\n|---|---|---|---|\n");
        for k in &self.ordem {
            let i = &self.itens[k];
            s.push_str(&format!("| {} | {} | {} | {} |\n", i.titulo,
                                if i.falhas == 0 { "PASS" } else { "FAIL" }, i.pontos, i.falhas));
        }
        let ruins: Vec<&Item> = self.ordem.iter().map(|k| &self.itens[k]).filter(|i| i.falhas > 0).collect();
        if !ruins.is_empty() {
            s.push_str("\n## Primeira falha de cada uma\n\n");
            for i in ruins {
                s.push_str(&format!("- {}: {}\n", i.titulo, i.primeira.as_deref().unwrap_or("")));
            }
        }
        s
    }
}

/// Decimal da fita ("90012.34", "0.00123") para inteiro com `casas`
/// casas. Recontagem própria, sem passar pelo leitor do núcleo.
fn decimal(s: &str, casas: u32) -> Option<i128> {
    let s = s.trim();
    if s.is_empty() || s.starts_with('-') {
        return None;
    }
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    if !int.chars().all(|c| c.is_ascii_digit()) || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let frac = frac.trim_end_matches('0');
    if frac.len() > casas as usize {
        return None;
    }
    let i: i128 = if int.is_empty() { 0 } else { int.parse().ok()? };
    let mut f: i128 = if frac.is_empty() { 0 } else { frac.parse().ok()? };
    f *= 10i128.pow(casas - frac.len() as u32);
    Some(i * 10i128.pow(casas) + f)
}

/// Negócio recontado da linha bruta.
#[derive(Clone, Copy)]
struct Bruto {
    t: i64,
    preco: i64,
    qtd: u64,
    /// 0 compra, 1 venda, 2 desconhecido
    lado: usize,
    recep: i64,
    conta: bool,
    /// Corretoras (compradora, vendedora), só onde a fonte informa.
    corretoras: (Option<u64>, Option<u64>),
}

fn bruto_da_linha(v: &Value) -> Option<(i64, Option<i64>, Option<u64>, usize, i64)> {
    if v.get("tipo").and_then(|t| t.as_str()) != Some("trade") {
        return None;
    }
    let raw = match v.get("raw") {
        Some(p) if p.is_object() => p.clone(),
        Some(Value::String(t)) => serde_json::from_str(t).unwrap_or(Value::Null),
        _ => Value::Null,
    };
    let t = raw.get("t").and_then(|x| x.as_i64()).unwrap_or(i64::MIN);
    let preco = raw.get("p").and_then(|x| x.as_str()).and_then(|s| decimal(s, 6)).and_then(|x| i64::try_from(x).ok());
    let qtd = raw.get("q").and_then(|x| x.as_str()).and_then(|s| decimal(s, 8)).and_then(|x| u64::try_from(x).ok());
    let lado = match raw.get("m") {
        Some(Value::Bool(true)) => 1,
        Some(Value::Bool(false)) => 0,
        _ => 2,
    };
    let recep = v.get("received_local_ms").and_then(|x| x.as_i64()).unwrap_or(0);
    Some((t, preco, qtd, lado, recep))
}

/// Somas independentes até o ponto processado.
#[derive(Default)]
struct Somas {
    lados: [u64; 3],
    n: [u64; 3],
    n_contados: u64,
    duplicatas: u64,
    vwap_num: i128,
    abertura: Option<i64>,
    ultimo: Option<i64>,
    max: Option<i64>,
    min: Option<i64>,
}

impl Somas {
    fn total(&self) -> u64 {
        self.lados.iter().sum()
    }
}

const NOME_LADO: [&str; 3] = ["buy", "sell", "unknown"];

/// Passos do gráfico de range usados na conferência.
const RANGE_PASSOS: i64 = 500;

fn u(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(u64::MAX)
}

fn i(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(i64::MIN)
}

/// Confere todas as ferramentas no ponto já processado.
fn checar_ponto(st: &EstadoFeed, brutos: &[Bruto], s: &Somas, r: &mut Relatorio) {
    let sessao = st.sessao.as_ref().expect("sessão");
    let vistos = st.negocios_vistos.min(sessao.negocios.len());
    let negs = &sessao.negocios[..vistos];
    let onde = format!("linha {} de {}", st.pos, sessao.fita.len());
    let [compra, venda, desc] = s.lados;
    let total = s.total();
    let e = estado_json(st);

    // saldo de agressão (painel e fita)
    let liq = compra as i128 - venda as i128;
    r.checar("saldo", "Saldo de agressão", e["saldo"]["liquido_sats"].as_i64() == Some(liq as i64)
             && e["saldo"]["compra_btc"].as_str() == Some(btc_fmt(compra).as_str())
             && e["saldo"]["venda_btc"].as_str() == Some(btc_fmt(venda).as_str()),
             || format!("{onde}: mesa {} / {} / {}, recontagem {} / {} / {}", e["saldo"]["compra_btc"],
                        e["saldo"]["venda_btc"], e["saldo"]["liquido_sats"], btc_fmt(compra), btc_fmt(venda), liq));
    let ult_conta = negs.iter().rev().find(|n| n.conta);
    r.checar("fita", "Fita (Times & Trades) e saldo acumulado", ult_conta.map_or(compra == 0 && venda == 0, |n|
             n.saldo_compra_sats == compra && n.saldo_venda_sats == venda)
             && e["negocios"].as_array().is_some_and(|a| a.iter().all(|x| x["agressor"].as_str().is_some()))
             && st.negocios_vistos == brutos.len(),
             || format!("{onde}: fita {:?} vs recontagem {compra}/{venda}; negócios {} vs {}",
                        ult_conta.map(|n| (n.saldo_compra_sats, n.saldo_venda_sats)), st.negocios_vistos, brutos.len()));
    r.checar("desconhecido", "Agressor desconhecido fora do saldo",
             e["footprint"]["total_desconhecido_sats"].as_str() == Some(desc.to_string().as_str())
             && negs.iter().filter(|n| n.conta && n.agressor == "unknown").map(|n| n.qtd_sats).sum::<u64>() == desc,
             || format!("{onde}: footprint {} vs recontagem {desc}", e["footprint"]["total_desconhecido_sats"]));

    // resumo, preço e VWAP
    let res = &e["metricas"]["resumo_sessao"];
    if s.n_contados > 0 {
        r.checar("resumo", "Resumo da sessão (abertura, máxima, mínima, último, volume)",
                 u(&res["volume_sats"]) == total && res["abertura_micros"].as_i64() == s.abertura
                 && res["maximo_micros"].as_i64() == s.max && res["minimo_micros"].as_i64() == s.min
                 && res["ultimo_micros"].as_i64() == s.ultimo,
                 || format!("{onde}: mesa {res} vs volume {total} ab {:?} máx {:?} mín {:?} últ {:?}",
                            s.abertura, s.max, s.min, s.ultimo));
        let vw = (s.vwap_num / total as i128) as i64;
        r.checar("vwap", "VWAP", st.metricas.vwap_num == s.vwap_num && st.metricas.vwap_den == total as i128
                 && e["metricas"]["vwap_micros"].as_i64() == Some(vw),
                 || format!("{onde}: mesa {} vs recontagem {vw}", e["metricas"]["vwap_micros"]));
    }
    r.checar("contados", "Negócios contados (reenvio conta uma vez)", st.metricas.n_contados == s.n_contados,
             || format!("{onde}: mesa {} vs recontagem {}", st.metricas.n_contados, s.n_contados));

    // candles em vários tempos
    for periodo in [1_000i64, 5_000, 60_000, 300_000] {
        let velas = st.metricas.candles_periodo(periodo);
        let mut esperado: BTreeMap<i64, (u64, u64, u64, u64)> = BTreeMap::new();
        for b in brutos.iter().filter(|b| b.conta) {
            let x = esperado.entry(b.recep.div_euclid(periodo)).or_default();
            x.0 += b.qtd;
            x.3 += 1;
            match b.lado { 0 => x.1 += b.qtd, 1 => x.2 += b.qtd, _ => {} }
        }
        let mesa: BTreeMap<i64, (u64, u64, u64, u64)> = velas.iter()
            .map(|(k, c)| (*k, (c.vol_sats, c.vol_buy_sats, c.vol_sell_sats, c.n))).collect();
        let forma = velas.iter().all(|(_, c)| c.l <= c.o.min(c.c) && c.h >= c.o.max(c.c) && c.l > 0)
            && velas.first().map(|v| v.1.o) == s.abertura.filter(|_| s.n_contados > 0).or(velas.first().map(|v| v.1.o))
            && velas.last().map(|v| v.1.c) == s.ultimo.filter(|_| s.n_contados > 0).or(velas.last().map(|v| v.1.c))
            && velas.iter().map(|v| v.1.h).max() == s.max.filter(|_| s.n_contados > 0)
            && velas.iter().map(|v| v.1.l).min() == s.min.filter(|_| s.n_contados > 0);
        let dif = esperado.iter().find(|(k, v)| mesa.get(k) != Some(v)).map(|(k, v)| (*k, *v, mesa.get(k).copied()));
        r.checar("velas", "Gráfico de candles (1 s, 5 s, 1 min, 5 min)",
                 esperado.len() == mesa.len() && dif.is_none() && (forma || s.n_contados == 0),
                 || format!("{onde}, período {periodo} ms: {} velas vs {} esperadas; diferença {:?}; forma ok {forma}",
                            mesa.len(), esperado.len(), dif));
    }

    // Cumulative Delta: caminho do delta em cada vela, refeito negócio a negócio
    for periodo in [1_000i64, 60_000, 300_000] {
        let mut esperado: BTreeMap<i64, (i64, i64, i64)> = BTreeMap::new();
        for b in brutos.iter().filter(|b| b.conta) {
            let x = esperado.entry(b.recep.div_euclid(periodo)).or_default();
            x.0 += match b.lado { 0 => b.qtd as i64, 1 => -(b.qtd as i64), _ => 0 };
            x.1 = x.1.max(x.0);
            x.2 = x.2.min(x.0);
        }
        let mesa: BTreeMap<i64, (i64, i64, i64)> = st.metricas.candles_periodo(periodo).iter()
            .map(|(k, c)| (*k, (c.liq as i64, c.faixa.max, c.faixa.min))).collect();
        r.checar("cumdelta", "Cumulative Delta (candles do saldo)", mesa == esperado,
                 || format!("{onde}, período {periodo} ms: primeira diferença {:?}",
                            esperado.iter().find(|(k, v)| mesa.get(k) != Some(v)).map(|(k, v)| (*k, *v, mesa.get(k).copied()))));
    }

    // volume por preço e footprint
    let mut vp: BTreeMap<i64, (u64, u64, u64)> = BTreeMap::new();
    for b in brutos.iter().filter(|b| b.conta) {
        let x = vp.entry(b.preco.div_euclid(10_000)).or_default();
        x.0 += b.qtd;
        match b.lado { 0 => x.1 += b.qtd, 1 => x.2 += b.qtd, _ => {} }
    }
    r.checar("volpreco", "Volume por preço", vp == st.metricas.vol_preco,
             || format!("{onde}: {} níveis na mesa vs {} na recontagem; primeira diferença {:?}",
                        st.metricas.vol_preco.len(), vp.len(),
                        vp.iter().find(|(k, v)| st.metricas.vol_preco.get(k) != Some(v))));
    let f = &st.metricas.foot;
    let (fb, fs, fu) = f.velas.values().fold((0i128, 0i128, 0i128), |a, v| (a.0 + v.buy, a.1 + v.sell, a.2 + v.unk));
    let celulas = f.velas.values().flat_map(|v| v.por_preco.values()).fold((0i128, 0i128, 0i128),
        |a, c| (a.0 + c.0, a.1 + c.1, a.2 + c.2));
    r.checar("footprint", "Footprint (executado por preço na vela)",
             f.total_buy == compra as i128 && f.total_sell == venda as i128 && f.total_unk == desc as i128
             && (fb, fs, fu) == (compra as i128, venda as i128, desc as i128) && celulas == (fb, fs, fu),
             || format!("{onde}: totais {}/{}/{}, velas {fb}/{fs}/{fu}, células {:?}, recontagem {compra}/{venda}/{desc}",
                        f.total_buy, f.total_sell, f.total_unk, celulas));

    // fita em abas (Binance: por faixa de tamanho)
    let filtro = json!({});
    let abas: Vec<Result<Value, String>> = wt_core::fita_abas::ABAS.iter()
        .map(|a| fita_abas_json(st, a, &filtro, 5000, 60_000)).collect();
    let ok_abas = abas.iter().all(|a| a.is_ok());
    let soma = |v: &Value, campo: &str| v["linhas"].as_array().map_or(u64::MAX, |l| l.iter().map(|x| u(&x[campo])).sum());
    let (mut ok_c, mut ok_v, mut ok_s, mut ok_o) = (false, false, false, false);
    let mut det = String::new();
    if let [Ok(oo), Ok(cc), Ok(vv), Ok(ss), Ok(_)] = &abas[..] {
        ok_c = u(&cc["total_qtd_sats"]) == compra && soma(cc, "qtd_sats") == compra;
        ok_v = u(&vv["total_qtd_sats"]) == venda && soma(vv, "qtd_sats") == venda;
        // com corretora (B3) as abas somam tudo o que cada uma comprou e
        // vendeu, não só a agressão: recontagem corretora por corretora
        let mut cor: BTreeMap<u64, [u64; 4]> = BTreeMap::new();
        for b in brutos.iter().filter(|b| b.conta) {
            if let Some(c) = b.corretoras.0 {
                let x = cor.entry(c).or_default();
                x[0] += b.qtd;
                if b.lado == 0 { x[2] += b.qtd; }
            }
            if let Some(c) = b.corretoras.1 {
                let x = cor.entry(c).or_default();
                x[1] += b.qtd;
                if b.lado == 1 { x[3] += b.qtd; }
            }
        }
        let com_corretora = !cor.is_empty();
        let bate = |v: &Value, campo: &str, k: usize| {
            let l = v["linhas"].as_array().cloned().unwrap_or_default();
            l.len() == cor.values().filter(|x| x[k] > 0).count()
                && l.iter().all(|x| cor.get(&u(&x["corretora"])).is_some_and(|c| c[k] == u(&x[campo])))
        };
        if com_corretora {
            ok_c = bate(cc, "qtd_sats", 0);
            ok_v = bate(vv, "qtd_sats", 1);
        }
        let sl = ss["linhas"].as_array().cloned().unwrap_or_default();
        let agc: u64 = sl.iter().map(|x| u(&x["agressao_compra_sats"])).sum();
        let agv: u64 = sl.iter().map(|x| u(&x["agressao_venda_sats"])).sum();
        let unk: u64 = sl.iter().map(|x| x["desconhecido_sats"].as_u64().unwrap_or(0)).sum();
        ok_s = (agc, agv, unk) == (compra, venda, desc)
            && sl.iter().all(|x| x["saldo_sats"].as_i64() == x["agressao_liquida_sats"].as_i64());
        if com_corretora {
            ok_s = sl.len() == cor.len() && sl.iter().all(|x| cor.get(&u(&x["corretora"])).is_some_and(|c| {
                x["saldo_sats"].as_i64() == Some(c[0] as i64 - c[1] as i64)
                    && u(&x["agressao_compra_sats"]) == c[2] && u(&x["agressao_venda_sats"]) == c[3]
            }));
        }
        let grupos = u(&oo["total"]);
        let lin = oo["linhas"].as_array().cloned().unwrap_or_default();
        ok_o = if grupos as usize == lin.len() {
            soma(oo, "qtd_sats") == total && lin.iter().map(|x| u(&x["n"])).sum::<u64>() == s.n_contados
        } else {
            lin.len() == 5000
        };
        det = format!("compradores {} / {} vs {compra}; vendedores {} / {} vs {venda}; saldo {agc}/{agv}/{unk}; \
                       ordem original {} grupos, soma {}", cc["total_qtd_sats"], soma(cc, "qtd_sats"),
                      vv["total_qtd_sats"], soma(vv, "qtd_sats"), grupos, soma(oo, "qtd_sats"));
    }
    r.checar("fita_abas", "Fita em abas (Ordem Original, Compradores, Vendedores, Saldo, Evolução)",
             ok_abas && ok_c && ok_v && ok_s && ok_o,
             || format!("{onde}: {} {det}", abas.iter().filter_map(|a| a.as_ref().err()).cloned().collect::<Vec<_>>().join("; ")));

    // Super DOM
    let d = &e["dom"];
    if let Some(agora) = st.instante_ms {
        let mut ex = [0u64; 3];
        for b in brutos.iter().rev() {
            if b.recep <= agora - dom::JANELA_MS {
                break;
            }
            if b.conta && b.recep <= agora {
                ex[b.lado] += b.qtd;
            }
        }
        let j = &d["exec_janela"];
        let linhas_ok = d["linhas"].as_array().is_some_and(|l| {
            let soma_c: u64 = l.iter().map(|x| u(&x["exec_compra"])).sum();
            let soma_v: u64 = l.iter().map(|x| u(&x["exec_venda"])).sum();
            soma_c <= ex[0] && soma_v <= ex[1]
                && l.windows(2).all(|w| i(&w[0]["preco_micros"]) > i(&w[1]["preco_micros"]))
        });
        r.checar("dom", "Super DOM (executado na janela, escada de preços)",
                 u(&j["compra_sats"]) == ex[0] && u(&j["venda_sats"]) == ex[1] && u(&j["desconhecido_sats"]) == ex[2]
                 && linhas_ok && d["ultimo"]["preco_micros"].as_i64() == s.ultimo.filter(|_| s.n_contados > 0),
                 || format!("{onde}: janela {j} vs recontagem {ex:?}; escada ok {linhas_ok}; último {} vs {:?}",
                            d["ultimo"]["preco_micros"], s.ultimo));
    }
    // livro: com livro válido, melhor compra abaixo da melhor venda
    if d["livro_valido"] == json!(true) {
        let (b, a) = (d["melhor_compra_micros"].as_i64(), d["melhor_venda_micros"].as_i64());
        r.checar("livro", "Livro de ofertas válido sem cruzar", match (b, a) { (Some(b), Some(a)) => b < a, _ => true },
                 || format!("{onde}: melhor compra {b:?} ≥ melhor venda {a:?} com o livro marcado válido"));
    }

    // leitura de agressão, tendência e alertas
    let ag = &e["agressao"];
    let (mut ac, mut av) = (0u64, 0u64);
    if let Some(c) = ag["contagem"].as_object() {
        for t in c.values() {
            ac += t["compra"]["volume_sats"].as_u64().unwrap_or(0);
            av += t["venda"]["volume_sats"].as_u64().unwrap_or(0);
        }
    }
    let agora = st.instante_ms.unwrap_or(i64::MAX);
    let marcas_ok = e["metricas"]["marcas_agressao"].as_array().is_some_and(|m|
        m.iter().all(|x| x["recep_ms"].as_i64().map_or(true, |h| h <= agora)));
    r.checar("agressao", "Tipos de agressão (rajadas, absorção, varredura, iniciativa)",
             ac <= compra && av <= venda && marcas_ok && ag["estado"].as_str().is_some(),
             || format!("{onde}: rajadas compra {ac} > {compra} ou venda {av} > {venda}, ou marca no futuro ({marcas_ok})"));
    r.checar("tendencia", "Tendência pela agressão",
             ag["tendencia"]["estado"].as_str().is_some() && ag["tendencia"]["rotulo"].as_str().is_some(),
             || format!("{onde}: tendência sem estado: {}", ag["tendencia"]));
    let al = &e["alertas"];
    let lista = al["lista"].as_array().cloned().unwrap_or_default();
    r.checar("alertas", "Alertas de fluxo (só depois do fato)",
             lista.iter().all(|x| x["recep_ms"].as_i64().map_or(false, |h| h <= agora))
             && u(&al["total"]) >= lista.len() as u64
             && lista.windows(2).all(|w| u(&w[0]["n"]) > u(&w[1]["n"]) || u(&w[0]["n"]) < u(&w[1]["n"])),
             || format!("{onde}: alerta com hora depois de {agora} ou total {} menor que a lista {}", al["total"], lista.len()));

    // gráfico de range
    if let Some(rg) = st.range.borrow().as_ref() {
        let faixa = rg.passos * rg.tick_micros;
        let (v, c, w, k) = rg.velas.iter().fold((0u64, 0u64, 0u64, 0u64), |a, x|
            (a.0 + x.vol_sats, a.1 + x.compra_sats, a.2 + x.venda_sats, a.3 + x.desconhecido_sats));
        r.checar("range", "Gráfico de range", (v, c, w, k) == (total, compra, venda, desc)
                 && rg.velas.iter().all(|x| x.h - x.l <= faixa && x.l <= x.o.min(x.c) && x.h >= x.o.max(x.c)),
                 || format!("{onde}: range {v}/{c}/{w}/{k} vs {total}/{compra}/{venda}/{desc}"));
    }
    // mapa de calor (depois de algum livro aplicado)
    if st.last_prof_ms.is_some() && st.calor_on {
        let m = &e["metricas"]["mapa_calor"];
        r.checar("calor", "Mapa de calor do livro", !m.is_null() && st.metricas.calor.amostras() > 0,
                 || format!("{onde}: mapa vazio com livro aplicado ({} amostras)", st.metricas.calor.amostras()));
    }
}

fn agente_pedido(id: &str, simbolo: &str, acao: &str, lado: &str, qtd: i64, razao: &str, parede: i64) -> String {
    json!({ "id": id, "acao": acao, "simbolo": simbolo, "lado": lado, "qtd_sats": qtd, "tipo": "mercado",
            "razao": razao, "dados": {"conferencia": true}, "enviado_ms": parede }).to_string()
}

fn registro_de<'a>(reg: &'a Value, id: &str) -> Option<&'a Value> {
    // o registro vem do mais novo para o mais antigo: a primeira decisão
    // de cada pedido é a mais antiga
    reg["registro"].as_array()?.iter().rev().find(|x| x["pedido"] == id)
}

/// Agente de IA no simulador: aprovação na tela, sozinho com limites,
/// recusas por limite e por regra, parada geral.
fn conferir_agente(st: &mut EstadoFeed, tmp: &std::path::Path, r: &mut Relatorio) {
    let parede = wall_ms();
    let simbolo = st.ativo.simbolo.clone();
    st.agente.abrir_sessao(Some(tmp));
    let q = qtd_de_teste(st);
    let lim = agente::LimitesAgente {
        max_ordem_sats: q, max_posicao_sats: 4 * q, max_perda_dia_micros: 1_000_000_000_000,
        max_ordens: 2, periodo_s: 60, inicio_min: 0, fim_min: 1439, ativos: vec![simbolo.clone()],
    };
    let lim_ok = st.agente.definir_limites(lim);
    r.checar("agente_limites", "Agente: limites na tela", lim_ok.is_ok(), || format!("{lim_ok:?}"));
    let ctx_de = |st: &EstadoFeed| agente_contexto(st, parede);
    let enviar = |st: &mut EstadoFeed, linha: String| {
        let (simb, queda, livro_ok) = ctx_de(st);
        let ctx = agente::Contexto { simbolo: &simb, instante_ms: st.instante_ms, parede_ms: parede, queda, livro_ok };
        st.agente.processar_linha(&mut st.ordens, &ctx, &linha);
    };

    // 1) aprovação na tela: vira proposta, nada é enviado
    enviar(st, agente_pedido("conf-aprov", &simbolo, "ordem", "compra", q, "conferência: modo aprovação", parede));
    let a = st.agente.json(&st.ordens, st.instante_ms);
    let reg = registro_de(&a, "conf-aprov").cloned().unwrap_or(Value::Null);
    let prop = reg["proposta"].as_u64();
    let o = st.ordens.json();
    let pendente = o["propostas"].as_array().and_then(|p| p.iter().find(|x| x["id"].as_u64() == prop))
        .is_some_and(|x| x["aguardando"] == json!(true) && x["agente"]["pedido"] == "conf-aprov");
    r.checar("agente_aprovacao", "Agente: modo aprovação vira proposta na tela",
             reg["aceito"] == json!(true) && pendente && reg["ordem"].is_null(),
             || format!("registro {reg}"));
    if let Some(id) = prop {
        let _ = st.ordens.recusar(id);
    }

    // 2) liga "sozinho com limites" (só pela tela)
    let lig = cmd_agente_modo(st, true, parede);
    r.checar("agente_ligar", "Agente: ligar sozinho com limites", lig.is_ok() && st.agente.autonomo,
             || format!("{lig:?}"));
    if !st.agente.autonomo {
        return;
    }
    enviar(st, agente_pedido("conf-auto1", &simbolo, "ordem", "compra", q, "conferência: dentro do limite", parede));
    enviar(st, agente_pedido("conf-grande", &simbolo, "ordem", "compra", 2 * q, "conferência: acima do limite", parede));
    enviar(st, agente_pedido("conf-auto2", &simbolo, "ordem", "venda", q, "conferência: segunda ordem", parede));
    enviar(st, agente_pedido("conf-auto3", &simbolo, "ordem", "compra", q, "conferência: passa do período", parede));
    enviar(st, agente_pedido("conf-semrazao", &simbolo, "ordem", "compra", q, "  ", parede));
    enviar(st, agente_pedido("conf-ativo", "ATIVOERRADO", "ordem", "compra", q, "conferência: outro ativo", parede));
    enviar(st, agente_pedido("conf-auto1", &simbolo, "ordem", "compra", q, "conferência: repetido", parede));
    let a = st.agente.json(&st.ordens, st.instante_ms);
    let dec = |id: &str| registro_de(&a, id).map(|x| (x["aceito"] == json!(true), x["decisao"].as_str().unwrap_or("").to_string(),
                                                     x["ordem"].as_str().map(str::to_string)));
    let a1 = dec("conf-auto1");
    let a2 = dec("conf-auto2");
    let ok_envio = matches!((&a1, &a2), (Some((true, _, Some(_))), Some((true, _, Some(_)))));
    r.checar("agente_autonomo", "Agente: envia sozinho dentro dos limites", ok_envio,
             || format!("{a1:?} {a2:?}"));
    let recusado = |id: &str, trecho: &str| dec(id).is_some_and(|(ok, d, _)| !ok && d.contains(trecho));
    let regras = [("conf-grande", "limite"), ("conf-auto3", "já foram 2 ordens"),
                  ("conf-semrazao", "motivo"), ("conf-ativo", "diferente"), ("conf-auto1", "repetido")];
    for (id, trecho) in regras {
        r.checar("agente_recusas", "Agente: recusa acima do limite, por período, sem motivo, outro ativo, repetido",
                 a["registro"].as_array().is_some_and(|l| l.iter().any(|x| x["pedido"] == id && x["aceito"] == json!(false)
                     && x["decisao"].as_str().is_some_and(|d| d.contains(trecho)))) || recusado(id, trecho),
                 || format!("{id}: esperava recusa com \"{trecho}\"; registro {:?}", dec(id)));
    }
    // 3) parada geral
    let p = cmd_agente_parar(st);
    let a = st.agente.json(&st.ordens, st.instante_ms);
    r.checar("agente_parada", "Agente: parada geral desliga e cancela",
             !st.agente.autonomo && a["desligado_motivo"].as_str().is_some_and(|m| m.contains("parada geral")),
             || format!("parada {p}; agente {}", a["desligado_motivo"]));
}

/// Simulador: ordem a mercado aprovada, ordem limite e cancelamento.
struct OrdensConferencia {
    mercado: Option<String>,
    limite: Option<(String, i64)>,
    erro: Option<String>,
}

fn abrir_ordens(st: &mut EstadoFeed) -> OrdensConferencia {
    let q = qtd_de_teste(st);
    let tick = st.ativo.tick_micros.max(1);
    let mut oc = OrdensConferencia { mercado: None, limite: None, erro: None };
    let r1 = st.ordens.propor(&ordens::Pedido { lado: "compra".into(), qtd_sats: q, tipo: ordens::Tipo::Mercado, preco_micros: None })
        .and_then(|id| st.ordens.aprovar(id));
    match r1 {
        Ok(b) => oc.mercado = Some(b),
        Err(e) => oc.erro = Some(format!("mercado: {e}")),
    }
    // venda limitada bem acima do último: deve ficar aberta e depois ser cancelada
    if let Some(ult) = st.sessao.as_ref().and_then(|s| s.negocios[..st.negocios_vistos].iter().rev().find(|n| n.conta)) {
        let alvo = (ult.preco_micros + ult.preco_micros / 10) / tick * tick;
        let r2 = st.ordens.propor(&ordens::Pedido { lado: "venda".into(), qtd_sats: q, tipo: ordens::Tipo::Limite,
                                                    preco_micros: Some(alvo) })
            .and_then(|id| st.ordens.aprovar(id));
        match r2 {
            Ok(b) => oc.limite = Some((b, alvo)),
            Err(e) => oc.erro = Some(format!("limite: {e}")),
        }
    }
    oc
}

fn fechar_ordens(st: &mut EstadoFeed, oc: &OrdensConferencia, s: &Somas, r: &mut Relatorio) {
    let o = st.ordens.json();
    let achar = |id: &str| o["ordens"].as_array().and_then(|l| l.iter().find(|x| x["ordem"] == id)).cloned();
    let m = oc.mercado.as_deref().and_then(achar);
    let preco = m.as_ref().and_then(|x| x["preco_medio_micros"].as_i64());
    let ok_m = m.as_ref().is_some_and(|x| x["status"].as_str().is_some()
        && u(&x["executado_sats"]) == u(&x["qtd_sats"]))
        && preco.is_some_and(|p| s.min.is_some_and(|mn| p >= mn) && s.max.is_some_and(|mx| p <= mx));
    r.checar("ordens_mercado", "Simulador: ordem a mercado aprovada e executada no preço da fita",
             oc.erro.is_none() && ok_m, || format!("erro {:?}; ordem {m:?}; faixa {:?}..{:?}", oc.erro, s.min, s.max));
    let lim = oc.limite.as_ref().and_then(|(id, _)| achar(id));
    r.checar("ordens_limite", "Simulador: ordem limitada fica no livro sem executar fora do preço",
             lim.as_ref().is_some_and(|x| x["ativa"] == json!(true) && u(&x["executado_sats"]) == 0),
             || format!("{lim:?}"));
    if let Some((id, _)) = &oc.limite {
        let c = st.ordens.cancelar(id);
        r.checar("ordens_cancelar", "Simulador: cancelar ordem", c.is_ok(), || format!("{c:?}"));
    }
    let res = &o["resultado_total_micros"];
    let soma = i(&o["resultado_realizado_micros"]).saturating_add(i(&o["resultado_aberto_micros"]));
    r.checar("ordens_resultado", "Simulador: posição e resultado coerentes",
             o["simulado"] == json!(true) && i(res) == soma && o["posicao_sats"].as_i64().is_some(),
             || format!("total {res} vs realizado+aberto {soma}"));
}

const SATS_BTC: i64 = 100_000_000;

/// Quantidade das ordens de teste: 1% do limite da mesa; na B3, 1 contrato
/// (lá não existe fração).
fn qtd_de_teste(st: &EstadoFeed) -> i64 {
    if st.ativo.eh_b3() {
        return SATS_BTC;
    }
    (st.ordens.json()["limites"]["max_ordem_sats"].as_i64().unwrap_or(SATS_BTC) / 100).max(1)
}

pub(crate) fn conferir_pasta(pasta: &str, pontos: usize) -> Result<(Value, String), String> {
    let mut st = EstadoFeed::novo();
    carregar_no_estado(&mut st, pasta)?;
    if !st.bloqueios.is_empty() {
        return Err(format!("sessão bloqueada: {}", st.bloqueios.join("; ")));
    }
    st.calor_on = true;
    set_range(&mut st, RANGE_PASSOS)?;
    let mut r = Relatorio::default();
    let (n_linhas, meta_origem, simbolo) = {
        let s = st.sessao.as_ref().expect("sessão");
        (s.fita.len(), s.origem.clone(), s.simbolo.clone())
    };
    r.info("Ativo", simbolo);
    r.info("Origem dos dados", meta_origem);
    r.info("Linhas da fita", n_linhas.to_string());
    // pregão passado da B3 vem sem livro: o simulador e o agente recusam
    // trabalhar sem livro, então não há o que conferir neles
    let sem_livro = st.sessao.as_ref().is_some_and(|s| s.meta["livro"] == json!("ausente"));
    if sem_livro {
        r.info("Não conferidos", "simulador de ordens e agente (gravação sem livro)");
    }
    let pontos = pontos.clamp(1, 1000);
    let marcas: Vec<usize> = (1..=pontos).map(|k| (n_linhas * k / pontos).max(1)).collect();
    // ordens primeiro (a parada geral do agente cancela tudo no simulador)
    let pos_ordens = n_linhas * 3 / 10;
    let pos_ordens_fim = n_linhas * 9 / 20;
    let pos_agente = n_linhas * 3 / 5;
    let tmp = std::env::temp_dir().join(format!("wt-conferir-{}-{}", std::process::id(), wall_ms()));
    std::fs::create_dir_all(&tmp).map_err(|e| format!("pasta temporária: {e}"))?;

    let mut brutos: Vec<Bruto> = Vec::new();
    let mut vistos_t: std::collections::HashSet<i64> = Default::default();
    let mut somas = Somas::default();
    let mut parser_falhas = 0u64;
    let mut parser_primeira: Option<String> = None;
    let mut livro_invalido = 0u64;
    let mut livro_cruzado = 0u64;
    let mut eventos_livro = 0u64;
    let mut oc: Option<OrdensConferencia> = None;
    let mut ordens_fechadas = false;
    let mut agente_feito = false;
    let mut prox = 0usize;
    loop {
        let pos = st.pos;
        let linha = st.sessao.as_ref().and_then(|s| (pos < s.fita.len()).then(|| s.fita.linha(pos).into_owned()));
        let Some(linha) = linha else { break };
        if !processar_proxima(&mut st) {
            break;
        }
        if let Some((t, p, q, lado, recep)) = bruto_da_linha(&linha) {
            let conta = vistos_t.insert(t);
            let corretoras = (linha["compradora"].as_u64(), linha["vendedora"].as_u64());
            let b = Bruto { t, preco: p.unwrap_or(0), qtd: q.unwrap_or(0), lado, recep, conta, corretoras };
            let k = brutos.len();
            brutos.push(b);
            if let Some(n) = st.sessao.as_ref().and_then(|s| s.negocios.get(k)) {
                let igual = n.t == b.t && n.preco_micros == b.preco && n.qtd_sats == b.qtd
                    && n.agressor == NOME_LADO[b.lado] && n.recep_ms == b.recep && n.conta == b.conta;
                if !igual {
                    parser_falhas += 1;
                    if parser_primeira.is_none() {
                        parser_primeira = Some(format!("linha {}: mesa t={} {} {} {} conta={} vs bruto t={} {} {} {} conta={}",
                            pos + 1, n.t, n.preco_micros, n.qtd_sats, n.agressor, n.conta,
                            b.t, b.preco, b.qtd, NOME_LADO[b.lado], b.conta));
                    }
                }
            }
            if conta {
                somas.lados[lado] += b.qtd;
                somas.n[lado] += 1;
                somas.n_contados += 1;
                somas.vwap_num += b.preco as i128 * b.qtd as i128;
                somas.abertura.get_or_insert(b.preco);
                somas.ultimo = Some(b.preco);
                somas.max = Some(somas.max.map_or(b.preco, |m| m.max(b.preco)));
                somas.min = Some(somas.min.map_or(b.preco, |m| m.min(b.preco)));
            } else {
                somas.duplicatas += 1;
            }
        } else if matches!(linha.get("tipo").and_then(|t| t.as_str()), Some("snapshot" | "depth")) {
            eventos_livro += 1;
            if !st.replay.livro.utilizavel() {
                livro_invalido += 1;
            }
            if st.replay.livro.cruzado() {
                livro_cruzado += 1;
            }
        }
        if !sem_livro && oc.is_none() && st.pos >= pos_ordens && somas.n_contados > 0 {
            oc = Some(abrir_ordens(&mut st));
        }
        if !ordens_fechadas && st.pos >= pos_ordens_fim {
            if let Some(o) = &oc {
                fechar_ordens(&mut st, o, &somas, &mut r);
                ordens_fechadas = true;
            }
        }
        if !agente_feito && st.pos >= pos_agente && somas.n_contados > 0 && st.last_prof_ms.is_some() {
            conferir_agente(&mut st, &tmp, &mut r);
            agente_feito = true;
        }
        while prox < marcas.len() && st.pos >= marcas[prox] {
            checar_ponto(&st, &brutos, &somas, &mut r);
            prox += 1;
        }
    }
    if !ordens_fechadas {
        if let Some(o) = &oc {
            fechar_ordens(&mut st, o, &somas, &mut r);
        }
    }
    if !agente_feito && !sem_livro {
        r.checar("agente_ligar", "Agente: ligar sozinho com limites", false,
                 || "a gravação não teve negócio com livro aplicado até a metade".into());
    }
    r.checar("leitor", "Leitor da fita (preço, quantidade, marca m da Binance, reenvio)", parser_falhas == 0,
             || format!("{parser_falhas} negócios diferentes; primeiro: {}", parser_primeira.clone().unwrap_or_default()));
    // fim da gravação: o agente não liga sem dados
    let fim = cmd_agente_modo(&mut st, true, wall_ms());
    r.checar("agente_fim", "Agente: não liga no fim da gravação (sem dados)",
             (sem_livro && fim.is_err()) || fim.as_ref().err().is_some_and(|e| e.contains("fim da gravação")) && !st.agente.autonomo,
             || format!("{fim:?}"));
    st.agente.abrir_sessao(None);
    let _ = std::fs::remove_dir_all(&tmp);

    // exportação (em memória: nada é gravado na pasta da gravação)
    let sessao = st.sessao.as_ref().expect("sessão");
    let negs = &sessao.negocios[..st.negocios_vistos.min(sessao.negocios.len())];
    let csv = exportar::csv_negocios(negs, &|ms| utc_hms_millis(ms));
    let csv_linhas = csv.lines().count();
    let velas = st.metricas.candles_periodo(st.periodo_ui);
    let csv_v = exportar::csv_velas(&velas.iter().map(|(b, c)| exportar::VelaCsv {
        ini_ms: b * st.periodo_ui, o: c.o, h: c.h, l: c.l, c: c.c, vol_sats: c.vol_sats,
        compra_sats: c.vol_buy_sats, venda_sats: c.vol_sell_sats, n: c.n,
    }).collect::<Vec<_>>(), st.periodo_ui, &|ms| utc_hms_millis(ms));
    r.checar("exportar", "Exportar CSV (negócios e velas)",
             csv_linhas == negs.len() + 1 && csv_v.lines().count() == velas.len() + 1,
             || format!("negócios.csv {csv_linhas} linhas para {} negócios; velas.csv {} para {}",
                        negs.len(), csv_v.lines().count(), velas.len()));

    // backtest pela mesma fita
    let bt = backtest_fita(&*sessao.fita, &sessao.meta, None, &ParamsBacktest::default());
    r.checar("backtest", "Backtest com corretora simulada",
             bt.as_ref().is_ok_and(|v| v["estado"] != json!("erro")),
             || format!("{:?}", bt.as_ref().err()));

    // dados da gravação
    let ini = brutos.iter().map(|b| b.recep).min();
    let fimh = brutos.iter().map(|b| b.recep).max();
    if let (Some(a), Some(b)) = (ini, fimh) {
        r.info("Período (recepção, UTC)", format!("{} a {} ({:.1} min)", utc_hms_millis(a), utc_hms_millis(b),
                                                    (b - a) as f64 / 60_000.0));
    }
    r.info("Negócios contados", somas.n_contados.to_string());
    r.info("Reenvios (contados uma vez)", somas.duplicatas.to_string());
    r.info("Compra / venda / desconhecido (BTC)", format!("{} / {} / {}", btc_fmt(somas.lados[0]),
                                                          btc_fmt(somas.lados[1]), btc_fmt(somas.lados[2])));
    r.info("Saldo de agressão (BTC)", btc_signed(somas.lados[0] as i128 - somas.lados[1] as i128));
    let mut ids: Vec<i64> = vistos_t.iter().copied().filter(|&t| t != i64::MIN).collect();
    ids.sort_unstable();
    if let (Some(a), Some(b)) = (ids.first(), ids.last()) {
        let faltam = (b - a + 1) as u64 - ids.len() as u64;
        r.info("Negócios faltando na captura (buracos no número do negócio)", faltam.to_string());
    }
    r.info("Eventos do livro / sem livro utilizável / cruzado", format!("{eventos_livro} / {livro_invalido} / {livro_cruzado}"));
    r.info("Alertas na sessão", st.metricas.alertas.json(1)["total"].to_string());
    let rr = st.range.borrow().as_ref().map_or(0, |x| x.velas.len());
    r.info(&format!("Velas de range ({RANGE_PASSOS} passos)"), rr.to_string());
    let pasta_txt = pasta.to_string();
    Ok((r.json(&pasta_txt), r.texto(&pasta_txt)))
}

pub(crate) fn modo_conferir(args: &[String]) -> ! {
    let mut pasta = None;
    let mut pontos = 20usize;
    let mut saida: Option<String> = None;
    let mut k = 0;
    while k < args.len() {
        match args[k].as_str() {
            "--pasta" => { k += 1; pasta = args.get(k).cloned(); }
            "--pontos" => { k += 1; pontos = args.get(k).and_then(|x| x.parse().ok()).unwrap_or(20); }
            "--relatorio" => { k += 1; saida = args.get(k).cloned(); }
            o => { eprintln!("wt-mesa conferir: argumento desconhecido {o}"); std::process::exit(2); }
        }
        k += 1;
    }
    let pasta = pasta.unwrap_or_else(|| { eprintln!("--pasta obrigatória"); std::process::exit(2); });
    match conferir_pasta(&pasta, pontos) {
        Ok((v, texto)) => {
            println!("{texto}");
            if let Some(arq) = saida {
                let j = serde_json::to_string_pretty(&v).unwrap_or_default();
                if let Err(e) = std::fs::write(&arq, j) {
                    eprintln!("não gravei o relatório em {arq}: {e}");
                }
            }
            std::process::exit(if v["resultado"] == "PASS" { 0 } else { 1 })
        }
        Err(e) => {
            println!("{}", json!({ "estado": "erro", "erro": e, "pasta": pasta }));
            std::process::exit(1)
        }
    }
}
