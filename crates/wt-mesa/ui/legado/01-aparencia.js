// r62: aparência. O CSS pinta tabelas e molduras; os gráficos (SVG) usam
// estas cores. Compra = alta, venda = baixa; desconhecido em cinza.
// Parte 1: tema "wr" é o padrão; as cores de compra, venda e último preço
// são escolhidas pelo usuário (nucleo/cores.js), não pelo tema.
const PALETAS = {
  wr:         { grade: "#262c33", eixo: "#8d97a3", agua: "#ffffff", nome: "WR (padrão)" },
  referencia: { grade: "#444444", eixo: "#a6a6a6", agua: "#ffffff", nome: "escuro" },
  classico:   { grade: "#1d2733", eixo: "#7a8699", agua: "#d7e0ea", nome: "clássico" },
};
const aparenciaPadrao = () => ({ versao: 2, tema: "wr", cores: Object.assign({}, CORES_PADRAO), abas: "embaixo", fitaLinha: true, agua: true });
function limparAparencia(v) {
  const o = v && typeof v === "object" ? v : {}, p = aparenciaPadrao();
  // formato antigo: cores era o nome de um par pronto
  const cores = typeof o.cores === "string" && Object.hasOwn(PARES_PRONTOS, o.cores)
    ? limparCores(Object.assign({}, PARES_PRONTOS[o.cores], { ultimo: CORES_PADRAO.ultimo }))
    : limparCores(o.cores);
  return {
    versao: 2,
    tema: Object.hasOwn(PALETAS, o.tema) ? o.tema : p.tema,
    cores,
    abas: ["embaixo", "emcima"].includes(o.abas) ? o.abas : p.abas,
    fitaLinha: typeof o.fitaLinha === "boolean" ? o.fitaLinha : p.fitaLinha,
    agua: typeof o.agua === "boolean" ? o.agua : p.agua,
  };
}
function corDe(a) {
  const p = PALETAS[a.tema], c = a.cores;
  return { grade: p.grade, eixo: p.eixo, agua: p.agua, ultimo: c.ultimo,
           compra: c.compra, venda: c.venda, alta: c.compra, baixa: c.venda, desc: "#8a8a8a",
           pos: a.tema === "classico" ? "#2ecc71" : "#3cc463", neg: a.tema === "classico" ? "#e74c3c" : "#e5484d" };
}
// primeira abertura com o visual novo: a aparência antiga vai para o backup
// e vale o tema WR; só as cores do par que o usuário tinha escolhido ficam
let APAR = (() => {
  let bruto = null, v = null;
  try { bruto = localStorage.getItem("wt-mesa.aparencia"); v = JSON.parse(bruto || "null"); }
  catch (e) { v = null; }
  if (!v || typeof v !== "object") return aparenciaPadrao();
  if (v.versao === 2) return limparAparencia(v);
  try { localStorage.setItem("wt-mesa.aparencia.v1-backup", bruto); } catch (e) { /* sem armazenamento */ }
  const a = aparenciaPadrao();
  a.cores = limparAparencia({ cores: v.cores }).cores;
  guardarJson("wt-mesa.aparencia", a);
  return a;
})();
let COR = corDe(APAR);
