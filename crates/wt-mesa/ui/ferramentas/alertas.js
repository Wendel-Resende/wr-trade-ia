// Alertas de fluxo (parte 1): tabela Hora, Evento, Qtd, Preço, com frase
// curta e seta na cor do lado. Leitura do que já aconteceu, não sinal.
function fraseCurta(a) {
  const lado = a && (a.lado === "compra" || a.lado === "venda") ? a.lado : "";
  switch (a && a.tipo) {
    case "iniciativa_grande": return `${lado} grande, preço seguiu`;
    case "absorcao_grande": return `${lado} absorvida, preço não seguiu`;
    case "absorcao_parede": return `${lado} absorvida, parede no livro`;
    case "varredura_grande": return `${lado} varreu níveis`;
    case "tendencia": return "tendência: " + String(a.texto || "").replace(/^Tendência pelo fluxo:\s*/, "");
    default: return String((a && a.texto) || "");
  }
}
// ---- r26: alertas de fluxo (bloco "alertas" do estado; só leitura) ----
let alerta_visto = 0;   // maior número de alerta já exibido
let som_on = false;
let audio_ctx = null;
function bip() {
  if (SOLTA) return; // r55: só a janela principal toca
  try {
    audio_ctx = audio_ctx || new (window.AudioContext || window.webkitAudioContext)();
    const o = audio_ctx.createOscillator(), g = audio_ctx.createGain();
    o.frequency.value = 880; g.gain.value = 0.05;
    o.connect(g); g.connect(audio_ctx.destination);
    o.start(); o.stop(audio_ctx.currentTime + 0.12);
  } catch (e) { /* sem áudio: só visual */ }
}
function renderAlertas(a) {
  if (!a) return;
  if (a.total < alerta_visto) alerta_visto = 0; // sessão nova
  const novos = a.total - alerta_visto;
  const lista = a.lista || [];
  // parte 1: tabela de frases curtas; o texto completo do motor fica no title
  $("alertas-lista").innerHTML = lista.length ? lista.slice(0, 30).map(x => {
    const cls = x.lado === "compra" ? "cC" : x.lado === "venda" ? "cV" : "cU";
    const seta = x.lado === "compra" ? "▲" : x.lado === "venda" ? "▼" : "•";
    return `<tr class='${x.n > alerta_visto ? "novo" : ""}' title='${esc(x.texto)}'><td class='txt'>${fmtH(x.recep_ms).slice(0, 8)}</td>` +
      `<td class='txt ${cls}'>${seta} ${esc(fraseCurta(x))}</td>` +
      `<td>${x.quantidade_sats == null ? "" : agSats(x.quantidade_sats)}</td><td>${x.preco_micros == null ? "" : px(x.preco_micros)}</td></tr>`;
  }).join("") : "<tr><td colspan='4' class='nd'>sem alertas ainda</td></tr>";
  const chip = $("alerta-chip");
  chip.textContent = `alertas: ${a.total}` + (a.suprimidos ? ` (+${a.suprimidos} repetidos)` : "");
  chip.classList.toggle("novo", novos > 0);
  if (novos > 0 && som_on && alerta_visto > 0) bip();
  alerta_visto = a.total;
  // espelha as regras do motor (fonte de verdade)
  const r = a.regras || {};
  document.querySelectorAll(".alerta-regras input[data-r]").forEach(c => { c.checked = !!r[c.dataset.r]; });
  if (r.intervalo_ms !== undefined) $("sel-alerta-int").value = String(r.intervalo_ms);
}
async function enviarRegrasAlerta() {
  const regras = { intervalo_ms: Number($("sel-alerta-int").value) };
  document.querySelectorAll(".alerta-regras input[data-r]").forEach(c => { regras[c.dataset.r] = c.checked; });
  try { await invoke("mesa_set_alertas", { regras }); } catch (e) { /* inválido: nada muda */ }
  await atualizar();
}
document.querySelectorAll(".alerta-regras input[data-r]").forEach(c => c.onchange = enviarRegrasAlerta);
$("sel-alerta-int").onchange = enviarRegrasAlerta;
$("btn-som").onclick = () => {
  som_on = !som_on;
  $("btn-som").textContent = som_on ? "som: sim" : "som: não";
  if (som_on) bip(); // o navegador só libera áudio depois de um clique
};


registrarFerramenta({ id: "alertas", nome: "Alertas de fluxo", arquivo: "ferramentas/alertas.js", legada: "sec-alertas",
  montar() {}, atualizar() {}, opcoes() {} });
