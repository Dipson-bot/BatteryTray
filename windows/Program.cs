// Taskbar strip "<mouse glyph> 80%" for a mouse on its HS6219 2.4 GHz receiver (32C2:0027), in the Windows 11
// taskbar style (Segoe Fluent Icons + Segoe UI Variable Text), placed left of the notification area as a child
// window of the taskbar, so other taskbar widgets make room for it.
// Receiver protocol: vendor collection FF0F:0001, output report 0E 20 (16 bytes) -> input 0E 20 ... (32 bytes),
// b[8] & 0x7F = mouse battery %, b[8] bit 7 = charging, b[9] bit 7 = mouse online. Checked on real hardware.
using System.Drawing;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.Runtime.InteropServices;
using Microsoft.Win32;
using Microsoft.Win32.SafeHandles;
using Windows.Devices.Enumeration;
using Windows.Devices.HumanInterfaceDevice;

static class Program
{
    const string BtMouseName = "BT Mouse";
    const string BattKey = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2"; // battery % Windows shows in Settings
    const string ConnKey = "{83DA6326-97A6-4088-9453-A1923F573B29} 15"; // device connected

    static Strip strip = null!;
    internal static int? lastPct;
    internal static bool Charging, Asleep;
    internal static string Via = "";
    static string status = "Mouse: not seen yet";
    static DateTime lastPoll = DateTime.UtcNow;

    [STAThread]
    static void Main(string[] args)
    {
        if (args.Contains("--test")) { SelfTest(); return; }
        using var single = new Mutex(true, "BatteryTray.Strip", out bool first);
        if (!first) return;
        ApplicationConfiguration.Initialize();
        Application.SetUnhandledExceptionMode(UnhandledExceptionMode.CatchException);
        Application.ThreadException += (_, e) => // log instead of a crash dialog behind the taskbar
            File.AppendAllText(Path.Combine(Path.GetTempPath(), "BatteryTray-errors.log"), $"{DateTime.Now}: {e.Exception}\n");
        strip = new Strip();
        var place = new System.Windows.Forms.Timer { Interval = 1000 }; // follows taskbar/explorer restarts
        place.Tick += (_, _) => strip.Place();
        place.Start();
        var hover = new System.Windows.Forms.Timer { Interval = 50 }; // the taskbar does not pass mouse moves on
        hover.Tick += (_, _) => strip.CheckHover();
        hover.Start();
        var poll = new System.Windows.Forms.Timer { Interval = 20_000 }; // quick enough to follow a 2.4 GHz / Bluetooth switch
        poll.Tick += async (_, _) => await Update();
        poll.Start();
        _ = Update();
        Application.Run();
    }

    internal static async Task Update()
    {
        var (pct, online, charging) = await Task.Run(QueryDongle);
        // seconds since the last poll count as use while the mouse is awake (capped: sleep/hibernate gaps are not use)
        var nowUtc = DateTime.UtcNow;
        int since = (int)Math.Min(60, (nowUtc - lastPoll).TotalSeconds);
        lastPoll = nowUtc;
        if (online) { History.AddActive(since); Set(pct, charging, "2.4 GHz receiver"); return; }
        var bt = await BtMouse();
        if (bt is int b) { History.AddActive(since); Set(b, false, "Bluetooth"); return; } // shortcut: connected counts as in use
        if (lastPct == null && pct > 0) { lastPct = pct; Via = "2.4 GHz receiver"; } // asleep at start: the dongle keeps the last level
        if (lastPct is int l) { Asleep = true; status = $"Mouse asleep, last {l}%"; strip.Show(l, Charging, true); }
    }

    static void Set(int pct, bool charging, string via)
    {
        lastPct = pct; Charging = charging; Asleep = false; Via = via;
        status = $"Mouse ({via}): {pct}%{(charging ? ", charging" : "")}";
        History.Record(pct, charging);
        // a companion taskbar battery widget, when running, already lists Bluetooth devices: hide ours then,
        // or the mouse appears twice
        strip.Hidden = via == "Bluetooth" && Companion.Running;
        strip.Show(pct, charging, false);
    }

    internal static string Status => status;

    static async Task<int?> BtMouse()
    {
        var all = await DeviceInformation.FindAllAsync("System.Devices.DeviceInstanceId:~<\"BTHLE\\DEV_\"",
            new[] { BattKey, ConnKey }, DeviceInformationKind.Device);
        foreach (var d in all)
            if (d.Name == BtMouseName && d.Properties.TryGetValue(BattKey, out var p) && p is byte pct
                && d.Properties.TryGetValue(ConnKey, out var c) && c is true)
                return pct;
        return null;
    }

    static (int pct, bool online, bool charging) QueryDongle()
    {
        try
        {
            var sel = HidDevice.GetDeviceSelector(0xFF0F, 0x0001, 0x32C2, 0x0027);
            var dev = DeviceInformation.FindAllAsync(sel).AsTask().Result.FirstOrDefault();
            if (dev == null) return (0, false, false);
            using var h = Native.CreateFile(dev.Id, 0xC0000000, 3, IntPtr.Zero, 3, 0x40000000, IntPtr.Zero);
            if (h.IsInvalid) return (0, false, false);
            using var fs = new FileStream(h, FileAccess.ReadWrite, 32, true);
            var tx = new byte[16]; tx[0] = 0x0E; tx[1] = 0x20;
            // WriteFile got no reply in testing; the SET_REPORT path (HidD_SetOutputReport) does.
            if (!Native.HidD_SetOutputReport(h, tx, tx.Length)) return (0, false, false);
            for (int i = 0; i < 5; i++)
            {
                var rx = new byte[32];
                var t = fs.ReadAsync(rx, 0, 32);
                if (!t.Wait(1000)) break;
                if (t.Result == 32 && rx[0] == 0x0E && rx[1] == 0x20) return Parse(rx);
            }
        }
        catch { } // dongle unplugged mid-query: treat as offline
        return (0, false, false);
    }

    static (int pct, bool online, bool charging) Parse(byte[] b) => (b[8] & 0x7F, (b[9] & 0x80) != 0, (b[8] & 0x80) != 0);

    static void SelfTest()
    {
        // reply captured on this PC on 2026-11-27 (mouse online, 80%, not charging)
        if (Parse(Convert.FromHexString("0E20031314070E405080" + new string('0', 44))) != (80, true, false)) throw new Exception("online parse failed");
        if (Parse(Convert.FromHexString("0E2000000000000064" + "0C" + new string('0', 44))) != (100, false, false)) throw new Exception("offline parse failed");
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
        File.WriteAllText(Path.Combine(AppContext.BaseDirectory, "selftest.txt"), "self-test ok");
    }
}

// Layered child window of Shell_TrayWnd with per-pixel alpha, like other taskbar meters.
sealed class Strip : NativeWindow
{
    int? pct; bool charging, asleep;
    public bool Hidden;
    IntPtr taskbar;
    Size size;
    readonly ContextMenuStrip menu = new();
    readonly Card card = new();

    public Strip()
    {
        menu.Items.Add(new ToolStripMenuItem { Enabled = false });
        menu.Items.Add(new ToolStripMenuItem { Enabled = false });
        menu.Items.Add("Refresh", null, async (_, _) => await Program.Update());
        menu.Items.Add("Exit", null, (_, _) => { DestroyHandle(); Application.Exit(); });
        menu.Opening += (_, _) =>
        {
            menu.Items[0].Text = Program.Status;
            var c = History.LastFullCycle(History.Points);
            menu.Items[1].Text = c == null ? "Last full charge: not measured yet (charge to 100%, then use it)"
                : $"Last full charge: {c.From.Pct}% → {c.To.Pct}% in {c.Hours / 24:0.#} days" + (c.UseHours > 0 ? $", {c.UseHours:0} h of use" : "");
        };
    }

    public void Show(int p, bool chg, bool sleep) { pct = p; charging = chg; asleep = sleep; Render(); if (card.Visible) card.Invalidate(); }

    void EnsureWindow()
    {
        var bar = Native.FindWindow("Shell_TrayWnd", null);
        if (bar == IntPtr.Zero) return;
        if (Handle != IntPtr.Zero && bar == taskbar && Native.IsWindow(Handle)) return;
        if (Handle != IntPtr.Zero) ReleaseHandle(); // old explorer is gone, and its children with it
        taskbar = bar;
        CreateHandle(new CreateParams
        {
            Parent = bar,
            Style = unchecked((int)0x54000000), // WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS
            ExStyle = 0x00080000 | 0x08000000,  // WS_EX_LAYERED | WS_EX_NOACTIVATE
        });
    }

    float Scale => Native.GetDpiForWindow(taskbar) / 96f;

    void Render()
    {
        EnsureWindow();
        if (Handle == IntPtr.Zero || pct is not int p) return;
        float s = Scale;
        bool light = Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme", 0) is 1;
        var fg = p <= 15 ? (light ? Color.FromArgb(196, 43, 28) : Color.FromArgb(255, 99, 97)) : light ? Color.Black : Color.White;
        fg = Color.FromArgb(asleep ? 120 : 255, fg);
        using var icons = new Font("Segoe Fluent Icons", 16 * s, GraphicsUnit.Pixel);
        using var bolt = new Font("Segoe Fluent Icons", 11 * s, GraphicsUnit.Pixel);
        using var text = new Font("Segoe UI Variable Text", 13 * s, GraphicsUnit.Pixel);
        string label = p + "%";
        var fmt = StringFormat.GenericTypographic;
        using var measure = new Bitmap(1, 1);
        using var mg = Graphics.FromImage(measure);
        var iw = mg.MeasureString("", icons, 1000, fmt).Width;
        var tw = mg.MeasureString(label, text, 1000, fmt).Width;
        var bw = charging ? mg.MeasureString("", bolt, 1000, fmt).Width + 2 * s : 0;
        int pad = (int)(6 * s), gap = (int)(5 * s);
        size = new Size((int)Math.Ceiling(pad + iw + gap + tw + bw + pad), (int)(32 * s));

        using var bmp = new Bitmap(size.Width, size.Height, PixelFormat.Format32bppPArgb);
        using (var g = Graphics.FromImage(bmp))
        {
            g.Clear(Color.FromArgb(1, 0, 0, 0)); // almost invisible, but keeps the whole strip right-clickable
            g.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
            using var b = new SolidBrush(fg);
            float cy = size.Height / 2f;
            g.DrawString("", icons, b, pad, cy - icons.Height / 2f, fmt);
            g.DrawString(label, text, b, pad + iw + gap, cy - text.Height / 2f, fmt);
            if (charging) g.DrawString("", bolt, b, pad + iw + gap + tw + 2 * s, cy - bolt.Height / 2f, fmt);
        }
        var hbmp = bmp.GetHbitmap(Color.FromArgb(0));
        var screen = Native.GetDC(IntPtr.Zero);
        var mem = Native.CreateCompatibleDC(screen);
        var old = Native.SelectObject(mem, hbmp);
        var sz = new Native.SIZE { cx = size.Width, cy = size.Height };
        var src = new Native.POINT();
        var blend = new Native.BLENDFUNCTION { BlendOp = 0, SourceConstantAlpha = 255, AlphaFormat = 1 };
        Native.UpdateLayeredWindow(Handle, screen, IntPtr.Zero, ref sz, mem, ref src, 0, ref blend, 2);
        Native.SelectObject(mem, old); Native.DeleteObject(hbmp); Native.DeleteDC(mem); Native.ReleaseDC(IntPtr.Zero, screen);
        Place();
    }

    public void Place()
    {
        var before = taskbar;
        EnsureWindow();
        if (Handle == IntPtr.Zero) return;
        if (taskbar != before) { Render(); return; } // new window after an explorer restart: draw it again
        var tray = Native.FindWindowEx(taskbar, IntPtr.Zero, "TrayNotifyWnd", null);
        if (tray == IntPtr.Zero || !Native.GetWindowRect(tray, out var tr)) return;
        Native.GetClientRect(taskbar, out var client);
        var pt = new Native.POINT { x = tr.left, y = tr.top };
        Native.ScreenToClient(taskbar, ref pt);
        int x = pt.x - size.Width - (int)(2 * Scale), y = (client.bottom - size.Height) / 2;
        // HWND_TOP: new children land under the taskbar's XAML layer, which would hide the strip
        if (Hidden) card.Hide();
        Native.SetWindowPos(Handle, IntPtr.Zero, x, y, size.Width, size.Height, 0x0010 | (Hidden ? 0x0080u : 0x0040u)); // NOACTIVATE | HIDE/SHOWWINDOW
    }

    public void CheckHover()
    {
        if (Handle == IntPtr.Zero || Hidden || card.Visible || menu.Visible || !Native.GetWindowRect(Handle, out var r)) return;
        var rect = Rectangle.FromLTRB(r.left, r.top, r.right, r.bottom);
        if (!rect.Contains(Cursor.Position)) return;
        // the companion widget's hover card still open (it fades out): wait, so the two cards never overlap
        if (Companion.CardOpen) return;
        card.ShowAt(rect);
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == 0x0205) { card.Hide(); menu.Show(Cursor.Position); return; } // WM_RBUTTONUP
        base.WndProc(ref m);
    }
}

// Optional companion taskbar widget, named in %LOCALAPPDATA%\BatteryTray\companion.txt:
// line 1 = window class that exists while it runs, line 2 = window class of its hover card. No file: no companion.
static class Companion
{
    static readonly string[] Classes = Load();
    static string[] Load()
    {
        try { return File.ReadAllLines(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "BatteryTray", "companion.txt")).Select(l => l.Trim()).ToArray(); }
        catch { return Array.Empty<string>(); }
    }
    public static bool Running => Classes.Length > 0 && Classes[0] != "" && Native.FindWindow(Classes[0], null) != IntPtr.Zero;
    public static bool CardOpen
    {
        get
        {
            if (Classes.Length < 2 || Classes[1] == "") return false;
            var h = Native.FindWindow(Classes[1], null);
            return h != IntPtr.Zero && Native.IsWindowVisible(h);
        }
    }
}

static class Native
{
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int x, y; }
    [StructLayout(LayoutKind.Sequential)] public struct SIZE { public int cx, cy; }
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int left, top, right, bottom; }
    [StructLayout(LayoutKind.Sequential, Pack = 1)] public struct BLENDFUNCTION { public byte BlendOp, BlendFlags, SourceConstantAlpha, AlphaFormat; }

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern SafeFileHandle CreateFile(string n, uint a, uint s, IntPtr sa, uint c, uint f, IntPtr t);
    [DllImport("hid.dll")] public static extern bool HidD_SetOutputReport(SafeFileHandle h, byte[] b, int l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string? w);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr p, IntPtr a, string c, string? w);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool ScreenToClient(IntPtr h, ref POINT p);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int hh, uint f);
    [DllImport("user32.dll")] public static extern bool UpdateLayeredWindow(IntPtr h, IntPtr dst, IntPtr pos, ref SIZE size, IntPtr src, ref POINT srcPos, int key, ref BLENDFUNCTION blend, int flags);
    [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr h);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr h, IntPtr dc);
    [DllImport("gdi32.dll")] public static extern IntPtr CreateCompatibleDC(IntPtr dc);
    [DllImport("gdi32.dll")] public static extern bool DeleteDC(IntPtr dc);
    [DllImport("gdi32.dll")] public static extern IntPtr SelectObject(IntPtr dc, IntPtr o);
    [DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr o);
}
