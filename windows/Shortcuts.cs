// Start Menu shortcut (so Windows search finds the app) and the optional Startup shortcut (start with Windows).
// Both point at wherever the exe runs from, and are fixed up on every start if the folder was moved.
static class Shortcuts
{
    static string StartMenu => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Programs), "BatteryTray.lnk");
    static string Startup => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Startup), "BatteryTray.lnk");
    static string Exe => Environment.ProcessPath!;
    public const string Background = "--background"; // started at sign-in: taskbar only, no window

    public static bool StartsWithWindows => File.Exists(Startup);

    public static void Ensure()
    {
        try
        {
            if (Target(StartMenu) != (Exe, "")) Make(StartMenu, "");
            // folder moved, or made by an older version: start the right copy, quietly (no window at sign-in)
            if (File.Exists(Startup) && Target(Startup) != (Exe, Background)) Make(Startup, Background);
        }
        catch { } // shortcuts are a convenience; the strip works without them
    }

    public static void SetStartup(bool on)
    {
        try
        {
            if (on) Make(Startup, Background);
            else File.Delete(Startup);
        }
        catch { }
    }

    static dynamic Shell() => Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell")!)!;

    static (string, string)? Target(string lnk)
    {
        if (!File.Exists(lnk)) return null;
        var s = Shell().CreateShortcut(lnk);
        return ((string)s.TargetPath, (string)s.Arguments);
    }

    static void Make(string lnk, string args)
    {
        var s = Shell().CreateShortcut(lnk);
        s.TargetPath = Exe;
        s.Arguments = args;
        s.WorkingDirectory = AppContext.BaseDirectory;
        s.Description = "Battery levels of your wireless devices";
        s.Save();
    }
}
