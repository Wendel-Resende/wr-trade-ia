// Registro de ferramentas: contrato comum a todas as janelas.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const CAT = { livro: ["sec-livro", "Livro"], dom: ["sec-dom", "Super DOM"] };
const novo = () => carregar(["nucleo/registro.js"], { globais: { CATALOGO: CAT } });
const ok = `{ id: "dom", nome: "Super DOM", montar() {}, atualizar() {} }`;

test("validarFerramenta aceita o contrato mínimo", () => {
  assert.deepEqual([...avaliar(novo(), `validarFerramenta(${ok})`)], []);
});

test("validarFerramenta recusa id fora do catálogo, falta de atualizar e visões repetidas", () => {
  const c = novo();
  assert.ok(avaliar(c, `validarFerramenta({ id: "xyz", nome: "X", montar() {}, atualizar() {} })`).length > 0);
  assert.ok(avaliar(c, `validarFerramenta({ id: "dom", nome: "D", montar() {} })`).length > 0);
  assert.ok(avaliar(c, `validarFerramenta({ id: "dom", nome: "D", montar() {}, atualizar() {}, visoes: [{ id: "a", nome: "A" }, { id: "a", nome: "B" }] })`).length > 0);
  assert.ok(avaliar(c, `validarFerramenta({ id: "dom", nome: "", montar() {}, atualizar() {} })`).length > 0);
});

test("registrarFerramenta lança em id repetido", () => {
  const c = novo();
  avaliar(c, `registrarFerramenta(${ok})`);
  assert.throws(() => avaliar(c, `registrarFerramenta(${ok})`), /repetid/);
});

test("ferramentaLegada cumpre o contrato e aponta a seção antiga", () => {
  const c = novo();
  assert.deepEqual([...avaliar(c, `validarFerramenta(ferramentaLegada("livro", "sec-livro", "Livro"))`)], []);
  assert.equal(avaliar(c, `ferramentaLegada("livro", "sec-livro", "Livro").legada`), "sec-livro");
});

test("todo id do CATALOGO tem ferramenta registrada", () => {
  const c = carregar(ORDEM_SCRIPTS);
  const faltam = avaliar(c, "Object.keys(CATALOGO).filter(p => !WT_FERRAMENTAS[p])");
  assert.deepEqual([...faltam], []);
});

test("registrarFerramenta substitui o adaptador, mas não outra ferramenta real", () => {
  const c = novo();
  avaliar(c, `registrarFerramenta(ferramentaLegada("dom", "sec-dom", "Super DOM"))`);
  avaliar(c, `registrarFerramenta({ id: "dom", nome: "Super DOM", arquivo: "ferramentas/dom.js", montar() {}, atualizar() {} })`);
  assert.equal(avaliar(c, "WT_FERRAMENTAS.dom.arquivo"), "ferramentas/dom.js");
  assert.throws(() => avaliar(c, `registrarFerramenta({ id: "dom", nome: "X", montar() {}, atualizar() {} })`), /repetid/);
});

// range, volliq, perfil, velas e bt dividem o motor de gráficos e o backtest
// (legado/10-graficos.js, legado/18-visoes-exportar-bt.js); saem do adaptador
// quando esse motor for dividido (partes 2 e 3)
const NO_ADAPTADOR = ["range", "volliq", "perfil", "velas", "bt"];
test("as demais ferramentas se registram nos próprios arquivos", () => {
  const c = carregar(ORDEM_SCRIPTS);
  const fora = avaliar(c, `Object.keys(CATALOGO).filter(p => !(WT_FERRAMENTAS[p].arquivo || "").startsWith("ferramentas/"))`);
  assert.deepEqual([...fora].sort(), [...NO_ADAPTADOR].sort());
});
