// Parte 2: núcleo de indicadores (catálogo, busca, Keltner, HiLo, Volume de Agressão).
import test from "node:test";
import assert from "node:assert/strict";
import { carregar, avaliar, ORDEM_SCRIPTS } from "./apoio.mjs";

const c = carregar(["nucleo/indicadores.js"]);
const ev = (x) => JSON.parse(JSON.stringify(avaliar(c, x)));
const perto = (a, b, msg) => assert.ok(Math.abs(a - b) < 1e-6, `${msg}: ${a} ≠ ${b}`);
const B = (h, l, c) => ({ h, l, c });
const BARRAS = [B(12, 8, 10), B(13, 9, 12), B(15, 11, 13), B(14, 10, 11)];

test("keltner_vazio_ate_o_periodo", () => {
  const k = ev(`keltner(${JSON.stringify(BARRAS.slice(0, 2))}, { n: 3 })`);
  assert.deepEqual(k.meio, [null, null]);
  assert.deepEqual(k.sup, [null, null]);
});

test("keltner_media_simples (preço típico e média da amplitude, Nelogica)", () => {
  const k = ev(`keltner(${JSON.stringify(BARRAS)}, { n: 3, media: "simples", mult: 1 })`);
  // típicos 10, 11,333…, 13, 11,666…; amplitudes 4
  perto(k.meio[2], (10 + 34 / 3 + 13) / 3, "meio 3");
  perto(k.meio[3], 12, "meio 4");
  perto(k.sup[3], 16, "sup 4");
  perto(k.inf[3], 8, "inf 4");
});

test("keltner_confere_com_conta_a_mao (exponencial)", () => {
  const k = ev(`keltner(${JSON.stringify(BARRAS)}, { n: 3, media: "exp", mult: 2 })`);
  const semente = (10 + 34 / 3 + 13) / 3;
  perto(k.meio[2], semente, "semente = média simples das 3 primeiras");
  perto(k.meio[3], 0.5 * (35 / 3) + 0.5 * semente, "α = 2/(n+1) = 0,5");
  perto(k.sup[3], k.meio[3] + 2 * 4, "banda = 2 × média da amplitude");
});

test("keltner com base ATR (Wilder)", () => {
  const k = ev(`keltner(${JSON.stringify(BARRAS)}, { n: 3, media: "simples", mult: 1, base: "atr", atr: 2 })`);
  // TR: 4; max(4,|13-10|,|9-10|)=4; max(4,|15-12|,|11-12|)=4; max(4,|14-13|,|10-13|)=4
  perto(k.sup[3] - k.meio[3], 4, "ATR = 4");
});

const HILO = [
  { h: 101990, l: 101900, c: 101950 },
  { h: 101870, l: 101800, c: 101820 },
  { h: 101810, l: 101750, c: 101760 },
  { h: 101825, l: 101700, c: 101710 },
  { h: 101900, l: 101830, c: 101880 },
];

test("hilo_exemplo_da_nelogica (período 3: máximas 101990, 101870, 101810 → 101890 na 4ª)", () => {
  const h = ev(`hilo(${JSON.stringify(HILO)}, { n: 3 })`);
  assert.deepEqual(h.valor.slice(0, 3), [null, null, null]);
  perto(h.valor[3], 101890, "4ª barra mostra a média das máximas (baixa)");
  assert.equal(h.alta[3], false);
});

test("hilo_vira_com_o_fechamento", () => {
  const h = ev(`hilo(${JSON.stringify(HILO)}, { n: 3 })`);
  // 5ª: média das máximas 2..4 = 101835; fechamento 101880 acima → alta, mostra mínimas 2..4
  assert.equal(h.alta[4], true);
  perto(h.valor[4], (101800 + 101750 + 101700) / 3, "média das mínimas");
});

test("volagr_modos", () => {
  const v = ev(`volumeAgressao([{ compra_sats: 5, venda_sats: 2, desconhecido_sats: 1 }, { compra_sats: 1, venda_sats: 4, desconhecido_sats: 0 }], "saldo")`);
  assert.equal(v.modo, "saldo");
  assert.deepEqual(v.valores.map(x => [x.compra, x.venda, x.saldo, x.desconhecido]), [[5, 2, 3, 1], [1, 4, -3, 0]]);
  assert.equal(ev(`volumeAgressao([], "xyz")`).modo, "saldo", "modo inválido vira saldo");
  for (const m of ["compra", "venda", "ambos"]) assert.equal(ev(`volumeAgressao([], "${m}")`).modo, m);
});

test("volagr_salto_e_desconhecido", () => {
  const v = ev(`volumeAgressao([{ compra_sats: 0, venda_sats: 0, desconhecido_sats: 0, salto: true }, { compra_sats: 0, venda_sats: 0, desconhecido_sats: 7 }], "saldo")`);
  assert.deepEqual(v.valores[0], { compra: 0, venda: 0, saldo: 0, desconhecido: 0, salto: true });
  assert.equal(v.valores[1].saldo, 0);
  assert.equal(v.valores[1].desconhecido, 7);
});

test("cumulative delta: candle do saldo, na sessão e em cada barra", () => {
  const b = [
    { compra_sats: 35, venda_sats: 30, desconhecido_sats: 9, saldo_qtd_sats: 105, delta_max_sats: 10, delta_min_sats: -20 },
    { compra_sats: 0, venda_sats: 4, desconhecido_sats: 0, saldo_qtd_sats: 101, delta_max_sats: 0, delta_min_sats: -4, parcial: true },
  ];
  const ohlc = (m) => ev(`candlesDelta(${JSON.stringify(b)}, "${m}")`).map(x => [x.o, x.h, x.l, x.c]);
  assert.deepEqual(ohlc("sessao"), [[100, 110, 80, 105], [105, 105, 101, 101]], "abre onde a anterior fechou");
  assert.deepEqual(ohlc("barra"), [[0, 10, -20, 5], [0, 0, -4, -4]]);
  assert.deepEqual(ev(`candlesDelta([{ compra_sats: 5, venda_sats: 1, saldo_qtd_sats: 4 }], "sessao")`), [null], "sem máxima e mínima do motor não estima");
});

test("histograma: soma enquanto o lado é o mesmo e recomeça quando vira", () => {
  const b = [[5, 2], [4, 0], [0, 0], [1, 0], [0, 6], [2, 5], [9, 1]].map(([compra_sats, venda_sats]) => ({ compra_sats, venda_sats, desconhecido_sats: 0 }));
  assert.deepEqual(ev(`histogramaAgressao(${JSON.stringify(b)})`).map(x => x.soma), [3, 7, 7, 8, -6, -9, 8]);
  const d = ev(`histogramaAgressao([{ compra_sats: 1, venda_sats: 0, desconhecido_sats: 50 }])`)[0];
  assert.deepEqual([d.soma, d.desconhecido], [1, 50], "desconhecido fora da soma");
});

test("buscar_sem_acento", () => {
  assert.deepEqual(ev(`buscarIndicadores("keltner")`), ["keltner"]);
  assert.ok(ev(`buscarIndicadores("agressao")`).includes("volagr"));
  assert.ok(ev(`buscarIndicadores("AGRESSÃO")`).includes("saldoacum"));
  assert.deepEqual(ev(`buscarIndicadores("volat")`).sort(), ["boll", "keltner"]);
  assert.deepEqual(ev(`buscarIndicadores("forca")`), []);
  assert.equal(ev(`buscarIndicadores("")`).length, ev(`Object.keys(IND_CATALOGO)`).length);
});

test("catálogo desta entrega e padrões", () => {
  assert.deepEqual(ev(`Object.keys(IND_CATALOGO)`).sort(), ["boll", "cumdelta", "hilo", "histagr", "keltner", "mma", "mme", "saldoacum", "volagr", "vwap", "vwapb"]);
  assert.deepEqual(ev(`novoIndicador("keltner", "#123456")`), { tipo: "keltner", cor: "#7fb3ff", n: 20, media: "exp", mult: 1, base: "amplitude", atr: 10, meio: false });
  assert.deepEqual(ev(`novoIndicador("hilo", "#123456")`), { tipo: "hilo", cor: "#3ecf7a", n: 7 });
  assert.deepEqual(ev(`novoIndicador("mme", "#123456")`), { tipo: "mme", cor: "#123456", n: 9 });
  assert.equal(avaliar(c, `novoIndicador("kagi")`), null);
  assert.equal(ev(`IND_CATALOGO.volagr.lugar`), "painel");
  assert.equal(ev(`IND_CATALOGO.keltner.lugar`), "preco");
});

test("catalogo_sem_item_que_nao_funciona", () => {
  const t = carregar(ORDEM_SCRIPTS);
  const falta = avaliar(t, `Object.keys(IND_CATALOGO).filter(id => typeof IND_DESENHO[id] !== "function")`);
  assert.deepEqual([...falta], []);
});
