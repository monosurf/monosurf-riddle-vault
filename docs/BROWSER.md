# riddle-vault im Browser (ohne Installation)

`riddle-vault.html` ist die komplette App in einer Datei. Sie läuft offline in **Microsoft Edge** oder
**Google Chrome**. Windows-Sperren wie *Smart App Control* betreffen sie nicht, weil kein Programm
ausgeführt wird. Krypto, Rätsel und Dateiformat sind dieselben wie in der Desktop-App: Sticks aus dem
Browser lassen sich mit der Desktop-App öffnen und umgekehrt.

## Stick erstellen
1. Stick am besten als **exFAT** formatieren (FAT32 erlaubt keine Dateien über 4 GB).
2. `riddle-vault.html` doppelt anklicken. Öffnet sie sich nicht in Edge/Chrome:
   Rechtsklick → *Öffnen mit* → *Microsoft Edge*.
3. *Stick / Ordner wählen* → den Stick auswählen → *Dateien bearbeiten* erlauben.
   Lehnt der Browser das ganze Laufwerk ab, auf dem Stick einen Ordner (z. B. `Tresor`) anlegen und den wählen.
4. Intro (mit Start-Passwort, darf leer bleiben), Stationen, Stärke, Schreiben – wie in der Desktop-App.
   Notfall-Code ausdrucken. Intro-Video, Rätselbilder, Intro-Text und Fragen werden verschlüsselt auf den Stick geschrieben.

Auf den Stick kommt `Start.html`, das Startprogramm für den Browser.

Liegt auf dem gewählten Stick schon ein Tresor, bietet die App *Stick leeren* an (Bestätigung mit Dateizahl und dem
Wort LEEREN). Das ist **kein sicheres Löschen**: Gelöschte Dateien lassen sich auf FAT32/exFAT oft wiederherstellen.
Wer das ausschließen will, formatiert den Stick in Windows vollständig (Explorer → Rechtsklick → *Formatieren*, Haken
bei *Schnellformatierung* entfernen) oder nutzt `diskpart` → `clean all`.

## Stick öffnen
`Start.html` auf dem Stick doppelt anklicken → *Stick öffnen* → den Stick (bzw. den Ordner mit `Start.html`)
wählen → *Dateien bearbeiten* erlauben → Passwort eingeben (bei leerem Passwort nur *Weiter*) → Rätsel lösen.

Im Tresor: *+ Dateien* verschlüsselt Dateien auf den Stick, *Exportieren* speichert sie entschlüsselt in einen
Ordner, *Öffnen* zeigt eine Datei in einem neuen Tab (nur im Arbeitsspeicher, bis 1 GB).

## Grenzen
- Firefox und Safari können nicht in Ordner schreiben → nur Edge/Chrome.
- Ein Intro-Video sollte MP4 (H.264) oder WebM sein.
- Der Browser fragt beim nächsten Öffnen erneut nach dem Zugriff auf den Stick. Das ist gewollt.

## Bauen
```
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.106 --locked
crates/rv-web/build.sh        # → crates/rv-web/dist/riddle-vault.html
```
Aufbau: `crates/rv-web/src/lib.rs` (WebAssembly, rechnet im Web Worker), `crates/rv-web/web/shim.js`
(Dateizugriff über die File System Access API, gleiche Schnittstelle wie die Desktop-App),
Oberfläche unverändert aus `crates/rv-app/ui/`.
