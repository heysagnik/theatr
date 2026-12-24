//! %APPDATA%\theatr\settings.json, shared by the agent and the app windows.
use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::{json, Value};

/// Settings are what the Settings window offers. The other fields are fixed:
/// they are never read from or written to the file, so a value left there by an
/// older version has no effect.
#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub models_dir: PathBuf,
    pub confirm_risky: bool,
    pub keep_history: bool,
    pub start_with_windows: bool,
    pub setup_done: bool,
    pub shortcut: String,    // one of SHORTCUTS: shows or hides the pill
    pub memory: bool,          // keep and use what is known about the person
    // fixed
    pub speech_gpu: bool,
    pub unload_secs: u64, // 0 = never
    pub confirm_secs: u64,
    pub limit_apps: bool,
    pub allowed_apps: Vec<String>,
}

/// The global shortcuts on offer; the first is the default.
pub const SHORTCUTS: [&str; 3] = ["alt+space", "ctrl+alt+space", "ctrl+shift+space"];

/// "ctrl+alt+space" as people read it: "Ctrl+Alt+Space".
pub fn shortcut_label(shortcut: &str) -> &'static str {
    match shortcut {
        "ctrl+alt+space" => "Ctrl+Alt+Space",
        "ctrl+shift+space" => "Ctrl+Shift+Space",
        _ => "Alt+Space",
    }
}

pub fn dir() -> PathBuf {
    #[cfg(test)]
    if let Some(data) = crate::fence::data() {
        return data;
    }
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join("theatr")
}

fn default_models() -> PathBuf {
    let development = PathBuf::from(r"D:\theatr-models");
    if development.is_dir() {
        return development;
    }
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default().join("theatr").join("models")
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            models_dir: default_models(),
            speech_gpu: false,
            unload_secs: 300,
            confirm_risky: true,
            confirm_secs: 2,
            limit_apps: false,
            allowed_apps: vec!["notepad.exe".into()],
            keep_history: true,
            start_with_windows: false,
            setup_done: false,
            shortcut: SHORTCUTS[0].into(),
            memory: true,
        }
    }
}

impl Settings {
    /// Missing or unreadable fields keep their defaults.
    pub fn from_json(v: &Value) -> Self {
        let mut s = Settings::default();
        let flag = |key: &str, to: &mut bool| *to = v[key].as_bool().unwrap_or(*to);
        flag("confirm_risky", &mut s.confirm_risky);
        flag("keep_history", &mut s.keep_history);
        flag("start_with_windows", &mut s.start_with_windows);
        flag("setup_done", &mut s.setup_done);
        flag("memory", &mut s.memory);
        if let Some(dir) = v["models_dir"].as_str().filter(|d| !d.is_empty()) {
            s.models_dir = dir.into();
        }
        if let Some(k) = v["shortcut"].as_str().filter(|k| SHORTCUTS.contains(k)) {
            s.shortcut = k.into();
        }
        s
    }

    pub fn to_json(&self) -> Value {
        json!({
            "models_dir": self.models_dir.to_string_lossy(), "confirm_risky": self.confirm_risky,
            "keep_history": self.keep_history, "start_with_windows": self.start_with_windows,
            "setup_done": self.setup_done, "shortcut": self.shortcut,
            "memory": self.memory,
        })
    }

    pub fn load() -> Self {
        let text = std::fs::read_to_string(dir().join("settings.json")).unwrap_or_default();
        Settings::from_json(&serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(dir())?;
        let part = dir().join("settings.json.part");
        std::fs::write(&part, serde_json::to_string_pretty(&self.to_json())?)?;
        std::fs::rename(part, dir().join("settings.json"))
    }
}

/// The settings as they were when this process started.
pub fn get() -> &'static Settings {
    static LOADED: OnceLock<Settings> = OnceLock::new();
    LOADED.get_or_init(Settings::load)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let s = Settings { confirm_risky: false, keep_history: false, setup_done: true, ..Default::default() };
        assert_eq!(Settings::from_json(&s.to_json()), s);
        assert_eq!(Settings::from_json(&json!({"confirm_risky": "bad"})), Settings::default());
    }

    #[test]
    fn removed_options_in_an_old_file_are_ignored() {
        let old = json!({
            "speech_gpu": true, "unload_secs": 0, "confirm_secs": 9, "limit_apps": true,
            "allowed_apps": ["olk.exe"], "history_days": 0, "appearance": "light", "wake_word": true, "listen_hidden": true, "research_online": false,
        });
        assert_eq!(Settings::from_json(&old), Settings::default());
    }

    #[test]
    fn background_fields() {
        let s = Settings { memory: false, shortcut: "ctrl+shift+space".into(), ..Default::default() };
        assert_eq!(Settings::from_json(&s.to_json()), s);
        let old = Settings::from_json(&json!({}));
        assert!(old.shortcut == "alt+space");
        assert_eq!(Settings::from_json(&json!({"shortcut": "f13"})).shortcut, "alt+space");
        assert_eq!(SHORTCUTS.map(shortcut_label), ["Alt+Space", "Ctrl+Alt+Space", "Ctrl+Shift+Space"]);
    }
}
