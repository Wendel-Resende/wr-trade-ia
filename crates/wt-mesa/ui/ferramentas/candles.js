// Gráfico (parte 1): candles com a opção "saldo acumulado embaixo" (subpainel
// no mesmo eixo de tempo, 30% da altura e no mínimo 60 px). Desligada por
// padrão em todo desktop: o usuário escolhe o que pôr no gráfico. O desenho
// dos candles continua em legado/10-graficos.js, comum a range, volume e
// perfil; o saldo separado continua na ferramenta "Saldo acumulado" (cvd).
function dividirAltura(total) {
  const t = Math.max(0, Math.round(Number(total) || 0));
  const saldo = Math.min(t, Math.max(60, Math.round(t * 0.3)));
  return { precos: t - saldo, saldo };
}
const saldoCandlesLigado = () => { const c = document.getElementById("chk-candles-saldo"); return !!(c && c.checked === true); };
function mostrarSaldoCandles() {
  const box = document.getElementById("ch-candles-saldo");
  if (!box) return;
  const lig = saldoCandlesLigado();
  box.hidden = !lig;
  if (lig) {
    const sec = document.getElementById("sec-candles");
    box.style.height = `${dividirAltura(sec ? sec.clientHeight : 0).saldo}px`;
  }
  if (typeof e_ultimo !== "undefined" && e_ultimo && typeof renderGraficos === "function") renderGraficos(e_ultimo);
}
document.addEventListener("DOMContentLoaded", () => {
  const c = document.getElementById("chk-candles-saldo");
  if (c) c.addEventListener("change", mostrarSaldoCandles);
  addEventListener("resize", mostrarSaldoCandles);
});
registrarFerramenta({ id: "candles", nome: "Gráfico", arquivo: "ferramentas/candles.js", legada: "sec-candles",
  montar() {}, atualizar() {}, opcoes() {} });
