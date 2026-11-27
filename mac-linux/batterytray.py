#!/usr/bin/env python3
"""BatteryTray for macOS and Linux: mouse battery in the menu bar / system tray.

Reads a mouse on its HS6219 2.4 GHz receiver (USB 32C2:0027) through hidapi, or the same mouse over Bluetooth
(UPower on Linux, ioreg on macOS). Same protocol, history file format and learning as the Windows version.
Receiver protocol (checked on real hardware): vendor collection FF0F:0001 (interface 2), output report 0E 20 (16 bytes) -> input 0E 20 ...
(32 bytes): b[8] & 0x7F = battery %, b[8] bit 7 = charging, b[9] bit 7 = mouse online (awake).

Usage: batterytray.py           tray icon
       batterytray.py --once    print one reading and exit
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
BT_NAME = os.environ.get("BATTERYTRAY_BT_NAME", "BT Mouse")  # Bluetooth name of the same mouse
POLL_S = 20
LOW = 15
CHARGE_RISE = 5  # a rise this big (or the charging flag) means a charge; smaller rises are reading noise

if sys.platform == "darwin":
    DATA_DIR = os.path.expanduser("~/Library/Application Support/BatteryTray")
elif os.name == "nt":
    DATA_DIR = os.path.join(os.environ.get("LOCALAPPDATA", "."), "BatteryTray")
else:
    DATA_DIR = os.path.join(os.environ.get("XDG_DATA_HOME", os.path.expanduser("~/.local/share")), "batterytray")
HISTORY = os.path.join(DATA_DIR, "history.csv")
EPOCH_TICKS = 621355968000000000  # .NET ticks at 1970-01-01, so the file matches the Windows version's


# ---- reading the mouse ---------------------------------------------------------------------------------

def parse(b):
    """(percent, online, charging) from a 0E 20 reply."""
    return b[8] & 0x7F, bool(b[9] & 0x80), bool(b[8] & 0x80)


def query_dongle():
    """(percent, online, charging), None if no receiver, or 'denied' if it may not be opened (Linux udev)."""
    import hid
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


def query_bluetooth():
    """Battery % of the mouse over Bluetooth, or None when it is not connected."""
    try:
        if sys.platform == "darwin":
            out = subprocess.run(["ioreg", "-r", "-l", "-k", "BatteryPercent"], capture_output=True, text=True, timeout=10).stdout
            for block in out.split("+-o ")[1:]:
                name = re.search(r'"Product" = "([^"]*)"', block)
                pct = re.search(r'"BatteryPercent" = (\d+)', block)
                if name and pct and name.group(1) == BT_NAME:
                    return int(pct.group(1))
        elif os.name != "nt":
            paths = subprocess.run(["upower", "-e"], capture_output=True, text=True, timeout=10).stdout.split()
            for p in paths:
                if "mouse" not in p:
                    continue
                info = subprocess.run(["upower", "-i", p], capture_output=True, text=True, timeout=10).stdout
                model = re.search(r"^\s*model:\s*(.+)$", info, re.M)
                pct = re.search(r"^\s*percentage:\s*(\d+)", info, re.M)
                if model and pct and model.group(1).strip() == BT_NAME:
                    return int(pct.group(1))
    except (OSError, subprocess.SubprocessError):
        pass  # upower / ioreg missing: no Bluetooth reading
    return None


# ---- history and learning (same rules as the Windows version) -------------------------------------------

class Point:
    __slots__ = ("t", "pct", "charging", "active")

    def __init__(self, t, pct, charging, active=0):
        self.t, self.pct, self.charging, self.active = t, pct, charging, active


def load_history():
    cut = datetime.now(timezone.utc) - timedelta(days=7)
    pts = []
    try:
        with open(HISTORY, encoding="utf-8") as f:
            for line in f:
                p = line.strip().split(",")
                if len(p) not in (3, 4):
                    continue
                t = datetime.fromtimestamp((int(p[0]) - EPOCH_TICKS) / 1e7, timezone.utc)
                if t > cut:
                    pts.append(Point(t, int(p[1]), p[2] == "1", int(p[3]) if len(p) == 4 else 0))
    except (OSError, ValueError):
        pass  # missing or damaged file: start a fresh history
    return pts


def ticks(t):
    return int(t.timestamp() * 1e7) + EPOCH_TICKS


class History:
    def __init__(self, points=None, save=True):
        self.points = load_history() if points is None else points
        self.pending_active = 0  # seconds of use not yet written with a point
        self.save = save

    def record(self, pct, charging):
        """One point per change, at least every 10 minutes."""
        now = datetime.now(timezone.utc)
        last = self.points[-1] if self.points else None
        if last and last.pct == pct and last.charging == charging and now - last.t < timedelta(minutes=10):
            return
        p = Point(now, pct, charging, self.pending_active)
        self.pending_active = 0
        self.points.append(p)
        if not self.save:
            return
        try:
            os.makedirs(DATA_DIR, exist_ok=True)
            cut = now - timedelta(days=7)
            if len(self.points) == 1 or self.points[0].t < cut:  # rewrite now and then to drop old points
                self.points = [x for x in self.points if x.t >= cut]
                with open(HISTORY, "w", encoding="utf-8") as f:
                    f.writelines(line(x) for x in self.points)
            else:
                with open(HISTORY, "a", encoding="utf-8") as f:
                    f.write(line(p))
        except OSError:
            pass  # history is a nice-to-have; never stop the icon over it


def line(p):
    return f"{ticks(p.t)},{p.pct},{1 if p.charging else 0},{p.active}\n"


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
    return f"{h / 24:.0f} days" if h >= 48 else f"{h:.0f} h" if h >= 1 else f"{h * 60:.0f} min"


def fmt_use(h):
    return f"{h:.0f} h" if h >= 1 else f"{h * 60:.0f} min"  # hours of use stay hours


# ---- tray icon -------------------------------------------------------------------------------------------

class App:
    def __init__(self):
        self.hist = History()
        self.pct = None
        self.charging = self.asleep = False
        self.via = ""
        self.note = "Mouse: not seen yet"
        self.last_poll = time.time()
        self.icon = None

    def poll(self):
        r = query_dongle()
        now = time.time()
        since = min(60, now - self.last_poll)  # capped: sleep/suspend gaps are not use
        self.last_poll = now
        if isinstance(r, tuple) and r[1]:
            self.hist.pending_active += int(since)
            self.set(r[0], r[2], "2.4 GHz receiver")
            return
        bt = query_bluetooth()
        if bt is not None:
            self.hist.pending_active += int(since)  # shortcut: connected counts as in use
            self.set(bt, False, "Bluetooth")
            return
        if r == "denied":
            self.note = "Receiver found but not readable: run install-linux.sh (udev rule)"
        if self.pct is None and isinstance(r, tuple) and r[0] > 0:  # asleep at start: the receiver keeps the level
            self.pct, self.via = r[0], "2.4 GHz receiver"
        if self.pct is not None:
            self.asleep = True
            self.note = f"Mouse asleep, last {self.pct}%"

    def set(self, pct, charging, via):
        self.pct, self.charging, self.asleep, self.via = pct, charging, False, via
        self.note = f"Mouse ({via}): {pct}%" + (", charging" if charging else "")
        self.hist.record(pct, charging)

    def lines(self):
        per_use, per_hour = rates(self.hist.points)
        if per_hour is None:
            left = "Time left: not enough data yet"
        elif self.charging or self.asleep or self.pct is None:
            left = ""
        elif per_use:
            left = f"About {fmt_use(self.pct / per_use)} of use left (~{fmt_hours(self.pct / per_hour)})"
        else:
            left = f"About {fmt_hours(self.pct / per_hour)} left"
        full = (f"Full charge ≈ {fmt_use(100 / per_use)} of use" if per_use
                else f"Full charge ≈ {fmt_hours(100 / per_hour)}" if per_hour else "")
        c = last_full_cycle(self.hist.points)
        last = ("Last full charge: not measured yet (charge to 100%, then use it)" if c is None else
                f"Last full charge: {c[0].pct}% → {c[1].pct}% in {(c[1].t - c[0].t).total_seconds() / 86400:.1f} days"
                + (f", {c[2]:.0f} h of use" if c[2] > 0 else ""))
        return [x for x in (self.note, left, full, last) if x]

    def image(self):
        from PIL import Image, ImageDraw, ImageFont
        img = Image.new("RGBA", (64, 64), (0, 0, 0, 0))
        d = ImageDraw.Draw(img)
        d.rounded_rectangle((0, 8, 63, 55), radius=12, fill=(32, 32, 32, 230))  # readable on light and dark bars
        text = "--" if self.pct is None else "F" if self.pct >= 100 else str(self.pct)
        color = (255, 99, 97) if self.pct is not None and self.pct <= LOW else (150, 150, 150) if self.asleep else (255, 255, 255)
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

    def refresh(self):
        self.poll()
        if self.icon:
            self.icon.icon = self.image()
            self.icon.title = " · ".join(self.lines()[:2])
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
        item = lambda i: pystray.MenuItem(lambda _: (self.lines() + [""] * 4)[i], None, enabled=False,
                                          visible=lambda _: len(self.lines()) > i)
        menu = pystray.Menu(item(0), item(1), item(2), item(3), pystray.Menu.SEPARATOR,
                            pystray.MenuItem("Refresh", lambda: threading.Thread(target=self.refresh, daemon=True).start()),
                            pystray.MenuItem("Quit", lambda icon: icon.stop()))
        self.icon = pystray.Icon("batterytray", self.image(), "Mouse battery", menu)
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
    # noise: 85 -> 83 -> 85 -> 82 is one discharge of 3% over 3 h, not three charges
    noisy = [Point(now - timedelta(hours=3), 85, False), Point(now - timedelta(hours=2), 83, False),
             Point(now - timedelta(hours=1), 85, False), Point(now, 82, False)]
    assert abs(rates(noisy)[1] - 1) < 0.01
    # steps: 100 -> 80 after 2 days, then stuck at 80 for 3 more: 20% per 48 h, not per 120 h
    steps = [Point(now - timedelta(days=5), 100, False), Point(now - timedelta(days=3), 80, False), Point(now, 80, False)]
    assert abs(rates(steps)[1] - 20 / 48) < 0.001
    # file format round trip, same ticks as the Windows version
    t = datetime(2026, 11, 27, 15, 0, tzinfo=timezone.utc)
    assert line(Point(t, 80, False, 30)) == f"{ticks(t)},80,0,30\n"
    assert datetime.fromtimestamp((ticks(t) - EPOCH_TICKS) / 1e7, timezone.utc) == t
    print("self-test ok")


if __name__ == "__main__":
    if "--test" in sys.argv:
        self_test()
    elif "--once" in sys.argv:
        print("receiver:", query_dongle())
        print("bluetooth:", query_bluetooth())
    else:
        App().run()
