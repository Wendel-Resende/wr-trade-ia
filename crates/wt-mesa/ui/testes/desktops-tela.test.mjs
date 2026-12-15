// Desktops ligados à mesa: primeira abertura migra o formato antigo com
// backup; janela solta nunca grava.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, armazenamento, ORDEM_SCRIPTS } from "./apoio.mjs";

const TELAS_V1 = [{ id: "t9", nome: "Minha", jan: [{ x: 0, y: 0, w: .5, h: 1, abas: ["dom"], ativa: "dom" }], max: null }];
const ULTIMO = { telas: TELAS_V1, tela: 0, periodo: 60000, v: 64 };
const LAYOUTS = { "Meu layout": { telas: TELAS_V1, tela: 0 } };

test("primeira abertura migra layout-ultimo e faz backup", () => {
  const ls = armazenamento({ "wt-mesa.layout-ultimo": JSON.stringify(ULTIMO), "wt-mesa.layouts": JSON.stringify(LAYOUTS) });
  const c = carregar(ORDEM_SCRIPTS, { localStorage: ls });
  const e = avaliar(c, "JSON.stringify(abrirDesktops())");
  const salvo = JSON.parse(ls.getItem("wt-mesa.desktops"));
  assert.equal(salvo.versao, 2);
  assert.deepEqual(JSON.parse(e), salvo);
  assert.ok(salvo.desktops.some(d => d.nome === "Minha" && d.ajustes.periodo === 60000));
  assert.equal(salvo.ativo, salvo.desktops.find(d => d.nome === "Minha").id);
  assert.equal(ls.getItem("wt-mesa.layouts.v1-backup"), JSON.stringify(LAYOUTS));
  assert.equal(ls.getItem("wt-mesa.layout-ultimo.v1-backup"), JSON.stringify(ULTIMO));
});

test("abertura com desktops já guardados não migra de novo", () => {
  const ls = armazenamento({ "wt-mesa.layout-ultimo": JSON.stringify(ULTIMO) });
  const c = carregar(ORDEM_SCRIPTS, { localStorage: ls });
  avaliar(c, "abrirDesktops()");
  ls.setItem("wt-mesa.layout-ultimo", JSON.stringify({ telas: [], tela: 0 }));
  ls.removeItem("wt-mesa.layout-ultimo.v1-backup");
  const e = JSON.parse(avaliar(c, "JSON.stringify(abrirDesktops())"));
  assert.ok(e.desktops.some(d => d.nome === "Minha"));
  assert.equal(ls.getItem("wt-mesa.layout-ultimo.v1-backup"), null);
});

test("janela solta não grava desktops", () => {
  const ls = armazenamento();
  const c = carregar(ORDEM_SCRIPTS, { localStorage: ls, window: { __SOLTA__: { label: "solta-x", abas: ["dom"], ativa: "dom" } } });
  avaliar(c, "layout_restaurado = true; telas[0].jan[0].x = 0.5; salvarDesktops()");
  assert.equal(ls.getItem("wt-mesa.desktops"), null);
});

test("principal grava a mudança e o de fábrica vira cópia", () => {
  const ls = armazenamento();
  const c = carregar(ORDEM_SCRIPTS, { localStorage: ls });
  avaliar(c, "DESK = abrirDesktops(); layout_restaurado = true; telas = paraTelas(DESK).telas; tela_i = 0; telas[0].jan[0].w = 0.3; salvarDesktops()");
  const salvo = JSON.parse(ls.getItem("wt-mesa.desktops"));
  assert.equal(salvo.desktops[0].nome, "Day Trade");
  assert.equal(salvo.desktops[0].fabrica, false);
  assert.equal(avaliar(c, "telas[0].id"), salvo.desktops[0].id, "a tela aberta passa a usar o id da cópia");
});
