// ---- r61: agente de IA no simulador (modo e limites só na tela) ----
let ag_limites_txt = "";
const minHora = (m) => `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
const horaMin = (t) => { const x = /^(\d{1,2}):(\d{2})$/.exec(t || ""); return x ? Number(x[1]) * 60 + Number(x[2]) : null; };
function agPreencherLimites(l, forcar) {
  const txt = JSON.stringify(l || {});
  if (!l || (!forcar && txt === ag_limites_txt)) return;
  const ids = ["inp-ag-ordem", "inp-ag-pos", "inp-ag-perda", "inp-ag-n", "inp-ag-per", "inp-ag-ini", "inp-ag-fim", "inp-ag-ativos"];
  if (!forcar && ids.includes(document.activeElement && document.activeElement.id)) return;
  ag_limites_txt = txt;
  $("inp-ag-ordem").value = String(l.max_ordem_sats / 1e8);
  $("inp-ag-pos").value = String(l.max_posicao_sats / 1e8);
  $("inp-ag-perda").value = String(l.max_perda_dia_micros / 1e6);
  $("inp-ag-n").value = String(l.max_ordens);
  $("inp-ag-per").value = String(l.periodo_s);
  $("inp-ag-ini").value = minHora(l.inicio_min);
  $("inp-ag-fim").value = minHora(l.fim_min);
  $("inp-ag-ativos").value = (l.ativos || []).join(", ");
}
function agLimitesDaTela() {
  const n = (id, k) => { const v = Number($(id).value); return Number.isFinite(v) ? Math.round(v * k) : NaN; };
  return {
    max_ordem_sats: n("inp-ag-ordem", 1e8), max_posicao_sats: n("inp-ag-pos", 1e8),
    max_perda_dia_micros: n("inp-ag-perda", 1e6), max_ordens: n("inp-ag-n", 1), periodo_s: n("inp-ag-per", 1),
    inicio_min: horaMin($("inp-ag-ini").value), fim_min: horaMin($("inp-ag-fim").value),
    ativos: $("inp-ag-ativos").value.split(/[\s,;]+/).filter(Boolean),
  };
}
function renderAgente(a, sim) {
  if (!a) { $("ag-estado").textContent = "—"; return; }
  const auto = a.autonomo === true;
  $("rad-ag-auto").checked = auto;
  $("rad-ag-aprov").checked = !auto;
  const l = a.limites || {};
  const moeda = (sim && sim.moeda_resultado) || ATIVO.cotacao;
  $("ag-moeda").textContent = moeda;
  const est = $("ag-estado");
  est.classList.toggle("auto", auto);
  est.textContent = (auto ? "SOZINHO COM LIMITES (simulado)" : "aprovação na tela")
    + ` · perda do dia ${(a.perda_dia_micros / 1e6).toFixed(2)} de ${(l.max_perda_dia_micros / 1e6).toFixed(2)} ${moeda}`
    + ` · ${a.ordens_no_periodo} de ${l.max_ordens} ordens em ${l.periodo_s} s`
    + (!auto && a.desligado_motivo ? ` · desligou: ${a.desligado_motivo}` : "");
  agPreencherLimites(l, false);
  $("ag-registro").innerHTML = (a.registro || []).map(r => `<tr class='${r.aceito ? "" : "ag-recusado"}'>`
    + `<td class='txt'>${r.instante_ms != null ? fmtH(r.instante_ms) : "—"}</td>`
    + `<td class='txt'>${esc(r.pedido || "—")}</td><td class='txt'>${esc(r.acao || "")}</td><td class='txt'>${esc(r.lado || "")}</td>`
    + `<td>${r.qtd_sats != null ? agSats(r.qtd_sats) : ""}</td><td>${r.preco_micros != null ? px(r.preco_micros) : (r.tipo === "mercado" ? "mercado" : "")}</td>`
    + `<td class='txt'>${esc(r.decisao)}${r.estado_proposta ? ` (${esc(r.estado_proposta)})` : ""}${r.ordem ? ` · ${esc(r.ordem)}` : ""}</td>`
    + `<td class='txt' title='${esc(JSON.stringify(r.dados))}'>${esc(r.razao)}</td></tr>`).join("")
    || "<tr><td colspan='8' class='txt nd'>nenhum pedido do agente nesta sessão</td></tr>";
}
async function agChamar(cmd, args) {
  $("ag-erro").textContent = "";
  try {
    const r = await invoke(cmd, args);
    if (r && r.agente) renderAgente(r.agente, r.ordens_sim);
    if (r && r.ordens_sim) { sim_ultimo = r.ordens_sim; renderSim(sim_ultimo); }
    return r;
  } catch (err) { $("ag-erro").textContent = String(err); return null; }
}
async function agMudarModo(auto) {
  if (auto && !window.confirm("Ligar o agente sozinho com limites? Ele vai mandar ordens ao SIMULADOR sem pedir aprovação, dentro dos limites desta tela. Nada sai da mesa.")) {
    $("rad-ag-aprov").checked = true;
    return null;
  }
  const r = await agChamar("mesa_agente_modo", { autonomo: auto });
  if (!r) { $("rad-ag-aprov").checked = true; $("rad-ag-auto").checked = false; }
  return r;
}
document.addEventListener("DOMContentLoaded", () => {
  $("rad-ag-auto").onchange = () => { if ($("rad-ag-auto").checked) agMudarModo(true); };
  $("rad-ag-aprov").onchange = () => { if ($("rad-ag-aprov").checked) agMudarModo(false); };
  $("btn-ag-parar").onclick = () => agChamar("mesa_agente_parar", {});
  $("btn-ag-limites").onclick = async () => {
    const r = await agChamar("mesa_agente_limites", { limites: agLimitesDaTela() });
    if (r && r.agente) agPreencherLimites(r.agente.limites, true);
  };
});

async function simChamar(cmd, args) {
  $("sim-erro").textContent = "";
  try {
    const r = await invoke(cmd, args);
    if (r && r.ordens_sim) { sim_ultimo = r.ordens_sim; renderSim(sim_ultimo); }
    return r;
  } catch (err) { $("sim-erro").textContent = String(err); return null; }
}
function simPropor(lado, tipo, preco) {
  const q = simQtd();
  if (!q) { $("sim-erro").textContent = "quantidade inválida"; return null; }
  return simChamar("mesa_ordem_propor", { pedido: { lado, qtd_sats: q, tipo, preco_micros: preco ?? null } });
}
$("dom-corpo").onclick = (ev) => {
  if (!$("chk-sim-dom").checked) return;
  const td = ev.target.closest ? ev.target.closest("td") : null;
  if (!td || !td.dataset || !td.dataset.p) return;
  const lado = td.classList.contains("bid") ? "compra" : td.classList.contains("ask") ? "venda" : null;
  if (!lado) return;
  simPropor(lado, $("sel-sim-tipo").value, Number(td.dataset.p));
};
$("sim-painel").onclick = (ev) => {
  const b = ev.target;
  if (!b || !b.dataset) return;
  if (b.dataset.aprovar) simChamar("mesa_ordem_aprovar", { id: Number(b.dataset.aprovar) });
  else if (b.dataset.recusar) simChamar("mesa_ordem_recusar", { id: Number(b.dataset.recusar) });
  else if (b.dataset.cancelar) simChamar("mesa_ordem_cancelar", { ordem: b.dataset.cancelar });
};
$("btn-sim-compra").onclick = (ev) => { ev.stopPropagation(); simPropor("compra", "mercado"); };
$("btn-sim-venda").onclick = (ev) => { ev.stopPropagation(); simPropor("venda", "mercado"); };
$("btn-sim-zerar").onclick = (ev) => { ev.stopPropagation(); simChamar("mesa_ordem_zerar"); };
$("btn-sim-cancelar").onclick = (ev) => { ev.stopPropagation(); simChamar("mesa_ordem_cancelar", { ordem: null }); };
$("btn-sim-limites").onclick = (ev) => {
  ev.stopPropagation();
  const s = (id) => Math.round(Number($(id).value) * 1e8);
  simChamar("mesa_ordem_limites", { limites: { max_ordem_sats: s("inp-sim-lim-ordem"), max_posicao_sats: s("inp-sim-lim-pos") } });
};
$("chk-sim-dom").onchange = () => { if (e_ultimo) renderDom(e_ultimo.dom); };

// parte 1: registrada no próprio arquivo (corpo ainda na seção da página)
registrarFerramenta({ id: "agente", nome: "Agente de IA", arquivo: "ferramentas/agente.js", legada: "sec-agente", semAtivo: true, montar() {}, atualizar() {} });
