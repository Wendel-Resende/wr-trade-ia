// ---- r54: telas com janelas soltas. Cada tela tem janelas que se movem
// e mudam de tamanho; cada janela tem abas, uma por painel. Posição e
// tamanho em fração da área, para acompanhar o tamanho do programa.
// Nada aqui muda o motor: só o que a tela mostra e onde.
const CATALOGO = {
  livro:    ["sec-livro", "Livro de ofertas"],
  fita:     ["sec-fita", "Fita de negócios"],
  agressao: ["sec-agressao", "Leitura de agressão"],
  alertas:  ["sec-alertas", "Alertas de fluxo"],
  candles:  ["sec-candles", "Candles"],
  cvd:      ["sec-cvd", "Saldo acumulado"],
  forca:    ["sec-forca", "Força de Agressão"],
  pivot:    ["sec-pivot", "Calculadora Pivot"],
  coloracao: ["sec-coloracao", "Regras de coloração"],
  cotacoes: ["sec-cotacoes", "Monitor de cotações"],
  agente:   ["sec-agente", "Agente de IA"],
  volliq:   ["sec-volliq", "Volume e saldo"],
  perfil:   ["sec-perfil", "Perfil de volume"],
  range:    ["sec-range", "Candles de range"],
  foot:     ["sec-foot", "Footprint"],
  dom:      ["sec-dom", "Super DOM"],
  sim:      ["sec-sim", "Boleta simulada"],
  repouso:  ["sec-repouso", "Repouso no livro"],
  velas:    ["sec-velas", "Tabela de velas"],
  volpreco: ["sec-volpreco", "Volume por preço"],
  bt:       ["sec-bt", "Backtest"],
};
// r65: no estilo da referência os ajustes de cada janela ficam atrás da
// engrenagem no título; aberta ou fechada vale só nesta execução
const PAINEL_COM_CFG = ["fita", "alertas", "candles", "cvd", "forca", "range", "foot", "repouso", "dom", "cotacoes"];
const cfg_ab = {};
const GRAFICOS = ["candles", "cvd", "forca", "volliq", "perfil", "range"];
const JAN = (x, y, w, h, ...abas) => ({ x, y, w, h, abas, ativa: abas[0] });
const TELAS_FABRICA = [
  { id: "leitura", nome: "Leitura do fluxo", jan: [
    JAN(0, 0, .2, .6, "livro"), JAN(.2, 0, .25, .6, "fita", "velas"), JAN(.45, 0, .33, .6, "agressao"),
    JAN(.78, 0, .22, .6, "alertas"), JAN(0, .6, .62, .4, "candles", "range", "foot"), JAN(.62, .6, .38, .4, "cvd", "volliq", "perfil")] },
  { id: "graficos", nome: "Gráficos", jan: [
    JAN(0, 0, .72, .64, "candles", "range"), JAN(.72, 0, .28, .64, "perfil", "volpreco"),
    JAN(0, .64, .5, .36, "cvd"), JAN(.5, .64, .5, .36, "volliq")] },
  { id: "operacao", nome: "Operação", jan: [
    JAN(0, 0, .5, .68, "candles", "foot", "range"), JAN(0, .68, .5, .32, "cvd", "volliq"),
    JAN(.5, 0, .25, .64, "dom"), JAN(.5, .64, .25, .36, "sim"),
    JAN(.75, 0, .25, .56, "fita", "velas"), JAN(.75, .56, .25, .44, "alertas", "agressao")] },
  { id: "footprint", nome: "Footprint", jan: [JAN(0, 0, .74, 1, "foot"), JAN(.74, 0, .26, 1, "fita", "agressao")] },
  { id: "repouso", nome: "Repouso e livro", jan: [JAN(0, 0, .72, 1, "repouso"), JAN(.72, 0, .28, 1, "livro", "dom")] },
  { id: "backtest", nome: "Backtest", jan: [JAN(0, 0, 1, 1, "bt")] },
];
const clonar = (x) => JSON.parse(JSON.stringify(x));
let telas = clonar(TELAS_FABRICA), tela_i = 0;
const telaAtual = () => telas[tela_i] || telas[0];
// r55: janela solta (outro monitor): a mesma página, aberta pela janela
// principal com só os painéis dela; avisa a principal do que muda
const ROTULO_SOLTA = /^solta-[a-z0-9-]{1,40}$/i;
const SOLTA = (() => {
  const s = typeof window !== "undefined" ? window.__SOLTA__ : null;
  if (!s || typeof s !== "object" || !ROTULO_SOLTA.test(String(s.label))) return null;
  const abas = Array.isArray(s.abas) ? [...new Set(s.abas.filter(p => Object.hasOwn(CATALOGO, p)))] : [];
  if (!abas.length) return null;
  return { label: String(s.label), abas, ativa: abas.includes(s.ativa) ? s.ativa : abas[0] };
})();
if (SOLTA) {
  telas = [{ id: "solta", nome: "janela solta", jan: [{ x: 0, y: 0, w: 1, h: 1, abas: SOLTA.abas, ativa: SOLTA.ativa }], max: null, soltas: [] }];
  document.body.classList.add("modo-solta");
}
const soltasDe = (t) => t ? (t.soltas || (t.soltas = [])) : [];
const naSolta = (t, p) => soltasDe(t).find(s => s.abas.includes(p));
const naTela = (t, p) => ondeEsta(t, p) >= 0 || !!naSolta(t, p);
// janelas mostradas agora (com uma maximizada, só ela)
function janelasVisiveis(t) {
  t = t || telaAtual();
  if (!t) return [];
  const m = t.max != null ? t.jan[t.max] : null;
  return m ? [m] : t.jan;
}
function visivel(p) { return janelasVisiveis().some(j => j.ativa === p); }
function ondeEsta(t, p) { return t.jan.findIndex(j => j.abas.includes(p)); }

// ---- validação: o que vier do armazenamento passa por aqui; o que não
// servir é descartado, nunca quebra a tela
const fr = (v, min) => typeof v === "number" && Number.isFinite(v) ? Math.min(Math.max(v, min), 1) : null;
function limparTelas(bruto) {
  if (!Array.isArray(bruto) || !bruto.length) return null;
  const out = [], rotulos = new Set();
  for (const t of bruto.slice(0, 12)) {
    if (!t || typeof t !== "object" || !Array.isArray(t.jan)) continue;
    const nome = String(t.nome || "").trim().slice(0, 40) || `Tela ${out.length + 1}`;
    const id = String(t.id || "").replace(/[^a-z0-9_-]/gi, "").slice(0, 40) || `t${out.length + 1}`;
    const usados = new Set(), jan = [];
    for (const j of t.jan.slice(0, 24)) {
      if (!j || typeof j !== "object" || !Array.isArray(j.abas)) continue;
      const abas = [];
      for (const p of j.abas) if (Object.hasOwn(CATALOGO, p) && !usados.has(p)) { usados.add(p); abas.push(p); }
      if (!abas.length) continue;
      const w = fr(j.w, 0.05), h = fr(j.h, 0.05), x = fr(j.x, 0), y = fr(j.y, 0);
      if (w == null || h == null || x == null || y == null) continue;
      jan.push({ x: Math.min(x, 1 - w), y: Math.min(y, 1 - h), w, h, abas,
                 ativa: abas.includes(j.ativa) ? j.ativa : abas[0] });
    }
    const max = Number.isInteger(t.max) && t.max >= 0 && t.max < jan.length ? t.max : null;
    // r55: janelas soltas (posição na tela do computador, em px)
    const soltas = [];
    for (const so of (Array.isArray(t.soltas) ? t.soltas : []).slice(0, 8)) {
      if (!so || typeof so !== "object" || !Array.isArray(so.abas)) continue;
      const label = String(so.label || "");
      if (!ROTULO_SOLTA.test(label) || rotulos.has(label)) continue;
      const abas = [];
      for (const p of so.abas) if (Object.hasOwn(CATALOGO, p) && !usados.has(p)) { usados.add(p); abas.push(p); }
      if (!abas.length) continue;
      rotulos.add(label);
      soltas.push({ label, abas, ativa: abas.includes(so.ativa) ? so.ativa : abas[0],
                    x: numEntre(so.x, -20000, 20000, 80), y: numEntre(so.y, -20000, 20000, 80),
                    w: numEntre(so.w, 240, 8000, 640), h: numEntre(so.h, 160, 8000, 480) });
    }
    out.push({ id, nome, jan, max, soltas, travada: t.travada === true });
  }
  return out.length ? out : null;
}
function numEntre(v, a, b, padrao) {
  return typeof v === "number" && Number.isFinite(v) ? Math.round(Math.min(Math.max(v, a), b)) : padrao;
}

// ---- geometria: pura (testada fora da janela)
const IMA = 10, MIN_W = 180, MIN_H = 90;
function encaixar(v, alvos) {
  let m = v, d = IMA + 1;
  for (const a of alvos) { const dd = Math.abs(a - v); if (dd < d) { d = dd; m = a; } }
  return d <= IMA ? m : v;
}
// r0 em px; modo "mover" ou direção da alça (n, s, e, w, ne, nw, se, sw);
// bordas = arestas das outras janelas, para o ímã
function calcGesto(modo, r0, dx, dy, AW, AH, bordas) {
  let { x, y, w, h } = r0;
  const bx = [0, AW, ...(bordas ? bordas.x : [])], by = [0, AH, ...(bordas ? bordas.y : [])];
  const mw = Math.min(MIN_W, AW), mh = Math.min(MIN_H, AH);
  if (modo === "mover") {
    x = Math.min(Math.max(x + dx, 0), Math.max(AW - w, 0));
    y = Math.min(Math.max(y + dy, 0), Math.max(AH - h, 0));
    const xl = encaixar(x, bx);
    x = xl !== x ? xl : encaixar(x + w, bx) - w;
    const yt = encaixar(y, by);
    y = yt !== y ? yt : encaixar(y + h, by) - h;
    return { x, y, w, h };
  }
  if (modo.includes("e")) w = Math.min(Math.max(encaixar(x + w + dx, bx) - x, mw), AW - x);
  if (modo.includes("s")) h = Math.min(Math.max(encaixar(y + h + dy, by) - y, mh), AH - y);
  if (modo.includes("w")) {
    const dir = x + w, L = Math.min(Math.max(encaixar(x + dx, bx), 0), dir - mw);
    x = L; w = dir - L;
  }
  if (modo.includes("n")) {
    const base = y + h, T = Math.min(Math.max(encaixar(y + dy, by), 0), base - mh);
    y = T; h = base - T;
  }
  return { x, y, w, h };
}
// janelas lado a lado: linhas quase iguais, a última linha estica
function organizarGrade(n) {
  if (n <= 0) return [];
  const cols = Math.ceil(Math.sqrt(n)), linhas = Math.ceil(n / cols), out = [];
  for (let i = 0; i < n; i++) {
    const l = Math.floor(i / cols), naLinha = l === linhas - 1 ? n - cols * (linhas - 1) : cols;
    const c = i - l * cols;
    out.push({ x: c / naLinha, y: l / linhas, w: 1 / naLinha, h: 1 / linhas });
  }
  return out;
}
const r4 = (v) => Math.round(v * 10000) / 10000;
// r55: menu Janela; grade, lado a lado (colunas), empilhadas (linhas), cascata
function arrumar(modo, n) {
  if (n <= 0) return [];
  if (modo === "lado") return Array.from({ length: n }, (_, i) => ({ x: r4(i / n), y: 0, w: r4(1 / n), h: 1 }));
  if (modo === "empilhar") return Array.from({ length: n }, (_, i) => ({ x: 0, y: r4(i / n), w: 1, h: r4(1 / n) }));
  if (modo === "cascata") {
    const w = .6, h = .6, passo = n > 1 ? Math.min(.05, .4 / (n - 1)) : 0;
    return Array.from({ length: n }, (_, i) => ({ x: r4(i * passo), y: r4(i * passo), w, h }));
  }
  return organizarGrade(n);
}

// ---- desenho das janelas da tela atual
const GAP = 2;
function areaTam() { const a = $("painel"); return { AW: a.clientWidth, AH: a.clientHeight }; }
function pxDe(j, AW, AH) { return { x: j.x * AW, y: j.y * AH, w: j.w * AW, h: j.h * AH }; }
function aplicarPx(el, r) {
  el.style.left = `${Math.round(r.x + GAP)}px`; el.style.top = `${Math.round(r.y + GAP)}px`;
  el.style.width = `${Math.max(Math.round(r.w - 2 * GAP), 40)}px`; el.style.height = `${Math.max(Math.round(r.h - 2 * GAP), 30)}px`;
}
function posicionar() {
  const t = telaAtual(), { AW, AH } = areaTam();
  if (!t) return;
  t.jan.forEach((j, i) => {
    const el = document.querySelector(`#painel .janela[data-j="${i}"]`);
    if (!el) return;
    if (t.max === i) { el.style.left = "0px"; el.style.top = "0px"; el.style.width = `${AW}px`; el.style.height = `${AH}px`; }
    else aplicarPx(el, pxDe(j, AW, AH));
    el.style.zIndex = String(i + 1);
    el.classList.toggle("frente", i === t.jan.length - 1);
  });
}
const ALCAS = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];
// r62: painéis que não são de um ativo (sem o selo do ativo na barra)
const PAINEL_SEM_ATIVO = ["cotacoes", "coloracao", "agente", "pivot"];
function variacaoSessao(e) {
  const r = ((e || {}).metricas || {}).resumo_sessao;
  if (!r || !r.abertura_micros || r.ultimo_micros == null) return null;
  return (r.ultimo_micros - r.abertura_micros) / r.abertura_micros * 100;
}
// r65: faixa de cotação no topo das janelas de cotação, como na referência:
// ativo, último, variação desde a abertura da sessão, máxima, mínima,
// abertura, volume, negócios e VWAP. Só o que a sessão já processou.
const PAINEL_COM_COT = ["livro", "dom", "fita", "volpreco"];
function qtdCurta(sats) {
  if (sats == null) return "—";
  const v = sats / 1e8, a = Math.abs(v);
  return a >= 1e6 ? (v / 1e6).toFixed(2) + " M" : a >= 1e3 ? (v / 1e3).toFixed(2) + " mil" : a >= 100 ? v.toFixed(1) : a >= 1 ? v.toFixed(3) : String(+v.toFixed(8));
}
function faixaCotHtml(e) {
  const est = e === undefined ? e_ultimo : e;
  const m = est && est.sessao && est.metricas, r = m && m.resumo_sessao;
  if (!r || r.ultimo_micros == null) return `<b>${esc(ATIVO.simbolo)}</b> <span class="nd">sem negócios</span>`;
  const v = variacaoSessao(est), cls = v < 0 ? "neg" : "pos";
  const it = (k, val) => `<span class="fc-i">${k} <b>${val}</b></span>`;
  return `<b>${esc(ATIVO.simbolo)}</b> <b class="${cls}">${px(r.ultimo_micros)}</b> <b class="${cls}">${v == null ? "—" : (v > 0 ? "+" : "") + v.toFixed(2).replace(".", ",") + "%"}</b> ` +
    it("Máx", px(r.maximo_micros)) + it("Mín", px(r.minimo_micros)) + it("Abe", px(r.abertura_micros)) +
    it("Vol", qtdCurta(r.volume_sats)) + it("Neg", m.n_contados == null ? "—" : String(m.n_contados)) +
    it("VWAP", m.vwap_micros ? px(m.vwap_micros) : "—");
}
function chipAtivoHtml(e) {
  const est = e === undefined ? e_ultimo : e;
  if (!est || !est.sessao) return "";
  const v = variacaoSessao(est);
  const txt = v == null ? "" : ` <span class='${v < 0 ? "neg" : "pos"}'>${(v > 0 ? "+" : "") + v.toFixed(2).replace(".", ",")}%</span>`;
  return `<b>${esc(ATIVO.simbolo)}</b>${txt}`;
}
function atualizarChipsAtivo(e) {
  const h = chipAtivoHtml(e);
  document.querySelectorAll("#painel .jan-ativo").forEach(el => { if (el.innerHTML !== h) el.innerHTML = h; });
  const f = faixaCotHtml(e);
  document.querySelectorAll("#painel .faixa-cot").forEach(el => { if (el.innerHTML !== f) el.innerHTML = f; });
}
const fmtDataHora = (ms) => { const d = new Date(ms).toISOString(); return `${d.slice(8, 10)}/${d.slice(5, 7)}/${d.slice(0, 4)} ${d.slice(11, 19)} UTC`; };
// barra de status, no rodapé: de onde vêm os dados (nunca corretora),
// hora do mercado, desktop, janelas e o modo do agente
function renderStatus(e) {
  if (!$("barra-status")) return;
  const modo = !e ? "sem sessão" : e.bloqueado || (e.motivos && e.motivos.length) ? "sessão bloqueada"
    : !e.sessao ? (e.ao_vivo ? "aguardando a leitura ao vivo" : "sem sessão")
    : e.ao_vivo ? "dados públicos da Binance ao vivo" : "replay da gravação";
  $("st-modo").textContent = `${modo} · sem conexão com corretora`;
  $("st-modo").title = (($("aviso") || {}).textContent || "").replace(/\s+/g, " ").trim();
  $("st-hora").textContent = e && e.sessao && e.relogio_ms ? fmtDataHora(e.relogio_ms) : "—";
  $("tb-ativo").textContent = e && e.sessao ? ATIVO.simbolo : "—";
  const t = telaAtual();
  $("st-desktop").textContent = `Desktop: ${t ? t.nome : "—"}`;
  const n = t ? janelasVisiveis(t).length : 0, so = t ? soltasDe(t).length : 0;
  $("st-janelas").textContent = `${n} ${n === 1 ? "janela" : "janelas"} (${so} ${so === 1 ? "solta" : "soltas"})`;
  const ag = e && e.agente, auto = !!(ag && ag.autonomo);
  const sa = $("st-agente");
  sa.textContent = `IA: ${auto ? "SOZINHA COM LIMITES (simulado)" : "aprovação na tela"}`;
  sa.classList.toggle("auto", auto);
  $("st-msg").textContent = !e || !e.sessao ? "" : e.aviso_ao_vivo ? e.aviso_ao_vivo
    : e.progresso && e.progresso.terminou && !e.ao_vivo ? "fim da gravação" : e.pausado ? "pausado" : "";
}
function aplicarAparencia(redesenhar) {
  COR = corDe(APAR);
  const b = document.body;
  b.classList.toggle("tema-classico", APAR.tema === "classico");
  b.classList.toggle("tema-wr", APAR.tema === "wr");
  // cores escolhidas pelo usuário: todas as ferramentas leem estas variáveis
  const vars = varsCss(APAR.cores);
  for (const k in vars) document.documentElement.style.setProperty(k, vars[k]);
  const f = $("fita"); if (f) f.classList.toggle("linha-inteira", APAR.fitaLinha);
  const set = (id, v) => { const el = $(id); if (el) { if (el.type === "checkbox") el.checked = v; else el.value = v; } };
  set("sel-tema", APAR.tema); set("sel-abas", APAR.abas);
  set("cor-compra", APAR.cores.compra); set("cor-venda", APAR.cores.venda); set("cor-ultimo", APAR.cores.ultimo);
  set("chk-fita-linha", APAR.fitaLinha); set("chk-agua", APAR.agua);
  if (redesenhar) { desenharTela(); renderVisiveis(); pedirRedesenho(); }
}
function mudarAparencia(campo, valor) {
  APAR = limparAparencia(Object.assign({}, APAR, { [campo]: valor }));
  guardarJson("wt-mesa.aparencia", APAR);
  aplicarAparencia(true);
}
document.addEventListener("DOMContentLoaded", () => {
  aplicarAparencia(false);
  for (const [id, campo] of [["sel-tema", "tema"], ["sel-abas", "abas"]])
    $(id).addEventListener("change", (ev) => mudarAparencia(campo, ev.target.value));
  for (const [id, campo] of [["chk-fita-linha", "fitaLinha"], ["chk-agua", "agua"]])
    $(id).addEventListener("change", (ev) => mudarAparencia(campo, ev.target.checked));
  for (const k of ["compra", "venda", "ultimo"])
    $("cor-" + k).addEventListener("change", (ev) => mudarAparencia("cores", Object.assign({}, APAR.cores, { [k]: ev.target.value })));
  for (const b of document.querySelectorAll("#mn-aparencia [data-par]"))
    b.addEventListener("click", () => mudarAparencia("cores", Object.assign({}, PARES_PRONTOS[b.dataset.par], { ultimo: APAR.cores.ultimo })));
  $("btn-cores-padrao").addEventListener("click", () => mudarAparencia("cores", Object.assign({}, CORES_PADRAO)));
  renderStatus(e_ultimo);
});
// janela solta e principal usam o mesmo armazenamento: a troca vale nas duas
window.addEventListener("storage", (ev) => {
  if (ev.key !== "wt-mesa.aparencia") return;
  try { APAR = limparAparencia(JSON.parse(ev.newValue || "null")); } catch (err) { APAR = aparenciaPadrao(); }
  aplicarAparencia(true);
});
function desenharTela() {
  const area = $("painel"), est = $("estacionamento"), t = telaAtual();
  // devolve os painéis ao estacionamento antes de refazer as molduras
  for (const p in CATALOGO) { const sec = $(CATALOGO[p][0]); if (sec && sec.parentNode !== est) est.appendChild(sec); }
  area.querySelectorAll(".janela").forEach(el => el.remove());
  if (t) {
    janelasVisiveis(t).forEach(j => {
      const i = t.jan.indexOf(j);
      const el = document.createElement("div");
      el.className = "janela"; el.dataset.j = String(i); el.dataset.ativa = j.ativa;
      const abas = j.abas.map(p => `<button class="jan-aba${p === j.ativa ? " ativa" : ""}" draggable="true" data-p="${p}" role="tab" title="${esc(CATALOGO[p][1])}: arraste para outra janela ou para um espaço da tela">${esc(CATALOGO[p][1])}<span class="x" data-x="${p}" title="tirar este painel da tela">×</span></button>`).join("");
      // r62: no estilo da referência a barra mostra o nome e o ativo; as
      // abas de visão ficam embaixo (com uma só aba, não aparece faixa)
      const embaixo = APAR.abas === "embaixo";
      const chip = PAINEL_SEM_ATIVO.includes(j.ativa) ? "" : `<span class="jan-ativo" title="ativo da sessão e variação desde o primeiro negócio da sessão">${chipAtivoHtml()}</span>`;
      const mais = `<button data-a="mais" class="jan-mais" title="pôr outro painel nesta janela, como aba">+</button>`;
      const cabeca = embaixo
        ? `<span class="jan-tit" data-p="${j.ativa}">${esc(CATALOGO[j.ativa][1])}</span>${chip}${mais}<span class="jan-esp"></span>`
        : `<div class="jan-abas">${abas}</div>${chip}${mais}`;
      const rodape = embaixo && j.abas.length > 1 ? `<div class="jan-rodape" role="tablist"><div class="jan-abas">${abas}</div></div>` : "";
      el.innerHTML = `<div class="jan-barra" title="arraste para mover; duplo clique maximiza">${cabeca}` +
        (PAINEL_COM_CFG.includes(j.ativa) ? `<button data-a="cfg" class="cfg-bt${cfg_ab[j.ativa] ? " on" : ""}" title="propriedades desta janela: filtros e ajustes">⚙</button>` : "") +
        (SOLTA ? `<button data-a="prender" title="prender de volta na janela principal">⇲</button></div>` :
        `<button data-a="soltar" title="soltar em janela própria, para levar a outro monitor">⇱</button>` +
        `<button data-a="max" title="${t.max === i ? "voltar ao tamanho" : "maximizar"}">${t.max === i ? "❐" : "□"}</button>` +
        `<button data-a="fechar" title="fechar a janela (os painéis dela saem desta tela; dá para reabrir no menu Janela)">×</button></div>` +
        rodape + ALCAS.map(d => `<div class="alca" data-dir="${d}"></div>`).join(""));
      const sec = $(CATALOGO[j.ativa][0]);
      sec.classList.add("jan-corpo");
      sec.classList.toggle("cfg-aberta", !!cfg_ab[j.ativa]);
      sec.classList.toggle("graf", GRAFICOS.includes(j.ativa));
      el.insertBefore(sec, el.children[1]);
      if (PAINEL_COM_COT.includes(j.ativa)) {
        const fx = document.createElement("div");
        fx.className = "faixa-cot"; fx.innerHTML = faixaCotHtml();
        el.insertBefore(fx, sec);
      }
      area.appendChild(el);
    });
  }
  area.classList.toggle("travado", !!(t && t.travada));
  area.classList.toggle("destacar", !!prefs_janela.destacar);
  posicionar();
  desenharAbas();
  listarPaineis();
  esconderTooltip();
  sincronizarSoltas(false);
  avisarSolta();
}
// redesenha o que ficou visível (sem esperar o próximo estado)
function renderVisiveis() {
  if (!e_ultimo) return;
  if (vendoGraficos()) { renderGraficos(e_ultimo); atualizaZoomChip(); }
  if (visivel("foot")) renderFoot(e_ultimo);
  if (visivel("repouso")) renderRepouso(e_ultimo);
  if (vendoDom()) renderDom(e_ultimo.dom);
  if (vendoDom() || visivel("sim")) renderSim(sim_ultimo);
  if (visivel("foot") || visivel("repouso")) atualizar();
}
function mudouTela() { desenharTela(); renderVisiveis(); }

// ---- ações
function irTela(i) {
  if (!(i >= 0 && i < telas.length)) return;
  tela_i = i; mudouTela();
}
function mostrarPainel(p) {
  if (!Object.hasOwn(CATALOGO, p)) return;
  let ti = naTela(telaAtual(), p) ? tela_i : telas.findIndex(t => naTela(t, p));
  if (ti < 0) { abrirPainel(p); return; }
  tela_i = ti;
  const so = naSolta(telaAtual(), p);
  if (so) {
    if (so.ativa !== p) { so.ativa = p; avisarConfig(so); }
    mudouTela();
    if (window.__TAURI__) invoke("mesa_solta_frente", { label: so.label }).catch(() => {});
    return;
  }
  const t = telaAtual(), j = t.jan[ondeEsta(t, p)];
  j.ativa = p;
  if (t.max != null && t.jan[t.max] !== j) t.max = null;
  mudouTela();
}
function frente(i) {
  const t = telaAtual();
  if (i === t.jan.length - 1) return i;
  const [j] = t.jan.splice(i, 1);
  t.jan.push(j);
  if (t.max != null) t.max = t.jan.indexOf(j);
  document.querySelectorAll("#painel .janela").forEach(el => {
    const k = Number(el.dataset.j);
    el.dataset.j = String(k === i ? t.jan.length - 1 : k > i ? k - 1 : k);
  });
  posicionar();
  return t.jan.length - 1;
}
// tira o painel de onde estiver nesta tela; janela vazia some
function tirarPainel(t, p) {
  const so = naSolta(t, p);
  if (so) {
    so.abas = so.abas.filter(x => x !== p);
    if (so.ativa === p) so.ativa = so.abas[0];
    if (so.abas.length) avisarConfig(so);
    else t.soltas = soltasDe(t).filter(x => x !== so);
  }
  const i = ondeEsta(t, p);
  if (i < 0) return;
  const j = t.jan[i];
  j.abas = j.abas.filter(x => x !== p);
  if (j.ativa === p) j.ativa = j.abas[0];
  if (!j.abas.length) {
    t.jan.splice(i, 1);
    if (t.max === i) t.max = null; else if (t.max != null && t.max > i) t.max--;
  }
}
// painel novo numa janela própria, em cascata
function abrirPainel(p, geo) {
  const t = telaAtual();
  tirarPainel(t, p);
  const k = t.jan.length % 6;
  t.jan.push(Object.assign({ x: .18 + k * .03, y: .08 + k * .04, w: .45, h: .55, abas: [p], ativa: p }, geo || {}));
  t.max = null;
  mudouTela();
}
function porNaJanela(i, p) {
  const t = telaAtual(), alvo = t.jan[i];
  if (!alvo || alvo.abas.includes(p)) { if (alvo) { alvo.ativa = p; mudouTela(); } return; }
  tirarPainel(t, p);
  const k = t.jan.indexOf(alvo);
  alvo.abas.push(p); alvo.ativa = p;
  if (t.max != null && t.max !== k) t.max = null;
  mudouTela();
}
function organizar(modo) {
  const t = telaAtual();
  if (t.travada) return;
  arrumar(typeof modo === "string" ? modo : "grade", t.jan.length).forEach((g, i) => Object.assign(t.jan[i], g));
  t.max = null;
  mudouTela();
}

// ---- r55: janelas soltas, fechadas há pouco e menu Janela
let prefs_janela = Object.assign({ destacar: true }, lerJson("wt-mesa.janela", {}));
let fechadas = []; // janelas fechadas nesta sessão do programa (as 10 últimas)
function ajustarMax(t, i) { if (t.max === i) t.max = null; else if (t.max != null && t.max > i) t.max--; }
function fecharJanelas(idx) {
  const t = telaAtual();
  if (t.travada) return;
  for (const i of [...idx].sort((a, b) => b - a)) {
    const j = t.jan[i];
    if (!j) continue;
    fechadas.unshift(clonar(j));
    t.jan.splice(i, 1);
    ajustarMax(t, i);
  }
  fechadas = fechadas.slice(0, 10);
  mudouTela();
}
function reabrir(k) {
  const f = fechadas[k], t = telaAtual();
  if (!f) return;
  fechadas.splice(k, 1);
  for (const p of f.abas) tirarPainel(t, p);
  t.jan.push(f); t.max = null;
  mudouTela();
}
const novoRotulo = () => `solta-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
function soltarJanela(i) {
  const t = telaAtual(), j = t.jan[i];
  if (!j || t.travada || SOLTA || !window.__TAURI__ || soltasDe(t).length >= 8) return;
  const el = document.querySelector(`#painel .janela[data-j="${i}"]`);
  const r = el ? el.getBoundingClientRect() : { left: 100, top: 100, width: 640, height: 480 };
  // posição na tela do computador: canto da janela principal + moldura
  const bx = (window.screenX || 0) + Math.max(0, (window.outerWidth - window.innerWidth) / 2);
  const by = (window.screenY || 0) + Math.max(0, window.outerHeight - window.innerHeight);
  soltasDe(t).push({ label: novoRotulo(), abas: j.abas.slice(), ativa: j.ativa,
    x: Math.round(bx + r.left + 40), y: Math.round(by + r.top + 40),
    w: Math.max(240, Math.round(r.width)), h: Math.max(160, Math.round(r.height)) });
  t.jan.splice(i, 1);
  ajustarMax(t, i);
  mudouTela();
}
// devolve os painéis de uma solta da tela atual a uma janela presa
function prenderSolta(label) {
  const t = telaAtual(), k = soltasDe(t).findIndex(x => x.label === label);
  if (k < 0) return; // fechada pela própria tela (troca de tela, layout): nada a fazer
  const [so] = t.soltas.splice(k, 1);
  const abas = so.abas.filter(p => ondeEsta(t, p) < 0);
  if (abas.length) {
    const c = t.jan.length % 6;
    t.jan.push({ x: .18 + c * .03, y: .08 + c * .04, w: .45, h: .55, abas, ativa: abas.includes(so.ativa) ? so.ativa : abas[0] });
    t.max = null;
  }
  mudouTela();
}
// a solta mudou de abas (aba fechada, painel novo pelo +): o painel novo
// sai de onde estava nesta tela; sem abas, a solta some
function soltaMudou(d) {
  if (!d || typeof d !== "object") return;
  const label = String(d.label || ""), t = telas.find(x => soltasDe(x).some(so => so.label === label));
  if (!t) return;
  const so = t.soltas.find(x => x.label === label);
  const abas = [...new Set((Array.isArray(d.abas) ? d.abas : []).filter(p => Object.hasOwn(CATALOGO, p)))];
  for (const p of abas) {
    if (so.abas.includes(p)) continue;
    const i = ondeEsta(t, p);
    if (i >= 0) {
      const j = t.jan[i];
      j.abas = j.abas.filter(x => x !== p);
      if (j.ativa === p) j.ativa = j.abas[0];
      if (!j.abas.length) { t.jan.splice(i, 1); ajustarMax(t, i); }
    }
    for (const o of t.soltas) if (o !== so && o.abas.includes(p)) {
      o.abas = o.abas.filter(x => x !== p);
      if (o.ativa === p) o.ativa = o.abas[0];
      if (o.abas.length) avisarConfig(o);
    }
  }
  so.abas = abas;
  so.ativa = abas.includes(d.ativa) ? d.ativa : abas[0];
  t.soltas = t.soltas.filter(x => x.abas.length);
  if (t === telaAtual()) mudouTela();
}
function emitir(nome, dados) {
  const ev = window.__TAURI__ && window.__TAURI__.event;
  if (ev && ev.emit) ev.emit(nome, dados).catch(() => {});
}
function avisarConfig(so) { if (!SOLTA) emitir("solta-config", { label: so.label, abas: so.abas, ativa: so.ativa }); }
let solta_avisada = "";
function avisarSolta() {
  if (!SOLTA) return;
  const j = telaAtual().jan[0], d = { label: SOLTA.label, abas: j ? j.abas : [], ativa: j ? j.ativa : null };
  const k = JSON.stringify(d);
  if (k === solta_avisada) return;
  solta_avisada = k;
  emitir("solta-mudou", d);
}
function prenderEsta() { if (SOLTA) emitir("solta-prender", { label: SOLTA.label }); }
// a principal diz quais soltas devem existir (as da tela atual)
let soltas_enviadas = null;
function sincronizarSoltas(reposicionar) {
  if (SOLTA || !window.__TAURI__) return;
  const t = telaAtual();
  const lista = soltasDe(t).map(so => ({ label: so.label, titulo: so.abas.map(p => CATALOGO[p][1]).join(" · "),
    abas: so.abas, ativa: so.ativa, x: so.x, y: so.y, w: so.w, h: so.h }));
  const chave = lista.map(x => x.label).join(",");
  if (chave === soltas_enviadas && !reposicionar) return;
  soltas_enviadas = chave;
  invoke("mesa_soltas", { lista, reposicionar: !!reposicionar }).catch(() => { soltas_enviadas = null; });
}
// posição e tamanho das soltas vêm do sistema, para o layout guardar
function guardarGeoSoltas(geos) {
  const t = telaAtual();
  for (const g of Array.isArray(geos) ? geos : []) {
    const so = soltasDe(t).find(x => x.label === g.label);
    if (!so) continue;
    so.x = numEntre(g.x, -20000, 20000, so.x); so.y = numEntre(g.y, -20000, 20000, so.y);
    so.w = numEntre(g.w, 240, 8000, so.w); so.h = numEntre(g.h, 160, 8000, so.h);
  }
}
if (window.__TAURI__ && !SOLTA) {
  setInterval(() => {
    if (soltasDe(telaAtual()).length) invoke("mesa_soltas_geo").then(guardarGeoSoltas).catch(() => {});
  }, 1000);
}
const ev_tauri = window.__TAURI__ && window.__TAURI__.event;
if (ev_tauri && ev_tauri.listen) {
  if (SOLTA) {
    ev_tauri.listen("solta-config", (e) => {
      const d = e && e.payload;
      if (!d || d.label !== SOLTA.label) return;
      const abas = [...new Set((Array.isArray(d.abas) ? d.abas : []).filter(p => Object.hasOwn(CATALOGO, p)))];
      if (!abas.length) return;
      const j = telaAtual().jan[0];
      j.abas = abas; j.ativa = abas.includes(d.ativa) ? d.ativa : abas[0];
      solta_avisada = JSON.stringify({ label: SOLTA.label, abas: j.abas, ativa: j.ativa });
      mudouTela();
    });
  } else {
    ev_tauri.listen("solta-fechada", (e) => prenderSolta(String(e && e.payload)));
    ev_tauri.listen("solta-prender", (e) => prenderSolta(String(e && e.payload && e.payload.label)));
    ev_tauri.listen("solta-mudou", (e) => soltaMudou(e && e.payload));
  }
}
// ---- menu Janela
function listarMenuJanela() {
  const t = telaAtual();
  $("chk-travar").checked = !!t.travada;
  $("chk-destacar").checked = !!prefs_janela.destacar;
  const so = soltasDe(t);
  $("lista-soltas").innerHTML = so.length ? `<div class="mn-tit">soltas desta tela</div>` + so.map(x =>
    `<div class="mn-linha"><span>${esc(x.abas.map(p => CATALOGO[p][1]).join(" · "))}</span>` +
    `<button data-frente="${esc(x.label)}" title="traz a janela para a frente">mostrar</button>` +
    `<button data-prender="${esc(x.label)}" title="volta para a janela principal">prender</button></div>`).join("") : "";
  $("lista-fechadas").innerHTML = fechadas.length ? fechadas.map((f, k) =>
    `<div class="mn-linha"><button data-reabrir="${k}">reabrir</button> ${esc(f.abas.map(p => CATALOGO[p][1]).join(" · "))}</div>`).join("")
    : `<div class="mn-vazio">nenhuma janela fechada desde que a mesa abriu</div>`;
}
$("menu-janela").addEventListener("click", (ev) => {
  const b = ev.target.closest("button");
  if (!b) return;
  if (b.dataset.reabrir != null) reabrir(Number(b.dataset.reabrir));
  else if (b.dataset.prender) prenderSolta(b.dataset.prender);
  else if (b.dataset.frente && window.__TAURI__) invoke("mesa_solta_frente", { label: b.dataset.frente }).catch(() => {});
  listarMenuJanela();
});
$("btn-lado").onclick = () => organizar("lado");
$("btn-empilhar").onclick = () => organizar("empilhar");
$("btn-cascata").onclick = () => organizar("cascata");
$("btn-soltar-frente").onclick = () => { const t = telaAtual(); if (t.jan.length) soltarJanela(t.jan.length - 1); };
$("btn-fechar-outras").onclick = () => { const n = telaAtual().jan.length; fecharJanelas(Array.from({ length: Math.max(0, n - 1) }, (_, i) => i)); };
$("btn-fechar-todas").onclick = () => fecharJanelas(telaAtual().jan.map((_, i) => i));
$("chk-travar").onchange = () => { telaAtual().travada = $("chk-travar").checked; mudouTela(); };
$("chk-destacar").onchange = () => {
  prefs_janela.destacar = $("chk-destacar").checked;
  guardarJson("wt-mesa.janela", prefs_janela);
  $("painel").classList.toggle("destacar", prefs_janela.destacar);
};
$("btn-tela-duplicar").onclick = () => {
  const t = clonar(telaAtual());
  t.id = `t${Date.now() % 1e8}`; t.nome = `${t.nome} (cópia)`.slice(0, 40);
  for (const so of soltasDe(t)) so.label = novoRotulo();
  telas.splice(tela_i + 1, 0, t);
  irTela(tela_i + 1);
};
// um menu aberto por vez; clique fora fecha
document.querySelectorAll("#menus > details").forEach(d => d.addEventListener("toggle", () => {
  if (!d.open) return;
  document.querySelectorAll("#menus > details[open]").forEach(o => { if (o !== d) o.open = false; });
  if (d.id === "mn-janela") listarMenuJanela();
}));
document.addEventListener("pointerdown", (ev) => {
  if (ev.target.closest && !ev.target.closest("#menus")) document.querySelectorAll("#menus > details[open]").forEach(d => { d.open = false; });
}, true);

// ---- abas das telas (barra de cima)
function desenharAbas() {
  $("abas").innerHTML = telas.map((t, i) =>
    `<button class="aba${i === tela_i ? " ativa" : ""}" data-t="${i}" role="tab" title="${i < 9 ? `tecla ${i + 1}; ` : ""}duplo clique para renomear">` +
    `${i < 9 ? `<span class="n">${i + 1}</span>` : ""}${esc(t.nome)}${t.travada ? " 🔒" : ""}` +
    (telas.length > 1 ? `<span class="fechar" data-fechar="${i}" title="apagar esta tela">×</span>` : "") + `</button>`).join("");
}
$("abas").onclick = (ev) => {
  const f = ev.target.closest("[data-fechar]");
  if (f) {
    const i = Number(f.dataset.fechar);
    // sem janela de diálogo: o segundo clique no mesmo × confirma
    if (f.dataset.conf !== "1") {
      f.dataset.conf = "1"; f.textContent = " apagar?"; f.style.color = "var(--red)";
      setTimeout(() => { if (f.isConnected) desenharAbas(); }, 3000);
      return;
    }
    if (telas.length > 1) {
      telas.splice(i, 1);
      if (tela_i >= telas.length || tela_i > i) tela_i = Math.max(0, tela_i - 1);
      mudouTela();
    }
    return;
  }
  const b = ev.target.closest(".aba");
  if (b && Number(b.dataset.t) !== tela_i) irTela(Number(b.dataset.t));
};
$("abas").ondblclick = (ev) => {
  const b = ev.target.closest(".aba");
  if (!b) return;
  const i = Number(b.dataset.t), inp = document.createElement("input");
  inp.type = "text"; inp.maxLength = 40; inp.value = telas[i].nome;
  b.replaceChildren(inp); inp.focus(); inp.select();
  const fim = (ok) => { if (ok && inp.value.trim()) telas[i].nome = inp.value.trim().slice(0, 40); desenharAbas(); };
  inp.onkeydown = (e) => { if (e.key === "Enter") fim(true); if (e.key === "Escape") fim(false); e.stopPropagation(); };
  inp.onblur = () => fim(true);
};
$("btn-tela-nova").onclick = () => {
  telas.push({ id: `t${Date.now() % 1e8}`, nome: `Tela ${telas.length + 1}`, jan: [], max: null });
  irTela(telas.length - 1);
  $("det-paineis").open = true;
};
$("btn-organizar").onclick = () => organizar("grade");
$("btn-telas-fabrica").onclick = () => {
  const b = $("btn-telas-fabrica");
  if (b.dataset.conf !== "1") {
    b.dataset.conf = "1"; b.textContent = "clique de novo para confirmar";
    setTimeout(() => { b.dataset.conf = ""; b.textContent = "telas de fábrica"; }, 4000);
    return;
  }
  b.dataset.conf = ""; b.textContent = "telas de fábrica";
  telas = clonar(TELAS_FABRICA); tela_i = 0; mudouTela();
};
// ---- menu "painéis desta tela": marcar põe numa janela nova, desmarcar tira
function listarPaineis() {
  const t = telaAtual();
  $("lista-paineis").innerHTML = Object.entries(CATALOGO).map(([p, [, nome]]) =>
    `<label><input type="checkbox" data-painel="${p}"${t && naTela(t, p) ? " checked" : ""}> ${esc(nome)}${t && naSolta(t, p) ? " <span class='dica'>(solta)</span>" : ""}</label>`).join("") +
    `<div class="ag-nota">Arraste a janela pela barra e mude o tamanho pelas bordas. Arraste uma aba para outra janela para juntar, ou para um espaço vazio para separar. Duplo clique na barra maximiza; ⇱ solta a janela para levar a outro monitor.</div>`;
}
$("lista-paineis").onchange = (ev) => {
  const c = ev.target.closest("input[data-painel]");
  if (!c) return;
  if (c.checked) abrirPainel(c.dataset.painel);
  else { tirarPainel(telaAtual(), c.dataset.painel); mudouTela(); }
};
// r57: Ferramentas › abrir na tela usa mostrarPainel (em "ações"): traz
// para a frente onde estiver, até numa janela solta, senão abre
document.querySelectorAll("[data-mostrar]").forEach(b => b.addEventListener("click", () => {
  mostrarPainel(b.dataset.mostrar);
  const m = b.closest("details.mn"); if (m) m.open = false;
}));
// ---- menu "+" da janela: escolhe o painel que entra como aba
let menu_janela = null;
function abrirMenuAba(i, botao) {
  const t = telaAtual(), m = $("menu-aba"), r = botao.getBoundingClientRect();
  menu_janela = i;
  m.innerHTML = `<div class="dica">pôr nesta janela:</div>` + Object.entries(CATALOGO)
    .filter(([p]) => !t.jan[i].abas.includes(p))
    .map(([p, [, nome]]) => `<button data-painel="${p}">${esc(nome)}${naTela(t, p) ? " <span class='dica'>(muda de janela)</span>" : ""}</button>`).join("");
  m.style.display = "block";
  m.style.left = `${Math.max(4, Math.min(r.left, innerWidth - m.offsetWidth - 4))}px`;
  m.style.top = `${Math.min(r.bottom + 2, innerHeight - m.offsetHeight - 4)}px`;
}
function fecharMenuAba() { $("menu-aba").style.display = "none"; menu_janela = null; }
$("menu-aba").onclick = (ev) => {
  const b = ev.target.closest("button[data-painel]");
  if (b && menu_janela != null) porNaJanela(menu_janela, b.dataset.painel);
  fecharMenuAba();
};
document.addEventListener("pointerdown", (ev) => {
  if (menu_janela != null && !ev.target.closest("#menu-aba") && !ev.target.closest('[data-a="mais"]')) fecharMenuAba();
}, true);

// ---- cliques, arrasto e tamanho, tudo pela área (as molduras são refeitas)
const idxJanela = (el) => Number(el.closest(".janela").dataset.j);
$("painel").addEventListener("click", (ev) => {
  const t = telaAtual();
  const x = ev.target.closest(".jan-aba .x");
  if (x) { ev.stopPropagation(); if (!t.travada) { tirarPainel(t, x.dataset.x); mudouTela(); } return; }
  const aba = ev.target.closest(".jan-aba");
  if (aba) {
    const j = t.jan[idxJanela(aba)];
    if (j && j.ativa !== aba.dataset.p) { j.ativa = aba.dataset.p; mudouTela(); }
    return;
  }
  const b = ev.target.closest(".jan-barra button[data-a]");
  if (!b) return;
  const i = idxJanela(b);
  if (b.dataset.a === "mais") { menu_janela === i ? fecharMenuAba() : abrirMenuAba(i, b); return; }
  if (b.dataset.a === "cfg") {
    const p = t.jan[i] && t.jan[i].ativa;
    if (p) { cfg_ab[p] = !cfg_ab[p]; $(CATALOGO[p][0]).classList.toggle("cfg-aberta", cfg_ab[p]); b.classList.toggle("on", cfg_ab[p]); renderVisiveis(); }
    return;
  }
  if (b.dataset.a === "max") { t.max = t.max === i ? null : i; mudouTela(); return; }
  if (b.dataset.a === "soltar") { soltarJanela(i); return; }
  if (b.dataset.a === "prender") { prenderEsta(); return; }
  if (b.dataset.a === "fechar") fecharJanelas([i]);
});
$("painel").addEventListener("dblclick", (ev) => {
  const barra = ev.target.closest(".jan-barra");
  if (!barra || ev.target.closest("button")) return;
  const t = telaAtual(), i = idxJanela(barra);
  t.max = t.max === i ? null : i; mudouTela();
});
function bordasOutras(i, AW, AH) {
  const b = { x: [], y: [] }, t = telaAtual();
  t.jan.forEach((j, k) => {
    if (k === i) return;
    const r = pxDe(j, AW, AH);
    b.x.push(r.x, r.x + r.w); b.y.push(r.y, r.y + r.h);
  });
  return b;
}
$("painel").addEventListener("pointerdown", (ev) => {
  const el = ev.target.closest(".janela");
  if (!el || ev.button !== 0) return;
  let i = frente(Number(el.dataset.j));
  const t = telaAtual();
  const alca = ev.target.closest(".alca");
  const barra = ev.target.closest(".jan-barra");
  if (t.max != null || t.travada) return; // maximizada ou travada: nada se move
  if (!alca && !(barra && !ev.target.closest("button"))) return;
  ev.preventDefault();
  const modo = alca ? alca.dataset.dir : "mover";
  const { AW, AH } = areaTam();
  const r0 = pxDe(t.jan[i], AW, AH), bordas = bordasOutras(i, AW, AH);
  const x0 = ev.clientX, y0 = ev.clientY;
  let r = r0;
  el.classList.add("movendo");
  el.setPointerCapture(ev.pointerId);
  const mover = (e) => { r = calcGesto(modo, r0, e.clientX - x0, e.clientY - y0, AW, AH, bordas); aplicarPx(el, r); };
  const soltar = () => {
    el.removeEventListener("pointermove", mover); el.removeEventListener("pointerup", soltar); el.removeEventListener("pointercancel", soltar);
    el.classList.remove("movendo");
    Object.assign(t.jan[i], { x: r4(r.x / AW), y: r4(r.y / AH), w: r4(r.w / AW), h: r4(r.h / AH) });
    posicionar();
  };
  el.addEventListener("pointermove", mover); el.addEventListener("pointerup", soltar); el.addEventListener("pointercancel", soltar);
});
// arrastar uma aba: para a barra de outra janela junta; para um espaço
// da tela abre janela própria ali
let aba_arrastada = null;
$("painel").addEventListener("dragstart", (ev) => {
  const aba = ev.target.closest && ev.target.closest(".jan-aba");
  if (!aba) return;
  if (telaAtual().travada) { ev.preventDefault(); return; }
  aba_arrastada = aba.dataset.p;
  ev.dataTransfer.setData("text/plain", aba.dataset.p);
  ev.dataTransfer.effectAllowed = "move";
});
$("painel").addEventListener("dragover", (ev) => {
  if (!aba_arrastada) return;
  ev.preventDefault();
  const barra = ev.target.closest(".jan-barra, .jan-rodape");
  document.querySelectorAll(".jan-barra.alvo, .jan-rodape.alvo").forEach(b => { if (b !== barra) b.classList.remove("alvo"); });
  if (barra) barra.classList.add("alvo");
  $("painel").classList.toggle("solta", !barra);
});
$("painel").addEventListener("dragleave", (ev) => { if (ev.target === $("painel")) $("painel").classList.remove("solta"); });
$("painel").addEventListener("drop", (ev) => {
  if (!aba_arrastada) return;
  ev.preventDefault();
  const p = aba_arrastada, barra = ev.target.closest(".jan-barra, .jan-rodape");
  aba_arrastada = null;
  $("painel").classList.remove("solta");
  if (barra) { porNaJanela(idxJanela(barra), p); return; }
  const a = $("painel").getBoundingClientRect(), { AW, AH } = areaTam();
  const w = .4, h = .5;
  const x = Math.min(Math.max((ev.clientX - a.left) / AW - w / 2, 0), 1 - w);
  const y = Math.min(Math.max((ev.clientY - a.top) / AH - .02, 0), 1 - h);
  abrirPainel(p, { x: r4(x), y: r4(y), w, h });
});
$("painel").addEventListener("dragend", () => {
  aba_arrastada = null;
  $("painel").classList.remove("solta");
  document.querySelectorAll(".jan-barra.alvo, .jan-rodape.alvo").forEach(b => b.classList.remove("alvo"));
});
// tamanho da área mudou (janela do programa, barra que quebrou linha):
// reposiciona; gráfico que mudou de tamanho é redesenhado no tamanho novo
let redesenho_pendente = false;
function pedirRedesenho() {
  if (redesenho_pendente) return;
  redesenho_pendente = true;
  requestAnimationFrame(() => {
    redesenho_pendente = false;
    if (e_ultimo && vendoGraficos()) renderGraficos(e_ultimo);
  });
}
if (typeof ResizeObserver === "function") {
  new ResizeObserver(() => posicionar()).observe($("painel"));
  const ro = new ResizeObserver(pedirRedesenho);
  for (const id of ["ch-candles", "ch-cvd", "ch-forca", "ch-volliq", "ch-perfil", "ch-range"]) ro.observe($(id));
} else {
  window.addEventListener("resize", () => { posicionar(); pedirRedesenho(); });
}
// títulos longos ficam numa linha; o texto inteiro aparece ao parar o mouse
document.addEventListener("mouseover", (ev) => {
  const h = ev.target.closest && ev.target.closest(".jan-corpo > h2");
  if (h) h.title = h.textContent.trim();
});
// tamanho real da caixa do gráfico em px (o desenho usa a escala 1:1, texto
// legível em qualquer tamanho); painel escondido usa o tamanho padrão
const DIM = {};
function dimGrafico(box, Wp, Hp) {
  const w = Math.round(box.clientWidth || 0), h = Math.round(box.clientHeight || 0);
  const d = w >= 160 && h >= 80 ? [w, h] : [Wp, Hp];
  DIM[box.id] = d[0];
  return d;
}
