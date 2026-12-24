//! Words and controls in, one command out.

use serde_json::Value;

use crate::platform::Control;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Click,
    Type(String),
    Press(String),
    Scroll { up: bool },
}

impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Action::Click => "click",
            Action::Type(_) => "type",
            Action::Press(_) => "press",
            Action::Scroll { .. } => "scroll",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Command {
    pub action: Action,
    pub target: Option<Control>,
}

/// Deleting, sending and paying wait for the user.
pub fn risky(name: &str) -> bool {
    name.split(|c: char| !c.is_alphanumeric()).any(|word| {
        ["delete", "remove", "send", "discard", "buy", "pay", "submit", "format", "uninstall"]
            .iter()
            .any(|r| word.eq_ignore_ascii_case(r))
    })
}

const FILLER: [&str; 18] = [
    "my", "uh", "um", "please", "no", "yeah", "the", "a", "this", "that", "can", "you", "now", "whole", "i", "asked",
    "to", "okay",
];

fn plain(words: &str) -> Vec<String> {
    words
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !FILLER.contains(w))
        .map(str::to_string)
        .collect()
}

/// What a plain click asks for, without the words that ask: "click the save
/// button" gives "save button". `None` when the request is more than a click,
/// such as typing, which the command model has to work out.
pub fn target_phrase(words: &str) -> Option<String> {
    let said = plain(words);
    let first = said.first()?.as_str();
    let mut rest: Vec<&str> = said.iter().map(String::as_str).collect();
    if ["click", "press", "tap", "select", "choose", "open", "hit"].contains(&first) {
        rest.remove(0);
        if rest.first() == Some(&"on") {
            rest.remove(0);
        }
    } else if !["cancel", "delete", "remove", "save", "play", "edit", "add", "close", "go"].contains(&first) {
        return None;
    }
    rest.retain(|w| *w != "it");
    (!rest.is_empty()).then(|| rest.join(" "))
}

/// Does a label on screen read exactly as the thing asked for?
pub fn same_label(label: &str, wanted: &str) -> bool {
    plain(label).join(" ") == wanted
}

/// A long page has more controls than the model can read, so keep those that
/// share a word with the request, then fill up in screen order.
pub fn select(controls: &[Control], words: &str, limit: usize) -> Vec<Control> {
    if controls.len() <= limit {
        return controls.to_vec();
    }
    let said = plain(words);
    let related = |c: &Control| plain(&c.name).iter().any(|w| w.len() > 2 && said.contains(w));
    let mut keep: Vec<bool> = controls.iter().map(related).collect();
    let mut count = keep.iter().filter(|&&k| k).count().min(limit);
    for k in &mut keep {
        if count >= limit {
            break;
        }
        if !*k {
            *k = true;
            count += 1;
        }
    }
    controls.iter().zip(keep).filter(|(_, k)| *k).map(|(c, _)| c.clone()).take(limit).collect()
}

/// Words that ask for a press; a request that starts with one names its target.
const ASKS: &str =
    "click press tap hit select choose open go cancel delete remove save play edit add close share load \
copy rename forward reply archive download upload export insert send mute unmute follow unfollow like block report \
forget sort start stop skip turn switch sign log buy pay clear reset print install uninstall enable disable pause \
resume create show view mark check";
/// Asking words that a label need not carry.
const POINTING: &str = "click press tap hit select choose open go show view play watch check";
/// Never what tells one control from another.
const LOOSE: &str = "a an the this that these those it its them me my your our their please now of to for on by as \
with from here there and can you uh um just i one ones called named";
/// How things are described; needed only if some label on screen uses the word.
const DESCRIBING: &str = "button link tab icon box field option menu item page window panel folder file document \
spreadsheet thing small big large little main top bottom left right corner upper lower in";
const COLOURS: &str = "green red blue yellow white black orange grey gray purple pink";

/// Is this a word a request for a press starts with?
pub fn asks(word: &str) -> bool {
    listed(ASKS, word)
}

fn listed(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// Words with numbers as digits.
fn tokens(text: &str) -> Vec<String> {
    const NUMBERS: [&str; 12] =
        ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
    const ORDINALS: [&str; 10] =
        ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"];
    every_word(text)
        .into_iter()
        .map(|w| {
            // "one" alone is more often "the red one" than a number.
            let n = NUMBERS.iter().skip(1).position(|x| *x == w).map(|n| n + 2);
            let n = n.or_else(|| ORDINALS.iter().position(|x| *x == w).map(|n| n + 1));
            n.map_or(w, |n| n.to_string())
        })
        .collect()
}

/// The same word, give or take a plural.
fn alike(a: &str, b: &str) -> bool {
    let one = |w: &str| if w.len() > 3 { w.strip_suffix('s').unwrap_or(w).to_string() } else { w.to_string() };
    one(a) == one(b)
}

/// How many of a label's words go unsaid, if it has every word that tells.
fn unsaid(said: &[String], label: &str, on_screen: &dyn Fn(&str) -> bool) -> Option<usize> {
    let mut left = tokens(label);
    // "wish list" is "Wishlist".
    let joined: Vec<String> = left.clone();
    let mut skip = false;
    for (i, word) in said.iter().enumerate() {
        if std::mem::take(&mut skip) {
            continue;
        }
        if let Some(at) = left.iter().position(|l| alike(l, word)) {
            left.remove(at);
        } else if joined.iter().any(|l| alike(l, word)) {
        } else if let Some(next) = said.get(i + 1).filter(|n| joined.contains(&format!("{word}{n}"))) {
            left.retain(|l| *l != format!("{word}{next}"));
            skip = true;
        } else if listed(POINTING, word) || listed(LOOSE, word) {
        } else if (listed(DESCRIBING, word) || listed(COLOURS, word)) && !on_screen(word) {
            // "The red one" is not the control that says it is blue.
            if listed(COLOURS, word) && joined.iter().any(|l| listed(COLOURS, l)) {
                return None;
            }
        } else {
            return None;
        }
    }
    Some(left.len())
}

/// Whether a label the model or a likeness chose carries what tells the target apart:
/// the action word, the number, and whatever else was said that sets it off from
/// its neighbours. Sharing one word is not enough. `others` are the labels on
/// screen. Sentences that do not start by asking for a press are left to the model.
pub fn fits_request(words: &str, label: &str, others: &[&str]) -> bool {
    let mut said = tokens(words);
    let start = said.iter().position(|w| !FILLER.contains(&w.as_str()));
    // Someone who takes it back names two things: only the model can tell which.
    if start.is_none_or(|at| !listed(ASKS, &said[at])) || crate::intent::corrects(words) {
        return true;
    }
    said.drain(..start.unwrap_or(0));
    // "Turn on", "go to" and "switch to" only ask.
    if said.len() > 2
        && ["turn", "switch", "go"].contains(&said[0].as_str())
        && ["on", "off", "to"].contains(&said[1].as_str())
    {
        said.drain(..2);
    }
    // A thing already named by its label needs no more checking.
    let screen: Vec<Vec<String>> = others.iter().map(|o| tokens(o)).collect();
    let on_screen = |word: &str| screen.iter().any(|l| l.iter().any(|w| alike(w, word)));
    let Some(extra) = unsaid(&said, label, &on_screen) else { return false };
    let mine = tokens(label);
    // "Click reply" is not "Reply all" while there is a plain "Reply".
    !others.iter().any(|other| {
        let theirs = tokens(other);
        theirs.len() < mine.len()
            && theirs.iter().all(|w| mine.contains(w))
            && unsaid(&said, other, &on_screen).is_some_and(|fewer| fewer < extra)
    })
}

/// Does what was found in a picture have anything to do with what was said?
pub fn mentions(words: &str, label: &str) -> bool {
    let said = plain(words);
    plain(label).iter().any(|w| w.len() > 1 && said.contains(w))
}

/// A page or app's own search box, not a browser's address bar.
pub fn search_box(c: &Control) -> bool {
    let name = c.name.to_lowercase();
    // A whole page or document counts as a text box too, and its title may say "search".
    ["textbox", "combobox"].contains(&c.kind)
        && c.rect[3] - c.rect[1] < 120
        && !name.contains("address")
        && (["search", "find"].iter().any(|w| name.split(|c: char| !c.is_alphanumeric()).any(|n| n == *w))
            || name.starts_with("what do you want to play"))
}

/// "Type hello in the search box", "set the subject to weekly update", "search for lamps":
/// what to write and the box it goes in. One box needs no name; of several, the one that is
/// named, or for a search the search box.
pub fn writing(words: &str, controls: &[Control]) -> Option<Command> {
    let said = words.trim().trim_end_matches(['.', '!', '?']);
    let lower = said.to_ascii_lowercase();
    let verb = |list: &[&str]| list.iter().find(|v| lower.starts_with(**v)).map(|v| v.len());
    // The text, and the words for where it goes.
    let (text, place) = if let Some(at) = verb(&["type ", "write ", "enter ", "put "]) {
        let (cut, mark) = [" into ", " in "].iter().filter_map(|m| lower.rfind(m).map(|i| (i, m.len()))).max()?;
        (said.get(at..cut)?, said.get(cut + mark..)?)
    } else if let Some(at) = verb(&["set the ", "change the "]) {
        let cut = lower.find(" to ")?;
        (said.get(cut + 4..)?, said.get(at..cut)?)
    } else {
        (said.get(verb(&["search for "])?..)?, "search")
    };
    let boxes = || controls.iter().filter(|c| ["textbox", "combobox"].contains(&c.kind));
    let place = tokens(place);
    let shared = |c: &Control| {
        let label = tokens(&c.name);
        place.iter().filter(|w| !["the", "a", "my"].contains(&w.as_str()) && label.iter().any(|l| alike(l, w))).count()
    };
    let most = boxes().map(shared).max().filter(|n| *n > 0)?;
    let mut found = boxes().filter(|c| shared(c) == most);
    let one = found.next()?;
    let text = text.trim();
    (found.next().is_none() && !text.is_empty() && text.split(' ').count() <= 12)
        .then(|| Command { action: Action::Type(text.to_string()), target: Some(one.clone()) })
}

/// Commands that need no model: exact control names, keys and scrolling.
pub fn obvious(words: &str, controls: &[Control]) -> Option<Command> {
    let said = words.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    // "Hit escape", "press the tab key".
    let said = said.strip_prefix("hit ").map_or(said.clone(), |key| format!("press {key}"));
    let said = said.replace("press the ", "press ").trim_end_matches(" key").to_string();
    let bare = |action| Some(Command { action, target: None });
    match said.as_str() {
        "scroll up" => return bare(Action::Scroll { up: true }),
        "scroll down" => return bare(Action::Scroll { up: false }),
        "press enter" => return bare(Action::Press("enter".into())),
        "press escape" => return bare(Action::Press("escape".into())),
        "press tab" => return bare(Action::Press("tab".into())),
        _ => {}
    }
    let wanted = target_phrase(words).unwrap_or_default();
    let phrase = plain(words).join(" ");
    let other = SYNONYMS.iter().find(|(says, _)| says.contains(&phrase.as_str())).map_or(&[][..], |(_, labels)| labels);
    // "the save button" is labelled "Save".
    let bare_name = wanted.trim_end_matches(" button").trim_end_matches(" link");
    let fits = |c: &&Control| {
        let label = c.name.to_lowercase();
        (!wanted.is_empty() && (same_label(&c.name, &wanted) || same_label(&c.name, bare_name)))
            || other.contains(&label.as_str())
    };
    let mut matches = controls.iter().filter(fits);
    let only = matches.next()?;
    if matches.next().is_some() || only.kind == "textbox" {
        return None;
    }
    Some(Command { action: Action::Click, target: Some(only.clone()) })
}

/// Everyday ways of asking for a button that is labelled otherwise.
const SYNONYMS: [(&[&str], &[&str]); 5] = [
    (
        &[
            "write new email",
            "new email",
            "write email",
            "compose email",
            "new message",
            "write new message",
            "new mail",
        ],
        &["compose", "new mail", "new email", "new message"],
    ),
    (
        &[
            "answer one",
            "answer",
            "answer email",
            "answer message",
            "respond",
            "reply to email",
            "reply to one",
            "reply",
        ],
        &["reply"],
    ),
    (&["get rid of message", "get rid of email", "trash it", "delete email", "delete message"], &["delete"]),
    (&["log me out", "log out", "sign me out", "sign out"], &["log out", "sign out"]),
    (&["log me in", "log in", "sign me in", "sign in"], &["log in", "sign in"]),
];

pub fn listing(controls: &[Control]) -> String {
    let lines: Vec<String> =
        controls.iter().enumerate().map(|(i, c)| format!("{}. {} {}", i + 1, c.kind, c.name)).collect();
    lines.join("\n")
}

/// The model's reply, checked against the controls it was shown.
pub fn parse(reply: &Value, controls: &[Control]) -> Option<Command> {
    let target = || {
        let n = reply["id"].as_u64()?;
        controls.get(usize::try_from(n).ok()?.checked_sub(1)?).cloned()
    };
    let text = |key: &str| reply[key].as_str().map(str::to_string);
    Some(match reply["action"].as_str()? {
        "click" => Command { action: Action::Click, target: Some(target()?) },
        "type" => Command { action: Action::Type(text("text")?), target: Some(target()?) },
        "press" => Command { action: Action::Press(text("key")?), target: None },
        "scroll" => Command { action: Action::Scroll { up: text("direction")? == "up" }, target: None },
        _ => return None,
    })
}

/// Words that speak of moving about a page.
const SCROLLING: [&str; 16] = [
    "scroll",
    "scrolling",
    "up",
    "down",
    "upward",
    "upwards",
    "downward",
    "downwards",
    "further",
    "page",
    "top",
    "bottom",
    "lower",
    "higher",
    "below",
    "above",
];

/// Labels that do harm or leave the page, and the words that may ask for them.
const GUARDED: [(&str, &[&str]); 13] = [
    ("close", &["close", "exit", "quit", "dismiss", "shut", "kill", "rid", "cancel", "hide"]),
    ("back", &["back", "backward", "backwards", "previous", "return"]),
    ("forward", &["forward", "next", "ahead"]),
    ("refresh", &["refresh", "reload", "update", "again"]),
    ("reload", &["refresh", "reload", "update", "again"]),
    ("delete", &["delete", "remove", "rid", "erase", "clear", "trash", "discard", "bin"]),
    ("remove", &["delete", "remove", "rid", "erase", "clear"]),
    ("minimize", &["minimize", "minimise", "hide", "shrink"]),
    ("mute", &["mute", "silence", "silent", "quiet", "sound"]),
    ("unmute", &["unmute", "sound", "hear"]),
    ("block", &["block"]),
    ("sign out", &["out", "signout", "logout"]),
    ("log out", &["out", "signout", "logout"]),
];

/// Every word, lower case, filler and all.
fn every_word(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// Could what was said have meant this? The small model often picks nonsense.
pub fn sensible(command: &Command, words: &str) -> bool {
    let said = every_word(words);
    let any = |list: &[&str]| said.iter().any(|w| list.contains(&w.as_str()));
    let target = command.target.as_ref();
    match &command.action {
        // Only into a text field, and only something that was said.
        Action::Type(text) => {
            target.is_some_and(|c| c.kind == "textbox" || c.kind == "combobox")
                && every_word(text).iter().any(|w| said.contains(w))
                // Typing the request itself means it was not understood.
                && every_word(text) != said
        }
        // And never the other way from the one said.
        Action::Scroll { up } => {
            any(&SCROLLING) && !any(&["volume", "brightness"]) && !any(&[if *up { "down" } else { "up" }])
        }
        // "press play" is a button, not a keyboard key: a key has to be named.
        Action::Press(key) => match key.to_lowercase().as_str() {
            "enter" => any(&["enter", "return"]),
            "escape" => any(&["escape", "esc"]),
            key => any(&[key]),
        },
        Action::Click => target.is_none_or(|c| label_fits(&c.name, words)),
    }
}

fn label_fits(label: &str, words: &str) -> bool {
    // A file path, as a terminal tab is titled: only if its file was named.
    if label.contains(":\\") {
        return mentions(words, label.rsplit('\\').next().unwrap_or(label));
    }
    let said = every_word(words);
    let asked = |list: &[&str]| said.iter().any(|w| list.contains(&w.as_str()));
    let named = every_word(label);
    // Long labels are titles of pages and videos, not buttons.
    let padded = format!(" {} ", named.join(" "));
    let guarded = named.len() <= 5
        && GUARDED.iter().any(|(word, triggers)| padded.contains(&format!(" {word} ")) && !asked(triggers));
    if guarded {
        return false;
    }
    // Asked to close or minimize: the label must do that, or name the thing meant.
    if asked(&["minimize", "minimise"]) {
        return named.iter().any(|w| w == "minimize" || w == "minimise");
    }
    if asked(&["close"]) {
        const CLOSING: [&str; 10] = ["close", "dismiss", "cancel", "exit", "quit", "hide", "x", "done", "no", "not"];
        const PROGRAMS: [&str; 6] = ["close", "chrome", "edge", "browser", "window", "app"];
        return named.is_empty()
            || named.iter().any(|w| CLOSING.contains(&w.as_str()))
            || named.iter().any(|w| w.len() > 2 && said.contains(w) && !PROGRAMS.contains(&w.as_str()));
    }
    true
}

#[cfg(test)]
mod apart_tests {
    use super::fits_request;

    #[test]
    fn one_shared_word_is_not_enough() {
        let screen = [
            "The pilot",
            "Blue widget model 1",
            "Start game",
            "Sign in",
            "Reply",
            "Reply all",
            "Upload file",
            "New folder",
        ];
        for (said, label) in [
            ("share the pilot", "The pilot"),
            ("open blue widget model 12", "Blue widget model 1"),
            ("click load game", "Start game"),
            ("click sign up", "Sign in"),
            ("click reply", "Reply all"),
            ("click upload folder", "Upload file"),
            ("open red widget model 1", "Blue widget model 1"),
        ] {
            assert!(!fits_request(said, label, &screen), "{said} -> {label}");
        }
        for (said, label) in [
            ("open the pilot", "The pilot"),
            ("open blue widget model one", "Blue widget model 1"),
            ("click the green start button", "Start game"),
            ("click reply all", "Reply all"),
            ("click reply", "Reply"),
            ("press sign in", "Sign in"),
            ("I don't want these changes", "Discard"),
        ] {
            assert!(fits_request(said, label, &screen), "{said} -> {label}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(name: &str) -> Control {
        Control { kind: "button", name: name.into(), rect: [0, 0, 10, 10] }
    }

    #[test]
    fn risky_words_only() {
        assert!(risky("Delete") && risky("Send now"));
        assert!(!risky("Information") && !risky("Payload"));
    }

    #[test]
    fn a_page_titled_search_is_not_a_search_box() {
        let control = |name: &str, rect| Control { kind: "textbox", name: name.into(), rect };
        assert!(search_box(&control("Search", [0, 0, 300, 32])));
        assert!(!search_box(&control("cone - Google Search", [5, 103, 1915, 1136])));
        assert!(!search_box(&control("Address and search bar", [0, 0, 900, 32])));
    }

    #[test]
    fn obvious_only_when_unambiguous() {
        let controls = [button("Save"), button("Save As"), button("Open"), button("Open")];
        assert_eq!(obvious("Click the save.", &controls).unwrap().target.unwrap().name, "Save");
        assert!(obvious("click open", &controls).is_none());
        assert!(obvious("click print", &controls).is_none());
        assert_eq!(obvious("Write a new email.", &[button("Compose")]).unwrap().target.unwrap().name, "Compose");
        assert_eq!(
            obvious("answer this one", &[button("Reply"), button("Reply all")]).unwrap().target.unwrap().name,
            "Reply"
        );
        assert_eq!(obvious("Scroll down.", &controls).unwrap().action, Action::Scroll { up: false });
    }

    #[test]
    fn a_click_names_its_target_and_typing_does_not() {
        assert_eq!(target_phrase("Click the save button.").as_deref(), Some("save button"));
        assert_eq!(target_phrase("delete it").as_deref(), Some("delete"));
        assert_eq!(target_phrase("set the subject to weekly update"), None);
        assert_eq!(target_phrase("um, let me think"), None);
        assert!(same_label("Sign in", "sign in"));
    }

    #[test]
    fn a_key_press_needs_the_key_said() {
        let enter = Command { action: Action::Press("enter".into()), target: None };
        assert!(sensible(&enter, "press enter"));
        assert!(!sensible(&enter, "press play"));
    }

    #[test]
    fn only_sensible_commands_pass() {
        let click = |label: &str| Command { action: Action::Click, target: Some(button(label)) };
        let typed = |kind, text: &str| {
            let target = Some(Control { kind, ..button("Search") });
            Command { action: Action::Type(text.into()), target }
        };
        let bare = |action| Command { action, target: None };
        let scroll = || bare(Action::Scroll { up: false });
        let press = |key: &str| bare(Action::Press(key.into()));
        let path = r"C:\tools\llama\llama-server.exe";
        for (words, command, good) in [
            ("Close the tab.", click("Back"), false),
            ("Yeah, close it.", click("Back"), false),
            ("Go ahead.", click("Back"), false),
            ("Minimize the browser.", click("Back"), false),
            ("Click the first link.", click("Back to Bing search"), false),
            ("Increase the volume.", click("Mute"), false),
            ("Minimize this, uh, command line.", click("Close Tab"), false),
            ("Open email.", click("Refresh"), false),
            ("Uh, search Google.", click("Refresh"), false),
            ("Plate.", click("Block"), false),
            ("Close Chrome app.", click("Settings"), false),
            ("Close Chrome app.", click("Chrome"), false),
            ("Open my browser.", click(path), false),
            ("Open Alex Morgan profile", click(path), false),
            ("Open my mail.", typed("button", "mail"), false),
            ("Notepad.", typed("button", "Notepad"), false),
            ("Yes, search it.", typed("textbox", "Spotify"), false),
            ("uh, backspace", scroll(), false),
            ("See, the terminal, right?", scroll(), false),
            ("going to", scroll(), false),
            ("Turn up the volume", scroll(), false),
            ("Play the music.", press("enter"), false),
            ("Close the document folder.", click("Close Tab"), true),
            ("Close this.", click("Dismiss"), true),
            ("close the sidebar", click("Toggle sidebar"), true),
            ("Go back", click("Back"), true),
            ("Go forward.", click("Forward"), true),
            ("get rid of this message", click("Delete"), true),
            ("answer this one", click("Reply"), true),
            ("make it bigger", click("Zoom in"), true),
            ("show what I've downloaded", click("Downloads"), true),
            ("open a new document", click("New"), true),
            ("Click New tab.", click("New Tab"), true),
            ("Play the music.", click("Play"), true),
            ("Click the first link.", click("How to Fix Spotify Search Not Working - Technobezz"), true),
            ("open llama server", click(path), true),
            ("Spotify dot com.", typed("textbox", "spotify.com"), true),
            ("search for young DSA", typed("combobox", "young DSA"), true),
            ("Scroll down.", scroll(), true),
            ("go to the bottom", scroll(), true),
            ("Hit Enter.", press("enter"), true),
            ("press return", press("enter"), true),
            ("hit esc", press("escape"), true),
        ] {
            assert_eq!(sensible(&command, words), good, "{words}: {command:?}");
        }
    }

    #[test]
    fn long_pages_keep_what_was_asked_for() {
        let mut controls: Vec<Control> = (0..200).map(|i| button(&format!("Item {i}"))).collect();
        controls.push(button("Accept cookies"));
        let kept = select(&controls, "accept cookies", 80);
        assert_eq!(kept.len(), 80);
        assert!(kept.iter().any(|c| c.name == "Accept cookies"));
        assert!(!mentions("close it", "rectangle") && mentions("click AI mode", "AI Mode"));
    }

    #[test]
    fn replies_must_name_a_listed_control() {
        let controls = [button("Save")];
        let ok = serde_json::json!({"action": "click", "id": 1});
        assert!(parse(&ok, &controls).is_some());
        for bad in [
            serde_json::json!({"action": "click", "id": 0}),
            serde_json::json!({"action": "click", "id": 2}),
            serde_json::json!({"action": "none"}),
        ] {
            assert!(parse(&bad, &controls).is_none(), "{bad}");
        }
    }
}
