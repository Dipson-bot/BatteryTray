BatteryTray for Windows 10/11 (x64)
===================================

Shows the battery of a wireless mouse on its 2.4 GHz receiver (HS6219, USB 32C2:0027,
"2.4G Wireless Receiver"), or of the same mouse over Bluetooth ("BT Mouse"), as
"<mouse> 80%" on the taskbar next to the clock.

  Hover        card with level, time left, how long a full charge lasts, and a chart
               of the last 12 hours plus a 12-hour forecast
  Right-click  status, the last measured full charge, Refresh, Exit

Install
  1. Unzip this folder somewhere permanent, e.g. C:\Tools\BatteryTray
  2. Double-click BatteryTray.exe. If Windows says "Windows protected your PC"
     (the app is not signed), click More info > Run anyway.
  3. Start it with Windows: press Win+R, type shell:startup, press Enter, and put a
     shortcut to BatteryTray.exe in the folder that opens.
  No .NET install needed: it is included.

Uninstall
  Right-click the reading > Exit, delete the folder and the shortcut in shell:startup.
  Optional: delete %LOCALAPPDATA%\BatteryTray (battery history).

How the estimates work
  Every 20 s it reads the level and whether the mouse is awake (in use). Each reading
  is saved with the time and the minutes of use since the last one (7 days kept, in
  %LOCALAPPDATA%\BatteryTray\history.csv). Every discharge, from a charge down to the
  next charge, teaches it "% per hour of use" and "% per clock hour", averaged over
  all of them, so it gets more accurate with each cycle. Small upticks from reading
  noise are ignored, and mice that report in steps (100, 80, 60...) are measured up
  to the moment a level was reached. Estimates start once the battery has dropped
  for at least 30 minutes. On Bluetooth, "connected" counts as use.

Troubleshooting
  Nothing on the taskbar: the receiver is not plugged in, or the mouse has not been
  seen yet (move it). Errors, if any: %TEMP%\BatteryTray-errors.log
  Self-test: BatteryTray.exe --test writes selftest.txt next to the exe.
