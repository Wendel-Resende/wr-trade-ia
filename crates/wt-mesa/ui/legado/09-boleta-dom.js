// r65: boleta compacta embaixo do Super DOM; usa o mesmo simulador e a mesma
// aprovação da boleta completa. Nada sai da mesa.
$("dom-bol-qtd").oninput = () => { $("inp-sim-qtd").value = $("dom-bol-qtd").value; };
$("inp-sim-qtd").addEventListener("input", () => { $("dom-bol-qtd").value = $("inp-sim-qtd").value; });
function domBolPreco() {
  const t = String($("dom-bol-preco").value || "").trim();
  if (!t) return null;
  const v = Number(t.replace(",", "."));
  return Number.isFinite(v) && v > 0 ? Math.round(v * 1e6) : NaN;
}
function domBolEnviar(lado) {
  $("inp-sim-qtd").value = $("dom-bol-qtd").value;
  const p = domBolPreco();
  if (Number.isNaN(p)) { $("sim-erro").textContent = "preço inválido"; return null; }
  return p == null ? simPropor(lado, "mercado") : simPropor(lado, "limite", p);
}
$("dom-bol-compra").onclick = () => domBolEnviar("compra");
$("dom-bol-venda").onclick = () => domBolEnviar("venda");
$("dom-bol-centro").onclick = () => $("btn-dom-centralizar").click();
$("dom-bol-zerar").onclick = () => simChamar("mesa_ordem_zerar");
$("dom-bol-cancelar").onclick = () => simChamar("mesa_ordem_cancelar", { ordem: null });
$("dom-bol-inverter").onclick = () => {
  const pos = sim_ultimo ? sim_ultimo.posicao_sats || 0 : 0;
  if (!pos) { $("sim-erro").textContent = "sem posição para inverter"; return null; }
  return simChamar("mesa_ordem_propor", { pedido: { lado: pos > 0 ? "venda" : "compra", qtd_sats: Math.abs(pos) * 2, tipo: "mercado", preco_micros: null } });
};
$("dom-corpo").addEventListener("dblclick", (ev) => {
  const td = ev.target.closest ? ev.target.closest("td[data-p]") : null;
  if (td) $("dom-bol-preco").value = px(Number(td.dataset.p));
});
// r60: opções do Super DOM (ligadas depois que a página inteira carregou)
document.addEventListener("DOMContentLoaded", () => {
  domOpParaTela(); domCabecalho(); desenharDomColunas(); aplicarCentroDom();
  for (const id of ["sel-dom-centro", "inp-dom-seg"]) $(id).onchange = () => {
    domOpDaTela(); domOpParaTela(); guardarDomOp(); aplicarCentroDom(); publicarTela();
  };
  for (const id of ["sel-dom-regra", "inp-dom-lote", "inp-dom-cor", "chk-dom-dest-exec"]) {
    $(id).onchange = () => { domOpDaTela(); guardarDomOp(); if (e_ultimo) renderDom(e_ultimo.dom); publicarTela(); };
    if ($(id).tagName === "INPUT" && $(id).type !== "checkbox") $(id).oninput = $(id).onchange;
  }
  $("btn-dom-centralizar").onclick = () => aplicarCentroDom("centralizar");
  $("btn-dom-colunas").onclick = () => { $("dom-colunas").hidden = !$("dom-colunas").hidden; };
  $("dom-colunas").onchange = (ev) => {
    const k = ev.target && ev.target.dataset ? ev.target.dataset.col : null;
    if (!k) return;
    DOM_OP.colunas[k] = ev.target.checked;
    guardarDomOp(); domCabecalho(); if (e_ultimo) renderDom(e_ultimo.dom); publicarTela();
  };
  $("dom-wrap").addEventListener("wheel", (ev) => {
    if (DOM_OP.centro === "sempre" || !ev.deltaY) return;
    ev.preventDefault();
    aplicarCentroDom("rolar", ev.deltaY < 0 ? 1 : -1);
  }, { passive: false });
});
// Atalhos de teclado do simulador: só propõem (a aprovação continua no
// clique), só com o DOM na tela, ligados pela caixa e fora de campos de texto.
function atalhoSim(ev, ligado, domVisivel) {
  if (!ligado || !domVisivel || ev.ctrlKey || ev.metaKey || ev.altKey || ev.repeat) return null;
  const alvo = ev.target && ev.target.tagName;
  if (alvo === "INPUT" || alvo === "SELECT" || alvo === "TEXTAREA") return null;
  const k = (ev.key || "").toLowerCase();
  return k === "c" ? "compra" : k === "v" ? "venda" : k === "z" ? "zerar" : k === "escape" ? "cancelar" : null;
}
document.addEventListener("keydown", (ev) => {
  const chk = document.getElementById("chk-sim-atalhos");
  const acao = atalhoSim(ev, chk && chk.checked, vendoDom() || visivel("sim"));
  if (!acao) return;
  ev.preventDefault();
  if (acao === "compra" || acao === "venda") simPropor(acao, "mercado");
  else if (acao === "zerar") simChamar("mesa_ordem_zerar");
  else simChamar("mesa_ordem_cancelar", { ordem: null });
});

