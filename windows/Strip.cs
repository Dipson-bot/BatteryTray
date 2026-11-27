using System.Drawing;
using System.Drawing.Imaging;
using System.Drawing.Text;
using Microsoft.Win32;

// Taskbar strip "<icon> 80%  <icon> 83%" next to the notification area: a layered child window of the taskbar
// (Shell_TrayWnd) with per-pixel alpha, in the Windows 11 taskbar style, so other taskbar widgets make room for it.
sealed class Strip : NativeWindow
{
    List<Device> devices = new();
    List<(Device dev, int x, int w)> items = new();
    IntPtr taskbar;
    Size size;
    readonly ContextMenuStrip menu;
    readonly Card card;
    Device? dragging; // device being dragged to a new place (left button held)
    bool moved, wasDown;

    public Strip(Card card, ContextMenuStrip menu) { this.card = card; this.menu = menu; }

    public void Show(List<Device> list)
    {
        if (dragging != null) return; // keep the user's drag; the next poll redraws
        devices = list;
        Render();
        if (card.Visible) card.Invalidate();
    }

    public void Remove()
    {
        devices = new();
        if (Handle != IntPtr.Zero) DestroyHandle();
        taskbar = IntPtr.Zero;
        size = Size.Empty;
    }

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
    public static bool Light => Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme", 0) is 1;

    // Draws the strip; also used for README screenshots. items = each device's x and width in the bitmap.
    public static Bitmap Draw(IReadOnlyList<Device> devs, float s, bool light, out List<(Device dev, int x, int w)> items)
    {
        items = new();
        var fmt = StringFormat.GenericTypographic;
        using var icons = new Font("Segoe Fluent Icons", 16 * s, GraphicsUnit.Pixel);
        using var bolt = new Font("Segoe Fluent Icons", 11 * s, GraphicsUnit.Pixel);
        using var text = new Font("Segoe UI Variable Text", 13 * s, GraphicsUnit.Pixel);
        int pad = (int)(6 * s), gap = (int)(5 * s), between = (int)(14 * s);
        var widths = new List<(float iw, float tw, float bw)>();
        using (var mb = new Bitmap(1, 1))
        using (var mg = Graphics.FromImage(mb))
            foreach (var d in devs)
                widths.Add((mg.MeasureString(d.Glyph, icons, 1000, fmt).Width, mg.MeasureString(d.Pct + "%", text, 1000, fmt).Width,
                    d.Charging ? mg.MeasureString("", bolt, 1000, fmt).Width + 2 * s : 0));
        int x = pad;
        foreach (var (d, w) in devs.Zip(widths))
        {
            int iw = (int)Math.Ceiling(w.iw + gap + w.tw + w.bw);
            items.Add((d, x, iw));
            x += iw + between;
        }
        var bmp = new Bitmap(Math.Max(1, x - between + pad), (int)(32 * s), PixelFormat.Format32bppPArgb);
        using var g = Graphics.FromImage(bmp);
        g.Clear(Color.FromArgb(1, 0, 0, 0)); // almost invisible, but keeps the whole strip hoverable and right-clickable
        g.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
        float cy = bmp.Height / 2f;
        foreach (var ((d, ix, _), w) in items.Zip(widths))
        {
            var fg = d.Pct <= Card.Low && !d.Charging ? Card.LowColor(light) : light ? Color.Black : Color.White;
            using var b = new SolidBrush(Color.FromArgb(d.Asleep ? 120 : 255, fg));
            g.DrawString(d.Glyph, icons, b, ix, cy - icons.Height / 2f, fmt);
            g.DrawString(d.Pct + "%", text, b, ix + w.iw + gap, cy - text.Height / 2f, fmt);
            if (d.Charging) g.DrawString("", bolt, b, ix + w.iw + gap + w.tw + 2 * s, cy - bolt.Height / 2f, fmt);
        }
        return bmp;
    }

    void Render()
    {
        EnsureWindow();
        if (Handle == IntPtr.Zero) return;
        if (devices.Count == 0) { card.Hide(); Native.ShowWindow(Handle, 0); size = Size.Empty; return; }
        using var bmp = Draw(devices, Scale, Light, out items);
        size = bmp.Size;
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
        if (size.IsEmpty) return;
        var tray = Native.FindWindowEx(taskbar, IntPtr.Zero, "TrayNotifyWnd", null);
        if (tray == IntPtr.Zero || !Native.GetWindowRect(tray, out var tr)) return;
        Native.GetClientRect(taskbar, out var client);
        var pt = new Native.POINT { x = tr.left, y = tr.top };
        Native.ScreenToClient(taskbar, ref pt);
        int x = pt.x - size.Width - (int)(2 * Scale), y = (client.bottom - size.Height) / 2;
        // HWND_TOP: new children land under the taskbar's XAML layer, which would hide the strip
        Native.SetWindowPos(Handle, IntPtr.Zero, x, y, size.Width, size.Height, 0x0010 | 0x0040); // NOACTIVATE | SHOWWINDOW
    }

    // The taskbar does not pass mouse moves on, so hover and dragging are a cursor check (every 50 ms).
    public void CheckHover()
    {
        if (Handle == IntPtr.Zero || size.IsEmpty || menu.Visible || !Native.GetWindowRect(Handle, out var r)) return;
        var strip = Rectangle.FromLTRB(r.left, r.top, r.right, r.bottom);
        var c = Cursor.Position;
        bool down = (Native.GetAsyncKeyState(Native.GetSystemMetrics(23) != 0 ? 0x02 : 0x01) & 0x8000) != 0; // left button (or right when swapped)
        bool pressed = down && !wasDown; // a drag starts only with a press over the strip, not one carried in
        wasDown = down;
        if (dragging != null)
        {
            if (down) { DragTo(c.X - strip.Left); return; }
            var clicked = dragging;
            dragging = null;
            if (moved) Settings.Remember(devices); // dropped: keep this order
            else Program.OpenDashboard(clicked);   // a click without moving opens the window on that device
            return;
        }
        if (!strip.Contains(c)) return; // the card hides itself once the cursor leaves the strip
        var hit = ItemAt(c.X - strip.Left);
        if (hit == null) return;
        if (pressed) { dragging = hit; moved = false; card.Hide(); return; }
        if (down) return;
        var (dev, x, w) = items.First(i => i.dev == hit);
        if (!card.Visible || card.Dev != dev) card.ShowFor(dev, new Rectangle(strip.Left + x, strip.Top, w, strip.Height), strip);
    }

    Device? ItemAt(int x)
    {
        int half = (int)(7 * Scale); // half the gap between items belongs to each neighbour
        return items.FirstOrDefault(i => x >= i.x - half && x < i.x + i.w + half).dev;
    }

    // Moves the dragged device to the slot under the cursor, redrawing as it goes.
    void DragTo(int x)
    {
        if (dragging == null) return;
        int from = devices.IndexOf(dragging);
        int to = items.Count(i => i.dev != dragging && x > i.x + i.w / 2);
        if (from < 0 || to == from) return;
        devices.RemoveAt(from);
        devices.Insert(Math.Min(to, devices.Count), dragging);
        moved = true;
        Render();
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == 0x0205 && dragging == null) { card.Hide(); menu.Show(Cursor.Position); return; } // WM_RBUTTONUP
        base.WndProc(ref m);
    }
}
