# riddle-vault unter Windows über WSL starten

Für PCs, auf denen Windows (z. B. *Smart App Control*) die unsignierte `riddle-vault.exe` blockiert.
Die Linux-Version läuft dann in WSL (Linux in Windows) mit eigenem Fenster. Smart App Control bleibt an:
`wsl.exe` und Ubuntu sind von Microsoft signiert.

## 1. WSL einrichten (einmalig, ca. 10 Minuten)
1. Startmenü öffnen, `PowerShell` tippen, Rechtsklick auf *Windows PowerShell* → **Als Administrator ausführen**.
2. Eingeben und Enter:
   ```
   wsl --install
   ```
3. PC neu starten. Danach öffnet sich ein Fenster *Ubuntu* (sonst: Startmenü → *Ubuntu*).
   Benutzernamen und Passwort ausdenken (Passwort wird beim Tippen nicht angezeigt, das ist normal). Gut merken.

## 2. Programm ablegen
`riddle-vault.AppImage` in `Downloads\Claude-download` (oder `Downloads`) speichern.
Liegt dort auch `riddle-vault.exe`, kommt zusätzlich `Start.exe` für andere Windows-PCs auf den Stick.

## 3. Einrichten (einmalig)
Im Ubuntu-Fenster eingeben (Einfügen mit Rechtsklick) und Enter, dann Ubuntu-Passwort eingeben:
```
curl -fsSL https://raw.githubusercontent.com/monosurf/monosurf-riddle-vault/main/scripts/wsl/install.sh | bash
```
Danach das Ubuntu-Fenster schließen und neu öffnen.

## 4. Starten
1. USB-Stick einstecken.
2. Im Ubuntu-Fenster `riddle-vault` eingeben. Ggf. Ubuntu-Passwort eingeben (zum Einbinden des Sticks).
   Das Fenster zeigt, wo der Stick liegt, z. B. `USB-Stick E: = /mnt/e`.
3. In der App *Stick / Ordner wählen* → im Dialog **Strg+L** drücken, `/mnt/e` eintippen, Enter.

Eigene Bilder und Videos liegen unter `/mnt/c/Users/<Windows-Name>/Pictures` bzw. `.../Videos`.

Fertigen Stick öffnen (Rätsel lösen): `riddle-vault --stick`.

## Gut zu wissen
- Der Stick wird ganz normal mit Dateien beschrieben, nicht formatiert. Es ist kein `usbipd` nötig.
- Stick am besten als **exFAT** formatieren (Windows: Rechtsklick auf Laufwerk → Formatieren). FAT32 erlaubt keine Dateien über 4 GB.
- `Start.exe` auf dem Stick ist ebenfalls unsigniert. Auf PCs mit Smart App Control den Stick deshalb über `riddle-vault --stick` öffnen.
- Leeres/weißes Fenster: WSL aktualisieren mit `wsl --update` (PowerShell). Fehlermeldungen stehen in `~/riddle-vault/log.txt`.
