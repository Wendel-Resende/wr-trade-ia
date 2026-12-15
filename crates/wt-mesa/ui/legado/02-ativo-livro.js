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
// let (não const): os testes trocam por um espião
let invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args || {});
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
                 : texto && (texto.startsWith("final_captura") || texto.startsWith("só negócios")) ? "final"
                 : texto && (texto.startsWith("defasado")
                             || texto.startsWith("pausado")) ? "defasado"
                 : "ressinc");
}

// renderLivro: ferramentas/livro.js

