// Apoio dos testes da interface da mesa: roda os scripts clássicos da
// pasta ui num contexto do Node, com um DOM falso. Sem pacotes externos.
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

export const UI = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

// ordem dos <script src> do index.html: a mesma da janela
export const ORDEM_SCRIPTS = [...fs.readFileSync(path.join(UI, "index.html"), "utf8")
  .matchAll(/<script src="([^"]+)"><\/script>/g)].map(m => m[1]);

// objeto falso: toda propriedade é outro falso chamável; vira "" em texto
// e 0 em número; iterar não dá nada
export function falso() {
  const alvo = function () {};
  return new Proxy(alvo, {
    get(_, k) {
      if (k === Symbol.toPrimitive) return () => "";
      if (k === Symbol.iterator) return function* () {};
      if (k === "then") return undefined;
      return falso();
    },
    set() { return true; },
    apply() { return falso(); },
    construct() { return falso(); },
    has() { return true; },
  });
}

export function armazenamento(inicial = {}) {
  const m = new Map(Object.entries(inicial));
  return {
    getItem: (k) => (m.has(k) ? m.get(k) : null),
    setItem: (k, v) => { m.set(k, String(v)); },
    removeItem: (k) => { m.delete(k); },
    clear: () => m.clear(),
    key: (i) => [...m.keys()][i] ?? null,
    get length() { return m.size; },
    _mapa: m,
  };
}

// window: falso, exceto o que o teste definir (ex.: __SOLTA__)
function janelaFalsa(defs) {
  return new Proxy({}, {
    get(_, k) {
      if (Object.hasOwn(defs, k)) return defs[k];
      if (k === "__SOLTA__" || k === "__TAURI__") return undefined;
      return falso();
    },
    set(_, k, v) { defs[k] = v; return true; },
    has() { return true; },
  });
}

export function carregar(arquivos, extras = {}) {
  const nada = () => 0;
  const base = {
    document: falso(), navigator: falso(), location: falso(), screen: falso(),
    localStorage: extras.localStorage || armazenamento(),
    sessionStorage: armazenamento(),
    setInterval: nada, setTimeout: nada, clearInterval: nada, clearTimeout: nada,
    requestAnimationFrame: nada, cancelAnimationFrame: nada,
    getComputedStyle: () => falso(), matchMedia: () => falso(),
    ResizeObserver: falso(), MutationObserver: falso(), Audio: falso(), AudioContext: falso(),
    Image: falso(), CSS: falso(), HTMLElement: falso(), Event: falso(), CustomEvent: falso(),
    performance: { now: () => 0 }, devicePixelRatio: 1, innerWidth: 1600, innerHeight: 900,
    addEventListener: nada, removeEventListener: nada, alert: nada, confirm: () => false,
    fetch: falso(), Blob: falso(), URL, console,
  };
  base.window = janelaFalsa(Object.assign({}, extras.window || {}));
  const ctx = vm.createContext(Object.assign(base, extras.globais || {}));
  for (const a of arquivos) {
    const codigo = fs.readFileSync(path.join(UI, a), "utf8");
    vm.runInContext(codigo, ctx, { filename: a });
  }
  return ctx;
}

export const avaliar = (ctx, expr) => vm.runInContext(expr, ctx);
