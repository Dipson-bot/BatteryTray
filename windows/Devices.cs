using System.Text;
using System.Text.RegularExpressions;
using Microsoft.Win32.SafeHandles;
using Windows.Devices.Bluetooth;
using Windows.Devices.Bluetooth.GenericAttributeProfile;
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
    public string Address = "";               // Bluetooth address (12 hex digits); "" for the receiver's mouse on 2.4 GHz
    public List<(string key, string value)> Specs = new();
    public DateTime SpecsAt;                  // when Specs were last read
    public bool KindFromDevice;               // kind reported by the device itself, not guessed from the name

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
                var addr = Regex.Match(d.Id, @"(?:Dev_|&|_)([0-9A-Fa-f]{12})(?:_|\\|$)").Groups[1].Value.ToLowerInvariant();
                bool classic = d.Id.StartsWith("BTHENUM", StringComparison.OrdinalIgnoreCase);
                bool connected = d.Properties.TryGetValue(ConnKey, out var c) && c is true;
                // classic hands-free entries (earbuds, headsets) keep "connected" false even while connected:
                // ask the Bluetooth API for the device's real state instead
                if (!connected && classic && addr != "") connected = await ClassicConnected(addr);
                if (!connected) continue;
                if (addr == "") addr = Regex.Replace(d.Name.ToLowerInvariant(), "[^a-z0-9]", "");
                found.TryAdd(addr, new Bt(addr, d.Name.Trim(), pct, classic));
            }
        }
        return found.Values.ToList();
    }

    public record Quiet(string Address, string Name);

    // Connected Bluetooth devices that give Windows no battery level (e.g. keyboards in their Bluetooth 3.0 mode),
    // so the window can say why they are missing instead of looking empty.
    public static async Task<List<Quiet>> ConnectedWithoutBattery(IEnumerable<string> withBattery)
    {
        var skip = withBattery.ToHashSet();
        var r = new List<Quiet>();
        foreach (var aqs in new[] { "System.Devices.DeviceInstanceId:~<\"BTHLE\\DEV_\"", "System.Devices.DeviceInstanceId:~<\"BTHENUM\\DEV_\"" })
        {
            var all = await DeviceInformation.FindAllAsync(aqs, new[] { ConnKey }, DeviceInformationKind.Device);
            foreach (var d in all)
            {
                if (!d.Properties.TryGetValue(ConnKey, out var c) || c is not true) continue;
                var addr = Regex.Match(d.Id, @"DEV_([0-9A-Fa-f]{12})", RegexOptions.IgnoreCase).Groups[1].Value.ToLowerInvariant();
                if (addr == "" || skip.Contains(addr) || r.Any(q => q.Address == addr)) continue;
                r.Add(new Quiet(addr, d.Name.Trim()));
            }
        }
        return r;
    }

    static async Task<bool> ClassicConnected(string address)
    {
        try
        {
            using var dev = await BluetoothDevice.FromBluetoothAddressAsync(Convert.ToUInt64(address, 16));
            return dev?.ConnectionStatus == BluetoothConnectionStatus.Connected;
        }
        catch { return false; } // radio off or device gone
    }

    // Bluetooth address of a paired device by name, connected or not (12 hex digits), or "".
    public static async Task<string> PairedAddress(string name)
    {
        var all = await DeviceInformation.FindAllAsync("System.Devices.DeviceInstanceId:~<\"BTHLE\\DEV_\"", null, DeviceInformationKind.Device);
        var d = all.FirstOrDefault(x => x.Name.Trim() == name);
        return d == null ? "" : Regex.Match(d.Id, @"Dev_([0-9A-Fa-f]{12})").Groups[1].Value.ToLowerInvariant();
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

    // ---- device details (read-only queries) ----

    // Receiver and mouse details: firmware (0x21 receiver, 0x61 mouse), paired mouse ID (0x2D), current mode with
    // polling rate and DPI step (0x60), DPI steps (0x62). The mouse answers only while awake.
    public static List<(string, string)> ReceiverSpecs()
    {
        var r = new List<(string, string)>();
        try
        {
            var sel = HidDevice.GetDeviceSelector(0xFF0F, 0x0001, 0x32C2, 0x0027);
            var dev = DeviceInformation.FindAllAsync(sel).AsTask().Result.FirstOrDefault();
            if (dev == null) return r;
            using var h = Native.CreateFile(dev.Id, 0xC0000000, 3, IntPtr.Zero, 3, 0x40000000, IntPtr.Zero);
            if (h.IsInvalid) return r;
            using var fs = new FileStream(h, FileAccess.ReadWrite, 32, true);
            var serial = new StringBuilder(128);
            Native.HidD_GetSerialNumberString(h, serial, 256);
            r.Add(("Receiver", "HS6219 2.4 GHz receiver"));
            r.Add(("Receiver USB ID", "32C2:0027"));
            if (serial.Length > 0) r.Add(("Receiver serial", serial.ToString()));
            if (Ask(h, fs, 0x21) is { } rx) r.Add(("Receiver firmware", Firmware(rx)));
            if (Ask(h, fs, 0x2D) is { } pair && pair[2..6].Any(b => b != 0)) r.Add(("Paired mouse ID", BitConverter.ToUInt32(pair, 2).ToString("X8")));
            if (Ask(h, fs, 0x61) is { } mo) r.Add(("Mouse firmware", Firmware(mo)));
            if (Ask(h, fs, 0x60) is { } set)
            {
                int mode = set[2] & 3, b = set[4 + mode];
                r.Add(("Polling rate (2.4 GHz)", new[] { 125, 250, 500, 1000 }[(b >> 4) & 3] + " Hz"));
                if (Ask(h, fs, 0x62) is { } dpi)
                {
                    int steps = dpi[3..11].Count(x => x != 0xFF);
                    if (steps > 0) r.Add(("DPI step", $"{(b & 7) + 1} of {steps}"));
                }
            }
        }
        catch { } // receiver unplugged: show what was read
        return r;
    }

    static string Firmware(byte[] b)
    {
        var name = Encoding.ASCII.GetString(b, 22, 8).TrimEnd('\0', ' ');
        return (name.Length > 0 && name.All(c => c >= 32 && c < 127) ? name + " " : "") + $"{b[18]:X2}.{b[19]:X2}";
    }

    static byte[]? Ask(SafeFileHandle h, FileStream fs, byte op)
    {
        var tx = new byte[16]; tx[0] = 0x0E; tx[1] = op;
        if (!Native.HidD_SetOutputReport(h, tx, tx.Length)) return null;
        for (int i = 0; i < 5; i++)
        {
            var rx = new byte[32];
            var t = fs.ReadAsync(rx, 0, 32);
            if (!t.Wait(600)) return null;
            if (t.Result == 32 && rx[0] == 0x0E && rx[1] == op) return rx;
        }
        return null;
    }

    // Bluetooth details: address, and for Bluetooth LE the Device Information service (manufacturer, model,
    // firmware, IDs) from Windows' cache, plus the device's own type (appearance / class of device).
    public static async Task<(List<(string, string)> specs, Kind? kind)> BluetoothSpecs(string address)
    {
        var r = new List<(string, string)>();
        Kind? kind = null;
        if (address.Length != 12) return (r, kind);
        r.Add(("Bluetooth address", string.Join(":", Enumerable.Range(0, 6).Select(i => address.Substring(i * 2, 2).ToUpperInvariant()))));
        ulong addr = Convert.ToUInt64(address, 16);
        try
        {
            using var le = await BluetoothLEDevice.FromBluetoothAddressAsync(addr);
            if (le != null)
            {
                r.Add(("Connection", "Bluetooth Low Energy"));
                if (le.Appearance.Category == BluetoothLEAppearanceCategories.HumanInterfaceDevice)
                    kind = le.Appearance.SubCategory switch
                    {
                        1 => Kind.Keyboard, 2 => Kind.Mouse, 3 or 4 => Kind.Gamepad, 5 or 6 or 7 => Kind.Pen, _ => null,
                    };
                var svc = await le.GetGattServicesForUuidAsync(GattServiceUuids.DeviceInformation, BluetoothCacheMode.Cached);
                foreach (var s in svc.Services)
                    using (s)
                    {
                        var chars = await s.GetCharacteristicsAsync(BluetoothCacheMode.Cached);
                        foreach (var c in chars.Characteristics)
                        {
                            var v = await c.ReadValueAsync(BluetoothCacheMode.Cached);
                            if (v.Status != GattCommunicationStatus.Success) continue;
                            var b = new byte[v.Value.Length];
                            Windows.Storage.Streams.DataReader.FromBuffer(v.Value).ReadBytes(b);
                            var id = c.Uuid.ToString().Substring(4, 4);
                            var text = Encoding.UTF8.GetString(b).Trim('\0', ' ');
                            var label = id switch
                            {
                                "2a29" => "Manufacturer", "2a24" => "Model", "2a25" => "Serial number",
                                "2a27" => "Hardware version", "2a26" => "Firmware version", "2a28" => "Software version", _ => null,
                            };
                            if (label != null && text.Length > 0 && text.All(ch => !char.IsControl(ch))) r.Add((label, text));
                            if (id == "2a50" && b.Length >= 7) // PnP ID: source, vendor, product, version (little-endian)
                                r.Add(("Vendor / product ID", $"{BitConverter.ToUInt16(b, 1):X4}:{BitConverter.ToUInt16(b, 3):X4} (version {BitConverter.ToUInt16(b, 5):X4})"));
                        }
                    }
                return (r, kind);
            }
            using var classic = await BluetoothDevice.FromBluetoothAddressAsync(addr);
            if (classic != null)
            {
                r.Add(("Connection", "Bluetooth Classic"));
                var cod = classic.ClassOfDevice;
                kind = cod.MajorClass switch
                {
                    BluetoothMajorClass.AudioVideo => Kind.Headset,
                    BluetoothMajorClass.Phone => Kind.Phone,
                    BluetoothMajorClass.Peripheral => cod.MinorClass switch
                    {
                        BluetoothMinorClass.PeripheralJoystick or BluetoothMinorClass.PeripheralGamepad => Kind.Gamepad,
                        BluetoothMinorClass.PeripheralDigitalPen => Kind.Pen,
                        _ => ((int)cod.RawValue & 0xC0) switch { 0x40 => Kind.Keyboard, 0x80 => Kind.Mouse, _ => null },
                    },
                    _ => null,
                };
                r.Add(("Device class", $"{cod.MajorClass} / {cod.MinorClass}"));
            }
        }
        catch { } // radio off or device gone: show the address only
        return (r, kind);
    }
}
