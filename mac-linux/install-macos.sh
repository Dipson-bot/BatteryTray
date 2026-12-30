#!/usr/bin/env bash
# BatteryTray installer for macOS. Run in Terminal: bash install-macos.sh
# Uninstall: bash install-macos.sh --uninstall
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
app="$HOME/Library/Application Support/BatteryTray"
plist="$HOME/Library/LaunchAgents/com.batterytray.plist"
bundle="$HOME/Applications/BatteryTray.app"

if [ "${1:-}" = "--uninstall" ]; then
  launchctl unload "$plist" 2>/dev/null || true
  pkill -f "$app/batterytray.py" || true
  rm -f "$plist"
  rm -rf "$bundle" "$app/venv" "$app/batterytray.py"   # history and counters are kept
  echo "Removed. Battery history kept in $app"
  exit 0
fi

# python3 comes with the Xcode Command Line Tools; macOS offers to install them on first use
command -v python3 >/dev/null || { echo "Install Python 3 first (xcode-select --install)." >&2; exit 1; }

# the window needs Tkinter, which Homebrew's Python leaves out: take the first Python that has it
py=python3
for p in python3 /Library/Frameworks/Python.framework/Versions/Current/bin/python3 /usr/bin/python3; do
  if "$p" -c "import tkinter" 2>/dev/null; then py="$p"; break; fi
done

echo "1/4 Python environment"
mkdir -p "$app"
"$py" -m venv --clear "$app/venv"
"$app/venv/bin/pip" install --quiet --disable-pip-version-check hidapi pystray pillow
install -m 755 "$here/batterytray.py" "$app/batterytray.py"
"$app/venv/bin/python" "$app/batterytray.py" --test
"$app/venv/bin/python" -c "import tkinter" 2>/dev/null || echo "Note: this Python has no Tkinter, so the window will not open (the menu bar icon still works). To fix it: brew install python-tk, then run this again."

echo "2/4 BatteryTray.app in ~/Applications (Spotlight finds it)"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
cat > "$bundle/Contents/MacOS/BatteryTray" <<EOF
#!/bin/bash
exec "$app/venv/bin/python" "$app/batterytray.py" --window
EOF
chmod 755 "$bundle/Contents/MacOS/BatteryTray"
icon=""
if sips -s format icns "$here/batterytray.png" --out "$bundle/Contents/Resources/BatteryTray.icns" >/dev/null 2>&1; then icon="<key>CFBundleIconFile</key><string>BatteryTray</string>"; fi
cat > "$bundle/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>BatteryTray</string>
  <key>CFBundleExecutable</key><string>BatteryTray</string>
  <key>CFBundleIdentifier</key><string>com.batterytray.window</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  $icon
</dict></plist>
EOF

echo "3/4 Start at sign-in"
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

echo "4/4 Starting"
launchctl unload "$plist" 2>/dev/null || true
pkill -f "$app/batterytray.py" || true   # after an update it no longer belongs to launchd
launchctl load "$plist"
echo
echo "Done. Reading now:"
"$app/venv/bin/python" "$app/batterytray.py" --once || true
echo "Open the window: Spotlight > BatteryTray, or the menu bar icon > Open BatteryTray."
echo "If macOS asks for Input Monitoring for Python, allow it in System Settings > Privacy & Security."
