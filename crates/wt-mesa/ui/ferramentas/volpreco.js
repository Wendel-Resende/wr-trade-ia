// Volume por preço (parte 1): barras de compra e venda agredidas por nível,
// nas cores escolhidas em Aparência; último preço em destaque.
// r65: volume por preço em barras horizontais (compra azul, venda vermelho,
// desconhecido cinza), agrupado em passos redondos; último preço e VWAP marcados
function renderVolPrecoBarras(m) {
  const box = $("volpreco-barras");
  const vp = m.volume_preco || [];
  if (!vp.length) { box.innerHTML = ""; return; }
  let lo = Infinity, hi = -Infinity;
  for (const r of vp) { lo = Math.min(lo, r.preco_micros); hi = Math.max(hi, r.preco_micros); }
  const tick = ATIVO.tick_micros || 1;
  const linhas = Math.max(8, Math.min(60, Math.floor((box.clientHeight || 600) / 16)));
  const passo = passoRedondo((hi - lo + tick) / linhas, tick);
  const grupos = new Map();
  for (const r of vp) {
    const k = Math.floor(r.preco_micros / passo) * passo;
    const g = grupos.get(k) || { c: 0, v: 0, t: 0 };
    g.c += Number(r.buy_sats || 0); g.v += Number(r.sell_sats || 0); g.t += Number(r.tot_sats || 0);
    grupos.set(k, g);
  }
  let mx = 1;
  for (const g of grupos.values()) mx = Math.max(mx, g.t);
  const vel = m.velas || [];
  const ult = vel.length ? vel[vel.length - 1].c_micros : null;
  const kUlt = ult != null ? Math.floor(ult / passo) * passo : null;
  const kVwap = m.vwap_micros ? Math.floor(m.vwap_micros / passo) * passo : null;
  const chaves = [...grupos.keys()].sort((a, b) => b - a);
  box.innerHTML = chaves.map(k => {
    const g = grupos.get(k), u = Math.max(0, g.t - g.c - g.v);
    const pc = (x) => (100 * x / mx).toFixed(1);
    return `<div class="vp-lin${k === kUlt ? " ult" : ""}${k === kVwap ? " vwap" : ""}" title="${px(k)} · C ${btcSats(g.c)} · V ${btcSats(g.v)} · ? ${btcSats(u)} ${ATIVO.base}">` +
      `<span class="vp-p">${px(k)}</span><span class="vp-b"><i class="c" style="width:${pc(g.c)}%"></i><i class="v" style="width:${pc(g.v)}%"></i>` +
      (u > 0 ? `<i class="u" style="width:${pc(u)}%"></i>` : "") + `</span><span class="vp-q">${qtdFp(g.t)}</span></div>`;
  }).join("");
}

registrarFerramenta({ id: "volpreco", nome: "Volume por preço", arquivo: "ferramentas/volpreco.js", legada: "sec-volpreco",
  montar() {}, atualizar() {} });
