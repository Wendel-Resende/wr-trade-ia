// ---- repouso (r15): ordens em repouso no livro por vela + drill-down ----
let repouso_sel = null;

function renderRepouso(e) {
  const rp = e.repouso || {};
  const per = rp.periodo_ms || 1000;
  const velas = rp.velas || [];
  const precos = [];
  const vistos = new Set();
  for (const v of velas)
    for (const r of (v.rows || []))
      if (!vistos.has(r.preco_micros)) { vistos.add(r.preco_micros); precos.push(r.preco_micros); }
  precos.sort((a, b) => b - a);
  $("repouso-titulo").textContent =
    `repouso — ordens em repouso na última atualização aplicada da vela ` +
    `(${per / 1000} s, recepção local) · últimas ${velas.length} velas · ` +
    `top ${rp.niveis_lim ?? "?"} níveis por lado · velas sem atualização ausentes · ` +
    `sem futuro · sem duplicidade`;
  // DOM atual (quadro do motor): escada com clique para drill-down
  const q = e.quadro || {};
  const asks = (q.asks || []).slice().reverse();
  const bids = q.bids || [];
  let s = `<table class="foot"><thead><tr><th class="txt">DOM atual (agora)</th><th>repouso ${ATIVO.base}</th><th class="txt"></th><th>repouso ${ATIVO.base}</th></tr></thead><tbody>`;
  const n = Math.max(asks.length, bids.length);
  for (let i = 0; i < n; i++) {
    const b = bids[i], a = asks[i];
    s += "<tr>";
    s += b ? `<td class="txt bid cell" data-p="${b[0]}" title="preço ${px(b[0])} — clique: drill-down">C ${px(b[0])}</td><td class="bid">${(b[1] / 1e8).toFixed(5)}</td>`
              : "<td>—</td><td>—</td>";
    s += a ? `<td class="txt ask cell" data-p="${a[0]}" title="preço ${px(a[0])} — clique: drill-down">V ${px(a[0])}</td><td class="ask">${(a[1] / 1e8).toFixed(5)}</td>`
              : "<td>—</td><td>—</td>";
    s += "</tr>";
  }
  s += `</tbody></table>`;
  // grade por vela: repouso por preço (estado da última atualização aplicada)
  let t = `<table class="foot"><thead><tr><th class="txt">preço</th>` +
    velas.map(v => `<th${v.parcial ? ` class="aberta"` : ""} title="as_of ${v.as_of_ms != null ? fmtH(v.as_of_ms) : "n/d"} · uid ${v.update_id ?? "n/d"}">${fmtH(v.ini_ms)}${v.parcial ? " ◐" : ""}</th>`).join("") +
    `</tr></thead><tbody>`;
  for (const p of precos) {
    t += `<tr><td class="txt">${px(p)}</td>`;
    for (const v of velas) {
      const r = (v.rows || []).find(x => x.preco_micros === p);
      if (r) {
        t += `<td class="cell" data-p="${p}" data-i="${v.ini_ms}" ` +
          `title="preço ${px(p)} · vela ${fmtH(v.ini_ms)} · ` +
          `repouso C ${btcSats(r.bid_sats)} · V ${btcSats(r.ask_sats)} ${ATIVO.base}">` +
          (Number(r.bid_sats) > 0 ? `<span class="fb">C ${btcSats(r.bid_sats)}</span>` : "") +
          (Number(r.ask_sats) > 0 ? `<span class="fs">V ${btcSats(r.ask_sats)}</span>` : "") +
          `</td>`;
      } else {
        t += `<td></td>`;
      }
    }
    t += `</tr>`;
  }
  t += `</tbody></table>`;
  $("repouso-grid").innerHTML = s + t;
  document.querySelectorAll("#repouso-grid td.cell").forEach(td => {
    td.onclick = () => drillRepouso(Number(td.dataset.p));
  });
  if (repouso_sel != null) {
    document.querySelectorAll(`#repouso-grid td.cell[data-p="${repouso_sel}"]`)
      .forEach(td => td.classList.add("sel"));
  }
}

async function drillRepouso(p) {
  repouso_sel = p;
  document.querySelectorAll("#repouso-grid td.cell.sel").forEach(td => td.classList.remove("sel"));
  document.querySelectorAll(`#repouso-grid td.cell[data-p="${p}"]`)
    .forEach(td => td.classList.add("sel"));
  let d;
  try { d = await invoke("repouso_nivel", { precoMicros: p }); } catch (err) { return; }
  if (d.erro) { $("repouso-det").textContent = d.erro; return; }
  const pts = (d.serie || []).slice(-40);
  const linhas = pts.map(([ini, bid, ask]) =>
    `${fmtH(ini)}  C ${(bid / 1e8).toFixed(5)}  V ${(ask / 1e8).toFixed(5)}`).join("\n");
  $("repouso-det").textContent =
    `drill-down nível ${px(p)} ${ATIVO.cotacao} · ${d.pontos} velas com repouso ` +
    `(últimas ${pts.length} exibidas) · atual no livro: ` +
    (d.atual_sats == null ? "ausente" : `${(d.atual_sats / 1e8).toFixed(5)} ${ATIVO.base}`) + "\n" +
    (linhas || "sem velas registradas");
}

function texto_detalhe(p_str, i_str) {
  const fp = (e_ultimo || {}).footprint || {};
  const v = (fp.velas || []).find(x => String(x.ini_ms) === i_str);
  const r = v && (v.rows || []).find(x => String(x.preco_micros) === p_str);
  if (!r) return null;
  return `vela ${fmtH(v.ini_ms)} (período ${(fp.periodo_ms || 1000) / 1000} s) × preço ${ px(p_str) } ${ATIVO.cotacao}\n` +
    `C (compra)  ${btcSats(r.buy)} ${ATIVO.base}  (${r.buy} sats)\n` +
    `V (venda)   ${btcSats(r.sell)} ${ATIVO.base}  (${r.sell} sats)\n` +
    `? (desconhecido) ${btcSats(r.unk)} ${ATIVO.base}  (${r.unk} sats)\n` +
    `Δ saldo da célula ${btcSigned(r.liq_sats)} ${ATIVO.base}  (${r.liq_sats} sats)`;
}
function mostrarDetalheCelula(p_str, i_str) {
  const txt = texto_detalhe(p_str, i_str);
  if (!txt) return;
  foot_sel = { p: p_str, i: i_str };
  document.querySelectorAll("td.cell.sel").forEach(td => td.classList.remove("sel"));
  const td = document.querySelector(
    `td.cell[data-p="${p_str}"][data-i="${i_str}"]`);
  if (td) {
    td.classList.add("sel");
    // só na seleção nova: traz a célula (e o cabeçalho da vela) para a
    // tela; o re-render não reposiciona, não briga com o scroll do usuário
    td.scrollIntoView({ block: "nearest", inline: "center" });
  }
  $("foot-det").textContent = txt;
}
$("foot-grid").addEventListener("click", (ev) => {
  const td = ev.target.closest("td.cell");
  if (!td) return;
  mostrarDetalheCelula(td.dataset.p, td.dataset.i);
});

// Caminho real do botão “carregar sessão” (a troca automática da janela
// usa o MESMO handler, com texto literal nos motivos).
async function carregarPasta(p) {
  // troca de sessão: recorte temporal e seleção/detalhe do footprint
  // não sobrevivem à troca (recorte reinicia no fim)
  view = null;
  esconderTooltip();
  foot_sel = null;
  $("foot-det").textContent =
    "clique numa célula para ver o detalhe exato (sats) da vela × preço";
  const r = await invoke("mesa_carregar", { pasta: p });
  if (r && r.motivos && r.motivos.length) {
    $("painel").style.display = "none";
    $("bloqueio").style.display = "block";
    motivosPara($("motivos"), r.motivos);
    for (const id of ["pasta", "origem", "simbolo", "relogio", "progresso",
                      "idade", "ultneg", "bolsa", "saldo", "ref-rel"]) {
      $(id).textContent = "—";
    }
    $("fita-corpo").replaceChildren();
    $("velas-corpo").replaceChildren();
    $("volpreco-corpo").replaceChildren();
    $("livro").replaceChildren();
    badgeEstado("bloqueada");
  }
}
$("btn-carregar").onclick = () => carregarPasta($("inp-pasta").value);

// parte 1: registrada no próprio arquivo (corpo ainda na seção da página)
registrarFerramenta({ id: "repouso", nome: "Repouso no livro", arquivo: "ferramentas/repouso.js", legada: "sec-repouso", opcoes() {}, montar() {}, atualizar() {} });
