BatteryTray for macOS and Linux
===============================

Battery levels of your wireless devices in the menu bar (macOS) or system tray
(Linux): every battery-powered peripheral the system knows (Linux: everything UPower
lists, including many wireless receivers; macOS: every Bluetooth device with a battery
level) and a mouse on the HS6219 2.4 GHz receiver (USB 32C2:0027). Same readings,
history and learning as the Windows version.

The icon shows the LOWEST level of all devices (F = full, grey = asleep, red = 15% or
less, blue = charging). Click it for every device:
  - level and state
  - time left (hours of use, ~days at your usual pace)
  - how long a full charge lasts
  - the last measured full charge
  - Quick guide, Refresh, Quit
A notification tells you when a device in use falls to 15%, and once more at 5%; untick
"Low battery alert" in the menu to turn that off.
It learns from use: how many hours each part of the battery lasts, averaged over all
discharges (90 days of history per device). Until half of the battery has been measured
the time left says "roughly"; one use from full to nearly empty gives good numbers.

The window (tray menu > Open BatteryTray; Linux app menu or macOS Spotlight:
"BatteryTray"): every device with time left, full charge, a 24 h /
3 day / 7 day history chart, battery life and device details.
The first time it shows the Quick guide: how to use it, what works, what does not.

Linux (Ubuntu, Linux Mint, Fedora; other apt/dnf distros)
  1. Unzip, open a terminal in the folder, run:   bash install-linux.sh
     It asks for your password once to install: python3-venv, PyGObject, the
     AppIndicator library, Tkinter (the window), upower, and a udev rule so you can
     read the 2.4 GHz receiver without root (/etc/udev/rules.d/70-batterytray.rules).
     Adds BatteryTray to the app menu.
  2. Unplug and replug the receiver once (if you use one).
  3. Fedora (GNOME): open Extensions and turn on "AppIndicator and KStatusNotifierItem
     Support", then log out and in. Ubuntu shows tray icons already; Mint (Cinnamon) too.
  Starts at sign-in (~/.config/autostart/batterytray.desktop).
  Uninstall: bash install-linux.sh --uninstall

macOS
  1. Unzip, open Terminal in the folder, run:   bash install-macos.sh
     (If python3 is missing, macOS offers the Command Line Tools; install, re-run.)
  2. If macOS asks to allow Input Monitoring for Python, allow it in System Settings >
     Privacy & Security, then click Refresh in the menu.
  Adds ~/Applications/BatteryTray.app (Spotlight finds it) and starts at sign-in
  (~/Library/LaunchAgents/com.batterytray.plist).
  Uninstall: bash install-macos.sh --uninstall

Updates
  BatteryTray looks for a new version on GitHub every 2 hours and installs it when its
  window is closed. In the menu: "Check for updates", "Update by itself" (untick to turn
  it off) and the version. It sends nothing about you or your devices.

Check / troubleshoot
  .../venv/bin/python batterytray.py --window the window
  .../venv/bin/python batterytray.py --once   one reading of every device
  .../venv/bin/python batterytray.py --test   self-test
  The receiver's mouse has another Bluetooth name than "BT Mouse"? Set
  BATTERYTRAY_BT_NAME to it.
  History: ~/.local/share/batterytray/ (Linux),
           ~/Library/Application Support/BatteryTray/ (macOS).
  The file format matches the Windows version's, so history files can be copied across.
