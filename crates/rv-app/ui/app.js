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
  title: "", introText: "", video: null, password: "", password2: "",
  stations: [],     // {type, ...}
  previews: {},     // Pfad -> Data-URL
  result: null, creating: false, progress: { step: "", pct: 0 }, error: null, limitOn: false, limitMax: 5,
  levelsOn: false, // Stationen in Ebenen aufteilen; st.newLevel markiert den Beginn einer Ebene
};

// Ende (exklusiv) der Stationen je Ebene; leer = eine Ebene.
function levelEnds() {
  if (!C.levelsOn) return [];
  const ends = [];
  C.stations.forEach((st, i) => { if (i > 0 && st.newLevel) ends.push(i); });
  ends.push(C.stations.length);
  return ends.length > 1 ? ends : [];
}
function levelOf(idx) { return levelEnds().filter((e) => e <= idx).length; }
const STEPS = ["Stick", "Intro", "Stationen", "Stärke", "Schreiben"];
const MAX_WORDS = 8, MIN_IMAGES = 2, MAX_IMAGES = 25;

async function preview(path) {
  if (!C.previews[path]) C.previews[path] = await invoke("image_preview", { path, max: 700 });
  return C.previews[path];
}

function stepsBar() {
  return h("div", { class: "steps" }, STEPS.map((s, i) =>
    h("span", { class: i === C.step ? "on" : i < C.step ? "done" : "" }, `${i + 1}. ${s}`)));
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
  const views = [viewTarget, viewIntro, viewStations, viewStrength, viewWrite];
  // Innerhalb eines Schritts (z. B. Antwort hinzufügen) Scrollposition halten statt nach oben zu springen.
  const keep = C.lastStep === C.step ? window.scrollY : null;
  C.lastStep = C.step;
  Promise.resolve(views[C.step]()).then((v) => {
    mount(h("div", { class: "wrap" },
      h("div", { class: "row spread" }, h("h1", {}, "riddle-vault"), h("span", { class: "muted small" }, "Rätsel-Stick erstellen")),
      stepsBar(), v));
    if (keep !== null) window.scrollTo(0, keep);
    if (C.focusAdd != null) { document.querySelector(`[data-add="${C.focusAdd}"]`)?.focus({ preventScroll: true }); C.focusAdd = null; }
  });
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
function introValid() { return C.title.trim().length > 0 && C.password === C.password2; }

function passwordBubbles() {
  return C.password.trim()
    ? bubbles([["+", "Video, Bilder, Fragen und Hinweise sieht nur, wer das Passwort kennt."],
        ["+", "Das Passwort ist zusätzlich zum Rätsel nötig: Wer alle Antworten kennt, kommt ohne Passwort trotzdem nicht hinein."],
        ["-", "Passwort vergessen = Rätsel unlösbar. Dann hilft nur noch der Notfall-Code."]])
    : bubbles([["-", "Ohne Passwort: Auf dem Stick sind Video und Bilder zwar verschlüsselt (im Explorer nicht zu öffnen), aber jeder, der Start.html öffnet und nur Enter drückt, sieht sie."],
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
    h("label", {}, "Video (optional, am besten MP4 mit H.264)"),
    h("div", { class: "row" },
      h("button", { onclick: async () => {
        const [p] = await invoke("pick_files", { kind: "video", multiple: false });
        if (p) { C.video = p; renderCreator(); }
      } }, C.video ? "Anderes Video" : "Video wählen"),
      C.video ? h("code", {}, C.video) : h("span", { class: "muted" }, "kein Video"),
      C.video ? h("button", { class: "link", onclick: () => { C.video = null; renderCreator(); } }, "entfernen") : null),
    navButtons(introValid()));
}

// --- Schritt 3: Stationen ---
async function stationEditor(st, idx) {
  const rerender = () => renderCreator();
  const remove = h("button", { class: "danger", onclick: () => { C.stations.splice(idx, 1); rerender(); } }, "Station löschen");
  const move = (d) => { const j = idx + d; if (j < 0 || j >= C.stations.length) return; [C.stations[idx], C.stations[j]] = [C.stations[j], C.stations[idx]]; rerender(); };
  const lvl = levelEnds().length ? ` · Ebene ${levelOf(idx) + 1}` : "";
  const head = (title) => h("div", { class: "head" }, h("h3", {}, `Station ${idx + 1}: ${title}`, h("span", { class: "muted small" }, lvl)),
    h("div", { class: "row" }, h("button", { onclick: () => move(-1), title: "nach oben" }, "↑"), h("button", { onclick: () => move(1), title: "nach unten" }, "↓"), remove));
  const hint = [h("label", {}, "Hinweis (optional, wird angezeigt)"),
    h("input", { type: "text", value: st.hint, oninput: (e) => st.hint = e.target.value })];

  if (st.type === "image_sequence") {
    const srcs = await Promise.all(st.images.map(preview));
    const n = st.images.length;
    return h("div", { class: "panel station" }, head("Bilder anklicken"),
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

  // Frage
  const box = h("div", { class: "panel station" }, head("Frage"));
  const infos = await Promise.all(st.answers.map((a) => invoke("lookup_concept", { concept: a.concept })));
  st.answers.forEach((a, i) => {
    const inf = infos[i];
    a.words = inf.words.length;
    // Eigene Synonyme (weitere Antworten) zählen standardmäßig nur als das Wort selbst,
    // sonst würde z. B. „Trabbi“ still die ganze Thesaurus-Gruppe („Pappe“, „Gehhilfe“ …) mitbringen.
    if (st.mode === "synonyms" && inf.words.length === 1 && inf.synsets.length && !a.own) {
      if (!inf.synsets.some((x) => x.key === a.key)) a.key = inf.synsets[0].key;
    } else a.key = inf.exact_key;
  });
  st.words = Math.max(0, ...st.answers.map((a) => a.words));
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
        h("button", { class: "x", title: "entfernen", onclick: () => { st.answers.splice(i, 1); rerender(); } }, "×")));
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
      Promise.all(valid.map((a) => invoke("test_answer", { mode: st.mode, words, keys: [a.key], text }))),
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

  const multi = st.answers.length > 1;
  box.append(
    h("label", {}, "Frage"),
    h("input", { type: "text", value: st.text, placeholder: "z. B. Wo waren wir im Sommer 2019?", oninput: (e) => { st.text = e.target.value; setNext(C.stations.length > 0 && C.stations.every(stationValid)); } }),
    h("label", {}, `Richtige Antworten (je 1–${MAX_WORDS} Schlüsselwörter; weitere Antworten = eigene Synonyme)`),
    ...answerRows,
    h("div", { class: "row", style: "margin-top:6px" }, h("div", { class: "grow" }, addInput), h("button", { onclick: addAnswer }, "Hinzufügen")),
    h("label", {}, "Wie streng?"),
    h("label", { class: "check" }, h("input", { type: "radio", name: "m" + idx, checked: st.mode === "exact", onchange: () => { st.mode = "exact"; rerender(); } }), "Nur Wortformen („Hunde“ = „Hund“, Groß/klein egal)"),
    h("label", { class: "check" }, h("input", { type: "radio", name: "m" + idx, checked: st.mode === "synonyms", onchange: () => { st.mode = "synonyms"; rerender(); } }), "Zusätzlich Synonyme aus dem Thesaurus"),
    bubbles([
      multi ? ["-", "Mehrere Antworten: Diese Frage kann für sich allein geknackt werden und zählt kaum zur Sicherheit."] : ["+", "Genau eine Antwort: Die Frage zählt voll."],
      st.mode === "synonyms" ? ["-", "Synonyme machen das Raten etwas leichter."] : null,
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

function stationValid(st) {
  if (st.type === "image_sequence") return st.images.length >= MIN_IMAGES && st.images.length <= MAX_IMAGES && st.solution.length >= 1;
  if (st.type === "image_point") return !!(st.image && st.point);
  return st.text.trim() && st.answers.length > 0 && st.answers.every((a) => a.key && a.words >= 1 && a.words <= MAX_WORDS);
}

async function viewStations() {
  const editors = [];
  for (let i = 0; i < C.stations.length; i++) {
    const st = C.stations[i];
    if (C.levelsOn && i > 0) editors.push(h("label", { class: "check level-mark" + (st.newLevel ? " on" : "") },
      h("input", { type: "checkbox", checked: st.newLevel, onchange: (e) => { st.newLevel = e.target.checked; renderCreator(); } }),
      st.newLevel ? `Hier beginnt Ebene ${levelOf(i) + 1}` : "Hier eine neue Ebene beginnen"));
    editors.push(await stationEditor(st, i));
  }
  const ends = levelEnds();
  const add = (st) => { C.stations.push(Object.assign({ hint: "" }, st)); renderCreator(); };
  const allValid = C.stations.length > 0 && C.stations.every(stationValid);
  return h("div", {},
    h("div", { class: "panel" },
      h("h2", {}, "Stationen"),
      h("p", { class: "muted" }, "Jede Station ist ein Teil des Rätsels. Erst am Ende zeigt sich, ob alles stimmt; einzelne Stationen werden nie bestätigt. Empfehlung: 6 bis 8 Stationen, davon mindestens 2 mit Bildern."),
      h("div", { class: "row" },
        h("button", { onclick: () => add({ type: "question", text: "", answers: [], mode: "exact", words: 0 }) }, "+ Frage"),
        h("button", { onclick: () => add({ type: "image_sequence", images: [], solution: [], ordered: true }) }, "+ Bilder anklicken"),
        h("button", { onclick: () => add({ type: "image_point", image: null, point: null, grid: "mittel" }) }, "+ Stelle im Bild")),
      h("label", { class: "check", style: "margin-top:12px" },
        h("input", { type: "checkbox", checked: C.levelsOn, onchange: (e) => { C.levelsOn = e.target.checked; renderCreator(); } }),
        "Ebenen verwenden (je mehr Stationen gelöst, desto mehr Daten öffnen sich)"),
      C.levelsOn ? h("p", { class: "muted small" }, ends.length
        ? `${ends.length} Ebenen. Jede Ebene ist ein eigener Tresor. Wer Ebene 1 löst, sieht nur deren Dateien; eine höhere Ebene öffnet alle darunter mit. Der Notfall-Code öffnet alles.`
        : "Setze zwischen den Stationen einen Haken bei „Hier eine neue Ebene beginnen“.") : null,
      C.levelsOn ? bubbles([["-", "Jede Ebene ist nur so stark wie ihre eigenen Stationen. Eine Ebene mit einer einzigen Frage ist schnell geknackt."],
        ["+", "Die wichtigsten Daten gehören in die oberste Ebene: Dort zählen alle Stationen zusammen."]]) : null),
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
  return { type: "question", text: st.text, mode: st.mode, words: st.words, keys: [...new Set(st.answers.map((a) => a.key))], hint: st.hint };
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
  const s = await invoke("strength", { stations: C.stations.map(toReq), levels: ends.length ? ends : null, password: C.password });
  const labels = C.stations.map((st, i) => `Station ${i + 1}: ${st.type === "question" ? "Frage" : st.type === "image_point" ? "Stelle im Bild" : "Bilder"}`);
  return h("div", { class: "panel" },
    h("h2", {}, "Wie sicher ist das Rätsel?"),
    h("p", { class: "muted" }, "Grobe Schätzung. Wer den Stick kopiert, kann am PC beliebig oft raten. Jeder Versuch kostet etwa eine Sekunde; 60 Bit entsprechen Milliarden Jahren Rechenzeit."),
    ends.length ? h("p", { class: "small" }, "Ganzes Rätsel (oberste Ebene):") : null,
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
      : msg("warn", "Kein Start-Passwort: Wer Start.html öffnet, sieht Video, Bilder und Fragen. Auf dem Stick selbst sind sie trotzdem verschlüsselt."),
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

function formatNote() {
  return h("div", { class: "msg info" },
    h("strong", {}, "Schutz vor Formatieren: "),
    "Formatieren lässt sich per Software nicht verhindern. Wer den Stick formatiert, kommt nicht an die Daten, zerstört sie aber. ",
    "Empfehlung: einen Stick mit Hardware-Schreibschutzschalter verwenden. ",
    "Optional: eine Kopie des Stick-Inhalts (bleibt verschlüsselt) an einem zweiten Ort aufbewahren.");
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
      formatNote(),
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
      h("li", {}, `${C.stations.length} Stationen` + (levelEnds().length ? `, ${levelEnds().length} Ebenen` : "")),
      h("li", {}, C.video ? "Intro mit Video (verschlüsselt)" : "Intro ohne Video"),
      h("li", {}, C.password.trim() ? "Start-Passwort gesetzt" : "Start-Passwort leer (wird trotzdem abgefragt)")),
    h("div", { class: "panel", style: "background:var(--panel2)" },
      h("h3", {}, "Versuche"),
      h("label", { class: "check" }, h("input", { type: "checkbox", checked: C.limitOn, onchange: (e) => { C.limitOn = e.target.checked; renderCreator(); } }), "Anzahl der Versuche begrenzen"),
      C.limitOn ? h("div", { class: "row", style: "margin-top:6px" }, h("span", {}, "Erlaubte Versuche:"),
        h("input", { type: "text", value: String(C.limitMax), style: "width:90px", oninput: (e) => C.limitMax = parseInt(e.target.value, 10) || 0 })) : null,
      C.limitOn ? h("p", { class: "muted small", style: "margin-top:6px" }, "Sind alle Versuche verbraucht, ist das Rätsel gesperrt. Öffnen geht dann nur noch mit dem Notfall-Code, danach zählen die Versuche neu.") : null,
      bubbles([C.limitOn ? ["+", "Hilft gegen Leute, die am Stick herumprobieren."] : ["-", "Unbegrenzte Versuche: Man kann beliebig oft raten."],
        ["-", "Wer den Stick vorher kopiert, umgeht jedes Limit."]])),
    msg("warn", "Merke dir die Antworten gut. Ohne Rätsel-Lösung oder Notfall-Code sind die Daten nicht wiederherstellbar."),
    formatNote(),
    C.error ? msg("err", C.error) : null,
    h("div", { class: "row spread" },
      h("button", { onclick: () => { C.step--; renderCreator(); } }, "← Zurück"),
      h("button", { class: "primary", onclick: async () => {
        if (C.limitOn && !(C.limitMax >= 1 && C.limitMax <= 999)) { C.error = "Bitte eine Versuchsanzahl zwischen 1 und 999 eintragen."; return renderCreator(); }
        C.creating = true; C.error = null; renderCreator();
        try {
          C.result = await invoke("create_stick", { req: {
            target: C.target, title: C.title, intro_text: C.introText, video: C.video, password: C.password, stations: C.stations.map(toReq),
            attempts: C.limitOn ? { max: C.limitMax, on_exhausted: "lock" } : null, levels: levelEnds() } });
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
async function refreshLevels() { S.open = await invoke("stick_levels").catch(() => S.levels.map(() => false)); }
function startLevel(k) { S.level = k; S.cur = levelRange()[0]; S.unlockMsg = null; S.phase = "riddle"; renderStick(); }

async function startStick() {
  S.error = null; S.stations = null; S.intro = null;
  // Zuerst immer das Start-Passwort (neue Sticks). Alte Sticks ohne Passwort gehen direkt weiter.
  S.gate = await invoke("stick_gate").catch(() => ({ sealed: false, open: false, title: "" }));
  if (S.gate.sealed && !S.gate.open) { S.phase = "gate"; S.gateMsg = null; return renderStick(); }
  await loadStickContent();
}

async function loadStickContent() {
  S.phase = "intro"; S.error = null;
  mount(h("div", { class: "center muted" }, "Lade …"));
  S.intro = await invoke("stick_intro").catch((e) => { S.error = errText(e); return {}; });
  S.attempts = await invoke("stick_attempts").catch(() => null);
  renderStick();
  const view = await invoke("stick_riddle").catch((e) => { S.error = errText(e); return { stations: [], levels: [0] }; });
  S.stations = view.stations; S.levels = view.levels;
  await refreshLevels();
  const note = document.getElementById("levelnote");
  if (note) note.replaceChildren(...levelNote());
  S.inputs = S.stations.map((st) =>
    st.type === "image_sequence" ? { type: st.type, selection: [] } :
    st.type === "image_point" ? { type: st.type, point: null } : { type: "question", text: "" });
}

function renderStick() {
  if (S.phase === "gate") return mount(viewGate());
  if (S.phase === "intro") return mount(viewIntroScreen());
  if (S.phase === "riddle") return viewRiddle().then((v) => mount(v));
  if (S.phase === "recovery") return mount(viewRecovery());
  if (S.phase === "files") return viewFiles().then((v) => mount(v));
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

function viewIntroScreen() {
  const i = S.intro || {};
  return h("div", { class: "wrap intro" },
    h("h1", { style: "font-size:32px;margin-top:20px" }, i.title || "riddle-vault"),
    i.video_path ? h("video", { src: T.core.convertFileSrc(i.video_path), controls: true, autoplay: true, playsinline: true }) : null,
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
  if (st.type === "image_point") return !!inp.point;
  return inp.text.trim().length > 0;
}

async function viewRiddle() {
  if (!S.stations) return h("div", { class: "center muted" }, "Lade Rätsel …");
  if (S.error) return h("div", { class: "wrap" }, msg("err", S.error));
  const st = S.stations[S.cur], inp = S.inputs[S.cur];
  const [from, to] = levelRange();
  const last = S.cur === to - 1;
  const multi = S.levels.length > 1;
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
    last ? (multi ? `Ebene ${S.level + 1} entsperren` : "Entsperren") : "Weiter →");
  return h("div", { class: "wrap" },
    h("div", { class: "dots" }, S.stations.slice(from, to).map((_, i) => h("i", { class: from + i <= S.cur ? "on" : "" }))),
    h("div", { class: "panel" },
      h("div", { class: "muted small" }, (multi ? `Ebene ${S.level + 1} von ${S.levels.length} · ` : "") + `Station ${S.cur - from + 1} von ${to - from}`),
      st.hint ? h("p", { class: "muted" }, "Hinweis: " + st.hint) : null,
      body),
    S.busy ? h("div", { class: "panel" }, h("p", { id: "ustep" }, "Prüfe das Rätsel …"), h("div", { class: "progress" }, h("div", { id: "ubar", style: "width:5%" }))) : null,
    S.unlockMsg ? S.unlockMsg : null,
    h("div", { class: "row spread" },
      h("button", { disabled: S.busy, onclick: () => { if (S.cur > from) S.cur--; else S.phase = S.open.some(Boolean) ? "files" : "intro"; S.unlockMsg = null; renderStick(); } }, "← Zurück"),
      nextBtn));
}

async function doUnlock() {
  S.busy = true; S.unlockMsg = null; renderStick();
  try {
    const [from, to] = levelRange();
    const inputs = S.inputs.slice(from, to).map((i) => i.type === "image_point" ? { type: i.type, x: i.point.x, y: i.point.y } : i);
    const r = await invoke("stick_unlock", { level: S.level, inputs });
    S.busy = false;
    if (r.result === "unlocked") { await refreshLevels(); S.fsLevel = S.level; S.phase = "files"; S.cwd = "/"; S.sel.clear(); }
    else if (r.result === "too_many") S.unlockMsg = msg("warn", "Deine Antworten enthalten zu viele Wörter. Bitte die Antworten kürzer fassen und erneut versuchen.");
    else {
      S.attempts = r.attempts;
      if (r.result === "no_attempts_left" || (r.attempts && r.attempts.state !== "remaining" && r.attempts.state !== "unlimited")) { S.phase = "intro"; return renderStick(); }
      const left = r.attempts && r.attempts.state === "remaining" ? ` Noch ${r.attempts.left} Versuch(e).` : "";
      S.unlockMsg = msg("err", "Das Rätsel ist nicht gelöst. Welche Station falsch ist, verrät der Stick nicht – prüfe deine Antworten." + left); S.cur = levelRange()[0];
    }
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
      if (ok) { await refreshLevels(); S.fsLevel = S.open.length - 1; S.attempts = await invoke("stick_attempts").catch(() => null); S.phase = "files"; S.cwd = "/"; return renderStick(); }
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
async function refreshFiles() {
  S.files = await invoke("fs_list", { level: S.fsLevel, dir: S.cwd });
  S.total = (await invoke("fs_stats", { level: S.fsLevel })).total_size;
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
    h("button", { onclick: () => { S.cwd = "/"; S.sel.clear(); renderStick(); } }, S.levels.length > 1 ? `Ebene ${S.fsLevel + 1}` : "Tresor"),
    parts.map((p, i) => [h("span", { class: "muted" }, "›"),
      h("button", { onclick: () => { S.cwd = "/" + parts.slice(0, i + 1).join("/"); S.sel.clear(); renderStick(); } }, p)]));
  const rows = S.files.map((f) => h("tr", {
      class: S.sel.has(f.path) ? "sel" : "",
      onclick: (e) => { if (!(e.ctrlKey || e.metaKey)) S.sel.clear(); S.sel.has(f.path) ? S.sel.delete(f.path) : S.sel.add(f.path); renderStick(); },
      ondblclick: () => { if (f.is_dir) { S.cwd = f.path; S.sel.clear(); renderStick(); } else fsAction(() => invoke("fs_open", { level: S.fsLevel, path: f.path })); } },
    h("td", {}, (f.is_dir ? "📁 " : "📄 ") + f.name), h("td", {}, f.is_dir ? "" : fmtSize(f.size)), h("td", { class: "muted small" }, fmtDate(f.modified))));
  return h("div", { class: "wrap" },
    h("div", { class: "row spread" }, h("h1", {}, (S.intro && S.intro.title) || "Tresor"),
      h("button", { onclick: async () => { await invoke("stick_lock"); await refreshLevels(); S.attempts = await invoke("stick_attempts").catch(() => null); S.sel.clear(); startStick(); } }, "🔒 Sperren")),
    S.levels.length > 1 ? h("div", { class: "row tabs" },
      S.levels.map((_, k) => h("button", { class: k === S.fsLevel ? "primary" : "", disabled: !S.open[k],
        onclick: () => { S.fsLevel = k; S.cwd = "/"; S.sel.clear(); renderStick(); } }, (S.open[k] ? "" : "🔒 ") + `Ebene ${k + 1}`)),
      h("span", { class: "grow" }),
      firstClosed() >= 0 ? h("button", { onclick: () => startLevel(firstClosed()) }, `Ebene ${firstClosed() + 1} freischalten →`) : null) : null,
    h("div", { class: "panel" },
      h("div", { class: "row", style: "margin-bottom:12px" },
        h("button", { class: "primary", onclick: () => fsAction(async () => {
          const ps = await invoke("pick_files", { kind: "any", multiple: true });
          if (ps.length) { S.fsProgress = { label: "Verschlüssele …", done: 0, total: 1 }; renderStick(); await invoke("fs_add", { level: S.fsLevel, sources: ps, destDir: S.cwd }); }
        }) }, "+ Dateien"),
        h("button", { onclick: () => fsAction(async () => {
          const p = await invoke("pick_folder");
          if (p) { S.fsProgress = { label: "Verschlüssele …", done: 0, total: 1 }; renderStick(); await invoke("fs_add", { level: S.fsLevel, sources: [p], destDir: S.cwd }); }
        }) }, "+ Ordner hinzufügen"),
        h("button", { onclick: () => fsAction(async () => {
          const n = await askText("Neuer Ordner", "Name"); if (n) await invoke("fs_mkdir", { level: S.fsLevel, path: childPath(n) });
        }) }, "Neuer Ordner"),
        h("span", { class: "grow" }),
        h("button", { disabled: !one || one.is_dir, onclick: () => fsAction(() => invoke("fs_open", { level: S.fsLevel, path: one.path })) }, "Öffnen"),
        h("button", { disabled: !selected.length, onclick: () => fsAction(async () => {
          const d = await invoke("pick_folder"); if (d) { S.fsProgress = { label: "Entschlüssele …", done: 0, total: 0 }; renderStick(); await invoke("fs_export", { level: S.fsLevel, paths: selected, destDir: d }); }
        }) }, "Exportieren"),
        h("button", { disabled: !one, onclick: () => fsAction(async () => {
          const n = await askText("Umbenennen", "Neuer Name", one.name); if (n && n !== one.name) await invoke("fs_rename", { level: S.fsLevel, from: one.path, to: childPath(n) });
        }) }, "Umbenennen"),
        h("button", { class: "danger", disabled: !selected.length, onclick: () => fsAction(async () => {
          if (await confirmBox("Löschen", `${selected.length} Element(e) endgültig aus dem Tresor löschen?`, "Löschen", true)) await invoke("fs_remove", { level: S.fsLevel, paths: selected });
        }) }, "Löschen")),
      crumbs,
      S.fsProgress ? h("div", { style: "margin:10px 0" }, h("div", { id: "fslabel", class: "small" }, S.fsProgress.label), h("div", { class: "progress" }, h("div", { id: "fsbar", style: "width:3%" }))) : null,
      S.files.length ? h("table", { class: "files" }, h("thead", {}, h("tr", {}, h("th", {}, "Name"), h("th", {}, "Größe"), h("th", {}, "Geändert"))), h("tbody", {}, rows))
        : h("p", { class: "muted", style: "margin-top:16px" }, "Dieser Ordner ist leer. Füge Dateien mit „+ Dateien“ hinzu."),
      h("p", { class: "muted small", style: "margin-top:12px" }, `${S.levels.length > 1 ? `Gesamt in Ebene ${S.fsLevel + 1}` : "Gesamt im Tresor"}: ${fmtSize(S.total)} · Doppelklick öffnet. ` + (APP.web
        ? "„Öffnen“ zeigt die Datei in einem neuen Tab (nur im Arbeitsspeicher); „Exportieren“ speichert sie entschlüsselt in einen Ordner."
        : "„Öffnen“ legt eine temporäre Kopie an, die beim Sperren gelöscht wird; „Exportieren“ ist sicherer."))));
}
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
