// Desktops: formato v2, fábrica, migração do formato de telas antigo,
// nomes únicos e cópia ao mexer num desktop de fábrica.
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar } from "./apoio.mjs";

const ctx = carregar(["nucleo/desktops.js"]);
const ev = (x) => avaliar(ctx, x);
const json = (x) => JSON.parse(JSON.stringify(x));

test("fábrica: Day Trade primeiro, 7 janelas, sem sobreposição, dentro de 0..1", () => {
  const f = json(ev("DESKTOPS_FABRICA"));
  assert.deepEqual(f.map(d => d.id), ["operacao", "leitura", "graficos", "footprint", "repouso", "backtest"]);
  const dt = f[0];
  assert.equal(dt.nome, "Day Trade");
  assert.equal(dt.fabrica, true);
  assert.deepEqual(dt.jan.map(j => j.abas[0]), ["livro", "dom", "cotacoes", "candles", "fita", "volpreco", "alertas"]);
  const eps = 1e-9;
  for (const j of dt.jan) {
    assert.ok(j.x >= 0 && j.y >= 0 && j.x + j.w <= 1 + eps && j.y + j.h <= 1 + eps, JSON.stringify(j));
  }
  for (let a = 0; a < dt.jan.length; a++) for (let b = a + 1; b < dt.jan.length; b++) {
    const p = dt.jan[a], q = dt.jan[b];
    const sobre = p.x < q.x + q.w - eps && q.x < p.x + p.w - eps && p.y < q.y + q.h - eps && q.y < p.y + p.h - eps;
    assert.ok(!sobre, `${p.abas[0]} sobrepõe ${q.abas[0]}`);
  }
  assert.ok(!dt.jan.some(j => j.abas.includes("sim")), "a boleta está no DOM");
});

const TELA_MINHA = { id: "t7", nome: "Minha", jan: [{ x: 0, y: 0, w: .5, h: 1, abas: ["dom", "livro"], ativa: "livro" }],
  max: 0, travada: true, soltas: [{ label: "solta-t7-1", abas: ["fita"], ativa: "fita", x: 1700, y: 40, w: 600, h: 500 }] };

test("migrarV1 preserva janelas, soltas e tela aberta", () => {
  const ultimo = { telas: [json(ev("TELAS_FABRICA_V1"))[0], TELA_MINHA], tela: 1, periodo: 60000, marcas: true, calor: false, dom_passo: 10, ind: [{ tipo: "mme", n: 9 }] };
  const e = json(ev(`migrarV1(${JSON.stringify(ultimo)})`));
  assert.equal(e.versao, 2);
  const minha = e.desktops.find(d => d.nome === "Minha");
  assert.deepEqual(minha.jan, TELA_MINHA.jan);
  assert.deepEqual(minha.soltas, TELA_MINHA.soltas);
  assert.equal(minha.max, 0);
  assert.equal(minha.travada, true);
  assert.equal(minha.fabrica, false);
  assert.equal(e.ativo, minha.id);
  assert.deepEqual(minha.ajustes, { periodo: 60000, marcas: true, calor: false, dom_passo: 10, ind: [{ tipo: "mme", n: 9 }] });
});

test("migrarV1: tela de fábrica intacta vira o desktop de fábrica novo", () => {
  const v1 = json(ev("TELAS_FABRICA_V1"));
  const e = json(ev(`migrarV1(${JSON.stringify({ telas: v1, tela: 2 })})`));
  const op = e.desktops.find(d => d.id === "operacao");
  assert.equal(op.nome, "Day Trade");
  assert.equal(op.fabrica, true);
  assert.deepEqual(op.jan, json(ev("DESKTOPS_FABRICA"))[0].jan);
  assert.equal(e.ativo, "operacao");
  assert.equal(e.desktops.length, 6);
});

test("migrarV1: Operação mexida vira cópia do usuário e o Day Trade entra também", () => {
  const v1 = json(ev("TELAS_FABRICA_V1"));
  v1[2].jan[0].w = 0.4;
  const e = json(ev(`migrarV1(${JSON.stringify({ telas: v1, tela: 2 })})`));
  const minha = e.desktops.find(d => d.nome === "Operação");
  assert.ok(minha && minha.fabrica === false && minha.id !== "operacao");
  assert.equal(minha.jan[0].w, 0.4);
  assert.equal(e.ativo, "operacao", "quem estava na Operação abre no Day Trade, que a substitui");
  assert.ok(e.desktops.some(d => d.id === "operacao" && d.nome === "Day Trade" && d.fabrica));
});

test("nomeUnico", () => {
  assert.equal(ev(`nomeUnico(["Day Trade", "Day Trade (2)"], "Day Trade")`), "Day Trade (3)");
  assert.equal(ev(`nomeUnico(["Ações"], "Opções")`), "Opções");
});

test("importarLayout dá nome único", () => {
  const base = ev("estadoFabrica()");
  const e = json(ev(`importarLayout(estadoFabrica(), ${JSON.stringify({ telas: [{ id: "operacao", nome: "Day Trade", jan: TELA_MINHA.jan }] })})`));
  assert.equal(e.desktops.length, json(base).desktops.length + 1);
  const novo = e.desktops.at(-1);
  assert.equal(novo.nome, "Day Trade (2)");
  assert.equal(novo.fabrica, false);
  assert.equal(new Set(e.desktops.map(d => d.id)).size, e.desktops.length, "ids únicos");
});

test("editarFabricaCriaCopia", () => {
  const e = json(ev(`editar(estadoFabrica(), "operacao", d => { d.jan[0].w = 0.3; })`));
  const ativo = e.desktops.find(d => d.id === e.ativo);
  assert.equal(ativo.nome, "Day Trade");
  assert.equal(ativo.fabrica, false);
  assert.notEqual(ativo.id, "operacao");
  assert.equal(ativo.jan[0].w, 0.3);
  assert.equal(e.desktops.filter(d => d.nome === "Day Trade").length, 1, "a cópia ocupa o lugar do de fábrica");
  assert.equal(json(ev("DESKTOPS_FABRICA"))[0].jan[0].w, 0.22, "o de fábrica não muda");
});

test("editar um desktop do usuário muda ele mesmo", () => {
  const e1 = ev(`editar(estadoFabrica(), "operacao", d => { d.jan[0].w = 0.3; })`);
  ctx.__e1 = e1;
  const id = e1.ativo;
  const e2 = json(ev(`editar(__e1, ${JSON.stringify(id)}, d => { d.jan[0].w = 0.25; })`));
  assert.equal(e2.ativo, id);
  assert.equal(e2.desktops.find(d => d.id === id).jan[0].w, 0.25);
});

test("voltarFabrica mantém cópias", () => {
  const e1 = ev(`editar(estadoFabrica(), "operacao", d => { d.jan[0].w = 0.3; })`);
  ctx.__e1 = e1;
  const e = json(ev("voltarFabrica(__e1)"));
  assert.deepEqual(e.desktops.slice(0, 6).map(d => d.id), ["operacao", "leitura", "graficos", "footprint", "repouso", "backtest"]);
  const copia = e.desktops.find(d => !d.fabrica);
  assert.ok(copia, "a cópia continua");
  assert.equal(copia.nome, "Day Trade (2)");
  assert.equal(e.ativo, "operacao");
});

test("limparEstado: inválido volta à fábrica", () => {
  for (const v of ["null", "{versao: 2, desktops: []}", "{versao: 1}", "'x'"]) {
    const e = json(ev(`limparEstado(${v})`));
    assert.deepEqual(e.desktops.map(d => d.id), ["operacao", "leitura", "graficos", "footprint", "repouso", "backtest"], v);
  }
});

test("limparEstado: ativo inexistente vira o primeiro; ids repetidos são descartados", () => {
  const f = json(ev("estadoFabrica()"));
  f.ativo = "nao-existe";
  f.desktops.push(json(f.desktops[0]));
  const e = json(ev(`limparEstado(${JSON.stringify(f)})`));
  assert.equal(e.ativo, "operacao");
  assert.equal(e.desktops.length, 6);
});

// ---- Task 4: conciliação entre as telas abertas e os desktops guardados
const telasDe = (e) => json(ev(`paraTelas(${JSON.stringify(e)})`));

test("paraTelas dá as telas e o índice do ativo", () => {
  const f = json(ev("estadoFabrica()"));
  f.ativo = "graficos";
  const r = telasDe(f);
  assert.equal(r.i, 2);
  assert.deepEqual(r.telas[0], { id: "operacao", nome: "Day Trade", jan: f.desktops[0].jan, max: null, soltas: [], travada: false });
});

test("sincronizar sem mudança mantém o estado igual", () => {
  const f = json(ev("estadoFabrica()"));
  const { telas, i } = telasDe(f);
  ctx.__f = f;
  const r = json(ev(`sincronizar(__f, ${JSON.stringify(telas)}, ${i}, __f.desktops[${i}].ajustes)`));
  assert.deepEqual(r.estado, f);
  assert.deepEqual(r.renomeados, {});
});

test("sincronizar: mover janela num de fábrica cria cópia e informa o id novo", () => {
  const f = json(ev("estadoFabrica()"));
  const { telas, i } = telasDe(f);
  telas[0].jan[0].w = 0.3;
  ctx.__f = f;
  const r = json(ev(`sincronizar(__f, ${JSON.stringify(telas)}, ${i}, {})`));
  const novo = r.renomeados.operacao;
  assert.ok(novo && novo !== "operacao");
  const d = r.estado.desktops[0];
  assert.deepEqual([d.id, d.nome, d.fabrica, d.jan[0].w], [novo, "Day Trade", false, 0.3]);
  assert.equal(r.estado.ativo, novo);
});

test("sincronizar: ajuste diferente no ativo também conta como mudança", () => {
  const f = json(ev("estadoFabrica()"));
  ctx.__f = ev(`fixarAjustes(estadoFabrica(), "operacao", { periodo: 1000 })`);
  const { telas, i } = telasDe(json(ctx.__f));
  const r = json(ev(`sincronizar(__f, ${JSON.stringify(telas)}, ${i}, { periodo: 60000 })`));
  assert.equal(r.estado.desktops[0].fabrica, false);
  assert.equal(r.estado.desktops[0].ajustes.periodo, 60000);
  assert.equal(f.desktops[0].fabrica, true);
});

test("fixarAjustes não cria cópia", () => {
  const e = json(ev(`fixarAjustes(estadoFabrica(), "operacao", { periodo: 5000, marcas: false })`));
  assert.equal(e.desktops[0].fabrica, true);
  assert.equal(e.desktops[0].id, "operacao");
  assert.deepEqual(e.desktops[0].ajustes, { periodo: 5000, marcas: false });
});

test("sincronizar: tela nova entra, tela apagada sai, nome trocado vale", () => {
  const f = json(ev("estadoFabrica()"));
  const { telas } = telasDe(f);
  telas.splice(5, 1); // apaga Backtest
  telas.push({ id: "t123", nome: "Ações", jan: [], max: null, soltas: [], travada: false });
  telas[1].nome = "Fluxo";
  ctx.__f = f;
  const r = json(ev(`sincronizar(__f, ${JSON.stringify(telas)}, 5, { periodo: 60000 })`));
  const ids = r.estado.desktops.map(d => d.id);
  assert.ok(!ids.includes("backtest"));
  const acoes = r.estado.desktops.find(d => d.nome === "Ações");
  assert.deepEqual([acoes.id, acoes.fabrica, acoes.ajustes.periodo], ["t123", false, 60000]);
  assert.equal(r.estado.ativo, "t123");
  const fluxo = r.estado.desktops[1];
  assert.deepEqual([fluxo.nome, fluxo.fabrica], ["Fluxo", false]);
});

test("migrarV1: tela de fábrica mexida não ganha um de fábrica com o mesmo nome", () => {
  const v1 = json(ev("TELAS_FABRICA_V1"));
  v1[0].jan[0].w = 0.3;   // Leitura do fluxo mexida
  v1[2].jan[0].w = 0.4;   // Operação mexida
  const e = json(ev(`migrarV1(${JSON.stringify({ telas: v1, tela: 0 })})`));
  const nomes = e.desktops.map(d => d.nome);
  assert.equal(nomes.filter(n => n === "Leitura do fluxo").length, 1);
  assert.ok(nomes.includes("Day Trade"), "o Day Trade é novo e entra");
  assert.ok(nomes.includes("Operação"));
});
