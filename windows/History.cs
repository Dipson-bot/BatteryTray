using System.Globalization;

// Battery history of one device in %LOCALAPPDATA%\BatteryTray: "utc-ticks,percent,charging,active-seconds" per
// line, kept 7 days. active-seconds = time the device was in use since the previous point (0 when unknown).
sealed class History
{
    public record Point(DateTime Utc, int Pct, bool Charging, int ActiveSec = 0);

    // A rise of at least this much (or the charging flag) means the device was charged; smaller rises are
    // reading noise. Devices that report in steps (10%, 20%...) flip between two levels, so a charge must also
    // be at least two of the device's own steps.
    const int ChargeRise = 5;

    // The device's step: the smallest change seen between two readings (1 for devices that report every percent).
    public static int Step(IReadOnlyList<Point> pts)
    {
        int step = int.MaxValue;
        for (int i = 1; i < pts.Count; i++)
            if (pts[i].Pct != pts[i - 1].Pct) step = Math.Min(step, Math.Abs(pts[i].Pct - pts[i - 1].Pct));
        return step == int.MaxValue ? 1 : step;
    }

    public static int RiseFor(IReadOnlyList<Point> pts) => Math.Max(ChargeRise, 2 * Step(pts));

    // One discharge stretch: from a charge down to the next charge (or now). Reached = the first point at the
    // final level: devices that report in steps (100, 80, 60...) sit on a level for days, so the drain is
    // measured up to when the level was reached, not up to now. ReachedUse = hours of use until then.
    public record Stretch(Point From, Point To, double UseHours, bool EndedByCharge, Point Reached, double ReachedUse)
    {
        public double Hours => (To.Utc - From.Utc).TotalHours;
        public int Drop => From.Pct - To.Pct;
        public double RateHours => (Reached.Utc - From.Utc).TotalHours;
    }

    public static readonly string Dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "BatteryTray");
    readonly string file, statsFile;
    public readonly List<Point> Points;
    int pendingActive; // seconds of use not yet written with a point

    // Lifetime counters (not limited to the 7 days of points): charges seen and % discharged since tracking began.
    public DateTime Since { get; private set; } = DateTime.UtcNow;
    public int Charges { get; private set; }
    public int Discharged { get; private set; }
    public double FullCycles => Discharged / 100.0;
    int low = -1; // lowest level since the last charge: only new lows count as used, so flipping levels count once

    // The mouse keeps the original history.csv, so history recorded by version 1.0 carries over.
    public History(string key) : this(Path.Combine(Dir, key == "mouse" ? "history.csv" : $"history-{key}.csv"), Path.Combine(Dir, $"stats-{key}.txt"), true) { }

    History(string file, string statsFile, bool load)
    {
        this.file = file;
        this.statsFile = statsFile;
        Points = load ? Load(file) : new();
        if (load) LoadStats();
    }

    void LoadStats()
    {
        try
        {
            var kv = File.ReadAllLines(statsFile).Select(l => l.Split('=', 2)).Where(p => p.Length == 2).ToDictionary(p => p[0], p => p[1]);
            Since = new DateTime(long.Parse(kv["since"], CultureInfo.InvariantCulture), DateTimeKind.Utc);
            Charges = int.Parse(kv["charges"], CultureInfo.InvariantCulture);
            Discharged = int.Parse(kv["discharged"], CultureInfo.InvariantCulture);
            low = kv.TryGetValue("low", out var l) ? int.Parse(l, CultureInfo.InvariantCulture) : -1;
            // counters from version 1.3.1 and older counted flips between two levels; recount them when the whole
            // tracked history is still on disk (otherwise keep them: older readings are gone)
            if (!kv.ContainsKey("v") && Points.Count > 0 && Points[0].Utc <= Since.AddSeconds(1)) Recount();
        }
        catch { Recount(); } // first run with counters: start them from the history already recorded
    }

    void Recount()
    {
        Charges = Discharged = 0;
        low = -1;
        if (Points.Count > 0) Since = Points[0].Utc;
        for (int i = 1; i < Points.Count; i++) Count(Points.Take(i).ToList(), Points[i]);
        if (Points.Count > 0 && statsFile != "") SaveStats();
    }

    // prev = the readings before p (oldest first)
    void Count(IReadOnlyList<Point> prev, Point p)
    {
        var last = prev[^1];
        if (low < 0) low = prev.Min(x => x.Pct);
        bool charged = (p.Charging && !last.Charging) || (!last.Charging && p.Pct - low >= RiseFor(prev.Append(p).ToList()));
        if (charged) { Charges++; low = p.Pct; }
        else if (!p.Charging && p.Pct < low) { Discharged += low - p.Pct; low = p.Pct; }
        else if (p.Charging) low = p.Pct;
    }

    void SaveStats()
    {
        try { File.WriteAllLines(statsFile, new[] { "v=2", $"since={Since.Ticks}", $"charges={Charges}", $"discharged={Discharged}", $"low={low}" }); }
        catch { } // counters are a nice-to-have
    }

    // Counters for a list of readings, for the self-test.
    public static (int charges, int discharged) CountAll(IReadOnlyList<Point> pts)
    {
        var h = new History("", "", false);
        h.Points.AddRange(pts);
        for (int i = 1; i < pts.Count; i++) h.Count(pts.Take(i).ToList(), pts[i]);
        return (h.Charges, h.Discharged);
    }

    public static History InMemory(IEnumerable<Point> pts) { var h = new History("", "", false); h.Points.AddRange(pts); return h; }

    static List<Point> Load(string file)
    {
        var cut = DateTime.UtcNow.AddDays(-7);
        try
        {
            return File.ReadLines(file).Select(l => l.Split(','))
                .Where(p => p.Length is 3 or 4)
                .Select(p => new Point(new DateTime(long.Parse(p[0], CultureInfo.InvariantCulture), DateTimeKind.Utc),
                    int.Parse(p[1], CultureInfo.InvariantCulture), p[2] == "1", p.Length == 4 ? int.Parse(p[3], CultureInfo.InvariantCulture) : 0))
                .Where(p => p.Utc > cut).ToList();
        }
        catch { return new(); } // missing or damaged file: start a fresh history
    }

    public void AddActive(int seconds) => pendingActive += seconds;

    // One point per change, at least every 10 minutes.
    public void Record(int pct, bool charging)
    {
        var last = Points.LastOrDefault();
        if (last != null && last.Pct == pct && last.Charging == charging && DateTime.UtcNow - last.Utc < TimeSpan.FromMinutes(10)) return;
        var p = new Point(DateTime.UtcNow, pct, charging, pendingActive);
        pendingActive = 0;
        if (last != null) Count(Points, p);
        Points.Add(p);
        if (file == "") return;
        SaveStats();
        try
        {
            Directory.CreateDirectory(Dir);
            if (Points.Count == 1 || Points[0].Utc < DateTime.UtcNow.AddDays(-7)) // rewrite now and then to drop old points
            {
                Points.RemoveAll(x => x.Utc < DateTime.UtcNow.AddDays(-7));
                File.WriteAllLines(file, Points.Select(Line));
            }
            else File.AppendAllText(file, Line(p) + Environment.NewLine);
        }
        catch { } // history is a nice-to-have; never stop the strip over it
    }

    static string Line(Point p) => $"{p.Utc.Ticks},{p.Pct},{(p.Charging ? 1 : 0)},{p.ActiveSec}";

    // Splits the history at every charge into discharge stretches.
    public static List<Stretch> Stretches(IReadOnlyList<Point> pts)
    {
        var r = new List<Stretch>();
        int start = 0, rise = RiseFor(pts), low = pts.Count > 0 ? pts[0].Pct : 0;
        for (int i = 1; i <= pts.Count; i++)
        {
            // a charge: the charging flag, or a rise of at least two steps above the lowest level since the last one
            bool charge = i < pts.Count && (pts[i].Charging || pts[i].Pct - low >= rise);
            if (i < pts.Count) low = charge ? pts[i].Pct : Math.Min(low, pts[i].Pct);
            if (i < pts.Count && !charge) continue;
            if (i - 1 > start)
            {
                int reached = start + 1;
                while (reached < i - 1 && pts[reached].Pct != pts[i - 1].Pct) reached++;
                double use = 0, reachedUse = 0;
                for (int k = start + 1; k < i; k++) // use between points belongs to the later one
                {
                    use += pts[k].ActiveSec / 3600.0;
                    if (k <= reached) reachedUse += pts[k].ActiveSec / 3600.0;
                }
                r.Add(new Stretch(pts[start], pts[i - 1], use, charge, pts[reached], reachedUse));
            }
            start = i;
        }
        return r;
    }

    // Learned drain: % per hour of use (if use was measured) and % per clock hour, averaged over every
    // stretch of at least 30 minutes with a drop, so it improves with each discharge. Null = not enough data yet.
    public static (double? perUseHour, double? perHour) Rates(IReadOnlyList<Point> pts)
    {
        double drop = 0, hours = 0, use = 0, useDrop = 0;
        foreach (var s in Stretches(pts).Where(s => s.RateHours >= 0.5 && s.Drop > 0))
        {
            drop += s.Drop; hours += s.RateHours;
            if (s.ReachedUse >= 0.25) { useDrop += s.Drop; use += s.ReachedUse; } // stretches recorded before use tracking have none
        }
        return (use > 0 ? useDrop / use : null, hours > 0 ? drop / hours : null);
    }

    public static double? DrainPerHour(IReadOnlyList<Point> pts) => Rates(pts).perHour;

    // The most recent measured cycle that started near full and ended with a charge: exactly how long it lasted.
    public static Stretch? LastFullCycle(IReadOnlyList<Point> pts) =>
        Stretches(pts).LastOrDefault(s => s.EndedByCharge && s.From.Pct >= 95 && s.Drop >= 20);
}
