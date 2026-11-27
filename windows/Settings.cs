// %LOCALAPPDATA%\BatteryTray\settings.txt:
//   order=key1,key2,...  the user's device order on the taskbar strip
//   tray=key1,...        devices hidden in the notification area (behind the ^ arrow) instead of on the strip
//   newtray=0|1          new devices start in the notification area too
// (version 1.1-1.2 wrote "mode=tray" for "every device in the notification area"; read as such.)
static class Settings
{
    static readonly string FilePath = Path.Combine(History.Dir, "settings.txt");
    public static List<string> Order = new();
    public static HashSet<string> Tray = new();
    public static bool NewToTray;
    static bool legacyAllTray;

    public static void Load()
    {
        try
        {
            foreach (var line in File.ReadAllLines(FilePath))
            {
                var kv = line.Split('=', 2);
                if (kv.Length != 2) continue;
                var v = kv[1].Trim();
                if (kv[0] == "order") Order = v.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries).ToList();
                if (kv[0] == "tray") Tray = v.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries).ToHashSet();
                if (kv[0] == "newtray") NewToTray = v == "1";
                if (kv[0] == "mode" && v == "tray") NewToTray = legacyAllTray = true;
            }
        }
        catch { } // no settings yet: everything on the strip, default order
    }

    public static void Save()
    {
        try
        {
            Directory.CreateDirectory(History.Dir);
            File.WriteAllLines(FilePath, new[] { $"order={string.Join(",", Order)}", $"tray={string.Join(",", Tray)}", $"newtray={(NewToTray ? 1 : 0)}" });
        }
        catch { } // settings are a nice-to-have
    }

    // A device seen for the first time: remembered, and put in the notification area if new devices go there.
    public static void Seen(string key)
    {
        if (Order.Contains(key) && !legacyAllTray) return;
        if (!Order.Contains(key)) Order.Add(key);
        if (NewToTray || legacyAllTray) Tray.Add(key);
        Save();
    }

    public static bool InTray(string key) => Tray.Contains(key);

    // Devices in the user's order; ones never placed yet go after them (mouse first, then by name).
    public static List<Device> Sort(IEnumerable<Device> devs) =>
        devs.OrderBy(d => Order.IndexOf(d.Key) is var i and >= 0 ? i : int.MaxValue)
            .ThenBy(d => d.Key == "mouse" ? 0 : 1).ThenBy(d => d.Name).ToList();

    public static void Remember(IEnumerable<Device> ordered)
    {
        var keys = ordered.Select(d => d.Key).ToList();
        Order = keys.Concat(Order.Where(k => !keys.Contains(k))).ToList(); // keep the place of devices not shown now
        Save();
    }
}
