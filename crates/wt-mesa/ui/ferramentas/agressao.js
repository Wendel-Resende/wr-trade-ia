// r21: leitura de agressão (bloco "agressao" do estado)
const AG_TXT = {
  alta: "alta", baixa: "baixa", lateral: "lateral",
  compra_sem_avanco: "compra sem avanço", venda_sem_avanco: "venda sem avanço",
  compra_contra_queda: "compra contra queda", venda_contra_alta: "venda contra alta",
  indefinido: "indefinido", aquecendo: "juntando histórico", parado: "sem negócios recentes",
  esparso: "negócios espaçados", pouca_cobertura: "pouco lado conhecido",
  poucas_rajadas: "poucas rajadas", iniciativa: "iniciativa", absorvida: "absorvida",
  varredura: "varredura", comum: "comum", sem_referencia: "sem referência",
  avancou: "seguiu", parou: "parou", voltou: "voltou",
  parede: "parede visível", reposicao: "reposição", nivel_consumido: "nível consumido",
  sem_livro: "sem livro",
};
function agLivro(l) {
  if (!l) return "—";
  const t = AG_TXT[l.leitura] || l.leitura;
  if (l.leitura === "sem_livro") return t;
  return `${t} (${agSats(l.repouso_antes_sats)} → ${agSats(l.repouso_depois_sats)}, executou ${agSats(l.executado_sats)})`;
}
function agSats(s) {
  if (s === null || s === undefined) return "—";
  const neg = s < 0; let a = Math.abs(s);
  const w = Math.floor(a / 1e8), f = String(a % 1e8).padStart(8, "0").replace(/0+$/, "");
  return (neg ? "-" : "") + w + (f ? "." + f : "");
}
function agPreco(m) { return m === null || m === undefined ? "—" : px(m); }
function agHora(ms) {
  if (!ms) return "—";
  const d = new Date(ms);
  return d.toISOString().slice(11, 23);
}
function agCV(p) { return p ? `${agSats(p.compra_sats)} / ${agSats(p.venda_sats)}` : "—"; }
function renderAgressao(a) {
  const tend = $("ag-tend"), sub = $("ag-sub"), chip = $("chip-tend");
  if (!a) { tend.textContent = "—"; chip.textContent = "—"; return; }
  if (a.estado !== "ok") {
    const t = a.estado === "sem_negocios" ? "sem negócios ainda"
      : `leitura parada: ${a.falha || a.estado}`;
    tend.textContent = t; tend.className = "tend neutra"; chip.textContent = t;
    sub.textContent = "";
  } else {
    const td = a.tendencia || {};
    tend.textContent = td.rotulo || "—";
    tend.className = "tend " + (td.estado === "alta" ? "alta"
      : td.estado === "baixa" ? "baixa"
      : /contra|sem_avanco/.test(td.estado || "") ? "diverge" : "neutra");
    const base = td.motivo ? AG_TXT[td.motivo] : (AG_TXT[td.estado] || td.estado);
    chip.textContent = base + (td.confirmada ? " (confirmada)" : "");
    chip.className = td.estado === "alta" ? "pos" : td.estado === "baixa" ? "neg" : "";
    const ab = a.rajada_aberta;
    sub.textContent = `trecho ${a.trecho} · ${a.negocios_no_trecho} negócios no trecho · ` +
      `${a.rajadas_fechadas} rajadas fechadas, ${a.rajadas_pendentes} esperando 5 s` +
      (ab ? ` · rajada aberta: ${ab.lado} ${agSats(ab.quantidade_sats)} ${ATIVO.base}` : "") +
      ` · leitura às ${agHora(a.as_of_ms)}`;
  }
  $("ag-janelas").innerHTML = (a.janelas || []).map(j => {
    const est = j.motivo ? AG_TXT[j.motivo] : AG_TXT[j.estado] || j.estado;
    const lim = j.limiar_pontuacao === undefined ? "" :
      ` / ${j.limiar_relativo ? "" : "fixo "}${j.limiar_pontuacao}`;
    const sc = (j.pontuacao === null || j.pontuacao === undefined ? "—" : j.pontuacao) + lim;
    const cls = j.pontuacao > 0 ? "pos" : j.pontuacao < 0 ? "neg" : "";
    const desl = j.deslocamento_passos === null || j.deslocamento_passos === undefined
      ? "—" : px(j.deslocamento_passos * ATIVO.tick_micros);
    return `<tr><td class="txt">${j.duracao_s} s · ${est}${j.intensificando ? " ↑" : ""}</td>
      <td class="${cls}">${sc}</td><td class="${j.saldo_sats < 0 ? "neg" : "pos"}">${agSats(j.saldo_sats)}</td>
      <td>${desl}</td><td>${agCV(j.absorvidas)}</td><td>${agCV(j.iniciativas)}</td>
      <td>${agCV(j.varreduras)}</td></tr>`;
  }).join("");
  $("ag-rajadas").innerHTML = (a.rajadas || []).map(r => {
    const cls = r.lado === "compra" ? "pos" : r.lado === "venda" ? "neg" : "";
    return `<tr><td class="txt">${agHora(r.hora_ms)}</td><td class="txt ${cls}">${r.lado}</td>
      <td class="txt">${AG_TXT[r.tipo] || r.tipo || "—"}</td><td>${agSats(r.quantidade_sats)}</td>
      <td>${agPreco(r.preco_final_micros)}</td><td>${r.precos}</td>
      <td class="txt">${AG_TXT[r.desfecho] || "—"}${r.movimento_final_passos === null ? ""
        : ` (${px(r.movimento_final_passos * ATIVO.tick_micros)})`}</td>
      <td class="txt">${agLivro(r.livro)}</td></tr>`;
  }).join("") || `<tr><td class="txt" colspan="8">nenhuma rajada grande ou varredura ainda</td></tr>`;
  const pl = a.absorvidas_por_livro;
  $("ag-livro").innerHTML = pl ? ["parede", "reposicao", "nivel_consumido", "sem_livro"].map(k =>
    `${AG_TXT[k]} <b>${pl[k].compra} / ${pl[k].venda}</b>`).join(" · ") : "—";
  const c = a.contagem || {};
  $("ag-contagem").innerHTML = ["iniciativa", "absorvida", "varredura", "comum", "sem_referencia"]
    .filter(k => c[k]).map(k =>
      `${AG_TXT[k]} <b>${c[k].compra.rajadas} / ${c[k].venda.rajadas}</b>`).join(" · ");
  $("ag-nota").textContent = (a.recomecos && a.recomecos.length
    ? `Leitura recomeçou ${a.trecho - 1} vez(es): ${a.recomecos.join("; ")}. ` : "") +
    "Leitura descritiva do fluxo. Absorção é hipótese (agressão grande sem o preço seguir). Não é previsão nem recomendação.";
}


// parte 1: registrada no próprio arquivo (corpo ainda na seção da página)
registrarFerramenta({ id: "agressao", nome: "Leitura de agressão", arquivo: "ferramentas/agressao.js", legada: "sec-agressao", montar() {}, atualizar() {} });
