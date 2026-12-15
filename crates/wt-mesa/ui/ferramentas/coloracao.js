// ---- r57: regras de coloração dos candles. Só a cor na tela; guardado
// no armazenamento local. Saldo e percentuais no tipo de volume em uso.
const CAMPOS_COR = {
  saldo: "saldo da vela (compradores − vendedores)",
  compra_pct: "% de compradores na vela",
  venda_pct: "% de vendedores na vela",
  vol_media: "volume ÷ média das 20 velas anteriores",
};
const COLORACAO_MAX = 6;
function limparColoracao(v) {
  const o = v && typeof v === "object" ? v : {};
  const modo = ["alta", "saldo", "regras"].includes(o.modo) ? o.modo : "alta";
  const regras = (Array.isArray(o.regras) ? o.regras : []).filter(r => r && Object.hasOwn(CAMPOS_COR, r.campo)
    && [">=", "<="].includes(r.op) && Number.isFinite(Number(r.valor)) && /^#[0-9a-fA-F]{6}$/.test(r.cor || ""))
    .slice(0, COLORACAO_MAX).map(r => ({ campo: r.campo, op: r.op, valor: Number(r.valor), cor: r.cor }));
  return { modo, regras };
}
let COLORACAO = limparColoracao(lerJson("wt-mesa.coloracao", null));
function guardarColoracao() { guardarJson("wt-mesa.coloracao", COLORACAO); pedirRedesenho(); publicarTela(); }
// valor do campo da regra para a vela i (null quando não dá para medir)
function campoVela(campo, vel, i) {
  const v = vel[i];
  const [c, d] = ladosVela(v);
  if (campo === "saldo") return c - d;
  if (campo === "compra_pct" || campo === "venda_pct") {
    if (c + d <= 0) return null;
    return (campo === "compra_pct" ? c : d) / (c + d) * 100;
  }
  if (campo === "vol_media") {
    const ant = vel.slice(Math.max(0, i - 20), i).map(x => x.vol_sats || 0);
    if (!ant.length) return null;
    const med = ant.reduce((a, b) => a + b, 0) / ant.length;
    return med > 0 ? (v.vol_sats || 0) / med : null;
  }
  return null;
}
function corDaVela(vel, i, cfg) {
  const v = vel[i];
  const altaBaixa = v.c_micros >= v.o_micros ? COR.alta : COR.baixa;
  const k = cfg || COLORACAO;
  if (k.modo === "saldo") {
    const [c, d] = ladosVela(v);
    return c > d ? COR.alta : c < d ? COR.baixa : COR.eixo;
  }
  if (k.modo === "regras") {
    for (const r of k.regras) {
      const x = campoVela(r.campo, vel, i);
      if (x == null) continue;
      if (r.op === ">=" ? x >= r.valor : x <= r.valor) return r.cor;
    }
  }
  return altaBaixa;
}
function coresDasVelas(vel) { return vel.map((_, i) => corDaVela(vel, i)); }
function desenharColoracao() {
  const box = $("cl-regras");
  if (!box) return;
  $("sel-cl-modo").value = COLORACAO.modo;
  box.innerHTML = COLORACAO.regras.length ? COLORACAO.regras.map((r, i) =>
    `<div class="cl-regra" data-i="${i}">${i + 1}. se <select data-c="campo">` +
    Object.entries(CAMPOS_COR).map(([k, n]) => `<option value="${k}"${k === r.campo ? " selected" : ""}>${esc(n)}</option>`).join("") +
    `</select><select data-c="op"><option value=">="${r.op === ">=" ? " selected" : ""}>≥</option><option value="<="${r.op === "<=" ? " selected" : ""}>≤</option></select>` +
    `<input type="number" step="any" data-c="valor" value="${r.valor}"> pinta de <input type="color" data-c="cor" value="${r.cor}">` +
    `<button data-c="sobe" title="mais prioridade">↑</button><button data-c="tira" title="tirar esta regra">×</button></div>`).join("")
    : `<div class="ag-nota">nenhuma regra ainda: + regra cria uma</div>`;
}
$("sel-cl-modo").onchange = (ev) => { COLORACAO.modo = ev.target.value; guardarColoracao(); };
$("btn-cl-mais").onclick = () => {
  if (COLORACAO.regras.length >= COLORACAO_MAX) return;
  COLORACAO.regras.push({ campo: "compra_pct", op: ">=", valor: 70, cor: "#3fb9ff" });
  COLORACAO.modo = "regras";
  desenharColoracao(); guardarColoracao();
};
$("cl-regras").addEventListener("change", (ev) => {
  const linha = ev.target.closest(".cl-regra"); if (!linha) return;
  const r = COLORACAO.regras[Number(linha.dataset.i)]; if (!r) return;
  const k = ev.target.dataset.c;
  if (k === "valor") { const n = Number(ev.target.value); if (!Number.isFinite(n)) return; r.valor = n; }
  else if (k === "campo" || k === "op" || k === "cor") r[k] = ev.target.value;
  COLORACAO = limparColoracao(COLORACAO); guardarColoracao();
});
$("cl-regras").addEventListener("click", (ev) => {
  const k = ev.target.dataset && ev.target.dataset.c;
  if (k !== "sobe" && k !== "tira") return;
  const i = Number(ev.target.closest(".cl-regra").dataset.i);
  if (k === "tira") COLORACAO.regras.splice(i, 1);
  else if (i > 0) [COLORACAO.regras[i - 1], COLORACAO.regras[i]] = [COLORACAO.regras[i], COLORACAO.regras[i - 1]];
  desenharColoracao(); guardarColoracao();
});
desenharColoracao();


// parte 1: registrada no próprio arquivo (corpo ainda na seção da página)
registrarFerramenta({ id: "coloracao", nome: "Regras de coloração", arquivo: "ferramentas/coloracao.js", legada: "sec-coloracao", semAtivo: true, montar() {}, atualizar() {} });
