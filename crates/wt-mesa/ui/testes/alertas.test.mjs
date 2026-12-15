// Alertas de fluxo como tabela de frases curtas; Volume por preço no próprio arquivo.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const c = carregar(ORDEM_SCRIPTS);
const frase = (o) => avaliar(c, `fraseCurta(${JSON.stringify(o)})`);

test("fraseCurta cobre os tipos de alerta do motor", () => {
  assert.equal(frase({ tipo: "iniciativa_grande", lado: "venda" }), "venda grande, preço seguiu");
  assert.equal(frase({ tipo: "absorcao_grande", lado: "compra" }), "compra absorvida, preço não seguiu");
  assert.equal(frase({ tipo: "absorcao_parede", lado: "venda" }), "venda absorvida, parede no livro");
  assert.equal(frase({ tipo: "varredura_grande", lado: "compra" }), "compra varreu níveis");
  assert.equal(frase({ tipo: "tendencia", lado: "compra", texto: "Tendência pelo fluxo: alta confirmada" }), "tendência: alta confirmada");
  assert.equal(frase({ tipo: "novo_tipo", texto: "texto do motor" }), "texto do motor");
});

test("Alertas e Volume por preço se registram nos próprios arquivos", () => {
  assert.equal(avaliar(c, "WT_FERRAMENTAS.alertas.arquivo"), "ferramentas/alertas.js");
  assert.equal(avaliar(c, "WT_FERRAMENTAS.volpreco.arquivo"), "ferramentas/volpreco.js");
});
