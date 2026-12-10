// Setzt Oberfläche, Browser-Anbindung, Worker, WebAssembly und Thesaurus zu einer HTML-Datei zusammen.
import { readFileSync, writeFileSync } from "node:fs";
import { gzipSync } from "node:zlib";

const ui = "../rv-app/ui/";
const read = (p) => readFileSync(p, "utf8");
const noClose = (s, what) => { if (/<\/script/i.test(s)) throw new Error(`${what} enthält </script`); return s; };

let html = read(ui + "index.html");
const css = read(ui + "style.css");
const app = noClose(read(ui + "app.js"), "app.js");
const shim = noClose(read("web/shim.js"), "shim.js");
const worker = noClose(read("web/worker.js"), "worker.js");
const glue = noClose(read("target-web/rv_web.js"), "glue");
const wasm = readFileSync("target-web/rv_web_bg.wasm").toString("base64");
const thes = gzipSync(readFileSync("../rv-app/resources/thesaurus.txt"), { level: 9 }).toString("base64");

const blocks = [
  `<script id="rv-launcher">window.RV_LAUNCHER = false;</script>`,
  `<script type="text/plain" id="rv-worker">${worker}</script>`,
  `<script type="text/plain" id="rv-glue">${glue}</script>`,
  `<script type="application/octet-stream" id="rv-wasm">${wasm}</script>`,
  `<script type="application/octet-stream" id="rv-thesaurus">${thes}</script>`,
  `<script>${shim}</script>`,
  `<script>${app}</script>`,
].join("\n");

const rep = (from, to) => { if (!html.includes(from)) throw new Error("fehlt: " + from); html = html.replace(from, () => to); };
rep(`<link rel="stylesheet" href="style.css">`, `<style>${css}</style>`);
rep(`<script src="app.js"></script>`, blocks);
rep(`<title>riddle-vault</title>`, `<title>riddle-vault</title>\n  <meta name="description" content="riddle-vault – Rätsel-Stick (Browser-Version, offline)">`);
writeFileSync("dist/riddle-vault.html", html);
console.log("dist/riddle-vault.html", (html.length / 1024 / 1024).toFixed(2), "MB");
