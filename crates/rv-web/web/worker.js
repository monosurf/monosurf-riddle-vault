// riddle-vault Rechen-Worker: lädt das WebAssembly-Modul und führt Aufrufe aus.
// Die Hauptseite schickt zuerst {init: {glue, wasm, thesaurus}}, danach {id, fn, args}.
"use strict";

let ready = null;

async function init({ glue, wasm, thesaurus }) {
  importScripts(URL.createObjectURL(new Blob([glue], { type: "text/javascript" })));
  await wasm_bindgen({ module_or_path: wasm });
  return wasm_bindgen.load_thesaurus(thesaurus);
}

// Ergebnisse mit Bytes ohne Kopie zurückgeben.
function transferables(v, out = []) {
  if (v instanceof Uint8Array) out.push(v.buffer);
  else if (v && typeof v === "object") for (const k in v) transferables(v[k], out);
  return out;
}

self.onmessage = async (e) => {
  const m = e.data;
  if (m.init) {
    ready = init(m.init);
    try { postMessage({ init: await ready }); } catch (err) { postMessage({ initError: String(err) }); }
    return;
  }
  const { id, fn, args } = m;
  try {
    await ready;
    const f = wasm_bindgen[fn];
    if (typeof f !== "function") throw new Error("Unbekannte Funktion " + fn);
    const a = fn === "stick_unlock"
      ? [...args, (done, total) => postMessage({ id, progress: { done, total } })]
      : args;
    const ok = f(...a);
    postMessage({ id, ok }, transferables(ok));
  } catch (err) {
    postMessage({ id, err: err && err.message ? err.message : String(err) });
  }
};
