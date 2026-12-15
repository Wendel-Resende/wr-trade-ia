// Molde de janela (parte 1): toda janela da mesa tem o mesmo cabeçalho de
// uma linha (abas das ferramentas juntas ou o nome, ativo e variação, +,
// ⚙, ⇱/⇲, □, ✕), o corpo da ferramenta e, embaixo, só as visões da própria
// ferramenta (ex.: Negócios, Ordem Original). Usa o registro de ferramentas.
const CORPOS = {};
// preferências de cada ferramenta: wt-mesa.<id>.<chave>
function prefsDe(id) {
  return {
    ler: (k, padrao) => lerJson(`wt-mesa.${id}.${k}`, padrao),
    guardar: (k, v) => guardarJson(`wt-mesa.${id}.${k}`, v),
  };
}
function ctxFerramenta(id) {
  return { id, invoke, ativo: () => ATIVO, estado: () => e_ultimo, prefs: prefsDe(id),
           redesenhar: () => { const f = WT_FERRAMENTAS[id]; if (f && e_ultimo) f.atualizar(e_ultimo, ctxFerramenta(id)); } };
}
// corpo da ferramenta: a seção antiga (adaptador) ou um elemento próprio,
// montado uma vez e reaproveitado a cada redesenho das janelas
function corpoDe(id) {
  const f = WT_FERRAMENTAS[id];
  if (!f) return null;
  if (f.legada) return document.getElementById(f.legada);
  if (!CORPOS[id]) {
    const el = document.createElement("section");
    el.id = `ferr-${id}`;
    el.className = `ferr ferr-${id}`;
    const op = document.createElement("div");
    op.className = "jan-opcoes cfg";
    const corpo = document.createElement("div");
    corpo.className = "ferr-corpo";
    el.append(op, corpo);
    f.montar(corpo, ctxFerramenta(id));
    if (f.opcoes) f.opcoes(op, ctxFerramenta(id));
    CORPOS[id] = el;
  }
  return CORPOS[id];
}
const temOpcoes = (p) => !!(WT_FERRAMENTAS[p] && WT_FERRAMENTAS[p].opcoes) || PAINEL_COM_CFG.includes(p);
const visaoDe = (p) => {
  const f = WT_FERRAMENTAS[p];
  if (!f || !f.visoes || !f.visoes.length) return null;
  const v = prefsDe(p).ler("visao", f.visoes[0].id);
  return f.visoes.some(x => x.id === v) ? v : f.visoes[0].id;
};
function montarJanela(j, i, t) {
  const el = document.createElement("div");
  el.className = "janela"; el.dataset.j = String(i); el.dataset.ativa = j.ativa;
  const nome = (p) => (WT_FERRAMENTAS[p] || {}).nome || CATALOGO[p][1];
  // ferramentas juntas na janela: abas no cabeçalho; uma só: o nome
  const titulo = j.abas.length > 1
    ? `<div class="jan-abas">${j.abas.map(p => `<button class="jan-aba${p === j.ativa ? " ativa" : ""}" draggable="true" data-p="${p}" role="tab" title="${esc(nome(p))}: arraste para outra janela ou para um espaço da tela">${esc(nome(p))}<span class="x" data-x="${p}" title="tirar esta ferramenta da tela">×</span></button>`).join("")}</div>`
    : `<span class="jan-tit" data-p="${j.ativa}">${esc(nome(j.ativa))}</span>`;
  const semAtivo = PAINEL_SEM_ATIVO.includes(j.ativa) || (WT_FERRAMENTAS[j.ativa] || {}).semAtivo;
  const chip = semAtivo ? "" : `<span class="jan-ativo" title="ativo da sessão e variação desde o primeiro negócio da sessão">${chipAtivoHtml()}</span>`;
  const mais = `<button data-a="mais" class="jan-mais" title="pôr outra ferramenta nesta janela, como aba">+</button>`;
  const esp = j.abas.length > 1 ? "" : `<span class="jan-esp"></span>`;
  const cfg = temOpcoes(j.ativa) ? `<button data-a="cfg" class="cfg-bt${cfg_ab[j.ativa] ? " on" : ""}" title="opções desta ferramenta">⚙</button>` : "";
  const botoes = SOLTA ? `<button data-a="prender" title="prender de volta na janela principal">⇲</button>` :
    `<button data-a="soltar" title="soltar em janela própria, para levar a outro monitor">⇱</button>` +
    `<button data-a="max" title="${t.max === i ? "voltar ao tamanho" : "maximizar"}">${t.max === i ? "❐" : "□"}</button>` +
    `<button data-a="fechar" title="fechar a janela (as ferramentas dela saem desta tela; dá para reabrir no menu Janela)">×</button>`;
  const f = WT_FERRAMENTAS[j.ativa], v = visaoDe(j.ativa);
  const rodape = v ? `<div class="jan-rodape jan-visoes" role="tablist">${f.visoes.map(x =>
    `<button class="jan-visao${x.id === v ? " ativa" : ""}" data-visao="${esc(x.id)}" role="tab">${esc(x.nome)}</button>`).join("")}</div>` : "";
  el.innerHTML = `<div class="jan-barra" title="arraste para mover; duplo clique maximiza">${titulo}${chip}${mais}${esp}${cfg}${botoes}</div>` +
    rodape + ALCAS.map(d => `<div class="alca" data-dir="${d}"></div>`).join("");
  const sec = corpoDe(j.ativa);
  sec.classList.add("jan-corpo");
  sec.classList.toggle("cfg-aberta", !!cfg_ab[j.ativa]);
  sec.classList.toggle("graf", GRAFICOS.includes(j.ativa));
  el.insertBefore(sec, el.children[1]);
  if (PAINEL_COM_COT.includes(j.ativa)) {
    const fx = document.createElement("div");
    fx.className = "faixa-cot"; fx.innerHTML = faixaCotHtml();
    el.insertBefore(fx, sec);
  }
  return el;
}
// troca de visão no rodapé: guarda a escolha e redesenha a ferramenta
document.addEventListener("click", (ev) => {
  const b = ev.target && ev.target.closest && ev.target.closest("[data-visao]");
  if (!b) return;
  const jan = b.closest(".janela"), p = jan && jan.dataset.ativa;
  if (!p || !WT_FERRAMENTAS[p]) return;
  prefsDe(p).guardar("visao", b.dataset.visao);
  jan.querySelectorAll("[data-visao]").forEach(x => x.classList.toggle("ativa", x === b));
  ctxFerramenta(p).redesenhar();
});
