BatteryTray for Windows 10/11 (x64)
===================================

Battery levels of your wireless devices next to the taskbar clock: every connected
Bluetooth device that reports a battery (keyboards, mice, headphones, controllers...)
and a mouse on the HS6219 2.4 GHz receiver (USB 32C2:0027, "2.4G Wireless Receiver").

  Window       search "BatteryTray" in the Start menu, or click a device on the
               taskbar: every device with time left, full charge,
               24 h / 3 day / 7 day history, battery life and device
               details (firmware, IDs, manufacturer, polling rate...). The first
               time it shows the Quick guide.
  Hover        a device's card: level, time left, how long a full charge lasts,
               12-hour history with a 12-hour forecast, last full charge. It stays open
               while you point at it; "Hover card stays open" turns that off
  Low battery  a notification at 15% and once more at 5%; "Low battery alert" in
               the window or the menu turns that off
  Drag         a device left or right to reorder (remembered), or off the strip
               onto the ^ arrow to hide it in the tray
  Right-click  "Open BatteryTray"; per device: "Show on the taskbar" / "Hide in the
               tray (^)" / "Disconnect"; "Connect ..." for paired devices that are
               not connected (Bluetooth LE keyboards and mice are switched off and
               on in Windows instead, which asks for permission); "All devices in the tray (^)", "Start with Windows",
               Quick guide, Refresh, Exit

  Hidden devices get their own tray icon behind the ^ arrow. Windows lets you drag
  it onto the taskbar corner or back, and remembers its place per device.

Install
  1. Unzip this folder somewhere permanent, e.g. %LOCALAPPDATA%\Programs\BatteryTray
  2. Double-click BatteryTray.exe. If Windows says "Windows protected your PC"
     (the app is not signed), click More info > Run anyway.
  3. Right-click the battery strip > Start with Windows.
  BatteryTray adds itself to the Start menu on first run: search "BatteryTray" to
  find it later.
  Nothing else to install.

What works, and what does not
  Works: Bluetooth devices that show a percentage in Settings > Bluetooth & devices;
  Xbox, PlayStation (DualShock 4, DualSense) and Nintendo Switch controllers; mice and
  keyboards on a Logitech Unifying, Bolt or Lightspeed receiver; and a mouse on the
  HS6219 2.4 GHz receiver (USB 32C2:0027).
  A PlayStation controller on Bluetooth sends its level only after a game or Steam has
  used it, or on the cable. Xbox and Switch controllers report only a few steps.
  Does not: other 2.4 GHz USB receivers (Razer, Corsair, headset dongles...): each
  brand keeps its battery level to its own app. If the device also has Bluetooth,
  connect it that way.

Updates
  BatteryTray looks for a new version on GitHub every 2 hours and installs it when it
  is not in use. Right-click a device > Updates: "Check for updates", "Update by
  itself" (untick to turn it off) and the version. Keep it in a folder you can write to.
  It sends nothing about you or your devices.

Uninstall
  Right-click the strip > untick Start with Windows > Exit, then delete the folder
  and the BatteryTray shortcut in the Start menu.
  Optional: delete %LOCALAPPDATA%\BatteryTray (history and settings).

How the estimates work
  Every 20 s it reads each device's level and whether it is in use (awake on the
  receiver, connected over Bluetooth). Readings are saved per device with the time
  and the minutes of use since the last one (90 days, %LOCALAPPDATA%\BatteryTray).
  From every discharge it learns how many hours of use each part of the battery
  lasts, because batteries do not drop evenly. Levels that swing are smoothed, and a
  single wrong level right after connecting is not shown.
  "Learning..." stays until the battery has dropped during 30 minutes of use.
  "roughly" and "still learning" stay until half of the battery has been measured.
  One use from full to nearly empty gives good numbers.

Troubleshooting
  A device is missing: switch it on, use it and wait 20 seconds. It must show a
  battery in Settings > Bluetooth & devices. Many keyboards and mice send their level
  only in Bluetooth 5.0 (BLE) mode, not in 3.0 mode: pair them again under the name
  that says 5.0 or BLE.
  Errors, if any: %TEMP%\BatteryTray-errors.log
  Pictures: BatteryTray.exe --snapshot <folder> saves the strip, cards and window.
