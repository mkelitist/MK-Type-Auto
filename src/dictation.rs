//! Dictation pipeline built on Telegram's TinyASR (GPL-3.0-or-later):
//! press the hotkey → record → on-device recognition (streaming, with a live
//! partial transcript in the popup) → the final text is typed at the caret.
//! Model files are downloaded on demand from the official Hugging Face repo.

use std::cell::RefCell;
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use tinyasr::{Event, Models, Options, Session, Word};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::Urlmon::URLDownloadToFileW;
use windows::Win32::System::Com::CoInitializeEx;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::app::{App, DictMsg, SttPhase, SttShared};
use crate::config::Config;
use crate::popup::{self, SttKind};
use crate::recorder::Recorder;
use crate::sender;

pub const WM_APP_STT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 3;
pub const WM_APP_MODELS: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 7;
pub const WM_APP_MODELS_LOADED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 9;

const HF_BASE: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models";

pub fn models_dir() -> PathBuf {
    let d = crate::platform::app_dir().join("models");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn model_path(cfg: &Config) -> PathBuf {
    models_dir().join(cfg.stt.model.file_name())
}

pub fn vad_path() -> PathBuf {
    models_dir().join("silero_vad.onnx")
}

pub fn models_installed(cfg: &Config) -> bool {
    model_path(cfg).exists() && vad_path().exists()
}

// ---------------------------------------------------------------------------
// model cache (loaded lazily off the UI thread)

struct ModelCache {
    key: &'static str,
    models: Arc<Models>,
}

static CACHE: OnceLock<Mutex<Option<ModelCache>>> = OnceLock::new();

fn cache() -> &'static Mutex<Option<ModelCache>> {
    CACHE.get_or_init(|| Mutex::new(None))
}

pub fn ensure_models(cfg: &Config) -> Result<Arc<Models>, String> {
    let key = cfg.stt.model.file_name();
    if let Some(c) = cache().lock().unwrap().as_ref() {
        if c.key == key {
            return Ok(c.models.clone());
        }
    }
    let mp = model_path(cfg);
    let vp = vad_path();
    let asr = std::fs::read(&mp).map_err(|e| format!("خواندن مدل ممکن نشد: {e}"))?;
    let vad = std::fs::read(&vp).map_err(|e| format!("خواندن VAD ممکن نشد: {e}"))?;
    let mut models =
        Models::load(tinyasr::Files { asr: &asr, vad: &vad }).map_err(|e| e.to_string())?;
    let threads = if cfg.stt.threads > 0 {
        cfg.stt.threads
    } else {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
    };
    models.set_threads(threads);
    let arc = Arc::new(models);
    *cache().lock().unwrap() = Some(ModelCache {
        key,
        models: arc.clone(),
    });
    Ok(arc)
}

// ---------------------------------------------------------------------------
// control (called from the main proc with APP borrowed)

/// Toggle dictation: start recording, or stop → transcribe → type.
pub fn toggle(app: &mut App) {
    if app.downloading {
        return;
    }
    if app.dict_running {
        stop(app);
    } else {
        start(app);
    }
}

pub fn start(app: &mut App) {
    if app.dict_running {
        return;
    }
    if app.stt.phase() == SttPhase::Loading {
        return; // already loading
    }
    if !models_installed(&app.cfg) {
        popup::hide();
        popup::show_stt(
            app,
            SttKind::Err,
            "مدل زبان نصب نیست",
            "از تنظیمات ← بخش «تایپ صوتی» بستهٔ فارسی (~۳۶ مگابایت) را دانلود کنید.",
        );
        return;
    }
    let cfg = app.cfg.clone();
    let hwnd_raw = app.hwnd_main.0 as usize;
    app.stt.set_phase(SttPhase::Loading);
    popup::show_stt(app, SttKind::Work, "در حال بارگذاری مدل…", "");
    let (start_tx, start_rx): (Sender<Result<Arc<Models>, String>>, _) =
        std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let r = ensure_models(&cfg);
        let _ = start_tx.send(r);
        let hwnd = HWND(hwnd_raw as *mut _);
        let _ = unsafe {
            PostMessageW(hwnd, WM_APP_MODELS_LOADED, WPARAM(0), LPARAM(0))
        };
    });
    MODEL_LOAD_RX.with(|s| *s.borrow_mut() = Some(start_rx));
}

thread_local! {
    static MODEL_LOAD_RX: RefCell<Option<Receiver<Result<Arc<Models>, String>>>> =
        RefCell::new(None);
}

/// Continuation once the model load thread finishes (UI thread).
pub fn on_models_loaded(app: &mut App) {
    let rx = MODEL_LOAD_RX.with(|s| s.borrow_mut().take());
    let Some(rx) = rx else { return };
    if app.stt.phase() != SttPhase::Loading {
        return; // user aborted
    }
    let Ok(Ok(models)) = rx.try_recv() else {
        app.stt.set_phase(SttPhase::Idle);
        popup::show_stt(
            app,
            SttKind::Err,
            "بارگذاری مدل شکست خورد",
            "فایل مدل کامل نیست؛ از تنظیمات دوباره دانلودش کنید.",
        );
        return;
    };
    let Some((rec, audio_rx)) = Recorder::start(app.hwnd_main) else {
        app.stt.set_phase(SttPhase::Idle);
        popup::show_stt(app, SttKind::Err, "میکروفن در دسترس نیست", "دسترسی به میکروفن را بررسی کنید.");
        return;
    };
    app.recorder = Some(rec);
    let (tx, ctrl_rx) = std::sync::mpsc::channel::<DictMsg>();
    app.dict_tx = Some(tx);
    app.dict_running = true;
    app.stt.set_phase(SttPhase::Recording);
    *app.stt.partial.lock().unwrap() = String::new();
    popup::show_stt(app, SttKind::Rec, "در حال ضبط گفتار…", "");
    let shared = app.stt.clone();
    let hwnd_raw = app.hwnd_main.0 as usize;
    let beam = app.cfg.stt.beam.max(1);
    std::thread::spawn(move || {
        let hwnd = HWND(hwnd_raw as *mut _);
        run(models, ctrl_rx, audio_rx, shared, hwnd, beam);
    });
}

pub fn stop(app: &mut App) {
    if let Some(mut r) = app.recorder.take() {
        r.stop();
    }
    if let Some(tx) = &app.dict_tx {
        let _ = tx.send(DictMsg::Stop);
    }
    app.dict_tx = None;
    app.dict_running = false;
    app.stt.set_phase(SttPhase::Transcribing);
    popup::show_stt(app, SttKind::Work, "در حال تبدیل گفتار به متن…", "");
}

/// Main proc: recognizer thread state changed (WM_APP_STT).
pub fn on_stt_update(app: &mut App) {
    match app.stt.phase() {
        SttPhase::Recording => {
            let partial = app.stt.partial.lock().unwrap().clone();
            popup::show_stt(app, SttKind::Rec, "در حال ضبط گفتار…", &partial);
        }
        SttPhase::Done(text) => {
            app.stt.set_phase(SttPhase::Idle);
            if text.is_empty() {
                popup::show_toast(app, "صدایی تشخیص داده نشد");
            } else {
                let text = format!("{text} ");
                sender::send_text(&text, app.hwnd_main, &mut app.saved_clip);
                popup::show_toast(app, "گفتار نوشته شد ✓");
            }
        }
        SttPhase::Error(e) => {
            app.stt.set_phase(SttPhase::Idle);
            popup::show_stt(app, SttKind::Err, "خطا", &e);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// recognizer thread

fn join_words(words: &[Word]) -> String {
    let mut s = String::new();
    for w in words {
        if !s.is_empty() && !w.join {
            s.push(' ');
        }
        s.push_str(&w.text);
    }
    s
}

fn run(
    models: Arc<Models>,
    ctrl_rx: Receiver<DictMsg>,
    audio_rx: Receiver<Vec<f32>>,
    shared: Arc<SttShared>,
    hwnd: HWND,
    beam: usize,
) {
    let mut opts = Options::default();
    opts.beam = beam.max(1);
    let mut sess = Session::new(&models, &[], opts); // languages: the model's own
    let mut committed: Vec<Word> = Vec::new();
    let mut partial = String::new();

    loop {
        match ctrl_rx.try_recv() {
            Ok(DictMsg::Stop) | Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
        match audio_rx.recv_timeout(std::time::Duration::from_millis(120)) {
            Ok(chunk) => {
                for e in sess.push(&chunk) {
                    post(e, &shared, hwnd, &mut partial, &mut committed);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    for e in sess.finish() {
        post(e, &shared, hwnd, &mut partial, &mut committed);
    }
    let text = join_words(&committed);
    shared.set_phase(SttPhase::Done(text));
    let _ = unsafe { PostMessageW(hwnd, WM_APP_STT, WPARAM(0), LPARAM(0)) };
}

fn post(
    e: Event,
    shared: &Arc<SttShared>,
    hwnd: HWND,
    partial: &mut String,
    committed: &mut Vec<Word>,
) {
    match e {
        Event::Commit(ws) => committed.extend(ws),
        Event::Replace(ws) => *committed = ws,
        Event::Partial { open, tail } => {
            let mut s = join_words(&open);
            if !s.is_empty() && !tail.is_empty() {
                s.push(' ');
            }
            s.push_str(&join_words(&tail));
            *partial = s.clone();
            *shared.partial.lock().unwrap() = s;
            let _ = unsafe { PostMessageW(hwnd, WM_APP_STT, WPARAM(0), LPARAM(0)) };
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// model download

pub fn start_download(app: &mut App) {
    if app.downloading {
        return;
    }
    app.downloading = true;
    app.stt.set_phase(SttPhase::Downloading);
    let cfg = app.cfg.clone();
    let shared = app.stt.clone();
    let hwnd_raw = app.hwnd_main.0 as usize;
    popup::show_stt(
        app,
        SttKind::Work,
        "در حال دانلود مدل…",
        "بستهٔ زبان TinyASR از Hugging Face دانلود می‌شود (~۳۶ مگابایت).",
    );
    std::thread::spawn(move || {
        let hwnd = HWND(hwnd_raw as *mut _);
        unsafe {
            let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let files: Vec<(String, PathBuf, u64)> = vec![
            (
                format!("{HF_BASE}/{}", cfg.stt.model.file_name()),
                model_path(&cfg),
                30_000_000,
            ),
            (
                format!("{HF_BASE}/silero_vad.onnx"),
                vad_path(),
                1_500_000,
            ),
        ];
        let mut errors: Vec<String> = Vec::new();
        for (url, final_path, expect_min) in files {
            if final_path.exists() {
                continue;
            }
            let tmp = final_path.with_extension("gz.part");
            let u = crate::platform::Wide::new(&url);
            let t = crate::platform::Wide::new(tmp.to_string_lossy().as_ref());
            let ok = unsafe { URLDownloadToFileW(None, u.ptr(), t.ptr(), 0, None) }.is_ok();
            if !ok {
                errors.push(format!(
                    "دانلود {} ممکن نشد — اینترنت را بررسی کنید",
                    final_path
                        .file_name()
                        .map(|f| f.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ));
                let _ = std::fs::remove_file(&tmp);
                continue;
            }
            if let Err(e) = gunzip(&tmp, &final_path, expect_min) {
                errors.push(e.to_string());
                let _ = std::fs::remove_file(&final_path);
            }
            let _ = std::fs::remove_file(&tmp);
        }
        // invalidate the cache so the new model loads next time
        *cache().lock().unwrap() = None;
        if errors.is_empty() {
            shared.set_phase(SttPhase::Idle);
            let _ = unsafe { PostMessageW(hwnd, WM_APP_MODELS, WPARAM(1), LPARAM(0)) };
        } else {
            shared.set_phase(SttPhase::Error(errors.join(" · ")));
            let _ = unsafe { PostMessageW(hwnd, WM_APP_MODELS, WPARAM(0), LPARAM(0)) };
        }
    });
}

/// Main proc: download finished (result travels via the shared phase).
pub fn on_download_done(app: &mut App, ok: bool) {
    app.downloading = false;
    if ok {
        popup::show_toast(app, "مدل زبان آماده شد ✓ حالا با کلید تایپ صوتی حرف بزنید");
    } else {
        let msg = match app.stt.phase() {
            SttPhase::Error(e) => e,
            _ => String::new(),
        };
        app.stt.set_phase(SttPhase::Idle);
        popup::show_stt(app, SttKind::Err, "دانلود مدل شکست خورد", &msg);
    }
}

fn gunzip(src: &PathBuf, dst: &PathBuf, expect_min: u64) -> std::io::Result<()> {
    let f = std::fs::File::open(src)?;
    let mut gz = flate2::read::GzDecoder::new(f);
    let mut out = Vec::new();
    gz.read_to_end(&mut out)?;
    if (out.len() as u64) < expect_min / 3 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "فایل دانلودی کامل نیست".to_string(),
        ));
    }
    let tmp = dst.with_extension("tmp");
    std::fs::write(&tmp, &out)?;
    std::fs::rename(&tmp, dst)?;
    Ok(())
}
