// r65: quantidade sem zeros à direita ("0.02500000" vira "0.025")
const qtdTxt = (s) => typeof s === "string" && s.includes(".") ? s.replace(/0+$/, "").replace(/\.$/, "") : s;
function renderFita(rows) {
  const corpo = $("fita-corpo");
  corpo.innerHTML = rows.map(r => {
    const ag = r.agressor === "buy" ? "<span class='ag-compra'>Comprador</span>"
             : r.agressor === "sell" ? "<span class='ag-venda'>Vendedor</span>"
             : "<span class='ag-desc'>Desconhecido</span>";
    const liq = r.saldo_liquido_btc;
    const cls = liq.startsWith("-") ? "neg" : "pos";
    const lin = r.agressor === "buy" ? "lc" : r.agressor === "sell" ? "lv" : "ld"; // r62: linha na cor do agressor
    return `<tr class='${lin}${r.grande ? " grande" : ""}'><td class='txt'>${r.hora_recep.slice(11)}</td><td>${qtdTxt(r.qtd_btc)}</td><td>${r.preco}</td>`
         + `<td class='corr txt'>${r.compradora ?? "–"}</td><td class='corr txt'>${r.vendedora ?? "–"}</td><td class='txt'>${ag}</td>`
         + `<td class='${cls}'>${qtdTxt(liq)}</td><td class='tid'>${r.t}</td></tr>`;
  }).join("");
  // r59: colunas de corretora só quando a fonte informa (B3); Binance não tem
  $("fita").classList.toggle("com-corretora", rows.some(r => r.compradora != null || r.vendedora != null));
  // negócio mais recente visível (a menos que o usuário tenha subido a fita)
  if (scroll_fita_ok) {
    const el = $("sec-fita");
    el.scrollTop = el.scrollHeight;
  }
}
let scroll_fita_ok = true;
// Filtro da fita (Times & Trades): quantidade na base do ativo → 1e-8.
function filtroFitaArgs() {
  const sats = (id) => {
    const v = Number(document.getElementById(id).value);
    return Number.isFinite(v) && v > 0 ? Math.round(v * 1e8) : 0;
  };
  const per = (document.getElementById("sel-fita-periodo") || {}).value || "0";
  let janela_ms = +per > 0 ? +per : 0;
  // r59: "a partir de agora" = janela que cresce desde a escolha
  if (per === "agora" && typeof fita_desde_ms === "number" && e_ultimo && e_ultimo.relogio_ms)
    janela_ms = Math.min(86_400_000, Math.max(1, e_ultimo.relogio_ms - fita_desde_ms + 1));
  return { qtd_min_sats: sats("inp-fita-min"), lado: document.getElementById("sel-fita-lado").value,
           realce_sats: sats("inp-fita-realce"),
           regra: (document.getElementById("sel-fita-regra") || {}).value || "maior_igual", janela_ms };
}
async function aplicarFiltroFita() {
  try { await invoke("mesa_set_fita_filtro", { filtro: filtroFitaArgs() }); } catch (e) { /* inválido */ }
  scroll_fita_ok = true;
}
function notaFiltroFita(f) {
  const el = document.getElementById("fita-filtro-nota");
  if (!el || !f) return;
  el.textContent = !f.ativo ? "" : f.limite_busca
    ? `filtro: procurou nos últimos ${f.varridos} negócios`
    : `filtro: ${f.varridos} negócios percorridos`;
}
document.addEventListener("DOMContentLoaded", () => {
  for (const id of ["inp-fita-min", "sel-fita-lado", "inp-fita-realce", "sel-fita-regra"]) {
    const el = document.getElementById(id);
    if (el) el.addEventListener("change", aplicarFiltroFita);
  }
  // r47: candles de range
  for (const id of ["chk-range", "inp-range-passos"]) {
    const el = document.getElementById(id);
    if (el) el.addEventListener("change", aplicarRange);
  }
});
document.addEventListener("DOMContentLoaded", () => {
  const el = $("sec-fita");
  if (!el) return;
  el.addEventListener("scroll", () => {
    scroll_fita_ok = el.scrollTop + el.clientHeight >= el.scrollHeight - 40;
  });
});

// controles de modo atualizados em TODAS as ramificações (falha, espera,
// bloqueio e sessão normal): terminal libera reiniciar/carregar direto
function controles_vivo(e) {
  const vivo_ativo = e.ao_vivo && !e.vivo_parado && !e.vivo_terminal;
  $("btn-carregar").style.display = vivo_ativo ? "none" : "";
  $("inp-pasta").style.display = vivo_ativo ? "none" : "";
  $("sel-vel").style.display = vivo_ativo ? "none" : "";
  $("replay-tempo").style.display = e.linha_tempo ? "" : "none";
  const bv = $("btn-vivo");
  bv.style.display = "";
  bv.textContent = !e.ao_vivo ? "iniciar ao vivo"
    : (e.vivo_parado || e.vivo_terminal ? "reiniciar ao vivo" : "parar ao vivo");
}

async function atualizar() {
  try {
    // r14 (C6): na visão footprint com recorte EXPLÍCITO (zoom/arrasto),
    // o estado é pedido já recortado no mesmo [t0, t1] dos gráficos
    // (critério único de interseção); sem recorte, janela padrão
    // (últimas 12 velas, rotulada). Payload só quando a grade é exibida.
    let args = {};
    if (visivel("foot") && view != null && e_ultimo) {
      const tr = trechoAtual(e_ultimo);
      // arrasto/zoom produzem ms fracionados; o IPC exige inteiro (i64)
      if (tr) args.recorte = [Math.round(tr[0]), Math.round(tr[1])];
    }
    const e = await invoke("mesa_estado", args);
    aplicarAtivo(e.ativo); // r34: antes de qualquer desenho
    try { renderStatus(e); atualizarChipsAtivo(e); } catch (err) { /* r62: só aparência */ }
    // r14 (C4): sessão NOVA (carregar, iniciar ao vivo, reinício por
    // truncamento) avança carga_seq: recorte e seleção não atravessam
    // segmentos (nenhum intervalo antigo se mistura com o novo)
    if (e.carga_seq !== undefined && e.carga_seq !== ultima_carga_seq) {
      ultima_carga_seq = e.carga_seq;
      view = null;
      bt_res = null; // backtest de outra gravação não vale para esta
      foot_sel = null;
      esconderTooltip();
      $("foot-det").textContent =
        "clique numa célula para ver o detalhe exato (sats) da vela × preço";
    }
    if (e.bloqueado || (e.motivos && e.motivos.length)) {
      $("painel").style.display = "none";
      $("bloqueio").style.display = "block";
      motivosPara($("motivos"), e.motivos);
      // cabeçalho sem dados antigos: tudo volta a "—"
      for (const id of ["pasta", "origem", "simbolo", "relogio", "progresso",
                        "idade", "ultneg", "bolsa", "saldo", "ref-rel"]) {
        $(id).textContent = "—";
      }
      // painéis limpos imediatamente na troca inválida
      $("fita-corpo").replaceChildren();
      $("velas-corpo").replaceChildren();
      $("volpreco-corpo").replaceChildren();
      $("livro").replaceChildren();
      $("vwap").textContent = "—";
      $("vwap-n").textContent = "—";
      // nada obsoleto em nenhum painel na troca/bloqueio/espera
      $("foot-grid").replaceChildren();
      $("foot-det").textContent =
        "clique numa célula para ver o detalhe exato (sats) da vela × preço";
      foot_sel = null;
      $("ch-perfil") && $("ch-perfil").replaceChildren();
      e_ultimo = null;
      badgeEstado("bloqueada");
      controles_vivo(e);
      return;
    }
    if (!e.sessao) {
      // sem sessão (espera da captura nova): nada da sessão passada visível
      for (const id of ["pasta", "origem", "simbolo", "relogio", "progresso",
                        "idade", "ultneg", "bolsa", "saldo", "ref-rel"]) {
        $(id).textContent = "—";
      }
      $("fita-corpo").replaceChildren();
      $("velas-corpo").replaceChildren();
      $("volpreco-corpo").replaceChildren();
      $("livro").replaceChildren();
      $("vwap").textContent = "—";
      $("vwap-n").textContent = "—";
      $("foot-grid").replaceChildren();
      $("foot-det").textContent =
        "clique numa célula para ver o detalhe exato (sats) da vela × preço";
      foot_sel = null;
      $("ch-perfil") && $("ch-perfil").replaceChildren();
      e_ultimo = null;
      const cico0 = $("ciclo");
      if (cico0) cico0.textContent = e.ciclo_vivo || "—";
      $("ref-rel").textContent = e.relogio_ref || "—";
      $("chip-modo").textContent = e.ao_vivo
        ? "AO VIVO — dados públicos (sem conta, sem sinal)"
        : "(somente replay, offline — sem conta, sem sinal)";
      badgeEstado(e.ciclo_vivo === "aguardando"
        ? "aguardando_leitura (sem dados da captura)" : "sem sessão");
      controles_vivo(e);
      return;
    }
    $("bloqueio").style.display = "none";
    $("painel").style.display = "grid";
    $("pasta").textContent = e.sessao.pasta.split(/[\\/]/).slice(-1)[0];
    $("origem").textContent = e.sessao.origem;
    $("simbolo").textContent = e.sessao.simbolo;
    $("relogio").textContent = e.relogio_utc || "—";
    $("ref-rel").textContent = e.relogio_ref || "—";
    // ao vivo: fila vazia NÃO é fim; o fim é o fim da gravação (replay)
    $("progresso").textContent = `${e.progresso.processado}/${e.progresso.total} (${e.progresso.pct}%)`
      + (e.progresso.terminou && !e.ao_vivo ? " · fim"
         : e.pausado ? " · PAUSADO"
         : e.ao_vivo ? ` · fila ${e.fila} · ciclo ${e.ciclo_vivo || "—"}` : "");
    const cico = $("ciclo");
    if (cico) cico.textContent = e.ciclo_vivo || "—";
    const q = e.quadro || {};
    badgeEstado(q.estado_exibido);
    $("idade").textContent = q.idade_recepcao_ms === null || q.idade_recepcao_ms === undefined
      ? `sem evidência (${q.idade_fonte})` : `${q.idade_recepcao_ms} ms (${q.idade_fonte})`;
    $("ultneg").textContent = q.ultimos_negocios_ms === null || q.ultimos_negocios_ms === undefined
      ? "—" : `${q.ultimos_negocios_ms} ms`;
    $("bolsa").textContent = q.idade_bolsa_ms === null || q.idade_bolsa_ms === undefined
      ? "—" : `${q.idade_bolsa_ms} ms`;
    // Modo explícito: replay (padrão) ou leitura pública ao vivo.
    $("chip-modo").textContent = e.ao_vivo
      ? "AO VIVO — dados públicos (sem conta, sem sinal)"
      : "(somente replay, offline — sem conta, sem sinal)";
    const av = $("chip-aviso");
    if (av) {
      av.style.display = e.aviso_ao_vivo ? "" : "none";
      av.textContent = e.aviso_ao_vivo || "";
    }
    const sal = e.saldo || {};
    const sb = $("saldo");
    sb.textContent = sal.liquido_btc === undefined ? "—"
      : `${sal.liquido_btc} ${ATIVO.base} (${sal.negocios_vistos} negócios)`;
    sb.className = (sal.liquido_sats !== undefined && sal.liquido_sats < 0) ? "neg" : "pos";
    const sv = $("sel-vel"); // seletor espelha a velocidade efetiva (CLI incluída)
    if (e.velocidade_pct && sv.value !== String(e.velocidade_pct)) {
      sv.value = String(e.velocidade_pct);
    }
    linhaTempo(e);
    const sp = $("sel-periodo"); // espelha o período exibido (CLI --periodo incluído)
    if (e.periodo_exibido_ms && sp.value !== String(e.periodo_exibido_ms)) {
      sp.value = String(e.periodo_exibido_ms);
    }
    desenharPeriodos();
    // ao vivo ativo: controles de replay fora da barra (não se sobrepõe
    // fitas); o botão vivo vira iniciar/parar/reiniciar
    // estados terminais (encerrado/falha/interrompido) liberam reiniciar
    // e carregar replay direto, sem alterar o fim normal
    controles_vivo(e);
    // rodapé distingue real de simulado por modo (muda só na troca)
    const rodape = e.ao_vivo ? "vivo" : "replay";
    if (rodape_modo !== rodape) {
      rodape_modo = rodape;
      $("aviso").textContent = e.ao_vivo
        ? `Leitura pública ao vivo (Binance Spot ${ATIVO.simbolo}, dados públicos; sem conta, sem sinal): a mesa lê a fita gravada pelo procedimento oficial de captura com o mesmo motor do replay. Parada manual encerra a captura com segurança e preserva a fita; sem fim_coleta a captura é INCOMPLETA. Idade e estado vêm de relógio real por fonte (profundidade, negócios, bolsa).`
        : `Dados gravados (replay): processamento sequencial pela gravação, sem evento futuro. Preço em ${ATIVO.cotacao}, quantidade em ${ATIVO.base} (1e-8 na origem). Idade e estado vêm do mesmo motor do replay. Lado desconhecido entra no volume e fica fora do saldo. Nenhum sinal de compra/venda nesta fatia.`;
    }
    renderLivro(q);
    renderFita(e.negocios || []);
    notaFiltroFita(e.fita_filtro);
    notarNiveis(e);
    renderAgressao(e.agressao);
    renderAlertas(e.alertas);
    const m = e.metricas || {};
    const ps = fmtPer(m.periodo_ms || 1000);
    $("h2-velas").textContent =
      `candles temporais OHLCV + saldo por intervalo (${ps}) — fonte de horário: recepção local; vela parcial marcada`;
    $("h2-candles").textContent =
      `candles de ${ps} (parcial em âmbar; fonte: recepção local)`;
    $("h2-volliq").textContent =
      `volume e saldo por intervalo de ${ps}`;
    atualizaZoomChip();
    $("vwap").textContent = m.vwap || "—";
    $("vwap-n").textContent = m.n_contados === undefined ? "—" : m.n_contados;
    $("velas-corpo").innerHTML = (m.velas || []).slice(-12).map(v => {
      const liqcls = v.liq_sats < 0 ? "neg" : "pos";
      return `<tr><td class='txt'>${new Date(v.ini_ms).toISOString().slice(11, 23)}</td>`
        + `<td>${v.o}</td><td>${v.h}</td><td>${v.l}</td><td>${v.c}</td>`
        + `<td>${v.vol_btc}</td><td class='txt'>${v.vol_compra_btc}</td><td class='txt'>${v.vol_venda_btc}</td>`
        + `<td class='${liqcls}'>${v.liq_btc}</td><td>${v.n}</td>`
        + `<td class='txt'>${v.parcial ? "<span class='parcial'>parcial</span>" : "fechada"}</td></tr>`;
    }).join("");
    $("volpreco-corpo").innerHTML = [...(m.volume_preco || [])]
      .sort((a, b) => b.tot_sats - a.tot_sats).slice(0, 10)
      .map(p => `<tr><td>${p.preco}</td><td>${p.vol_btc}</td><td>${p.compra_btc}</td><td>${p.venda_btc}</td></tr>`).join("");
    if (visivel("volpreco") && !document.body.classList.contains("tema-classico")) renderVolPrecoBarras(m);
    e_ultimo = e;
    if (vendoGraficos()) renderGraficos(e);
    if (visivel("foot")) renderFoot(e);
    if (visivel("repouso")) renderRepouso(e);
    sim_ultimo = e.ordens_sim || null;
    if (vendoDom()) renderDom(e.dom);
    if (vendoDom() || visivel("sim")) renderSim(sim_ultimo);
    if (visivel("agente")) renderAgente(e.agente, sim_ultimo);
    reconciliaTooltip(e);
  } catch (err) { /* janela fechando */ }
}

