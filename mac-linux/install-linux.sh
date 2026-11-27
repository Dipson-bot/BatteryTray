#!/usr/bin/env bash
# BatteryTray installer for Ubuntu, Linux Mint, Fedora (and other apt/dnf distros). Run: bash install-linux.sh
# Uninstall: bash install-linux.sh --uninstall
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
app="${XDG_DATA_HOME:-$HOME/.local/share}/batterytray"
autostart="$HOME/.config/autostart/batterytray.desktop"
launcher="${XDG_DATA_HOME:-$HOME/.local/share}/applications/batterytray.desktop"
rule=/etc/udev/rules.d/70-batterytray.rules

if [ "${1:-}" = "--uninstall" ]; then
  pkill -f "$app/batterytray.py" || true
  rm -f "$autostart" "$launcher"
  rm -rf "$app/venv" "$app/batterytray.py" "$app/batterytray.png"   # history and counters are kept
  sudo rm -f "$rule" && sudo udevadm control --reload
  echo "Removed. Battery history kept in $app"
  exit 0
fi

echo "1/5 System packages (asks for your password)"
if command -v apt-get >/dev/null; then
  # PyGObject + AppIndicator: a real tray icon on GNOME/Cinnamon/KDE, also on Wayland; Tk: the window
  sudo apt-get install -y python3-venv python3-gi gir1.2-ayatanaappindicator3-0.1 python3-tk upower
elif command -v dnf >/dev/null; then
  # Fedora's GNOME hides tray icons unless the AppIndicator extension is installed and enabled
  sudo dnf install -y python3 python3-gobject libayatana-appindicator-gtk3 python3-tkinter upower gnome-shell-extension-appindicator
else
  echo "No apt or dnf: install Python 3 venv, PyGObject, Ayatana AppIndicator, Tkinter and upower yourself, then re-run." >&2
fi

echo "2/5 Receiver permission (udev rule)"
sudo install -m 644 "$here/70-batterytray.rules" "$rule"
sudo udevadm control --reload
sudo udevadm trigger --subsystem-match=hidraw

echo "3/5 Python environment"
mkdir -p "$app"
# system site packages: reuse the distro's PyGObject and Tkinter instead of compiling them
python3 -m venv --system-site-packages "$app/venv"
"$app/venv/bin/pip" install --quiet --disable-pip-version-check hidapi pystray pillow
install -m 755 "$here/batterytray.py" "$app/batterytray.py"
install -m 644 "$here/batterytray.png" "$app/batterytray.png"
"$app/venv/bin/python" "$app/batterytray.py" --test

echo "4/5 App menu entry (search for BatteryTray) and start at sign-in"
mkdir -p "$(dirname "$launcher")" "$(dirname "$autostart")"
cat > "$launcher" <<EOF
[Desktop Entry]
Type=Application
Name=BatteryTray
Comment=Battery levels of your wireless devices
Exec="$app/venv/bin/python" "$app/batterytray.py" --window
Icon=$app/batterytray.png
Categories=Utility;System;
Terminal=false
EOF
cat > "$autostart" <<EOF
[Desktop Entry]
Type=Application
Name=BatteryTray
Comment=Battery levels of your wireless devices in the system tray
Exec="$app/venv/bin/python" "$app/batterytray.py"
Icon=$app/batterytray.png
X-GNOME-Autostart-enabled=true
EOF
command -v update-desktop-database >/dev/null && update-desktop-database "$(dirname "$launcher")" || true

echo "5/5 Starting"
pkill -f "$app/batterytray.py" || true
nohup "$app/venv/bin/python" "$app/batterytray.py" >/dev/null 2>&1 &
echo
echo "Done. Reading now:"
"$app/venv/bin/python" "$app/batterytray.py" --once || true
echo "Open the window: search for BatteryTray in your app menu, or click the tray icon > Open BatteryTray."
if command -v gnome-extensions >/dev/null && ! gnome-extensions list --enabled 2>/dev/null | grep -qi appindicator; then
  echo "GNOME: turn on 'AppIndicator and KStatusNotifierItem Support' in the Extensions app (log out/in once) to see the tray icon."
fi
