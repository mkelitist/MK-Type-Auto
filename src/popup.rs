//! The suggestion popup: a borderless topmost layered window that never takes
//! focus, rendered with per-pixel alpha (rounded corners, soft shadow, fade
//! animation) into a 32-bpp DIB. Text is drawn with the Vazirmatn font.
//!
//! Borrowing rules:
//!  - `POPUP` state is only touched by the UI thread.
//!  - every Win32 call that can synchronously run a window proc
//!    (ShowWindow, ULW) happens *outside* a `POPUP` borrow, and
//!    `popup_proc` itself never borrows `APP`.
//!  - functions called from inside a `with_app` closure must take `&App`
//!    (or plain values) — never call `with_app` again.

use std::cell::RefCell;
use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateRoundRectRgn, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, GetDC, GetMonitorInfoW, MonitorFromPoint,
    ReleaseDC, SelectObject, SetBkMode, SetTextColor, ValidateRect, ANTIALIASED_QUALITY,
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DT_CENTER, DT_EDITCONTROL,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK,
    DIB_RGB_COLORS, HBITMAP, HDC, HFONT, HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    PAINTSTRUCT, TRANSPARENT, AC_SRC_ALPHA, AC_SRC_OVER,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, IsWindowVisible, KillTimer, PostMessageW, RegisterClassExW,
    SetTimer, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE, UpdateLayeredWindow,
    WM_DPICHANGED, WM_ERASEBKGND, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEWHEEL, WM_PAINT,
    WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP, CW_USEDEFAULT, MA_NOACTIVATE, ULW_ALPHA,
};

use crate::app::App;
use crate::config::PopupCfg;
use crate::text;
use crate::theme::{self, Theme};

// ---------------------------------------------------------------------------
// state

pub const FADE_TIMER: usize = 81;
pub const TOAST_TIMER: usize = 82;

pub const WM_APP_PICK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 5;
pub const WM_APP_WHEEL: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 8;

#[derive(Clone)]
pub enum SttKind {
    Rec,
    Work,
    Err,
}

#[derive(Clone)]
pub enum Mode {
    Sugg {
        items: Vec<(String, bool)>, // (word, learned)
        sel: usize,
    },
    Stt {
        kind: SttKind,
        title: String,
        body: String,
    },
    Toast {
        text: String,
    },
}

struct Fonts {
    reg: HFONT,
    bold: HFONT,
    small: HFONT,
    key: (u32, i32, i32), // dpi, font px, item height
}

pub struct PopData {
    pub hwnd: HWND,
    pub mode: Option<Mode>,
    pub visible: bool,
    pub anchor: RECT,
    pub fade: u8,
    pub fading: bool,
    pub dpi: u32,
    pub pos: (i32, i32),
    pub size: (i32, i32),
    memdc: HDC,
    dib: HBITMAP,
    dib_bits: *mut std::ffi::c_void,
    dib_size: (i32, i32),
    fonts: Option<Fonts>,
    pub show_digits: bool,
}

thread_local! {
    static POPUP: RefCell<Option<PopData>> = RefCell::new(None);
}

static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn now_ms() -> f32 {
    START.get_or_init(Instant::now).elapsed().as_millis() as f32
}

pub fn is_visible() -> bool {
    POPUP.with(|p| p.borrow().as_ref().map(|d| d.visible).unwrap_or(false))
}

pub fn is_sugg() -> bool {
    POPUP.with(|p| {
        p.borrow()
            .as_ref()
            .map(|d| matches!(d.mode, Some(Mode::Sugg { .. })))
            .unwrap_or(false)
    })
}

pub fn contains_point(x: i32, y: i32) -> bool {
    POPUP.with(|p| {
        p.borrow()
            .as_ref()
            .map(|d| {
                d.visible
                    && x >= d.pos.0
                    && x < d.pos.0 + d.size.0
                    && y >= d.pos.1
                    && y < d.pos.1 + d.size.1
            })
            .unwrap_or(false)
    })
}

// ---------------------------------------------------------------------------
// creation

pub fn create(hinst: HINSTANCE) -> HWND {
    unsafe {
        let class_name = crate::platform::Wide::new("MKTypeAutoPopup");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: Default::default(),
            lpfnWndProc: Some(popup_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: Default::default(),
            hCursor: windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
                None,
                windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
            )
            .unwrap_or_default(),
            hbrBackground: Default::default(),
            lpszMenuName: windows::core::PCWSTR(std::ptr::null()),
            lpszClassName: class_name.ptr(),
            hIconSm: Default::default(),
        };
        let _ = RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name.ptr(),
            crate::platform::Wide::new("MK-Type-Auto Popup").ptr(),
            WS_POPUP,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1,
            1,
            None,
            None,
            hinst,
            None,
        )
        .expect("popup window");
        POPUP.with(|p| {
            *p.borrow_mut() = Some(PopData {
                hwnd,
                mode: None,
                visible: false,
                anchor: RECT::default(),
                fade: 255,
                fading: false,
                dpi: 96,
                pos: (0, 0),
                size: (1, 1),
                memdc: HDC::default(),
                dib: HBITMAP::default(),
                dib_bits: std::ptr::null_mut(),
                dib_size: (0, 0),
                fonts: None,
                show_digits: false,
            })
        });
        hwnd
    }
}

// ---------------------------------------------------------------------------
// public API (UI thread; show* take &App — safe inside with_app)

pub fn show(app: &App, mode: Mode, anchor: RECT) {
    let theme = theme::by_id(&app.cfg.theme);
    let cfg = app.cfg.popup.clone();
    let animate = cfg.animation;
    POPUP.with(|p| {
        let mut pd = p.borrow_mut();
        let Some(d) = pd.as_mut() else { return };
        d.anchor = anchor;
        d.mode = Some(mode);
        d.show_digits = app.cfg.keys.select_digits;
        d.dpi = unsafe { GetDpiForWindow(d.hwnd) }.max(96);
        let first_show = !d.visible;
        d.fading = animate && first_show;
        d.fade = if d.fading { 28 } else { full_alpha(&cfg) };
        render(d, &cfg, theme);
    });
    present();
    POPUP.with(|p| {
        let mut pd = p.borrow_mut();
        let Some(d) = pd.as_mut() else { return };
        unsafe {
            if !d.visible {
                d.visible = true;
                let _ = ShowWindow(d.hwnd, SW_SHOWNOACTIVATE);
            }
            if d.fading {
                SetTimer(d.hwnd, FADE_TIMER, 12, None);
            }
        }
    });
}

/// Update just the selected row (arrow keys). Called inside `with_app`, so
/// config/theme values are passed by the caller.
pub fn update_selection(sel: usize, cfg: &PopupCfg, theme_id: &str) {
    let theme = theme::by_id(theme_id);
    let mut changed = false;
    POPUP.with(|p| {
        let mut pd = p.borrow_mut();
        let Some(d) = pd.as_mut() else { return };
        if let Some(Mode::Sugg { sel: s, .. }) = &mut d.mode {
            *s = sel;
            changed = true;
        }
        if changed {
            let cfg = cfg.clone();
            render(d, &cfg, theme);
        }
    });
    if changed {
        present();
    }
}

/// Move-only update (UIA caret rect arrived): reuse the last bitmap.
pub fn reposition(anchor: RECT) {
    let mut moved = false;
    POPUP.with(|p| {
        let mut pd = p.borrow_mut();
        let Some(d) = pd.as_mut() else { return };
        if d.visible {
            d.anchor = anchor;
            moved = true;
        }
    });
    if moved {
        present();
    }
}

pub fn hide() {
    let (hwnd, was_vis) = POPUP.with(|p| {
        let mut pd = p.borrow_mut();
        let Some(d) = pd.as_mut() else {
            return (HWND::default(), false)
        };
        let was = d.visible;
        d.visible = false;
        d.mode = None;
        d.fading = false;
        unsafe {
            let _ = KillTimer(d.hwnd, FADE_TIMER);
            let _ = KillTimer(d.hwnd, TOAST_TIMER);
        }
        (d.hwnd, was)
    });
    if was_vis {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn full_alpha(cfg: &PopupCfg) -> u8 {
    (cfg.opacity as f32 / 100.0 * 255.0).round().clamp(40.0, 255.0) as u8
}

// ---------------------------------------------------------------------------
// rendering

fn sd_rounded(px: f64, py: f64, x0: f64, y0: f64, x1: f64, y1: f64, r: f64) -> f64 {
    let cx = px.clamp(x0 + r, x1 - r);
    let cy = py.clamp(y0 + r, y1 - r);
    let dx = px - cx;
    let dy = py - cy;
    (dx * dx + dy * dy).sqrt() - r
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |x: u32, y: u32, s: u32| -> u32 {
        let v = ((x >> s) & 0xFF) as f32;
        let w = ((y >> s) & 0xFF) as f32;
        (v + (w - v) * t).round() as u32
    };
    (ch(a, b, 16) << 16) | (ch(a, b, 8) << 8) | ch(a, b, 0)
}

/// Write a premultiplied pixel: color c (0xRRGGBB), coverage a, global alpha g.
#[inline]
fn put_px(bits: &mut [u8], idx: usize, c: u32, a: u32, g: f32) {
    let (r, gg, b) = theme::rgb(c);
    let a_final = ((a as f32 * g).round() as u16).min(255);
    bits[idx] = ((b as u16 * a_final as u16 + 127) / 255) as u8;
    bits[idx + 1] = ((gg as u16 * a_final as u16 + 127) / 255) as u8;
    bits[idx + 2] = ((r as u16 * a_final as u16 + 127) / 255) as u8;
    bits[idx + 3] = a_final as u8;
}

/// Blend a solid color over an existing premultiplied pixel (recording dot).
#[inline]
fn put_over(bits: &mut [u8], idx: usize, c: u32, a: u32, g: f32) {
    let (r, gg, b) = theme::rgb(c);
    let a_new = ((a as f32 * g).round() as u32).min(255);
    let a_old = bits[idx + 3] as u32;
    let inv = 255 - a_old;
    let blend_ch = |old: u8, new: u8| -> u8 {
        (old as u32 + (new as u32 * inv * a_new / 65025)).min(255) as u8
    };
    bits[idx] = blend_ch(bits[idx], b);
    bits[idx + 1] = blend_ch(bits[idx + 1], gg);
    bits[idx + 2] = blend_ch(bits[idx + 2], r);
    bits[idx + 3] = a_new.max(a_old).min(255) as u8;
}

fn render(d: &mut PopData, cfg: &PopupCfg, theme: &'static Theme) {
    unsafe { render_inner(d, cfg, theme) }
}

unsafe fn render_inner(d: &mut PopData, cfg: &PopupCfg, theme: &'static Theme) {
    let scale = d.dpi as f32 / 96.0;
    let sc = |v: f32| (v * scale).round() as i32;
    let shadow = sc(16.0);
    let radius = sc(12.0).max(6);
    let pad = sc(10.0);
    let item_h = sc(cfg.item_height as f32);
    let font_h = sc(cfg.font_size as f32);
    let footer_h = if cfg.show_footer { sc(26.0) } else { 0 };

    let w_content = sc(cfg.width as f32).max(200);
    let h_content = match &d.mode {
        Some(Mode::Sugg { items, .. }) => {
            pad * 2 + items.len() as i32 * item_h + if footer_h > 0 { footer_h + 1 } else { 0 }
        }
        Some(Mode::Stt { .. }) => pad * 2 + sc(30.0) + sc(58.0) + sc(20.0),
        Some(Mode::Toast { .. }) => pad * 2 + sc(34.0),
        None => 1,
    };
    let (w, h) = (w_content + shadow * 2, h_content + shadow * 2);
    d.size = (w, h);
    let (cx0, cy0, cx1, cy1) = (shadow, shadow, shadow + w_content, shadow + h_content);

    ensure_dib(d, w, h);
    if d.dib_bits.is_null() {
        return;
    }
    let bits = std::slice::from_raw_parts_mut(d.dib_bits as *mut u8, (w * h * 4) as usize);
    bits.fill(0);
    ensure_fonts(d, cfg, d.dpi, font_h);

    let bg = theme.bg;
    let band = theme.band();
    let border = theme.border;

    let band_rect: Option<(f64, f64, f64, f64, f64)> =
        if let Some(Mode::Sugg { items, sel }) = &d.mode {
            if *sel < items.len() {
                let by0 = cy0 + pad + *sel as i32 * item_h + pad / 2;
                let by1 = by0 + item_h - pad;
                Some((
                    (cx0 + pad / 2) as f64,
                    by0 as f64,
                    (cx1 - pad / 2) as f64,
                    by1 as f64,
                    (radius as f64 * 0.66).min((by1 - by0) as f64 / 2.0),
                ))
            } else {
                None
            }
        } else {
            None
        };

    // ---- per-pixel pass: background, selected band, border ring, shadow
    let shadow_max = theme.shadow as f32;
    let g = d.fade as f32 / 255.0;
    let (rx0, ry0, rx1, ry1, rr) = (cx0 as f64, cy0 as f64, cx1 as f64, cy1 as f64, radius as f64);
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let dist = sd_rounded(x as f64, y as f64, rx0, ry0, rx1, ry1, rr);
            let cov = (0.5 - dist).clamp(0.0, 1.0) as f32;
            if cov > 0.0 {
                let mut c = bg;
                if let Some((bx0, by0, bx1, by1, br)) = band_rect {
                    let bd = sd_rounded(x as f64, y as f64, bx0, by0, bx1, by1, br);
                    let bcov = (0.5 - bd).clamp(0.0, 1.0) as f32;
                    if bcov > 0.0 {
                        c = mix(c, band, bcov);
                    }
                }
                if dist > -1.6 {
                    let t = (1.0 - dist.abs() / 1.3).clamp(0.0, 1.0) as f32;
                    c = mix(c, border, t * 0.9);
                }
                let a = (cov * 255.0).round() as u32;
                put_px(bits, idx, c, a, g);
            } else if shadow_max > 0.0 && dist < shadow as f64 {
                let t = 1.0 - dist / shadow as f64;
                let a = (shadow_max as f64 * t * t) as u32;
                if a > 0 {
                    put_px(bits, idx, 0x000000, a.min(255), g);
                }
            }
        }
    }

    // separator line above the footer
    if footer_h > 0 && matches!(d.mode, Some(Mode::Sugg { .. })) {
        let sy = cy1 - footer_h;
        let (r, gg, b) = theme::rgb(theme.sep);
        for x in (cx0 + pad)..(cx1 - pad) {
            let idx = ((sy * w + x) * 4) as usize;
            let a = bits[idx + 3] as u32; // keep coverage/global alpha
            bits[idx] = ((b as u32 * a + 127) / 255) as u8;
            bits[idx + 1] = ((gg as u32 * a + 127) / 255) as u8;
            bits[idx + 2] = ((r as u32 * a + 127) / 255) as u8;
        }
    }

    // pulsing red recording dot
    if let Some(Mode::Stt { kind: SttKind::Rec, .. }) = &d.mode {
        let pulse = 0.55 + 0.45 * (now_ms() / 480.0).sin();
        let dot_r = sc(6.0).max(4) as f64;
        let cx = (cx1 - pad - sc(30.0)) as f64;
        let cy = (cy0 + pad + sc(15.0)) as f64;
        for y in ((cy - 10.0) as i32)..((cy + 10.0) as i32) {
            if y < 0 || y >= h {
                continue;
            }
            for x in ((cx - 10.0) as i32)..((cx + 10.0) as i32) {
                if x < 0 || x >= w {
                    continue;
                }
                let dist = ((x as f64 - cx).hypot(y as f64 - cy) - dot_r).max(0.0);
                if dist == 0.0 {
                    let idx = ((y * w + x) * 4) as usize;
                    let a = (255.0 * pulse) as u32;
                    put_over(bits, idx, theme.danger, a.min(255), g);
                }
            }
        }
    }

    // ---- GDI text pass
    if let Some(f) = d.fonts.as_ref() {
        let memdc = d.memdc;
        let old_font = SelectObject(memdc, HGDIOBJ(f.reg.0));
        SetBkMode(memdc, TRANSPARENT);
        let rgn = CreateRoundRectRgn(cx0, cy0, cx1, cy1, radius * 2, radius * 2);
        let old_rgn = SelectObject(memdc, HGDIOBJ(rgn.0));

        match &d.mode {
            Some(Mode::Sugg { items, sel }) => {
                let show_digits = d.show_digits;
                for (i, (word, _)) in items.iter().enumerate() {
                    let ry0 = cy0 + pad + i as i32 * item_h;
                    let ry1 = ry0 + item_h;
                    let digit_w = if show_digits { sc(34.0) } else { 0 };
                    if show_digits && i < 9 {
                        SelectObject(memdc, HGDIOBJ(f.small.0));
                        SetTextColor(memdc, COLORREF(theme.muted));
                        let mut r = RECT {
                            left: cx0 + pad,
                            top: ry0,
                            right: cx0 + pad + digit_w,
                            bottom: ry1,
                        };
                        let mut w16: Vec<u16> = text::fa_digits(i + 1).encode_utf16().collect();
                        let _ = DrawTextW(memdc, &mut w16, &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                    }
                    SelectObject(memdc, HGDIOBJ((if i == *sel { f.bold } else { f.reg }).0));
                    SetTextColor(
                        memdc,
                        COLORREF(if i == *sel { theme.sel_text } else { theme.text }),
                    );
                    let mut r = RECT {
                        left: cx0 + pad + digit_w,
                        top: ry0,
                        right: cx1 - pad,
                        bottom: ry1,
                    };
                    let mut w16: Vec<u16> = word.encode_utf16().collect();
                    let _ = DrawTextW(memdc, &mut w16, &mut r, DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                }
                if footer_h > 0 {
                    SelectObject(memdc, HGDIOBJ(f.small.0));
                    SetTextColor(memdc, COLORREF(theme.muted));
                    let hint = if show_digits {
                        "\u{200F}عدد کنار واژه = انتخاب · Tab تکمیل · Esc بستن"
                    } else {
                        "\u{200F}Tab تکمیل · ↑↓ جابه‌جایی · Esc بستن"
                    };
                    let mut r = RECT {
                        left: cx0 + pad,
                        top: cy1 - footer_h,
                        right: cx1 - pad,
                        bottom: cy1,
                    };
                    let mut w16: Vec<u16> = hint.encode_utf16().collect();
                    let _ = DrawTextW(memdc, &mut w16, &mut r, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
                }
            }
            Some(Mode::Stt { kind, title, body }) => {
                SelectObject(memdc, HGDIOBJ(f.bold.0));
                SetTextColor(
                    memdc,
                    COLORREF(match kind {
                        SttKind::Rec | SttKind::Work => theme.sel_text,
                        SttKind::Err => theme.danger,
                    }),
                );
                let mut r = RECT {
                    left: cx0 + pad,
                    top: cy0 + pad,
                    right: cx1 - pad - sc(if matches!(kind, SttKind::Rec) { 34.0 } else { 0.0 }),
                    bottom: cy0 + pad + sc(30.0),
                };
                let mut w16: Vec<u16> = title.encode_utf16().collect();
                let _ = DrawTextW(memdc, &mut w16, &mut r, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
                if !body.is_empty() {
                    SelectObject(memdc, HGDIOBJ(f.reg.0));
                    SetTextColor(memdc, COLORREF(theme.text));
                    let mut r = RECT {
                        left: cx0 + pad,
                        top: cy0 + pad + sc(34.0),
                        right: cx1 - pad,
                        bottom: cy0 + pad + sc(34.0) + sc(58.0),
                    };
                    let mut w16: Vec<u16> = body.encode_utf16().collect();
                    let _ = DrawTextW(memdc, &mut w16, &mut r, DT_RIGHT | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS);
                }
            }
            Some(Mode::Toast { text: t }) => {
                SelectObject(memdc, HGDIOBJ(f.bold.0));
                SetTextColor(memdc, COLORREF(theme.sel_text));
                let mut r = RECT {
                    left: cx0 + pad,
                    top: cy0 + pad,
                    right: cx1 - pad,
                    bottom: cy1 - pad,
                };
                let mut w16: Vec<u16> = t.encode_utf16().collect();
                let _ = DrawTextW(memdc, &mut w16, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
            None => {}
        }

        SelectObject(memdc, old_rgn);
        let _ = DeleteObject(HGDIOBJ(rgn.0));
        SelectObject(memdc, old_font);
    }
}

unsafe fn ensure_dib(d: &mut PopData, w: i32, h: i32) {
    if d.dib_size == (w, h) && !d.dib_bits.is_null() {
        return;
    }
    if !d.memdc.is_invalid() {
        SelectObject(d.memdc, HGDIOBJ::default());
        if !d.dib.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(d.dib.0));
        }
        let _ = DeleteDC(d.memdc);
        d.memdc = HDC::default();
    }
    let screen = GetDC(None);
    d.memdc = CreateCompatibleDC(screen);
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h; // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB.0;
    let mut pbits: *mut std::ffi::c_void = std::ptr::null_mut();
    match CreateDIBSection(screen, &bmi, DIB_RGB_COLORS, &mut pbits, None, 0) {
        Ok(dib) => {
            d.dib = dib;
            d.dib_bits = pbits;
            d.dib_size = (w, h);
            SelectObject(d.memdc, HGDIOBJ(dib.0));
        }
        Err(_) => {
            d.dib = HBITMAP::default();
            d.dib_bits = std::ptr::null_mut();
            d.dib_size = (0, 0);
        }
    }
    ReleaseDC(None, screen);
}

unsafe fn ensure_fonts(d: &mut PopData, cfg: &PopupCfg, dpi: u32, font_h: i32) {
    let key = (dpi, font_h, cfg.item_height);
    if let Some(f) = &d.fonts {
        if f.key == key {
            return;
        }
    }
    if let Some(old) = d.fonts.take() {
        let _ = DeleteObject(HGDIOBJ(old.reg.0));
        let _ = DeleteObject(HGDIOBJ(old.bold.0));
        let _ = DeleteObject(HGDIOBJ(old.small.0));
    }
    let mk = |h: i32, weight: i32| -> HFONT {
        let face = crate::platform::Wide::new("Vazirmatn");
        CreateFontW(
            h, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, ANTIALIASED_QUALITY.0 as u32, 0, face.ptr(),
        )
    };
    let small_h = (9.5 * dpi as f32 / 96.0).round().max(11.0) as i32;
    d.fonts = Some(Fonts {
        reg: mk(font_h, 400),
        bold: mk(font_h, 700),
        small: mk(small_h, 400),
        key,
    });
}

/// Position from the anchor rect, clamped to the anchor's monitor.
fn compute_pos(anchor: &RECT, w: i32, h: i32) -> (i32, i32) {
    unsafe {
        let pt = POINT {
            x: (anchor.left + anchor.right) / 2,
            y: (anchor.top + anchor.bottom) / 2,
        };
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO::default();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            let work = mi.rcWork;
            let gap = 6;
            let mut x = anchor.left;
            let mut y = anchor.bottom + gap;
            if y + h > work.bottom {
                y = (anchor.top - gap - h).min(work.bottom - h);
            }
            if y < work.top {
                y = work.top;
            }
            if x + w > work.right {
                x = work.right - w;
            }
            if x < work.left {
                x = work.left;
            }
            (x, y)
        } else {
            (anchor.left, anchor.bottom + 6)
        }
    }
}

/// Present the DIB via UpdateLayeredWindow — always called outside borrows.
fn present() {
    let (hwnd, memdc, anchor, size) = POPUP.with(|p| {
        let pd = p.borrow();
        let Some(d) = pd.as_ref() else {
            return (HWND::default(), HDC::default(), RECT::default(), (0, 0));
        };
        (d.hwnd, d.memdc, d.anchor, d.size)
    });
    if hwnd.is_invalid() || memdc.is_invalid() {
        return;
    }
    unsafe {
        let (x, y) = compute_pos(&anchor, size.0, size.1);
        let pt_dst = POINT { x, y };
        let sz = SIZE { cx: size.0, cy: size.1 };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            HDC::default(),
            Some(&pt_dst),
            Some(&sz),
            memdc,
            Some(&pt_src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        POPUP.with(|p| {
            if let Some(d) = p.borrow_mut().as_mut() {
                d.pos = (x, y);
            }
        });
    }
}

// ---------------------------------------------------------------------------
// window proc — touches POPUP only, never APP (except outside-borrow posts)

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let id = wp.0;
            if id == FADE_TIMER {
                let mut done = false;
                let (cfg, theme_id) =
                    crate::app::with_app(|a| (a.cfg.popup.clone(), a.cfg.theme.clone()));
                let theme = theme::by_id(&theme_id);
                POPUP.with(|p| {
                    let mut pd = p.borrow_mut();
                    let Some(d) = pd.as_mut() else { return };
                    if !d.fading {
                        done = true;
                        return;
                    }
                    let target = full_alpha(&cfg);
                    d.fade = d.fade.saturating_add(40).min(target);
                    if d.fade >= target {
                        d.fading = false;
                        done = true;
                    }
                    render(d, &cfg, theme);
                });
                if IsWindowVisible(hwnd).as_bool() {
                    present();
                }
                if done {
                    let _ = KillTimer(hwnd, FADE_TIMER);
                }
                LRESULT(0)
            } else if id == TOAST_TIMER {
                let _ = KillTimer(hwnd, TOAST_TIMER);
                hide();
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_LBUTTONUP => {
            let _x = (lp.0 & 0xFFFF) as u16 as i16 as i32;
            let y = ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            let row = POPUP.with(|p| {
                let pd = p.borrow();
                let Some(d) = pd.as_ref() else { return usize::MAX };
                if let Some(Mode::Sugg { items, .. }) = &d.mode {
                    let scale = d.dpi as f32 / 96.0;
                    let sc = |v: f32| (v * scale).round() as i32;
                    let pad = sc(10.0);
                    let item_h = sc(cfg_item_height() as f32);
                    let shadow = sc(16.0);
                    let rel_y = y - shadow - pad;
                    if rel_y >= 0 && item_h > 0 {
                        let idx = (rel_y / item_h) as usize;
                        if idx < items.len() {
                            return idx;
                        }
                    }
                }
                usize::MAX
            });
            if row != usize::MAX {
                let main = crate::app::with_app(|a| a.hwnd_main);
                let _ = PostMessageW(main, WM_APP_PICK, WPARAM(row), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0;
            if ctrl {
                let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                let main = crate::app::with_app(|a| a.hwnd_main);
                let _ = PostMessageW(main, WM_APP_WHEEL, WPARAM(delta as usize), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = ((wp.0 >> 16) & 0xFFFF) as u32;
            POPUP.with(|p| {
                let mut pd = p.borrow_mut();
                if let Some(d) = pd.as_mut() {
                    d.dpi = dpi.max(96);
                }
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn cfg_item_height() -> i32 {
    crate::app::with_app(|a| a.cfg.popup.item_height)
}

// ---------------------------------------------------------------------------
// convenience wrappers (called from the main proc, APP already borrowed)

pub fn show_toast(app: &App, text: &str) {
    let anchor = crate::caret::best_anchor(&app.caret);
    show(app, Mode::Toast { text: text.into() }, anchor);
    POPUP.with(|p| {
        let pd = p.borrow();
        if let Some(d) = pd.as_ref() {
            unsafe {
                SetTimer(d.hwnd, TOAST_TIMER, 1600, None);
            }
        }
    });
}

pub fn show_stt(app: &App, kind: SttKind, title: &str, body: &str) {
    let anchor = if is_visible() {
        POPUP.with(|p| p.borrow().as_ref().map(|d| d.anchor).unwrap_or_default())
    } else {
        crate::caret::best_anchor(&app.caret)
    };
    show(
        app,
        Mode::Stt {
            kind,
            title: title.into(),
            body: body.into(),
        },
        anchor,
    );
}

/// Re-render with fresh config after settings changes.
pub fn refresh_if_visible(app: &App) {
    if !is_visible() {
        return;
    }
    let theme = theme::by_id(&app.cfg.theme);
    let cfg = app.cfg.popup.clone();
    POPUP.with(|p| {
        let mut pd = p.borrow_mut();
        let Some(d) = pd.as_mut() else { return };
        render(d, &cfg, theme);
    });
    present();
}
