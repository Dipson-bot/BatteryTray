using System.Drawing;
using System.Drawing.Text;

// Optional mode: one notification-area icon per device. Windows lets the user drag these between the taskbar and
// the hidden-icons area (the ^ arrow); hovering one shows the same card as the strip.
sealed class TrayIcons : IDisposable
{
    readonly Dictionary<string, NotifyIcon> icons = new();
    readonly Card card;
    readonly ContextMenuStrip menu;
    List<Device> devices = new();

    public TrayIcons(Card card, ContextMenuStrip menu) { this.card = card; this.menu = menu; }

    public void Show(List<Device> list)
    {
        devices = list;
        foreach (var key in icons.Keys.Except(list.Select(d => d.Key)).ToList())
        {
            icons[key].Visible = false;
            icons[key].Dispose();
            icons.Remove(key);
        }
        foreach (var d in list)
        {
            if (!icons.TryGetValue(d.Key, out var ni))
            {
                ni = new NotifyIcon { ContextMenuStrip = menu };
                var key = d.Key;
                ni.MouseMove += (_, _) => Hover(key);
                ni.MouseClick += (_, e) => { if (e.Button == MouseButtons.Left) { card.Hide(); Program.OpenDashboard(devices.FirstOrDefault(x => x.Key == key)); } };
                icons[key] = ni;
            }
            var old = ni.Icon;
            ni.Icon = Render(d);
            old?.Dispose();
            var tip = $"{d.Name}: {d.Pct}%{(d.Charging ? ", charging" : d.Asleep ? ", asleep" : "")}";
            ni.Text = tip.Length > 127 ? tip[..127] : tip;
            ni.Visible = true;
        }
        if (card.Visible) card.Invalidate();
    }

    void Hover(string key)
    {
        var d = devices.FirstOrDefault(x => x.Key == key);
        if (d == null || menu.Visible || (card.Visible && card.Dev == d)) return;
        // the icon's own rectangle is not exposed; a box around the cursor stands in for it
        int half = (int)(14 * Native.GetDpiForSystem() / 96f);
        var c = Cursor.Position;
        var box = new Rectangle(c.X - half, c.Y - half, 2 * half, 2 * half);
        card.ShowFor(d, box, box);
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
            // a thin bar under the number in the device's colour, so several icons are told apart at a glance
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
        foreach (var ni in icons.Values) { ni.Visible = false; ni.Dispose(); }
        icons.Clear();
    }
}
