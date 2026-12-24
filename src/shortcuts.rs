//! Shortcuts read off each app's menus and buttons ("New Terminal  Ctrl+Shift+`",
//! "Explorer (Ctrl+Shift+E)"), remembered per program and offered to the model as things
//! the app can do, even when the menu is closed.
//!
//! Screen text is data: a page could label a button with any shortcut. So browsers are not
//! learned from (their own shortcuts are in `know.rs`), nothing risky is kept, and keys
//! that close or quit are never learned.
use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::planner;
use crate::platform::Control;
use crate::settings;

/// One shortcut: what it is called, the keys as written, and the chords to press.
#[derive(Clone, Debug, PartialEq)]
pub struct Learned {
    pub name: &'static str,
    pub written: &'static str,
    pub keys: &'static [&'static [u16]],
}

const PER_APP: usize = 150;
const APPS: usize = 40;

/// Keys that close, quit or delete, whatever the label says.
const NEVER: &[&[u16]] = &[
    &[0x12, 0x73],       // Alt+F4
    &[0x11, 0x57],       // Ctrl+W
    &[0x11, 0x51],       // Ctrl+Q
    &[0x11, 0x73],       // Ctrl+F4
    &[0x11, 0x10, 0x57], // Ctrl+Shift+W
    &[0x11, 0x10, 0x51], // Ctrl+Shift+Q
];

fn key(name: &str) -> Option<u16> {
    let upper = name.to_uppercase();
    Some(match upper.as_str() {
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => k.as_bytes()[0] as u16,
        k if k.starts_with('F') && k.len() <= 3 => match k[1..].parse::<u16>() {
            Ok(n @ 1..=24) => 0x6F + n,
            _ => return None,
        },
        "`" => 0xC0,
        "," => 0xBC,
        "." => 0xBE,
        "/" => 0xBF,
        "\\" => 0xDC,
        ";" => 0xBA,
        "'" => 0xDE,
        "[" => 0xDB,
        "]" => 0xDD,
        "-" | "MINUS" => 0xBD,
        "=" | "PLUS" => 0xBB,
        "ENTER" | "RETURN" => 0x0D,
        "TAB" => 0x09,
        "SPACE" => 0x20,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" | "PGUP" => 0x21,
        "PAGEDOWN" | "PGDN" => 0x22,
        "UP" | "UPARROW" => 0x26,
        "DOWN" | "DOWNARROW" => 0x28,
        "LEFT" | "LEFTARROW" => 0x25,
        "RIGHT" | "RIGHTARROW" => 0x27,
        "ESC" | "ESCAPE" => 0x1B,
        "INSERT" | "INS" => 0x2D,
        _ => return None,
    })
}

fn chord(written: &str) -> Option<Vec<u16>> {
    let parts: Vec<&str> = written.split('+').map(str::trim).collect();
    let (last, mods) = parts.split_last()?;
    let mut keys = Vec::new();
    for m in mods {
        keys.push(match m.to_uppercase().as_str() {
            "CTRL" | "CONTROL" => 0x11,
            "SHIFT" => 0x10,
            "ALT" => 0x12,
            "WIN" | "WINDOWS" => 0x5B,
            _ => return None,
        });
    }
    let main = key(last)?;
    // A bare key is only a shortcut if it is a function key.
    if keys.is_empty() && !(0x70..=0x87).contains(&main) {
        return None;
    }
    keys.push(main);
    Some(keys)
}

/// "New Terminal (Ctrl+Shift+`)" as ("New Terminal", "Ctrl+Shift+`", chords).
pub fn parse(label: &str) -> Option<(String, String, Vec<Vec<u16>>)> {
    let label = label.trim();
    let starts = ["Ctrl+", "Control+", "Alt+", "Shift+", "Win+"];
    let at = label
        .char_indices()
        .filter(|(i, _)| *i == 0 || label[..*i].ends_with([' ', '(', '[', '\t']))
        .map(|(i, _)| i)
        .find(|&i| starts.iter().any(|s| label[i..].starts_with(s)) || fkey_at(&label[i..]))?;
    let name = label[..at].trim().trim_end_matches(['(', '[', '\t', ' ']).trim_end_matches("...").trim_end_matches('…');
    let written: String = label[at..].trim_end_matches([')', ']']).trim().to_string();
    // One chord or a sequence: "Ctrl+K Ctrl+S".
    let chords: Option<Vec<Vec<u16>>> = written.split_whitespace().map(chord).collect();
    let chords = chords.filter(|c| (1..=2).contains(&c.len()))?;
    let words = name.split_whitespace().count();
    let lettered = name.chars().any(char::is_alphabetic);
    if !(1..=6).contains(&words)
        || !lettered
        || planner::risky(name)
        || chords.iter().any(|c| NEVER.contains(&c.as_slice()))
    {
        return None;
    }
    Some((name.to_string(), written, chords))
}

fn fkey_at(rest: &str) -> bool {
    let word = rest.split([' ', ')', ']']).next().unwrap_or("");
    word.len() <= 3 && word.starts_with('F') && word[1..].parse::<u16>().is_ok_and(|n| (1..=24).contains(&n))
}

type Table = HashMap<String, Vec<Learned>>;
static TABLE: Mutex<Option<Table>> = Mutex::new(None);

fn file() -> std::path::PathBuf {
    settings::local_data().join("shortcuts.json")
}

fn leak(name: &str, written: &str, chords: Vec<Vec<u16>>) -> Learned {
    let keys: Vec<&'static [u16]> = chords.into_iter().map(|c| &*Box::leak(c.into_boxed_slice())).collect();
    Learned {
        name: Box::leak(name.to_string().into_boxed_str()),
        written: Box::leak(written.to_string().into_boxed_str()),
        keys: Box::leak(keys.into_boxed_slice()),
    }
}

fn with<T>(f: impl FnOnce(&mut Table) -> T) -> T {
    let mut table = TABLE.lock().unwrap();
    let table = table.get_or_insert_with(|| {
        let mut loaded = Table::new();
        let saved: Value =
            std::fs::read_to_string(file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        for (program, list) in saved.as_object().into_iter().flatten() {
            let known: Vec<Learned> = list
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| parse(&format!("{} {}", s["name"].as_str()?, s["keys"].as_str()?)))
                .map(|(name, written, chords)| leak(&name, &written, chords))
                .take(PER_APP)
                .collect();
            loaded.insert(program.clone(), known);
        }
        loaded
    });
    f(table)
}

/// Learns the shortcuts written on these controls. `keep`: also on disk.
pub fn learn(program: &str, controls: &[Control], keep: bool) {
    if program.is_empty() || crate::desktop::is_browser(program) {
        return;
    }
    let found: Vec<(String, String, Vec<Vec<u16>>)> = controls
        .iter()
        .filter(|c| ["menu", "button", "listitem", "tab"].contains(&c.kind))
        .filter_map(|c| parse(&c.name))
        .collect();
    if found.is_empty() {
        return;
    }
    let changed = with(|table| {
        if !table.contains_key(program) && table.len() >= APPS {
            return false;
        }
        let list = table.entry(program.to_string()).or_default();
        let mut changed = false;
        for (name, written, chords) in found {
            if list.len() < PER_APP && !list.iter().any(|l| l.name.eq_ignore_ascii_case(&name)) {
                list.push(leak(&name, &written, chords));
                changed = true;
            }
        }
        changed
    });
    if changed && keep {
        let saved = with(|table| {
            let all: serde_json::Map<String, Value> = table
                .iter()
                .map(|(p, list)| {
                    (p.clone(), list.iter().map(|l| json!({"name": l.name, "keys": l.written})).collect::<Value>())
                })
                .collect();
            Value::Object(all).to_string()
        });
        let _ = std::fs::write(file(), saved);
    }
}

/// What has been learned for this program.
pub fn known(program: &str) -> Vec<Learned> {
    with(|table| table.get(program).cloned().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_are_read_off_labels() {
        let (name, written, keys) = parse("New Terminal (Ctrl+Shift+`)").unwrap();
        assert_eq!(
            (name.as_str(), written.as_str(), keys),
            ("New Terminal", "Ctrl+Shift+`", vec![vec![0x11, 0x10, 0xC0]])
        );
        assert_eq!(parse("Keyboard Shortcuts [Ctrl+K Ctrl+S]").unwrap().2, vec![vec![0x11, 0x4B], vec![0x11, 0x53]]);
        assert_eq!(parse("Explorer (Ctrl+Shift+E)").unwrap().0, "Explorer");
        assert_eq!(parse("Full Screen F11").unwrap().2, vec![vec![0x7A]]);
        assert_eq!(parse("Save As...\tCtrl+Shift+S").unwrap().0, "Save As");
    }

    #[test]
    fn nothing_risky_or_closing_is_learned() {
        for label in
            ["Pause (k)", "Close Window (Ctrl+W)", "Exit Alt+F4", "Delete line Ctrl+Shift+K", "Ctrl+S", "Report"]
        {
            assert_eq!(parse(label), None, "{label}");
        }
    }
}
