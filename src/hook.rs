//! Global low-level keyboard & mouse hooks: the typing state machine.
//!
//! The keyboard hook mirrors what you type (decoding real Unicode characters
//! through the active keyboard layout — so Shift+Space on the standard
//! Persian layout correctly produces ZWNJ), builds the current word, shows
//! suggestions under the caret, and swallows keys only when it acts
//! (complete / navigate / dismiss). Our own SendInput is tagged "injected"
//! and ignored, so completions never feed back into the buffer.
//!
//! Everything runs on the UI thread inside `with_app`; the only Win32 calls
//! made while holding that borrow are non-dispatching ones (SendInput,
//! SetTimer, ULW presentation happens after the POPUP borrow is released).

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, ToUnicodeEx, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN,
    VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_RWIN,
    VK_SHIFT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetWindowThreadProcessId, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    LLKHF_LOWER_IL_INJECTED, MSLLHOOKSTRUCT, SetWindowsHookExW, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_SYSKEYDOWN,
};

use crate::app::{with_app, App};
use crate::config::CompleteKey;
use crate::popup;
use crate::text;
use crate::{caret, sender};

static HOOK_KB: AtomicIsize = AtomicIsize::new(0);
static HOOK_MS: AtomicIsize = AtomicIsize::new(0);

pub fn install() -> bool {
    unsafe {
        let hinst = crate::platform::hinstance();
        let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), hinst, 0);
        let ms = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hinst, 0);
        let ok = kb.is_ok() && ms.is_ok();
        if let Ok(h) = kb {
            HOOK_KB.store(h.0 as usize as isize, Ordering::SeqCst);
        }
        if let Ok(h) = ms {
            HOOK_MS.store(h.0 as usize as isize, Ordering::SeqCst);
        }
        ok
    }
}

pub fn uninstall() {
    unsafe {
        let kb = HOOK_KB.swap(0, Ordering::SeqCst);
        let ms = HOOK_MS.swap(0, Ordering::SeqCst);
        if kb != 0 {
            let _ = UnhookWindowsHookEx(windows::Win32::UI::WindowsAndMessaging::HHOOK(
                kb as *mut core::ffi::c_void,
            ));
        }
        if ms != 0 {
            let _ = UnhookWindowsHookEx(windows::Win32::UI::WindowsAndMessaging::HHOOK(
                ms as *mut core::ffi::c_void,
            ));
        }
    }
}

// ---------------------------------------------------------------------------
// mouse hook — a click anywhere resets the word buffer and hides the popup
// (clicks on the popup itself are allowed through to select a suggestion)

unsafe extern "system" fn mouse_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wp.0 as u32;
        if msg == WM_LBUTTONDOWN || msg == windows::Win32::UI::WindowsAndMessaging::WM_RBUTTONDOWN
            || msg == windows::Win32::UI::WindowsAndMessaging::WM_MBUTTONDOWN
            || msg == windows::Win32::UI::WindowsAndMessaging::WM_XBUTTONDOWN
        {
            let st = &*(lp.0 as *const MSLLHOOKSTRUCT);
            let injected = st.flags & 0x1 != 0; // LLMHF_INJECTED
            if !injected {
                if !popup::contains_point(st.pt.x, st.pt.y) {
                    with_app(|a| {
                        reset_buffer(a);
                    });
                }
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

// ---------------------------------------------------------------------------
// keyboard hook

unsafe extern "system" fn keyboard_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wp.0 as u32;
        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            let st = &*(lp.0 as *const KBDLLHOOKSTRUCT);
            let injected = st.flags.contains(LLKHF_INJECTED)
                || st.flags.contains(LLKHF_LOWER_IL_INJECTED);
            if !injected {
                let swallow = with_app(|a| handle_key(a, st.vkCode, st.scanCode));
                if swallow {
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

fn is_modifier(vk: u32) -> bool {
    matches!(
        vk,
        0xA0..=0xA5 | 0x5B | 0x5C | 0x11 | 0x10 | 0x12 | 0x14 // shift/ctrl/alt/win/caps variants
    )
}

fn held(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16) & 0x8000 != 0 }
}

/// Decode the Unicode character for a key press through the foreground
/// thread's keyboard layout (handles Persian layouts incl. Shift+Space→ZWNJ).
unsafe fn decode_char(vk: u32, scan: u32) -> Option<char> {
    let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
    if fg.is_invalid() {
        return None;
    }
    let tid = GetWindowThreadProcessId(fg, None);
    let hkl = GetKeyboardLayout(tid);
    let mut state = [0u8; 256];
    for (m, v) in [
        (0x10u16, VK_SHIFT.0),
        (0x11, VK_CONTROL.0),
        (0x12, VK_MENU.0),
    ] {
        if held(v) {
            state[m as usize] |= 0x80;
        }
    }
    if held(0x14) {
        // caps lock toggle state
        state[0x14] |= 0x01;
    }
    state[vk as usize] |= 0x80;
    let mut buf = [0u16; 8];
    let ret = ToUnicodeEx(vk, scan, &state, &mut buf, 0, hkl);
    if ret < 0 {
        // dead key — clear the pending state by calling once more
        let _ = ToUnicodeEx(vk, scan, &state, &mut buf, 0, hkl);
        return None;
    }
    if ret == 0 {
        return None;
    }
    char::from_u32(buf[0] as u32)
}

// ---------------------------------------------------------------------------
// state machine

fn handle_key(app: &mut App, vk: u32, scan: u32) -> bool {
    unsafe {
        // ---- 0) hotkey capture mode (settings dialog listening)
        if let Some(target) = app.capture {
            if is_modifier(vk) {
                return false;
            }
            if vk != VK_ESCAPE.0 as u32 {
                let hk = crate::config::Hotkey {
                    ctrl: held(VK_CONTROL.0),
                    alt: held(VK_MENU.0),
                    shift: held(VK_SHIFT.0),
                    win: held(VK_LWIN.0) || held(VK_RWIN.0),
                    key: crate::config::key_name_from_vk(vk),
                };
                match target {
                    1 => app.cfg.keys.toggle = hk,
                    2 => app.cfg.keys.trigger = hk,
                    _ => app.cfg.keys.dictate = hk,
                }
            }
            app.capture = None;
            if !app.hwnd_settings.is_invalid() {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    app.hwnd_settings,
                    crate::settingsui::WM_APP_CAPTURE,
                    WPARAM(1),
                    LPARAM(0),
                );
            }
            return true;
        }

        let ctrl = held(VK_CONTROL.0);
        let alt = held(VK_MENU.0);
        let shift = held(VK_SHIFT.0);
        let win = held(VK_LWIN.0) || held(VK_RWIN.0);

        if !app.enabled {
            return false;
        }

        let sugg_visible = popup::is_visible() && popup::is_sugg() && !app.sugg.is_empty();

        // ---- 1) popup interactions (swallowed)
        if sugg_visible {
            let complete_match = match app.cfg.keys.complete {
                CompleteKey::Tab => vk == 0x09 && !ctrl && !alt && !shift && !win,
                CompleteKey::Enter => vk == 0x0D && !ctrl && !alt && !shift && !win,
                CompleteKey::CtrlSpace => vk == 0x20 && ctrl && !alt && !shift && !win,
            };
            if complete_match {
                accept_selected(app, app.sel);
                return true;
            }
            if vk == VK_UP.0 as u32 && !ctrl && !alt && !win {
                let n = app.sugg.len();
                app.sel = (app.sel + n - 1) % n;
                refresh_sel(app);
                return true;
            }
            if vk == VK_DOWN.0 as u32 && !ctrl && !alt && !win {
                let n = app.sugg.len();
                app.sel = (app.sel + 1) % n;
                refresh_sel(app);
                return true;
            }
            if vk == VK_ESCAPE.0 as u32 {
                reset_buffer(app);
                return true;
            }
            if app.cfg.keys.select_digits {
                let digit = if (0x30..=0x39).contains(&vk) {
                    Some(vk - 0x30)
                } else if (0x60..=0x69).contains(&vk) {
                    Some(vk - 0x60)
                } else {
                    None
                };
                if let Some(d) = digit {
                    if d >= 1 && (d as usize) <= app.sugg.len() {
                        accept_selected(app, d as usize - 1);
                        return true;
                    }
                }
            }
        }

        // ---- 2) bare modifier keys pass through untouched
        if is_modifier(vk) {
            return false;
        }

        // ---- 3) ctrl/alt/win combos (not ours): reset and pass through
        if ctrl || alt || win {
            reset_buffer(app);
            return false;
        }

        // ---- 4) don't suggest in our own settings window
        if !app.hwnd_settings.is_invalid() {
            let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
            if fg == app.hwnd_settings || fg == app.hwnd_main {
                reset_buffer(app);
                return false;
            }
        }

        // ---- 5) decode the character through the keyboard layout
        match decode_char(vk, scan) {
            Some(c) if text::is_word_char(c) => {
                let c = text::normalize_char(c).unwrap_or(c);
                let c_persian = text::is_persian_letter(c);
                if !app.buf.is_empty() {
                    let buf_persian = text::has_persian(&app.buf);
                    if c_persian != buf_persian {
                        app.buf.clear(); // script switch mid-word
                    }
                }
                app.buf.push(c);
                refresh_suggestions(app);
                false
            }
            Some(' ') => {
                commit_word(app);
                false
            }
            Some('\r') => {
                commit_word(app);
                false
            }
            Some('\u{8}') => {
                // backspace mirrors into the buffer (never swallowed)
                if !app.buf.is_empty() {
                    app.buf.pop();
                    if app.buf.is_empty() {
                        reset_buffer(app);
                    } else {
                        refresh_suggestions(app);
                    }
                }
                false
            }
            Some(_) => {
                // punctuation & other separators commit the current word
                commit_word(app);
                false
            }
            None => {
                // non-character keys
                let nav = [
                    VK_LEFT.0 as u32,
                    VK_RIGHT.0 as u32,
                    VK_UP.0 as u32,
                    VK_DOWN.0 as u32,
                    VK_HOME.0 as u32,
                    VK_END.0 as u32,
                    VK_PRIOR.0 as u32,
                    VK_NEXT.0 as u32,
                    VK_DELETE.0 as u32,
                ];
                if vk == VK_BACK.0 as u32 {
                    if !app.buf.is_empty() {
                        app.buf.pop();
                        if app.buf.is_empty() {
                            reset_buffer(app);
                        } else {
                            refresh_suggestions(app);
                        }
                    }
                    false
                } else if vk == 0x09 || vk == 0x0D {
                    commit_word(app);
                    false
                } else if nav.contains(&vk) {
                    // caret moved — our mirrored word would desync
                    reset_buffer(app);
                    false
                } else {
                    false
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// actions (called with &mut App from the state machine / main proc)

/// Recompute suggestions and show/update/hide the popup.
pub fn refresh_suggestions(app: &mut App) {
    let showable = app.enabled
        && !app.buf.is_empty()
        && app.buf.chars().count() >= app.cfg.behavior.min_chars
        && text::is_persian_word(&app.buf);
    if !showable {
        app.sugg.clear();
        popup::hide();
        return;
    }
    let prev = app.prev.clone();
    let n = app.cfg.popup.max_suggestions;
    app.sugg = app.engine.suggest(&app.buf, &prev, n);
    app.sel = 0;
    if app.sugg.is_empty() {
        popup::hide();
        return;
    }
    let items: Vec<(String, bool)> = app
        .sugg
        .iter()
        .map(|s| (s.word.clone(), s.learned))
        .collect();
    app.caret.request();
    let anchor = caret::best_anchor(&app.caret);
    popup::show(
        app,
        popup::Mode::Sugg {
            items,
            sel: app.sel,
        },
        anchor,
    );
}

/// Manual trigger (Ctrl+Space hotkey): force suggestions even below the
/// minimum length; with an empty buffer, show next-word predictions.
pub fn trigger_suggestions(app: &mut App) {
    if app.buf.is_empty() {
        if app.cfg.behavior.predict_next && !app.prev.is_empty() {
            app.sugg = app
                .engine
                .predict_next(&app.prev, app.cfg.popup.max_suggestions);
            app.sel = 0;
            if !app.sugg.is_empty() {
                let items: Vec<(String, bool)> = app
                    .sugg
                    .iter()
                    .map(|s| (s.word.clone(), s.learned))
                    .collect();
                app.caret.request();
                let anchor = caret::best_anchor(&app.caret);
                popup::show(app, popup::Mode::Sugg { items, sel: 0 }, anchor);
            }
        }
        return;
    }
    let min = app.cfg.behavior.min_chars;
    app.cfg.behavior.min_chars = 0;
    refresh_suggestions(app);
    app.cfg.behavior.min_chars = min;
}

fn refresh_sel(app: &App) {
    let (cfg, theme_id) = (app.cfg.popup.clone(), app.cfg.theme.clone());
    popup::update_selection(app.sel, &cfg, &theme_id);
}

/// Commit the current word (learn it, remember it as context), then either
/// show next-word predictions or hide the popup.
pub fn commit_word(app: &mut App) {
    if app.buf.is_empty() {
        popup::hide();
        return;
    }
    let word = app.buf.clone();
    let prev = app.prev.clone();
    if app.cfg.behavior.learn {
        for d in app.engine.record(&prev, &word) {
            let _ = app.learn_tx.send(d);
        }
    }
    app.prev = word;
    app.buf.clear();
    app.sugg.clear();
    app.sel = 0;
    if app.cfg.behavior.predict_next && !app.prev.is_empty() {
        let n = app.cfg.popup.max_suggestions;
        app.sugg = app.engine.predict_next(&app.prev, n);
        if !app.sugg.is_empty() {
            let items: Vec<(String, bool)> =
                app.sugg.iter().map(|s| (s.word.clone(), s.learned)).collect();
            app.caret.request();
            let anchor = caret::best_anchor(&app.caret);
            popup::show(app, popup::Mode::Sugg { items, sel: 0 }, anchor);
            return;
        }
    }
    popup::hide();
}

/// Clear the mirrored word and hide the popup (caret moved / escape / click).
pub fn reset_buffer(app: &mut App) {
    app.buf.clear();
    app.sugg.clear();
    app.sel = 0;
    popup::hide();
}

/// Insert the remaining part of the selected suggestion at the caret.
pub fn accept_selected(app: &mut App, idx: usize) {
    if idx >= app.sugg.len() {
        return;
    }
    let word = app.sugg[idx].word.clone();
    let prev = app.prev.clone();
    let suffix = text::aligned_suffix(&word, &app.buf);
    if !suffix.is_empty() {
        sender::type_text(suffix);
        if app.cfg.behavior.auto_space {
            sender::type_text(" ");
        }
    } else if app.cfg.behavior.auto_space {
        // word already fully typed — accept it and continue with a space
        sender::type_text(" ");
    }
    if app.cfg.behavior.learn {
        for d in app.engine.record(&prev, &word) {
            let _ = app.learn_tx.send(d);
        }
    }
    app.prev = word;
    app.buf.clear();
    app.sugg.clear();
    app.sel = 0;
    popup::hide();
}

#[cfg(test)]
mod tests {
    #[test]
    fn modifier_detection() {
        assert!(super::is_modifier(0x10));
        assert!(super::is_modifier(0xA4));
        assert!(!super::is_modifier(0x41));
    }
}
