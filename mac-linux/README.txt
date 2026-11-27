BatteryTray for macOS and Linux
===============================

Mouse battery in the menu bar (macOS) or system tray (Linux), for a mouse on the HS6219
2.4 GHz receiver (USB 32C2:0027, "2.4G Wireless Receiver") or the same mouse over
Bluetooth ("BT Mouse"). Same readings, history and learning as the Windows version.

The icon shows the level (F = full, grey = asleep, red = 15% or less). Click it for:
  - status (2.4 GHz / Bluetooth, charging, asleep)
  - about N h of use left (~days at your usual pace)
  - full charge = M h of use
  - the last measured full charge (100% down to the next charge: days, hours of use)
  - Refresh, Quit
It learns from use: each discharge refines "% per hour of use", averaged over all of
them (7 days of history). Charge to 100% and use it normally; it gets better each cycle.
There is no hover card or chart here: tray menus can only show text.

Linux (Ubuntu, Linux Mint, Fedora; other apt/dnf distros)
  1. Unzip, open a terminal in the folder, run:   bash install-linux.sh
     It asks for your password once to install: python3-venv, PyGObject, the
     AppIndicator library, upower, and a udev rule so you can read the receiver
     without root (/etc/udev/rules.d/70-batterytray.rules).
  2. Unplug and replug the receiver once.
  3. Fedora (GNOME): open Extensions and turn on "AppIndicator and KStatusNotifierItem
     Support", then log out and in. Ubuntu shows tray icons already; Mint (Cinnamon) too.
  Starts at sign-in (~/.config/autostart/batterytray.desktop).
  Uninstall: bash install-linux.sh --uninstall

macOS
  1. Unzip, open Terminal in the folder, run:   bash install-macos.sh
     (If python3 is missing, macOS offers the Command Line Tools; install, re-run.)
  2. If macOS asks to allow Input Monitoring for Python, allow it in System Settings >
     Privacy & Security, then click Refresh in the menu.
  Starts at sign-in (~/Library/LaunchAgents/com.batterytray.plist).
  Uninstall: bash install-macos.sh --uninstall

Check / troubleshoot
  .../venv/bin/python batterytray.py --once   one reading from receiver and Bluetooth
  .../venv/bin/python batterytray.py --test   self-test
  Bluetooth name differs from "BT Mouse"? Set BATTERYTRAY_BT_NAME to it.
  History: ~/.local/share/batterytray/history.csv (Linux),
           ~/Library/Application Support/BatteryTray/history.csv (macOS).
  The file format matches the Windows version's, so a history file can be copied across.
