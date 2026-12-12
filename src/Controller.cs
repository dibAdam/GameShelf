using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

namespace GameShelf
{
    // The DualShock 4 itself: battery level and light bar colour, talked to directly over USB/Bluetooth
    // (alongside DS4Windows, which keeps handling the buttons), plus a short rumble through the Xbox-mode pad.
    public class Controller
    {
        public static readonly Controller Instance = new Controller();

        public int Battery = -1;          // 0-100, -1 = unknown
        public bool Charging;
        public bool Found;
        public bool Bluetooth;
        bool lightbarOn = true;
        byte[] lastColor;
        readonly object gate = new object();

        // ------------------------------------------------------------ HID plumbing

        [StructLayout(LayoutKind.Sequential)]
        struct SP_DEVICE_INTERFACE_DATA { public int cbSize; public Guid InterfaceClassGuid; public int Flags; public IntPtr Reserved; }

        [StructLayout(LayoutKind.Sequential)]
        struct HIDD_ATTRIBUTES { public int Size; public ushort VendorID; public ushort ProductID; public ushort VersionNumber; }

        [StructLayout(LayoutKind.Sequential)]
        struct HIDP_CAPS
        {
            public ushort Usage, UsagePage, InputReportByteLength, OutputReportByteLength, FeatureReportByteLength;
            [MarshalAs(UnmanagedType.ByValArray, SizeConst = 17)] public ushort[] Reserved;
            public ushort NumberLinkCollectionNodes, NumberInputButtonCaps, NumberInputValueCaps, NumberInputDataIndices,
                          NumberOutputButtonCaps, NumberOutputValueCaps, NumberOutputDataIndices,
                          NumberFeatureButtonCaps, NumberFeatureValueCaps, NumberFeatureDataIndices;
        }

        [DllImport("hid.dll")] static extern void HidD_GetHidGuid(out Guid g);
        [DllImport("hid.dll")] static extern bool HidD_GetAttributes(SafeFileHandle h, ref HIDD_ATTRIBUTES a);
        [DllImport("hid.dll")] static extern bool HidD_GetPreparsedData(SafeFileHandle h, out IntPtr data);
        [DllImport("hid.dll")] static extern bool HidD_FreePreparsedData(IntPtr data);
        [DllImport("hid.dll")] static extern int HidP_GetCaps(IntPtr data, ref HIDP_CAPS caps);
        [DllImport("setupapi.dll", SetLastError = true)] static extern IntPtr SetupDiGetClassDevs(ref Guid g, IntPtr e, IntPtr w, int flags);
        [DllImport("setupapi.dll", SetLastError = true)] static extern bool SetupDiEnumDeviceInterfaces(IntPtr set, IntPtr info, ref Guid g, int i, ref SP_DEVICE_INTERFACE_DATA d);
        [DllImport("setupapi.dll", SetLastError = true, CharSet = CharSet.Auto)] static extern bool SetupDiGetDeviceInterfaceDetail(IntPtr set, ref SP_DEVICE_INTERFACE_DATA d, IntPtr detail, int size, out int required, IntPtr info);
        [DllImport("setupapi.dll")] static extern bool SetupDiDestroyDeviceInfoList(IntPtr set);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Auto)]
        static extern SafeFileHandle CreateFile(string name, uint access, uint share, IntPtr sec, uint disp, uint flags, IntPtr template);

        static readonly HashSet<ushort> Ds4Pids = new HashSet<ushort> { 0x05C4, 0x09CC, 0x0BA0 };

        class Dev { public string Path; public int InLen, OutLen; }

        static List<string> HidPaths()
        {
            var list = new List<string>();
            Guid g; HidD_GetHidGuid(out g);
            var set = SetupDiGetClassDevs(ref g, IntPtr.Zero, IntPtr.Zero, 0x12);   // PRESENT | DEVICEINTERFACE
            if (set == IntPtr.Zero || set == new IntPtr(-1)) return list;
            try
            {
                for (int i = 0; i < 256; i++)
                {
                    var d = new SP_DEVICE_INTERFACE_DATA(); d.cbSize = Marshal.SizeOf(d);
                    if (!SetupDiEnumDeviceInterfaces(set, IntPtr.Zero, ref g, i, ref d)) break;
                    int need;
                    SetupDiGetDeviceInterfaceDetail(set, ref d, IntPtr.Zero, 0, out need, IntPtr.Zero);
                    var buf = Marshal.AllocHGlobal(need);
                    try
                    {
                        Marshal.WriteInt32(buf, IntPtr.Size == 8 ? 8 : 6);
                        if (SetupDiGetDeviceInterfaceDetail(set, ref d, buf, need, out need, IntPtr.Zero))
                            list.Add(Marshal.PtrToStringAuto(new IntPtr(buf.ToInt64() + 4)));
                    }
                    finally { Marshal.FreeHGlobal(buf); }
                }
            }
            finally { SetupDiDestroyDeviceInfoList(set); }
            return list;
        }

        static SafeFileHandle Open(string path, bool overlapped)
        {
            // read/write, shared with DS4Windows
            return CreateFile(path, 0xC0000000, 3, IntPtr.Zero, 3, overlapped ? 0x40000000u : 0, IntPtr.Zero);
        }

        Dev cached;
        DateTime cachedAt;

        Dev Find()
        {
            if (cached != null && (DateTime.UtcNow - cachedAt).TotalSeconds < 30) return cached;
            cached = null;
            foreach (var p in HidPaths())
            {
                using (var h = CreateFile(p, 0, 3, IntPtr.Zero, 3, 0, IntPtr.Zero))
                {
                    if (h.IsInvalid) continue;
                    var a = new HIDD_ATTRIBUTES(); a.Size = Marshal.SizeOf(a);
                    if (!HidD_GetAttributes(h, ref a) || a.VendorID != 0x054C || !Ds4Pids.Contains(a.ProductID)) continue;
                    IntPtr pd;
                    if (!HidD_GetPreparsedData(h, out pd)) continue;
                    var caps = new HIDP_CAPS();
                    HidP_GetCaps(pd, ref caps);
                    HidD_FreePreparsedData(pd);
                    if (caps.InputReportByteLength == 0) continue;
                    cached = new Dev { Path = p, InLen = caps.InputReportByteLength, OutLen = caps.OutputReportByteLength };
                    cachedAt = DateTime.UtcNow;
                    break;
                }
            }
            return cached;
        }

        // ------------------------------------------------------------ battery

        // Reads one report from the controller (about a millisecond's worth) and takes the battery level from it.
        public void RefreshBattery()
        {
            lock (gate)
            {
                try
                {
                    var d = Find();
                    Found = d != null;
                    if (d == null) { Battery = -1; return; }
                    Bluetooth = d.InLen > 64;
                    using (var h = Open(d.Path, true))
                    {
                        if (h.IsInvalid) { cached = null; return; }
                        using (var fs = new FileStream(h, FileAccess.ReadWrite, Math.Max(64, d.InLen), true))
                        {
                            var buf = new byte[d.InLen];
                            for (int attempt = 0; attempt < 6; attempt++)
                            {
                                var t = fs.ReadAsync(buf, 0, buf.Length);
                                if (!t.Wait(400)) return;
                                int n = t.Result;
                                int at;
                                if (buf[0] == 0x11 && n >= 33) at = 32;          // Bluetooth full report
                                else if (buf[0] == 0x01 && n >= 31 && !Bluetooth) at = 30;   // USB
                                else continue;                                     // Bluetooth short report: no battery in it
                                byte b = buf[at];
                                Charging = (b & 0x10) != 0;
                                int lvl = b & 0x0F;
                                Battery = Math.Min(100, Charging ? lvl * 100 / 11 : lvl * 100 / 8);
                                if (Charging && lvl >= 11) Battery = 100;
                                return;
                            }
                        }
                    }
                }
                catch (Exception ex) { Log.Error(ex); }
            }
        }

        // ------------------------------------------------------------ light bar

        public void SetLightbarEnabled(bool on)
        {
            lightbarOn = on;
            if (!on) lastColor = null;
        }

        // Sets the light bar. Runs in the background; quietly does nothing without a controller.
        public void SetLightbar(byte r, byte g, byte b)
        {
            if (!lightbarOn) return;
            if (lastColor != null && lastColor[0] == r && lastColor[1] == g && lastColor[2] == b) return;
            lastColor = new[] { r, g, b };
            Write(r, g, b);
        }

        // Sends the current colour again. DS4Windows puts its own colour back whenever it (re)connects the
        // controller or loads a profile, so GameShelf repeats its colour after those moments.
        public void Reassert()
        {
            var c = lastColor;
            if (lightbarOn && c != null) Write(c[0], c[1], c[2]);
        }

        void Write(byte r, byte g, byte b)
        {
            Task.Run(() =>
            {
                lock (gate)
                {
                    try
                    {
                        var d = Find();
                        if (d == null) return;
                        using (var h = Open(d.Path, false))
                        {
                            if (h.IsInvalid) { cached = null; return; }
                            byte[] rep;
                            if (d.InLen > 64)
                            {
                                // Bluetooth output report 0x11 with a CRC-32 at the end
                                rep = new byte[78];
                                rep[0] = 0x11; rep[1] = 0xC4; rep[3] = 0xF6;   // 0xC4: HID + CRC, 4 ms input rate (same as DS4Windows); 0xF6: light bar + flash, rumble untouched
                                rep[8] = r; rep[9] = g; rep[10] = b;
                                var crcIn = new byte[75]; crcIn[0] = 0xA2; Array.Copy(rep, 0, crcIn, 1, 74);
                                uint crc = Crc32(crcIn);
                                rep[74] = (byte)crc; rep[75] = (byte)(crc >> 8); rep[76] = (byte)(crc >> 16); rep[77] = (byte)(crc >> 24);
                            }
                            else
                            {
                                rep = new byte[Math.Max(32, (int)d.OutLen)];
                                rep[0] = 0x05; rep[1] = 0x06;
                                rep[6] = r; rep[7] = g; rep[8] = b;
                            }
                            using (var fs = new FileStream(h, FileAccess.Write, rep.Length, false)) fs.Write(rep, 0, rep.Length);
                        }
                    }
                    catch (Exception ex) { cached = null; Log.Error(ex); }
                }
            });
        }

        static uint[] crcTable;
        static uint Crc32(byte[] data)
        {
            if (crcTable == null)
            {
                var t = new uint[256];
                for (uint i = 0; i < 256; i++) { uint c = i; for (int k = 0; k < 8; k++) c = (c & 1) != 0 ? 0xEDB88320 ^ (c >> 1) : c >> 1; t[i] = c; }
                crcTable = t;
            }
            uint crc = 0xFFFFFFFF;
            foreach (var x in data) crc = crcTable[(crc ^ x) & 0xFF] ^ (crc >> 8);
            return ~crc;
        }

        // ------------------------------------------------------------ rumble (through the Xbox-mode pad DS4Windows makes)

        [StructLayout(LayoutKind.Sequential)] struct VIBRATION { public ushort Left, Right; }
        [DllImport("xinput1_4.dll", EntryPoint = "XInputSetState")] static extern uint XInputSetState(uint index, ref VIBRATION v);

        public int PadIndex = -1;
        int pulseId;

        public void Pulse(double strength, int ms)
        {
            if (PadIndex < 0) return;
            uint idx = (uint)PadIndex;
            int id = Interlocked.Increment(ref pulseId);
            var v = new VIBRATION { Left = (ushort)(strength * 0.6 * 65535), Right = (ushort)(strength * 65535) };
            try { XInputSetState(idx, ref v); } catch { return; }
            Task.Delay(ms).ContinueWith(_ =>
            {
                if (id != pulseId) return;
                var off = new VIBRATION();
                try { XInputSetState(idx, ref off); } catch { }
            });
        }
    }
}
