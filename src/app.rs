//! Central application state (UI-thread owned) + cross-thread shared bits.

use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::Foundation::{HWND, RECT};

use crate::config::Config;
use crate::lexicon::{Engine, LearnDelta, Suggestion};

/// Dictation pipeline state shared with the recognizer thread.
#[derive(Clone, Debug, PartialEq)]
pub enum SttPhase {
    Idle,
    Loading,
    Recording,
    Transcribing,
    Downloading,
    Done(String),
    Error(String),
}

pub struct SttShared {
    pub phase: Mutex<SttPhase>,
    /// live partial transcript shown while recording
    pub partial: Mutex<String>,
}

impl SttShared {
    pub fn new() -> Arc<SttShared> {
        Arc::new(SttShared {
            phase: Mutex::new(SttPhase::Idle),
            partial: Mutex::new(String::new()),
        })
    }
    pub fn set_phase(&self, p: SttPhase) {
        *self.phase.lock().unwrap() = p;
    }
    pub fn phase(&self) -> SttPhase {
        self.phase.lock().unwrap().clone()
    }
}

/// Caret rect (screen coords) computed on the UIA worker thread.
pub struct CaretShared {
    pub rect: Mutex<Option<RECT>>,
    pub(crate) pending: Mutex<bool>,
    pub(crate) cv: Condvar,
}

impl CaretShared {
    pub fn new() -> Arc<CaretShared> {
        Arc::new(CaretShared {
            rect: Mutex::new(None),
            pending: Mutex::new(false),
            cv: Condvar::new(),
        })
    }
    /// Ask the worker for a fresh rect (non-blocking).
    pub fn request(&self) {
        let mut p = self.pending.lock().unwrap();
        *p = true;
        self.cv.notify_one();
    }
    pub fn snapshot(&self) -> Option<RECT> {
        *self.rect.lock().unwrap()
    }
}

/// Messages from the UI thread to the recognizer thread.
pub enum DictMsg {
    Stop,
}

/// Everything the UI thread owns. Only touched from the UI thread
/// (hook callbacks, window procs) — cross-thread bits live in Arc's.
pub struct App {
    pub cfg: Config,
    pub engine: Engine,
    pub learn_tx: Sender<LearnDelta>,
    /// the word currently being typed (normalized)
    pub buf: String,
    /// the previous committed word (for bigram predictions)
    pub prev: String,
    pub sugg: Vec<Suggestion>,
    pub sel: usize,
    pub enabled: bool,
    pub hwnd_main: HWND,
    #[allow(dead_code)]
    pub hwnd_popup: HWND,
    pub hwnd_settings: HWND,
    /// hotkey-capture target while the settings dialog is listening:
    /// 1 = toggle, 2 = trigger, 3 = dictate
    pub capture: Option<u8>,
    pub last_fg: HWND,
    pub stt: Arc<SttShared>,
    pub caret: Arc<CaretShared>,
    pub dict_tx: Option<Sender<DictMsg>>,
    pub dict_running: bool,
    pub downloading: bool,
    /// active microphone capture, if any
    pub recorder: Option<crate::recorder::Recorder>,
    /// clipboard text saved before a paste, restored after
    pub saved_clip: Option<String>,
    #[allow(dead_code)]
    pub first_run: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = RefCell::new(None);
}

pub fn app_init(app: App) {
    APP.with(|a| *a.borrow_mut() = Some(app));
}

/// Access the UI-thread app state (UI thread only).
pub fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| f(a.borrow_mut().as_mut().expect("app state")))
}
