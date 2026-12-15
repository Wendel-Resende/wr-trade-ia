// Parte 2: indicadores desenhados — painéis embaixo do gráfico e linhas sobre o preço.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

test("um painel por indicador de painel visível; nenhum sem indicador", () => {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, "ind = []");
  assert.equal(avaliar(c, "paineisAtivos().length"), 0);
  avaliar(c, `ind = [novoIndicador("keltner", "#fff"), novoIndicador("volagr"), novoIndicador("saldoacum")]`);
  assert.deepEqual([...avaliar(c, "paineisAtivos().map(x => x.tipo)")], ["volagr", "saldoacum"]);
  avaliar(c, "ind[1].oculto = true");
  assert.deepEqual([...avaliar(c, "paineisAtivos().map(x => x.tipo)")], ["saldoacum"]);
});

test("Keltner e HiLo desenham linhas sobre o preço, só onde há valor", () => {
  const c = carregar(ORDEM_SCRIPTS);
  const barras = Array.from({ length: 30 }, (_, i) => ({ h: 110 + i, l: 100 + i, c: 105 + i, o: 104 + i }));
  avaliar(c, `globalThis.__b = ${JSON.stringify(barras)}`);
  const svgK = avaliar(c, `desenharIndPreco(novoIndicador("keltner", "#7fb3ff"), __b, i => i * 10, p => p, 0, 30, {})`);
  assert.match(svgK, /polyline/);
  assert.equal((svgK.match(/polyline/g) || []).length, 2, "só as duas bandas (meio desligado)");
  const svgH = avaliar(c, `desenharIndPreco(novoIndicador("hilo"), __b, i => i * 10, p => p, 0, 30, {})`);
  assert.match(svgH, /path|polyline|line/);
  assert.equal(avaliar(c, `desenharIndPreco(Object.assign(novoIndicador("keltner", "#fff"), { oculto: true }), __b, i => i, p => p, 0, 30, {})`), "");
});

test("sem saldo acumulado embaixo antigo: a caixa saiu", () => {
  const c = carregar(ORDEM_SCRIPTS);
  assert.equal(avaliar(c, "typeof saldoCandlesLigado"), "undefined");
});
