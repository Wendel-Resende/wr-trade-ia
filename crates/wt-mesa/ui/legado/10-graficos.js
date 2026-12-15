// ---- gráficos (SVG inline; mesmo motor, só dados já processados) ----
// r54: o que desenhar depende só dos painéis abertos na tela atual
const vendoGraficos = () => GRAFICOS.some(visivel);
const vendoDom = () => visivel("dom");
let e_ultimo = null;
let rodape_modo = "";

const fmtH = (ms) => new Date(ms).toISOString().slice(11, 19);
const fmtPer = (ms) => ms >= 60000 ? `${ms / 60000} min` : `${ms / 1000} s`;

// r24: marcas de rajada no gráfico de candles (bloco metricas.marcas_agressao)
let marcas_on = false; // r64: o gráfico abre limpo
// r27: mapa de calor do livro por baixo dos candles (desligado por padrão;
// a grade só vem no estado quando ligada)
let calor_on = false;
// r31: indicadores sobre os candles (calculados na tela a partir das velas).
// r64: o gráfico abre limpo; cada indicador entra só quando o operador
// adiciona (menu do gráfico ou Ferramentas), com configurar e remover. A
// lista fica no layout de cada desktop.
const IND_TIPOS = {
  mme:   { nome: "MME", titulo: "média móvel exponencial do fechamento", n: 9 },
  mma:   { nome: "MMA", titulo: "média móvel aritmética do fechamento", n: 50 },
  boll:  { nome: "Bollinger", titulo: "média simples ± desvios do fechamento", n: 20, k: 2 },
  vwap:  { nome: "VWAP", titulo: "preço médio da sessão pesado pelo volume, até cada instante" },
  vwapb: { nome: "bandas da VWAP", titulo: "VWAP ± 1 e 2 desvios do preço da sessão, pesado pelo volume" },
};
const IND_PALETA = ["#c678dd", "#e5c07b", "#56b6c2", "#98c379", "#d19a66", "#61afef", "#8b949e", "#58a6ff"];
const IND_MAX = 12;
let ind = [];
const indCorLivre = () => IND_PALETA.find(c => !ind.some(x => x.cor === c)) || IND_PALETA[ind.length % IND_PALETA.length];
function indNovo(tipo) {
  const t = IND_TIPOS[tipo];
  if (!t) return null;
  const o = { tipo, cor: tipo.startsWith("vwap") ? "#58a6ff" : indCorLivre() };
  if ("n" in t) o.n = t.n;
  if ("k" in t) o.k = t.k;
  return o;
}
// média simples ou exponencial; null até juntar n valores
function indMedia(xs, n, tipo) {
  const out = new Array(xs.length).fill(null);
  if (!(n >= 1) || xs.length < n) return out;
  let soma = 0;
  for (let i = 0; i < n; i++) soma += xs[i];
  out[n - 1] = soma / n;
  const a = 2 / (n + 1);
  for (let i = n; i < xs.length; i++) {
    if (tipo === "mme") out[i] = out[i - 1] + a * (xs[i] - out[i - 1]);
    else { soma += xs[i] - xs[i - n]; out[i] = soma / n; }
  }
  return out;
}
// Bollinger: média simples ± k desvios (populacional) dos últimos n
function indBollinger(xs, n, k) {
  const meio = indMedia(xs, n, "mma");
  const sup = meio.slice(), inf = meio.slice();
  for (let i = n - 1; i < xs.length; i++) {
    if (meio[i] === null) continue;
    let v = 0;
    for (let j = i - n + 1; j <= i; j++) v += (xs[j] - meio[i]) ** 2;
    const d = Math.sqrt(v / n) * k;
    sup[i] = meio[i] + d; inf[i] = meio[i] - d;
  }
  return { meio, sup, inf };
}
function indLinha(ts, ys, X, Y, cor, tracejado) {
  let pts = "", d = "";
  for (let i = 0; i < ys.length; i++) {
    if (ys[i] === null || ys[i] === undefined || !isFinite(ys[i])) {
      if (pts) { d += `<polyline points='${pts}' fill='none' stroke='${cor}' stroke-width='1.3'${tracejado ? " stroke-dasharray='4 3'" : ""}/>`; pts = ""; }
      continue;
    }
    pts += `${X(ts[i]).toFixed(1)},${Y(ys[i]).toFixed(1)} `;
  }
  if (pts) d += `<polyline points='${pts}' fill='none' stroke='${cor}' stroke-width='1.3'${tracejado ? " stroke-dasharray='4 3'" : ""}/>`;
  return d;
}
// desenho dos indicadores adicionados; velas em ordem, centro de cada vela no eixo
function indicadoresSvg(vel, per, serie, desvio, X, Y, t0, t1) {
  let s = "";
  const ts = vel.map(v => v.ini_ms + per / 2), cs = vel.map(v => v.c_micros);
  for (const x of ind) {
    if (x.tipo === "mme" || x.tipo === "mma") s += indLinha(ts, indMedia(cs, x.n, x.tipo), X, Y, x.cor, false);
    else if (x.tipo === "boll") {
      const b = indBollinger(cs, x.n, x.k);
      s += indLinha(ts, b.sup, X, Y, x.cor, true) + indLinha(ts, b.inf, X, Y, x.cor, true) + indLinha(ts, b.meio, X, Y, x.cor, false);
    } else if (x.tipo === "vwap" && serie.length > 1) {
      const sv = serie.filter(p => p[0] >= t0 - per && p[0] <= t1 + per);
      s += indLinha(sv.map(p => p[0]), sv.map(p => p[1]), X, Y, x.cor, false).replace(/stroke-width='1.3'/g, "stroke-width='1.6'");
    } else if (x.tipo === "vwapb" && Array.isArray(desvio) && desvio.length === serie.length && serie.length > 1) {
      const tv = serie.map(p => p[0]);
      for (const m of [1, 2]) for (const sg of [1, -1]) {
        s += indLinha(tv, serie.map((p, i) => desvio[i][0] === p[0] ? p[1] + sg * m * desvio[i][1] : null), X, Y, x.cor, true);
      }
    }
  }
  return s;
}
const indTemVwap = () => ind.some(x => x.tipo === "vwap" || x.tipo === "vwapb");
function indRotulo(x) {
  if (x.tipo === "boll") return `Bollinger ${x.n}, ${x.k}`;
  if (x.tipo === "vwapb") return "bandas da VWAP 1 e 2 desvios";
  return "n" in x ? `${IND_TIPOS[x.tipo].nome} ${x.n}` : IND_TIPOS[x.tipo].nome;
}
function indLegenda() {
  return ind.length ? " · " + ind.map(x => `<tspan fill='${x.cor}'>━</tspan> ${esc(indRotulo(x))}`).join(", ") : "";
}
// o padrão de antes do r64 (MME 9 e 21 ligadas, o resto desligado) não foi
// escolha do operador: um layout antigo assim abre limpo
function indDoFormatoAntigo(b) {
  const velhos = { mme1: ["mme", "#c678dd"], mme2: ["mme", "#e5c07b"], mma: ["mma", "#56b6c2"], boll: ["boll", "#8b949e"], vwapb: ["vwapb", "#58a6ff"] };
  const pad = { mme1: [true, 9], mme2: [true, 21], mma: [false, 50], boll: [false, 20], vwapb: [false] };
  const g = (k) => b[k] && typeof b[k] === "object" ? b[k] : {};
  const igualPadrao = Object.keys(pad).every(k => (g(k).on === undefined || g(k).on === pad[k][0]) &&
    (pad[k][1] === undefined || g(k).n === undefined || g(k).n === pad[k][1]));
  if (igualPadrao) return [];
  const out = [];
  for (const k in velhos) {
    if (g(k).on !== true) continue;
    out.push({ tipo: velhos[k][0], cor: velhos[k][1], ...(g(k).n !== undefined ? { n: g(k).n } : {}), ...(g(k).k !== undefined ? { k: g(k).k } : {}) });
  }
  return out;
}
// confere a lista de indicadores vinda do armazenamento ou de um layout
function limparInd(b) {
  if (!b || typeof b !== "object") return null;
  const lista = Array.isArray(b) ? b : indDoFormatoAntigo(b);
  const ok = [];
  for (const x of lista) {
    if (ok.length >= IND_MAX) break;
    if (!x || typeof x !== "object" || !IND_TIPOS[x.tipo]) continue;
    const o = indNovo(x.tipo);
    if (typeof x.cor === "string" && /^#[0-9a-fA-F]{6}$/.test(x.cor)) o.cor = x.cor.toLowerCase();
    if ("n" in o && Number.isInteger(x.n) && x.n >= 2 && x.n <= 500) o.n = x.n;
    if ("k" in o && typeof x.k === "number" && x.k >= 0.5 && x.k <= 5) o.k = x.k;
    ok.push(o);
  }
  return ok;
}
function aplicarInd(bruto) {
  const b = limparInd(bruto);
  if (!b) return;
  ind = b;
  renderIndLista();
}
// o mesmo gerenciador aparece no botão do gráfico e no menu Ferramentas
function renderIndLista() {
  const linhas = ind.map((x, i) => `<div class="ind-item" data-ind-i="${i}">` +
    `<input type="color" data-ind-cor value="${x.cor}" title="cor">` +
    `<span class="ind-nome" title="${esc(IND_TIPOS[x.tipo].titulo)}">${esc(IND_TIPOS[x.tipo].nome)}</span>` +
    ("n" in x ? `<input type="number" data-ind-n min="2" max="500" value="${x.n}" title="períodos"> períodos` : "") +
    ("k" in x ? `<input type="number" data-ind-k min="0.5" max="5" step="0.5" value="${x.k}" title="desvios"> desvios` : "") +
    `<button data-ind-rem title="tirar do gráfico">remover</button></div>`).join("");
  const opcoes = Object.entries(IND_TIPOS).map(([k, t]) => `<option value="${k}" title="${esc(t.titulo)}">${esc(t.nome)}</option>`).join("");
  const html = (ind.length ? linhas : `<div class="ag-nota">Nenhum indicador no gráfico.</div>`) +
    `<div class="ind-add"><select data-ind-tipo>${opcoes}</select>` +
    `<button data-ind-add${ind.length >= IND_MAX ? " disabled" : ""}>adicionar</button></div>` +
    `<div class="ag-nota">Médias e Bollinger usam o fechamento de cada vela do período escolhido, só as velas com negócio, e aparecem depois de juntar velas suficientes. A vela aberta entra e muda até fechar. Descrevem o que já aconteceu, não são previsão. Até ${IND_MAX} indicadores; a lista fica no layout do desktop.</div>`;
  if (typeof document === "undefined") return;
  document.querySelectorAll("[data-ind-host]").forEach(h => {
    const sel = h.querySelector("[data-ind-tipo]"), escolhido = sel ? sel.value : null;
    h.innerHTML = html;
    if (escolhido) h.querySelector("[data-ind-tipo]").value = escolhido;
  });
  const q = document.getElementById("ind-qtd");
  if (q) q.textContent = ind.length ? ` (${ind.length})` : "";
}
function calorSvg(mc, X, Y, t0, t1) {
  if (!mc || !Array.isArray(mc.celulas) || !mc.celulas.length) return "";
  const h = mc.altura_micros || 1000000;
  const mxC = Math.max(1, mc.max_compra_sats || 0), mxV = Math.max(1, mc.max_venda_sats || 0);
  let out = "";
  for (const c of mc.celulas) {
    const [a, b, p, qc, qv] = c;
    if (b <= t0 || a >= t1) continue;
    const x0 = X(Math.max(a, t0)), x1 = X(Math.min(b, t1));
    const yTop = Y(p + h), yBot = Y(p);
    const w = Math.max(0.6, x1 - x0), hh = Math.max(0.6, yBot - yTop);
    // raiz para que paredes grandes não apaguem o resto
    if (qc > 0) out += `<rect x='${x0.toFixed(1)}' y='${yTop.toFixed(1)}' width='${w.toFixed(1)}' height='${hh.toFixed(1)}' fill='${COR.compra}' fill-opacity='${(0.08 + 0.55 * Math.sqrt(qc / mxC)).toFixed(2)}'/>`;
    if (qv > 0) out += `<rect x='${x0.toFixed(1)}' y='${yTop.toFixed(1)}' width='${w.toFixed(1)}' height='${hh.toFixed(1)}' fill='${COR.venda}' fill-opacity='${(0.08 + 0.55 * Math.sqrt(qv / mxV)).toFixed(2)}'/>`;
  }
  return out;
}
const esc = (t) => String(t).replace(/[&<>'"]/g, (c) => `&#${c.charCodeAt(0)};`);
function marcaSvg(k, x, y) {
  const compra = k.lado === "compra";
  const cor = compra ? COR.compra : COR.venda;
  const r = k.grande ? 6.5 : 4.5;
  const d = compra ? 1 : -1; // compra aponta para cima, venda para baixo
  let f;
  if (k.tipo === "iniciativa") {
    f = `<polygon points='${x},${y - d * r} ${x - r},${y + d * r * 0.8} ${x + r},${y + d * r * 0.8}' fill='${cor}' stroke='#0b0f14' stroke-width='0.8'/>`;
  } else if (k.tipo === "absorvida") {
    // absorvida: anel; parede visível no livro ganha anel externo âmbar
    f = `<circle cx='${x}' cy='${y}' r='${r}' fill='none' stroke='${cor}' stroke-width='2'/>`;
    if (k.livro === "parede") f += `<circle cx='${x}' cy='${y}' r='${r + 3}' fill='none' stroke='#d29922' stroke-width='1.2'/>`;
    else if (k.livro === "reposicao") f += `<circle cx='${x}' cy='${y}' r='${r + 3}' fill='none' stroke='#d29922' stroke-width='1.2' stroke-dasharray='2 2'/>`;
  } else if (k.tipo === "varredura") {
    f = `<polygon points='${x},${y - r} ${x + r},${y} ${x},${y + r} ${x - r},${y}' fill='${cor}' stroke='#0b0f14' stroke-width='0.8'/>`;
  } else {
    f = `<circle cx='${x}' cy='${y}' r='${r * 0.6}' fill='${cor}' opacity='0.7'/>`;
  }
  const dica = [
    `${fmtH(k.recep_ms)} (recepção) · ${k.lado}`,
    `${AG_TXT[k.tipo] || k.tipo || "sem tipo"}${k.grande ? " · grande" : ""}`,
    `preço ${px(k.preco_micros)} · ${agSats(k.quantidade_sats)}`,
    k.desfecho ? `depois: ${AG_TXT[k.desfecho] || k.desfecho}` : "",
    k.livro ? `livro: ${AG_TXT[k.livro] || k.livro}` : "",
    "leitura do que já passou; absorção é hipótese",
  ].filter(Boolean).join("\n");
  return `<g><title>${esc(dica)}</title>${f}</g>`;
}

function vazio(box, txt) {
  box.innerHTML = `<div class='empty'>${txt}</div>`;
}

function renderGraficos(e) {
  const m = e.metricas || {};
  sim_grafico = e.ordens_sim || null;
  const tr = trechoAtual(e); // MESMA janela nos dois painéis (sincronia)
  const seguro = (fn, id) => {
    try { fn(m, tr); } catch (err) { vazio($(id), "erro ao desenhar: " + err); }
  };
  seguro(renderCandles, "ch-candles");
  seguro(renderVolLiq, "ch-volliq");
  seguro(renderPerfil, "ch-perfil");
  seguro(renderCvd, "ch-cvd");
  if (saldoCandlesLigado()) seguro((mm, t) => renderCvd(mm, t, "ch-candles-saldo"), "ch-candles-saldo");
  seguro(renderForca, "ch-forca");
  try { renderRange(e.range); } catch (err) { vazio($("ch-range"), "erro ao desenhar: " + err); }
}

// ---- r47: candles de range. Eixo X pela ordem das velas (o tempo de cada
// uma varia); passa o mouse para ver início, fim, volume e saldo. Saldo sem
// o desconhecido, como no resto da mesa.
async function aplicarRange() {
  const lig = $("chk-range").checked;
  const p = Math.round(Number($("inp-range-passos").value));
  const passos = lig && Number.isFinite(p) && p >= 1 ? p : 0;
  try { await invoke("mesa_set_range", { passos }); }
  catch (err) { $("range-nota").textContent = "não aplicou: " + err; }
}
function renderRange(r) {
  const box = $("ch-range");
  if (!r) { $("range-nota").textContent = ""; return vazio(box, "desligado: marque ligar e escolha os passos"); }
  const tam = px(r.faixa_micros);
  $("range-nota").textContent = `${r.total} velas de ${r.passos} passos (${tam} ${ATIVO.cotacao})` +
    (r.total > r.velas.length ? `, mostrando as ${r.velas.length} mais recentes` : "");
  const v = r.velas || [];
  if (!v.length) return vazio(box, "sem negócio processado ainda");
  const [W, H] = dimGrafico(box, 1000, 260);
  const PL = 74, PR = 10, PT = 8, PB = 60, HV = 40;
  let lo = Infinity, hi = -Infinity, vmax = 1;
  for (const c of v) { lo = Math.min(lo, c.l); hi = Math.max(hi, c.h); vmax = Math.max(vmax, Math.abs(c.saldo_sats)); }
  if (hi === lo) { hi += ATIVO.tick_micros; lo -= ATIVO.tick_micros; }
  const larg = (W - PL - PR) / v.length;
  const X = (i) => PL + i * larg + larg / 2;
  const Y = (p) => PT + (hi - p) / (hi - lo) * (H - PT - PB);
  const base = H - PB + 10 + HV / 2;
  let s = `<line x1='${PL}' x2='${W - PR}' y1='${base}' y2='${base}' stroke='${COR.grade}'/>`;
  s += `<text x='4' y='${PT + 10}' fill='${COR.eixo}' font-size='11'>${px(hi)}</text>`;
  s += `<text x='4' y='${H - PB}' fill='${COR.eixo}' font-size='11'>${px(lo)}</text>`;
  s += `<text x='4' y='${base + 4}' fill='${COR.eixo}' font-size='11'>saldo</text>`;
  v.forEach((c, i) => {
    const cor = c.parcial ? "#e5c07b" : (c.c >= c.o ? COR.alta : COR.baixa);
    const x = X(i), w = Math.max(1, larg * 0.7);
    const y1 = Y(Math.max(c.o, c.c)), y2 = Y(Math.min(c.o, c.c));
    const tit = `${fmtH(c.ini_ms)} a ${fmtH(c.fim_ms)}: abertura ${px(c.o)}, máx. ${px(c.h)}, mín. ${px(c.l)}, ` +
      `fech. ${px(c.c)}; ${c.n} negócios; volume ${btcTxt(c.vol_sats)} ${ATIVO.base}; saldo ` +
      `${btcTxt(c.saldo_sats)} ${ATIVO.base}` + (c.desconhecido_sats ? ` (desconhecido ${btcTxt(c.desconhecido_sats)}, fora do saldo)` : "") +
      (c.parcial ? "; em formação" : "");
    s += `<g><title>${esc(tit)}</title>` +
      `<line x1='${x}' x2='${x}' y1='${Y(c.h)}' y2='${Y(c.l)}' stroke='${cor}'/>` +
      `<rect x='${x - w / 2}' y='${y1}' width='${w}' height='${Math.max(1, y2 - y1)}' fill='${cor}'/>`;
    const hs = Math.abs(c.saldo_sats) / vmax * (HV / 2);
    s += `<rect x='${x - w / 2}' y='${c.saldo_sats >= 0 ? base - hs : base}' width='${w}' height='${Math.max(0.5, hs)}' ` +
      `fill='${c.saldo_sats >= 0 ? COR.compra : COR.venda}' opacity='0.8'/></g>`;
  });
  box.innerHTML = `<svg viewBox='0 0 ${W} ${H}' preserveAspectRatio='none' role='img' ` +
    `aria-label='candles de range de ${r.passos} passos'>${s}</svg>`;
}

// ---- navegação temporal: zoom/deslocamento SINCRONIZADOS entre candles
// e volume/saldo (e com a grade do footprint na visão footprint). Vista
// de recorte `view` (ms); null = acompanhar o fim.
// Puro: não toca relógio, pausa, acumulados nem consome eventos futuros;
// o limite direito para no ponto processado (sem período futuro executado).
let view = null;
const VELAS_NA_TELA = 120;
// identidade da última carga vista (r14 C4): troca de sessão/reinício
let ultima_carga_seq = null;
// critério ÚNICO de interseção com o recorte (bordas incluídas): a vela
// aparece se [ini, ini+período) cruza [t0, t1). Contagem e desenho usam o
// mesmo critério, então o chip e as barras nunca divergem.
function interseca(v, tr, per) {
  return v.ini_ms < tr[1] && v.ini_ms + per > tr[0];
}
function limitesGraficos(e) {
  const m = (e || {}).metricas || {};
  const vel = m.velas || [];
  const per = m.periodo_ms || 1000;
  if (!vel.length) return null;
  return { t0: vel[0].ini_ms, t1: vel[vel.length - 1].ini_ms + per, per, vel };
}
function clampView(L) {
  // sanitização: vista não finita (evento sobre painel oculto, rect zero)
  // nunca contamina o recorte; volta a acompanhar o fim
  if (!Array.isArray(view) || !Number.isFinite(view[0])
      || !Number.isFinite(view[1])) { view = null; return; }
  const span = Math.min(Math.max(view[1] - view[0], L.per), L.t1 - L.t0);
  let a = Math.min(Math.max(view[0], L.t0), L.t1 - span);
  view = [a, a + span];
}
function trechoAtual(e) {
  const L = limitesGraficos(e);
  if (!L) return null;
  if (view == null) return [Math.max(L.t0, L.t1 - VELAS_NA_TELA * L.per), L.t1]; // r65: acompanha o fim com as últimas velas
  clampView(L);
  return view;
}
function zoomPor(f) {
  const e = e_ultimo, L = limitesGraficos(e), tr = trechoAtual(e);
  if (!L || !tr) return;
  const c = (tr[0] + tr[1]) / 2, half = (tr[1] - tr[0]) / 2 * f;
  const span = Math.min(Math.max(half * 2, L.per), L.t1 - L.t0);
  view = [c - span / 2, c + span / 2];
  clampView(L);
  esconderTooltip();
  if (vendoGraficos()) renderGraficos(e);
  atualizaZoomChip();
}
function deslocarPor(ms) {
  const e = e_ultimo, L = limitesGraficos(e), tr = trechoAtual(e);
  if (!L || !tr) return;
  const span = tr[1] - tr[0];
  view = [tr[0] + ms, tr[1] + ms];
  clampView(L);
  esconderTooltip();
  if (vendoGraficos()) renderGraficos(e);
  atualizaZoomChip();
}
function irAoFim() {
  view = null;
  esconderTooltip();
  if (vendoGraficos() && e_ultimo) renderGraficos(e_ultimo);
  atualizaZoomChip();
}
function atualizaZoomChip() {
  const chip = $("zoom-chip");
  if (!chip) return;
  const e = e_ultimo, L = limitesGraficos(e);
  if (!L) { chip.textContent = "recorte: —"; return; }
  const tr = trechoAtual(e);
  const nv = tr ? L.vel.filter(v => interseca(v, tr, L.per)).length : 0;
  chip.textContent = view == null
    ? `${fmtH(tr[0])}–${fmtH(tr[1])} · ${nv} velas`
    : `histórico ${fmtH(tr[0])}–${fmtH(tr[1])} · ${nv} velas`;
}
// tooltip: horário/valores da vela sob o cursor (mesmo caminho do mousemove)
let mouse_xy = null;
let tooltip_t = null; // instante da vela sob a dica (limpeza ao navegar)
function tooltipEm(t, xy) {
  const e = e_ultimo, L = limitesGraficos(e);
  const el = $("tooltip-celula");
  if (!L || !el) return;
  // dica limitada à área e às velas VISÍVEIS: fora do recorte, some
  const tr = trechoAtual(e);
  const v = tr ? L.vel.find(x => t >= x.ini_ms && t < x.ini_ms + L.per
                           && interseca(x, tr, L.per)) : null;
  if (!v) { el.style.display = "none"; tooltip_t = null; return; }
  tooltip_t = t;
  el.textContent =
    `vela ${fmtH(v.ini_ms)}–${fmtH(v.ini_ms + L.per)}${v.parcial ? " (aberta)" : ""}\n` +
    `O ${v.o}  H ${v.h}  L ${v.l}  C ${v.c}\n` +
    `vol ${v.vol_btc} ${ATIVO.base} · n ${v.n}`;
  el.style.display = "block";
  const p = xy || mouse_xy || { x: innerWidth / 2, y: 120 };
  el.style.left = Math.min(p.x + 14, innerWidth - 260) + "px";
  el.style.top = Math.min(p.y + 12, innerHeight - 120) + "px";
}
function esconderTooltip() {
  const el = $("tooltip-celula");
  if (el) el.style.display = "none";
  tooltip_t = null;
}
// ao receber eventos novos, a dica some se a vela sob o cursor saiu do
// recorte ou da grade
function reconciliaTooltip(e) {
  const el = $("tooltip-celula");
  if (!el || el.style.display !== "block" || tooltip_t == null) return;
  const L = limitesGraficos(e);
  const tr = trechoAtual(e);
  const v = L && tr ? L.vel.find(x => tooltip_t >= x.ini_ms
                              && tooltip_t < x.ini_ms + L.per) : null;
  if (!v || !interseca(v, tr, L.per)) esconderTooltip();
}

// ---- níveis de preço no gráfico (só desenho e aviso na tela; não é ordem,
// não é sinal). Guardados por ativo no armazenamento local da mesa.
let NIVEIS = [];          // preços em micros, ordenados
let nivelUltimo = null;   // último preço visto, para notar cruzamento
let nivelSessao = null;   // identidade da sessão do último preço
const chaveNiveis = () => `wt-niveis-${ATIVO.simbolo}`;
function carregarNiveis() {
  const v = lerJson(chaveNiveis(), []);
  NIVEIS = Array.isArray(v) ? v.filter(Number.isSafeInteger).sort((a, b) => a - b) : [];
  nivelUltimo = null;
  desenharListaNiveis();
}
// texto em reais/dólar → micros no passo do ativo; null se inválido
function precoParaMicros(txt) {
  const t = String(txt || "").trim().replace(",", ".");
  if (!/^\d+(\.\d+)?$/.test(t)) return null;
  const [i, f = ""] = t.split(".");
  if (f.length > 6) return null;
  const micros = Number(i) * 1e6 + Number((f + "000000").slice(0, 6));
  if (!Number.isSafeInteger(micros) || micros <= 0) return null;
  const tick = ATIVO.tick_micros || 1;
  return Math.round(micros / tick) * tick; // no passo do ativo
}
function adicionarNivel(micros) {
  if (micros == null || NIVEIS.includes(micros)) return false;
  NIVEIS = [...NIVEIS, micros].sort((a, b) => a - b).slice(-20); // até 20 níveis
  guardarJson(chaveNiveis(), NIVEIS);
  desenharListaNiveis();
  return true;
}
function removerNivel(micros) {
  NIVEIS = NIVEIS.filter(n => n !== micros);
  guardarJson(chaveNiveis(), NIVEIS);
  desenharListaNiveis();
}
function desenharListaNiveis() {
  const el = document.getElementById("niveis-lista");
  if (!el) return;
  el.replaceChildren();
  for (const n of NIVEIS) {
    const b = document.createElement("span");
    b.className = "nv";
    b.title = "clique para remover";
    b.textContent = px(n) + " ×";
    b.onclick = () => removerNivel(n);
    el.appendChild(b);
  }
}
// Último preço cruzou (ou tocou) algum nível desde o quadro anterior da
// mesma sessão: devolve os níveis cruzados.
function niveisCruzados(antes, agora) {
  if (antes == null || agora == null || antes === agora) return [];
  const lo = Math.min(antes, agora), hi = Math.max(antes, agora);
  return NIVEIS.filter(n => (antes < agora ? n > lo && n <= hi : n >= lo && n < hi));
}
function notarNiveis(e) {
  const vel = (e.metricas || {}).velas || [];
  const agora = vel.length ? vel[vel.length - 1].c_micros : null;
  const sessao = e.carga_seq ?? null;
  if (sessao !== nivelSessao) { nivelSessao = sessao; nivelUltimo = null; }
  const cruz = niveisCruzados(nivelUltimo, agora);
  const antes = nivelUltimo;
  nivelUltimo = agora;
  if (typeof registrarAlertasPreco === "function") registrarAlertasPreco(cruz, antes, agora, e.relogio_ms || 0);
  if (cruz.length) {
    const el = document.getElementById("niveis-nota");
    if (el) el.textContent = `preço passou por ${cruz.map(px).join(", ")} às ${fmtH(e.relogio_ms || 0)} (aviso da tela, não é sinal)`;
  }
  return cruz;
}
function niveisSvg(X0, X1, Y, lo, hi) {
  let s = "";
  for (const n of NIVEIS) {
    if (n < lo || n > hi) continue;
    const y = Y(n).toFixed(1);
    s += `<line x1='${X0}' y1='${y}' x2='${X1}' y2='${y}' stroke='#d29922' stroke-dasharray='6 4' stroke-width='1'/>` +
         `<text x='${X1 - 2}' y='${(+y - 3).toFixed(1)}' fill='#d29922' font-size='11' text-anchor='end'>${px(n)}</text>`;
  }
  return s;
}
document.addEventListener("DOMContentLoaded", () => {
  const b = document.getElementById("btn-nivel");
  if (!b) return;
  b.addEventListener("click", () => {
    const inp = document.getElementById("inp-nivel");
    const m = inp.value.trim() ? precoParaMicros(inp.value) : nivelUltimo;
    if (m == null) { document.getElementById("niveis-nota").textContent = "preço inválido"; return; }
    adicionarNivel(m);
    inp.value = "";
  });
  carregarNiveis();
});

// ---- desenhos no gráfico de candles (r48; barra completa desde r56).
// Só desenho na tela, guardado por ativo no armazenamento local; não é
// ordem, não é sinal, não alimenta nada. Pontos em {t (ms), p (micros)}.
let DESENHOS = [];        // {tipo, a, b?, c?, texto?}
let desenhoModo = "";     // "" (cursor) ou um tipo de TIPOS_DESENHO / "nivel"
let desenhoPonto = null;  // pontos já marcados do desenho em andamento
let desenhoSel = -1;      // desenho selecionado (Delete apaga, arrastar move)
let ESCALA_C = null;      // escala do último desenho dos candles
let ima_on = false;       // modo magnético: o preço gruda na máxima, mínima, abertura ou fechamento da vela
const DESENHOS_MAX = 60;
// quantos cliques cada ferramenta pede
const PONTOS_DESENHO = {
  linha: 2, raio: 2, zona: 2, vertical: 1, elipse: 2, texto: 1, seta_c: 1, seta_v: 1,
  fibo: 2, projecao: 3, canal: 3, regressao: 2, desvio: 2, pitchfork: 3,
};
const TIPOS_DESENHO = Object.keys(PONTOS_DESENHO);
const NOME_DESENHO = {
  linha: "segmento", raio: "linha estendida", zona: "zona", vertical: "linha vertical", elipse: "elipse",
  texto: "texto", seta_c: "seta para cima", seta_v: "seta para baixo", fibo: "Fibonacci de preço",
  projecao: "projeção de Fibonacci", canal: "canal", regressao: "regressão linear",
  desvio: "canal de desvio padrão", pitchfork: "pitchfork",
};
// níveis de Fibonacci (em %) e onde vai o texto da linha; configuráveis
const FIBO_PADRAO = { ret: [0, 38.2, 50, 61.8, 100], proj: [0, 38.2, 50, 61.8, 100, 161.8], texto: "direita" };
function limparNiveisFibo(v, padrao) {
  if (!Array.isArray(v)) return padrao.slice();
  const ok = [...new Set(v.map(Number).filter(x => Number.isFinite(x) && x >= -500 && x <= 1000)
    .map(x => Math.round(x * 100) / 100))].sort((a, b) => a - b).slice(0, 12);
  return ok.length ? ok : padrao.slice();
}
function limparFibo(f) {
  const o = f && typeof f === "object" ? f : {};
  return { ret: limparNiveisFibo(o.ret, FIBO_PADRAO.ret), proj: limparNiveisFibo(o.proj, FIBO_PADRAO.proj),
           texto: ["direita", "esquerda", "nenhum"].includes(o.texto) ? o.texto : FIBO_PADRAO.texto };
}
let FIBO = limparFibo(lerJson("wt-mesa.fibo", null));
const chaveDesenhos = () => `wt-desenhos-${ATIVO.simbolo}`;
const escD = (t) => String(t).replace(/[&<>'"]/g, (c) => `&#${c.charCodeAt(0)};`);
const pontoOk = (q) => q && Number.isSafeInteger(q.t) && q.t >= 0 && Number.isSafeInteger(q.p) && q.p > 0;
const pontosDe = (d) => [d.a, d.b, d.c].slice(0, PONTOS_DESENHO[d.tipo] || 0);
function desenhoValido(d) {
  if (!d || !TIPOS_DESENHO.includes(d.tipo)) return false;
  const ps = pontosDe(d);
  if (!ps.every(pontoOk)) return false;
  if (ps.length >= 2 && ps[0].t === ps[1].t && ps[0].p === ps[1].p) return false;
  if (d.tipo === "texto" && (typeof d.texto !== "string" || !d.texto.trim() || d.texto.length > 80)) return false;
  if ((d.tipo === "regressao" || d.tipo === "desvio") && d.a.t === d.b.t) return false;
  return true;
}
// só os campos que o tipo usa (nada estranho vai para o armazenamento)
function soDesenho(d) {
  const o = { tipo: d.tipo, a: { t: d.a.t, p: d.a.p } };
  if (PONTOS_DESENHO[d.tipo] >= 2) o.b = { t: d.b.t, p: d.b.p };
  if (PONTOS_DESENHO[d.tipo] >= 3) o.c = { t: d.c.t, p: d.c.p };
  if (d.tipo === "texto") o.texto = d.texto.trim();
  return o;
}
function carregarDesenhos() {
  const v = lerJson(chaveDesenhos(), []);
  DESENHOS = Array.isArray(v) ? v.filter(desenhoValido).map(soDesenho).slice(-DESENHOS_MAX) : [];
  desenhoPonto = null; desenhoSel = -1;
  desenharListaDesenhos();
}
function guardarDesenhos() {
  guardarJson(chaveDesenhos(), DESENHOS);
  desenharListaDesenhos();
}
// ponto da tela (coordenadas do viewBox) → tempo e preço no passo do ativo;
// null fora da área útil. Com o ímã, o preço vai para o OHLC mais perto da
// vela daquele instante.
function pontoDaTela(esc, x, y) {
  if (!esc) return null;
  const { W, H, PL, PR, PT, PB, t0, t1, lo, hi } = esc;
  if (x < PL || x > W - PR || y < PT || y > H - PB) return null;
  const t = Math.round(t0 + (x - PL) / (W - PL - PR) * (t1 - t0));
  let bruto = hi - (y - PT) / (H - PT - PB) * (hi - lo);
  if (ima_on && Array.isArray(esc.vel) && esc.per > 0) {
    const v = esc.vel.find(k => t >= k.ini_ms && t < k.ini_ms + esc.per);
    if (v) bruto = [v.o_micros, v.h_micros, v.l_micros, v.c_micros].reduce((m, p) => Math.abs(p - bruto) < Math.abs(m - bruto) ? p : m);
  }
  const tick = ATIVO.tick_micros || 1;
  const p = Math.round(bruto / tick) * tick;
  return p > 0 ? { t, p } : null;
}
// clique no gráfico com uma ferramenta ligada: junta os pontos até o número
// que ela pede e então cria o desenho
function cliqueDesenho(q, texto) {
  const n = PONTOS_DESENHO[desenhoModo];
  if (!n || !q) return null;
  const pts = [...(desenhoPonto || []), q];
  if (pts.length < n) {
    desenhoPonto = pts;
    const falta = n - pts.length;
    notaDesenho(`ponto ${pts.length} em ${px(q.p)} às ${fmtH(q.t)}; clique ${falta === 1 ? "o último" : `mais ${falta}`}` +
      (desenhoModo === "projecao" ? " (A, B e C: a projeção sai de C com a distância de A a B)" : ""));
    return null;
  }
  desenhoPonto = null;
  const d = { tipo: desenhoModo, a: pts[0], b: pts[1], c: pts[2] };
  if (desenhoModo === "texto") d.texto = String(texto || "").trim().slice(0, 80);
  if (!desenhoValido(d)) {
    notaDesenho(desenhoModo === "texto" ? "escreva o texto no campo ao lado antes do clique" : "pontos repetidos; nada criado");
    return null;
  }
  DESENHOS = [...DESENHOS, soDesenho(d)].slice(-DESENHOS_MAX);
  desenhoSel = DESENHOS.length - 1;
  guardarDesenhos();
  notaDesenho("");
  return DESENHOS[desenhoSel];
}
function removerDesenho(i) {
  DESENHOS = DESENHOS.filter((_, k) => k !== i);
  if (desenhoSel === i) desenhoSel = -1; else if (desenhoSel > i) desenhoSel--;
  guardarDesenhos();
}
// move todos os pontos do desenho pelo mesmo tempo e preço
function moverDesenho(i, dt, dp) {
  const d = DESENHOS[i];
  if (!d) return false;
  const m = { ...d, a: { t: d.a.t + dt, p: d.a.p + dp } };
  if (d.b) m.b = { t: d.b.t + dt, p: d.b.p + dp };
  if (d.c) m.c = { t: d.c.t + dt, p: d.c.p + dp };
  if (!desenhoValido(m)) return false;
  DESENHOS = DESENHOS.map((x, k) => k === i ? soDesenho(m) : x);
  return true;
}
function notaDesenho(t) {
  const el = document.getElementById("desenhos-nota");
  if (el) el.textContent = t;
}
function desenharListaDesenhos() {
  const el = document.getElementById("desenhos-lista");
  if (!el) return;
  el.replaceChildren();
  DESENHOS.forEach((d, i) => {
    const b = document.createElement("span");
    b.className = "dz" + (i === desenhoSel ? " sel" : "");
    b.title = "clique para remover";
    b.textContent = d.tipo === "texto" ? `texto "${d.texto.slice(0, 16)}" ×` :
      PONTOS_DESENHO[d.tipo] === 1 ? `${NOME_DESENHO[d.tipo]} ${px(d.a.p)} ×` : `${NOME_DESENHO[d.tipo]} ${px(d.a.p)}→${px(d.b.p)} ×`;
    b.onclick = () => removerDesenho(i);
    el.appendChild(b);
  });
}
// reta por dois pontos (tempo → preço); null se vertical
const retaDe = (p, q) => p.t === q.t ? null : (t) => p.p + (q.p - p.p) * (t - p.t) / (q.t - p.t);
// regressão linear do fechamento das velas entre os dois instantes
function regressaoVelas(vel, per, ta, tb) {
  const [i0, i1] = ta < tb ? [ta, tb] : [tb, ta];
  const xs = [], ys = [];
  for (const v of vel || []) {
    const t = v.ini_ms + per / 2;
    if (t >= i0 && t <= i1) { xs.push(t); ys.push(v.c_micros); }
  }
  const n = xs.length;
  if (n < 2) return null;
  const mx = xs.reduce((a, b) => a + b, 0) / n, my = ys.reduce((a, b) => a + b, 0) / n;
  let sxy = 0, sxx = 0;
  for (let k = 0; k < n; k++) { sxy += (xs[k] - mx) * (ys[k] - my); sxx += (xs[k] - mx) ** 2; }
  const b = sxx ? sxy / sxx : 0, a = my - b * mx;
  let r2 = 0;
  for (let k = 0; k < n; k++) r2 += (ys[k] - (a + b * xs[k])) ** 2;
  return { f: (t) => a + b * t, sd: Math.sqrt(r2 / n), t0: i0, t1: i1, n };
}
// formas de um desenho na escala do gráfico: l (linha), r (retângulo),
// e (elipse), x (texto), s (seta). As mesmas formas servem para desenhar
// e para achar o desenho sob o mouse.
function formasDesenho(d, X, Y, t1, vel, per) {
  const f = [], L = (ta, pa, tb, pb, k) => f.push({ l: [X(ta), Y(pa), X(tb), Y(pb)], k });
  const fim = (q) => Math.max(t1, q.t);
  const { a, b, c } = d;
  switch (d.tipo) {
    case "linha": L(a.t, a.p, b.t, b.p); break;
    case "raio": {
      const [p, q] = a.t <= b.t ? [a, b] : [b, a], r = retaDe(p, q);
      if (r) L(p.t, p.p, fim(q), r(fim(q))); else L(a.t, a.p, b.t, b.p);
      break;
    }
    case "vertical": f.push({ v: X(a.t) }); break;
    case "zona": f.push({ r: [Math.min(X(a.t), X(b.t)), Math.min(Y(a.p), Y(b.p)), Math.abs(X(b.t) - X(a.t)), Math.abs(Y(b.p) - Y(a.p))] }); break;
    case "elipse": f.push({ e: [(X(a.t) + X(b.t)) / 2, (Y(a.p) + Y(b.p)) / 2, Math.abs(X(b.t) - X(a.t)) / 2, Math.abs(Y(b.p) - Y(a.p)) / 2] }); break;
    case "texto": f.push({ x: [X(a.t), Y(a.p), d.texto] }); break;
    case "seta_c": f.push({ s: [X(a.t), Y(a.p), 1] }); break;
    case "seta_v": f.push({ s: [X(a.t), Y(a.p), -1] }); break;
    case "fibo": { // 0% no ponto final, 100% no inicial
      const ti = Math.min(a.t, b.t), tf = fim({ t: Math.max(a.t, b.t) });
      L(a.t, a.p, b.t, b.p, "guia");
      for (const lv of FIBO.ret) { const p = b.p + (a.p - b.p) * lv / 100; L(ti, p, tf, p, "nivel"); f[f.length - 1].rot = `${String(lv).replace(".", ",")}% ${px(Math.round(p))}`; }
      break;
    }
    case "projecao": { // sai de C com a distância de A a B
      L(a.t, a.p, b.t, b.p, "guia"); L(b.t, b.p, c.t, c.p, "guia");
      for (const lv of FIBO.proj) { const p = c.p + (b.p - a.p) * lv / 100; L(c.t, p, fim(c), p, "nivel"); f[f.length - 1].rot = `${String(lv).replace(".", ",")}% ${px(Math.round(p))}`; }
      break;
    }
    case "canal": { // reta A-B e a paralela que passa por C
      const r = retaDe(a, b);
      L(a.t, a.p, b.t, b.p);
      if (r) { const off = c.p - r(c.t); L(a.t, a.p + off, b.t, b.p + off); }
      break;
    }
    case "pitchfork": { // mediana de A pelo meio de B e C; paralelas por B e C
      const m = { t: (b.t + c.t) / 2, p: (b.p + c.p) / 2 }, r = retaDe(a, m);
      if (!r || m.t < a.t) { L(a.t, a.p, m.t, m.p); L(b.t, b.p, c.t, c.p, "guia"); break; }
      const tf = fim(m), dp = r(tf) - m.p, dt = tf - m.t;
      L(a.t, a.p, tf, r(tf)); L(b.t, b.p, c.t, c.p, "guia");
      L(b.t, b.p, b.t + dt, b.p + dp); L(c.t, c.p, c.t + dt, c.p + dp);
      break;
    }
    case "regressao": case "desvio": {
      const g = regressaoVelas(vel, per, a.t, b.t);
      if (!g) { L(a.t, a.p, b.t, b.p, "guia"); f[f.length - 1].rot = "sem velas no trecho"; break; }
      L(g.t0, g.f(g.t0), g.t1, g.f(g.t1));
      if (d.tipo === "desvio") for (const k of [2, -2]) L(g.t0, g.f(g.t0) + k * g.sd, g.t1, g.f(g.t1) + k * g.sd, "nivel");
      break;
    }
  }
  return f;
}
const COR_D = "#ff79c6", COR_SEL = "#ffd866";
// SVG dos desenhos na escala atual; a linha estendida segue até a borda
// direita pela mesma inclinação (tempo × preço), sem inventar dado
function desenhosSvg(X, Y, t1, vel, per, H) {
  let s = "";
  const n = (v) => v.toFixed(1);
  DESENHOS.forEach((d, i) => {
    const cor = i === desenhoSel ? COR_SEL : COR_D;
    for (const g of formasDesenho(d, X, Y, t1, vel, per)) {
      if (g.l) {
        const [x1, y1, x2, y2] = g.l;
        s += `<line x1='${n(x1)}' y1='${n(y1)}' x2='${n(x2)}' y2='${n(y2)}' stroke='${cor}' stroke-width='${g.k === "nivel" ? 1 : 1.4}'` +
             (g.k === "guia" ? ` stroke-dasharray='4 3' stroke-opacity='0.6'` : "") + `/>`;
        if (g.rot && FIBO.texto !== "nenhum") {
          const dir = FIBO.texto === "direita";
          s += `<text x='${n(dir ? Math.max(x1, x2) - 2 : Math.min(x1, x2) + 2)}' y='${n((y1 + y2) / 2 - 2)}' fill='${cor}' font-size='10' text-anchor='${dir ? "end" : "start"}'>${escD(g.rot)}</text>`;
        }
      } else if (g.v != null) {
        s += `<line x1='${n(g.v)}' y1='0' x2='${n(g.v)}' y2='${H || 2000}' stroke='${cor}' stroke-width='1.2'/>`;
      } else if (g.r) {
        s += `<rect x='${n(g.r[0])}' y='${n(g.r[1])}' width='${n(Math.max(1, g.r[2]))}' height='${n(Math.max(1, g.r[3]))}' fill='${cor}' fill-opacity='0.12' stroke='${cor}' stroke-width='1'/>`;
      } else if (g.e) {
        s += `<ellipse cx='${n(g.e[0])}' cy='${n(g.e[1])}' rx='${n(Math.max(1, g.e[2]))}' ry='${n(Math.max(1, g.e[3]))}' fill='${cor}' fill-opacity='0.08' stroke='${cor}' stroke-width='1.2'/>`;
      } else if (g.x) {
        s += `<text x='${n(g.x[0])}' y='${n(g.x[1])}' fill='${cor}' font-size='12'>${escD(g.x[2])}</text>`;
      } else if (g.s) {
        const [x, y, up] = g.s, c2 = up > 0 ? COR.compra : COR.venda, y0 = y + up * 4; // a ponta encosta no preço
        s += `<polygon points='${n(x)},${n(y0)} ${n(x - 6)},${n(y0 + up * 10)} ${n(x + 6)},${n(y0 + up * 10)}' fill='${i === desenhoSel ? COR_SEL : c2}'/>`;
      }
    }
  });
  for (const q of desenhoPonto || []) s += `<circle cx='${n(X(q.t))}' cy='${n(Y(q.p))}' r='4' fill='none' stroke='${COR_D}'/>`;
  return s;
}
// desenho sob o ponto (coordenadas do viewBox), o de cima primeiro; -1 se nenhum
function distSeg(px_, py, x1, y1, x2, y2) {
  const dx = x2 - x1, dy = y2 - y1, l2 = dx * dx + dy * dy;
  const k = l2 ? Math.min(Math.max(((px_ - x1) * dx + (py - y1) * dy) / l2, 0), 1) : 0;
  return Math.hypot(px_ - (x1 + k * dx), py - (y1 + k * dy));
}
function desenhoEm(esc, x, y, tol) {
  if (!esc) return -1;
  const { W, H, PL, PR, PT, PB, t0, t1, lo, hi } = esc;
  const X = (t) => PL + (t - t0) / (t1 - t0) * (W - PL - PR), Y = (p) => PT + (hi - p) / (hi - lo) * (H - PT - PB);
  const r = tol || 6;
  for (let i = DESENHOS.length - 1; i >= 0; i--) {
    for (const g of formasDesenho(DESENHOS[i], X, Y, t1, esc.vel, esc.per)) {
      if (g.l && distSeg(x, y, ...g.l) <= r) return i;
      if (g.v != null && Math.abs(x - g.v) <= r) return i;
      if (g.r && x >= g.r[0] - r && x <= g.r[0] + g.r[2] + r && y >= g.r[1] - r && y <= g.r[1] + g.r[3] + r) return i;
      if (g.e && ((x - g.e[0]) / (g.e[2] + r)) ** 2 + ((y - g.e[1]) / (g.e[3] + r)) ** 2 <= 1) return i;
      if (g.x && x >= g.x[0] - r && x <= g.x[0] + 7 * g.x[2].length + r && y >= g.x[1] - 14 && y <= g.x[1] + r) return i;
      if (g.s && Math.abs(x - g.s[0]) <= 8 && Math.abs(y - g.s[1] - g.s[2] * 9) <= 10) return i;
    }
  }
  return -1;
}
function coordViewBox(svg, ev) {
  const r = svg.getBoundingClientRect();
  const vb = svg.viewBox && svg.viewBox.baseVal;
  if (!r.width || !r.height || !vb) return null;
  return { x: (ev.clientX - r.left) / r.width * vb.width, y: (ev.clientY - r.top) / r.height * vb.height };
}
const redesenharCandles = () => { if (e_ultimo && vendoGraficos()) renderGraficos(e_ultimo); };
// cursor: um clique sobre um desenho o seleciona e começa a arrastá-lo (o
// gráfico não rola); devolve true quando pegou um desenho
let arrastoDesenho = null;
function pegarDesenho(ev) {
  const box = document.getElementById("ch-candles"), svg = box && box.querySelector("svg");
  const c = svg && coordViewBox(svg, ev);
  const i = c ? desenhoEm(ESCALA_C, c.x, c.y) : -1;
  if (i !== desenhoSel) { desenhoSel = i; desenharListaDesenhos(); textoDoSelecionado(); redesenharCandles(); }
  if (i < 0) return false;
  arrastoDesenho = { i, q0: pontoDaTela(ESCALA_C, c.x, c.y), d0: DESENHOS[i] };
  return !!arrastoDesenho.q0;
}
function textoDoSelecionado() {
  const inp = document.getElementById("inp-desenho-texto"), d = DESENHOS[desenhoSel];
  if (inp && d && d.tipo === "texto") inp.value = d.texto;
}
function escolherFerramenta(modo) {
  const sel = document.getElementById("sel-desenho");
  if (!sel) return;
  sel.value = modo;
  sel.dispatchEvent(new Event("change"));
}
document.addEventListener("DOMContentLoaded", () => {
  const sel = document.getElementById("sel-desenho");
  const box = document.getElementById("ch-candles");
  if (!sel || !box) return;
  sel.addEventListener("change", () => {
    desenhoModo = sel.value;
    desenhoPonto = null;
    box.classList.toggle("desenhando", !!desenhoModo);
    document.querySelectorAll(".ferramentas [data-ferr]").forEach(b => b.classList.toggle("on", b.dataset.ferr === desenhoModo));
    const n = PONTOS_DESENHO[desenhoModo];
    notaDesenho(desenhoModo === "nivel" ? "clique no preço do nível" : desenhoModo === "texto" ? "escreva o texto e clique no gráfico" :
      n ? `${NOME_DESENHO[desenhoModo]}: ${n === 1 ? "um clique" : `${n} cliques`} no gráfico` : "");
    redesenharCandles();
  });
  box.addEventListener("click", (ev) => {
    if (!desenhoModo) return;
    const svg = box.querySelector("svg");
    const c = svg && coordViewBox(svg, ev);
    const q = c && pontoDaTela(ESCALA_C, c.x, c.y);
    if (!q) { notaDesenho("clique dentro da área do gráfico"); return; }
    if (desenhoModo === "nivel") {
      if (!adicionarNivel(q.p)) notaDesenho("esse nível já existe");
      else notaDesenho("");
    } else if (cliqueDesenho(q, (document.getElementById("inp-desenho-texto") || {}).value)) {
      // um desenho por vez: volta ao cursor, com o novo selecionado
      if (!(document.getElementById("chk-desenho-manter") || {}).checked) escolherFerramenta("");
    }
    redesenharCandles();
  });
  addEventListener("mousemove", (ev) => {
    if (!arrastoDesenho) return;
    const svg = box.querySelector("svg"), c = svg && coordViewBox(svg, ev);
    const q = c && pontoDaTela(ESCALA_C, c.x, c.y);
    if (!q) return;
    const { i, q0, d0 } = arrastoDesenho;
    DESENHOS[i] = d0;
    if (moverDesenho(i, q.t - q0.t, q.p - q0.p)) redesenharCandles();
  });
  addEventListener("mouseup", () => {
    if (!arrastoDesenho) return;
    arrastoDesenho = null;
    guardarDesenhos();
  });
  // Delete apaga o selecionado; Esc cancela o desenho em andamento e solta a seleção
  // (antes dos atalhos do simulador: Esc aqui não cancela ordem simulada)
  document.addEventListener("keydown", (ev) => {
    const alvo = ev.target && ev.target.tagName;
    if (alvo === "INPUT" || alvo === "SELECT" || alvo === "TEXTAREA") return;
    if ((ev.key === "Delete" || ev.key === "Backspace") && desenhoSel >= 0) {
      removerDesenho(desenhoSel); ev.preventDefault(); ev.stopImmediatePropagation(); redesenharCandles();
    } else if (ev.key === "Escape" && (desenhoPonto || desenhoModo || desenhoSel >= 0)) {
      ev.preventDefault(); ev.stopImmediatePropagation();
      desenhoSel = -1; desenharListaDesenhos(); escolherFerramenta("");
    }
  }, true);
  // barra lateral: cada botão escolhe o modo pelo mesmo seletor (um caminho só)
  document.querySelectorAll(".ferramentas [data-ferr]").forEach(b => b.addEventListener("click", () => escolherFerramenta(b.dataset.ferr)));
  const ima = document.getElementById("btn-ima");
  if (ima) ima.addEventListener("click", () => { ima_on = !ima_on; ima.classList.toggle("on", ima_on); });
  const inpT = document.getElementById("inp-desenho-texto");
  if (inpT) inpT.addEventListener("change", () => { // edita o texto selecionado
    const d = DESENHOS[desenhoSel], t = inpT.value.trim().slice(0, 80);
    if (d && d.tipo === "texto" && t) { DESENHOS[desenhoSel] = { ...d, texto: t }; guardarDesenhos(); redesenharCandles(); }
  });
  document.getElementById("btn-desenhos-limpar").addEventListener("click", () => {
    DESENHOS = []; desenhoPonto = null; desenhoSel = -1; guardarDesenhos(); notaDesenho("");
    redesenharCandles();
  });
  // Fibonacci: níveis e texto da linha (menu Ferramentas)
  const fr = document.getElementById("inp-fibo-ret"), fp = document.getElementById("inp-fibo-proj"), ft = document.getElementById("sel-fibo-texto");
  const mostrarFibo = () => { if (fr) { fr.value = FIBO.ret.join(" "); fp.value = FIBO.proj.join(" "); ft.value = FIBO.texto; } };
  const lerCampo = (el) => el.value.replace(/,/g, ".").split(/[\s;]+/).filter(Boolean);
  const mudouFibo = () => {
    FIBO = limparFibo({ ret: lerCampo(fr), proj: lerCampo(fp), texto: ft.value });
    guardarJson("wt-mesa.fibo", FIBO); mostrarFibo(); redesenharCandles();
  };
  if (fr) {
    fr.addEventListener("change", mudouFibo); fp.addEventListener("change", mudouFibo); ft.addEventListener("change", mudouFibo);
    document.getElementById("btn-fibo-padrao").addEventListener("click", () => { fr.value = FIBO_PADRAO.ret.join(" "); fp.value = FIBO_PADRAO.proj.join(" "); ft.value = FIBO_PADRAO.texto; mudouFibo(); });
    mostrarFibo();
  }
  carregarDesenhos();
});

// ---- r52: o simulador sobre os candles: preço médio da posição, ordens
// abertas e execuções. Tudo SIMULADO (nada sai da mesa); só desenho.
let sim_grafico = null;
function simGraficoSvg(o, X, Y, t0, t1, lo, hi, X0, X1) {
  if (!o) return "";
  const cor = (lado) => lado === "compra" ? COR.compra : COR.venda;
  let s = "";
  for (const m of o.marcas_dom || []) {
    if (m.preco_micros < lo || m.preco_micros > hi) continue;
    const y = Y(m.preco_micros).toFixed(1);
    s += `<line x1='${X0}' y1='${y}' x2='${X1}' y2='${y}' stroke='${cor(m.lado)}' stroke-dasharray='2 3' stroke-width='1'/>` +
         `<text x='${X0 + 4}' y='${(+y - 3).toFixed(1)}' fill='${cor(m.lado)}' font-size='10'>SIM ${esc(m.lado)} ${agSats(m.restante_sats)} @ ${px(m.preco_micros)}</text>`;
  }
  for (const f of o.execucoes || []) {
    if (f.ts_ms < t0 || f.ts_ms > t1 || f.preco_micros < lo || f.preco_micros > hi) continue;
    const x = X(f.ts_ms), y = Y(f.preco_micros);
    const pts = f.lado === "compra"
      ? `${x.toFixed(1)},${(y - 1).toFixed(1)} ${(x - 5).toFixed(1)},${(y + 8).toFixed(1)} ${(x + 5).toFixed(1)},${(y + 8).toFixed(1)}`
      : `${x.toFixed(1)},${(y + 1).toFixed(1)} ${(x - 5).toFixed(1)},${(y - 8).toFixed(1)} ${(x + 5).toFixed(1)},${(y - 8).toFixed(1)}`;
    s += `<polygon points='${pts}' fill='none' stroke='${cor(f.lado)}' stroke-width='1.3'>` +
         `<title>SIM ${esc(f.lado)} ${agSats(f.qtd_sats)} @ ${px(f.preco_micros)} às ${fmtH(f.ts_ms)}</title></polygon>`;
  }
  const pm = o.preco_medio_micros;
  if (o.posicao_sats && pm != null && pm >= lo && pm <= hi) {
    const y = Y(pm).toFixed(1);
    const lado = o.posicao_sats > 0 ? "compra" : "venda";
    s += `<line x1='${X0}' y1='${y}' x2='${X1}' y2='${y}' stroke='${cor(lado)}' stroke-width='1.6'/>` +
         `<text x='${X1 - 2}' y='${(+y + 12).toFixed(1)}' fill='${cor(lado)}' font-size='11' text-anchor='end'>` +
         `SIM posição ${o.posicao_sats > 0 ? "+" : ""}${agSats(o.posicao_sats)} preço médio ${px(pm)}</text>`;
  }
  return s;
}

// r65: eixo de preço à direita nos gráficos de candles e de fluxo
const EIXO_E = 6, EIXO_D = 78;
function passoRedondo(bruto, minimo) {
  const b = Math.max(bruto, minimo || 1), e = Math.pow(10, Math.floor(Math.log10(b)));
  for (const k of [1, 2, 2.5, 5, 10]) if (k * e >= b) return Math.max(k * e, minimo || 1);
  return 10 * e;
}
function passoTempo(bruto) {
  for (const p of [1e3, 2e3, 5e3, 10e3, 15e3, 30e3, 60e3, 120e3, 300e3, 600e3, 900e3, 1800e3, 3600e3, 7200e3, 14400e3])
    if (p >= bruto) return p;
  return 86400e3;
}
function renderCandles(m, tr) {
  const box = $("ch-candles");
  const vel = m.velas || [];
  const serie = m.vwap_serie || [];
  if (!vel.length) return vazio(box, "sem velas processadas ainda");
  // escala temporal do PERÍODO EXIBIDO e da janela de navegação: largura
  // real das velas, lacunas de tempo vazias, sem futuro executado
  const per = m.periodo_ms || 1000;
  const [W, H] = dimGrafico(box, 1000, 430);
  const PL = EIXO_E, PR = EIXO_D, PT = 16, PB = 22;
  const t0 = tr ? tr[0] : vel[0].ini_ms;
  const t1 = tr ? tr[1] : vel[vel.length - 1].ini_ms + per;
  let lo = Infinity, hi = -Infinity;
  for (const v of vel) { lo = Math.min(lo, v.l_micros); hi = Math.max(hi, v.h_micros); }
  if (indTemVwap()) for (const s of serie) { lo = Math.min(lo, s[1]); hi = Math.max(hi, s[1]); }
  const pad = (hi - lo) * 0.08 || 100000;
  lo -= pad; hi += pad;
  const X = (t) => PL + (t - t0) / (t1 - t0) * (W - PL - PR);
  const Y = (p) => PT + (hi - p) / (hi - lo) * (H - PT - PB);
  let s = "";
  // r65: eixo de preço à direita, grade em passos redondos, como na referência
  const pg = passoRedondo((hi - lo) / Math.max(3, Math.floor((H - PT - PB) / 46)), ATIVO.tick_micros);
  for (let p = Math.ceil(lo / pg) * pg; p <= hi; p += pg) {
    s += `<line x1='${PL}' y1='${Y(p).toFixed(1)}' x2='${W - PR}' y2='${Y(p).toFixed(1)}' stroke='${COR.grade}'/>`;
    s += `<text x='${W - PR + 6}' y='${(Y(p) + 4).toFixed(1)}' fill='${COR.eixo}' font-size='11' text-anchor='start'>${px(p)}</text>`;
  }
  const passo = passoTempo((t1 - t0) / Math.max(2, Math.floor((W - PL - PR) / 110)));
  for (let t = Math.ceil(t0 / passo) * passo; t <= t1; t += passo) {
    s += `<line x1='${X(t).toFixed(1)}' y1='${PT}' x2='${X(t).toFixed(1)}' y2='${H - PB}' stroke='${COR.grade}' stroke-opacity='0.6'/>`;
    s += `<text x='${X(t).toFixed(1)}' y='${H - 6}' fill='${COR.eixo}' font-size='11' text-anchor='middle'>${fmtH(t)}</text>`;
  }
  // Largura pelo DURADOR REAL do eixo: lacunas de tempo ficam vazias.
  // Recorte do desenho na área útil (clip): a barra não invade os eixos.
  const cw = Math.max(2, per / (t1 - t0) * (W - PL - PR) * 0.72);
  let plot = `<clipPath id='clip-c'><rect x='${PL}' y='${PT - 6}' ` +
    `width='${W - PL - PR}' height='${H - PT - PB + 6}'/></clipPath><g clip-path='url(#clip-c)'>`;
  if (calor_on) plot += calorSvg(m.mapa_calor, X, Y, t0, t1); // por baixo de tudo
  const cores = coresDasVelas(vel); // r57: regras de coloração
  for (let i = 0; i < vel.length; i++) {
    const v = vel[i];
    if (tr && !interseca(v, tr, per)) continue; // critério único de interseção
    const x = X(v.ini_ms + per / 2);
    const cor = cores[i];
    s += `<line x1='${x.toFixed(1)}' y1='${Y(v.h_micros).toFixed(1)}' x2='${x.toFixed(1)}' y2='${Y(v.l_micros).toFixed(1)}' stroke='${cor}'/>`;
    const yO = Y(v.o_micros), yC = Y(v.c_micros);
    const top = Math.min(yO, yC), hgt = Math.max(1, Math.abs(yO - yC));
    plot += `<rect x='${(x - cw / 2).toFixed(1)}' y='${top.toFixed(1)}' width='${cw.toFixed(1)}' height='${hgt.toFixed(1)}' fill='${cor}'` +
         (v.parcial ? ` stroke='#d29922' stroke-dasharray='3 2'` : "") + `/>`;
  }
  plot += indicadoresSvg(vel, per, serie, m.vwap_desvio_serie, X, Y, t0, t1);
  const marcas = marcas_on ? (m.marcas_agressao || []) : [];
  for (const k of marcas) {
    if (k.recep_ms < t0 || k.recep_ms > t1) continue;
    plot += marcaSvg(k, +X(k.recep_ms).toFixed(1), +Y(k.preco_micros).toFixed(1));
  }
  plot += btExecSvg(X, Y, t0, t1);
  plot += niveisSvg(PL, W - PR, Y, lo, hi);
  plot += pivotSvg(PL, W - PR, Y, lo, hi);
  plot += desenhosSvg(X, Y, t1, vel, per, H);
  const chkSim = typeof document !== "undefined" && document.getElementById ? document.getElementById("chk-sim-grafico") : null;
  if (!chkSim || chkSim.checked) plot += simGraficoSvg(sim_grafico, X, Y, t0, t1, lo, hi, PL, W - PR);
  ESCALA_C = { W, H, PL, PR, PT, PB, t0, t1, lo, hi, vel, per };
  // r62: ativo e período em marca d'água, por baixo das velas
  if (APAR.agua) s = `<text class='marca-agua' x='${((PL + W - PR) / 2).toFixed(0)}' y='${(PT + (H - PT - PB) * 0.45).toFixed(0)}' ` +
    `text-anchor='middle' dominant-baseline='middle' font-size='${Math.round(Math.min(72, Math.max(20, H / 6)))}' font-weight='600' ` +
    `fill='${COR.agua}' fill-opacity='0.13' pointer-events='none'>${esc(ATIVO.simbolo)} ${fmtPer(per)}</text>` + s;
  s += plot + `</g>`;
  const vis = tr ? vel.filter(v => interseca(v, tr, per)) : vel;
  const ult = vis[vis.length - 1] || vel[vel.length - 1];
  s += `<text x='${PL + 4}' y='${PT - 3}' fill='${COR.eixo}' font-size='11'>` +
       `<tspan class='ohlc'>${esc(ATIVO.simbolo)} ${fmtPer(per)} (Abr ${px(ult.o_micros)} Máx ${px(ult.h_micros)} ` +
       `Mín ${px(ult.l_micros)} Fch ${px(ult.c_micros)})</tspan>` +
       indLegenda() +
       `</text>`;
  // r65: etiqueta do último preço no eixo, na cor da vela, e linha pontilhada
  const uv = vel[vel.length - 1], yu = Y(uv.c_micros);
  if (yu >= PT && yu <= H - PB) {
    const cu = uv.c_micros >= uv.o_micros ? COR.alta : COR.baixa;
    s += `<line class='ult-linha' x1='${PL}' y1='${yu.toFixed(1)}' x2='${W - PR}' y2='${yu.toFixed(1)}' stroke='${cu}' stroke-dasharray='2 3' stroke-opacity='0.8'/>` +
      `<rect class='ult-preco' x='${W - PR + 1}' y='${(yu - 8).toFixed(1)}' width='${PR - 2}' height='16' fill='${cu}'/>` +
      `<text x='${W - PR + 6}' y='${(yu + 4).toFixed(1)}' fill='#fff' font-size='11'>${px(uv.c_micros)}</text>`;
  }
  box.innerHTML = `<svg viewBox='0 0 ${W} ${H}' role='img' aria-label='candles de ${per / 1000} s'>${s}</svg>`;
}

