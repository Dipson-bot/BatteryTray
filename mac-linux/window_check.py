"""Draws the BatteryTray window, tray image and menu text with sample devices and fails on any error (used by the checks)."""
import sys
import tempfile
from PIL import ImageGrab
import batterytray as b

b.DATA_DIR = tempfile.mkdtemp()  # never the real history
b.query_dongle = lambda: (80, True, True)
b.receiver_specs = lambda: [("Receiver", "sample")]
b.query_system = lambda: [
    {"key": "dev-1", "name": "Sample Wireless Keyboard", "kind": "keyboard", "pct": 53, "charging": False, "via": "Bluetooth", "specs": [("Model", "x")]},
    {"key": "dev-2", "name": "Sample Buds", "kind": "headset", "pct": 12, "charging": False, "via": "Bluetooth", "specs": []},
    {"key": "dev-3", "name": "Sample Controller", "kind": "gamepad", "pct": 35, "charging": False, "via": "Bluetooth", "specs": []}]
app = b.App()
app.poll()  # records, like the tray icon
assert [d.pct for d in app.ordered()] == [80, 12, 35, 53], [(d.name, d.pct) for d in app.ordered()]
assert app.image().size == (64, 64) and all(d.lines() for d in app.ordered())
w = b.Window()
errors = []
w.root.report_callback_exception = lambda *e: errors.append(e)
w.root.after(3000, w.root.quit)
w.root.mainloop()
assert w.selected == b.GUIDE, "the first start shows the guide"
save = "--save" in sys.argv


def picture(name):
    if save:
        w.root.update()
        x, y = w.root.winfo_rootx(), w.root.winfo_rooty()
        ImageGrab.grab((x, y, x + w.c.winfo_width(), y + w.c.winfo_height())).save(name)


picture("window-guide.png")
for d in w.app.ordered():
    w.select(d.key)
    w.draw()
    w.root.update()
    assert len(w.c.find_all()) > 80, "the window is empty"
    texts = [w.c.itemcget(i, "text") for i in w.c.find_all() if w.c.type(i) == "text"]
    assert all(t in texts for part in d.estimates() for t in part), ("a tile text is cut off", texts)
picture("window.png")
w.light = not w.light  # the other theme
w.draw()
picture("window-other-theme.png")
if errors:
    raise errors[0][1]
print("window ok, Tk", w.tk.TkVersion)
