//! MK-Type-Auto — Persian typing assistant for Windows.
//!
//! While you type in ANY application, a styled popup appears right under the
//! caret suggesting Persian words (frequency-ranked, self-learning, with
//! ZWNJ-tolerant matching). Press Tab to complete. Ctrl+Alt+M toggles
//! on-device speech-to-text (Telegram's TinyASR) that types what you say.
//!
//! Windows-only binary; the pure-Rust core (text/lexicon/config/theme) is
//! unit-tested on any platform.

// platform-independent core — compiled (and tested) everywhere
mod assets;
mod config;
mod lexicon;
mod text;
mod theme;

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod caret;
#[cfg(windows)]
mod dictation;
#[cfg(windows)]
mod hook;
#[cfg(windows)]
mod hotkeys;
#[cfg(windows)]
mod platform;
#[cfg(windows)]
mod popup;
#[cfg(windows)]
mod recorder;
#[cfg(windows)]
mod sender;
#[cfg(windows)]
mod settingsui;
#[cfg(windows)]
mod tray;

fn main() {
    #[cfg(windows)]
    windows_main();
}

#[cfg(windows)]
mod ids {
    pub const FG_CHECK_TIMER: usize = 70;
}

#[cfg(windows)]
fn windows_main() {
    use std::sync::mpsc;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, GetMessageW, LoadCursorW, MessageBoxW, MSG,
        RegisterClassExW, SetTimer, TranslateMessage, WNDCLASSEXW, IDC_ARROW, MB_ICONERROR,
        MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_RTLREADING, WS_OVERLAPPED,
    };

    use crate::app::{app_init, with_app, App, CaretShared, SttShared};
    use crate::config::LearnData;
    use crate::lexicon::{Engine, LearnDelta};

    unsafe {
        if !platform::single_instance() {
            let t = platform::Wide::new("MK-Type-Auto از قبل در حال اجراست (نمادش در سینی سیستم است).");
            let c = platform::Wide::new("MK-Type-Auto");
            let _ = MessageBoxW(
                None,
                t.ptr(),
                c.ptr(),
                MB_ICONINFORMATION | MB_OK | MB_RTLREADING,
            );
            return;
        }
        platform::set_dpi_awareness();
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::UI::Controls::InitCommonControlsEx(
            &windows::Win32::UI::Controls::INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<windows::Win32::UI::Controls::INITCOMMONCONTROLSEX>()
                    as u32,
                dwICC: windows::Win32::UI::Controls::ICC_STANDARD_CLASSES
                    | windows::Win32::UI::Controls::ICC_WIN95_CLASSES,
            },
        );
        let _ = platform::install_fonts();
        let hinst = platform::hinstance();

        // ---- config + lexicon + learned data
        let dir = platform::app_dir();
        let (cfg, first_run) = config::Config::load(&dir);
        let extra = std::fs::read_to_string(dir.join("words_extra.txt")).ok();
        let mut engine = Engine::new(assets::WORDS_FA, extra.as_deref());
        let learn_data = LearnData::load(&dir);
        for (w, f) in learn_data.words {
            *engine.learn.words.entry(w).or_insert(0) = f;
        }
        for (k, f) in learn_data.bigrams {
            if let Some(sep) = k.find('\u{1}') {
                let (p, n) = (k[..sep].to_string(), k[sep + 1..].to_string());
                *engine.learn.bigrams.entry(p).or_default().entry(n).or_insert(0) = f;
            }
        }

        // ---- learn flusher thread (debounced persistence)
        let (learn_tx, learn_rx) = mpsc::channel::<LearnDelta>();
        {
            let dir = dir.clone();
            std::thread::spawn(move || {
                let mut data = LearnData::default();
                loop {
                    match learn_rx.recv_timeout(std::time::Duration::from_millis(4000)) {
                        Ok(delta) => {
                            apply(&mut data, delta);
                            while let Ok(d) = learn_rx.try_recv() {
                                apply(&mut data, d);
                            }
                            data.save(&dir);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            data.save(&dir);
                            return;
                        }
                    }
                }
                fn apply(data: &mut LearnData, d: LearnDelta) {
                    match d {
                        LearnDelta::Word(w) => {
                            *data.words.entry(w).or_insert(0) += 1;
                        }
                        LearnDelta::Bigram(p, n) => {
                            *data.bigrams.entry(format!("{p}\u{1}{n}")).or_insert(0) += 1;
                        }
                    }
                }
            });
        }

        // ---- hidden main window (hotkeys, tray, waveIn, app messages)
        let class_name = platform::Wide::new("MKTypeAutoMain");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: Default::default(),
            lpfnWndProc: Some(main_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: Default::default(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: Default::default(),
            lpszMenuName: windows::core::PCWSTR(std::ptr::null()),
            lpszClassName: class_name.ptr(),
            hIconSm: Default::default(),
        };
        let _ = RegisterClassExW(&wc);
        let hwnd_main = CreateWindowExW(
            Default::default(),
            class_name.ptr(),
            platform::Wide::new("MK-Type-Auto").ptr(),
            WS_OVERLAPPED,
            0,
            0,
            10,
            10,
            None,
            None,
            hinst,
            None,
        )
        .expect("main window");

        let hwnd_popup = popup::create(hinst);

        let app = App {
            cfg,
            engine,
            learn_tx,
            buf: String::new(),
            prev: String::new(),
            sugg: Vec::new(),
            sel: 0,
            enabled: true,
            hwnd_main,
            hwnd_popup,
            hwnd_settings: HWND::default(),
            capture: None,
            last_fg: HWND::default(),
            stt: SttShared::new(),
            caret: CaretShared::new(),
            dict_tx: None,
            dict_running: false,
            downloading: false,
            recorder: None,
            saved_clip: None,
            first_run,
        };
        app_init(app);

        // ---- tray, hotkeys, hooks, caret worker
        tray::add(
            hwnd_main,
            platform::load_icon(assets::ICON_ON),
            "MK-Type-Auto — پیشنهاد واژه (فعال)",
        );
        let fails = with_app(|a| hotkeys::register_all(a));
        if !fails.is_empty() {
            let msg = format!("این کلیدها درگیر هستند و ثبت نشدند:\n{}", fails.join("، "));
            let t = platform::Wide::new(&msg);
            let c = platform::Wide::new("MK-Type-Auto");
            let _ = MessageBoxW(
                hwnd_main,
                t.ptr(),
                c.ptr(),
                MB_ICONWARNING | MB_OK | MB_RTLREADING,
            );
        }
        if !hook::install() {
            let t = platform::Wide::new("نصب هوک صفحه‌کلید ممکن نشد؛ برنامه را به‌صورت «اجرا به عنوان مدیر» امتحان کنید.");
            let c = platform::Wide::new("MK-Type-Auto");
            let _ = MessageBoxW(hwnd_main, t.ptr(), c.ptr(), MB_ICONERROR | MB_OK);
        }
        {
            let (shared, hwnd) = with_app(|a| (a.caret.clone(), a.hwnd_main));
            caret::spawn_worker(shared, hwnd);
        }
        // periodic foreground-change check (hides a stale popup)
        let _ = SetTimer(hwnd_main, ids::FG_CHECK_TIMER, 500, None);

        if first_run {
            with_app(|a| {
                popup::show_toast(a, "MK-Type-Auto آماده است — تایپ کنید تا پیشنهادها ظاهر شوند");
            });
        }

        // ---- message loop
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // ---- cleanup
        hook::uninstall();
        hotkeys::unregister_all(hwnd_main);
        tray::remove(hwnd_main);
        with_app(|a| {
            if let Some(mut r) = a.recorder.take() {
                r.stop();
            }
        });
        let _ = CoUninitialize();
    }
}

#[cfg(windows)]
unsafe extern "system" fn main_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wp: windows::Win32::Foundation::WPARAM,
    lp: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetForegroundWindow, KillTimer, PostQuitMessage,
    };
    use crate::app::with_app;

    match msg {
        windows::Win32::UI::WindowsAndMessaging::WM_HOTKEY => {
            match wp.0 as i32 {
                hotkeys::ID_TOGGLE => with_app(|a| {
                    a.enabled = !a.enabled;
                    if !a.enabled {
                        a.buf.clear();
                        a.sugg.clear();
                        popup::hide();
                    }
                    tray::refresh(a);
                    popup::show_toast(
                        a,
                        if a.enabled {
                            "پیشنهاد واژه‌ها فعال شد ✓"
                        } else {
                            "پیشنهاد واژه‌ها غیرفعال شد ✕"
                        },
                    );
                }),
                hotkeys::ID_TRIGGER => with_app(|a| {
                    if a.enabled {
                        hook::trigger_suggestions(a);
                    } else {
                        popup::show_toast(a, "برای فعال‌سازی، کلید فعال/غیرفعال را بزنید");
                    }
                }),
                hotkeys::ID_DICTATE => with_app(|a| dictation::toggle(a)),
                _ => {}
            }
            LRESULT(0)
        }
        crate::tray::WM_APP_TRAY => {
            let lparam = lp.0 as u32;
            if lparam == windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP
                || lparam == windows::Win32::UI::WindowsAndMessaging::WM_RBUTTONUP
                || lparam == windows::Win32::UI::WindowsAndMessaging::WM_CONTEXTMENU
            {
                let enabled = with_app(|a| a.enabled);
                let cmd = tray::show_menu(hwnd, enabled);
                match cmd {
                    tray::CMD_TOGGLE => with_app(|a| {
                        a.enabled = !a.enabled;
                        if !a.enabled {
                            a.buf.clear();
                            a.sugg.clear();
                            popup::hide();
                        }
                        tray::refresh(a);
                    }),
                    tray::CMD_SETTINGS => settingsui::open(),
                    tray::CMD_ABOUT => {
                        let owner = with_app(|a| a.hwnd_main);
                        settingsui::show_about(owner);
                    }
                    tray::CMD_EXIT => PostQuitMessage(0),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        crate::caret::WM_APP_CARET => {
            with_app(|a| {
                if popup::is_visible() {
                    if let Some(r) = a.caret.snapshot() {
                        popup::reposition(r);
                    }
                }
            });
            LRESULT(0)
        }
        crate::popup::WM_APP_PICK => {
            let row = wp.0;
            with_app(|a| hook::accept_selected(a, row));
            LRESULT(0)
        }
        crate::popup::WM_APP_WHEEL => {
            let delta = wp.0 as isize as i32;
            with_app(|a| {
                let step = if delta > 0 { 24 } else { -24 };
                a.cfg.popup.width = (a.cfg.popup.width + step).clamp(260, 640);
                let dir = platform::app_dir();
                let _ = a.cfg.save(&dir);
                popup::refresh_if_visible(a);
            });
            LRESULT(0)
        }
        crate::dictation::WM_APP_STT => {
            with_app(|a| dictation::on_stt_update(a));
            LRESULT(0)
        }
        crate::dictation::WM_APP_MODELS_LOADED => {
            with_app(|a| dictation::on_models_loaded(a));
            LRESULT(0)
        }
        crate::dictation::WM_APP_MODELS => {
            let ok = wp.0 == 1;
            with_app(|a| dictation::on_download_done(a, ok));
            LRESULT(0)
        }
        crate::sender::WM_APP_RESTORE_CB => {
            let _ = KillTimer(hwnd, 90);
            with_app(|a| sender::restore_clipboard(hwnd, &mut a.saved_clip));
            LRESULT(0)
        }
        crate::recorder::MM_WIM_DATA => {
            let hdr = lp.0 as *mut windows::Win32::Media::Audio::WAVEHDR;
            with_app(|a| {
                if let Some(r) = a.recorder.as_mut() {
                    r.on_data(hdr);
                }
            });
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_TIMER => {
            if wp.0 == ids::FG_CHECK_TIMER {
                with_app(|a| {
                    if popup::is_visible() {
                        let fg = GetForegroundWindow();
                        if !a.last_fg.is_invalid() && fg != a.last_fg {
                            hook::reset_buffer(a);
                        }
                        a.last_fg = fg;
                    } else {
                        a.last_fg = windows::Win32::Foundation::HWND::default();
                    }
                });
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        windows::Win32::UI::WindowsAndMessaging::WM_CLOSE => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        windows::Win32::UI::WindowsAndMessaging::WM_QUERYENDSESSION => LRESULT(1),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
