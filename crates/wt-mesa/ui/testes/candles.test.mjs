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

test("o saldo embaixo é um ajuste do desktop e vem ligado no Day Trade", () => {
  assert.equal(avaliar(c, "limparAjustes({ saldo: true }).saldo"), true);
  assert.equal(avaliar(c, "limparAjustes({ saldo: 'x' }).saldo"), undefined);
  assert.equal(avaliar(c, "DESKTOPS_FABRICA[0].ajustes.saldo"), true);
});

test("Gráfico se registra no próprio arquivo", () => {
  assert.equal(avaliar(c, "WT_FERRAMENTAS.candles.arquivo"), "ferramentas/candles.js");
  assert.equal(avaliar(c, "WT_FERRAMENTAS.candles.nome"), "Gráfico");
});
