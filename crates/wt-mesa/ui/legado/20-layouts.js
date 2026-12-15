// ---- r29: layouts guardados só neste computador (desde r54 com as telas)
const VISOES = ["tabelas", "graficos", "operacao", "footprint", "dom", "bt", "repouso"];
const CHAVE_LAYOUTS = "wt-mesa.layouts", CHAVE_ULTIMO = "wt-mesa.layout-ultimo";
// r31/r64: gerenciador de indicadores (delegação: os dois lugares são
// redesenhados a cada mudança); o layout guarda a lista junto do resto
function indMudou(redesenharLista) {
  if (redesenharLista) renderIndLista();
  if (typeof publicarTela === "function") publicarTela();
  if (e_ultimo && vendoGraficos()) renderGraficos(e_ultimo);
}
document.addEventListener("click", (ev) => {
  const b = ev.target;
  if (!b || !b.closest) return;
  const host = b.closest("[data-ind-host]");
  if (!host) return;
  if (b.matches("[data-ind-add]")) {
    if (ind.length >= IND_MAX) return;
    const novo = indNovo(host.querySelector("[data-ind-tipo]").value);
    if (novo) { ind.push(novo); indMudou(true); }
  } else if (b.matches("[data-ind-rem]")) {
    const i = Number(b.closest("[data-ind-i]").dataset.indI);
    if (ind[i]) { ind.splice(i, 1); indMudou(true); }
  }
});
document.addEventListener("change", (ev) => {
  const c = ev.target;
  if (!c || !c.closest || !c.closest("[data-ind-host]")) return;
  const it = c.closest("[data-ind-i]");
  const x = it ? ind[Number(it.dataset.indI)] : null;
  if (!x) return;
  if (c.matches("[data-ind-n]")) {
    const n = Math.round(Number(c.value));
    if (n >= 2 && n <= 500) x.n = n;
  } else if (c.matches("[data-ind-k]")) {
    const k = Number(c.value);
    if (k >= 0.5 && k <= 5) x.k = k;
  } else if (c.matches("[data-ind-cor]")) {
    if (/^#[0-9a-fA-F]{6}$/.test(c.value)) x.cor = c.value.toLowerCase();
  } else return;
  indMudou(true);
});
renderIndLista();
function layoutAtual() {
  return { telas: clonar(telas), tela: tela_i, periodo: Number($("sel-periodo").value), marcas: marcas_on, calor: calor_on,
           dom_passo: Number($("sel-dom-passo").value), ind: JSON.parse(JSON.stringify(ind)), saldo: $("chk-candles-saldo").checked,
           grafico: typeof graficoAtual === "function" ? graficoAtual() : undefined, v: 64 };
}
// confere cada campo; o que não for válido fica como está
function limparLayout(l) {
  if (!l || typeof l !== "object") return null;
  const ok = {};
  if (VISOES.includes(l.visao)) ok.visao = l.visao;
  if ([1000, 5000, 15000, 60000, 300000].includes(l.periodo)) ok.periodo = l.periodo;
  if (typeof l.marcas === "boolean") ok.marcas = l.marcas;
  if (typeof l.calor === "boolean") ok.calor = l.calor;
  if ([1, 10, 100, 1000].includes(l.dom_passo)) ok.dom_passo = l.dom_passo;
  if (typeof l.saldo === "boolean") ok.saldo = l.saldo;
  const g = limparGrafico(l.grafico);
  if (g) ok.grafico = g;
  // layout de antes das telas: os painéis de cima não valem mais
  const t = limparTelas(l.telas);
  if (t) { ok.telas = t; ok.tela = Number.isInteger(l.tela) && l.tela >= 0 && l.tela < t.length ? l.tela : 0; }
  const i = limparInd(l.ind);
  if (i) ok.ind = i;
  return ok;
}
async function aplicarLayout(bruto) {
  const l = limparLayout(bruto);
  if (!l) return;
  if (l.telas) { telas = clonar(l.telas); tela_i = l.tela; mudouTela(); sincronizarSoltas(true); }
  if (l.ind) aplicarInd(l.ind);
  if (l.saldo !== undefined) { $("chk-candles-saldo").checked = l.saldo; mostrarSaldoCandles(); }
  // parte 2: sem gráfico guardado = candle no período de tempo
  if (typeof aplicarGrafico === "function") await aplicarGrafico(l.grafico || null);
  if (l.marcas !== undefined && l.marcas !== marcas_on) $("btn-marcas").onclick();
  if (l.calor !== undefined && l.calor !== calor_on) await $("btn-calor").onclick();
  if (l.periodo && String(l.periodo) !== $("sel-periodo").value) {
    $("sel-periodo").value = String(l.periodo);
    await $("sel-periodo").onchange();
  }
  if (l.dom_passo && String(l.dom_passo) !== $("sel-dom-passo").value) {
    $("sel-dom-passo").value = String(l.dom_passo);
    await $("sel-dom-passo").onchange();
  }
  if (l.visao && !l.telas) setVisao(l.visao);
}
// ---- parte 1: desktops do usuário. Cada desktop é uma tela com janelas e
// os próprios ajustes (período, marcas, calor, DOM, indicadores). Toda
// mudança é guardada sozinha; mexer num de fábrica cria uma cópia com o
// mesmo nome. A janela solta nunca grava: quem manda é a principal.
const CHAVE_DESKTOPS = "wt-mesa.desktops", CHAVE_FAVORITO = "wt-mesa.layout-favorito";
let DESK = estadoFabrica();
let layout_restaurado = false; // não sobrescrever antes de restaurar
function abrirDesktops() {
  const v = lerJson(CHAVE_DESKTOPS, null);
  if (v) return (DESK = limparEstado(v, limparTelas));
  // primeira abertura nesta versão: telas e layouts antigos vão para o backup
  for (const k of [CHAVE_ULTIMO, CHAVE_LAYOUTS]) {
    const bruto = localStorage.getItem(k);
    if (bruto !== null && localStorage.getItem(k + ".v1-backup") === null) localStorage.setItem(k + ".v1-backup", bruto);
  }
  const u = lerJson(CHAVE_ULTIMO, null);
  // r64: o último guardado antes dessa versão tinha as marcas ligadas por padrão
  if (u && typeof u === "object" && !(u.v >= 64)) delete u.marcas;
  DESK = migrarV1(u, limparTelas);
  guardarJson(CHAVE_DESKTOPS, DESK);
  return DESK;
}
const ajustesAtuais = () => { const l = layoutAtual(); return { periodo: l.periodo, marcas: l.marcas, calor: l.calor, dom_passo: l.dom_passo, ind: l.ind, saldo: l.saldo, grafico: l.grafico }; };
const desktopAberto = () => DESK.desktops.find(d => d.id === (telaAtual() || {}).id);
// guarda o que mudou nas telas; desktop de fábrica mexido ganha id de cópia
function salvarDesktops() {
  if (SOLTA || !layout_restaurado || aplicando_ajustes) return;
  const r = sincronizar(DESK, telas, tela_i, ajustesAtuais());
  for (const t of telas) if (r.renomeados[t.id]) t.id = r.renomeados[t.id];
  const antes = JSON.stringify(DESK), depois = JSON.stringify(r.estado);
  DESK = r.estado;
  if (antes !== depois) { guardarJson(CHAVE_DESKTOPS, DESK); listarDesktops(); desenharAbas(); renderStatus(e_ultimo); }
}
// abrir um desktop aplica os ajustes dele; o que valer depois de aplicar é
// fixado sem criar cópia (abrir não é mexer)
// aberturas seguidas (teclas 1 a 9): só a última fixa os ajustes e libera a trava
let aplicando_ajustes = false, abertura_n = 0;
async function abrirAjustesDoDesktop() {
  const d = desktopAberto();
  if (!d || SOLTA) return;
  const g = ++abertura_n;
  aplicando_ajustes = true;
  try { await aplicarLayout(clonar(d.ajustes)); }
  finally { if (g === abertura_n) aplicando_ajustes = false; }
  if (g !== abertura_n) return;
  DESK = fixarAjustes(DESK, d.id, ajustesAtuais());
  listarDesktops();
}
async function aplicarDesktops(estado) {
  DESK = estado;
  const fav = lerJson(CHAVE_FAVORITO, null);
  if (typeof fav === "string" && DESK.desktops.some(d => d.id === fav)) DESK.ativo = fav;
  const p = paraTelas(DESK);
  telas = p.telas; tela_i = p.i; mudouTela(); sincronizarSoltas(true);
  await abrirAjustesDoDesktop();
}
async function voltarAosDeFabrica() {
  salvarDesktops();
  await aplicarDesktops(voltarFabrica(DESK));
  guardarJson(CHAVE_DESKTOPS, DESK);
  listarDesktops();
}
function listarDesktops() {
  const sel = $("sel-layout"), imp = $("sel-importar");
  if (!sel || !imp) return;
  const fav = lerJson(CHAVE_FAVORITO, null), antes = sel.value;
  sel.innerHTML = DESK.desktops.map(d => `<option value="${esc(d.id)}">${d.id === fav ? "★ " : ""}${esc(d.nome)}${d.fabrica ? " (fábrica)" : ""}</option>`).join("");
  sel.value = DESK.desktops.some(d => d.id === antes) ? antes : DESK.ativo;
  const antigos = lerJson(CHAVE_LAYOUTS + ".v1-backup", null) || lerJson(CHAVE_LAYOUTS, {});
  const nomes = antigos && typeof antigos === "object" ? Object.keys(antigos).sort() : [];
  imp.innerHTML = nomes.length ? nomes.map(n => `<option value="${esc(n)}">${esc(n)}</option>`).join("") : "<option value=''>nenhum layout antigo</option>";
  const a = desktopAberto();
  $("layout-em-uso").textContent = a ? `aberto: ${a.nome}${a.fabrica ? " (fábrica)" : ""} · guardado sozinho` : "";
}
const idxDesktop = (id) => telas.findIndex(t => t.id === id);
$("btn-layout-usar").onclick = () => { const i = idxDesktop($("sel-layout").value); if (i >= 0) irTela(i); };
// salvar como: cópia do desktop aberto com outro nome, que passa a ser o aberto
function salvarComo(nome) {
  nome = String(nome || "").trim().slice(0, 40);
  const t = telaAtual();
  if (!nome || !t) return;
  salvarDesktops();
  const novo = clonar(t);
  novo.id = `d${Date.now() % 1e8}`;
  novo.nome = nomeUnico(telas.map(x => x.nome), nome);
  novo.soltas = [];
  telas.push(novo);
  irTela(telas.length - 1);
}
$("btn-layout-salvar").onclick = () => { salvarComo($("inp-layout").value); $("inp-layout").value = ""; };
$("btn-layout-duplicar").onclick = () => {
  const i = idxDesktop($("sel-layout").value);
  if (i < 0) return;
  if (i !== tela_i) irTela(i);
  salvarComo(`${telas[i].nome} (cópia)`);
};
$("btn-layout-renomear").onclick = () => {
  const i = idxDesktop($("sel-layout").value), novo = $("inp-layout").value.trim().slice(0, 40);
  if (i < 0 || !novo) return;
  telas[i].nome = nomeUnico(telas.filter((_, k) => k !== i).map(x => x.nome), novo);
  $("inp-layout").value = "";
  salvarDesktops();
};
$("btn-layout-favorito").onclick = () => {
  const id = $("sel-layout").value;
  guardarJson(CHAVE_FAVORITO, lerJson(CHAVE_FAVORITO, null) === id ? null : id);
  listarDesktops();
};
$("btn-layout-apagar").onclick = () => {
  const b = $("btn-layout-apagar"), i = idxDesktop($("sel-layout").value);
  if (i < 0 || telas.length < 2) return;
  if (b.dataset.conf !== "1") {
    b.dataset.conf = "1"; b.textContent = "clique de novo para apagar";
    setTimeout(() => { b.dataset.conf = ""; b.textContent = "apagar"; }, 3000);
    return;
  }
  b.dataset.conf = ""; b.textContent = "apagar";
  apagarDesktop(i);
};
$("btn-importar").onclick = () => {
  const n = $("sel-importar").value, antigos = lerJson(CHAVE_LAYOUTS + ".v1-backup", null) || lerJson(CHAVE_LAYOUTS, {});
  if (!n || !antigos || !antigos[n]) return;
  salvarDesktops();
  const e = importarLayout(DESK, antigos[n], limparTelas);
  const novos = e.desktops.slice(DESK.desktops.length);
  if (!novos.length) return;
  DESK = e;
  for (const d of novos) telas.push(Object.assign({ id: d.id }, clonar({ nome: d.nome, jan: d.jan, max: d.max, soltas: [], travada: d.travada })));
  guardarJson(CHAVE_DESKTOPS, DESK);
  irTela(idxDesktop(novos[0].id));
};
$("btn-salvar-como").onclick = () => { $("det-layout").open = true; $("inp-layout").focus(); };
setInterval(salvarDesktops, 2000);
listarDesktops();
desenharTela();
$("btn-zoom+").onclick = () => zoomPor(0.5); // + aproxima
$("btn-zoom-").onclick = () => zoomPor(2);    // − afasta
$("btn-fim").onclick = () => irAoFim();

// roda do mouse = zoom no instante sob o cursor; arrasto = deslocamento
// horizontal. Ambos chamam as MESMAS funções nomedadas dos botões.
function ligarNavegacao(id, W0, PL, PR) {
  const box = $(id);
  let W = W0; // largura do último desenho (escala 1:1 com a caixa)
  const largura = () => { W = DIM[id] || W0; };
  // navegação sobre painel OCULTO (visão outra) tem rect zero: o evento
  // não pode calcular ms fracionado/infinito — ignorado sem efeito
  const rectOk = (r) => r.width > 0 && r.height > 0;
  box.addEventListener("wheel", (ev) => {
    ev.preventDefault();
    largura();
    const r = box.getBoundingClientRect();
    if (!rectOk(r)) return;
    const frac = Math.min(Math.max((ev.clientX - r.left - PL / W * r.width)
      / ((W - PL - PR) / W * r.width), 0), 1);
    const tr = trechoAtual(e_ultimo);
    if (!tr) return;
    const t = tr[0] + frac * (tr[1] - tr[0]);
    const f = ev.deltaY < 0 ? 0.7 : 1.4;
    const e = e_ultimo, L = limitesGraficos(e);
    if (!L) return;
    const half = (tr[1] - tr[0]) / 2 * f;
    const span = Math.min(Math.max(half * 2, L.per), L.t1 - L.t0);
    view = [t - span * frac, t + span * (1 - frac)];
    clampView(L);
    if (vendoGraficos()) renderGraficos(e);
    atualizaZoomChip();
  }, { passive: false });
  let arrasto = null;
  box.addEventListener("mousedown", (ev) => {
    // desenhando, ou pegou um desenho com o cursor: clique não rola o gráfico
    if (id === "ch-candles" && (desenhoModo || pegarDesenho(ev))) return;
    const v = trechoAtual(e_ultimo);
    if (!v) return; // sem dados: arrasto protegido
    const r0 = box.getBoundingClientRect();
    if (!rectOk(r0)) return; // painel oculto: sem arrasto
    largura();
    arrasto = { x: ev.clientX, v };
  });
  addEventListener("mousemove", (ev) => {
    mouse_xy = { x: ev.clientX, y: ev.clientY };
    if (!arrasto || !arrasto.v) return; // arrasto sem dados protegido
    const r = box.getBoundingClientRect();
    if (!rectOk(r)) return; // painel oculto: sem deslocamento
    const span = arrasto.v[1] - arrasto.v[0];
    const ms = (ev.clientX - arrasto.x) / ((W - PL - PR) / W * r.width) * span;
    view = [arrasto.v[0] - ms, arrasto.v[1] - ms];
    const L = limitesGraficos(e_ultimo);
    if (L) clampView(L);
    if (vendoGraficos()) renderGraficos(e_ultimo);
    atualizaZoomChip();
  });
  addEventListener("mouseup", () => { arrasto = null; });
  box.addEventListener("mousemove", (ev) => {
    mouse_xy = { x: ev.clientX, y: ev.clientY };
    largura();
    const r = box.getBoundingClientRect();
    if (!rectOk(r)) return;
    const tr = trechoAtual(e_ultimo);
    if (!tr) return;
    const frac = Math.min(Math.max((ev.clientX - r.left - PL / W * r.width)
      / ((W - PL - PR) / W * r.width), 0), 1);
    tooltipEm(tr[0] + frac * (tr[1] - tr[0]));
  });
  box.addEventListener("mouseleave", esconderTooltip);
}
ligarNavegacao("ch-candles", 1000, EIXO_E, EIXO_D);
ligarNavegacao("ch-volliq", 620, 64, 10);

