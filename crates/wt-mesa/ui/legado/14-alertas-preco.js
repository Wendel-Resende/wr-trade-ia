// ---- r57: alertas de preço. Cada nível marcado no gráfico é um alerta:
// quando o último preço passa por ele, entra na lista (e toca, se o som
// estiver ligado). Aviso da tela, não é sinal.
let ALERTAS_PRECO = [];
let alerta_preco_on = lerJson("wt-mesa.alerta-preco", true) !== false;
function registrarAlertasPreco(cruz, antes, agora, ms) {
  if (!cruz.length || !alerta_preco_on) return;
  for (const n of cruz) ALERTAS_PRECO.unshift({ ms, preco_micros: n, sentido: agora > antes ? "subindo" : "descendo" });
  ALERTAS_PRECO = ALERTAS_PRECO.slice(0, 50);
  desenharAlertasPreco();
  if (som_on) bip();
  publicarTela();
}
function desenharAlertasPreco() {
  const el = $("alertas-preco");
  if (!el || !ALERTAS_PRECO.length) return;
  el.innerHTML = ALERTAS_PRECO.slice(0, 15).map(a =>
    `<li class="${a.sentido === "subindo" ? "compra" : "venda"}">${fmtH(a.ms)} <b>${a.sentido === "subindo" ? "▲" : "▼"}</b> preço passou por ${px(a.preco_micros)} ${a.sentido}</li>`).join("");
}
$("chk-alerta-preco").checked = alerta_preco_on;
$("chk-alerta-preco").onchange = (ev) => { alerta_preco_on = ev.target.checked; guardarJson("wt-mesa.alerta-preco", alerta_preco_on); };
$("chk-forca-saldo").onchange = () => pedirRedesenho();
lerPivot();

