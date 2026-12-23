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
| Auswahlfrage | 2–12 Antworten vorgegeben, die richtigen anklicken (Anzahl optional verborgen) | 8 aus 12, 3 richtig: ~8 Bit; verborgen: ~12 Bit; 1 aus 4: nur 2 Bit |
| Ortsrätsel | 1–8 Orte auf Kartenbild (offline) oder Online-Karte, je eigener Radius, k von n müssen stimmen | je Ort wie unten; k von n ≈ Summe der k schwächsten Orte minus Prüfwerte |
| Zuordnen | 2–8 Bilder/Wörter den Zielen zuordnen (mit Ablenkern) oder auf ein Kartenbild setzen; k von n Paaren | 4 Paare, 8 Ziele: ~12 Bit |
| Melodie singen (seit 2026-12-22 nicht mehr neu anlegbar, alte Sticks lösbar) | 12–24 Töne am Stück gesungen oder als MIDI-Datei (alte Sticks ab 8); die App teilt die Aufnahme selbst in Töne und speichert nur den groben Verlauf (5 Stufen), nie die Stimme; Tonart/Tempo egal | schwach, ~11 Bit bei 12 Tönen |
| Rhythmus klopfen | 8–24 Schläge; nur Abstände (kurz/doppelt/lang), Tempo egal | sehr schwach |

Ortsrätsel: Das Stationsgeheimnis wird per Shamir (GF(256)) in n Anteile geteilt, k reichen. Jeder Anteil ist mit dem
Rasterfeld seines Orts verschlüsselt (Argon2 8 MiB je Feld, 3-Bit-Prüfwert je Ort, 8-Bit-Prüfwert der Station).
Beim Lösen werden Markierungen ohne Zuordnung gesetzt.

Einzelner Ort (ältere Sticks): Gespeichert wird nur ein Rasterfeld (Web-Mercator, Feldgröße = Radius) als Schlüsselmaterial, nie die
Koordinate. Beim Lösen werden die Felder im Umkreis eines Radius um den Klick probiert: Ein Klick bis zum Radius neben
dem Ziel zählt immer, bis etwa zum doppelten Radius manchmal. Die Online-Karte braucht Internet (Kacheln von OSM Deutschland,
OpenTopoMap, OSM France oder OpenStreetMap ohne Schlüssel, Suche über Photon/Nominatim); der Anbieter sieht den angezeigten Ausschnitt, nicht den Klick.
Offline-Variante: eigenes Kartenbild (Screenshot), Ort anklicken, Radius in Prozent der Bildbreite; das Bild liegt
verschlüsselt auf dem Stick, gleiche Rasterlogik wie online. what3words wurde verworfen: geschlossener Dienst, braucht einen Online-Schlüssel.

Empfehlung: mindestens 6 bis 8 Stationen, davon 2 mit Bildern. Beim Erstellen zeigt eine Stärkeanzeige, wie stark das Rätsel ist, und warnt bei zu schwachen Kombinationen.

Zuordnen nutzt dasselbe Anteils-Verfahren wie das Ortsrätsel (ein Anteil je Paar). Summen und Klopfen speichern
nur grobe Stufen; Werte nahe einer Stufengrenze werden beim Lösen auch als Nachbarstufe probiert (höchstens 4 Stellen).

## Verborgene Ebenen und Scheintresor

- Jeder neue Stick hat 6 gleich aussehende Tresor-Ordner in zufälliger Zuordnung, mit einem gemeinsamen Datenordner.
  Höchstens 5 Ebenen, ein Platz für den Scheintresor, der Rest ist Zufall. `index.bin` ist auf 32-KiB-Stufen aufgefüllt.
- Alle Stationen werden am Stück abgefragt. Je Stationsanfang wird ein Schlüssel abgeleitet (Argon2id, 1 Durchlauf)
  und an allen Plätzen probiert; die Dauer ist unabhängig davon, was aufgeht.
- Der Scheintresor entspricht dem Stationsanfang der Länge 0. Sein Dokument liegt in einer AES-256-ZIP; das Passwort
  steht nirgends auf dem Stick.
- Versuchslimit: zählt unsichtbar; danach öffnet nur noch der Scheintresor. Der Notfall-Code öffnet alles.
- Grenzen: Wer zweimal Unsinn eingibt, landet zweimal im selben Tresor, und das Programm ist öffentlich. Der belegte
  Speicherplatz und Änderungszeiten der Dateien sind sichtbar. Ältere Sticks öffnen sich wie bisher.

## Schein-Rätsel vor dem Scheintresor (abschaltbar, `rv-riddle/src/decoy.rs`)

- Passt der ganze Lösungsversuch zu keiner Ebene, folgt ein zweites Rätsel über eine erfundene Person (1 bis 8 Fragen, frei schreibbar). Jede Antwort führt zum Scheintresor. Die echte Prüfung bleibt unverändert: alles zusammen, erst am Ende.
- Es liegt verschlüsselt im Index des Scheintresors, ist also erst nach einem Versuch lesbar. Alle 6 Tresore haben dafür ein gleich langes Feld (6 KiB), damit die Größe von `index.bin` nichts verrät.
- Nach einer richtigen Lösung (auch nur einer Ebene) und mit dem Notfall-Code erscheint es nie. Ältere Sticks haben das Feld nicht und öffnen sich wie bisher.
- Grenze: Wer das Programm kennt, erkennt am zweiten Rätsel, dass der erste Teil falsch war. Für den Besitzer ist es zugleich das Zeichen für einen Tippfehler.

## Kann-Stationen (`rv-riddle/src/hidden.rs`)

- Jede Station ist Pflicht oder Kann (höchstens 6 Kann-Stationen, höchstens 2 davon dürfen falsch sein).
- Welche Stationen Kann sind, steht nicht in den Stick-Daten: Je erlaubter Stationsauswahl gibt es einen Eintrag (Ebenen-Schlüssel XOR Argon2 aus den Antworten), auf 128 Einträge mit Zufall aufgefüllt. Sichtbar ist nur, dass es Kann-Stationen gibt und wie viele falsch sein dürfen.
- Beim Öffnen werden Auswahlen mit 0, 1 und 2 ausgelassenen Stationen probiert; deshalb hat Argon2 hier halben Speicher (etwa 1 Bit weniger je Versuch).
- Beim Lösen sehen alle Stationen gleich aus und müssen beantwortet werden.
- Stärkeanzeige: Pflicht-Stationen zählen voll, von den Kann-Stationen nur die schwächsten nötigen, abzüglich log2 der Auswahlmöglichkeiten.
- Jede Ebene muss mindestens eine richtige Antwort mehr verlangen als die darunter.

## Zu zweit öffnen (abschaltbar, `rv-riddle/src/gate.rs`)

- Jede Station gehört Person 1 oder 2; jede braucht in der ersten Ebene eine Pflicht-Station. Die Zuordnung steht verschlüsselt im Manifest.
- Ein Stick: beide lösen nacheinander. Zwei Sticks: zusätzlich liegt auf dem zweiten eine 32-Byte-Schlüsseldatei, die in den Rätsel-Schlüssel einfließt.
- Der Notfall-Code öffnet allein.

## Auffüllen, Rauschen, Auffrischen (abschaltbar, `rv-core/src/pool.rs`)
- Der Datenordner besteht nur aus gleich großen Blöcken (4 MiB Nutzdaten), Anzahl = gewählte Gesamtgröße. Belegte Blöcke und Füllmaterial sehen gleich aus.
- Jeder Block hat eine äußere Verschlüsselung mit einem Schlüssel aus dem Start-Passwort und eine innere mit dem Dateischlüssel. `index.bin` bekommt dieselbe äußere Schicht.
- Jede Ebene und der Scheintresor bekommen beim Erstellen ein festes, zufällig verteiltes Kontingent (verschlüsselt im Index), damit keiner die Daten eines anderen überschreibt.
- Rauschen (beim Sperren): einige zufällige Blöcke neu schreiben. Auffrischen (Knopf, abbrechbar): alle. Nur eigene freie Blöcke bekommen neuen Inhalt, alle anderen nur eine neue äußere Schicht.
- `intro/notfall.bin`: Pool-Schlüssel, verschlüsselt mit dem Notfall-Code (Öffnen ohne Start-Passwort).
- Grenzen: Wer das Start-Passwort kennt und zwei Kopien vergleicht, erkennt geänderte innere Blöcke. Die Browser-Version kann Änderungszeiten der Dateien nicht vereinheitlichen (die Desktop-App tut es). Wer nur sperrt, indem er den Stick abzieht, bekommt kein Rauschen.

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
- **Ebenen** (optional, Stand 2026-12-10): Die Stationen werden der Reihe nach in Ebenen aufgeteilt. Jede Ebene ist ein eigener Tresor (`vault/`, `vault-2/`, …) mit eigenem Hauptschlüssel. Der Rätsel-Slot von Ebene k ist mit der Kombination der Stationsgeheimnisse **aller** Stationen bis zum Ende von Ebene k verschlossen. Wer Ebene 1 gelöst hat, kennt deren Stationsgeheimnisse und muss für Ebene 2 nur noch deren Stationen eingeben. Eine höhere Ebene öffnet alle darunter mit. Der Notfall-Code öffnet alle Ebenen (gleicher Code in jedem Header). Versuchslimit gilt für den ganzen Stick (Zähler in `vault/`).
  Folge für die Sicherheit: Wer Ebene 1 kennt, muss für Ebene k nur deren eigene Stationen knacken. Die Stärkeanzeige zeigt deshalb je Ebene nur deren eigene Stationen; Ebene 1 ist für sich allein so stark wie ihre Stationen.
- **Start-Passwort und verschlüsselte Rätsel-Inhalte** (Stand 2026-12-21, auf Andres Wunsch; ersetzt „kein Passwort“): Beim Start fragt der Stick immer zuerst ein Passwort ab, es darf leer sein. Aus dem Passwort entsteht per Argon2id der Tor-Schlüssel (`gate` in den Rätseldaten: Salt + Parameter; leeres Passwort mit leichten Parametern). Damit verschlüsselt (XChaCha20-Poly1305, Blockformat wie im Tresor, Dateiname als AAD): Rätselbilder `assets/*.bin`, Intro-Video `intro/*.bin`, Manifest `intro/intro.bin` mit Intro-Text, Fragetexten und Hinweisen. Öffentlich bleibt nur der Titel (`intro/intro.json`, `sealed: true`). Der Tor-Schlüssel fließt zusätzlich in den Rätsel-Slot ein (`rv/riddle-combine/v2`): Wer alle Antworten kennt, braucht trotzdem das Passwort. Der Notfall-Code öffnet ohne Passwort. Grenze: Bei leerem Passwort sieht jeder, der das Startprogramm öffnet, Bilder und Fragen; auf dem Stick sind sie trotzdem nicht als Dateien lesbar. Alte Sticks ohne `gate` funktionieren unverändert.
- **Mehr Schlüsselwörter** (Stand 2026-12-21): Antworten mit bis zu 8 Schlüsselwörtern. Ab 4 Wörtern stehen die Wortanzahlen der Antworten (`sizes`) in der Station, damit beim Entsperren nur Wortgruppen dieser Größe probiert werden. Mehr als 160 Kandidaten je Station → „Antwort kürzer fassen“. Stärke: ab dem 4. Wort zählt jedes nur noch 40 %; die Oberfläche markiert ab 4 Wörtern „schwerer zu treffen“, ab 6 „riskant“.
- **Bild-Stationen**: 2 bis 25 Bilder, frei wählbar; je Station zeigt eine kleine Anzeige die Stärke der Station allein.
