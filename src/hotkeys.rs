//! Global hotkeys (RegisterHotKey): enable/disable toggle, manual trigger,
//! dictation record. Applied live; failures are reported to the user.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};

use crate::app::App;
use crate::config::Hotkey;

pub const ID_TOGGLE: i32 = 1;
pub const ID_TRIGGER: i32 = 2;
pub const ID_DICTATE: i32 = 3;

fn mods(hk: &Hotkey) -> HOT_KEY_MODIFIERS {
    let mut m = 0u32;
    if hk.ctrl {
        m |= MOD_CONTROL.0;
    }
    if hk.alt {
        m |= MOD_ALT.0;
    }
    if hk.shift {
        m |= MOD_SHIFT.0;
    }
    if hk.win {
        m |= MOD_WIN.0;
    }
    m |= MOD_NOREPEAT.0;
    HOT_KEY_MODIFIERS(m)
}

/// (Re)register all hotkeys; returns the list of human-readable failures.
pub fn register_all(app: &App) -> Vec<String> {
    let hwnd = app.hwnd_main;
    unregister_all(hwnd);
    let mut fails = Vec::new();
    for (id, hk) in [
        (ID_TOGGLE, &app.cfg.keys.toggle),
        (ID_TRIGGER, &app.cfg.keys.trigger),
        (ID_DICTATE, &app.cfg.keys.dictate),
    ] {
        let Some(vk) = hk.vk() else {
            fails.push(hk.label());
            continue;
        };
        unsafe {
            if RegisterHotKey(hwnd, id, mods(hk), vk).is_err() {
                fails.push(hk.label());
            }
        }
    }
    fails
}

pub fn unregister_all(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, ID_TOGGLE);
        let _ = UnregisterHotKey(hwnd, ID_TRIGGER);
        let _ = UnregisterHotKey(hwnd, ID_DICTATE);
    }
}
