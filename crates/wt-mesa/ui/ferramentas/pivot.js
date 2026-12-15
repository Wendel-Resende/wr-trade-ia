// ---- r57: Calculadora Pivot. Mesma regra do núcleo (indicadores_fluxo::
// pivot): PP = (H+L+C)/3 ou (O+H+L+C)/4; R1 = 2PP−L, S1 = 2PP−H,
// R2 = PP+(H−L), S2 = PP−(H−L), R3 = H+2(PP−L), S3 = L−2(H−PP).
function calcPivot(o, h, l, c, comAbertura) {
  const pp = comAbertura ? (o + h + l + c) / 4 : (h + l + c) / 3;
  return { pp, r1: 2 * pp - l, s1: 2 * pp - h, r2: pp + (h - l), s2: pp - (h - l),
           r3: h + 2 * (pp - l), s3: l - 2 * (h - pp) };
}
const chavePivot = () => `wt-pivot-${ATIVO.simbolo}`;
let PIVOT = null; // {entrada:{o,h,l,c} em micros, formula, mostrar, niveis}
function lerPivot() {
  const v = lerJson(chavePivot(), null);
  const ok = v && v.entrada && ["o", "h", "l", "c"].every(k => Number.isSafeInteger(v.entrada[k]));
  PIVOT = ok ? { entrada: v.entrada, formula: v.formula === 4 ? 4 : 3, mostrar: !!v.mostrar } : null;
  if (PIVOT) PIVOT.niveis = calcPivot(PIVOT.entrada.o, PIVOT.entrada.h, PIVOT.entrada.l, PIVOT.entrada.c, PIVOT.formula === 4);
  desenharPivot();
}
function desenharPivot() {
  if (!$("pv-tab")) return;
  if (PIVOT) {
    for (const k of ["o", "h", "l", "c"]) if (document.activeElement !== $("inp-pv-" + k)) $("inp-pv-" + k).value = px(PIVOT.entrada[k]).trim();
    $("sel-pv-formula").value = String(PIVOT.formula);
    $("chk-pv-grafico").checked = PIVOT.mostrar;
  }
  const n = PIVOT && PIVOT.niveis;
  $("pv-tab").innerHTML = n ? "<tbody>" + [["r3", "R3", "r"], ["r2", "R2", "r"], ["r1", "R1", "r"], ["pp", "PP", "pp"],
    ["s1", "S1", "s"], ["s2", "S2", "s"], ["s3", "S3", "s"]].map(([k, nome, cl]) =>
      `<tr><td class="${cl}">${nome}</td><td class="${cl}">${px(Math.round(n[k]))}</td></tr>`).join("") + "</tbody>"
    : "<tbody><tr><td class='nd'>preencha os preços e calcule</td></tr></tbody>";
}
function calcularPivot() {
  const ent = {};
  for (const k of ["o", "h", "l", "c"]) ent[k] = precoParaMicros($("inp-pv-" + k).value);
  const formula = Number($("sel-pv-formula").value) === 4 ? 4 : 3;
  const faltam = ["h", "l", "c"].concat(formula === 4 ? ["o"] : []).filter(k => ent[k] == null);
  if (faltam.length) { $("pv-nota").textContent = "preço inválido ou vazio"; return; }
  if (ent.o == null) ent.o = ent.c;
  if (ent.l > ent.h) { $("pv-nota").textContent = "a mínima passa da máxima"; return; }
  PIVOT = { entrada: ent, formula, mostrar: $("chk-pv-grafico").checked };
  PIVOT.niveis = calcPivot(ent.o, ent.h, ent.l, ent.c, formula === 4);
  guardarJson(chavePivot(), { entrada: ent, formula, mostrar: PIVOT.mostrar });
  $("pv-nota").textContent = "Níveis de referência calculados de preços passados. Não são previsão nem sinal.";
  desenharPivot(); pedirRedesenho(); publicarTela();
}
$("btn-pv-calc").onclick = calcularPivot;
$("sel-pv-formula").onchange = () => { if (PIVOT) calcularPivot(); };
$("chk-pv-grafico").onchange = () => { if (PIVOT) calcularPivot(); };
$("btn-pv-sessao").onclick = () => {
  const r = ((e_ultimo || {}).metricas || {}).resumo_sessao;
  if (!r) { $("pv-nota").textContent = "nada processado ainda"; return; }
  const vals = { o: r.abertura_micros, h: r.maximo_micros, l: r.minimo_micros, c: r.ultimo_micros };
  for (const k in vals) $("inp-pv-" + k).value = px(vals[k]).trim();
  $("pv-nota").textContent = "preenchido com a abertura, máxima, mínima e o último preço de tudo que a mesa já processou nesta sessão; confira antes de calcular";
};
function pivotSvg(X0, X1, Y, lo, hi) {
  if (!PIVOT || !PIVOT.mostrar || !PIVOT.niveis) return "";
  let s = "";
  for (const [k, cor] of [["r3", "#f85149"], ["r2", "#f85149"], ["r1", "#f85149"], ["pp", "#e5c07b"], ["s1", "#3fb950"], ["s2", "#3fb950"], ["s3", "#3fb950"]]) {
    const p = PIVOT.niveis[k];
    if (p < lo || p > hi) continue;
    const y = Y(p).toFixed(1);
    s += `<line x1='${X0}' y1='${y}' x2='${X1}' y2='${y}' stroke='${cor}' stroke-dasharray='2 3' stroke-width='1' opacity='0.8'/>` +
         `<text x='${X0 + 4}' y='${(+y - 3).toFixed(1)}' fill='${cor}' font-size='10'>${k.toUpperCase()} ${px(Math.round(p))}</text>`;
  }
  return s;
}


// parte 1: registrada no próprio arquivo (corpo ainda na seção da página)
registrarFerramenta({ id: "pivot", nome: "Calculadora Pivot", arquivo: "ferramentas/pivot.js", legada: "sec-pivot", semAtivo: true, montar() {}, atualizar() {} });
