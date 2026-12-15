// B3 pela ProfitDLL: escolha da fonte, aviso de simulado e pedido de pregão.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const c = carregar(ORDEM_SCRIPTS);

test("B3 grava até parar; Binance continua com o tempo de antes", () => {
  assert.equal(avaliar(c, `duracaoVivo("winz26")`), 0);
  assert.equal(avaliar(c, `duracaoVivo("WDOSIM")`), 0);
  assert.equal(avaliar(c, `duracaoVivo("BTCUSDT")`), 90);
});

test("só WINSIM e WDOSIM são simulados", () => {
  assert.equal(avaliar(c, `ehSimulado("WINSIM") && ehSimulado("wdosim")`), true);
  assert.equal(avaliar(c, `ehSimulado("WINZ26") || ehSimulado("BTCUSDT")`), false);
});

test("pedido de pregão é conferido antes de enviar", () => {
  const erro = (o) => avaliar(c, `erroPregao(${JSON.stringify({ simbolo: "WINZ26", dia: "2026-12-14", de: "09:00", ate: "10:00", ...o })})`);
  assert.equal(erro({}), "");
  assert.match(erro({ simbolo: "BTCUSDT" }), /WIN ou WDO/);
  assert.match(erro({ dia: "" }), /dia/);
  assert.match(erro({ ate: "" }), /horários/);
  assert.match(erro({ ate: "09:00" }), /depois do inicial/);
});

test("chave da ProfitDLL: estado e conferência antes de guardar", () => {
  const estado = (s) => avaliar(c, `textoChave(${JSON.stringify(s)})`);
  assert.equal(estado({ guardada: false, ambiente: false }), "não guardada");
  assert.match(estado({ guardada: true, ambiente: false }), /^guardada/);
  assert.match(estado({ guardada: true, ambiente: true }), /fora da mesa/);
  const erro = (o) => avaliar(c, `erroChave(${JSON.stringify({ chave: "a", usuario: "b", senha: "c", ...o })})`);
  assert.equal(erro({}), "");
  assert.match(erro({ chave: "  " }), /chave/);
  assert.match(erro({ usuario: "" }), /usuário/);
  assert.match(erro({ senha: "" }), /senha/);
});
