//! Sending text into the focused application:
//! - short completions → SendInput KEYEVENTF_UNICODE (fast, clipboard-safe)
//! - long dictation transcripts → clipboard + Ctrl+V (fast for big texts),
//!   with the previous clipboard content restored afterwards.

use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_CONTROL,
};
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

const CB_RESTORE_TIMER: usize = 90;
pub const WM_APP_RESTORE_CB: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 6;

fn kb_unicode(u: u16) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: u,
                dwFlags: KEYEVENTF_UNICODE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn kb_vk(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Type a (short) string as unicode key events.
pub fn type_text(text: &str) {
    let mut inputs: Vec<INPUT> = Vec::with_capacity(text.chars().count() + 1);
    for ch in text.chars() {
        let mut buf = [0u16; 2];
        let n = ch.encode_utf16(&mut buf).len();
        for &u in &buf[..n] {
            inputs.push(kb_unicode(u));
        }
    }
    if !inputs.is_empty() {
        // small chunks — some apps drop very large bursts
        for chunk in inputs.chunks(64) {
            unsafe {
                SendInput(chunk, std::mem::size_of::<INPUT>() as i32);
            }
        }
    }
}

/// True if the string is short enough to type directly.
pub fn short_enough_for_typing(s: &str) -> bool {
    s.chars().count() <= 24
}

/// Type text at the caret: short strings via SendInput, longer via the
/// clipboard (saving & restoring it). Returns false on total failure.
pub fn send_text(text: &str, hwnd: HWND, saved_clip: &mut Option<String>) -> bool {
    if text.is_empty() {
        return true;
    }
    if short_enough_for_typing(text) {
        type_text(text);
        return true;
    }
    // save current clipboard text (non-text formats are not preserved — see
    // README), paste, schedule restore
    let saved = get_clipboard_text(hwnd);
    if set_clipboard_text(hwnd, text) {
        let ctrl = VK_CONTROL.0;
        let inputs = [
            kb_vk(ctrl, false),
            kb_vk('V' as u16, false),
            kb_vk('V' as u16, true),
            kb_vk(ctrl, true),
        ];
        unsafe {
            SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
            SetTimer(hwnd, CB_RESTORE_TIMER, 400, None);
        }
        *saved_clip = saved;
        true
    } else {
        // clipboard busy — stream the text directly
        type_text(text);
        true
    }
}

pub fn restore_clipboard(hwnd: HWND, saved_clip: &mut Option<String>) {
    if let Some(s) = saved_clip.take() {
        set_clipboard_text(hwnd, &s);
    }
}

fn open_clipboard_retry(hwnd: HWND) -> bool {
    for _ in 0..30 {
        if unsafe { OpenClipboard(hwnd) }.is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    false
}

pub fn set_clipboard_text(hwnd: HWND, s: &str) -> bool {
    if !open_clipboard_retry(hwnd) {
        return false;
    }
    unsafe {
        let _ = EmptyClipboard();
        let mut wide: Vec<u16> = s.encode_utf16().collect();
        wide.push(0);
        let bytes = wide.len() * 2;
        let mut done = false;
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
            let p = GlobalLock(h);
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, p as *mut u8, bytes);
                let _ = GlobalUnlock(h);
                if SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(h.0)).is_ok() {
                    done = true;
                }
            }
        }
        let _ = CloseClipboard();
        done
    }
}

pub fn get_clipboard_text(hwnd: HWND) -> Option<String> {
    if !open_clipboard_retry(hwnd) {
        return None;
    }
    unsafe {
        let mut out: Option<String> = None;
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
            let p = GlobalLock(HGLOBAL(h.0));
            if !p.is_null() {
                let mut len = 0usize;
                let wp = p as *const u16;
                while *wp.add(len) != 0 && len < 10_000_000 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(wp, len);
                out = Some(String::from_utf16_lossy(slice));
                let _ = GlobalUnlock(HGLOBAL(h.0));
            }
        }
        let _ = CloseClipboard();
        out
    }
}
