// Parte 2: janela de indicadores (escolher um ou mais, mesmo tipo repetido, limite).
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

test("adicionar, repetir tipo, limite e validação dos guardados", () => {
  const c = carregar(ORDEM_SCRIPTS);
  assert.doesNotThrow(() => avaliar(c, "abrirJanelaInd(); fecharJanelaInd()"));
  avaliar(c, "ind = []");
  assert.equal(avaliar(c, `adicionarIndicador("keltner")`), true);
  const k = JSON.parse(avaliar(c, "JSON.stringify(ind[0])"));
  assert.deepEqual({ ...k, cor: undefined }, { tipo: "keltner", cor: undefined, n: 20, media: "exp", mult: 1, base: "amplitude", atr: 10, meio: false });
  assert.equal(avaliar(c, `adicionarIndicador("keltner")`), true, "o mesmo tipo pode entrar de novo");
  assert.equal(avaliar(c, `adicionarIndicador("kagi")`), false);
  for (let i = 0; i < 10; i++) avaliar(c, `adicionarIndicador("mme")`);
  assert.equal(avaliar(c, "ind.length"), 12);
  assert.equal(avaliar(c, `adicionarIndicador("hilo")`), false, "13º recusado");
  const lim = JSON.parse(avaliar(c, `JSON.stringify(limparInd([{ tipo: "keltner", n: 1, mult: 99, media: "x", base: "atr", meio: true }, { tipo: "volagr", modo: "ambos" }, { tipo: "kagi" }]))`));
  assert.deepEqual(lim.map(x => x.tipo), ["keltner", "volagr"]);
  assert.equal(lim[0].n, 20, "fora do limite volta ao padrão");
  assert.equal(lim[0].mult, 1);
  assert.equal(lim[0].media, "exp");
  assert.equal(lim[0].base, "atr");
  assert.equal(lim[0].meio, true);
  assert.equal(lim[1].modo, "ambos");
});

test("rótulos no estilo do Tryd", () => {
  const c = carregar(ORDEM_SCRIPTS);
  assert.equal(avaliar(c, `indRotulo(novoIndicador("keltner", "#fff"))`), "Keltner Channels E [20]");
  assert.equal(avaliar(c, `indRotulo(novoIndicador("hilo", "#fff"))`), "HiLo Activator [7]");
  assert.equal(avaliar(c, `indRotulo(novoIndicador("mme", "#fff"))`), "MME [9]");
});
