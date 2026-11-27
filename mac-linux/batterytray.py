#!/usr/bin/env python3
"""BatteryTray for macOS and Linux: battery levels of wireless devices in the menu bar / system tray.

Devices: the mouse on its HS6219 2.4 GHz receiver (USB 32C2:0027, read through hidapi), and every battery-powered
peripheral the system knows: on Linux everything UPower lists (Bluetooth mice, keyboards, headsets, controllers,
and wireless receivers the kernel supports), on macOS every Bluetooth device that reports BatteryPercent.
Each device learns its own battery life from use; same history format and rules as the Windows version.
Receiver protocol (checked on real hardware): vendor collection FF0F:0001 (interface 2), output report 0E 20
(16 bytes) -> input 0E 20 ... (32 bytes): b[8] & 0x7F = battery %, b[8] bit 7 = charging, b[9] bit 7 = awake.

Usage: batterytray.py           tray icon
       batterytray.py --once    print one reading of every device and exit
       batterytray.py --test    self-test (no hardware needed)
"""
import os
import re
import subprocess
import sys
import threading
import time
from datetime import datetime, timedelta, timezone

VID, PID = 0x32C2, 0x0027
BT_MOUSE = os.environ.get("BATTERYTRAY_BT_NAME", "BT Mouse")  # Bluetooth name of the receiver's mouse
POLL_S = 20
LOW = 15
CHARGE_RISE = 5  # a rise this big (or the charging flag) means a charge; smaller rises are reading noise

if sys.platform == "darwin":
    DATA_DIR = os.path.expanduser("~/Library/Application Support/BatteryTray")
elif os.name == "nt":
    DATA_DIR = os.path.join(os.environ.get("LOCALAPPDATA", "."), "BatteryTray")
else:
    DATA_DIR = os.path.join(os.environ.get("XDG_DATA_HOME", os.path.expanduser("~/.local/share")), "batterytray")
EPOCH_TICKS = 621355968000000000  # .NET ticks at 1970-01-01, so the files match the Windows version's

KIND_NAMES = {"mouse": "Mouse", "keyboard": "Keyboard", "headset": "Headphones", "gamepad": "Controller",
              "speaker": "Speaker", "pen": "Pen", "phone": "Phone", "other": "Device"}


def history_file(key):
    # the receiver's mouse keeps history.csv, so version 1.0 history carries over
    return os.path.join(DATA_DIR, "history.csv" if key == "mouse" else f"history-{key}.csv")


def guess_kind(name, hint=""):
    """Device kind from the system's type hint, else from the name (same words as the Windows version)."""
    hint = hint.lower()
    for k, words in (("mouse", ("mouse",)), ("keyboard", ("keyboard",)), ("headset", ("headset", "headphone", "audio")),
                     ("gamepad", ("gaming", "joystick", "gamepad")), ("phone", ("phone",)), ("pen", ("tablet", "pen"))):
        if any(w in hint for w in words):
            return k
    n = f" {name.lower()} "
    has = lambda *w: any(x in n for x in w)
    if has("keyboard", " kb ", " keys", "keychron"):
        return "keyboard"
    if has("mouse", " mice"):
        return "mouse"
    if has("controller", "gamepad", "xbox", "dualsense", "dualshock", "joy-con", "8bitdo"):
        return "gamepad"
    if has(" pen ", "stylus", "pencil"):
        return "pen"
    if has("speaker", "soundbar", " boom", " flip", " charge "):
        return "speaker"
    if has("bud", "pods", "headset", "headphone", "earphone", " tws", " wh-", " wf-", "audio"):
        return "headset"
    if has("phone", " galaxy s", " pixel "):
        return "phone"
    return "other"


# ---- reading devices -------------------------------------------------------------------------------------

def parse(b):
    """(percent, online, charging) from a 0E 20 reply."""
    return b[8] & 0x7F, bool(b[9] & 0x80), bool(b[8] & 0x80)


def query_dongle():
    """(percent, online, charging), None if no receiver, or 'denied' if it may not be opened (Linux udev)."""
    try:
        import hid
    except ImportError:
        return None
    devs = hid.enumerate(VID, PID)
    # macOS/Windows list each collection (usage page FF0F); Linux hidraw lists whole interfaces (number 2)
    cands = [d for d in devs if d["usage_page"] == 0xFF0F] or [d for d in devs if d["interface_number"] == 2]
    denied = False
    for d in cands:
        h = hid.device()
        try:
            h.open_path(d["path"])
        except (OSError, IOError):
            denied = True
            continue
        try:
            h.write(bytes([0x0E, 0x20] + [0] * 14))
            end = time.time() + 1.5
            while time.time() < end:
                r = h.read(32, 300)
                if len(r) >= 10 and r[0] == 0x0E and r[1] == 0x20:  # interface 2 also carries reports 01 and 05
                    return parse(r)
        except (OSError, IOError, ValueError):
            pass
        finally:
            h.close()
    return "denied" if denied else None


def run(*cmd):
    try:
        return subprocess.run(cmd, capture_output=True, text=True, timeout=10).stdout
    except (OSError, subprocess.SubprocessError):
        return ""  # tool missing: no readings from it


def parse_upower(path, info):
    """One UPower device -> dict, or None for the computer's own battery/charger and devices without a level."""
    field = lambda k: (re.search(rf"^\s*{k}:\s*(.+)$", info, re.M) or [None, ""])[1].strip()
    if field("power supply") == "yes" or "DisplayDevice" in path or "line_power" in path:
        return None
    pct = re.search(r"^\s*percentage:\s*(\d+)", info, re.M)
    if not pct:
        return None
    name = field("model") or path.rsplit("/", 1)[-1]
    kind_hint = path.rsplit("/", 1)[-1].split("_")[0]  # mouse_dev_..., keyboard_..., headset_..., gaming_input_...
    serial = field("serial") or field("native-path") or name
    return {"key": "dev-" + re.sub(r"[^a-z0-9]", "", serial.lower())[-24:], "name": name,
            "kind": guess_kind(name, kind_hint), "pct": int(pct.group(1)),
            "charging": field("state") in ("charging", "fully-charged"), "via": "Bluetooth" if "_dev_" in path else "Wireless"}


def parse_ioreg(out):
    """macOS: every Bluetooth device block with a BatteryPercent."""
    found = []
    for block in out.split("+-o ")[1:]:
        name = re.search(r'"Product" = "([^"]*)"', block)
        pct = re.search(r'"BatteryPercent" = (\d+)', block)
        if not (name and pct):
            continue
        addr = re.search(r'"DeviceAddress" = "([^"]*)"', block)
        key = re.sub(r"[^a-z0-9]", "", (addr.group(1) if addr else name.group(1)).lower())[-24:]
        found.append({"key": "dev-" + key, "name": name.group(1), "kind": guess_kind(name.group(1)),
                      "pct": int(pct.group(1)), "charging": False, "via": "Bluetooth"})
    return found


def query_system():
    """Battery-powered peripherals the operating system knows about."""
    if sys.platform == "darwin":
        return parse_ioreg(run("ioreg", "-r", "-l", "-k", "BatteryPercent"))
    if os.name == "nt":
        return []  # the Windows version reads Bluetooth itself
    found = []
    for p in run("upower", "-e").split():
        d = parse_upower(p, run("upower", "-i", p))
        if d:
            found.append(d)
    return found


# ---- history and learning (same rules as the Windows version) -------------------------------------------

class Point:
    __slots__ = ("t", "pct", "charging", "active")

    def __init__(self, t, pct, charging, active=0):
        self.t, self.pct, self.charging, self.active = t, pct, charging, active


def ticks(t):
    return int(t.timestamp() * 1e7) + EPOCH_TICKS


def line(p):
    return f"{ticks(p.t)},{p.pct},{1 if p.charging else 0},{p.active}\n"


class History:
    def __init__(self, key=None, points=None):
        self.file = history_file(key) if key else None
        self.points = self.load() if points is None else points
        self.pending_active = 0  # seconds of use not yet written with a point

    def load(self):
        cut = datetime.now(timezone.utc) - timedelta(days=7)
        pts = []
        try:
            with open(self.file, encoding="utf-8") as f:
                for ln in f:
                    p = ln.strip().split(",")
                    if len(p) not in (3, 4):
                        continue
                    t = datetime.fromtimestamp((int(p[0]) - EPOCH_TICKS) / 1e7, timezone.utc)
                    if t > cut:
                        pts.append(Point(t, int(p[1]), p[2] == "1", int(p[3]) if len(p) == 4 else 0))
        except (OSError, ValueError, TypeError):
            pass  # missing or damaged file: start a fresh history
        return pts

    def record(self, pct, charging):
        """One point per change, at least every 10 minutes."""
        now = datetime.now(timezone.utc)
        last = self.points[-1] if self.points else None
        if last and last.pct == pct and last.charging == charging and now - last.t < timedelta(minutes=10):
            return
        p = Point(now, pct, charging, self.pending_active)
        self.pending_active = 0
        self.points.append(p)
        if not self.file:
            return
        try:
            os.makedirs(DATA_DIR, exist_ok=True)
            cut = now - timedelta(days=7)
            if len(self.points) == 1 or self.points[0].t < cut:  # rewrite now and then to drop old points
                self.points = [x for x in self.points if x.t >= cut]
                with open(self.file, "w", encoding="utf-8") as f:
                    f.writelines(line(x) for x in self.points)
            else:
                with open(self.file, "a", encoding="utf-8") as f:
                    f.write(line(p))
        except OSError:
            pass  # history is a nice-to-have; never stop the icon over it


def stretches(pts):
    """Discharge stretches split at every charge: (from, to, use_hours, ended_by_charge, reached, reached_use).
    reached = first point at the final level: devices that report in steps (100, 80, 60...) sit on a level for
    days, so the drain is measured up to when the level was reached, not up to now."""
    out, start = [], 0
    for i in range(1, len(pts) + 1):
        charge = i < len(pts) and (pts[i].charging or pts[i].pct - pts[i - 1].pct >= CHARGE_RISE)
        if i < len(pts) and not charge:
            continue
        if i - 1 > start:
            reached = start + 1
            while reached < i - 1 and pts[reached].pct != pts[i - 1].pct:
                reached += 1
            use = sum(pts[k].active for k in range(start + 1, i)) / 3600  # use between points belongs to the later one
            reached_use = sum(pts[k].active for k in range(start + 1, reached + 1)) / 3600
            out.append((pts[start], pts[i - 1], use, charge, pts[reached], reached_use))
        start = i
    return out


def rates(pts):
    """(% per hour of use, % per clock hour), averaged over all stretches >= 30 min with a drop."""
    drop = hours = use = use_drop = 0.0
    for a, b, _, _, reached, u in stretches(pts):
        h, d = (reached.t - a.t).total_seconds() / 3600, a.pct - b.pct
        if h >= 0.5 and d > 0:
            drop += d
            hours += h
            if u >= 0.25:  # stretches recorded before use tracking have none
                use_drop += d
                use += u
    return (use_drop / use if use else None), (drop / hours if hours else None)


def last_full_cycle(pts):
    """Most recent measured cycle from >= 95% that ended in a charge, with a drop of at least 20%."""
    for a, b, u, charged, _, _ in reversed(stretches(pts)):
        if charged and a.pct >= 95 and a.pct - b.pct >= 20:
            return a, b, u
    return None


def fmt_hours(h):
    return f"{h / 24:.1f} days".replace(".0 ", " ") if h >= 48 else f"{h:.0f} h" if h >= 1 else f"{h * 60:.0f} min"


def fmt_use(h):
    return f"{h:.0f} h" if h >= 1 else f"{h * 60:.0f} min"  # hours of use stay hours


# ---- devices and the tray icon ---------------------------------------------------------------------------

class Device:
    def __init__(self, key, name, kind):
        self.key, self.name, self.kind = key, name, kind
        self.via, self.pct, self.charging, self.asleep = "", 0, False, False
        self.hist = History(key)

    def lines(self):
        """Menu text for this device: level, time left, full charge, last full charge."""
        state = "charging" if self.charging else "asleep" if self.asleep else self.via
        kind = "" if self.name.lower() == KIND_NAMES[self.kind].lower() else f" ({KIND_NAMES[self.kind]})"
        out = [f"{self.name}{kind}: {self.pct}% · {state}"]
        per_use, per_hour = rates(self.hist.points)
        if self.charging or self.asleep:
            pass
        elif per_use and per_hour:
            out.append(f"Time left: {fmt_use(self.pct / per_use)} of use (~{fmt_hours(self.pct / per_hour)})")
        elif per_hour:
            out.append(f"Time left: about {fmt_hours(self.pct / per_hour)}")
        else:
            out.append("Time left: learning (after a 30 min drop)")
        if per_use and per_hour:
            out.append(f"Full charge: {fmt_use(100 / per_use)} of use (~{fmt_hours(100 / per_hour)})")
        elif per_hour:
            out.append(f"Full charge: about {fmt_hours(100 / per_hour)}")
        c = last_full_cycle(self.hist.points)
        out.append("Last full charge: not measured yet (charge to 100%)" if c is None else
                   f"Last full charge: {c[0].pct}% → {c[1].pct}% in {fmt_hours((c[1].t - c[0].t).total_seconds() / 3600)}"
                   + (f", {fmt_use(c[2])} of use" if c[2] > 0 else ""))
        return out


class App:
    def __init__(self):
        self.devices = {}
        self.note = ""
        self.last_poll = time.time()
        self.icon = None

    def get(self, key, name, kind):
        if key not in self.devices:
            self.devices[key] = Device(key, name, kind)
        return self.devices[key]

    def set(self, key, name, kind, via, pct, charging, since, seen):
        d = self.get(key, name, kind)
        d.name, d.kind, d.via, d.pct, d.charging, d.asleep = name, kind, via, pct, charging, False
        d.hist.pending_active += since  # shortcut: awake (receiver) or connected (system) counts as in use
        d.hist.record(pct, charging)
        seen.add(key)

    def poll(self):
        dongle, system = query_dongle(), query_system()
        now = time.time()
        since = int(min(60, now - self.last_poll))  # capped: sleep/suspend gaps are not use
        self.last_poll = now
        seen = set()
        bt_mouse = next((s for s in system if s["name"] == BT_MOUSE), None)
        self.note = "Receiver found but not readable: run install-linux.sh (udev rule)" if dongle == "denied" else ""
        if isinstance(dongle, tuple) and dongle[1]:
            self.set("mouse", "Mouse", "mouse", "2.4 GHz", dongle[0], dongle[2], since, seen)
        elif bt_mouse:
            self.set("mouse", "Mouse", "mouse", "Bluetooth", bt_mouse["pct"], bt_mouse["charging"], since, seen)
        elif isinstance(dongle, tuple) and ("mouse" in self.devices or dongle[0] > 0):
            m = self.get("mouse", "Mouse", "mouse")  # receiver plugged in, mouse asleep: keep the last level
            if m.pct == 0:
                m.pct, m.via = dongle[0], "2.4 GHz"
            m.asleep = True
            seen.add("mouse")
        for s in system:
            if s is not bt_mouse:
                self.set(s["key"], s["name"], s["kind"], s["via"], s["pct"], s["charging"], since, seen)
        for gone in set(self.devices) - seen:  # disconnected: off the menu
            del self.devices[gone]

    def ordered(self):
        return sorted(self.devices.values(), key=lambda d: (d.key != "mouse", d.name.lower()))

    def image(self):
        """The lowest level among the devices (the one that needs a charge first) on a dark pill."""
        from PIL import Image, ImageDraw, ImageFont
        devs = self.ordered()
        low = min(devs, key=lambda d: d.pct) if devs else None
        img = Image.new("RGBA", (64, 64), (0, 0, 0, 0))
        d = ImageDraw.Draw(img)
        d.rounded_rectangle((0, 8, 63, 55), radius=12, fill=(32, 32, 32, 230))  # readable on light and dark bars
        text = "--" if low is None else "F" if low.pct >= 100 else str(low.pct)
        color = ((96, 205, 255) if low and low.charging else (255, 99, 97) if low and low.pct <= LOW
                 else (150, 150, 150) if low and low.asleep else (255, 255, 255))
        font = None
        for name in ("DejaVuSans-Bold.ttf", "/System/Library/Fonts/Supplemental/Arial Bold.ttf", "arialbd.ttf"):
            try:
                font = ImageFont.truetype(name, 34)
                break
            except OSError:
                continue
        font = font or ImageFont.load_default()
        box = d.textbbox((0, 0), text, font=font)
        d.text(((64 - (box[2] - box[0])) / 2 - box[0], (64 - (box[3] - box[1])) / 2 - box[1]), text, font=font, fill=color)
        return img

    def menu_items(self):
        import pystray
        items = []
        for dev in self.ordered():
            lines = dev.lines()
            items.append(pystray.MenuItem(lines[0], None, enabled=False))
            items += [pystray.MenuItem("      " + ln, None, enabled=False) for ln in lines[1:]]
            items.append(pystray.Menu.SEPARATOR)
        if not self.devices:
            items += [pystray.MenuItem("No battery devices connected", None, enabled=False), pystray.Menu.SEPARATOR]
        if self.note:
            items += [pystray.MenuItem(self.note, None, enabled=False), pystray.Menu.SEPARATOR]
        items.append(pystray.MenuItem("Refresh", lambda: threading.Thread(target=self.refresh, daemon=True).start()))
        items.append(pystray.MenuItem("Quit", lambda icon: icon.stop()))
        return items

    def refresh(self):
        self.poll()
        if self.icon:
            self.icon.icon = self.image()
            self.icon.title = " · ".join(f"{d.name} {d.pct}%" for d in self.ordered())[:120] or "BatteryTray"
            self.icon.update_menu()

    def loop(self, icon):
        icon.visible = True
        while True:
            try:
                self.refresh()
            except Exception as e:  # keep the icon alive; show the problem in the menu
                self.note = f"Error: {e}"
            time.sleep(POLL_S)

    def run(self):
        import pystray
        self.icon = pystray.Icon("batterytray", self.image(), "BatteryTray", pystray.Menu(self.menu_items))
        self.icon.run(setup=lambda icon: threading.Thread(target=self.loop, args=(icon,), daemon=True).start())


# ---- self-test -------------------------------------------------------------------------------------------

def self_test():
    assert parse(bytes.fromhex("0E20031314070E405080" + "00" * 22)) == (80, True, False)  # captured 2026-11-27
    assert parse(bytes.fromhex("0E2000000000000064" + "0C" + "00" * 22)) == (100, False, False)
    now = datetime.now(timezone.utc)
    h = [Point(now - timedelta(hours=5), 95, False), Point(now - timedelta(hours=4), 90, False), Point(now, 70, False)]
    assert abs(rates(h)[1] - 5) < 0.01
    h.insert(2, Point(now - timedelta(minutes=10), 100, True))  # charge splits; 10 min is too short to count
    assert abs(rates(h)[1] - 5) < 0.01
    assert rates([Point(now - timedelta(minutes=10), 80, False), Point(now, 79, False)]) == (None, None)
    cyc = [Point(now - timedelta(days=4), 100, False), Point(now - timedelta(days=3), 80, False, 14400),
           Point(now - timedelta(days=2), 60, False, 14400), Point(now - timedelta(days=1), 40, False, 14400),
           Point(now - timedelta(hours=20), 45, True)]
    per_use, per_hour = rates(cyc)
    assert abs(per_use - 5) < 0.01 and abs(per_hour - 60 / 72) < 0.01
    a, b, u = last_full_cycle(cyc)
    assert (a.pct, b.pct, round(u)) == (100, 40, 12)
    noisy = [Point(now - timedelta(hours=3), 85, False), Point(now - timedelta(hours=2), 83, False),
             Point(now - timedelta(hours=1), 85, False), Point(now, 82, False)]
    assert abs(rates(noisy)[1] - 1) < 0.01
    steps = [Point(now - timedelta(days=5), 100, False), Point(now - timedelta(days=3), 80, False), Point(now, 80, False)]
    assert abs(rates(steps)[1] - 20 / 48) < 0.001
    t = datetime(2026, 11, 27, 15, 0, tzinfo=timezone.utc)
    assert line(Point(t, 80, False, 30)) == f"{ticks(t)},80,0,30\n"
    assert datetime.fromtimestamp((ticks(t) - EPOCH_TICKS) / 1e7, timezone.utc) == t
    # kinds, and the system readers on sample output
    assert guess_kind("BT5.0 KB") == "keyboard" and guess_kind("MX Keys") == "keyboard"
    assert guess_kind("Pixel Buds Pro") == "headset" and guess_kind("Open Gear") == "other"
    assert guess_kind("Whatever", "gaming") == "gamepad"
    sample = """  native-path:          /org/bluez/hci0/dev_F4_EE_25_FB_69_1A
  model:                BT5.0 KB
  serial:               F4:EE:25:FB:69:1A
  power supply:         no
  updated:              Fri 27 Nov 2026
  keyboard
    present:             yes
    percentage:          83%
"""
    k = parse_upower("/org/freedesktop/UPower/devices/keyboard_dev_F4_EE_25_FB_69_1A", sample)
    assert (k["name"], k["kind"], k["pct"], k["via"], k["key"]) == ("BT5.0 KB", "keyboard", 83, "Bluetooth", "dev-f4ee25fb691a"), k
    assert parse_upower("/org/freedesktop/UPower/devices/battery_BAT0", "  power supply:         yes\n    percentage:  50%\n") is None
    ioreg = '''+-o AppleDeviceManagementHIDEventService  <class AppleDeviceManagementHIDEventService>
    {
      "Product" = "Magic Keyboard"
      "BatteryPercent" = 64
      "DeviceAddress" = "aa-bb-cc-dd-ee-ff"
    }
'''
    m = parse_ioreg(ioreg)
    assert m == [{"key": "dev-aabbccddeeff", "name": "Magic Keyboard", "kind": "keyboard", "pct": 64, "charging": False, "via": "Bluetooth"}], m
    print("self-test ok")


if __name__ == "__main__":
    if "--test" in sys.argv:
        self_test()
    elif "--once" in sys.argv:
        print("receiver:", query_dongle())
        for s in query_system():
            print(f"{s['name']} ({KIND_NAMES[s['kind']]}): {s['pct']}%{' charging' if s['charging'] else ''} via {s['via']}")
    else:
        App().run()
