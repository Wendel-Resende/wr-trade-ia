// r34: ativo da sessão (símbolo, moedas, passo de preço). BTCUSDT até o
// primeiro estado; preços com as casas do passo, valores na cotação.
let ATIVO = { simbolo: "BTCUSDT", base: "BTC", cotacao: "USDT", tick_micros: 10000, casas_preco: 2 };
const COT_DOLAR = ["USDT", "FDUSD", "USDC", "TUSD"];
const px = (m) => (m / 1e6).toFixed(ATIVO.casas_preco);
const casasValor = () => COT_DOLAR.includes(ATIVO.cotacao) ? 2 : Math.max(2, ATIVO.casas_preco);
function aplicarAtivo(a) {
  if (!a || !a.simbolo) return;
  const trocou = ATIVO.simbolo !== a.simbolo;
  ATIVO = a;
  if (trocou && typeof carregarNiveis === "function" && typeof localStorage !== "undefined") carregarNiveis();
  if (trocou && typeof carregarDesenhos === "function" && typeof localStorage !== "undefined") carregarDesenhos();
  if (trocou && typeof lerPivot === "function" && typeof localStorage !== "undefined") { ALERTAS_PRECO = []; lerPivot(); }
  // filtro da fita em quantidade da base: o núcleo zera ao trocar de ativo
  if (trocou && document.getElementById) {
    for (const id of ["inp-fita-min", "inp-fita-realce"]) {
      const el = document.getElementById(id);
      if (el) el.value = "0";
    }
  }
  const troca = (cls, txt) => document.querySelectorAll(cls).forEach(el => {
    if (el.textContent !== txt) el.textContent = txt;
  });
  troca(".u-base", a.base);
  troca(".u-cot", a.cotacao);
  troca(".u-sim", a.simbolo);
  troca(".u-tick", px(a.tick_micros).replace(".", ","));
  // agrupamento do DOM: rótulo em preço = passos × passo do ativo
  document.querySelectorAll("#sel-dom-passo option").forEach(o => {
    const t = px(Number(o.value) * a.tick_micros).replace(".", ",");
    if (o.textContent !== t) o.textContent = t;
  });
  // B3: quantidade em contratos inteiros; cripto: fração da moeda base
  const q = document.getElementById ? document.getElementById("inp-sim-qtd") : null;
  if (q) {
    const b3 = a.mercado === "b3";
    const passo = b3 ? "1" : "0.001", minimo = b3 ? "1" : "0.00001";
    if (q.step !== passo) {
      q.step = passo; q.min = minimo;
      q.value = b3 ? "1" : "0.01";
    }
  }
}
const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args || {});
const $ = (id) => document.getElementById(id);

// Motivos como TEXTO LITERAL: nunca markup, nunca innerHTML.
function motivosPara(el, lista) {
  el.replaceChildren();
  for (const m of (lista || [])) {
    const li = document.createElement("li");
    li.textContent = m;
    el.appendChild(li);
  }
}

function badgeEstado(texto) {
  const el = $("estado");
  el.textContent = texto || "—";
  el.className = "badge " + (texto && texto.startsWith("valido") ? "valido"
                 : texto && texto.startsWith("final_captura") ? "final"
                 : texto && (texto.startsWith("defasado")
                             || texto.startsWith("pausado")) ? "defasado"
                 : "ressinc");
}

function renderLivro(q) {
  const t = $("livro");
  const profundidade = q.profundidade || {};
  const asks = (q.asks || []).slice().reverse(); // pior venda em cima, melhor embaixo
  const bids = q.bids || [];
  const maxQ = Math.max(1, ...(q.bids || []).map(x => x[1]), ...(q.asks || []).map(x => x[1]));
  let html = `<tr><th title='quantidade na base (${ATIVO.base})'>Qtde</th><th>Compra</th><th>Venda</th><th title='quantidade na base (${ATIVO.base})'>Qtde</th></tr>`;
  const lote = Number(($("inp-dom-lote") || {}).value) * 1e8 || 0;
  const q8 = (x) => `<td class='q${lote > 0 && x >= lote ? " grande" : ""}'>${qtdTxt((x / 1e8).toFixed(5))}</td>`;
  const n = Math.max(asks.length, bids.length);
  for (let i = 0; i < n; i++) {
    const a = asks[i], b = bids[i];
    html += "<tr>";
    const bi = bids[i], ai = (q.asks || [])[i]; // r65: lado a lado, melhor oferta na primeira linha
    html += bi ? q8(bi[1]) + `<td class='p bid${i === 0 ? " topo" : ""}'>${px(bi[0])}</td>` : "<td></td><td></td>";
    html += ai ? `<td class='p ask${i === 0 ? " topo" : ""}'>${px(ai[0])}</td>` + q8(ai[1]) : "<td></td><td></td>";
    void a; void b;
    html += "</tr>";
  }
  if (q.spread_micros !== null && q.spread_micros !== undefined) {
    html += `<tr class='spread-row'><td colspan='4'>spread ${px(q.spread_micros)} ${ATIVO.cotacao}`
         + ` · níveis ${profundidade.compra_niveis ?? "?"} compra / ${profundidade.venda_niveis ?? "?"} venda`
         + ` · uid ${q.ultimo_update_id ?? "n/d"}</td></tr>`;
  }
  t.innerHTML = html;
}

