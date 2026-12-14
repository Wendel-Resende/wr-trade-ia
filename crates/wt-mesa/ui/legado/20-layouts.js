// ---- r29: layouts guardados só neste computador (desde r54 com as telas)
const VISOES = ["tabelas", "graficos", "operacao", "footprint", "dom", "bt", "repouso"];
const LAYOUTS_PRONTOS = {
  "pronto: telas de fábrica": { telas: TELAS_FABRICA, tela: 0 },
  "pronto: mesa de operação": { telas: TELAS_FABRICA, tela: 2, marcas: true, calor: true },
};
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
           dom_passo: Number($("sel-dom-passo").value), ind: JSON.parse(JSON.stringify(ind)), v: 64 };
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
// r55: gerenciador de desktops: favorito (abre ao ligar), layout em uso e
// guardar sozinho nele
const CHAVE_FAVORITO = "wt-mesa.layout-favorito", CHAVE_AUTO = "wt-mesa.layout-auto";
let layout_em_uso = null;
const layoutPorNome = (n) => LAYOUTS_PRONTOS[n] || lerJson(CHAVE_LAYOUTS, {})[n];
function layoutDeAbertura() {
  const fav = lerJson(CHAVE_FAVORITO, null);
  if (typeof fav === "string" && layoutPorNome(fav)) { layout_em_uso = fav; return layoutPorNome(fav); }
  const u = lerJson(CHAVE_ULTIMO, null);
  // r64: o último guardado antes desta versão tinha as marcas ligadas por
  // padrão, não por escolha: o gráfico abre limpo
  if (u && typeof u === "object" && !(u.v >= 64)) delete u.marcas;
  return u;
}
function listarLayouts() {
  const sel = $("sel-layout"), guardados = lerJson(CHAVE_LAYOUTS, {}), fav = lerJson(CHAVE_FAVORITO, null);
  const nomes = [...Object.keys(LAYOUTS_PRONTOS), ...Object.keys(guardados).sort()];
  if (nomes.includes(fav)) nomes.splice(nomes.indexOf(fav), 1), nomes.unshift(fav);
  const antes = sel.value;
  sel.innerHTML = nomes.map(n => `<option value="${esc(n)}">${n === fav ? "★ " : ""}${esc(n)}</option>`).join("");
  if (nomes.includes(antes)) sel.value = antes;
  $("chk-layout-auto").checked = lerJson(CHAVE_AUTO, false) === true;
  $("layout-em-uso").textContent = layout_em_uso ? `em uso: ${layout_em_uso}` : "";
}
$("btn-layout-usar").onclick = async () => {
  const n = $("sel-layout").value;
  await aplicarLayout(layoutPorNome(n));
  layout_em_uso = n; listarLayouts();
};
function nomeLivre(base) {
  const g = lerJson(CHAVE_LAYOUTS, {});
  let n = base.slice(0, 40), k = 2;
  while (g[n] || LAYOUTS_PRONTOS[n]) n = `${base.slice(0, 34)} (${k++})`;
  return n;
}
$("btn-layout-duplicar").onclick = () => {
  const n = $("sel-layout").value, l = layoutPorNome(n);
  if (!l) return;
  const g = lerJson(CHAVE_LAYOUTS, {}), novo = nomeLivre(`${n.replace(/^pronto: /, "")} (cópia)`);
  g[novo] = clonar(l);
  guardarJson(CHAVE_LAYOUTS, g);
  listarLayouts(); $("sel-layout").value = novo;
};
$("btn-layout-renomear").onclick = () => {
  const n = $("sel-layout").value, novo = $("inp-layout").value.trim().slice(0, 40), g = lerJson(CHAVE_LAYOUTS, {});
  if (!(n in g) || !novo || novo === n || g[novo] || LAYOUTS_PRONTOS[novo]) return;
  g[novo] = g[n]; delete g[n];
  guardarJson(CHAVE_LAYOUTS, g);
  if (lerJson(CHAVE_FAVORITO, null) === n) guardarJson(CHAVE_FAVORITO, novo);
  if (layout_em_uso === n) layout_em_uso = novo;
  $("inp-layout").value = "";
  listarLayouts(); $("sel-layout").value = novo;
};
$("btn-layout-favorito").onclick = () => {
  const n = $("sel-layout").value;
  if (!layoutPorNome(n)) return;
  guardarJson(CHAVE_FAVORITO, lerJson(CHAVE_FAVORITO, null) === n ? null : n);
  listarLayouts();
};
$("chk-layout-auto").onchange = () => guardarJson(CHAVE_AUTO, $("chk-layout-auto").checked);
$("btn-layout-salvar").onclick = () => {
  const n = $("inp-layout").value.trim().slice(0, 40);
  if (!n || LAYOUTS_PRONTOS[n]) return;
  const g = lerJson(CHAVE_LAYOUTS, {});
  g[n] = layoutAtual();
  guardarJson(CHAVE_LAYOUTS, g);
  layout_em_uso = n;
  listarLayouts();
  $("sel-layout").value = n;
  $("inp-layout").value = "";
};
$("btn-layout-apagar").onclick = () => {
  const n = $("sel-layout").value, g = lerJson(CHAVE_LAYOUTS, {});
  if (!(n in g)) return;
  delete g[n];
  guardarJson(CHAVE_LAYOUTS, g);
  if (lerJson(CHAVE_FAVORITO, null) === n) guardarJson(CHAVE_FAVORITO, null);
  if (layout_em_uso === n) layout_em_uso = null;
  listarLayouts();
};
// o último layout usado é guardado sozinho (só quando muda)
let ultimo_guardado = "";
let layout_restaurado = false; // não sobrescrever o último antes de restaurá-lo
setInterval(() => {
  if (!layout_restaurado) return;
  const t = JSON.stringify(layoutAtual());
  if (t === ultimo_guardado) return;
  ultimo_guardado = t;
  guardarJson(CHAVE_ULTIMO, layoutAtual());
  // r55: guardar sozinho no layout em uso (os prontos não mudam)
  if (lerJson(CHAVE_AUTO, false) === true && layout_em_uso && !LAYOUTS_PRONTOS[layout_em_uso]) {
    const g = lerJson(CHAVE_LAYOUTS, {});
    if (layout_em_uso in g) { g[layout_em_uso] = layoutAtual(); guardarJson(CHAVE_LAYOUTS, g); }
  }
}, 2000);
listarLayouts();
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

