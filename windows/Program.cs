// BatteryTray for Windows: battery levels of wireless devices next to the taskbar clock. The mouse on its HS6219
// 2.4 GHz receiver (32C2:0027) is read through the receiver; every connected Bluetooth device that reports a
// battery (keyboards, mice, headphones, controllers...) is read from Windows. Each device learns its own battery
// life from use. Shown as a taskbar strip (drag to reorder) or as notification-area icons (right-click to switch).
using System.Drawing;
using System.Drawing.Imaging;

static class Program
{
    const string BtMouseName = "BT Mouse"; // the same mouse over Bluetooth: one device with the 2.4 GHz one

    static readonly Dictionary<string, Device> devices = new();
    static Strip strip = null!;
    static TrayIcons tray = null!;
    static Card card = null!;
    static ContextMenuStrip menu = null!;
    static Dashboard dashboard = null!;
    static DateTime lastPoll = DateTime.UtcNow;
    static List<Readers.Quiet> quiet = new(); // connected Bluetooth devices that give no battery level
    static bool readingSpecs;

    [STAThread]
    static void Main(string[] args)
    {
        if (args.Contains("--test")) { SelfTest(); return; }
        if (args.Length >= 2 && args[0] == "--snapshot") { Snapshot(args[1]); return; }
        using var single = new Mutex(true, "BatteryTray.Strip", out bool first);
        using var open = new EventWaitHandle(false, EventResetMode.AutoReset, "BatteryTray.Open");
        if (!first)
        {
            open.Set(); // already running: ask it to show its window instead of starting a second copy
            return;
        }
        ApplicationConfiguration.Initialize();
        Application.SetUnhandledExceptionMode(UnhandledExceptionMode.CatchException);
        Application.ThreadException += (_, e) => // log instead of a crash dialog behind the taskbar
            File.AppendAllText(Path.Combine(Path.GetTempPath(), "BatteryTray-errors.log"), $"{DateTime.Now}: {e.Exception}\n");
        Settings.Load();
        Shortcuts.Ensure();
        card = new Card();
        dashboard = new Dashboard { Devices = () => Settings.Sort(devices.Values), Quiet = () => quiet };
        var ui = new Control();
        ui.CreateControl();
        new Thread(() => { while (open.WaitOne()) ui.BeginInvoke(() => OpenDashboard(null)); }) { IsBackground = true }.Start();
        menu = BuildMenu();
        strip = new Strip(card, menu);
        tray = new TrayIcons(card, menu);
        var place = new System.Windows.Forms.Timer { Interval = 1000 }; // follows taskbar/explorer restarts
        place.Tick += (_, _) => strip.Place();
        place.Start();
        var hover = new System.Windows.Forms.Timer { Interval = 50 };
        hover.Tick += (_, _) => strip.CheckHover();
        hover.Start();
        var poll = new System.Windows.Forms.Timer { Interval = 20_000 }; // quick enough to follow a 2.4 GHz / Bluetooth switch
        poll.Tick += async (_, _) => await Update();
        poll.Start();
        _ = Update();
        if (!args.Contains(Shortcuts.Background)) OpenDashboard(null); // opened from the Start menu: show the window
        Application.Run();
        tray.Dispose();
    }

    static ContextMenuStrip BuildMenu()
    {
        var m = new ContextMenuStrip();
        m.Opening += (_, _) =>
        {
            card.Hide();
            m.Items.Clear();
            m.Items.Add(new ToolStripMenuItem("Open BatteryTray", null, (_, _) => OpenDashboard(null)) { Font = new Font(m.Font, FontStyle.Bold) });
            m.Items.Add(new ToolStripSeparator());
            var list = Settings.Sort(devices.Values);
            foreach (var d in list)
            {
                var dev = d;
                var item = new ToolStripMenuItem($"{d.Name}: {d.Pct}%{(d.Charging ? ", charging" : d.Asleep ? ", asleep" : "")} ({d.Via})");
                item.DropDownItems.Add(new ToolStripMenuItem("Show on the taskbar", null, (_, _) => MoveToTray(dev, false)) { Checked = !Settings.InTray(d.Key) });
                item.DropDownItems.Add(new ToolStripMenuItem("Hide in the tray (^)", null, (_, _) => MoveToTray(dev, true)) { Checked = Settings.InTray(d.Key) });
                item.DropDownItems.Add(new ToolStripSeparator());
                item.DropDownItems.Add(new ToolStripMenuItem(Card.LastCycleText(d)) { Enabled = false });
                item.DropDownItems.Add(new ToolStripMenuItem("Open in BatteryTray", null, (_, _) => OpenDashboard(dev)));
                m.Items.Add(item);
            }
            foreach (var qd in quiet) m.Items.Add(new ToolStripMenuItem($"{qd.Name}: connected, no battery level", null, (_, _) => OpenDashboard(null)));
            if (list.Count == 0 && quiet.Count == 0) m.Items.Add(new ToolStripMenuItem("No battery devices connected") { Enabled = false });
            m.Items.Add(new ToolStripSeparator());
            m.Items.Add(new ToolStripMenuItem("All devices in the tray (^)", null, (_, _) => SetTrayMode(!AllInTray)) { Checked = AllInTray });
            m.Items.Add(new ToolStripMenuItem("Start with Windows", null, (_, _) => Shortcuts.SetStartup(!Shortcuts.StartsWithWindows)) { Checked = Shortcuts.StartsWithWindows });
            if (list.Count > 0) m.Items.Add(new ToolStripMenuItem("Tip: drag a device along the strip to reorder it, or onto the ^ to hide it") { Enabled = false });
            m.Items.Add("Refresh", null, async (_, _) => await Update());
            m.Items.Add("Exit", null, (_, _) => { strip.Remove(); tray.Dispose(); Application.Exit(); });
        };
        return m;
    }

    public static void OpenDashboard(Device? dev) => dashboard.Open(dev);

    public static bool AllInTray => devices.Count > 0 && devices.Keys.All(Settings.InTray);

    // Every device (and new ones) in the notification area, or every device back on the strip.
    public static void SetTrayMode(bool all)
    {
        Settings.NewToTray = all;
        if (all) Settings.Tray.UnionWith(devices.Keys); else Settings.Tray.Clear();
        Settings.Save();
        card.Hide();
        Show();
    }

    // One device on the strip, or hidden in the notification area (behind the ^ arrow).
    public static void MoveToTray(Device d, bool hide)
    {
        if (hide) Settings.Tray.Add(d.Key); else Settings.Tray.Remove(d.Key);
        Settings.Save();
        card.Hide();
        Show();
    }

    public static void Refresh() => Show();

    static void Show()
    {
        var list = Settings.Sort(devices.Values);
        if (strip == null) return; // --snapshot: nothing on screen
        strip.Show(list.Where(d => !Settings.InTray(d.Key)).ToList());
        tray.Show(list.Where(d => Settings.InTray(d.Key)).ToList());
        if (dashboard.Visible) dashboard.Invalidate();
    }

    internal static async Task Update()
    {
        var dongle = await Task.Run(Readers.Dongle);
        var bt = await Readers.Bluetooth();
        // seconds since the last poll count as use while a device is awake/connected (capped: sleep gaps are not use)
        var nowUtc = DateTime.UtcNow;
        int since = (int)Math.Min(60, (nowUtc - lastPoll).TotalSeconds);
        lastPoll = nowUtc;
        Apply(dongle, bt, since, record: true);
        quiet = await Readers.ConnectedWithoutBattery(bt.Select(b => b.Address).Concat(devices.Values.Select(d => d.Address)).Where(a => a != ""));
        Show();
        await ReadSpecs(TimeSpan.FromMinutes(dashboard.Visible ? 1 : 30));
    }

    // Device details (read-only, from Windows' cache or the receiver), refreshed now and then. A device that
    // reports its own type over Bluetooth replaces the type guessed from its name.
    static async Task ReadSpecs(TimeSpan maxAge)
    {
        if (readingSpecs) return;
        readingSpecs = true;
        try
        {
            foreach (var d in devices.Values.ToList())
            {
                if (DateTime.UtcNow - d.SpecsAt < maxAge) continue;
                var specs = new List<(string, string)>();
                if (d.Key == "mouse")
                {
                    specs.AddRange(await Task.Run(Readers.ReceiverSpecs));
                    if (d.Address == "") d.Address = await Readers.PairedAddress(BtMouseName); // its Bluetooth side, if paired
                }
                var (bt, kind) = await Readers.BluetoothSpecs(d.Address);
                specs.AddRange(bt);
                if (kind is Kind k && d.Key != "mouse") { d.Kind = k; d.KindFromDevice = true; }
                if (d.Key == "mouse") d.KindFromDevice = true;
                d.Specs = specs;
                d.SpecsAt = DateTime.UtcNow;
            }
        }
        finally { readingSpecs = false; }
        Show();
    }

    // Folds one round of readings into the device list.
    static void Apply((int pct, bool online, bool charging)? dongle, List<Readers.Bt> bt, int since, bool record)
    {
        var seen = new HashSet<string>();
        var btMouse = bt.FirstOrDefault(b => b.Name == BtMouseName);
        if (dongle is { online: true } dg) Set("mouse", "Mouse", Kind.Mouse, "2.4 GHz", dg.pct, dg.charging, since, record, seen);
        else if (btMouse != null)
        {
            Set("mouse", "Mouse", Kind.Mouse, "Bluetooth", btMouse.Pct, false, since, record, seen);
            devices["mouse"].Address = btMouse.Address; // remembered for its details while it is on 2.4 GHz again
        }
        else if (dongle is { } asleep && (devices.ContainsKey("mouse") || asleep.pct > 0))
        {
            // receiver plugged in, mouse asleep: keep the last level (the receiver remembers it at start)
            var m = Get("mouse", "Mouse", Kind.Mouse);
            if (m.Pct == 0) { m.Pct = asleep.pct; m.Via = "2.4 GHz"; }
            m.Asleep = true;
            seen.Add("mouse");
        }
        foreach (var b in bt.Where(b => b != btMouse))
        {
            var name = Device.CleanName(b.Name);
            Set("bt-" + b.Address, name, Device.Guess(name, b.HandsFree), "Bluetooth", b.Pct, false, since, record, seen); // shortcut: connected counts as in use
            devices["bt-" + b.Address].Address = b.Address;
        }
        foreach (var gone in devices.Keys.Except(seen).ToList()) devices.Remove(gone); // disconnected: off the taskbar
    }

    static Device Get(string key, string name, Kind kind)
    {
        if (!devices.TryGetValue(key, out var d))
        {
            devices[key] = d = new Device { Key = key, Hist = new History(key), Name = name, Kind = kind };
            if (strip != null) Settings.Seen(key); // not for --snapshot
        }
        return d;
    }

    static void Set(string key, string name, Kind kind, string via, int pct, bool charging, int since, bool record, HashSet<string> seen)
    {
        var d = Get(key, name, kind);
        d.Name = name; d.Via = via;
        if (!d.KindFromDevice) d.Kind = kind; d.Pct = pct; d.Charging = charging; d.Asleep = false;
        if (record) { d.Hist.AddActive(since); d.Hist.Record(pct, charging); }
        seen.Add(key);
    }

    // --snapshot <folder>: reads the devices once (nothing recorded) and saves the strip and each card as PNGs at
    // 2x for the README, in dark and light.
    static void Snapshot(string dir)
    {
        ApplicationConfiguration.Initialize();
        Directory.CreateDirectory(dir);
        Apply(Readers.Dongle(), Readers.Bluetooth().GetAwaiter().GetResult(), 0, record: false);
        Settings.Load();
        var list = Settings.Sort(devices.Values);
        ReadSpecs(TimeSpan.Zero).GetAwaiter().GetResult();
        dashboard = new Dashboard { Devices = () => list };
        foreach (var light in new[] { false, true })
        {
            var theme = light ? "light" : "dark";
            using (var s = Strip.Draw(list, 2, light, out _)) Flatten(s, light).Save(Path.Combine(dir, $"strip-{theme}.png"), ImageFormat.Png);
            foreach (var d in list)
                using (var c = Card.Snapshot(d, 2, light)) c.Save(Path.Combine(dir, $"card-{d.Kind.ToString().ToLowerInvariant()}-{theme}.png"), ImageFormat.Png);
            foreach (var d in list)
            {
                dashboard.Select(d.Key);
                using (var probe = new Bitmap(1, 1)) using (var pg = Graphics.FromImage(probe)) dashboard.Draw(pg, 2, new Size(Dashboard.W * 2, Dashboard.H * 2), light);
                using var win = new Bitmap(Dashboard.W * 2, Math.Max(Dashboard.H * 2, (int)dashboard.ContentHeight)); // whole window, no scrolling
                using (var g = Graphics.FromImage(win)) dashboard.Draw(g, 2, win.Size, light);
                win.Save(Path.Combine(dir, $"window-{d.Kind.ToString().ToLowerInvariant()}-{theme}.png"), ImageFormat.Png);
            }
        }
        Console.WriteLine($"{list.Count} devices: " + string.Join(", ", list.Select(d => $"{d.Name} {d.Pct}%")));
    }

    // The strip on a taskbar-coloured plate, so the PNG reads on any page.
    static Bitmap Flatten(Bitmap strip, bool light)
    {
        int pad = 16;
        var b = new Bitmap(strip.Width + 2 * pad, strip.Height + pad, PixelFormat.Format32bppArgb);
        using var g = Graphics.FromImage(b);
        g.Clear(light ? Color.FromArgb(238, 238, 238) : Color.FromArgb(28, 28, 28));
        g.DrawImage(strip, pad, pad / 2);
        return b;
    }

    static void SelfTest()
    {
        // receiver replies captured on this PC on 2026-11-27 (mouse online, 80%, not charging; offline)
        if (Readers.Parse(Convert.FromHexString("0E20031314070E405080" + new string('0', 44))) != (80, true, false)) throw new Exception("online parse failed");
        if (Readers.Parse(Convert.FromHexString("0E2000000000000064" + "0C" + new string('0', 44))) != (100, false, false)) throw new Exception("offline parse failed");
        var now = DateTime.UtcNow;
        var h = new List<History.Point> { new(now.AddHours(-5), 95, false), new(now.AddHours(-4), 90, false), new(now, 70, false) };
        if (History.DrainPerHour(h) is not double r || Math.Abs(r - 5) > 0.01) throw new Exception("drain rate failed");
        h.Insert(2, new(now.AddMinutes(-10), 100, true)); // a charge splits the stretches; 10 min is too short to count
        if (History.DrainPerHour(h) is not double r2 || Math.Abs(r2 - 5) > 0.01) throw new Exception("drain across charge failed");
        if (History.DrainPerHour(new List<History.Point> { new(now.AddMinutes(-10), 80, false), new(now, 79, false) }) != null) throw new Exception("short stretch counted");
        // a full cycle: 100% -> 40% over 3 days with 12 h of use, then charged
        var cyc = new List<History.Point> { new(now.AddDays(-4), 100, false), new(now.AddDays(-3), 80, false, 4 * 3600),
            new(now.AddDays(-2), 60, false, 4 * 3600), new(now.AddDays(-1), 40, false, 4 * 3600), new(now.AddHours(-20), 45, true) };
        var (perUse, perHour) = History.Rates(cyc);
        if (perUse is not double u || Math.Abs(u - 5) > 0.01) throw new Exception($"use rate failed {perUse}"); // 60 % / 12 h
        if (perHour is not double ph || Math.Abs(ph - 60 / 72.0) > 0.01) throw new Exception($"clock rate failed {perHour}");
        if (History.LastFullCycle(cyc) is not { Drop: 60, UseHours: 12 } c || Math.Abs(c.Hours - 72) > 0.01) throw new Exception("full cycle failed");
        // noise: 85 -> 83 -> 85 -> 82 is one discharge of 3% over 3 h, not three charges
        var noisy = new List<History.Point> { new(now.AddHours(-3), 85, false), new(now.AddHours(-2), 83, false),
            new(now.AddHours(-1), 85, false), new(now, 82, false) };
        if (History.DrainPerHour(noisy) is not double n || Math.Abs(n - 1) > 0.01) throw new Exception($"noise failed {History.DrainPerHour(noisy)}");
        // steps: 100 -> 80 after 2 days, then stuck at 80 for 3 more: 20% per 48 h, not per 120 h
        var steps = new List<History.Point> { new(now.AddDays(-5), 100, false), new(now.AddDays(-3), 80, false), new(now, 80, false) };
        if (History.DrainPerHour(steps) is not double st || Math.Abs(st - 20 / 48.0) > 0.001) throw new Exception($"steps failed {History.DrainPerHour(steps)}");
        // levels flipping between two steps (earbuds in 10% steps): no charges, 10% used once
        var flip = new List<History.Point>();
        for (int i = 0; i < 6; i++) flip.Add(new(now.AddMinutes(-60 + i * 10), i % 2 == 0 ? 60 : 50, false));
        if (History.CountAll(flip) != (0, 10)) throw new Exception($"flip count failed {History.CountAll(flip)}");
        if (History.Stretches(flip).Count != 1) throw new Exception("flip split the discharge");
        // a real charge in 10% steps: 60 50 40 then 100 counts once; 1%-step device: 80 -> 79 -> 95 counts once
        var real = new List<History.Point> { new(now.AddHours(-3), 60, false), new(now.AddHours(-2), 50, false), new(now.AddHours(-1), 40, false), new(now, 100, false) };
        if (History.CountAll(real) != (1, 20)) throw new Exception($"step charge failed {History.CountAll(real)}");
        var fine = new List<History.Point> { new(now.AddHours(-2), 80, false), new(now.AddHours(-1), 79, false), new(now, 95, false) };
        if (History.CountAll(fine) != (1, 1)) throw new Exception($"fine charge failed {History.CountAll(fine)}");
        // device kinds and names from Bluetooth
        if (Device.Guess("BT5.0 KB", false) != Kind.Keyboard || Device.Guess("BT Mouse", false) != Kind.Mouse
            || Device.Guess("Pixel Buds Pro", false) != Kind.Headset || Device.Guess("Xbox Wireless Controller", false) != Kind.Gamepad
            || Device.Guess("MX Keys", false) != Kind.Keyboard || Device.Guess("Ultima atom 520 pro", true) != Kind.Headset
            || Device.Guess("Open Gear", false) != Kind.Other) throw new Exception("kind guess failed");
        if (Device.CleanName("Ultima atom 520 pro Hands-Free AG") != "Ultima atom 520 pro") throw new Exception("clean name failed");
        File.WriteAllText(Path.Combine(AppContext.BaseDirectory, "selftest.txt"), "self-test ok");
    }
}
