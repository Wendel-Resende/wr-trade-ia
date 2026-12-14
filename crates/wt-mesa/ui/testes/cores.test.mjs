// Cores de compra, venda e último preço escolhidas pelo usuário.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, armazenamento } from "./apoio.mjs";

const ctx = carregar(["nucleo/cores.js"]);
const ev = (x) => avaliar(ctx, x);

test("corValida aceita só #rrggbb", () => {
  assert.equal(ev(`corValida("#a1B2c3")`), true);
  for (const c of [`"#12"`, `"red"`, `null`, `"#1234567"`, `undefined`, `123`])
    assert.equal(ev(`corValida(${c})`), false, c);
});

test("limparCores rejeita inválidas e cores iguais", () => {
  const p = ev("CORES_PADRAO");
  assert.deepEqual({ ...ev(`limparCores({ compra: "x", venda: "#00ff00" })`) },
    { compra: p.compra, venda: "#00ff00", ultimo: p.ultimo });
  assert.deepEqual({ ...ev(`limparCores({ compra: "#111111", venda: "#111111", ultimo: "#222222" })`) },
    { compra: p.compra, venda: p.venda, ultimo: "#222222" });
  assert.deepEqual({ ...ev(`limparCores(null)`) }, { ...p });
});

test("derivarTons usa transparência da cor escolhida", () => {
  const t = ev(`derivarTons({ compra: "#4f9dff", venda: "#ff5d5d", ultimo: "#ffb347" })`);
  assert.equal(t.compraBarra, "rgba(79,157,255,0.45)");
  assert.equal(t.vendaFundo, "rgba(255,93,93,0.14)");
  assert.equal(t.ultimoFundo, "rgba(255,179,71,0.18)");
});

test("varsCss tem as oito variáveis", () => {
  const v = ev(`varsCss(CORES_PADRAO)`);
  assert.deepEqual(Object.keys(v).sort(), ["--compra", "--compra-barra", "--compra-fundo", "--ultimo",
    "--ultimo-fundo", "--venda", "--venda-barra", "--venda-fundo"]);
  assert.equal(v["--compra"], ev("CORES_PADRAO.compra"));
});

test("aparência antiga \"verde\" vira cores do par verde e guarda backup", () => {
  const ls = armazenamento({ "wt-mesa.aparencia": JSON.stringify({ tema: "referencia", cores: "verde" }) });
  const c = carregar(["legado/00-comum.js", "nucleo/cores.js", "legado/01-aparencia.js"], { localStorage: ls });
  assert.equal(avaliar(c, "APAR.cores.compra"), "#2ecc71");
  assert.equal(avaliar(c, "APAR.tema"), "wr");
  assert.equal(avaliar(c, "COR.compra"), "#2ecc71");
  assert.equal(ls.getItem("wt-mesa.aparencia.v1-backup"), JSON.stringify({ tema: "referencia", cores: "verde" }));
});

test("aparência nova com cores livres é mantida", () => {
  const salvo = { versao: 2, tema: "wr", cores: { compra: "#00c853", venda: "#aa00ff", ultimo: "#ffffff" } };
  const ls = armazenamento({ "wt-mesa.aparencia": JSON.stringify(salvo) });
  const c = carregar(["legado/00-comum.js", "nucleo/cores.js", "legado/01-aparencia.js"], { localStorage: ls });
  assert.equal(avaliar(c, "APAR.cores.venda"), "#aa00ff");
  assert.equal(avaliar(c, "COR.baixa"), "#aa00ff");
  assert.equal(ls.getItem("wt-mesa.aparencia.v1-backup"), null);
});
