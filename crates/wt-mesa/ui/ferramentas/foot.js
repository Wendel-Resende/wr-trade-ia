// ---- footprint (executado por preço × vela; sem ordens em repouso) ----
// método do detalhe: o listener de clique em #foot-grid chama
// mostrarDetalheCelula(preco_micros, ini_ms) — handler nomeado, mesmo
// caminho do clique real; sem Computer Use nesta rodada o clique não foi
// executado em janela nativa (identificado abaixo na rodada).
const btcSats = (s) => (Number(s) / 1e8).toFixed(8);
// seleção estável entre atualizações: o grid é re-renderizado a cada
// estado; a célula escolhida volta a ficar marcada
let foot_sel = null;
const btcSigned = (s) => {
  const n = Number(s);
  return (n > 0 ? "+" : n < 0 ? "−" : "") + (Math.abs(n) / 1e8).toFixed(8);
};
// renderVolPrecoBarras: ferramentas/volpreco.js
// r65: quantidade curta para a célula do footprint (o valor exato fica no detalhe)
function qtdFp(sats) {
  const v = Number(sats) / 1e8, a = Math.abs(v);
  if (!a) return "0";
  const t = a >= 100 ? v.toFixed(0) : a >= 1 ? v.toFixed(2) : a >= 0.01 ? v.toFixed(3) : v.toFixed(4);
  return t.replace(/(\.\d*?)0+$/, "$1").replace(/\.$/, "").replace(".", ",");
}
function renderFoot(e) {
  const fp = e.footprint || {};
  const per = fp.periodo_ms || 1000;
  const recorte = fp.recorte_ms || null;
  // r14 (C6): a grade exibe EXATAMENTE as velas do recorte dos gráficos
  // (o servidor já cortou; o filtro client-side aplica o MESMO critério
  // único de interseção, conferência dupla sem divergir)
  let velas = fp.velas || [];
  if (recorte) velas = velas.filter(v => interseca(v, recorte, per));
  const precos = [];
  const vistos = new Set();
  for (const v of velas)
    for (const r of (v.rows || []))
      if (!vistos.has(r.preco_micros)) { vistos.add(r.preco_micros); precos.push(r.preco_micros); }
  precos.sort((a, b) => b - a);
  // sem truncamento silencioso: todos os preços DA JANELA EXIBIDA,
  // cobertura explícita; totais da sessão sempre à parte (C10)
  let totC = 0, totV = 0, totU = 0;
  for (const v of velas) {
    totC += Number(v.buy); totV += Number(v.sell); totU += Number(v.unk);
  }
  // vela aberta (C7): marcada na grade; fora do recorte o título diz
  const aberta = fp.aberta_ms;
  let txt_aberta;
  if (aberta == null) txt_aberta = "nenhuma — todas fechadas";
  else {
    const visivel = velas.some(v => v.ini_ms === aberta);
    txt_aberta = visivel ? fmtH(aberta) : `${fmtH(aberta)} (fora do recorte)`;
  }
  const nv = (e.metricas || {}).velas || [];
  const janela_txt = recorte
    ? `RECORTE DOS GRÁFICOS (${fmtH(recorte[0])}–${fmtH(recorte[1])}): ${velas.length} velas · compra ${btcSats(totC)} · venda ${btcSats(totV)} · desconhecido ${btcSats(totU)} ${ATIVO.base}`
    : `JANELA PADRÃO DE LEITURA (seguindo o fim): últimas ${velas.length} velas · recorte completo do gráfico: ${nv.length} velas · zoom/arrasto sincroniza a grade com o recorte · compra ${btcSats(totC)} · venda ${btcSats(totV)} · desconhecido ${btcSats(totU)} ${ATIVO.base}`;
  $("foot-titulo").textContent =
    `footprint — executado por preço dentro da vela (${per / 1000} s, recepção local) · ` +
    `SESSÃO: compra ${btcSats(fp.total_compra_sats)} · venda ${btcSats(fp.total_venda_sats)} · ` +
    `desconhecido ${btcSats(fp.total_desconhecido_sats)} ${ATIVO.base} · ${fp.negocios} negócios · ` +
    `${janela_txt} · ` +
    `lacunas de tempo: ${(e.lacunas || []).length} · ` +
    `vela aberta (parcial): ${txt_aberta} · ` +
    `cobertura: ${precos.length} preços × ${velas.length} velas exibidas, sem truncamento · sem ordens em repouso`;
  let s = `<table class="foot"><thead><tr><th class="txt">preço</th>` +
    velas.map(v => `<th${v.parcial ? ` class="aberta" title="vela aberta: o intervalo ainda não fechou no instante processado"` : ""}>${fmtH(v.ini_ms)}${v.parcial ? " ◐" : ""}</th>`).join("") +
    `</tr></thead><tbody>`;
  // r65: no tema referência a célula é compacta, "venda × compra" numa
  // linha, fundo pela cor do saldo (azul compra, vermelho venda) e a
  // maior célula de cada vela marcada; o detalhe exato segue no clique.
  const compacto = !document.body.classList.contains("tema-classico");
  let maxLiq = 1;
  const poc = new Map();
  for (const v of velas) {
    let mx = -1, pm = null;
    for (const r of (v.rows || [])) {
      maxLiq = Math.max(maxLiq, Math.abs(Number(r.liq_sats)));
      const t = Number(r.buy) + Number(r.sell) + Number(r.unk);
      if (t > mx) { mx = t; pm = r.preco_micros; }
    }
    poc.set(v.ini_ms, pm);
  }
  for (const p of precos) {
    s += `<tr><td class="txt">${px(p)}</td>`;
    for (const v of velas) {
      const r = (v.rows || []).find(x => x.preco_micros === p);
      if (r && compacto) {
        const lq = Number(r.liq_sats), al = (0.12 + 0.6 * Math.abs(lq) / maxLiq).toFixed(2);
        const fundo = lq > 0 ? `rgba(47,134,238,${al})` : lq < 0 ? `rgba(255,42,42,${al})` : "transparent";
        s += `<td class="cell fpc${poc.get(v.ini_ms) === p ? " poc" : ""}" data-p="${p}" data-i="${v.ini_ms}" style="background:${fundo}" ` +
          `title="preço ${px(p)} · vela ${fmtH(v.ini_ms)} · C ${btcSats(r.buy)} · V ${btcSats(r.sell)} · ? ${btcSats(r.unk)} · Δ ${btcSigned(r.liq_sats)} ${ATIVO.base}">` +
          `${qtdFp(r.sell)}<i>×</i>${qtdFp(r.buy)}${Number(r.unk) > 0 ? "<i>?</i>" : ""}</td>`;
      } else if (r) {
        s += `<td class="cell" data-p="${p}" data-i="${v.ini_ms}" ` +
          `title="preço ${px(p)} · vela ${fmtH(v.ini_ms)} · ` +
          `C ${btcSats(r.buy)} · V ${btcSats(r.sell)} · ? ${btcSats(r.unk)} · ` +
          `Δ ${btcSigned(r.liq_sats)} ${ATIVO.base}">` +
          `<span class="fb">C ${btcSats(r.buy)}</span>` +
          `<span class="fs">V ${btcSats(r.sell)}</span>` +
          (Number(r.unk) > 0 ? `<span class="fu">? ${btcSats(r.unk)}</span>` : "") +
          (Number(r.liq_sats) !== 0 ? `<span class="fd">Δ ${btcSigned(r.liq_sats)}</span>` : "") +
          `</td>`;
      } else {
        s += `<td></td>`;
      }
    }
    s += `</tr>`;
  }
  if (compacto && velas.length) {
    s += `<tr class="fp-tot"><td class="txt">Δ</td>` + velas.map(v => {
      const d = Number(v.buy) - Number(v.sell);
      return `<td class="${d > 0 ? "pos" : d < 0 ? "neg" : ""}">${d > 0 ? "+" : d < 0 ? "−" : ""}${qtdFp(Math.abs(d))}</td>`;
    }).join("") + `</tr>`;
  }
  s += `</tbody></table>`;
  $("foot-grid").innerHTML = s;
  if (foot_sel) {
    // seleção estável e DETALHE ATUALIZADO: a célula selecionada volta a
    // ficar marcada e o detalhe é recomputado com os novos valores; se a
    // célula saiu da grade (período/sessão trocados), a seleção se limpa.
    const td = document.querySelector(
      `td.cell[data-p="${foot_sel.p}"][data-i="${foot_sel.i}"]`);
    if (td) {
      td.classList.add("sel");
      const txt = texto_detalhe(foot_sel.p, foot_sel.i);
      if (txt) $("foot-det").textContent = txt;
    } else {
      foot_sel = null;
      $("foot-det").textContent =
        "clique numa célula para ver o detalhe exato (sats) da vela × preço";
    }
  }
}

// parte 1: registrada no próprio arquivo (corpo ainda na seção da página)
registrarFerramenta({ id: "foot", nome: "Footprint", arquivo: "ferramentas/foot.js", legada: "sec-foot", opcoes() {}, montar() {}, atualizar() {} });
