"""Really updates an old BatteryTray to a new one, from a fake release server on this computer.

Windows:      python tests/update_test.py          builds two test versions of the program first (needs Rust)
macOS, Linux: <app>/venv/bin/python tests/update_test.py          needs a desktop session, like the app itself
"""
import hashlib
import http.server
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
WINDOWS = os.name == "nt"
NAME = "BatteryTray.exe" if WINDOWS else "batterytray.py"
NEW = "BatteryTray-new.exe" if WINDOWS else "batterytray-new.py"
release, files, asked = {}, {}, []


class Server(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        asked.append(self.path)
        body = json.dumps(release).encode() if self.path == "/latest" else files.get(self.path)
        self.send_response(200 if body else 404)
        self.send_header("Content-Length", str(len(body or b"")))
        self.end_headers()
        self.wfile.write(body or b"")

    def log_message(self, *_):
        pass


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
threading.Thread(target=server.serve_forever, daemon=True).start()
SITE = f"http://127.0.0.1:{server.server_port}/"


def build(version, broken=False):
    """The program as that version, asking the fake server."""
    if WINDOWS:
        subprocess.run(["cargo", "build", "--quiet", "--locked", "--features", "test-server", "--target-dir", "target/update-test"],
                       cwd=os.path.join(ROOT, "windows-rust"), env={**os.environ, "BATTERYTRAY_VERSION": version}, check=True)
        path = os.path.join(ROOT, "windows-rust", "target", "update-test", "debug", NAME)
    else:
        path = os.path.join(ROOT, "mac-linux", NAME)
    with open(path, "rb") as f:
        data = f.read()
    if not WINDOWS:
        def put(name, value):
            nonlocal data
            data, n = re.subn(rf"^{name} = .*$".encode(), f"{name} = {value}".encode(), data, flags=re.M)
            assert n == 1, name
        put("VERSION", repr(version))
        put("API", repr(SITE + "latest"))
        put("DOWNLOADS", repr(SITE + "files/"))
        put("UPDATE_FIRST, UPDATE_EVERY, UPDATE_RETRY", "1, 7200, 600")
        if broken:
            data = data.replace(b'    print("works", flush=True)\n', b"    sys.exit(1)\n")
    return data


def running(file):
    """Process numbers of this program."""
    if WINDOWS:
        out = subprocess.run(["powershell", "-NoProfile", "-Command", f"Get-Process BatteryTray -EA SilentlyContinue | Where-Object Path -eq '{file}' | ForEach-Object Id"], capture_output=True, text=True).stdout
    else:
        out = subprocess.run(["pgrep", "-f", re.escape(file)], capture_output=True, text=True).stdout
    return {int(n) for n in out.split()}


def until(what, check, seconds=60):
    end = time.monotonic() + seconds
    while not check():
        assert time.monotonic() < end, f"waited {seconds} s: {what}"
        time.sleep(0.2)


def scenario(name, old, new, sha256=None, broken=False, tries=0):
    """Starts `old` while `new` is the latest release. Returns what happened: (updated, failed tries on record, file asked for)."""
    dir = os.path.realpath(tempfile.mkdtemp(prefix="batterytray-update-"))
    data = os.path.join(dir, "BatteryTray" if WINDOWS else "Library/Application Support/BatteryTray" if sys.platform == "darwin" else "batterytray")
    file = os.path.join(dir, "program", NAME)
    os.makedirs(os.path.dirname(file))
    os.makedirs(data)
    fails = os.path.join(data, "update-failed.txt")
    if tries:
        with open(fails, "w") as f:
            f.write(f"9.10.0 {tries}")

    def failures():
        try:
            with open(fails) as f:
                return int(f.read().split()[1])
        except (OSError, IndexError):  # none, or just being written
            return 0
    with open(file, "wb") as f:
        f.write(old)
    path = f"/files/v9.10.0/{NAME}"
    files.clear(), asked.clear()
    files[path] = new
    release.update(tag_name="v9.10.0", draft=False, prerelease=False, assets=[{
        "name": NAME, "size": len(new), "digest": "sha256:" + (sha256 or hashlib.sha256(new).hexdigest()), "browser_download_url": SITE + path[1:]}])
    env = {**os.environ, "LOCALAPPDATA": dir, "HOME": dir, "XDG_DATA_HOME": dir,
           "BATTERYTRAY_TEST_API": SITE + "latest", "BATTERYTRAY_TEST_FILES": SITE + "files/", "BATTERYTRAY_TEST_START": "1"}
    if broken:
        env["BATTERYTRAY_TEST_BREAK"] = "1"
    start = time.monotonic()
    first = subprocess.Popen([file, "--background"] if WINDOWS else [sys.executable, file], env=env)
    try:
        until("the check", lambda: "/latest" in asked)
        done = {"updated": lambda: first.poll() is not None and not os.path.exists(file + ".old") and running(file),
                "skipped": lambda: time.sleep(4) or True}.get(name, lambda: failures() > tries and not os.path.exists(file + ".old"))
        until(name, done)
        time.sleep(1)  # it must stay as it is
        with open(file, "rb") as f:
            updated = f.read() == new
        assert updated or first.poll() is None, "the old version is no longer running"
        assert len(running(file)) == 1, f"{running(file)} running"
        assert not os.path.exists(os.path.join(os.path.dirname(file), NEW)), "the download was left behind"
        assert not os.path.exists(file + ".old"), "the old file was left behind"
        n = failures()
        print(f"{name}: updated {updated}, failed tries {n}, {time.monotonic() - start:.0f} s", flush=True)
        return updated, n, path in asked
    finally:
        for pid in running(file) | ({first.pid} if first.poll() is None else set()):
            subprocess.run(["taskkill", "/F", "/PID", str(pid)], capture_output=True) if WINDOWS else os.kill(pid, 9)
        first.wait(10)
        time.sleep(0.5)
        shutil.rmtree(dir, ignore_errors=True)


old, new = build("9.9.0"), build("9.10.0")
assert scenario("wrong SHA-256", old, new, sha256="0" * 64) == (False, 1, True)
assert scenario("does not run here", old, b"not a program", tries=1) == (False, 2, True)
assert scenario("is another version", old, build("9.11.0")) == (False, 1, True)
assert scenario("stops while starting", old, new if WINDOWS else build("9.10.0", broken=True), broken=True) == (False, 1, True)
assert scenario("skipped", old, new, tries=3) == (False, 3, False)  # failed three times before
assert scenario("updated", old, new, tries=2) == (True, 0, True)
print("update test ok")
