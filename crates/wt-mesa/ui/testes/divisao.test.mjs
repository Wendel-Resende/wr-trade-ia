// A divisão do index.html não muda o código: a concatenação dos scripts é
// o script antigo, o tema.css é o <style> antigo e tudo carrega em ordem.
import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { UI, ORDEM_SCRIPTS, carregar } from "./apoio.mjs";

const REF = "d536671";
const antigo = execFileSync("git", ["show", `${REF}:crates/wt-mesa/ui/index.html`], { cwd: UI, encoding: "utf8" });
const norm = (s) => s.replace(/\r\n/g, "\n").replace(/\s+$/, "");
const entre = (s, a, b) => { const i = s.indexOf(a), j = s.indexOf(b, i); return s.slice(i + a.length, j); };
// a divisão foi feita no commit DIVISAO; os arquivos são lidos de lá para o
// teste continuar provando aquela divisão depois das mudanças seguintes
const DIVISAO = "aa2cd00";
const ler = (a) => execFileSync("git", ["show", `${DIVISAO}:crates/wt-mesa/ui/${a}`], { cwd: UI, encoding: "utf8" });
const ordemDivisao = [...ler("index.html").matchAll(/<script src="([^"]+)"><\/script>/g)].map(m => m[1]);

// as funções içadas que precisaram vir antes ficam em legado/00-comum.js
// (só mudaram de lugar): fora dele, a concatenação é o script antigo sem
// elas; com ele, as linhas são as mesmas, só reordenadas
const linhas = (s) => norm(s).split("\n").filter(l => l.trim() !== "" && !l.startsWith("// Funções usadas por vários") && !l.startsWith("// num arquivo só elas"));

test("concatenação dos scripts é igual ao script antigo", () => {
  assert.ok(ordemDivisao.length > 0, "index.html sem <script src>");
  const scripts = ordemDivisao.filter(a => a.startsWith("legado/"));
  const velho = entre(antigo, "<script>\n", "</script>");
  assert.deepEqual(linhas(scripts.map(ler).join("\n")).sort(), linhas(velho).sort());
  const comum = linhas(ler("legado/00-comum.js")).join("\n");
  const semComum = norm(scripts.filter(a => a !== "legado/00-comum.js").map(ler).join(""));
  assert.equal(semComum, norm(velho.replace(/\r\n/g, "\n").replace(comum + "\n", "")));
});

test("tema.css é igual ao <style> antigo", () => {
  assert.equal(norm(ler("tema.css")), norm(entre(antigo, "<style>\n", "</style>")));
});

test("todos os scripts carregam sem ReferenceError", () => {
  assert.doesNotThrow(() => carregar(ORDEM_SCRIPTS));
});
