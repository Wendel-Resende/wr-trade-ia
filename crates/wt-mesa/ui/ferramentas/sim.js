// ---- r33: ordens SIMULADAS (proposta no DOM, aprovação na tela) ----
// Nada aqui fala com corretora: os comandos só mexem no simulador da mesa.
let sim_ultimo = null;
function simMarcasPorLinha(passo) {
  const w = (passo || 1) * ATIVO.tick_micros, out = {};
  for (const m of (sim_ultimo && sim_ultimo.marcas_dom) || []) {
    const f = Math.floor(m.preco_micros / w) * w;
    (out[f] = out[f] || []).push(m);
  }
  return out;
}
const simUsd = (m) => m === null || m === undefined ? "—" : (m / 1e6).toFixed(casasValor());
const simSinal = (m) => `<span class='${m > 0 ? "pos" : m < 0 ? "neg" : ""}'>${m > 0 ? "+" : ""}${simUsd(m)}</span>`;
function simQtd() {
  const q = Math.round(Number($("inp-sim-qtd").value) * 1e8);
  return Number.isFinite(q) && q > 0 ? q : 0;
}
function renderSim(o) {
  const bp = $("dom-bol-pos");
  // parte 1: linha fixa embaixo da boleta: posição · médio · resultado
  if (bp) bp.innerHTML = !o ? "Posição <b>—</b>" : `Posição <b>${o.posicao_sats > 0 ? "+" : ""}${agSats(o.posicao_sats)}</b>` +
    ` · Médio <b>${o.posicao_sats ? simUsd(o.preco_medio_micros) : "—"}</b>` +
    ` · Resultado ${simSinal(o.resultado_total_micros)} ${esc(o.moeda_resultado || ATIVO.cotacao)}` +
    (o.aguardando ? ` · <span class='db-aguarda'>${o.aguardando} aguardando aprovação</span>` : "");
  if (!o) { $("sim-pos").textContent = "—"; return; }
  $("sim-pos").innerHTML = `<span>posição <b>${o.posicao_sats > 0 ? "+" : ""}${agSats(o.posicao_sats)}</b> ${ATIVO.base}</span>`
    + `<span>preço médio <b>${simUsd(o.preco_medio_micros)}</b></span>`
    + `<span>aberto ${simSinal(o.resultado_aberto_micros)}</span>`
    + `<span>realizado ${simSinal(o.resultado_realizado_micros)}</span>`
    + `<span>total ${simSinal(o.resultado_total_micros)} ${o.moeda_resultado || ATIVO.cotacao}</span>`
    + (o.aguardando ? `<span style='color:var(--amber)'><b>${o.aguardando}</b> aguardando aprovação</span>` : "");
  $("sim-propostas").innerHTML = (o.propostas || []).map(p => `<tr class='${p.aguardando ? "aguarda" : ""}'>`
    + `<td class='txt'>#${p.id}${p.agente ? `<span class='ia' title='${esc("agente: " + p.agente.razao)}'>IA</span>` : ""}</td><td class='txt'>${p.lado}</td><td class='txt'>${p.tipo}</td>`
    + `<td>${agSats(p.qtd_sats)}</td><td>${p.preco_micros ? simUsd(p.preco_micros) : "mercado"}</td>`
    + `<td class='txt'>${p.estado}${p.motivo ? ": " + p.motivo : ""}</td><td class='txt'>`
    + (p.aguardando ? `<button class='primary' data-aprovar='${p.id}'>aprovar</button> <button data-recusar='${p.id}'>recusar</button>` : "")
    + `</td></tr>`).join("") || "<tr><td colspan='7' class='txt nd'>nenhuma proposta</td></tr>";
  $("sim-ordens").innerHTML = (o.ordens || []).map(r => `<tr><td class='txt'>${r.ordem}</td><td class='txt'>${r.lado}</td>`
    + `<td class='txt'>${r.tipo}</td><td>${agSats(r.qtd_sats)}</td><td>${agSats(r.executado_sats)}</td>`
    + `<td>${r.preco_micros ? simUsd(r.preco_micros) : "mercado"}</td><td>${simUsd(r.preco_medio_micros)}</td>`
    + `<td class='txt'>${r.status}</td><td class='txt'>${r.ativa ? `<button data-cancelar='${r.ordem}'>cancelar</button>` : ""}</td></tr>`).join("")
    || "<tr><td colspan='9' class='txt nd'>nenhuma ordem no simulador</td></tr>";
  $("sim-execucoes").innerHTML = (o.execucoes || []).slice(0, 30).map(f => `<tr><td class='txt'>${fmtH(f.ts_ms)}</td>`
    + `<td class='txt'>${f.ordem}</td><td class='txt'>${f.lado}</td><td>${simUsd(f.preco_micros)}</td><td>${agSats(f.qtd_sats)}</td>`
    + `<td class='txt'>${f.agrediu ? "agrediu" : "passiva"}</td></tr>`).join("")
    || "<tr><td colspan='6' class='txt nd'>nenhuma execução</td></tr>";
}

// parte 1: registrada no próprio arquivo (corpo ainda na seção da página)
registrarFerramenta({ id: "sim", nome: "Ordens simuladas", arquivo: "ferramentas/sim.js", legada: "sec-sim", montar() {}, atualizar() {} });
