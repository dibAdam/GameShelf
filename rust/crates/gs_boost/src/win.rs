//! The Windows calls PcBoost needs: WMI queries, FindFirstFile, GetFullPathName, the power overlay
//! (powrprof.dll, looked up at run time because older Windows versions don't have it) and the power status.

use std::sync::OnceLock;
use windows::core::{BSTR, GUID, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, RPC_E_CHANGED_MODE};
use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, FindNextFileW, GetFullPathNameW, WIN32_FIND_DATAW};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE,
    RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BSTR};
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemLocator, WbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY,
    WBEM_INFINITE,
};

/// Runs a WQL query in root\cimv2 and returns one property of every result (None where it is null or not text).
pub fn wmi_strings(query: &str, property: &str) -> windows::core::Result<Vec<Option<String>>> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        // S_OK / S_FALSE: ours to undo. RPC_E_CHANGED_MODE: the thread already uses COM (STA), which works too.
        let undo = hr.is_ok();
        if hr.is_err() && hr != RPC_E_CHANGED_MODE {
            return Err(hr.into());
        }
        let r = wmi_query(query, property);
        if undo {
            CoUninitialize();
        }
        r
    }
}

unsafe fn wmi_query(query: &str, property: &str) -> windows::core::Result<Vec<Option<String>>> {
    let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
    let svc = locator.ConnectServer(&BSTR::from("ROOT\\CIMV2"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
    CoSetProxyBlanket(&svc, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
    let en: IEnumWbemClassObject =
        svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(query), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
    let name = HSTRING::from(property);
    let mut out = Vec::new();
    loop {
        let mut objs: [Option<IWbemClassObject>; 1] = [None];
        let mut returned = 0u32;
        let hr = en.Next(WBEM_INFINITE, &mut objs, &mut returned);
        if hr.is_err() {
            return Err(hr.into());
        }
        if returned == 0 {
            break;
        }
        let Some(obj) = objs[0].take() else { break };
        let mut v = VARIANT::default();
        if obj.Get(PCWSTR(name.as_ptr()), 0, &mut v, None, None).is_ok() {
            let text = if v.Anonymous.Anonymous.vt == VT_BSTR { Some(v.Anonymous.Anonymous.Anonymous.bstrVal.to_string()) } else { None };
            let _ = VariantClear(&mut v);
            out.push(text);
        } else {
            out.push(None);
        }
    }
    Ok(out)
}

/// Path.GetFullPath (falls back to the path as given).
pub fn full_path(p: &str) -> String {
    let h = HSTRING::from(p);
    unsafe {
        let need = GetFullPathNameW(&h, None, None);
        if need == 0 {
            return p.to_string();
        }
        let mut buf = vec![0u16; need as usize + 1];
        let n = GetFullPathNameW(&h, Some(&mut buf), None) as usize;
        if n == 0 || n > buf.len() {
            return p.to_string();
        }
        String::from_utf16_lossy(&buf[..n])
    }
}

/// Directory.GetFiles(dir, pattern) (dirs = false) or Directory.GetDirectories(dir) (dirs = true, pattern "*"):
/// the names, in the order Windows lists them. Err where .NET threw (folder missing, access denied...).
pub fn find(dir: &str, pattern: &str, dirs: bool) -> Result<Vec<String>, ()> {
    let search = HSTRING::from(crate::pc_boost::path_combine(dir, pattern));
    let mut data = WIN32_FIND_DATAW::default();
    let mut out = Vec::new();
    unsafe {
        let h = match FindFirstFileW(&search, &mut data) {
            Ok(h) => h,
            Err(e) => {
                let code = e.code();
                return if code == ERROR_FILE_NOT_FOUND.to_hresult() || code == ERROR_NO_MORE_FILES.to_hresult() {
                    Ok(out)
                } else {
                    Err(())
                };
            }
        };
        loop {
            let len = data.cFileName.iter().position(|&c| c == 0).unwrap_or(data.cFileName.len());
            let name = String::from_utf16_lossy(&data.cFileName[..len]);
            let is_dir = data.dwFileAttributes & 0x10 != 0;
            if name != "." && name != ".." && is_dir == dirs {
                out.push(name);
            }
            if FindNextFileW(h, &mut data).is_err() {
                break;
            }
        }
        let _ = FindClose(h);
    }
    Ok(out)
}

type GetOverlayFn = unsafe extern "system" fn(*mut GUID) -> u32;
type SetOverlayFn = unsafe extern "system" fn(GUID) -> u32;

struct Powrprof {
    get: Option<GetOverlayFn>,
    set: Option<SetOverlayFn>,
}

fn powrprof() -> &'static Powrprof {
    static P: OnceLock<Powrprof> = OnceLock::new();
    P.get_or_init(|| unsafe {
        let Ok(m) = LoadLibraryW(&HSTRING::from("powrprof.dll")) else { return Powrprof { get: None, set: None } };
        let get = GetProcAddress(m, PCSTR(c"PowerGetEffectiveOverlayScheme".as_ptr() as *const u8));
        let set = GetProcAddress(m, PCSTR(c"PowerSetActiveOverlayScheme".as_ptr() as *const u8));
        Powrprof {
            get: get.map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, GetOverlayFn>(f)),
            set: set.map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, SetOverlayFn>(f)),
        }
    })
}

/// PowerGetEffectiveOverlayScheme. Err("missing ...") when Windows doesn't have it, Err("error N") when it fails.
pub fn get_overlay() -> Result<u128, String> {
    let f = powrprof().get.ok_or_else(|| "missing PowerGetEffectiveOverlayScheme in powrprof.dll".to_string())?;
    let mut g = GUID::zeroed();
    let r = unsafe { f(&mut g) };
    if r != 0 {
        return Err(format!("error {r}"));
    }
    Ok(g.to_u128())
}

/// PowerSetActiveOverlayScheme: Ok(its return code), Err("missing ...") when Windows doesn't have it.
pub fn set_overlay(guid: u128) -> Result<u32, String> {
    let f = powrprof().set.ok_or_else(|| "missing PowerSetActiveOverlayScheme in powrprof.dll".to_string())?;
    Ok(unsafe { f(GUID::from_u128(guid)) })
}

/// (ACLineStatus, BatteryFlag) from GetSystemPowerStatus; zeros if it fails (what .NET's PowerStatus read then).
pub fn power_status() -> (u8, u8) {
    let mut st = SYSTEM_POWER_STATUS::default();
    let _ = unsafe { GetSystemPowerStatus(&mut st) };
    (st.ACLineStatus, st.BatteryFlag)
}
