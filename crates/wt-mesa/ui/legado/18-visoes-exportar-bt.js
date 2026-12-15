// r54: as visões antigas viraram telas; setVisao só leva à tela certa
// (linha de comando --visao, layouts guardados antes das telas)
const TELA_DA_VISAO = { graficos: "graficos", operacao: "operacao", footprint: "footprint", repouso: "repouso", bt: "backtest" };
const PAINEL_DA_VISAO = { tabelas: "velas", graficos: "candles", operacao: "dom", footprint: "foot", dom: "dom", repouso: "repouso", bt: "bt" };
function setVisao(v) {
  const alvo = TELA_DA_VISAO[v];
  let i = telas.findIndex(t => t.id === alvo);
  if (i < 0) i = telas.findIndex(t => t.id.startsWith(`${alvo}-meu`));
  if (i >= 0) { irTela(i); return; }
  if (PAINEL_DA_VISAO[v]) mostrarPainel(PAINEL_DA_VISAO[v]);
}
function desenharPeriodos() {
  const sp = $("sel-periodo"), box = $("graf-periodos");
  if (!sp || !box) return;
  const tempo = typeof GRAF === "undefined" || GRAF.periodo.tipo === "tempo";
  const h = [...sp.options].map(o => `<button data-per="${o.value}"${tempo && o.value === sp.value ? " class='on'" : ""}>${esc(o.textContent)}</button>`).join("");
  if (box.innerHTML !== h) box.innerHTML = h;
}
$("graf-periodos").onclick = (ev) => {
  const b = ev.target.closest && ev.target.closest("button[data-per]");
  if (!b || b.dataset.per === $("sel-periodo").value) return;
  $("sel-periodo").value = b.dataset.per; desenharPeriodos();
  $("sel-periodo").onchange();
};
$("sel-periodo").onchange = async () => {
  // trocar período limpa seleção/detalhe (a célula selecionada pode não
  // existir no novo agregado); VWAP, totais, relógio, pausa e posição ficam
  const p = Number($("sel-periodo").value);
  try { await invoke("mesa_set_periodo", { periodo: p }); } catch (e) { /* inválido: estado não muda */ }
  foot_sel = null;
  $("foot-det").textContent =
    "clique numa célula para ver o detalhe exato (sats) da vela × preço";
  await atualizar();
};
$("sel-dom-passo").onchange = async () => {
  try { await invoke("mesa_set_dom_passo", { passo: Number($("sel-dom-passo").value) }); } catch (e) { /* inválido */ }
  await atualizar();
};
$("btn-marcas").onclick = () => {
  marcas_on = !marcas_on;
  $("btn-marcas").classList.toggle("primary", marcas_on);
  if (e_ultimo && vendoGraficos()) renderGraficos(e_ultimo);
};
$("btn-calor").onclick = async () => {
  calor_on = !calor_on;
  $("btn-calor").classList.toggle("primary", calor_on);
  try { await invoke("mesa_set_calor", { ligado: calor_on }); } catch (e) { /* sem efeito */ }
  await atualizar();
};
// r49: exportar em CSV o que já foi processado (nada adiante na fita)
async function exportarCsv() {
  const el = $("exportar-nota");
  el.style.display = "";
  el.textContent = "exportando…";
  let r;
  try { r = await invoke("mesa_exportar"); }
  catch (err) { el.textContent = "não exportou: " + err; return null; }
  el.textContent = `${r.negocios} negócios, ${r.velas} velas de ${r.periodo_ms / 1000} s e ` +
    `${r.niveis_preco} preços até ${r.ate_utc} UTC em ${r.pasta}`;
  el.title = r.arquivos.join(", ");
  return r;
}
$("btn-exportar").onclick = exportarCsv;
// r28: backtest de estratégia de fluxo na gravação carregada
let bt_res = null;
function usdt(micros) {
  if (micros == null) return "—";
  const c = casasValor();
  return (micros / 1e6).toLocaleString("pt-BR", { minimumFractionDigits: c, maximumFractionDigits: c });
}
function btcTxt(sats) {
  return (sats / 1e8).toLocaleString("pt-BR", { minimumFractionDigits: 4, maximumFractionDigits: 8 });
}
function btParams() {
  const n = (id) => Number($(id).value);
  return {
    estrategia: $("bt-estrategia").value,
    quantidade_sats: Math.round(n("bt-qtd") * 1e8),
    janela_s: Math.round(n("bt-janela")),
    limiar_sats: Math.round(n("bt-limiar") * 1e8),
    so_grande: $("bt-grande").checked,
    so_parede: $("bt-parede").checked,
    alvo_ticks: Math.max(1, Math.round(n("bt-alvo") * 1e6 / ATIVO.tick_micros)),
    stop_ticks: Math.max(1, Math.round(n("bt-stop") * 1e6 / ATIVO.tick_micros)),
    tempo_max_s: Math.round(n("bt-tempo")),
    pausa_s: Math.round(n("bt-pausa")),
    latencia_ms: Math.round(n("bt-lat")),
    taxa_bps: Math.round(n("bt-taxa")),
    alvo_min_custo_pct: $("bt-piso-custo").checked ? 200 : 0,
    stop_min_custo_pct: $("bt-piso-custo").checked ? 100 : 0,
    sem_entrada_no_fim: $("bt-fim").checked,
  };
}
function btCampos() {
  const e = $("bt-estrategia").value;
  document.querySelectorAll(".bt-saldo").forEach(x => x.style.display = e === "seguir_saldo" ? "" : "none");
  document.querySelectorAll(".bt-marca").forEach(x => x.style.display = e === "seguir_saldo" ? "none" : "");
  document.querySelectorAll(".bt-abs").forEach(x => x.style.display = e === "absorcao_reversao" ? "" : "none");
}
$("bt-estrategia").onchange = btCampos;
btCampos();
function curvaSvg(c) {
  if (!c || c.length < 2) return "";
  const W = 1000, H = 160, PL = 74, PR = 12, PT = 10, PB = 22;
  const t0 = c[0][0], t1 = c[c.length - 1][0] || t0 + 1;
  let lo = Infinity, hi = -Infinity;
  for (const [, e] of c) { lo = Math.min(lo, e); hi = Math.max(hi, e); }
  if (hi === lo) { hi += 1e6; lo -= 1e6; }
  const base = c[0][1];
  const X = (t) => PL + (t - t0) / Math.max(1, t1 - t0) * (W - PL - PR);
  const Y = (e) => PT + (hi - e) / (hi - lo) * (H - PT - PB);
  const pts = c.map(([t, e]) => `${X(t).toFixed(1)},${Y(e).toFixed(1)}`).join(" ");
  const cor = c[c.length - 1][1] >= base ? COR.pos : COR.neg; // resultado: ganho ou perda
  let s = `<line x1='${PL}' y1='${Y(base).toFixed(1)}' x2='${W - PR}' y2='${Y(base).toFixed(1)}' stroke='${COR.eixo}' stroke-dasharray='3 3'/>`;
  s += `<text x='${PL - 6}' y='${(Y(hi) + 10).toFixed(1)}' fill='${COR.eixo}' font-size='11' text-anchor='end'>${usdt(hi - base)}</text>`;
  s += `<text x='${PL - 6}' y='${(Y(lo)).toFixed(1)}' fill='${COR.eixo}' font-size='11' text-anchor='end'>${usdt(lo - base)}</text>`;
  s += `<text x='${PL}' y='${H - 6}' fill='${COR.eixo}' font-size='11'>${fmtH(t0)}</text>`;
  s += `<text x='${W - PR}' y='${H - 6}' fill='${COR.eixo}' font-size='11' text-anchor='end'>${fmtH(t1)}</text>`;
  s += `<polyline points='${pts}' fill='none' stroke='${cor}' stroke-width='1.6'/>`;
  return `<svg viewBox='0 0 ${W} ${H}' role='img' aria-label='resultado acumulado do backtest em ${ATIVO.cotacao}'>${s}</svg>`;
}
function renderBacktest(r) {
  const out = $("bt-saida"), corpo = $("bt-corpo");
  if (!r) return;
  if (r.estado !== "ok") {
    out.textContent = "não rodou: " + (r.erro || "erro desconhecido");
    $("bt-curva").innerHTML = ""; corpo.innerHTML = "";
    return;
  }
  const s = r.resumo;
  const card = (t, v) => `<div>${esc(t)}<b>${esc(v)}</b></div>`;
  out.innerHTML = `<div class="bt-cards">` +
    card("operações", String(s.operacoes)) +
    card("acertos", `${s.acertos} (${String(s.taxa_acerto_pct).replace(".", ",")}%)`) +
    card(`líquido ${ATIVO.cotacao}`, usdt(s.resultado_liquido_micros)) +
    card(`bruto ${ATIVO.cotacao}`, usdt(s.resultado_bruto_micros)) +
    card(`custos ${ATIVO.cotacao}`, usdt(s.custos_micros)) +
    card(`maior queda ${ATIVO.cotacao}`, usdt(s.maior_queda_micros)) +
    card("fator de lucro", s.fator_lucro == null ? "—" : String(s.fator_lucro).replace(".", ",")) +
    card(`posição no fim ${ATIVO.base}`, btcTxt(s.posicao_final_sats)) +
    card(`alvo / stop usados ${ATIVO.cotacao}`, s.alvo_efetivo_ticks == null ? "—"
      : `${px(s.alvo_efetivo_ticks * ATIVO.tick_micros)} / ${px(s.stop_efetivo_ticks * ATIVO.tick_micros)}`) +
    card(`custo ida e volta por ${ATIVO.base}`, s.custo_ida_volta_ticks == null ? "—"
      : px(s.custo_ida_volta_ticks * ATIVO.tick_micros)) +
    card("saídas alvo / stop / tempo", s.saidas_por_motivo == null ? "—"
      : `${s.saidas_por_motivo.alvo} / ${s.saidas_por_motivo.stop} / ${s.saidas_por_motivo.tempo}`) +
    card(`avanço a favor mediano ${ATIVO.cotacao}`, s.avanco_mediano_ticks == null ? "—"
      : px(s.avanco_mediano_ticks * ATIVO.tick_micros)) +
    `</div>` +
    (r.operacao_aberta ? `<div>operação aberta no fim (fora das operações e acertos): ${esc(r.operacao_aberta.lado)} ` +
      `${btcTxt(r.operacao_aberta.qtd_sats)} ${ATIVO.base} a ${px(r.operacao_aberta.preco_entrada_micros)}, ` +
      `a mercado ${r.operacao_aberta.liquido_micros == null ? "sem negócio para avaliar"
        : "líquido " + usdt(r.operacao_aberta.liquido_micros) + " " + ATIVO.cotacao}; ` +
      `líquido total com ela ${s.resultado_liquido_com_aberta_micros == null ? "—"
        : usdt(s.resultado_liquido_com_aberta_micros) + " " + ATIVO.cotacao}</div>` : "") +
    ((r.avisos || []).length ? `<div>${r.avisos.map(esc).join("<br>")}</div>` : "") +
    (s.bloqueios ? `<div>${s.bloqueios} pedido(s) barrado(s) pelo executor ou pelo risco: ${esc((r.bloqueios || []).slice(0, 3).join("; "))}</div>` : "") +
    (s.conflitos ? `<div>conflitos na máquina de estados: ${s.conflitos}</div>` : "") +
    `<div>${esc(r.aviso)}</div>`;
  $("bt-curva").innerHTML = curvaSvg(r.curva);
  corpo.innerHTML = (r.operacoes || []).slice().reverse().map(o =>
    `<tr><td class="txt">${o.lado}</td><td>${fmtH(o.entrada_ms)}</td><td>${fmtH(o.saida_ms)}</td>` +
    `<td>${btcTxt(o.qtd_sats)}</td><td>${px(o.preco_entrada_micros)}</td><td>${px(o.preco_saida_micros)}</td>` +
    `<td>${usdt(o.bruto_micros)}</td><td>${usdt(o.custo_micros)}</td>` +
    `<td style="color:${o.liquido_micros >= 0 ? "var(--green)" : "var(--red)"}">${usdt(o.liquido_micros)}</td>` +
    `<td class="txt">${esc(o.motivo_entrada)}</td><td class="txt">${esc(o.motivo_saida)}</td>` +
    `<td>${o.maior_avanco_ticks == null ? "—" : px(o.maior_avanco_ticks * ATIVO.tick_micros) + " / " +
      px(o.maior_recuo_ticks * ATIVO.tick_micros)}</td></tr>`).join("");
}
$("btn-bt-rodar").onclick = async () => {
  $("btn-bt-rodar").disabled = true;
  $("bt-saida").textContent = "rodando na gravação…";
  try { bt_res = await invoke("mesa_backtest", { params: btParams() }); }
  catch (err) { bt_res = { estado: "erro", erro: String(err) }; }
  $("btn-bt-rodar").disabled = false;
  renderBacktest(bt_res);
};
$("bt-no-grafico").onchange = () => { if (e_ultimo && vendoGraficos()) renderGraficos(e_ultimo); };
// execuções do backtest no gráfico de candles (mesmo eixo: recepção local)
function btExecSvg(X, Y, t0, t1) {
  if (!bt_res || bt_res.estado !== "ok" || !$("bt-no-grafico").checked) return "";
  let s = "";
  for (const f of bt_res.execucoes || []) {
    if (f.ts_ms < t0 || f.ts_ms > t1) continue;
    const x = X(f.ts_ms), y = Y(f.preco_micros);
    const pts = f.lado === "compra"
      ? `${x},${y + 2} ${x - 6},${y + 12} ${x + 6},${y + 12}`
      : `${x},${y - 2} ${x - 6},${y - 12} ${x + 6},${y - 12}`;
    s += `<polygon points='${pts}' fill='#f1c40f' stroke='#000' stroke-width='0.6'><title>backtest: ${f.lado} ${btcTxt(f.qtd_sats)} ${ATIVO.base} a ${px(f.preco_micros)} às ${fmtH(f.ts_ms)}</title></polygon>`;
  }
  return s;
}
