#!/usr/bin/env bash
# BatteryTray installer for Ubuntu, Linux Mint, Fedora (and other apt/dnf distros). Run: bash install-linux.sh
# Uninstall: bash install-linux.sh --uninstall
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
app="${XDG_DATA_HOME:-$HOME/.local/share}/batterytray"
autostart="$HOME/.config/autostart/batterytray.desktop"
rule=/etc/udev/rules.d/70-batterytray.rules

if [ "${1:-}" = "--uninstall" ]; then
  pkill -f "$app/batterytray.py" || true
  rm -f "$autostart"
  rm -rf "$app/venv" "$app/batterytray.py"   # history.csv is kept
  sudo rm -f "$rule" && sudo udevadm control --reload
  echo "Removed. Battery history kept in $app/history.csv"
  exit 0
fi

echo "1/4 System packages (asks for your password)"
if command -v apt-get >/dev/null; then
  # PyGObject + AppIndicator give a real tray icon on GNOME/Cinnamon/KDE, also on Wayland
  sudo apt-get install -y python3-venv python3-gi gir1.2-ayatanaappindicator3-0.1 upower
elif command -v dnf >/dev/null; then
  # Fedora's GNOME hides tray icons unless the AppIndicator extension is installed and enabled
  sudo dnf install -y python3 python3-gobject libayatana-appindicator-gtk3 upower gnome-shell-extension-appindicator
else
  echo "No apt or dnf: install Python 3 venv, PyGObject, Ayatana AppIndicator and upower yourself, then re-run." >&2
fi

echo "2/4 Receiver permission (udev rule)"
sudo install -m 644 "$here/70-batterytray.rules" "$rule"
sudo udevadm control --reload
sudo udevadm trigger --subsystem-match=hidraw

echo "3/4 Python environment"
mkdir -p "$app"
# system site packages: reuse the distro's PyGObject instead of compiling it
python3 -m venv --system-site-packages "$app/venv"
"$app/venv/bin/pip" install --quiet --disable-pip-version-check hidapi pystray pillow
install -m 755 "$here/batterytray.py" "$app/batterytray.py"
"$app/venv/bin/python" "$app/batterytray.py" --test

echo "4/4 Start at sign-in"
mkdir -p "$(dirname "$autostart")"
cat > "$autostart" <<EOF
[Desktop Entry]
Type=Application
Name=BatteryTray
Comment=Mouse battery in the system tray
Exec="$app/venv/bin/python" "$app/batterytray.py"
X-GNOME-Autostart-enabled=true
EOF

pkill -f "$app/batterytray.py" || true
nohup "$app/venv/bin/python" "$app/batterytray.py" >/dev/null 2>&1 &
echo
echo "Done. Reading now:"
"$app/venv/bin/python" "$app/batterytray.py" --once || true
if command -v gnome-extensions >/dev/null && ! gnome-extensions list --enabled 2>/dev/null | grep -qi appindicator; then
  echo "GNOME: turn on 'AppIndicator and KStatusNotifierItem Support' in the Extensions app (log out/in once) to see the icon."
fi
