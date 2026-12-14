//! The DualShock 4 itself (Controller in version 2): battery level and light bar colour, talked to directly
//! over USB/Bluetooth HID (alongside DS4Windows, which keeps handling the buttons), plus a short rumble
//! through the Xbox-mode pad DS4Windows makes.
//!
//! One process-wide instance: `Controller::instance()`. Every method can be called from any thread;
//! `refresh_battery` blocks (up to about 2.5 s), the light bar is written on a background thread.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetPreparsedData, HidP_GetCaps, HIDD_ATTRIBUTES,
    HIDP_CAPS, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{ERROR_IO_PENDING, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_OVERLAPPED, FILE_SHARE_MODE, OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};

use crate::{win32, xinput};

/// Sony
pub const VENDOR_ID: u16 = 0x054C;
/// DualShock 4 (first model), DualShock 4 (second model), the Sony wireless adapter
pub const DS4_PIDS: [u16; 3] = [0x05C4, 0x09CC, 0x0BA0];

#[derive(Clone, Debug)]
struct Dev {
    path: String,
    in_len: usize,
    out_len: usize,
}

struct Hid {
    cached: Option<Dev>,
    cached_at: Instant,
}

struct Light {
    on: bool,
    last: Option<[u8; 3]>,
}

pub struct Controller {
    /// the device cache; held while talking to the controller (C#'s `gate`)
    gate: Mutex<Hid>,
    light: Mutex<Light>,
    battery: AtomicI32,
    charging: AtomicBool,
    found: AtomicBool,
    bluetooth: AtomicBool,
    pad_index: AtomicI32,
    pulse_id: AtomicI32,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Controller {
    /// The one controller object (Controller.Instance).
    pub fn instance() -> &'static Controller {
        static C: OnceLock<Controller> = OnceLock::new();
        C.get_or_init(|| Controller {
            gate: Mutex::new(Hid { cached: None, cached_at: Instant::now() }),
            light: Mutex::new(Light { on: true, last: None }),
            battery: AtomicI32::new(-1),
            charging: AtomicBool::new(false),
            found: AtomicBool::new(false),
            bluetooth: AtomicBool::new(false),
            pad_index: AtomicI32::new(-1),
            pulse_id: AtomicI32::new(0),
        })
    }

    /// 0-100, -1 = unknown (as of the last `refresh_battery`).
    pub fn battery(&self) -> i32 {
        self.battery.load(Ordering::Relaxed)
    }
    pub fn charging(&self) -> bool {
        self.charging.load(Ordering::Relaxed)
    }
    /// A DualShock 4 was found at the last `refresh_battery`.
    pub fn found(&self) -> bool {
        self.found.load(Ordering::Relaxed)
    }
    /// It's connected over Bluetooth (as of the last `refresh_battery`).
    pub fn bluetooth(&self) -> bool {
        self.bluetooth.load(Ordering::Relaxed)
    }
    /// The XInput slot (0-3) of the Xbox-mode pad, -1 = none. The UI sets it from its pad polling.
    pub fn pad_index(&self) -> i32 {
        self.pad_index.load(Ordering::Relaxed)
    }
    pub fn set_pad_index(&self, i: i32) {
        self.pad_index.store(i, Ordering::Relaxed)
    }

    // ------------------------------------------------------------ battery

    /// Reads one report from the controller (about a millisecond's worth) and takes the battery level from it.
    /// Blocks for up to 6 × 400 ms when the controller sends only short reports or none.
    pub fn refresh_battery(&self) {
        let mut hid = lock(&self.gate);
        let Some(d) = find(&mut hid) else {
            self.found.store(false, Ordering::Relaxed);
            self.battery.store(-1, Ordering::Relaxed);
            return;
        };
        self.found.store(true, Ordering::Relaxed);
        let bt = d.in_len > 64;
        self.bluetooth.store(bt, Ordering::Relaxed);
        let Some(h) = open(&d.path, true) else {
            hid.cached = None;
            return;
        };
        let r = self.read_battery(h, d.in_len, bt);
        win32::close(h);
        if let Err(e) = r {
            gs_core::log::err("Controller.RefreshBattery", &e);
        }
    }

    fn read_battery(&self, h: HANDLE, in_len: usize, bt: bool) -> windows::core::Result<()> {
        let ev = unsafe { CreateEventW(None, true, false, None)? };
        let r = (|| {
            let mut buf = vec![0u8; in_len.max(1)];
            for _attempt in 0..6 {
                let mut ov = OVERLAPPED { hEvent: ev, ..Default::default() };
                let mut n = 0u32;
                unsafe {
                    ResetEvent(ev)?;
                    if let Err(e) = ReadFile(h, Some(&mut buf), None, Some(&mut ov)) {
                        if e.code() != ERROR_IO_PENDING.to_hresult() {
                            return Err(e);
                        }
                    }
                    if WaitForSingleObject(ev, 400) != WAIT_OBJECT_0 {
                        // nothing within 400 ms: give up (the read is cancelled before the buffer goes away)
                        let _ = CancelIoEx(h, Some(&ov));
                        let _ = GetOverlappedResult(h, &ov, &mut n, true);
                        return Ok(());
                    }
                    GetOverlappedResult(h, &ov, &mut n, false)?;
                }
                if let Some((level, charging)) = battery_from_report(&buf, n as usize, bt) {
                    self.charging.store(charging, Ordering::Relaxed);
                    self.battery.store(level, Ordering::Relaxed);
                    return Ok(());
                }
            }
            Ok(())
        })();
        win32::close(ev);
        r
    }

    // ------------------------------------------------------------ light bar

    /// Turns the light-bar matching on or off (off forgets the last colour, so the next one is sent).
    pub fn set_lightbar_enabled(&self, on: bool) {
        let mut l = lock(&self.light);
        l.on = on;
        if !on {
            l.last = None;
        }
    }

    /// Sets the light bar. Runs in the background; quietly does nothing without a controller,
    /// when matching is off or when it's the colour sent last.
    pub fn set_lightbar(&self, r: u8, g: u8, b: u8) {
        {
            let mut l = lock(&self.light);
            if !l.on {
                return;
            }
            if l.last == Some([r, g, b]) {
                return;
            }
            l.last = Some([r, g, b]);
        }
        write(r, g, b);
    }

    /// Sends the current colour again. DS4Windows puts its own colour back whenever it (re)connects the
    /// controller or loads a profile, so GameShelf repeats its colour after those moments.
    pub fn reassert(&self) {
        let c = {
            let l = lock(&self.light);
            if l.on {
                l.last
            } else {
                None
            }
        };
        if let Some(c) = c {
            write(c[0], c[1], c[2]);
        }
    }

    // ------------------------------------------------------------ rumble

    /// A short rumble through the Xbox-mode pad (`pad_index`): strength 0-1, for `ms` milliseconds.
    /// Does nothing without a pad. A newer pulse cancels the stopping of an older one.
    pub fn pulse(&self, strength: f64, ms: i32) {
        let pad = self.pad_index();
        if pad < 0 {
            return;
        }
        let idx = pad as u32;
        let id = self.pulse_id.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        let (left, right) = pulse_speeds(strength);
        if !xinput::set_vibration(idx, left, right) {
            return;
        }
        let ms = ms.max(0) as u64;
        let _ = std::thread::Builder::new().name("Controller.Pulse".into()).spawn(move || {
            std::thread::sleep(Duration::from_millis(ms));
            if Controller::instance().pulse_id.load(Ordering::SeqCst) != id {
                return;
            }
            xinput::set_vibration(idx, 0, 0);
        });
    }
}

/// The motor speeds of a pulse: (left = strength × 0.6, right = strength), 0-65535.
pub fn pulse_speeds(strength: f64) -> (u16, u16) {
    ((strength * 0.6 * 65535.0) as u16, (strength * 65535.0) as u16)
}

/// Sends a light-bar colour on a background thread.
fn write(r: u8, g: u8, b: u8) {
    let _ = std::thread::Builder::new().name("Controller.Write".into()).spawn(move || {
        let c = Controller::instance();
        let mut hid = lock(&c.gate);
        let Some(d) = find(&mut hid) else { return };
        let Some(h) = open(&d.path, false) else {
            hid.cached = None;
            return;
        };
        let rep = lightbar_report(d.in_len, d.out_len, r, g, b);
        let mut written = 0u32;
        let res = unsafe { WriteFile(h, Some(&rep), Some(&mut written), None) };
        win32::close(h);
        if let Err(e) = res {
            hid.cached = None;
            gs_core::log::err("Controller.Write", &e);
        }
    });
}

/// The output report that sets the light bar, byte for byte as version 2 built it.
/// Bluetooth (input reports longer than 64 bytes): report 0x11, 78 bytes, CRC-32 at the end.
/// USB: report 0x05, max(32, output report length) bytes.
pub fn lightbar_report(in_len: usize, out_len: usize, r: u8, g: u8, b: u8) -> Vec<u8> {
    if in_len > 64 {
        let mut rep = vec![0u8; 78];
        // 0xC4: HID + CRC, 4 ms input rate (same as DS4Windows); 0xF6: light bar + flash, rumble untouched
        rep[0] = 0x11;
        rep[1] = 0xC4;
        rep[3] = 0xF6;
        rep[8] = r;
        rep[9] = g;
        rep[10] = b;
        let mut crc_in = [0u8; 75];
        crc_in[0] = 0xA2;
        crc_in[1..75].copy_from_slice(&rep[0..74]);
        let crc = crc32(&crc_in);
        rep[74..78].copy_from_slice(&crc.to_le_bytes());
        rep
    } else {
        let mut rep = vec![0u8; out_len.max(32)];
        rep[0] = 0x05;
        rep[1] = 0x06;
        rep[6] = r;
        rep[7] = g;
        rep[8] = b;
        rep
    }
}

/// Battery level (0-100) and charging from an input report of `n` bytes, or None when the report has no
/// battery in it (a Bluetooth short report). Full Bluetooth reports (0x11) have it at byte 32, USB (0x01) at 30.
pub fn battery_from_report(buf: &[u8], n: usize, bluetooth: bool) -> Option<(i32, bool)> {
    let first = *buf.first()?;
    let at = if first == 0x11 && n >= 33 {
        32
    } else if first == 0x01 && n >= 31 && !bluetooth {
        30
    } else {
        return None;
    };
    let b = *buf.get(at)?;
    let charging = b & 0x10 != 0;
    let lvl = (b & 0x0F) as i32;
    let mut battery = (if charging { lvl * 100 / 11 } else { lvl * 100 / 8 }).min(100);
    if charging && lvl >= 11 {
        battery = 100;
    }
    Some((battery, charging))
}

/// CRC-32 (IEEE, reflected, polynomial 0xEDB88320), as the DualShock 4 checks it on Bluetooth reports.
pub fn crc32(data: &[u8]) -> u32 {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, e) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 };
            }
            *e = c;
        }
        t
    });
    let mut crc = 0xFFFF_FFFFu32;
    for &x in data {
        crc = t[((crc ^ x as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

// ------------------------------------------------------------ HID plumbing

fn hid_paths() -> Vec<String> {
    let mut list = Vec::new();
    unsafe {
        let g = HidD_GetHidGuid();
        let Ok(set) = SetupDiGetClassDevsW(Some(&g), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) else {
            return list;
        };
        if set.is_invalid() {
            return list;
        }
        for i in 0..256u32 {
            let mut d = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(set, None, &g, i, &mut d).is_err() {
                break;
            }
            let mut need = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &d, None, 0, Some(&mut need), None);
            if need < 8 {
                continue;
            }
            // u32s keep the buffer aligned for the structure
            let mut buf = vec![0u32; (need as usize).div_ceil(4)];
            let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &d, Some(detail), need, Some(&mut need), None).is_ok() {
                let words = std::slice::from_raw_parts(buf.as_ptr() as *const u16, buf.len() * 2);
                let path = &words[2..];
                let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
                list.push(String::from_utf16_lossy(&path[..len]));
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    list
}

/// Opens the device read/write, shared with DS4Windows. None when it can't be opened.
fn open(path: &str, overlapped: bool) -> Option<HANDLE> {
    open_with(path, 0xC000_0000, overlapped)
}

fn open_with(path: &str, access: u32, overlapped: bool) -> Option<HANDLE> {
    let w = win32::wide(path);
    let flags = if overlapped { FILE_FLAG_OVERLAPPED } else { FILE_FLAGS_AND_ATTRIBUTES(0) };
    unsafe { CreateFileW(PCWSTR(w.as_ptr()), access, FILE_SHARE_MODE(3), None, OPEN_EXISTING, flags, None).ok() }
        .filter(|h| !h.is_invalid())
}

/// The first DualShock 4 among the HID devices (remembered for 30 s).
fn find(hid: &mut Hid) -> Option<Dev> {
    if let Some(d) = &hid.cached {
        if hid.cached_at.elapsed() < Duration::from_secs(30) {
            return Some(d.clone());
        }
    }
    hid.cached = None;
    for p in hid_paths() {
        let Some(h) = open_with(&p, 0, false) else { continue };
        let dev = unsafe { probe(h, &p) };
        win32::close(h);
        if let Some(d) = dev {
            hid.cached = Some(d);
            hid.cached_at = Instant::now();
            break;
        }
    }
    hid.cached.clone()
}

unsafe fn probe(h: HANDLE, path: &str) -> Option<Dev> {
    let mut a = HIDD_ATTRIBUTES { Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32, ..Default::default() };
    if !HidD_GetAttributes(h, &mut a) || a.VendorID != VENDOR_ID || !DS4_PIDS.contains(&a.ProductID) {
        return None;
    }
    let mut pd = PHIDP_PREPARSED_DATA::default();
    if !HidD_GetPreparsedData(h, &mut pd) {
        return None;
    }
    let mut caps = HIDP_CAPS::default();
    let _ = HidP_GetCaps(pd, &mut caps);
    let _ = HidD_FreePreparsedData(pd);
    if caps.InputReportByteLength == 0 {
        return None;
    }
    Some(Dev { path: path.to_string(), in_len: caps.InputReportByteLength as usize, out_len: caps.OutputReportByteLength as usize })
}

/// What `find` sees, for the read-only device check: (path, input report length, output report length).
pub fn probe_device() -> Option<(String, usize, usize)> {
    let c = Controller::instance();
    let mut hid = lock(&c.gate);
    find(&mut hid).map(|d| (d.path, d.in_len, d.out_len))
}

/// Every HID device interface with its vendor and product id (for diagnostics; nothing is sent).
pub fn hid_devices() -> Vec<(String, u16, u16)> {
    let mut out = Vec::new();
    for p in hid_paths() {
        let Some(h) = open_with(&p, 0, false) else { continue };
        let mut a = HIDD_ATTRIBUTES { Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32, ..Default::default() };
        if unsafe { HidD_GetAttributes(h, &mut a) } {
            out.push((p, a.VendorID, a.ProductID));
        }
        win32::close(h);
    }
    out
}
