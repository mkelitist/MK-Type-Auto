//! Windows platform helpers: paths, DPI, fonts, single-instance, autostart,
//! UTF-16 strings.

use std::path::PathBuf;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE};
use windows::Win32::Graphics::Gdi::{
    AddFontResourceExW, FR_PRIVATE, FONT_RESOURCE_CHARACTERISTICS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext;

use crate::assets;

/// A UTF-16 string kept alive alongside its pointer.
pub struct Wide(Vec<u16>);

impl Wide {
    pub fn new(s: &str) -> Wide {
        Wide(s.encode_utf16().chain(std::iter::once(0)).collect())
    }
    pub fn ptr(&self) -> windows::core::PCWSTR {
        windows::core::PCWSTR(self.0.as_ptr())
    }
}

pub fn app_dir() -> PathBuf {
    let base = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::current_exe().unwrap().parent().map(PathBuf::from).unwrap_or_default());
    let d = base.join("MK-Type-Auto");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn set_dpi_awareness() {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    unsafe {
        // PerMonitorV2; if unsupported (older Win10) fall back to v1.
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_err() {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE);
        }
    }
}

pub fn hinstance() -> HINSTANCE {
    unsafe {
        let hm = GetModuleHandleW(None).ok().expect("module handle");
        HINSTANCE(hm.0)
    }
}

/// Write the embedded Vazirmatn fonts to disk (once) and register them
/// privately for this process. Returns true if at least one loaded.
pub fn install_fonts() -> bool {
    let dir = app_dir().join("fonts");
    let _ = std::fs::create_dir_all(&dir);
    let mut ok = false;
    let fonts: &[(&str, &[u8])] = &[
        ("Vazirmatn-Regular.ttf", assets::FONT_REGULAR),
        ("Vazirmatn-Bold.ttf", assets::FONT_BOLD),
        ("Vazirmatn-Medium.ttf", assets::FONT_MEDIUM),
    ];
    for (name, bytes) in fonts {
        let path = dir.join(name);
        if !path.exists() {
            let _ = std::fs::write(&path, bytes);
        }
        let p = Wide::new(&path.to_string_lossy());
        let n = unsafe { AddFontResourceExW(p.ptr(), FONT_RESOURCE_CHARACTERISTICS(FR_PRIVATE.0), None) };
        ok = ok || n > 0;
    }
    ok
}

/// Returns false if another instance is already running.
pub fn single_instance() -> bool {
    let name = Wide::new("Local\\MK-Type-Auto-5A17-Singleton");
    unsafe {
        match CreateMutexW(None, false, name.ptr()) {
            Ok(_) => GetLastError() != ERROR_ALREADY_EXISTS,
            Err(_) => true,
        }
    }
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "MK-Type-Auto";

pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let exe = std::env::current_exe()
                .map(|p| format!("\"{}\"", p.to_string_lossy()))
                .unwrap_or_default();
            if exe.is_empty() {
                return;
            }
            let mut key = HKEY::default();
            let sub = Wide::new(RUN_KEY);
            let name = Wide::new(RUN_VALUE);
            let r = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub.ptr(),
                0,
                None,
                REG_OPTION_NON_VOLATILE,
                REG_SAM_FLAGS(0x0001 | 0x0002 | 0x0004 | 0x0010 | 0x0020), // KEY_QUERY|SET|CREATE|READ|WRITE
                None,
                &mut key,
                None,
            );
            if r.is_ok() {
                let mut wide: Vec<u16> = exe.encode_utf16().collect();
                wide.push(0);
                let bytes: Vec<u8> = wide.iter().flat_map(|&u| u.to_le_bytes()).collect();
                let _ = RegSetValueExW(
                    key,
                    name.ptr(),
                    0,
                    REG_VALUE_TYPE(REG_SZ.0),
                    Some(&bytes),
                );
                let _ = RegCloseKey(key);
            }
        } else {
            let mut key = HKEY::default();
            let sub = Wide::new(RUN_KEY);
            let name = Wide::new(RUN_VALUE);
            if RegOpenKeyExW(HKEY_CURRENT_USER, sub.ptr(), 0, REG_SAM_FLAGS(0x0001), &mut key)
                .is_ok()
            {
                let _ = RegDeleteValueW(key, name.ptr());
                let _ = RegCloseKey(key);
            }
        }
    }
}

/// Build an HICON from embedded .ico bytes.
pub fn load_icon(bytes: &[u8]) -> windows::Win32::UI::WindowsAndMessaging::HICON {
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, GetSystemMetrics, HICON, LR_DEFAULTCOLOR, SM_CXSMICON,
        SM_CYSMICON,
    };
    unsafe {
        let (cx, cy) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        CreateIconFromResourceEx(bytes, true, 0x0003_0000, cx, cy, LR_DEFAULTCOLOR)
            .unwrap_or(HICON::default())
    }
}


