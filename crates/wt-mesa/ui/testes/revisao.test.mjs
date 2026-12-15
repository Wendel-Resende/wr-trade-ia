// Achados da revisão final da parte 1 (migração real e troca de desktop).
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, armazenamento, ORDEM_SCRIPTS } from "./apoio.mjs";

const abrirCom = (ultimo) => {
  const ls = armazenamento({ "wt-mesa.layout-ultimo": JSON.stringify(ultimo) });
  const c = carregar(ORDEM_SCRIPTS, { localStorage: ls });
  return { c, e: JSON.parse(avaliar(c, "JSON.stringify(abrirDesktops())")) };
};

test("migração real (com limparTelas): Operação nunca mexida vira o Day Trade, sem aba extra", () => {
  const c0 = carregar(ORDEM_SCRIPTS);
  const v1 = JSON.parse(avaliar(c0, "JSON.stringify(TELAS_FABRICA_V1)"));
  const { e } = abrirCom({ telas: v1, tela: 2, v: 64 });
  assert.deepEqual(e.desktops.map(d => d.nome), ["Leitura do fluxo", "Gráficos", "Day Trade", "Footprint", "Repouso e livro", "Backtest"]);
  assert.equal(e.ativo, "operacao");
  assert.ok(e.desktops.every(d => d.fabrica));
});

test("migração: tela de fábrica só renomeada, travada ou com janela maximizada continua do usuário", () => {
  const c0 = carregar(ORDEM_SCRIPTS);
  const v1 = JSON.parse(avaliar(c0, "JSON.stringify(TELAS_FABRICA_V1)"));
  v1[0].nome = "Meu fluxo";
  v1[1].travada = true;
  v1[3].max = 0;
  const { e } = abrirCom({ telas: v1, tela: 0, v: 64 });
  const meu = e.desktops.find(d => d.nome === "Meu fluxo");
  assert.ok(meu && !meu.fabrica);
  const gr = e.desktops.find(d => d.nome === "Gráficos" && !d.fabrica);
  assert.ok(gr && gr.travada === true);
  const fp = e.desktops.find(d => d.nome === "Footprint" && !d.fabrica);
  assert.ok(fp && fp.max === 0);
});

test("apagar pela aba e abrir ferramenta em outro desktop aplicam os ajustes do desktop novo", () => {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, `globalThis.__n = 0; abrirAjustesDoDesktop = async () => { __n++; };
    DESK = estadoFabrica(); telas = paraTelas(DESK).telas; tela_i = 1;`);
  avaliar(c, "apagarDesktop(1)");
  assert.equal(avaliar(c, "__n"), 1, "apagar");
  avaliar(c, `tela_i = 0; mostrarPainel("bt")`);
  assert.equal(avaliar(c, "telaAtual().id"), "backtest");
  assert.equal(avaliar(c, "__n"), 2, "mostrarPainel");
});

test("aberturas sobrepostas: só a última fixa os ajustes e a trava dura até ela terminar", async () => {
  const c = carregar(ORDEM_SCRIPTS);
  avaliar(c, `globalThis.__fix = []; globalThis.__res = [];
    aplicarLayout = () => new Promise(r => __res.push(r));
    const fx0 = fixarAjustes; fixarAjustes = (e, id, a) => { __fix.push(id); return fx0(e, id, a); };
    DESK = estadoFabrica(); telas = paraTelas(DESK).telas; tela_i = 0;
    globalThis.__p1 = abrirAjustesDoDesktop(); tela_i = 1; globalThis.__p2 = abrirAjustesDoDesktop();`);
  avaliar(c, "__res[0]()");
  await avaliar(c, "__p1");
  assert.equal(avaliar(c, "aplicando_ajustes"), true, "a segunda ainda aplica");
  avaliar(c, "__res[1]()");
  await avaliar(c, "__p2");
  assert.deepEqual([...avaliar(c, "__fix")], ["leitura"]);
  assert.equal(avaliar(c, "aplicando_ajustes"), false);
});
