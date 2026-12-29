//! Settings — loaded from / saved to `%APPDATA%\MK-Type-Auto\config.json`.
//! Platform-independent (the caller resolves the directory).

use serde::{Deserialize, Serialize};
use std::path::Path;

// ---------------------------------------------------------------------------
// hotkeys

pub fn vk_from_key_name(name: &str) -> Option<u32> {
    let name = name.trim();
    if name.eq_ignore_ascii_case("space") {
        return Some(0x20);
    }
    if name.eq_ignore_ascii_case("tab") {
        return Some(0x09);
    }
    if name.eq_ignore_ascii_case("enter") {
        return Some(0x0D);
    }
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphabetic() {
            return Some(c.to_ascii_uppercase() as u32);
        }
        if c.is_ascii_digit() {
            return Some(c as u32);
        }
        // F1..F24
        let up = name.to_ascii_uppercase();
        for (i, f) in (1u32..=24).enumerate() {
            if up == format!("F{}", f) {
                let _ = i;
                return Some(0x70 + f - 1);
            }
        }
    }
    let up = name.to_ascii_uppercase();
    for f in 1u32..=24 {
        if up == format!("F{f}") {
            return Some(0x70 + f - 1);
        }
    }
    None
}

pub fn key_name_from_vk(vk: u32) -> String {
    match vk {
        0x20 => "Space".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x30..=0x39 => format!("{}", vk as u8 as char),
        0x41..=0x5A => format!("{}", vk as u8 as char),
        _ => format!("{vk}"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// virtual-key name: "K", "Space", "F2", "M"…
    pub key: String,
}

impl Default for Hotkey {
    fn default() -> Self {
        Hotkey {
            ctrl: true,
            alt: true,
            shift: false,
            win: false,
            key: "K".into(),
        }
    }
}

impl Hotkey {
    pub fn vk(&self) -> Option<u32> {
        vk_from_key_name(&self.key)
    }

    pub fn label(&self) -> String {
        let mut s = String::new();
        if self.ctrl {
            s.push_str("Ctrl+");
        }
        if self.alt {
            s.push_str("Alt+");
        }
        if self.shift {
            s.push_str("Shift+");
        }
        if self.win {
            s.push_str("Win+");
        }
        s.push_str(&self.key);
        s
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompleteKey {
    Tab,
    Enter,
    CtrlSpace,
}

impl Default for CompleteKey {
    fn default() -> Self {
        CompleteKey::Tab
    }
}

// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PopupCfg {
    pub width: i32,
    pub font_size: i32,
    pub item_height: i32,
    pub max_suggestions: usize,
    /// 60..=100 (%)
    pub opacity: u8,
    pub animation: bool,
    pub show_footer: bool,
}

impl Default for PopupCfg {
    fn default() -> Self {
        PopupCfg {
            width: 360,
            font_size: 16,
            item_height: 46,
            max_suggestions: 6,
            opacity: 96,
            animation: true,
            show_footer: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeysCfg {
    pub complete: CompleteKey,
    pub toggle: Hotkey,
    pub trigger: Hotkey,
    pub dictate: Hotkey,
    pub select_digits: bool,
}

impl Default for KeysCfg {
    fn default() -> Self {
        KeysCfg {
            complete: CompleteKey::default(),
            toggle: Hotkey::default(), // Ctrl+Alt+K
            trigger: Hotkey {
                ctrl: true,
                alt: false,
                shift: false,
                win: false,
                key: "Space".into(),
            },
            dictate: Hotkey {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                key: "M".into(),
            },
            select_digits: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BehaviorCfg {
    /// minimum typed chars before suggestions appear
    pub min_chars: usize,
    /// insert a space automatically after completing a word
    pub auto_space: bool,
    /// learn new words & word pairs while typing
    pub learn: bool,
    /// suggest the next word right after a space
    pub predict_next: bool,
}

impl Default for BehaviorCfg {
    fn default() -> Self {
        BehaviorCfg {
            min_chars: 1,
            auto_space: true,
            learn: true,
            predict_next: false,
        }
    }
}

/// Which TinyASR language pack to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SttModel {
    /// models/fa.tzf — Persian only (~36 MB)
    Fa,
    /// models/en-fa.tzf — English + Persian (~30 MB)
    EnFa,
}

impl Default for SttModel {
    fn default() -> Self {
        SttModel::Fa
    }
}

impl SttModel {
    pub fn file_name(&self) -> &'static str {
        match self {
            SttModel::Fa => "fa.tzf",
            SttModel::EnFa => "en-fa.tzf",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SttCfg {
    pub model: SttModel,
    /// beam width of the full-context pass; 1 = greedy (fastest)
    pub beam: usize,
    /// 0 = auto (all logical processors)
    pub threads: usize,
}

impl Default for SttCfg {
    fn default() -> Self {
        SttCfg {
            model: SttModel::Fa,
            beam: 4,
            threads: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    pub enabled: bool,
    pub theme: String,
    #[serde(default)]
    pub popup: PopupCfg,
    #[serde(default)]
    pub keys: KeysCfg,
    #[serde(default)]
    pub behavior: BehaviorCfg,
    #[serde(default)]
    pub stt: SttCfg,
    #[serde(default = "d_true")]
    pub autostart: bool,
}

fn d_true() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: true,
            theme: "dark".into(),
            popup: PopupCfg::default(),
            keys: KeysCfg::default(),
            behavior: BehaviorCfg::default(),
            stt: SttCfg::default(),
            autostart: false,
        }
    }
}

impl Config {
    /// Load config from `dir/config.json`; creates the default file when
    /// missing or corrupt. Returns (config, first_run).
    pub fn load(dir: &Path) -> (Config, bool) {
        let path = dir.join("config.json");
        let mut first_run = false;
        let cfg = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Config>(&text) {
                Ok(c) => c,
                Err(_) => {
                    let _ = std::fs::rename(&path, dir.join("config.json.bak"));
                    first_run = true;
                    Config::default()
                }
            },
            Err(_) => {
                first_run = true;
                Config::default()
            }
        };
        if first_run {
            let _ = Config::default().save(dir);
        }
        (cfg, first_run)
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("config.json");
        let tmp = dir.join("config.json.tmp");
        let text = serde_json::to_string_pretty(self).unwrap_or_default();
        std::fs::write(&tmp, text.as_bytes())?;
        std::fs::rename(&tmp, path)
    }
}

/// The live-learning dictionary persisted by the flusher thread.
#[derive(Serialize, Deserialize, Default)]
pub struct LearnData {
    pub words: std::collections::HashMap<String, u32>,
    /// "prev\u{1}next" → count
    pub bigrams: std::collections::HashMap<String, u32>,
}

impl LearnData {
    pub fn load(dir: &Path) -> LearnData {
        let path = dir.join("learn.json");
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) {
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        let path = dir.join("learn.json");
        let tmp = dir.join("learn.json.tmp");
        if let Ok(text) = serde_json::to_string(self) {
            if std::fs::write(&tmp, text.as_bytes()).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vk_parse() {
        assert_eq!(vk_from_key_name("K"), Some(0x4B));
        assert_eq!(vk_from_key_name("k"), Some(0x4B));
        assert_eq!(vk_from_key_name("Space"), Some(0x20));
        assert_eq!(vk_from_key_name("F3"), Some(0x72));
        assert_eq!(vk_from_key_name("9"), Some(0x39));
        assert_eq!(key_name_from_vk(0x4B), "K");
        assert_eq!(key_name_from_vk(0x72), "F3");
    }

    #[test]
    fn label() {
        let hk = Hotkey::default();
        assert_eq!(hk.label(), "Ctrl+Alt+K");
    }

    #[test]
    fn json_roundtrip() {
        let c = Config::default();
        let s = serde_json::to_string(&c).unwrap();
        let c2: Config = serde_json::from_str(&s).unwrap();
        assert_eq!(c.keys.toggle, c2.keys.toggle);
        assert_eq!(c.popup.width, c2.popup.width);
    }

    #[test]
    fn defaults_fill_old_configs() {
        // a config missing newer sections still loads
        let s = r#"{"enabled":true,"theme":"light"}"#;
        let c: Config = serde_json::from_str(s).unwrap();
        assert_eq!(c.popup.width, 360);
        assert_eq!(c.keys.dictate.key, "M");
    }
}
