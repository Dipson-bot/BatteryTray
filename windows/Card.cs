using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Text;
using System.Runtime.InteropServices;
using Microsoft.Win32;

// Hover card above the strip: name, level, time left, bar, connection, 12 h history + 12 h forecast.
sealed class Card : Form
{
    readonly System.Windows.Forms.Timer watch = new() { Interval = 50 };
    Rectangle anchor;

    public Card()
    {
        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = false;
        TopMost = true;
        StartPosition = FormStartPosition.Manual;
        DoubleBuffered = true;
        watch.Tick += (_, _) =>
        {
            var c = Cursor.Position;
            // only while over the strip itself, so it is gone before a neighbouring widget's card opens
            if (!anchor.Contains(c)) { watch.Stop(); Hide(); }
        };
    }

    protected override bool ShowWithoutActivation => true;
    protected override CreateParams CreateParams
    {
        get { var cp = base.CreateParams; cp.ExStyle |= 0x08000000 | 0x80; return cp; } // NOACTIVATE | TOOLWINDOW
    }

    float S => DeviceDpi / 96f;
    int P(float v) => (int)Math.Round(v * S);
    static bool Light => Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme", 0) is 1;

    public void ShowAt(Rectangle strip)
    {
        if (Program.lastPct == null) return;
        anchor = strip;
        var area = Screen.FromRectangle(strip).WorkingArea;
        Size = new Size(P(300), P(304)); // 300 x 304, 8 px above the taskbar
        int x = Math.Clamp(strip.Left + strip.Width / 2 - Width / 2, area.Left + P(8), area.Right - Width - P(8));
        Location = new Point(x, area.Bottom - Height - P(8));
        BackColor = Light ? Color.FromArgb(249, 249, 249) : Color.FromArgb(44, 44, 44);
        int round = 2, border = Light ? 0x00E5E5E5 : 0x00404040;
        DwmSetWindowAttribute(Handle, 33, ref round, 4);  // DWMWA_WINDOW_CORNER_PREFERENCE = round
        DwmSetWindowAttribute(Handle, 34, ref border, 4); // DWMWA_BORDER_COLOR
        Invalidate();
        if (!Visible) Show();
        watch.Start();
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        if (Program.lastPct is not int pct) return;
        var g = e.Graphics;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.TextRenderingHint = TextRenderingHint.ClearTypeGridFit;
        bool light = Light;
        Color fg = light ? Color.Black : Color.White, dim = light ? Color.FromArgb(96, 96, 96) : Color.FromArgb(170, 170, 170);
        Color low = light ? Color.FromArgb(196, 43, 28) : Color.FromArgb(255, 99, 97);
        Color level = pct <= 15 ? low : light ? Color.FromArgb(15, 123, 15) : Color.FromArgb(108, 203, 95);
        Color charge = light ? Color.FromArgb(0, 95, 184) : Color.FromArgb(96, 205, 255);
        Color grid = light ? Color.FromArgb(200, 200, 200) : Color.FromArgb(84, 84, 84), track = light ? Color.FromArgb(214, 214, 214) : Color.FromArgb(80, 80, 80);
        var fmt = StringFormat.GenericTypographic;
        float x = P(16), y = P(16), w = Width - 2 * P(16);

        using var icon = new Font("Segoe Fluent Icons", 16 * S, GraphicsUnit.Pixel);
        using var name = new Font("Segoe UI Variable Text", 15 * S, FontStyle.Bold, GraphicsUnit.Pixel);
        using var big = new Font("Segoe UI Variable Display", 30 * S, FontStyle.Bold, GraphicsUnit.Pixel);
        using var small = new Font("Segoe UI Variable Text", 12 * S, GraphicsUnit.Pixel);
        using var fgB = new SolidBrush(fg);
        using var dimB = new SolidBrush(dim);

        g.DrawString("", icon, fgB, x, y + P(2), fmt);
        g.DrawString("Mouse", name, fgB, x + P(26), y, fmt);
        y += P(34);
        g.DrawString(pct + "%" + (Program.Charging ? "  ⚡" : ""), big, fgB, x - P(2), y, fmt);

        // Learned from use: % per hour of use and per clock hour, averaged over every discharge so far.
        var (perUse, perHour) = History.Rates(History.Points);
        var rate = perHour;
        string full = perUse is double u ? $"full charge ≈ {UseHours(100 / u)} of use" : perHour is double f ? $"full charge ≈ {Hours(100 / f)}" : "";
        var fw = g.MeasureString(full, small, 1000, fmt).Width;
        g.DrawString(full, small, dimB, x + w - fw, y + P(16), fmt);
        y += P(40);

        string left = perHour is not double r ? "Time left: not enough data yet"
            : Program.Charging || Program.Asleep ? ""
            : perUse is double uu ? $"about {UseHours(pct / uu)} of use left (~{Hours(pct / r)})"
            : $"about {Hours(pct / r)} left";
        g.DrawString(left, small, rate != null ? fgB : dimB, x, y, fmt);
        y += P(22);

        using (var tb = new SolidBrush(track)) FillRound(g, tb, x, y, w, P(6));
        using (var fill = new SolidBrush(Program.Charging ? charge : level)) FillRound(g, fill, x, y, Math.Max(P(6), w * pct / 100f), P(6));
        y += P(18);
        g.DrawString(Program.Via + (Program.Charging ? " · Charging" : Program.Asleep ? " · Asleep" : ""), small, dimB, x, y, fmt);
        y += P(30);
        g.DrawString("Last 12 hours and the next 12 (forecast)", small, dimB, x, y, fmt);
        y += P(22);

        // Chart: left half = last 12 h, right half = forecast; dotted lines at 100 / 50 / 0 %.
        float ch = P(80), cx0 = x, cw = w, mid = cx0 + cw / 2;
        using (var dots = new Pen(grid, 1) { DashStyle = DashStyle.Dot })
        {
            for (int i = 0; i <= 2; i++) g.DrawLine(dots, cx0, y + ch * i / 2, cx0 + cw, y + ch * i / 2);
            g.DrawLine(dots, mid, y, mid, y + ch);
        }
        var now = DateTime.UtcNow;
        PointF Pt(DateTime t, double p) => new((float)(mid + (t - now).TotalHours / 12 * (cw / 2)), (float)(y + ch * (1 - p / 100)));
        var pts = History.Points.Where(p => p.Utc >= now.AddHours(-12)).ToList();
        using (var line = new Pen(level, P(2)) { LineJoin = LineJoin.Round })
        using (var chargeLine = new Pen(charge, P(2)))
            for (int i = 1; i < pts.Count; i++)
            {
                // a gap over 30 min means the app or the mouse was off: leave it empty
                if (pts[i].Utc - pts[i - 1].Utc > TimeSpan.FromMinutes(30)) continue;
                g.DrawLine(pts[i].Charging ? chargeLine : line, Pt(pts[i - 1].Utc, pts[i - 1].Pct), Pt(pts[i].Utc, pts[i].Pct));
            }
        var nowPt = Pt(now, pct);
        using (var dot = new SolidBrush(Program.Charging ? charge : level)) g.FillEllipse(dot, nowPt.X - P(4), nowPt.Y - P(4), P(8), P(8));
        if (!Program.Charging && rate is double rr)
        {
            double hoursTo0 = pct / rr, t = Math.Min(12, hoursTo0);
            using var dash = new Pen(level, P(2)) { DashStyle = DashStyle.Dash };
            g.DrawLine(dash, nowPt, Pt(now.AddHours(t), pct - rr * t));
        }
        y += ch + P(10);
        g.DrawString("12h ago", small, dimB, cx0, y, fmt);
        var nw = g.MeasureString("Now", small, 1000, fmt).Width;
        g.DrawString("Now", small, dimB, mid - nw / 2, y, fmt);
        var iw = g.MeasureString("in 12h", small, 1000, fmt).Width;
        g.DrawString("in 12h", small, dimB, cx0 + cw - iw, y, fmt);
    }

    static string UseHours(double h) => h >= 1 ? $"{h:0} h" : $"{h * 60:0} min"; // hours of use stay hours
    static string Hours(double h) => h >= 48 ? $"{h / 24:0} days" : h >= 1 ? $"{h:0} h" : $"{h * 60:0} min";

    static void FillRound(Graphics g, Brush b, float x, float y, float w, float h)
    {
        using var path = new GraphicsPath();
        path.AddArc(x, y, h, h, 90, 180);
        path.AddArc(x + w - h, y, h, h, 270, 180);
        path.CloseFigure();
        g.FillPath(b, path);
    }

    [DllImport("dwmapi.dll")] static extern int DwmSetWindowAttribute(IntPtr h, int attr, ref int value, int size);
}
