// Livro de ofertas no visual novo: visões Preços/Ofertas e aviso da fonte.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const c = carregar(ORDEM_SCRIPTS);

test("Livro se registra no próprio arquivo com as visões Preços e Ofertas", () => {
  assert.equal(avaliar(c, "WT_FERRAMENTAS.livro.arquivo"), "ferramentas/livro.js");
  assert.deepEqual(avaliar(c, "WT_FERRAMENTAS.livro.visoes.map(v => v.nome).join()"), "Preços,Ofertas");
});

test("visão por oferta diz qual fonte falta quando o livro não traz ofertas individuais", () => {
  const t = avaliar(c, `livroSemOfertas({ bids: [[1, 2]], asks: [[3, 4]] })`);
  assert.match(t, /ofertas individuais/);
  assert.match(t, /B3/);
  assert.equal(avaliar(c, `livroSemOfertas({ ofertas: { compra: [], venda: [] } })`), "");
});
