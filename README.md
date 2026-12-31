# <img src="docs/icon.png" width="36" align="top" alt=""> BatteryTray

See the battery level of your wireless devices at a glance, including mice, keyboards, headphones and controllers: on the **Windows** taskbar, in the **macOS** menu bar, or in the **Linux** system tray. It learns how long each battery really lasts from the way you use it.

![BatteryTray on the Windows 11 taskbar: mouse 100%, keyboard 53%](docs/taskbar.png)

The first time you open it, a short **Quick guide** explains how it works and which devices it supports; it stays one click away in the window.

![The Quick guide: on the taskbar, what works, what does not work, a device is missing, how time left is learned](docs/window-guide-light.png)

Open **BatteryTray** from the Start menu (or click a device on the taskbar) for the full window: every device, its learned estimates, its history and its details.

![The BatteryTray window: mouse at 100% with time left, full charge, battery history and device details](docs/window-mouse-dark.png)

![The BatteryTray window in light mode, keyboard selected](docs/window-keyboard-light.png)

Hover a device on the taskbar for a quick card:

| Mouse (2.4 GHz) | Keyboard (Bluetooth) | Earbuds (Bluetooth) |
|---|---|---|
| ![Mouse card, dark](docs/card-mouse-dark.png) | ![Keyboard card, light](docs/card-keyboard-light.png) | ![Earbuds card, dark](docs/card-headset-dark.png) |

*Screenshots taken from the app on Windows 11. A new device shows "Learning…" until its battery has dropped for a while; then the tiles show time left and how long a full charge lasts. The macOS and Linux window shows the same information.*

## Features

| | Windows 10/11 | macOS | Linux (Ubuntu, Mint, Fedora…) |
|---|---|---|---|
| Where it shows | Taskbar next to the clock, or notification-area icons | Menu bar | System tray |
| BatteryTray window (search "BatteryTray") | ✓ Start menu | ✓ Spotlight / Applications | ✓ app menu |
| Every connected battery device | ✓ | ✓ | ✓ |
| Level, charging, asleep | ✓ | ✓ | ✓ |
| Time left and full-charge estimate, learned from use | ✓ | ✓ | ✓ |
| History chart (24 h / 3 days / 7 days) with forecast | ✓ | ✓ | ✓ |
| Device details (firmware, IDs, manufacturer, polling rate…) | ✓ | ✓ | ✓ |
| Hover card, drag to reorder or to hide behind ^ | ✓ | – | – |
| Disconnect and Connect a device, Bluetooth on or off | ✓ | – | – |
| Updates itself | ✓ | ✓ | ✓ |
| Starts at sign-in | ✓ (one click) | ✓ (installer) | ✓ (installer) |

### The window

- **Devices** on the left, the selected one on the right: level, **time left** and how long a **full charge** lasts.
- **Battery history** for the last 24 hours, 3 days or 7 days, with a forecast at the learned rate.
- **Battery life:** drain per hour of use and per day, the last full charge as measured, tracking start.
- **Quick guide**, bottom left: how to use it, what works, what does not, and what to do when a device is missing.
- **Device details:** whatever the device reports. For Bluetooth devices: address, connection type, manufacturer, model, firmware, vendor/product ID. For the 2.4 GHz receiver: receiver and mouse firmware, serial, paired mouse ID, polling rate, DPI step. On Linux: what UPower knows (vendor, model, serial, battery technology).
- Closing the window keeps BatteryTray running in the background; opening it again shows the same window (never a second copy).

### Windows: on the taskbar, or hidden behind the ^ arrow

Each device can sit on the **taskbar strip** next to the clock, or be **hidden in the tray** behind the ^ arrow (the hidden-icons area). You choose per device:

- **Reorder:** drag a device left or right along the strip. The order is remembered.
- **Hide one:** drag it off the strip onto the **^ arrow** (or up off the taskbar). A hint shows *Release to hide … in the tray (^)*. It then lives behind the ^ arrow as its own icon.
- **Bring one back:** right-click → the device → **Show on the taskbar**, or its switch in the window.
- **Hide all:** right-click → **All devices in the tray (^)**, or the switch in the window. New devices then start there too.
- In the tray, Windows lets you drag an icon out onto the taskbar corner or back behind the ^ arrow, and remembers each device's place across sleeps, reconnects and restarts.
- **Disconnect one:** the **Disconnect** button on its hover card or in the window, or right-click → the device → **Disconnect**. It stays paired. Earbuds, headsets and other classic Bluetooth devices disconnect at once. Bluetooth LE keyboards and mice and the HS6219 receiver have no such command in Windows, so they are switched off on this PC instead: Windows asks for permission, and they stay off until you choose **Connect** or restart Windows. Not available for devices on a Logitech receiver.
- **Connect one:** paired devices that are not connected are listed in the window under **Not connected**; click **Connect** there or in the right-click menu. A headset must be switched on and in range. Keyboards, mice and controllers connect by themselves when you switch them on.
- **Low battery alert:** a notification when a device in use falls to 15%, and once more at 5%. After a charge it can tell you again. Turn it off with **Low battery alert** in the window (Windows) or the menu.
- **Bluetooth on or off:** the **Bluetooth** switch at the bottom left of the window, the same as the one in Windows.
- **Taskbar or tray, per device:** the **On the taskbar** switch next to the device's name in the window.
- **Click** a device (strip or tray) to open the window on it; **hover** for its card, which stays open while you point at it (turn off **Hover card stays open** in the window or the menu to have it close at once); **right-click** for each device's status and placement, **Open BatteryTray**, **Start with Windows**, Quick guide, Refresh, Updates and Exit.

## Supported devices

- **Bluetooth devices that report a battery level**: keyboards, mice, headphones and earbuds, controllers, pens, speakers. On Windows this is the same level Windows shows in *Settings → Bluetooth & devices*; on Linux, everything UPower lists; on macOS, every Bluetooth device with a battery level.
- **Game controllers**: Xbox (wireless), PlayStation (DualShock 4, DualSense, DualSense Edge) and Nintendo Switch (Pro Controller, Joy-Con) on Windows, and on Linux through its own drivers. On macOS only when the system reports their battery. On Windows, a PlayStation controller on Bluetooth sends its level only after a game or Steam has used it, or on the cable; Xbox and Switch controllers report only a few steps.
- **Logitech receivers** (Unifying, Bolt, Lightspeed) on Windows and Linux.
- **Wireless receivers on Linux** that the kernel already supports appear through UPower as well.
- **The HS6219 2.4 GHz receiver** (USB ID `32C2:0027`, listed as "2.4G Wireless Receiver") is read directly on all three systems. When its mouse switches to Bluetooth ("BT Mouse"), it stays one device with one history.

Other 2.4 GHz receivers each speak their own protocol. They show up when the system itself reports their battery (as on Linux above), but not otherwise.

Not sure which receiver you have?
- **Windows:** Device Manager → *Human Interface Devices* → *USB Input Device* → Properties → Details → *Hardware Ids* shows `VID_32C2&PID_0027`.
- **macOS:**  → About This Mac → More Info → System Report → USB.
- **Linux:** run `lsusb` and look for `32c2:0027`.

## Download

Get the latest files from the [**Releases**](../../releases/latest) page:

- `BatteryTray-Windows-x64.zip`: Windows 10/11, one small program, ready to run, nothing else to install.
- `BatteryTray-mac-linux.zip`: macOS and Linux, with an installer for each.

## Install

### Windows

1. Unzip `BatteryTray-Windows-x64.zip` to a folder you will keep, for example `%LOCALAPPDATA%\Programs\BatteryTray`.
2. Double-click `BatteryTray.exe`. If Windows shows *"Windows protected your PC"*, click **More info → Run anyway** (the app is not code-signed).
3. Right-click the battery strip → **Start with Windows**.

BatteryTray adds itself to the Start menu on first run, so you can open its window later by searching for **BatteryTray**. Started with Windows, it stays quietly on the taskbar.

### Linux (Ubuntu, Linux Mint, Fedora and other apt/dnf distributions)

1. Unzip `BatteryTray-mac-linux.zip`, open a terminal in the folder and run:
   ```bash
   bash install-linux.sh
   ```
   It asks for your password once. It installs Python's venv, PyGObject, the AppIndicator library, Tkinter (for the window) and `upower`, adds a small udev rule so you can read the 2.4 GHz receiver without root, and adds **BatteryTray** to your app menu.
2. Unplug and replug the receiver once (if you use one).
3. **Fedora (GNOME):** open the *Extensions* app and turn on **AppIndicator and KStatusNotifierItem Support**, then log out and back in. Ubuntu and Mint show tray icons already.

### macOS

1. Unzip `BatteryTray-mac-linux.zip`, open **Terminal** in the folder and run:
   ```bash
   bash install-macos.sh
   ```
   If Python 3 is missing, macOS offers to install the Command Line Tools; accept, then run the command again.
2. If macOS asks to allow **Input Monitoring** for Python, allow it in *System Settings → Privacy & Security*, then choose **Refresh** in the menu.

It also adds **BatteryTray.app** to the Applications folder in your home folder, so Spotlight finds the window.

On macOS and Linux the menu bar / tray icon shows the **lowest** battery of all your devices (the one to charge first); click it for every device's level and estimates, or **Open BatteryTray** for the window.

## Updates

From version 2.2.0 on, BatteryTray updates itself. It asks GitHub for a new version shortly after it starts and then every 2 hours, downloads it, compares its size and SHA-256 with what GitHub lists, and tries it out. It is installed at a moment when BatteryTray is not in use; the old version closes only after the new one has shown that it works, otherwise it is put back.

The version is in the window; on Windows with a button to check for updates or to install one. In the menu (on Windows under **Updates**):

- **Check for updates** looks right away.
- **Update to v… now** appears when a new version is ready.
- **Update by itself** turns the automatic checks off or on.

BatteryTray must be in a folder you can write to. If a new version needs more system parts on macOS or Linux, it does not install itself; run the installer from the new download then.

## How the estimates work

- Every 20 seconds BatteryTray reads each device's level and whether it is in use (awake on the 2.4 GHz receiver, connected over Bluetooth).
- The readings are saved with the time and the minutes of use since the previous one; the last 90 days are kept, per device, on your computer.
- Batteries and their gauges are not even: a mouse may show 80% for 13 hours of use and then drop from 30% to 5% in two. So it learns **how many hours of use each part of the battery lasts**, averaged over all discharges, and adds up the parts that are left. Time already spent on the current level counts too.
- From how much you use the device per day it works out the calendar time.
- The card shows **time left** (hours of use, and the calendar time at your usual pace), **how long a full charge lasts**, and the **last full charge as measured** (for example "100% → 12% in 6.5 days, 31 h of use").
- It copes with imperfect batteries:
  - levels that swing up and down are smoothed, and only a real charge starts a new cycle;
  - a single wrong level right after a device connects is not shown;
  - a keyboard or mouse that takes a new Bluetooth address when it is paired again keeps its history (Windows);
  - devices that report in steps (100, 80, 60…) are measured from the moment one level is reached to the next.

**How accurate is it?**

| When | What to expect |
|---|---|
| Until the battery has dropped during 30 minutes of use | "Learning…" |
| First charge, less than half of the battery measured | A rough figure, marked *roughly* or *rough, still learning*. It can be off by half or more. |
| After one use from full to nearly empty | A good estimate, as long as you use the device in a similar way. |

The percentage itself comes from the device. Many devices estimate it from the battery voltage, so it may stay high for a long time and then fall faster near the end. BatteryTray shows what the device reports and learns from how it changes.

## Privacy

BatteryTray connects to the internet only to look for and download updates from this repository on GitHub, which sees your IP address as for any download. It sends nothing about you or your devices. With **Update by itself** off, it connects only when you click **Check for updates**. Its history stays in small files on your computer:

- Windows: `%LOCALAPPDATA%\BatteryTray\`
- macOS: `~/Library/Application Support/BatteryTray/`
- Linux: `~/.local/share/batterytray/`

## Troubleshooting

| Problem | What to do |
|---|---|
| A device is missing | It must be connected and report a battery level. On Windows, a connected device without one is listed under *Connected, no battery level* in the window, with the reason. Many keyboards and mice report it only in their Bluetooth 5.0 (BLE) mode, not in Bluetooth 3.0 mode: re-pair them choosing the "5.0" / BLE name. |
| Shows a grey number | The device is asleep. Use it; the reading refreshes within 20 seconds. |
| Linux: "Receiver found but not readable" | Run `bash install-linux.sh` again, then unplug and replug the receiver. |
| Linux (GNOME): no icon | Turn on the AppIndicator extension (see Install). |
| The receiver's mouse has another Bluetooth name than "BT Mouse" | Set the environment variable `BATTERYTRAY_BT_NAME` to that name (macOS/Linux). |
| Check the readings (macOS/Linux) | `~/.local/share/batterytray/venv/bin/python ~/.local/share/batterytray/batterytray.py --once` (macOS: the same under `~/Library/Application Support/BatteryTray`) |

## Uninstall

- **Windows:** in the window, turn off **Start with Windows**; right-click the strip → Exit; then delete the folder and the *BatteryTray* shortcut in the Start menu (right-click it → Open file location).
- **Linux:** `bash install-linux.sh --uninstall`
- **macOS:** `bash install-macos.sh --uninstall`

Your battery history is kept unless you delete the folder listed under Privacy.

## Build from source

- **Windows** (needs [Rust](https://rustup.rs) with the MSVC build tools):
  ```powershell
  cd windows-rust
  cargo build --release
  ```
  The program is `target\release\BatteryTray.exe`. `cargo test` runs the tests; `BatteryTray.exe --snapshot <folder>` saves the strip, each device's card, the window and the guide as PNG images.
- **macOS / Linux:** `mac-linux/batterytray.py` is a single Python 3 file (needs `hidapi`, `pystray`, `pillow`, and Tkinter for the window). `python3 batterytray.py --window` opens the window; `--test` runs the self-test.

- **Update test:** `python tests/update_test.py` really updates an old test version to a new one from a fake release server on your computer.

### Publish a new version

1. Change `version` in `windows-rust/Cargo.toml`, the only place that has it, and run `cargo check` in `windows-rust` (it updates `Cargo.lock`).
2. Write what is new in `RELEASE-NOTES.md`. Its first line is `# ` and the version.
3. Commit and push, then push the tag: `git tag v1.2.3` and `git push origin v1.2.3`.

GitHub then tests and builds everything, fills a draft release, and publishes it only when every file is there. Installed copies update within about 2 hours. If something fails, nothing is published.

## License

[MIT](LICENSE)
