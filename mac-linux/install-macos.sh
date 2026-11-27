#!/usr/bin/env bash
# BatteryTray installer for macOS. Run in Terminal: bash install-macos.sh
# Uninstall: bash install-macos.sh --uninstall
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
app="$HOME/Library/Application Support/BatteryTray"
plist="$HOME/Library/LaunchAgents/com.batterytray.plist"

if [ "${1:-}" = "--uninstall" ]; then
  launchctl unload "$plist" 2>/dev/null || true
  rm -f "$plist"
  rm -rf "$app/venv" "$app/batterytray.py"   # history.csv is kept
  echo "Removed. Battery history kept in $app/history.csv"
  exit 0
fi

# python3 comes with the Xcode Command Line Tools; macOS offers to install them on first use
command -v python3 >/dev/null || { echo "Install Python 3 first (xcode-select --install)." >&2; exit 1; }

echo "1/3 Python environment"
mkdir -p "$app"
python3 -m venv "$app/venv"
"$app/venv/bin/pip" install --quiet --disable-pip-version-check hidapi pystray pillow
install -m 755 "$here/batterytray.py" "$app/batterytray.py"
"$app/venv/bin/python" "$app/batterytray.py" --test

echo "2/3 Start at sign-in"
mkdir -p "$(dirname "$plist")"
cat > "$plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>com.batterytray</string>
  <key>ProgramArguments</key><array>
    <string>$app/venv/bin/python</string><string>$app/batterytray.py</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>LimitLoadToSessionType</key><string>Aqua</string>
</dict></plist>
EOF

echo "3/3 Starting"
launchctl unload "$plist" 2>/dev/null || true
launchctl load "$plist"
echo
echo "Done. Reading now:"
"$app/venv/bin/python" "$app/batterytray.py" --once || true
echo "If macOS asks for Input Monitoring for Python, allow it in System Settings > Privacy & Security."
