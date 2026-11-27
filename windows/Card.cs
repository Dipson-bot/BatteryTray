using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.Runtime.InteropServices;

// Hover card for one device: icon tile, name and state, level, segmented bar, "time left" and "full charge"
// tiles, 12 h history with a 12 h forecast, and the last measured full charge.
sealed class Card : Form
{
    public const int Low = 15;
    public const int W = 328, H = 326;
    readonly System.Windows.Forms.Timer watch = new() { Interval = 50 };
    Rectangle anchor;
    public Device? Dev { get; private set; }

    public Card()
    {
        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = false;
        TopMost = true;
        StartPosition = FormStartPosition.Manual;
        DoubleBuffered = true;
        watch.Tick += (_, _) =>
        {
            // only while over the strip itself, so it never lingers over other taskbar widgets
            if (!anchor.Contains(Cursor.Position)) { watch.Stop(); Hide(); }
        };
    }

    protected override bool ShowWithoutActivation => true;
    protected override CreateParams CreateParams
    {
        get { var cp = base.CreateParams; cp.ExStyle |= 0x08000000 | 0x80; return cp; } // NOACTIVATE | TOOLWINDOW
    }

    float S => DeviceDpi / 96f;

    public void ShowFor(Device dev, Rectangle item, Rectangle strip)
    {
        Dev = dev;
        anchor = strip;
        var area = Screen.FromRectangle(strip).WorkingArea;
        Size = new Size((int)(W * S), (int)(H * S));
        int x = Math.Clamp(item.Left + item.Width / 2 - Width / 2, area.Left + (int)(8 * S), area.Right - Width - (int)(8 * S));
        // above the taskbar, or above the icon when it sits higher up (hidden-icons flyout)
        Location = new Point(x, Math.Max(area.Top, Math.Min(area.Bottom, item.Top) - Height - (int)(10 * S)));
        bool light = Strip.Light;
        BackColor = Back(light);
        int round = 2, border = light ? 0x00E0E0E0 : 0x00424242;
        DwmSetWindowAttribute(Handle, 33, ref round, 4);  // DWMWA_WINDOW_CORNER_PREFERENCE = round
        DwmSetWindowAttribute(Handle, 34, ref border, 4); // DWMWA_BORDER_COLOR
        Invalidate();
        if (!Visible) Show();
        watch.Start();
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        if (Dev != null) DrawCard(e.Graphics, Dev, S, Strip.Light);
    }

    public static Color Back(bool light) => light ? Color.FromArgb(250, 250, 250) : Color.FromArgb(32, 32, 32);
    public static Color LowColor(bool light) => light ? Color.FromArgb(196, 43, 28) : Color.FromArgb(255, 99, 97);

    // Card as a picture with rounded corners, for README screenshots.
    public static Bitmap Snapshot(Device d, float s, bool light)
    {
        int w = (int)(W * s), h = (int)(H * s);
        var bmp = new Bitmap(w, h, PixelFormat.Format32bppArgb);
        using var g = Graphics.FromImage(bmp);
        g.SmoothingMode = SmoothingMode.AntiAlias;
        using (var path = Round(0.5f, 0.5f, w - 1, h - 1, 8 * s))
        {
            using var bg = new SolidBrush(Back(light));
            g.FillPath(bg, path);
            using var edge = new Pen(light ? Color.FromArgb(224, 224, 224) : Color.FromArgb(66, 66, 66));
            g.DrawPath(edge, path);
            g.SetClip(path);
        }
        DrawCard(g, d, s, light);
        return bmp;
    }

    static void DrawCard(Graphics g, Device d, float s, bool light)
    {
        float P(float v) => v * s;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
        Color fg = light ? Color.FromArgb(26, 26, 26) : Color.White;
        Color dim = light ? Color.FromArgb(100, 100, 100) : Color.FromArgb(160, 160, 160);
        Color tile = light ? Color.FromArgb(238, 238, 238) : Color.FromArgb(44, 44, 44);
        Color faint = light ? Color.FromArgb(215, 215, 215) : Color.FromArgb(70, 70, 70);
        Color ok = light ? Color.FromArgb(16, 124, 16) : Color.FromArgb(108, 203, 95);
        Color charge = light ? Color.FromArgb(0, 95, 184) : Color.FromArgb(96, 205, 255);
        Color accent = d.Charging ? charge : d.Pct <= Low ? LowColor(light) : ok;
        var fmt = StringFormat.GenericTypographic;
        int pct = d.Pct;
        float pad = P(18), w = W * s - 2 * pad, y = pad;

        using var glyph = new Font("Segoe Fluent Icons", 20 * s, GraphicsUnit.Pixel);
        using var name = new Font("Segoe UI Variable Text", 15 * s, FontStyle.Bold, GraphicsUnit.Pixel);
        using var big = new Font("Segoe UI Variable Display", 30 * s, FontStyle.Bold, GraphicsUnit.Pixel);
        using var value = new Font("Segoe UI Variable Text", 15 * s, FontStyle.Bold, GraphicsUnit.Pixel);
        using var small = new Font("Segoe UI Variable Text", 12 * s, GraphicsUnit.Pixel);
        using var tiny = new Font("Segoe UI Variable Text", 10 * s, FontStyle.Bold, GraphicsUnit.Pixel);
        using var fgB = new SolidBrush(fg);
        using var dimB = new SolidBrush(dim);
        using var accB = new SolidBrush(accent);

        // Header: tinted icon tile, name, connection and state; level on the right.
        using (var tint = new SolidBrush(Color.FromArgb(light ? 40 : 56, accent)))
        using (var tilePath = Round(pad, y, P(40), P(40), P(10))) g.FillPath(tint, tilePath);
        var gs = g.MeasureString(d.Glyph, glyph, 1000, fmt);
        g.DrawString(d.Glyph, glyph, accB, pad + (P(40) - gs.Width) / 2, y + (P(40) - gs.Height) / 2, fmt);
        var level = pct + "%";
        var ls = g.MeasureString(level, big, 1000, fmt);
        float nameMax = w - P(52) - ls.Width - P(8);
        g.DrawString(Fit(g, d.Name, name, nameMax, fmt), name, fgB, pad + P(52), y + P(2), fmt);
        string state = d.Charging ? "Charging" : d.Asleep ? "Asleep" : "In use";
        var sub = (d.Name.Equals(d.KindName, StringComparison.OrdinalIgnoreCase) ? "" : d.KindName + " · ") + $"{d.Via} · {state}";
        g.DrawString(sub, small, dimB, pad + P(52), y + P(22), fmt);
        g.DrawString(level, big, fgB, pad + w - ls.Width, y - P(1), fmt);
        y += P(56);

        // Segmented bar: 10 segments, the last one filled in proportion.
        float sgap = P(4), sw = (w - 9 * sgap) / 10;
        using (var track = new SolidBrush(faint))
            for (int i = 0; i < 10; i++)
            {
                float x0 = pad + i * (sw + sgap), part = Math.Clamp((pct - i * 10) / 10f, 0, 1);
                using var seg = Round(x0, y, sw, P(8), P(3));
                g.FillPath(track, seg);
                if (part > 0)
                {
                    g.SetClip(new RectangleF(x0, y, sw * part, P(8)), CombineMode.Intersect);
                    g.FillPath(accB, seg);
                    g.ResetClip();
                }
            }
        y += P(22);

        // Tiles: time left and full charge, learned from use.
        var (perUse, perHour) = History.Rates(d.Hist.Points);
        (string v, string sub) left = d.Charging ? ("Charging", d.Pct >= 100 ? "full" : "")
            : perUse is double u && perHour is double r ? ($"{UseHours(pct / u)} of use", $"≈ {Hours(pct / r)} at your pace")
            : perHour is double r2 ? (Hours(pct / r2), "at your usual pace")
            : ("Learning…", "after a 30 min drop");
        (string v, string sub) full = perUse is double u2 && perHour is double r3 ? ($"{UseHours(100 / u2)} of use", $"≈ {Hours(100 / r3)} per charge")
            : perHour is double r4 ? (Hours(100 / r4), "per full charge")
            : ("Learning…", "improves every cycle");
        float tw = (w - P(10)) / 2;
        Tile(g, pad, y, tw, "TIME LEFT", left.v, left.sub);
        Tile(g, pad + tw + P(10), y, tw, "FULL CHARGE", full.v, full.sub);
        y += P(70);

        void Tile(Graphics gr, float x0, float y0, float tw0, string label, string v, string sub)
        {
            using (var tb = new SolidBrush(tile))
            using (var tp = Round(x0, y0, tw0, P(58), P(8))) gr.FillPath(tb, tp);
            gr.DrawString(label, tiny, dimB, x0 + P(10), y0 + P(8), fmt);
            gr.DrawString(Fit(gr, v, value, tw0 - P(20), fmt), value, fgB, x0 + P(10), y0 + P(21), fmt);
            gr.DrawString(Fit(gr, sub, small, tw0 - P(20), fmt), small, dimB, x0 + P(10), y0 + P(40), fmt);
        }

        // Chart: last 12 h (filled area) | now | next 12 h (dashed forecast at the learned rate).
        g.DrawString("Battery", small, dimB, pad, y, fmt);
        var fw = g.MeasureString("forecast", small, 1000, fmt).Width;
        g.DrawString("forecast", small, dimB, pad + w - fw, y, fmt);
        y += P(20);
        float ch = P(74), mid = pad + w / 2, top = y;
        using (var gl = new Pen(faint, 1)) { g.DrawLine(gl, pad, top + ch, pad + w, top + ch); }
        using (var gl = new Pen(faint, 1) { DashStyle = DashStyle.Dot }) { g.DrawLine(gl, pad, top + ch / 2, pad + w, top + ch / 2); g.DrawLine(gl, mid, top, mid, top + ch); }
        var now = DateTime.UtcNow;
        PointF Pt(DateTime t, double p) => new((float)(mid + (t - now).TotalHours / 12 * (w / 2)), (float)(top + ch * (1 - Math.Clamp(p, 0, 100) / 100)));
        var pts = d.Hist.Points.Where(p => p.Utc >= now.AddHours(-12)).ToList();
        // a gap over 30 min means the app or the device was off: those parts stay empty
        var runs = new List<List<PointF>>();
        for (int i = 0; i < pts.Count; i++)
        {
            if (i == 0 || pts[i].Utc - pts[i - 1].Utc > TimeSpan.FromMinutes(30)) runs.Add(new());
            runs[^1].Add(Pt(pts[i].Utc, pts[i].Pct));
        }
        if (runs.Count > 0 && now - pts[^1].Utc <= TimeSpan.FromMinutes(30)) runs[^1].Add(Pt(now, pct));
        foreach (var run in runs.Where(r => r.Count > 1))
        {
            var area = new List<PointF>(run) { new(run[^1].X, top + ch), new(run[0].X, top + ch) };
            using (var fill = new LinearGradientBrush(new RectangleF(pad, top, w, ch + 1), Color.FromArgb(90, accent), Color.FromArgb(0, accent), 90f))
                g.FillPolygon(fill, area.ToArray());
            using var line = new Pen(accent, P(2)) { LineJoin = LineJoin.Round };
            g.DrawLines(line, run.ToArray());
        }
        var nowPt = Pt(now, pct);
        if (!d.Charging && perHour is double rr)
        {
            double t = Math.Min(12, pct / rr);
            using var dash = new Pen(Color.FromArgb(200, accent), P(2)) { DashStyle = DashStyle.Dash };
            g.DrawLine(dash, nowPt, Pt(now.AddHours(t), pct - rr * t));
        }
        using (var ring = new Pen(Back(light), P(2))) { g.FillEllipse(accB, nowPt.X - P(4.5f), nowPt.Y - P(4.5f), P(9), P(9)); g.DrawEllipse(ring, nowPt.X - P(4.5f), nowPt.Y - P(4.5f), P(9), P(9)); }
        y += ch + P(6);
        g.DrawString("−12 h", small, dimB, pad, y, fmt);
        var nw = g.MeasureString("now", small, 1000, fmt).Width;
        g.DrawString("now", small, dimB, mid - nw / 2, y, fmt);
        var iw = g.MeasureString("+12 h", small, 1000, fmt).Width;
        g.DrawString("+12 h", small, dimB, pad + w - iw, y, fmt);
        y += P(24);

        // Footer: the last complete charge cycle, as measured.
        using (var sep = new Pen(faint, 1)) g.DrawLine(sep, pad, y, pad + w, y);
        y += P(9);
        g.DrawString(Fit(g, LastCycleText(d), small, w, fmt), small, dimB, pad, y, fmt);
    }

    public static string LastCycleText(Device d)
    {
        var c = History.LastFullCycle(d.Hist.Points);
        return c == null ? "Full cycle: charge to 100% to measure one"
            : $"Last full charge: {c.From.Pct}% → {c.To.Pct}% in {Hours(c.Hours)}" + (c.UseHours > 0 ? $", {UseHours(c.UseHours)} of use" : "");
    }

    static string Fit(Graphics g, string s, Font f, float max, StringFormat fmt)
    {
        if (g.MeasureString(s, f, 10000, fmt).Width <= max) return s;
        while (s.Length > 1 && g.MeasureString(s + "…", f, 10000, fmt).Width > max) s = s[..^1];
        return s.TrimEnd() + "…";
    }

    public static string UseHours(double h) => h >= 1 ? $"{h:0} h" : $"{h * 60:0} min"; // hours of use stay hours
    public static string Hours(double h) => h >= 48 ? $"{h / 24:0.#} days" : h >= 1 ? $"{h:0} h" : $"{h * 60:0} min";

    public static GraphicsPath Round(float x, float y, float w, float h, float r)
    {
        var p = new GraphicsPath();
        float dd = Math.Min(2 * r, Math.Min(w, h));
        p.AddArc(x, y, dd, dd, 180, 90);
        p.AddArc(x + w - dd, y, dd, dd, 270, 90);
        p.AddArc(x + w - dd, y + h - dd, dd, dd, 0, 90);
        p.AddArc(x, y + h - dd, dd, dd, 90, 90);
        p.CloseFigure();
        return p;
    }

    [DllImport("dwmapi.dll")] static extern int DwmSetWindowAttribute(IntPtr h, int attr, ref int value, int size);
}
