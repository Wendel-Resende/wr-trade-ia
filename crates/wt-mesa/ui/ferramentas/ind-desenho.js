// Desenho dos indicadores (parte 2): os de preço sobre o gráfico (médias,
// Bollinger, VWAP, Keltner, HiLo) e os de painel embaixo dele (TR - Volume
// de Agressão, TR - Saldo Acumulado de Agressão, Cumulative Delta,
// TR - Histograma de Agressão), no mesmo eixo X do gráfico
// — de tempo ou por ordem (Renko e Range). Cálculos em nucleo/indicadores.js.
const ind_vis = (x) => x && !x.oculto && IND_CATALOGO[x.tipo];
// cada indicador é calculado uma vez por lista de barras (o redesenho usa a
// mesma lista na escala, nas linhas, no cabeçalho e nas etiquetas)
const IND_MEMO = new WeakMap();
function memoInd(barras, chave, fn) {
  let m = IND_MEMO.get(barras);
  if (!m) { m = new Map(); IND_MEMO.set(barras, m); }
  if (!m.has(chave)) m.set(chave, fn());
  return m.get(chave);
}
const keltnerM = (barras, x) => memoInd(barras, "k" + JSON.stringify(x), () => keltner(barras, x));
const hiloM = (barras, x) => memoInd(barras, "h" + x.n, () => hilo(barras, x));
function serieSvg(vals, posX, Y, i0, i1, cor, tracejado, largura) {
  let out = "", pts = "";
  const fecha = () => { if (pts) out += `<polyline points='${pts}' fill='none' stroke='${cor}' stroke-width='${largura || 1.3}'${tracejado ? " stroke-dasharray='4 3'" : ""}/>`; pts = ""; };
  for (let i = Math.max(0, i0); i < i1; i++) {
    const v = vals[i];
    if (v === null || v === undefined || !isFinite(v)) { fecha(); continue; }
    pts += `${posX(i).toFixed(1)},${Y(v).toFixed(1)} `;
  }
  fecha();
  return out;
}
// HiLo em escada: um degrau por barra, verde (cor de compra) na alta embaixo
// e vermelho (cor de venda) na baixa em cima
function hiloSvg(h, posX, Y, i0, i1, meia) {
  let out = "";
  for (let i = Math.max(0, i0); i < i1; i++) {
    if (h.valor[i] === null) continue;
    const cor = h.alta[i] ? COR.compra : COR.venda, y = Y(h.valor[i]).toFixed(1);
    out += `<line x1='${(posX(i) - meia).toFixed(1)}' y1='${y}' x2='${(posX(i) + meia).toFixed(1)}' y2='${y}' stroke='${cor}' stroke-width='1.6'/>`;
    if (i > 0 && h.valor[i - 1] !== null && h.alta[i - 1] === h.alta[i])
      out += `<line x1='${(posX(i) - meia).toFixed(1)}' y1='${Y(h.valor[i - 1]).toFixed(1)}' x2='${(posX(i) - meia).toFixed(1)}' y2='${y}' stroke='${cor}' stroke-width='1.2'/>`;
  }
  return out;
}
// um indicador de preço; extra.tempo = { serie, desvio, X } só no eixo de tempo
function desenharIndPreco(x, barras, posX, Y, i0, i1, extra) {
  if (!ind_vis(x)) return "";
  const cs = barras.map(b => b.c), meia = (extra && extra.meia) || 3;
  switch (x.tipo) {
    case "mme": case "mma": return serieSvg(indMedia(cs, x.n, x.tipo), posX, Y, i0, i1, x.cor);
    case "boll": {
      const b = indBollinger(cs, x.n, x.k);
      return serieSvg(b.sup, posX, Y, i0, i1, x.cor, true) + serieSvg(b.inf, posX, Y, i0, i1, x.cor, true) + serieSvg(b.meio, posX, Y, i0, i1, x.cor);
    }
    case "keltner": {
      const k = keltnerM(barras, x);
      return serieSvg(k.sup, posX, Y, i0, i1, x.cor, false, 1.4) + serieSvg(k.inf, posX, Y, i0, i1, x.cor, false, 1.4) +
        (x.meio ? serieSvg(k.meio, posX, Y, i0, i1, x.cor, true) : "");
    }
    case "hilo": return hiloSvg(hiloM(barras, x), posX, Y, i0, i1, meia);
    case "vwap": {
      const t = extra && extra.tempo;
      if (t) {
        const sv = t.serie.filter(p => p[0] >= t.t0 - t.per && p[0] <= t.t1 + t.per);
        return serieSvg(sv.map(p => p[1]), (i) => t.X(sv[i][0]), Y, 0, sv.length, x.cor, false, 1.6);
      }
      return serieSvg(barras.map(b => b.vwap_micros ?? null), posX, Y, i0, i1, x.cor, false, 1.6);
    }
    case "vwapb": {
      const t = extra && extra.tempo;
      if (!t || !Array.isArray(t.desvio) || t.desvio.length !== t.serie.length || t.serie.length < 2) return "";
      let s = "";
      for (const m of [1, 2]) for (const sg of [1, -1])
        s += serieSvg(t.serie.map((p, i) => t.desvio[i][0] === p[0] ? p[1] + sg * m * t.desvio[i][1] : null), (i) => t.X(t.serie[i][0]), Y, 0, t.serie.length, x.cor, true);
      return s;
    }
  }
  return "";
}
// valores na última barra (cabeçalho e etiquetas no eixo)
function valoresInd(x, barras, iu) {
  if (!ind_vis(x) || IND_CATALOGO[x.tipo].lugar !== "preco" || iu < 0) return [];
  const cs = barras.map(b => b.c);
  if (x.tipo === "keltner") { const k = keltnerM(barras, x); return [k.sup[iu], k.inf[iu]].concat(x.meio ? [k.meio[iu]] : []); }
  if (x.tipo === "hilo") return [hiloM(barras, x).valor[iu]];
  if (x.tipo === "mme" || x.tipo === "mma") return [indMedia(cs, x.n, x.tipo)[iu]];
  if (x.tipo === "boll") { const b = indBollinger(cs, x.n, x.k); return [b.sup[iu], b.inf[iu]]; }
  if (x.tipo === "vwap" && barras[iu] && barras[iu].vwap_micros != null) return [barras[iu].vwap_micros];
  return [];
}
const corInd = (x, barras, iu) => x.tipo === "hilo" ? (hiloM(barras, x).alta[iu] ? COR.compra : COR.venda) : x.cor;
function indLegendaValores(barras, iu) {
  const partes = ind.filter(x => ind_vis(x) && IND_CATALOGO[x.tipo].lugar === "preco").map(x => {
    const v = valoresInd(x, barras, iu).filter(y => y !== null && isFinite(y));
    return `<tspan fill='${corInd(x, barras, iu)}'>${esc(indRotulo(x))}</tspan>` + v.map(y => ` <tspan fill='${COR.eixo}'>${px(Math.round(y))}</tspan>`).join("");
  });
  return partes.length ? ", " + partes.join(", ") : "";
}
function etiquetasIndicadores(barras, iu, Y, W, PR, PT, PB) {
  let s = "";
  for (const x of ind) {
    const cor = corInd(x, barras, iu);
    for (const v of valoresInd(x, barras, iu)) {
      if (v === null || !isFinite(v)) continue;
      const y = Y(v);
      if (y < PT || y > PB) continue;
      s += `<rect x='${W - PR + 1}' y='${(y - 7).toFixed(1)}' width='${PR - 2}' height='14' fill='${cor}' fill-opacity='0.9'/>` +
        `<text x='${W - PR + 6}' y='${(y + 4).toFixed(1)}' fill='#0b0d10' font-size='10'>${px(Math.round(v))}</text>`;
    }
  }
  return s;
}
// faixa de preço que os indicadores ocupam nas barras visíveis (para a escala)
function indicadoresFaixa(barras, i0, i1) {
  let lo = Infinity, hi = -Infinity;
  for (const x of ind) {
    if (!ind_vis(x) || !["keltner", "hilo", "boll"].includes(x.tipo)) continue;
    const linhas = x.tipo === "keltner" ? (({ sup, inf }) => [sup, inf])(keltnerM(barras, x))
      : x.tipo === "hilo" ? [hiloM(barras, x).valor] : (({ sup, inf }) => [sup, inf])(indBollinger(barras.map(b => b.c), x.n, x.k));
    for (const l of linhas) for (let i = Math.max(0, i0); i < i1; i++) if (l[i] !== null && isFinite(l[i])) { lo = Math.min(lo, l[i]); hi = Math.max(hi, l[i]); }
  }
  return isFinite(lo) ? { lo, hi } : null;
}
function indicadoresOrdinalSvg(barras, i0, i1, X, Y) {
  return ind.map(x => IND_CATALOGO[x.tipo] && IND_CATALOGO[x.tipo].lugar === "preco"
    ? desenharIndPreco(x, barras, X, Y, i0, i1, { meia: ORD.passoX / 2 }) : "").join("");
}
// no eixo de tempo: as velas viram barras e a VWAP usa a série do motor
function indicadoresTempoSvg(vel, per, serie, desvio, X, Y, t0, t1) {
  const barras = vel.map(v => ({ o: v.o_micros, h: v.h_micros, l: v.l_micros, c: v.c_micros, ini_ms: v.ini_ms }));
  const posX = (i) => X(vel[i].ini_ms + per / 2);
  const meia = Math.max(1, (X(t0 + per) - X(t0)) / 2);
  return ind.map(x => IND_CATALOGO[x.tipo] && IND_CATALOGO[x.tipo].lugar === "preco"
    ? desenharIndPreco(x, barras, posX, Y, 0, vel.length, { meia, tempo: { serie, desvio, X, t0, t1, per } }) : "").join("");
}

// ---- painéis embaixo do gráfico, no mesmo eixo X
const paineisAtivos = () => ind.filter(x => ind_vis(x) && IND_CATALOGO[x.tipo].lugar === "painel");
function painelVolagr(x, barras, posX, i0, i1, H, cw) {
  const v = volumeAgressao(barras, x.modo), m = v.modo;
  let mx = 1;
  for (let i = i0; i < i1; i++) { const a = v.valores[i]; mx = Math.max(mx, m === "saldo" ? Math.abs(a.saldo) : m === "compra" ? a.compra : m === "venda" ? a.venda : Math.max(a.compra, a.venda)); }
  const zero = m === "compra" ? H - 2 : m === "venda" ? 2 : H / 2, escala = (m === "compra" || m === "venda" ? H - 4 : H / 2 - 2) / mx;
  let s = `<line x1='0' x2='100%' y1='${zero}' y2='${zero}' stroke='${COR.grade}'/>`;
  const barra = (xc, w, val, cor, paraCima) => {
    const h = Math.max(val ? 1 : 0, val * escala);
    return h ? `<rect x='${(xc - w / 2).toFixed(1)}' y='${(paraCima ? zero - h : zero).toFixed(1)}' width='${w.toFixed(1)}' height='${h.toFixed(1)}' fill='${cor}'/>` : "";
  };
  for (let i = i0; i < i1; i++) {
    const a = v.valores[i], xc = posX(i);
    if (m === "saldo") s += barra(xc, cw, Math.abs(a.saldo), a.saldo >= 0 ? COR.compra : COR.venda, a.saldo >= 0);
    else if (m === "compra") s += barra(xc, cw, a.compra, COR.compra, true);
    else if (m === "venda") s += barra(xc, cw, a.venda, COR.venda, false);
    else { s += barra(xc - cw / 4, cw / 2, a.compra, COR.compra, true) + barra(xc + cw / 4, cw / 2, a.venda, COR.venda, false); }
  }
  const u = v.valores[i1 - 1] || { compra: 0, venda: 0, saldo: 0, desconhecido: 0 };
  const val = m === "compra" ? u.compra : m === "venda" ? u.venda : m === "saldo" ? u.saldo : null;
  const txt = val === null ? `C ${agSats(u.compra)} · V ${agSats(u.venda)}` : agSats(val);
  return { svg: s, valor: `${txt} ${ATIVO.base}` + (u.desconhecido ? ` · desconhecido ${agSats(u.desconhecido)} (fora do saldo)` : "") };
}
function painelSaldo(barras, posX, i0, i1, H) {
  let acum = 0;
  const vals = barras.map(b => {
    if (b.saldo_acum_sats !== null && b.saldo_acum_sats !== undefined && isFinite(b.saldo_acum_sats)) return Number(b.saldo_acum_sats);
    acum += Number(b.compra_sats || 0) - Number(b.venda_sats || 0); return acum;   // sem o acumulado do motor: soma das barras recebidas
  });
  let lo = 0, hi = 0;
  for (let i = i0; i < i1; i++) { lo = Math.min(lo, vals[i]); hi = Math.max(hi, vals[i]); }
  if (hi === lo) hi = lo + 1;
  const Y = (v) => 3 + (hi - v) / (hi - lo) * (H - 6), z = Y(0).toFixed(1);
  const pts = [];
  for (let i = i0; i < i1; i++) pts.push(`${posX(i).toFixed(1)},${Y(vals[i]).toFixed(1)}`);
  if (!pts.length) return { svg: "", valor: "—" };
  const area = `${posX(i0).toFixed(1)},${z} ${pts.join(" ")} ${posX(i1 - 1).toFixed(1)},${z}`;
  const id = `sa${Math.random().toString(36).slice(2, 7)}`;
  const s = `<clipPath id='${id}c'><rect x='0' y='0' width='100%' height='${z}'/></clipPath>` +
    `<clipPath id='${id}v'><rect x='0' y='${z}' width='100%' height='${H}'/></clipPath>` +
    `<polygon points='${area}' fill='${COR.compra}' fill-opacity='0.75' clip-path='url(#${id}c)'/>` +
    `<polygon points='${area}' fill='${COR.venda}' fill-opacity='0.75' clip-path='url(#${id}v)'/>` +
    `<line x1='0' x2='100%' y1='${z}' y2='${z}' stroke='${COR.eixo}' stroke-opacity='0.6'/>`;
  return { svg: s, valor: `${agSats(vals[i1 - 1])} ${ATIVO.base}`, Y, lo, hi, ult: vals[i1 - 1], cor: vals[i1 - 1] < 0 ? COR.venda : COR.compra };
}
// candles do saldo: escala própria, pelas barras visíveis (o zero só aparece
// quando está na faixa, senão os candles sumiriam longe dele)
function painelCumDelta(x, barras, posX, i0, i1, H, cw) {
  const vs = candlesDelta(barras, x.modo);
  if (!x.sombra) for (const v of vs) if (v) { v.hMax = v.h; v.lMin = v.l; v.h = Math.max(v.o, v.c); v.l = Math.min(v.o, v.c); }
  let lo = Infinity, hi = -Infinity;
  for (let i = i0; i < i1; i++) if (vs[i]) { lo = Math.min(lo, vs[i].l); hi = Math.max(hi, vs[i].h); }
  if (!isFinite(lo)) return { svg: "", valor: "sem o delta dentro da barra" };
  if (hi === lo) { hi += 1; lo -= 1; }
  const Y = (v) => 3 + (hi - v) / (hi - lo) * (H - 6);
  let s = lo <= 0 && hi >= 0 ? `<line x1='0' x2='100%' y1='${Y(0).toFixed(1)}' y2='${Y(0).toFixed(1)}' stroke='${COR.eixo}' stroke-opacity='0.6'/>` : "";
  for (let i = i0; i < i1; i++) {
    const b = vs[i];
    if (b) s += barraSvg("candle", posX(i), cw, b, Y, b.c > b.o ? COR.compra : b.c < b.o ? COR.venda : COR.eixo);
  }
  const u = vs[i1 - 1];
  const valor = u ? `Abr ${agSats(u.o)} · Máx ${agSats(u.hMax ?? u.h)} · Mín ${agSats(u.lMin ?? u.l)} · Fch ${agSats(u.c)} ${ATIVO.base}` +
    (u.desconhecido ? ` · desconhecido ${agSats(u.desconhecido)} (fora do saldo)` : "") : "—";
  return { svg: s, valor, Y, lo, hi, ult: u ? u.c : null, cor: u && u.c < u.o ? COR.venda : COR.compra };
}
// colunas sempre para cima, na cor do lado que está agredindo
function painelHistograma(x, barras, posX, i0, i1, H, cw) {
  const vs = histogramaAgressao(barras);
  let mx = 0;
  for (let i = i0; i < i1; i++) mx = Math.max(mx, Math.abs(vs[i].soma));
  if (!mx) mx = 1;
  const Y = (v) => H - 2 - v / mx * (H - 5);
  let s = `<line x1='0' x2='100%' y1='${H - 2}' y2='${H - 2}' stroke='${COR.grade}'/>`;
  for (let i = i0; i < i1; i++) {
    const v = Math.abs(vs[i].soma);
    if (!v) continue;
    const y = Math.min(Y(v), H - 3);
    s += `<rect x='${(posX(i) - cw / 2).toFixed(1)}' y='${y.toFixed(1)}' width='${cw.toFixed(1)}' height='${(H - 2 - y).toFixed(1)}' fill='${vs[i].soma > 0 ? COR.compra : COR.venda}'/>`;
  }
  const u = vs[i1 - 1];
  if (!u) return { svg: s, valor: "—" };
  const lado = u.soma > 0 ? "compra" : u.soma < 0 ? "venda" : "sem agressão";
  return { svg: s, Y, lo: 0, hi: mx, ult: Math.abs(u.soma), cor: u.soma < 0 ? COR.venda : COR.compra,
    valor: `${agSats(Math.abs(u.soma))} ${ATIVO.base} (${lado})` + (u.desconhecido ? ` · desconhecido ${agSats(u.desconhecido)} (fora do saldo)` : "") };
}
// quantidade curta para a escala: 14,51k · 3,52 · 0,0312
function qtdEscala(sats) {
  const v = sats / 1e8, a = Math.abs(v);
  const t = a >= 1e6 ? (v / 1e6).toFixed(2) + "M" : a >= 1000 ? (v / 1000).toFixed(2) + "k" : a >= 1 || a === 0 ? v.toFixed(2) : v.toFixed(4);
  return t.replace(".", ",");
}
// escala à direita do painel: alguns valores e o atual numa etiqueta
function escalaPainel(r, W, PR, H) {
  if (!r.Y || !Number.isFinite(r.ult)) return "";
  const yu = Math.max(7, Math.min(H - 7, r.Y(r.ult))), passo = passoRedondo((r.hi - r.lo) / Math.max(2, Math.floor(H / 26)), 1);
  let s = "";
  for (let v = Math.ceil(r.lo / passo) * passo; v <= r.hi; v += passo) {
    const y = r.Y(v);
    if (Math.abs(y - yu) < 13 || y < 6 || y > H - 4) continue;
    s += `<text x='${W - PR + 6}' y='${(y + 4).toFixed(1)}' fill='${COR.eixo}' font-size='10'>${qtdEscala(v)}</text>`;
  }
  return s + `<rect x='${W - PR + 1}' y='${(yu - 7).toFixed(1)}' width='${PR - 2}' height='14' fill='${r.cor}'/>` +
    `<text x='${W - PR + 6}' y='${(yu + 4).toFixed(1)}' fill='#fff' font-size='10'>${qtdEscala(r.ult)}</text>`;
}
const PAINEIS = { volagr: painelVolagr, cumdelta: painelCumDelta, histagr: painelHistograma,
  saldoacum: (x, barras, posX, i0, i1, H) => painelSaldo(barras, posX, i0, i1, H) };
// altura de cada painel: 20% da janela, menos quando há vários, para o gráfico
// de preço manter os seus 120 px e nenhum título ficar coberto
function alturaPainel(hJanela, n) {
  const cabe = Math.floor((hJanela - 150) / n) - 18;   // 150 = gráfico + barra; 18 = título
  return Math.max(30, Math.min(Math.max(60, Math.round(hJanela * 0.2)), cabe));
}
function renderPaineis(e) {
  const box = document.getElementById("ch-paineis");
  if (!box) return;
  const lista = paineisAtivos();
  if (!lista.length || !ESCALA_C) { box.innerHTML = ""; box.hidden = true; return; }
  box.hidden = false;
  const { barras, eixo } = barrasDoTipo(e);
  // mesma margem e largura do gráfico de preço, para cada barra cair embaixo da sua
  const graf = document.getElementById("ch-candles");
  if (graf && graf.clientWidth > 0) {
    const rg = graf.getBoundingClientRect(), rp = box.parentElement.getBoundingClientRect();
    const dentro = box.parentElement.clientLeft + (parseFloat(getComputedStyle(box.parentElement).paddingLeft) || 0);
    const m = `${Math.round(rg.left - rp.left - dentro)}px`, l = `${graf.clientWidth}px`;
    if (box.style.marginLeft !== m) box.style.marginLeft = m;
    if (box.style.width !== l) box.style.width = l;
  }
  const W = ESCALA_C.W, sec = document.getElementById("sec-candles");
  const H = alturaPainel((sec && sec.clientHeight) || 400, lista.length);
  let i0, i1, posX, cw;
  if (eixo === "ordem") {
    i0 = ORD.ini || 0; i1 = ORD.fim || barras.length;
    posX = (i) => ESCALA_C.PL + (ORD.vazio + i - i0 + 0.5) * ORD.passoX; cw = Math.max(1, ORD.passoX * 0.7);
  } else {
    const { t0, t1, PL, PR } = ESCALA_C, per = ESCALA_C.per || 1000;
    i0 = barras.findIndex(b => b.ini_ms + per > t0); if (i0 < 0) i0 = barras.length;
    i1 = barras.length; while (i1 > i0 && barras[i1 - 1].ini_ms > t1) i1--;
    posX = (i) => PL + (barras[i].ini_ms + per / 2 - t0) / (t1 - t0) * (W - PL - PR);
    cw = Math.max(1, per / (t1 - t0) * (W - PL - PR) * 0.7);
  }
  const total = eixo === "ordem" ? ((GRAF.periodo.tipo === "renko" ? (e.renko || {}).total : (e.range || {}).total) || barras.length) : barras.length;
  const corte = total > barras.length ? ` · sobre as últimas ${barras.length} barras` : "";
  box.innerHTML = lista.map(x => {
    const r = PAINEIS[x.tipo](x, barras, posX, i0, i1, H, cw);
    return `<div class="chart-painel"><div class="painel-tit"><b>${esc(indRotulo(x))}</b> <span>${esc(r.valor)}</span>${esc(corte)}</div>` +
      `<svg viewBox='0 0 ${W} ${H}' preserveAspectRatio='none' style='height:${H}px'>${r.svg}${escalaPainel(r, W, ESCALA_C.PR, H)}</svg></div>`;
  }).join("");
}
const IND_DESENHO = Object.fromEntries(Object.keys(IND_CATALOGO).map(id =>
  [id, IND_CATALOGO[id].lugar === "preco" ? desenharIndPreco : PAINEIS[id]]));
