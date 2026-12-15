// Achados da revisão final da parte 2.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, falso, ORDEM_SCRIPTS } from "./apoio.mjs";

function comElementos() {
  const els = {
    "sel-estilo": { value: "" }, "sel-renko": { value: "" }, "inp-per-n": { hidden: true, value: "", min: 2 },
    "per-tam": { textContent: "" },
  };
  const base = falso();
  const doc = new Proxy(base, { get: (t, k) => k === "getElementById" ? (id) => els[id] || falso() : t[k] });
  return { els, c: carregar(ORDEM_SCRIPTS, { globais: { document: doc } }) };
}

test("seletor acompanha Renko → Range → tempo", () => {
  const { els, c } = comElementos();
  avaliar(c, `GRAF = { estilo: "candle", periodo: { tipo: "renko", n: 5 } }; desenharSeletoresGrafico()`);
  assert.equal(els["sel-renko"].value, "r5");
  assert.equal(els["inp-per-n"].hidden, false, "o tamanho fica sempre à vista para mudar");
  avaliar(c, `GRAF = { estilo: "candle", periodo: { tipo: "range", passos: 30 } }; desenharSeletoresGrafico()`);
  assert.equal(els["sel-renko"].value, "g");
  assert.equal(els["inp-per-n"].hidden, false, "dá para mudar os passos");
  assert.equal(els["inp-per-n"].value, 30);
  avaliar(c, `GRAF = { estilo: "candle", periodo: { tipo: "tempo" } }; desenharSeletoresGrafico()`);
  assert.equal(els["sel-renko"].value, "", "volta a mostrar tempo");
  assert.equal(els["inp-per-n"].hidden, true);
});

test("dica de tempo não aparece no eixo por ordem (o arrasto não é bloqueado)", () => {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, `GRAF = { estilo: "candle", periodo: { tipo: "renko", n: 5 } }`);
  assert.equal(avaliar(c, "dicaDeTempoAtiva()"), false);
  avaliar(c, `GRAF = { estilo: "candle", periodo: { tipo: "tempo" } }`);
  assert.equal(avaliar(c, "dicaDeTempoAtiva()"), true);
  const fonte = avaliar(c, "String(ORD_MOUSEMOVE)");
  assert.doesNotMatch(fonte, /stopImmediatePropagation/, "o mousemove do eixo por ordem não corta o arrasto");
});

test("parâmetros fracionários aceitos (Bollinger 2,5; Keltner 1,5); inteiros continuam inteiros", () => {
  const c = carregar(ORDEM_SCRIPTS);
  const l = JSON.parse(avaliar(c, `JSON.stringify(limparInd([{ tipo: "boll", n: 20, k: 2.5 }, { tipo: "keltner", mult: 1.5, n: 20.5 }]))`));
  assert.equal(l[0].k, 2.5);
  assert.equal(l[1].mult, 1.5);
  assert.equal(l[1].n, 20, "período fracionário volta ao padrão");
});

test("sair do tempo solta a ferramenta de desenho presa ao tempo (linha de preço fica)", async () => {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, `invoke = async () => ({}); globalThis.__esc = []; escolherFerramenta = (m) => { __esc.push(m); desenhoModo = m; }`);
  avaliar(c, `desenhoModo = "linha"`);
  await avaliar(c, `aplicarGrafico({ estilo: "candle", periodo: { tipo: "renko", n: 5 } })`);
  assert.deepEqual([...avaliar(c, "__esc")], [""]);
  avaliar(c, `__esc.length = 0; desenhoModo = "nivel"`);
  await avaliar(c, `aplicarGrafico({ estilo: "candle", periodo: { tipo: "renko", n: 6 } })`);
  assert.deepEqual([...avaliar(c, "__esc")], [], "a linha de preço continua");
});
