// Parte 2: estilo × periodicidade no gráfico (barras de cada periodicidade e comando do Renko).
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const E = {
  metricas: { velas: [{ ini_ms: 1000, o_micros: 10, h_micros: 12, l_micros: 9, c_micros: 11, vol_sats: 10, vol_buy_sats: 6, vol_sell_sats: 3, saldo_acum_sats: 3, parcial: false }] },
  renko: { n: 12, tijolos: [
    { ini_ms: 1, fim_ms: 2, o: 100, c: 110, max: 112, min: 98, alta: true, salto: false, parcial: false, compra_sats: 5, venda_sats: 1, desconhecido_sats: 0, saldo_acum_sats: 4 },
    { ini_ms: 3, fim_ms: 3, o: 111, c: 121, max: 121, min: 111, alta: true, salto: true, parcial: false, compra_sats: 0, venda_sats: 0, desconhecido_sats: 0, saldo_acum_sats: 4 },
    { ini_ms: 4, fim_ms: 5, o: 121, c: 119, max: 122, min: 118, alta: false, salto: false, parcial: true, compra_sats: 1, venda_sats: 2, desconhecido_sats: 0, saldo_acum_sats: 3 },
  ] },
  range: { passos: 10, velas: [{ ini_ms: 7, fim_ms: 8, o: 1, h: 3, l: 0, c: 2, compra_sats: 1, venda_sats: 1, desconhecido_sats: 0, parcial: true }] },
};

test("barrasDoTipo: velas no tempo, tijolos no Renko, barras no Range", () => {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, `globalThis.__E = ${JSON.stringify(E)}`);
  avaliar(c, `GRAF = { estilo: "candle", periodo: { tipo: "tempo" } }`);
  let r = JSON.parse(avaliar(c, "JSON.stringify(barrasDoTipo(__E))"));
  assert.equal(r.eixo, "tempo");
  assert.deepEqual(r.barras[0], { ini_ms: 1000, fim_ms: 1000, o: 10, h: 12, l: 9, c: 11, compra_sats: 6, venda_sats: 3, desconhecido_sats: 1, saldo_acum_sats: 3, parcial: false, salto: false });
  avaliar(c, `GRAF = { estilo: "candle", periodo: { tipo: "renko", n: 12 } }`);
  r = JSON.parse(avaliar(c, "JSON.stringify(barrasDoTipo(__E))"));
  assert.equal(r.eixo, "ordem");
  assert.deepEqual(r.barras.map(b => [b.o, b.h, b.l, b.c, b.salto, b.parcial]), [[100, 112, 98, 110, false, false], [111, 121, 111, 121, true, false], [121, 122, 118, 119, false, true]]);
  avaliar(c, `GRAF = { estilo: "linha", periodo: { tipo: "range", passos: 10 } }`);
  r = JSON.parse(avaliar(c, "JSON.stringify(barrasDoTipo(__E))"));
  assert.equal(r.eixo, "ordem");
  assert.deepEqual([r.barras[0].h, r.barras[0].l], [3, 0]);
  avaliar(c, `GRAF = { estilo: "candle", periodo: { tipo: "renko", n: 12 } }`);
  assert.deepEqual(JSON.parse(avaliar(c, "JSON.stringify(barrasDoTipo({}).barras)")), [], "sem Renko ainda: nada");
});

test("aplicarGrafico liga o Renko no motor (1R vira 2R) e desliga fora do Renko", async () => {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, `globalThis.__chamadas = []; invoke = async (cmd, a) => { __chamadas.push([cmd, a]); return {}; }`);
  await avaliar(c, `aplicarGrafico({ estilo: "candle", periodo: { tipo: "renko", n: 1 } })`);
  assert.deepEqual(JSON.parse(avaliar(c, "JSON.stringify(__chamadas)")), [["mesa_set_renko", { n: 2 }]]);
  assert.equal(avaliar(c, "graficoAtual().periodo.n"), 2);
  await avaliar(c, `__chamadas.length = 0; aplicarGrafico(null)`);
  assert.deepEqual(JSON.parse(avaliar(c, "JSON.stringify(__chamadas)")), [["mesa_set_renko", { n: 0 }]]);
  assert.deepEqual(JSON.parse(avaliar(c, "JSON.stringify(graficoAtual())")), { estilo: "candle", periodo: { tipo: "tempo" } });
  await avaliar(c, `__chamadas.length = 0; aplicarGrafico({ estilo: "barras", periodo: { tipo: "range", passos: 20 } })`);
  assert.deepEqual(JSON.parse(avaliar(c, "JSON.stringify(__chamadas)")), [["mesa_set_renko", { n: 0 }], ["mesa_set_range", { passos: 20 }]]);
});
