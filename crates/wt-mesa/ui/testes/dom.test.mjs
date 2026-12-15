// Super DOM no visual novo: barra proporcional e registro no próprio arquivo.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const c = carregar(ORDEM_SCRIPTS);

test("larguraBarra é a fração do maior nível visível, de 0 a 100", () => {
  assert.equal(avaliar(c, "larguraBarra(50, 200)"), 25);
  assert.equal(avaliar(c, "larguraBarra(300, 200)"), 100);
  assert.equal(avaliar(c, "larguraBarra(10, 0)"), 0);
  assert.equal(avaliar(c, "larguraBarra(null, 100)"), 0);
  assert.equal(avaliar(c, "larguraBarra(-5, 100)"), 0);
});

test("Super DOM se registra no próprio arquivo, com opções na ⚙", () => {
  assert.equal(avaliar(c, "WT_FERRAMENTAS.dom.arquivo"), "ferramentas/dom.js");
  assert.equal(avaliar(c, "typeof WT_FERRAMENTAS.dom.opcoes"), "function");
});

test("célula de barra do DOM continua célula de tabela (a regra genérica .bar não vale nela)", async () => {
  const fs = await import("node:fs");
  const css = fs.readFileSync(new URL("../tema.css", import.meta.url), "utf8");
  const m = css.match(/table\.dom td\.bar\s*\{([^}]*)\}/);
  assert.ok(m, "regra table.dom td.bar");
  assert.match(m[1], /display:\s*table-cell/);
});
