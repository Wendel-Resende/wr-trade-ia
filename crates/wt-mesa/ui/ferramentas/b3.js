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

// ---- chave da ProfitDLL (Arquivo > chave da ProfitDLL) ----
// a tela manda para o cofre do Windows e esquece: os campos são limpos e o
// conteúdo nunca volta

function textoChave(s) {
  if (s.ambiente) return "configurada fora da mesa";
  return s.guardada ? "guardada ✓" : "não guardada";
}

function erroChave(c) {
  if (!c.chave.trim()) return "preencha a chave de ativação";
  if (!c.usuario.trim()) return "preencha o usuário";
  if (!c.senha) return "preencha a senha";
  return "";
}

function mostrarChave(s) {
  $("chave-estado").textContent = textoChave(s);
  $("btn-chave-apagar").style.display = s.guardada ? "" : "none";
  $("btn-chave-guardar").textContent = s.guardada ? "trocar" : "guardar";
}

function limparChave() {
  for (const id of ["inp-chave", "inp-chave-usuario", "inp-chave-senha"]) $(id).value = "";
  verChave(false);
}

function verChave(sim) {
  $("chk-chave-ver").checked = sim;
  $("inp-chave").type = $("inp-chave-senha").type = sim ? "text" : "password";
}

async function guardarChave() {
  const c = { chave: $("inp-chave").value, usuario: $("inp-chave-usuario").value, senha: $("inp-chave-senha").value };
  const erro = erroChave(c);
  if (erro) { $("chave-nota").textContent = erro; return; }
  try {
    mostrarChave(await invoke("mesa_chave_guardar", c));
    limparChave();
    $("chave-nota").textContent = "Guardada. Ela é conferida pela Nelogica quando você iniciar um WIN ou WDO.";
  } catch (err) { $("chave-nota").textContent = String(err && err.message || err); }
}

async function apagarChave() {
  try {
    mostrarChave(await invoke("mesa_chave_apagar"));
    limparChave();
    $("chave-nota").textContent = "Apagada deste computador.";
  } catch (err) { $("chave-nota").textContent = String(err && err.message || err); }
}

if ($("det-chave")) {
  $("btn-chave-guardar").onclick = guardarChave;
  $("btn-chave-apagar").onclick = apagarChave;
  $("chk-chave-ver").onchange = (ev) => verChave(ev.target.checked);
  $("inp-chave-senha").onkeydown = (ev) => { if (ev.key === "Enter") guardarChave(); };
  $("det-chave").addEventListener("input", () => { $("chave-nota").textContent = ""; });
  // fechar sem guardar não deixa a senha digitada na tela
  $("det-chave").addEventListener("toggle", () => { if (!$("det-chave").open) limparChave(); });
  $("mn-arquivo").addEventListener("toggle", async () => {
    if (!$("mn-arquivo").open) { limparChave(); $("chave-nota").textContent = ""; return; }
    try { mostrarChave(await invoke("mesa_chave_situacao")); } catch { $("chave-estado").textContent = "não consegui conferir"; }
  });
}
