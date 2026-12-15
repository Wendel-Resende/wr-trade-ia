// Gráfico (parte 1): candles com a opção "saldo acumulado embaixo" (subpainel
// no mesmo eixo de tempo, 30% da altura e no mínimo 60 px). Desligada por
// padrão em todo desktop: o usuário escolhe o que pôr no gráfico. O desenho
// dos candles continua em legado/10-graficos.js, comum a range, volume e
// perfil; o saldo separado continua na ferramenta "Saldo acumulado" (cvd).
function dividirAltura(total) {
  const t = Math.max(0, Math.round(Number(total) || 0));
  const saldo = Math.min(t, Math.max(60, Math.round(t * 0.3)));
  return { precos: t - saldo, saldo };
}
registrarFerramenta({ id: "candles", nome: "Gráfico", arquivo: "ferramentas/candles.js", legada: "sec-candles",
  montar() {}, atualizar() {}, opcoes() {} });

// ---- parte 2: estilo × periodicidade, como no Tryd. Estilo: Candlestick,
// Barras (OHLC) ou Linha. Periodicidade: tempo (1 s a 5 min), Renko "NR"
// (regra da Nelogica, montado no motor) ou Range (N passos). Qualquer estilo
// vale com qualquer periodicidade. Guardado no desktop (ajustes.grafico).
const GRAF_PADRAO = () => ({ estilo: "candle", periodo: { tipo: "tempo" } });
let GRAF = GRAF_PADRAO();
const RENKO_ATALHOS = [2, 3, 4, 5, 6, 10, 12, 15, 20, 30, 50];
// Os tamanhos prontos são os do mini índice (passo de 5 pontos, perto de
// 32.700 passos de preço). Ativo com passo muito miúdo, como o BTC a 0,01,
// recebe os mesmos tamanhos × 10, × 100…, para o tijolo ter tamanho parecido.
let escala_passo = 1;
let escala_de = "";       // ativo para o qual a escala foi calculada
function escalaDoAtivo(preco_micros, tick_micros) {
  if (!(preco_micros > 0) || !(tick_micros > 0)) return 1;
  return Math.pow(10, Math.max(0, Math.min(3, Math.round(Math.log10(preco_micros / tick_micros / 32700)))));
}
const renkoProntos = () => RENKO_ATALHOS.map(n => n * escala_passo);
function opcoesRenko() {
  return `<option value="">tempo</option>` +
    renkoProntos().map(n => `<option value="r${n}">Renko ${n}R (${px(corpoRenko(n))})</option>`).join("") +
    `<option value="r-outro">Renko: outro tamanho…</option><option value="g">Range: N passos…</option>`;
}
// refaz a lista uma vez por ativo, assim que houver preço
function ajustarRenkoAoAtivo(e) {
  const v = (((e || {}).metricas) || {}).velas || [];
  if (!v.length || escala_de === ATIVO.simbolo) return;
  escala_de = ATIVO.simbolo;
  escala_passo = escalaDoAtivo(v[v.length - 1].c_micros, ATIVO.tick_micros);
  const sr = document.getElementById("sel-renko");
  if (sr) sr.innerHTML = opcoesRenko();
  desenharSeletoresGrafico();
}
const graficoAtual = () => JSON.parse(JSON.stringify(GRAF));
// liga o Renko e o Range no motor conforme a periodicidade escolhida
async function aplicarGrafico(g) {
  GRAF = limparGrafico(g) || GRAF_PADRAO();
  const p = GRAF.periodo;
  try {
    await invoke("mesa_set_renko", { n: p.tipo === "renko" ? p.n : 0 });
    if (p.tipo === "range") await invoke("mesa_set_range", { passos: p.passos });
  } catch (err) { /* sem mesa: o desenho mostra o que houver */ }
  ORD.desloc = 0;
  // no Renko e no Range só vale a linha de preço: solta a ferramenta presa ao tempo
  if (p.tipo !== "tempo" && typeof desenhoModo !== "undefined" && desenhoModo && desenhoModo !== "nivel" && typeof escolherFerramenta === "function")
    escolherFerramenta("");
  if (typeof document !== "undefined") desenharSeletoresGrafico();
  if (typeof e_ultimo !== "undefined" && e_ultimo && typeof renderGraficos === "function") renderGraficos(e_ultimo);
}
// tamanho do corpo do tijolo em preço (micros): (N − 1) passos do ativo
const corpoRenko = (n) => (Math.max(2, n) - 1) * ATIVO.tick_micros;
// N pequeno demais para o ativo: o preço anda mais de um tijolo entre negócios
function avisoSaltos(tijolos) {
  const t = (tijolos || []).filter(x => !x.parcial);
  if (!t.length) return "";
  return t.filter(x => x.salto).length / t.length > 0.5
    ? "N pequeno para este ativo: a maioria dos tijolos é de salto (o preço anda mais de um tijolo entre um negócio e outro); aumente o N" : "";
}
// hora no eixo: com segundos quando as barras visíveis cabem em poucos minutos
const rotuloHora = (ms, span) => fmtH(ms).slice(0, span < 600000 ? 8 : 5);
// a dica das velas de tempo só vale na periodicidade de tempo
const dicaDeTempoAtiva = () => GRAF.periodo.tipo === "tempo";
// detalhe da barra sob o mouse no eixo por ordem (sem cortar o arrasto)
function ORD_MOUSEMOVE(ev) {
  if (dicaDeTempoAtiva() || !ESCALA_C || !ORD.barras) return;
  const box = document.getElementById("ch-candles");
  const r = box.getBoundingClientRect(), el = document.getElementById("tooltip-celula");
  if (!el || !r.width) return;
  const xs = (ev.clientX - r.left) * ESCALA_C.W / r.width;
  const i = ORD.ini - ORD.vazio + Math.floor((xs - ESCALA_C.PL) / ORD.passoX), b = ORD.barras[i];
  if (!b || i < ORD.ini || i >= ORD.fim) { el.style.display = "none"; return; }
  const q = (v) => qtdTxt((Number(v || 0) / 1e8).toFixed(8));
  el.textContent = `${rotuloPeriodo()} ${fmtH(b.ini_ms)}–${fmtH(b.fim_ms)}${b.parcial ? " (em formação)" : ""}${b.salto ? " (salto: sem negócio)" : ""}
` +
    `Abr ${px(b.o)}  Máx ${px(b.h)}  Mín ${px(b.l)}  Fch ${px(b.c)}
` +
    `compra ${q(b.compra_sats)}  venda ${q(b.venda_sats)}  desconhecido ${q(b.desconhecido_sats)} ${ATIVO.base}`;
  el.style.display = "block";
  el.style.left = Math.min(ev.clientX + 14, innerWidth - 260) + "px";
  el.style.top = Math.min(ev.clientY + 12, innerHeight - 120) + "px";
}
const rotuloPeriodo = (per) => GRAF.periodo.tipo === "renko" ? `${GRAF.periodo.n}R`
  : GRAF.periodo.tipo === "range" ? `Range ${GRAF.periodo.passos}` : fmtPer(per);
// barras da periodicidade em uso, num formato só (para o desenho e os
// indicadores): velas de tempo, tijolos do Renko ou barras do Range
function barrasDoTipo(e) {
  const p = GRAF.periodo;
  if (p.tipo === "renko") {
    const t = ((e || {}).renko || {}).tijolos || [];
    return { eixo: "ordem", barras: t.map(b => ({ ini_ms: b.ini_ms, fim_ms: b.fim_ms, o: b.o, h: b.max, l: b.min, c: b.c,
      compra_sats: b.compra_sats, venda_sats: b.venda_sats, desconhecido_sats: b.desconhecido_sats,
      saldo_acum_sats: b.saldo_acum_sats, saldo_qtd_sats: b.saldo_acum_sats, delta_max_sats: b.delta_max_sats, delta_min_sats: b.delta_min_sats,
      vwap_micros: b.vwap_micros ?? null, parcial: !!b.parcial, salto: !!b.salto })) };
  }
  if (p.tipo === "range") {
    const v = ((e || {}).range || {}).velas || [];
    return { eixo: "ordem", barras: v.map(b => ({ ini_ms: b.ini_ms, fim_ms: b.fim_ms, o: b.o, h: b.h, l: b.l, c: b.c,
      compra_sats: b.compra_sats, venda_sats: b.venda_sats, desconhecido_sats: b.desconhecido_sats,
      saldo_acum_sats: b.saldo_acum_sats ?? null, saldo_qtd_sats: b.saldo_acum_sats, delta_max_sats: b.delta_max_sats, delta_min_sats: b.delta_min_sats,
      parcial: !!b.parcial, salto: false })) };
  }
  const v = (((e || {}).metricas) || {}).velas || [];
  return { eixo: "tempo", barras: v.map(b => {
    const c = Number(b.vol_buy_sats || 0), s = Number(b.vol_sell_sats || 0);
    return { ini_ms: b.ini_ms, fim_ms: b.ini_ms, o: b.o_micros, h: b.h_micros, l: b.l_micros, c: b.c_micros,
      compra_sats: c, venda_sats: s, desconhecido_sats: Math.max(0, Number(b.vol_sats || 0) - c - s),
      saldo_acum_sats: typeof acumVela === "function" ? (acumVela(b) ?? null) : (b.saldo_acum_sats ?? null),
      saldo_qtd_sats: b.acum_qtd_sats, delta_max_sats: b.delta_max_sats, delta_min_sats: b.delta_min_sats, parcial: !!b.parcial, salto: false };
  }) };
}
// corpo da barra [esquerda, largura]: quando ela é fina, encaixa nos pontos da
// tela, para sempre sobrar um vão nítido entre uma barra e a vizinha
function corpoBarra(x, cw) {
  if (cw >= 8) return [x - cw / 2, cw];
  const w = Math.max(1, Math.floor(cw));
  return [Math.round(x - w / 2), w];
}
// uma barra no estilo escolhido (candle ou barras; a linha é desenhada à parte)
function barraSvg(estilo, x, cw, b, Y, cor) {
  const yo = Y(b.o), yc = Y(b.c), yh = Y(b.h), yl = Y(b.l);
  // tijolo de salto é cheio como os outros (no Tryd não há gap entre tijolos);
  // o detalhe ao passar o mouse diz que ali não houve negócio
  const traco = b.parcial ? " stroke-dasharray='2 2'" : "";
  if (estilo === "barras") {
    const w = Math.max(2, cw / 2);
    return `<g stroke='${cor}' stroke-width='1.2'${traco}><line x1='${x.toFixed(1)}' y1='${yh.toFixed(1)}' x2='${x.toFixed(1)}' y2='${yl.toFixed(1)}'/>` +
      `<line x1='${(x - w).toFixed(1)}' y1='${yo.toFixed(1)}' x2='${x.toFixed(1)}' y2='${yo.toFixed(1)}'/>` +
      `<line x1='${x.toFixed(1)}' y1='${yc.toFixed(1)}' x2='${(x + w).toFixed(1)}' y2='${yc.toFixed(1)}'/></g>`;
  }
  const top = Math.min(yo, yc), hgt = Math.max(1, Math.abs(yo - yc));
  const [esq, larg] = corpoBarra(x, cw), xm = (esq + larg / 2).toFixed(1);
  return `<line x1='${xm}' y1='${yh.toFixed(1)}' x2='${xm}' y2='${yl.toFixed(1)}' stroke='${cor}'/>` +
    `<rect x='${esq.toFixed(1)}' y='${top.toFixed(1)}' width='${larg.toFixed(1)}' height='${hgt.toFixed(1)}' ` +
    `fill='${cor}'` + (b.parcial ? ` stroke='#d29922'${traco}` : "") + `/>`;
}
// navegação do eixo por ordem (Renko e Range): quantas barras e quantas do fim
const ORD = { visiveis: 120, desloc: 0, passoX: 8, vazio: 0, total: 0 };
// até onde o afastar vai: todas as barras, ou este mínimo quando há poucas
const BARRAS_AFASTAR = 300;
// menor espaço de uma barra na tela: 2 pontos de corpo e 1 de vão. Afastar
// para aqui, senão as barras se encostam e parecem juntadas
const BARRA_MIN = 3;
// quantas barras cabem na largura do gráfico sem se encostarem
function barrasCabem() {
  const w = (DIM["ch-candles"] || 0) - EIXO_E - EIXO_D;
  return w > 0 ? Math.max(10, Math.floor(w / (GRAF.estilo === "linha" ? 1 : BARRA_MIN))) : Infinity;
}
const barrasMaximo = (total) => Math.min(Math.max(BARRAS_AFASTAR, total), barrasCabem());
// afastar comprime o gráfico inteiro: a altura das barras diminui junto com a
// largura, tendo como tamanho normal o de BARRAS_NORMAL barras na tela. O
// desenho nunca ocupa menos de 1/COMPRIMIR_MAX da altura.
const BARRAS_NORMAL = 120, COMPRIMIR_MAX = 2.5;
function comprimir(barras, vis) {
  if (vis <= BARRAS_NORMAL || !barras.length) return 1;
  const faixa = (bs) => {
    let lo = Infinity, hi = -Infinity;
    for (const b of bs) { lo = Math.min(lo, b.l); hi = Math.max(hi, b.h); }
    return hi - lo;
  };
  const tudo = faixa(barras), normal = faixa(barras.slice(-BARRAS_NORMAL));
  if (!(tudo > 0)) return 1;
  return Math.max(1, Math.min(COMPRIMIR_MAX, normal * vis / BARRAS_NORMAL / tudo));
}
// barras visíveis: `vis` lugares na largura; com menos barras que lugares, as
// que existem ficam à direita e sobra espaço vazio (nunca são esticadas)
function janelaOrdem(total, visiveis, desloc) {
  const vis = Math.max(10, Math.min(visiveis, barrasMaximo(total)));
  const d = Math.max(0, Math.min(desloc, total - vis));
  const fim = total - d, ini = Math.max(0, fim - vis);
  return { vis, desloc: d, ini, fim, vazio: vis - (fim - ini) };
}
function zoomOrdem(f) {
  ORD.visiveis = Math.max(10, Math.min(barrasMaximo(ORD.total), Math.round(Math.min(ORD.visiveis, barrasMaximo(ORD.total)) * f)));
}
// zoom vertical: multiplica a faixa de preço exibida em torno do meio
let zoom_preco = 1;
const zoomPreco = (f) => { zoom_preco = Math.max(0.1, Math.min(20, zoom_preco * f)); };
function faixaPreco(lo, hi, k = 1) {
  const meio = (lo + hi) / 2, half = (hi - lo) / 2 * zoom_preco * k;
  return [meio - half, meio + half];
}
function sobreEixoPreco(ev, box) {
  const r = box.getBoundingClientRect();
  return !!ESCALA_C && r.width > 0 && (ev.clientX - r.left) * ESCALA_C.W / r.width > ESCALA_C.W - ESCALA_C.PR;
}
const diaDe = (ms) => new Date(ms).toISOString().slice(0, 10);
const MESES = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];
function renderOrdinal(e) {
  const box = $("ch-candles");
  const { barras } = barrasDoTipo(e);
  const nome = GRAF.periodo.tipo === "renko" ? `Renko ${GRAF.periodo.n}R` : `Range ${GRAF.periodo.passos}`;
  if (!barras.length) return vazio(box, `${nome}: ainda sem barras (o preço precisa andar o tamanho escolhido)`);
  const [W, H] = dimGrafico(box, 1000, 430);
  const PL = EIXO_E, PR = EIXO_D, PT = 16, PB = 34;
  const { vis, desloc, ini, fim, vazio: livres } = janelaOrdem(barras.length, ORD.visiveis, ORD.desloc);
  const seg = barras.slice(ini, fim);
  ORD.desloc = desloc; ORD.vazio = livres; ORD.total = barras.length;
  let lo = Infinity, hi = -Infinity;
  for (const b of seg) { lo = Math.min(lo, b.l); hi = Math.max(hi, b.h); }
  const extras = typeof indicadoresFaixa === "function" ? indicadoresFaixa(barras, ini, fim) : null;
  if (extras) { lo = Math.min(lo, extras.lo); hi = Math.max(hi, extras.hi); }
  const pad = (hi - lo) * 0.08 || 100000;
  [lo, hi] = faixaPreco(lo - pad, hi + pad, comprimir(seg, vis));
  const passoX = (W - PL - PR) / vis;
  ORD.passoX = passoX; ORD.ini = ini; ORD.fim = fim; ORD.barras = barras;
  const X = (i) => PL + (livres + i - ini + 0.5) * passoX;
  const Y = (p) => PT + (hi - p) / (hi - lo) * (H - PT - PB);
  let s = "";
  const pg = passoRedondo((hi - lo) / Math.max(3, Math.floor((H - PT - PB) / 46)), ATIVO.tick_micros);
  for (let p = Math.ceil(lo / pg) * pg; p <= hi; p += pg) {
    s += `<line x1='${PL}' y1='${Y(p).toFixed(1)}' x2='${W - PR}' y2='${Y(p).toFixed(1)}' stroke='${COR.grade}'/>`;
    s += `<text x='${W - PR + 6}' y='${(Y(p) + 4).toFixed(1)}' fill='${COR.eixo}' font-size='11' text-anchor='start'>${px(p)}</text>`;
  }
  // horas de cada barra no eixo e linha com a data quando o dia muda
  const cada = Math.max(1, Math.ceil(70 / passoX));
  const span = seg[seg.length - 1].ini_ms - seg[0].ini_ms;
  let rot_ant = "";
  for (let i = ini; i < fim; i++) {
    const b = barras[i], x = X(i);
    if (i > 0 && diaDe(b.ini_ms) !== diaDe(barras[i - 1].ini_ms)) {
      const d = new Date(b.ini_ms);
      s += `<line x1='${(x - passoX / 2).toFixed(1)}' y1='${PT}' x2='${(x - passoX / 2).toFixed(1)}' y2='${H - PB}' stroke='${COR.eixo}' stroke-opacity='0.5'/>` +
        `<text x='${(x - passoX / 2).toFixed(1)}' y='${H - 4}' fill='${COR.eixo}' font-size='10' text-anchor='middle'>${d.getUTCDate()}/${MESES[d.getUTCMonth()]}</text>`;
    }
    const rot = rotuloHora(b.ini_ms, span);
    if ((i - ini) % cada === 0 && rot !== rot_ant) {
      s += `<text x='${x.toFixed(1)}' y='${H - PB + 13}' fill='${COR.eixo}' font-size='11' text-anchor='middle'>${rot}</text>`;
      rot_ant = rot;
    }
  }
  const cw = Math.max(1, passoX * 0.7);
  let plot = `<clipPath id='clip-c'><rect x='${PL}' y='${PT - 6}' width='${W - PL - PR}' height='${H - PT - PB + 6}'/></clipPath><g clip-path='url(#clip-c)'>`;
  if (GRAF.estilo === "linha") {
    plot += `<polyline fill='none' stroke='${COR.eixo}' stroke-width='1.4' points='${seg.map((b, k) => `${X(ini + k).toFixed(1)},${Y(b.c).toFixed(1)}`).join(" ")}'/>`;
  } else {
    seg.forEach((b, k) => { plot += barraSvg(GRAF.estilo, X(ini + k), cw, b, Y, b.c >= b.o ? COR.alta : COR.baixa); });
  }
  if (typeof indicadoresOrdinalSvg === "function") plot += indicadoresOrdinalSvg(barras, ini, fim, X, Y);
  plot += niveisSvg(PL, W - PR, Y, lo, hi);
  plot += pivotSvg(PL, W - PR, Y, lo, hi);
  ESCALA_C = { W, H, PL, PR, PT, PB, t0: null, t1: null, lo, hi, vel: [], per: 0, ordem: true };
  if (APAR.agua) s = `<text class='marca-agua' x='${((PL + W - PR) / 2).toFixed(0)}' y='${(PT + (H - PT - PB) * 0.45).toFixed(0)}' ` +
    `text-anchor='middle' dominant-baseline='middle' font-size='${Math.round(Math.min(72, Math.max(20, H / 6)))}' font-weight='600' ` +
    `fill='${COR.agua}' fill-opacity='0.13' pointer-events='none'>${esc(ATIVO.simbolo)} ${esc(rotuloPeriodo())}</text>` + s;
  s += plot + `</g>`;
  const ult = seg[seg.length - 1];
  const tam = GRAF.periodo.tipo === "renko" ? ` = ${px(corpoRenko(GRAF.periodo.n))} ${ATIVO.cotacao}` : "";
  const aviso = GRAF.periodo.tipo === "renko" ? avisoSaltos(barras) : "";
  if (aviso) s += `<text x='${PL + 4}' y='${PT + 12}' fill='#f0a030' font-size='11'>${esc(aviso)}</text>`;
  s += `<text x='${PL + 4}' y='${PT - 3}' fill='${COR.eixo}' font-size='11'><tspan class='ohlc'>${esc(ATIVO.simbolo)} ${esc(rotuloPeriodo())}${esc(tam)} ` +
    `(Abr ${px(ult.o)} Máx ${px(ult.h)} Mín ${px(ult.l)} Fch ${px(ult.c)})</tspan>` +
    (typeof indLegendaValores === "function" ? indLegendaValores(barras, fim - 1) : indLegenda()) + `</text>`;
  const ub = barras[barras.length - 1], yu = Y(ub.c);
  if (yu >= PT && yu <= H - PB) {
    const cu = ub.c >= ub.o ? COR.alta : COR.baixa;
    s += `<line class='ult-linha' x1='${PL}' y1='${yu.toFixed(1)}' x2='${W - PR}' y2='${yu.toFixed(1)}' stroke='${cu}' stroke-dasharray='2 3' stroke-opacity='0.8'/>` +
      `<rect class='ult-preco' x='${W - PR + 1}' y='${(yu - 8).toFixed(1)}' width='${PR - 2}' height='16' fill='${cu}'/>` +
      `<text x='${W - PR + 6}' y='${(yu + 4).toFixed(1)}' fill='#fff' font-size='11'>${px(ub.c)}</text>`;
  }
  if (typeof etiquetasIndicadores === "function") s += etiquetasIndicadores(barras, fim - 1, Y, W, PR, PT, H - PB);
  box.innerHTML = `<svg viewBox='0 0 ${W} ${H}' role='img' aria-label='${esc(nome)}'>${s}</svg>`;
}
function desenharSeletoresGrafico() {
  const se = document.getElementById("sel-estilo"), sr = document.getElementById("sel-renko"), inp = document.getElementById("inp-per-n");
  if (!se || !sr || !inp) return;
  se.value = GRAF.estilo;
  const p = GRAF.periodo;
  const tam = document.getElementById("per-tam");
  if (tam) tam.textContent = p.tipo === "renko" ? `= ${px(corpoRenko(p.n))} ${ATIVO.cotacao}` : "";
  // o campo do tamanho fica sempre à vista no Renko e no Range
  inp.step = escala_passo;
  if (p.tipo === "renko") { sr.value = renkoProntos().includes(p.n) ? `r${p.n}` : "r-outro"; inp.hidden = false; inp.value = p.n; inp.min = Math.max(2, escala_passo); }
  else if (p.tipo === "range") { sr.value = "g"; inp.hidden = false; inp.value = p.passos; inp.min = escala_passo; }
  else { sr.value = ""; inp.hidden = true; }
  const sec = document.getElementById("sec-candles");
  if (sec) sec.classList.toggle("eixo-ordem", p.tipo !== "tempo");
  if (typeof desenharPeriodos === "function") desenharPeriodos();
}
document.addEventListener("DOMContentLoaded", () => {
  const se = document.getElementById("sel-estilo"), sr = document.getElementById("sel-renko"), inp = document.getElementById("inp-per-n");
  if (!se || !sr || !inp) return;
  sr.innerHTML = opcoesRenko();
  se.addEventListener("change", () => aplicarGrafico(Object.assign(graficoAtual(), { estilo: se.value })));
  sr.addEventListener("change", () => {
    const v = sr.value, g = graficoAtual();
    if (!v) g.periodo = { tipo: "tempo" };
    else if (v === "g") g.periodo = { tipo: "range", passos: GRAF.periodo.tipo === "range" ? GRAF.periodo.passos : 10 * escala_passo };
    else if (v === "r-outro") g.periodo = { tipo: "renko", n: GRAF.periodo.tipo === "renko" ? GRAF.periodo.n : 12 * escala_passo };
    else g.periodo = { tipo: "renko", n: Number(v.slice(1)) };
    aplicarGrafico(g);
    if (v === "r-outro" || v === "g") { inp.focus(); inp.select(); } // já pronto para digitar
  });
  inp.addEventListener("change", () => {
    const n = Math.round(Number(inp.value)), g = graficoAtual();
    
    // valor fora do limite não desfaz o gráfico: volta ao que estava
    if (!(n >= 1 && n <= 100000)) { desenharSeletoresGrafico(); return; }
    if (g.periodo.tipo === "renko") g.periodo.n = n; else if (g.periodo.tipo === "range") g.periodo.passos = n; else return;
    aplicarGrafico(g);
  });
  // clicar num período de tempo volta para a periodicidade de tempo
  const gp = document.getElementById("graf-periodos");
  if (gp) gp.addEventListener("click", (ev) => {
    if (ev.target.closest && ev.target.closest("button[data-per]") && GRAF.periodo.tipo !== "tempo")
      aplicarGrafico(Object.assign(graficoAtual(), { periodo: { tipo: "tempo" } }));
  }, true);
  // roda e arrasto no eixo por ordem (Renko e Range)
  const box = document.getElementById("ch-candles");
  if (!box) return;
  const ordem = () => GRAF.periodo.tipo !== "tempo";
  box.addEventListener("wheel", (ev) => {
    // sobre a escala de preço, a roda achata ou alonga o gráfico
    if (sobreEixoPreco(ev, box)) {
      ev.preventDefault(); ev.stopImmediatePropagation();
      zoomPreco(ev.deltaY < 0 ? 0.8 : 1.25);
      if (e_ultimo) renderGraficos(e_ultimo);
      return;
    }
    if (!ordem()) return;
    ev.preventDefault(); ev.stopImmediatePropagation();
    zoomOrdem(ev.deltaY < 0 ? 0.8 : 1.25);
    if (e_ultimo) renderGraficos(e_ultimo);
  }, { capture: true, passive: false });
  box.addEventListener("dblclick", (ev) => {
    if (!sobreEixoPreco(ev, box)) return;
    zoom_preco = 1;
    if (e_ultimo) renderGraficos(e_ultimo);
  });
  // detalhe da barra no eixo por ordem; a dica de tempo se cala sozinha
  box.addEventListener("mousemove", ORD_MOUSEMOVE);
  let arr = null;
  box.addEventListener("mousedown", (ev) => {
    if (!ordem() || (typeof desenhoModo !== "undefined" && desenhoModo)) return;
    ev.stopImmediatePropagation();
    arr = { x: ev.clientX, d: ORD.desloc, escala: box.getBoundingClientRect().width / Math.max(1, (ESCALA_C && ESCALA_C.W) || 1000) };
  }, true);
  addEventListener("mousemove", (ev) => {
    if (!arr) return;
    ORD.desloc = Math.max(0, Math.round(arr.d + (ev.clientX - arr.x) / (ORD.passoX * arr.escala)));
    if (e_ultimo) renderGraficos(e_ultimo);
  });
  addEventListener("mouseup", () => { arr = null; });
  desenharSeletoresGrafico();
});
