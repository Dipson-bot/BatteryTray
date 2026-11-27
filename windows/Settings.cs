// %LOCALAPPDATA%\BatteryTray\settings.txt: "mode=strip|tray" and "order=key1,key2,..." (the user's device order).
static class Settings
{
    static readonly string FilePath = Path.Combine(History.Dir, "settings.txt");
    public static bool TrayIcons;
    public static List<string> Order = new();

    public static void Load()
    {
        try
        {
            foreach (var line in File.ReadAllLines(FilePath))
            {
                var kv = line.Split('=', 2);
                if (kv.Length != 2) continue;
                if (kv[0] == "mode") TrayIcons = kv[1].Trim() == "tray";
                if (kv[0] == "order") Order = kv[1].Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries).ToList();
            }
        }
        catch { } // no settings yet: strip mode, default order
    }

    public static void Save()
    {
        try
        {
            Directory.CreateDirectory(History.Dir);
            File.WriteAllLines(FilePath, new[] { $"mode={(TrayIcons ? "tray" : "strip")}", $"order={string.Join(",", Order)}" });
        }
        catch { } // settings are a nice-to-have
    }

    // Devices in the user's order; ones never placed yet go after them (mouse first, then by name).
    public static List<Device> Sort(IEnumerable<Device> devs) =>
        devs.OrderBy(d => Order.IndexOf(d.Key) is var i and >= 0 ? i : int.MaxValue)
            .ThenBy(d => d.Key == "mouse" ? 0 : 1).ThenBy(d => d.Name).ToList();

    public static void Remember(IEnumerable<Device> ordered)
    {
        var keys = ordered.Select(d => d.Key).ToList();
        Order = keys.Concat(Order.Where(k => !keys.Contains(k))).ToList(); // keep the place of devices not connected now
        Save();
    }
}
