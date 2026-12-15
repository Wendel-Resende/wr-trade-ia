// Zoom do gráfico: botões, teclas e roda nas três periodicidades; poucas
// barras não são esticadas; o gráfico segue o preço depois do zoom.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const j = (c, x) => JSON.parse(avaliar(c, `JSON.stringify(${x})`));
const tempo = (n) => ({ metricas: { periodo_ms: 1000, velas: Array.from({ length: n }, (_, i) => ({ ini_ms: i * 1000 })) } });
function mesa(e, periodo = { tipo: "tempo" }) {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, `e_ultimo = ${JSON.stringify(e)}; view = null; GRAF = { estilo: "candle", periodo: ${JSON.stringify(periodo)} }`);
  return c;
}

test("Renko e Range: − mostra mais barras e + mostra menos", () => {
  for (const p of [{ tipo: "renko", n: 12 }, { tipo: "range", passos: 10 }]) {
    const c = mesa(tempo(500), p);
    avaliar(c, "ORD.total = 1000; zoomPor(2)");
    assert.equal(avaliar(c, "ORD.visiveis"), 240, p.tipo);
    avaliar(c, "zoomPor(0.5); zoomPor(0.5)");
    assert.equal(avaliar(c, "ORD.visiveis"), 60, p.tipo);
  }
});

test("poucas barras no Renko ficam do tamanho normal, encostadas à direita", () => {
  const c = mesa(tempo(5));
  const v = j(c, "janelaOrdem(9, 120, 0)");
  assert.deepEqual(v, { vis: 120, desloc: 0, ini: 0, fim: 9, vazio: 111 });
  assert.deepEqual(j(c, "janelaOrdem(500, 120, 30)"), { vis: 120, desloc: 30, ini: 350, fim: 470, vazio: 0 });
  assert.equal(j(c, "janelaOrdem(500, 120, 9999)").ini, 0, "arrasto para no começo");
  assert.equal(j(c, "janelaOrdem(9, 2000, 0)").vis, 300, "limite do afastar");
});

test("tempo: poucas velas não são esticadas e o afastar funciona", () => {
  const c = mesa(tempo(4));
  assert.deepEqual(j(c, "trechoAtual(e_ultimo)"), [4000 - 120000, 4000]);
  avaliar(c, "zoomPor(2)");
  assert.deepEqual(j(c, "trechoAtual(e_ultimo)"), [4000 - 240000, 4000]);
});

test("tempo: zoom no fim continua acompanhando o preço", () => {
  const c = mesa(tempo(500));
  avaliar(c, "zoomPor(2)");
  assert.equal(avaliar(c, "view"), null);
  assert.deepEqual(j(c, "trechoAtual(e_ultimo)"), [260000, 500000]);
  avaliar(c, `e_ultimo = ${JSON.stringify(tempo(510))}`);
  assert.deepEqual(j(c, "trechoAtual(e_ultimo)"), [270000, 510000], "andou junto");
});

test("tempo: no histórico o zoom é em torno do trecho e não passa do fim", () => {
  const c = mesa(tempo(500));
  avaliar(c, "view = [100000, 200000]; zoomPor(0.5)");
  assert.deepEqual(j(c, "view"), [125000, 175000]);
  avaliar(c, "view = [400000, 500000]; zoomPor(100)");
  assert.equal(j(c, "trechoAtual(e_ultimo)")[1], 500000);
});

test("escala de preço: afastar achata, aproximar alonga, ⇥ volta ao normal", () => {
  const c = mesa(tempo(500));
  assert.deepEqual(j(c, "faixaPreco(100, 200)"), [100, 200]);
  avaliar(c, "zoomPreco(2)");
  assert.deepEqual(j(c, "faixaPreco(100, 200)"), [50, 250]);
  avaliar(c, "for (let i = 0; i < 50; i++) zoomPreco(2)");
  assert.ok(Number.isFinite(j(c, "faixaPreco(100, 200)")[0]));
  avaliar(c, "ORD.desloc = 40; irAoFim()");
  assert.deepEqual(j(c, "faixaPreco(100, 200)"), [100, 200]);
  assert.equal(avaliar(c, "ORD.desloc"), 0);
});
