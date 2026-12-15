// Funções usadas por vários scripts durante a carga (antes no 20-layouts;
// num arquivo só elas eram içadas, em arquivos separados precisam vir antes).
function lerJson(chave, padrao) {
  try { const v = JSON.parse(localStorage.getItem(chave) || "null"); return v == null ? padrao : v; }
  catch (e) { return padrao; }
}
function guardarJson(chave, v) {
  try { localStorage.setItem(chave, JSON.stringify(v)); } catch (e) { /* sem armazenamento: só não guarda */ }
}
