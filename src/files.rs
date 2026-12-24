//! Making files and folders, and finding ones there are by the name that was said.
//! Nothing here overwrites, moves or deletes a file.
use std::path::{Path, PathBuf};

use crate::app_win::{self, Known};
use crate::intent::Step;

/// Spoken kinds of file, and what their names end in.
const KINDS: &[(&str, &str)] = &[
    ("text", "txt"),
    ("notepad", "txt"),
    ("python", "py"),
    ("html", "html"),
    ("css", "css"),
    ("javascript", "js"),
    ("markdown", "md"),
    ("csv", "csv"),
    ("json", "json"),
];

/// Files that are words, so Notepad can edit them whatever their usual program does:
/// opening a script would run it.
const WORDS: &[&str] = &[
    "txt", "md", "csv", "json", "html", "htm", "css", "js", "ts", "py", "rs", "log", "ini", "toml", "yaml", "yml",
    "xml", "bat", "cmd", "ps1", "vbs", "sh",
];

/// "create a new folder called trips", "make a text file named notes on the desktop",
/// "edit the notes file". `said` is lower case; `raw` is the same words as they were heard.
pub fn parse(said: &[&str], raw: &[&str]) -> Option<Step> {
    if let ["edit", rest @ ..] = said {
        let raw = &raw[1..];
        let skip = rest.iter().take_while(|w| ["the", "my", "a", "existing"].contains(w)).count();
        let (rest, raw) = (&rest[skip..], &raw[skip..]);
        return match rest {
            ["this" | "that" | "it"] | ["this" | "that" | "selected", "file" | "document"] => Some(Step::OpenSelected),
            ["file" | "document", "called" | "named", _, ..] => Some(Step::EditFile(raw[2..].join(" "))),
            ["file" | "document", _, ..] => Some(Step::EditFile(raw[1..].join(" "))),
            [name @ .., "file" | "document"] if !name.is_empty() => Some(Step::EditFile(raw[..name.len()].join(" "))),
            _ => None,
        };
    }
    let start = match said {
        ["create" | "make" | "add", ..] => 1,
        ["new", ..] => 0,
        _ => return None,
    };
    let small = ["a", "an", "me", "new", "another", "empty", "blank", "simple"];
    let skip = start + said[start..].iter().take_while(|w| small.contains(w)).count();
    let (rest, raw) = (&said[skip..], &raw[skip..]);
    let kind = |word: &str| KINDS.iter().find(|(name, _)| *name == word).map(|(_, end)| *end);
    let (ending, used) = match rest {
        ["folder" | "directory", ..] => ("", 1),
        ["file", ..] => ("txt", 1),
        [word, "file" | "document", ..] => (kind(word)?, 2),
        _ => return None,
    };
    let (mut rest, mut raw) = (&rest[used..], &raw[used..]);
    let mut place = None;
    // The place may come before the name or after it.
    for n in (2..=4).rev().filter(|&n| n <= rest.len()) {
        if let Some(known) = place_of(&rest[..n]) {
            (place, rest, raw) = (Some(known), &rest[n..], &raw[n..]);
            break;
        }
        let end = rest.len() - n;
        if let Some(known) = place_of(&rest[end..]) {
            (place, rest, raw) = (Some(known), &rest[..end], &raw[..end]);
            break;
        }
    }
    let name = match rest {
        [] | ["here"] => None,
        ["called" | "named", _, ..] => Some(raw[1..].join(" ")),
        ["with", "the", "name", _, ..] => Some(raw[3..].join(" ")),
        _ => return None,
    };
    Some(Step::Create { name, ending, place })
}

/// "on the desktop", "in my documents folder"
fn place_of(said: &[&str]) -> Option<Known> {
    let ["in" | "on" | "inside" | "to", rest @ ..] = said else { return None };
    let rest = if let ["the" | "my", rest @ ..] = rest { rest } else { rest };
    let ([place] | [place, "folder"]) = rest else { return None };
    Known::called(place)
}

/// The name as a file may have it. `None`: nothing usable was said.
fn clean(name: &str) -> Option<String> {
    let name = name.replace(" dot ", ".");
    let name: String = name.chars().filter(|c| !c.is_control() && !"\\/:*?\"<>|".contains(*c)).collect();
    let name = name.trim().trim_matches(['.', ',', ' ', '\'']).to_string();
    let stem = name.split('.').next().unwrap_or("").to_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"));
    (!name.is_empty() && !reserved && name.chars().count() <= 120).then_some(name)
}

fn ending_of(name: &str) -> Option<&str> {
    let end = name.rsplit_once('.')?.1;
    (1..=5).contains(&end.len()).then_some(end).filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Makes the file (or, with no ending, the folder) under a name nothing there has yet.
pub fn create(dir: &Path, name: Option<&str>, ending: &str) -> Result<PathBuf, &'static str> {
    let folder = ending.is_empty();
    let name = match name {
        Some(name) => clean(name).ok_or("Windows does not allow that name")?,
        None => if folder { "New folder" } else { "New file" }.to_string(),
    };
    let (stem, end) = match ending_of(&name) {
        Some(end) if !folder => (name[..name.len() - end.len() - 1].to_string(), format!(".{end}")),
        _ if folder => (name, String::new()),
        _ => (name, format!(".{ending}")),
    };
    for n in 1..100 {
        let name = if n == 1 { format!("{stem}{end}") } else { format!("{stem} ({n}){end}") };
        let path = dir.join(name);
        // Both refuse, rather than replace, when the name is taken.
        let made = if folder {
            std::fs::create_dir(&path)
        } else {
            std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map(drop)
        };
        match made {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err("Windows would not let me make that here"),
        }
    }
    Err("there are too many with that name")
}

/// Lower-case words alone, for comparing names.
fn plain(text: &str) -> String {
    let text = text.to_lowercase().replace(" dot ", ".");
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// A file or folder named as said, in the folder in front or else where people keep theirs.
/// Looks one level deep.
pub fn find(wanted: &str, folder: bool, front: Option<&Path>) -> Option<PathBuf> {
    let wanted = plain(wanted);
    let wanted = wanted.strip_prefix("the ").unwrap_or(&wanted);
    let wanted = [" folder", " file", " document"].iter().find_map(|w| wanted.strip_suffix(w)).unwrap_or(wanted);
    if wanted.is_empty() {
        return None;
    }
    let called = |p: &PathBuf| {
        let part = |n: Option<&std::ffi::OsStr>| n.is_some_and(|n| plain(&n.to_string_lossy()) == wanted);
        p.is_dir() == folder && (part(p.file_name()) || !folder && part(p.file_stem()))
    };
    let usual = Known::ALL.iter().filter_map(|k| app_win::known_folder(*k));
    front
        .map(PathBuf::from)
        .into_iter()
        .chain(usual)
        .find_map(|place| std::fs::read_dir(place).ok()?.flatten().map(|e| e.path()).find(called))
}

/// Opens a file to be changed.
pub fn edit(path: &Path) -> bool {
    let end = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if WORDS.contains(&end.as_str()) {
        let notepad = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into()));
        return std::process::Command::new(notepad.join("System32\\notepad.exe")).arg(path).spawn().is_ok();
    }
    app_win::open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str) -> Option<Step> {
        let raw: Vec<&str> = text.split(' ').collect();
        let lower = text.to_lowercase();
        parse(&lower.split(' ').collect::<Vec<_>>(), &raw)
    }

    fn make(name: Option<&str>, ending: &'static str, place: Option<Known>) -> Option<Step> {
        Some(Step::Create { name: name.map(String::from), ending, place })
    }

    #[test]
    fn hears_what_to_make() {
        assert_eq!(said("create a new file"), make(None, "txt", None));
        assert_eq!(said("make a new folder called Summer Trips"), make(Some("Summer Trips"), "", None));
        assert_eq!(said("create a python file named hello"), make(Some("hello"), "py", None));
        let desktop = Some(Known::Desktop);
        assert_eq!(said("create a folder on the desktop called Trips"), make(Some("Trips"), "", desktop));
        assert_eq!(said("create a text file called Notes on my desktop"), make(Some("Notes"), "txt", desktop));
        assert_eq!(said("make a folder in the documents folder"), make(None, "", Some(Known::Documents)));
        assert_eq!(said("new folder"), make(None, "", None));
        for other in ["make a new friend", "create a playlist", "make the file bigger", "make it louder", "new tab"] {
            assert_eq!(said(other), None, "{other}");
        }
    }

    #[test]
    fn hears_what_to_edit() {
        assert_eq!(said("edit the Notes file"), Some(Step::EditFile("Notes".into())));
        assert_eq!(said("edit the file called Notes"), Some(Step::EditFile("Notes".into())));
        assert_eq!(said("edit this file"), Some(Step::OpenSelected));
        assert_eq!(said("edit the message"), None);
    }

    #[test]
    fn never_overwrites() {
        let dir = std::env::temp_dir().join(format!("theatr-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = create(&dir, Some("Notes"), "txt").unwrap();
        std::fs::write(&first, "kept").unwrap();
        let second = create(&dir, Some("Notes"), "txt").unwrap();
        let names = [&first, &second].map(|p| p.file_name().unwrap().to_string_lossy().into_owned());
        let held = std::fs::read_to_string(&first).unwrap();
        let script = create(&dir, Some("hello dot py"), "txt").unwrap();
        let outside = create(&dir, Some("..\\..\\escape"), "txt").unwrap();
        let folder = create(&dir, Some("Trips"), "").unwrap();
        let found = (find("notes file", false, Some(&dir)), find("the trips folder", true, Some(&dir)));
        let kinds = (folder.is_dir(), outside.parent() == Some(dir.as_path()));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(names, ["Notes.txt", "Notes (2).txt"]);
        assert_eq!(held, "kept");
        assert!(script.ends_with("hello.py"));
        assert_eq!(kinds, (true, true));
        assert_eq!(found, (Some(first), Some(folder)));
        assert_eq!(create(&dir, Some("con"), "txt"), Err("Windows does not allow that name"));
    }
}
