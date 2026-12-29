//! Caret (typing position) detection.
//!
//! Two tiers:
//! 1. `sync_caret_rect` — GetGUIThreadInfo: µs-fast, works for classic Edit /
//!    RichEdit controls (Notepad, WordPad, most native apps).
//! 2. UI Automation on a worker thread (MTA COM): TextPattern2 selection
//!    bounding rects — works for Chrome/Edge/Word/… where the caret is
//!    custom-drawn. Results are posted back to the UI thread, which snaps
//!    the popup to the caret.

use std::sync::Arc;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationTextPattern, IUIAutomationTextPattern2,
    UIA_TextPattern2Id, UIA_TextPatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ES_PASSWORD, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW,
    GetWindowThreadProcessId, GUITHREADINFO, GWL_STYLE, PostMessageW,
};

use crate::app::CaretShared;

pub const WM_APP_CARET: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 2;

/// Fast path: the win32 caret of the foreground thread.
pub fn sync_caret_rect() -> Option<RECT> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return None;
        }
        let tid = GetWindowThreadProcessId(fg, None);
        let mut gti = GUITHREADINFO::default();
        gti.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        GetGUIThreadInfo(tid, &mut gti).ok()?;
        let caret_win = gti.hwndCaret;
        if caret_win.is_invalid() {
            return None;
        }
        // don't suggest inside password fields
        if !gti.hwndFocus.is_invalid() {
            let style = GetWindowLongW(gti.hwndFocus, GWL_STYLE);
            if style & ES_PASSWORD != 0 {
                return None;
            }
        }
        let r = gti.rcCaret;
        let mut tl = POINT { x: r.left, y: r.top };
        let mut br = POINT { x: r.right, y: r.bottom };
        let _ = ClientToScreen(caret_win, &mut tl);
        let _ = ClientToScreen(caret_win, &mut br);
        Some(RECT {
            left: tl.x,
            top: tl.y,
            right: br.x,
            bottom: br.y,
        })
    }
}

/// Current caret anchor: sync fast path → UIA snapshot → mouse cursor.
pub fn best_anchor(shared: &Arc<CaretShared>) -> RECT {
    if let Some(r) = sync_caret_rect() {
        return r;
    }
    if let Some(r) = shared.snapshot() {
        return r;
    }
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    RECT {
        left: pt.x,
        top: pt.y,
        right: pt.x + 1,
        bottom: pt.y + 16,
    }
}

pub fn spawn_worker(shared: Arc<CaretShared>, hwnd_main: HWND) {
    let hwnd_raw = hwnd_main.0 as usize;
    std::thread::spawn(move || unsafe {
        let hwnd_main = HWND(hwnd_raw as *mut _);
        if CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).is_err() {
            return;
        }
        let uia: Option<IUIAutomation> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
        loop {
            {
                let mut p = shared.pending.lock().unwrap();
                while !*p {
                    match shared.cv.wait(p) {
                        Ok(g) => p = g,
                        Err(_) => return,
                    }
                }
                *p = false;
            }
            let rect = uia.as_ref().and_then(|u| uia_caret_rect(u));
            *shared.rect.lock().unwrap() = rect;
            let _ = PostMessageW(hwnd_main, WM_APP_CARET, WPARAM(0), LPARAM(0));
        }
    });
}

unsafe fn uia_caret_rect(uia: &IUIAutomation) -> Option<RECT> {
    let el = uia.GetFocusedElement().ok()?;
    // TextPattern2 first, then TextPattern — GetSelection returns a
    // IUIAutomationTextRangeArray; take the first range's bounding rects
    for pid in [UIA_TextPattern2Id, UIA_TextPatternId] {
        if let Ok(ranges) = el
            .GetCurrentPatternAs::<IUIAutomationTextPattern2>(pid)
            .and_then(|tp| tp.GetSelection())
            .or_else(|_| {
                el.GetCurrentPatternAs::<IUIAutomationTextPattern>(pid)
                    .and_then(|tp| tp.GetSelection())
            })
        {
            if let Ok(range) = ranges.GetElement(0) {
                if let Ok(sa) = range.GetBoundingRectangles() {
                    if let Some(r) = rect_from_double_array(sa) {
                        return Some(r);
                    }
                }
            }
        }
    }
    // fallback: bottom-left of the focused control
    if let Ok(r) = el.CurrentBoundingRectangle() {
        if r.right > r.left && r.bottom > r.top && r.bottom < 8_000_000 {
            return Some(RECT {
                left: r.left,
                top: r.bottom - 40,
                right: r.left + 1,
                bottom: r.bottom - 24,
            });
        }
    }
    None
}

/// SAFEARRAY of f64 (x, y, w, h) → RECT.
unsafe fn rect_from_double_array(
    sa: *mut windows::Win32::System::Com::SAFEARRAY,
) -> Option<RECT> {
    if sa.is_null() {
        return None;
    }
    let out = (|| {
        let lb = SafeArrayGetLBound(sa, 1).ok()?;
        let ub = SafeArrayGetUBound(sa, 1).ok()?;
        let mut vals = [0f64; 4];
        let mut n = 0usize;
        let mut i = lb;
        while i <= ub && n < 4 {
            let mut v: f64 = 0.0;
            if SafeArrayGetElement(sa, &i, &mut v as *mut f64 as *mut core::ffi::c_void).is_ok() {
                vals[n] = v;
                n += 1;
            }
            i += 1;
        }
        if n >= 4 && vals[2] >= 0.0 && vals[3] >= 0.0 {
            let r = RECT {
                left: vals[0] as i32,
                top: vals[1] as i32,
                right: (vals[0] + vals[2]) as i32,
                bottom: (vals[1] + vals[3]) as i32,
            };
            if r.right >= r.left && r.bottom >= r.top && (r.right - r.left) < 4000 {
                Some(r)
            } else {
                None
            }
        } else {
            None
        }
    })();
    let _ = SafeArrayDestroy(sa);
    out
}
