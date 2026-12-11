# riddle-vault

Desktop-App für **Windows und Linux**, die einen USB-Stick in einen verschlüsselten Tresor verwandelt.
Entsperrt wird nicht mit einem Passwort, sondern mit einem **Rätsel**:

- **Bildauswahl:** aus vom Besitzer hinterlegten Bildern müssen die richtigen (optional in richtiger Reihenfolge) angeklickt werden.
- **Fragen mit Sprachverständnis:** Antworten werden nicht zeichengenau verglichen, sondern normalisiert
  (Groß/Klein, Umlaute, Wortformen, Füllwörter, Synonyme), sodass sinngleiche Formulierungen akzeptiert werden.
- **k-von-n:** optional reicht es, z. B. 3 von 5 Fragen richtig zu beantworten (Shamir Secret Sharing).

Beim Einstecken zeigt der Stick einen **Startbildschirm** mit Video und Text (über einen Launcher auf dem Stick,
da Windows kein Autorun mehr erlaubt).

## Status
In Entwicklung. Konzept: [docs/KONZEPT.md](docs/KONZEPT.md)

| Teil | Stand |
|---|---|
| Krypto-Kern und Container (`crates/rv-core`) | fertig, getestet |
| Rätsel-Engine (`crates/rv-riddle`) | fertig, getestet |
| App: Ersteller-Assistent + Stick-Modus (`crates/rv-app`) | erste Version |
| Builds Windows (portable `.exe`) / Linux (AppImage) | GitHub Actions, Ordner *Actions → Build → Artifacts* |
| Browser-Version (`riddle-vault.html`, ohne Installation) | `crates/rv-web`, siehe [docs/BROWSER.md](docs/BROWSER.md) |

## Benutzung
1. `riddle-vault.exe` (Windows) bzw. `riddle-vault.AppImage` (Linux) starten.
2. Im Assistenten Stick wählen, Intro festlegen, Stationen anlegen, Stärke prüfen, schreiben.
3. Notfall-Code ausdrucken.
4. Auf dem Stick liegt danach `Start.exe`. Wer ihn startet, sieht das Intro und löst das Rätsel.

Liegen beim Erstellen beide Versionen (`riddle-vault.exe` und `riddle-vault.AppImage`) im selben Ordner,
kommen beide als Startprogramm auf den Stick.

Windows blockiert die EXE (Smart App Control)? Dann die **Browser-Version** `riddle-vault.html` in Edge/Chrome öffnen: [docs/BROWSER.md](docs/BROWSER.md). Alternative mit WSL: [docs/WINDOWS-WSL.md](docs/WINDOWS-WSL.md).

Linux braucht für das Intro-Video GStreamer-Plugins (`gstreamer1.0-libav`, `gstreamer1.0-plugins-good`).

## Entwickeln
```
cargo test --workspace
cd crates/rv-app && npx @tauri-apps/cli@2 build
```
Unter Linux werden `libwebkit2gtk-4.1-dev` und `libgtk-3-dev` benötigt.

## Funktionen
- Stationen: Fragen (Antwort in normalen Worten, Wortformen und Synonyme werden erkannt), Bilder in Reihenfolge anklicken, Stelle im Bild antippen.
- Mehrere richtige Antworten und eigene Synonyme pro Frage; Info-Bubbles zeigen, was die Sicherheit erhöht oder senkt.
- Optionales Versuchslimit für das ganze Rätsel; danach gesperrt bis zum Notfall-Code.
- Optionale **Ebenen**: Je mehr Stationen gelöst sind, desto mehr Daten öffnen sich. Jede Ebene ist ein eigener Tresor.
- Krypto: Argon2id, XChaCha20-Poly1305, eigener Container. Alles offline, keine Cloud, keine Telemetrie.

## Sicherheitsgrenzen
Wissensfragen und Bildauswahl haben wenig Entropie. Wer den Stick kopiert, kann offline beliebig oft raten;
das Versuchslimit hilft nur gegen Leute, die am Original herumprobieren. Bei Ebenen ist jede Ebene nur so
stark wie ihre eigenen Stationen.

## Lizenzen
Code: MIT. Der mitgelieferte Thesaurus stammt von [OpenThesaurus](https://www.openthesaurus.de)
(Daniel Naber, LGPL 2.1, siehe `crates/rv-app/resources/thesaurus-LICENSE.txt`).
