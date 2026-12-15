// Times & Trades no visual novo: agressor em texto colorido e abas como visões.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const c = carregar(ORDEM_SCRIPTS);

test("classeAgressor: compra, venda e desconhecido", () => {
  assert.equal(avaliar(c, `classeAgressor("buy")`), "cC");
  assert.equal(avaliar(c, `classeAgressor("sell")`), "cV");
  assert.equal(avaliar(c, `classeAgressor(null)`), "cU");
  assert.equal(avaliar(c, `classeAgressor("unknown")`), "cU");
});

test("Times & Trades se registra no próprio arquivo, com as abas como visões", () => {
  assert.equal(avaliar(c, "WT_FERRAMENTAS.fita.arquivo"), "ferramentas/fita.js");
  assert.equal(avaliar(c, "WT_FERRAMENTAS.fita.nome"), "Times & Trades");
  assert.deepEqual(avaliar(c, "WT_FERRAMENTAS.fita.visoes.map(v => v.id).join()"), avaliar(c, "FITA_ABAS.map(a => a[0]).join()"));
});

test("fita sem linha inteira pintada por padrão", () => {
  assert.equal(avaliar(c, "aparenciaPadrao().fitaLinha"), false);
});
