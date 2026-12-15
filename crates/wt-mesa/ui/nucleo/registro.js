// Registro de ferramentas (parte 1). Toda ferramenta da mesa cumpre o
// mesmo contrato e é desenhada dentro do molde de janela (nucleo/molde.js):
//   { id, nome, semAtivo?, visoes?: [{id, nome}], montar(corpo, ctx),
//     atualizar(e, ctx), opcoes?(painel, ctx), sair?(ctx) }
// O cabeçalho (nome, ativo e variação) é do molde, nunca da ferramenta.
// Puro: sem DOM. O catálogo de ids (CATALOGO) é lido na hora da validação.
const WT_FERRAMENTAS = {};
function validarFerramenta(f) {
  const p = [];
  if (!f || typeof f !== "object") return ["não é objeto"];
  const cat = typeof CATALOGO !== "undefined" ? CATALOGO : {};
  if (!Object.hasOwn(cat, f.id)) p.push(`id fora do catálogo: ${f.id}`);
  if (typeof f.nome !== "string" || !f.nome.trim()) p.push("sem nome");
  for (const k of ["montar", "atualizar"]) if (typeof f[k] !== "function") p.push(`sem ${k}`);
  for (const k of ["opcoes", "sair"]) if (f[k] !== undefined && typeof f[k] !== "function") p.push(`${k} não é função`);
  if (f.visoes !== undefined) {
    if (!Array.isArray(f.visoes)) p.push("visoes não é lista");
    else {
      const ids = f.visoes.map(v => v && v.id);
      if (ids.some(id => typeof id !== "string" || !id)) p.push("visão sem id");
      if (new Set(ids).size !== ids.length) p.push("visões com id repetido");
    }
  }
  return p;
}
function registrarFerramenta(f) {
  const p = validarFerramenta(f);
  // o adaptador (sem arquivo próprio) pode ser trocado pela ferramenta real
  const ja = f && WT_FERRAMENTAS[f.id];
  if (ja && !(ja.legada && !ja.arquivo)) p.push(`id repetido: ${f.id}`);
  if (p.length) throw new Error(`ferramenta inválida (${f && f.id}): ${p.join("; ")}`);
  WT_FERRAMENTAS[f.id] = f;
}
// adaptador das ferramentas que ainda vivem no código antigo: o corpo é a
// <section> que já existe na página; o desenho continua no laço antigo
function ferramentaLegada(id, secId, nome) {
  return { id, nome, legada: secId, montar() {}, atualizar() {} };
}
