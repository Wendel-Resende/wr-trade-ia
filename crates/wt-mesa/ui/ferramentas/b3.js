// B3 pela ProfitDLL: duração da leitura ao vivo, aviso de simulado e o
// pedido de pregão passado (Arquivo > pregão passado).

const ehB3 = (simbolo) => /^(WIN|WDO)/i.test(String(simbolo || "").trim());
const ehSimulado = (simbolo) => /^(WIN|WDO)SIM$/i.test(String(simbolo || "").trim());
// B3: grava até parar (0 = sem limite); Binance: como antes
const duracaoVivo = (simbolo) => ehB3(simbolo) ? 0 : 90;

// recusa na hora o que o gravador recusaria depois
function erroPregao(p) {
  if (!ehB3(p.simbolo)) return "escolha um contrato da B3: WIN ou WDO (ex.: WINZ26)";
  if (!/^\d{4}-\d{2}-\d{2}$/.test(p.dia)) return "escolha o dia do pregão";
  if (!/^\d{2}:\d{2}$/.test(p.de) || !/^\d{2}:\d{2}$/.test(p.ate)) return "preencha os dois horários";
  if (p.ate <= p.de) return "o horário final precisa ser depois do inicial";
  return "";
}

function notaPregao(txt) {
  const n = $("preg-nota");
  n.textContent = txt; n.style.display = txt ? "" : "none";
}

let pregao_baixando = false;
async function abrirPregao() {
  if (pregao_baixando) { await invoke("mesa_pregao_cancelar"); return; }
  const p = { simbolo: $("inp-preg-simbolo").value.trim().toUpperCase(), dia: $("inp-preg-dia").value,
              de: $("inp-preg-de").value, ate: $("inp-preg-ate").value };
  const erro = erroPregao(p);
  if (erro) { notaPregao(erro); return; }
  pregao_baixando = true;
  $("btn-pregao").textContent = "cancelar";
  try {
    await invoke("mesa_pregao_pedir", p);
    const t0 = Date.now();
    for (;;) {
      const r = await invoke("mesa_pregao_situacao");
      if (r.estado === "baixando") {
        notaPregao(`baixando ${p.simbolo} de ${p.dia}, das ${p.de} às ${p.ate}… ${Math.round((Date.now() - t0) / 1000)} s`);
        await new Promise(ok => setTimeout(ok, 500));
        continue;
      }
      if (r.estado === "falha") { notaPregao(r.motivo); break; }
      if (r.estado === "nenhum") { notaPregao("cancelado"); break; }
      notaPregao("abrindo o pregão…");
      const e = e_ultimo || {};
      if (e.ao_vivo && !e.vivo_parado && !e.vivo_terminal) await invoke("mesa_ao_vivo_parar");
      await invoke("mesa_carregar", { pasta: r.pasta });
      $("inp-pasta").value = r.pasta;
      notaPregao("");
      $("mn-arquivo").open = false;
      break;
    }
  } catch (err) { notaPregao(String(err && err.message || err)); }
  pregao_baixando = false;
  $("btn-pregao").textContent = "abrir pregão";
}
if ($("btn-pregao")) $("btn-pregao").onclick = abrirPregao;
