# BatteryTray

See the battery level of your wireless mouse at a glance: on the **Windows** taskbar, in the **macOS** menu bar, or in the **Linux** system tray. It works with the mouse on its **2.4 GHz USB receiver** and over **Bluetooth**, and it learns how long your battery really lasts from the way you use it.

| | Windows 10/11 | macOS | Linux (Ubuntu, Mint, Fedora…) |
|---|---|---|---|
| Where it shows | Taskbar, next to the clock | Menu bar | System tray |
| Level, charging, asleep | ✓ | ✓ | ✓ |
| Time left and full-charge estimate | ✓ (hover card) | ✓ (menu) | ✓ (menu) |
| 12 h history chart and forecast | ✓ | – | – |
| Starts at sign-in | ✓ (shortcut) | ✓ (installer) | ✓ (installer) |

## Supported devices

- Mice on the **HS6219 2.4 GHz receiver**: USB ID `32C2:0027`, listed by the system as "2.4G Wireless Receiver".
- The same mouse in **Bluetooth** mode (named "BT Mouse"; you can set another name, see below).

Not sure which receiver you have?
- **Windows:** Device Manager → *Human Interface Devices* → *USB Input Device* → Properties → Details → *Hardware Ids* shows `VID_32C2&PID_0027`.
- **macOS:**  → About This Mac → More Info → System Report → USB.
- **Linux:** run `lsusb` and look for `32c2:0027`.

## Download

Get the latest files from the [**Releases**](../../releases/latest) page:

- `BatteryTray-Windows-x64.zip`: Windows 10/11, ready to run, nothing else to install.
- `BatteryTray-mac-linux.zip`: macOS and Linux, with an installer for each.

## Install

### Windows

1. Unzip `BatteryTray-Windows-x64.zip` to a folder you will keep, for example `C:\Tools\BatteryTray`.
2. Double-click `BatteryTray.exe`. If Windows shows *"Windows protected your PC"*, click **More info → Run anyway** (the app is not code-signed).
3. To start it with Windows: press **Win + R**, type `shell:startup`, press Enter, and put a shortcut to `BatteryTray.exe` in that folder.

The reading appears next to the clock. **Hover** it for details; **right-click** it for the last full charge, Refresh and Exit.

### Linux (Ubuntu, Linux Mint, Fedora and other apt/dnf distributions)

1. Unzip `BatteryTray-mac-linux.zip`, open a terminal in the folder and run:
   ```bash
   bash install-linux.sh
   ```
   It asks for your password once. It installs Python's venv, PyGObject, the AppIndicator library and `upower`, and adds a small udev rule so you can read the receiver without root.
2. Unplug and replug the receiver once.
3. **Fedora (GNOME):** open the *Extensions* app and turn on **AppIndicator and KStatusNotifierItem Support**, then log out and back in. Ubuntu and Mint show tray icons already.

### macOS

1. Unzip `BatteryTray-mac-linux.zip`, open **Terminal** in the folder and run:
   ```bash
   bash install-macos.sh
   ```
   If Python 3 is missing, macOS offers to install the Command Line Tools; accept, then run the command again.
2. If macOS asks to allow **Input Monitoring** for Python, allow it in *System Settings → Privacy & Security*, then choose **Refresh** in the menu.

## How the estimates work

- Every 20 seconds BatteryTray reads the battery level and whether the mouse is awake (in use).
- Each reading is saved with the time and how many minutes the mouse was used since the previous one. The last 7 days are kept on your computer.
- Every discharge, from a charge down to the next charge, teaches it two rates: **% per hour of use** and **% per clock hour**. Both are averaged over all discharges, so the estimate improves with every cycle.
- It then shows **about N hours of use left (~days at your usual pace)**, **how long a full charge lasts**, and the **last full charge as measured** (for example "100% → 12% in 6.5 days, 31 h of use").
- It copes with imperfect batteries:
  - small upticks caused by reading noise are ignored, and only a real charge starts a new cycle;
  - mice that report in steps (100, 80, 60…) are measured up to the moment each level was reached, so a level that "sticks" for days does not distort the estimate.
- Estimates appear once the battery has dropped for at least 30 minutes. For the best numbers, charge to 100% and use the mouse normally.

The percentage itself comes from the mouse. Many mice estimate it from the battery voltage, so it may stay high for a long time and then fall faster near the end. BatteryTray shows what the mouse reports and learns from how it changes.

## Privacy

BatteryTray works entirely offline. It never connects to the internet, and its history stays in a small file on your computer:

- Windows: `%LOCALAPPDATA%\BatteryTray\history.csv`
- macOS: `~/Library/Application Support/BatteryTray/history.csv`
- Linux: `~/.local/share/batterytray/history.csv`

## Troubleshooting

| Problem | What to do |
|---|---|
| Nothing appears | Make sure the receiver is plugged in and move the mouse once. |
| Shows "--" or a grey number | The mouse is asleep. Move it; the reading refreshes within 20 seconds. |
| Linux: "Receiver found but not readable" | Run `bash install-linux.sh` again, then unplug and replug the receiver. |
| Linux (GNOME): no icon | Turn on the AppIndicator extension (see Install). |
| Bluetooth name is not "BT Mouse" | Set the environment variable `BATTERYTRAY_BT_NAME` to your mouse's Bluetooth name (macOS/Linux). |
| Check a reading (macOS/Linux) | `~/.local/share/batterytray/venv/bin/python ~/.local/share/batterytray/batterytray.py --once` (macOS: same under `~/Library/Application Support/BatteryTray`) |

## Uninstall

- **Windows:** right-click the reading → Exit, then delete the folder and the shortcut in `shell:startup`.
- **Linux:** `bash install-linux.sh --uninstall`
- **macOS:** `bash install-macos.sh --uninstall`

Your battery history is kept unless you delete the folder listed under Privacy.

## Build from source

- **Windows** (needs the .NET 8 SDK):
  ```powershell
  cd windows
  dotnet publish -c Release -r win-x64 --self-contained -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:EnableCompressionInSingleFile=true -o ..\dist\BatteryTray
  ```
  `BatteryTray.exe --test` runs the self-test.
- **macOS / Linux:** `mac-linux/batterytray.py` is a single Python 3 file (needs `hidapi`, `pystray`, `pillow`). `python3 batterytray.py --test` runs the self-test.

## License

[MIT](LICENSE)
