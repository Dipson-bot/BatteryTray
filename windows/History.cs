using System.Globalization;

// Battery history of one device in %LOCALAPPDATA%\BatteryTray: "utc-ticks,percent,charging,active-seconds" per
// line, kept 7 days. active-seconds = time the device was in use since the previous point (0 when unknown).
sealed class History
{
    public record Point(DateTime Utc, int Pct, bool Charging, int ActiveSec = 0);

    // A rise this big (or the charging flag) means the device was charged; smaller rises are reading noise.
    const int ChargeRise = 5;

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
        }
        catch
        {
            // first run with counters: start them from the history already recorded
            if (Points.Count > 0) Since = Points[0].Utc;
            for (int i = 1; i < Points.Count; i++) Count(Points[i - 1], Points[i]);
        }
    }

    void Count(Point prev, Point p)
    {
        bool charged = (p.Charging && !prev.Charging) || (!prev.Charging && p.Pct - prev.Pct >= ChargeRise);
        if (charged) Charges++;
        else if (!p.Charging && p.Pct < prev.Pct) Discharged += prev.Pct - p.Pct;
    }

    void SaveStats()
    {
        try { File.WriteAllLines(statsFile, new[] { $"since={Since.Ticks}", $"charges={Charges}", $"discharged={Discharged}" }); }
        catch { } // counters are a nice-to-have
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
        if (last != null) Count(last, p);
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
        int start = 0;
        for (int i = 1; i <= pts.Count; i++)
        {
            bool charge = i < pts.Count && (pts[i].Charging || pts[i].Pct - pts[i - 1].Pct >= ChargeRise);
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
