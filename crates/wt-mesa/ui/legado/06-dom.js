// ---- r25: Super DOM com fluxo (bloco "dom" do estado; só leitura) ----
function domBar(cls, val, max, txt, preco) {
  const dp = preco !== undefined ? ` data-p='${preco}'` : "";
  if (val === null || val === undefined) return `<td class='bar ${cls} nd'${dp}>·</td>`;
  const pct = max > 0 ? Math.min(100, val / max * 100) : 0;
  return `<td class='bar ${cls}'${dp}><span class='b' style='width:${pct.toFixed(0)}%'></span><span class='v'>${val ? txt : ""}</span></td>`;
}
function domDelta(d) {
  if (d === null || d === undefined) return "<td class='nd'>·</td>";
  if (d === 0) return "<td class='nd'>0</td>";
  return `<td class='${d > 0 ? "pos" : "neg"}'>${d > 0 ? "+" : ""}${agSats(d)}</td>`;
}
function domMarcas(m) {
  const s = [];
  const lado = (i) => i === 0 ? "var(--buy)" : "var(--sell)";
  for (const i of [0, 1]) {
    const seta = i === 0 ? "▲" : "▼";
    if (m.iniciativa[i]) s.push(`<span style='color:${lado(i)}'>${seta}${m.iniciativa[i] > 1 ? m.iniciativa[i] : ""}</span>`);
    const sp = m.absorvida[i] - m.parede[i];
    if (m.parede[i]) s.push(`<span style='color:${lado(i)}'>◎${m.parede[i] > 1 ? m.parede[i] : ""}</span>`);
    if (sp > 0) s.push(`<span style='color:${lado(i)}'>○${sp > 1 ? sp : ""}</span>`);
    if (m.varredura[i]) s.push(`<span style='color:${lado(i)}'>◆${m.varredura[i] > 1 ? m.varredura[i] : ""}</span>`);
  }
  return s.join(" ");
}
// ---- r60: Super DOM — colunas escolhidas, destaque por lote, centralização ----
// r65: ordem e padrão como na referência: quantidade em repouso colada no
// preço, agressão dos últimos 60 s por fora; Δ e rajadas ligam na engrenagem
const DOM_COLS = [
  { k: "d_compra", nome: "Δ C 10s", tit: "repouso de compra agora menos há 10 s; vazio = desconhecido" },
  { k: "exec_venda", nome: "Agr. V 60s", tit: "venda agressora nos últimos 60 s (agride as compras)" },
  { k: "rep_compra", nome: "Qtd. Compra", tit: "quantidade de compra em repouso no livro" },
  { k: "preco", nome: "Preço", fixa: true },
  { k: "rep_venda", nome: "Qtd. Venda", tit: "quantidade de venda em repouso no livro" },
  { k: "exec_compra", nome: "Agr. C 60s", tit: "compra agressora nos últimos 60 s (agride as vendas)" },
  { k: "d_venda", nome: "Δ V 10s", tit: "repouso de venda agora menos há 10 s; vazio = desconhecido" },
  { k: "marcas", nome: "Rajadas", tit: "rajadas resolvidas nos últimos 60 s nesta faixa" },
];
const DOM_COLS_PADRAO = ["exec_venda", "rep_compra", "preco", "rep_venda", "exec_compra"];
function domOpPadrao() {
  return { v: 65, centro: "sempre", segundos: 5, colunas: Object.fromEntries(DOM_COLS.map(c => [c.k, DOM_COLS_PADRAO.includes(c.k)])),
    destaque: { regra: "maior_igual", lote: 10, cor: "#e3c341", agressao: false } };
}
function lerDomOp() {
  const p = domOpPadrao();
  const o = lerJson("wt-mesa.dom-opcoes", null);
  if (!o || typeof o !== "object") return p;
  if (["sempre", "nunca", "cada"].includes(o.centro)) p.centro = o.centro;
  const sg = Math.round(Number(o.segundos));
  if (sg >= 1 && sg <= 600) p.segundos = sg;
  // colunas escolhidas antes da r65 eram todas ligadas por padrão: voltam ao novo padrão
  if (o.v >= 65) for (const c of DOM_COLS) if (!c.fixa && o.colunas && typeof o.colunas[c.k] === "boolean") p.colunas[c.k] = o.colunas[c.k];
  const d = o.destaque || {};
  if (["maior_igual", "maior", "igual", "menor_igual", "menor", "desligado"].includes(d.regra)) p.destaque.regra = d.regra;
  if (Number.isFinite(Number(d.lote)) && Number(d.lote) >= 0) p.destaque.lote = Number(d.lote);
  if (/^#[0-9a-fA-F]{6}$/.test(d.cor || "")) p.destaque.cor = d.cor;
  p.destaque.agressao = d.agressao === true;
  return p;
}
let DOM_OP = lerDomOp();
const domColsVisiveis = () => DOM_COLS.filter(c => c.fixa || DOM_OP.colunas[c.k]);
// regra de lote sobre a quantidade em sats; lote em unidades do ativo
function passaLoteDom(q, dest) {
  if (q === null || q === undefined || !dest || dest.regra === "desligado") return false;
  const l = Math.round(Number(dest.lote) * 1e8);
  if (!Number.isFinite(l)) return false;
  if (q === 0 && dest.regra !== "igual" && l > 0 && dest.regra.startsWith("menor")) return false;
  switch (dest.regra) {
    case "maior_igual": return q > 0 && q >= l;
    case "maior": return q > l;
    case "igual": return q === l;
    case "menor_igual": return q <= l;
    case "menor": return q < l;
  }
  return false;
}
function domCabecalho() {
  const cab = $("dom-cab");
  if (!cab) return;
  cab.innerHTML = domColsVisiveis().map(c =>
    `<th${c.k === "preco" || c.k === "marcas" ? " class='txt'" : ""}${c.tit ? ` title='${esc(c.tit)}'` : ""}>${esc(c.nome)}</th>`).join("");
}
function desenharDomColunas() {
  const box = $("dom-colunas");
  if (!box) return;
  box.innerHTML = DOM_COLS.filter(c => !c.fixa).map(c =>
    `<label><input type="checkbox" data-col="${c.k}"${DOM_OP.colunas[c.k] ? " checked" : ""} /> ${esc(c.nome)}</label>`).join("");
}
function guardarDomOp() { guardarJson("wt-mesa.dom-opcoes", DOM_OP); }
function domOpDaTela() {
  DOM_OP.centro = $("sel-dom-centro").value;
  const sg = Math.round(Number($("inp-dom-seg").value));
  if (sg >= 1 && sg <= 600) DOM_OP.segundos = sg;
  DOM_OP.destaque.regra = $("sel-dom-regra").value;
  const l = Number($("inp-dom-lote").value);
  if (Number.isFinite(l) && l >= 0) DOM_OP.destaque.lote = l;
  DOM_OP.destaque.cor = $("inp-dom-cor").value;
  DOM_OP.destaque.agressao = $("chk-dom-dest-exec").checked;
}
function domOpParaTela() {
  $("sel-dom-centro").value = DOM_OP.centro;
  $("inp-dom-seg").value = String(DOM_OP.segundos);
  $("dom-seg-box").style.display = DOM_OP.centro === "cada" ? "" : "none";
  $("sel-dom-regra").value = DOM_OP.destaque.regra;
  $("inp-dom-lote").value = String(DOM_OP.destaque.lote);
  $("inp-dom-cor").value = DOM_OP.destaque.cor;
  $("chk-dom-dest-exec").checked = DOM_OP.destaque.agressao;
}
async function aplicarCentroDom(acao, linhas) {
  const args = { modo: DOM_OP.centro, segundos: DOM_OP.segundos };
  if (acao) { args.acao = acao; args.linhas = linhas || 0; }
  try { await invoke("mesa_dom_centro", args); } catch (err) { /* sem mesa ainda */ }
}
function retratoSuperDom() {
  return { centralizar: DOM_OP.centro, segundos: DOM_OP.centro === "cada" ? DOM_OP.segundos : null,
    colunas: domColsVisiveis().map(c => c.k), destaque: clonar(DOM_OP.destaque) };
}
function renderDom(d) {
  const corpo = $("dom-corpo");
  const cols = domColsVisiveis();
  const fora = $("dom-fora");
  if (fora) {
    const pa = d && d.centralizar ? d.centralizar.preco_atual : "dentro";
    fora.textContent = pa === "acima" ? "↑ preço acima da escada" : pa === "abaixo" ? "↓ preço abaixo da escada" : "";
  }
  corpo.parentNode.style.setProperty("--dom-dest", DOM_OP.destaque.cor);
  if (!d || !d.linhas || !d.linhas.length) {
    corpo.innerHTML = `<tr><td colspan='${cols.length}' class='nd'>sem livro nem negócios ainda</td></tr>`;
    $("dom-resumo").textContent = "—";
    return;
  }
  const L = d.linhas;
  const mx = (k) => Math.max(1, ...L.map(l => l[k] || 0));
  const mRep = Math.max(mx("rep_compra"), mx("rep_venda"));
  const mEx = Math.max(mx("exec_compra"), mx("exec_venda"));
  const minhas = simMarcasPorLinha(d.passo_ticks);
  corpo.parentNode.classList.toggle("clicavel", $("chk-sim-dom").checked);
  const dest = DOM_OP.destaque;
  const realca = (html, q, exec) => (exec && !dest.agressao) || !passaLoteDom(q, dest) ? html : html.replace("<td class='", "<td class='dest ");
  const refUlt = d.ultimo ? d.ultimo.preco_micros : null; // r62: preço acima/abaixo do último
  const linhaUlt = L.find(l => l.ultimo);
  const ref = linhaUlt ? linhaUlt.preco_micros : refUlt;
  corpo.innerHTML = L.map(l => {
    const lado = ref == null || l.ultimo ? "" : l.preco_micros > ref ? "acima" : l.preco_micros < ref ? "abaixo" : "";
    const cls = [l.melhor_compra ? "mc" : "", l.melhor_venda ? "mv" : "", l.ultimo ? "ult" : "", lado].join(" ");
    const mm = (minhas[l.preco_micros] || []).map(m => `<span class='minha ${m.lado === "compra" ? "c" : "v"}' title='ordem simulada aberta'>${m.lado === "compra" ? "C" : "V"} ${agSats(m.restante_sats)}</span>`).join("");
    const extra = [l.vwap ? "VWAP" : "", l.exec_desconhecido ? `? ${agSats(l.exec_desconhecido)}` : ""].filter(Boolean).join(" ");
    const cel = {
      d_compra: () => domDelta(l.d_compra),
      rep_compra: () => realca(domBar("bid", l.rep_compra, mRep, agSats(l.rep_compra), l.preco_micros), l.rep_compra, false),
      exec_venda: () => realca(domBar("ev", l.exec_venda, mEx, agSats(l.exec_venda)), l.exec_venda, true),
      preco: () => `<td class='preco' data-p='${l.preco_micros}'>${px(l.preco_micros)}${mm}</td>`,
      exec_compra: () => realca(domBar("ec", l.exec_compra, mEx, agSats(l.exec_compra)), l.exec_compra, true),
      rep_venda: () => realca(domBar("ask", l.rep_venda, mRep, agSats(l.rep_venda), l.preco_micros), l.rep_venda, false),
      d_venda: () => domDelta(l.d_venda),
      marcas: () => `<td class='mk'>${domMarcas(l.marcas)}${extra ? ` <span class='nd'>${extra}</span>` : ""}</td>`,
    };
    return `<tr class='${cls}'>` + cols.map(c => cel[c.k]()).join("") + "</tr>";
  }).join("");
  const ej = d.exec_janela || {};
  const est = d.estado === "ok" ? "" : d.estado === "livro_invalido" ? "livro inválido: repouso desconhecido · " : "";
  $("dom-resumo").textContent = `${est}60 s: compra ${agSats(ej.compra_sats)} · venda ${agSats(ej.venda_sats)} · saldo ${agSats(ej.saldo_sats)} ${ATIVO.base}`
    + (d.ultimo ? ` · último ${px(d.ultimo.preco_micros)} (${d.ultimo.lado})` : "");
  if (String($("sel-dom-passo").value) !== String(d.passo_ticks)) $("sel-dom-passo").value = String(d.passo_ticks);
}

