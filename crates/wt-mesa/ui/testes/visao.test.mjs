// --visao leva ao desktop de fábrica pelo id exato antes de uma cópia antiga
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

test("setVisao prefere o id exato à cópia", () => {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, `telas = [{ id: "operacao-meu", nome: "Operação", jan: [] }, { id: "operacao", nome: "Day Trade", jan: [] }]; tela_i = 0; setVisao("operacao")`);
  assert.equal(avaliar(c, "tela_i"), 1);
});

test("setVisao acha a cópia quando não há o de fábrica", () => {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, `telas = [{ id: "x", nome: "X", jan: [] }, { id: "operacao-meu", nome: "Day Trade", jan: [] }]; tela_i = 0; setVisao("operacao")`);
  assert.equal(avaliar(c, "tela_i"), 1);
});
