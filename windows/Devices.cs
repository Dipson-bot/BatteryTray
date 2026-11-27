using System.Text.RegularExpressions;
using Windows.Devices.Enumeration;
using Windows.Devices.HumanInterfaceDevice;

enum Kind { Mouse, Keyboard, Headset, Gamepad, Speaker, Pen, Phone, Other }

// One battery-powered device: the 2.4 GHz mouse, or any connected Bluetooth device that reports a battery.
sealed class Device
{
    public required string Key { get; init; }
    public string Name = "";
    public Kind Kind;
    public string Via = "";
    public int Pct;
    public bool Charging, Asleep;
    public required History Hist { get; init; }

    public string Glyph => Kind switch // Segoe Fluent Icons
    {
        Kind.Mouse => "",
        Kind.Keyboard => "",
        Kind.Headset => "",
        Kind.Gamepad => "",
        Kind.Speaker => "",
        Kind.Pen => "",
        Kind.Phone => "",
        _ => "", // Bluetooth
    };

    public string KindName => Kind switch
    {
        Kind.Mouse => "Mouse", Kind.Keyboard => "Keyboard", Kind.Headset => "Headphones", Kind.Gamepad => "Controller",
        Kind.Speaker => "Speaker", Kind.Pen => "Pen", Kind.Phone => "Phone", _ => "Device",
    };

    // Windows does not say what a Bluetooth device is, so guess from its name (and hands-free = audio).
    public static Kind Guess(string name, bool handsFree)
    {
        var n = " " + name.ToLowerInvariant() + " ";
        bool Has(params string[] w) => w.Any(n.Contains);
        if (Has("keyboard", " kb ", " keys", "keychron")) return Kind.Keyboard;
        if (Has("mouse", " mice")) return Kind.Mouse;
        if (Has("controller", "gamepad", "xbox", "dualsense", "dualshock", "joy-con", "8bitdo")) return Kind.Gamepad;
        if (Has(" pen ", "stylus", "pencil")) return Kind.Pen;
        if (Has("speaker", "soundbar", " boom", " flip", " charge ")) return Kind.Speaker;
        if (Has("bud", "pods", "headset", "headphone", "earphone", " tws", " wh-", " wf-", "audio")) return Kind.Headset;
        if (Has("phone", " galaxy s", " pixel ")) return Kind.Phone;
        return handsFree ? Kind.Headset : Kind.Other;
    }

    // "Ultima atom 520 pro Hands-Free AG" -> "Ultima atom 520 pro"
    public static string CleanName(string name) =>
        Regex.Replace(name, @"\s+(Hands-Free( AG)?|Avrcp Transport|Stereo|LE)$", "", RegexOptions.IgnoreCase).Trim();
}

static class Readers
{
    const string BattKey = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2"; // battery % Windows shows in Settings
    const string ConnKey = "{83DA6326-97A6-4088-9453-A1923F573B29} 15"; // device connected

    public record Bt(string Address, string Name, int Pct, bool HandsFree);

    // Connected Bluetooth devices with a battery level: Bluetooth LE (BTHLE) and classic hands-free audio (BTHENUM).
    public static async Task<List<Bt>> Bluetooth()
    {
        var found = new Dictionary<string, Bt>();
        foreach (var aqs in new[] { "System.Devices.DeviceInstanceId:~<\"BTHLE\\DEV_\"", "System.Devices.DeviceInstanceId:~<\"BTHENUM\\\"" })
        {
            var all = await DeviceInformation.FindAllAsync(aqs, new[] { BattKey, ConnKey }, DeviceInformationKind.Device);
            foreach (var d in all)
            {
                if (!d.Properties.TryGetValue(BattKey, out var b) || b is not byte pct || pct > 100) continue;
                if (!d.Properties.TryGetValue(ConnKey, out var c) || c is not true) continue;
                var addr = Regex.Match(d.Id, @"(?:Dev_|&|_)([0-9A-Fa-f]{12})(?:_|\\|$)").Groups[1].Value.ToLowerInvariant();
                if (addr == "") addr = Regex.Replace(d.Name.ToLowerInvariant(), "[^a-z0-9]", "");
                found.TryAdd(addr, new Bt(addr, d.Name.Trim(), pct, d.Id.StartsWith("BTHENUM", StringComparison.OrdinalIgnoreCase)));
            }
        }
        return found.Values.ToList();
    }

    // The HS6219 2.4 GHz receiver (32C2:0027). Null = no receiver plugged in.
    // Protocol: vendor collection FF0F:0001, output report 0E 20 (16 bytes) -> input 0E 20 ... (32 bytes),
    // b[8] & 0x7F = battery %, b[8] bit 7 = charging, b[9] bit 7 = mouse online (awake). Checked on real hardware.
    public static (int pct, bool online, bool charging)? Dongle()
    {
        try
        {
            var sel = HidDevice.GetDeviceSelector(0xFF0F, 0x0001, 0x32C2, 0x0027);
            var dev = DeviceInformation.FindAllAsync(sel).AsTask().Result.FirstOrDefault();
            if (dev == null) return null;
            using var h = Native.CreateFile(dev.Id, 0xC0000000, 3, IntPtr.Zero, 3, 0x40000000, IntPtr.Zero);
            if (h.IsInvalid) return null;
            using var fs = new FileStream(h, FileAccess.ReadWrite, 32, true);
            var tx = new byte[16]; tx[0] = 0x0E; tx[1] = 0x20;
            // WriteFile got no reply in testing; the SET_REPORT path (HidD_SetOutputReport) does.
            if (!Native.HidD_SetOutputReport(h, tx, tx.Length)) return (0, false, false);
            for (int i = 0; i < 5; i++)
            {
                var rx = new byte[32];
                var t = fs.ReadAsync(rx, 0, 32);
                if (!t.Wait(1000)) break;
                if (t.Result == 32 && rx[0] == 0x0E && rx[1] == 0x20) return Parse(rx);
            }
            return (0, false, false);
        }
        catch { return null; } // receiver unplugged mid-query
    }

    public static (int pct, bool online, bool charging) Parse(byte[] b) => (b[8] & 0x7F, (b[9] & 0x80) != 0, (b[8] & 0x80) != 0);
}
