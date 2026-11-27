// Start Menu shortcut (so Windows search finds the app) and the optional Startup shortcut (start with Windows).
// Both point at wherever the exe runs from, and are fixed up on every start if the folder was moved.
static class Shortcuts
{
    static string StartMenu => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), "BatteryTray.lnk");
    static string Startup => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Startup), "BatteryTray.lnk");
    static string Exe => Environment.ProcessPath!;

    public static bool StartsWithWindows => File.Exists(Startup);

    public static void Ensure()
    {
        try
        {
            if (Target(StartMenu) != Exe) Make(StartMenu);
            if (File.Exists(Startup) && Target(Startup) != Exe) Make(Startup); // folder moved: keep starting the right copy
        }
        catch { } // shortcuts are a convenience; the strip works without them
    }

    public static void SetStartup(bool on)
    {
        try
        {
            if (on) Make(Startup);
            else File.Delete(Startup);
        }
        catch { }
    }

    static dynamic Shell() => Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell")!)!;

    static string? Target(string lnk) => File.Exists(lnk) ? (string)Shell().CreateShortcut(lnk).TargetPath : null;

    static void Make(string lnk)
    {
        var s = Shell().CreateShortcut(lnk);
        s.TargetPath = Exe;
        s.WorkingDirectory = AppContext.BaseDirectory;
        s.Description = "Battery levels of your wireless devices";
        s.Save();
    }
}
