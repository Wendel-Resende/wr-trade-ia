// Monitor de cotações no visual novo: colunas curtas por padrão.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const c = carregar(ORDEM_SCRIPTS);

test("monitor novo abre com Ativo, Último, Variação e Abertura", () => {
  assert.equal(avaliar(c, "monitorPadrao().colunas.join()"), "ativo,ultimo,variacao,abertura");
});

test("Monitor se registra no próprio arquivo, sem selo de ativo", () => {
  assert.equal(avaliar(c, "WT_FERRAMENTAS.cotacoes.arquivo"), "ferramentas/cotacoes.js");
  assert.equal(avaliar(c, "WT_FERRAMENTAS.cotacoes.semAtivo"), true);
});
