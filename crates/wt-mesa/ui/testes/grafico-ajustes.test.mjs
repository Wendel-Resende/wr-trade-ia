// Parte 2: estilo × periodicidade do gráfico guardados no desktop.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar } from "./apoio.mjs";

const c = carregar(["nucleo/desktops.js"]);
const ev = (x) => JSON.parse(JSON.stringify(avaliar(c, x)));

test("limparGrafico aceita estilo × periodicidade e corrige N", () => {
  assert.deepEqual(ev(`limparGrafico({ estilo: "candle", periodo: { tipo: "renko", n: 12 } })`), { estilo: "candle", periodo: { tipo: "renko", n: 12 } });
  assert.deepEqual(ev(`limparGrafico({ estilo: "barras", periodo: { tipo: "renko", n: 1 } })`), { estilo: "barras", periodo: { tipo: "renko", n: 2 } });
  assert.deepEqual(ev(`limparGrafico({ estilo: "linha", periodo: { tipo: "range", passos: 10 } })`), { estilo: "linha", periodo: { tipo: "range", passos: 10 } });
  assert.deepEqual(ev(`limparGrafico({ estilo: "candle", periodo: { tipo: "tempo" } })`), { estilo: "candle", periodo: { tipo: "tempo" } });
});

test("limparGrafico recusa estilo, tipo e N inválidos", () => {
  assert.equal(avaliar(c, `limparGrafico({ estilo: "kagi", periodo: { tipo: "tempo" } })`), null);
  assert.equal(avaliar(c, `limparGrafico({ estilo: "candle", periodo: { tipo: "renko", n: "x" } })`), null);
  assert.equal(avaliar(c, `limparGrafico({ estilo: "candle", periodo: { tipo: "renko", n: 100001 } })`), null);
  assert.equal(avaliar(c, `limparGrafico({ estilo: "candle", periodo: { tipo: "tick" } })`), null);
  assert.equal(avaliar(c, `limparGrafico(null)`), null);
});

test("migra_saldo_e_tipo_padrao: saldo embaixo vira o indicador; sem grafico fica sem", () => {
  const a = ev(`limparAjustes({ periodo: 60000, saldo: true, ind: [{ tipo: "mme", n: 9, cor: "#c678dd" }] })`);
  assert.equal(a.saldo, undefined);
  assert.deepEqual(a.ind.map(x => x.tipo), ["mme", "saldoacum"]);
  assert.equal(a.grafico, undefined, "sem grafico = Candle no período de tempo");
  const b = ev(`limparAjustes({ saldo: true, ind: [{ tipo: "saldoacum", cor: "#fff" }] })`);
  assert.equal(b.ind.filter(x => x.tipo === "saldoacum").length, 1, "não duplica");
  assert.equal(ev(`limparAjustes({ saldo: false })`).ind, undefined);
});

test("ajustes com grafico sobrevivem a sincronizar", () => {
  avaliar(c, `globalThis.__e = fixarAjustes(estadoFabrica(), "operacao", { grafico: { estilo: "candle", periodo: { tipo: "renko", n: 12 } } })`);
  const { telas, i } = ev("paraTelas(__e)");
  const r = ev(`sincronizar(__e, ${JSON.stringify(telas)}, ${i}, { grafico: { estilo: "candle", periodo: { tipo: "renko", n: 12 } } })`);
  assert.deepEqual(r.estado.desktops[0].ajustes.grafico, { estilo: "candle", periodo: { tipo: "renko", n: 12 } });
  assert.equal(r.estado.desktops[0].fabrica, true, "mesmo ajuste = sem cópia");
});
