BatteryTray for Windows 10/11 (x64)
===================================

Battery levels of your wireless devices next to the taskbar clock: every connected
Bluetooth device that reports a battery (keyboards, mice, headphones, controllers...)
and a mouse on the HS6219 2.4 GHz receiver (USB 32C2:0027, "2.4G Wireless Receiver").

  Window       search "BatteryTray" in the Start menu, or click a device on the
               taskbar: every device with time left, full charge, charges counted,
               full cycles, 24 h / 3 day / 7 day history, battery life and device
               details (firmware, IDs, manufacturer, polling rate...)
  Hover        a device's card: level, time left, how long a full charge lasts,
               12-hour history with a 12-hour forecast, last full charge
  Drag         a device left or right to reorder (remembered), or off the strip
               onto the ^ arrow to hide it in the tray
  Right-click  "Open BatteryTray"; per device: "Show on the taskbar" / "Hide in the
               tray (^)"; "All devices in the tray (^)", "Start with Windows",
               Refresh, Exit

  Hidden devices get their own tray icon behind the ^ arrow. Windows lets you drag
  it onto the taskbar corner or back, and remembers its place per device.

Install
  1. Unzip this folder somewhere permanent, e.g. %LOCALAPPDATA%\Programs\BatteryTray
  2. Double-click BatteryTray.exe. If Windows says "Windows protected your PC"
     (the app is not signed), click More info > Run anyway.
  3. Right-click the battery strip > Start with Windows.
  BatteryTray adds itself to the Start menu on first run: search "BatteryTray" to
  find it later.
  No .NET install needed: it is included.

Uninstall
  Right-click the strip > untick Start with Windows > Exit, then delete the folder
  and the BatteryTray shortcut in the Start menu.
  Optional: delete %LOCALAPPDATA%\BatteryTray (history and settings).

How the estimates work
  Every 20 s it reads each device's level and whether it is in use (awake on the
  receiver, connected over Bluetooth). Readings are saved per device with the time
  and the minutes of use since the last one (7 days kept, %LOCALAPPDATA%\BatteryTray).
  Every discharge, from a charge to the next, teaches it "% per hour of use" and
  "% per clock hour", averaged over all of them, so it gets better each cycle.
  Small upticks from reading noise are ignored, and devices that report in steps
  (100, 80, 60...) are measured up to the moment a level was reached. Estimates
  start once the battery has dropped for at least 30 minutes.

Troubleshooting
  A device is missing: it must be connected and show a battery in Settings >
  Bluetooth & devices. Errors, if any: %TEMP%\BatteryTray-errors.log
  Self-test: BatteryTray.exe --test writes selftest.txt next to the exe.
  Pictures: BatteryTray.exe --snapshot <folder> saves the strip and every card.
