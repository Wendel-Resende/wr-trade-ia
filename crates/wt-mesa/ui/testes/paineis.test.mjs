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

test("Cumulative Delta desenha um candle por barra visível", () => {
  const c = carregar(ORDEM_SCRIPTS);
  const barras = [[5, 1, 4, 5, 0], [1, 4, 1, 0, -3], [2, 2, 1, 2, 0]].map(([compra_sats, venda_sats, saldo_qtd_sats, delta_max_sats, delta_min_sats]) =>
    ({ compra_sats, venda_sats, saldo_qtd_sats, delta_max_sats, delta_min_sats, desconhecido_sats: 0 }));
  avaliar(c, `globalThis.__b = ${JSON.stringify(barras)}; COR = Object.assign({}, COR, { compra: "#00f", venda: "#f00", eixo: "#999" })`);
  const r = avaliar(c, `painelCumDelta(novoIndicador("cumdelta"), __b, i => i * 10, 0, 3, 100, 6)`);
  assert.deepEqual([...r.svg.matchAll(/<rect [^>]*fill='([^']+)'/g)].map(m => m[1]), ["#00f", "#f00", "#999"], "compra, venda e empate");
  assert.match(r.valor, /Abr .*Máx .*Mín .*Fch /);
  assert.ok(!/NaN|undefined/.test(r.svg));
  assert.equal(avaliar(c, `painelCumDelta(novoIndicador("cumdelta"), [{ compra_sats: 1, venda_sats: 0 }], i => i, 0, 1, 100, 6)`).svg, "");
  assert.equal(avaliar(c, `indRotulo(Object.assign(novoIndicador("cumdelta"), { modo: "barra" }))`), "Cumulative Delta (em cada barra)");
});

test("Cumulative Delta: só corpo por padrão, sombra como opção", () => {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, `globalThis.__b = [{ compra_sats: 5, venda_sats: 1, saldo_qtd_sats: 4, delta_max_sats: 5, delta_min_sats: -90, desconhecido_sats: 0 }]`);
  const faixa = (s) => JSON.parse(avaliar(c, `JSON.stringify((({ lo, hi }) => [lo, hi])(painelCumDelta(Object.assign(novoIndicador("cumdelta"), { sombra: ${s} }), __b, i => i, 0, 1, 100, 6)))`));
  assert.equal(avaliar(c, `novoIndicador("cumdelta").sombra`), false);
  assert.deepEqual(faixa(false), [0, 4]);
  assert.deepEqual(faixa(true), [-90, 5]);
});

test("Histograma: colunas para cima na cor do lado e escala com o valor atual", () => {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, `COR = Object.assign({}, COR, { compra: "#00f", venda: "#f00", eixo: "#999" });
    globalThis.__b = [[3e8, 0], [2e8, 0], [0, 4e8]].map(([compra_sats, venda_sats]) => ({ compra_sats, venda_sats, desconhecido_sats: 0 }));
    globalThis.__r = painelHistograma(novoIndicador("histagr"), __b, i => i * 10 + 5, 0, 3, 100, 6)`);
  const cols = [...avaliar(c, "__r.svg").matchAll(/<rect [^>]*height='([^']+)' fill='([^']+)'/g)].map(m => [Math.round(m[1]), m[2]]);
  assert.deepEqual(cols.map(x => x[1]), ["#00f", "#00f", "#f00"]);
  assert.ok(cols[1][0] > cols[2][0] && cols[2][0] > cols[0][0], "5 > 4 > 3");
  assert.match(avaliar(c, "__r.valor"), /^4 .*\(venda\)/);
  assert.match(avaliar(c, "escalaPainel(__r, 500, 60, 100)"), />4,00</);
  assert.deepEqual(JSON.parse(avaliar(c, "JSON.stringify([qtdEscala(-10193e8), qtdEscala(3.5e8), qtdEscala(3120000)])")), ["-10,19k", "3,50", "0,0312"]);
  assert.equal(avaliar(c, `painelHistograma(novoIndicador("histagr"), [], i => i, 0, 0, 100, 6).valor`), "—");
});

test("vários painéis dividem a altura e não cobrem o gráfico", () => {
  const c = carregar(ORDEM_SCRIPTS);
  const h = (j, n) => avaliar(c, `alturaPainel(${j}, ${n})`);
  assert.equal(h(439, 1), 88, "um painel: 20% da janela");
  for (const n of [1, 2, 3, 4]) assert.ok(n * (h(439, n) + 18) + 150 <= 439, `${n} painéis cabem`);
  assert.equal(h(300, 12), 30, "mínimo");
});

test("sem saldo acumulado embaixo antigo: a caixa saiu", () => {
  const c = carregar(ORDEM_SCRIPTS);
  assert.equal(avaliar(c, "typeof saldoCandlesLigado"), "undefined");
});
