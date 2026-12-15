// Desktops do usuário (parte 1): cada desktop é uma tela com janelas,
// guardada com um nome e com os próprios ajustes. Toda mudança é guardada
// sozinha; mexer num desktop de fábrica cria uma cópia do usuário com o
// mesmo nome. Puro: sem DOM. A validação das janelas (limparTelas, que
// conhece o catálogo) entra como parâmetro.
const DJ = (x, y, w, h, ...abas) => ({ x, y, w, h, abas, ativa: abas[0] });
const copiar = (x) => JSON.parse(JSON.stringify(x));
// geometria de fábrica antes da parte 1: só para reconhecer telas que o
// usuário nunca mexeu e trocá-las pelas novas na migração
const TELAS_FABRICA_V1 = [
  { id: "leitura", nome: "Leitura do fluxo", jan: [
    DJ(0, 0, .2, .6, "livro"), DJ(.2, 0, .25, .6, "fita", "velas"), DJ(.45, 0, .33, .6, "agressao"),
    DJ(.78, 0, .22, .6, "alertas"), DJ(0, .6, .62, .4, "candles", "range", "foot"), DJ(.62, .6, .38, .4, "cvd", "volliq", "perfil")] },
  { id: "graficos", nome: "Gráficos", jan: [
    DJ(0, 0, .72, .64, "candles", "range"), DJ(.72, 0, .28, .64, "perfil", "volpreco"),
    DJ(0, .64, .5, .36, "cvd"), DJ(.5, .64, .5, .36, "volliq")] },
  { id: "operacao", nome: "Operação", jan: [
    DJ(0, 0, .5, .68, "candles", "foot", "range"), DJ(0, .68, .5, .32, "cvd", "volliq"),
    DJ(.5, 0, .25, .64, "dom"), DJ(.5, .64, .25, .36, "sim"),
    DJ(.75, 0, .25, .56, "fita", "velas"), DJ(.75, .56, .25, .44, "alertas", "agressao")] },
  { id: "footprint", nome: "Footprint", jan: [DJ(0, 0, .74, 1, "foot"), DJ(.74, 0, .26, 1, "fita", "agressao")] },
  { id: "repouso", nome: "Repouso e livro", jan: [DJ(0, 0, .72, 1, "repouso"), DJ(.72, 0, .28, 1, "livro", "dom")] },
  { id: "backtest", nome: "Backtest", jan: [DJ(0, 0, 1, 1, "bt")] },
];
const desktopFab = (t, ajustes) => ({ id: t.id, nome: t.nome, fabrica: true, jan: copiar(t.jan), max: null, soltas: [], travada: false, ajustes: ajustes || {} });
const DESKTOPS_FABRICA = Object.freeze([
  desktopFab({ id: "operacao", nome: "Day Trade", jan: [
    DJ(0, 0, .22, .5, "livro"), DJ(.22, 0, .2, 1, "dom"), DJ(.42, 0, .2, .5, "cotacoes"), DJ(.62, 0, .38, .5, "candles"),
    DJ(.42, .5, .2, .5, "fita"), DJ(.62, .5, .19, .5, "volpreco"), DJ(.81, .5, .19, .5, "alertas")] }),
  ...TELAS_FABRICA_V1.filter(t => t.id !== "operacao").map(t => desktopFab(t)),
].map(d => Object.freeze(d)));
const IDS_FABRICA = DESKTOPS_FABRICA.map(d => d.id);
const estadoFabrica = () => ({ versao: 2, desktops: DESKTOPS_FABRICA.map(copiar), ativo: IDS_FABRICA[0] });

function nomeUnico(nomes, nome) {
  if (!nomes.includes(nome)) return nome;
  for (let i = 2; ; i++) if (!nomes.includes(`${nome} (${i})`)) return `${nome} (${i})`;
}
function idUnico(ids, base) {
  const b = String(base || "d").replace(/[^a-z0-9_-]/gi, "").slice(0, 32) || "d";
  if (!ids.includes(b)) return b;
  for (let i = 2; ; i++) if (!ids.includes(`${b}-${i}`)) return `${b}-${i}`;
}
// ajustes de cada desktop: período, marcas, mapa de calor, agrupamento do
// DOM e indicadores; só o que é válido fica (o resto não muda nada)
function limparAjustes(a) {
  const o = a && typeof a === "object" ? a : {}, ok = {};
  if ([1000, 5000, 15000, 60000, 300000].includes(o.periodo)) ok.periodo = o.periodo;
  if (typeof o.marcas === "boolean") ok.marcas = o.marcas;
  if (typeof o.calor === "boolean") ok.calor = o.calor;
  if ([1, 10, 100, 1000].includes(o.dom_passo)) ok.dom_passo = o.dom_passo;
  if (Array.isArray(o.ind)) ok.ind = copiar(o.ind);
  // parte 2: o "saldo acumulado embaixo" virou o indicador TR - Saldo
  // Acumulado de Agressão, escolhido na janela de indicadores
  if (o.saldo === true && !(ok.ind || []).some(x => x && x.tipo === "saldoacum"))
    ok.ind = (ok.ind || []).concat([{ tipo: "saldoacum", cor: "#d7e0ea" }]);
  const g = limparGrafico(o.grafico);
  if (g) ok.grafico = g;
  return ok;
}
// parte 2: estilo (candle, barras, linha) × periodicidade (tempo, Renko NR,
// Range); inválido = null (o gráfico fica em candle no período de tempo)
function limparGrafico(g) {
  if (!g || typeof g !== "object" || !["candle", "barras", "linha"].includes(g.estilo)) return null;
  const p = g.periodo || {};
  const inteiro = (v, a, b) => Number.isInteger(v) && v >= a && v <= b;
  if (p.tipo === "tempo") return { estilo: g.estilo, periodo: { tipo: "tempo" } };
  if (p.tipo === "renko" && inteiro(p.n, 1, 100000)) return { estilo: g.estilo, periodo: { tipo: "renko", n: Math.max(2, p.n) } };
  if (p.tipo === "range" && inteiro(p.passos, 1, 100000)) return { estilo: g.estilo, periodo: { tipo: "range", passos: p.passos } };
  return null;
}
const mesmaGeometria = (a, b) => JSON.stringify(a) === JSON.stringify(b);
// janelas iguais às de fábrica, com tolerância de arredondamento
function janelasDeFabrica(a, b) {
  if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;
  return a.every((j, k) => { const f = b[k];
    return JSON.stringify(j.abas) === JSON.stringify(f.abas) && j.ativa === f.ativa &&
      ["x", "y", "w", "h"].every(q => Math.abs(j[q] - f[q]) < 1e-6); });
}
const telaIntacta = (t, v1) => !!v1 && t.nome === v1.nome && t.travada !== true && !Number.isInteger(t.max) &&
  !(t.soltas || []).length && janelasDeFabrica(t.jan, v1.jan);
const desdeTela = (t, extra) => Object.assign({ id: t.id, nome: t.nome, jan: copiar(t.jan),
  max: Number.isInteger(t.max) ? t.max : null, soltas: copiar(t.soltas || []), travada: t.travada === true }, extra);

// telas guardadas antes da parte 1 (wt-mesa.layout-ultimo) viram desktops
function migrarV1(ultimo, limparTelasFn) {
  const u = ultimo && typeof ultimo === "object" ? ultimo : {};
  const telas = (limparTelasFn ? limparTelasFn(u.telas) : u.telas);
  if (!Array.isArray(telas) || !telas.length) return estadoFabrica();
  const ajustes = limparAjustes(u);
  const out = [], mexidas = new Set();
  for (const t of telas) {
    const v1 = TELAS_FABRICA_V1.find(f => f.id === t.id);
    if (telaIntacta(t, v1)) {
      out.push(Object.assign(copiar(DESKTOPS_FABRICA.find(d => d.id === t.id)), { ajustes: copiar(ajustes) }));
      continue;
    }
    if (IDS_FABRICA.includes(t.id)) mexidas.add(t.id);
    const ids = out.map(d => d.id).concat(IDS_FABRICA);
    const id = IDS_FABRICA.includes(t.id) || out.some(d => d.id === t.id) ? idUnico(ids, `${t.id}-meu`) : idUnico(ids, t.id);
    out.push(desdeTela(t, { id, fabrica: false, ajustes: copiar(ajustes) }));
  }
  // de fábrica que faltam entram no fim, menos os que o usuário já tem
  // mexidos (mesmo nome, viraria aba repetida); o Day Trade é novo e entra
  for (const f of DESKTOPS_FABRICA)
    if (!out.some(d => d.id === f.id) && (f.id === "operacao" || !mexidas.has(f.id))) out.push(copiar(f));
  const i = Number.isInteger(u.tela) && u.tela >= 0 && u.tela < telas.length ? u.tela : 0;
  // quem estava na Operação abre no Day Trade, que a substitui
  return { versao: 2, desktops: out, ativo: telas[i].id === "operacao" ? "operacao" : out[i].id };
}
// telas de um layout antigo com nome entram como desktops novos
function importarLayout(estado, layoutV1, limparTelasFn) {
  const e = copiar(estado);
  const telas = limparTelasFn ? limparTelasFn(layoutV1 && layoutV1.telas) : (layoutV1 && layoutV1.telas);
  for (const t of Array.isArray(telas) ? telas : []) {
    const id = idUnico(e.desktops.map(d => d.id), t.id);
    const nome = nomeUnico(e.desktops.map(d => d.nome), t.nome);
    e.desktops.push(desdeTela(t, { id, nome, fabrica: false, ajustes: limparAjustes(layoutV1) }));
  }
  return e;
}
// toda mudança passa por aqui; desktop de fábrica vira cópia do usuário
// (mesmo nome, no mesmo lugar da lista) e a cópia passa a ser o ativo
function editar(estado, id, mudanca) {
  const e = copiar(estado);
  const i = e.desktops.findIndex(d => d.id === id);
  if (i < 0) return e;
  let d = e.desktops[i];
  if (d.fabrica) {
    d = Object.assign(copiar(d), { fabrica: false, id: idUnico(e.desktops.map(x => x.id), `${d.id}-meu`) });
    e.desktops[i] = d;
  }
  mudanca(d);
  e.ativo = d.id;
  return e;
}
// os seis de fábrica voltam no começo; as cópias do usuário continuam
function voltarFabrica(estado) {
  const fab = estadoFabrica();
  for (const d of (estado && estado.desktops) || []) {
    if (d.fabrica) continue;
    const c = copiar(d);
    c.id = idUnico(fab.desktops.map(x => x.id), c.id);
    c.nome = nomeUnico(fab.desktops.map(x => x.nome), c.nome);
    fab.desktops.push(c);
  }
  return fab;
}
// o que vier do armazenamento passa por aqui; inválido volta à fábrica
function limparEstado(v, limparTelasFn) {
  if (!v || typeof v !== "object" || v.versao !== 2 || !Array.isArray(v.desktops)) return estadoFabrica();
  const out = [];
  for (const d of v.desktops.slice(0, 40)) {
    if (!d || typeof d !== "object") continue;
    const t = limparTelasFn ? (limparTelasFn([d]) || [])[0] : (Array.isArray(d.jan) ? d : null);
    if (!t || out.some(x => x.id === t.id)) continue;
    out.push(desdeTela(t, { fabrica: d.fabrica === true && IDS_FABRICA.includes(t.id), ajustes: limparAjustes(d.ajustes) }));
  }
  if (!out.length) return estadoFabrica();
  return { versao: 2, desktops: out, ativo: out.some(d => d.id === v.ativo) ? v.ativo : out[0].id };
}
// ---- ligação com a tela: a mesa trabalha com "telas" (janelas de cada
// desktop) e um índice; os desktops guardados guardam também os ajustes
const geomDe = (t) => ({ nome: t.nome, jan: t.jan, max: Number.isInteger(t.max) ? t.max : null,
  soltas: t.soltas || [], travada: t.travada === true });
function paraTelas(estado) {
  const telas = estado.desktops.map(d => Object.assign({ id: d.id }, copiar(geomDe(d))));
  const i = Math.max(0, estado.desktops.findIndex(d => d.id === estado.ativo));
  return { telas, i };
}
// grava os ajustes em vigor ao abrir um desktop: abrir não é mexer, então
// não cria cópia do de fábrica
function fixarAjustes(estado, id, ajustes) {
  const e = copiar(estado), d = e.desktops.find(x => x.id === id);
  if (d) d.ajustes = limparAjustes(ajustes);
  return e;
}
// compara as telas abertas com os desktops guardados: tela nova entra,
// apagada sai, mudada é guardada (de fábrica vira cópia, com id novo em
// renomeados); os ajustes em vigor valem só para o desktop aberto (i)
function sincronizar(estado, telas, i, ajustesAtuais) {
  const ids = estado.desktops.map(d => d.id).concat(telas.map(t => t.id));
  const desktops = [], renomeados = {};
  telas.forEach((t, k) => {
    const d = estado.desktops.find(x => x.id === t.id);
    const aj = k === i ? limparAjustes(ajustesAtuais) : (d ? copiar(d.ajustes) : {});
    const g = copiar(geomDe(t));
    if (!d) { desktops.push(Object.assign({ id: t.id }, g, { fabrica: false, ajustes: aj })); return; }
    if (mesmaGeometria(geomDe(d), g) && mesmaGeometria(d.ajustes, aj)) { desktops.push(copiar(d)); return; }
    let id = d.id;
    if (d.fabrica) { id = idUnico(ids, `${d.id}-meu`); ids.push(id); renomeados[d.id] = id; }
    desktops.push(Object.assign({ id }, g, { fabrica: false, ajustes: aj }));
  });
  const atv = telas[i] ? (renomeados[telas[i].id] || telas[i].id) : (desktops[0] && desktops[0].id);
  return { estado: { versao: 2, desktops, ativo: atv }, renomeados };
}
