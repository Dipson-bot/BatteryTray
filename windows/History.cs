using System.Globalization;

// Battery history in %LOCALAPPDATA%\BatteryTray\history.csv: "utc-ticks,percent,charging,active-seconds", kept
// 7 days. active-seconds = time the mouse was awake (in use) since the previous point; older rows have none (0).
static class History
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

    static readonly string FilePath = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "BatteryTray", "history.csv");
    public static readonly List<Point> Points = Load();
    static int pendingActive; // seconds of use not yet written with a point

    static List<Point> Load()
    {
        var cut = DateTime.UtcNow.AddDays(-7);
        try
        {
            return File.ReadLines(FilePath).Select(l => l.Split(','))
                .Where(p => p.Length is 3 or 4)
                .Select(p => new Point(new DateTime(long.Parse(p[0], CultureInfo.InvariantCulture), DateTimeKind.Utc),
                    int.Parse(p[1], CultureInfo.InvariantCulture), p[2] == "1", p.Length == 4 ? int.Parse(p[3], CultureInfo.InvariantCulture) : 0))
                .Where(p => p.Utc > cut).ToList();
        }
        catch { return new(); } // missing or damaged file: start a fresh history
    }

    public static void AddActive(int seconds) => pendingActive += seconds;

    // One point per change, at least every 10 minutes.
    public static void Record(int pct, bool charging)
    {
        var last = Points.LastOrDefault();
        if (last != null && last.Pct == pct && last.Charging == charging && DateTime.UtcNow - last.Utc < TimeSpan.FromMinutes(10)) return;
        var p = new Point(DateTime.UtcNow, pct, charging, pendingActive);
        pendingActive = 0;
        Points.Add(p);
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(FilePath)!);
            if (Points.Count == 1 || Points[0].Utc < DateTime.UtcNow.AddDays(-7)) // rewrite now and then to drop old points
            {
                Points.RemoveAll(x => x.Utc < DateTime.UtcNow.AddDays(-7));
                File.WriteAllLines(FilePath, Points.Select(Line));
            }
            else File.AppendAllText(FilePath, Line(p) + Environment.NewLine);
        }
        catch { } // history is a nice-to-have; never stop the strip over it
    }

    static string Line(Point p) => $"{p.Utc.Ticks},{p.Pct},{(p.Charging ? 1 : 0)},{p.ActiveSec}";

    // Splits the history at every charge or rise into discharge stretches.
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

    // Learned drain: % per hour of use (if use was measured) and % per hour of clock time, averaged over every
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
