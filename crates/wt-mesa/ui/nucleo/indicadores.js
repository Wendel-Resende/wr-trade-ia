// Indicadores (parte 2): catálogo da janela de indicadores e os cálculos
// puros, sobre as barras da periodicidade em uso (velas de tempo, tijolos de
// Renko ou barras de range). Sem DOM. Nada aqui é sinal ou previsão.
//
// Keltner e HiLo Activator seguem a definição publicada pela Nelogica (dona
// do Tryd): Keltner = média do preço típico ± multiplicador × média da
// amplitude; HiLo = médias das máximas e das mínimas das N barras anteriores.
const IND_CATALOGO = {
  mme:   { nome: "Média móvel exponencial", categoria: "Tendência", lugar: "preco", maisUsado: true,
           params: { n: { nome: "períodos", padrao: 9, min: 2, max: 500 } } },
  mma:   { nome: "Média móvel aritmética", categoria: "Tendência", lugar: "preco", maisUsado: false,
           params: { n: { nome: "períodos", padrao: 50, min: 2, max: 500 } } },
  vwap:  { nome: "VWAP", categoria: "Tendência", lugar: "preco", maisUsado: true, cor: "#58a6ff", params: {} },
  vwapb: { nome: "Bandas da VWAP", categoria: "Tendência", lugar: "preco", maisUsado: false, cor: "#58a6ff", params: {} },
  hilo:  { nome: "HiLo Activator", categoria: "Tendência", lugar: "preco", maisUsado: true, cor: "#3ecf7a",
           params: { n: { nome: "períodos", padrao: 7, min: 2, max: 200 } } },
  boll:  { nome: "Bandas de Bollinger", categoria: "Volatilidade", lugar: "preco", maisUsado: true,
           params: { n: { nome: "períodos", padrao: 20, min: 2, max: 500 }, k: { nome: "desvios", padrao: 2, min: 0.5, max: 5, passo: 0.5 } } },
  keltner: { nome: "Keltner Channels", categoria: "Volatilidade", lugar: "preco", maisUsado: true, cor: "#7fb3ff",
           params: {
             n: { nome: "períodos", padrao: 20, min: 2, max: 500 },
             media: { nome: "média", padrao: "exp", opcoes: { exp: "exponencial", simples: "simples" } },
             mult: { nome: "multiplicador", padrao: 1, min: 0.1, max: 10, passo: 0.1 },
             base: { nome: "base da banda", padrao: "amplitude", opcoes: { amplitude: "amplitude média", atr: "ATR" } },
             atr: { nome: "períodos do ATR", padrao: 10, min: 2, max: 500 },
             meio: { nome: "linha do meio", padrao: false, opcoes: { false: "não", true: "sim" } },
           } },
  volagr: { nome: "TR - Volume de Agressão", categoria: "Tape Reading", lugar: "painel", maisUsado: true,
           params: { modo: { nome: "mostrar", padrao: "saldo", opcoes: { saldo: "saldo", compra: "compra", venda: "venda", ambos: "compra e venda" } } } },
  saldoacum: { nome: "TR - Saldo Acumulado de Agressão", categoria: "Tape Reading", lugar: "painel", maisUsado: false,
           cor: "#d7e0ea", params: {} },
  cumdelta: { nome: "Cumulative Delta", categoria: "Tape Reading", lugar: "painel", maisUsado: true,
           params: { modo: { nome: "acumular", padrao: "sessao", opcoes: { sessao: "na sessão", barra: "em cada barra" } },
             // no Tryd é só o corpo; a sombra (até onde o saldo foi dentro da barra) é opção
             sombra: { nome: "sombra", padrao: false, opcoes: { false: "não", true: "sim" } } } },
  histagr: { nome: "TR - Histograma de Agressão", categoria: "Tape Reading", lugar: "painel", maisUsado: true, params: {} },
};
const IND_CATEGORIAS = ["Tape Reading", "Tendência", "Volatilidade", "Volume"];

const semAcento = (t) => String(t || "").normalize("NFD").replace(/[̀-ͯ]/g, "").toLowerCase();
function buscarIndicadores(texto) {
  const q = semAcento(texto).trim();
  return Object.keys(IND_CATALOGO).filter(id => {
    if (!q) return true;
    const x = IND_CATALOGO[id];
    return [id, x.nome, x.categoria].some(v => semAcento(v).includes(q));
  });
}
// indicador novo com os padrões do catálogo; null se o id não existe
function novoIndicador(id, corLivre) {
  const x = IND_CATALOGO[id];
  if (!x) return null;
  const o = { tipo: id };
  if (x.lugar === "preco") o.cor = x.cor || corLivre;
  else if (x.cor) o.cor = x.cor;
  for (const k in x.params) o[k] = x.params[k].padrao;
  return o;
}

// média de cada posição: simples ou exponencial (semente = média simples das
// n primeiras); null até juntar n valores
function mediaSerie(xs, n, tipo) {
  const out = new Array(xs.length).fill(null);
  let soma = 0, ema = null;
  const a = 2 / (n + 1);
  for (let i = 0; i < xs.length; i++) {
    soma += xs[i];
    if (i >= n) soma -= xs[i - n];
    if (i < n - 1) continue;
    if (tipo === "simples") out[i] = soma / n;
    else { ema = ema === null ? soma / n : a * xs[i] + (1 - a) * ema; out[i] = ema; }
  }
  return out;
}
// ATR de Wilder sobre o true range; null até juntar n valores
function atrWilder(barras, n) {
  const out = new Array(barras.length).fill(null);
  let atr = null, soma = 0;
  barras.forEach((b, i) => {
    const ant = i > 0 ? barras[i - 1].c : null;
    const tr = ant === null ? b.h - b.l : Math.max(b.h - b.l, Math.abs(b.h - ant), Math.abs(b.l - ant));
    if (atr === null) { soma += tr; if (i === n - 1) atr = soma / n; }
    else atr = (atr * (n - 1) + tr) / n;
    out[i] = atr;
  });
  return out;
}
function keltner(barras, { n = 20, media = "exp", mult = 1, base = "amplitude", atr = 10 } = {}) {
  const tipo = media === "simples" ? "simples" : "exp";
  const meio = mediaSerie(barras.map(b => (b.h + b.l + b.c) / 3), n, tipo);
  const larg = base === "atr" ? atrWilder(barras, atr) : mediaSerie(barras.map(b => b.h - b.l), n, tipo);
  const sup = meio.map((m, i) => m === null || larg[i] === null ? null : m + mult * larg[i]);
  const inf = meio.map((m, i) => m === null || larg[i] === null ? null : m - mult * larg[i]);
  return { meio, sup, inf };
}
// HiLo Activator: médias das máximas e das mínimas das n barras ANTERIORES;
// fechamento acima da média das máximas = alta (mostra a das mínimas),
// abaixo da média das mínimas = baixa (mostra a das máximas); entre as duas
// mantém o lado anterior (no início, o lado do meio do canal)
function hilo(barras, { n = 7 } = {}) {
  const valor = new Array(barras.length).fill(null), alta = new Array(barras.length).fill(null);
  let lado = null;
  for (let i = n; i < barras.length; i++) {
    let sh = 0, sl = 0;
    for (let k = i - n; k < i; k++) { sh += barras[k].h; sl += barras[k].l; }
    const mh = sh / n, ml = sl / n, c = barras[i].c;
    if (c > mh) lado = true;
    else if (c < ml) lado = false;
    else if (lado === null) lado = c >= (mh + ml) / 2;
    alta[i] = lado;
    valor[i] = lado ? ml : mh;
  }
  return { valor, alta };
}
// TR - Histograma de Agressão: soma o delta (compra − venda) das barras
// seguidas do mesmo lado e recomeça quando o lado vira. O lado é o do delta,
// não o da cor da barra de preço. Regra medida num print do Tryd (WINZ26 12R,
// 250 barras). Delta zero (ex.: tijolo de salto) mantém a sequência.
function histogramaAgressao(barras) {
  let soma = 0;
  return barras.map(b => {
    const d = Number(b.compra_sats || 0) - Number(b.venda_sats || 0);
    soma = d !== 0 && Math.sign(d) === -Math.sign(soma) ? d : soma + d;
    return { soma, delta: d, desconhecido: Number(b.desconhecido_sats || 0) };
  });
}
// Cumulative Delta: um candle do saldo (compra − venda) por barra, em
// quantidade. Fechamento = saldo acumulado no fim da barra; abertura = o de
// antes do primeiro negócio dela; máxima e mínima = até onde o saldo foi
// dentro da barra, negócio a negócio (vêm do motor; sem elas a barra fica
// vazia, nada é estimado). Em "barra", cada candle parte de zero.
function candlesDelta(barras, modo) {
  return barras.map(b => {
    const mx = b.delta_max_sats, mn = b.delta_min_sats, acum = b.saldo_qtd_sats;
    if (!Number.isFinite(mx) || !Number.isFinite(mn) || (modo !== "barra" && !Number.isFinite(acum))) return null;
    const saldo = Number(b.compra_sats || 0) - Number(b.venda_sats || 0);
    const o = modo === "barra" ? 0 : acum - saldo;
    return { o, h: o + mx, l: o + mn, c: o + saldo, saldo, parcial: !!b.parcial, salto: !!b.salto,
      desconhecido: Number(b.desconhecido_sats || 0) };
  });
}
// TR - Volume de Agressão por barra (quantidade na base do ativo, em sats);
// desconhecido fica fora do saldo; tijolo de salto sai zerado e marcado
function volumeAgressao(barras, modo) {
  const m = ["compra", "venda", "saldo", "ambos"].includes(modo) ? modo : "saldo";
  return {
    modo: m,
    valores: barras.map(b => {
      const compra = Number(b.compra_sats || 0), venda = Number(b.venda_sats || 0);
      const v = { compra, venda, saldo: compra - venda, desconhecido: Number(b.desconhecido_sats || 0) };
      if (b.salto) v.salto = true;
      return v;
    }),
  };
}
