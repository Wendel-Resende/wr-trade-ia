// ---- r58: monitor de cotações em abas. Cada aba é uma lista de ativos da
// Binance à vista com as cotações públicas das últimas 24 h (sem conta,
// sem chave). A primeira linha, separada, é a sessão aberta na mesa,
// calculada do que a mesa processou: as duas fontes nunca se misturam.
const MC_COLS = [
  ["ativo", "Ativo"], ["ultimo", "Último"], ["variacao", "Variação"], ["hora", "Hora"],
  ["volume", "Volume"], ["financeiro", "Financeiro"], ["negocios", "Negócios"],
  ["maximo", "Máximo"], ["minimo", "Mínimo"], ["abertura", "Abertura"], ["fech_ant", "Fech. ant."],
  ["of_compra", "Of. compra"], ["of_venda", "Of. venda"], ["vwap", "VWAP"],
];
const MC_SIMB = /^[A-Z0-9]{2,20}$/;
const MC_MAX = 50;
function monitorPadrao() {
  return {
    abas: [{ nome: "Binance", simbolos: ["BTCUSDT", "ETHUSDT", "SOLUSDT", "BNBUSDT", "XRPUSDT", "DOGEUSDT"] }],
    ativa: 0,
    // parte 1: poucas colunas por padrão; as outras ligam em "colunas" na ⚙
    colunas: ["ativo", "ultimo", "variacao", "abertura"],
    ordem: { col: null, desc: false },
    intervalo_s: 5,
    binance_on: true,
  };
}
function lerMonitor() {
  const p = monitorPadrao(), v = lerJson("wt-mesa.monitor", null);
  if (!v || typeof v !== "object" || !Array.isArray(v.abas)) return p;
  const abas = v.abas.filter(a => a && typeof a.nome === "string" && Array.isArray(a.simbolos)).slice(0, 20)
    .map(a => ({ nome: a.nome.slice(0, 30) || "Aba", simbolos: [...new Set(a.simbolos.filter(x => typeof x === "string" && MC_SIMB.test(x)))].slice(0, MC_MAX) }));
  if (!abas.length) return p;
  const nomes = MC_COLS.map(c => c[0]);
  const colunas = Array.isArray(v.colunas) ? nomes.filter(c => v.colunas.includes(c)) : p.colunas;
  if (!colunas.includes("ativo")) colunas.unshift("ativo");
  const o = v.ordem || {};
  return {
    abas, ativa: Number.isInteger(v.ativa) && v.ativa >= 0 && v.ativa < abas.length ? v.ativa : 0,
    colunas,
    ordem: { col: nomes.includes(o.col) ? o.col : null, desc: !!o.desc },
    intervalo_s: Math.min(120, Math.max(2, Math.round(+v.intervalo_s || 5))),
    binance_on: v.binance_on !== false,
  };
}
let MC = lerMonitor();
let MC_DADOS = {};          // símbolo -> linha da Binance (números)
let mc_busca = { ms: 0, ok_ms: null, erro: null, avisos: [], andando: false };
function guardarMonitor() { guardarJson("wt-mesa.monitor", MC); publicarTela(); }
function mcAba() { return MC.abas[MC.ativa] || MC.abas[0]; }
const e8n = (v) => v == null ? null : Number(v) / 1e8;
function mcDeBinance(c) {
  return {
    ativo: c.simbolo, ultimo: e8n(c.ultimo_e8), variacao: e8n(c.variacao_pct_e8), hora: c.hora_ms,
    volume: e8n(c.volume_e8), financeiro: e8n(c.financeiro_e8), negocios: c.negocios,
    maximo: e8n(c.maximo_e8), minimo: e8n(c.minimo_e8), abertura: e8n(c.abertura_e8),
    fech_ant: e8n(c.fech_anterior_e8), of_compra: e8n(c.oferta_compra_e8), of_venda: e8n(c.oferta_venda_e8),
    vwap: e8n(c.vwap_e8),
  };
}
// linha da sessão aberta na mesa (replay ou ao vivo), só do que já foi processado
function mcLinhaSessao(e) {
  if (!e || !e.metricas || !e.metricas.resumo_sessao) return null;
  const r = e.metricas.resumo_sessao, m = e.metricas, q = e.quadro || {};
  const u = (x) => x == null ? null : x / 1e6;
  const abe = u(r.abertura_micros), ult = u(r.ultimo_micros);
  return {
    ativo: (e.ativo && e.ativo.simbolo) || ATIVO.simbolo, ultimo: ult,
    variacao: abe ? (ult - abe) / abe * 100 : null, hora: e.relogio_ms ?? null,
    volume: r.volume_sats / 1e8, financeiro: u(r.financeiro_agressor_micros), negocios: m.n_contados ?? null,
    maximo: u(r.maximo_micros), minimo: u(r.minimo_micros), abertura: abe, fech_ant: null,
    of_compra: Array.isArray(q.melhor_compra) ? u(q.melhor_compra[0]) : null,
    of_venda: Array.isArray(q.melhor_venda) ? u(q.melhor_venda[0]) : null,
    vwap: u(m.vwap_micros),
  };
}
function mcPreco(v) {
  if (v == null || !isFinite(v)) return "–";
  const a = Math.abs(v), d = a >= 1000 ? 2 : a >= 1 ? 4 : a >= 0.01 ? 6 : 8;
  return v.toLocaleString("pt-BR", { minimumFractionDigits: d, maximumFractionDigits: d });
}
function mcGrande(v) {
  if (v == null || !isFinite(v)) return "–";
  const a = Math.abs(v);
  if (a >= 1e9) return (v / 1e9).toLocaleString("pt-BR", { maximumFractionDigits: 2 }) + " bi";
  if (a >= 1e6) return (v / 1e6).toLocaleString("pt-BR", { maximumFractionDigits: 2 }) + " mi";
  if (a >= 1e4) return (v / 1e3).toLocaleString("pt-BR", { maximumFractionDigits: 1 }) + " mil";
  return v.toLocaleString("pt-BR", { maximumFractionDigits: 4 });
}
function mcCelula(col, l) {
  const v = l[col];
  switch (col) {
    case "ativo": return [esc(v), ""];
    case "variacao": return v == null ? ["–", "nd"] : [(v > 0 ? "+" : "") + v.toLocaleString("pt-BR", { minimumFractionDigits: 2, maximumFractionDigits: 2 }) + "%", v > 0 ? "sobe" : v < 0 ? "desce" : ""];
    case "hora": return v == null ? ["–", "nd"] : [fmtH(v), ""];
    case "volume": case "financeiro": return v == null ? ["–", "nd"] : [mcGrande(v), ""];
    case "negocios": return v == null ? ["–", "nd"] : [Number(v).toLocaleString("pt-BR"), ""];
    default: return v == null ? ["–", "nd"] : [mcPreco(v), ""];
  }
}
function mcOrdenar(linhas) {
  const { col, desc } = MC.ordem;
  if (!col) return linhas;
  const k = desc ? -1 : 1;
  return linhas.slice().sort((a, b) => {
    const x = a[col], y = b[col];
    if (x == null && y == null) return 0;
    if (x == null) return 1;
    if (y == null) return -1;
    return (typeof x === "string" ? x.localeCompare(y) : x - y) * k;
  });
}
function mcLinhasAba() {
  return mcAba().simbolos.map(s => MC_DADOS[s] || { ativo: s });
}
function renderMonitor() {
  const abas = $("mc-abas");
  if (!abas) return;
  abas.innerHTML = MC.abas.map((a, i) =>
    `<button class="mc-aba${i === MC.ativa ? " ativa" : ""}" data-i="${i}" title="clique duplo para renomear">${esc(a.nome)}` +
    (MC.abas.length > 1 ? `<span class="x" data-fechar="${i}" title="fechar a aba">×</span>` : "") + `</button>`).join("");
  const cols = MC_COLS.filter(c => MC.colunas.includes(c[0]));
  $("mc-tab").tHead.innerHTML = "<tr>" + cols.map(([k, n]) =>
    `<th data-col="${k}">${n}${MC.ordem.col === k ? (MC.ordem.desc ? " ▼" : " ▲") : ""}</th>`).join("") + "</tr>";
  const linha = (l, cls, rotulo) => `<tr class="${cls}" data-simbolo="${esc(l.ativo)}">` + cols.map(([k]) => {
    const [t, c] = mcCelula(k, l);
    return `<td class="${c}">${k === "ativo" && rotulo ? t + " <span class='nd'>" + rotulo + "</span>" : t}</td>`;
  }).join("") + "</tr>";
  const ses = mcLinhaSessao(e_ultimo);
  let html = ses ? linha(ses, "mc-sessao", e_ultimo.ao_vivo ? "(sessão da mesa, ao vivo)" : "(sessão da mesa, gravada)") : "";
  html += mcOrdenar(mcLinhasAba()).map(l => linha(l, "", "")).join("");
  if (!mcAba().simbolos.length) html += `<tr><td class="nd" colspan="${cols.length}">aba vazia: escreva um símbolo e clique em + ativo</td></tr>`;
  $("mc-tab").tBodies[0].innerHTML = html;
  let nota;
  if (!MC.binance_on) nota = "Cotações da Binance desligadas: só a linha da sessão da mesa.";
  else if (mc_busca.erro) nota = "Binance: " + mc_busca.erro + (mc_busca.ok_ms ? ". Valores da última busca boa, às " + fmtH(mc_busca.ok_ms) : "") + ".";
  else if (mc_busca.ok_ms) nota = "Binance à vista, janela das últimas 24 h, atualizado às " + fmtH(mc_busca.ok_ms) + " (hora UTC).";
  else nota = "Buscando as cotações da Binance...";
  if (mc_busca.avisos.length) nota += " Não encontrados: " + mc_busca.avisos.length + ".";
  $("mc-nota").textContent = nota + " A linha de cima é a sessão aberta na mesa, com a variação desde a abertura da sessão. Não é previsão nem recomendação.";
}
async function buscarMonitor() {
  const simbolos = mcAba().simbolos.slice();
  if (!simbolos.length || mc_busca.andando) return;
  mc_busca.andando = true; mc_busca.ms = Date.now();
  try {
    const r = await invoke("mesa_cotacoes", { simbolos });
    for (const c of r.cotacoes || []) MC_DADOS[c.simbolo] = mcDeBinance(c);
    mc_busca.avisos = r.avisos || []; mc_busca.erro = null; mc_busca.ok_ms = Date.now();
  } catch (err) {
    mc_busca.erro = String(err && err.message || err);
  } finally {
    mc_busca.andando = false;
  }
  if (visivel("cotacoes")) renderMonitor();
}
function tickMonitor() {
  if (!$("sec-cotacoes") || !visivel("cotacoes")) return;
  if (MC.binance_on && Date.now() - mc_busca.ms >= MC.intervalo_s * 1000) buscarMonitor();
  renderMonitor();
}
setInterval(tickMonitor, 1000);


registrarFerramenta({ id: "cotacoes", nome: "Monitor de cotações", arquivo: "ferramentas/cotacoes.js", legada: "sec-cotacoes",
  semAtivo: true, montar() {}, atualizar() {}, opcoes() {} });
