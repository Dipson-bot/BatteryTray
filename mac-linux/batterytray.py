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
import hashlib
import json
import os
import re
import subprocess
import sys
import threading
import time
import urllib.request
from datetime import datetime, timedelta, timezone

VERSION = "dev"  # put in when a release is made, from windows-rust/Cargo.toml; "dev" never updates itself
VID, PID = 0x32C2, 0x0027
BT_MOUSE = os.environ.get("BATTERYTRAY_BT_NAME", "BT Mouse")  # Bluetooth name of the receiver's mouse
POLL_S = 20
LOW = 15
CHARGE_RISE = 10  # a rise this big (or the charging flag) means a charge; smaller rises are reading noise
SETTLE = timedelta(minutes=30)
JUMP = 10  # a reading this far from the last one waits for a second one that agrees
KEEP = timedelta(days=90)  # long enough to see a few whole charges of a device that lasts weeks


def step_of(pts):
    """The device's step: the smallest change between two readings (1 for devices that report every percent)."""
    diffs = [abs(b.pct - a.pct) for a, b in zip(pts, pts[1:]) if b.pct != a.pct]
    return min(diffs) if diffs else 1


def rise_for(pts, levels):
    """What counts as a charge for this device: at least two of its steps, and more for one whose readings swing a lot."""
    step = step_of(pts)
    swing = sorted(abs(p.pct - q.pct) for p, q in zip(pts, levels))
    noise = min(25, 2 * swing[len(swing) * 95 // 100]) if swing and step < 5 else 0
    return max(CHARGE_RISE, 2 * step, noise)


def median_near(pts, i, window):
    """The median level around reading i, weighted by how long each reading stood."""
    gap = lambda k: (pts[k + 1].t - pts[k].t).total_seconds()
    joined = lambda k: gap(k) <= 1800 and pts[k].charging == pts[k + 1].charging
    a = b = i
    while a > 0 and joined(a - 1) and pts[i].t - pts[a - 1].t <= window:
        a -= 1
    while b + 1 < len(pts) and joined(b) and pts[b + 1].t - pts[i].t <= window:
        b += 1
    near = sorted((pts[k].pct, max(1, min(600, gap(k))) if k + 1 < len(pts) else 20) for k in range(a, b + 1))
    half, total = sum(w for _, w in near) / 2, 0
    for pct, w in near:
        total += w
        if total >= half:
            return pct


def window_for(pts):
    return timedelta(minutes=5) if step_of(pts) >= 5 else SETTLE


def settled(pts):
    """The level the device really had at each reading: the median over the time around it. Some keyboards swing 10%
    within seconds; learning from single readings would see a charge in every swing. Devices with coarse steps only
    flip between neighbours and may drain within an hour (earbuds), so they get a short window. Sessions (gaps over
    30 min) are not mixed."""
    window = window_for(pts)
    return [Point(p.t, median_near(pts, i, window), p.charging, p.active) for i, p in enumerate(pts)]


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
                     ("gamepad", ("gaming", "joystick", "gamepad", "game controller")), ("speaker", ("speaker",)), ("phone", ("phone",)), ("pen", ("tablet", "pen"))):
        if any(w in hint for w in words):
            return k
    n = f" {name.lower()} "
    has = lambda *w: any(x in n for x in w)
    if has("keyboard", " kb ", " keys", "keychron"):
        return "keyboard"
    if has("mouse", " mice"):
        return "mouse"
    if has("controller", "gamepad", "xbox", "dualsense", "dualshock", "joy-con", "8bitdo", "wireless controller"):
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


def parse_profiler(out):
    """macOS: connected Bluetooth devices with a battery that ioreg leaves out (headphones, some speakers)."""
    try:
        controllers = json.loads(out)["SPBluetoothDataType"]
        devices = [item for c in controllers for entry in c.get("device_connected", []) for item in entry.items()]
    except (ValueError, KeyError, TypeError, AttributeError):
        return []
    found = []
    for name, info in devices:
        level = lambda part: re.match(r"\d+", str(info.get("device_batteryLevel" + part, "")))
        # two earbuds: the lower one is the one to charge; the case does not count
        parts = [int(m[0]) for m in map(level, ("Main", "Left", "Right")) if m]
        if not parts:
            continue
        addr = info.get("device_address", "")
        specs = [(label, info[k]) for label, k in (("Type", "device_minorType"), ("Bluetooth address", "device_address"),
                 ("Vendor ID", "device_vendorID"), ("Product ID", "device_productID"), ("Firmware version", "device_firmwareVersion"),
                 ("Left", "device_batteryLevelLeft"), ("Right", "device_batteryLevelRight"), ("Case", "device_batteryLevelCase")) if info.get(k)]
        found.append({"key": "dev-" + re.sub(r"[^a-z0-9]", "", (addr or name).lower())[-24:], "name": name,
                      "kind": guess_kind(name, info.get("device_minorType", "")), "pct": min(parts), "charging": False,
                      "via": "Bluetooth", "specs": specs})
    return found


def query_system():
    """Battery-powered peripherals the operating system knows about."""
    if sys.platform == "darwin":
        found = parse_ioreg(run("ioreg", "-r", "-l", "-k", "BatteryPercent"))
        have = {d["key"] for d in found}
        return found + [d for d in parse_profiler(run("system_profiler", "SPBluetoothDataType", "-json")) if d["key"] not in have]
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
        self.points = self.load() if points is None else points
        self.doubt = False  # the last reading was far off and waits for a second one
        self.pending_active = 0  # seconds of use not yet written with a point
        self.since = self.points[0].t if self.points else datetime.now(timezone.utc)  # the first reading still kept
        self.settle()

    def settle(self):
        """Works out the settled levels: what everything is learned from."""
        self.levels = settled(self.points)
        self.rise = rise_for(self.points, self.levels)

    def load(self):
        cut = datetime.now(timezone.utc) - KEEP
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
        # some mice report a wrong level right after connecting: a jump counts once the next reading agrees
        far = bool(last) and not charging and not last.charging and abs(last.pct - pct) >= JUMP
        self.doubt = far and not self.doubt
        if self.doubt:
            return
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
            cut = now - KEEP
            if len(self.points) == 1 or self.points[0].t < cut - timedelta(days=7):  # rewrite now and then to drop old points
                self.points = [x for x in self.points if x.t >= cut]
                self.levels = [x for x in self.levels if x.t >= cut]
                with open(self.file, "w", encoding="utf-8") as f:
                    f.writelines(line(x) for x in self.points)
            else:
                with open(self.file, "a", encoding="utf-8") as f:
                    f.write(line(p))
        except OSError:
            pass  # history is a nice-to-have; never stop the icon over it

    def level(self):
        """The level to show: the latest reading without the swings, None before the first one."""
        if not self.points:
            return None
        last, now = self.points[-1], datetime.now(timezone.utc)
        pts = [p for p in self.points[-200:] if p.t >= last.t - timedelta(hours=1)]
        if now - last.t <= SETTLE:  # the last reading has stood since it was made
            pts.append(Point(now, last.pct, last.charging))
        return median_near(pts, len(pts) - 1, window_for(self.points))

    def learned(self):
        return learn(self.levels, self.rise)

    def last_full_cycle(self):
        return last_full_cycle(self.levels, self.rise)


def stretches(pts, rise):
    """Splits the levels at every charge (the charging flag, or a rise above the lowest level since the last one) into
    discharges: (first position, last position, ended by a charge)."""
    if not pts:
        return []
    out, start, low = [], 0, pts[0].pct
    for i in range(1, len(pts)):
        if pts[i].charging or pts[i].pct - low >= rise:
            out.append((start, i - 1, True))
            start, low = i, pts[i].pct
        else:
            low = min(low, pts[i].pct)
    return out + [(start, len(pts) - 1, False)]


class Learned:
    """How long this device's battery lasts, learned per percent: batteries and their gauges are not even (a mouse may
    show 80% for 13 hours and drop from 30% to 5% in two)."""

    def __init__(self, cost, sure, pace, step, at_level):
        self.cost = cost  # hours of use from each percent to the one below
        self.sure = sure  # at least half of the battery was measured; before that the estimate is rough
        self.pace = pace  # clock hours per hour of use; None until a day has been tracked
        self.step, self.at_level = step, at_level  # at_level = hours of use since the current level was reached

    def full(self):
        return sum(self.cost[1:])

    def left(self, pct):
        """Hours of use left. Time already spent on this level counts, up to where the next level is due."""
        due = self.cost[max(0, pct - self.step) + 1:pct + 1]
        return sum(self.cost[1:pct + 1]) - min(self.at_level, sum(due))


def learn(levels, rise):
    """None until the battery has dropped and half an hour of use was measured."""
    # readings from before use was tracked have no use time: clock time stands in for it
    used = sum(p.active for p in levels[1:]) / 3600
    tracked = used >= 0.25
    time_, times, total, drop, at_level = [0.0] * 101, [0.0] * 101, 0.0, 0.0, 0.0
    for start, end, _ in stretches(levels, rise):
        # the level never rises while discharging: readings that do are averaged with the ones before them
        blocks, t = [], 0.0  # [level, weight, when it was reached]
        for i in range(start, end + 1):
            h = 0 if i == start else levels[i].active / 3600 if tracked else (levels[i].t - levels[i - 1].t).total_seconds() / 3600
            t += h  # use between two readings belongs to the later one
            blocks.append([levels[i].pct, max(h, 1e-6), t])
            while len(blocks) > 1 and blocks[-2][0] <= blocks[-1][0] + 0.5:
                level, weight, _ = blocks.pop()
                a = blocks[-1]
                a[0] = (a[0] * a[1] + level * weight) / (a[1] + weight)
                a[1] += weight
        for a, b in zip(blocks, blocks[1:]):  # from reaching one level to reaching the next
            h, d = b[2] - a[2], a[0] - b[0]
            total, drop = total + h, drop + d
            for p in range(1, 101):
                part = max(0.0, min(p, a[0]) - max(p - 1, b[0]))
                time_[p] += part * h / d
                times[p] += part
        at_level = t - blocks[-1][2]
    if drop <= 0 or total < 0.5:
        return None
    mean = total / drop
    drops = sorted(a.pct - b.pct for a, b in zip(levels, levels[1:]) if a.pct > b.pct)
    span = (levels[-1].t - levels[0].t).total_seconds() / 3600
    return Learned([(time_[p] + 0.1 * mean) / (times[p] + 0.1) for p in range(101)],  # a little of the average evens out single measurements
                   sum(x > 0 for x in times) >= 50, (max(1.0, span / used) if span >= 24 else None) if tracked else 1.0,
                   drops[len(drops) // 2] if drops else 1, at_level)


def last_full_cycle(levels, rise):
    """The most recent charge that started near full and was used until the next one: (first, last, hours of use)."""
    for a, b, charged in reversed(stretches(levels, rise)):
        if charged and levels[a].pct >= 95 and levels[a].pct - levels[b].pct >= 20:
            return levels[a], levels[b], sum(p.active for p in levels[a + 1:b + 1]) / 3600
    return None


def short(v):
    """One decimal below 10, none when it is zero."""
    return f"{v:.0f}" if v >= 9.95 else f"{v:.1f}".removesuffix(".0")


def fmt_hours(h):
    return f"{short(h / 24)} days" if h >= 48 else fmt_use(h)


def fmt_use(h):
    return f"{short(h)} h" if h >= 1 else f"{h * 60:.0f} min"  # hours of use stay hours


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
        left, full = self.estimates()
        if not self.charging and not self.asleep:
            out.append("Time left: " + left[0] + f" ({left[1]})")
        if self.hist.learned():
            out.append("Full charge: " + full[0] + f" ({full[1]})")
        c = self.hist.last_full_cycle()
        out.append("Last full charge: not measured yet (charge to 100%)" if c is None else
                   f"Last full charge: {c[0].pct}% → {c[1].pct}% in {fmt_hours((c[1].t - c[0].t).total_seconds() / 3600)}"
                   + (f", {fmt_use(c[2])} of use" if c[2] > 0 else ""))
        return out

    def estimates(self):
        """Time left and full charge, each as a value and a line under it (same words as the Windows version)."""
        k = self.hist.learned()
        if not k:
            left, full = ("Learning…", "after a 30 min drop"), ("Learning…", "improves every cycle")
        else:
            h = k.left(self.pct)
            left = f"{fmt_use(h)} of use", ("if used non-stop" if not k.pace else f"≈ {fmt_hours(h * k.pace)} from now" if k.sure
                                               else f"roughly {fmt_hours(h * k.pace)}")
            full = f"{fmt_use(k.full())} of use", f"≈ {fmt_hours(k.full() * k.pace)} per charge" if k.pace and k.sure else "rough, still learning"
        return ("Charging", "") if self.charging else left, full


# ---- updates ---------------------------------------------------------------------------------------------
# From this repository's GitHub releases: a newer batterytray.py is downloaded over https, its size and SHA-256 are
# checked, it is tried out and swapped in. The old one closes only after the new one has shown that it works.

API = "https://api.github.com/repos/Dipson-bot/BatteryTray/releases/latest"
DOWNLOADS = "https://github.com/Dipson-bot/BatteryTray/releases/download/"
UPDATE_FIRST, UPDATE_EVERY, UPDATE_RETRY = 20, 2 * 3600, 600  # seconds; GitHub allows 60 requests an hour per internet connection
UPDATE_TRIES = 3  # for one version, then only by hand
ME = os.path.abspath(__file__)


def version_of(s):
    """"v1.10.0" as numbers; anything else, such as "1.2.3-beta" or "dev", is None."""
    m = re.fullmatch(r"v?([0-9]+)\.([0-9]+)\.([0-9]+)", s)
    return tuple(map(int, m.groups())) if m else None


def read_release(r, mine):
    """What GitHub's answer means: None (nothing newer), or (version, url, size, sha256) with url None if there is no file that can be checked."""
    tag = r["tag_name"]
    new = version_of(tag)
    if r["draft"] or r["prerelease"] or not new or new <= version_of(mine):
        return None
    a = next((a for a in r["assets"] if a["name"] == "batterytray.py"), {})
    url, size, digest = a.get("browser_download_url"), a.get("size") or 0, a.get("digest") or ""
    good = url == f"{DOWNLOADS}{tag}/batterytray.py" and 0 < size < 10 << 20 and re.fullmatch("sha256:[0-9a-f]{64}", digest)
    return tag.lstrip("v"), url if good else None, size, digest[7:]


def is_genuine(data, size, sha256):
    return len(data) == size and hashlib.sha256(data).hexdigest() == sha256


class SafeRedirects(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if not newurl.startswith("https://"):
            raise OSError("redirect away from https")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def fetch(url, most):
    import ssl
    ctx = ssl.create_default_context()
    if os.path.exists("/etc/ssl/cert.pem"):  # python.org's Python for macOS comes without certificates
        ctx.load_verify_locations("/etc/ssl/cert.pem")
    opener = urllib.request.build_opener(SafeRedirects, urllib.request.HTTPSHandler(context=ctx))
    with opener.open(urllib.request.Request(url, headers={"User-Agent": "BatteryTray"}), timeout=30) as r:
        return r.read(most + 1)


def swap(file, new, start):
    """Puts new in the place of file and starts it; when that fails, everything is as before."""
    old = file + ".old"
    try:
        os.replace(file, old)
        os.replace(new, file)
        if start(file):
            return True
    except OSError:
        pass
    if os.path.exists(old):
        os.replace(old, file)
    if os.path.exists(new):
        os.remove(new)
    return False


def start_new(file):
    """Starts the new version next to this one and waits until it says that it works. It then waits for this one to close."""
    p = subprocess.Popen([sys.executable, file, "--updated"], stdout=subprocess.PIPE, start_new_session=True)  # own session: launchd ends the rest of this one
    stop = threading.Timer(60, p.kill)
    stop.start()
    works = any(line.strip() == b"works" for line in iter(p.stdout.readline, b""))  # after the self-test's own line
    stop.cancel()
    if not works:
        p.kill()
        p.wait()
    return works


def take_over():
    """In the new version: reads the devices once, tells the old one that it works, and waits until that has closed."""
    parent = os.getppid()
    try_out(VERSION)
    query_dongle(), query_system()
    print("works", flush=True)
    os.dup2(os.open(os.devnull, os.O_WRONLY), 1)
    while os.getppid() == parent:
        time.sleep(0.2)


def try_out(version):
    """Stops with an error unless this file is that version and everything it needs is on this computer."""
    import hid  # noqa: F401
    import pystray  # noqa: F401
    self_test()
    App().image()
    if version != VERSION:
        sys.exit(f"this is version {VERSION}, not {version}")


class Updater:
    def __init__(self, app):
        self.app, self.ready, self.text, self.now = app, None, "", False
        self.wake, self.by_hand = threading.Event(), False
        self.off, self.fails_file, self.new = os.path.join(DATA_DIR, "update-off"), os.path.join(DATA_DIR, "update-failed.txt"), os.path.join(os.path.dirname(ME), "batterytray-new.py")

    def auto(self):
        return not os.path.exists(self.off)

    def toggle_auto(self):
        if self.auto():
            os.makedirs(DATA_DIR, exist_ok=True)
            open(self.off, "w").close()
        else:
            os.remove(self.off)
            self.wake.set()

    def ask(self, now=False):
        self.by_hand, self.now = True, now
        self.wake.set()

    def fails(self, version):
        try:
            v, n = open(self.fails_file).read().split()
            return int(n) if v == version else 0
        except (OSError, ValueError):
            return 0

    def failed(self, version):
        n = self.fails(version) + 1
        with open(self.fails_file, "w") as f:
            f.write(f"{version} {n}")
        self.ready = None
        return f"Version {version} could not be installed; {VERSION} keeps working. To get it, download it and run the installer."

    def check(self, by_hand):
        """Looks for a newer version, downloads it and tries it out. Returns (text for the menu, seconds until the next check)."""
        try:
            found = read_release(json.loads(fetch(API, 4 << 20)), VERSION)
            if not found:
                return "This is the newest version", UPDATE_EVERY
            version, url, size, sha256 = found
            if self.ready == found or not by_hand and self.fails(version) >= UPDATE_TRIES:
                return "", UPDATE_EVERY
            if not os.access(os.path.dirname(ME), os.W_OK):
                return f"Version {version} is out, but this folder is read-only: run the installer again", UPDATE_EVERY
            data = fetch(url, size) if url else b""
        except Exception:  # no connection, or no answer about a release
            return "GitHub could not be reached, try again later", UPDATE_RETRY
        if not url or not is_genuine(data, size, sha256):  # never written to disk
            return self.failed(version), UPDATE_EVERY
        with open(self.new, "wb") as f:
            f.write(data)
        try:
            works = subprocess.run([sys.executable, self.new, "--try-out", version], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=60).returncode == 0
        except (OSError, subprocess.TimeoutExpired):
            works = False
        if not works:
            os.remove(self.new)
            return self.failed(version), UPDATE_EVERY
        self.ready = found
        return "", UPDATE_EVERY

    def install(self):
        version, _, size, sha256 = self.ready
        try:
            with open(self.new, "rb") as f:
                good = is_genuine(f.read(), size, sha256)  # again: it may have waited for hours
        except OSError:
            good = False
        if good and swap(ME, self.new, start_new):
            if os.path.exists(self.fails_file):
                os.remove(self.fails_file)
            self.app.icon.stop()
            time.sleep(5)
            os._exit(0)  # should the menu bar not close from this thread; everything is saved already
        self.text = self.failed(version)

    def show(self, text, notify):
        self.text = text
        self.app.icon.update_menu()
        if notify and text:
            self.app.notify(text, "BatteryTray")

    def loop(self):
        for f in (ME + ".old", self.new):  # left by the last update
            if os.path.exists(f):
                os.remove(f)
        due = time.monotonic() + UPDATE_FIRST
        while True:
            # an open window waits to be closed first, unless asked for by hand
            if self.ready and (self.now or self.auto() and not run("pgrep", "-f", re.escape(ME) + " --window")):
                self.install()  # returns only when it failed
                self.show(self.text, self.now)
                self.now = False
            self.wake.wait(max(0, min(due - time.monotonic(), 30 if self.ready else UPDATE_EVERY)))
            woken, by_hand, self.by_hand = self.wake.is_set(), self.by_hand, False
            self.wake.clear()
            if self.now and self.ready or not woken and time.monotonic() < due:
                continue
            due = time.monotonic() + UPDATE_EVERY
            if by_hand or self.auto():
                self.show("Checking for updates…", False)
                text, seconds = self.check(by_hand)
                due = time.monotonic() + seconds
                if by_hand and self.ready:
                    text = f"Version {self.ready[0]} is ready to install"
                self.show(text if by_hand else "", by_hand)

    def menu_items(self):
        import pystray
        items = [pystray.MenuItem(self.text, None, enabled=False)] if self.text else []
        if version_of(VERSION):
            if self.ready:
                items.append(pystray.MenuItem(f"Update to v{self.ready[0]} now", lambda: self.ask(now=True)))
            items.append(pystray.MenuItem("Check for updates", lambda: self.ask()))
            items.append(pystray.MenuItem("Update by itself", lambda: self.toggle_auto(), checked=lambda _: self.auto()))
        return items + [pystray.MenuItem(f"Version {VERSION}", None, enabled=False), pystray.Menu.SEPARATOR]


def needs_charge(state, pct, charging):
    """Whether to say now that this battery is low: once at 15% and once at 5%, and again only after a charge.
    Only when read twice in a row: some devices report a wrong level right after connecting.
    state = [the level of the last alert, whether the reading before this one was due too]."""
    if charging or pct > LOW + 10:
        state[0] = 101
    level = 5 if pct <= 5 else LOW
    due, before = not charging and pct <= level < state[0], state[1]
    state[1] = due and not before
    if due and before:
        state[0] = level
    return due and before


class App:
    def __init__(self):
        self.low = {}  # for needs_charge()
        self.alert_off = os.path.join(DATA_DIR, "alert-off")
        self.devices = {}
        self.updater = Updater(self)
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
        fresh = d.hist.points and datetime.now(timezone.utc) - d.hist.points[-1].t < timedelta(minutes=11)  # the tray icon is running
        if not charging and fresh:
            d.pct = d.hist.level() or d.pct  # without wrong readings and swings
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
        items.append(pystray.MenuItem("Low battery alert", lambda: self.toggle_alert(), checked=lambda _: not os.path.exists(self.alert_off)))
        items += self.updater.menu_items()
        items.append(pystray.MenuItem("Quick guide", lambda: open_window("--guide")))
        items.append(pystray.MenuItem("Refresh", lambda: threading.Thread(target=self.refresh, daemon=True).start()))
        items.append(pystray.MenuItem("Quit", lambda icon: icon.stop()))
        return items

    def notify(self, text, title):
        try:
            self.icon.notify(text, title)
        except Exception:  # not every desktop has notifications; the menu says it too
            pass

    def alert(self):
        """Tells which batteries have just become low."""
        due = [d for d in self.ordered() if not d.asleep and needs_charge(self.low.setdefault(d.key, [101, False]), d.pct, d.charging)]
        if due and not os.path.exists(self.alert_off):
            self.notify("\n".join(f"{d.name}: {d.pct}%" + (f", {d.estimates()[0][0]} left" if d.hist.learned() else "") for d in due), "Low battery")

    def toggle_alert(self):
        if os.path.exists(self.alert_off):
            os.remove(self.alert_off)
        else:
            os.makedirs(DATA_DIR, exist_ok=True)
            open(self.alert_off, "w").close()

    def refresh(self):
        self.poll()
        if self.icon:
            self.alert()
            self.icon.icon = self.image()
            self.icon.title = " · ".join(f"{d.name} {d.pct}%" for d in self.ordered())[:120] or "BatteryTray"
            self.icon.update_menu()

    def loop(self, icon):
        icon.visible = True
        if version_of(VERSION):
            threading.Thread(target=self.updater.loop, daemon=True).start()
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

GUIDE = "guide"  # selected like a device
MAC = sys.platform == "darwin"
GUIDE_TEXT = [
    ("In the menu bar" if MAC else "In the system tray",
     "The icon shows the lowest battery of all your devices, the one to charge first. Click it for every device, this window, Refresh and Quit."
     + ("" if MAC else " No icon on Fedora or another GNOME desktop? Open the Extensions app, turn on \"AppIndicator and KStatusNotifierItem Support\", then log out and in.")),
    ("What works", ("Every Bluetooth device that tells macOS its battery level: keyboards, mice, trackpads, headphones, speakers. Game controllers appear when macOS reports their battery." if MAC else
                    "Every wireless device whose battery Linux knows (UPower): most Bluetooth devices, Xbox, PlayStation and Nintendo Switch controllers, and many wireless receivers, such as Logitech's.")
     + " Also a mouse on the HS6219 2.4 GHz receiver (USB ID 32C2:0027)."),
    ("What does not work", "Other 2.4 GHz USB receivers that the system itself cannot read. If the device also has Bluetooth, connect it that way. Wired devices have no battery to show."),
    ("A device is missing", "Switch it on, use it and wait 20 seconds. Many keyboards and mice send their level only in Bluetooth 5.0 (BLE) mode, not in 3.0 mode: pair them again under the name that says 5.0 or BLE. "
     + ("For the 2.4 GHz receiver, allow Input Monitoring for Python in System Settings, Privacy & Security, then choose Refresh in the menu." if MAC else
        "For the 2.4 GHz receiver, unplug it and plug it in again once after installing.")),
    ("How time left is learned", "It says \"Learning…\" until the battery has dropped during at least 30 minutes of use, and \"roughly\" until half of the battery has been measured. Use the device from full to nearly empty once for good numbers. The percentage comes from the device itself, and many only report steps such as 100, 80, 60."),
    ("Good to know", "Grey number: asleep. Red: 15% or less, and a notification tells you once (again at 5%); untick \"Low battery alert\" in the menu to turn that off. Blue: charging. Closing this window keeps BatteryTray running, and it starts by itself when you sign in. New versions install themselves from GitHub; untick \"Update by itself\" in the menu to turn that off. Nothing about you or your devices is sent."),
]


def open_window(*args):
    """The window runs as its own process: tray icon and window each need the main thread on macOS."""
    subprocess.Popen([sys.executable, os.path.abspath(__file__), "--window", *args])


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
        self.root.minsize(900, 520)
        self.light = system_light()
        fams = set(tkfont.families(self.root))
        self.family = next((f for f in ("Segoe UI", "SF Pro Text", "Helvetica Neue", "Ubuntu", "Cantarell", "Noto Sans", "DejaVu Sans") if f in fams), "TkDefaultFont")
        self.c = tk.Canvas(self.root, highlightthickness=0)
        self.c.pack(fill="both", expand=True)
        self.app = App()
        self.app.record = False
        self.selected, self.range, self.scroll, self.content_h, self.side, self.side_h = None, 24, 0, 0, 0, 0
        shown = os.path.join(DATA_DIR, "guide-shown")
        if "--guide" in sys.argv or not os.path.exists(shown):  # the first time the window opens
            self.selected = GUIDE
            try:
                os.makedirs(DATA_DIR, exist_ok=True)
                open(shown, "w").close()
            except OSError:
                pass
        self.receiver = []  # the 2.4 GHz receiver's details, shown with the mouse
        self.clicks = []
        self.c.bind("<Configure>", lambda e: self.draw())
        self.c.bind("<Button-1>", self.click)
        self.c.bind("<MouseWheel>", lambda e: self.wheel(e, -e.delta if sys.platform == "darwin" else -e.delta / 2))
        self.c.bind("<Button-4>", lambda e: self.wheel(e, -60))
        self.c.bind("<Button-5>", lambda e: self.wheel(e, 60))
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

    def wheel(self, e, dy):
        if e.x < 280:
            self.side += dy  # draw() keeps both within what there is to scroll
        else:
            self.scroll += dy
        self.draw()

    def select(self, key):
        self.selected, self.scroll = key, 0

    def click(self, e):
        for (x0, y0, x1, y1, side), act in self.clicks:
            yy = e.y + (self.side if side else self.scroll)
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

    def fit_text(self, x, y, text, size, bold, room, fill):
        """One line in the largest font that fits, down to 7; cut only below that."""
        while size > 7 and self.tkfont.Font(root=self.root, font=self.font(size, bold)).measure(text) > room:
            size -= 1
        font = self.font(size, bold)
        self.c.create_text(x, y, text=self.fit(text, font, room), anchor="nw", fill=fill, font=font)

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
        guide = self.selected == GUIDE or not devs
        dev = None if guide else next((d for d in devs if d.key == self.selected), devs[0])
        if dev:
            self.selected = dev.key
        self.scroll = max(0, min(self.scroll, self.content_h - H))
        self.side = max(0, min(self.side, self.side_h - H))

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
        if guide:
            c.create_text(x0, y, text="Quick guide", anchor="nw", fill=fg, font=self.font(20, True))
            c.create_text(x0, y + 38, text=self.fit("How to use BatteryTray, and which devices it supports", self.font(11), cw), anchor="nw", fill=dim, font=self.font(11))
            y += 78
            for head, text in GUIDE_TEXT:
                c.create_text(x0, y, text=head, anchor="nw", fill=fg, font=self.font(12, True))
                body = c.create_text(x0, y + 25, text=text, anchor="nw", fill=dim, font=self.font(11), width=cw)
                y = c.bbox(body)[3] + 16
            self.content_h = y - oy + 12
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
            h = dev.hist
            learned, (left, full) = h.learned(), dev.estimates()
            tiles = [
                ("TIME LEFT", *left),
                ("FULL CHARGE", *full),
            ]
            tw = (cw - 12) / 2
            for i, (label, v, sub) in enumerate(tiles):
                tx = x0 + i * (tw + 12)
                self.rrect(tx, y, tx + tw, y + 88, 10, tile)
                c.create_text(tx + 14, y + 12, text=label, anchor="nw", fill=dim, font=self.font(9, True))
                self.fit_text(tx + 14, y + 30, v, 16, True, tw - 24, fg)
                self.fit_text(tx + 14, y + 62, sub, 10, False, tw - 24, dim)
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
            for a, b in zip(runs, runs[1:]):  # the app or the device was off: only a thin dotted line crosses it
                c.create_line(*a[-1], *b[0], fill=tint(acc), dash=(2, 3))
            for r in runs:
                if len(r) > 1:
                    c.create_polygon(*[v for p_ in r for v in p_], r[-1][0], bot, r[0][0], bot, fill=tint(acc), outline="")
                    c.create_line(*[v for p_ in r for v in p_], fill=acc, width=2)
            nx, ny = pt(now, dev.pct)
            if not dev.charging and learned:
                rest = max(0.1, learned.left(dev.pct) * (learned.pace or 1))
                t = min(self.range / 4, rest)
                ex, ey = pt(now + timedelta(hours=t), dev.pct * (1 - t / rest))
                c.create_line(nx, ny, min(ex, right), ey, fill=acc, width=2, dash=(6, 4))
            c.create_oval(nx - 5, ny - 5, nx + 5, ny + 5, fill=acc, outline="")
            c.create_text(left, bot + 8, text="24 h ago" if self.range == 24 else f"{self.range // 24} days ago", anchor="nw", fill=dim, font=self.font(9))
            c.create_text(now_x, bot + 8, text="now", anchor="n", fill=dim, font=self.font(9))
            c.create_text(right, bot + 8, text="forecast", anchor="ne", fill=dim, font=self.font(9))
            y += ch + 48
            cyc = h.last_full_cycle()
            life = [("Drain per hour of use", f"{100 / learned.full():.1f}%" if learned else "learning"),
                    ("Drain per day", f"{short(2400 / learned.full() / learned.pace)}%" if learned and learned.pace else "learning"),
                    ("Last full charge", f"{cyc[0].pct}% → {cyc[1].pct}% in {fmt_hours((cyc[1].t - cyc[0].t).total_seconds() / 3600)}" if cyc else "not measured yet"),
                    ("Use in last full charge", fmt_use(cyc[2]) if cyc and cyc[2] > 0 else "–"),
                    ("Tracking since", f"{h.since.astimezone():%d %b %Y, %H:%M}"),
                    ("Readings (90 days)", str(len(h.points)))]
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
        sy = -self.side
        c.create_text(24, 24 + sy, text="BatteryTray", anchor="nw", fill=fg, font=self.font(18, True))
        c.create_text(280 - 20, 40 + sy, text=f"v{VERSION}", anchor="e", fill=dim, font=self.font(10))
        c.create_text(24, 76 + sy, text="DEVICES", anchor="nw", fill=dim, font=self.font(9, True))
        y = 98 + sy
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
            self.clicks.append(((12, y - sy, sw - 12, y + 62 - sy, True), lambda k=d.key: self.select(k)))
            y += 68
        if not devs:
            c.create_text(24, y, text="Looking for devices…" if self.busy else "No battery devices connected", anchor="nw", fill=dim, font=self.font(11))
            y += 24
        gy = max(H - 50, y + 10)  # below the devices: with many of them the sidebar scrolls
        if self.app.note:
            gy = max(gy, y + 70)
            c.create_text(24, gy - 14, text=self.app.note, anchor="sw", fill=dim, font=self.font(9), width=sw - 40)
        if guide:
            self.rrect(12, gy, sw - 12, gy + 34, 8, tile)
        c.create_text(26, gy + 17, text="?", anchor="w", fill=dim, font=self.font(12, True))
        c.create_text(46, gy + 17, text="Quick guide", anchor="w", fill=fg, font=self.font(11))
        self.clicks.append(((12, gy - sy, sw - 12, gy + 34 - sy, True), lambda: self.select(GUIDE)))
        self.side_h = gy - sy + 50

    def run(self):
        self.root.mainloop()


# ---- self-test -------------------------------------------------------------------------------------------

def self_test():
    low = [101, False]
    told = lambda charging, *levels: [needs_charge(low, p, charging) for p in levels]
    assert told(False, 40, 5, 40, 16, 15, 15, 14, 16, 12, 12) == [False] * 5 + [True] + [False] * 4
    assert told(False, 5, 5, 4, 0) == [False, True, False, False]
    assert told(True, 4, 10) == [False, False]
    assert told(False, 10, 10, 90, 3, 3) == [False, True, False, False, True]  # after a charge, and straight to 5%
    assert parse(bytes.fromhex("0E20031314070E405080" + "00" * 22)) == (80, True, False)  # captured 2026-11-27
    assert parse(bytes.fromhex("0E2000000000000064" + "0C" + "00" * 22)) == (100, False, False)
    now = datetime.now(timezone.utc)
    def mouse(charges):
        """Shows each level for its own number of hours of use, a reading every 10 minutes, 8 h of use a day."""
        one = [lv for lv, hrs in ((100, 7), (80, 13), (60, 4), (30, 2), (5, 1)) for _ in range(hrs * 6)] * charges
        ago = [(k // 48 * 24) + (k % 48) / 6 for k in reversed(range(len(one)))]
        return [Point(now - timedelta(hours=a), lv, False, 600) for a, lv in zip(ago, one)]
    pts = mouse(2)
    for hrs in (2, 9, 15, 19, 22, 25):
        i = len(pts) // 2 + hrs * 6
        guess, real = History(points=pts[:i + 1]).learned().left(pts[i].pct), (len(pts) - 6 - i) / 6
        assert abs(guess - real) < 4, (hrs, guess, real)
    k = History(points=pts).learned()
    assert k.sure and 26 < k.full() < 30 and 2.5 < k.pace < 4, (k.full(), k.pace)
    assert History(points=[]).learned() is None and History(points=[Point(now - timedelta(hours=3), 80, False), Point(now, 80, False, 10800)]).learned() is None
    k = History(points=[Point(now - timedelta(hours=5), 95, False), Point(now - timedelta(hours=4), 90, False, 3600), Point(now, 70, False, 14400)]).learned()
    assert k.pace is None and not k.sure and abs(k.full() - 20) < 1, k.full()  # tracked for less than a day
    cyc = [Point(now - timedelta(days=4), 100, False), Point(now - timedelta(days=3), 80, False, 14400),
           Point(now - timedelta(days=2), 60, False, 14400), Point(now - timedelta(days=1), 40, False, 14400),
           Point(now - timedelta(hours=20), 45, True)]
    a, b, u = History(points=cyc).last_full_cycle()
    assert (a.pct, b.pct, round(u)) == (100, 40, 12)
    h = History(points=[Point(now - timedelta(hours=20), 80, False), Point(now - timedelta(hours=19), 80, False)])
    h.record(9, False)  # a lone wrong level right after connecting is not shown
    assert h.level() == 80 and len(h.points) == 2
    h.record(80, False)
    h.record(100, False)
    h.record(100, False)
    assert h.level() is not None and h.points[-1].pct == 100
    def counts(levels, charging=()):
        h = History(points=[Point(now - timedelta(hours=len(levels) - i), v, i in charging) for i, v in enumerate(levels)])
        return len(stretches(h.levels, h.rise)) - 1
    assert counts([90, 80, 100, 95], charging=(2,)) == 1, counts([90, 80, 100, 95], charging=(2,))
    assert counts([60, 50, 60, 50, 60, 50]) == 0, counts([60, 50, 60, 50, 60, 50])  # 10% steps flipping
    assert len(stretches([Point(now - timedelta(minutes=60 - i * 10), 60 if i % 2 == 0 else 50, False) for i in range(6)], 20)) == 1
    assert counts([60, 50, 40, 100]) == 1 and counts([80, 79, 95]) == 1
    # a keyboard draining 60 -> 53 over 10 h whose readings jump up to 12% for a poll or two is not being charged
    swing = [0, 0, 0, 5, 0, -7, 0, 0, 3, 12, 0, -3]
    h = History(points=[Point(now - timedelta(minutes=600 - m), 60 - m * 7 // 600 + swing[m % 12], False) for m in range(600)])
    assert len(stretches(h.levels, h.rise)) == 1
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
    prof = json.dumps({"SPBluetoothDataType": [{"device_connected": [
        {"My Buds": {"device_address": "A1:B2:C3:D4:E5:F7", "device_minorType": "Headphones", "device_batteryLevelLeft": "80%",
                     "device_batteryLevelRight": "75%", "device_batteryLevelCase": "10%"}},
        {"Box": {"device_minorType": "Speaker", "device_batteryLevelMain": "60%"}}, {"Silent": {"device_minorType": "Mouse"}}]}]})
    assert [(d["name"], d["kind"], d["pct"]) for d in parse_profiler(prof)] == [("My Buds", "headset", 75), ("Box", "speaker", 60)]
    assert parse_profiler("") == parse_profiler("[]") == []
    pad = parse_upower("/org/freedesktop/UPower/devices/gaming_input_ps_controller_battery_a1ob2oc3od4oe5of6", """
  native-path:          ps-controller-battery-a1:b2:c3:d4:e5:f6
  model:                DualSense Wireless Controller
  power supply:         no
  gaming-input
    state:               discharging
    percentage:          55%
""")
    assert (pad["kind"], pad["pct"], pad["charging"]) == ("gamepad", 55, False), pad
    m = parse_ioreg(ioreg)
    assert [(x["key"], x["name"], x["kind"], x["pct"]) for x in m] == [("dev-aabbccddeeff", "Magic Keyboard", "keyboard", 64)], m
    assert ("Bluetooth address", "aa-bb-cc-dd-ee-ff") in m[0]["specs"], m[0]["specs"]
    # updates
    assert version_of("v1.10.0") > version_of("1.9.0")
    assert not any(map(version_of, ("", "1.2", "1.2.3.4", "1.2.3-beta", "dev", "1.2.3\n")))
    abc = hashlib.sha256(b"abc").hexdigest()
    asset = {"name": "batterytray.py", "size": 3, "digest": "sha256:" + abc, "browser_download_url": DOWNLOADS + "v1.10.0/batterytray.py"}
    release = {"tag_name": "v1.10.0", "draft": False, "prerelease": False, "assets": [{"name": "BatteryTray-mac-linux.zip"}, asset]}
    assert read_release(release, "1.9.0") == ("1.10.0", asset["browser_download_url"], 3, abc)
    for other in ({"tag_name": "v1.9.0"}, {"tag_name": "v1.8.9"}, {"tag_name": "nightly"}, {"draft": True}, {"prerelease": True}):
        assert read_release({**release, **other}, "1.9.0") is None, other
    for wrong in ({"digest": None}, {"digest": "md5:1"}, {"size": 0}, {"browser_download_url": "https://example.com/batterytray.py"}, {"name": "x.py"}):
        assert read_release({**release, "assets": [{**asset, **wrong}]}, "1.9.0")[:2] == ("1.10.0", None), wrong
    assert is_genuine(b"abc", 3, abc) and not is_genuine(b"abd", 3, abc) and not is_genuine(b"abc", 4, abc)
    import tempfile
    with tempfile.TemporaryDirectory() as d:
        file, new = os.path.join(d, "a.py"), os.path.join(d, "a-new.py")

        def put(path, text):
            with open(path, "w") as f:
                f.write(text)

        def text(path):
            with open(path) as f:
                return f.read()
        for works, after in ((False, "old"), (True, "new")):
            put(file, "old"), put(new, "new")
            assert swap(file, new, lambda _: works) == works and text(file) == after and not os.path.exists(new)
        put(file, "old")
        assert not swap(file, new, lambda _: True) and text(file) == "old"  # the new file has vanished
    print("self-test ok")


if __name__ == "__main__":
    if "--test" in sys.argv:
        self_test()
    elif "--try-out" in sys.argv:  # started by check()
        try_out(sys.argv[-1])
    elif "--window" in sys.argv:
        Window().run()
    elif "--once" in sys.argv:
        print("receiver:", query_dongle())
        for s in query_system():
            print(f"{s['name']} ({KIND_NAMES[s['kind']]}): {s['pct']}%{' charging' if s['charging'] else ''} via {s['via']}")
    else:
        if "--updated" in sys.argv:
            take_over()
        App().run()
