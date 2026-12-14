// ---- r51: atalhos de navegação da mesa (só tela e replay; nada vira
// ordem). Os do simulador (C/V/Z/Esc) têm prioridade quando ligados.
const ATALHOS_MESA = [
  ...[1, 2, 3, 4, 5, 6, 7, 8, 9].map(n => [String(n), `tela:${n}`, n === 1 ? "ir para a tela 1, 2… (pela ordem das abas)" : null]),
  [" ", "pausa", "pausar ou retomar o replay"],
  [".", "passo", "um evento (pausado)"],
  ["+", "zoom+", "aproximar os gráficos"],
  ["-", "zoom-", "afastar os gráficos"],
  ["f", "fim", "voltar ao mais recente"],
  ["e", "exportar", "exportar CSV"],
  ["?", "ajuda", "mostrar ou esconder esta lista"],
];
const NOME_TECLA = { " ": "Espaço" };
function atalhoMesa(ev, simAtivo, ajudaAberta) {
  if (ev.ctrlKey || ev.metaKey || ev.altKey || ev.repeat) return null;
  const alvo = ev.target && ev.target.tagName;
  if (alvo === "INPUT" || alvo === "SELECT" || alvo === "TEXTAREA" || alvo === "BUTTON") return null;
  const k = ev.key === "=" ? "+" : (ev.key || "").length === 1 ? ev.key.toLowerCase() : ev.key;
  if (k === "Escape") return ajudaAberta ? "ajuda" : null;
  if (simAtivo && (k === "c" || k === "v" || k === "z")) return null;
  const a = ATALHOS_MESA.find(x => x[0] === k);
  return a ? a[1] : null;
}
function mostrarAjuda(abrir) {
  const el = $("ajuda-atalhos");
  const ab = abrir == null ? el.style.display === "none" : abrir;
  if (ab && !$("ajuda-tabela").innerHTML) {
    $("ajuda-tabela").innerHTML = ATALHOS_MESA.filter(a => a[2]).map(([k, , d]) =>
      `<tr><td><kbd>${esc(k === "1" ? "1 a 9" : NOME_TECLA[k] || k.toUpperCase())}</kbd></td><td>${esc(d)}</td></tr>`).join("") +
      `<tr><td><kbd>Delete</kbd></td><td>gráfico: apaga o desenho selecionado</td></tr>` +
      `<tr><td><kbd>Esc</kbd></td><td>gráfico: cancela o desenho em andamento e volta ao cursor (antes do simulador)</td></tr>` +
      `<tr><td><kbd>C</kbd> <kbd>V</kbd> <kbd>Z</kbd> <kbd>Esc</kbd></td><td>simulador: propor compra, venda, zerar, cancelar</td></tr>`;
  }
  el.style.display = ab ? "" : "none";
  return ab;
}
function executarAtalho(acao) {
  if (acao.startsWith("tela:")) { irTela(Number(acao.slice(5)) - 1); return; }
  if (acao === "pausa") { invoke(e_ultimo && e_ultimo.pausado ? "mesa_retomar" : "mesa_pausar"); return; }
  if (acao === "passo") { invoke("mesa_passo"); return; }
  if (acao === "zoom+") { zoomPor(0.5); return; }
  if (acao === "zoom-") { zoomPor(2); return; }
  if (acao === "fim") { irAoFim(); return; }
  if (acao === "exportar") { exportarCsv(); return; }
  if (acao === "ajuda") mostrarAjuda();
}
document.addEventListener("keydown", (ev) => {
  const chk = document.getElementById("chk-sim-atalhos");
  const simAtivo = !!(chk && chk.checked && (vendoDom() || visivel("sim")));
  const acao = atalhoMesa(ev, simAtivo, $("ajuda-atalhos").style.display !== "none");
  if (!acao) return;
  ev.preventDefault();
  if (acao === "ajuda" && ev.key === "Escape") ev.stopImmediatePropagation();
  executarAtalho(acao);
}, true);
$("btn-ajuda").onclick = () => mostrarAjuda();
$("chk-sim-grafico").onchange = () => { if (e_ultimo && vendoGraficos()) renderGraficos(e_ultimo); };
$("btn-ajuda-fechar").onclick = () => mostrarAjuda(false);
$("btn-pausar").onclick = () => invoke("mesa_pausar");
$("btn-retomar").onclick = () => invoke("mesa_retomar");
$("btn-passo").onclick = () => invoke("mesa_passo");
$("sel-vel").onchange = (ev) => invoke("mesa_velocidade", { pct: parseInt(ev.target.value, 10) });
// r32: linha do tempo do replay (ir para um instante da gravação)
let tempo_arrastando = false;
const tempoDoSlider = (lt, v) => Math.round(lt.inicio_ms + (lt.fim_ms - lt.inicio_ms) * v / 1000);
function linhaTempo(e) {
  const lt = e.linha_tempo;
  if (!lt || lt.inicio_ms == null || tempo_arrastando) return;
  const agora = e.relogio_ms ?? lt.inicio_ms;
  const span = Math.max(1, lt.fim_ms - lt.inicio_ms);
  $("rng-tempo").value = String(Math.round(Math.min(1, Math.max(0, (agora - lt.inicio_ms) / span)) * 1000));
  $("txt-tempo").textContent = `${fmtH(agora)} de ${fmtH(lt.inicio_ms)} a ${fmtH(lt.fim_ms)}`;
}
async function irPara(alvo) {
  try { await invoke("mesa_ir_para", { alvo }); }
  catch (err) { $("txt-tempo").textContent = String(err); }
  tempo_arrastando = false;
  atualizar();
}
$("rng-tempo").oninput = () => {
  const lt = e_ultimo && e_ultimo.linha_tempo;
  if (!lt) return;
  tempo_arrastando = true;
  $("txt-tempo").textContent = `ir para ${fmtH(tempoDoSlider(lt, Number($("rng-tempo").value)))}`;
};
$("rng-tempo").onchange = () => {
  const lt = e_ultimo && e_ultimo.linha_tempo;
  if (lt) irPara(tempoDoSlider(lt, Number($("rng-tempo").value)));
};
for (const [id, d] of [["btn-tempo-", -60000], ["btn-tempo+", 60000]]) {
  $(id).onclick = () => {
    const e = e_ultimo, lt = e && e.linha_tempo;
    if (lt) irPara((e.relogio_ms ?? lt.inicio_ms) + d);
  };
}

atualizar();
setInterval(atualizar, 150);
// Sequência válida→inválida→válida para verificação na janela
// (--auto-troca): dispara o handler real do botão em cada passo.
(async () => {
  try {
    if (!window.__TAURI__) return;
    const cfg = await invoke("mesa_config");
    // iniciar/parar/reiniciar ao vivo: mesmo caminho em qualquer modo
    $("btn-vivo").style.display = "";
    $("inp-simbolo").style.display = "";
    $("btn-vivo").onclick = async () => {
      const e = e_ultimo;
      if (e && e.ao_vivo && !e.vivo_parado && !e.vivo_terminal) {
        await invoke("mesa_ao_vivo_parar");
      } else {
        const simbolo = ($("inp-simbolo").value || "BTCUSDT").trim().toUpperCase();
        try { await invoke("mesa_ao_vivo_iniciar", { duracao: 90, simbolo }); }
        catch (err) { /* já ativa: nada a fazer */ }
      }
    };
    // r55: janela solta não restaura layout nem guarda: quem manda é a principal
    if (SOLTA) return;
    // r29: sem visão pedida na linha de comando, volta ao favorito ou ao último layout
    if (!cfg || !cfg.visao) await aplicarLayout(layoutDeAbertura());
    layout_restaurado = true;
    if (cfg && cfg.visao) setVisao(cfg.visao);
    if (!cfg || !cfg.auto_troca) return;
    const [inv, val] = cfg.auto_troca;
    const espera = (ms) => new Promise(r => setTimeout(r, ms));
    // Confirmação de estado VISÍVEL em cada etapa (nada de atrasos
    // cegos entre passos): bloqueio confirmado antes de esperar a
    // captura; recuperação confirmada antes do passo final.
    const poll = async (fn) => {
      for (let i = 0; i < 100; i++) {
        if (fn()) return true;
        await new Promise(r => setTimeout(r, 100));
      }
      return false;
    };
    const marca = (t) => { $("aviso").textContent = "auto-troca: " + t; };
    marca("iniciou; aguarda sessão válida inicial");
    await espera(6000); // sessão válida inicial reconhecível (ponto fixo)
    marca("passo 1: carregando sessão inválida");
    await carregarPasta(inv);
    const okInv = await poll(() => $("bloqueio").style.display === "block"
                               && $("motivos").children.length > 0);
    marca(`bloqueio confirmado=${okInv}; janela para captura`);
    await espera(6000); // janela para a captura do bloqueio
    marca("passo 2: chamando carregarPasta(val)");
    await carregarPasta(val);
    marca("passo 2: carregou; chamando mesa_retomar");
    await invoke("mesa_retomar"); // recuperação corre até o fim: ponto distinto
    marca("passo 2: retomado; aguardando 3006/3006");
    const okVal = await poll(() => $("painel").style.display === "grid"
                               && $("saldo").textContent !== "—"
                               && $("progresso").textContent.includes("3006/3006"));
    marca(`recuperação confirmada=${okVal}`);
    await espera(6000); // janela para a captura da recuperação
  } catch (err) { /* janela fechando */ }
})();
// Auto-carga na abertura: a UI conduz o carregamento (mesmo caminho do
// botão; o portão vale igual).
(async () => {
  try {
    if (!window.__TAURI__) return;
    const e = await invoke("mesa_estado");
    if (!e.sessao && !e.bloqueado && !e.carga_requisitada) {
      await invoke("mesa_carregar", { pasta: $("inp-pasta").value });
    }
  } catch (err) { /* janela fechando */ }
})();
