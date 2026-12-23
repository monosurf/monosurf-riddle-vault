// riddle-vault Oberfläche (ohne Framework). Zwei Modi: Ersteller-Assistent und Stick.
"use strict";

const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args);
const listen = (ev, fn) => T.event.listen(ev, (e) => fn(e.payload));
const $app = document.getElementById("app");
const APP = { web: false }; // Browser-Version?

// ---------- kleine DOM-Hilfen ----------
function h(tag, attrs, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === undefined || v === null || v === false) continue;
    if (k === "class") el.className = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "value") el.value = v;
    else if (k === "checked") el.checked = !!v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const c of children.flat(Infinity)) {
    if (c === null || c === undefined || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return el;
}
function mount(...nodes) { $app.replaceChildren(...nodes); window.scrollTo(0, 0); }
function fmtSize(n) {
  const u = ["B", "KB", "MB", "GB", "TB"]; let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return (i ? n.toFixed(1) : n) + " " + u[i];
}
function fmtDate(s) { return s ? new Date(s * 1000).toLocaleString("de-DE") : ""; }
function msg(kind, text) { return h("div", { class: "msg " + kind }, text); }
function errText(e) { return typeof e === "string" ? e : (e && e.message) || String(e); }

function modal(title, body, buttons) {
  const root = document.getElementById("modal-root");
  return new Promise((resolve) => {
    const close = (v) => { root.replaceChildren(); resolve(v); };
    const back = h("div", { class: "modal-back" },
      h("div", { class: "modal" }, h("h2", {}, title), body,
        h("div", { class: "row", style: "justify-content:flex-end;margin-top:16px" },
          buttons.map((b) => h("button", { class: b.cls || "", onclick: () => close(b.value()) }, b.label)))));
    root.replaceChildren(back);
    const inp = back.querySelector("input"); if (inp) { inp.focus(); inp.select(); }
  });
}
async function askText(title, label, initial) {
  const inp = h("input", { type: "text", value: initial || "" });
  inp.addEventListener("keydown", (e) => { if (e.key === "Enter") e.target.closest(".modal").querySelector("button.primary").click(); });
  return modal(title, h("div", {}, h("label", {}, label), inp),
    [{ label: "Abbrechen", value: () => null }, { label: "OK", cls: "primary", value: () => inp.value.trim() || null }]);
}
async function confirmBox(title, text, okLabel, danger) {
  return modal(title, h("p", {}, text),
    [{ label: "Abbrechen", value: () => false }, { label: okLabel, cls: danger ? "danger" : "primary", value: () => true }]);
}

// ---------- Bild-Komponenten ----------
function imagePicker({ images, selection, ordered, onToggle, onRemove, order }) {
  // `order`: Anzeigereihenfolge (Indizes), z. B. gemischt. Auswahl bleibt bei den Original-Indizes.
  const idx = order || images.map((_, i) => i);
  return h("div", { class: "thumbs" }, idx.map((i) => { const src = images[i];
    const pos = selection.indexOf(i);
    return h("div", { class: "thumb" + (pos >= 0 ? " sel" : ""), onclick: () => onToggle(i) },
      h("img", { src, draggable: "false" }),
      pos >= 0 ? h("div", { class: "badge" }, ordered ? pos + 1 : "✓") : null,
      onRemove ? h("button", { class: "x", title: "Bild entfernen", onclick: (e) => { e.stopPropagation(); onRemove(i); } }, "×") : null);
  }));
}

function pointPicker({ src, cols, rows, point, showGrid, onPick }) {
  const img = h("img", { src, draggable: "false" });
  const box = h("div", { class: "pointbox" }, img);
  if (showGrid) {
    const lines = [];
    for (let c = 1; c < cols; c++) lines.push(`<line x1="${c / cols * 100}%" y1="0" x2="${c / cols * 100}%" y2="100%"/>`);
    for (let r = 1; r < rows; r++) lines.push(`<line x1="0" y1="${r / rows * 100}%" x2="100%" y2="${r / rows * 100}%"/>`);
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("class", "grid");
    svg.innerHTML = `<g stroke="rgba(255,255,255,.35)" stroke-width="1">${lines.join("")}</g>`;
    box.append(svg);
  }
  if (point) box.append(h("div", { class: "marker", style: `left:${point.x * 100}%;top:${point.y * 100}%` }));
  box.addEventListener("click", (e) => {
    const r = img.getBoundingClientRect();
    const x = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    const y = Math.min(1, Math.max(0, (e.clientY - r.top) / r.height));
    onPick({ x, y });
  });
  return box;
}

// ---------- Weltkarte (OpenStreetMap-Daten, ohne Bibliothek) ----------
// Kartenkacheln ohne Schlüssel (OpenStreetMap-Daten). Lädt eine Quelle nicht, wird automatisch die nächste
// probiert; man kann sie auch von Hand wählen. CARTO entfällt (zeigt seit 2026 „API KEY REQUIRED“).
// Der Anbieter sieht nur den angezeigten Ausschnitt, nie den Klick.
const TILES = [
  { name: "OpenStreetMap Deutschland", url: (z, x, y) => `https://tile.openstreetmap.de/${z}/${x}/${y}.png`, attr: "© OpenStreetMap-Mitwirkende" },
  { name: "OpenTopoMap", url: (z, x, y) => `https://${"abc"[(x + y) % 3]}.tile.opentopomap.org/${z}/${x}/${y}.png`, attr: "© OpenStreetMap-Mitwirkende, SRTM | © OpenTopoMap (CC-BY-SA)", maxZoom: 17 },
  { name: "OSM Humanitär", url: (z, x, y) => `https://${"abc"[(x + y) % 3]}.tile.openstreetmap.fr/hot/${z}/${x}/${y}.png`, attr: "© OpenStreetMap-Mitwirkende, Tiles: HOT / OSM France" },
  { name: "OpenStreetMap", url: (z, x, y) => `https://tile.openstreetmap.org/${z}/${x}/${y}.png`, attr: "© OpenStreetMap-Mitwirkende" },
];
const MAP_DEFAULT = { lat: 51, lon: 10, zoom: 5 };
const PLACE_COLORS = ["#e5484d", "#3e8ef7", "#30a46c", "#f5a524", "#8e4ec6", "#12a594", "#e93d82", "#6e56cf"];
function placeColor(i) { return PLACE_COLORS[i % PLACE_COLORS.length]; }

/** Kartenbild mit nummerierten Markierungen. marks: [{ x, y, r (Anteil Bildbreite), n, active }] */
function imageMarks({ src, marks, onPick }) {
  const box = pointPicker({ src, cols: 1, rows: 1, point: null, showGrid: false, onPick });
  for (const m of marks) {
    const col = placeColor((m.n || 1) - 1);
    if (m.r > 0) box.append(h("div", { class: "img-circle", style: `left:${m.x * 100}%;top:${m.y * 100}%;width:${2 * m.r * 100}%;border-color:${col};background:${col}26` }));
    box.append(h("div", { class: "map-pin num" + (m.active ? " active" : ""), style: `left:${m.x * 100}%;top:${m.y * 100}%;background:${col}` }, String(m.n || "")));
  }
  return box;
}
let tileProvider = 0;
const TS = 256;
function worldPx(lat, lon, z) {
  const n = TS * 2 ** z, s = Math.sin(Math.max(-85, Math.min(85, lat)) * Math.PI / 180);
  return [(lon + 180) / 360 * n, (0.5 - Math.log((1 + s) / (1 - s)) / (4 * Math.PI)) * n];
}
function pxToLatLon(x, y, z) {
  const n = TS * 2 ** z;
  const lon = x / n * 360 - 180;
  const lat = Math.atan(Math.sinh(Math.PI * (1 - 2 * y / n))) * 180 / Math.PI;
  return { lat, lon: ((lon + 540) % 360) - 180 };
}
function fmtCoord(p) { return `${p.lat.toFixed(5)}, ${p.lon.toFixed(5)}`; }
function fmtMeters(m) { return m >= 1000 ? `${(m / 1000).toLocaleString("de-DE")} km` : `${m} m`; }

/** view: {lat,lon,zoom} wird beim Verschieben direkt geändert. point: {lat,lon} oder null. radius: Meter (Kreis) oder 0. */
function geoMap({ view, point, radius, marks, onPick, onCenter, centerLabel, search = true }) {
  // marks: [{ lat, lon, radius (m, 0 = ohne Kreis), n (Nummer), active }]
  if (!marks) marks = point ? [{ lat: point.lat, lon: point.lon, radius: radius || 0 }] : [];
  const tiles = h("div", { class: "map-tiles" });
  const over = h("div", { class: "map-over" });
  const status = h("div", { class: "map-status", hidden: true });
  const attr = h("div", { class: "map-attr" }, TILES[tileProvider].attr);
  const source = h("select", { class: "map-source", title: "Kartenquelle", onchange: (e) => { tileProvider = +e.target.value; fails = 0; loaded = 0; attr.textContent = TILES[tileProvider].attr; draw(); } },
    TILES.map((t, i) => h("option", { value: i, selected: i === tileProvider }, t.name)));
  const box = h("div", { class: "map" }, tiles, over, status, attr, source);
  let fails = 0, loaded = 0;
  const size = () => [box.clientWidth || 600, box.clientHeight || 380];
  const draw = () => {
    const [w, hgt] = size(), z = view.zoom, n = 2 ** z;
    const [cx, cy] = worldPx(view.lat, view.lon, z);
    const left = cx - w / 2, top = cy - hgt / 2;
    const imgs = [];
    for (let ty = Math.floor(top / TS); ty <= Math.floor((top + hgt) / TS); ty++) {
      if (ty < 0 || ty >= n) continue;
      for (let tx = Math.floor(left / TS); tx <= Math.floor((left + w) / TS); tx++) {
        const img = h("img", { src: TILES[tileProvider].url(z, ((tx % n) + n) % n, ty), draggable: "false", alt: "",
          style: `left:${Math.round(tx * TS - left)}px;top:${Math.round(ty * TS - top)}px` });
        img.addEventListener("load", () => { loaded++; status.hidden = true; });
        img.addEventListener("error", () => {
          fails++;
          if (!loaded && fails >= 3 && tileProvider < TILES.length - 1) { tileProvider++; fails = 0; attr.textContent = TILES[tileProvider].attr; source.value = tileProvider; draw(); }
          else if (!loaded && fails >= 3) { status.hidden = false; status.textContent = "Karte lädt nicht (kein Internet oder Kartendienst gesperrt). Tipp: Kartenbild-Modus geht offline."; }
        });
        imgs.push(img);
      }
    }
    tiles.replaceChildren(...imgs);
    over.replaceChildren();
    for (const m of marks) {
      const [px, py] = worldPx(m.lat, m.lon, z);
      const x = px - left, y = py - top;
      const col = m.n ? placeColor(m.n - 1) : "#e5484d";
      if (m.radius > 0) {
        const mpp = 156543.034 * Math.cos(m.lat * Math.PI / 180) / n;
        const r = m.radius / mpp;
        over.append(h("div", { class: "map-circle", style: `left:${x - r}px;top:${y - r}px;width:${2 * r}px;height:${2 * r}px;border-color:${col};background:${col}26` }));
      }
      over.append(h("div", { class: "map-pin" + (m.n ? " num" : "") + (m.active ? " active" : ""), style: `left:${x}px;top:${y}px;background:${col}` }, m.n ? String(m.n) : ""));
    }
    if (onCenter) over.append(h("div", { class: "map-cross" }));
  };
  const zoomAt = (d, mx, my) => {
    const z2 = Math.max(2, Math.min(TILES[tileProvider].maxZoom || 18, view.zoom + d));
    if (z2 === view.zoom) return;
    const [w, hgt] = size();
    const [cx, cy] = worldPx(view.lat, view.lon, view.zoom);
    const ax = cx - w / 2 + (mx ?? w / 2), ay = cy - hgt / 2 + (my ?? hgt / 2); // Punkt unter der Maus bleibt stehen
    const f = 2 ** (z2 - view.zoom);
    const ncx = ax * f - (mx ?? w / 2) + w / 2, ncy = ay * f - (my ?? hgt / 2) + hgt / 2;
    Object.assign(view, pxToLatLon(ncx, ncy, z2), { zoom: z2 });
    draw();
  };
  let drag = null;
  box.addEventListener("pointerdown", (e) => {
    if (e.target.closest("button,input,select,.map-attr")) return;
    drag = { x: e.clientX, y: e.clientY, moved: 0, start: worldPx(view.lat, view.lon, view.zoom) };
    box.setPointerCapture(e.pointerId);
  });
  box.addEventListener("pointermove", (e) => {
    if (!drag) return;
    const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
    drag.moved = Math.max(drag.moved, Math.abs(dx) + Math.abs(dy));
    if (drag.moved < 4) return;
    Object.assign(view, pxToLatLon(drag.start[0] - dx, drag.start[1] - dy, view.zoom));
    draw();
  });
  box.addEventListener("pointerup", (e) => {
    const d = drag; drag = null;
    if (!d || d.moved >= 4 || !onPick) return;
    const r = box.getBoundingClientRect(), [w, hgt] = size();
    const [cx, cy] = worldPx(view.lat, view.lon, view.zoom);
    onPick(pxToLatLon(cx - w / 2 + (e.clientX - r.left), cy - hgt / 2 + (e.clientY - r.top), view.zoom));
  });
  box.addEventListener("wheel", (e) => { e.preventDefault(); const r = box.getBoundingClientRect(); zoomAt(e.deltaY < 0 ? 1 : -1, e.clientX - r.left, e.clientY - r.top); }, { passive: false });
  box.append(h("div", { class: "map-zoom" },
    h("button", { title: "näher", onclick: () => zoomAt(1) }, "+"),
    h("button", { title: "weiter weg", onclick: () => zoomAt(-1) }, "−")));
  if (onCenter) box.append(h("button", { class: "primary map-set", onclick: () => onCenter({ lat: view.lat, lon: view.lon }) }, centerLabel || "Ort hier festlegen"));
  new ResizeObserver(() => draw()).observe(box);
  setTimeout(draw, 0);

  if (!search) return box;
  const q = h("input", { type: "text", placeholder: "Ort suchen, z. B. Rostock Stadthafen" });
  const out = h("span", { class: "muted small" });
  const go = async () => {
    const term = q.value.trim(); if (!term) return;
    out.textContent = "Suche …";
    try {
      let hit = null;
      try {
        const r = await fetch(`https://photon.komoot.io/api/?limit=1&q=${encodeURIComponent(term)}`);
        const j = await r.json(); const f = j.features && j.features[0];
        if (f) hit = { lat: f.geometry.coordinates[1], lon: f.geometry.coordinates[0] };
      } catch {
        const r = await fetch(`https://nominatim.openstreetmap.org/search?format=json&limit=1&q=${encodeURIComponent(term)}`);
        const j = await r.json(); if (j[0]) hit = { lat: +j[0].lat, lon: +j[0].lon };
      }
      if (!hit) { out.textContent = "Nichts gefunden."; return; }
      Object.assign(view, hit, { zoom: Math.max(view.zoom, 14) }); out.textContent = ""; draw();
    } catch { out.textContent = "Suche geht nicht (kein Internet?)."; }
  };
  q.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); go(); } });
  return h("div", {}, h("div", { class: "row", style: "margin-bottom:8px" }, q, h("button", { onclick: go }, "Suchen"), out), box);
}

// =====================================================================
//                         ERSTELLER-ASSISTENT
// =====================================================================

const GRIDS = { fein: [16, 10], mittel: [12, 8], grob: [8, 6] };
const GEO_RADII = [25, 50, 100, 200, 500, 1000, 2000, 5000];
const MIN_CHOICES = 2, MAX_CHOICES = 12;
const IMG_RADII = [1, 2, 3, 5, 8, 12];
const MAX_PLACES = 8;
function binom(n, k) { let r = 1; for (let i = 1; i <= k; i++) r = r * (n - k + i) / i; return Math.round(r); }

const C = {
  step: 0,
  target: null, targetInfo: null,
  title: "", introText: "", videos: [], password: "", password2: "",
  stations: [],     // {type, ...}
  previews: {},     // Pfad -> Data-URL
  result: null, creating: false, progress: { step: "", pct: 0 }, error: null, limitOn: false, limitMax: 5,
  shuffle: true,   // Bilder auf dem Stick bei jedem Start mischen
  two: { on: false, sticks: false, keyTarget: null },
  optNeed: null,   // so viele Kann-Stationen müssen stimmen (null = alle bis auf eine)
  fillOn: false, fillGb: 4, // Stick mit gleich aussehenden Blöcken auffüllen
  levelsOn: false, // Stationen in Ebenen aufteilen; st.newLevel markiert den Beginn einer Ebene
  decoy: { on: false, zipPassword: "", zipName: "Privat", template: "konten", docName: "", docText: null, zipFiles: [], files: [], stageOn: true, stageTemplate: "elsa", stage: null },
};
// Höchstens 5 Ebenen: Der Stick hat immer 6 gleiche Tresor-Plätze, einer bleibt für den Scheintresor.
const MAX_LEVELS = 5;

// Vorlagen für das Köder-Dokument. Alles erfunden, ohne echte Firmen oder Personen.
function randDigits(n) { return Array.from(crypto.getRandomValues(new Uint8Array(n)), (x) => x % 10).join(""); }
function randCode(n) { const a = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789!%?#"; return Array.from(crypto.getRandomValues(new Uint32Array(n)), (x) => a[x % a.length]).join(""); }
const DECOY_TEMPLATES = {
  konten: { label: "Zugangsdaten und Codes", name: "Zugangsdaten.txt", text: () => `PRIVAT - nicht weitergeben

E-Mail (privat)
  Passwort: ${randCode(12)}

Online-Banking
  Zugangsnummer: ${randDigits(10)}
  PIN: ${randDigits(5)}

Tresor im Keller
  Code: ${randDigits(2)}-${randDigits(2)}-${randDigits(2)}

Ersatzschlüssel: hinter der Verkleidung, linke Seite
` },
  versteck: { label: "Notiz über ein Versteck", name: "Nicht_vergessen.txt", text: () => `Nur für mich.

Das Bargeld liegt nicht mehr am alten Platz.
Neuer Ort: Schuppen, unter der dritten Diele von der Tür aus.
Die Kassette hat den Code ${randDigits(4)}.

Im Umschlag: ${randDigits(1)}.${randDigits(3)} Euro, Stand letzter Sommer.
Niemandem davon erzählen.
` },
  leer: { label: "kein Dokument (nur eigene Dateien)", name: "", text: () => "" },
};
// Vorlagen für das Schein-Rätsel. Personen frei erfunden; es gibt keine richtigen Antworten.
const sq = (text) => ({ type: "question", text, options: ["", "", ""], many: false });
const sc = (text, options) => ({ type: "choice", text, options, many: false });
const STAGE_TEMPLATES = {
  elsa: { label: "Großmutter Elsa", make: () => ({ name: "Elsa", text: "", stations: [
    sq("Wie hieß Elsas Hund?"), sc("Was gab es bei Elsa jeden Sonntag?", ["Rouladen", "Hühnersuppe", "Apfelkuchen", "Kartoffelpuffer", "Sauerbraten", "Milchreis"]),
    sq("Wohin ist Elsa im Sommer immer gefahren?"), sq("Was hat Elsa in der alten Keksdose aufbewahrt?")] }) },
  jonas: { label: "Schulfreund Jonas", make: () => ({ name: "Jonas", text: "", stations: [
    sq("Welchen Spitznamen hatte Jonas in der Klasse?"), sq("Was ist Jonas auf der Klassenfahrt verloren gegangen?"),
    sc("Welches Instrument hat Jonas gelernt?", ["Gitarre", "Schlagzeug", "Klavier", "Trompete", "Geige", "Akkordeon"]), sq("Wo haben wir Jonas zum letzten Mal getroffen?")] }) },
  leer: { label: "leer (alles selbst schreiben)", make: () => ({ name: "", text: "", stations: [sq("")] }) },
};
const MAX_STAGE = 8;
function decoyStage() {
  const d = C.decoy;
  if (!d.stage) d.stage = STAGE_TEMPLATES[d.stageTemplate].make();
  return d.stage;
}
const stageOptions = (q) => q.options.map((o) => o.trim()).filter(Boolean);
function stageProblem() {
  const d = C.decoy;
  if (!d.on || !d.stageOn) return null;
  const s = decoyStage();
  if (!s.name.trim()) return "Schein-Rätsel: Der Name der Person fehlt.";
  if (!s.stations.length) return "Schein-Rätsel: Mindestens eine Frage anlegen.";
  const i = s.stations.findIndex((q) => !q.text.trim() || (q.type === "choice" && stageOptions(q).length < 2));
  return i < 0 ? null : `Schein-Rätsel: Frage ${i + 1} ist unvollständig` + (s.stations[i].text.trim() ? " (mindestens 2 Antworten)." : " (Text fehlt).");
}
function stageReq() {
  if (!C.decoy.stageOn) return null;
  const s = decoyStage();
  return { name: s.name.trim(), text: s.text.trim(), stations: s.stations.map((q) => (q.type === "choice"
    ? { type: "choice", text: q.text.trim(), options: stageOptions(q), pick: q.many ? 0 : 1 } : { type: "question", text: q.text.trim() })) };
}
function stagePanel(rerender, refresh) {
  const d = C.decoy;
  const box = h("label", { class: "check" }, h("input", { type: "checkbox", id: "stage-on", checked: d.stageOn, onchange: (e) => { d.stageOn = e.target.checked; rerender(); } }),
    "Schein-Rätsel davor zeigen: Nach falscher Lösung geht es scheinbar weiter, mit Fragen zu einer erfundenen Person.");
  if (!d.stageOn) return h("div", {}, h("h3", { style: "margin-top:14px" }, "Schein-Rätsel"), box);
  const s = decoyStage();
  const field = (get, set, attrs) => h("input", { type: "text", value: get, ...attrs, oninput: (e) => { set(e.target.value); refresh(); } });
  return h("div", { id: "stage-panel" }, h("h3", { style: "margin-top:14px" }, "Schein-Rätsel"), box,
    h("p", { class: "muted small" }, "Geprüft wird wie bisher erst am Ende und alles zusammen. Im Schein-Rätsel ist jede Antwort recht, danach öffnet sich der Scheintresor."),
    h("label", {}, "Vorlage"),
    h("select", { style: "width:auto", id: "stage-template", onchange: (e) => { d.stageTemplate = e.target.value; d.stage = null; rerender(); } },
      Object.entries(STAGE_TEMPLATES).map(([k, t]) => h("option", { value: k, selected: k === d.stageTemplate }, t.label))),
    h("label", {}, "Name der erfundenen Person"),
    field(s.name, (v) => s.name = v, { id: "stage-name", maxlength: 60 }),
    h("label", {}, "Überleitung (leer = Standard)"),
    field(s.text, (v) => s.text = v, { maxlength: 400, placeholder: "Der erste Teil liegt hinter dir. Beantworte jetzt noch die Fragen zu dieser Person." }),
    s.stations.map((q, i) => h("div", { class: "panel stage-q", style: "background:var(--panel2);margin-top:10px" },
      h("div", { class: "row spread" }, h("strong", {}, `Frage ${i + 1}`),
        h("div", { class: "row" },
          h("select", { style: "width:auto", onchange: (e) => { q.type = e.target.value; rerender(); } },
            h("option", { value: "question", selected: q.type === "question" }, "Antwort eintippen"), h("option", { value: "choice", selected: q.type === "choice" }, "Antworten zur Auswahl")),
          h("button", { class: "x", title: "entfernen", disabled: s.stations.length < 2, onclick: () => { s.stations.splice(i, 1); rerender(); } }, "×"))),
      field(q.text, (v) => q.text = v, { maxlength: 200, placeholder: "Frage zur erfundenen Person" }),
      q.type === "choice" ? h("div", {},
        h("label", {}, "Antworten (leere Felder zählen nicht)"),
        q.options.map((o, j) => field(o, (v) => q.options[j] = v, { maxlength: 60, style: "margin-bottom:4px" })),
        h("div", { class: "row" },
          q.options.length < MAX_CHOICES ? h("button", { class: "small", onclick: () => { q.options.push(""); rerender(); } }, "+ Antwort") : null,
          h("label", { class: "check small" }, h("input", { type: "checkbox", checked: q.many, onchange: (e) => { q.many = e.target.checked; } }), "mehrere anklickbar"))) : null)),
    s.stations.length < MAX_STAGE ? h("button", { style: "margin-top:8px", onclick: () => { s.stations.push(sq("")); rerender(); } }, "+ Frage") : null,
    bubbles([
      ["+", "Wer rät, hält den ersten Teil für gelöst und verschwendet Zeit mit einer Person, die es nicht gibt."],
      ["+", `Dein eigenes Warnzeichen: Taucht „${s.name.trim() || "diese Person"}“ auf, hast du dich vertippt. Dann „Zurück“ und noch einmal von vorn.`],
      ["-", "Ändere die Vorlage. Wer riddle-vault kennt, erkennt sie sonst sofort."],
      ["-", "Wer das Programm genau kennt, weiß beim zweiten Rätsel, dass der erste Teil falsch war."],
    ]));
}
function decoyDoc() {
  const d = C.decoy;
  if (d.docText == null) { const t = DECOY_TEMPLATES[d.template]; d.docName = t.name; d.docText = t.text(); }
  return d;
}
const decoyZipUsed = () => { const d = decoyDoc(); return !!(d.docText.trim() || d.zipFiles.length); };
const decoyProblem = () => {
  const d = decoyDoc();
  if (!d.on) return null;
  if (decoyZipUsed() && !d.zipPassword) return "Scheintresor: Für die ZIP-Datei fehlt ein Passwort.";
  if (!decoyZipUsed() && !d.files.length) return "Scheintresor: Er wäre leer. Ein Dokument oder eigene Dateien hinzufügen.";
  return stageProblem();
};
const decoyReq = () => { const d = decoyDoc(); return d.on ? { zip_password: d.zipPassword, zip_name: d.zipName, doc_name: d.docName, doc_text: d.docText, zip_files: d.zipFiles, files: d.files, stage: stageReq() } : null; };

function decoyPanel() {
  const d = decoyDoc();
  const rerender = () => renderCreator();
  const fileList = (list) => h("div", {}, list.map((p, i) => h("div", { class: "row" }, h("span", { class: "chip" }, fileLabel(p)),
    h("button", { class: "x", title: "entfernen", onclick: () => { list.splice(i, 1); rerender(); } }, "×"))),
    h("button", { onclick: async () => { const ps = await invoke("pick_files", { kind: "any", multiple: true }); list.push(...ps); rerender(); } }, "+ Dateien"));
  const problem = h("div", {}, decoyProblem() ? msg("warn", decoyProblem()) : null);
  // Beim Tippen nicht neu zeichnen (sonst springt der Cursor), nur Hinweis und Weiter-Knopf anpassen.
  const refresh = () => { problem.replaceChildren(...(decoyProblem() ? [msg("warn", decoyProblem())] : [])); setNext(!decoyProblem()); };
  return h("div", { class: "panel", id: "decoy-panel" },
    h("h2", {}, "Scheintresor"),
    h("label", { class: "check" }, h("input", { type: "checkbox", checked: d.on, onchange: (e) => { d.on = e.target.checked; rerender(); } }),
      "Scheintresor anlegen: Passen die Antworten zu keiner Ebene, öffnet sich still dieser Tresor statt einer Fehlermeldung."),
    d.on ? null : msg("info", "Ohne Scheintresor: Bei falschen Antworten erscheint eine Fehlermeldung, und man kann es noch einmal versuchen. Begrenzt du im Schritt „Schreiben“ die Versuche, wird danach gesperrt; öffnen geht dann nur noch mit dem Notfall-Code."),
    d.on ? h("div", {},
      stagePanel(rerender, refresh),
      h("h3", { style: "margin-top:14px" }, "Köder-Dokument (in einer ZIP mit Passwort)"),
      h("label", {}, "Vorlage"),
      h("select", { style: "width:auto", onchange: (e) => { d.template = e.target.value; d.docText = null; rerender(); } },
        Object.entries(DECOY_TEMPLATES).map(([k, t]) => h("option", { value: k, selected: k === d.template }, t.label))),
      d.template === "leer" ? null : h("div", {},
        h("label", {}, "Name des Dokuments"),
        h("input", { type: "text", value: d.docName, oninput: (e) => d.docName = e.target.value }),
        h("label", {}, "Inhalt (frei änderbar)"),
        h("textarea", { class: "decoy-text", rows: 10, oninput: (e) => { d.docText = e.target.value; refresh(); } }, d.docText)),
      h("label", {}, "Name der ZIP-Datei"),
      h("input", { type: "text", value: d.zipName, oninput: (e) => d.zipName = e.target.value }),
      h("label", {}, "Passwort der ZIP-Datei"),
      h("input", { type: "text", id: "zip-password", autocomplete: "off", value: d.zipPassword, placeholder: "steht danach nirgends auf dem Stick", oninput: (e) => { d.zipPassword = e.target.value; refresh(); } }),
      h("label", {}, "Weitere Dateien mit in die ZIP"), fileList(d.zipFiles),
      h("h3", { style: "margin-top:14px" }, "Dateien offen im Scheintresor"),
      fileList(d.files),
      problem,
      bubbles([
        ["+", "Leg ein paar glaubwürdige Dateien dazu (Fotos, Unterlagen). Ein Tresor mit nur einer Datei fällt auf."],
        d.zipPassword && d.zipPassword.length < 8 ? ["-", "Kurzes ZIP-Passwort: in Minuten geknackt, dann fliegt der Köder auf."] : ["+", "AES-verschlüsselt: Zum Öffnen braucht man 7-Zip, der Windows-Explorer kann das nicht."],
        ["-", "Wer zweimal Unsinn eingibt, landet zweimal hier. Gegen Kenner des Programms hilft der Scheintresor nicht."],
        ["-", "Vertippst du dich selbst, landest du ohne Fehlermeldung hier (mit Schein-Rätsel: erst dort). Deine echten Dateien sind dann nur nicht sichtbar."],
      ])) : null);
}

// --- Schritt 4: Scheintresor (freiwillig) ---
function viewDecoy() {
  return h("div", {}, decoyPanel(), navButtons(!decoyProblem()));
}

// ---------- Erklär-Blasen für Fachbegriffe ----------
const GLOSSARY = [
  [/Scheintresor[a-z]*/, "Ein zweiter, harmloser Tresor. Er öffnet sich, wenn die Antworten falsch sind, damit ein Fremder glaubt, er sei am Ziel."],
  [/Schein-Rätsel[a-z]*/, "Ein zweites Rätsel über eine erfundene Person. Es erscheint nur, wenn das echte Rätsel falsch gelöst wurde, und endet immer im Scheintresor."],
  [/Köder-Dokument[a-z]*/, "Eine erfundene Datei im Scheintresor, die wichtig aussieht."],
  [/Notfall-Code[a-z]*/, "Ein langer Code, der den Stick ohne Rätsel öffnet. Ausdrucken und getrennt vom Stick aufbewahren."],
  [/Start-Passwort[a-z]*/, "Wird abgefragt, bevor Video, Bilder und Fragen erscheinen. Darf leer bleiben."],
  [/Ebenen?(?![a-zäöü])/, "Stufen im Rätsel. Wer mehr Stationen richtig löst, sieht mehr Dateien."],
  [/Kann-Station[a-z]*/, "Diese Station darf falsch sein, solange genug andere Kann-Stationen stimmen. Beim Lösen merkt man ihr das nicht an."],
  [/Pflicht-Station[a-z]*/, "Diese Station muss stimmen. Alle Stationen ohne Haken bei „Kann-Station“ sind Pflicht."],
  [/Stationen?(?![a-zäöü])/, "Eine einzelne Aufgabe im Rätsel, zum Beispiel eine Frage oder ein Bild."],
  [/Stick auffüllen|[Aa]uffüllen|Auffüllens/, "Der Stick wird mit unlesbaren Blöcken vollgeschrieben. So sieht niemand, wie viele Daten wirklich darauf sind."],
  [/Rauschen/, "Beim Sperren werden ein paar zufällige Blöcke neu geschrieben, damit nicht nur deine Änderungen auffallen."],
  [/Auffrischen/, "Alle Blöcke werden neu verschlüsselt. Ein Vergleich mit einer alten Kopie zeigt dann überall Änderungen."],
  [/\d*\s?Bit(?![a-zäöü])/, "Maß für die Stärke. Jedes Bit mehr verdoppelt, wie oft ein Angreifer raten muss. 20 Bit sind etwa eine Million Möglichkeiten."],
  [/Versuche begrenzen|Versuchslimit|Anzahl der Versuche/, "Nach so vielen Fehlversuchen ist Schluss. Wer den Stick vorher kopiert, umgeht das."],
  [/Richtig sein müssen/, "Wie viele Zuordnungen oder Orte stimmen müssen, damit die Station als gelöst gilt."],
  [/AES/, "Ein weit verbreitetes, sicheres Verschlüsselungsverfahren."],
  [/7-Zip/, "Ein kostenloses Programm zum Öffnen verschlüsselter ZIP-Dateien."],
  [/MIDI-Datei/, "Eine Datei, die nur die Noten eines Stücks enthält, keinen Ton."],
];
function hideTip() { document.getElementById("tip")?.remove(); }
function showTip(el, text) {
  hideTip();
  const tip = h("div", { id: "tip", role: "tooltip" }, text);
  document.body.append(tip);
  const r = el.getBoundingClientRect();
  tip.style.left = Math.max(8, Math.min(r.left, window.innerWidth - tip.offsetWidth - 8)) + "px";
  tip.style.top = (r.bottom + tip.offsetHeight + 12 < window.innerHeight ? r.bottom + 6 : r.top - tip.offsetHeight - 6) + "px";
}
function term(word, text) {
  const show = (e) => showTip(e.currentTarget, text);
  return h("span", { class: "term", tabindex: "0", "aria-label": `${word}: ${text}`,
    onmouseenter: show, onfocus: show, onmouseleave: hideTip, onblur: hideTip,
    // In einer Beschriftung soll das Antippen nicht das Häkchen umschalten.
    onclick: (e) => { e.preventDefault(); e.stopPropagation(); show(e); },
    onkeydown: (e) => { if (e.key === "Escape") hideTip(); } }, word);
}
// Markiert in jedem Kasten das erste Vorkommen jedes Begriffs.
function explain(root) {
  hideTip();
  const seen = new Map();
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const nodes = [];
  while (walker.nextNode()) nodes.push(walker.currentNode);
  for (let node of nodes) {
    const parent = node.parentElement;
    if (!parent || parent.closest("button, input, select, option, textarea, a, summary, h1, .steps, .term, canvas")) continue;
    const box = parent.closest(".panel") || root;
    const done = seen.get(box) || seen.set(box, new Set()).get(box);
    // In Flex-Zeilen würde jeder Textteil ein eigenes Element mit Abstand: vorher zusammenfassen.
    if (getComputedStyle(parent).display.includes("flex") && GLOSSARY.some(([re], i) => !done.has(i) && re.test(node.data))) {
      const wrap = document.createElement("span");
      node.replaceWith(wrap); wrap.append(node);
    }
    for (;;) {
      let best = null;
      GLOSSARY.forEach(([re, text], i) => {
        if (done.has(i)) return;
        const m = re.exec(node.data);
        if (m && (!best || m.index < best.m.index)) best = { m, i, text };
      });
      if (!best) break;
      done.add(best.i);
      const word = node.splitText(best.m.index);
      const rest = word.splitText(best.m[0].length);
      word.replaceWith(term(word.data, best.text));
      node = rest;
    }
  }
}
window.addEventListener("scroll", hideTip, true);

// Ende (exklusiv) der Stationen je Ebene; leer = eine Ebene.
function levelEnds() {
  if (!C.levelsOn) return [];
  const ends = [];
  C.stations.forEach((st, i) => { if (i > 0 && st.newLevel) ends.push(i); });
  ends.push(C.stations.length);
  return ends.length > 1 ? ends : [];
}
function levelOf(idx) { return levelEnds().filter((e) => e <= idx).length; }
const STEPS = ["Stick", "Intro", "Stationen", "Scheintresor", "Stärke", "Schreiben"];
const MAX_WORDS = 8, MIN_IMAGES = 2, MAX_IMAGES = 25, MAX_ALT_COMBOS = 32;
const splitAlts = (s) => (s || "").split(/[,;]/).map((x) => x.trim()).filter(Boolean);

async function preview(path) {
  if (!C.previews[path]) C.previews[path] = await invoke("image_preview", { path, max: 700 });
  return C.previews[path];
}

// Bis zu welchem Schritt man springen darf: bis zum ersten unvollständigen.
function maxStep() {
  if (!(C.target && C.targetInfo && !C.targetInfo.has_vault)) return 0;
  if (!introValid()) return 1;
  if (!(C.stations.length && C.stations.every(stationValid))) return 2;
  if (optionalProblem() || twoProblem()) return 2;
  if (decoyProblem()) return 3;
  return 5;
}
function stepsBar() {
  const max = C.creating || C.result ? -1 : maxStep();
  return h("div", { class: "steps" }, STEPS.map((s, i) =>
    h("span", { class: (i === C.step ? "on" : i < C.step ? "done" : "") + (i <= max && i !== C.step ? " jump" : ""),
      title: i <= max && i !== C.step ? `Zu „${s}“ springen` : null,
      onclick: i <= max && i !== C.step ? () => { C.step = i; renderCreator(); } : null }, `${i + 1}. ${s}`)));
}
// Zur Station springen (im Schritt Stationen)
function jumpToStation(i) {
  const go = () => document.getElementById(`st-${i}`)?.scrollIntoView({ behavior: "smooth", block: "start" });
  if (C.step !== 2) { C.step = 2; renderCreator(); setTimeout(go, 300); } else go();
}
function stationTitle(st) {
  return st.type === "question" ? (st.text.trim() ? `Frage: ${st.text.trim().slice(0, 30)}` : "Frage")
    : st.type === "image_point" ? "Stelle im Bild" : st.type === "places" ? `Ortsrätsel${st.text.trim() ? " „" + st.text.trim() + "“" : ""}`
    : st.type === "choice" ? (st.text.trim() ? `Auswahl: ${st.text.trim().slice(0, 30)}` : "Auswahlfrage")
    : st.type === "match" ? "Zuordnen" : st.type === "melody" ? "Melodie" : st.type === "rhythm" ? "Rhythmus" : "Bilder";
}
function stationJumpBar() {
  if (C.stations.length < 2) return null;
  return h("div", { class: "jumpbar" }, h("span", { class: "muted small" }, "Springen zu:"),
    C.stations.map((st, i) => h("button", { class: "small" + (stationValid(st) ? "" : " incomplete"), title: stationValid(st) ? "" : "noch unvollständig", onclick: () => jumpToStation(i) },
      `${i + 1} ${stationTitle(st)}`)));
}
// Prüft alle Stationen wie beim Schreiben und zeigt Hinweise mit Sprung zur Station.
async function stationProblems() {
  let res = [];
  try { res = await invoke("check_stations", { stations: C.stations.map(toReq) }); } catch (e) { return [[-1, errText(e)]]; }
  return res.map((r, i) => [i, r]).filter(([, r]) => r);
}
function problemsBox(problems) {
  if (!problems.length) return null;
  return h("div", { class: "msg err" }, h("strong", {}, "Bitte vor dem Schreiben korrigieren:"),
    h("ul", {}, problems.map(([i, r]) => h("li", {}, i >= 0 ? [`Station ${i + 1} (${stationTitle(C.stations[i])}): ${r} `,
      h("button", { class: "link small", onclick: () => jumpToStation(i) }, "→ hinspringen")] : r))));
}
// Weiter-Knopf nach Eingaben aktualisieren, ohne die Ansicht neu zu zeichnen (Fokus bleibt).
function setNext(ok) {
  const b = document.getElementById("nav-next");
  if (b) b.disabled = !ok;
}
function navButtons(canNext, nextLabel) {
  return h("div", { class: "row spread", style: "margin-top:12px" },
    C.step > 0 ? h("button", { onclick: () => { C.step--; renderCreator(); } }, "← Zurück") : h("span"),
    h("button", { id: "nav-next", class: "primary", disabled: !canNext, onclick: () => { C.step++; renderCreator(); } }, nextLabel || "Weiter →"));
}

function renderCreator() {
  const views = [viewTarget, viewIntro, viewStations, viewDecoy, viewStrength, viewWrite];
  // Innerhalb eines Schritts (z. B. Antwort hinzufügen) Scrollposition halten statt nach oben zu springen.
  const keep = C.lastStep === C.step ? window.scrollY : null;
  C.lastStep = C.step;
  Promise.resolve(views[C.step]()).then((v) => {
    mount(h("div", { class: "wrap" },
      h("div", { class: "row spread" }, h("h1", {}, "riddle-vault"), h("span", { class: "muted small" }, "Rätsel-Stick erstellen")),
      stepsBar(), v));
    explain($app);
    if (keep !== null) window.scrollTo(0, keep);
    if (C.focusAdd != null) { document.querySelector(`[data-add="${C.focusAdd}"]`)?.focus({ preventScroll: true }); C.focusAdd = null; }
  });
}

// --- Schritt 1: Ziel ---
// Alten Rätsel-Stick leeren: Bestätigung mit Name, Dateizahl und Eingabe von LEEREN.
async function clearTarget(info) {
  const inp = h("input", { type: "text", placeholder: "LEEREN", autocomplete: "off" });
  const ok = await modal("Stick leeren?", h("div", {},
    h("p", {}, `Alle ${info.files} Dateien auf „${info.name}“ werden gelöscht${info.has_vault ? ", auch der alte Tresor mit allem Inhalt" : ""}. Das lässt sich in der App nicht rückgängig machen.`),
    h("p", { class: "small muted" }, "Das liegt dort:"),
    h("ul", { class: "clear-preview" }, (info.preview || []).slice(0, 12).map((n) => h("li", {}, n)),
      (info.preview || []).length > 12 ? h("li", { class: "muted" }, `… und ${info.preview.length - 12} weitere`) : null),
    h("p", { class: "small" }, "Prüfe, ob das wirklich der USB-Stick ist und nicht ein Ordner auf deinem PC."),
    msg("warn", "Kein sicheres Löschen: Auf USB-Sticks (FAT32/exFAT) lassen sich gelöschte Dateien mit Spezialprogrammen oft wiederherstellen" + (info.has_vault ? ". Der alte Tresor bleibt zwar verschlüsselt, aber wer ihn wiederherstellt, kann weiter raten" : "") + ". Wer das ausschließen will: Stick in Windows vollständig formatieren (ohne „Schnellformatierung“) oder mit diskpart „clean all“."),
    h("label", {}, "Zum Bestätigen LEEREN eintippen"), inp),
    [{ label: "Abbrechen", value: () => false }, { label: "Alles löschen", cls: "danger", value: () => inp.value.trim().toUpperCase() === "LEEREN" }]);
  if (!ok) return;
  try {
    const n = await invoke("clear_target", { path: C.target, files: info.files });
    C.targetInfo = await invoke("inspect_target", { path: C.target });
    C.error = null; C.cleared = n;
  } catch (e) { C.error = errText(e); }
  renderCreator();
}

function viewTarget() {
  const info = C.targetInfo;
  return h("div", {},
    h("div", { class: "panel" },
      h("h2", {}, "Wohin soll der Tresor?"),
      h("p", { class: "muted" }, "Wähle den USB-Stick (bzw. einen leeren Ordner darauf). Dort entstehen Startprogramm, Intro, Rätselbilder und der verschlüsselte Tresor."),
      h("div", { class: "row" },
        h("button", { onclick: async () => {
          const p = await invoke("pick_folder");
          if (!p) return;
          C.target = p; C.cleared = null;
          try { C.targetInfo = await invoke("inspect_target", { path: p }); C.error = null; }
          catch (e) { C.targetInfo = null; C.error = errText(e); }
          renderCreator();
        } }, "Stick / Ordner wählen"),
        C.target ? h("code", {}, C.target) : h("span", { class: "muted" }, "noch nichts gewählt")),
      C.error ? msg("err", C.error) : null,
      C.cleared != null && info && !info.has_vault ? msg("ok", `Stick geleert (${C.cleared} Dateien gelöscht).`) : null,
      info && info.has_vault ? h("div", {}, msg("err", "Hier liegt bereits ein Tresor. Wähle einen anderen Stick oder leere diesen Stick."),
        h("button", { class: "danger", onclick: () => clearTarget(info) }, `Stick „${info.name}“ leeren …`)) : null,
      info && !info.has_vault && info.entries > 0 ? h("div", {}, msg("warn", `Der Ordner ist nicht leer (${info.entries} Einträge). Vorhandene Dateien bleiben sonst unverschlüsselt liegen.`),
        h("button", { class: "danger", onclick: () => clearTarget(info) }, `Stick „${info.name}“ leeren …`)) : null,
      navButtons(C.target && info && !info.has_vault)),
    h("div", { class: "panel" },
      h("h3", {}, "Stick schon erstellt?"),
      h("p", { class: "muted small" }, "Einen vorhandenen Rätsel-Stick hier öffnen (z. B. zum Testen)."),
      h("button", { onclick: async () => {
        const p = await invoke("pick_folder");
        if (!p) return;
        try { await invoke("open_stick", { path: p }); startStick(); }
        catch (e) { C.error = errText(e); renderCreator(); }
      } }, "Vorhandenen Stick öffnen")));
}

// --- Schritt 2: Intro ---
// Anzeigename einer gewählten Datei (Desktop: Pfad, Browser: „Name  #n“).
function fileLabel(p) { return String(p).split("  #")[0].split(/[\\/]/).pop(); }

function introValid() { return C.title.trim().length > 0 && C.password === C.password2; }

function passwordBubbles() {
  return C.password.trim()
    ? bubbles([["+", "Video, Bilder, Fragen und Hinweise sieht nur, wer das Passwort kennt."],
        ["+", "Das Passwort ist zusätzlich zum Rätsel nötig: Wer alle Antworten kennt, kommt ohne Passwort trotzdem nicht hinein."],
        ["-", "Passwort vergessen = Rätsel unlösbar. Dann hilft nur noch der Notfall-Code."]])
    : bubbles([["-", "Ohne Passwort kann jeder, der den Stick findet, die Fragen, den Titel und den Aufbau (z. B. „zu zweit“) lesen – ganz ohne das Rätsel zu lösen. Genau das ließ sich im Sicherheitstest nachweisen."],
        ["-", "Video und Bilder sind zwar verschlüsselt (im Explorer nicht zu öffnen), aber jeder, der den Stick startet und nur Enter drückt, sieht sie."],
        ["+", "Die Passwortabfrage erscheint trotzdem – Fremde wissen nicht, dass es leer ist."]]);
}

function viewIntro() {
  const pw2 = h("input", { type: "password", value: C.password2, autocomplete: "new-password", placeholder: "Passwort wiederholen",
    oninput: (e) => { C.password2 = e.target.value; mismatch.hidden = C.password === C.password2; setNext(introValid()); } });
  const mismatch = h("div", { class: "small", style: "color:var(--bad)", hidden: C.password === C.password2 }, "Die beiden Passwörter sind verschieden.");
  const pwBubbles = h("div", {}, passwordBubbles());
  const pw1 = h("input", { type: "password", value: C.password, autocomplete: "new-password", placeholder: "leer lassen = ohne Passwort",
    oninput: (e) => { C.password = e.target.value; mismatch.hidden = C.password === C.password2; pwBubbles.replaceChildren(passwordBubbles()); setNext(introValid()); } });
  return h("div", { class: "panel" },
    h("h2", {}, "Startbildschirm"),
    h("p", { class: "muted" }, "Beim Start fragt der Stick zuerst nach dem Passwort. Danach kommen Intro-Text und Video, dann das Rätsel. Ohne Passwort sichtbar ist nur der Titel; Text, Video, Bilder und Fragen liegen verschlüsselt auf dem Stick."),
    h("label", {}, "Start-Passwort (optional, wird immer abgefragt)"),
    h("div", { class: "row" }, h("div", { class: "grow" }, pw1), h("div", { class: "grow" }, pw2)), mismatch, pwBubbles,
    h("label", {}, "Titel"),
    h("input", { type: "text", value: C.title, placeholder: "z. B. Für Lisa", oninput: (e) => { C.title = e.target.value; setNext(introValid()); } }),
    h("label", {}, "Text"),
    h("textarea", { oninput: (e) => C.introText = e.target.value, placeholder: "Begrüßung, Anleitung oder ein erster Hinweis …" }, C.introText),
    h("label", {}, "Videos (optional, am besten MP4 mit H.264) – werden in dieser Reihenfolge abgespielt"),
    C.videos.length ? h("ol", { class: "videolist" }, C.videos.map((v, i) => {
      const mv = (d) => { const j = i + d; if (j < 0 || j >= C.videos.length) return; [C.videos[i], C.videos[j]] = [C.videos[j], C.videos[i]]; renderCreator(); };
      return h("li", {}, h("div", { class: "row" },
        h("code", { class: "grow" }, fileLabel(v)),
        h("button", { onclick: () => mv(-1), disabled: i === 0, title: "früher abspielen" }, "↑"),
        h("button", { onclick: () => mv(1), disabled: i === C.videos.length - 1, title: "später abspielen" }, "↓"),
        h("button", { class: "x", title: "entfernen", onclick: () => { C.videos.splice(i, 1); renderCreator(); } }, "×")));
    })) : h("p", { class: "muted small" }, "kein Video"),
    h("div", { class: "row" },
      h("button", { onclick: async () => {
        const ps = await invoke("pick_files", { kind: "video", multiple: true });
        for (const p of ps) if (!C.videos.includes(p)) C.videos.push(p);
        renderCreator();
      } }, C.videos.length ? "+ weiteres Video" : "Video wählen")),
    navButtons(introValid()));
}

// --- Schritt 3: Stationen ---
async function stationEditor(st, idx) {
  const rerender = () => renderCreator();
  const remove = h("button", { class: "danger", onclick: () => { C.stations.splice(idx, 1); rerender(); } }, "Station löschen");
  const move = (d) => { const j = idx + d; if (j < 0 || j >= C.stations.length) return; [C.stations[idx], C.stations[j]] = [C.stations[j], C.stations[idx]]; rerender(); };
  const lvl = levelEnds().length ? ` · Ebene ${levelOf(idx) + 1}` : "";
  const head = (title) => h("div", { class: "head" }, h("h3", {}, `Station ${idx + 1}: ${title}`, h("span", { class: "muted small" }, lvl)),
    h("div", { class: "row" },
      h("label", { class: "check small", style: "margin:0" }, h("input", { type: "checkbox", checked: !!st.optional, onchange: (e) => { st.optional = e.target.checked; rerender(); } }), "Kann-Station (darf falsch sein)"),
      C.two.on ? h("select", { class: "person", style: "width:auto", onchange: (e) => { st.person = Number(e.target.value); rerender(); } },
        [1, 2].map((p) => h("option", { value: p, selected: personOf(st, idx) === p }, `Person ${p} löst`))) : null,
      h("button", { onclick: () => move(-1), title: "nach oben" }, "↑"), h("button", { onclick: () => move(1), title: "nach unten" }, "↓"), remove));
  const hint = [h("label", {}, "Hinweis (optional, wird angezeigt)"),
    h("input", { type: "text", value: st.hint, oninput: (e) => st.hint = e.target.value })];
  if (st.type === "match") return matchEditor(st, idx, head, hint, rerender);
  if (st.type === "melody" || st.type === "rhythm") return soundEditor(st, idx, head, hint, rerender);


  if (st.type === "image_sequence") {
    const srcs = await Promise.all(st.images.map(preview));
    const n = st.images.length;
    return h("div", { class: "panel station" }, head("Bilder anklicken"),
      promptField(st, "z. B. Welche Bilder gehören zu uns?"),
      h("p", { class: "muted small" }, `Wie viele Bilder, bestimmst du: ${MIN_IMAGES} bis ${MAX_IMAGES}. Klicke dann die richtigen an (beliebig viele).` + (st.ordered ? " Die Reihenfolge zählt." : "")),
      h("div", { class: "row" },
        h("button", { disabled: n >= MAX_IMAGES, onclick: async () => {
          const ps = await invoke("pick_files", { kind: "image", multiple: true });
          let skipped = 0;
          for (const p of ps) {
            if (st.images.includes(p)) continue;
            if (st.images.length >= MAX_IMAGES) { skipped++; continue; }
            st.images.push(p);
          }
          st.skipped = skipped;
          rerender();
        } }, n >= MAX_IMAGES ? "Maximum erreicht" : "Bilder hinzufügen"),
        h("label", { class: "check" }, h("input", { type: "checkbox", checked: st.ordered, onchange: (e) => { st.ordered = e.target.checked; rerender(); } }), "Reihenfolge zählt"),
        h("span", { class: "muted small" }, `${n} von max. ${MAX_IMAGES} Bildern, ${st.solution.length} richtig gewählt`)),
      st.skipped ? msg("warn", `${st.skipped} Bild(er) nicht übernommen: höchstens ${MAX_IMAGES} Bilder pro Station.`) : null,
      n > 0 && n < MIN_IMAGES ? msg("warn", `Mindestens ${MIN_IMAGES} Bilder nötig.`) : null,
      h("div", { style: "margin-top:10px" }, imagePicker({
        images: srcs, selection: st.solution, ordered: st.ordered,
        onToggle: (i) => { const p = st.solution.indexOf(i); p >= 0 ? st.solution.splice(p, 1) : st.solution.push(i); rerender(); },
        onRemove: (i) => { st.images.splice(i, 1); st.solution = st.solution.filter((x) => x !== i).map((x) => x > i ? x - 1 : x); rerender(); },
      })),
      bubbles([
        n < 6 ? ["-", `Nur ${n} Bilder: sehr leicht zu erraten.`] : n < 12 ? ["-", `${n} Bilder: eher leicht zu erraten.`] : ["+", `${n} Bilder zur Auswahl.`],
        n < 16 ? ["+", "Mehr Bilder (16 bis 25) erhöhen die Sicherheit deutlich."] : null,
        st.ordered ? ["+", "Reihenfolge zählt: viel mehr Möglichkeiten."] : ["-", "Ohne Reihenfolge gibt es weniger Möglichkeiten."],
        st.solution.length < 3 ? ["-", "Mindestens 3 richtige Bilder empfohlen."] : ["+", `${st.solution.length} richtige Bilder.`],
      ]),
      await stationMeter(st),
      hint);
  }

  if (st.type === "image_point") {
    const [cols, rows] = GRIDS[st.grid];
    const src = st.image ? await preview(st.image) : null;
    return h("div", { class: "panel station" }, head("Stelle im Bild"),
      promptField(st, "z. B. Wo lag der Schlüssel?"),
      h("p", { class: "muted small" }, "Wähle ein Bild und klicke die richtige Stelle an. Getroffen wird ein Feld des Rasters; knapp daneben wird toleriert."),
      h("div", { class: "row" },
        h("button", { onclick: async () => { const [p] = await invoke("pick_files", { kind: "image", multiple: false }); if (p) { st.image = p; st.point = null; rerender(); } } }, st.image ? "Anderes Bild" : "Bild wählen"),
        h("label", {}, "Raster"),
        h("select", { style: "width:auto", onchange: (e) => { st.grid = e.target.value; rerender(); } },
          Object.keys(GRIDS).map((g) => h("option", { value: g, selected: g === st.grid }, `${g} (${GRIDS[g][0]}×${GRIDS[g][1]})`)))),
      src ? h("div", { style: "margin-top:10px" }, pointPicker({ src, cols, rows, point: st.point, showGrid: true, onPick: (p) => { st.point = p; rerender(); } })) : null,
      st.image && !st.point ? msg("warn", "Noch keine Stelle gewählt.") : null,
      bubbles([st.grid === "fein" ? ["+", "Feines Raster: schwerer zu treffen und zu raten."] : st.grid === "grob" ? ["-", "Grobes Raster: leicht zu raten."] : ["+", "Mittleres Raster: guter Kompromiss."],
        ["-", "Eine Stelle im Bild allein ist eher schwach. Gut als Ergänzung."]]),
      hint);
  }

  if (st.type === "choice") {
    const rowsCount = st.options.length, f = choiceFilled(st), n = f.options.length, k = f.solution.length;
    const next = () => setNext(C.stations.length > 0 && C.stations.every(stationValid));
    const toggle = (i) => { const p = st.solution.indexOf(i); p >= 0 ? st.solution.splice(p, 1) : st.solution.push(i); rerender(); };
    const rows = st.options.map((o, i) => h("div", { class: "row choice-edit" },
      h("label", { class: "check", title: "richtige Antwort" }, h("input", { type: "checkbox", checked: st.solution.includes(i), onchange: () => toggle(i) }), "richtig"),
      h("input", { type: "text", value: o, placeholder: `Antwort ${i + 1}`, oninput: (e) => { st.options[i] = e.target.value; next(); },
        // Zähler und Hinweise erst beim Verlassen des Felds neu zeichnen (sonst springt der Cursor).
        onchange: () => setTimeout(() => { if (!document.activeElement.closest(".choice-edit")) rerender(); }, 150) }),
      h("button", { title: "entfernen", disabled: rowsCount <= 2, onclick: () => { st.options.splice(i, 1); st.solution = st.solution.filter((x) => x !== i).map((x) => x > i ? x - 1 : x); rerender(); } }, "×")));
    const combos = Math.max(0, st.hidden ? 2 ** n - 2 : binom(n, k));
    return h("div", { class: "panel station" }, head("Auswahlfrage"),
      h("p", { class: "muted small" }, `Gib ${MIN_CHOICES} bis ${MAX_CHOICES} Antworten vor und hake die richtigen an. Leere Felder zählen nicht. Beim Rätsel muss man genau die richtigen anklicken; die Reihenfolge der Antworten wird gemischt.`),
      h("label", {}, "Frage"),
      h("input", { type: "text", value: st.text, placeholder: "z. B. Was lag auf dem Tisch?", oninput: (e) => { st.text = e.target.value; next(); } }),
      h("div", { style: "margin-top:10px" }, rows),
      h("div", { class: "row", style: "margin-top:8px" },
        h("button", { disabled: rowsCount >= MAX_CHOICES, onclick: () => { st.options.push(""); rerender(); } }, "+ Antwort"),
        h("label", { class: "check" }, h("input", { type: "checkbox", checked: st.hidden, onchange: (e) => { st.hidden = e.target.checked; rerender(); } }), "Nicht verraten, wie viele richtig sind"),
        h("span", { class: "muted small" }, `${n} ausgefüllt, ${k} richtig · ${combos.toLocaleString("de-DE")} Möglichkeiten`)),
      n < MIN_CHOICES ? msg("warn", `Fülle mindestens ${MIN_CHOICES} Antworten aus.`) : k === 0 ? msg("warn", "Hake mindestens eine richtige Antwort an.") : k >= n ? msg("warn", "Mindestens eine Antwort muss falsch sein.") : null,
      bubbles([
        combos <= 10 ? ["-", `Nur ${combos} Möglichkeiten: Das errät man durch Probieren sehr schnell.`] : combos < 100 ? ["-", `${combos} Möglichkeiten: eher leicht zu raten.`] : ["+", `${combos.toLocaleString("de-DE")} Möglichkeiten.`],
        n < 8 ? ["+", "Empfehlung: 8 bis 12 Antworten, davon 2 bis 4 richtig."] : null,
        k < 2 && !st.hidden ? ["+", "Mehrere richtige Antworten machen die Station deutlich stärker."] : null,
        st.hidden ? ["+", "Anzahl verborgen: Jede Kombination ist möglich."] : ["-", "Die Anzahl richtiger Antworten wird angezeigt. „Nicht verraten“ ist sicherer."],
      ]),
      await stationMeter(st),
      hint);
  }

  if (st.type === "places") {
    st.view = st.view || { ...MAP_DEFAULT };
    const n = st.places.length;
    st.need = Math.min(Math.max(1, st.need || 1), Math.max(1, n));
    if (st.sel == null || st.sel >= n) st.sel = Math.max(0, st.places.findIndex((p) => !p.set));
    const online = st.mode === "online";
    const name = st.text.trim() ? `„${st.text.trim()}“` : "";
    const setPlace = (pos) => {
      const p = st.places[st.sel]; if (!p) return;
      Object.assign(p, online ? { a: pos.lat, b: pos.lon } : { a: pos.x, b: pos.y }, { set: true });
      const next = st.places.findIndex((q) => !q.set);
      if (next >= 0) st.sel = next;
      rerender();
    };
    const modeSwitch = h("div", { class: "row", style: "margin-bottom:10px" },
      h("label", { class: "check" }, h("input", { type: "radio", name: `gm${idx}`, checked: !online, onchange: () => { st.mode = "image"; st.places.forEach((p) => p.set = false); rerender(); } }), "Eigenes Kartenbild (offline)"),
      h("label", { class: "check" }, h("input", { type: "radio", name: `gm${idx}`, checked: online, onchange: () => { st.mode = "online"; st.places.forEach((p) => p.set = false); rerender(); } }), "Online-Karte (OpenStreetMap, braucht Internet)"));
    const radii = online ? GEO_RADII.map((m) => [m, fmtMeters(m)]) : IMG_RADII.map((v) => [v / 100, `${String(v).replace(".", ",")} %`]);
    const rows = st.places.map((p, i) => h("div", { class: "place-row" + (i === st.sel ? " active" : "") },
      h("span", { class: "place-num", style: `background:${placeColor(i)}` }, String(i + 1)),
      h("input", { type: "text", value: p.label, placeholder: `Name von Ort ${i + 1} (optional, z. B. Eisdiele)`, oninput: (e) => p.label = e.target.value }),
      h("select", { style: "width:auto", title: "Radius", onchange: (e) => { p.radius = +e.target.value; rerender(); } },
        radii.map(([v, t]) => h("option", { value: v, selected: v === p.radius }, t))),
      h("span", { class: "place-state " + (p.set ? "ok-text" : "warn-text") }, p.set ? "✓ festgelegt" : "noch offen"),
      h("button", { disabled: i === st.sel, onclick: () => { st.sel = i; rerender(); } }, p.set ? "Neu setzen" : "Jetzt setzen"),
      h("button", { title: "Ort entfernen", disabled: n <= 1, onclick: () => { st.places.splice(i, 1); st.sel = 0; rerender(); } }, "×")));
    let mapEl;
    if (online) {
      mapEl = geoMap({ view: st.view, marks: st.places.filter((p) => p.set).map((p) => ({ lat: p.a, lon: p.b, radius: p.radius, n: st.places.indexOf(p) + 1, active: st.places.indexOf(p) === st.sel })),
        onPick: setPlace, onCenter: setPlace, centerLabel: `Ort ${st.sel + 1} hier festlegen` });
    } else if (st.image) {
      const src = await preview(st.image);
      mapEl = imageMarks({ src, marks: st.places.filter((p) => p.set).map((p) => ({ x: p.a, y: p.b, r: p.radius, n: st.places.indexOf(p) + 1, active: st.places.indexOf(p) === st.sel })), onPick: setPlace });
      const img = mapEl.querySelector("img");
      const setAspect = () => { if (img.naturalWidth) st.aspect = img.naturalHeight / img.naturalWidth; };
      img.addEventListener("load", setAspect); setAspect();
    }
    const done = st.places.filter((p) => p.set).length;
    return h("div", { class: "panel station" }, head(`Ortsrätsel ${name}`), modeSwitch,
      h("p", { class: "muted small" }, online
        ? "Wähle links einen Ort aus, suche oder verschiebe die Karte und klicke die Stelle an (oder Fadenkreuz in die Mitte und „Ort hier festlegen“). Ein Klick im Kreis zählt immer, bis etwa doppelt so weit manchmal."
        : "Lade einen Karten-Screenshot hoch (z. B. aus Google Maps). Wähle einen Ort aus der Liste und klicke ihn im Bild an. Das Bild liegt verschlüsselt auf dem Stick, beim Lösen braucht man kein Internet."),
      h("label", {}, "Name des Ortsrätsels (wird beim Lösen als Überschrift gezeigt)"),
      h("input", { type: "text", value: st.text, placeholder: "z. B. Unsere Lieblingsorte in Rostock", oninput: (e) => { st.text = e.target.value; const t = e.target.closest(".station").querySelector("h3"); if (t) t.firstChild.textContent = `Station ${idx + 1}: Ortsrätsel${st.text.trim() ? " „" + st.text.trim() + "“" : ""}`; } }),
      !online ? h("div", { class: "row", style: "margin:10px 0" },
        h("button", { onclick: async () => { const [p] = await invoke("pick_files", { kind: "image", multiple: false }); if (p) { st.image = p; st.aspect = null; st.places.forEach((q) => q.set = false); st.sel = 0; rerender(); } } }, st.image ? "Anderes Kartenbild" : "Kartenbild wählen")) : null,
      h("h3", { style: "margin-top:12px" }, `Orte (${done} von ${n} festgelegt)`),
      rows,
      h("div", { class: "row", style: "margin-top:6px" },
        h("button", { disabled: n >= MAX_PLACES, onclick: () => { st.places.push({ a: 0, b: 0, radius: online ? 200 : 0.02, label: "", set: false }); st.sel = st.places.length - 1; rerender(); } }, n >= MAX_PLACES ? "Maximum: 8 Orte" : "+ Ort hinzufügen"),
        h("label", {}, "Davon müssen getroffen werden:"),
        h("select", { style: "width:auto", onchange: (e) => { st.need = +e.target.value; rerender(); } },
          Array.from({ length: n }, (_, i) => i + 1).map((k) => h("option", { value: k, selected: k === st.need }, `${k} von ${n}`)))),
      online && st.places[st.sel] ? h("div", { class: "row", style: "margin:8px 0" },
        h("label", {}, "Karte beim Rätsel startet bei"),
        h("select", { style: "width:auto", onchange: (e) => { st.start = e.target.value; if (st.start === "here") st.startView = { ...st.view }; rerender(); } },
          [["europe", "Mitteleuropa"], ["world", "ganze Welt"], ["here", "diesem Ausschnitt"]].map(([v, t]) => h("option", { value: v, selected: v === st.start }, t)))) : null,
      mapEl ? h("div", { style: "margin-top:10px" }, mapEl) : null,
      !online && !st.image ? msg("warn", "Noch kein Kartenbild gewählt.") : done < n ? msg("warn", `Ort ${st.places.findIndex((p) => !p.set) + 1} ist noch nicht festgelegt.`) : null,
      bubbles([
        st.need < n ? ["-", `${st.need} von ${n}: Fehlertoleranter, aber es zählen nur die ${st.need} am leichtesten zu ratenden Orte.`] : n > 1 ? ["+", `Alle ${n} Orte müssen stimmen: am sichersten.`] : null,
        n > 1 ? ["+", "Beim Lösen ist egal, welche Markierung zu welchem Ort gehört. Die Namen erscheinen nur als Liste."] : null,
        online ? ["-", "Braucht beim Erstellen und beim Lösen Internet. Der Kartendienst sieht, welche Gegend man anschaut, aber nicht die Klicks."] : ["+", "Funktioniert ohne Internet; niemand sieht, welche Gegend gezeigt wird."],
        ["-", "Orte, die man im Internet über dich findet (Wohnort, Arbeit, Urlaubsfotos), sind leicht zu raten."],
        online && st.start === "here" ? ["-", "Der Start-Ausschnitt verrät die Gegend."] : null,
      ]),
      await stationMeter(st),
      hint);
  }

  // Frage
  const box = h("div", { class: "panel station" }, head("Frage"));
  const infos = await Promise.all(st.answers.map((a) => invoke("lookup_concept", { concept: a.concept })));
  if (st.caseSensitive) st.mode = "exact"; // Synonyme und Groß/klein schließen sich aus
  for (const [i, a] of st.answers.entries()) {
    const inf = infos[i];
    a.words = inf.words.length;
    // Eigene Synonyme (weitere Antworten) zählen standardmäßig nur als das Wort selbst,
    // sonst würde z. B. „Trabbi“ still die ganze Thesaurus-Gruppe („Pappe“, „Gehhilfe“ …) mitbringen.
    if (st.caseSensitive) a.key = inf.case_key;
    else if (st.mode === "synonyms" && inf.words.length === 1 && inf.synsets.length && !a.own) {
      if (!inf.synsets.some((x) => x.key === a.key)) a.key = inf.synsets[0].key;
    } else a.key = inf.exact_key;
    // Eigene Synonyme je Schlüsselwort: alle Kombinationen werden zusätzliche richtige Antworten.
    a.extraKeys = []; a.altWords = a.words; a.altCount = 0;
    const altsOn = st.mode === "synonyms" || st.caseSensitive || st.ownOnly;
    const lists = inf.words.map((w, j) => [w, ...(altsOn ? splitAlts(a.alts && a.alts[j]) : [])]);
    if (lists.some((l) => l.length > 1)) {
      let combos = [[]];
      for (const l of lists) { combos = combos.flatMap((c) => l.map((x) => [...c, x])); if (combos.length > MAX_ALT_COMBOS) break; }
      a.altTooMany = combos.length > MAX_ALT_COMBOS;
      combos = combos.slice(0, MAX_ALT_COMBOS).slice(1); // erste = Originalantwort
      const cinfs = await Promise.all(combos.map((c) => invoke("lookup_concept", { concept: c.join(" ") })));
      for (const ci of cinfs) {
        const k = st.caseSensitive ? ci.case_key : ci.exact_key;
        if (k && k !== a.key && !a.extraKeys.includes(k)) a.extraKeys.push(k);
        a.altWords = Math.max(a.altWords, ci.words.length);
      }
      a.altCount = a.extraKeys.length;
    }
  }
  st.words = Math.max(0, ...st.answers.map((a) => Math.max(a.words, a.altWords || 0)));
  const keys = () => st.answers.map((a) => a.key).filter(Boolean);

  const addInput = h("input", { type: "text", "data-add": idx, placeholder: st.answers.length ? "weitere Antwort oder eigenes Synonym, z. B. Rügen" : "z. B. Ostsee" });
  const addAnswer = () => {
    const v = addInput.value.trim();
    if (!v || st.answers.some((a) => a.concept.toLowerCase() === v.toLowerCase())) return;
    st.answers.push({ concept: v, key: null, words: 0, own: st.answers.length > 0 });
    C.focusAdd = idx;
    rerender();
  };
  addInput.addEventListener("keydown", (e) => { if (e.key === "Enter") addAnswer(); });

  const answerRows = st.answers.map((a, i) => {
    const inf = infos[i];
    const nw = inf.words.length;
    const bad = nw === 0 ? "kein Schlüsselwort erkannt" : nw > MAX_WORDS ? `mehr als ${MAX_WORDS} Schlüsselwörter` : null;
    // Je mehr Schlüsselwörter, desto unsicherer, dass die Antwort später genau so getroffen wird.
    const risk = nw >= 6 ? ["risk3", `▼▼ ${nw} Wörter: riskant – alle müssen später in der Antwort stehen`]
      : nw >= 4 ? ["risk2", `▼ ${nw} Wörter: schwerer zu treffen`] : null;
    return h("div", { class: "answer" },
      h("div", { class: "row" },
        h("span", { class: "chip" + (bad ? " bad" : risk ? " " + risk[0] : " ok") }, a.concept),
        bad ? h("span", { class: "small", style: "color:var(--bad)" }, bad) : h("span", { class: "muted small" }, "erkannt: " + inf.words.join(" + ")),
        !bad && risk ? h("span", { class: "small " + risk[0] + "-text" }, risk[1]) : null,
        st.mode === "synonyms" && inf.words.length === 1 && inf.synsets.length > 0
          ? h("select", { style: "width:auto;max-width:420px", onchange: (e) => {
                if (e.target.value === "") a.own = true; else { a.own = false; a.key = e.target.value; }
                rerender();
              } },
              h("option", { value: "", selected: !!a.own }, "nur dieses Wort (ohne Thesaurus)"),
              inf.synsets.map((sy) => h("option", { value: sy.key, selected: !a.own && sy.key === a.key }, "Synonyme: " + sy.members.slice(0, 6).join(", "))))
          : st.mode === "synonyms" && inf.words.length >= 1 ? h("span", { class: "muted small" }, "(nicht im Thesaurus: zählt nur dieses Wort)") : null,
        h("span", { class: "grow" }),
        !bad && (st.mode === "synonyms" || st.caseSensitive || st.ownOnly) ? h("button", { class: "link small", onclick: () => { a.showAlts = !a.showAlts; rerender(); } },
          a.altCount ? `Eigene Synonyme (${a.altCount}) ${a.showAlts ? "▴" : "▾"}` : `Eigene Synonyme ${a.showAlts ? "▴" : "▾"}`) : null,
        h("button", { class: "x", title: "entfernen", onclick: () => { st.answers.splice(i, 1); rerender(); } }, "×")),
      a.showAlts && !bad && (st.mode === "synonyms" || st.caseSensitive || st.ownOnly) ? h("div", { class: "alts" },
        h("p", { class: "muted small" }, "Für jedes Schlüsselwort andere Wörter, die auch gelten sollen (mit Komma trennen). Jede Kombination wird eine weitere richtige Antwort."),
        inf.words.map((w, j) => h("div", { class: "row" },
          h("span", { class: "chip", style: "min-width:110px;text-align:center" }, w), h("span", {}, "="),
          h("div", { class: "grow" }, h("input", { type: "text", value: (a.alts && a.alts[j]) || "", placeholder: "z. B. Turm, Leuchtfeuer",
            onchange: (e) => { a.alts = a.alts || {}; a.alts[j] = e.target.value; rerender(); } })))),
        a.altTooMany ? msg("warn", `Zu viele Kombinationen: nur die ersten ${MAX_ALT_COMBOS} werden verwendet.`) : null) : null);
  });

  // Antwort testen: Text bleibt beim Neuzeichnen erhalten, Ergebnis zeigt, welche Antwort passt.
  const testOut = h("div", { class: "chips" });
  const test = h("input", { type: "text", value: st.testText || "", placeholder: "Testsatz, z. B. „Ich glaube, an der Ostsee“" });
  let testSeq = 0;
  const runTest = async () => {
    const text = test.value, seq = ++testSeq;
    st.testText = text;
    const valid = st.answers.filter((a) => a.key);
    if (!valid.length || !text.trim()) { testOut.replaceChildren(text.trim() ? h("span", { class: "chip bad" }, "Erst eine richtige Antwort eintragen") : ""); return; }
    const words = Math.max(1, st.words);
    const [hits, ws] = await Promise.all([
      Promise.all(valid.map((a) => invoke("test_answer", { mode: st.mode, words, keys: [a.key, ...(a.extraKeys || [])], text, caseSensitive: !!st.caseSensitive }))),
      invoke("analyze_answer", { text })]);
    if (seq !== testSeq) return; // veraltete Antwort, inzwischen weitergetippt
    const matched = valid.filter((_, i) => hits[i]).map((a) => a.concept);
    testOut.replaceChildren(...[
      h("span", { class: "chip " + (matched.length ? "ok" : "bad") }, matched.length ? "würde akzeptiert" : "würde NICHT akzeptiert"),
      matched.length ? h("span", { class: "muted small" }, "passt zu: " + matched.join(", ")) : null,
      ...ws.map((w) => h("span", { class: "chip" }, w))].filter(Boolean));
  };
  test.addEventListener("input", runTest);
  if (st.testText) runTest();

  const multi = st.answers.length > 1 || st.answers.some((a) => a.altCount > 0);
  box.append(
    h("label", {}, "Frage"),
    h("input", { type: "text", value: st.text, placeholder: "z. B. Wo waren wir im Sommer 2019?", oninput: (e) => { st.text = e.target.value; setNext(C.stations.length > 0 && C.stations.every(stationValid)); } }),
    h("label", {}, `Richtige Antworten (je 1–${MAX_WORDS} Schlüsselwörter; weitere Antworten = eigene Synonyme)`),
    ...answerRows,
    h("div", { class: "row", style: "margin-top:6px" }, h("div", { class: "grow" }, addInput), h("button", { onclick: addAnswer }, "Hinzufügen")),
    h("label", {}, "Wie streng?"),
    h("label", { class: "check" }, h("input", { type: "radio", name: "m" + idx, checked: st.mode === "exact" && !st.caseSensitive && !st.ownOnly, onchange: () => { st.mode = "exact"; st.caseSensitive = false; st.ownOnly = false; rerender(); } }), "Nur dieses Wort („Hunde“ = „Hund“, Groß/klein egal), keine Synonyme"),
    h("label", { class: "check" }, h("input", { type: "radio", name: "m" + idx, checked: st.mode === "exact" && !st.caseSensitive && !!st.ownOnly, onchange: () => { st.mode = "exact"; st.caseSensitive = false; st.ownOnly = true; st.answers.forEach((a) => a.showAlts = true); rerender(); } }), "Nur meine eigenen Synonyme (ohne Thesaurus): bei jeder Antwort unter „Eigene Synonyme ▾“ eintragen"),
    h("label", { class: "check" }, h("input", { type: "radio", name: "m" + idx, checked: st.mode === "synonyms" && !st.caseSensitive, onchange: () => { st.mode = "synonyms"; st.caseSensitive = false; st.ownOnly = false; rerender(); } }), "Thesaurus-Synonyme + eigene Synonyme („Auto“ = „Wagen“, „Pkw“ …)"),
    h("label", { class: "check" }, h("input", { type: "radio", name: "m" + idx, checked: !!st.caseSensitive, onchange: () => { st.mode = "exact"; st.caseSensitive = true; st.ownOnly = false; rerender(); } }), "Genau wie geschrieben: Groß-/Kleinschreibung und Wortform zählen („Hund“ ≠ „hund“ ≠ „Hunde“), eigene Synonyme möglich"),
    bubbles([
      multi ? ["-", "Mehrere Antworten: Diese Frage kann für sich allein geknackt werden und zählt kaum zur Sicherheit."] : ["+", "Genau eine Antwort: Die Frage zählt voll."],
      st.mode === "synonyms" ? ["-", "Synonyme machen das Raten etwas leichter."] : null,
      st.caseSensitive ? ["+", "Groß-/Kleinschreibung zählt: etwas schwerer zu raten (ca. 1 Bit je Wort)."] : null,
      st.caseSensitive ? ["-", "Aber auch für dich riskanter: Ein Tippfehler bei Groß/klein und die Antwort gilt als falsch."] : null,
      st.answers.some((a) => a.altCount > 0) ? ["-", "Eigene Synonyme sind weitere richtige Antworten: Die Frage wird dadurch einzeln knackbar. Lieber eine zweite Frage stellen."] : null,
      st.words >= 2 && !multi ? ["+", "Mehrere Schlüsselwörter in einer Antwort machen das Raten schwerer."] : null,
      st.words >= 4 ? ["-", `Bis zu ${st.words} Schlüsselwörter: Alle müssen später in der Antwort vorkommen. Mit jedem weiteren Wort wird es unsicherer, dass du (oder der Empfänger) die Antwort genau trifft. Das Entsperren dauert außerdem länger.`] : null,
      st.words >= 4 ? ["-", "Ab dem 4. Wort steigt die Sicherheit nur noch wenig, weil die Wörter einer Antwort zusammenhängen."] : null,
      ["+", "Am besten: Antworten, die nur wenige kennen und die nirgends im Internet stehen."],
    ]),
    await stationMeter(st),
    h("label", {}, "Antwort testen"), test, testOut,
    ...hint);
  return box;
}

// Kleine Stärkeanzeige je Station (gegen Fremde). Zeigt, wie sich Bildzahl und Schlüsselwörter auswirken.
async function stationMeter(st) {
  if (!stationValid(st)) return null;
  try {
    const s = await invoke("strength", { stations: [toReq(st)], levels: null });
    const bits = s.per_station[0] || 0;
    const pct = Math.min(100, bits / 40 * 100);
    const color = bits < 10 ? "var(--bad)" : bits < 20 ? "var(--warn)" : "var(--ok)";
    return h("div", { class: "station-meter" },
      h("span", { class: "small muted" }, "Diese Station allein:"),
      h("div", { class: "meter small-meter" }, h("div", { style: `width:${pct}%;background:${color}` })),
      h("span", { class: "small" }, `~${bits.toFixed(0)} Bit`));
  } catch { return null; }
}

function bubbles(items) {
  return h("div", { class: "bubbles" }, items.filter(Boolean).map(([sign, text]) =>
    h("span", { class: "bubble " + (sign === "+" ? "plus" : "minus") }, (sign === "+" ? "▲ " : "▼ ") + text)));
}

// Kann-Stationen: Indizes, wie viele stimmen müssen, wie viele falsch sein dürfen.
const MAX_OPTIONAL = 6;
function optionalInfo() {
  const list = C.stations.map((st, i) => (st.optional ? i : -1)).filter((i) => i >= 0);
  // Höchstens 2 dürfen falsch sein, damit das Öffnen kurz bleibt.
  const n = list.length, need = n < 2 ? n : Math.min(Math.max(1, n - 2, C.optNeed || n - 1), n - 1);
  return { list, n, need, miss: n - need };
}
const optionalReq = () => { const o = optionalInfo(); return o.n >= 2 ? { optional: o.list, miss: o.miss } : { optional: [], miss: 0 }; };
// Verlangt jede Ebene etwas Zusätzliches? (gleiche Regel wie beim Schreiben)
function optionalProblem() {
  const o = optionalInfo();
  if (o.n === 1) return "Nur eine Kann-Station: Markiere mindestens zwei oder nimm den Haken wieder weg.";
  if (o.n > MAX_OPTIONAL) return `Höchstens ${MAX_OPTIONAL} Kann-Stationen.`;
  const ends = levelEnds().length ? levelEnds() : [C.stations.length];
  let before = 0;
  for (const [k, end] of ends.entries()) {
    const m = o.list.filter((i) => i < end).length, needed = end - m + Math.max(0, m - o.miss);
    if (needed <= before) return `${ends.length > 1 ? `Ebene ${k + 1}` : "Das Rätsel"} verlangt durch die Kann-Stationen nichts Zusätzliches: Setze dort eine Pflicht-Station.`;
    before = needed;
  }
  return null;
}
function optionalPanel() {
  const o = optionalInfo();
  if (!o.n) return null;
  const problem = optionalProblem();
  return h("div", { class: "panel", style: "background:var(--panel2)" },
    h("h3", {}, "Kann-Stationen"),
    o.n >= 2 ? h("div", { class: "row" }, h("span", {}, "Davon müssen stimmen:"),
      h("select", { style: "width:auto", onchange: (e) => { C.optNeed = Number(e.target.value); renderCreator(); } },
        Array.from({ length: o.n - 1 }, (_, i) => i + 1).filter((k) => k >= o.n - 2).map((k) => h("option", { value: k, selected: k === o.need }, `${k} von ${o.n}`)))) : null,
    problem ? msg("warn", problem) : null,
    h("p", { class: "muted small" }, "Beim Lösen sehen alle Stationen gleich aus. Auch in den Stick-Daten steht nicht, welche Station eine Kann-Station ist. Höchstens zwei dürfen falsch sein."),
    o.n >= 2 ? bubbles([["+", "Du kommst auch hinein, wenn du dich bei einer Kann-Station vertust."],
      ["-", "Ein Angreifer muss weniger Stationen treffen: Es zählen nur die Pflicht-Stationen und die schwächsten Kann-Stationen."]]) : null);
}

// Zu zweit öffnen
const personOf = (st, i) => st.person || (i < Math.ceil(C.stations.length / 2) ? 1 : 2);
const twoReq = () => (C.two.on ? { owner: C.stations.map(personOf), sticks: C.two.sticks, key_target: C.two.sticks ? C.two.keyTarget : null } : null);
function twoProblem() {
  if (!C.two.on) return null;
  const o = optionalInfo(), ends = levelEnds(), first = ends.length ? ends[0] : C.stations.length;
  for (const p of [1, 2])
    if (!C.stations.some((st, i) => i < first && personOf(st, i) === p && !(o.n >= 2 && st.optional)))
      return `Zu zweit: Person ${p} braucht ${ends.length ? "in Ebene 1 " : ""}mindestens eine Station ohne Haken bei „Kann-Station“.`;
  if (C.two.sticks && !C.two.keyTarget) return "Zu zweit: Bitte den zweiten Stick auswählen.";
  if (C.two.sticks && C.two.keyTarget === C.target) return "Zu zweit: Der zweite Stick muss ein anderer sein als der erste.";
  return null;
}
function twoPanel() {
  const t = C.two, problem = twoProblem();
  return h("div", { class: "panel", id: "two-panel", style: "background:var(--panel2);margin-top:12px" },
    h("label", { class: "check", style: "margin:0" }, h("input", { type: "checkbox", checked: t.on, onchange: (e) => { t.on = e.target.checked; renderCreator(); } }), "Zu zweit öffnen (zwei Personen lösen je einen Teil)"),
    !t.on ? null : h("div", {},
      h("label", {}, "Ablauf"),
      h("select", { style: "width:auto", onchange: (e) => { t.sticks = e.target.value === "2"; renderCreator(); } },
        h("option", { value: "1", selected: !t.sticks }, "Ein Stick: beide lösen nacheinander"),
        h("option", { value: "2", selected: t.sticks }, "Zwei Sticks: ohne den zweiten geht nichts")),
      t.sticks ? h("div", { class: "row", style: "margin-top:8px" },
        h("button", { onclick: async () => { const p = await invoke("pick_folder"); if (p) { t.keyTarget = p; renderCreator(); } } }, "Zweiten Stick wählen"),
        t.keyTarget ? h("code", {}, t.keyTarget) : null) : null,
      h("p", { class: "muted small", style: "margin-top:8px" }, "Bei jeder Station stellst du oben ein, wer sie löst." + (t.sticks ? " Auf den zweiten Stick kommt nur eine kleine Schlüsseldatei." : "")),
      problem ? msg("warn", problem) : null,
      bubbles([["+", "Keine Person kommt allein hinein."], ["-", "Der Notfall-Code öffnet trotzdem allein. Fällt eine Person aus, bleibt nur er."]])));
}

// Fragetext über dem Rätsel (bei Bild-Stationen)
const promptField = (st, standard) => [h("label", {}, "Fragetext über dem Rätsel (leer = Standard)"),
  h("input", { type: "text", class: "prompt-field", value: st.text || "", placeholder: standard, oninput: (e) => st.text = e.target.value })];

// Auswahlfrage ohne leere Felder (die zählen nicht und werden nicht gespeichert).
function choiceFilled(st) {
  const keep = st.options.map((o, i) => i).filter((i) => st.options[i].trim());
  return { options: keep.map((i) => st.options[i].trim()), solution: st.solution.map((i) => keep.indexOf(i)).filter((i) => i >= 0) };
}

function stationValid(st) {
  if (st.type === "image_sequence") return st.images.length >= MIN_IMAGES && st.images.length <= MAX_IMAGES && st.solution.length >= 1;
  if (st.type === "image_point") return !!(st.image && st.point);
  if (st.type === "places") return st.places.length >= 1 && st.places.every((p) => p.set) && (st.mode === "online" || !!(st.image && st.aspect));
  if (st.type === "match") {
    const filled = (m) => !!m.image || !!(m.word || "").trim();
    if (st.left.length < 2 || !st.left.every(filled)) return false;
    if (st.mode === "map") return !!(st.map && st.aspect) && st.points.length === st.left.length && st.points.every((p) => p && p.set);
    return st.right.length >= 2 && st.right.every(filled) && st.solution.length === st.left.length && st.solution.every((x) => x >= 0 && x < st.right.length);
  }
  if (st.type === "melody") { const n = ((st.rec || {}).notes || []).length; return n >= MIN_MELODY && n <= MAX_NOTES; }
  if (st.type === "rhythm") { const t = (st.rec || {}).taps || []; return t.length >= MIN_NOTES && t.length <= MAX_NOTES && rhythmRatios(ioisOf(t)).length === t.length - 1; }
  if (st.type === "choice") {
    const c = choiceFilled(st);
    return !!st.text.trim() && c.options.length >= MIN_CHOICES && c.solution.length >= 1 && c.solution.length < c.options.length;
  }
  return st.text.trim() && st.answers.length > 0 && st.answers.every((a) => a.key && a.words >= 1 && Math.max(a.words, a.altWords || 0) <= MAX_WORDS);
}

async function viewStations() {
  if (!C.guideSeen) setTimeout(() => { if (!C.guideSeen && C.step === 2) showGuide(0); }, 300);
  const editors = [];
  for (let i = 0; i < C.stations.length; i++) {
    const st = C.stations[i];
    if (C.levelsOn && i > 0) editors.push(h("label", { class: "check level-mark" + (st.newLevel ? " on" : "") },
      h("input", { type: "checkbox", checked: st.newLevel, disabled: !st.newLevel && levelEnds().length >= MAX_LEVELS, onchange: (e) => { st.newLevel = e.target.checked; renderCreator(); } }),
      st.newLevel ? `Hier beginnt Ebene ${levelOf(i) + 1}` : "Hier eine neue Ebene beginnen"));
    editors.push(h("div", { id: `st-${i}`, class: "station-anchor" }, await stationEditor(st, i)));
  }
  const ends = levelEnds();
  const add = (st) => { C.stations.push(Object.assign({ hint: "" }, st)); renderCreator(); };
  const stationsOk = C.stations.length > 0 && C.stations.every(stationValid);
  const allValid = stationsOk && !optionalProblem() && !twoProblem();
  return h("div", {},
    h("div", { class: "panel" },
      h("h2", {}, "Stationen"),
      h("p", { class: "muted" }, "Jede Station ist ein Teil des Rätsels. Erst am Ende zeigt sich, ob alles stimmt; einzelne Stationen werden nie bestätigt. Empfehlung: 6 bis 8 Stationen, davon mindestens 2 mit Bildern."),
      h("p", {}, h("button", { class: "link", onclick: () => showGuide(0) }, "▶ So wird dein Rätsel sicher (kurze Erklärung, 1 Minute)")),
      h("div", { class: "row" },
        h("button", { onclick: () => add({ type: "question", text: "", answers: [], mode: "exact", words: 0 }) }, "+ Frage"),
        h("button", { onclick: () => add({ type: "image_sequence", images: [], solution: [], ordered: true }) }, "+ Bilder anklicken"),
        h("button", { onclick: () => add({ type: "image_point", image: null, point: null, grid: "mittel" }) }, "+ Stelle im Bild"),
        h("button", { onclick: () => add({ type: "choice", text: "", options: ["", "", ""], solution: [], hidden: true }) }, "+ Auswahlfrage"),
        h("button", { onclick: () => add({ type: "places", mode: "image", image: null, text: "", need: 1, places: [{ a: 0, b: 0, radius: 0.02, label: "", set: false }], sel: 0, start: "europe" }) }, "+ Ortsrätsel"),
        h("button", { onclick: () => add({ type: "match", mode: "items", text: "", left: [{ image: null, word: "" }, { image: null, word: "" }], right: [], solution: [], points: [], map: null, need: null }) }, "+ Zuordnen")),
      h("label", { class: "check", style: "margin-top:12px" },
        h("input", { type: "checkbox", checked: C.shuffle, onchange: (e) => { C.shuffle = e.target.checked; } }),
        "Bilder auf dem Stick bei jedem Start in neuer Reihenfolge zeigen (schützt vor Mitgucken: Wer zuschaut, kann sich keine Positionen merken)"),
      h("label", { class: "check", style: "margin-top:6px" },
        h("input", { type: "checkbox", checked: C.levelsOn, onchange: (e) => { C.levelsOn = e.target.checked; renderCreator(); } }),
        "Ebenen verwenden (je mehr Stationen gelöst, desto mehr Daten öffnen sich)"),
      C.levelsOn ? h("p", { class: "muted small" }, ends.length
        ? `${ends.length} von höchstens ${MAX_LEVELS} Ebenen. Beim Öffnen werden alle Stationen am Stück abgefragt; danach erscheint ohne Ebenen-Anzeige, was zu den richtigen Antworten passt. Wer nur die Stationen bis Ebene 1 richtig hat, sieht nur deren Dateien. Der Notfall-Code öffnet alles.`
        : "Setze zwischen den Stationen einen Haken bei „Hier eine neue Ebene beginnen“.") : null,
      C.levelsOn ? bubbles([["-", "Jede Ebene ist nur so stark wie ihre eigenen Stationen. Eine Ebene mit einer einzigen Frage ist schnell geknackt."],
        ["+", "Die wichtigsten Daten gehören in die oberste Ebene: Dort zählen alle Stationen zusammen."]]) : null,
      optionalPanel(),
      twoPanel(),
      stationJumpBar()),
    editors,
    !stationsOk && C.stations.length ? h("div", { class: "msg warn" }, "Noch unvollständig: ",
      C.stations.map((st, i) => stationValid(st) ? null : h("button", { class: "link small", onclick: () => jumpToStation(i) }, `Station ${i + 1} (${stationTitle(st)})`))) : null,
    navButtons(allValid));
}

function toReq(st) {
  if (st.type === "image_sequence")
    return { type: st.type, images: st.images, pick: st.solution.length, ordered: st.ordered, solution: st.solution, hint: st.hint, text: st.text || "" };
  if (st.type === "image_point") {
    const [cols, rows] = GRIDS[st.grid];
    return { type: st.type, image: st.image, cols, rows, x: st.point.x, y: st.point.y, hint: st.hint, text: st.text || "" };
  }
  if (st.type === "choice")
    return { type: st.type, text: st.text, ...choiceFilled(st), hidden: !!st.hidden, hint: st.hint };
  if (st.type === "places") {
    const online = st.mode === "online";
    const view = !online ? null : st.start === "world" ? { lat: 30, lon: 10, zoom: 2 } : st.start === "here" && st.startView ? st.startView : null;
    return { type: "places", text: st.text || "", image: online ? null : st.image, aspect: st.aspect || 1, need: st.need || 1,
      places: st.places.map((p) => ({ a: p.a, b: p.b, radius: p.radius, label: (p.label || "").trim() })), view, hint: st.hint };
  }
  if (st.type === "match") {
    const onMap = st.mode === "map";
    const item = (m) => ({ image: m.image || null, word: m.image ? "" : (m.word || "").trim() });
    return { type: "match", mode: onMap ? "map" : "items", text: st.text || "", left: st.left.map(item), right: onMap ? [] : st.right.map(item),
      map: onMap ? st.map : null, aspect: st.aspect || 1, need: matchNeed(st), solution: onMap ? [] : st.solution.map((x) => Math.max(0, x)),
      points: onMap ? st.points.map((p) => ({ a: p.a, b: p.b, radius: p.radius, label: "" })) : [], hint: st.hint };
  }
  if (st.type === "melody") return { type: "melody", text: st.text || "", intervals: intervalsOf((st.rec || {}).notes || []), hint: st.hint };
  if (st.type === "rhythm") return { type: "rhythm", text: st.text || "", iois: ioisOf((st.rec || {}).taps || []), hint: st.hint };
  return { type: "question", text: st.text, mode: st.caseSensitive ? "exact" : st.mode, words: st.words, case: !!st.caseSensitive,
    keys: [...new Set(st.answers.flatMap((a) => [a.key, ...(a.extraKeys || [])]))], hint: st.hint };
}


// ---------- Summen und Klopfen ----------
// Gespeichert wird nur der grobe Verlauf (wie in rv-riddle): Tonschritte in 5 Stufen, Rhythmus-Abstände in 3 Stufen.
// Werte nahe einer Stufengrenze probiert der Stick beim Lösen auch als Nachbarstufe (höchstens 4 Stellen).
const MIN_NOTES = 8, MIN_MELODY = 12, MAX_NOTES = 24, MAX_AMBIG = 4;
const MEL_BOUNDS = [-2.5, -0.75, 0.75, 2.5], RHY_BOUNDS = [1.5, 2.5];
function melodyClass(d) { return d <= -2.5 ? -2 : d <= -0.75 ? -1 : d < 0.75 ? 0 : d < 2.5 ? 1 : 2; }
function rhythmClass(r) { return r < 1.5 ? 1 : r < 2.5 ? 2 : 3; }
function rhythmRatios(iois) {
  const base = Math.min(...iois.filter((x) => x > 30));
  return Number.isFinite(base) ? iois.map((x) => x / base) : [];
}
// Passt ein Versuch zur Vorlage (gleiche Toleranz wie beim Entsperren)?
function tolerantMatch(values, target, cls, bounds, margin) {
  if (values.length !== target.length) return { ok: false, wrong: [] };
  const amb = [];
  values.forEach((v, i) => bounds.forEach((b) => {
    const d = Math.abs(v - b);
    if (d < margin) { const o = cls(v < b ? b + 0.01 : b - 0.01); if (o !== cls(v)) amb.push([d, i, o]); }
  }));
  amb.sort((a, b) => a[0] - b[0]);
  const top = amb.slice(0, MAX_AMBIG);
  const wrong = [];
  values.forEach((v, i) => { if (cls(v) !== target[i] && !top.some(([, j, o]) => j === i && o === target[i])) wrong.push(i); });
  return { ok: wrong.length === 0, wrong };
}
const melodyMatch = (iv, target) => tolerantMatch(iv, target, melodyClass, MEL_BOUNDS, 0.45);
const rhythmMatch = (iois, target) => tolerantMatch(rhythmRatios(iois), target, rhythmClass, RHY_BOUNDS, 0.22);
const MEL_SIGNS = { "-2": "⇊", "-1": "↓", "0": "→", "1": "↑", "2": "⇈" };
const RHY_SIGNS = { 1: "▮", 2: "▮▮", 3: "▮▮▮" };

// Mikrofon einmal öffnen und behalten (sonst fragt der Browser bei jedem Neuzeichnen).
const MIC = { ctx: null, an: null, buf: null, err: null };
async function micOpen() {
  if (MIC.an) { if (MIC.ctx.state === "suspended") await MIC.ctx.resume(); return MIC; }
  try {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false } });
    MIC.ctx = new (window.AudioContext || window.webkitAudioContext)();
    const src = MIC.ctx.createMediaStreamSource(stream);
    MIC.an = MIC.ctx.createAnalyser(); MIC.an.fftSize = 2048;
    src.connect(MIC.an);
    MIC.buf = new Float32Array(MIC.an.fftSize);
    MIC.err = null;
  } catch (e) {
    MIC.err = "Kein Mikrofon verfügbar oder nicht erlaubt. Bitte im Browser das Mikrofon für diese Seite erlauben.";
    throw MIC.err;
  }
  return MIC;
}
// Tonhöhe per Autokorrelation (70–1000 Hz), null bei Stille oder Rauschen.
function detectPitch(buf, sr) {
  let e = 0; for (let i = 0; i < buf.length; i++) e += buf[i] * buf[i];
  if (Math.sqrt(e / buf.length) < 0.01) return null;
  const minLag = Math.floor(sr / 1000), maxLag = Math.min(Math.floor(sr / 70), buf.length >> 1), n = buf.length - maxLag;
  const c = new Float32Array(maxLag + 2);
  let max = 0;
  for (let lag = minLag; lag <= maxLag + 1; lag++) {
    let s = 0, e1 = 0, e2 = 0;
    for (let i = 0; i < n; i++) { const a = buf[i], b = buf[i + lag]; s += a * b; e1 += a * a; e2 += b * b; }
    c[lag] = s / Math.sqrt(e1 * e2 + 1e-12);
    if (lag <= maxLag && c[lag] > max) max = c[lag];
  }
  if (max < 0.6) return null;
  for (let lag = minLag + 1; lag <= maxLag; lag++) {
    if (c[lag] >= 0.9 * max && c[lag] >= c[lag - 1] && c[lag] >= c[lag + 1]) {
      const a = c[lag - 1], b = c[lag], d = c[lag + 1], den = a - 2 * b + d;
      const shift = den ? 0.5 * (a - d) / den : 0;
      return sr / (lag + shift);
    }
  }
  return null;
}
const semitone = (f) => 12 * Math.log2(f / 440) + 69;
const median = (v) => { const s = [...v].sort((a, b) => a - b); return s.length % 2 ? s[s.length >> 1] : (s[s.length / 2 - 1] + s[s.length / 2]) / 2; };

// Tonverlauf in genau `k` Töne teilen (dynamische Programmierung): jeder Ton möglichst
// gleichmäßig, Grenzen bevorzugt in Pausen. track = [{ s: Halbton, gap: Pause davor }]
const NOTE_FRAMES = 4, GAP_COST = 40;
function segmentNotes(track, k) {
  const T = track.length;
  if (k < 1 || T < k * NOTE_FRAMES) return [];
  const sum = [0], sq = [0], gaps = [0];
  track.forEach((f, i) => { sum.push(sum[i] + f.s); sq.push(sq[i] + f.s * f.s); gaps.push(gaps[i] + (f.gap && i ? 1 : 0)); });
  const cost = (a, b) => { const n = b - a, m = sum[b] - sum[a]; return sq[b] - sq[a] - m * m / n + GAP_COST * (gaps[b] - gaps[a + 1]); };
  let prev = new Float64Array(T + 1).fill(Infinity); prev[0] = 0;
  const from = [];
  for (let c = 1; c <= k; c++) {
    const cur = new Float64Array(T + 1).fill(Infinity), f = new Int32Array(T + 1);
    for (let b = c * NOTE_FRAMES; b <= T; b++)
      for (let a = (c - 1) * NOTE_FRAMES; a <= b - NOTE_FRAMES; a++) {
        const v = prev[a] + cost(a, b);
        if (v < cur[b]) { cur[b] = v; f[b] = a; }
      }
    from.push(f); prev = cur;
  }
  const out = [];
  for (let c = k - 1, b = T; c >= 0; c--) { const a = from[c][b]; out.unshift(median(track.slice(a, b).map((x) => x.s))); b = a; }
  return out;
}
// Wie viele Töne wurden gesungen? Neue Note nach einer Pause oder einem gehaltenen Tonsprung.
function countNotes(track) {
  let n = 0, len = 0, cur = [], off = 0;
  const close = () => { if (len >= NOTE_FRAMES) n++; len = 0; cur = []; off = 0; };
  for (const f of track) {
    if (f.gap) close();
    if (cur.length >= NOTE_FRAMES && Math.abs(f.s - median(cur.slice(-12))) > 0.8) { if (++off >= 3) close(); else continue; }
    else off = 0;
    cur.push(f.s); len++;
  }
  close();
  return n;
}
// Ausreißer (Oktavfehler) glätten.
const smooth = (track) => track.map((f, i) => ({ gap: f.gap, s: median(track.slice(Math.max(0, i - 2), i + 3).filter((x, j, a) => a.length < 3 || Math.abs(x.s - f.s) < 24).map((x) => x.s)) }));

async function playNotes(notes) {
  const ctx = new (window.AudioContext || window.webkitAudioContext)();
  const g = ctx.createGain(); g.connect(ctx.destination); g.gain.value = 0.25;
  notes.forEach((s, i) => {
    const o = ctx.createOscillator(); o.type = "triangle"; o.frequency.value = 440 * 2 ** ((s - 69) / 12);
    o.connect(g); o.start(ctx.currentTime + i * 0.4); o.stop(ctx.currentTime + i * 0.4 + 0.33);
  });
  setTimeout(() => ctx.close(), notes.length * 400 + 300);
}

// Erste Melodiespur einer MIDI-Datei als Tonhöhen (bei Akkorden der höchste Ton).
function midiNotes(bytes) {
  let p = 0;
  const u32 = () => { p += 4; return (bytes[p - 4] << 24 | bytes[p - 3] << 16 | bytes[p - 2] << 8 | bytes[p - 1]) >>> 0; };
  const tag = () => String.fromCharCode(...bytes.slice(p, p += 4));
  const vlq = () => { let v = 0, b; do { b = bytes[p++]; v = v * 128 + (b & 127); } while (b & 128 && p < bytes.length); return v; };
  if (tag() !== "MThd") throw "Das ist keine MIDI-Datei.";
  p = u32() + p;
  let best = [];
  while (p + 8 <= bytes.length) {
    const t = tag(), len = u32(), end = p + len;
    if (t === "MTrk") {
      const at = new Map();
      let tick = 0, status = 0;
      while (p < end) {
        tick += vlq();
        if (bytes[p] & 128) status = bytes[p++];
        if (status === 0xff) { p++; const l = vlq(); p += l; }
        else if (status === 0xf0 || status === 0xf7) { const l = vlq(); p += l; }
        else {
          const kind = status >> 4, a = bytes[p++], b = kind === 0xc || kind === 0xd ? 0 : bytes[p++];
          if (kind === 9 && b > 0 && (status & 15) !== 9) at.set(tick, Math.max(a, at.get(tick) || 0));
        }
      }
      const notes = [...at.keys()].sort((x, y) => x - y).map((k) => at.get(k));
      if (best.length < 8 && notes.length > best.length) best = notes;
    }
    p = end;
  }
  if (!best.length) throw "In der MIDI-Datei stehen keine Töne.";
  return best;
}

/** Melodie singen oder summen, am Stück. rec.notes = Tonhöhen in Halbtönen.
 *  `max` = vorgegebene Anzahl Töne (beim Lösen); sonst wird sie erkannt und ist einstellbar. */
function melodyRecorder({ rec, max, onChange }) {
  rec.notes = rec.notes || [];
  const W = 640, H = 170, FRAME_MS = 20, MAX_MS = 60000;
  const cv = h("canvas", { width: W, height: H, class: "melody-canvas" });
  const status = h("span", { class: "muted small" });
  const btn = h("button", { class: "primary rec-btn" }, "🎤 Aufnahme starten");
  let track = [], recording = false, timer = null, silent = true, t0 = 0;
  const draw = () => {
    const g = cv.getContext("2d"); g.clearRect(0, 0, W, H);
    const vals = recording ? track.map((f) => f.s) : rec.notes;
    const mid = vals.length ? median(vals) : 60;
    const y = (s) => H / 2 - (s - mid) / 18 * (H - 20);
    g.strokeStyle = "rgba(127,127,127,.25)";
    for (let k = -12; k <= 12; k += 2) { g.beginPath(); g.moveTo(0, y(mid + k)); g.lineTo(W, y(mid + k)); g.stroke(); }
    if (recording) {
      const step = W / Math.max(300, track.length);
      g.fillStyle = "#f5a524"; track.forEach((f, i) => g.fillRect(i * step, y(f.s) - 2, 3, 4));
      return;
    }
    const step = W / Math.max(max || rec.notes.length, 8);
    rec.notes.forEach((s, i) => {
      g.fillStyle = "#3e8ef7"; g.fillRect(i * step + 3, y(s) - 5, Math.max(4, step - 6), 10);
      g.fillStyle = "#888"; g.font = "11px sans-serif"; g.fillText(String(i + 1), i * step + 4, H - 4);
    });
  };
  const note = (text, warn) => { status.textContent = text; status.className = warn ? "small warn-text" : "muted small"; };
  const extra = h("div", { class: "row" });
  const upd = (keep) => {
    if (!keep) note(rec.notes.length ? `${rec.notes.length} Töne erkannt` + (max ? "" : ` (${MIN_MELODY} bis ${MAX_NOTES} nötig)`) : max ? `Gesucht sind ${max} Töne` : `${MIN_MELODY} bis ${MAX_NOTES} Töne`);
    const parts = [];
    if (rec.notes.length) {
      parts.push(h("button", { onclick: () => playNotes(rec.notes) }, "▶ Erkannte Töne anhören"));
      parts.push(h("button", { onclick: () => { rec.notes = []; rec.track = null; upd(); onChange && onChange(rec.notes); } }, "Löschen"));
    }
    if (!max && rec.track) {
      const set = (n) => { const v = segmentNotes(rec.track, n); if (v.length) { rec.notes = v; upd(); onChange && onChange(rec.notes); } };
      parts.push(h("span", { class: "muted small" }, "Anzahl falsch?"),
        h("button", { disabled: rec.notes.length <= 1, onclick: () => set(rec.notes.length - 1) }, "− Ton"),
        h("button", { disabled: rec.notes.length >= MAX_NOTES, onclick: () => set(rec.notes.length + 1) }, "+ Ton"));
    }
    extra.replaceChildren(...parts);
    draw();
  };
  const finish = () => {
    recording = false; clearTimeout(timer); btn.textContent = "🎤 Aufnahme starten"; btn.classList.remove("on");
    const t = smooth(track);
    const n = max || Math.min(MAX_NOTES, countNotes(t));
    const notes = segmentNotes(t, n);
    if (!notes.length) { upd(true); note("Zu wenig erkannt – etwas lauter singen und jeden Ton kurz absetzen.", true); return; }
    rec.notes = notes; rec.track = t;
    upd(); onChange && onChange(rec.notes);
  };
  const start = async () => {
    try { await micOpen(); } catch (e) { note(errText(e), true); return; }
    recording = true; track = []; silent = true; t0 = performance.now();
    btn.textContent = "■ Fertig"; btn.classList.add("on"); note("Jetzt singen oder summen …"); extra.replaceChildren();
    let quiet = 0;
    const tick = () => {
      if (!recording || !document.body.contains(cv)) return;
      MIC.an.getFloatTimeDomainData(MIC.buf);
      const f = detectPitch(MIC.buf, MIC.ctx.sampleRate);
      if (f) { track.push({ s: semitone(f), gap: silent && quiet >= 2 }); silent = false; quiet = 0; }
      else { quiet++; silent = true; }
      draw();
      if (performance.now() - t0 > MAX_MS) return finish();
      timer = setTimeout(tick, FRAME_MS);
    };
    tick();
  };
  btn.addEventListener("click", () => (recording ? finish() : start()));
  const midi = max ? null : h("label", { class: "small" }, "oder MIDI-Datei: ",
    h("input", { type: "file", accept: ".mid,.midi", class: "midi-input", onchange: async (e) => {
      const file = e.target.files[0]; if (!file) return;
      try {
        const all = midiNotes(new Uint8Array(await file.arrayBuffer()));
        rec.notes = all.slice(0, MAX_NOTES); rec.track = null;
        upd(); if (all.length > MAX_NOTES) note(`Die ersten ${MAX_NOTES} von ${all.length} Tönen übernommen.`);
        onChange && onChange(rec.notes);
      } catch (err) { note(errText(err), true); }
    } }));
  upd();
  return h("div", { class: "recorder" }, cv,
    h("div", { class: "row" }, btn, status), extra, midi,
    h("p", { class: "muted small" }, "Am Stück singen oder summen, am besten auf „da da da“ und jeden Ton kurz absetzen. Tonart und Tempo sind egal."));
}
const intervalsOf = (notes) => notes.slice(1).map((s, i) => s - notes[i]);

/** Rhythmus klopfen: Taste antippen oder Leertaste. rec.taps = Zeitpunkte (ms). */
function rhythmRecorder({ rec, max, onChange }) {
  rec.taps = rec.taps || [];
  const W = 640, H = 70;
  const cv = h("canvas", { width: W, height: H, class: "melody-canvas" });
  const status = h("span", { class: "muted small" });
  const btn = h("button", { class: "primary hold-btn tap-btn" }, "Hier klopfen");
  const draw = () => {
    const g = cv.getContext("2d"); g.clearRect(0, 0, W, H);
    const t = rec.taps; if (!t.length) return;
    const span = Math.max(1, t[t.length - 1] - t[0]);
    g.fillStyle = "#3e8ef7";
    t.forEach((x) => { const px = 10 + (x - t[0]) / span * (W - 20); g.fillRect(px - 3, 12, 6, H - 24); });
  };
  const upd = () => {
    const n = rec.taps.length;
    status.textContent = max ? `${n} von ${max} Schlägen` : `${n} Schläge (mindestens ${MIN_NOTES}, höchstens ${MAX_NOTES})`;
    btn.disabled = (max && n >= max) || n >= MAX_NOTES;
    draw();
  };
  const tap = () => {
    if (btn.disabled) return;
    const now = performance.now();
    if (rec.taps.length && now - rec.taps[rec.taps.length - 1] > 4000) rec.taps.length = 0; // lange Pause = neu anfangen
    rec.taps.push(now); btn.classList.add("on"); setTimeout(() => btn.classList.remove("on"), 90);
    upd(); onChange && onChange(rec.taps);
  };
  btn.addEventListener("pointerdown", (e) => { e.preventDefault(); tap(); });
  const key = (e) => {
    if (!document.body.contains(cv)) { document.removeEventListener("keydown", key); return; }
    if (e.code === "Space" && !e.repeat && !/INPUT|TEXTAREA|SELECT/.test(e.target.tagName)) { e.preventDefault(); tap(); }
  };
  document.addEventListener("keydown", key);
  const reset = h("button", { onclick: () => { rec.taps.length = 0; upd(); onChange && onChange(rec.taps); } }, "Neu anfangen");
  upd();
  return h("div", { class: "recorder" }, cv, h("div", { class: "row" }, btn, reset, status),
    h("p", { class: "muted small" }, "Klopfe den Rhythmus auf die Taste (oder die Leertaste). Das Tempo ist egal, es zählen nur die Abstände: kurz, doppelt so lang, dreimal so lang oder länger. Mehr als 4 Sekunden Pause = neu anfangen."));
}
const ioisOf = (taps) => taps.slice(1).map((t, i) => t - taps[i]);

// ---------- Zuordnen ----------
const MAX_MATCH_LEFT = 8, MAX_MATCH_RIGHT = 16;
const matchNeed = (st) => Math.min(Math.max(1, st.need || st.left.length), Math.max(1, st.left.length));
async function matchItemView(m, i, side, { onWord, onRemove, extra, cls, onclick, badge }) {
  const src = m.image ? await preview(m.image) : null;
  return h("div", { class: "match-item " + (cls || ""), onclick },
    src ? h("img", { src, draggable: "false" }) : onWord
      ? h("input", { type: "text", value: m.word, placeholder: side === "l" ? "Wort, z. B. Oma" : "Wort, z. B. Garten", oninput: (e) => onWord(e.target.value), onclick: (e) => e.stopPropagation() })
      : h("span", { class: "match-word" }, m.word),
    badge ? h("span", { class: "match-badge", style: `background:${badge[1]}` }, badge[0]) : null,
    extra || null,
    onRemove ? h("button", { class: "x", title: "entfernen", onclick: (e) => { e.stopPropagation(); onRemove(); } }, "×") : null);
}

async function matchEditor(st, idx, head, hint, rerender) {
  const onMap = st.mode === "map";
  const n = st.left.length, m = st.right.length;
  if (st.need >= n) st.need = null; // null = alle Paare (auch wenn später welche dazukommen)
  const need = matchNeed(st);
  st.solution.length = n; for (let i = 0; i < n; i++) if (st.solution[i] == null || st.solution[i] >= m) st.solution[i] = -1;
  st.points.length = n; for (let i = 0; i < n; i++) st.points[i] = st.points[i] || { a: 0, b: 0, radius: 0.03, set: false };
  if (st.sel == null || st.sel >= n) st.sel = 0;
  const addItems = (side) => h("span", { class: "row" },
    h("button", { disabled: (side === "l" ? n >= MAX_MATCH_LEFT : m >= MAX_MATCH_RIGHT), onclick: () => { (side === "l" ? st.left : st.right).push({ image: null, word: "" }); rerender(); } }, "+ Wort"),
    h("button", { disabled: (side === "l" ? n >= MAX_MATCH_LEFT : m >= MAX_MATCH_RIGHT), onclick: async () => {
      const ps = await invoke("pick_files", { kind: "image", multiple: true });
      const list = side === "l" ? st.left : st.right, lim = side === "l" ? MAX_MATCH_LEFT : MAX_MATCH_RIGHT;
      for (const p of ps) if (list.length < lim) list.push({ image: p, word: "" });
      rerender();
    } }, "+ Bilder"));
  const removeLeft = (i) => { st.left.splice(i, 1); st.solution.splice(i, 1); st.points.splice(i, 1); st.sel = 0; rerender(); };
  const removeRight = (j) => { st.right.splice(j, 1); st.solution = st.solution.map((x) => x === j ? -1 : x > j ? x - 1 : x); rerender(); };
  const used = new Set(st.solution.filter((x) => x >= 0));
  const radii = IMG_RADII.map((v) => [v / 100, `${v} %`]);
  const leftRows = await Promise.all(st.left.map(async (it, i) => h("div", { class: "match-row" + (onMap && i === st.sel ? " active" : "") },
    h("span", { class: "place-num", style: `background:${placeColor(i)}` }, String(i + 1)),
    await matchItemView(it, i, "l", { onWord: (v) => { it.word = v; }, onRemove: n > 2 ? () => removeLeft(i) : null }),
    h("span", {}, "→"),
    onMap ? h("span", { class: "row" },
      h("select", { style: "width:auto", title: "Radius", onchange: (e) => { st.points[i].radius = +e.target.value; rerender(); } },
        radii.map(([v, t]) => h("option", { value: v, selected: v === st.points[i].radius }, t))),
      h("span", { class: "place-state " + (st.points[i].set ? "ok-text" : "warn-text") }, st.points[i].set ? "✓ Ort gesetzt" : "Ort fehlt"),
      h("button", { disabled: i === st.sel, onclick: () => { st.sel = i; rerender(); } }, st.points[i].set ? "Neu setzen" : "Jetzt setzen"))
      : h("select", { style: "width:auto;max-width:260px", onchange: (e) => { st.solution[i] = +e.target.value; rerender(); } },
          h("option", { value: -1, selected: st.solution[i] < 0 }, "gehört zu …"),
          st.right.map((r, j) => h("option", { value: j, selected: st.solution[i] === j }, `${String.fromCharCode(65 + j)}: ${r.image ? "Bild" : (r.word || "").trim() || "(leer)"}`))))));
  const rightItems = onMap ? [] : await Promise.all(st.right.map((it, j) => matchItemView(it, j, "r", {
    onWord: (v) => { it.word = v; }, onRemove: () => removeRight(j),
    cls: used.has(j) ? "" : "distractor",
    badge: [String.fromCharCode(65 + j), used.has(j) ? "var(--ok)" : "#888"],
    extra: h("span", { class: "muted small" }, used.has(j) ? "" : "Ablenker"),
  })));
  let mapEl = null;
  if (onMap && st.map) {
    const src = await preview(st.map);
    mapEl = imageMarks({ src, marks: st.points.map((p, i) => p.set ? { x: p.a, y: p.b, r: p.radius, n: i + 1, active: i === st.sel } : null).filter(Boolean),
      onPick: (pos) => { Object.assign(st.points[st.sel], { a: pos.x, b: pos.y, set: true }); const nx = st.points.findIndex((p) => !p.set); if (nx >= 0) st.sel = nx; rerender(); } });
    const img = mapEl.querySelector("img");
    const setAspect = () => { if (img.naturalWidth) st.aspect = img.naturalHeight / img.naturalWidth; };
    img.addEventListener("load", setAspect); setAspect();
  }
  const distractors = m - used.size;
  const assigned = onMap ? st.points.filter((p) => p.set).length : st.solution.filter((x) => x >= 0).length;
  return h("div", { class: "panel station" }, head("Zuordnen"),
    h("div", { class: "row", style: "margin-bottom:10px" },
      h("label", { class: "check" }, h("input", { type: "radio", name: `mm${idx}`, checked: !onMap, onchange: () => { st.mode = "items"; rerender(); } }), "Bild/Wort ↔ Bild/Wort"),
      h("label", { class: "check" }, h("input", { type: "radio", name: `mm${idx}`, checked: onMap, onchange: () => { st.mode = "map"; rerender(); } }), "Bild/Wort → Ort auf einem Kartenbild")),
    h("p", { class: "muted small" }, onMap
      ? "Links Bilder oder Wörter, rechts ein Kartenbild (z. B. Screenshot aus Google Maps). Für jedes Element legst du einen Ort fest. Beim Lösen setzt man jedes Element auf die Karte."
      : "Links die Dinge, die zugeordnet werden, rechts die Ziele. Rechts darf es mehr geben als links: Was keinem Element gehört, ist ein Ablenker und zählt nicht. Mehrere Elemente dürfen zum selben Ziel gehören."),
    h("label", {}, "Aufgabe (wird beim Lösen gezeigt)"),
    h("input", { type: "text", value: st.text, placeholder: onMap ? "z. B. Wo war das?" : "z. B. Wer hat wo gewohnt?", oninput: (e) => st.text = e.target.value }),
    h("div", { class: onMap ? "" : "match-cols" },
      h("div", {}, h("h3", {}, `Links (${n} von max. ${MAX_MATCH_LEFT})`), leftRows, addItems("l")),
      onMap ? h("div", { style: "margin-top:10px" },
        h("button", { onclick: async () => { const [p] = await invoke("pick_files", { kind: "image", multiple: false }); if (p) { st.map = p; st.aspect = null; st.points.forEach((q) => q.set = false); st.sel = 0; rerender(); } } }, st.map ? "Anderes Kartenbild" : "Kartenbild wählen"),
        mapEl ? h("div", { style: "margin-top:10px" }, h("p", { class: "muted small" }, `Klicke den Ort für Element ${st.sel + 1} an.`), mapEl) : msg("warn", "Noch kein Kartenbild gewählt."))
        : h("div", {}, h("h3", {}, `Rechts (${m} von max. ${MAX_MATCH_RIGHT}, davon ${distractors} Ablenker)`), h("div", { class: "match-right" }, rightItems), addItems("r"))),
    h("div", { class: "row", style: "margin-top:10px" },
      h("label", {}, "Richtig sein müssen:"),
      h("select", { style: "width:auto", onchange: (e) => { st.need = +e.target.value; rerender(); } },
        Array.from({ length: n }, (_, i) => i + 1).map((k) => h("option", { value: k, selected: k === need }, `${k} von ${n} Paaren`))),
      h("span", { class: "muted small" }, `${assigned} von ${n} ${onMap ? "Orten gesetzt" : "zugeordnet"}`)),
    assigned < n ? msg("warn", onMap ? "Noch nicht jedes Element hat einen Ort." : "Noch nicht jedes Element links ist zugeordnet.") : null,
    bubbles([
      !onMap && m < 6 ? ["-", `Nur ${m} Ziele rechts: Jedes Paar ist leicht zu raten. Mehr Ablenker nehmen (8 bis 16).`] : !onMap ? ["+", `${m} Ziele rechts: Jedes Paar hat ${m} Möglichkeiten.`] : null,
      !onMap && distractors === 0 ? ["-", "Keine Ablenker: Wer die meisten Paare weiß, errät den Rest. Ablenker machen es deutlich schwerer."] : !onMap ? ["+", `${distractors} Ablenker zählen nicht und erschweren das Raten.`] : null,
      need < n ? ["-", `${need} von ${n}: fehlertoleranter, aber schwächer.`] : ["+", "Alle Paare müssen stimmen: am sichersten."],
      n < 4 ? ["+", "Mehr Paare (4 bis 8) machen die Station stärker."] : null,
      onMap ? ["+", "Funktioniert ohne Internet; das Kartenbild liegt verschlüsselt auf dem Stick."] : null,
    ]),
    await stationMeter(st),
    hint);
}

// ---------- Melodie summen / Rhythmus klopfen (Ersteller) ----------
async function soundEditor(st, idx, head, hint, rerender) {
  const mel = st.type === "melody";
  st.rec = st.rec || {}; st.check = st.check || {};
  const vals = () => mel ? intervalsOf(st.rec.notes || []) : ioisOf(st.rec.taps || []);
  const count = () => mel ? (st.rec.notes || []).length : (st.rec.taps || []).length;
  const pattern = h("div", { class: "chips" });
  const checkOut = h("div", {});
  const showPattern = () => {
    const v = vals();
    const cls = mel ? v.map(melodyClass) : rhythmRatios(v).map(rhythmClass);
    pattern.replaceChildren(...(cls.length ? [h("span", { class: "muted small" }, "Gespeichert wird nur:")] : []),
      ...cls.map((c) => h("span", { class: "chip" }, mel ? MEL_SIGNS[c] : RHY_SIGNS[c])));
  };
  const recEl = (mel ? melodyRecorder : rhythmRecorder)({ rec: st.rec, onChange: () => {
    showPattern(); st.check = {}; checkOut.replaceChildren();
    // Ab genug Tönen neu zeichnen: Kontrolle passt sich der neuen Länge an, Stärke wird aktualisiert.
    const ok = stationValid(st);
    if (ok || ok !== st.wasValid) { st.wasValid = ok; rerender(); }
  } });
  showPattern();
  const target = () => { const v = vals(); return mel ? v.map(melodyClass) : rhythmRatios(v).map(rhythmClass); };
  const min = mel ? MIN_MELODY : MIN_NOTES;
  const checkEl = count() >= min ? h("div", { class: "panel inner" },
    h("h3", {}, "Zur Kontrolle noch einmal " + (mel ? "singen" : "klopfen")),
    h("p", { class: "muted small" }, "So wie später beim Lösen. Klappt es zwei-, dreimal, kannst du dich darauf verlassen."),
    (mel ? melodyRecorder : rhythmRecorder)({ rec: st.check, max: count(), onChange: () => {
      const n = mel ? (st.check.notes || []).length : (st.check.taps || []).length;
      if (n < count()) { checkOut.replaceChildren(); return; }
      const v = mel ? intervalsOf(st.check.notes) : ioisOf(st.check.taps);
      const r = mel ? melodyMatch(v, target()) : rhythmMatch(v, target());
      checkOut.replaceChildren(r.ok ? msg("ok", "✓ Passt – würde akzeptiert.") :
        msg("err", `✗ Passt nicht: ${mel ? "Tonschritt" : "Abstand"} ${r.wrong.map((i) => i + 1).join(", ")} weicht ab. Nochmal versuchen („Neu anfangen“) oder die Vorlage neu aufnehmen.`));
    } }), checkOut) : null;
  st.wasValid = stationValid(st);
  return h("div", { class: "panel station" }, head(mel ? "Melodie singen" : "Rhythmus klopfen"),
    h("p", { class: "muted small" }, mel
      ? `Singe oder summe eine Melodie mit ${MIN_MELODY} bis ${MAX_NOTES} Tönen ein, oder lade eine MIDI-Datei. Gespeichert wird nur der grobe Verlauf: gleich, etwas höher/tiefer, viel höher/tiefer. Die Aufnahme selbst wird nicht gespeichert. Man muss nicht schön singen; Tonart und Tempo sind egal.`
      : `Klopfe einen Rhythmus mit ${MIN_NOTES} bis ${MAX_NOTES} Schlägen. Gespeichert werden nur die Abstände (kurz, doppelt, dreifach). Das Tempo ist egal.`),
    h("label", {}, "Aufgabe (wird beim Lösen gezeigt)"),
    h("input", { type: "text", value: st.text, placeholder: mel ? "z. B. Sing unser Lied" : "z. B. Klopfe unser Klingelzeichen", oninput: (e) => st.text = e.target.value }),
    h("div", { style: "margin-top:10px" }, recEl), pattern,
    count() > 0 && count() < min ? msg("warn", `Mindestens ${min} ${mel ? "Töne" : "Schläge"} nötig.`) : null,
    checkEl,
    bubbles(mel ? [
      ["-", "Melodien bewegen sich meist in kleinen Schritten: Der grobe Verlauf ist eher leicht zu raten. Gut als Ergänzung, nicht als Hauptschloss."],
      ["-", "Bekannte Lieder (Kinderlieder, Hits) kann man durchprobieren. Besser eine eigene, unbekannte Tonfolge."],
      ["+", "Mehr Töne und größere Sprünge machen es schwerer zu raten."],
      ["-", "Braucht ein Mikrofon. Leise Umgebung hilft."],
    ] : [
      ["-", "Ein Rhythmus hat nur wenige Stufen und ist leicht zu raten. Nur als Ergänzung verwenden."],
      ["+", "Mehr Schläge und wechselnde Abstände machen es schwerer."],
      ["+", "Braucht kein Mikrofon und keinen Gesang."],
    ]),
    await stationMeter(st),
    hint);
}

// ---------- Lösen: Zuordnen, Summen, Klopfen ----------
function matchSolver(st, inp) {
  const n = st.left.length;
  const order = inp.order;
  const item = (m, label, opts) => h("div", { class: "match-item " + (opts.cls || ""), onclick: opts.onclick },
    m.image ? h("img", { src: m.image, draggable: "false" }) : h("span", { class: "match-word" }, m.word),
    opts.badge ? h("span", { class: "match-badge", style: `background:${opts.badge[1]}` }, opts.badge[0]) : null);
  const left = st.left.map((m, i) => {
    const has = st.map ? !!inp.points[i] : inp.pairs[i] != null;
    return item(m, i, { cls: (i === inp.sel ? "selected " : "") + (has ? "done" : ""), badge: [String(i + 1), placeColor(i)],
      onclick: () => { inp.sel = i; renderStick(); } });
  });
  let right;
  if (st.map) {
    right = imageMarks({ src: st.map, marks: inp.points.map((p, i) => p ? { x: p[0], y: p[1], r: 0, n: i + 1, active: i === inp.sel } : null).filter(Boolean),
      onPick: (p) => { inp.points[inp.sel] = [p.x, p.y]; const nx = inp.points.findIndex((q) => !q); if (nx >= 0) inp.sel = nx; renderStick(); } });
  } else {
    right = h("div", { class: "match-right" }, order.map((j) => {
      const who = inp.pairs.map((x, i) => x === j ? i + 1 : null).filter(Boolean);
      return item(st.right[j], j, { cls: who.length ? "done" : "", badge: who.length ? [who.join(","), placeColor(who[0] - 1)] : null,
        onclick: () => { inp.pairs[inp.sel] = inp.pairs[inp.sel] === j ? null : j; const nx = inp.pairs.findIndex((q) => q == null); if (nx >= 0) inp.sel = nx; renderStick(); } });
    }));
  }
  return h("div", {}, h("h2", {}, st.text || "Ordne zu"),
    h("p", {}, (st.map ? "Wähle links ein Element und klicke dann seinen Ort auf der Karte an." : "Wähle links ein Element und klicke dann rechts an, wozu es gehört. Rechts gibt es mehr Auswahl als nötig.")
      + (st.need < n ? ` Mindestens ${st.need} von ${n} müssen stimmen.` : "")),
    h("div", { class: "match-cols solve" }, h("div", { class: "match-left" }, left), right));
}

// ---------- Erklär-Animation „So wird dein Rätsel sicher“ ----------
// Kleine animierte Folien (nur HTML/CSS). Die Zahlen sind die Schätzwerte der Stärkeanzeige (gegen Fremde).
function bar(label, bits, max, color, delay) {
  return h("div", { class: "g-bar" }, h("span", { class: "g-bar-label" }, label),
    h("div", { class: "g-bar-track" }, h("div", { class: "g-bar-fill", style: `--w:${Math.min(100, bits / max * 100)}%;background:${color};animation-delay:${delay}s` })),
    h("span", { class: "g-bar-num", style: `animation-delay:${delay + 0.6}s` }, `~${bits} Bit`));
}
const lock = (txt, d, cls) => h("span", { class: "g-pop " + (cls || ""), style: `animation-delay:${d}s` }, txt);
const GUIDE = [
  { title: "Lieber mehrere Fragen als mehrere Antworten", body: () => [
      h("div", { class: "g-row" }, lock("❓ Eine Frage", 0), lock("→", 0.3), lock("Ostsee", 0.6, "chip ok"), lock("Rügen", 0.9, "chip ok"), lock("Strand", 1.2, "chip ok")),
      bar("1 Frage, 3 Antworten", 1, 45, "var(--bad)", 1.4),
      h("div", { class: "g-row" }, lock("❓ Frage 1 → Ostsee", 2.2, "chip"), lock("❓ Frage 2 → Rügen", 2.5, "chip"), lock("❓ Frage 3 → Strand", 2.8, "chip")),
      bar("3 Fragen, je 1 Antwort", 42, 45, "var(--ok)", 3.0),
      h("p", { class: "g-text" }, "Hat eine Frage mehrere richtige Antworten, kann man sie für sich allein knacken, und sie zählt fast nichts. Drei einzelne Fragen müssen dagegen alle gleichzeitig stimmen.")] },
  { title: "Viele kurze Stationen schlagen eine lange Antwort", body: () => [
      bar("1 Antwort mit 6 Wörtern", 59, 90, "var(--warn)", 0.2),
      bar("3 Fragen mit je 2 Wörtern", 84, 90, "var(--ok)", 0.9),
      h("p", { class: "g-text" }, "Die Wörter einer Antwort hängen zusammen. Ab dem 4. Wort steigt die Sicherheit kaum noch, aber das Risiko, sich selbst zu vertippen, steigt mit jedem Wort.")] },
  { title: "Bilder: viele zur Auswahl, Reihenfolge an", body: () => [
      h("div", { class: "g-grid" }, Array.from({ length: 25 }, (_, i) => {
        const pick = { 6: 1, 17: 2, 3: 3 }[i];
        return h("div", { class: "g-cell" + (pick ? " g-hit" : ""), style: pick ? `animation-delay:${0.4 + pick * 0.5}s` : "" }, pick ? String(pick) : "");
      })),
      bar("3 aus 8, egal welche Reihenfolge", 6, 30, "var(--bad)", 2.2),
      bar("3 aus 25 in Reihenfolge", 14, 30, "var(--warn)", 2.6),
      bar("6 aus 25 in Reihenfolge", 27, 30, "var(--ok)", 3.0),
      h("p", { class: "g-text" }, "Bis zu 25 Bilder pro Station. Ähnliche Bilder machen es Ratenden zusätzlich schwer. Mischen beim Start schützt vor Leuten, die zuschauen.")] },
  { title: "Was nicht im Internet steht", body: () => [
      h("div", { class: "g-row" }, lock("✗ Geburtsort", 0.2, "chip bad"), lock("✗ Name vom Hund", 0.5, "chip bad"), lock("✗ Lieblingsverein", 0.8, "chip bad")),
      h("div", { class: "g-row" }, lock("✓ Was hat Opa beim Angeln immer gesagt?", 1.3, "chip ok"), lock("✓ Wie hieß unser Zelt?", 1.6, "chip ok")),
      h("p", { class: "g-text" }, "Alles, was in sozialen Netzwerken, alten Fotos oder Formularen steht, zählt praktisch nichts. Die besten Fragen kennt nur ihr beide.")] },
  { title: "Die letzten Kniffe", body: () => [
      h("ol", { class: "g-list" },
        h("li", { class: "g-pop", style: "animation-delay:.2s" }, "Ein Start-Passwort setzen: Ohne Passwort sieht niemand Fragen, Bilder oder Video."),
        h("li", { class: "g-pop", style: "animation-delay:.6s" }, "Hinweise dürfen die Antwort nicht verraten."),
        h("li", { class: "g-pop", style: "animation-delay:1s" }, "Bei Ebenen: Die wichtigsten Daten in die oberste Ebene."),
        h("li", { class: "g-pop", style: "animation-delay:1.4s" }, "Versuche begrenzen hilft gegen Herumprobieren am Stick (nicht gegen Kopien)."),
        h("li", { class: "g-pop", style: "animation-delay:1.8s" }, "Notfall-Code ausdrucken und getrennt vom Stick aufbewahren."))] },
];

function showGuide(start) {
  const root = document.getElementById("modal-root");
  let k = start || 0;
  const draw = () => {
    const g = GUIDE[k];
    root.replaceChildren(h("div", { class: "modal-back", onclick: (e) => { if (e.target === e.currentTarget) close(); } },
      h("div", { class: "modal guide" },
        h("div", { class: "muted small" }, `So wird dein Rätsel sicher · ${k + 1} von ${GUIDE.length}`),
        h("h2", {}, g.title),
        h("div", { class: "g-body" }, g.body()),
        h("div", { class: "dots" }, GUIDE.map((_, i) => h("i", { class: i === k ? "on" : "", onclick: () => { k = i; draw(); } }))),
        h("div", { class: "row spread", style: "margin-top:12px" },
          h("button", { disabled: k === 0, onclick: () => { k--; draw(); } }, "← Zurück"),
          h("button", { class: "link", onclick: () => draw() }, "↻ nochmal abspielen"),
          k < GUIDE.length - 1 ? h("button", { class: "primary", onclick: () => { k++; draw(); } }, "Weiter →")
            : h("button", { class: "primary", onclick: () => close() }, "Verstanden")))));
  };
  const close = () => { C.guideSeen = true; root.replaceChildren(); };
  draw();
}

// ---------- Sicherheits-Check: konkrete Verbesserungen für das aktuelle Rätsel ----------
function coachTips() {
  const tips = [], good = [];
  const n = C.stations.length;
  const label = (i) => `Station ${i + 1}`;
  const imgSt = C.stations.filter((st) => st.type === "image_sequence");
  C.stations.forEach((st, i) => {
    if (st.type === "question") {
      const answers = st.answers.length + st.answers.reduce((x, a) => x + (a.altCount || 0), 0);
      if (answers > 1) tips.push(`${label(i)}: ${answers} richtige Antworten. Besser in ${Math.min(answers, 3)} einzelne Fragen mit je einer Antwort aufteilen.`);
      if (st.words >= 6) tips.push(`${label(i)}: ${st.words} Schlüsselwörter. Lieber auf 2–3 Wörter kürzen und eine weitere Frage stellen – sicherer und leichter zu treffen.`);
      const all = st.answers.flatMap((a) => [a.concept, ...Object.values(a.alts || {}).flatMap(splitAlts)]).map((x) => x.toLowerCase());
      const leak = (t) => all.some((a) => a.length > 2 && (t || "").toLowerCase().includes(a));
      if (leak(st.hint)) tips.push(`${label(i)}: Der Hinweis enthält die Antwort.`);
      if (leak(st.text)) tips.push(`${label(i)}: Die Frage enthält die Antwort.`);
      if (st.mode === "synonyms" && answers === 1) tips.push(`${label(i)}: „Nur dieses Wort“ statt Thesaurus-Synonymen ist etwas strenger.`);
    }
    if (st.type === "image_sequence") {
      if (st.images.length < 16) tips.push(`${label(i)}: nur ${st.images.length} Bilder. Bis zu 25 sind möglich.`);
      if (!st.ordered) tips.push(`${label(i)}: „Reihenfolge zählt“ einschalten.`);
      if (st.solution.length < 3) tips.push(`${label(i)}: mindestens 3 richtige Bilder wählen.`);
    }
    if (st.type === "image_point" && st.grid === "grob") tips.push(`${label(i)}: feineres Raster wählen.`);
    if (st.type === "choice") {
      const f = choiceFilled(st);
      const c = st.hidden ? 2 ** f.options.length - 2 : binom(f.options.length, f.solution.length);
      if (c < 100) tips.push(`${label(i)}: Auswahlfrage mit nur ${c} Möglichkeiten. Mehr Antworten (8–12) und mehrere richtige nehmen.`);
      if (!st.hidden) tips.push(`${label(i)}: „Nicht verraten, wie viele richtig sind“ einschalten.`);
    }
    if (st.type === "match") {
      if (st.mode !== "map" && st.right.length - new Set(st.solution).size < 3) tips.push(`${label(i)}: Rechts mehr Ablenker hinzufügen (zählen nicht, erschweren das Raten).`);
      if (matchNeed(st) < st.left.length) tips.push(`${label(i)}: Nur ${matchNeed(st)} von ${st.left.length} Paaren müssen stimmen. „Alle“ ist sicherer.`);
    }
    if (st.type === "melody" || st.type === "rhythm") tips.push(`${label(i)}: ${st.type === "melody" ? "Singen" : "Klopfen"} ist leicht zu raten. Gut als Ergänzung, aber nicht als einzige starke Station.`);
    if (st.type === "places") {
      if (st.need < st.places.length) tips.push(`${label(i)}: Nur ${st.need} von ${st.places.length} Orten müssen stimmen. „Alle“ ist sicherer.`);
      if (st.places.some((p) => st.mode === "online" ? p.radius >= 1000 : p.radius >= 0.08)) tips.push(`${label(i)}: Mindestens ein Ort hat einen großen Kreis. Kleinere Radien sind schwerer zu raten.`);
      if (st.mode === "online" && st.start === "here") tips.push(`${label(i)}: Der Start-Ausschnitt der Karte verrät die Gegend.`);
    }
  });
  if (n < 4) tips.push(`Nur ${n} Station(en). 6 bis 8 Stationen sind deutlich sicherer.`);
  if (!imgSt.length) tips.push("Mindestens eine Bild-Station mit vielen Bildern einbauen: Bilder kann man nicht im Internet nachschlagen.");
  if (!C.password.trim()) tips.push("Kein Start-Passwort: Jeder mit dem Stick sieht Fragen, Bilder und Video.");
  if (imgSt.length && !C.shuffle) tips.push("„Bilder bei jedem Start mischen“ einschalten (Schritt Stationen).");
  const ends = levelEnds();
  ends.forEach((e, k) => { const cnt = e - (k ? ends[k - 1] : 0); if (cnt === 1) tips.push(`Ebene ${k + 1} besteht nur aus einer Station und ist schnell geknackt.`); });
  if (!tips.length) good.push("Keine Schwachstellen gefunden.");
  return h("div", { class: "panel", style: "background:var(--panel2)" },
    h("h3", {}, "Sicherheits-Check"),
    tips.length ? h("ul", { class: "coach" }, tips.map((t) => h("li", {}, t))) : msg("ok", good[0]),
    h("button", { class: "link small", onclick: () => showGuide(0) }, "▶ So wird dein Rätsel sicher (Erklärung)"));
}

// --- Schritt 4: Stärke ---
function meter(bits, rating) {
  const pct = Math.min(100, bits / 100 * 100);
  const color = bits < 40 ? "var(--bad)" : bits < 60 ? "var(--warn)" : "var(--ok)";
  return h("div", {}, h("div", { class: "meter" }, h("div", { style: `width:${pct}%;background:${color}` })),
    h("div", { class: "small" }, `${Math.round(bits)} Bit – ${rating}`));
}

async function viewStrength() {
  const ends = levelEnds();
  const s = await invoke("strength", { stations: C.stations.map(toReq), levels: ends.length ? ends : null, password: C.password, optional: optionalReq().optional, optionalMiss: optionalReq().miss });
  const problems = await stationProblems();
  const oi = optionalInfo();
  const labels = C.stations.map((st, i) => `Station ${i + 1}: ${st.type === "question" ? "Frage" : stationTitle(st)}${oi.n >= 2 && st.optional ? " (Kann-Station)" : ""}`);
  return h("div", { class: "panel" },
    h("h2", {}, "Wie sicher ist das Rätsel?"),
    problemsBox(problems),
    h("p", { class: "muted" }, "Grobe Schätzung. Wer den Stick kopiert, kann am PC beliebig oft raten. Jeder Versuch kostet etwa eine Sekunde; 60 Bit entsprechen Milliarden Jahren Rechenzeit."),
    ends.length ? h("p", { class: "small" }, "Ganzes Rätsel (oberste Ebene):") : null,
    oi.n >= 2 ? h("p", { class: "small" }, `Mit Kann-Stationen (${oi.need} von ${oi.n}) gerechnet: Es zählen die Pflicht-Stationen und nur die schwächsten Kann-Stationen, die reichen.`) : null,
    h("h3", {}, "Gegen Fremde"), meter(s.strangers_bits, s.strangers_rating),
    h("h3", { style: "margin-top:14px" }, "Gegen Leute, die dich gut kennen"), meter(s.acquaintances_bits, s.acquaintances_rating),
    s.acquaintances_bits < 50 ? msg("warn", "Gegen Bekannte ist das Rätsel eher schwach. Mehr Stationen oder Bild-Stationen mit vielen Bildern helfen am meisten.") : null,
    ends.length ? h("div", { style: "margin-top:16px" }, h("h3", {}, "Je Ebene"),
      h("p", { class: "muted small" }, "Jede Ebene zählt nur ihre eigenen Stationen – wer die Ebenen darunter schon gelöst hat, muss nur noch diese knacken."),
      s.levels.map((l, k) => h("div", { class: "panel", style: "background:var(--panel2);padding:10px 14px" },
        h("b", {}, `Ebene ${k + 1}`, h("span", { class: "muted small" }, (ends[k] - (k ? ends[k - 1] : 0) === 1 ? ` (Station ${ends[k]})` : ` (Stationen ${(k ? ends[k - 1] : 0) + 1}–${ends[k]})`))),
        h("div", { class: "small muted" }, "Gegen Fremde"), meter(l.strangers_bits, l.strangers_rating),
        h("div", { class: "small muted" }, "Gegen Bekannte"), meter(l.acquaintances_bits, l.acquaintances_rating),
        l.acquaintances_bits < 30 ? bubbles([["-", "Diese Ebene ist für sich allein schwach. Hier nur weniger wichtige Daten ablegen oder Stationen ergänzen."]]) : null))) : null,
    h("h3", { style: "margin-top:16px" }, "Start-Passwort"),
    C.password.trim()
      ? h("p", { class: "small" }, `Gesetzt (grob ~${Math.round(s.password_bits)} Bit). Zusätzliche Hürde vor dem Rätsel; oben nicht eingerechnet.`)
      : msg("warn", "Kein Start-Passwort: Wer den Stick startet, sieht Video, Bilder und Fragen. Auf dem Stick selbst sind sie trotzdem verschlüsselt."),
    h("details", { style: "margin-top:12px" }, h("summary", { class: "muted" }, "Einzelwerte"),
      h("ul", {}, s.per_station.map((b, i) => h("li", {}, `${labels[i]}: ~${b.toFixed(1)} Bit`)))),
    coachTips(),
    navButtons(!problems.length, "Weiter zum Schreiben →"));
}

// --- Schritt 5: Schreiben ---
const fillBytes = () => (C.fillOn ? Math.round(C.fillGb * 1e9) : 0);
function fillPanel() {
  const sizes = [1, 4, 8];
  const custom = !sizes.includes(C.fillGb) || C.fillCustom;
  return h("div", { class: "panel", style: "background:var(--panel2)" },
    h("h3", {}, "Stick auffüllen"),
    h("label", { class: "check" }, h("input", { type: "checkbox", checked: C.fillOn, onchange: (e) => { C.fillOn = e.target.checked; renderCreator(); } }),
      "Belegten Platz verstecken"),
    C.fillOn ? h("div", {},
      h("div", { class: "row", style: "margin-top:6px" }, h("span", {}, "Gesamtgröße:"),
        sizes.map((g) => h("button", { class: !custom && C.fillGb === g ? "primary" : "", onclick: () => { C.fillGb = g; C.fillCustom = false; renderCreator(); } }, `${g} GB`)),
        h("button", { class: custom ? "primary" : "", onclick: () => { C.fillCustom = true; renderCreator(); } }, "Andere"),
        custom ? h("input", { type: "text", value: String(C.fillGb).replace(".", ","), style: "width:80px",
          oninput: (e) => { C.fillGb = parseFloat(e.target.value.replace(",", ".")) || 0; } }) : null,
        custom ? h("span", {}, "GB") : null),
      h("p", { class: "muted small", style: "margin-top:6px" }, "Etwas weniger wählen, als auf dem Stick frei ist. Das Schreiben dauert je GB etwa eine Minute (abhängig vom Stick). Jede Ebene und der Scheintresor bekommen ein festes, gleich großes Stück; mehr passt später nicht hinein."),
      bubbles([["+", "Man sieht nicht, wie viele Daten wirklich auf dem Stick liegen."],
        ["+", "Beim Sperren werden zufällige Blöcke neu geschrieben (Rauschen), auf Wunsch alle („Auffrischen“)."],
        ["-", "Gegen den Vergleich zweier Kopien hilft das nur bei Leuten ohne Start-Passwort."]])) : null);
}
function printCode(code) {
  document.getElementById("print-area").replaceChildren(
    h("h1", {}, "riddle-vault – Notfall-Code"),
    h("p", {}, "Titel: " + C.title),
    h("p", {}, "Mit diesem Code lässt sich der Stick ohne Rätsel öffnen. Sicher aufbewahren und nicht auf dem Stick speichern."),
    h("div", { class: "code" }, code),
    h("p", {}, "Erstellt am " + new Date().toLocaleDateString("de-DE")));
  window.print();
}

function formatNote() {
  return h("div", { class: "msg info" },
    h("strong", {}, "Schutz vor Formatieren: "),
    "Formatieren lässt sich per Software nicht verhindern. Wer den Stick formatiert, kommt nicht an die Daten, zerstört sie aber. ",
    "Empfehlung: einen Stick mit Hardware-Schreibschutzschalter verwenden. ",
    "Optional: eine Kopie des Stick-Inhalts (bleibt verschlüsselt) an einem zweiten Ort aufbewahren.");
}

async function viewWrite() {
  const problems = C.result || C.creating ? [] : await stationProblems();
  if (!C.result && !C.creating && decoyProblem()) problems.push([-1, decoyProblem()]);
  if (!C.result && !C.creating && C.fillOn && !(C.fillGb > 0 && C.fillGb <= 500)) problems.push([-1, "Bitte eine Größe zum Auffüllen zwischen 0 und 500 GB eintragen."]);
  if (C.result) {
    return h("div", { class: "panel" },
      h("h2", {}, "Fertig! Der Stick ist verschlüsselt."),
      msg("warn", "Notfall-Code jetzt ausdrucken oder abschreiben. Er wird nirgends gespeichert und kann nicht wiederhergestellt werden."),
      h("div", { class: "code" }, C.result.recovery_code),
      h("div", { class: "row" }, h("button", { class: "primary", onclick: () => printCode(C.result.recovery_code) }, "Notfall-Code drucken")),
      h("p", { class: "muted small", style: "margin-top:14px" },
        C.result.launchers.length ? "Startprogramme auf dem Stick: " + C.result.launchers.join(", ") : "Hinweis: Es wurde kein Startprogramm kopiert."),
      h("p", { class: "muted small" }, "Dateien legst du in den Tresor, indem du den Stick öffnest und das Rätsel löst. Sie landen in der höchsten Ebene, die du gerade gelöst hast; für Ebene 1 also die späteren Stationen absichtlich falsch beantworten."),
      formatNote(),
      h("div", { class: "row" }, h("button", { onclick: async () => {
        try { await invoke("open_stick", { path: C.target }); startStick(); } catch (e) { alertErr(e); }
      } }, "Stick jetzt öffnen und testen")));
  }
  if (C.creating) {
    return h("div", { class: "panel" }, h("h2", {}, "Stick wird geschrieben …"),
      h("p", { id: "pstep" }, C.progress.step),
      h("div", { class: "progress" }, h("div", { id: "pbar", style: `width:${C.progress.pct * 100}%` })),
      C.fillOn ? h("button", { style: "margin-top:12px", onclick: () => invoke("task_cancel") }, "Auffüllen abbrechen") : null);
  }
  return h("div", { class: "panel" },
    h("h2", {}, "Alles bereit"),
    h("ul", {},
      h("li", {}, "Ziel: ", h("code", {}, C.target)),
      h("li", {}, `${C.stations.length} Stationen` + (levelEnds().length ? `, ${levelEnds().length} Ebenen` : "")),
      h("li", {}, C.videos.length ? `Intro mit ${C.videos.length === 1 ? "einem Video" : C.videos.length + " Videos"} (verschlüsselt)` : "Intro ohne Video"),
      C.two.on ? h("li", {}, C.two.sticks ? "Zu zweit öffnen mit zwei Sticks" : "Zu zweit öffnen mit einem Stick") : null,
      C.password.trim() ? h("li", {}, "Start-Passwort gesetzt") : h("li", { style: "color:var(--bad)" }, "Start-Passwort leer — Fragen, Titel und Aufbau sind für jeden lesbar"),
      h("li", {}, decoyDoc().on ? "Mit Scheintresor" + (C.decoy.stageOn ? ` und Schein-Rätsel („${decoyStage().name.trim()}“)` : "") : "Ohne Scheintresor (falsche Antworten: Fehlermeldung)")),
    h("div", { class: "panel", style: "background:var(--panel2)" },
      h("h3", {}, "Versuche"),
      h("label", { class: "check" }, h("input", { type: "checkbox", checked: C.limitOn, onchange: (e) => { C.limitOn = e.target.checked; renderCreator(); } }), "Anzahl der Versuche begrenzen"),
      C.limitOn ? h("div", { class: "row", style: "margin-top:6px" }, h("span", {}, "Erlaubte Versuche:"),
        h("input", { type: "text", value: String(C.limitMax), style: "width:90px", oninput: (e) => C.limitMax = parseInt(e.target.value, 10) || 0 })) : null,
      C.limitOn ? h("p", { class: "muted small", style: "margin-top:6px" }, decoyDoc().on
        ? "Gezählt wird unsichtbar. Sind alle Versuche verbraucht, öffnet sich nur noch der Scheintresor, auch bei richtigen Antworten. Zurück geht es mit dem Notfall-Code."
        : "Sind alle Versuche verbraucht, ist das Rätsel gesperrt. Öffnen geht dann nur noch mit dem Notfall-Code, danach zählen die Versuche neu.") : null,
      bubbles([C.limitOn ? ["+", "Hilft gegen Leute, die am Stick herumprobieren."] : ["-", "Unbegrenzte Versuche: Man kann beliebig oft raten."],
        ["-", "Wer den Stick vorher kopiert, umgeht jedes Limit."]])),
    fillPanel(),
    msg("warn", "Merke dir die Antworten gut. Ohne Rätsel-Lösung oder Notfall-Code sind die Daten nicht wiederherstellbar."),
    formatNote(),
    C.error ? msg("err", C.error) : null,
    problemsBox(problems),
    h("div", { class: "row spread" },
      h("button", { onclick: () => { C.step--; renderCreator(); } }, "← Zurück"),
      h("button", { class: "primary", disabled: problems.length > 0, onclick: async () => {
        if (C.limitOn && !(C.limitMax >= 1 && C.limitMax <= 999)) { C.error = "Bitte eine Versuchsanzahl zwischen 1 und 999 eintragen."; return renderCreator(); }
        if (!C.password.trim()) {
          const go = await modal("Ohne Start-Passwort schreiben?", h("div", {},
            h("p", {}, "Ohne Start-Passwort kann jeder, der den Stick findet, die Fragen, den Titel und den Aufbau lesen – ganz ohne das Rätsel zu lösen. Die eigentlichen Daten bleiben verschlüsselt."),
            h("p", {}, "Für wertvolle Inhalte lieber ein Passwort setzen.")),
            [{ label: "Passwort setzen", cls: "primary", value: () => "set" }, { label: "Trotzdem ohne Passwort", cls: "danger", value: () => "go" }]);
          if (go !== "go") { C.step = 1; return renderCreator(); }
        }
        C.creating = true; C.error = null; renderCreator();
        try {
          C.result = await invoke("create_stick", { req: {
            target: C.target, title: C.title, intro_text: C.introText, video: null, videos: C.videos, password: C.password, stations: C.stations.map(toReq),
            attempts: C.limitOn ? { max: C.limitMax, on_exhausted: "lock" } : null, levels: levelEnds(), optional: optionalReq().optional, optional_miss: optionalReq().miss, two: twoReq(), shuffle_images: C.shuffle, decoy: decoyReq(), fill_bytes: fillBytes() } });
        } catch (e) { C.error = errText(e); }
        C.creating = false; renderCreator();
      } }, "Stick jetzt schreiben")));
}

function alertErr(e) { modal("Fehler", h("p", {}, errText(e)), [{ label: "OK", cls: "primary", value: () => 0 }]); }

listen("create-progress", (p) => {
  C.progress = p;
  const s = document.getElementById("pstep"), b = document.getElementById("pbar");
  if (s) s.textContent = p.step;
  if (b) b.style.width = (p.pct * 100) + "%";
});

// =====================================================================
//                               STICK
// =====================================================================

const S = { phase: "intro", intro: null, stations: null, levels: [], open: [], level: 0, fsLevel: 0,
  inputs: [], cur: 0, busy: false, error: null, cwd: "/", files: [], sel: new Set(), fsProgress: null, total: 0 };

// Stationen der Ebene, die gerade gelöst wird: von Ende der höchsten offenen Ebene bis Ende von S.level.
function levelRange() {
  let hi = -1; S.open.forEach((o, k) => { if (o) hi = k; });
  return [hi >= 0 ? S.levels[hi] : 0, S.levels[S.level]];
}
const firstClosed = () => S.open.findIndex((o) => !o);
async function refreshLevels() {
  // Verborgene Ebenen: nach außen gibt es nur „das Rätsel“.
  if (S.hidden) { S.open = [false]; return; }
  S.open = await invoke("stick_levels").catch(() => S.levels.map(() => false));
}
async function showOpened() {
  if (S.hidden) { S.areas = await invoke("stick_areas"); S.decoyView = false; } else await refreshLevels();
  if (S.hidden && S.areas.stage && !S.stage) return startStage(S.areas.stage);
  S.phase = "files"; S.cwd = "/"; S.sel.clear();
}
// Schein-Rätsel: gleiche Oberfläche wie das echte, aber es wird nichts geprüft. Danach kommt der Scheintresor.
function startStage(stage) {
  S.stage = stage;
  S.stations = stage.stations.map((st) => ({ hint: "", ...st }));
  S.order = S.stations.map((st) => (st.type === "choice" ? shuffled(st.options.length) : null));
  S.levels = [S.stations.length]; S.level = 0; S.two = null;
  resetInputs();
  S.handover = true; S.unlockMsg = null; S.phase = "riddle";
}
// Läuft so lange und so schrittweise wie die echte Prüfung davor.
async function playCheck() {
  const n = Math.max(1, S.checkSteps || 1), ms = Math.min(60000, Math.max(1500, S.checkMs || 0));
  for (let i = 1; i <= n; i++) { await new Promise((ok) => setTimeout(ok, ms / n)); showCheck({ done: i, total: n }); }
}
function startLevel(k) { S.level = k; S.cur = levelRange()[0]; S.unlockMsg = null; S.phase = "riddle"; renderStick(); }

async function startStick() {
  S.stage = null; S.unlockMsg = null;
  S.error = null; S.stations = null; S.intro = null;
  // Zuerst immer das Start-Passwort (neue Sticks). Alte Sticks ohne Passwort gehen direkt weiter.
  S.gate = await invoke("stick_gate").catch(() => ({ sealed: false, open: false, title: "" }));
  if (S.gate.sealed && !S.gate.open) { S.phase = "gate"; S.gateMsg = null; return renderStick(); }
  await loadStickContent();
}

// Zufällige Reihenfolge der Zahlen 0..n-1
function shuffled(n) {
  const o = Array.from({ length: n }, (_, i) => i);
  for (let i = n - 1; i > 0; i--) { const j = crypto.getRandomValues(new Uint32Array(1))[0] % (i + 1); [o[i], o[j]] = [o[j], o[i]]; }
  return o;
}

// Alle Antworten leeren und wieder bei Person 1 anfangen.
function resetInputs() {
  S.inputs = S.stations.map((st) =>
    st.type === "image_sequence" ? { type: st.type, selection: [] } :
    st.type === "image_point" || st.type === "image_radius" ? { type: "image_point", point: null } :
    st.type === "choice" ? { type: st.type, selection: [] } :
    st.type === "geo_point" ? { type: st.type, point: null, view: { ...MAP_DEFAULT, ...(st.view || {}) } } :
    st.type === "places" ? { type: "places", marks: [], view: { ...MAP_DEFAULT, ...(st.view || {}) } } :
    st.type === "match" ? { type: "match", sel: 0, pairs: st.left.map(() => null), points: st.left.map(() => null) } :
    st.type === "melody" ? { type: "melody", rec: {} } : st.type === "rhythm" ? { type: "rhythm", rec: {} } : { type: "question", text: "" });
  S.stations.forEach((st, i) => { if (st.type === "match") S.inputs[i].order = S.order[i]; });
  S.openSt = null; S.turn = 1; S.handover = false; S.second = null; S.secondName = ""; S.peek = false;
}

async function loadStickContent() {
  S.phase = "intro"; S.error = null;
  mount(h("div", { class: "center muted" }, "Lade …"));
  S.intro = await invoke("stick_intro").catch((e) => { S.error = errText(e); return {}; });
  S.attempts = await invoke("stick_attempts").catch(() => null);
  renderStick();
  const view = await invoke("stick_riddle").catch((e) => { S.error = errText(e); return { stations: [], levels: [0] }; });
  S.stations = view.stations; S.levels = view.levels; S.hidden = !!view.hidden;
  S.two = view.two || null;
  S.stage = null;
  // Bei jedem Start neue Reihenfolge der Bilder (falls beim Erstellen gewählt).
  S.order = S.stations.map((st) => {
    if (st.type === "match") return shuffled(st.right.length);
    if (st.type !== "image_sequence" && st.type !== "choice") return null;
    const n = (st.images || st.options).length;
    return view.shuffle || st.type === "choice" ? shuffled(n) : Array.from({ length: n }, (_, i) => i);
  });
  await refreshLevels();
  const note = document.getElementById("levelnote");
  if (note) note.replaceChildren(...levelNote());
  resetInputs();
}

function renderStick() {
  if (S.phase === "gate") return mount(viewGate());
  if (S.phase === "intro") return mount(viewIntroScreen());
  if (S.phase === "riddle") return viewRiddle().then((v) => {
    // Beim Neuzeichnen an derselben Stelle bleiben
    const y = window.scrollY, inner = document.querySelector(".sheet")?.scrollTop || 0;
    mount(v); window.scrollTo(0, y);
    const sheet = document.querySelector(".sheet"); if (sheet) sheet.scrollTop = inner;
  });
  if (S.phase === "recovery") return mount(viewRecovery());
  if (S.phase === "files") return viewFiles().then((v) => mount(shell("files", v)));
}

function viewGate() {
  const g = S.gate || {};
  const inp = h("input", { type: "password", autocomplete: "off", placeholder: "Passwort", style: "font-size:18px;max-width:360px" });
  const out = h("div", {}, S.gateMsg);
  const go = h("button", { class: "primary", style: "font-size:17px;padding:12px 26px", onclick: async () => {
    go.disabled = true; inp.disabled = true;
    out.replaceChildren(h("p", { class: "muted" }, "Prüfe Passwort …"));
    try {
      const ok = await invoke("stick_gate_open", { password: inp.value });
      if (ok) { S.gateMsg = null; return loadStickContent(); }
      out.replaceChildren(msg("err", "Das Passwort stimmt nicht."));
    } catch (e) { out.replaceChildren(msg("err", errText(e))); }
    go.disabled = false; inp.disabled = false; inp.select(); inp.focus();
  } }, "Weiter");
  inp.addEventListener("keydown", (e) => { if (e.key === "Enter" && !go.disabled) go.click(); });
  setTimeout(() => inp.focus(), 0);
  return h("div", { class: "wrap intro" },
    h("h1", { style: "font-size:32px;margin-top:20px" }, g.title || "riddle-vault"),
    h("div", { class: "panel", style: "text-align:center" },
      h("p", {}, "Bitte das Passwort eingeben."),
      h("div", { class: "row", style: "justify-content:center" }, inp),
      h("div", { class: "row", style: "justify-content:center;margin-top:12px" }, go),
      out),
    h("p", { style: "margin-top:30px" }, h("button", { class: "link small", onclick: () => { S.phase = "recovery"; renderStick(); } }, "Notfall-Code verwenden")));
}

// Mehrere Intro-Videos nacheinander: nach dem Ende startet das nächste.
function videoPlayer(paths) {
  if (!paths.length) return null;
  let k = 0;
  const v = h("video", { controls: true, autoplay: true, playsinline: true });
  const load = (j) => {
    k = j; v.dataset.direct = "1"; v.src = T.core.convertFileSrc(paths[k]);
  };
  // Unter Linux kann der Videospieler das Asset-Protokoll nicht lesen: dann einmal über den Arbeitsspeicher.
  v.addEventListener("error", async () => {
    if (!v.dataset.direct) return;
    delete v.dataset.direct;
    const want = k;
    try {
      const blob = await (await fetch(T.core.convertFileSrc(paths[want]))).blob();
      if (want !== k || !v.isConnected) return;
      if (v.blobUrl) URL.revokeObjectURL(v.blobUrl);
      v.src = v.blobUrl = URL.createObjectURL(blob);
      v.play().catch(() => {});
    } catch { /* bleibt beim Fehler des Videospielers */ }
  });
  load(0);
  if (paths.length === 1) return v;
  const label = h("span", { class: "muted small" });
  const nav = h("div", { class: "row", style: "justify-content:center" });
  const show = (j) => {
    load(j); v.play().catch(() => {});
    label.textContent = `Video ${k + 1} von ${paths.length}`;
    nav.replaceChildren(
      h("button", { disabled: k === 0, onclick: () => show(k - 1) }, "← voriges"), label,
      h("button", { disabled: k === paths.length - 1, onclick: () => show(k + 1) }, "nächstes →"));
  };
  v.addEventListener("ended", () => { if (k < paths.length - 1) show(k + 1); });
  label.textContent = `Video 1 von ${paths.length}`;
  nav.replaceChildren(h("button", { disabled: true }, "← voriges"), label, h("button", { onclick: () => show(1) }, "nächstes →"));
  return h("div", {}, v, nav);
}

function viewIntroScreen() {
  const i = S.intro || {};
  return h("div", { class: "wrap intro" },
    h("h1", { style: "font-size:32px;margin-top:20px" }, i.title || "riddle-vault"),
    videoPlayer(i.video_paths && i.video_paths.length ? i.video_paths : i.video_path ? [i.video_path] : []),
    i.text ? h("div", { class: "text" }, i.text) : null,
    attemptsNote(),
    h("div", { id: "levelnote" }, levelNote()),
    h("div", { class: "row", style: "justify-content:center" },
      h("button", { class: "primary", style: "font-size:17px;padding:12px 26px", disabled: S.attempts && (S.attempts.state === "locked" || S.attempts.state === "wiped"), onclick: () => startLevel(Math.max(0, firstClosed())) }, "Rätsel starten")),
    h("p", { style: "margin-top:30px" }, h("button", { class: "link small", onclick: () => { S.phase = "recovery"; renderStick(); } }, "Notfall-Code verwenden")));
}

function levelNote() {
  return S.levels.length > 1 ? [h("p", { class: "muted" }, `Dieser Stick hat ${S.levels.length} Ebenen. Jede gelöste Ebene öffnet weitere Daten.`)] : [];
}

function attemptsNote() {
  const a = S.attempts;
  if (!a || a.state === "unlimited") return null;
  if (a.state === "remaining") return h("p", { class: "muted" }, `Noch ${a.left} von ${a.max} Versuchen.`);
  if (a.state === "locked") return msg("err", "Alle Versuche sind verbraucht. Das Rätsel ist gesperrt – öffnen nur noch mit dem Notfall-Code.");
  return msg("err", "Das Rätsel ist nicht mehr verfügbar – öffnen nur noch mit dem Notfall-Code.");
}

function answered(st, inp) {
  if (st.type === "image_sequence") return inp.selection.length === st.pick;
  if (st.type === "image_point" || st.type === "geo_point" || st.type === "image_radius") return !!inp.point;
  if (st.type === "places") return inp.marks.length >= st.need;
  if (st.type === "match") return (st.map ? inp.points : inp.pairs).filter((x) => x != null).length >= st.need;
  if (st.type === "melody") return ((inp.rec || {}).notes || []).length === st.notes;
  if (st.type === "rhythm") return ((inp.rec || {}).taps || []).length === st.taps;
  if (st.type === "choice") return st.pick ? inp.selection.length === st.pick : inp.selection.length > 0;
  return inp.text.trim().length > 0;
}

// Stationen, die jetzt dran sind (bei „Zu zweit“ nur die der aktuellen Person).
function turnStations() {
  const [from, to] = levelRange();
  const all = Array.from({ length: to - from }, (_, i) => from + i);
  return S.two ? all.filter((i) => S.two.owner[i] === S.turn) : all;
}

const KINDS = {
  question: ["Frage", '<path d="M4 5h16v11H9l-5 4z"/><path d="M10 9a2 2 0 1 1 2.7 2c-.5.2-.7.6-.7 1.2M12 14v.01"/>'],
  choice: ["Auswahl", '<path d="m4 6 1.5 1.5L8 5M4 12l1.5 1.5L8 11M4 18l1.5 1.5L8 17M11 6h9M11 12h9M11 18h9"/>'],
  image_sequence: ["Bilder", '<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="9" cy="10" r="2"/><path d="m4 18 5-4 3 2 4-5 4 5"/>'],
  image_point: ["Bildstelle", '<circle cx="12" cy="12" r="8"/><circle cx="12" cy="12" r="2"/><path d="M12 2v4M12 18v4M2 12h4M18 12h4"/>'],
  places: ["Ort", '<path d="M12 21s-7-6-7-11a7 7 0 0 1 14 0c0 5-7 11-7 11z"/><circle cx="12" cy="10" r="2.5"/>'],
  match: ["Zuordnen", '<circle cx="5" cy="7" r="2"/><circle cx="19" cy="17" r="2"/><circle cx="5" cy="17" r="2"/><circle cx="19" cy="7" r="2"/><path d="M7 7c6 0 4 10 10 10M7 17c6 0 4-10 10-10"/>'],
  melody: ["Melodie", '<circle cx="7" cy="18" r="3"/><circle cx="18" cy="16" r="3"/><path d="M10 18V6l11-2v12"/>'],
  rhythm: ["Rhythmus", '<path d="M4 9v6M8 5v14M12 9v6M16 4v16M20 9v6"/>'],
};
KINDS.image_radius = KINDS.geo_point = KINDS.places;
// Nur feste Zeichnungen, nie Inhalte vom Stick.
const svg = (markup) => { const t = document.createElement("template"); t.innerHTML = markup; return t.content.firstChild; };
const icon = (paths) => svg(`<svg class="ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">${paths}</svg>`);
const cube = () => svg(`<svg class="cube" viewBox="0 0 200 215" fill="none"><g stroke="#a7f3d0" stroke-width="1.2"><path d="M100 8 186 56v102l-86 50-86-50V56z" fill="rgba(52,211,153,.07)"/><path d="M14 56l86 48 86-48M100 104v104" opacity=".8"/></g><g stroke="#34d399" stroke-width="2" fill="rgba(52,211,153,.12)">${[60, 90, 120, 150].map((y) => `<ellipse cx="100" cy="${y}" rx="40" ry="13"/><path d="M60 ${y}v14M140 ${y}v14"/>`).join("")}</g><circle class="ring" cx="100" cy="108" r="72" stroke="#34d399" stroke-dasharray="30 14 6 14" opacity=".7"/><g transform="translate(78 92)"><rect y="18" width="44" height="34" rx="6" fill="#34d399"/><path d="M9 18v-6a13 13 0 0 1 26 0v6" stroke="#34d399" stroke-width="6"/><circle cx="22" cy="33" r="5" fill="#04231a"/></g></svg>`);

// Rahmen mit Kopfzeile und Seitenleiste
function shell(area, content) {
  const open = area === "files";
  const nav = (label, on, paths) => h("div", { class: "nav" + (on ? " on" : "") }, icon(paths), label);
  return h("div", { class: "shell" },
    h("header", {}, icon('<path d="M12 2 4 5v6c0 5 3.5 9 8 11 4.5-2 8-6 8-11V5z"/><path d="m8.5 12 2.5 2.5 4.5-5"/>'),
      h("div", {}, h("b", {}, (S.intro && S.intro.title) || "riddle-vault"), h("small", {}, "RÄTSEL-TRESOR")),
      h("span", { class: "status" }, open ? "● TRESOR OFFEN" : "● TRESOR GESPERRT")),
    h("div", { class: "shell-body" },
      h("aside", {}, h("h4", {}, "BEREICHE"),
        nav("Rätsel", !open, KINDS.choice[1]),
        nav("Daten-Tresor", open, '<ellipse cx="12" cy="6" rx="8" ry="3"/><path d="M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>')),
      h("div", { class: "shell-main" }, content)));
}

// Inhalt einer geöffneten Kachel
function stationBody(idx) {
  const st = S.stations[idx], inp = S.inputs[idx];
  S.cur = idx;
  let body;
  if (st.type === "image_sequence") {
    body = h("div", {},
      st.text ? h("h2", {}, st.text) : null,
      h("p", {}, st.ordered ? `Wähle ${st.pick} Bilder in der richtigen Reihenfolge.` : `Wähle die ${st.pick} richtigen Bilder.`),
      imagePicker({ images: st.images, selection: inp.selection, ordered: st.ordered, order: S.order && S.order[S.cur],
        onToggle: (i) => { const p = inp.selection.indexOf(i);
          if (p >= 0) inp.selection.splice(p, 1); else if (inp.selection.length < st.pick) inp.selection.push(i);
          renderStick(); } }));
  } else if (st.type === "image_point") {
    body = h("div", {}, st.text ? h("h2", {}, st.text) : null, h("p", {}, "Tippe die richtige Stelle an."),
      pointPicker({ src: st.image, cols: st.cols, rows: st.rows, point: inp.point, showGrid: false, onPick: (p) => { inp.point = p; renderStick(); } }));
  } else if (st.type === "image_radius") {
    body = h("div", {}, h("h2", {}, st.text || "Wo ist es?"),
      h("p", { class: "muted small" }, "Klicke den richtigen Ort im Bild an."),
      pointPicker({ src: st.image, cols: 1, rows: 1, point: inp.point, showGrid: false, onPick: (p) => { inp.point = p; renderStick(); } }));
  } else if (st.type === "choice") {
    const order = (S.order && S.order[S.cur]) || st.options.map((_, i) => i);
    body = h("div", {}, h("h2", {}, st.text),
      h("p", { class: "muted small" }, st.pick ? `Wähle ${st.pick === 1 ? "die richtige Antwort" : `die ${st.pick} richtigen Antworten`}.` : "Wähle alle richtigen Antworten. Wie viele es sind, wird nicht verraten."),
      h("div", { class: "choices" }, order.map((i) => h("button", {
        class: "choice" + (inp.selection.includes(i) ? " on" : ""),
        onclick: () => { const p = inp.selection.indexOf(i);
          if (p >= 0) inp.selection.splice(p, 1);
          else if (st.pick === 1) inp.selection.splice(0, 1, i);
          else if (!st.pick || inp.selection.length < st.pick) inp.selection.push(i);
          renderStick(); } }, st.options[i]))));
  } else if (st.type === "places") {
    const full = inp.marks.length >= st.count;
    const add = (p) => { if (inp.marks.length < st.count) { inp.marks.push(st.image ? [p.x, p.y] : [p.lat, p.lon]); renderStick(); } };
    const names = st.labels.map((l, i) => l || `Ort ${i + 1}`);
    const marks = inp.marks.map(([a, b], i) => st.image ? { x: a, y: b, r: 0, n: i + 1 } : { lat: a, lon: b, radius: 0, n: i + 1 });
    body = h("div", {}, h("h2", {}, st.text || "Ortsrätsel"),
      h("p", {}, st.count === 1 ? "Markiere den richtigen Ort." : `Markiere die gesuchten Orte. Mindestens ${st.need} von ${st.count} müssen stimmen. Die Reihenfolge der Markierungen ist egal.`),
      st.labels.some(Boolean) ? h("p", { class: "muted" }, "Gesucht: " + names.join(" · ")) : null,
      st.image ? imageMarks({ src: st.image, marks, onPick: add })
        : geoMap({ view: inp.view, marks, onPick: add, onCenter: full ? null : (p) => add(p), centerLabel: "Hier markieren" }),
      h("div", { class: "row", style: "margin-top:8px" },
        h("span", { class: "muted small" }, `${inp.marks.length} von ${st.count} Markierungen gesetzt` + (full ? " (Maximum)" : "")),
        inp.marks.map((_, i) => h("button", { class: "small", onclick: () => { inp.marks.splice(i, 1); renderStick(); } }, h("span", { class: "place-num", style: `background:${placeColor(i)};width:18px;height:18px;font-size:11px` }, String(i + 1)), " entfernen")),
        inp.marks.length ? h("button", { class: "link small", onclick: () => { inp.marks.length = 0; renderStick(); } }, "alle löschen") : null),
      !st.image ? h("p", { class: "muted small" }, "Die Karte braucht Internet.") : null);
  } else if (st.type === "match") {
    body = matchSolver(st, inp);
  } else if (st.type === "melody" || st.type === "rhythm") {
    const mel = st.type === "melody";
    body = h("div", {}, h("h2", {}, st.text || (mel ? "Sing oder summe die Melodie" : "Klopfe den Rhythmus")),
      h("p", {}, mel ? `Sing oder summe die Melodie am Stück (${st.notes} Töne). Tonart und Tempo sind egal.` : `Klopfe den Rhythmus (${st.taps} Schläge). Das Tempo ist egal.`),
      (mel ? melodyRecorder : rhythmRecorder)({ rec: inp.rec, max: mel ? st.notes : st.taps, onChange: () => {} }));
  } else if (st.type === "geo_point") {
    body = h("div", {}, h("h2", {}, st.text || "Wo ist es?"),
      h("p", { class: "muted small" }, "Suche oder verschiebe die Karte, zoome hinein und klicke den richtigen Ort an. Braucht Internet."),
      geoMap({ view: inp.view, point: inp.point, radius: 0, onPick: (p) => { inp.point = p; renderStick(); } }));
  } else {
    const chips = h("div", { class: "chips" });
    const ta = h("textarea", { placeholder: "Antworte in normalen Worten …", autocomplete: "off", spellcheck: "false", class: S.peek ? "" : "secret" }, inp.text);
    const update = async () => {
      const ws = await invoke("analyze_answer", { text: ta.value });
      chips.replaceChildren(...(ws.length ? [h("span", { class: "muted small" }, "erkannt:")] : []), ...ws.map((w) => h("span", { class: "chip" }, w)));
    };
    ta.addEventListener("input", () => { inp.text = ta.value; update(); });
    setTimeout(() => { ta.focus(); update(); }, 0);
    chips.hidden = !S.peek;
    body = h("div", {}, h("h2", {}, st.text), ta,
      h("label", { class: "check small" }, h("input", { type: "checkbox", checked: S.peek, onchange: (e) => { S.peek = e.target.checked; renderStick(); } }), "Eingabe anzeigen"),
      chips,
      h("p", { class: "muted small", style: "margin-top:8px" }, "Kurze Antworten funktionieren am besten."));
  }
  return body;
}

function closeStation() { S.openSt = null; renderStick(); }
document.addEventListener("keydown", (e) => { if (e.key === "Escape" && S.phase === "riddle" && S.openSt != null) closeStation(); });

function stationSheet(list) {
  const i = S.openSt, st = S.stations[i], pos = list.indexOf(i), next = list[pos + 1];
  const grow = S.grow; S.grow = false;
  return h("div", { class: "veil", onclick: (e) => { if (e.target.classList.contains("veil")) closeStation(); } },
    h("div", { class: "sheet" + (grow ? " grow" : ""), role: "dialog" },
      h("div", { class: "muted small" }, `Station ${pos + 1} von ${list.length}`),
      st.hint ? h("p", { class: "muted" }, "Hinweis: " + st.hint) : null,
      stationBody(i),
      h("div", { class: "row spread", style: "margin-top:16px" },
        h("button", { class: "to-overview", onclick: closeStation }, "Zur Übersicht"),
        h("button", { class: "primary apply", onclick: () => { if (next == null) return closeStation(); S.openSt = next; S.grow = true; renderStick(); } },
          next == null ? "Übernehmen" : "Übernehmen und weiter →"))));
}

async function viewRiddle() {
  if (!S.stations) return h("div", { class: "center muted" }, "Lade Rätsel …");
  if (S.error) return h("div", { class: "wrap" }, msg("err", S.error));
  const [from] = levelRange();
  const multi = S.levels.length > 1;
  if (S.handover && S.stage) return shell("riddle", h("div", { class: "panel hero-text", style: "text-align:center" }, cube(),
    h("h2", {}, `Weiter geht es mit ${S.stage.name}`), h("p", { class: "muted" }, S.stage.text || "Der erste Teil liegt hinter dir. Beantworte jetzt noch die Fragen zu dieser Person."),
    h("button", { class: "primary", onclick: () => { S.handover = false; renderStick(); } }, "Weiter")));
  if (S.handover) return shell("riddle", h("div", { class: "panel hero-text", style: "text-align:center" }, cube(),
    h("h2", {}, "Jetzt ist Person 2 dran"), h("p", { class: "muted" }, "Gib das Gerät weiter. Die Antworten von Person 1 werden nicht angezeigt."),
    h("button", { class: "primary", onclick: () => { S.handover = false; renderStick(); } }, "Ich bin Person 2")));
  const list = turnStations();
  const done = list.filter((i) => answered(S.stations[i], S.inputs[i])).length;
  const first = S.two && S.turn === 1;
  const needKey = S.two && S.two.sticks && !first;
  const ready = list.length > 0 && done === list.length && !(needKey && !S.second) && !S.busy;
  const keyInput = h("input", { type: "file", accept: ".rvkey", id: "keyfile", onchange: async (e) => {
    const file = e.target.files[0]; if (!file) return;
    S.second = Array.from(new Uint8Array(await file.slice(0, 1024).arrayBuffer())); S.secondName = file.name; renderStick();
  } });
  return h("div", {}, shell("riddle", h("div", {},
    h("div", { class: "panel hero" }, cube(),
      h("div", {},
        h("h2", {}, S.stage ? `${S.stage.name}: Löse den zweiten Teil` : S.two ? `Person ${S.turn}: Löse deinen Teil` : "Löse das Rätsel"),
        h("p", { class: "muted" }, (multi ? `Ebene ${S.level + 1} von ${S.levels.length} · ` : "") + "Klicke eine Kachel an. Ob alles stimmt, zeigt sich erst am Ende."),
        h("div", { class: "progress" }, h("div", { style: `width:${list.length ? done / list.length * 100 : 0}%` })),
        h("p", { class: "muted small" }, `${done} von ${list.length} beantwortet`),
        needKey ? h("div", {}, h("label", { for: "keyfile" }, "Schlüsseldatei vom zweiten Stick (riddle-vault-zweitschluessel.rvkey)"), keyInput,
          S.secondName ? h("p", { class: "small ok-text" }, "✓ " + S.secondName) : null) : null,
        S.busy ? h("div", {}, h("p", { id: "ustep" }, "Prüfe das Rätsel …"), h("div", { class: "progress" }, h("div", { id: "ubar", style: "width:5%" }))) : null,
        S.unlockMsg ? S.unlockMsg : null,
        h("div", { class: "row spread" },
          h("button", { disabled: S.busy, onclick: async () => {
            // Aus dem Schein-Rätsel heraus: alles schließen und ganz von vorn.
            if (S.stage) { await invoke("stick_lock").catch(() => {}); return startStick(); }
            resetInputs(); S.phase = S.open.some(Boolean) ? "files" : "intro"; S.unlockMsg = null; renderStick(); } }, "← Zurück"),
          h("button", { class: "primary unlock", disabled: !ready, onclick: () => {
            if (first) { S.turn = 2; S.handover = true; S.unlockMsg = null; return renderStick(); }
            doUnlock();
          } }, first ? "Fertig, an Person 2 übergeben" : multi ? `Ebene ${S.level + 1} entsperren` : "Tresor entsperren")))),
    h("div", { class: "tiles" }, list.map((i, pos) => {
      const st = S.stations[i], [label, paths] = KINDS[st.type] || KINDS.question;
      return h("button", { class: "tile", "data-i": i, disabled: S.busy, onclick: () => { S.openSt = i; S.grow = true; renderStick(); } },
        icon(paths), answered(st, S.inputs[i]) ? h("span", { class: "done" }, "✓ beantwortet") : null,
        h("span", {}, h("span", { class: "n" }, `STATION ${pos + 1}`), h("span", { class: "t" }, label)));
    })))),
    S.openSt != null && !S.busy && list.includes(S.openSt) ? stationSheet(list) : null);
}

async function doUnlock() {
  S.busy = true; S.unlockMsg = null; renderStick();
  if (S.stage) { await playCheck(); S.busy = false; resetInputs(); await showOpened(); return renderStick(); }
  const began = Date.now(); S.checkSteps = 1;
  try {
    const [from, to] = levelRange();
    const inputs = S.inputs.slice(from, to).map((i) =>
      i.type === "image_point" ? { type: i.type, x: i.point.x, y: i.point.y } :
      i.type === "geo_point" ? { type: i.type, lat: i.point.lat, lon: i.point.lon } :
      i.type === "places" ? { type: "places", marks: i.marks } :
      i.type === "match" ? { type: "match", pairs: i.pairs, points: i.points } :
      i.type === "melody" ? { type: "melody", intervals: intervalsOf(i.rec.notes || []) } :
      i.type === "rhythm" ? { type: "rhythm", iois: ioisOf(i.rec.taps || []) } : i);
    const r = await invoke("stick_unlock", { level: S.level, inputs, second: S.second });
    S.busy = false; S.checkMs = Date.now() - began;
    if (r.result === "unlocked") { resetInputs(); S.fsLevel = S.level; await showOpened(); }
    else if (r.result === "too_many") S.unlockMsg = msg("warn", "Deine Antworten enthalten zu viele Wörter. Bitte die Antworten kürzer fassen und erneut versuchen.");
    else {
      S.attempts = r.attempts;
      if (r.result === "no_attempts_left" || (r.attempts && r.attempts.state !== "remaining" && r.attempts.state !== "unlimited")) { S.phase = "intro"; return renderStick(); }
      const left = r.attempts && r.attempts.state === "remaining" ? ` Noch ${r.attempts.left} Versuch(e).` : "";
      S.unlockMsg = msg("err", "Das Rätsel ist nicht gelöst. Welche Station falsch ist, verrät der Stick nicht – prüfe deine Antworten." + left); S.openSt = null;
      // Zu zweit: alles leeren, sonst sähe die eine Person die Antworten der anderen.
      if (S.two) { const note = S.unlockMsg; resetInputs(); S.unlockMsg = note; }
    }
  } catch (e) { S.busy = false; S.unlockMsg = msg("err", errText(e)); }
  renderStick();
}
function showCheck(p) {
  const b = document.getElementById("ubar"), s = document.getElementById("ustep");
  if (b) b.style.width = Math.max(5, p.done / p.total * 100) + "%";
  if (s) s.textContent = `Prüfe Kombination ${p.done} von ${p.total} …`;
}
listen("unlock-progress", (p) => { S.checkSteps = p.total; showCheck(p); });

function viewRecovery() {
  const inp = h("input", { type: "text", placeholder: "XXXXX-XXXXX-XXXXX-XXXXX-XXXXX-XXXXX-XXXXX", style: "font-family:monospace;font-size:18px" });
  const out = h("div");
  const go = h("button", { class: "primary", onclick: async () => {
    go.disabled = true; out.replaceChildren(h("p", { class: "muted" }, "Prüfe …"));
    try {
      const ok = await invoke("stick_unlock_recovery", { code: inp.value });
      if (ok) {
        // Notfall-Code vor der Passwortabfrage: ob der Stick verborgene Ebenen hat, weiß dann nur das Backend.
        const a = await invoke("stick_areas");
        S.hidden = a.hidden;
        if (!S.hidden) { await refreshLevels(); S.fsLevel = S.open.length - 1; }
        S.attempts = await invoke("stick_attempts").catch(() => null); if (S.hidden) { S.areas = a; S.decoyView = false; }
        S.phase = "files"; S.cwd = "/"; S.sel.clear(); return renderStick();
      }
      out.replaceChildren(msg("err", "Dieser Code passt nicht zu diesem Stick."));
    } catch (e) { out.replaceChildren(msg("err", errText(e))); }
    go.disabled = false;
  } }, "Öffnen");
  return h("div", { class: "wrap" }, h("div", { class: "panel" },
    h("h2", {}, "Mit Notfall-Code öffnen"),
    h("p", { class: "muted" }, "Groß-/Kleinschreibung und Bindestriche sind egal."), inp, out,
    h("div", { class: "row spread", style: "margin-top:12px" }, h("button", { onclick: () => { if (S.gate && S.gate.sealed && !S.intro) startStick(); else { S.phase = "intro"; renderStick(); } } }, "← Zurück"), go)));
}

// --- Datei-Browser ---
// Tresore, die gerade zusammen angezeigt werden (höchste Ebene zuerst) bzw. der gewählte.
function shownAreas() {
  if (!S.hidden) return [S.fsLevel];
  return S.decoyView ? [S.areas.decoy] : S.areas.areas;
}
async function refreshFiles() {
  const areas = shownAreas();
  const merged = new Map();
  let total = 0, free = null;
  for (const level of areas) {
    let list;
    // Einen Ordner gibt es vielleicht nicht in jedem Tresor.
    try { list = await invoke("fs_list", { level, dir: S.cwd }); } catch (e) { if (areas.length === 1) throw e; list = []; }
    for (const f of list) {
      const key = f.is_dir ? f.path : `${f.path}|${level}`;
      const have = merged.get(key);
      if (have) have.levels.push(level); else merged.set(key, { ...f, key, levels: [level] });
    }
    const st = await invoke("fs_stats", { level });
    total += st.total_size;
    // Neues landet im ersten gezeigten Tresor, also zählt dessen Platz.
    if (level === areas[0]) free = st.free_bytes;
  }
  S.files = [...merged.values()].sort((a, b) => (b.is_dir - a.is_dir) || a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
  S.total = total;
  S.free = free;
  S.sel = new Set([...S.sel].filter((k) => S.files.some((f) => f.key === k)));
}
// Neues landet im obersten gezeigten Tresor; fehlt dort der aktuelle Ordner, wird er angelegt.
async function writeArea() {
  const level = shownAreas()[0];
  if (S.cwd !== "/") await invoke("fs_mkdir", { level, path: S.cwd });
  return level;
}
const childPath = (name) => (S.cwd === "/" ? "" : S.cwd) + "/" + name;

async function fsAction(fn) {
  try { await fn(); } catch (e) { alertErr(e); }
  S.fsProgress = null;
  await refreshFiles().catch(alertErr);
  renderStick();
}

async function viewFiles() {
  await refreshFiles().catch((e) => { S.error = errText(e); });
  const selected = S.files.filter((f) => S.sel.has(f.key));
  const one = selected.length === 1 ? selected[0] : null;
  const taken = (name) => S.files.some((f) => f.name.toLowerCase() === name.toLowerCase());
  const parts = S.cwd.split("/").filter(Boolean);
  const crumbs = h("div", { class: "row crumbs" },
    h("button", { onclick: () => { S.cwd = "/"; S.sel.clear(); renderStick(); } }, S.levels.length > 1 ? `Ebene ${S.fsLevel + 1}` : "Tresor"),
    parts.map((p, i) => [h("span", { class: "muted" }, "›"),
      h("button", { onclick: () => { S.cwd = "/" + parts.slice(0, i + 1).join("/"); S.sel.clear(); renderStick(); } }, p)]));
  const rows = S.files.map((f) => h("tr", {
      class: S.sel.has(f.key) ? "sel" : "",
      onclick: (e) => { if (!(e.ctrlKey || e.metaKey)) S.sel.clear(); S.sel.has(f.key) ? S.sel.delete(f.key) : S.sel.add(f.key); renderStick(); },
      ondblclick: () => { if (f.is_dir) { S.cwd = f.path; S.sel.clear(); renderStick(); } else fsAction(() => invoke("fs_open", { level: f.levels[0], path: f.path })); } },
    h("td", {}, (f.is_dir ? "📁 " : "📄 ") + f.name), h("td", {}, f.is_dir ? "" : fmtSize(f.size)), h("td", { class: "muted small" }, fmtDate(f.modified))));
  return h("div", { class: "wrap" },
    h("div", { class: "row spread" }, h("h1", {}, (S.intro && S.intro.title) || "Tresor"),
      h("div", { class: "row" },
        S.free != null && !S.renewing ? h("button", { title: "Alle Blöcke neu verschlüsseln, damit ein Vergleich mit einer alten Kopie alles als geändert zeigt", onclick: refreshStick }, "Auffrischen") : null,
        S.free != null && !S.renewing ? term("?", "Auffrischen: Alle Blöcke werden neu verschlüsselt. Ein Vergleich mit einer alten Kopie zeigt dann überall Änderungen. Das dauert bei großen Sticks mehrere Minuten.") : null,
        h("button", { disabled: S.renewing, onclick: async (e) => {
          if (S.free != null) { e.target.disabled = true; e.target.textContent = "Wird gesperrt …"; await invoke("stick_noise").catch(alertErr); }
          await invoke("stick_lock"); await refreshLevels(); S.attempts = await invoke("stick_attempts").catch(() => null); S.sel.clear(); startStick(); } }, "🔒 Sperren"))),
    S.renewing ? h("div", { class: "panel" },
      h("div", { id: "rlabel", class: "small" }, "Stick wird aufgefrischt … bitte nicht abziehen."),
      h("div", { class: "progress" }, h("div", { id: "rbar", style: "width:2%" })),
      h("button", { style: "margin-top:8px", onclick: () => invoke("task_cancel") }, "Abbrechen")) : null,
    // Nur mit Notfall-Code sichtbar: der Scheintresor neben den echten Dateien.
    S.hidden && S.areas.decoy != null ? h("div", { class: "row tabs" },
      [[false, "Deine Dateien"], [true, "Scheintresor"]].map(([d, t]) => h("button", { class: d === S.decoyView ? "primary" : "",
        onclick: () => { S.decoyView = d; S.cwd = "/"; S.sel.clear(); renderStick(); } }, t))) : null,
    S.levels.length > 1 ? h("div", { class: "row tabs" },
      S.levels.map((_, k) => h("button", { class: k === S.fsLevel ? "primary" : "", disabled: !S.open[k],
        onclick: () => { S.fsLevel = k; S.cwd = "/"; S.sel.clear(); renderStick(); } }, (S.open[k] ? "" : "🔒 ") + `Ebene ${k + 1}`)),
      h("span", { class: "grow" }),
      firstClosed() >= 0 ? h("button", { onclick: () => startLevel(firstClosed()) }, `Ebene ${firstClosed() + 1} freischalten →`) : null) : null,
    h("div", { class: "panel" },
      h("div", { class: "row", style: "margin-bottom:12px" },
        h("button", { class: "primary", onclick: () => fsAction(async () => {
          const ps = await invoke("pick_files", { kind: "any", multiple: true });
          if (ps.length) { S.fsProgress = { label: "Verschlüssele …", done: 0, total: 1 }; renderStick(); await invoke("fs_add", { level: await writeArea(), sources: ps, destDir: S.cwd }); }
        }) }, "+ Dateien"),
        h("button", { onclick: () => fsAction(async () => {
          const p = await invoke("pick_folder");
          if (p) { S.fsProgress = { label: "Verschlüssele …", done: 0, total: 1 }; renderStick(); await invoke("fs_add", { level: await writeArea(), sources: [p], destDir: S.cwd }); }
        }) }, "+ Ordner hinzufügen"),
        h("button", { onclick: () => fsAction(async () => {
          const n = await askText("Neuer Ordner", "Name"); if (n) await invoke("fs_mkdir", { level: await writeArea(), path: childPath(n) });
        }) }, "Neuer Ordner"),
        h("span", { class: "grow" }),
        h("button", { disabled: !one || one.is_dir, onclick: () => fsAction(() => invoke("fs_open", { level: one.levels[0], path: one.path })) }, "Öffnen"),
        h("button", { disabled: !selected.length, onclick: () => fsAction(async () => {
          const d = await invoke("pick_folder");
          if (!d) return;
          S.fsProgress = { label: "Entschlüssele …", done: 0, total: 0 }; renderStick();
          // Ein Ordner kann in mehreren Tresoren liegen: nacheinander in dasselbe Ziel.
          for (const f of selected) {
            const levels = [...f.levels].reverse();
            for (let i = 0; i < levels.length; i++) await invoke("fs_export", { level: levels[i], paths: [f.path], destDir: d, merge: i > 0 });
          }
        }) }, "Exportieren"),
        h("button", { disabled: !one, onclick: () => fsAction(async () => {
          const n = await askText("Umbenennen", "Neuer Name", one.name);
          if (!n || n === one.name) return;
          if (taken(n) && n.toLowerCase() !== one.name.toLowerCase()) throw `${n} existiert bereits.`;
          for (const level of one.levels) await invoke("fs_rename", { level, from: one.path, to: childPath(n) });
        }) }, "Umbenennen"),
        h("button", { class: "danger", disabled: !selected.length, onclick: () => fsAction(async () => {
          if (!await confirmBox("Löschen", `${selected.length} Element(e) endgültig aus dem Tresor löschen?`, "Löschen", true)) return;
          for (const f of selected) for (const level of f.levels) await invoke("fs_remove", { level, paths: [f.path] });
        }) }, "Löschen")),
      crumbs,
      S.fsProgress ? h("div", { style: "margin:10px 0" }, h("div", { id: "fslabel", class: "small" }, S.fsProgress.label), h("div", { class: "progress" }, h("div", { id: "fsbar", style: "width:3%" }))) : null,
      S.files.length ? h("table", { class: "files" }, h("thead", {}, h("tr", {}, h("th", {}, "Name"), h("th", {}, "Größe"), h("th", {}, "Geändert"))), h("tbody", {}, rows))
        : h("p", { class: "muted", style: "margin-top:16px" }, "Dieser Ordner ist leer. Füge Dateien mit „+ Dateien“ hinzu."),
      h("p", { class: "muted small", style: "margin-top:12px" }, `${S.levels.length > 1 ? `Gesamt in Ebene ${S.fsLevel + 1}` : "Gesamt im Tresor"}: ${fmtSize(S.total)}${S.free != null ? ` · frei: ${fmtSize(S.free)}` : ""} · Doppelklick öffnet. ` + (APP.web
        ? "„Öffnen“ zeigt die Datei in einem neuen Tab (nur im Arbeitsspeicher); „Exportieren“ speichert sie entschlüsselt in einen Ordner."
        : "„Öffnen“ legt eine temporäre Kopie an, die beim Sperren gelöscht wird; „Exportieren“ ist sicherer."))));
}
async function refreshStick() {
  S.renewing = true; renderStick();
  try {
    const done = await invoke("stick_refresh");
    S.renewing = false; renderStick();
    modal("Auffrischen", h("p", {}, done ? "Fertig. Alle Blöcke wurden neu verschlüsselt." : "Abgebrochen. Ein Teil der Blöcke wurde neu verschlüsselt, alle Daten bleiben lesbar."), [{ label: "OK", cls: "primary", value: () => 0 }]);
  } catch (e) { S.renewing = false; renderStick(); alertErr(e); }
}
listen("refresh-progress", (p) => {
  const l = document.getElementById("rlabel"), b = document.getElementById("rbar");
  if (l) l.textContent = `Stick wird aufgefrischt … ${p.done} von ${p.total} Blöcken. Bitte nicht abziehen.`;
  if (b) b.style.width = Math.max(2, p.done / p.total * 100) + "%";
});
listen("fs-progress", (p) => {
  const l = document.getElementById("fslabel"), b = document.getElementById("fsbar");
  if (l) l.textContent = p.total ? `${p.label} (${fmtSize(p.done)} von ${fmtSize(p.total)})` : `${p.label} (${fmtSize(p.done)})`;
  if (b && p.total) b.style.width = Math.max(3, p.done / p.total * 100) + "%";
});

// Browser-Version, gestartet über Start.html auf dem Stick: erst den Stick-Ordner wählen lassen.
function renderLauncher(error) {
  mount(h("div", { class: "wrap intro" },
    h("h1", { style: "font-size:32px;margin-top:20px" }, "Rätsel-Stick"),
    h("div", { class: "panel" },
      h("p", {}, "Damit sich das Rätsel öffnen kann, braucht der Browser einmal Zugriff auf den Stick."),
      h("p", { class: "muted" }, "Klicke auf „Stick öffnen“ und wähle den Stick bzw. den Ordner, in dem diese Datei (Start.html) liegt. Bestätige dann „Dateien bearbeiten“."),
      error ? msg("err", error) : null,
      h("button", { class: "primary", style: "font-size:17px;padding:12px 26px", onclick: async () => {
        try { const p = await invoke("pick_folder"); if (!p) return; await invoke("open_stick", { path: p }); startStick(); }
        catch (e) { renderLauncher(errText(e)); }
      } }, "Stick öffnen")),
    h("p", { style: "margin-top:24px" }, h("button", { class: "link small", onclick: () => renderCreator() }, "Stattdessen einen neuen Rätsel-Stick erstellen"))));
}

// ---------- Start ----------
(async () => {
  const info = await invoke("app_info");
  APP.web = !!info.web;
  if (info.mode === "stick") startStick(); else if (info.mode === "launcher") renderLauncher(); else renderCreator();
})();
