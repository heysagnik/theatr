//! How to use each app and site, learned from what they show: shortcuts written on menus
//! and buttons, which menu a command is in, and the pages a site links to from its own
//! navigation. Remembered per program or site and offered to the model as things that can
//! be done, even when they are not in sight.
//!
//! Screen text is data: a page could label a button with any shortcut. So no shortcut is
//! learned inside a browser, a site's links only lead within that site, and nothing risky,
//! closing or signing out is kept. Names that look like files are left out, so a list of
//! recent files is not remembered.
use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::planner;
use crate::platform::Control;
use crate::settings;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// Chords, one after another.
    Keys(&'static [&'static [u16]]),
    /// In the menu that `written` names.
    Menu,
    /// At the address in `written`.
    Page,
}

/// One thing an app or site can do. `written`: the shortcut, menu or address.
#[derive(Clone, Debug, PartialEq)]
pub struct Learned {
    pub name: &'static str,
    pub written: &'static str,
    pub way: Way,
}

const PER_APP: usize = 300;
const APPS: usize = 150;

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

/// Words that begin a command which ends something.
const ENDS: &[&str] = &["close", "exit", "quit", "logout", "restart", "shutdown"];

/// A command's name as it is remembered, if it is one to remember.
fn fit(label: &str) -> Option<String> {
    let name = label.split('\t').next()?.trim().trim_end_matches("...").trim_end_matches('…').trim();
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let first = words.first()?;
    // "C:\\notes.txt", "1 budget.xlsx": somebody's file.
    let file = |w: &&str| w.contains('\\') || w.contains(':') || w.trim_matches('.').contains('.');
    let ends = ENDS.contains(first) || lower.starts_with("sign out") || lower.starts_with("log out");
    let numbered = first.chars().all(|c| c.is_ascii_digit());
    let lettered = name.chars().any(char::is_alphabetic);
    let good = words.len() <= 6 && name.len() <= 60 && lettered && !numbered && !ends;
    (good && !words.iter().any(file) && !planner::risky(name)).then(|| name.to_string())
}

/// Is this label the command that was remembered as `item`?
pub fn names(label: &str, item: &str) -> bool {
    parse(label).map(|(name, ..)| name).or_else(|| fit(label)).is_some_and(|name| name == item)
}

/// The site an address belongs to, as it is remembered.
pub fn site(url: &str) -> Option<String> {
    let host = url.strip_prefix("https://")?.split(['/', '?', '#']).next()?;
    let plain = host.contains('.') && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c));
    plain.then(|| format!("site:{}", host.to_lowercase()))
}

fn still(text: &str) -> &'static str {
    Box::leak(text.to_string().into_boxed_str())
}

fn by_keys(name: &str, written: &str, chords: Vec<Vec<u16>>) -> Learned {
    let keys: Vec<&'static [u16]> = chords.into_iter().map(|c| &*Box::leak(c.into_boxed_slice())).collect();
    Learned { name: still(name), written: still(written), way: Way::Keys(Box::leak(keys.into_boxed_slice())) }
}

/// Something in a menu: by its shortcut where it has one, or else by the menu.
fn by_menu(menu: &str, label: &str, keys: &str) -> Option<Learned> {
    let name = fit(label);
    // A shortcut may be in the name or be given beside it.
    let written = if keys.is_empty() { label.to_string() } else { format!("{} {keys}", name.as_deref()?) };
    if let Some((name, written, chords)) = parse(&written) {
        return fit(&name).map(|name| by_keys(&name, &written, chords));
    }
    let closes = keys.split_whitespace().filter_map(chord).any(|c| NEVER.contains(&c.as_slice()));
    let menu = fit(menu)?;
    let name = name.filter(|_| !closes)?;
    Some(Learned { name: still(&name), written: still(&menu), way: Way::Menu })
}

/// A site's link, if it stays on that site and says nothing about what was looked for.
fn by_link(site_name: &str, name: &str, url: &str) -> Option<Learned> {
    // "Inbox 3 unread" is the inbox on any day.
    let words: Vec<&str> =
        name.split_whitespace().take_while(|w| !w.chars().any(|c| c.is_ascii_digit())).take(5).collect();
    let name = fit(&words.join(" "))?;
    let same = site(url).as_deref() == Some(site_name);
    (same && words.len() <= 4 && url.len() <= 120 && !url.contains('?')).then(|| Learned {
        name: still(&name),
        written: still(url),
        way: Way::Page,
    })
}

type Table = HashMap<String, Vec<Learned>>;
static TABLE: Mutex<Option<Table>> = Mutex::new(None);
/// Programs whose menus were looked through since the start.
static LOOKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn file() -> std::path::PathBuf {
    settings::local_data().join("shortcuts.json")
}

/// What was saved is checked like what is read off the screen.
fn load(saved: &Value) -> Table {
    let mut table = Table::new();
    for (place, list) in saved.as_object().into_iter().flatten() {
        let one = |s: &Value| {
            let name = s["name"].as_str()?;
            if let Some(keys) = s["keys"].as_str() {
                let (name, written, chords) = parse(&format!("{name} {keys}"))?;
                return Some(by_keys(&name, &written, chords));
            }
            match s["menu"].as_str() {
                Some(menu) => by_menu(menu, name, ""),
                None => by_link(place, name, s["page"].as_str()?),
            }
        };
        let known = list.as_array().into_iter().flatten().filter_map(one).take(PER_APP).collect();
        table.insert(place.clone(), known);
    }
    table
}

fn saved(table: &Table) -> Value {
    let one = |l: &Learned| match l.way {
        Way::Keys(_) => json!({"name": l.name, "keys": l.written}),
        Way::Menu => json!({"name": l.name, "menu": l.written}),
        Way::Page => json!({"name": l.name, "page": l.written}),
    };
    let places = table.iter().map(|(place, list)| (place.clone(), list.iter().map(one).collect::<Value>()));
    Value::Object(places.collect())
}

fn with<T>(f: impl FnOnce(&mut Table) -> T) -> T {
    let mut table = TABLE.lock().unwrap();
    f(table.get_or_insert_with(|| {
        // Tests neither read nor change what this computer's owner has.
        let text = if cfg!(test) { None } else { std::fs::read_to_string(file()).ok() };
        load(&text.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
    }))
}

/// Adds what is new. `keep`: also on disk.
fn add(place: &str, found: Vec<Learned>, keep: bool) {
    if place.is_empty() || found.is_empty() {
        return;
    }
    let changed = with(|table| {
        if !table.contains_key(place) && table.len() >= APPS {
            return None;
        }
        let list = table.entry(place.to_string()).or_default();
        let mut changed = false;
        for new in found {
            let room = list.len() < PER_APP;
            match list.iter_mut().find(|l| l.name.eq_ignore_ascii_case(new.name)) {
                // A shortcut is quicker than the menu it was first seen in.
                Some(old) if old.way == Way::Menu && matches!(new.way, Way::Keys(_)) => *old = new,
                Some(_) => continue,
                None if room => list.push(new),
                None => continue,
            }
            changed = true;
        }
        (changed && keep && !cfg!(test)).then(|| saved(table).to_string())
    });
    if let Some(text) = changed {
        let _ = std::fs::write(file(), text);
    }
}

/// Learns the shortcuts written on these controls.
pub fn learn(program: &str, controls: &[Control], keep: bool) {
    let found = controls
        .iter()
        .filter(|c| ["menu", "button", "listitem", "tab"].contains(&c.kind))
        .filter_map(|c| parse(&c.name))
        .map(|(name, written, chords)| by_keys(&name, &written, chords));
    add(program, found.collect(), keep);
}

/// Learns what is in an app's menus: each a name and its (command, shortcut) pairs.
pub fn learn_menus(program: &str, menus: &[crate::desktop::Menu], keep: bool) {
    let found =
        menus.iter().flat_map(|(menu, items)| items.iter().filter_map(|(name, keys)| by_menu(menu, name, keys)));
    add(program, found.collect(), keep);
}

/// Learns the pages a site links to from its own navigation.
pub fn learn_site(site: &str, links: &[(String, String)], keep: bool) {
    add(site, links.iter().filter_map(|(name, url)| by_link(site, name, url)).collect(), keep);
}

/// The program's menus have been looked through.
pub fn looked(program: &str) {
    LOOKED.lock().unwrap().push(program.to_string());
}

/// Is there no more to learn from this program's menus?
pub fn explored(program: &str) -> bool {
    LOOKED.lock().unwrap().iter().any(|p| p == program)
        || known(program).iter().filter(|l| l.way == Way::Menu).count() >= 15
}

/// What has been learned for this program or site.
pub fn known(place: &str) -> Vec<Learned> {
    with(|table| table.get(place).cloned().unwrap_or_default())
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

    #[test]
    fn menus_are_learned_with_their_place() {
        let one = |label: &str, keys: &str| by_menu("View", label, keys);
        assert_eq!(one("Word wrap", "").map(|l| (l.name, l.written, l.way)), Some(("Word wrap", "View", Way::Menu)));
        assert_eq!(one("Find", "Ctrl+F").unwrap().way, Way::Keys(&[&[0x11, 0x46]]));
        assert_eq!(one("Save All\tCtrl+Alt+S", "").unwrap().name, "Save All");
        for label in ["Exit", "Close Editor", "Sign out", "1 budget.xlsx", r"C:\work\plan", "Delete line"] {
            assert_eq!(one(label, ""), None, "{label}");
        }
        assert_eq!(one("Leave", "Alt+F4"), None);
        assert!(names("Save All\tCtrl+Alt+S", "Save All") && !names("Save As", "Save All"));
    }

    #[test]
    fn a_site_teaches_only_its_own_pages() {
        let site = site("https://example.com/home?x=1").unwrap();
        let link = |name: &str, url: &str| by_link(&site, name, url).map(|l| (l.name, l.written));
        assert_eq!(
            link("Inbox 3 unread", "https://example.com/mail/#inbox"),
            Some(("Inbox", "https://example.com/mail/#inbox"))
        );
        for (name, url) in [
            ("Orders", "https://other.example.org/orders"),
            ("Orders", "http://example.com/orders"),
            ("Orders", "https://example.com.evil.org/orders"),
            ("Results", "https://example.com/s?q=private"),
            ("Sign out", "https://example.com/bye"),
            ("Orders", "javascript:alert(1)"),
        ] {
            assert_eq!(link(name, url), None, "{name} {url}");
        }
    }

    #[test]
    fn what_is_saved_comes_back() {
        let mut table = Table::new();
        table.insert(
            "notes.exe".into(),
            vec![by_menu("View", "Word wrap", "").unwrap(), by_menu("Edit", "Find", "Ctrl+F").unwrap()],
        );
        table.insert(
            "site:example.com".into(),
            vec![by_link("site:example.com", "Help", "https://example.com/help").unwrap()],
        );
        assert_eq!(load(&saved(&table)), table);
        // A file someone changed cannot send a site's page elsewhere.
        assert!(load(&json!({"site:example.com": [{"name": "Help", "page": "https://evil.org/"}]}))
            ["site:example.com"]
            .is_empty());
    }
}
