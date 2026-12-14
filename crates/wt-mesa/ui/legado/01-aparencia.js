// r62: aparência. O CSS pinta tabelas e molduras; os gráficos (SVG) usam
// estas cores. Compra = alta, venda = baixa; desconhecido em cinza.
const PALETAS = {
  referencia: { grade: "#444444", eixo: "#a6a6a6", agua: "#ffffff", ultimo: "#ff8c00", nome: "escuro (padrão)" },
  classico:   { grade: "#1d2733", eixo: "#7a8699", agua: "#d7e0ea", ultimo: "#d29922", nome: "clássico" },
};
const CORES_AGR = {
  azul:  { compra: "#3d8ff0", venda: "#e5484d", nome: "azul e vermelho" },
  verde: { compra: "#2ecc71", venda: "#e74c3c", nome: "verde e vermelho" },
};
const aparenciaPadrao = () => ({ tema: "referencia", cores: "azul", abas: "embaixo", fitaLinha: true, agua: true });
function limparAparencia(v) {
  const o = v && typeof v === "object" ? v : {}, p = aparenciaPadrao();
  return {
    tema: Object.hasOwn(PALETAS, o.tema) ? o.tema : p.tema,
    cores: Object.hasOwn(CORES_AGR, o.cores) ? o.cores : p.cores,
    abas: ["embaixo", "emcima"].includes(o.abas) ? o.abas : p.abas,
    fitaLinha: typeof o.fitaLinha === "boolean" ? o.fitaLinha : p.fitaLinha,
    agua: typeof o.agua === "boolean" ? o.agua : p.agua,
  };
}
function corDe(a) {
  const p = PALETAS[a.tema], c = CORES_AGR[a.cores];
  return { grade: p.grade, eixo: p.eixo, agua: p.agua, ultimo: p.ultimo,
           compra: c.compra, venda: c.venda, alta: c.compra, baixa: c.venda, desc: "#8a8a8a",
           pos: a.tema === "classico" ? "#2ecc71" : "#3cc463", neg: a.tema === "classico" ? "#e74c3c" : "#e5484d" };
}
let APAR = (() => {
  try { return limparAparencia(JSON.parse(localStorage.getItem("wt-mesa.aparencia") || "null")); }
  catch (e) { return aparenciaPadrao(); }
})();
let COR = corDe(APAR);
