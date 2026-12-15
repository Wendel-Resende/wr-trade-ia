// ---- r57: Força de Agressão e saldo acumulado. Os números vêm prontos
// do motor (wt_core::indicadores_fluxo, o mesmo do MCP flow.indicators):
// por vela, compradores (c), vendedores (v), acumulado (acum) e médias
// (mc, mv, ms) no tipo de volume escolhido. A tela só desenha.
let FLUXO_OP = { tipo: "quantidade", acumulo: "automatico", acumulo_efetivo: "diario", media_tipo: null, media_n: null };
const NOME_ACUMULO = { automatico: "automático", diario: "zera todo dia", anual: "zera todo ano", total: "nunca zera" };
const NOME_MEDIA = { aritmetica: "aritmética", exponencial: "exponencial", wilder: "Welles Wilder", ponderada: "ponderada" };
// valor de fluxo no tipo de volume em uso, para eixo e textos
function fmtFluxo(q, tipo, sinal) {
  const t = tipo || FLUXO_OP.tipo;
  const sg = sinal && q > 0 ? "+" : "";
  if (t === "negocios") return sg + Math.round(q).toLocaleString("pt-BR");
  if (t === "financeiro") {
    const r = q / 1e6, a = Math.abs(r);
    const txt = a >= 1e9 ? (r / 1e9).toFixed(2) + " bi" : a >= 1e6 ? (r / 1e6).toFixed(2) + " mi" :
                a >= 1e3 ? (r / 1e3).toFixed(1) + " mil" : r.toFixed(2);
    return sg + txt.replace(".", ",");
  }
  return sg + (q / 1e8).toFixed(4);
}
function unidadeFluxo(tipo) {
  const t = tipo || FLUXO_OP.tipo;
  return t === "negocios" ? "negócios" : t === "financeiro" ? ATIVO.cotacao : ATIVO.base;
}
// lados da vela no tipo em uso; sem o bloco do motor (estado antigo), cai
// na quantidade
function ladosVela(v) {
  if (v.fluxo && Number.isFinite(v.fluxo.c)) return [v.fluxo.c, v.fluxo.v];
  return [v.vol_buy_sats || 0, v.vol_sell_sats || 0];
}
function acumVela(v) {
  return v.fluxo && Number.isFinite(v.fluxo.acum) ? v.fluxo.acum : v.saldo_acum_sats;
}
// espelha as opções do motor nos controles (fonte de verdade é o motor)
function aplicarFluxoOp(op) {
  if (!op) return;
  FLUXO_OP = op;
  document.querySelectorAll("[data-fluxo]").forEach(el => {
    if (document.activeElement === el) return;
    const k = el.dataset.fluxo;
    if (k === "tipo") el.value = op.tipo;
    else if (k === "acumulo") el.value = op.acumulo;
    else if (k === "media") el.value = op.media_tipo || "nenhuma";
    else if (k === "periodos" && op.media_n) el.value = String(op.media_n);
  });
}
async function enviarFluxo(ev) {
  const el = ev && ev.target;
  const pega = (k) => {
    if (el && el.dataset.fluxo === k) return el.value;
    const outro = document.querySelector(`[data-fluxo="${k}"]`);
    return outro ? outro.value : "";
  };
  let periodos = Math.round(Number(pega("periodos")));
  if (!Number.isFinite(periodos) || periodos < 2) periodos = 9;
  periodos = Math.min(periodos, 500);
  const args = { tipo: pega("tipo"), acumulo: pega("acumulo") || FLUXO_OP.acumulo,
                 media: pega("media") || "nenhuma", periodos };
  try { await invoke("mesa_set_fluxo", args); } catch (err) { $("forca-nota").textContent = "não aplicou: " + err; }
  await atualizar();
}
document.querySelectorAll("[data-fluxo]").forEach(el => el.addEventListener("change", enviarFluxo));

// Saldo acumulado no fim de cada vela, pelas opções da tela. Descreve o que
// já aconteceu; não é previsão.
function renderCvd(m, tr, boxId = "ch-cvd") {
  const box = $(boxId), clip = `clip-${boxId}`;
  aplicarFluxoOp(m.fluxo_op);
  const vel = (m.velas || []).filter(v => Number.isFinite(acumVela(v)));
  if (!vel.length) return vazio(box, "sem velas processadas ainda");
  const per = m.periodo_ms || 1000;
  const [W, H] = dimGrafico(box, 1000, 190);
  const PL = EIXO_E, PR = EIXO_D, PT = 16, PB = 22;
  const t0 = tr ? tr[0] : vel[0].ini_ms;
  const t1 = tr ? tr[1] : vel[vel.length - 1].ini_ms + per;
  const vis = vel.filter(v => !tr || interseca(v, tr, per));
  if (!vis.length) return vazio(box, "sem velas no trecho exibido");
  let lo = 0, hi = 0;
  for (const v of vis) { const a = acumVela(v); lo = Math.min(lo, a); hi = Math.max(hi, a); }
  if (hi === lo) hi = lo + 1;
  const pad = (hi - lo) * 0.08;
  lo -= pad; hi += pad;
  const X = (t) => PL + (t - t0) / (t1 - t0) * (W - PL - PR);
  const Y = (q) => PT + (hi - q) / (hi - lo) * (H - PT - PB);
  const fmtQ = (q) => fmtFluxo(q, null, true);
  let s = `<clipPath id='${clip}'><rect x='${PL}' y='${PT - 4}' width='${W - PL - PR}' height='${H - PT - PB + 4}'/></clipPath>`;
  for (const q of [hi - pad, 0, lo + pad]) {
    s += `<line x1='${PL}' y1='${Y(q).toFixed(1)}' x2='${W - PR}' y2='${Y(q).toFixed(1)}' stroke='${q === 0 ? COR.eixo : COR.grade}'` +
         (q === 0 ? ` stroke-dasharray='4 3'` : "") + `/>`;
    s += `<text x='${W - PR + 6}' y='${(Y(q) + 4).toFixed(1)}' fill='${COR.eixo}' font-size='11' text-anchor='start'>${fmtQ(q)}</text>`;
  }
  // degraus: o acumulado vale do fim de uma vela até o fim da próxima
  let pts = "";
  let ant = null;
  for (const v of vis) {
    const xf = X(v.ini_ms + per).toFixed(1);
    const xi = X(v.ini_ms).toFixed(1);
    const y = Y(acumVela(v)).toFixed(1);
    if (ant != null) pts += ` ${xi},${ant}`;
    pts += ` ${xi},${y} ${xf},${y}`;
    ant = y;
  }
  s += `<g clip-path='url(#${clip})'><polyline points='${pts.trim()}' fill='none' stroke='#d7e0ea' stroke-width='1.4'/></g>`;
  const ult = vis[vis.length - 1], ua = acumVela(ult);
  const cor = ua > 0 ? COR.compra : ua < 0 ? COR.venda : COR.eixo;
  const zera = FLUXO_OP.acumulo === "automatico"
    ? `automático: ${NOME_ACUMULO[FLUXO_OP.acumulo_efetivo] || ""}` : NOME_ACUMULO[FLUXO_OP.acumulo] || "";
  s += `<text x='${PL}' y='${PT - 4}' fill='${COR.eixo}' font-size='11'>acumulado no fim da última vela exibida: ` +
       `<tspan fill='${cor}'>${fmtQ(ua)} ${esc(unidadeFluxo())}</tspan>` +
       (ult.parcial ? " (vela em formação)" : "") + ` · ${esc(zera)} · tracejado = zero</text>`;
  box.innerHTML = `<svg viewBox='0 0 ${W} ${H}' role='img' aria-label='saldo de agressão acumulado'>${s}</svg>`;
}

// Força de Agressão: barras de compradores para cima e de vendedores para
// baixo em cada vela, linha do saldo (compradores − vendedores) e médias.
function renderForca(m, tr) {
  const box = $("ch-forca");
  aplicarFluxoOp(m.fluxo_op);
  const vel = m.velas || [];
  if (!vel.length) return vazio(box, "sem velas processadas ainda");
  const per = m.periodo_ms || 1000;
  const [W, H] = dimGrafico(box, 1000, 220);
  const PL = EIXO_E, PR = EIXO_D, PT = 18, PB = 22;
  const t0 = tr ? tr[0] : vel[0].ini_ms;
  const t1 = tr ? tr[1] : vel[vel.length - 1].ini_ms + per;
  const vis = vel.filter(v => !tr || interseca(v, tr, per));
  if (!vis.length) return vazio(box, "sem velas no trecho exibido");
  let mx = 1;
  for (const v of vis) {
    const [c, d] = ladosVela(v);
    mx = Math.max(mx, c, d);
    const f = v.fluxo || {};
    for (const k of ["mc", "mv", "ms"]) if (Number.isFinite(f[k])) mx = Math.max(mx, Math.abs(f[k]));
  }
  mx *= 1.08;
  const X = (t) => PL + (t - t0) / (t1 - t0) * (W - PL - PR);
  const Y = (q) => PT + (mx - q) / (2 * mx) * (H - PT - PB);
  const fmtQ = (q) => fmtFluxo(q, null, true);
  let s = `<clipPath id='clip-fa'><rect x='${PL}' y='${PT - 4}' width='${W - PL - PR}' height='${H - PT - PB + 4}'/></clipPath>`;
  for (const q of [mx / 1.08, 0, -mx / 1.08]) {
    s += `<line x1='${PL}' y1='${Y(q).toFixed(1)}' x2='${W - PR}' y2='${Y(q).toFixed(1)}' stroke='${q === 0 ? COR.eixo : COR.grade}'/>`;
    s += `<text x='${W - PR + 6}' y='${(Y(q) + 4).toFixed(1)}' fill='${COR.eixo}' font-size='11' text-anchor='start'>${fmtQ(q)}</text>`;
  }
  const bw = Math.max(1, per / (t1 - t0) * (W - PL - PR) * 0.7);
  let g = "";
  const linhas = { s: [], mc: [], mv: [], ms: [] };
  for (const v of vis) {
    const [c, d] = ladosVela(v);
    const xc = X(v.ini_ms + per / 2), x0 = (xc - bw / 2).toFixed(1), y0 = Y(0);
    if (c > 0) g += `<rect x='${x0}' y='${Y(c).toFixed(1)}' width='${bw.toFixed(1)}' height='${Math.max(0.5, y0 - Y(c)).toFixed(1)}' fill='${COR.compra}' fill-opacity='0.75'/>`;
    if (d > 0) g += `<rect x='${x0}' y='${y0.toFixed(1)}' width='${bw.toFixed(1)}' height='${Math.max(0.5, Y(-d) - y0).toFixed(1)}' fill='${COR.venda}' fill-opacity='0.75'/>`;
    linhas.s.push(`${xc.toFixed(1)},${Y(c - d).toFixed(1)}`);
    const f = v.fluxo || {};
    if (Number.isFinite(f.mc)) linhas.mc.push(`${xc.toFixed(1)},${Y(f.mc).toFixed(1)}`);
    if (Number.isFinite(f.mv)) linhas.mv.push(`${xc.toFixed(1)},${Y(-f.mv).toFixed(1)}`);
    if (Number.isFinite(f.ms)) linhas.ms.push(`${xc.toFixed(1)},${Y(f.ms).toFixed(1)}`);
  }
  const lin = (pts, cor, larg, tr2) => pts.length > 1
    ? `<polyline points='${pts.join(" ")}' fill='none' stroke='${cor}' stroke-width='${larg}'${tr2 ? ` stroke-dasharray='${tr2}'` : ""}/>` : "";
  if ($("chk-forca-saldo").checked) g += lin(linhas.s, "#d7e0ea", 1.4);
  g += lin(linhas.mc, COR.compra, 1.2, "5 3") + lin(linhas.mv, COR.venda, 1.2, "5 3") + lin(linhas.ms, "#e5c07b", 1.4, "5 3");
  s += `<g clip-path='url(#clip-fa)'>${g}</g>`;
  const ult = vis[vis.length - 1];
  const [uc, ud] = ladosVela(ult);
  const media = FLUXO_OP.media_tipo ? ` · média ${esc(NOME_MEDIA[FLUXO_OP.media_tipo] || FLUXO_OP.media_tipo)} de ${FLUXO_OP.media_n} (tracejado)` : "";
  s += `<text x='${PL}' y='${PT - 6}' fill='${COR.eixo}' font-size='11'>última vela: compradores <tspan fill='${COR.compra}'>${fmtFluxo(uc)}</tspan>` +
       ` · vendedores <tspan fill='${COR.venda}'>${fmtFluxo(ud)}</tspan> · saldo ${fmtQ(uc - ud)} ${esc(unidadeFluxo())}` +
       (ult.parcial ? " (em formação)" : "") + media + `</text>`;
  box.innerHTML = `<svg viewBox='0 0 ${W} ${H}' role='img' aria-label='Força de Agressão'>${s}</svg>`;
}


// parte 1: registrada no próprio arquivo (corpo ainda na seção da página)
registrarFerramenta({ id: "forca", nome: "Força de Agressão", arquivo: "ferramentas/forca-cvd.js", legada: "sec-forca", opcoes() {}, montar() {}, atualizar() {} });
registrarFerramenta({ id: "cvd", nome: "Saldo acumulado", arquivo: "ferramentas/forca-cvd.js", legada: "sec-cvd", opcoes() {}, montar() {}, atualizar() {} });
