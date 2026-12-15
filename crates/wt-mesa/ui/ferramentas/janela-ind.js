// Janela de indicadores (parte 2), no modelo do Tryd: busca e categorias à
// esquerda; "Mais utilizados" ou a lista da categoria no centro; "No gráfico"
// à direita, com parâmetros, cor, esconder e remover. O gráfico abre sem
// indicador nenhum; o usuário escolhe um ou mais (o mesmo tipo pode repetir).
let janela_ind_cat = null, janela_ind_busca = "";

function adicionarIndicador(id) {
  if (ind.length >= IND_MAX) return false;
  const novo = novoIndicador(id, indCorLivre());
  if (!novo) return false;
  ind.push(novo);
  indMudou(true);
  return true;
}
function htmlParametro(x, k, p) {
  const v = x[k];
  if (p.opcoes) {
    const ops = Object.entries(p.opcoes).map(([val, nome]) =>
      `<option value="${esc(val)}"${String(v) === val ? " selected" : ""}>${esc(nome)}</option>`).join("");
    return `<label>${esc(p.nome)} <select data-ind-p="${k}">${ops}</select></label>`;
  }
  const passo = p.passo || (Number.isInteger(p.padrao) ? 1 : 0.1);
  return `<label>${esc(p.nome)} <input type="number" data-ind-p="${k}" min="${p.min}" max="${p.max}" step="${passo}" value="${v}"></label>`;
}
function renderJanelaInd() {
  const jan = document.getElementById("janela-ind");
  if (!jan || jan.hidden) return;
  const ids = janela_ind_busca ? buscarIndicadores(janela_ind_busca)
    : janela_ind_cat ? Object.keys(IND_CATALOGO).filter(id => IND_CATALOGO[id].categoria === janela_ind_cat)
    : Object.keys(IND_CATALOGO).filter(id => IND_CATALOGO[id].maisUsado);
  const titulo = janela_ind_busca ? `Busca: ${janela_ind_busca}` : janela_ind_cat || "Mais utilizados";
  // só categorias com indicador pronto (nada de item que não funciona)
  const cats = IND_CATEGORIAS.filter(c => Object.values(IND_CATALOGO).some(x => x.categoria === c));
  jan.querySelector(".ji-cats").innerHTML = [null, ...cats].map(c => {
    const n = c ? Object.values(IND_CATALOGO).filter(x => x.categoria === c).length : 0;
    return `<button data-ji-cat="${c || ""}" class="${(c || null) === janela_ind_cat && !janela_ind_busca ? "on" : ""}">${c ? `${esc(c)} (${n})` : "Início"}</button>`;
  }).join("");
  jan.querySelector(".ji-titulo").textContent = titulo;
  jan.querySelector(".ji-lista").innerHTML = ids.length ? ids.map(id => {
    const x = IND_CATALOGO[id];
    return `<button class="ji-cartao" data-ji-add="${id}" title="inserir no gráfico"${ind.length >= IND_MAX ? " disabled" : ""}>` +
      `<span class="ji-cat">${esc(x.categoria)}${x.lugar === "painel" ? " · painel embaixo" : ""}</span><b>${esc(x.nome)}</b></button>`;
  }).join("") : `<div class="ag-nota">Nada encontrado. Os outros indicadores de Tape Reading entram nas próximas entregas.</div>`;
  jan.querySelector(".ji-no-grafico").innerHTML = ind.length ? ind.map((x, i) => {
    const def = IND_CATALOGO[x.tipo];
    const params = Object.entries(def.params).map(([k, p]) => htmlParametro(x, k, p)).join("");
    return `<div class="ji-item${x.oculto ? " oculto" : ""}" data-ind-i="${i}">` +
      `<div class="ji-item-cab">${x.cor ? `<input type="color" data-ind-cor value="${x.cor}" title="cor">` : ""}` +
      `<b>${esc(indRotulo(x))}</b><span class="ji-esp"></span>` +
      `<button data-ind-olho title="${x.oculto ? "mostrar" : "esconder"}">${x.oculto ? "◌" : "👁"}</button>` +
      `<button data-ind-rem title="tirar do gráfico">✕</button></div>` +
      (params ? `<div class="ji-params">${params}</div>` : "") + `</div>`;
  }).join("") : `<div class="ag-nota">Nenhum indicador no gráfico. Escolha um ou mais ao lado.</div>`;
  jan.querySelector(".ji-qtd").textContent = `${ind.length} de ${IND_MAX}`;
}
function montarJanelaInd() {
  let jan = document.getElementById("janela-ind");
  if (jan) return jan;
  jan = document.createElement("div");
  jan.id = "janela-ind";
  jan.hidden = true;
  jan.innerHTML = `<div class="ji-caixa" role="dialog" aria-label="Indicadores">
    <div class="ji-topo"><b>Indicadores</b><span class="ji-qtd"></span><span class="ji-esp"></span><button data-ji-fechar title="fechar (Esc)">✕</button></div>
    <div class="ji-corpo">
      <div class="ji-esq"><input type="search" class="ji-busca" placeholder="Buscar"><div class="ji-cats"></div></div>
      <div class="ji-centro"><div class="ji-titulo"></div><div class="ji-lista"></div></div>
      <div class="ji-dir"><div class="ji-titulo">No gráfico</div><div class="ji-no-grafico"></div>
        <div class="ag-nota">Calculados sobre as barras da periodicidade escolhida (tempo, Renko ou Range). Descrevem o que já aconteceu; não são previsão.</div></div>
    </div></div>`;
  document.body.appendChild(jan);
  jan.addEventListener("click", (ev) => {
    const b = ev.target.closest ? ev.target.closest("button") : null;
    if (ev.target === jan || (b && b.matches("[data-ji-fechar]"))) { fecharJanelaInd(); return; }
    if (!b) return;
    if (b.matches("[data-ji-cat]")) { janela_ind_cat = b.dataset.jiCat || null; janela_ind_busca = ""; jan.querySelector(".ji-busca").value = ""; renderJanelaInd(); }
    else if (b.matches("[data-ji-add]")) adicionarIndicador(b.dataset.jiAdd);
    else {
      const it = b.closest("[data-ind-i]"), i = it ? Number(it.dataset.indI) : -1;
      if (!ind[i]) return;
      if (b.matches("[data-ind-rem]")) { ind.splice(i, 1); indMudou(true); }
      else if (b.matches("[data-ind-olho]")) { if (ind[i].oculto) delete ind[i].oculto; else ind[i].oculto = true; indMudou(true); }
    }
  });
  jan.addEventListener("input", (ev) => {
    if (ev.target.matches(".ji-busca")) { janela_ind_busca = ev.target.value; renderJanelaInd(); }
  });
  jan.addEventListener("change", (ev) => {
    const c = ev.target, it = c.closest ? c.closest("[data-ind-i]") : null;
    const x = it ? ind[Number(it.dataset.indI)] : null;
    if (!x) return;
    if (c.matches("[data-ind-cor]")) { if (/^#[0-9a-fA-F]{6}$/.test(c.value)) x.cor = c.value.toLowerCase(); }
    else if (c.matches("[data-ind-p]")) {
      const k = c.dataset.indP, p = IND_CATALOGO[x.tipo].params[k];
      if (!p) return;
      const v = valorParametro(p, c.value);
      if (v !== undefined) x[k] = v;
    } else return;
    indMudou(true);
  });
  addEventListener("keydown", (ev) => { if (ev.key === "Escape" && !jan.hidden) fecharJanelaInd(); });
  return jan;
}
// valor digitado ou escolhido → valor do parâmetro, ou undefined se inválido
function valorParametro(p, bruto) {
  if (p.opcoes) {
    if (typeof p.padrao === "boolean") return bruto === true || bruto === "true" ? true : bruto === false || bruto === "false" ? false : undefined;
    return Object.hasOwn(p.opcoes, bruto) ? bruto : undefined;
  }
  const v = Number(bruto);
  if (!Number.isFinite(v) || v < p.min || v > p.max) return undefined;
  // sem passo declarado, padrão inteiro = parâmetro inteiro (períodos)
  if (p.passo === undefined && Number.isInteger(p.padrao) && !Number.isInteger(v)) return undefined;
  return v;
}
function abrirJanelaInd() {
  if (typeof document === "undefined" || !document.body) return;
  const jan = montarJanelaInd();
  jan.hidden = false;
  renderJanelaInd();
}
function fecharJanelaInd() {
  const jan = typeof document !== "undefined" ? document.getElementById("janela-ind") : null;
  if (jan) jan.hidden = true;
}
document.addEventListener("DOMContentLoaded", () => {
  for (const id of ["btn-ind", "btn-ind-menu"]) {
    const b = document.getElementById(id);
    if (b) b.addEventListener("click", abrirJanelaInd);
  }
});
