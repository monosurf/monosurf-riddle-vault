// riddle-vault im Browser: stellt dieselbe Schnittstelle bereit wie die Desktop-App
// (window.__TAURI__.core.invoke / event.listen), damit die Oberfläche unverändert bleibt.
// Dateizugriff über die File System Access API (Edge/Chrome), Rechnen im Worker (WebAssembly).
"use strict";

(() => {
  // Neue Sticks: unauffällige Namen (cache, assets). Alte Sticks: vault, riddle.
  let VAULT = "cache", RIDDLE = "assets"; const INTRO = "intro";
  const levelDir = (k) => (k === 0 ? VAULT : `${VAULT}-${k + 1}`);
  const $ = (id) => document.getElementById(id);

  // ---------------------------------------------------------------- Ereignisse
  const listeners = {};
  function emit(ev, payload) { (listeners[ev] || []).forEach((f) => { try { f({ payload }); } catch (e) { console.error(e); } }); }

  // ---------------------------------------------------------------- Worker
  function b64bytes(s) {
    const bin = atob(s.replace(/\s+/g, ""));
    const u = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i);
    return u;
  }
  async function gunzipText(bytes) {
    const s = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));
    return await new Response(s).text();
  }

  let worker, seq = 0;
  const pending = new Map();
  const workerReady = (async () => {
    worker = new Worker(URL.createObjectURL(new Blob([$("rv-worker").textContent], { type: "text/javascript" })));
    const wasm = b64bytes($("rv-wasm").textContent);
    const thesaurus = await gunzipText(b64bytes($("rv-thesaurus").textContent));
    const glue = $("rv-glue").textContent;
    return await new Promise((resolve, reject) => {
      worker.onmessage = (e) => {
        const m = e.data;
        if ("init" in m) { worker.onmessage = onWorker; resolve(m.init); }
        else if (m.initError) reject(new Error(m.initError));
      };
      worker.postMessage({ init: { glue, wasm, thesaurus } }, [wasm.buffer]);
    });
  })();
  function onWorker(e) {
    const m = e.data, p = pending.get(m.id);
    if (!p) return;
    if (m.progress) { p.onProgress && p.onProgress(m.progress); return; }
    pending.delete(m.id);
    if ("err" in m) p.reject(m.err); else p.resolve(m.ok);
  }
  async function call(fn, args = [], onProgress, transfer = []) {
    await workerReady;
    const id = ++seq;
    return new Promise((resolve, reject) => {
      pending.set(id, { resolve, reject, onProgress });
      worker.postMessage({ id, fn, args }, transfer);
    });
  }

  // ---------------------------------------------------------------- Handles
  // Die Oberfläche arbeitet mit "Pfaden" (Strings). Hier sind das Schlüssel auf Datei-/Ordner-Handles.
  const reg = new Map();
  let regSeq = 0;
  function token(obj, name) { const t = `${name}  #${++regSeq}`; reg.set(t, obj); return t; }
  function lookup(t) { const o = reg.get(t); if (!o) throw "Datei nicht mehr verfügbar – bitte erneut auswählen."; return o; }

  const isAbort = (e) => e && (e.name === "AbortError");
  function needApi() {
    if (!window.showDirectoryPicker) throw "Dieser Browser kann nicht auf Ordner zugreifen. Bitte Microsoft Edge oder Google Chrome verwenden.";
  }

  async function getDir(dir, name, create = false) { return dir.getDirectoryHandle(name, { create }); }
  async function tryDir(dir, name) { try { return await dir.getDirectoryHandle(name); } catch { return null; } }
  async function tryFile(dir, name) { try { return await (await dir.getFileHandle(name)).getFile(); } catch { return null; } }
  async function readBytes(dir, name) { const f = await tryFile(dir, name); return f ? new Uint8Array(await f.arrayBuffer()) : null; }
  async function writeBytes(dir, name, data) {
    const w = await (await dir.getFileHandle(name, { create: true })).createWritable();
    await w.write(data); await w.close();
  }
  async function removeEntry(dir, name) { try { await dir.removeEntry(name, { recursive: true }); } catch { /* fehlt schon */ } }
  async function dirAt(root, rel) { let d = root; for (const p of rel.split("/").filter(Boolean)) d = await getDir(d, p, true); return d; }
  async function writePath(root, rel, data) {
    const parts = rel.split("/"); const name = parts.pop();
    await writeBytes(await dirAt(root, parts.join("/")), name, data);
  }

  async function ensurePermission(h) {
    if (!h.queryPermission) return;
    if ((await h.queryPermission({ mode: "readwrite" })) === "granted") return;
    if ((await h.requestPermission({ mode: "readwrite" })) !== "granted") throw "Ohne Schreibrecht für den Ordner geht es nicht.";
  }

  // Erkennt neue (cache/assets) und alte (vault/riddle) Sticks und stellt die Namen entsprechend ein.
  const SYSTEM_ENTRIES = ["System Volume Information", "$RECYCLE.BIN"];
  async function countFiles(dir) {
    let n = 0;
    for await (const [name, e] of dir.entries()) {
      if (SYSTEM_ENTRIES.includes(name)) continue;
      n += e.kind === "directory" ? await countFiles(e) : 1;
    }
    return n;
  }

  async function isStick(dir) {
    for (const [v, r] of [["cache", "assets"], ["vault", "riddle"]]) {
      const d = await tryDir(dir, v);
      if (d && (await tryFile(d, "header.json"))) { VAULT = v; RIDDLE = r; return true; }
    }
    return false;
  }

  // ---------------------------------------------------------------- Bilder
  async function decodeImage(file) {
    try { return await createImageBitmap(file, { imageOrientation: "from-image" }); }
    catch { throw `Bild ${file.name} kann nicht gelesen werden.`; }
  }
  async function toJpeg(file, max, quality) {
    const img = await decodeImage(file);
    const s = Math.min(1, max / Math.max(img.width, img.height));
    const c = document.createElement("canvas");
    c.width = Math.max(1, Math.round(img.width * s)); c.height = Math.max(1, Math.round(img.height * s));
    const g = c.getContext("2d"); g.fillStyle = "#fff"; g.fillRect(0, 0, c.width, c.height);
    g.drawImage(img, 0, 0, c.width, c.height); img.close && img.close();
    return await new Promise((res) => c.toBlob(res, "image/jpeg", quality));
  }
  const blobToDataUrl = (b) => new Promise((res) => { const r = new FileReader(); r.onload = () => res(r.result); r.readAsDataURL(b); });

  // ---------------------------------------------------------------- Stick-Zustand
  const S = { root: null, levels: 0, hidden: false, urls: [], openUrls: [], videoUrls: null };
  function revoke(list) { list.splice(0).forEach((u) => URL.revokeObjectURL(u)); }

  async function loadStick(dir) {
    await ensurePermission(dir);
    if (!(await isStick(dir))) throw "In diesem Ordner liegt kein riddle-vault-Tresor.";
    const levels = [];
    for (let k = 0; ; k++) {
      const d = await tryDir(dir, levelDir(k));
      const header = d && (await readBytes(d, "header.json"));
      if (!header) break;
      levels.push({ header, index: await readBytes(d, "index.bin") });
    }
    await call("stick_load", [levels]);
    forgetDecrypted();
    S.root = dir; S.levels = levels.length;
    S.hidden = await call("stick_is_hidden");
  }
  // Entschlüsselte Bilder/Video/Dateien aus dem Speicher werfen.
  function forgetDecrypted() { revoke(S.urls); revoke(S.openUrls); if (S.videoUrls) { S.videoUrls.forEach((u) => URL.revokeObjectURL(u)); S.videoUrls = null; } }
  async function introConfig() {
    const d = await tryDir(root(), INTRO);
    try { return { dir: d, cfg: JSON.parse(new TextDecoder().decode(await readBytes(d, "intro.json"))) }; }
    catch { return { dir: d, cfg: {} }; }
  }
  function root() { if (!S.root) throw "Kein Stick geöffnet"; return S.root; }
  async function vaultDir(level) { return getDir(root(), levelDir(level)); }
  // Ordner mit den verschlüsselten Dateien (bei verborgenen Ebenen für alle derselbe).
  async function dataDir(level, create = false) { return getDir(await vaultDir(S.hidden ? 0 : level), "data", create); }
  async function readAttempts() { return readBytes(await vaultDir(0), "attempts.json"); }

  async function applyChange(level, ch) {
    const d = await vaultDir(level);
    await writeBytes(d, "index.bin", ch.index);
    if (ch.drop_blobs && ch.drop_blobs.length) {
      const data = await dataDir(level);
      for (const b of ch.drop_blobs) await removeEntry(data, b);
    }
  }

  // Eine Datei verschlüsselt in den Tresor schreiben.
  async function addFile(level, file, dest, onBytes) {
    if ((await call("fs_free_bytes", [level])) != null) return addPooled(level, file, dest, onBytes);
    const ws = await call("fs_write_begin", [level, dest]);
    const data = await dataDir(level, true);
    const fh = await data.getFileHandle(ws.blob, { create: true });
    const w = await fh.createWritable();
    try {
      await w.write(ws.header);
      const size = file.size;
      for (let off = 0; ; off += ws.chunk_size) {
        const end = Math.min(off + ws.chunk_size, size), last = end >= size;
        const pt = new Uint8Array(await file.slice(off, end).arrayBuffer());
        const ct = await call("fs_write_chunk", [ws.handle, pt, last], null, [pt.buffer]);
        await w.write(ct);
        onBytes(end);
        if (last) break;
      }
      await w.close();
    } catch (e) {
      try { await w.abort(); } catch { /* egal */ }
      await removeEntry(data, ws.blob);
      call("fs_write_abort", [ws.handle]);
      throw e;
    }
    await applyChange(level, await call("fs_write_commit", [ws.handle, file.size]));
  }

  // Aufgefüllter Stick: die Datei in freie Blöcke des eigenen Kontingents schreiben.
  async function addPooled(level, file, dest, onBytes) {
    const free = await call("fs_free_bytes", [level]);
    if (file.size > free) throw `Kein Platz mehr in diesem Bereich (frei: ${Math.floor(free / 1048576)} MB).`;
    const ws = await call("pool_write_begin", [level, dest]);
    const data = await dataDir(level, true);
    for (let off = 0; off < file.size; off += ws.chunk_size) {
      const end = Math.min(off + ws.chunk_size, file.size);
      const pt = new Uint8Array(await file.slice(off, end).arrayBuffer());
      const b = await call("pool_write_chunk", [ws.handle, pt], null, [pt.buffer]);
      await writeBytes(data, b.name, b.data);
      onBytes(end);
    }
    await applyChange(level, await call("pool_write_commit", [ws.handle, file.size]));
  }

  // Rauschen (einige Blöcke) bzw. Auffrischen (alle): Blöcke und Verzeichnisse neu schreiben.
  let cancelled = false;
  async function renew(full) {
    const picks = await call("pool_picks", [full]);
    if (!picks.length) return false;
    cancelled = false;
    const data = await dataDir(0);
    for (let i = 0; i < picks.length && !cancelled; i++) {
      const old = await readBytes(data, picks[i].name);
      if (old) {
        const neu = await call("pool_renew", [picks[i].n, old], null, [old.buffer]);
        if (neu.length) await writeBytes(data, picks[i].name, neu);
      }
      if (full) emit("refresh-progress", { done: i + 1, total: picks.length });
    }
    for (let k = 0; k < S.levels; k++) {
      const d = await vaultDir(k);
      const idx = await readBytes(d, "index.bin");
      await writeBytes(d, "index.bin", await call("pool_renew_index", [k, idx], null, [idx.buffer]));
    }
    return !cancelled;
  }

  // Eine Datei aus dem Tresor entschlüsseln; `sink(bytes)` erhält die Blöcke der Reihe nach.
  async function readFile(level, path, sink, onBytes) {
    if ((await call("fs_free_bytes", [level])) != null) {
      const r = await call("pool_read_begin", [level, path]);
      const dir = await dataDir(level);
      let done = 0;
      for (const [i, name] of r.names.entries()) {
        const block = await readBytes(dir, name);
        if (!block) throw "Datei beschädigt (ein Block fehlt).";
        const pt = await call("pool_read_chunk", [r.handle, i, block], null, [block.buffer]);
        done += pt.length;
        await sink(pt);
        onBytes && onBytes(done);
      }
      return;
    }
    const rs = await call("fs_read_begin", [level, path]);
    const data = await dataDir(level);
    await readBlob(rs, await (await data.getFileHandle(rs.blob)).getFile(), sink, onBytes);
  }
  // Verschlüsselte Datei (Tresor-Blob oder Intro-Video) blockweise entschlüsseln.
  async function readBlob(rs, blob, sink, onBytes) {
    try {
      const hdr = new Uint8Array(await blob.slice(0, rs.header_len).arrayBuffer());
      const ctl = await call("fs_read_header", [rs.handle, hdr]);
      let off = rs.header_len, n = 0, done = 0;
      for (;;) {
        const end = Math.min(off + ctl, blob.size), last = end >= blob.size;
        const ct = new Uint8Array(await blob.slice(off, end).arrayBuffer());
        const pt = await call("fs_read_chunk", [rs.handle, ct, n, last], null, [ct.buffer]);
        await sink(pt);
        done += pt.length; onBytes && onBytes(done);
        if (last) break;
        off = end; n++;
      }
      if (rs.size && done !== rs.size) throw "Datei beschädigt (Größe passt nicht).";
    } finally { call("fs_read_end", [rs.handle]); }
  }

  const MIME = { jpg: "image/jpeg", jpeg: "image/jpeg", png: "image/png", gif: "image/gif", webp: "image/webp", bmp: "image/bmp", svg: "image/svg+xml",
    pdf: "application/pdf", txt: "text/plain;charset=utf-8", md: "text/plain;charset=utf-8", csv: "text/plain;charset=utf-8", json: "text/plain;charset=utf-8",
    mp4: "video/mp4", webm: "video/webm", m4v: "video/mp4", mov: "video/mp4", mp3: "audio/mpeg", m4a: "audio/mp4", wav: "audio/wav", ogg: "audio/ogg" };
  const extOf = (n) => (n.includes(".") ? n.split(".").pop().toLowerCase() : "");
  const safeName = (n) => n.replace(/[<>:"|?*\\/\u0000-\u001f]/g, "_");

  function readmeText(title) {
    return `${title}\r\n\r\nDieser Stick ist mit riddle-vault verschlüsselt.\r\n\r\n` +
      `Öffnen: Start.html doppelt anklicken (öffnet sich in Edge oder Chrome),\r\n` +
      `dann "Stick öffnen" wählen und diesen Stick (bzw. diesen Ordner) auswählen.\r\n` +
      `Windows ohne Sperre: Start.exe. Linux: Start-Linux.AppImage.\r\n\r\n` +
      `Ordner cache/ und assets/ bitte nicht verändern.\r\n`;
  }

  // Diese Seite als Startprogramm (Start.html) für den Stick.
  function launcherHtml() {
    const doc = document.documentElement.cloneNode(true);
    doc.querySelector("#app").innerHTML = '<div class="center muted">Lade …</div>';
    doc.querySelector("#modal-root").innerHTML = "";
    doc.querySelector("#print-area").innerHTML = "";
    const flag = doc.querySelector("#rv-launcher");
    flag.textContent = "window.RV_LAUNCHER = true;";
    return "<!doctype html>\n" + doc.outerHTML;
  }

  // ---------------------------------------------------------------- Befehle
  const cmd = {
    async app_info() {
      return { mode: window.RV_LAUNCHER ? "launcher" : "creator", web: true, root: null, version: "web", thesaurus_groups: await workerReady };
    },

    async pick_folder() {
      needApi();
      try { const h = await window.showDirectoryPicker({ id: "rv", mode: "readwrite" }); return token(h, h.name); }
      catch (e) {
        if (isAbort(e)) return null;
        if (e && e.name === "SecurityError") throw "Diesen Ordner gibt der Browser nicht frei (z. B. das ganze Laufwerk). Bitte auf dem Stick einen Ordner anlegen, z. B. \"Tresor\", und den auswählen.";
        throw e && e.message ? e.message : String(e);
      }
    },

    async pick_files({ kind, multiple }) {
      const types = kind === "image" ? [{ description: "Bilder", accept: { "image/*": [".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp"] } }]
        : kind === "video" ? [{ description: "Videos", accept: { "video/*": [".mp4", ".webm", ".m4v", ".ogv"] } }] : undefined;
      try {
        if (!window.showOpenFilePicker) return await pickFilesFallback(kind, multiple);
        const hs = await window.showOpenFilePicker({ multiple: !!multiple, types, excludeAcceptAllOption: false, id: "rv-" + kind });
        const out = [];
        for (const h of hs) { const f = await h.getFile(); out.push(token(f, f.name)); }
        return out;
      } catch (e) { if (isAbort(e)) return []; throw e && e.message ? e.message : String(e); }
    },

    async inspect_target({ path }) {
      const d = lookup(path);
      await ensurePermission(d);
      let entries = 0;
      for await (const _ of d.keys()) entries++;
      const preview = [];
      for await (const [n, e] of d.entries()) if (!SYSTEM_ENTRIES.includes(n)) preview.push(e.kind === "directory" ? n + "/" : n);
      preview.sort();
      return { free_bytes: null, has_vault: await isStick(d), entries, files: await countFiles(d), name: d.name, preview };
    },

    // Leert den Stick (kein sicheres Löschen). `files` muss zur aktuellen Dateizahl passen.
    async clear_target({ path, files }) {
      const d = lookup(path);
      await ensurePermission(d);
      const now = await countFiles(d);
      if (now !== files) throw "Der Inhalt hat sich geändert. Bitte den Stick neu wählen.";
      const names = [];
      for await (const [name] of d.entries()) if (!SYSTEM_ENTRIES.includes(name)) names.push(name);
      for (const name of names) await d.removeEntry(name, { recursive: true });
      return now;
    },

    async image_preview({ path, max }) {
      return blobToDataUrl(await toJpeg(lookup(path), max || 400, 0.85));
    },

    lookup_concept: ({ concept }) => call("lookup_concept", [concept]),
    test_answer: ({ mode, words, keys, text, caseSensitive }) => call("test_answer", [mode, words, keys, text, !!caseSensitive]),
    analyze_answer: ({ text }) => call("analyze_answer", [text]),
    check_stations: ({ stations }) => call("check_stations", [stations.map(stripStation)]),
    strength: ({ stations, levels, password, optional, optionalMiss }) => call("strength", [stations.map(stripStation), levels || null, password == null ? null : password, optional || null, optionalMiss || 0]),

    async create_stick({ req }) {
      const target = lookup(req.target);
      await ensurePermission(target);
      const exists = await isStick(target);
      VAULT = "cache"; RIDDLE = "assets"; // neue Sticks immer mit neuen Namen
      if (exists || (await tryDir(target, "cache")) || (await tryDir(target, "vault"))) throw "Auf diesem Stick liegt bereits ein Tresor. Bitte einen leeren Stick oder Ordner wählen.";
      if (!req.stations.length) throw "Mindestens eine Station ist nötig.";
      // Zweiter Stick (Zu zweit): vorab prüfen, dass es ein anderer Ordner ist.
      let keyDir = null;
      if (req.two && req.two.sticks) {
        if (!req.two.key_target) throw "Bitte den zweiten Stick auswählen.";
        keyDir = lookup(req.two.key_target);
        await ensurePermission(keyDir);
        if ((await target.isSameEntry(keyDir)) || (await target.resolve(keyDir)) || (await keyDir.resolve(target))) throw "Der zweite Stick muss ein anderer Ordner oder Stick sein.";
      }
      const stage = (req.decoy && req.decoy.stage) || null;
      if (stage) await call("check_stage", [stage]);
      const p = (step, pct) => emit("create-progress", { step, pct });
      p("Passwort verarbeiten", 0.02);
      // Start-Passwort (darf leer sein): verschlüsselt Bilder, Video, Texte.
      await call("gate_new", [req.password || ""]);
      const riddleDir = await getDir(target, RIDDLE, true);
      const introDir = await getDir(target, INTRO, true);
      const total = Math.max(1, req.stations.reduce((n, s) => n + (s.type === "image_sequence" ? s.images.length : (s.type === "image_point" || s.type === "image_radius" || (s.type === "places" && s.image)) ? 1 : s.type === "match" ? matchImages(s).length : 0), 0));
      let done = 0;
      const store = async (t) => {
        const name = await call("random_image_name");
        const jpeg = new Uint8Array(await (await toJpeg(lookup(t), 1600, 0.88)).arrayBuffer());
        await writeBytes(riddleDir, name, await call("asset_seal", [name, jpeg], null, [jpeg.buffer]));
        p("Rätselbilder speichern", 0.05 + 0.15 * (++done) / total);
        return name;
      };
      const stations = [];
      for (const s of req.stations) {
        if (s.type === "image_sequence") { const images = []; for (const i of s.images) images.push(await store(i)); stations.push({ ...s, images }); }
        else if (s.type === "image_point" || s.type === "image_radius") stations.push({ ...s, image: await store(s.image) });
        else if (s.type === "places" && s.image) stations.push({ ...s, image: await store(s.image) });
        else if (s.type === "match") {
          const st = stripStation(s);
          const items = async (v) => { const o = []; for (const m of v) o.push(m.image ? { image: await store(m.image), word: "" } : m); return o; };
          stations.push({ ...st, left: await items(st.left), right: await items(st.right), map: st.map ? await store(st.map) : null });
        }
        else stations.push(s);
      }
      // Öffentlich bleibt nur der Titel; Text, Video, Fragen und Hinweise sind verschlüsselt.
      const intro = { title: req.title, text: "", video: null, sealed: true };
      // Intro-Videos in Abspielreihenfolge, jedes blockweise verschlüsselt.
      const videoToks = [req.video, ...(req.videos || [])].filter(Boolean);
      const videos = [];
      for (const [vi, tok] of videoToks.entries()) {
        const f = lookup(tok);
        const name = await call("random_image_name");
        const ws = await call("asset_seal_begin", [name]);
        const w = await (await introDir.getFileHandle(name, { create: true })).createWritable();
        try {
          await w.write(ws.header);
          for (let off = 0; ; off += ws.chunk_size) {
            const end = Math.min(off + ws.chunk_size, f.size), last = end >= f.size;
            const pt = new Uint8Array(await f.slice(off, end).arrayBuffer());
            await w.write(await call("asset_seal_chunk", [ws.handle, pt, last], null, [pt.buffer]));
            p(`Intro-Video ${vi + 1} von ${videoToks.length} verschlüsseln`, 0.2 + 0.4 * (vi + (f.size ? end / f.size : 1)) / videoToks.length);
            if (last) break;
          }
          await w.close();
        } catch (e) { try { await w.abort(); } catch { /* egal */ } await removeEntry(introDir, name); throw e; }
        videos.push({ file: name, ext: extOf(f.name) || "mp4" });
      }
      await writeBytes(introDir, "intro.json", new TextEncoder().encode(JSON.stringify(intro, null, 2)));
      p("Schlüssel berechnen (dauert ein paar Sekunden)", 0.65);
      // Inhalt des Scheintresors vorab lesen und packen, damit Fehler früh auffallen.
      let zip = null; const loose = [];
      if (req.decoy) {
        const inZip = [];
        for (const t of req.decoy.zip_files || []) { const f = lookup(t); inZip.push([f.name, new Uint8Array(await f.arrayBuffer())]); }
        zip = await call("decoy_zip", [req.decoy.zip_name || "", req.decoy.doc_name || "", req.decoy.doc_text || "", inZip, req.decoy.zip_password || ""]);
        for (const t of req.decoy.files || []) loose.push(lookup(t));
      }
      // Auffüllen: Blockzahl bestimmen und prüfen, ob der Scheintresor hineinpasst.
      let pool_total = 0, decoy_need = 0;
      if (req.fill_bytes) {
        const block = 4 * 1048576;
        pool_total = Math.min(1 << 17, Math.floor(req.fill_bytes / (await call("pool_slot_len"))));
        for (const f of [...(zip ? [{ size: zip.data.length }] : []), ...loose]) decoy_need += Math.ceil(f.size / block);
        const areas = Math.max(1, (req.levels || []).length) + (req.decoy ? 1 : 0);
        if (pool_total < decoy_need + areas) throw `Die gewählte Größe zum Auffüllen ist zu klein: mindestens ${(decoy_need + areas) * 4 + 4} MB.`;
      }
      cancelled = false;
      const r = await call("build_vaults", [{ stations, optional: req.optional || [], optional_miss: req.optional_miss || 0, attempts: req.attempts || null, levels: req.levels || [], intro_text: req.intro_text || "", videos, shuffle_images: !!req.shuffle_images, decoy: !!req.decoy, two: req.two ? { owner: req.two.owner, sticks: !!req.two.sticks } : null, pool_total, decoy_need, stage }]);
      p("Tresor anlegen", 0.85);
      for (const d of r.dirs) await dirAt(target, d);
      for (const f of r.files) await writePath(target, f.path, f.data);
      if (pool_total) {
        const data = await dirAt(target, r.dirs[0]);
        const names = [];
        try {
          for (let n = 0; n < pool_total; n++) {
            if (cancelled) throw "Abgebrochen.";
            const b = await call("pool_new_filler", [n]);
            names.push(b.name);
            await writeBytes(data, b.name, b.data);
            p(`Stick auffüllen (${n + 1} von ${pool_total} Blöcken)`, 0.85 + 0.05 * (n + 1) / pool_total);
          }
        } catch (e) {
          // Nur die selbst geschriebenen Dateien wieder entfernen.
          for (const n of names) await removeEntry(data, n);
          for (const f of r.files) if (f.path.startsWith("cache")) await removeEntry(await dirAt(target, f.path.split("/")[0]), f.path.split("/")[1]);
          throw e === "Abgebrochen." ? e : "Auffüllen fehlgeschlagen (Stick voll?): " + (e.message || e);
        }
      }
      if (req.decoy && (zip || loose.length)) {
        p("Scheintresor füllen", 0.88);
        await loadStick(target);
        const m = await readBytes(await getDir(target, INTRO), "intro.bin");
        await call("stick_gate_open", [req.password || "", m]);
        const slot = await call("open_decoy", [r.second || null]);
        const used = [];
        const free = (n) => { let out = n, i = 2; const m2 = /^(.*?)(\.[^.]*)?$/.exec(n); while (used.includes(out.toLowerCase())) out = `${m2[1]} (${i++})${m2[2] || ""}`; used.push(out.toLowerCase()); return out; };
        const files = [...(zip ? [new File([zip.data], zip.name)] : []), ...loose];
        for (const f of files) await addFile(slot, f, "/" + free(safeName(f.name)), () => {});
        await call("stick_lock");
      }
      p("Startprogramm kopieren", 0.92);
      await writeBytes(target, "Start.html", new TextEncoder().encode(launcherHtml()));
      await writeBytes(target, "LIESMICH.txt", new TextEncoder().encode(readmeText(req.title)));
      if (keyDir) await writeBytes(keyDir, "riddle-vault-zweitschluessel.rvkey", new Uint8Array(r.second));
      p("Fertig", 1);
      return { recovery_code: r.recovery_code, launchers: ["Start.html"] };
    },

    async open_stick({ path }) { await loadStick(lookup(path)); },

    async stick_gate() {
      const { cfg } = await introConfig();
      const sealed = !!cfg.sealed && (await call("stick_has_gate"));
      return { title: cfg.title || "", sealed, open: await call("stick_gate_is_open") };
    },

    async stick_gate_open({ password }) {
      const { dir } = await introConfig();
      const m = dir && (await readBytes(dir, "intro.bin"));
      if (!m) throw "Auf dem Stick fehlt intro/intro.bin – der Stick ist beschädigt.";
      return call("stick_gate_open", [password || "", m], null, [m.buffer]);
    },

    async stick_intro() {
      const { dir: d, cfg } = await introConfig();
      const m = await call("stick_manifest");
      if (m) {
        // Videos einmal entschlüsseln (nur im Arbeitsspeicher, bis zum Sperren).
        if (!S.videoUrls) {
          const urls = [];
          for (const v of m.videos || []) {
            const f = await tryFile(d, v.file);
            if (!f) continue;
            const parts = [];
            await readBlob(await call("asset_read_begin", [v.file]), f, (b) => { parts.push(b); });
            urls.push(URL.createObjectURL(new Blob(parts, { type: MIME[v.ext] || "video/mp4" })));
          }
          S.videoUrls = urls;
        }
        return { title: cfg.title || "", text: m.text || "", video_path: S.videoUrls[0] || null, video_paths: S.videoUrls };
      }
      let video_path = null;
      if (cfg.video && d) {
        const f = await tryFile(d, cfg.video.split(/[\\/]/).pop());
        if (f) { const u = URL.createObjectURL(f); S.urls.push(u); video_path = u; }
      }
      return { title: cfg.title || "", text: cfg.text || "", video_path, video_paths: video_path ? [video_path] : [] };
    },

    async stick_riddle() {
      const v = await call("stick_riddle");
      const rd = await getDir(root(), RIDDLE);
      const sealed = await call("stick_gate_is_open");
      const url = async (n) => {
        const f = await tryFile(rd, n);
        if (!f) throw `Rätselbild ${n} fehlt auf dem Stick.`;
        let blob = f;
        if (sealed) {
          const ct = new Uint8Array(await f.arrayBuffer());
          blob = new Blob([await call("asset_open", [n, ct], null, [ct.buffer])], { type: "image/jpeg" });
        }
        const u = URL.createObjectURL(blob); S.urls.push(u); return u;
      };
      for (const s of v.stations) {
        if (s.type === "image_sequence") s.images = await Promise.all(s.images.map(url));
        if (s.type === "image_point" || s.type === "image_radius" || (s.type === "places" && s.image)) s.image = await url(s.image);
        if (s.type === "match") {
          for (const m of [...s.left, ...s.right]) if (m.image) m.image = await url(m.image);
          if (s.map) s.map = await url(s.map);
        }
      }
      return v;
    },

    async stick_attempts() { return call("stick_attempts", [await readAttempts()]); },

    async stick_unlock({ level, inputs, second }) {
      const vd = await vaultDir(0);
      const old = await readAttempts();
      const next = await call("attempts_begin", [old]);
      if (!next) return { result: "no_attempts_left", attempts: await call("stick_attempts", [old]) };
      // Der Versuch wird gespeichert, bevor die Prüfung startet.
      await writeBytes(vd, "attempts.json", next);
      const restore = async () => { if (old) await writeBytes(vd, "attempts.json", old); else await removeEntry(vd, "attempts.json"); };
      let r;
      // Ein Fehler (z. B. falsche Schlüsseldatei) ist kein Rateversuch.
      try { r = await call("stick_unlock", [level, inputs, next, second || null], (pr) => emit("unlock-progress", pr)); }
      catch (e) { await restore(); throw e; }
      if (r.result === "too_many") await restore();
      // Der Scheintresor zählt als Fehlversuch: Zähler nur bei echtem Treffer zurücksetzen.
      if (r.result === "unlocked") { if (r.real) await removeEntry(vd, "attempts.json"); delete r.real; }
      if (r.result === "failed" && r.new_header) { await writeBytes(vd, "header.json", r.new_header); delete r.new_header; }
      return r;
    },

    async stick_unlock_recovery({ code }) {
      const d = await tryDir(root(), INTRO);
      const ok = await call("stick_unlock_recovery", [code, d && (await readBytes(d, "notfall.bin"))]);
      if (ok) await removeEntry(await vaultDir(0), "attempts.json");
      return ok;
    },

    stick_levels: () => call("stick_levels"),
    stick_areas: () => call("stick_areas"),
    async stick_lock() { await call("stick_lock"); forgetDecrypted(); },
    async stick_noise() { if (S.root) await renew(false); },
    async stick_refresh() { return renew(true); },
    async task_cancel() { cancelled = true; },

    fs_list: ({ level, dir }) => call("fs_list", [level, dir]),
    async fs_stats({ level }) { return { total_size: await call("fs_total_size", [level]), free_bytes: await call("fs_free_bytes", [level]) }; },
    async fs_mkdir({ level, path }) { await applyChange(level, await call("fs_mkdir", [level, path])); },
    async fs_rename({ level, from, to }) { await applyChange(level, await call("fs_rename", [level, from, to])); },
    async fs_remove({ level, paths }) { await applyChange(level, await call("fs_remove", [level, paths])); },

    async fs_add({ level, sources, destDir }) {
      const join = (d, n) => (d === "/" || !d ? "/" + n : d.replace(/\/+$/, "") + "/" + n);
      // Zuerst alles einsammeln (für die Gesamtgröße).
      const jobs = [];
      async function walk(h, dest) {
        jobs.push({ dir: dest });
        for await (const [name, c] of h.entries()) {
          if (c.kind === "directory") await walk(c, join(dest, name));
          else jobs.push({ file: await c.getFile(), dest: join(dest, name) });
        }
      }
      for (const t of sources) {
        const o = lookup(t);
        const dest = join(destDir, o.name);
        if (await call("fs_stat", [level, dest])) throw `${dest} existiert bereits im Tresor.`;
        if (o instanceof File) jobs.push({ file: o, dest });
        else { await ensurePermission(o); await walk(o, dest); }
      }
      const total = jobs.reduce((n, j) => n + (j.file ? j.file.size : 0), 0);
      let base = 0;
      for (const j of jobs) {
        if (j.dir) { await applyChange(level, await call("fs_mkdir", [level, j.dir])); continue; }
        const label = `Verschlüssele ${j.file.name}`;
        await addFile(level, j.file, j.dest, (n) => emit("fs-progress", { label, done: base + n, total }));
        base += j.file.size;
      }
      emit("fs-progress", { label: "Fertig", done: total, total });
    },

    // `merge`: Ordner, die es schon gibt, ergänzen (verborgene Ebenen: ein Ordner aus mehreren Tresoren).
    async fs_export({ level, paths, destDir, merge }) {
      const dest = lookup(destDir);
      await ensurePermission(dest);
      async function exportOne(path, dir) {
        const name = safeName(path.split("/").pop() || "datei");
        const st = await call("fs_stat", [level, path]);
        if (st.is_dir) {
          const sub = await getDir(dir, name, true);
          for (const e of await call("fs_list", [level, path])) await exportOne(e.path, sub);
          return;
        }
        const label = `Entschlüssele ${name}`;
        const w = await (await dir.getFileHandle(name, { create: true })).createWritable();
        try {
          await readFile(level, path, (b) => w.write(b), (n) => emit("fs-progress", { label, done: n, total: st.size }));
          await w.close();
        } catch (e) { try { await w.abort(); } catch { /* egal */ } await removeEntry(dir, name); throw e; }
      }
      for (const p of paths) {
        const name = safeName(p.split("/").pop() || "datei");
        const isDir = merge && (await call("fs_stat", [level, p])).is_dir;
        if (await tryFile(dest, name) || (!isDir && await tryDir(dest, name))) throw `${name} existiert bereits im Zielordner.`;
        await exportOne(p, dest);
      }
      emit("fs-progress", { label: "Fertig", done: 1, total: 1 });
    },

    async fs_open({ level, path }) {
      const name = path.split("/").pop();
      const st = await call("fs_stat", [level, path]);
      if (st.size > 1024 * 1024 * 1024) throw "Die Datei ist zu groß zum direkten Öffnen. Bitte „Exportieren“ verwenden.";
      const parts = [];
      await readFile(level, path, (b) => { parts.push(b); }, (n) => emit("fs-progress", { label: `Entschlüssele ${name}`, done: n, total: st.size }));
      const type = MIME[extOf(name)];
      const blob = new Blob(parts, { type: type || "application/octet-stream" });
      const u = URL.createObjectURL(blob); S.openUrls.push(u);
      if (type) window.open(u, "_blank");
      else { const a = document.createElement("a"); a.href = u; a.download = name; document.body.appendChild(a); a.click(); a.remove(); }
    },
  };

  // Felder, die nur die Oberfläche braucht, vor dem Rechnen entfernen.
  function matchImages(s) {
    const st = stripStation(s);
    return [...st.left, ...st.right].filter((m) => m.image).map((m) => m.image).concat(st.map ? [st.map] : []);
  }

  function stripStation(s) {
    if (s.type === "match") {
      const onMap = s.mode === "map";
      const item = (m) => ({ image: m.image || null, word: m.image ? "" : (m.word || "") });
      return {
        type: s.type, text: s.text || "", left: (s.left || []).map(item), right: onMap ? [] : (s.right || []).map(item),
        map: onMap ? (s.map || null) : null, aspect: s.aspect || 1, need: s.need || 1,
        solution: onMap ? [] : (s.solution || []).map((j) => (j == null || j < 0 ? 999 : j)),
        points: onMap ? (s.points || []).map((p) => (p ? { a: p.a, b: p.b, radius: p.radius || 0.03, label: "" } : { a: -1, b: -1, radius: 0.03, label: "" })) : [],
        hint: s.hint || "",
      };
    }
    if (s.type === "melody") return { type: s.type, text: s.text || "", intervals: s.intervals || [], hint: s.hint || "" };
    if (s.type === "rhythm") return { type: s.type, text: s.text || "", iois: s.iois || [], hint: s.hint || "" };
    if (s.type === "image_sequence") return { type: s.type, images: s.images, pick: s.pick, ordered: s.ordered, solution: s.solution || [], hint: s.hint || "", text: s.text || "" };
    if (s.type === "places") return { type: s.type, text: s.text || "", image: s.image || null, aspect: s.aspect || 1, need: s.need || 1, places: (s.places || []).map((p) => ({ a: p.a, b: p.b, radius: p.radius, label: p.label || "" })), view: s.view || null, hint: s.hint || "" };
    if (s.type === "image_radius") return { type: s.type, image: s.image || "", x: s.x || 0, y: s.y || 0, radius: s.radius || 0.03, aspect: s.aspect || 1, text: s.text || "", hint: s.hint || "" };
    if (s.type === "image_point") return { type: s.type, image: s.image || "", cols: s.cols, rows: s.rows, x: s.x || 0, y: s.y || 0, hint: s.hint || "" };
    if (s.type === "choice") return { type: s.type, text: s.text || "", options: s.options || [], solution: s.solution || [], hidden: !!s.hidden, hint: s.hint || "" };
    if (s.type === "geo_point") return { type: s.type, lat: s.lat || 0, lon: s.lon || 0, radius: s.radius || 100, text: s.text || "", hint: s.hint || "", view: s.view || null };
    return { type: s.type, text: s.text || "", mode: s.mode, words: s.words, keys: s.keys || [], hint: s.hint || "", case: !!s.case };
  }

  // Ohne showOpenFilePicker (z. B. Firefox) über ein normales Datei-Feld.
  function pickFilesFallback(kind, multiple) {
    return new Promise((resolve) => {
      const i = document.createElement("input");
      i.type = "file"; i.multiple = !!multiple;
      if (kind === "image") i.accept = "image/*"; if (kind === "video") i.accept = "video/*";
      i.onchange = () => resolve([...i.files].map((f) => token(f, f.name)));
      i.click();
    });
  }

  window.__TAURI__ = {
    core: {
      async invoke(name, args) {
        const f = cmd[name];
        if (!f) throw `Funktion ${name} gibt es in der Browser-Version nicht.`;
        try { return await f(args || {}); }
        catch (e) { throw typeof e === "string" ? e : e && e.message ? e.message : String(e); }
      },
      convertFileSrc: (p) => p,
    },
    event: {
      async listen(ev, fn) { (listeners[ev] = listeners[ev] || []).push(fn); return () => {}; },
    },
  };
})();
