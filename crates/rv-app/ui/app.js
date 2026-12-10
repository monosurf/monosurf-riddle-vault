// riddle-vault Oberfläche (ohne Framework). Zwei Modi: Ersteller-Assistent und Stick.
"use strict";

const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args);
const listen = (ev, fn) => T.event.listen(ev, (e) => fn(e.payload));
const $app = document.getElementById("app");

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
function imagePicker({ images, selection, ordered, onToggle, onRemove }) {
  return h("div", { class: "thumbs" }, images.map((src, i) => {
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

// =====================================================================
//                         ERSTELLER-ASSISTENT
// =====================================================================

const GRIDS = { fein: [16, 10], mittel: [12, 8], grob: [8, 6] };

const C = {
  step: 0,
  target: null, targetInfo: null,
  title: "", introText: "", video: null,
  stations: [],     // {type, ...}
  previews: {},     // Pfad -> Data-URL
  result: null, creating: false, progress: { step: "", pct: 0 }, error: null,
};
const STEPS = ["Stick", "Intro", "Stationen", "Stärke", "Schreiben"];

async function preview(path) {
  if (!C.previews[path]) C.previews[path] = await invoke("image_preview", { path, max: 700 });
  return C.previews[path];
}

function stepsBar() {
  return h("div", { class: "steps" }, STEPS.map((s, i) =>
    h("span", { class: i === C.step ? "on" : i < C.step ? "done" : "" }, `${i + 1}. ${s}`)));
}
function navButtons(canNext, nextLabel) {
  return h("div", { class: "row spread", style: "margin-top:12px" },
    C.step > 0 ? h("button", { onclick: () => { C.step--; renderCreator(); } }, "← Zurück") : h("span"),
    h("button", { class: "primary", disabled: !canNext, onclick: () => { C.step++; renderCreator(); } }, nextLabel || "Weiter →"));
}

function renderCreator() {
  const views = [viewTarget, viewIntro, viewStations, viewStrength, viewWrite];
  Promise.resolve(views[C.step]()).then((v) =>
    mount(h("div", { class: "wrap" },
      h("div", { class: "row spread" }, h("h1", {}, "riddle-vault"), h("span", { class: "muted small" }, "Rätsel-Stick erstellen")),
      stepsBar(), v)));
}

// --- Schritt 1: Ziel ---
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
          C.target = p;
          try { C.targetInfo = await invoke("inspect_target", { path: p }); C.error = null; }
          catch (e) { C.targetInfo = null; C.error = errText(e); }
          renderCreator();
        } }, "Stick / Ordner wählen"),
        C.target ? h("code", {}, C.target) : h("span", { class: "muted" }, "noch nichts gewählt")),
      C.error ? msg("err", C.error) : null,
      info && info.has_vault ? msg("err", "Hier liegt bereits ein Tresor. Bitte einen anderen Stick oder Ordner wählen.") : null,
      info && !info.has_vault && info.entries > 0 ? msg("warn", `Der Ordner ist nicht leer (${info.entries} Einträge). Vorhandene Dateien bleiben unverschlüsselt liegen.`) : null,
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
function viewIntro() {
  return h("div", { class: "panel" },
    h("h2", {}, "Startbildschirm"),
    h("p", { class: "muted" }, "Das sieht jeder, der den Stick startet, noch vor dem Rätsel. Nichts davon ist verschlüsselt."),
    h("label", {}, "Titel"),
    h("input", { type: "text", value: C.title, placeholder: "z. B. Für Lisa", oninput: (e) => C.title = e.target.value }),
    h("label", {}, "Text"),
    h("textarea", { oninput: (e) => C.introText = e.target.value, placeholder: "Begrüßung, Anleitung oder ein erster Hinweis …" }, C.introText),
    h("label", {}, "Video (optional, am besten MP4 mit H.264)"),
    h("div", { class: "row" },
      h("button", { onclick: async () => {
        const [p] = await invoke("pick_files", { kind: "video", multiple: false });
        if (p) { C.video = p; renderCreator(); }
      } }, C.video ? "Anderes Video" : "Video wählen"),
      C.video ? h("code", {}, C.video) : h("span", { class: "muted" }, "kein Video"),
      C.video ? h("button", { class: "link", onclick: () => { C.video = null; renderCreator(); } }, "entfernen") : null),
    navButtons(C.title.trim().length > 0));
}

// --- Schritt 3: Stationen ---
async function stationEditor(st, idx) {
  const rerender = () => renderCreator();
  const remove = h("button", { class: "danger", onclick: () => { C.stations.splice(idx, 1); rerender(); } }, "Station löschen");
  const move = (d) => { const j = idx + d; if (j < 0 || j >= C.stations.length) return; [C.stations[idx], C.stations[j]] = [C.stations[j], C.stations[idx]]; rerender(); };
  const head = (title) => h("div", { class: "head" }, h("h3", {}, `Station ${idx + 1}: ${title}`),
    h("div", { class: "row" }, h("button", { onclick: () => move(-1), title: "nach oben" }, "↑"), h("button", { onclick: () => move(1), title: "nach unten" }, "↓"), remove));
  const hint = [h("label", {}, "Hinweis (optional, wird angezeigt)"),
    h("input", { type: "text", value: st.hint, oninput: (e) => st.hint = e.target.value })];

  if (st.type === "image_sequence") {
    const srcs = await Promise.all(st.images.map(preview));
    return h("div", { class: "panel station" }, head("Bilder anklicken"),
      h("p", { class: "muted small" }, "Füge 8 bis 30 Bilder hinzu und klicke dann die richtigen an." + (st.ordered ? " Die Reihenfolge zählt." : "")),
      h("div", { class: "row" },
        h("button", { onclick: async () => {
          const ps = await invoke("pick_files", { kind: "image", multiple: true });
          for (const p of ps) if (!st.images.includes(p)) st.images.push(p);
          rerender();
        } }, "Bilder hinzufügen"),
        h("label", { class: "check" }, h("input", { type: "checkbox", checked: st.ordered, onchange: (e) => { st.ordered = e.target.checked; rerender(); } }), "Reihenfolge zählt"),
        h("span", { class: "muted small" }, `${st.images.length} Bilder, ${st.solution.length} richtig gewählt`)),
      h("div", { style: "margin-top:10px" }, imagePicker({
        images: srcs, selection: st.solution, ordered: st.ordered,
        onToggle: (i) => { const p = st.solution.indexOf(i); p >= 0 ? st.solution.splice(p, 1) : st.solution.push(i); rerender(); },
        onRemove: (i) => { st.images.splice(i, 1); st.solution = st.solution.filter((x) => x !== i).map((x) => x > i ? x - 1 : x); rerender(); },
      })),
      st.images.length > 0 && st.images.length < 8 ? msg("warn", "Weniger als 8 Bilder sind leicht zu erraten.") : null,
      hint);
  }

  if (st.type === "image_point") {
    const [cols, rows] = GRIDS[st.grid];
    const src = st.image ? await preview(st.image) : null;
    return h("div", { class: "panel station" }, head("Stelle im Bild"),
      h("p", { class: "muted small" }, "Wähle ein Bild und klicke die richtige Stelle an. Getroffen wird ein Feld des Rasters; knapp daneben wird toleriert."),
      h("div", { class: "row" },
        h("button", { onclick: async () => { const [p] = await invoke("pick_files", { kind: "image", multiple: false }); if (p) { st.image = p; st.point = null; rerender(); } } }, st.image ? "Anderes Bild" : "Bild wählen"),
        h("label", {}, "Raster"),
        h("select", { style: "width:auto", onchange: (e) => { st.grid = e.target.value; rerender(); } },
          Object.keys(GRIDS).map((g) => h("option", { value: g, selected: g === st.grid }, `${g} (${GRIDS[g][0]}×${GRIDS[g][1]})`)))),
      src ? h("div", { style: "margin-top:10px" }, pointPicker({ src, cols, rows, point: st.point, showGrid: true, onPick: (p) => { st.point = p; rerender(); } })) : null,
      st.image && !st.point ? msg("warn", "Noch keine Stelle gewählt.") : null,
      hint);
  }

  // Frage
  const box = h("div", { class: "panel station" }, head("Frage"));
  const info = st.concept ? await invoke("lookup_concept", { concept: st.concept }) : null;
  const words = info ? info.words.length : 0;
  st.words = words;
  if (info && st.mode === "exact") st.key = info.exact_key;
  if (info && st.mode === "synonyms" && !info.synsets.some((s) => s.key === st.key)) st.key = info.synsets[0] ? info.synsets[0].key : null;
  const concept = h("input", { type: "text", value: st.concept, placeholder: "z. B. Ostsee" });
  concept.addEventListener("change", (e) => { st.concept = e.target.value; rerender(); });
  const testOut = h("div", { class: "chips" });
  const test = h("input", { type: "text", placeholder: "Testsatz, z. B. „Ich glaube, an der Ostsee“" });
  test.addEventListener("input", async () => {
    if (!st.key || !test.value.trim()) { testOut.replaceChildren(); return; }
    const [ok, ws] = await Promise.all([
      invoke("test_answer", { mode: st.mode, words: st.words, key: st.key, text: test.value }),
      invoke("analyze_answer", { text: test.value })]);
    testOut.replaceChildren(h("span", { class: "chip " + (ok ? "ok" : "bad") }, ok ? "würde akzeptiert" : "würde NICHT akzeptiert"),
      ...ws.map((w) => h("span", { class: "chip" }, w)));
  });
  box.append(
    h("label", {}, "Frage"),
    h("input", { type: "text", value: st.text, placeholder: "z. B. Wo waren wir im Sommer 2019?", oninput: (e) => st.text = e.target.value }),
    h("label", {}, "Richtige Antwort (ein oder zwei Schlüsselwörter, z. B. „Ostsee“ oder „Karl Weber“)"),
    concept,
    info && words === 0 ? msg("err", "Kein Schlüsselwort erkannt (nur Füllwörter?).") : null,
    info && words > 2 ? msg("err", `Zu viele Schlüsselwörter (${words}). Bitte auf ein oder zwei reduzieren.`) : null,
    info && words > 0 ? h("div", { class: "chips" }, h("span", { class: "muted small" }, "Erkannt:"), info.words.map((w) => h("span", { class: "chip" }, w))) : null,
    h("label", {}, "Wie streng?"),
    h("label", { class: "check" }, h("input", { type: "radio", name: "m" + idx, checked: st.mode === "exact", onchange: () => { st.mode = "exact"; rerender(); } }), "Wortformen genügen („Hunde“ = „Hund“, Groß/klein egal)"),
    h("label", { class: "check" }, h("input", { type: "radio", name: "m" + idx, disabled: !info || words !== 1 || info.synsets.length === 0, checked: st.mode === "synonyms", onchange: () => { st.mode = "synonyms"; rerender(); } }),
      "Auch Synonyme akzeptieren", info && words === 1 && info.synsets.length === 0 ? h("span", { class: "muted small" }, " (keine Synonyme bekannt)") : null),
    st.mode === "synonyms" && info ? h("div", { style: "margin-left:26px" },
      info.synsets.map((s) => h("label", { class: "check" },
        h("input", { type: "radio", name: "s" + idx, checked: st.key === s.key, onchange: () => { st.key = s.key; rerender(); } }),
        s.members.join(", ")))) : null,
    h("label", {}, "Antwort testen"), test, testOut,
    hint);
  return box;
}

function stationValid(st) {
  if (st.type === "image_sequence") return st.images.length >= 2 && st.solution.length >= 1;
  if (st.type === "image_point") return !!(st.image && st.point);
  return st.text.trim() && st.key && st.words >= 1 && st.words <= 2;
}

async function viewStations() {
  const editors = [];
  for (let i = 0; i < C.stations.length; i++) editors.push(await stationEditor(C.stations[i], i));
  const add = (st) => { C.stations.push(Object.assign({ hint: "" }, st)); renderCreator(); };
  const allValid = C.stations.length > 0 && C.stations.every(stationValid);
  return h("div", {},
    h("div", { class: "panel" },
      h("h2", {}, "Stationen"),
      h("p", { class: "muted" }, "Jede Station ist ein Teil des Rätsels. Erst am Ende zeigt sich, ob alles stimmt; einzelne Stationen werden nie bestätigt. Empfehlung: 6 bis 8 Stationen, davon mindestens 2 mit Bildern."),
      h("div", { class: "row" },
        h("button", { onclick: () => add({ type: "question", text: "", concept: "", mode: "exact", key: null, words: 0 }) }, "+ Frage"),
        h("button", { onclick: () => add({ type: "image_sequence", images: [], solution: [], ordered: true }) }, "+ Bilder anklicken"),
        h("button", { onclick: () => add({ type: "image_point", image: null, point: null, grid: "mittel" }) }, "+ Stelle im Bild"))),
    editors,
    !allValid && C.stations.length ? msg("warn", "Mindestens eine Station ist noch unvollständig.") : null,
    navButtons(allValid));
}

function toReq(st) {
  if (st.type === "image_sequence")
    return { type: st.type, images: st.images, pick: st.solution.length, ordered: st.ordered, solution: st.solution, hint: st.hint };
  if (st.type === "image_point") {
    const [cols, rows] = GRIDS[st.grid];
    return { type: st.type, image: st.image, cols, rows, x: st.point.x, y: st.point.y, hint: st.hint };
  }
  return { type: "question", text: st.text, mode: st.mode, words: st.words, key: st.key, hint: st.hint };
}

// --- Schritt 4: Stärke ---
function meter(bits, rating) {
  const pct = Math.min(100, bits / 100 * 100);
  const color = bits < 40 ? "var(--bad)" : bits < 60 ? "var(--warn)" : "var(--ok)";
  return h("div", {}, h("div", { class: "meter" }, h("div", { style: `width:${pct}%;background:${color}` })),
    h("div", { class: "small" }, `${Math.round(bits)} Bit – ${rating}`));
}

async function viewStrength() {
  const s = await invoke("strength", { stations: C.stations.map(toReq) });
  const labels = C.stations.map((st, i) => `Station ${i + 1}: ${st.type === "question" ? "Frage" : st.type === "image_point" ? "Stelle im Bild" : "Bilder"}`);
  return h("div", { class: "panel" },
    h("h2", {}, "Wie sicher ist das Rätsel?"),
    h("p", { class: "muted" }, "Grobe Schätzung. Wer den Stick kopiert, kann am PC beliebig oft raten. Jeder Versuch kostet etwa eine Sekunde; 60 Bit entsprechen Milliarden Jahren Rechenzeit."),
    h("h3", {}, "Gegen Fremde"), meter(s.strangers_bits, s.strangers_rating),
    h("h3", { style: "margin-top:14px" }, "Gegen Leute, die dich gut kennen"), meter(s.acquaintances_bits, s.acquaintances_rating),
    s.acquaintances_bits < 50 ? msg("warn", "Gegen Bekannte ist das Rätsel eher schwach. Mehr Stationen oder Bild-Stationen mit vielen Bildern helfen am meisten.") : null,
    h("details", { style: "margin-top:12px" }, h("summary", { class: "muted" }, "Einzelwerte"),
      h("ul", {}, s.per_station.map((b, i) => h("li", {}, `${labels[i]}: ~${b.toFixed(1)} Bit`)))),
    h("p", { class: "small muted", style: "margin-top:12px" }, "Tipp: Fragen, deren Antworten in sozialen Netzwerken stehen, zählen praktisch nichts."),
    navButtons(true, "Weiter zum Schreiben →"));
}

// --- Schritt 5: Schreiben ---
function printCode(code) {
  document.getElementById("print-area").replaceChildren(
    h("h1", {}, "riddle-vault – Notfall-Code"),
    h("p", {}, "Titel: " + C.title),
    h("p", {}, "Mit diesem Code lässt sich der Stick ohne Rätsel öffnen. Sicher aufbewahren und nicht auf dem Stick speichern."),
    h("div", { class: "code" }, code),
    h("p", {}, "Erstellt am " + new Date().toLocaleDateString("de-DE")));
  window.print();
}

function viewWrite() {
  if (C.result) {
    return h("div", { class: "panel" },
      h("h2", {}, "Fertig! Der Stick ist verschlüsselt."),
      msg("warn", "Notfall-Code jetzt ausdrucken oder abschreiben. Er wird nirgends gespeichert und kann nicht wiederhergestellt werden."),
      h("div", { class: "code" }, C.result.recovery_code),
      h("div", { class: "row" }, h("button", { class: "primary", onclick: () => printCode(C.result.recovery_code) }, "Notfall-Code drucken")),
      h("p", { class: "muted small", style: "margin-top:14px" },
        C.result.launchers.length ? "Startprogramme auf dem Stick: " + C.result.launchers.join(", ") : "Hinweis: Es wurde kein Startprogramm kopiert."),
      h("p", { class: "muted small" }, "Dateien legst du in den Tresor, indem du den Stick öffnest und das Rätsel löst."),
      h("div", { class: "row" }, h("button", { onclick: async () => {
        try { await invoke("open_stick", { path: C.target }); startStick(); } catch (e) { alertErr(e); }
      } }, "Stick jetzt öffnen und testen")));
  }
  if (C.creating) {
    return h("div", { class: "panel" }, h("h2", {}, "Stick wird geschrieben …"),
      h("p", { id: "pstep" }, C.progress.step),
      h("div", { class: "progress" }, h("div", { id: "pbar", style: `width:${C.progress.pct * 100}%` })));
  }
  return h("div", { class: "panel" },
    h("h2", {}, "Alles bereit"),
    h("ul", {},
      h("li", {}, "Ziel: ", h("code", {}, C.target)),
      h("li", {}, `${C.stations.length} Stationen`),
      h("li", {}, C.video ? "Intro mit Video" : "Intro ohne Video")),
    msg("warn", "Merke dir die Antworten gut. Ohne Rätsel-Lösung oder Notfall-Code sind die Daten nicht wiederherstellbar."),
    C.error ? msg("err", C.error) : null,
    h("div", { class: "row spread" },
      h("button", { onclick: () => { C.step--; renderCreator(); } }, "← Zurück"),
      h("button", { class: "primary", onclick: async () => {
        C.creating = true; C.error = null; renderCreator();
        try {
          C.result = await invoke("create_stick", { req: {
            target: C.target, title: C.title, intro_text: C.introText, video: C.video, stations: C.stations.map(toReq) } });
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

const S = { phase: "intro", intro: null, stations: null, inputs: [], cur: 0, busy: false, error: null,
  cwd: "/", files: [], sel: new Set(), fsProgress: null, total: 0 };

async function startStick() {
  S.phase = "intro"; S.error = null;
  S.intro = await invoke("stick_intro");
  renderStick();
  S.stations = await invoke("stick_riddle").catch((e) => { S.error = errText(e); return []; });
  S.inputs = S.stations.map((st) =>
    st.type === "image_sequence" ? { type: st.type, selection: [] } :
    st.type === "image_point" ? { type: st.type, point: null } : { type: "question", text: "" });
}

function renderStick() {
  if (S.phase === "intro") return mount(viewIntroScreen());
  if (S.phase === "riddle") return viewRiddle().then((v) => mount(v));
  if (S.phase === "recovery") return mount(viewRecovery());
  if (S.phase === "files") return viewFiles().then((v) => mount(v));
}

function viewIntroScreen() {
  const i = S.intro || {};
  return h("div", { class: "wrap intro" },
    h("h1", { style: "font-size:32px;margin-top:20px" }, i.title || "riddle-vault"),
    i.video_path ? h("video", { src: T.core.convertFileSrc(i.video_path), controls: true, autoplay: true, playsinline: true }) : null,
    i.text ? h("div", { class: "text" }, i.text) : null,
    h("div", { class: "row", style: "justify-content:center" },
      h("button", { class: "primary", style: "font-size:17px;padding:12px 26px", onclick: () => { S.phase = "riddle"; S.cur = 0; renderStick(); } }, "Rätsel starten")),
    h("p", { style: "margin-top:30px" }, h("button", { class: "link small", onclick: () => { S.phase = "recovery"; renderStick(); } }, "Notfall-Code verwenden")));
}

function answered(st, inp) {
  if (st.type === "image_sequence") return inp.selection.length === st.pick;
  if (st.type === "image_point") return !!inp.point;
  return inp.text.trim().length > 0;
}

async function viewRiddle() {
  if (!S.stations) return h("div", { class: "center muted" }, "Lade Rätsel …");
  if (S.error) return h("div", { class: "wrap" }, msg("err", S.error));
  const st = S.stations[S.cur], inp = S.inputs[S.cur];
  const last = S.cur === S.stations.length - 1;
  let body;
  if (st.type === "image_sequence") {
    body = h("div", {},
      h("p", {}, st.ordered ? `Wähle ${st.pick} Bilder in der richtigen Reihenfolge.` : `Wähle die ${st.pick} richtigen Bilder.`),
      imagePicker({ images: st.images, selection: inp.selection, ordered: st.ordered,
        onToggle: (i) => { const p = inp.selection.indexOf(i);
          if (p >= 0) inp.selection.splice(p, 1); else if (inp.selection.length < st.pick) inp.selection.push(i);
          renderStick(); } }));
  } else if (st.type === "image_point") {
    body = h("div", {}, h("p", {}, "Tippe die richtige Stelle an."),
      pointPicker({ src: st.image, cols: st.cols, rows: st.rows, point: inp.point, showGrid: false, onPick: (p) => { inp.point = p; renderStick(); } }));
  } else {
    const chips = h("div", { class: "chips" });
    const ta = h("textarea", { placeholder: "Antworte in normalen Worten …" }, inp.text);
    const update = async () => {
      const ws = await invoke("analyze_answer", { text: ta.value });
      chips.replaceChildren(...(ws.length ? [h("span", { class: "muted small" }, "erkannt:")] : []), ...ws.map((w) => h("span", { class: "chip" }, w)));
    };
    ta.addEventListener("input", () => { inp.text = ta.value; nextBtn.disabled = !answered(st, inp); update(); });
    setTimeout(() => { ta.focus(); update(); }, 0);
    body = h("div", {}, h("h2", {}, st.text), ta, chips,
      h("p", { class: "muted small", style: "margin-top:8px" }, "Kurze Antworten funktionieren am besten."));
  }
  const nextBtn = h("button", { class: "primary", disabled: !answered(st, inp) || S.busy, onclick: () => last ? doUnlock() : (S.cur++, renderStick()) },
    last ? "Entsperren" : "Weiter →");
  return h("div", { class: "wrap" },
    h("div", { class: "dots" }, S.stations.map((_, i) => h("i", { class: i <= S.cur ? "on" : "" }))),
    h("div", { class: "panel" },
      h("div", { class: "muted small" }, `Station ${S.cur + 1} von ${S.stations.length}`),
      st.hint ? h("p", { class: "muted" }, "Hinweis: " + st.hint) : null,
      body),
    S.busy ? h("div", { class: "panel" }, h("p", { id: "ustep" }, "Prüfe das Rätsel …"), h("div", { class: "progress" }, h("div", { id: "ubar", style: "width:5%" }))) : null,
    S.unlockMsg ? S.unlockMsg : null,
    h("div", { class: "row spread" },
      h("button", { disabled: S.busy, onclick: () => { if (S.cur > 0) S.cur--; else S.phase = "intro"; S.unlockMsg = null; renderStick(); } }, "← Zurück"),
      nextBtn));
}

async function doUnlock() {
  S.busy = true; S.unlockMsg = null; renderStick();
  try {
    const inputs = S.inputs.map((i) => i.type === "image_point" ? { type: i.type, x: i.point.x, y: i.point.y } : i);
    const r = await invoke("stick_unlock", { inputs });
    S.busy = false;
    if (r.result === "unlocked") { S.phase = "files"; S.cwd = "/"; }
    else if (r.result === "too_many") S.unlockMsg = msg("warn", "Deine Antworten enthalten zu viele Wörter. Bitte die Antworten kürzer fassen und erneut versuchen.");
    else { S.unlockMsg = msg("err", "Das Rätsel ist nicht gelöst. Welche Station falsch ist, verrät der Stick nicht – prüfe deine Antworten."); S.cur = 0; }
  } catch (e) { S.busy = false; S.unlockMsg = msg("err", errText(e)); }
  renderStick();
}
listen("unlock-progress", (p) => {
  const b = document.getElementById("ubar"), s = document.getElementById("ustep");
  if (b) b.style.width = Math.max(5, p.done / p.total * 100) + "%";
  if (s) s.textContent = `Prüfe Kombination ${p.done} von ${p.total} …`;
});

function viewRecovery() {
  const inp = h("input", { type: "text", placeholder: "XXXXX-XXXXX-XXXXX-XXXXX-XXXXX-XXXXX-XXXXX", style: "font-family:monospace;font-size:18px" });
  const out = h("div");
  const go = h("button", { class: "primary", onclick: async () => {
    go.disabled = true; out.replaceChildren(h("p", { class: "muted" }, "Prüfe …"));
    try {
      const ok = await invoke("stick_unlock_recovery", { code: inp.value });
      if (ok) { S.phase = "files"; S.cwd = "/"; return renderStick(); }
      out.replaceChildren(msg("err", "Dieser Code passt nicht zu diesem Stick."));
    } catch (e) { out.replaceChildren(msg("err", errText(e))); }
    go.disabled = false;
  } }, "Öffnen");
  return h("div", { class: "wrap" }, h("div", { class: "panel" },
    h("h2", {}, "Mit Notfall-Code öffnen"),
    h("p", { class: "muted" }, "Groß-/Kleinschreibung und Bindestriche sind egal."), inp, out,
    h("div", { class: "row spread", style: "margin-top:12px" }, h("button", { onclick: () => { S.phase = "intro"; renderStick(); } }, "← Zurück"), go)));
}

// --- Datei-Browser ---
async function refreshFiles() {
  S.files = await invoke("fs_list", { dir: S.cwd });
  S.total = (await invoke("fs_stats")).total_size;
  S.sel = new Set([...S.sel].filter((p) => S.files.some((f) => f.path === p)));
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
  const selected = [...S.sel];
  const one = selected.length === 1 ? S.files.find((f) => f.path === selected[0]) : null;
  const parts = S.cwd.split("/").filter(Boolean);
  const crumbs = h("div", { class: "row crumbs" },
    h("button", { onclick: () => { S.cwd = "/"; S.sel.clear(); renderStick(); } }, "Tresor"),
    parts.map((p, i) => [h("span", { class: "muted" }, "›"),
      h("button", { onclick: () => { S.cwd = "/" + parts.slice(0, i + 1).join("/"); S.sel.clear(); renderStick(); } }, p)]));
  const rows = S.files.map((f) => h("tr", {
      class: S.sel.has(f.path) ? "sel" : "",
      onclick: (e) => { if (!(e.ctrlKey || e.metaKey)) S.sel.clear(); S.sel.has(f.path) ? S.sel.delete(f.path) : S.sel.add(f.path); renderStick(); },
      ondblclick: () => { if (f.is_dir) { S.cwd = f.path; S.sel.clear(); renderStick(); } else fsAction(() => invoke("fs_open", { path: f.path })); } },
    h("td", {}, (f.is_dir ? "📁 " : "📄 ") + f.name), h("td", {}, f.is_dir ? "" : fmtSize(f.size)), h("td", { class: "muted small" }, fmtDate(f.modified))));
  return h("div", { class: "wrap" },
    h("div", { class: "row spread" }, h("h1", {}, (S.intro && S.intro.title) || "Tresor"),
      h("button", { onclick: async () => { await invoke("stick_lock"); S.phase = "intro"; S.sel.clear(); renderStick(); } }, "🔒 Sperren")),
    h("div", { class: "panel" },
      h("div", { class: "row", style: "margin-bottom:12px" },
        h("button", { class: "primary", onclick: () => fsAction(async () => {
          const ps = await invoke("pick_files", { kind: "any", multiple: true });
          if (ps.length) { S.fsProgress = { label: "Verschlüssele …", done: 0, total: 1 }; renderStick(); await invoke("fs_add", { sources: ps, destDir: S.cwd }); }
        }) }, "+ Dateien"),
        h("button", { onclick: () => fsAction(async () => {
          const p = await invoke("pick_folder");
          if (p) { S.fsProgress = { label: "Verschlüssele …", done: 0, total: 1 }; renderStick(); await invoke("fs_add", { sources: [p], destDir: S.cwd }); }
        }) }, "+ Ordner hinzufügen"),
        h("button", { onclick: () => fsAction(async () => {
          const n = await askText("Neuer Ordner", "Name"); if (n) await invoke("fs_mkdir", { path: childPath(n) });
        }) }, "Neuer Ordner"),
        h("span", { class: "grow" }),
        h("button", { disabled: !one || one.is_dir, onclick: () => fsAction(() => invoke("fs_open", { path: one.path })) }, "Öffnen"),
        h("button", { disabled: !selected.length, onclick: () => fsAction(async () => {
          const d = await invoke("pick_folder"); if (d) { S.fsProgress = { label: "Entschlüssele …", done: 0, total: 0 }; renderStick(); await invoke("fs_export", { paths: selected, destDir: d }); }
        }) }, "Exportieren"),
        h("button", { disabled: !one, onclick: () => fsAction(async () => {
          const n = await askText("Umbenennen", "Neuer Name", one.name); if (n && n !== one.name) await invoke("fs_rename", { from: one.path, to: childPath(n) });
        }) }, "Umbenennen"),
        h("button", { class: "danger", disabled: !selected.length, onclick: () => fsAction(async () => {
          if (await confirmBox("Löschen", `${selected.length} Element(e) endgültig aus dem Tresor löschen?`, "Löschen", true)) await invoke("fs_remove", { paths: selected });
        }) }, "Löschen")),
      crumbs,
      S.fsProgress ? h("div", { style: "margin:10px 0" }, h("div", { id: "fslabel", class: "small" }, S.fsProgress.label), h("div", { class: "progress" }, h("div", { id: "fsbar", style: "width:3%" }))) : null,
      S.files.length ? h("table", { class: "files" }, h("thead", {}, h("tr", {}, h("th", {}, "Name"), h("th", {}, "Größe"), h("th", {}, "Geändert"))), h("tbody", {}, rows))
        : h("p", { class: "muted", style: "margin-top:16px" }, "Dieser Ordner ist leer. Füge Dateien mit „+ Dateien“ hinzu."),
      h("p", { class: "muted small", style: "margin-top:12px" }, `Gesamt im Tresor: ${fmtSize(S.total)} · Doppelklick öffnet. „Öffnen“ legt eine temporäre Kopie an, die beim Sperren gelöscht wird; „Exportieren“ ist sicherer.`)));
}
listen("fs-progress", (p) => {
  const l = document.getElementById("fslabel"), b = document.getElementById("fsbar");
  if (l) l.textContent = p.total ? `${p.label} (${fmtSize(p.done)} von ${fmtSize(p.total)})` : `${p.label} (${fmtSize(p.done)})`;
  if (b && p.total) b.style.width = Math.max(3, p.done / p.total * 100) + "%";
});

// ---------- Start ----------
(async () => {
  const info = await invoke("app_info");
  if (info.mode === "stick") startStick(); else renderCreator();
})();
