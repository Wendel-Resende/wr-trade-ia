// Times & Trades (parte 1): Hora, Qtd, Preço, corretoras (só onde a fonte
// informa), Agressor em texto colorido e Saldo. As abas (Negócios, Ordem
// Original, Compradores, Vendedores, Saldo, Evolução) são as visões do
// rodapé da janela; o filtro fica na ⚙.
const classeAgressor = (lado) => lado === "buy" ? "cC" : lado === "sell" ? "cV" : "cU";
function renderFita(rows) {
  const corpo = $("fita-corpo");
  corpo.innerHTML = rows.map(r => {
    const ag = `<span class='${classeAgressor(r.agressor)}'>${r.agressor === "buy" ? "Comprador" : r.agressor === "sell" ? "Vendedor" : "Desconhecido"}</span>`;
    const liq = r.saldo_liquido_btc;
    const cls = liq.startsWith("-") ? "neg" : "pos";
    const lin = r.agressor === "buy" ? "lc" : r.agressor === "sell" ? "lv" : "ld"; // r62: linha na cor do agressor
    return `<tr class='${lin}${r.grande ? " grande" : ""}'><td class='txt'>${r.hora_recep.slice(11)}</td><td>${qtdTxt(r.qtd_btc)}</td><td>${r.preco}</td>`
         + `<td class='corr txt'>${r.compradora ?? "–"}</td><td class='corr txt'>${r.vendedora ?? "–"}</td><td class='txt'>${ag}</td>`
         + `<td class='${cls}'>${qtdTxt(liq)}</td><td class='tid'>${r.t}</td></tr>`;
  }).join("");
  // r59: colunas de corretora só quando a fonte informa (B3); Binance não tem
  $("fita").classList.toggle("com-corretora", rows.some(r => r.compradora != null || r.vendedora != null));
  // negócio mais recente visível (a menos que o usuário tenha subido a fita)
  if (scroll_fita_ok) {
    const el = $("sec-fita");
    el.scrollTop = el.scrollHeight;
  }
}

// ---- r59: fita em abas (Times & Trades): Negócios, Ordem Original,
// Compradores, Vendedores, Saldo e Evolução no tempo. As abas além de
// Negócios pedem ao motor (mesa_fita_abas) só enquanto a fita está na tela.
// Corretora só onde a fonte informa; na Binance as abas agrupam pelo
// tamanho do negócio e dizem isso na nota.
const FITA_ABAS = [["negocios", "Negócios"], ["ordem_original", "Ordem Original"], ["compradores", "Compradores"],
  ["vendedores", "Vendedores"], ["saldo", "Saldo"], ["evolucao", "Evolução no tempo"]];
let fita_aba = lerJson("wt-mesa.fita-aba", "negocios");
if (!FITA_ABAS.some(a => a[0] === fita_aba)) fita_aba = "negocios";
let fita_abas_dados = null, fita_abas_ms = 0, fita_abas_andando = false, fita_desde_ms = null;
let fita_passo_ms = 60_000;
function periodoFita() { return ($("sel-fita-periodo") || {}).value || "0"; }
function filtroAbasArgs() {
  const f = filtroFitaArgs(), out = { side: f.lado };
  if (f.qtd_min_sats > 0) { out.lot = f.qtd_min_sats; out.lot_rule = f.regra; }
  const per = periodoFita();
  if (per === "agora") { if (fita_desde_ms) out.since_ms = fita_desde_ms; }
  else if (+per > 0) out.window_ms = +per;
  const c = Number(($("inp-fita-corretora") || {}).value);
  if (Number.isInteger(c) && c > 0) out.broker = c;
  return out;
}
function desenharAbasFita() {
  const el = $("fita-abas"); if (!el) return;
  el.innerHTML = FITA_ABAS.map(([k, n]) => `<button class="fa-aba${k === fita_aba ? " ativa" : ""}" data-fa="${k}">${n}</button>`).join("");
  $("fita").style.display = fita_aba === "negocios" ? "" : "none";
  $("fita-aba-corpo").style.display = fita_aba === "negocios" ? "none" : "";
  const re = $("fita-realce-box"); if (re) re.style.display = fita_aba === "negocios" ? "" : "none";
  const ps = $("fita-passo-box"); if (ps) ps.style.display = fita_aba === "evolucao" ? "" : "none";
}
function trocarAbaFita(k) {
  if (!FITA_ABAS.some(a => a[0] === k)) return;
  fita_aba = k; guardarJson("wt-mesa.fita-aba", k);
  prefsDe("fita").guardar("visao", k);
  fita_abas_dados = null; fita_abas_ms = 0;
  desenharAbasFita();
  $("fita-aba-corpo").innerHTML = "<div class='nd'>calculando...</div>";
  tickFitaAbas();
}
async function buscarFitaAbas() {
  if (fita_abas_andando || fita_aba === "negocios") return;
  fita_abas_andando = true; fita_abas_ms = Date.now();
  const aba = fita_aba;
  try {
    const r = await invoke("mesa_fita_abas", { aba, filtro: filtroAbasArgs(), max: 300, passo: fita_passo_ms });
    if (aba === fita_aba) { fita_abas_dados = r; renderFitaAba(r); }
  } catch (err) {
    if (aba === fita_aba) $("fita-aba-corpo").innerHTML = `<div class='nd'>${esc(String(err && err.message || err))}</div>`;
  } finally { fita_abas_andando = false; }
  // trocou de aba no meio da busca: busca a nova já
  if (aba !== fita_aba && fita_aba !== "negocios") buscarFitaAbas();
}
function tickFitaAbas() {
  if (!$("sec-fita") || !visivel("fita")) return;
  // "a partir de agora" na aba Negócios: a janela cresce com o relógio
  if (periodoFita() === "agora" && fita_aba === "negocios" && fita_desde_ms && e_ultimo && e_ultimo.relogio_ms) aplicarFiltroFita();
  if (fita_aba !== "negocios" && Date.now() - fita_abas_ms >= 1000) buscarFitaAbas();
}
setInterval(tickFitaAbas, 500);
const qtdFa = (s) => btcTxt(s);
const sinalFa = (s) => (s > 0 ? "+" : "") + btcTxt(s);
const finFa = (m) => mcGrande(m / 1e6);
function grupoFa(l) {
  return l.corretora != null ? "corretora " + l.corretora : esc(l.faixa || "");
}
function renderFitaAba(r) {
  const box = $("fita-aba-corpo"); if (!box || !r) return;
  const porFaixa = r.agrupado && r.agrupado.por === "faixa";
  const u = ATIVO.base, uc = ATIVO.cotacao;
  const grupoTit = porFaixa ? `tamanho do negócio (${esc(r.agrupado.unidade || uc)})` : "corretora";
  let h = "";
  if (r.aba === "ordem_original") {
    const ls = r.linhas || [];
    const temCorr = ls.some(l => l.corretora != null);
    h = `<table class="fa-tab"><thead><tr><th class="txt">hora (bolsa)</th><th class="txt">agressor</th><th>qtd ${u}</th><th>preço médio</th><th>de → até</th><th>negócios</th><th>financeiro ${uc}</th>${temCorr ? "<th>corretora</th>" : ""}</tr></thead><tbody>` +
      ls.map(l => {
        const ag = l.agressor === "buy" ? "<span class='ag-compra'>COMPRA</span>" : l.agressor === "sell" ? "<span class='ag-venda'>VENDA</span>" : "<span class='ag-desc'>DESC</span>";
        return `<tr><td class="txt">${fmtH(l.ini_ms)}</td><td class="txt">${ag}</td><td>${qtdFa(l.qtd_sats)}</td><td>${px(l.preco_medio_micros)}</td>` +
          `<td>${px(l.preco_ini_micros)}${l.preco_fim_micros !== l.preco_ini_micros ? " → " + px(l.preco_fim_micros) : ""}</td><td>${l.n}</td><td>${finFa(l.fin_micros)}</td>${temCorr ? `<td>${l.corretora ?? "–"}</td>` : ""}</tr>`;
      }).join("") + "</tbody></table>";
    if (!ls.length) h += "<div class='nd'>nenhuma linha com esses filtros</div>";
    h += `<div class="ag-nota">${r.total} linhas no total; mostra as ${ls.length} mais recentes. ${esc(r.nota || "")}</div>`;
  } else if (r.aba === "compradores" || r.aba === "vendedores") {
    const ls = r.linhas || [];
    h = `<table class="fa-tab"><thead><tr><th class="txt">${grupoTit}</th><th>%</th><th>vol. fin. ${uc}</th><th>vol. qtd ${u}</th><th>média</th><th>negócios</th></tr></thead><tbody>` +
      ls.map(l => `<tr><td class="txt">${grupoFa(l)}</td><td>${l.pct.toLocaleString("pt-BR", { minimumFractionDigits: 2 })}%</td><td>${finFa(l.fin_micros)}</td><td>${qtdFa(l.qtd_sats)}</td><td>${px(l.preco_medio_micros)}</td><td>${l.n.toLocaleString("pt-BR")}</td></tr>`).join("") +
      "</tbody></table>" + (ls.length ? "" : "<div class='nd'>nenhum negócio com esses filtros</div>");
  } else if (r.aba === "saldo") {
    const ls = r.linhas || [];
    const cl = (v) => v > 0 ? "pos" : v < 0 ? "neg" : "";
    h = `<table class="fa-tab"><thead><tr><th class="txt">${grupoTit}</th><th>agressão compra</th><th>agressão venda</th><th>agressão líquida</th><th>passivo líquido</th><th>saldo ${u}</th>${porFaixa ? "<th>desconhecido</th>" : ""}</tr></thead><tbody>` +
      ls.map(l => `<tr><td class="txt">${grupoFa(l)}</td><td>${qtdFa(l.agressao_compra_sats)}</td><td>${qtdFa(l.agressao_venda_sats)}</td>` +
        `<td class="${cl(l.agressao_liquida_sats)}">${sinalFa(l.agressao_liquida_sats)}</td><td>${l.passivo_liquido_sats == null ? "–" : sinalFa(l.passivo_liquido_sats)}</td>` +
        `<td class="${cl(l.saldo_sats)}"><b>${sinalFa(l.saldo_sats)}</b></td>${porFaixa ? `<td>${qtdFa(l.desconhecido_sats || 0)}</td>` : ""}</tr>`).join("") +
      "</tbody></table>" + (ls.length ? "" : "<div class='nd'>nenhum negócio com esses filtros</div>") +
      `<div class="ag-nota">${esc(r.nota || "")}</div>`;
  } else if (r.aba === "evolucao") {
    h = evolucaoSvg(r) + `<div class="ag-nota">${esc(r.nota || "")}</div>`;
  }
  if (r.agrupado && r.agrupado.nota) h += `<div class="ag-nota">${esc(r.agrupado.nota)}</div>`;
  box.innerHTML = h;
}
const FA_CORES = ["#58a6ff", "#3fb950", "#e5c07b", "#f85149", "#bc8cff", "#39c5cf", "#ff9e64", "#c9d1d9", "#8b949e", "#d2a8ff"];
function evolucaoSvg(r) {
  const pts = r.pontos || [], ser = r.series || [];
  if (!pts.length || !ser.length) return "<div class='nd'>sem negócios com esses filtros</div>";
  const W = 640, H = 260, PL = 70, PR = 10, PT = 10, PB = 24;
  const t0 = pts[0].ms, t1 = Math.max(pts[pts.length - 1].ms, t0 + 1);
  let lo = 0, hi = 0;
  for (const p of pts) for (const v of p.saldo_sats) { lo = Math.min(lo, v); hi = Math.max(hi, v); }
  if (hi === lo) hi = lo + 1;
  const X = (t) => PL + (t - t0) / (t1 - t0) * (W - PL - PR), Y = (v) => PT + (hi - v) / (hi - lo) * (H - PT - PB);
  let s = `<svg class="fa-evo" viewBox="0 0 ${W} ${H}" width="100%" role="img" aria-label="Evolução do saldo">`;
  s += `<line x1="${PL}" x2="${W - PR}" y1="${Y(0).toFixed(1)}" y2="${Y(0).toFixed(1)}" stroke="#30363d"/>`;
  s += `<text x="4" y="${PT + 10}" fill="${COR.eixo}" font-size="10">${sinalFa(hi)}</text><text x="4" y="${H - PB}" fill="${COR.eixo}" font-size="10">${sinalFa(lo)}</text>`;
  s += `<text x="${PL}" y="${H - 6}" fill="${COR.eixo}" font-size="10">${fmtH(t0)}</text><text x="${W - PR - 50}" y="${H - 6}" fill="${COR.eixo}" font-size="10">${fmtH(t1)}</text>`;
  ser.forEach((g, i) => {
    const d = pts.map((p, j) => (j ? "L" : "M") + X(p.ms).toFixed(1) + " " + Y(p.saldo_sats[i]).toFixed(1)).join(" ");
    s += `<path d="${d}" fill="none" stroke="${FA_CORES[i % FA_CORES.length]}" stroke-width="1.5"/>`;
  });
  s += "</svg><div class='fa-leg'>" + ser.map((g, i) =>
    `<span><i style="background:${FA_CORES[i % FA_CORES.length]}"></i>${grupoFa(g)}: ${sinalFa(pts[pts.length - 1].saldo_sats[i])}</span>`).join("") + "</div>";
  return s;
}
if ($("fita-abas")) {
  $("fita-abas").onclick = (ev) => { const b = ev.target.closest("[data-fa]"); if (b) trocarAbaFita(b.dataset.fa); };
  $("sel-fita-periodo").addEventListener("change", () => {
    fita_desde_ms = periodoFita() === "agora" ? ((e_ultimo && e_ultimo.relogio_ms) || Date.now()) : null;
    aplicarFiltroFita(); fita_abas_ms = 0; tickFitaAbas();
  });
  for (const id of ["inp-fita-min", "sel-fita-lado", "sel-fita-regra", "inp-fita-corretora"])
    $(id).addEventListener("change", () => { fita_abas_ms = 0; tickFitaAbas(); });
  $("sel-fita-passo").onchange = (ev) => { fita_passo_ms = +ev.target.value || 60_000; fita_abas_ms = 0; tickFitaAbas(); };
  desenharAbasFita();
}
function retratoMonitor() {
  return {
    abas: clonar(MC.abas), ativa: MC.ativa, binance_ligada: MC.binance_on,
    atualizado_ms: mc_busca.ok_ms, erro: mc_busca.erro,
    cotacoes_binance: mcAba().simbolos.filter(s => MC_DADOS[s]).map(s => MC_DADOS[s]),
    sessao_da_mesa: mcLinhaSessao(e_ultimo),
  };
}
function mcAdicionar(txt) {
  const a = mcAba(), novos = String(txt || "").toUpperCase().split(/[\s,;]+/).filter(Boolean);
  const ruins = novos.filter(s => !MC_SIMB.test(s));
  for (const s of novos) if (MC_SIMB.test(s) && !a.simbolos.includes(s) && a.simbolos.length < MC_MAX) a.simbolos.push(s);
  guardarMonitor(); mc_busca.ms = 0; renderMonitor();
  return ruins;
}
function mcTirar(s) {
  const a = mcAba(); a.simbolos = a.simbolos.filter(x => x !== s);
  guardarMonitor(); renderMonitor();
}
function mcNovaAba(nome) {
  if (MC.abas.length >= 20) return;
  MC.abas.push({ nome: (String(nome || "").trim().slice(0, 30)) || "Aba " + (MC.abas.length + 1), simbolos: [] });
  MC.ativa = MC.abas.length - 1; guardarMonitor(); renderMonitor();
}
function mcFecharAba(i) {
  if (MC.abas.length <= 1) return;
  MC.abas.splice(i, 1);
  if (MC.ativa >= MC.abas.length) MC.ativa = MC.abas.length - 1;
  guardarMonitor(); mc_busca.ms = 0; renderMonitor();
}
function mcColunas() {
  $("mc-colunas").innerHTML = MC_COLS.filter(c => c[0] !== "ativo").map(([k, n]) =>
    `<label><input type="checkbox" data-mc-col="${k}"${MC.colunas.includes(k) ? " checked" : ""}> ${n}</label>`).join("");
}
// menu do botão direito numa linha
function fecharMenuMc() { const m = $("menu-mc"); if (m) m.style.display = "none"; }
function abrirMenuMc(simbolo, x, y) {
  const m = $("menu-mc"), daSessao = simbolo === ATIVO.simbolo;
  let h = `<div class="dica">${esc(simbolo)}</div>`;
  if (daSessao) {
    for (const [p, n] of [["candles", "abrir o gráfico"], ["livro", "abrir o livro de ofertas"], ["dom", "abrir o Super DOM"], ["fita", "abrir a fita de negócios"]])
      h += `<button data-mc-acao="painel" data-p="${p}">${n}</button>`;
  } else {
    h += `<div class="dica">a mesa está com ${esc(ATIVO.simbolo)} aberto; gráfico, livro, DOM e fita mostram a sessão da mesa</div>`;
    h += `<button data-mc-acao="vivo">ler ${esc(simbolo)} ao vivo na mesa (troca a sessão aberta)</button>`;
  }
  if (mcAba().simbolos.includes(simbolo)) h += `<button data-mc-acao="tirar">tirar ${esc(simbolo)} desta aba</button>`;
  m.innerHTML = h; m.dataset.simbolo = simbolo;
  m.style.display = "block";
  m.style.left = Math.min(x, innerWidth - 260) + "px"; m.style.top = Math.min(y, innerHeight - 180) + "px";
}
async function lerAoVivo(simbolo) {
  if (!MC_SIMB.test(simbolo)) return;
  const e = e_ultimo || {};
  if (e.ao_vivo && !e.vivo_parado && !e.vivo_terminal) {
    try { await invoke("mesa_ao_vivo_parar"); } catch (err) { /* já parou */ }
  }
  const inp = $("inp-simbolo"); if (inp) inp.value = simbolo;
  try { await invoke("mesa_ao_vivo_iniciar", { duracao: duracaoVivo(simbolo), simbolo }); }
  catch (err) { $("mc-nota").textContent = "não deu para iniciar a leitura ao vivo: " + String(err && err.message || err); }
}
if ($("sec-cotacoes")) {
  $("chk-mc-binance").checked = MC.binance_on;
  $("inp-mc-intervalo").value = MC.intervalo_s;
  mcColunas();
  $("chk-mc-binance").onchange = (ev) => { MC.binance_on = ev.target.checked; mc_busca.ms = 0; guardarMonitor(); renderMonitor(); };
  $("inp-mc-intervalo").onchange = (ev) => {
    MC.intervalo_s = Math.min(120, Math.max(2, Math.round(+ev.target.value || 5)));
    ev.target.value = MC.intervalo_s; guardarMonitor();
  };
  $("btn-mc-add").onclick = () => {
    const ruins = mcAdicionar($("inp-mc-simbolo").value);
    $("inp-mc-simbolo").value = "";
    if (ruins.length) $("mc-nota").textContent = "símbolo inválido: " + ruins.join(", ") + " (use letras e números, ex.: ADAUSDT)";
  };
  $("inp-mc-simbolo").onkeydown = (ev) => { if (ev.key === "Enter") $("btn-mc-add").click(); };
  $("btn-mc-aba").onclick = () => { mcNovaAba($("inp-mc-simbolo").value); $("inp-mc-simbolo").value = ""; };
  $("mc-colunas").onchange = (ev) => {
    const k = ev.target.dataset.mcCol; if (!k) return;
    MC.colunas = MC_COLS.map(c => c[0]).filter(c => c === "ativo" || (c === k ? ev.target.checked : MC.colunas.includes(c)));
    guardarMonitor(); renderMonitor();
  };
  $("mc-abas").onclick = (ev) => {
    const f = ev.target.closest("[data-fechar]");
    if (f) { mcFecharAba(+f.dataset.fechar); return; }
    const b = ev.target.closest(".mc-aba"); if (!b) return;
    MC.ativa = +b.dataset.i; mc_busca.ms = 0; guardarMonitor(); renderMonitor();
  };
  $("mc-abas").ondblclick = (ev) => {
    const b = ev.target.closest(".mc-aba"); if (!b) return;
    const i = +b.dataset.i, inp = document.createElement("input");
    inp.value = MC.abas[i].nome; inp.size = 12; inp.maxLength = 30;
    b.replaceWith(inp); inp.focus(); inp.select();
    const fim = () => { const n = inp.value.trim(); if (n) MC.abas[i].nome = n; guardarMonitor(); renderMonitor(); };
    inp.onblur = fim; inp.onkeydown = (e2) => { if (e2.key === "Enter") inp.blur(); if (e2.key === "Escape") { inp.value = ""; inp.blur(); } };
  };
  $("mc-tab").tHead.onclick = (ev) => {
    const th = ev.target.closest("th[data-col]"); if (!th) return;
    const k = th.dataset.col;
    MC.ordem = MC.ordem.col === k ? (MC.ordem.desc ? { col: null, desc: false } : { col: k, desc: true }) : { col: k, desc: false };
    guardarMonitor(); renderMonitor();
  };
  $("mc-tab").tBodies[0].oncontextmenu = (ev) => {
    const tr = ev.target.closest("tr[data-simbolo]"); if (!tr) return;
    ev.preventDefault(); abrirMenuMc(tr.dataset.simbolo, ev.clientX, ev.clientY);
  };
  $("mc-tab").tBodies[0].ondblclick = (ev) => {
    const tr = ev.target.closest("tr[data-simbolo]");
    if (tr && tr.dataset.simbolo === ATIVO.simbolo) mostrarPainel("candles");
  };
  $("menu-mc").onclick = (ev) => {
    const b = ev.target.closest("[data-mc-acao]"); if (!b) return;
    const s = $("menu-mc").dataset.simbolo; fecharMenuMc();
    if (b.dataset.mcAcao === "painel") mostrarPainel(b.dataset.p);
    else if (b.dataset.mcAcao === "vivo") lerAoVivo(s);
    else if (b.dataset.mcAcao === "tirar") mcTirar(s);
  };
  document.addEventListener("mousedown", (ev) => { if (!ev.target.closest("#menu-mc")) fecharMenuMc(); });
  document.addEventListener("keydown", (ev) => { if (ev.key === "Escape") fecharMenuMc(); });
}

function renderVolLiq(m, tr) {
  const box = $("ch-volliq");
  const vel = m.velas || [];
  if (!vel.length) return vazio(box, "sem intervalos processados ainda");
  const per = m.periodo_ms || 1000;
  const [W, H] = dimGrafico(box, 620, 430);
  const PL = 64, PR = 10, PT = 12, PB = 26;
  const t0 = tr ? tr[0] : vel[0].ini_ms;
  const t1 = tr ? tr[1] : vel[vel.length - 1].ini_ms + per;
  const vmax = Math.max(1, ...vel.map(v => v.vol_sats));
  const lmax = Math.max(1, ...vel.map(v => Math.abs(v.liq_sats)));
  const volTop = PT, volBase = PT + (H - PT - PB) * 0.55;
  const zeroLiq = (volBase + H - PB) / 2;
  const X = (t) => PL + (t - t0) / (t1 - t0) * (W - PL - PR);
  // barras pela largura REAL do período no eixo (lacunas ficam vazias);
  // clip na área útil: sem invadir os eixos
  const bw = Math.max(2, per / (t1 - t0) * (W - PL - PR) * 0.7);
  let s = `<clipPath id='clip-v'><rect x='${PL}' y='${PT - 6}' ` +
    `width='${W - PL - PR}' height='${H - PT - PB + 6}'/></clipPath><g clip-path='url(#clip-v)'>`;
  s += `<text x='${PL - 6}' y='${volTop + 10}' fill='${COR.eixo}' font-size='11' text-anchor='end'>${(vmax / 1e8).toFixed(3)}</text>`;
  s += `<line x1='${PL}' y1='${volBase}' x2='${W - PR}' y2='${volBase}' stroke='${COR.grade}'/>`;
  s += `<line x1='${PL}' y1='${zeroLiq}' x2='${W - PR}' y2='${zeroLiq}' stroke='${COR.grade}'/>`;
  for (const v of vel) {
    if (tr && !interseca(v, tr, per)) continue; // critério único
    const x = X(v.ini_ms + per / 2);
    const hvol = v.vol_sats / vmax * (volBase - volTop - 6);
    s += `<rect x='${(x - bw / 2).toFixed(1)}' y='${(volBase - hvol).toFixed(1)}' width='${bw.toFixed(1)}' height='${Math.max(1, hvol).toFixed(1)}' fill='#2c4a33'/>`;
    // zero de saldo não vira barra positiva
    if (v.liq_sats !== 0) {
      const hliq = Math.abs(v.liq_sats) / lmax * ((H - PB - zeroLiq) - 4);
      const cor = v.liq_sats > 0 ? COR.compra : COR.venda;
      const y = v.liq_sats > 0 ? zeroLiq - hliq : zeroLiq;
      s += `<rect x='${(x - bw / 2).toFixed(1)}' y='${y.toFixed(1)}' width='${bw.toFixed(1)}' height='${Math.max(1, hliq).toFixed(1)}' fill='${cor}'/>`;
    }
  }
  s += `</g>`;
  s += `<text x='${PL}' y='${PT - 0}' fill='${COR.eixo}' font-size='11'>` +
       `volume do intervalo (bar) · saldo verde/vermelho; zero sem barra</text>`;
  box.innerHTML = `<svg viewBox='0 0 ${W} ${H}' role='img' aria-label='volume e saldo por intervalo de ${per / 1000} s'>${s}</svg>`;
}

function renderPerfil(m) {
  const box = $("ch-perfil");
  let vp = m.volume_preco || [];
  if (!vp.length) return vazio(box, "sem volume processado ainda");
  // Bandas de LARGURA MONETÁRIA constante (5 passos de preço do ativo):
  // posição pelo preço (lacunas de preço ficam vazias), rótulo e unidade
  // identificados, e soma de volume/lados conferida antes de desenhar.
  const TICK = ATIVO.tick_micros; // r34: passo do ativo da sessão
  const BANDA = TICK * 5;         // 5 passos
  const mapa = new Map();
  let soma_tot = 0, soma_buy = 0, soma_sell = 0;
  for (const p of vp) {
    const k = Math.floor(p.preco_micros / BANDA);
    const e = mapa.get(k) || { k, tot_sats: 0, buy_sats: 0, sell_sats: 0 };
    e.tot_sats += p.tot_sats;
    e.buy_sats += p.buy_sats;
    e.sell_sats += p.sell_sats;
    mapa.set(k, e);
    soma_tot += p.tot_sats;
    soma_buy += p.buy_sats;
    soma_sell += p.sell_sats;
  }
  const bandas = [...mapa.values()].sort((a, b) => a.k - b.k);
  const stot = bandas.reduce((a, b) => a + b.tot_sats, 0);
  const sbuy = bandas.reduce((a, b) => a + b.buy_sats, 0);
  const ssell = bandas.reduce((a, b) => a + b.sell_sats, 0);
  if (stot !== soma_tot || sbuy !== soma_buy || ssell !== soma_sell) {
    return vazio(box, "perfil: soma das faixas divergente — dados não exibidos");
  }
  const [W, H] = dimGrafico(box, 620, 430);
  const PL = 84, PR = 14, PT = 26, PB = 26;
  const lo = bandas[0].k * BANDA;
  const hi = bandas[bandas.length - 1].k * BANDA + BANDA;
  const Y = (p) => PT + (hi - p) / (hi - lo) * (H - PT - PB);
  const rowH = BANDA / (hi - lo) * (H - PT - PB);
  const vmax = Math.max(1, ...bandas.map(p => p.tot_sats));
  let s = "";
  s += `<text x='${PL}' y='${PT - 12}' fill='${COR.eixo}' font-size='11'>` +
       `faixa de ${px(BANDA)} ${ATIVO.cotacao} (5 passos) · vol ${ATIVO.base} · ` +
       `■ compra ■ venda · máx ${(vmax / 1e8).toFixed(4)} ${ATIVO.base}</text>`;
  const passo = Math.max(1, Math.ceil(bandas.length / 8));
  for (let i = 0; i < bandas.length; i += passo) {
    const p = bandas[i];
    s += `<text x='${PL - 6}' y='${(Y(p.k * BANDA) + rowH / 2 + 4).toFixed(1)}' ` +
         `fill='${COR.eixo}' font-size='11' text-anchor='end'>${px(p.k * BANDA)}</text>`;
  }
  for (const p of bandas) {
    const y = Y(p.k * BANDA);
    const h = Math.max(1, rowH - 1);
    const wTot = p.tot_sats / vmax * (W - PL - PR);
    const wBuy = p.buy_sats / vmax * (W - PL - PR);
    const wSell = p.sell_sats / vmax * (W - PL - PR);
    s += `<rect x='${PL}' y='${y.toFixed(1)}' width='${wTot.toFixed(1)}' height='${h.toFixed(1)}' fill='#233041'/>`;
    s += `<rect x='${PL}' y='${y.toFixed(1)}' width='${wBuy.toFixed(1)}' height='${h.toFixed(1)}' fill='${COR.compra}'/>`;
    s += `<rect x='${(PL + wBuy).toFixed(1)}' y='${y.toFixed(1)}' width='${wSell.toFixed(1)}' height='${h.toFixed(1)}' fill='${COR.venda}'/>`;
  }
  box.innerHTML = `<svg viewBox='0 0 ${W} ${H}' role='img' aria-label='perfil de volume por preço'>${s}</svg>`;
}


// a visão escolhida no rodapé é a aba da fita (mesma chave de antes também)
if (prefsDe("fita").ler("visao", null) === null) prefsDe("fita").guardar("visao", fita_aba);
registrarFerramenta({ id: "fita", nome: "Times & Trades", arquivo: "ferramentas/fita.js", legada: "sec-fita",
  visoes: FITA_ABAS.map(([id, nome]) => ({ id, nome })),
  montar() {}, opcoes() {},
  atualizar() { const v = prefsDe("fita").ler("visao", fita_aba); if (v !== fita_aba) trocarAbaFita(v); } });
