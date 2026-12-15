// Achados do usuário no 12R do BTC: tijolo de salto cheio (como no Tryd),
// tamanho do tijolo em preço, aviso de N pequeno e hora com segundos.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const c = carregar(ORDEM_SCRIPTS);

test("tijolo de salto é desenhado cheio, como no Tryd", () => {
  const svg = avaliar(c, `barraSvg("candle", 10, 4, { o: 1, h: 2, l: 0, c: 2, salto: true }, p => p * 10, "#00ff00")`);
  assert.match(svg, /fill='#00ff00'/);
  assert.doesNotMatch(svg, /fill='none'/);
});

test("tamanho do tijolo em preço: corpo (N − 1) passos", () => {
  avaliar(c, "ATIVO.tick_micros = 10000");
  assert.equal(avaliar(c, "corpoRenko(12)"), 110000);
  assert.equal(avaliar(c, "corpoRenko(1)"), 10000, "1R vira 2R");
});

test("tamanhos prontos conforme o passo do ativo", () => {
  const esc = (preco, tick) => avaliar(c, `escalaDoAtivo(${preco * 1e6}, ${tick * 1e6})`);
  assert.equal(esc(163700, 5), 1, "mini índice: 2R a 50R");
  assert.equal(esc(5500, 0.5), 1, "mini dólar");
  assert.equal(esc(47500, 0.01), 100, "BTC: 200R a 5000R");
  assert.equal(avaliar(c, "escalaDoAtivo(undefined, 10000)"), 1);
  const t = carregar(ORDEM_SCRIPTS);
  avaliar(t, `ajustarRenkoAoAtivo({ metricas: { velas: [{ c_micros: 47500e6 }] } })`);
  assert.ok(JSON.parse(avaliar(t, "JSON.stringify(renkoProntos())")).includes(1200));
  assert.match(avaliar(t, "opcoesRenko()"), /Renko 1200R \(11\.99\)/);
});

test("aviso quando a maioria dos tijolos é de salto", () => {
  const t = (s) => ({ salto: s });
  assert.match(avaliar(c, `avisoSaltos([t(true), t(true), t(false)].map(x => x))`.replace(/t\((true|false)\)/g, "{ salto: $1 }")), /aumente o N/);
  assert.equal(avaliar(c, `avisoSaltos([{ salto: false }, { salto: true }, { salto: false }])`), "");
  assert.equal(avaliar(c, `avisoSaltos([])`), "");
});

test("hora do eixo com segundos quando as barras cabem em poucos minutos", () => {
  assert.equal(avaliar(c, `rotuloHora(Date.UTC(2026, 11, 14, 1, 14, 5), 120000)`), "01:14:05");
  assert.equal(avaliar(c, `rotuloHora(Date.UTC(2026, 11, 14, 1, 14, 5), 3600000)`), "01:14");
});
