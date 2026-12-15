// Cores de compra, venda e último preço, escolhidas pelo usuário em
// Aparência. Azul e vermelho são só o padrão. Puro: sem DOM.
const CORES_PADRAO = Object.freeze({ compra: "#4f9dff", venda: "#ff5d5d", ultimo: "#ffb347" });
const PARES_PRONTOS = {
  azul:  { compra: "#4f9dff", venda: "#ff5d5d", nome: "azul e vermelho" },
  verde: { compra: "#2ecc71", venda: "#e74c3c", nome: "verde e vermelho" },
};
const corValida = (c) => typeof c === "string" && /^#[0-9a-fA-F]{6}$/.test(c);
// campo inválido volta ao padrão; compra igual a venda não se distingue,
// então volta o par padrão
function limparCores(v) {
  const o = v && typeof v === "object" ? v : {};
  const c = {};
  for (const k of ["compra", "venda", "ultimo"]) c[k] = corValida(o[k]) ? o[k].toLowerCase() : CORES_PADRAO[k];
  if (c.compra === c.venda) { c.compra = CORES_PADRAO.compra; c.venda = CORES_PADRAO.venda; }
  return c;
}
function rgba(hex, a) {
  const n = parseInt(hex.slice(1), 16);
  return `rgba(${n >> 16},${(n >> 8) & 255},${n & 255},${a})`;
}
// barras e fundos saem da própria cor, com transparência
function derivarTons(c) {
  return {
    compraBarra: rgba(c.compra, 0.45), vendaBarra: rgba(c.venda, 0.45),
    compraFundo: rgba(c.compra, 0.14), vendaFundo: rgba(c.venda, 0.14),
    ultimoFundo: rgba(c.ultimo, 0.18),
  };
}
function varsCss(c) {
  const t = derivarTons(c);
  return {
    "--compra": c.compra, "--venda": c.venda, "--ultimo": c.ultimo,
    "--compra-barra": t.compraBarra, "--venda-barra": t.vendaBarra,
    "--compra-fundo": t.compraFundo, "--venda-fundo": t.vendaFundo,
    "--ultimo-fundo": t.ultimoFundo,
  };
}
