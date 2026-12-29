//! Settings window (Win32 controls, Vazirmatn font, RTL labels):
//! theme, popup size, keys, behavior, TinyASR model download, autostart.

use std::cell::RefCell;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, COLOR_BTNFACE, CreateFontW, EndPaint, GetSysColorBrush, HFONT, InvalidateRect,
    PAINTSTRUCT,
};
use windows::Win32::UI::Controls::BST_CHECKED;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CREATESTRUCTW,
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetDlgItem, HWND_TOPMOST, HMENU, IDC_ARROW,
    LoadCursorW, MB_ICONINFORMATION, MB_OK, MB_RTLREADING, MB_RIGHT, MessageBoxW,
    RegisterClassExW, SendMessageW, SetWindowTextW, SetWindowPos, ShowWindow, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_DESTROY,
    WM_DPICHANGED, WM_PAINT, WM_SETFONT, WNDCLASSEXW,
};

use crate::app::with_app;
use crate::config::{CompleteKey, Config, SttModel};
use crate::platform::Wide;
use crate::popup;
use crate::theme::THEMES;
use crate::{dictation, hotkeys, tray};

pub const WM_APP_CAPTURE: u32 = WM_APP + 10;

// control ids
const C_THEME: i32 = 100;
const C_WIDTH: i32 = 101;
const C_FONT: i32 = 102;
const C_ITEMH: i32 = 103;
const C_MAX: i32 = 104;
const C_OPACITY: i32 = 105;
const C_FOOTER: i32 = 106;
const C_ANIM: i32 = 107;
const C_COMPLETE: i32 = 110;
const B_HK_TOGGLE: i32 = 111;
const B_HK_TRIGGER: i32 = 112;
const B_HK_DICTATE: i32 = 113;
const L_HK_TOGGLE: i32 = 114;
const L_HK_TRIGGER: i32 = 115;
const L_HK_DICTATE: i32 = 116;
const C_DIGITS: i32 = 117;
const C_MINCHARS: i32 = 120;
const C_AUTOSPACE: i32 = 121;
const C_LEARN: i32 = 122;
const C_PREDICT: i32 = 123;
const C_STTMODEL: i32 = 130;
const B_DOWNLOAD: i32 = 131;
const B_MODELS_DIR: i32 = 132;
const L_STT_STATUS: i32 = 133;
const C_AUTOSTART: i32 = 140;
const B_SAVE: i32 = 150;
const B_DEFAULTS: i32 = 151;
const B_CLOSE: i32 = 152;

const DESIGN_W: i32 = 560;

// raw style bits (WS_/CBS_/BS_/SS_ combined as u32)
const WS_VSCROLL_BIT: u32 = 0x0020_0000;
const CBS_DROPDOWNLIST_BIT: u32 = 0x0003;
const BS_AUTOCHECKBOX_BIT: u32 = 0x0003;
const BS_GROUPBOX_BIT: u32 = 0x0007;
const SS_RIGHT_BIT: u32 = 0x0002;

thread_local! {
    static FONT: RefCell<Option<HFONT>> = RefCell::new(None);
}

fn send_msg(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe { SendMessageW(hwnd, msg, WPARAM(wp), LPARAM(lp)).0 }
}

/// Open the settings window (creates it if needed). Must be called outside
/// any `with_app` borrow — CreateWindowExW dispatches WM_CREATE.
pub fn open() {
    let (exists, hwnd) = with_app(|a| (!a.hwnd_settings.is_invalid(), a.hwnd_settings));
    if exists {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        return;
    }
    unsafe {
        let hinst = crate::platform::hinstance();
        let class_name = Wide::new("MKTypeAutoSettings");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: Default::default(),
            lpfnWndProc: Some(settings_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: crate::platform::load_icon(crate::assets::ICON_ON),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszMenuName: windows::core::PCWSTR(std::ptr::null()),
            lpszClassName: class_name.ptr(),
            hIconSm: Default::default(),
        };
        let _ = RegisterClassExW(&wc);
        let s = GetDpiForSystem() as f32 / 96.0;
        let sx = |v: i32| (v as f32 * s).round() as i32;
        let title = Wide::new("تنظیمات MK-Type-Auto");
        let style = windows::Win32::UI::WindowsAndMessaging::WS_OVERLAPPED
            | windows::Win32::UI::WindowsAndMessaging::WS_CAPTION
            | windows::Win32::UI::WindowsAndMessaging::WS_SYSMENU
            | windows::Win32::UI::WindowsAndMessaging::WS_MINIMIZEBOX;
        let hwnd = match CreateWindowExW(
            windows::Win32::UI::WindowsAndMessaging::WS_EX_TOPMOST,
            class_name.ptr(),
            title.ptr(),
            style,
            60,
            40,
            sx(DESIGN_W),
            sx(150),
            None,
            None,
            hinst,
            None,
        ) {
            Ok(h) => h,
            Err(_) => return,
        };
        with_app(|a| a.hwnd_settings = hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
}

unsafe fn mk_control(
    hwnd: HWND,
    hinst: HINSTANCE,
    class: &str,
    text: &str,
    style_bits: u32,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> HWND {
    let (class, text) = (Wide::new(class), Wide::new(text));
    CreateWindowExW(
        Default::default(),
        class.ptr(),
        text.ptr(),
        windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style_bits),
        x,
        y,
        w,
        h,
        hwnd,
        HMENU(id as isize as *mut core::ffi::c_void),
        hinst,
        None,
    )
    .unwrap_or_default()
}

unsafe fn add_static(
    hwnd: HWND,
    hinst: HINSTANCE,
    text: &str,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> HWND {
    let c = mk_control(
        hwnd,
        hinst,
        "STATIC",
        text,
        SS_RIGHT_BIT,
        id,
        x,
        y,
        w,
        h,
    );
    set_font(c);
    c
}

unsafe fn add_combo(
    hwnd: HWND,
    hinst: HINSTANCE,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    items: &[&str],
    sel: usize,
) -> HWND {
    let c = mk_control(
        hwnd,
        hinst,
        "COMBOBOX",
        "",
        CBS_DROPDOWNLIST_BIT | WS_VSCROLL_BIT,
        id,
        x,
        y,
        w,
        20 * (items.len() as i32 + 1),
    );
    for it in items {
        let s = Wide::new(it);
        let _ = send_msg(c, CB_ADDSTRING as u32, 0, s.ptr().0 as isize);
    }
    let _ = send_msg(c, CB_SETCURSEL as u32, sel, 0);
    set_font(c);
    c
}

unsafe fn add_check(
    hwnd: HWND,
    hinst: HINSTANCE,
    text: &str,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    checked: bool,
) -> HWND {
    let c = mk_control(
        hwnd,
        hinst,
        "BUTTON",
        text,
        BS_AUTOCHECKBOX_BIT,
        id,
        x,
        y,
        w,
        26,
    );
    let _ = send_msg(
        c,
        BM_SETCHECK as u32,
        if checked { BST_CHECKED.0 as usize } else { 0 },
        0,
    );
    set_font(c);
    c
}

unsafe fn add_button(
    hwnd: HWND,
    hinst: HINSTANCE,
    text: &str,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
) -> HWND {
    let c = mk_control(hwnd, hinst, "BUTTON", text, BS_PUSHBUTTON_BIT, id, x, y, w, 32);
    set_font(c);
    c
}

const BS_PUSHBUTTON_BIT: u32 = 0x0000;

unsafe fn set_font(hwnd: HWND) {
    let f = FONT.with(|f| f.borrow().as_ref().copied()).unwrap_or_default();
    if !f.is_invalid() {
        let _ = send_msg(
            hwnd,
            WM_SETFONT as u32,
            f.0 as usize,
            1,
        );
    }
}

unsafe fn get_combo_sel(hwnd: HWND, id: i32) -> i32 {
    let child = get_ctrl(hwnd, id);
    send_msg(child, CB_GETCURSEL as u32, 0, 0) as i32
}

unsafe fn get_ctrl(hwnd: HWND, id: i32) -> HWND {
    GetDlgItem(hwnd, id).unwrap_or_default()
}

unsafe fn is_checked(hwnd: HWND, id: i32) -> bool {
    let child = get_ctrl(hwnd, id);
    send_msg(child, BM_GETCHECK as u32, 0, 0) == BST_CHECKED.0 as isize
}

unsafe fn select(hwnd: HWND, id: i32, idx: usize) {
    let c = get_ctrl(hwnd, id);
    let _ = send_msg(c, CB_SETCURSEL as u32, idx, 0);
}

unsafe fn set_hk_label(hwnd: HWND, label_id: i32, hk: &crate::config::Hotkey) {
    let child = get_ctrl(hwnd, label_id);
    let s = Wide::new(&hk.label());
    let _ = SetWindowTextW(child, s.ptr());
}

unsafe extern "system" fn settings_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lp.0 as *const CREATESTRUCTW);
            build_ui(hwnd, cs.hInstance);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let _ = InvalidateRect(hwnd, None, true);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wp.0 & 0xFFFF) as i32;
            match id {
                B_SAVE => {
                    save_from_ui(hwnd);
                    LRESULT(0)
                }
                B_DEFAULTS => {
                    let d = Config::default();
                    fill_ui(hwnd, &d);
                    LRESULT(0)
                }
                B_CLOSE | 2 => {
                    with_app(|a| {
                        a.capture = None;
                        a.hwnd_settings = windows::Win32::Foundation::HWND::default();
                    });
                    let _ = DestroyWindow(hwnd);
                    LRESULT(0)
                }
                B_HK_TOGGLE | B_HK_TRIGGER | B_HK_DICTATE => {
                    let (target, label) = match id {
                        B_HK_TOGGLE => (1u8, L_HK_TOGGLE),
                        B_HK_TRIGGER => (2, L_HK_TRIGGER),
                        _ => (3, L_HK_DICTATE),
                    };
                    with_app(|a| a.capture = Some(target));
                    let child = get_ctrl(hwnd, label);
                    let s = Wide::new("کلید دلخواه را بزنید… (Esc = لغو)");
                    let _ = SetWindowTextW(child, s.ptr());
                    LRESULT(0)
                }
                B_DOWNLOAD => {
                    with_app(|a| dictation::start_download(a));
                    LRESULT(0)
                }
                B_MODELS_DIR => {
                    let dir = dictation::models_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    open_folder(&dir);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
        WM_APP_CAPTURE => {
            refresh_capture_labels(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            with_app(|a| {
                a.capture = None;
                a.hwnd_settings = windows::Win32::Foundation::HWND::default();
            });
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => {
            with_app(|a| {
                if a.hwnd_settings == hwnd {
                    a.hwnd_settings = windows::Win32::Foundation::HWND::default();
                    a.capture = None;
                }
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn open_folder(path: &std::path::Path) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer.exe")
        .arg(path)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn();
}

pub fn refresh_capture_labels(hwnd: HWND) {
    let (t, tr, d) = with_app(|a| {
        (
            a.cfg.keys.toggle.clone(),
            a.cfg.keys.trigger.clone(),
            a.cfg.keys.dictate.clone(),
        )
    });
    unsafe {
        set_hk_label(hwnd, L_HK_TOGGLE, &t);
        set_hk_label(hwnd, L_HK_TRIGGER, &tr);
        set_hk_label(hwnd, L_HK_DICTATE, &d);
    }
}

unsafe fn build_ui(hwnd: HWND, hinst: HINSTANCE) {
    let s = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) as f32 / 96.0;
    let sx = |v: i32| (v as f32 * s).round() as i32;
    let face = Wide::new("Vazirmatn");
    let f = CreateFontW(sx(15), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 0, 0, face.ptr());
    FONT.with(|fl| *fl.borrow_mut() = Some(f));

    let (cfg, installed) = with_app(|a| (a.cfg.clone(), dictation::models_installed(&a.cfg)));

    let lw = sx(170);
    let lx = sx(DESIGN_W) - sx(20) - lw;
    let cw = sx(200);
    let cx = sx(24);

    let mut y = sx(10);
    let group_h_pad = sx(6);

    // ---- ظاهر
    y = group(hwnd, hinst, "ظاهر و اندازه", y, s) + group_h_pad;
    let theme_names: Vec<&'static str> = THEMES.iter().map(|t| t.name_fa).collect();
    row_combo(hwnd, hinst, "تم", C_THEME, lx, &mut y, lw, cw, s, &theme_names);
    select(hwnd, C_THEME, THEMES.iter().position(|t| t.id == cfg.theme).unwrap_or(0));
    row_combo(hwnd, hinst, "عرض پنجرهٔ پیشنهادها", C_WIDTH, lx, &mut y, lw, cw, s,
        &["کوچک (۳۰۰)", "متوسط (۳۶۰)", "بزرگ (۴۳۰)", "خیلی بزرگ (۵۲۰)"]);
    select(hwnd, C_WIDTH, match cfg.popup.width { 200..=320 => 0, 321..=390 => 1, 391..=470 => 2, _ => 3 });
    row_combo(hwnd, hinst, "اندازهٔ فونت", C_FONT, lx, &mut y, lw, cw, s,
        &["۱۲", "۱۳", "۱۴", "۱۵", "۱۶", "۱۷", "۱۸", "۱۹", "۲۰"]);
    select(hwnd, C_FONT, (cfg.popup.font_size - 12).clamp(0, 8) as usize);
    row_combo(hwnd, hinst, "ارتفاع هر ردیف", C_ITEMH, lx, &mut y, lw, cw, s,
        &["۳۴", "۳۸", "۴۲", "۴۶", "۵۰", "۵۶", "۶۲"]);
    select(hwnd, C_ITEMH, match cfg.popup.item_height { ..=35 => 0, 36..=39 => 1, 40..=43 => 2, 44..=47 => 3, 48..=52 => 4, 53..=58 => 5, _ => 6 });
    row_combo(hwnd, hinst, "تعداد پیشنهادها", C_MAX, lx, &mut y, lw, cw, s,
        &["۳", "۴", "۵", "۶", "۷", "۸", "۹"]);
    select(hwnd, C_MAX, cfg.popup.max_suggestions.saturating_sub(3).min(6));
    row_combo(hwnd, hinst, "شفافیت پنجره", C_OPACITY, lx, &mut y, lw, cw, s,
        &["۶۰٪", "۷۰٪", "۸۰٪", "۹۰٪", "۹۵٪", "۱۰۰٪"]);
    select(hwnd, C_OPACITY, match cfg.popup.opacity { ..=64 => 0, 65..=74 => 1, 75..=84 => 2, 85..=92 => 3, 93..=97 => 4, _ => 5 });
    add_check(hwnd, hinst, "نمایش راهنمای کلیدها در پایین پنجره", C_FOOTER, cx, y, sx(300), cfg.popup.show_footer);
    add_check(hwnd, hinst, "انیمیشن باز شدن", C_ANIM, cx + sx(310), y, sx(160), cfg.popup.animation);
    y += sx(40) + sx(10);

    // ---- کلیدها
    y = group(hwnd, hinst, "کلیدها", y, s) + group_h_pad;
    row_combo(hwnd, hinst, "کلید تکمیل واژه", C_COMPLETE, lx, &mut y, lw, cw, s,
        &["Tab", "Enter", "Ctrl+Space"]);
    select(hwnd, C_COMPLETE, match cfg.keys.complete { CompleteKey::Tab => 0, CompleteKey::Enter => 1, CompleteKey::CtrlSpace => 2 });
    hotkey_row(hwnd, hinst, "فعال / غیرفعال کردن", L_HK_TOGGLE, B_HK_TOGGLE, lx, &mut y, lw, cw, s, &cfg.keys.toggle.label());
    hotkey_row(hwnd, hinst, "نمایش فوری پیشنهادها", L_HK_TRIGGER, B_HK_TRIGGER, lx, &mut y, lw, cw, s, &cfg.keys.trigger.label());
    hotkey_row(hwnd, hinst, "تایپ صوتی (ضبط)", L_HK_DICTATE, B_HK_DICTATE, lx, &mut y, lw, cw, s, &cfg.keys.dictate.label());
    add_check(hwnd, hinst, "انتخاب پیشنهاد با کلیدهای عدد ۱ تا ۹", C_DIGITS, cx, y, sx(360), cfg.keys.select_digits);
    y += sx(40) + sx(10);

    // ---- رفتار
    y = group(hwnd, hinst, "رفتار", y, s) + group_h_pad;
    row_combo(hwnd, hinst, "حداقل حروف برای نمایش پیشنهاد", C_MINCHARS, lx, &mut y, lw, cw, s,
        &["۱", "۲", "۳"]);
    select(hwnd, C_MINCHARS, cfg.behavior.min_chars.saturating_sub(1).min(2));
    add_check(hwnd, hinst, "فاصلهٔ خودکار بعد از تکمیل واژه", C_AUTOSPACE, cx, y, sx(280), cfg.behavior.auto_space);
    add_check(hwnd, hinst, "یادگیری واژه‌های تازه", C_LEARN, cx + sx(290), y, sx(180), cfg.behavior.learn);
    y += sx(40);
    add_check(hwnd, hinst, "پیش‌بینی واژهٔ بعدی بعد از فاصله", C_PREDICT, cx, y, sx(330), cfg.behavior.predict_next);
    y += sx(40) + sx(10);

    // ---- تایپ صوتی
    y = group(hwnd, hinst, "تایپ صوتی (مدل TinyASR تلگرام — کاملاً آفلاین)", y, s) + group_h_pad;
    row_combo(hwnd, hinst, "بستهٔ زبان", C_STTMODEL, lx, &mut y, lw, cw, s,
        &["فارسی", "فارسی + انگلیسی"]);
    select(hwnd, C_STTMODEL, match cfg.stt.model { SttModel::Fa => 0, SttModel::EnFa => 1 });
    let status = if installed { "مدل نصب شده ✓" } else { "مدل هنوز دانلود نشده" };
    add_static(hwnd, hinst, status, L_STT_STATUS, cx, y, sx(190), sx(26));
    add_button(hwnd, hinst, "دانلود مدل (~۳۶ م‌ب)", B_DOWNLOAD, cx + sx(200), y - sx(3), sx(160));
    add_button(hwnd, hinst, "پوشهٔ مدل‌ها", B_MODELS_DIR, cx + sx(370), y - sx(3), sx(110));
    y += sx(40) + sx(10);

    // ---- پایین
    add_check(hwnd, hinst, "اجرای خودکار در روشن شدن ویندوز", C_AUTOSTART, cx, y, sx(320), cfg.autostart);
    y += sx(44);
    add_button(hwnd, hinst, "ذخیره", B_SAVE, cx, y, sx(110));
    add_button(hwnd, hinst, "پیش‌فرض‌ها", B_DEFAULTS, cx + sx(125), y, sx(120));
    add_button(hwnd, hinst, "بستن", B_CLOSE, cx + sx(260), y, sx(110));
    y += sx(56);

    // resize the frame to the content height
    let need = y + sx(24);
    let mut rc = RECT::default();
    let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
    if need > rc.bottom {
        let _ = SetWindowPos(
            hwnd,
            windows::Win32::Foundation::HWND::default(),
            0,
            0,
            sx(DESIGN_W),
            need + sx(40),
            SWP_NOMOVE | SWP_NOACTIVATE,
        );
    }
}

unsafe fn group(hwnd: HWND, hinst: HINSTANCE, title: &str, y: i32, s: f32) -> i32 {
    let sx = |v: i32| (v as f32 * s).round() as i32;
    let g = mk_control(
        hwnd,
        hinst,
        "BUTTON",
        title,
        BS_GROUPBOX_BIT,
        0,
        sx(8),
        y,
        sx(DESIGN_W) - sx(16),
        sx(28),
    );
    set_font(g);
    y + sx(8)
}

unsafe fn row_combo(
    hwnd: HWND,
    hinst: HINSTANCE,
    label: &str,
    id: i32,
    lx: i32,
    y: &mut i32,
    lw: i32,
    cw: i32,
    s: f32,
    items: &[&str],
) {
    let sx = |v: i32| (v as f32 * s).round() as i32;
    add_static(hwnd, hinst, label, 0, lx, *y, lw, sx(26));
    add_combo(hwnd, hinst, id, sx(24), *y, cw, items, 0);
    *y += sx(36);
}

unsafe fn hotkey_row(
    hwnd: HWND,
    hinst: HINSTANCE,
    label: &str,
    label_id: i32,
    btn_id: i32,
    lx: i32,
    y: &mut i32,
    lw: i32,
    cw: i32,
    s: f32,
    value: &str,
) {
    let sx = |v: i32| (v as f32 * s).round() as i32;
    add_static(hwnd, hinst, label, 0, lx, *y, lw, sx(26));
    add_static(hwnd, hinst, value, label_id, sx(24), *y, cw - sx(90), sx(26));
    add_button(hwnd, hinst, "تغییر", btn_id, sx(24) + cw - sx(80), *y, sx(75));
    *y += sx(38);
}

/// Read all controls into the config, apply live, save to disk.
unsafe fn save_from_ui(hwnd: HWND) {
    let mut problems: Vec<String> = Vec::new();
    with_app(|a| {
        let c = &mut a.cfg;
        c.theme = THEMES[(get_combo_sel(hwnd, C_THEME).max(0) as usize) % THEMES.len()]
            .id
            .to_string();
        c.popup.width = [300, 360, 430, 520][get_combo_sel(hwnd, C_WIDTH).clamp(0, 3) as usize];
        c.popup.font_size = get_combo_sel(hwnd, C_FONT).clamp(0, 8) + 12;
        c.popup.item_height = [34, 38, 42, 46, 50, 56, 62]
            [get_combo_sel(hwnd, C_ITEMH).clamp(0, 6) as usize];
        c.popup.max_suggestions = (get_combo_sel(hwnd, C_MAX).clamp(0, 6) + 3) as usize;
        c.popup.opacity = [60, 70, 80, 90, 95, 100]
            [get_combo_sel(hwnd, C_OPACITY).clamp(0, 5) as usize];
        c.popup.show_footer = is_checked(hwnd, C_FOOTER);
        c.popup.animation = is_checked(hwnd, C_ANIM);
        c.keys.complete = match get_combo_sel(hwnd, C_COMPLETE).clamp(0, 2) {
            0 => CompleteKey::Tab,
            1 => CompleteKey::Enter,
            _ => CompleteKey::CtrlSpace,
        };
        c.keys.select_digits = is_checked(hwnd, C_DIGITS);
        c.behavior.min_chars = (get_combo_sel(hwnd, C_MINCHARS).clamp(0, 2) + 1) as usize;
        c.behavior.auto_space = is_checked(hwnd, C_AUTOSPACE);
        c.behavior.learn = is_checked(hwnd, C_LEARN);
        c.behavior.predict_next = is_checked(hwnd, C_PREDICT);
        c.stt.model = if get_combo_sel(hwnd, C_STTMODEL) == 1 {
            SttModel::EnFa
        } else {
            SttModel::Fa
        };
        let new_autostart = is_checked(hwnd, C_AUTOSTART);
        if new_autostart != c.autostart {
            c.autostart = new_autostart;
            crate::platform::set_autostart(new_autostart);
        }
        let dir = crate::platform::app_dir();
        let _ = c.save(&dir);
        let fails = hotkeys::register_all(a);
        if !fails.is_empty() {
            problems.push(fails.join("، "));
        }
        tray::refresh(a);
        popup::refresh_if_visible(a);
    });
    let (title, body) = if problems.is_empty() {
        (
            "تنظیمات ذخیره شد ✓".to_string(),
            "تنظیمات MK-Type-Auto".to_string(),
        )
    } else {
        (
            format!("این کلیدها درگیر هستند و ثبت نشدند:\n{}", problems.join("\n")),
            "MK-Type-Auto".to_string(),
        )
    };
    let t = Wide::new(&title);
    let c2 = Wide::new(&body);
    let _ = MessageBoxW(
        hwnd,
        t.ptr(),
        c2.ptr(),
        MB_OK | MB_ICONINFORMATION | MB_RTLREADING | MB_RIGHT,
    );
}

unsafe fn fill_ui(hwnd: HWND, cfg: &Config) {
    select(hwnd, C_THEME, THEMES.iter().position(|t| t.id == cfg.theme).unwrap_or(0));
    select(hwnd, C_WIDTH, match cfg.popup.width { 200..=320 => 0, 321..=390 => 1, 391..=470 => 2, _ => 3 });
    select(hwnd, C_FONT, (cfg.popup.font_size - 12).clamp(0, 8) as usize);
    select(hwnd, C_ITEMH, match cfg.popup.item_height { ..=35 => 0, 36..=39 => 1, 40..=43 => 2, 44..=47 => 3, 48..=52 => 4, 53..=58 => 5, _ => 6 });
    select(hwnd, C_MAX, cfg.popup.max_suggestions.saturating_sub(3).min(6));
    select(hwnd, C_OPACITY, match cfg.popup.opacity { ..=64 => 0, 65..=74 => 1, 75..=84 => 2, 85..=92 => 3, 93..=97 => 4, _ => 5 });
    let check = |id: i32, v: bool| {
        let c = get_ctrl(hwnd, id);
        let _ = send_msg(c, BM_SETCHECK as u32, if v { BST_CHECKED.0 as usize } else { 0 }, 0);
    };
    check(C_FOOTER, cfg.popup.show_footer);
    check(C_ANIM, cfg.popup.animation);
    check(C_DIGITS, cfg.keys.select_digits);
    check(C_AUTOSPACE, cfg.behavior.auto_space);
    check(C_LEARN, cfg.behavior.learn);
    check(C_PREDICT, cfg.behavior.predict_next);
    check(C_AUTOSTART, cfg.autostart);
    select(hwnd, C_COMPLETE, match cfg.keys.complete { CompleteKey::Tab => 0, CompleteKey::Enter => 1, CompleteKey::CtrlSpace => 2 });
    select(hwnd, C_MINCHARS, cfg.behavior.min_chars.saturating_sub(1).min(2));
    select(hwnd, C_STTMODEL, match cfg.stt.model { SttModel::Fa => 0, SttModel::EnFa => 1 });
    let (t, tr, d) = (cfg.keys.toggle.clone(), cfg.keys.trigger.clone(), cfg.keys.dictate.clone());
    set_hk_label(hwnd, L_HK_TOGGLE, &t);
    set_hk_label(hwnd, L_HK_TRIGGER, &tr);
    set_hk_label(hwnd, L_HK_DICTATE, &d);
}

pub fn show_about(owner: HWND) {
    let text = format!(
        "{} {}\n\nپیشنهادگر واژهٔ فارسی + تایپ صوتی آفلاین (TinyASR تلگرام) برای ویندوز\n\nکلیدها:\n• تکمیل واژه: Tab (قابل تغییر)\n• ↑↓ انتخاب · Esc بستن\n• فعال/غیرفعال: Ctrl+Alt+K\n• نمایش فوری: Ctrl+Space\n• تایپ صوتی: Ctrl+Alt+M\n\nهمهٔ پردازش‌ها روی همین سیستم انجام می‌شود؛ چیزی به اینترنت فرستاده نمی‌شود.\n\nفونت: وزیرمتن (OFL) · مدل گفتار: TinyASR (GPL-3.0+)",
        crate::assets::APP_NAME,
        crate::assets::APP_VERSION
    );
    let t = Wide::new(&text);
    let c = Wide::new("دربارهٔ MK-Type-Auto");
    unsafe {
        let _ = MessageBoxW(owner, t.ptr(), c.ptr(), MB_OK | MB_ICONINFORMATION | MB_RTLREADING | MB_RIGHT);
    }
}
