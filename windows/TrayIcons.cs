using System.Drawing;
using System.Drawing.Text;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;

// Optional mode: one notification-area icon per device. Each icon has a fixed GUID made from the device and the
// app's path, so Windows remembers where the user dragged it (on the taskbar or behind the ^ arrow) across
// sleeps, reconnects and restarts. Hover shows the device's card at the icon, click opens the window.
sealed class TrayIcons : NativeWindow, IDisposable
{
    const int Callback = 0x8000 + 77;                 // WM_APP + 77: messages from the icons
    static readonly int TaskbarCreated = RegisterWindowMessage("TaskbarCreated");
    readonly Dictionary<string, (uint id, Guid guid, bool useGuid)> shown = new();
    readonly Card card;
    readonly ContextMenuStrip menu;
    List<Device> devices = new();

    public TrayIcons(Card card, ContextMenuStrip menu)
    {
        this.card = card;
        this.menu = menu;
        CreateHandle(new CreateParams()); // hidden window that receives the icons' messages
    }

    public void Show(List<Device> list)
    {
        devices = list;
        foreach (var key in shown.Keys.Except(list.Select(d => d.Key)).ToList()) Delete(key); // disconnected
        foreach (var d in list) AddOrUpdate(d);
        if (card.Visible) card.Invalidate();
    }

    // Stable per device and per install folder: a GUID bound to another path would be refused by Windows.
    static Guid GuidFor(string key) =>
        new(MD5.HashData(Encoding.UTF8.GetBytes("BatteryTray|" + key + "|" + Environment.ProcessPath!.ToLowerInvariant())));

    static uint IdFor(string key) => (BitConverter.ToUInt32(MD5.HashData(Encoding.UTF8.GetBytes(key)), 0) & 0x7FFF) + 1; // 16 bits: the callback carries only those

    void AddOrUpdate(Device d)
    {
        var tip = $"{d.Name}: {d.Pct}%{(d.Charging ? ", charging" : d.Asleep ? ", asleep" : "")}";
        using var icon = Render(d);
        var data = new NOTIFYICONDATA
        {
            cbSize = (uint)Marshal.SizeOf<NOTIFYICONDATA>(),
            hWnd = Handle,
            uID = IdFor(d.Key),
            uFlags = 0x1 | 0x2 | 0x4 | 0x20, // MESSAGE | ICON | TIP | GUID (no SHOWTIP: hover opens our card instead)
            uCallbackMessage = Callback,
            hIcon = icon.Handle,
            szTip = tip.Length > 127 ? tip[..127] : tip,
            uVersion = 4,
            guidItem = GuidFor(d.Key),
        };
        if (shown.TryGetValue(d.Key, out var s))
        {
            if (!s.useGuid) data.uFlags &= ~0x20u;
            Shell_NotifyIcon(1, ref data); // NIM_MODIFY
            return;
        }
        bool useGuid = Shell_NotifyIcon(0, ref data); // NIM_ADD
        if (!useGuid)
        {
            // GUID refused (e.g. left over from a copy in another folder): fall back to the plain id
            data.uFlags &= ~0x20u;
            if (!Shell_NotifyIcon(0, ref data)) return;
        }
        Shell_NotifyIcon(4, ref data); // NIM_SETVERSION 4: hover/click/menu events with coordinates
        shown[d.Key] = (data.uID, data.guidItem, useGuid);
    }

    void Delete(string key)
    {
        if (!shown.Remove(key, out var s)) return;
        var data = Ident(s);
        Shell_NotifyIcon(2, ref data); // NIM_DELETE: the GUID keeps its place for when the device is back
    }

    NOTIFYICONDATA Ident((uint id, Guid guid, bool useGuid) s) => new()
    {
        cbSize = (uint)Marshal.SizeOf<NOTIFYICONDATA>(), hWnd = Handle, uID = s.id, uFlags = s.useGuid ? 0x20u : 0, guidItem = s.guid,
    };

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == TaskbarCreated) // explorer restarted: its notification area is empty again
        {
            shown.Clear();
            foreach (var d in devices) AddOrUpdate(d);
            return;
        }
        if (m.Msg == Callback)
        {
            int ev = (int)((long)m.LParam & 0xFFFF);
            uint id = (uint)(((long)m.LParam >> 16) & 0xFFFF);
            var hit = shown.FirstOrDefault(s => (s.Value.id & 0xFFFF) == id);
            var dev = devices.FirstOrDefault(x => x.Key == hit.Key);
            switch (ev)
            {
                case 0x406 or 0x200: // NIN_POPUPOPEN, or WM_MOUSEMOVE (the hidden-icons panel may not send the first)
                    if (dev != null && !menu.Visible && !(card.Visible && card.Dev == dev))
                    {
                        // the icon's own rectangle, or a box around the cursor when Windows does not give it
                        int half = (int)(14 * Native.GetDpiForSystem() / 96f);
                        var c = Cursor.Position;
                        var r = IconRect(hit.Value) is { Width: > 0 } ir && ir.Contains(c) ? ir : new Rectangle(c.X - half, c.Y - half, 2 * half, 2 * half);
                        card.ShowFor(dev, r, r);
                    }
                    break;
                case 0x400 or 0x401: // NIN_SELECT / NIN_KEYSELECT: click
                    card.Hide();
                    Program.OpenDashboard(dev);
                    break;
                case 0x7B: // WM_CONTEXTMENU
                    card.Hide();
                    SetForegroundWindow(Handle); // so the menu closes when clicking elsewhere
                    menu.Show(Cursor.Position);
                    break;
            }
            return;
        }
        base.WndProc(ref m);
    }

    Rectangle? IconRect((uint id, Guid guid, bool useGuid) s)
    {
        var ident = new NOTIFYICONIDENTIFIER
        {
            cbSize = (uint)Marshal.SizeOf<NOTIFYICONIDENTIFIER>(), hWnd = s.useGuid ? IntPtr.Zero : Handle,
            uID = s.useGuid ? 0 : s.id, guidItem = s.useGuid ? s.guid : Guid.Empty,
        };
        return Shell_NotifyIconGetRect(ref ident, out var r) == 0 ? Rectangle.FromLTRB(r.left, r.top, r.right, r.bottom) : null;
    }

    // The level as a number filling a small icon: white or black like the taskbar, red when low, grey asleep.
    static Icon Render(Device d)
    {
        int size = (int)(16 * Native.GetDpiForSystem() / 96f);
        bool light = Strip.Light;
        using var bmp = new Bitmap(size, size);
        using (var g = Graphics.FromImage(bmp))
        {
            g.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
            var text = d.Pct >= 100 ? "F" : d.Pct.ToString();
            var color = d.Pct <= Card.Low && !d.Charging ? Card.LowColor(light) : light ? Color.Black : Color.White;
            if (d.Asleep) color = Color.FromArgb(150, color);
            if (d.Charging) color = light ? Color.FromArgb(0, 95, 184) : Color.FromArgb(96, 205, 255);
            using var font = new Font("Segoe UI Variable Text", size * (text.Length > 1 ? 0.72f : 0.9f), FontStyle.Bold, GraphicsUnit.Pixel);
            using var b = new SolidBrush(color);
            var fmt = StringFormat.GenericTypographic;
            var sz = g.MeasureString(text, font, 1000, fmt);
            g.DrawString(text, font, b, (size - sz.Width) / 2, (size - sz.Height) / 2, fmt);
            // a thin bar under the number, as long as the level, so several icons are told apart at a glance
            using var bar = new SolidBrush(Color.FromArgb(d.Asleep ? 120 : 255, color));
            g.FillRectangle(bar, 1, size - Math.Max(2, size / 10), (size - 2) * Math.Clamp(d.Pct, 5, 100) / 100f, Math.Max(2, size / 10));
        }
        var h = bmp.GetHicon();
        var icon = (Icon)Icon.FromHandle(h).Clone();
        Native.DestroyIcon(h);
        return icon;
    }

    public void Dispose()
    {
        foreach (var key in shown.Keys.ToList()) Delete(key);
        DestroyHandle();
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct NOTIFYICONDATA
    {
        public uint cbSize;
        public IntPtr hWnd;
        public uint uID, uFlags, uCallbackMessage;
        public IntPtr hIcon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string szTip;
        public uint dwState, dwStateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string szInfo;
        public uint uVersion;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string szInfoTitle;
        public uint dwInfoFlags;
        public Guid guidItem;
        public IntPtr hBalloonIcon;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct NOTIFYICONIDENTIFIER { public uint cbSize; public IntPtr hWnd; public uint uID; public Guid guidItem; }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] static extern bool Shell_NotifyIcon(uint msg, ref NOTIFYICONDATA data);
    [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref NOTIFYICONIDENTIFIER id, out Native.RECT r);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int RegisterWindowMessage(string s);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
}
