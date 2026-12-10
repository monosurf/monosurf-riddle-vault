# riddle-vault – Konzept v1.1

Stand: 2026-12-10, nach Klärung mit Andre. Noch nicht implementiert.

## Grundidee
riddle-vault ist eine **eigenständige, weitergebbare Anwendung**. Jeder kann damit ohne KI und ohne Internet selbst einen Rätsel-Stick bauen:
- **Ersteller-App** für Windows (portable `riddle-vault.exe`, optional Installer) und Linux (AppImage). Ein Assistent führt in Schritten durch: Stick wählen, Intro-Video und Text, Bilder, Fragen und Kernbegriffe, Stärkecheck, Notfall-Code drucken, Stick schreiben.
- Die App kopiert sich selbst als `Start.exe` bzw. AppImage auf den Stick. Der Empfänger braucht also nichts zu installieren.
- Alles läuft **komplett offline**, ohne KI-Dienst und ohne Konto. Die Synonymvorschläge kommen aus einem mitgelieferten Thesaurus.
- Der Quellcode ist offen (Lizenz-Vorschlag: MIT). Die Sicherheit beruht auf den Rätsel-Antworten, nicht auf Geheimhaltung des Verfahrens.

## Entscheidungen
| Thema | Entscheidung |
|---|---|
| Entsperren | Nur Rätsel. Kein Passwort, keine Passphrase, kein Hardware-Token |
| Antworten | Schwammig, in normalen Worten. Sicherheit kommt über mehrere Stationen |
| Gegner | So stark wie möglich gegen jeden Angreifer |
| Zugriff | Datei-Browser in der App, kein eingebundenes Laufwerk, keine Adminrechte |
| Notfall | Ausgedruckter Notfall-Code als zweiter Schlüssel |
| Daten | bis 16 GB |
| Plattform | Windows hat Vorrang. Linux als AppImage (Ubuntu 22.04+ und Ähnliche) |
| Intro | Video und Text vor dem Rätsel, rein als Intro |

## Stick-Aufbau (eine exFAT-Partition)
```
Start.exe                 Windows-Launcher (Intro → Rätsel → Datei-Browser)
Start-Linux.AppImage      dasselbe für Linux
intro/video.mp4           Intro-Video (H.264/AAC; WebM als Linux-Fallback)
intro/text.md             Intro-Text
vault/header.bin          Salts, Parameter, verschlüsselte Schlüssel-Slots
vault/data/*.bin          verschlüsselte Datenblöcke (4 MiB), Dateinamen ebenfalls verschlüsselt
```
Unter Windows startet nichts automatisch, `Start.exe` muss einmal doppelt angeklickt werden.

## Kryptografie
- **Master-Key** (256 Bit, zufällig) verschlüsselt alle Daten blockweise mit XChaCha20-Poly1305. Index und Dateinamen sind ebenfalls verschlüsselt.
- Der Master-Key liegt in **zwei Slots**:
  1. **Rätsel-Slot:** Schlüssel = Argon2id(Ergebnisse aller Stationen), harte Parameter.
  2. **Notfall-Slot:** Schlüssel = Argon2id(Notfall-Code). Der Code hat 160 Bit, wird beim Erstellen als PDF zum Ausdrucken erzeugt und nie gespeichert.
- **Kein Feedback pro Station.** Ob das Rätsel gelöst ist, zeigt sich erst am Ende, sonst könnte man jede Station einzeln knacken.
- Bibliotheken: RustCrypto (`argon2`, `chacha20poly1305`) bzw. libsodium. Keine selbst gebaute Primitive.

## Stationen
| Typ | Ablauf | grobe Stärke |
|---|---|---|
| Bildauswahl | z. B. 6 aus 24 eigenen Bildern in Reihenfolge anklicken | ~27 Bit |
| Bildpunkt | Eine Stelle in einem Foto antippen (Raster mit Toleranz) | ~10 Bit |
| Frage | In normalen Worten antworten | ~10–25 Bit gegen Fremde, weniger gegen Bekannte |

Empfehlung: mindestens 6 bis 8 Stationen, davon 2 mit Bildern. Beim Erstellen zeigt eine Stärkeanzeige, wie stark das Rätsel ist, und warnt bei zu schwachen Kombinationen.

## „Sprachverständnis“ bei Fragen
1. Beim Erstellen legt der Besitzer pro Frage einen oder mehrere **Kernbegriffe** fest. Die App schlägt aus einem Offline-Thesaurus (OpenThesaurus) Synonyme vor, der Besitzer bestätigt.
2. Beim Entsperren: Satz → Kleinschreibung, Umlaute, Grundform, Füllwörter raus → Begriffe → auf Synonymgruppen abbilden.
3. Die erkannten Begriffe erscheinen als Chips. Unpassende kann man wegtippen, muss aber nicht.
4. Die App probiert die möglichen Begriff-Kombinationen kryptografisch durch. Das Entsperren dauert deshalb **10 bis 60 Sekunden**. Das ist Absicht: Jeder Rateversuch eines Angreifers kostet genauso viel Zeit.

Eine freie KI-Bewertung („klingt richtig“) gibt es bewusst nicht, weil die Antwort dafür auf dem Stick stehen müsste. Ein KI-Modell wird nicht benötigt. Ein optionales lokales Embedding-Modell für bessere Vorschläge wäre eine spätere Erweiterung, nicht Teil von v1.

## Technische Details der Rätsel-Engine (Stand M2)
- Jede Station liefert aus der Eingabe wenige **Kandidaten** (Inhaltswörter, Wortpaare, Nachbarfelder beim Bildpunkt).
- Jeder Kandidat → leichtes Argon2id (32 MiB) → Stationsgeheimnis. Ein **Prüfwert von wenigen Bit** (Fragen 4, Bildpunkt 3, Bildauswahl 0) sortiert die meisten falschen Kandidaten aus. Er kann eine Station nie bestätigen, nur grob filtern. Das kostet pro Frage etwa 4 Bit Stärke, macht das Entsperren aber erst praktikabel.
- Die verbleibenden Kombinationen werden mit dem harten Argon2id (256 MiB) gegen den Rätsel-Slot probiert. Obergrenze: 64 Kombinationen. Darüber bittet die App, die Antwort kürzer zu fassen.
- Wortformen: Snowball-Stemmer plus Ergänzungen (Plural-s, Umlaut-Schreibweisen, Zahlwörter). Bei zwei Schlüsselwörtern ist die Reihenfolge egal.
- **Mehrere richtige Antworten / eigene Synonyme** (auf Andres Wunsch, Stand nach erstem Test): Pro Frage beliebig viele Antworten mit je 1–3 Schlüsselwörtern. Jede Antwort ist ein Slot (Stationsgeheimnis XOR Argon2(Antwort)). Ab zwei Antworten lässt sich die Station einzeln prüfen (Meet-in-the-Middle über die Slots), sie zählt in der Stärkeanzeige deshalb nur ~1 Bit. Der Assistent zeigt das mit Info-Bubbles (▲ erhöht / ▼ senkt die Sicherheit).
- **Versuchslimit** (optional, für das ganze Rätsel, nie pro Frage): Zähler in `vault/attempts.json`. Ein Versuch zählt, bevor die harte Prüfung startet. Sind alle verbraucht, ist das Rätsel gesperrt, bis der Notfall-Code eingegeben wird; danach zählen die Versuche neu. Wirkt nur gegen Gelegenheits-Rater, eine vorher angelegte Kopie umgeht es.

## Grenzen
- Wer den Stick kopiert, kann offline unbegrenzt raten. Sperren nach Fehlversuchen und Selbstzerstörung sind daher wirkungslos und werden nicht eingebaut.
- Die Stärke hängt an den Fragen. Fragen, deren Antworten auf Social Media oder im Bekanntenkreis bekannt sind, sind schwach.
- Öffnet man eine Datei direkt aus der App, entsteht kurz eine temporäre Klartext-Kopie auf dem PC. Sie wird beim Schließen gelöscht, sicherer ist aber „Exportieren“.

## Technik
- Rust-Kern (Krypto, Container, Rätsel-Engine) + Tauri-2-Oberfläche (HTML5-Video).
- Ein Programm mit zwei Modi: **Erstellen** (am PC: Stick auswählen, Stationen anlegen, Notfall-PDF) und **Öffnen** (vom Stick).
- Windows 10/11 bringt WebView2 mit. Linux braucht WebKitGTK und GStreamer für das Video.

## Meilensteine
1. Krypto-Kern und Container als Kommandozeilen-Werkzeug, mit Tests
2. Rätsel-Engine: Normalisierung, Thesaurus, Stationen, Kombinationssuche
3. Ersteller-Assistent inkl. Stärkeanzeige, Notfall-PDF und Stick-Schreiben
4. Stick-Oberfläche: Intro, Rätsel, Datei-Browser
5. Weitergebbare Builds (portable EXE, Installer, AppImage) über GitHub Releases, Kurzanleitung, Test auf echtem Stick
