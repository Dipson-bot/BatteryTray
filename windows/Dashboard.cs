using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Text;
using System.Runtime.InteropServices;
using Microsoft.Win32;

// The BatteryTray window: every device on the left; the selected one on the right with its level, learned
// estimates, charge counts, history chart (24 h / 3 days / 7 days) and device details. Opened from the Start menu,
// by clicking a device on the taskbar, or from the right-click menu. Closing it only hides it.
sealed class Dashboard : Form
{
    public const int W = 1000, H = 780;
    public Func<List<Device>> Devices = () => new();
    public Func<List<Readers.Quiet>> Quiet = () => new(); // connected, but no battery level
    string? selected;
    int rangeHours = 24;
    readonly List<(RectangleF r, Action act)> hits = new();
    float scroll, contentHeight; // the right side scrolls with the mouse wheel when the window is shorter than it

    public Dashboard()
    {
        Text = "BatteryTray";
        Icon = Icon.ExtractAssociatedIcon(Environment.ProcessPath!);
        StartPosition = FormStartPosition.CenterScreen;
        DoubleBuffered = true;
        ResizeRedraw = true;
        float s = DeviceDpi / 96f;
        var area = Screen.PrimaryScreen!.WorkingArea;
        ClientSize = new Size(Math.Min((int)(W * s), area.Width - 40), Math.Min((int)(H * s), area.Height - 60));
        MinimumSize = new Size((int)(860 * s), (int)(520 * s));
        FormClosing += (_, e) => { if (e.CloseReason == CloseReason.UserClosing) { e.Cancel = true; Hide(); } };
        MouseClick += (_, e) => { foreach (var (r, act) in hits) if (r.Contains(Hit(e.Location))) { act(); Invalidate(); return; } };
        MouseMove += (_, e) => Cursor = hits.Any(h => h.r.Contains(Hit(e.Location))) ? Cursors.Hand : Cursors.Default;
        MouseWheel += (_, e) =>
        {
            scroll = Math.Clamp(scroll - e.Delta * DeviceDpi / 96f * 0.5f, 0, Math.Max(0, contentHeight - ClientSize.Height));
            Invalidate();
        };
        var tick = new System.Windows.Forms.Timer { Interval = 60_000 }; // keeps "time left" and the chart's "now" current
        tick.Tick += (_, _) => { if (Visible) Invalidate(); };
        tick.Start();
    }

    static bool Light => Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme", 1) is not 0;

    public float ContentHeight => contentHeight;
    public void Select(string key) => selected = key;

    public void Open(Device? dev = null)
    {
        if (dev != null) selected = dev.Key;
        int dark = Light ? 0 : 1;
        DwmSetWindowAttribute(Handle, 20, ref dark, 4); // dark title bar when Windows apps are dark
        BackColor = Light ? Color.FromArgb(243, 243, 243) : Color.FromArgb(24, 24, 24);
        if (!Visible) Show();
        if (WindowState == FormWindowState.Minimized) WindowState = FormWindowState.Normal;
        Activate();
        Invalidate();
    }

    protected override void OnPaint(PaintEventArgs e) => Draw(e.Graphics, DeviceDpi / 96f, ClientSize, Light);

    // the sidebar stays put; the right side is drawn shifted up by the scroll offset
    PointF Hit(Point p) => p.X < 280 * DeviceDpi / 96f ? p : new PointF(p.X, p.Y + scroll);

    // Draws the whole window; also used for README screenshots.
    public void Draw(Graphics g, float s, Size client, bool light)
    {
        hits.Clear();
        float P(float v) => v * s;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
        var fmt = StringFormat.GenericTypographic;
        Color bg = light ? Color.FromArgb(243, 243, 243) : Color.FromArgb(24, 24, 24);
        Color side = light ? Color.FromArgb(235, 235, 235) : Color.FromArgb(32, 32, 32);
        Color tile = light ? Color.White : Color.FromArgb(40, 40, 40);
        Color fg = light ? Color.FromArgb(26, 26, 26) : Color.White;
        Color dim = light ? Color.FromArgb(96, 96, 96) : Color.FromArgb(160, 160, 160);
        Color faint = light ? Color.FromArgb(218, 218, 218) : Color.FromArgb(62, 62, 62);
        using var fgB = new SolidBrush(fg);
        using var dimB = new SolidBrush(dim);
        using var icons = new Font("Segoe Fluent Icons", 18 * s, GraphicsUnit.Pixel);
        using var iconsBig = new Font("Segoe Fluent Icons", 26 * s, GraphicsUnit.Pixel);
        using var title = new Font("Segoe UI Variable Display", 20 * s, FontStyle.Bold, GraphicsUnit.Pixel);
        using var h1 = new Font("Segoe UI Variable Display", 24 * s, FontStyle.Bold, GraphicsUnit.Pixel);
        using var huge = new Font("Segoe UI Variable Display", 40 * s, FontStyle.Bold, GraphicsUnit.Pixel);
        using var h2 = new Font("Segoe UI Variable Text", 14 * s, FontStyle.Bold, GraphicsUnit.Pixel);
        using var body = new Font("Segoe UI Variable Text", 13 * s, GraphicsUnit.Pixel);
        using var bodyB = new Font("Segoe UI Variable Text", 13 * s, FontStyle.Bold, GraphicsUnit.Pixel);
        using var value = new Font("Segoe UI Variable Display", 20 * s, FontStyle.Bold, GraphicsUnit.Pixel);
        using var small = new Font("Segoe UI Variable Text", 12 * s, GraphicsUnit.Pixel);
        using var caps = new Font("Segoe UI Variable Text", 10.5f * s, FontStyle.Bold, GraphicsUnit.Pixel);
        g.Clear(bg);

        var devs = Devices();
        var quiet = Quiet();
        bool quietSel = selected?.StartsWith("quiet-") == true;
        var dev = quietSel ? null : devs.FirstOrDefault(d => d.Key == selected) ?? devs.FirstOrDefault();
        var q = quietSel ? quiet.FirstOrDefault(x => "quiet-" + x.Address == selected) : null;
        if (dev == null && q == null) { dev = devs.FirstOrDefault(); q = dev == null ? quiet.FirstOrDefault() : null; }
        selected = dev?.Key ?? (q != null ? "quiet-" + q.Address : null);

        // ---- sidebar ----
        float sw = P(280);
        using (var sb = new SolidBrush(side)) g.FillRectangle(sb, 0, 0, sw, client.Height);
        using (var logo = Icon.ExtractAssociatedIcon(Environment.ProcessPath!))
            if (logo != null) g.DrawImage(logo.ToBitmap(), new RectangleF(P(22), P(22), P(28), P(28)));
        g.DrawString("BatteryTray", title, fgB, P(58), P(22), fmt);
        if (devs.Count > 0 || quiet.Count == 0) g.DrawString("DEVICES", caps, dimB, P(24), P(76), fmt);
        float y = P(98);
        foreach (var d in devs)
        {
            var row = new RectangleF(P(12), y, sw - P(24), P(62));
            var acc = Accent(d, light);
            if (d == dev)
            {
                using var sel = new SolidBrush(tile);
                using var path = Card.Round(row.X, row.Y, row.Width, row.Height, P(8));
                g.FillPath(sel, path);
                using var bar = new SolidBrush(acc);
                using var barPath = Card.Round(row.X, row.Y + P(16), P(3), row.Height - P(32), P(1.5f));
                g.FillPath(bar, barPath);
            }
            using (var tint = new SolidBrush(Color.FromArgb(light ? 40 : 56, acc)))
            using (var tp = Card.Round(row.X + P(14), row.Y + P(13), P(36), P(36), P(9))) g.FillPath(tint, tp);
            using (var ab = new SolidBrush(acc)) Center(g, d.Glyph, icons, ab, new RectangleF(row.X + P(14), row.Y + P(13), P(36), P(36)));
            var pct = d.Pct + "%";
            var pw = g.MeasureString(pct, h2, 1000, fmt).Width;
            g.DrawString(pct, h2, d.Asleep ? dimB : fgB, row.Right - P(14) - pw, row.Y + P(21), fmt);
            g.DrawString(Fit(g, d.Name, bodyB, row.Width - P(64) - pw - P(24)), bodyB, fgB, row.X + P(62), row.Y + P(12), fmt);
            g.DrawString(Fit(g, $"{d.Via} · {State(d)}{(Settings.InTray(d.Key) ? " · in tray" : "")}", small, row.Width - P(64) - pw - P(24)), small, dimB, row.X + P(62), row.Y + P(32), fmt);
            var key = d.Key;
            hits.Add((row, () => selected = key));
            y += P(68);
        }
        if (quiet.Count > 0)
        {
            // connected devices that give no battery level: listed so the window never looks wrongly empty
            y = devs.Count == 0 ? P(76) : y + P(8); // takes the DEVICES heading's place when there are none
            g.DrawString("CONNECTED, NO BATTERY LEVEL", caps, dimB, P(24), y, fmt);
            y += P(22);
            foreach (var qd in quiet)
            {
                var row = new RectangleF(P(12), y, sw - P(24), P(52));
                if (qd == q)
                {
                    using var sel = new SolidBrush(tile);
                    using var path = Card.Round(row.X, row.Y, row.Width, row.Height, P(8));
                    g.FillPath(sel, path);
                }
                var glyph = new Device { Key = "", Hist = History.InMemory(Array.Empty<History.Point>()), Kind = Device.Guess(qd.Name, false) }.Glyph;
                Center(g, glyph, icons, dimB, new RectangleF(row.X + P(14), row.Y + P(8), P(36), P(36)));
                g.DrawString(Fit(g, qd.Name, bodyB, row.Width - P(76)), bodyB, fgB, row.X + P(62), row.Y + P(8), fmt);
                g.DrawString("no battery level", small, dimB, row.X + P(62), row.Y + P(28), fmt);
                var key = "quiet-" + qd.Address;
                hits.Add((row, () => selected = key));
                y += P(56);
            }
        }
        if (devs.Count == 0 && quiet.Count == 0) g.DrawString("No battery devices connected", body, dimB, P(24), y, fmt);

        // settings at the bottom of the sidebar
        float by = client.Height - P(142);
        g.DrawString("SETTINGS", caps, dimB, P(24), by, fmt);
        Toggle(g, P(24), by + P(24), "Start with Windows", Shortcuts.StartsWithWindows, () => Shortcuts.SetStartup(!Shortcuts.StartsWithWindows));
        Toggle(g, P(24), by + P(54), "All devices in the tray (^)", Program.AllInTray, () => Program.SetTrayMode(!Program.AllInTray));
        if (dev != null)
        {
            var d0 = dev;
            Toggle(g, P(24), by + P(84), Fit(g, $"{dev.Name} on the taskbar", body, sw - P(80)), !Settings.InTray(dev.Key), () => Program.MoveToTray(d0, !Settings.InTray(d0.Key)));
        }

        if (q != null)
        {
            // why a connected device shows no battery, and how to get one
            float qx = sw + P(32), qw = client.Width - qx - P(32), qy = P(32);
            g.DrawString(q.Name, h1, fgB, qx, qy, fmt);
            g.DrawString("Connected · no battery level", body, dimB, qx + P(1), qy + P(36), fmt);
            qy += P(80);
            var wrap = new StringFormat();
            string addr = string.Join(":", Enumerable.Range(0, 6).Select(i => q.Address.Substring(i * 2, 2).ToUpperInvariant()));
            foreach (var (head, text) in new[]
            {
                ("", $"{q.Name} is connected, but it does not tell Windows its battery level, so there is nothing to show. Windows' own Bluetooth panel shows no percentage for it either."),
                ("Why", "Many keyboards and mice have two Bluetooth modes. In the older Bluetooth 3.0 mode they send no battery level; in Bluetooth 5.0 (Low Energy) mode they do. The same device often appears as \"BT3.0 …\" in one mode and \"BT5.0 …\" in the other."),
                ("To see its battery", "Remove the device in Settings › Bluetooth & devices, switch it to its Bluetooth 5.0 / BLE channel (its manual says how, often a long press on a channel key), then add it again and choose the name that says 5.0 or BLE. BatteryTray shows it within 20 seconds."),
                ("Bluetooth address", addr),
            })
            {
                if (head != "") { g.DrawString(head, h2, fgB, qx, qy, fmt); qy += P(24); }
                var sz = g.MeasureString(text, body, (int)qw, wrap);
                g.DrawString(text, body, head == "Bluetooth address" ? fgB : dimB, new RectangleF(qx, qy, qw, sz.Height + P(4)), wrap);
                qy += sz.Height + P(18);
            }
            return;
        }
        if (dev == null) return;

        // ---- selected device (scrolls) ----
        float sideW = sw;
        g.SetClip(new RectangleF(sideW, 0, client.Width - sideW, client.Height));
        scroll = Math.Clamp(scroll, 0, Math.Max(0, contentHeight - client.Height));
        g.TranslateTransform(0, -scroll);
        var accent = Accent(dev, light);
        using var accB = new SolidBrush(accent);
        float x0 = sw + P(32), x1 = client.Width - P(32), cw = x1 - x0;
        y = P(28);
        using (var tint = new SolidBrush(Color.FromArgb(light ? 40 : 56, accent)))
        using (var tp = Card.Round(x0, y, P(60), P(60), P(14))) g.FillPath(tint, tp);
        Center(g, dev.Glyph, iconsBig, accB, new RectangleF(x0, y, P(60), P(60)));
        var big = dev.Pct + "%";
        var bw = g.MeasureString(big, huge, 1000, fmt).Width;
        g.DrawString(big, huge, fgB, x1 - bw, y + P(2), fmt);
        g.DrawString(Fit(g, dev.Name, h1, cw - P(80) - bw - P(16)), h1, fgB, x0 + P(76), y + P(4), fmt);
        var kind = dev.Name.Equals(dev.KindName, StringComparison.OrdinalIgnoreCase) ? "" : dev.KindName + " · ";
        g.DrawString($"{kind}{dev.Via} · {State(dev)}", body, dimB, x0 + P(77), y + P(38), fmt);
        y += P(80);

        // segmented level bar
        float sg = P(5), segw = (cw - 19 * sg) / 20;
        using (var trk = new SolidBrush(faint))
            for (int i = 0; i < 20; i++)
            {
                float sx = x0 + i * (segw + sg), part = Math.Clamp((dev.Pct - i * 5) / 5f, 0, 1);
                using var seg = Card.Round(sx, y, segw, P(10), P(4));
                g.FillPath(trk, seg);
                if (part > 0) { g.SetClip(new RectangleF(sx, y, segw * part, P(10))); g.FillPath(accB, seg); g.ResetClip(); }
            }
        y += P(30);

        // stat tiles
        var (perUse, perHour) = History.Rates(dev.Hist.Points);
        var stats = new (string label, string v, string sub)[]
        {
            ("TIME LEFT", dev.Charging ? "Charging" : perUse is double u && perHour is double r ? $"{Card.UseHours(dev.Pct / u)} of use" : perHour is double r2 ? Card.Hours(dev.Pct / r2) : "Learning…",
                dev.Charging ? "" : perUse != null && perHour is double r3 ? $"≈ {Card.Hours(dev.Pct / r3)} at your pace" : perHour != null ? "at your usual pace" : "after a 30 min drop"),
            ("FULL CHARGE", perUse is double u2 ? $"{Card.UseHours(100 / u2)} of use" : perHour is double r4 ? Card.Hours(100 / r4) : "Learning…",
                perUse != null && perHour is double r5 ? $"≈ {Card.Hours(100 / r5)} per charge" : "improves every cycle"),
            ("CHARGES", dev.Hist.Charges.ToString(), $"since {dev.Hist.Since.ToLocalTime():d MMM yyyy}"),
            ("FULL CYCLES", dev.Hist.FullCycles.ToString("0.0"), $"{dev.Hist.Discharged}% used in total"),
        };
        float tw = (cw - 3 * P(12)) / 4;
        for (int i = 0; i < 4; i++)
        {
            float tx = x0 + i * (tw + P(12));
            using (var tb = new SolidBrush(tile))
            using (var tp = Card.Round(tx, y, tw, P(88), P(10))) g.FillPath(tb, tp);
            g.DrawString(stats[i].label, caps, dimB, tx + P(14), y + P(12), fmt);
            g.DrawString(Fit(g, stats[i].v, value, tw - P(28)), value, fgB, tx + P(14), y + P(30), fmt);
            g.DrawString(Fit(g, stats[i].sub, small, tw - P(28)), small, dimB, tx + P(14), y + P(62), fmt);
        }
        y += P(108);

        // history chart with range buttons
        g.DrawString("Battery history", h2, fgB, x0, y, fmt);
        float bx = x1;
        foreach (var (hours, label) in new[] { (168, "7 days"), (72, "3 days"), (24, "24 h") })
        {
            var lw = g.MeasureString(label, small, 1000, fmt).Width + P(20);
            bx -= lw;
            var br = new RectangleF(bx, y - P(3), lw, P(24));
            using (var b = new SolidBrush(rangeHours == hours ? accent : tile))
            using (var bp = Card.Round(br.X, br.Y, br.Width, br.Height, P(12))) g.FillPath(b, bp);
            using (var tb = new SolidBrush(rangeHours == hours ? (light ? Color.White : Color.FromArgb(20, 20, 20)) : fg))
                g.DrawString(label, small, tb, br.X + P(10), br.Y + P(4), fmt);
            hits.Add((br, () => rangeHours = hours));
            bx -= P(6);
        }
        y += P(32);
        float chH = P(150), chW = cw, nowX = x0 + chW * 0.8f; // last 80% history, right 20% forecast
        using (var tb = new SolidBrush(tile))
        using (var tp = Card.Round(x0, y, chW, chH + P(28), P(10))) g.FillPath(tb, tp);
        float top = y + P(14), bot = y + chH - P(4), left = x0 + P(40), right = x0 + chW - P(14);
        nowX = left + (right - left) * 0.8f;
        using (var gl = new Pen(faint, 1) { DashStyle = DashStyle.Dot })
            foreach (var lv in new[] { 0, 50, 100 })
            {
                float ly = bot - (bot - top) * lv / 100f;
                g.DrawLine(gl, left, ly, right, ly);
                var lt = lv + "%";
                var ltw = g.MeasureString(lt, small, 1000, fmt).Width;
                g.DrawString(lt, small, dimB, left - P(8) - ltw, ly - P(8), fmt);
            }
        using (var nl = new Pen(faint, 1)) g.DrawLine(nl, nowX, top, nowX, bot);
        var now = DateTime.UtcNow;
        double span = rangeHours;
        PointF Pt(DateTime t, double p) => new((float)(nowX + (t - now).TotalHours / span * (nowX - left)), (float)(bot - (bot - top) * Math.Clamp(p, 0, 100) / 100));
        var pts = dev.Hist.Points.Where(p => p.Utc >= now.AddHours(-span)).ToList();
        var runs = new List<List<PointF>>();
        for (int i = 0; i < pts.Count; i++)
        {
            if (i == 0 || pts[i].Utc - pts[i - 1].Utc > TimeSpan.FromMinutes(30)) runs.Add(new());
            runs[^1].Add(Pt(pts[i].Utc, pts[i].Pct));
        }
        if (runs.Count > 0 && now - pts[^1].Utc <= TimeSpan.FromMinutes(30)) runs[^1].Add(Pt(now, dev.Pct));
        foreach (var run in runs.Where(r => r.Count > 1))
        {
            var area = new List<PointF>(run) { new(run[^1].X, bot), new(run[0].X, bot) };
            using (var fill = new LinearGradientBrush(new RectangleF(left, top, right - left, bot - top + 1), Color.FromArgb(90, accent), Color.FromArgb(0, accent), 90f))
                g.FillPolygon(fill, area.ToArray());
            using var line = new Pen(accent, P(2)) { LineJoin = LineJoin.Round };
            g.DrawLines(line, run.ToArray());
        }
        var nowPt = Pt(now, dev.Pct);
        if (!dev.Charging && perHour is double rr)
        {
            double t = Math.Min(span / 4, dev.Pct / rr);
            using var dash = new Pen(Color.FromArgb(200, accent), P(2)) { DashStyle = DashStyle.Dash };
            var end = Pt(now.AddHours(t), dev.Pct - rr * t);
            g.DrawLine(dash, nowPt, new PointF(Math.Min(end.X, right), end.Y));
        }
        g.FillEllipse(accB, nowPt.X - P(5), nowPt.Y - P(5), P(10), P(10));
        float ly2 = bot + P(8);
        g.DrawString(rangeHours == 24 ? "24 h ago" : $"{rangeHours / 24} days ago", small, dimB, left, ly2, fmt);
        var nw = g.MeasureString("now", small, 1000, fmt).Width;
        g.DrawString("now", small, dimB, nowX - nw / 2, ly2, fmt);
        var fw = g.MeasureString("forecast", small, 1000, fmt).Width;
        g.DrawString("forecast", small, dimB, right - fw, ly2, fmt);
        y += chH + P(48);

        // two columns: battery life and device details
        float colW = (cw - P(24)) / 2;
        var cycle = History.LastFullCycle(dev.Hist.Points);
        var life = new List<(string, string)>
        {
            ("Drain per hour of use", perUse is double pu ? $"{pu:0.0}%" : "learning"),
            ("Drain per day", perHour is double ph ? $"{ph * 24:0.#}%" : "learning"),
            ("Last full charge", cycle == null ? "not measured yet" : $"{cycle.From.Pct}% → {cycle.To.Pct}% in {Card.Hours(cycle.Hours)}"),
            ("Use in last full charge", cycle is { UseHours: > 0 } ? Card.UseHours(cycle.UseHours) : "–"),
            ("Tracking since", dev.Hist.Since.ToLocalTime().ToString("d MMM yyyy, HH:mm")),
            ("Readings (7 days)", dev.Hist.Points.Count.ToString()),
        };
        var details = new List<(string, string)> { ("Type", dev.KindName + (dev.KindFromDevice ? "" : " (from name)")) };
        details.AddRange(dev.Specs);
        if (dev.Specs.Count == 0) details.Add(("Details", "reading…"));
        float end1 = Column(g, x0, y, colW, "Battery life", life);
        float end2 = Column(g, x0 + colW + P(24), y, colW, "Device details", details);
        contentHeight = Math.Max(end1, end2) + P(24);
        g.ResetTransform();
        g.ResetClip();
        if (contentHeight > client.Height) // a thin scroll indicator
        {
            float th = client.Height * client.Height / contentHeight, ty = scroll / (contentHeight - client.Height) * (client.Height - th);
            using var sb2 = new SolidBrush(faint);
            using var sp = Card.Round(client.Width - P(7), ty + P(2), P(4), th - P(4), P(2));
            g.FillPath(sb2, sp);
        }

        float Column(Graphics gr, float cx, float cy, float w, string head, List<(string k, string v)> rows)
        {
            gr.DrawString(head, h2, fgB, cx, cy, fmt);
            cy += P(28);
            foreach (var (k, v) in rows)
            {
                gr.DrawString(Fit(gr, k, body, w * 0.45f), body, dimB, cx, cy, fmt);
                gr.DrawString(Fit(gr, v, body, w * 0.55f - P(8)), body, fgB, cx + w * 0.45f + P(8), cy, fmt);
                cy += P(23);
                using var sep = new Pen(faint, 1);
                gr.DrawLine(sep, cx, cy - P(4), cx + w, cy - P(4));
            }
            return cy;
        }

        void Toggle(Graphics gr, float tx, float ty, string label, bool on, Action act)
        {
            var sw2 = new RectangleF(tx, ty, P(36), P(20));
            using (var b = new SolidBrush(on ? Color.FromArgb(0, 120, 212) : (light ? Color.FromArgb(200, 200, 200) : Color.FromArgb(80, 80, 80))))
            using (var p = Card.Round(sw2.X, sw2.Y, sw2.Width, sw2.Height, P(10))) gr.FillPath(b, p);
            gr.FillEllipse(Brushes.White, on ? sw2.Right - P(17) : sw2.X + P(3), sw2.Y + P(3), P(14), P(14));
            gr.DrawString(label, body, fgB, tx + P(46), ty + P(1), fmt);
            hits.Add((new RectangleF(tx, ty - P(4), P(230), P(28)), act));
        }
    }

    static Color Accent(Device d, bool light) =>
        d.Charging ? (light ? Color.FromArgb(0, 95, 184) : Color.FromArgb(96, 205, 255))
        : d.Pct <= Card.Low ? Card.LowColor(light)
        : light ? Color.FromArgb(16, 124, 16) : Color.FromArgb(108, 203, 95);

    static string State(Device d) => d.Charging ? "Charging" : d.Asleep ? "Asleep" : "In use";

    static void Center(Graphics g, string s, Font f, Brush b, RectangleF r)
    {
        var fmt = StringFormat.GenericTypographic;
        var sz = g.MeasureString(s, f, 1000, fmt);
        g.DrawString(s, f, b, r.X + (r.Width - sz.Width) / 2, r.Y + (r.Height - sz.Height) / 2, fmt);
    }

    static string Fit(Graphics g, string s, Font f, float max)
    {
        var fmt = StringFormat.GenericTypographic;
        if (g.MeasureString(s, f, 10000, fmt).Width <= max) return s;
        while (s.Length > 1 && g.MeasureString(s + "…", f, 10000, fmt).Width > max) s = s[..^1];
        return s.TrimEnd() + "…";
    }

    [DllImport("dwmapi.dll")] static extern int DwmSetWindowAttribute(IntPtr h, int attr, ref int value, int size);
}
