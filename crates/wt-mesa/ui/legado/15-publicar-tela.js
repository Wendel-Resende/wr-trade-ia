// ---- r57: o que está na tela do operador vai para o agente de IA (só
// leitura): a mesa grava <sessão>/agente-mesa.json e o servidor MCP lê com
// desk.snapshot. Desenhos, níveis, pivot, coloração, alertas de preço e as
// opções do fluxo. Só a janela principal grava, e só quando algo muda.
let tela_publicada = "";
let tela_pendente = null;
function retratoTela() {
  const e = e_ultimo || {};
  return {
    versao: 1,
    simbolo: ATIVO.simbolo,
    relogio_ms: e.relogio_ms ?? null,
    niveis_micros: NIVEIS.slice(),
    desenhos: clonar(DESENHOS),
    fibonacci: clonar(FIBO),
    pivot: PIVOT ? { formula: PIVOT.formula === 4 ? "(abe+max+min+fech)/4" : "(max+min+fech)/3", entrada_micros: clonar(PIVOT.entrada),
      niveis_micros: Object.fromEntries(Object.entries(PIVOT.niveis).map(([k, v]) => [k, Math.round(v)])), no_grafico: PIVOT.mostrar } : null,
    coloracao: clonar(COLORACAO),
    alertas_preco: ALERTAS_PRECO.slice(0, 50),
    fluxo_op: clonar(FLUXO_OP),
    monitor: retratoMonitor(),
    fita: { aba: fita_aba, filtro: filtroAbasArgs() },
    super_dom: retratoSuperDom(),
    // r64: o que o operador pôs no gráfico (abre sem nenhum)
    grafico: { indicadores: ind.map(x => ({ tipo: x.tipo, ...("n" in x ? { periodos: x.n } : {}), ...("k" in x ? { desvios: x.k } : {}) })),
               marcas_agressao: marcas_on, mapa_calor: calor_on },
  };
}
function publicarTela() {
  if (SOLTA || tela_pendente) return;
  tela_pendente = setTimeout(async () => {
    tela_pendente = null;
    if (!e_ultimo || !e_ultimo.sessao || !e_ultimo.sessao.pasta) return;
    const r = retratoTela();
    const txt = JSON.stringify(r);
    if (txt === tela_publicada) return;
    try { await invoke("mesa_publicar_tela", { dados: r }); tela_publicada = txt; }
    catch (err) { /* sem sessão ou pasta só de leitura: tenta na próxima mudança */ }
  }, 800);
}
setInterval(publicarTela, 3000);

