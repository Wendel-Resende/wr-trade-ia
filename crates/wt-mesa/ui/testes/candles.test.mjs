// Gráfico com o saldo acumulado embaixo, no mesmo eixo de tempo.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const c = carregar(ORDEM_SCRIPTS);

test("dividirAltura: 70% preços e 30% saldo, saldo com no mínimo 60 px", () => {
  assert.deepEqual({ ...avaliar(c, "dividirAltura(500)") }, { precos: 350, saldo: 150 });
  assert.deepEqual({ ...avaliar(c, "dividirAltura(150)") }, { precos: 90, saldo: 60 });
  assert.deepEqual({ ...avaliar(c, "dividirAltura(0)") }, { precos: 0, saldo: 0 });
});

test("o saldo embaixo é um ajuste do desktop e não vem ligado em nenhum desktop de fábrica", () => {
  // parte 2: o saldo embaixo virou o indicador TR - Saldo Acumulado de Agressão
  assert.equal(avaliar(c, "limparAjustes({ saldo: true }).ind[0].tipo"), "saldoacum");
  assert.equal(avaliar(c, "limparAjustes({ saldo: 'x' }).saldo"), undefined);
  // regra do usuário: o gráfico abre sem indicador; ele escolhe o que usar
  assert.equal(avaliar(c, "DESKTOPS_FABRICA.some(d => d.ajustes.saldo === true || (d.ajustes.ind || []).length > 0)"), false);
});

test("Gráfico se registra no próprio arquivo", () => {
  assert.equal(avaliar(c, "WT_FERRAMENTAS.candles.arquivo"), "ferramentas/candles.js");
  assert.equal(avaliar(c, "WT_FERRAMENTAS.candles.nome"), "Gráfico");
});
