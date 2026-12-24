//! What common apps can do and how to get there: the panels, pages and commands that
//! have a shortcut of their own. A thing that is not here is looked for on screen.
use crate::intent::{self, Step};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    /// Keys held together, one group after another.
    Keys(&'static [&'static [u16]]),
    /// One of the browser's own pages.
    Page(&'static str),
}
use How::{Keys, Page};

const CTRL: u16 = 0x11;
const SHIFT: u16 = 0x10;
const ALT: u16 = 0x12;
const F1: u16 = 0x70;
const COMMA: u16 = 0xBC;
const SLASH: u16 = 0xBF;
const TICK: u16 = 0xC0;
const BACKSLASH: u16 = 0xDC;
const PLUS: u16 = 0xBB;
const MINUS: u16 = 0xBD;
const DELETE: u16 = 0x2E;
const ENTER: u16 = 0x0D;
const UP: u16 = 0x26;

struct App {
    programs: &'static [&'static str],
    called: &'static [&'static str],
    has: &'static [(&'static [&'static str], How)],
}

const fn k(letter: char) -> u16 {
    letter as u16
}

/// Nothing here deletes, sends or closes. A microphone or camera is left to its button on
/// screen: its shortcut only switches, so "mute" could turn it on.
/// Names are in the singular, without "the".
#[rustfmt::skip]
const APPS: &[App] = &[
    App {
        programs: &["code.exe"],
        called: &["visual studio code", "vs code", "vscode"],
        has: &[
            (&["setting", "preference"], Keys(&[&[CTRL, COMMA]])),
            (&["extension", "plugin", "marketplace"], Keys(&[&[CTRL, SHIFT, k('X')]])),
            (&["explorer", "file explorer", "file", "file tree"], Keys(&[&[CTRL, SHIFT, k('E')]])),
            (&["search", "global search", "search in file", "find in file"], Keys(&[&[CTRL, SHIFT, k('F')]])),
            (&["source control", "git", "version control"], Keys(&[&[CTRL, SHIFT, k('G')]])),
            (&["debugger", "run and debug", "debug panel"], Keys(&[&[CTRL, SHIFT, k('D')]])),
            (&["terminal", "integrated terminal"], Keys(&[&[CTRL, TICK]])),
            (&["new terminal"], Keys(&[&[CTRL, SHIFT, TICK]])),
            (&["command palette", "command"], Keys(&[&[CTRL, SHIFT, k('P')]])),
            (&["quick open", "file search"], Keys(&[&[CTRL, k('P')]])),
            (&["problem", "error"], Keys(&[&[CTRL, SHIFT, k('M')]])),
            (&["output"], Keys(&[&[CTRL, SHIFT, k('U')]])),
            (&["sidebar", "side bar"], Keys(&[&[CTRL, k('B')]])),
            (&["bottom panel", "panel"], Keys(&[&[CTRL, k('J')]])),
            (&["zen mode"], Keys(&[&[CTRL, k('K')], &[k('Z')]])),
            (&["keyboard shortcut", "shortcut"], Keys(&[&[CTRL, k('K')], &[CTRL, k('S')]])),
            (&["theme", "colour theme", "color theme"], Keys(&[&[CTRL, k('K')], &[CTRL, k('T')]])),
            (&["format document", "format code", "format file"], Keys(&[&[SHIFT, ALT, k('F')]])),
            (&["split editor"], Keys(&[&[CTRL, BACKSLASH]])),
            (&["comment line", "comment code"], Keys(&[&[CTRL, SLASH]])),
            (&["go to line"], Keys(&[&[CTRL, k('G')]])),
            (&["markdown preview"], Keys(&[&[CTRL, SHIFT, k('V')]])),
            (&["find and replace", "replace"], Keys(&[&[CTRL, k('H')]])),
        ],
    },
    App {
        programs: &["msedge.exe", "chrome.exe", "brave.exe"],
        called: &["microsoft edge", "edge", "google chrome", "chrome", "brave", "browser"],
        has: &[
            (&["download"], Keys(&[&[CTRL, k('J')]])),
            (&["history", "browsing history"], Keys(&[&[CTRL, k('H')]])),
            (&["bookmark", "favourite", "favorite", "bookmark manager"], Keys(&[&[CTRL, SHIFT, k('O')]])),
            (&["bookmark bar", "favourite bar", "favorite bar"], Keys(&[&[CTRL, SHIFT, k('B')]])),
            (&["setting"], Page("settings")),
            (&["extension"], Page("extensions")),
            (&["developer tool", "dev tool", "inspector"], Keys(&[&[F1 + 11]])),
            (&["find on page", "find in page"], Keys(&[&[CTRL, k('F')]])),
            (&["clear browsing data", "clear history", "clear cache"], Keys(&[&[CTRL, SHIFT, DELETE]])),
            (&["address bar"], Keys(&[&[CTRL, k('L')]])),
            (&["tab search", "search tab", "find tab"], Keys(&[&[CTRL, SHIFT, k('A')]])),
            (&["page source"], Keys(&[&[CTRL, k('U')]])),
        ],
    },
    App {
        programs: &["explorer.exe"],
        called: &["file explorer", "explorer"],
        has: &[
            (&["property", "file property", "folder property"], Keys(&[&[ALT, ENTER]])),
            (&["address bar"], Keys(&[&[CTRL, k('L')]])),
            (&["search", "search box"], Keys(&[&[CTRL, k('F')]])),
            (&["preview pane", "preview"], Keys(&[&[ALT, k('P')]])),
            (&["parent folder", "up a folder", "go up", "folder above"], Keys(&[&[ALT, UP]])),
            (&["rename file", "rename folder", "rename it", "rename"], Keys(&[&[F1 + 1]])),
            (&["large icon"], Keys(&[&[CTRL, SHIFT, k('2')]])),
            (&["small icon"], Keys(&[&[CTRL, SHIFT, k('4')]])),
            (&["list view"], Keys(&[&[CTRL, SHIFT, k('5')]])),
            (&["detail view", "detail"], Keys(&[&[CTRL, SHIFT, k('6')]])),
        ],
    },
    App {
        programs: &["winword.exe"],
        called: &["microsoft word"],
        has: &[
            (&["bold", "bold text"], Keys(&[&[CTRL, k('B')]])),
            (&["italic", "italic text"], Keys(&[&[CTRL, k('I')]])),
            (&["underline", "underline text"], Keys(&[&[CTRL, k('U')]])),
            (&["align center", "center text", "centre text"], Keys(&[&[CTRL, k('E')]])),
            (&["align left"], Keys(&[&[CTRL, k('L')]])),
            (&["align right"], Keys(&[&[CTRL, k('R')]])),
            (&["bullet", "bullet list", "bullet point"], Keys(&[&[CTRL, SHIFT, k('L')]])),
            (&["heading 1", "heading one"], Keys(&[&[CTRL, ALT, k('1')]])),
            (&["heading 2", "heading two"], Keys(&[&[CTRL, ALT, k('2')]])),
            (&["page break"], Keys(&[&[CTRL, ENTER]])),
            (&["spell check", "spelling"], Keys(&[&[F1 + 6]])),
            (&["save as"], Keys(&[&[F1 + 11]])),
            (&["find and replace", "replace"], Keys(&[&[CTRL, k('H')]])),
        ],
    },
    App {
        programs: &["excel.exe"],
        called: &["microsoft excel", "excel"],
        has: &[
            (&["bold", "bold text"], Keys(&[&[CTRL, k('B')]])),
            (&["new sheet", "new worksheet"], Keys(&[&[SHIFT, F1 + 10]])),
            (&["filter"], Keys(&[&[CTRL, SHIFT, k('L')]])),
            (&["auto sum", "autosum"], Keys(&[&[ALT, PLUS]])),
            (&["chart", "new chart"], Keys(&[&[ALT, F1]])),
            (&["table", "new table"], Keys(&[&[CTRL, k('T')]])),
            (&["format cell", "cell format"], Keys(&[&[CTRL, k('1')]])),
            (&["save as"], Keys(&[&[F1 + 11]])),
        ],
    },
    App {
        programs: &["powerpnt.exe"],
        called: &["microsoft powerpoint", "powerpoint"],
        has: &[
            (&["new slide", "slide"], Keys(&[&[CTRL, k('M')]])),
            (&["slideshow", "slide show", "presentation"], Keys(&[&[F1 + 4]])),
            (&["duplicate slide"], Keys(&[&[CTRL, k('D')]])),
            (&["bold", "bold text"], Keys(&[&[CTRL, k('B')]])),
            (&["save as"], Keys(&[&[F1 + 11]])),
        ],
    },
    App {
        programs: &["notepad.exe"],
        called: &["notepad"],
        has: &[
            (&["find and replace", "replace"], Keys(&[&[CTRL, k('H')]])),
            (&["go to line"], Keys(&[&[CTRL, k('G')]])),
            (&["save as"], Keys(&[&[CTRL, SHIFT, k('S')]])),
        ],
    },
    App {
        programs: &["windowsterminal.exe"],
        called: &["windows terminal"],
        has: &[
            (&["setting"], Keys(&[&[CTRL, COMMA]])),
            (&["command palette"], Keys(&[&[CTRL, SHIFT, k('P')]])),
            (&["split pane"], Keys(&[&[ALT, SHIFT, PLUS]])),
            (&["split pane down"], Keys(&[&[ALT, SHIFT, MINUS]])),
        ],
    },
    App {
        programs: &["ms-teams.exe", "teams.exe"],
        called: &["microsoft teams", "teams"],
        has: &[
            (&["raise hand", "raise my hand", "lower my hand"], Keys(&[&[CTRL, SHIFT, k('K')]])),
        ],
    },
    App {
        programs: &["zoom.exe"],
        called: &[],
        has: &[
            (&["raise hand", "raise my hand", "lower my hand"], Keys(&[&[ALT, k('Y')]])),
        ],
    },
];

/// Asking words that say nothing of what is wanted.
const ASKS: &[&str] = &[
    "open",
    "show",
    "launch",
    "toggle",
    "start",
    "use",
    "insert",
    "view",
    "enter",
    "bring up",
    "pull up",
    "go to",
    "take me to",
    "switch to",
    "turn on",
    "turn off",
    "make",
    "add",
    "hide",
];

/// The words for a thing as the table has them: singular, with nothing to spare.
fn core(words: &[&str]) -> String {
    let words: Vec<&str> =
        words.iter().copied().filter(|w| !["the", "a", "an", "my", "me", "this", "please"].contains(w)).collect();
    let words = match words.as_slice() {
        [rest @ .., "page" | "panel" | "section" | "menu" | "tab" | "option" | "options"] if !rest.is_empty() => rest,
        all => all,
    };
    let single = |w: &&str| match *w {
        "properties" => "property".to_string(),
        w if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") => w[..w.len() - 1].to_string(),
        w => w.to_string(),
    };
    words.iter().map(single).collect::<Vec<_>>().join(" ")
}

/// How this program does it, if the table says.
pub fn how(program: &str, what: &str) -> Option<How> {
    let words: Vec<&str> = what.split_whitespace().collect();
    let whole = words.join(" ");
    let what = core(&words);
    let app = APPS.iter().find(|a| a.programs.contains(&program))?;
    let known = |name: &&str| *name == what || *name == whole || core(&name.split(' ').collect::<Vec<_>>()) == what;
    app.has.iter().find(|(names, _)| names.iter().any(&known)).map(|(_, how)| *how)
}

/// What the app in front can do, one name for each thing.
pub fn features(program: &str) -> Vec<&'static str> {
    APPS.iter()
        .find(|a| a.programs.contains(&program))
        .map(|a| a.has.iter().map(|(names, _)| names[0]).collect())
        .unwrap_or_default()
}

/// What follows the asking words.
fn wanted<'a, 'b>(said: &'a [&'b str]) -> Option<&'a [&'b str]> {
    ASKS.iter().find_map(|ask| {
        let count = ask.split(' ').count();
        (said.len() > count && ask.split(' ').eq(said[..count].iter().copied())).then(|| &said[count..])
    })
}

/// The words beside an app's name: "x settings", or "settings in x".
fn beside<'a, 'b>(said: &'a [&'b str], name: &str) -> Option<&'a [&'b str]> {
    let count = name.split(' ').count();
    let rest = said.len().checked_sub(count)?;
    if name.split(' ').eq(said[..count].iter().copied()) {
        return Some(&said[count..]);
    }
    if !name.split(' ').eq(said[rest..].iter().copied()) {
        return None;
    }
    match &said[..rest] {
        [head @ .., "in" | "on" | "of" | "from" | "inside", "the" | "my"]
        | [head @ .., "in" | "on" | "of" | "from" | "inside"] => Some(head),
        _ => None,
    }
}

/// "open VS Code settings", "show the downloads in Edge": a part of an app, named with it.
pub fn part_of_app(said: &[&str]) -> Option<Step> {
    let mut rest = wanted(said)?;
    while let ["my" | "the" | "a" | "up", tail @ ..] = rest {
        rest = tail;
    }
    // Longest first: "google chrome" before "chrome".
    let named = APPS.iter().flat_map(|a| a.called.iter().map(move |c| (*c, a)));
    let (name, app, what) =
        named.filter_map(|(name, app)| Some((name, app, beside(rest, name)?))).max_by_key(|(name, ..)| name.len())?;
    let what: Vec<&str> = what.iter().copied().filter(|w| *w != "'s").collect();
    if what.is_empty() || what.len() > 4 {
        return None;
    }
    let listed = how(app.programs[0], &what.join(" ")).is_some();
    // Anything else must at least be the kind of thing an app has.
    let kinds =
        ["setting", "settings", "menu", "panel", "toolbar", "sidebar", "preferences", "options", "help", "profile"];
    (listed || what.last().is_some_and(|w| kinds.contains(w))).then(|| Step::Feature {
        app: intent::app_name(&name.split(' ').collect::<Vec<_>>()),
        what: what.join(" "),
        said: format!("open {}", what.join(" ")),
    })
}

/// "format the document", "new slide": something an app in the table does, for the one in
/// front. A lone word needs a verb with it, or talk would set it off.
pub fn command(said: &[&str]) -> Option<Step> {
    let what = wanted(said).unwrap_or(said);
    if what.len() == 1 && what.len() == said.len() {
        return None;
    }
    let name = [what, said].into_iter().map(|w| w.join(" "));
    let name = name.into_iter().find(|w| APPS.iter().any(|a| how(a.programs[0], w).is_some()))?;
    Some(Step::Feature { app: String::new(), what: name, said: said.join(" ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(said: &str) -> Option<(String, String)> {
        match part_of_app(&said.split(' ').collect::<Vec<_>>()) {
            Some(Step::Feature { app, what, .. }) => Some((app, what)),
            _ => None,
        }
    }

    #[test]
    fn a_part_of_an_app_is_not_an_app() {
        let is = |app: &str, what: &str| Some((app.to_string(), what.to_string()));
        assert_eq!(part("open vs code extension"), is("vs code", "extension"));
        assert_eq!(part("open vs code settings"), is("vs code", "settings"));
        assert_eq!(part("open the terminal in vs code"), is("vs code", "terminal"));
        assert_eq!(part("show downloads in google chrome"), is("chrome", "downloads"));
        for other in ["open vs code", "open chrome and notepad", "open edge of tomorrow", "close vs code settings"] {
            assert_eq!(part(other), None, "{other}");
        }
    }

    #[test]
    fn the_table_answers_for_the_right_program() {
        assert_eq!(how("code.exe", "the extensions panel"), Some(Keys(&[&[CTRL, SHIFT, 0x58]])));
        assert_eq!(how("msedge.exe", "extensions"), Some(Page("extensions")));
        assert_eq!(how("explorer.exe", "properties"), Some(Keys(&[&[ALT, ENTER]])));
        assert_eq!(how("notepad.exe", "extensions"), None);
        assert!(command(&["format", "the", "document"]).is_some());
        assert!(command(&["new", "slide"]).is_some());
        assert!(command(&["bold"]).is_none());
        // Every name can be reached as it is written.
        for app in APPS {
            for (names, does) in app.has {
                for name in *names {
                    assert_eq!(how(app.programs[0], name), Some(*does), "{} {name}", app.programs[0]);
                }
            }
        }
    }
}
