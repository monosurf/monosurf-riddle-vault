#!/usr/bin/env bash
# riddle-vault unter Windows über WSL (Ubuntu) einrichten.
# Aufruf in Ubuntu (WSL):
#   curl -fsSL https://raw.githubusercontent.com/monosurf/monosurf-riddle-vault/main/scripts/wsl/install.sh | bash
set -euo pipefail

REPO="monosurf/monosurf-riddle-vault"
DL="https://github.com/$REPO/releases/latest/download"
DEST="$HOME/riddle-vault"
BIN="$HOME/.local/bin"

say() { printf '\n\033[1;36m==> %s\033[0m\n' "$*"; }

if ! grep -qi microsoft /proc/version 2>/dev/null; then
  echo "Hinweis: Das sieht nicht nach WSL aus. Das Skript ist für Ubuntu unter Windows gedacht." >&2
fi

say "Benötigte Pakete installieren (einmalig, fragt nach deinem Ubuntu-Passwort)"
sudo apt-get update -qq
FUSE=libfuse2t64
apt-cache show libfuse2t64 >/dev/null 2>&1 || FUSE=libfuse2
sudo apt-get install -y -qq "$FUSE" unzip curl \
  gstreamer1.0-libav gstreamer1.0-plugins-good gstreamer1.0-plugins-bad \
  fonts-noto-color-emoji fonts-dejavu-core xdg-utils wslu >/dev/null || \
sudo apt-get install -y "$FUSE" unzip curl gstreamer1.0-libav gstreamer1.0-plugins-good xdg-utils

mkdir -p "$DEST" "$BIN"

# 1) Programmdateien holen: erst aus dem Windows-Downloads-Ordner, sonst aus dem GitHub-Release.
say "Programm holen"
WINUSER="$(cmd.exe /c 'echo %USERNAME%' 2>/dev/null | tr -d '\r' || true)"
found=""
for d in "/mnt/c/Users/$WINUSER/Downloads/Claude-download" "/mnt/c/Users/$WINUSER/Downloads"; do
  [ -d "$d" ] || continue
  for z in "$d"/riddle-vault-Linux*.zip "$d"/riddle-vault-Windows*.zip; do
    [ -f "$z" ] && unzip -oq "$z" -d "$DEST" && echo "  entpackt: $z"
  done
  for f in "$d"/riddle-vault.AppImage "$d"/riddle-vault.exe; do
    [ -f "$f" ] && cp -f "$f" "$DEST/" && echo "  kopiert: $f"
  done
  [ -f "$DEST/riddle-vault.AppImage" ] && found=1 && break
done
if [ -z "$found" ]; then
  echo "  lade aus GitHub-Release …"
  if ! curl -fL --progress-bar -o "$DEST/riddle-vault.AppImage" "$DL/riddle-vault.AppImage"; then
    echo "FEHLER: riddle-vault.AppImage nicht gefunden." >&2
    echo "Lade die Datei herunter und lege sie in Downloads\\Claude-download, dann dieses Skript erneut starten." >&2
    exit 1
  fi
  # Windows-Version daneben legen: dann kommt auch Start.exe auf den Stick.
  curl -fsL -o "$DEST/riddle-vault.exe" "$DL/riddle-vault.exe" || rm -f "$DEST/riddle-vault.exe"
fi
chmod +x "$DEST/riddle-vault.AppImage"

# 2) Startbefehl
say "Startbefehl einrichten"
cat > "$BIN/riddle-vault" <<'LAUNCHER'
#!/usr/bin/env bash
# Startet riddle-vault in WSL. USB-Sticks (Wechseldatenträger) werden vorher unter /mnt/<laufwerk> eingebunden.
#   riddle-vault           Ersteller (Stick erstellen)
#   riddle-vault --stick   einen fertigen Stick öffnen (Rätsel lösen)
set -uo pipefail
APP="$HOME/riddle-vault/riddle-vault.AppImage"
[ -x "$APP" ] || { echo "riddle-vault ist nicht installiert ($APP fehlt)." >&2; exit 1; }

# Wechseldatenträger von Windows abfragen und fehlende Laufwerke einbinden.
letters="$(powershell.exe -NoProfile -Command \
  "(Get-Volume | Where-Object { \$_.DriveType -eq 'Removable' -and \$_.DriveLetter }).DriveLetter -join ' '" \
  2>/dev/null | tr -d '\r')"
sticks=()
for L in $letters; do
  l="$(echo "$L" | tr 'A-Z' 'a-z')"
  mp="/mnt/$l"
  if ! mountpoint -q "$mp"; then
    echo "USB-Laufwerk $L: wird unter $mp eingebunden (Ubuntu-Passwort nötig) …"
    sudo mkdir -p "$mp" && sudo mount -t drvfs "$L:" "$mp" -o "uid=$(id -u),gid=$(id -g)" \
      || { echo "  $L: konnte nicht eingebunden werden." >&2; continue; }
  fi
  sticks+=("$mp")
  echo "USB-Stick $L: = $mp  (im Ordner-Dialog: Andere Orte > Computer > mnt > $l)"
done

export WEBKIT_DISABLE_DMABUF_RENDERER=1   # verhindert leere/weiße Fenster unter WSLg
# Ohne FUSE trotzdem starten
if ! ldconfig -p 2>/dev/null | grep -q 'libfuse.so.2'; then export APPIMAGE_EXTRACT_AND_RUN=1; fi

if [ "${1:-}" = "--stick" ]; then
  for s in "${sticks[@]}"; do
    if [ -f "$s/vault/header.json" ]; then export RV_STICK_ROOT="$s"; break; fi
  done
  [ -n "${RV_STICK_ROOT:-}" ] && echo "Öffne Stick $RV_STICK_ROOT" || echo "Kein Tresor-Stick gefunden, bitte in der App 'Stick öffnen' wählen."
fi

cd "$HOME" || exit 1
exec "$APP" >/dev/null 2>"$HOME/riddle-vault/log.txt"
LAUNCHER
chmod +x "$BIN/riddle-vault"
grep -q '.local/bin' "$HOME/.profile" 2>/dev/null || echo 'PATH="$HOME/.local/bin:$PATH"' >> "$HOME/.profile"

say "Fertig."
echo "Ubuntu-Fenster einmal schließen und neu öffnen, dann 'riddle-vault' eingeben."
echo "Fertigen Stick öffnen: 'riddle-vault --stick'."
