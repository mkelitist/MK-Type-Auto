//! System tray icon + context menu.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NOTIFYICONDATAW, NOTIFY_ICON_DATA_FLAGS, NOTIFY_ICON_MESSAGE, NIF_ICON,
    NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    SetForegroundWindow, TrackPopupMenu, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON,
};

use crate::platform::Wide;

pub const WM_APP_TRAY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

// context-menu command ids
pub const CMD_TOGGLE: usize = 2001;
pub const CMD_SETTINGS: usize = 2002;
pub const CMD_ABOUT: usize = 2003;
pub const CMD_EXIT: usize = 2004;

fn nid(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut n: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    n.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = hwnd;
    n.uID = 1;
    n
}

pub fn add(hwnd: HWND, hicon: windows::Win32::UI::WindowsAndMessaging::HICON, tip: &str) -> bool {
    let mut n = nid(hwnd);
    n.uFlags = NOTIFY_ICON_DATA_FLAGS(NIF_MESSAGE.0 | NIF_ICON.0 | NIF_TIP.0);
    n.uCallbackMessage = WM_APP_TRAY;
    n.hIcon = hicon;
    let tip16: Vec<u16> = tip.encode_utf16().take(127).collect();
    n.szTip[..tip16.len()].copy_from_slice(&tip16);
    unsafe { Shell_NotifyIconW(NOTIFY_ICON_MESSAGE(NIM_ADD.0), &n).as_bool() }
}

pub fn remove(hwnd: HWND) {
    let n = nid(hwnd);
    unsafe {
        let _ = Shell_NotifyIconW(NOTIFY_ICON_MESSAGE(NIM_DELETE.0), &n);
    }
}

pub fn update(
    hwnd: HWND,
    hicon: windows::Win32::UI::WindowsAndMessaging::HICON,
    tip: &str,
) {
    let mut n = nid(hwnd);
    n.uFlags = NOTIFY_ICON_DATA_FLAGS(NIF_MESSAGE.0 | NIF_ICON.0 | NIF_TIP.0);
    n.uCallbackMessage = WM_APP_TRAY;
    n.hIcon = hicon;
    let tip16: Vec<u16> = tip.encode_utf16().take(127).collect();
    n.szTip[..tip16.len()].copy_from_slice(&tip16);
    unsafe {
        let _ = Shell_NotifyIconW(NOTIFY_ICON_MESSAGE(NIM_MODIFY.0), &n);
    }
}

thread_local! {
    static ICONS: std::cell::RefCell<Option<(
        windows::Win32::UI::WindowsAndMessaging::HICON,
        windows::Win32::UI::WindowsAndMessaging::HICON,
    )>> = std::cell::RefCell::new(None);
}

/// Update icon + tooltip after an enable/disable or settings change.
/// UI thread only.
pub fn refresh(app: &crate::app::App) {
    let icons = ICONS.with(|c| {
        let mut cell = c.borrow_mut();
        *cell.get_or_insert_with(|| {
            (
                crate::platform::load_icon(crate::assets::ICON_ON),
                crate::platform::load_icon(crate::assets::ICON_OFF),
            )
        })
    });
    let tip = if app.enabled {
        "MK-Type-Auto — پیشنهاد واژه (فعال)"
    } else {
        "MK-Type-Auto — پیشنهاد واژه (غیرفعال)"
    };
    update(
        app.hwnd_main,
        if app.enabled { icons.0 } else { icons.1 },
        tip,
    );
}

/// Show the context menu; returns the chosen command id (0 = dismissed).
pub fn show_menu(hwnd: HWND, enabled: bool) -> usize {
    unsafe {
        let menu = match CreatePopupMenu() {
            Ok(m) => m,
            Err(_) => return 0,
        };
        let t = Wide::new(if enabled {
            "پیشنهاد واژه‌ها: روشن"
        } else {
            "پیشنهاد واژه‌ها: خاموش"
        });
        let _ = AppendMenuW(
            menu,
            MF_STRING | if enabled { MF_CHECKED } else { Default::default() },
            CMD_TOGGLE,
            t.ptr(),
        );
        let s = Wide::new("تنظیمات…");
        let _ = AppendMenuW(menu, MF_STRING, CMD_SETTINGS, s.ptr());
        let a = Wide::new("درباره و راهنما");
        let _ = AppendMenuW(menu, MF_STRING, CMD_ABOUT, a.ptr());
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let x = Wide::new("خروج");
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT, x.ptr());

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // classic tray-menu workaround: make our thread foreground so the
        // menu dismisses when clicking elsewhere
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        )
        .0 as usize;
        let _ = DestroyMenu(menu);
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::WM_NULL,
            WPARAM(0),
            LPARAM(0),
        );
        cmd
    }
}

/// Marker for values only used under certain cfgs.
#[allow(dead_code)]
fn _keep(_l: LRESULT) {}
