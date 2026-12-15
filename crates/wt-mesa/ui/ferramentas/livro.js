// Livro de ofertas (parte 1): por preço, compra à esquerda e venda à direita,
// melhor oferta na primeira linha; preço colorido só no texto. Visões no
// rodapé: Preços e Ofertas (por oferta, com corretora, só em fonte que traga
// ofertas individuais; a Binance não traz).
let livro_ultimo = null;
function livroSemOfertas(q) {
  return q && q.ofertas ? "" : "Visão por oferta: esta fonte não traz ofertas individuais nem corretora (só a B3, pelo provedor autorizado).";
}
function renderLivro(q) {
  const t = $("livro");
  livro_ultimo = q;
  // visão por oferta: só com fonte que traga ofertas individuais (B3)
  if (prefsDe("livro").ler("visao", "precos") === "ofertas") {
    const falta = livroSemOfertas(q);
    t.innerHTML = falta ? `<tr><td class='nd livro-falta'>${esc(falta)}</td></tr>` : "";
    return;
  }
  const profundidade = q.profundidade || {};
  const asks = (q.asks || []).slice().reverse(); // pior venda em cima, melhor embaixo
  const bids = q.bids || [];
  const maxQ = Math.max(1, ...(q.bids || []).map(x => x[1]), ...(q.asks || []).map(x => x[1]));
  let html = `<tr><th title='quantidade na base (${ATIVO.base})'>Qtd</th><th>Compra</th><th>Venda</th><th title='quantidade na base (${ATIVO.base})'>Qtd</th></tr>`;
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

registrarFerramenta({ id: "livro", nome: "Livro de ofertas", arquivo: "ferramentas/livro.js", legada: "sec-livro",
  visoes: [{ id: "precos", nome: "Preços" }, { id: "ofertas", nome: "Ofertas" }],
  montar() {}, atualizar() { if (livro_ultimo) renderLivro(livro_ultimo); } });
