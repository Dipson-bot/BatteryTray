#!/usr/bin/env python3
"""BatteryTray for macOS and Linux: battery levels of wireless devices in the menu bar / system tray.

Devices: the mouse on its HS6219 2.4 GHz receiver (USB 32C2:0027, read through hidapi), and every battery-powered
peripheral the system knows: on Linux everything UPower lists (Bluetooth mice, keyboards, headsets, controllers,
and wireless receivers the kernel supports), on macOS every Bluetooth device that reports BatteryPercent.
Each device learns its own battery life from use; same history format and rules as the Windows version.
Receiver protocol (checked on real hardware): vendor collection FF0F:0001 (interface 2), output report 0E 20
(16 bytes) -> input 0E 20 ... (32 bytes): b[8] & 0x7F = battery %, b[8] bit 7 = charging, b[9] bit 7 = awake.

Usage: batterytray.py           tray icon
       batterytray.py --window  the BatteryTray window (devices, estimates, charge counts, history, details)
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
CHARGE_RISE = 10  # a rise this big (or the charging flag) means a charge; smaller rises are reading noise
SETTLE = timedelta(minutes=30)


def step_of(pts):
    """The device's step: the smallest change between two readings (1 for devices that report every percent)."""
    diffs = [abs(b.pct - a.pct) for a, b in zip(pts, pts[1:]) if b.pct != a.pct]
    return min(diffs) if diffs else 1


def rise_for(pts):
    """Devices in 10%/20% steps flip between two levels: a charge must be at least two of their steps."""
    return max(CHARGE_RISE, 2 * step_of(pts))


def settled(pts):
    """The level the device really had at each reading: the median over the time around it. Some keyboards swing 10%
    within seconds and some mice report a wrong level for a moment after connecting; learning from single readings
    would see a charge in every swing. Devices with coarse steps only flip between neighbours and may drain within
    an hour (earbuds), so they get a short window. Sessions (gaps over 30 min) are not mixed."""
    window = timedelta(minutes=5) if step_of(pts) >= 5 else SETTLE
    gaps = [(b.t - a.t).total_seconds() for a, b in zip(pts, pts[1:])]
    weight = [max(1, min(600, g)) for g in gaps] + [20]
    out = []
    for i, p in enumerate(pts):
        a = b = i
        while a > 0 and gaps[a - 1] <= 1800 and p.t - pts[a - 1].t <= window:
            a -= 1
        while b + 1 < len(pts) and gaps[b] <= 1800 and pts[b + 1].t - p.t <= window:
            b += 1
        near = sorted((pts[k].pct, weight[k]) for k in range(a, b + 1))
        half, total = sum(w for _, w in near) / 2, 0
        for pct, w in near:
            total += w
            if total >= half:
                break
        out.append(Point(p.t, pct, p.charging, p.active))
    return out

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


def receiver_specs():
    """Receiver and mouse details from read-only queries: firmware (0x21 receiver, 0x61 mouse), paired mouse ID
    (0x2D), polling rate and DPI step (0x60, 0x62). The mouse answers only while awake."""
    out = []
    try:
        import hid
    except ImportError:
        return out
    devs = hid.enumerate(VID, PID)
    cands = [d for d in devs if d["usage_page"] == 0xFF0F] or [d for d in devs if d["interface_number"] == 2]
    for d in cands:
        h = hid.device()
        try:
            h.open_path(d["path"])
        except (OSError, IOError):
            continue

        def ask(op):
            h.write(bytes([0x0E, op] + [0] * 14))
            end = time.time() + 1.0
            while time.time() < end:
                r = h.read(32, 300)
                if len(r) >= 20 and r[0] == 0x0E and r[1] == op:
                    return r
            return None

        def firmware(b):
            name = bytes(b[22:30]).split(b"\0")[0].decode("ascii", "replace").strip()
            return (name + " " if name.isprintable() and name else "") + f"{b[18]:02X}.{b[19]:02X}"
        try:
            out += [("Receiver", "HS6219 2.4 GHz receiver"), ("Receiver USB ID", "32C2:0027")]
            if d.get("serial_number"):
                out.append(("Receiver serial", d["serial_number"]))
            if (r := ask(0x21)):
                out.append(("Receiver firmware", firmware(r)))
            if (r := ask(0x2D)) and any(r[2:6]):
                out.append(("Paired mouse ID", f"{int.from_bytes(bytes(r[2:6]), 'little'):08X}"))
            if (r := ask(0x61)):
                out.append(("Mouse firmware", firmware(r)))
            if (r := ask(0x60)):
                b = r[4 + (r[2] & 3)]
                out.append(("Polling rate (2.4 GHz)", f"{(125, 250, 500, 1000)[(b >> 4) & 3]} Hz"))
                if (dp := ask(0x62)) and (steps := sum(1 for x in dp[3:11] if x != 0xFF)):
                    out.append(("DPI step", f"{(b & 7) + 1} of {steps}"))
        except (OSError, IOError, ValueError):
            pass
        finally:
            h.close()
        break
    return out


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
    specs = [(label, field(k)) for label, k in (("Vendor", "vendor"), ("Model", "model"), ("Serial / address", "serial"),
                                                ("Battery technology", "technology"), ("Charge cycles (device)", "charge-cycles"),
                                                ("System path", "native-path")) if field(k) and field(k) not in ("unknown", "-1")]
    return {"key": "dev-" + re.sub(r"[^a-z0-9]", "", serial.lower())[-24:], "name": name,
            "kind": guess_kind(name, kind_hint), "pct": int(pct.group(1)), "specs": specs,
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
        specs = []
        for label, k in (("Manufacturer", "Manufacturer"), ("Vendor ID", "VendorID"), ("Product ID", "ProductID"),
                         ("Serial number", "SerialNumber"), ("Version", "VersionNumber"), ("Bluetooth address", "DeviceAddress"),
                         ("Transport", "Transport")):
            m = re.search(rf'"{k}" = "?([^"\n]*)"?', block)
            if m and m.group(1).strip():
                v = m.group(1).strip()
                specs.append((label, f"{int(v):04X}" if k in ("VendorID", "ProductID") and v.isdigit() else v))
        found.append({"key": "dev-" + key, "name": name.group(1), "kind": guess_kind(name.group(1)),
                      "pct": int(pct.group(1)), "charging": False, "via": "Bluetooth", "specs": specs})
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


def from_ticks(n):
    return datetime.fromtimestamp((int(n) - EPOCH_TICKS) / 1e7, timezone.utc)


def line(p):
    return f"{ticks(p.t)},{p.pct},{1 if p.charging else 0},{p.active}\n"


class History:
    def __init__(self, key=None, points=None):
        self.file = history_file(key) if key else None
        self.stats_file = os.path.join(DATA_DIR, f"stats-{key}.txt") if key else None
        self.points = self.load() if points is None else points
        self.pending_active = 0  # seconds of use not yet written with a point
        # lifetime counters (not limited to the 7 days of points): charges seen, % discharged since tracking began
        self.since, self.charges, self.discharged = datetime.now(timezone.utc), 0, 0
        self.low = -1  # lowest level since the last charge: only new lows count as used, so flipping levels count once
        self.counted = None  # readings up to here are in the counters; one is counted once those around it are known
        # counters from before version 3 took noise for charges: start again from the readings still on disk
        if not (self.file and self.load_stats()) and self.points:
            self.since = self.points[0].t
        self.settle()

    def load_stats(self):
        try:
            with open(self.stats_file, encoding="utf-8") as f:
                kv = dict(ln.strip().split("=", 1) for ln in f if "=" in ln)
            if kv.get("v") != "3":
                return False
            since, counted = from_ticks(kv["since"]), from_ticks(kv["counted"]) if int(kv["counted"]) else None
            self.charges, self.discharged, self.low = int(kv["charges"]), int(kv["discharged"]), int(kv["low"])
            self.since, self.counted = since, counted
            return True
        except (OSError, KeyError, ValueError, OverflowError):
            self.charges, self.discharged, self.low = 0, 0, -1
            return False

    def settle(self):
        """Works out the settled levels (what everything is learned from) and counts the readings old enough to be sure of."""
        self.levels = settled(self.points)
        self.count_until(datetime.now(timezone.utc) - SETTLE)

    def count_until(self, end):
        rise = rise_for(self.points)
        for i, p in enumerate(self.levels):
            if self.counted and p.t <= self.counted:
                continue
            if p.t > end:
                break
            if self.low < 0:
                self.low = p.pct
            if not (i and self.levels[i - 1].charging) and (p.charging or p.pct - self.low >= rise):
                self.charges += 1
                self.low = p.pct
            elif p.charging:
                self.low = p.pct
            elif p.pct < self.low:
                self.discharged += self.low - p.pct
                self.low = p.pct
            self.counted = p.t

    def save_stats(self):
        try:
            with open(self.stats_file, "w", encoding="utf-8") as f:
                f.write(f"v=3\nsince={ticks(self.since)}\ncharges={self.charges}\ndischarged={self.discharged}\n"
                        f"counted={ticks(self.counted) if self.counted else 0}\nlow={self.low}\n")
        except OSError:
            pass

    def load(self):
        cut = datetime.now(timezone.utc) - timedelta(days=7)
        pts = []
        try:
            with open(self.file, encoding="utf-8") as f:
                for ln in f:
                    p = ln.strip().split(",")
                    if len(p) not in (3, 4):
                        continue
                    t = from_ticks(p[0])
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
        self.settle()
        if not self.file:
            return
        try:
            os.makedirs(DATA_DIR, exist_ok=True)
            self.save_stats()
            cut = now - timedelta(days=7)
            if len(self.points) == 1 or self.points[0].t < cut:  # rewrite now and then to drop old points
                self.points = [x for x in self.points if x.t >= cut]
                self.levels = [x for x in self.levels if x.t >= cut]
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
    rise, low = rise_for(pts), (pts[0].pct if pts else 0)
    for i in range(1, len(pts) + 1):
        # a charge: the charging flag, or a rise of at least two steps above the lowest level since the last one
        charge = i < len(pts) and (pts[i].charging or pts[i].pct - low >= rise)
        if i < len(pts):
            low = pts[i].pct if charge else min(low, pts[i].pct)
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
        self.specs = []

    def lines(self):
        """Menu text for this device: level, time left, full charge, last full charge."""
        state = "charging" if self.charging else "asleep" if self.asleep else self.via
        kind = "" if self.name.lower() == KIND_NAMES[self.kind].lower() else f" ({KIND_NAMES[self.kind]})"
        out = [f"{self.name}{kind}: {self.pct}% · {state}"]
        per_use, per_hour = rates(self.hist.levels)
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
        c = last_full_cycle(self.hist.levels)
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

    def set(self, key, name, kind, via, pct, charging, since, seen, specs=None):
        d = self.get(key, name, kind)
        d.name, d.kind, d.via, d.pct, d.charging, d.asleep = name, kind, via, pct, charging, False
        if specs is not None:
            d.specs = specs
        if self.record:
            d.hist.pending_active += since  # shortcut: awake (receiver) or connected (system) counts as in use
            d.hist.record(pct, charging)
        seen.add(key)

    record = True  # the window polls with record = False: only the tray writes history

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
            self.set("mouse", "Mouse", "mouse", "Bluetooth", bt_mouse["pct"], bt_mouse["charging"], since, seen, bt_mouse.get("specs"))
        elif isinstance(dongle, tuple) and ("mouse" in self.devices or dongle[0] > 0):
            m = self.get("mouse", "Mouse", "mouse")  # receiver plugged in, mouse asleep: keep the last level
            if m.pct == 0:
                m.pct, m.via = dongle[0], "2.4 GHz"
            m.asleep = True
            seen.add("mouse")
        for s in system:
            if s is not bt_mouse:
                self.set(s["key"], s["name"], s["kind"], s["via"], s["pct"], s["charging"], since, seen, s.get("specs"))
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
        items.insert(0, pystray.MenuItem("Open BatteryTray", lambda: open_window(), default=True))
        items.insert(1, pystray.Menu.SEPARATOR)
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


# ---- the BatteryTray window ------------------------------------------------------------------------------

def open_window():
    """The window runs as its own process: tray icon and window each need the main thread on macOS."""
    subprocess.Popen([sys.executable, os.path.abspath(__file__), "--window"])


def system_light():
    if sys.platform == "darwin":
        return "Dark" not in run("defaults", "read", "-g", "AppleInterfaceStyle")
    scheme = run("gsettings", "get", "org.gnome.desktop.interface", "color-scheme")
    return "dark" not in scheme if scheme else True


class Window:
    W, H = 1000, 780

    def __init__(self):
        import tkinter as tk
        import tkinter.font as tkfont
        self.tk, self.tkfont = tk, tkfont
        self.root = tk.Tk()
        self.root.title("BatteryTray")
        self.root.geometry(f"{self.W}x{min(self.H, self.root.winfo_screenheight() - 80)}")
        self.root.minsize(860, 520)
        self.light = system_light()
        fams = set(tkfont.families(self.root))
        self.family = next((f for f in ("Segoe UI", "SF Pro Text", "Helvetica Neue", "Ubuntu", "Cantarell", "Noto Sans", "DejaVu Sans") if f in fams), "TkDefaultFont")
        self.c = tk.Canvas(self.root, highlightthickness=0)
        self.c.pack(fill="both", expand=True)
        self.app = App()
        self.app.record = False
        self.selected, self.range, self.scroll, self.content_h = None, 24, 0, 0
        self.receiver = []  # the 2.4 GHz receiver's details, shown with the mouse
        self.clicks = []
        self.c.bind("<Configure>", lambda e: self.draw())
        self.c.bind("<Button-1>", self.click)
        self.c.bind("<MouseWheel>", lambda e: self.wheel(-e.delta if sys.platform == "darwin" else -e.delta / 2))
        self.c.bind("<Button-4>", lambda e: self.wheel(-60))
        self.c.bind("<Button-5>", lambda e: self.wheel(60))
        self.busy = False
        self.refresh()

    def refresh(self):
        if not self.busy:
            self.busy = True
            threading.Thread(target=self.poll, daemon=True).start()
        self.root.after(20_000, self.refresh)

    def poll(self):
        try:
            self.app.poll()
            if "mouse" in self.app.devices:
                self.receiver = receiver_specs()
            for d in self.app.devices.values():
                d.hist = History(d.key)  # the tray writes history; read its latest
        finally:
            self.busy = False
            self.root.after(0, self.draw)

    def wheel(self, dy):
        self.scroll = max(0, min(self.scroll + dy, max(0, self.content_h - self.c.winfo_height())))
        self.draw()

    def click(self, e):
        for (x0, y0, x1, y1, side), act in self.clicks:
            yy = e.y if side else e.y + self.scroll
            if x0 <= e.x <= x1 and y0 <= yy <= y1:
                act()
                self.draw()
                return

    # drawing helpers
    def font(self, size, bold=False):
        return (self.family, size, "bold") if bold else (self.family, size)

    def fit(self, text, font, room):
        """The text, cut with an ellipsis when it is wider than the room for it (fonts differ between systems)."""
        width = self.tkfont.Font(root=self.root, font=font).measure
        if width(text) <= room:
            return text
        while text and width(text + "…") > room:
            text = text[:-1]
        return text.rstrip() + "…"

    def rrect(self, x0, y0, x1, y1, r, fill):
        r = min(r, (x1 - x0) / 2, (y1 - y0) / 2)
        pts = [x0 + r, y0, x1 - r, y0, x1, y0, x1, y0 + r, x1, y1 - r, x1, y1, x1 - r, y1, x0 + r, y1, x0, y1, x0, y1 - r, x0, y0 + r, x0, y0]
        return self.c.create_polygon(pts, smooth=True, fill=fill, outline="")

    def icon(self, kind, x, y, size, color):
        """Small line drawings of each kind of device (no emoji: they crash Tk on some Linux systems)."""
        c, s, w = self.c, size, max(2, size // 14)
        if kind == "mouse":
            self.rrect(x + s * .3, y + s * .15, x + s * .7, y + s * .85, s * .2, color)
            self.rrect(x + s * .35, y + s * .2, x + s * .65, y + s * .8, s * .16, self.tile_bg)
            c.create_line(x + s * .5, y + s * .22, x + s * .5, y + s * .4, fill=color, width=w)
        elif kind == "keyboard":
            self.rrect(x + s * .12, y + s * .28, x + s * .88, y + s * .72, s * .08, color)
            self.rrect(x + s * .16, y + s * .32, x + s * .84, y + s * .68, s * .06, self.tile_bg)
            for row, yy in enumerate((.42, .52)):
                for i in range(5):
                    xx = x + s * (.25 + i * .125)
                    c.create_rectangle(xx - w, y + s * yy - w, xx + w, y + s * yy + w, fill=color, outline="")
            c.create_line(x + s * .32, y + s * .61, x + s * .68, y + s * .61, fill=color, width=w)
        elif kind == "headset":
            c.create_arc(x + s * .2, y + s * .18, x + s * .8, y + s * .8, start=0, extent=180, style="arc", outline=color, width=w)
            self.rrect(x + s * .16, y + s * .48, x + s * .32, y + s * .78, s * .05, color)
            self.rrect(x + s * .68, y + s * .48, x + s * .84, y + s * .78, s * .05, color)
        elif kind == "gamepad":
            self.rrect(x + s * .12, y + s * .32, x + s * .88, y + s * .7, s * .16, color)
            c.create_line(x + s * .28, y + s * .51, x + s * .42, y + s * .51, fill=self.tile_bg, width=w)
            c.create_line(x + s * .35, y + s * .44, x + s * .35, y + s * .58, fill=self.tile_bg, width=w)
            c.create_oval(x + s * .6, y + s * .44, x + s * .68, y + s * .52, fill=self.tile_bg, outline="")
        else:
            c.create_text(x + s / 2, y + s / 2, text=KIND_NAMES[kind][0], fill=color, font=self.font(int(s * .4), True))

    def draw(self):
        c = self.c
        c.delete("all")
        self.clicks = []
        light = self.light
        bg, side, tile = ("#f3f3f3", "#ebebeb", "#ffffff") if light else ("#181818", "#202020", "#282828")
        fg, dim, faint = ("#1a1a1a", "#606060", "#dadada") if light else ("#ffffff", "#a0a0a0", "#3e3e3e")
        self.tile_bg = tile
        W, H = c.winfo_width(), c.winfo_height()
        c.configure(bg=bg)
        devs = self.app.ordered()
        dev = next((d for d in devs if d.key == self.selected), devs[0] if devs else None)
        self.selected = dev.key if dev else None

        def accent(d):
            return ("#005fb8" if light else "#60cdff") if d.charging else ("#c42b1c" if light else "#ff6361") if d.pct <= LOW \
                else ("#107c10" if light else "#6ccb5f")

        def tint(col):  # accent at ~22% over the tile, as a solid colour (Tk has no alpha)
            a, b = int(col[1:], 16), int(tile[1:], 16)
            mix = lambda sh: int(((a >> sh) & 255) * .22 + ((b >> sh) & 255) * .78)
            return f"#{mix(16):02x}{mix(8):02x}{mix(0):02x}"

        def state(d):
            return "Charging" if d.charging else "Asleep" if d.asleep else "In use"

        # ---- right side (scrolls) ----
        sw = 280
        x0, x1 = sw + 32, W - 32
        cw = x1 - x0
        oy = -self.scroll
        y = 28 + oy
        if dev:
            acc = accent(dev)
            self.rrect(x0, y, x0 + 60, y + 60, 14, tint(acc))
            self.icon(dev.kind, x0 + 8, y + 8, 44, acc)
            c.create_text(x1, y + 2, text=f"{dev.pct}%", anchor="ne", fill=fg, font=self.font(36, True))
            c.create_text(x0 + 76, y + 4, text=self.fit(dev.name, self.font(20, True), cw - 200), anchor="nw", fill=fg, font=self.font(20, True))
            kind = "" if dev.name.lower() == KIND_NAMES[dev.kind].lower() else KIND_NAMES[dev.kind] + " · "
            c.create_text(x0 + 77, y + 38, text=f"{kind}{dev.via} · {state(dev)}", anchor="nw", fill=dim, font=self.font(11))
            y += 80
            seg = (cw - 19 * 5) / 20
            for i in range(20):
                sx = x0 + i * (seg + 5)
                self.rrect(sx, y, sx + seg, y + 10, 4, faint)
                part = max(0, min(1, (dev.pct - i * 5) / 5))
                if part > 0:
                    self.rrect(sx, y, sx + max(6, seg * part), y + 10, 4, acc)
            y += 30
            per_use, per_hour = rates(dev.hist.levels)
            h = dev.hist
            tiles = [
                ("TIME LEFT", "Charging" if dev.charging else f"{fmt_use(dev.pct / per_use)} of use" if per_use and per_hour
                 else fmt_hours(dev.pct / per_hour) if per_hour else "Learning…",
                 "" if dev.charging else f"≈ {fmt_hours(dev.pct / per_hour)} from now" if per_use and per_hour
                 else "at your usual pace" if per_hour else "after a 30 min drop"),
                ("FULL CHARGE", f"{fmt_use(100 / per_use)} of use" if per_use else fmt_hours(100 / per_hour) if per_hour else "Learning…",
                 f"≈ {fmt_hours(100 / per_hour)} per charge" if per_use and per_hour else "improves every cycle"),
                ("CHARGES", str(h.charges), f"since {h.since.astimezone():%d %b %Y}"),
                ("FULL CYCLES", f"{h.discharged / 100:.1f}", f"{h.discharged}% used in total"),
            ]
            tw = (cw - 36) / 4
            for i, (label, v, sub) in enumerate(tiles):
                tx = x0 + i * (tw + 12)
                self.rrect(tx, y, tx + tw, y + 88, 10, tile)
                c.create_text(tx + 14, y + 12, text=label, anchor="nw", fill=dim, font=self.font(9, True))
                c.create_text(tx + 14, y + 30, text=self.fit(v, self.font(16, True), tw - 24), anchor="nw", fill=fg, font=self.font(16, True))
                c.create_text(tx + 14, y + 62, text=self.fit(sub, self.font(10), tw - 24), anchor="nw", fill=dim, font=self.font(10))
            y += 108
            c.create_text(x0, y, text="Battery history", anchor="nw", fill=fg, font=self.font(12, True))
            bx = x1
            for hours, label in ((168, "7 days"), (72, "3 days"), (24, "24 h")):
                bw = 64
                bx -= bw
                on = self.range == hours
                self.rrect(bx, y - 3, bx + bw, y + 21, 12, acc if on else tile)
                c.create_text(bx + bw / 2, y + 9, text=label, fill=(bg if on else fg), font=self.font(10))
                self.clicks.append(((bx, y - 3 - oy, bx + bw, y + 21 - oy, False), lambda hh=hours: setattr(self, "range", hh)))
                bx -= 6
            y += 32
            ch = 150
            self.rrect(x0, y, x1, y + ch + 28, 10, tile)
            top, bot, left, right = y + 14, y + ch - 4, x0 + 44, x1 - 14
            now_x = left + (right - left) * .8
            for lv in (0, 50, 100):
                ly = bot - (bot - top) * lv / 100
                c.create_line(left, ly, right, ly, fill=faint, dash=(2, 3))
                c.create_text(left - 8, ly, text=f"{lv}%", anchor="e", fill=dim, font=self.font(9))
            c.create_line(now_x, top, now_x, bot, fill=faint)
            now = datetime.now(timezone.utc)

            def pt(t, p):
                return (now_x + (t - now).total_seconds() / 3600 / self.range * (now_x - left), bot - (bot - top) * max(0, min(100, p)) / 100)
            pts = [q for q in h.levels if q.t >= now - timedelta(hours=self.range)]
            runs = []
            for i, q in enumerate(pts):
                if i == 0 or q.t - pts[i - 1].t > timedelta(minutes=30):
                    runs.append([])
                runs[-1].append(pt(q.t, q.pct))
            if runs and now - pts[-1].t <= timedelta(minutes=30):
                runs[-1].append(pt(now, dev.pct))
            for r in runs:
                if len(r) > 1:
                    c.create_polygon(*[v for p_ in r for v in p_], r[-1][0], bot, r[0][0], bot, fill=tint(acc), outline="")
                    c.create_line(*[v for p_ in r for v in p_], fill=acc, width=2)
            nx, ny = pt(now, dev.pct)
            if not dev.charging and per_hour:
                t = min(self.range / 4, dev.pct / per_hour)
                ex, ey = pt(now + timedelta(hours=t), dev.pct - per_hour * t)
                c.create_line(nx, ny, min(ex, right), ey, fill=acc, width=2, dash=(6, 4))
            c.create_oval(nx - 5, ny - 5, nx + 5, ny + 5, fill=acc, outline="")
            c.create_text(left, bot + 8, text="24 h ago" if self.range == 24 else f"{self.range // 24} days ago", anchor="nw", fill=dim, font=self.font(9))
            c.create_text(now_x, bot + 8, text="now", anchor="n", fill=dim, font=self.font(9))
            c.create_text(right, bot + 8, text="forecast", anchor="ne", fill=dim, font=self.font(9))
            y += ch + 48
            cyc = last_full_cycle(h.levels)
            life = [("Drain per hour of use", f"{per_use:.1f}%" if per_use else "learning"),
                    ("Drain per day", f"{per_hour * 24:.1f}%" if per_hour else "learning"),
                    ("Last full charge", f"{cyc[0].pct}% → {cyc[1].pct}% in {fmt_hours((cyc[1].t - cyc[0].t).total_seconds() / 3600)}" if cyc else "not measured yet"),
                    ("Use in last full charge", fmt_use(cyc[2]) if cyc and cyc[2] > 0 else "–"),
                    ("Tracking since", f"{h.since.astimezone():%d %b %Y, %H:%M}"),
                    ("Readings (7 days)", str(len(h.points)))]
            specs = (self.receiver if dev.key == "mouse" else []) + dev.specs
            details = [("Type", KIND_NAMES[dev.kind]), ("Connection", dev.via)] + (specs or [("Details", "reading…")])
            col = (cw - 24) / 2
            ends = []
            for cx, head, rows in ((x0, "Battery life", life), (x0 + col + 24, "Device details", details)):
                cy = y
                c.create_text(cx, cy, text=head, anchor="nw", fill=fg, font=self.font(12, True))
                cy += 28
                for k, v in rows:
                    c.create_text(cx, cy, text=self.fit(k, self.font(10), col * .5), anchor="nw", fill=dim, font=self.font(10))
                    c.create_text(cx + col * .5 + 8, cy, text=self.fit(v, self.font(10), col * .5 - 8), anchor="nw", fill=fg, font=self.font(10))
                    cy += 23
                    c.create_line(cx, cy - 4, cx + col, cy - 4, fill=faint)
                ends.append(cy)
            self.content_h = max(ends) - oy + 24

        # ---- sidebar (drawn last, so it covers the scrolled side) ----
        c.create_rectangle(0, 0, sw, H, fill=side, outline="")
        c.create_text(24, 24, text="BatteryTray", anchor="nw", fill=fg, font=self.font(18, True))
        c.create_text(24, 76, text="DEVICES", anchor="nw", fill=dim, font=self.font(9, True))
        y = 98
        for d in devs:
            acc = accent(d)
            if d is dev:
                self.rrect(12, y, sw - 12, y + 62, 8, tile)
                c.create_rectangle(12, y + 16, 15, y + 46, fill=acc, outline="")
            self.rrect(26, y + 13, 62, y + 49, 9, tint(acc))
            self.icon(d.kind, 29, y + 16, 30, acc)
            c.create_text(sw - 26, y + 21, text=f"{d.pct}%", anchor="ne", fill=dim if d.asleep else fg, font=self.font(12, True))
            c.create_text(74, y + 12, text=self.fit(d.name, self.font(11, True), sw - 160), anchor="nw", fill=fg, font=self.font(11, True))
            c.create_text(74, y + 33, text=self.fit(f"{d.via} · {state(d)}", self.font(10), sw - 152), anchor="nw", fill=dim, font=self.font(10))
            self.clicks.append(((12, y, sw - 12, y + 62, True), lambda k=d.key: setattr(self, "selected", k)))
            y += 68
        if not devs:
            c.create_text(24, y, text="Looking for devices…" if self.busy else "No battery devices connected", anchor="nw", fill=dim, font=self.font(11))
        if self.app.note:
            c.create_text(24, H - 60, text=self.app.note, anchor="nw", fill=dim, font=self.font(9), width=sw - 40)

    def run(self):
        self.root.mainloop()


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
    def counts(levels, charging=()):
        h = History(points=[Point(now - timedelta(hours=len(levels) - i), v, i in charging) for i, v in enumerate(levels)])
        h.count_until(now)
        return h.charges, h.discharged
    assert counts([90, 80, 100, 95], charging=(2,)) == (1, 15), counts([90, 80, 100, 95], charging=(2,))
    assert counts([60, 50, 60, 50, 60, 50]) == (0, 10), counts([60, 50, 60, 50, 60, 50])  # 10% steps flipping
    assert len(stretches([Point(now - timedelta(minutes=60 - i * 10), 60 if i % 2 == 0 else 50, False) for i in range(6)])) == 1
    assert counts([60, 50, 40, 100]) == (1, 20) and counts([80, 79, 95]) == (1, 1)
    noisy = [Point(now - timedelta(hours=3), 85, False), Point(now - timedelta(hours=2), 83, False),
             Point(now - timedelta(hours=1), 85, False), Point(now, 82, False)]
    assert abs(rates(noisy)[1] - 1) < 0.01
    steps = [Point(now - timedelta(days=5), 100, False), Point(now - timedelta(days=3), 80, False), Point(now, 80, False)]
    assert abs(rates(steps)[1] - 20 / 48) < 0.001
    # a keyboard draining 60 -> 53 over 10 h whose readings jump up to 12% for a poll or two is not being charged
    swing = [0, 0, 0, 5, 0, -7, 0, 0, 3, 12, 0, -3]
    h = History(points=[Point(now - timedelta(minutes=600 - m), 60 - m * 7 // 600 + swing[m % 12], False) for m in range(600)])
    h.count_until(now)
    assert h.charges == 0 and 5 <= h.discharged <= 10, (h.charges, h.discharged)
    t = datetime(2026, 11, 27, 15, 0, tzinfo=timezone.utc)
    assert line(Point(t, 80, False, 30)) == f"{ticks(t)},80,0,30\n"
    assert datetime.fromtimestamp((ticks(t) - EPOCH_TICKS) / 1e7, timezone.utc) == t
    # kinds, and the system readers on sample output
    assert guess_kind("BT5.0 KB") == "keyboard" and guess_kind("MX Keys") == "keyboard"
    assert guess_kind("Pixel Buds Pro") == "headset" and guess_kind("Open Gear") == "other"
    assert guess_kind("Whatever", "gaming") == "gamepad"
    sample = """  native-path:          /org/bluez/hci0/dev_A1_B2_C3_D4_E5_F6
  model:                BT5.0 KB
  serial:               A1:B2:C3:D4:E5:F6
  power supply:         no
  updated:              Fri 27 Nov 2026
  keyboard
    present:             yes
    percentage:          83%
"""
    k = parse_upower("/org/freedesktop/UPower/devices/keyboard_dev_A1_B2_C3_D4_E5_F6", sample)
    assert (k["name"], k["kind"], k["pct"], k["via"], k["key"]) == ("BT5.0 KB", "keyboard", 83, "Bluetooth", "dev-a1b2c3d4e5f6"), k
    assert ("Serial / address", "A1:B2:C3:D4:E5:F6") in k["specs"], k["specs"]
    assert parse_upower("/org/freedesktop/UPower/devices/battery_BAT0", "  power supply:         yes\n    percentage:  50%\n") is None
    ioreg = '''+-o AppleDeviceManagementHIDEventService  <class AppleDeviceManagementHIDEventService>
    {
      "Product" = "Magic Keyboard"
      "BatteryPercent" = 64
      "DeviceAddress" = "aa-bb-cc-dd-ee-ff"
    }
'''
    m = parse_ioreg(ioreg)
    assert [(x["key"], x["name"], x["kind"], x["pct"]) for x in m] == [("dev-aabbccddeeff", "Magic Keyboard", "keyboard", 64)], m
    assert ("Bluetooth address", "aa-bb-cc-dd-ee-ff") in m[0]["specs"], m[0]["specs"]
    print("self-test ok")


if __name__ == "__main__":
    if "--test" in sys.argv:
        self_test()
    elif "--window" in sys.argv:
        Window().run()
    elif "--once" in sys.argv:
        print("receiver:", query_dongle())
        for s in query_system():
            print(f"{s['name']} ({KIND_NAMES[s['kind']]}): {s['pct']}%{' charging' if s['charging'] else ''} via {s['via']}")
    else:
        App().run()
