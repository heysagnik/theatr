//! What the person means, chosen by the model from what can be done right now.
//!
//! A 2B model writes poor answers but chooses well from a short list. So it is asked twice:
//! first what the thing is usually called (it knows that headphones are Bluetooth), then
//! which of up to ten things that can be done now, ranked by those words, was meant. The
//! list holds only what exists: controls on screen, the app's own features, apps that the
//! words name and a few common keys. Long or badly ordered lists confuse it, so the order
//! matters as much as the content.
use serde_json::{json, Value};

use crate::intent::{Media, Step, Volume};
use crate::planner;
use crate::platform::Control;
use crate::shortcuts::Way;

pub const SHOWN: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Press a control on screen; on a text box, this puts the cursor in it.
    Press(Control),
    /// Something the app in front does, by its name in `know.rs`.
    Feature(&'static str),
    /// Something learned from the app's own menus, or a site's own links.
    Shortcut(crate::shortcuts::Learned),
    Open(String),
    Do(Vec<Step>),
    /// Only talk.
    Nothing,
}

#[derive(Clone, Debug)]
pub struct Choice {
    pub act: Act,
    pub text: String,
}

/// Words that say nothing about which thing is meant.
const LOOSE: &[&str] = &[
    "the",
    "a",
    "an",
    "to",
    "of",
    "in",
    "on",
    "my",
    "me",
    "this",
    "that",
    "it",
    "is",
    "i",
    "you",
    "please",
    "can",
    "could",
    "would",
    "open",
    "go",
    "show",
    "move",
    "put",
    "make",
    "start",
    "mouse",
    "cursor",
    "want",
    "need",
    "just",
    "now",
    "some",
    "something",
    "for",
    "with",
    "and",
    "be",
    "do",
    "get",
    "let",
    "see",
    "up",
    "bit",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

fn stem(word: &str) -> String {
    word.chars().take(5).collect()
}

fn generic() -> Vec<Choice> {
    let keys = |name: &'static str, codes: &'static [u16]| Act::Do(vec![Step::Keys(name, codes)]);
    let say = |text: &str| text.to_string();
    vec![
        Choice { act: Act::Do(vec![Step::Screen("scroll down".into())]), text: say("keyboard: scroll down the page") },
        Choice { act: Act::Do(vec![Step::Screen("scroll up".into())]), text: say("keyboard: scroll up the page") },
        Choice {
            act: keys("go to the start", &[0x11, 0x24]),
            text: say("keyboard: go to the very top / start of the text or page"),
        },
        Choice {
            act: keys("go to the end", &[0x11, 0x23]),
            text: say("keyboard: go to the very end / bottom of the text or page"),
        },
        Choice { act: keys("go back", &[0x12, 0x25]), text: say("keyboard: go back to the previous page") },
        Choice { act: keys("new tab", &[0x11, 0x54]), text: say("keyboard: open a new browser tab") },
        Choice { act: keys("undo", &[0x11, 0x5A]), text: say("keyboard: undo the last change") },
        Choice {
            act: Act::Do(vec![Step::Volume(Volume::Up(15))]),
            text: say("volume up: louder, when it is too quiet"),
        },
        Choice {
            act: Act::Do(vec![Step::Volume(Volume::Down(15))]),
            text: say("volume down: quieter, when it is too loud"),
        },
        Choice { act: Act::Do(vec![Step::Media(Media::Play)]), text: say("media: play or resume what is playing") },
        Choice { act: Act::Do(vec![Step::Media(Media::Pause)]), text: say("media: pause what is playing") },
        Choice { act: Act::Do(vec![Step::Media(Media::Next)]), text: say("media: next track") },
        Choice {
            act: Act::Do(vec![Step::Digest(crate::digest::Wanted::Summary)]),
            text: say("read: sum up what this page, mail or document says"),
        },
    ]
}

/// Does a label share a word with what was said, or with the model's names for it? One that
/// does not was only there to fill the list.
pub fn related(label: &str, said: &str) -> bool {
    let have: Vec<String> = words(label).iter().map(|w| stem(w)).collect();
    words(said).iter().filter(|w| !LOOSE.contains(&w.as_str())).any(|w| have.contains(&stem(w)))
}

/// Is a pick good enough to act on? Either the model is sure, or everything that was said
/// is in it ("open terminal", "new terminal"). `asked`: the words are clearly a request;
/// others, half a sentence or talk, need more. Doing nothing is better than the wrong thing.
pub fn trusted(sure: f32, said: &str, text: &str, asked: bool) -> bool {
    let have: Vec<String> = words(text).iter().map(|w| stem(w)).collect();
    let said: Vec<String> =
        words(said).into_iter().filter(|w| !LOOSE.contains(&w.as_str())).map(|w| stem(&w)).collect();
    let named = !said.is_empty() && said.iter().all(|w| have.contains(w));
    named || sure >= if asked { 0.6 } else { 0.8 }
}

/// What can be done now, the likeliest first, at most `SHOWN` and then "nothing".
/// `hints` are the model's words for what is meant; `apps` are apps the words name.
/// Apps that run any of their commands by name from a box: the keys that open it.
const PALETTES: &[(&str, &[u16])] = &[
    ("code.exe", &[0x11, 0x10, 0x50]),
    ("cursor.exe", &[0x11, 0x10, 0x50]),
    ("windsurf.exe", &[0x11, 0x10, 0x50]),
    ("windowsterminal.exe", &[0x11, 0x10, 0x50]),
    ("winword.exe", &[0x12, 0x51]),
    ("excel.exe", &[0x12, 0x51]),
    ("powerpnt.exe", &[0x12, 0x51]),
    ("outlook.exe", &[0x12, 0x51]),
];

/// Anything else the app can do, by name, from its command box: what makes every one of
/// VS Code's commands reachable without a list of them.
fn palette(program: &str, hints: &str) -> Option<Choice> {
    let (_, keys) = PALETTES.iter().find(|(p, _)| p.eq_ignore_ascii_case(program))?;
    let what = hints.split("  ").map(str::trim).find(|p| !p.is_empty())?.to_string();
    Some(Choice {
        act: Act::Do(vec![
            Step::Keys("open the command box", keys),
            Step::Type(what.clone()),
            Step::Keys("press enter", &[0x0D]),
        ]),
        text: format!("run the command \"{what}\" from this app's command palette"),
    })
}

/// Words that ask for a sum ("two plus 4", "12 divided by 3") as calculator keys.
pub fn sum(said: &str) -> Option<String> {
    const SMALL: [&str; 21] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
        "twenty",
    ];
    let mut out = String::new();
    let mut number_last = false;
    for w in said.to_lowercase().split(|c: char| !(c.is_alphanumeric() || c == '.' || "+-*/x".contains(c))) {
        let w = w.trim_end_matches('.');
        let number = if !w.is_empty() && w.chars().all(|c| c.is_ascii_digit() || c == '.') {
            Some(w.to_string())
        } else {
            SMALL.iter().position(|s| *s == w).map(|n| n.to_string())
        };
        let op = match w {
            "plus" | "+" | "add" => Some('+'),
            "minus" | "-" | "less" => Some('-'),
            "times" | "x" | "*" | "multiplied" | "into" => Some('*'),
            "divided" | "over" | "/" => Some('/'),
            _ => None,
        };
        match (number, op) {
            (Some(n), _) if !number_last => {
                out.push_str(&n);
                number_last = true;
            }
            (None, Some(op)) if number_last => {
                out.push(op);
                number_last = false;
            }
            _ => {}
        }
    }
    let ops = out.chars().filter(|c| "+-*/".contains(*c)).count();
    (ops > 0 && number_last).then(|| out + "=")
}

/// The controls on screen as choices. A risky one, or closing, is there only if asked for.
fn pressable(controls: &[Control], said: &str) -> Vec<Choice> {
    let risky_asked = planner::risky(said);
    let mut all: Vec<Choice> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for c in controls {
        let name = c.name.trim();
        // Closing is asked for by name; the window's own close is never a guess.
        let closes = name.to_lowercase().split_whitespace().next().is_some_and(|w| w == "close");
        let close_asked = ["close", "quit", "exit"].iter().any(|w| said.to_lowercase().contains(w));
        if name.is_empty() || seen.contains(&name) || (planner::risky(name) && !risky_asked) || (closes && !close_asked)
        {
            continue;
        }
        seen.push(name);
        let shown: String = name.chars().take(70).collect();
        let text = match c.kind {
            "textbox" | "combobox" => format!("put the text cursor in the box \"{shown}\""),
            kind => format!("press the {kind} \"{shown}\""),
        };
        all.push(Choice { act: Act::Press(c.clone()), text });
    }
    all
}

pub fn options(
    program: &str,
    controls: &[Control],
    features: &[&'static str],
    learned: &[crate::shortcuts::Learned],
    apps: &[String],
    said: &str,
    hints: &str,
) -> Vec<Choice> {
    let mut all = pressable(controls, said);
    all.extend(features.iter().map(|f| Choice { act: Act::Feature(f), text: format!("{f} (a feature of this app)") }));
    // What the menus taught, unless it is on screen already or known by name.
    let lower = |s: &str| s.to_lowercase();
    all.extend(
        learned
            .iter()
            .filter(|l| !controls.iter().any(|c| lower(&c.name).starts_with(&lower(l.name))))
            .filter(|l| !features.iter().any(|f| lower(l.name) == *f))
            .map(|l| Choice {
                act: Act::Shortcut(l.clone()),
                text: match l.way {
                    Way::Keys(_) => format!("{} ({}, a shortcut of this app)", l.name, l.written),
                    Way::Menu => format!("{} (in the {} menu of this app)", l.name, l.written),
                    Way::Page => format!("go to \"{}\" (a page of this site)", l.name),
                },
            }),
    );
    all.extend(palette(program, hints));
    all.extend(apps.iter().map(|a| Choice { act: Act::Open(a.clone()), text: format!("open the app or site {a}") }));
    all.extend(generic());

    ranked(all, said, hints, false)
}

/// The likeliest first, at most `SHOWN`, and then "nothing". `finding`: something named is
/// looked for among many controls, so its own name counts for more.
fn ranked(all: Vec<Choice>, said: &str, hints: &str, finding: bool) -> Vec<Choice> {
    let wanted: Vec<String> = words(&format!("{said} {hints}"))
        .into_iter()
        .filter(|w| !LOOSE.contains(&w.as_str()))
        .map(|w| stem(&w))
        .collect();
    let have: Vec<Vec<String>> = all.iter().map(|c| words(&c.text).iter().map(|w| stem(w)).collect()).collect();
    // A word that few choices have says more than one that many have ("section", "link").
    let mut worth: Vec<(&String, f32)> = Vec::new();
    for w in &wanted {
        let shared = have.iter().filter(|h| h.contains(w)).count();
        if shared > 0 && !worth.iter().any(|(seen, _)| *seen == w) {
            worth.push((w, 1.0 / shared as f32));
        }
    }
    let spoken: Vec<String> = words(said).iter().map(|w| stem(w)).collect();
    let score = |i: usize| {
        // A label that was said in full ("the links section": "Links") comes first.
        let full = matches!(&all[i].act, Act::Press(c) if {
            let label = words(&c.name);
            label.iter().any(|w| !LOOSE.contains(&w.as_str())) && label.iter().all(|w| spoken.contains(&stem(w)))
        });
        // How many words it shares; among equals, how telling they are.
        let shared = wanted.iter().filter(|w| have[i].contains(w)).count() as f32;
        let telling: f32 = worth.iter().filter(|(w, _)| have[i].contains(w)).map(|(_, n)| n).sum();
        if finding {
            shared + telling / 10.0 + if full { 2.0 } else { 0.0 }
        } else {
            shared
        }
    };
    let mut ranked: Vec<(f32, usize)> = (0..all.len()).map(|i| (score(i), i)).collect();
    // Higher scores first; among equals, the order above.
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<Choice> = ranked.into_iter().take(SHOWN).map(|(_, i)| all[i].clone()).collect();
    out.push(Choice { act: Act::Nothing, text: "nothing: they are only talking or thinking aloud".into() });
    out
}

/// For something that has to be in the window: its controls, and moving about the page.
pub fn on_screen(controls: &[Control], said: &str, hints: &str) -> Vec<Choice> {
    let mut all = pressable(controls, said);
    all.extend(generic().into_iter().take(2));
    ranked(all, said, hints, true)
}

// ------------------------------------------------------------------ what it is called

const NAMING: &str = "A person is using a Windows computer by voice. Say what the thing they want is usually called \
in apps and menus: 3 to 5 short words or names, most likely first. If they are only chatting and not asking the \
computer for anything, reply talk.";

const NAMED: &[(&str, &str, &str)] = &[
    ("Settings", "make the screen less bright", "display, brightness, night light"),
    ("Report.docx - Word", "I want to share this with Sam", "share, send, invite"),
    ("News - Microsoft Edge", "she said it would rain", "talk"),
    ("Music - Spotify", "I cannot hear anything", "volume up, unmute, louder"),
    ("Sam - Mail\nJust did: opened the mail from Sam", "answer him", "reply, respond"),
];

fn before(last: &str) -> String {
    if last.is_empty() {
        String::new()
    } else {
        format!("\nJust did: {}", line(last))
    }
}

pub fn naming(front: &str, last: &str, said: &str) -> Value {
    let mut messages = vec![json!({"role": "system", "content": NAMING})];
    for (window, words, reply) in NAMED {
        messages.push(json!({"role": "user", "content": format!("Window: {window}\nSaid: {words}")}));
        messages.push(json!({"role": "assistant", "content": reply}));
    }
    messages.push(json!({"role": "user", "content": format!("Window: {}{}\nSaid: {said}", line(front), before(last))}));
    json!({"messages": messages, "temperature": 0, "max_tokens": 24, "cache_prompt": true, "id_slot": 1,
        "chat_template_kwargs": {"enable_thinking": false}})
}

/// The words the model gave, or `None` if it took the words for talk.
pub fn named(reply: &str) -> Option<String> {
    let reply = reply.trim().to_lowercase();
    (!reply.starts_with("talk")).then(|| reply.replace(',', " "))
}

// ------------------------------------------------------------------ which one

const PICKING: &str = "You control a Windows computer for one person by voice. You see the window in front and a \
numbered list of things that can be done now. Pick the ONE number that does what the person means, as a person \
sitting at the computer would. Speech is messy; words may be misheard. If they are only talking, pick the \
\"nothing\" line.";

/// Window, what was just done, what was said, the list, the right number.
type Shot = (&'static str, &'static str, &'static str, &'static [&'static str], usize);

const PICKED: &[Shot] = &[
    (
        "Inbox - Outlook",
        "",
        "put my cursor where I write the message",
        &[
            "put the text cursor in the box \"Message body\"",
            "press the button \"New mail\"",
            "nothing: they are only talking or thinking aloud",
        ],
        1,
    ),
    (
        "Pictures - File Explorer",
        "",
        "let me see a preview",
        &[
            "press the listitem \"Beach.jpg\"",
            "preview pane (a feature of this app)",
            "nothing: they are only talking or thinking aloud",
        ],
        2,
    ),
    (
        "Google Chrome - News",
        "",
        "he told me that already",
        &[
            "open the app or site whatsapp",
            "keyboard: go back to the previous page",
            "nothing: they are only talking or thinking aloud",
        ],
        3,
    ),
    (
        "Report - Google Docs",
        "",
        "it is way too loud",
        &[
            "press the button \"Share\"",
            "volume down: quieter, when it is too loud",
            "nothing: they are only talking or thinking aloud",
        ],
        2,
    ),
    (
        "Chat - Messenger",
        "typed see you at six",
        "send it",
        &[
            "press the button \"Send\"",
            "press the button \"Attach\"",
            "nothing: they are only talking or thinking aloud",
        ],
        1,
    ),
];

fn line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

fn listing(front: &str, last: &str, said: &str, texts: &[&str]) -> String {
    let list: Vec<String> = texts.iter().enumerate().map(|(i, t)| format!("{}. {}", i + 1, line(t))).collect();
    format!("Window: {}{}\nSaid: {}\nCan do:\n{}", line(front), before(last), line(said), list.join("\n"))
}

pub fn picking(front: &str, last: &str, said: &str, options: &[Choice]) -> Value {
    let mut messages = vec![json!({"role": "system", "content": PICKING})];
    for (window, done, words, texts, n) in PICKED {
        messages.push(json!({"role": "user", "content": listing(window, done, words, texts)}));
        messages.push(json!({"role": "assistant", "content": format!("{{\"pick\": {n}}}")}));
    }
    let texts: Vec<&str> = options.iter().map(|o| o.text.as_str()).collect();
    messages.push(json!({"role": "user", "content": listing(front, last, said, &texts)}));
    let schema = json!({"type": "object", "properties": {"pick": {"type": "integer", "minimum": 1,
        "maximum": options.len()}}, "required": ["pick"], "additionalProperties": false});
    json!({"messages": messages, "temperature": 0, "max_tokens": 12, "cache_prompt": true, "id_slot": 2,
        "logprobs": true, "top_logprobs": 3, "chat_template_kwargs": {"enable_thinking": false},
        "response_format": {"type": "json_schema", "json_schema": {"name": "pick", "schema": schema}}})
}

/// The number picked, how sure the model was of it, and its runner-up if it had one.
pub fn picked(reply: &Value, count: usize) -> Option<(usize, f32, Option<usize>)> {
    let text = reply["choices"][0]["message"]["content"].as_str()?;
    let n = serde_json::from_str::<Value>(text).ok()?["pick"].as_u64()? as usize;
    if !(1..=count).contains(&n) {
        return None;
    }
    let number = |t: &str| t.trim().parse::<usize>().ok().filter(|n| (1..=count).contains(n));
    // The first digit token is the choice; servers without log probabilities leave it sure.
    let tokens = reply["choices"][0]["logprobs"]["content"].as_array();
    let at = tokens.and_then(|t| t.iter().find(|t| t["token"].as_str().and_then(number).is_some()));
    let Some(at) = at else { return Some((n, 1.0, None)) };
    let sure = at["logprob"].as_f64().map_or(1.0, |p| p.exp() as f32);
    let second = at["top_logprobs"].as_array().into_iter().flatten().find_map(|alt| {
        let other = number(alt["token"].as_str()?)?;
        (other != n && alt["logprob"].as_f64()?.exp() > 0.2).then_some(other)
    });
    Some((n, sure, second))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(kind: &'static str, name: &str) -> Control {
        Control { kind, name: name.into(), rect: [0, 0, 10, 10] }
    }

    #[test]
    fn the_list_is_short_ranked_and_safe() {
        let controls =
            [control("button", "Delete account"), control("menu", "File"), control("textbox", "Ask anything")];
        let list = options(
            "",
            &controls,
            &["new terminal"],
            &[],
            &[],
            "move the cursor to the text input",
            "text box, input, ask",
        );
        assert!(list.len() <= SHOWN + 1);
        assert_eq!(list.last().unwrap().act, Act::Nothing);
        assert_eq!(list[0].act, Act::Press(control("textbox", "Ask anything")));
        assert!(!list.iter().any(|c| c.text.contains("Delete")), "nothing risky unless asked");
        let list = options("", &controls, &["new terminal"], &[], &[], "open a new terminal", "terminal, console");
        assert_eq!(list[0].act, Act::Feature("new terminal"));
    }

    #[test]
    fn sums_and_the_command_box() {
        assert_eq!(sum("do addition of 2 plus 4").as_deref(), Some("2+4="));
        assert_eq!(sum("twelve divided by three").as_deref(), Some("12/3="));
        assert_eq!(sum("open the calculator"), None);
        let list = options("code.exe", &[], &[], &[], &[], "open a new window", "new window  window");
        assert!(list.iter().any(|c| c.text.contains("\"new window\" from this app's command palette")));
        let close = [control("button", "Close Calculator"), control("button", "Plus")];
        assert!(!options("", &close, &[], &[], &[], "two plus two", "add").iter().any(|c| c.text.contains("Close")));
    }

    #[test]
    fn a_label_said_in_full_is_listed_first_and_a_stray_one_is_not_related() {
        let control = |name: &str| Control { kind: "link", name: name.into(), rect: [0; 4] };
        let mut all: Vec<Control> = (0..40).map(|i| control(&format!("Section {i} links and more"))).collect();
        all.push(control("Links"));
        assert_eq!(on_screen(&all, "go to the links section", "browse")[0].text, "press the link \"Links\"");
        assert!(related("Dark mode", "turn on the dark theme") && related("Back", "previous folder back"));
        assert!(!related("Save", "um, so, let me think"));
    }

    #[test]
    fn a_guess_is_not_acted_on() {
        assert!(trusted(0.2, "open terminal", "new terminal (a feature of this app)", true));
        assert!(trusted(0.75, "turn on preview", "press the button \"Open Preview\"", true));
        assert!(!trusted(0.31, "also,", "debugger (a feature of this app)", false));
        assert!(!trusted(0.48, "on right now", "debugger (a feature of this app)", false));
        assert!(!trusted(0.36, "reduce the height of the terminal", "press the button \"Focus Terminal\"", true));
    }

    #[test]
    fn talk_and_picks_are_read() {
        assert_eq!(named("talk"), None);
        assert_eq!(named("bluetooth, devices").as_deref(), Some("bluetooth  devices"));
        let reply = json!({"choices": [{"message": {"content": "{\"pick\": 2}"}, "logprobs": {"content": [
            {"token": "{\"", "logprob": 0.0, "top_logprobs": []},
            {"token": "2", "logprob": -0.9, "top_logprobs": [{"token": "2", "logprob": -0.9}, {"token": "5", "logprob": -0.7}]}
        ]}}]});
        let (n, sure, second) = picked(&reply, 6).unwrap();
        assert_eq!((n, second), (2, Some(5)));
        assert!(sure < 0.5);
        let plain = json!({"choices": [{"message": {"content": "{\"pick\": 1}"}}]});
        assert_eq!(picked(&plain, 3), Some((1, 1.0, None)));
        assert_eq!(picked(&json!({"choices": [{"message": {"content": "{\"pick\": 9}"}}]}), 3), None);
    }
}

/// The same requests, asked of the real model through this code. Written as made-up
/// screens; the second half was not looked at while tuning. Run with a model server:
/// `MODEL_URL=http://127.0.0.1:8091 cargo test choose::eval -- --ignored --nocapture`
#[cfg(test)]
mod eval {
    use super::*;

    const VS: &str = "main.rs - project - Visual Studio Code";
    const VS_ON: &[&str] = &[
        "menu File",
        "menu Edit",
        "menu View",
        "menu Terminal",
        "menu Help",
        "tab main.rs",
        "textbox Editor content",
        "button Explorer (Ctrl+Shift+E)",
        "button Search (Ctrl+Shift+F)",
        "button Run and Debug",
    ];
    const VS_CAN: &[&str] = &[
        "terminal",
        "new terminal",
        "command palette",
        "quick open",
        "setting",
        "extension",
        "explorer",
        "search",
        "source control",
        "sidebar",
        "bottom panel",
        "format document",
        "split editor",
        "go to line",
        "find and replace",
    ];
    const GM: &str = "Inbox (3) - Gmail - Microsoft Edge";
    const GM_LIST: &[&str] = &[
        "link Inbox",
        "link Starred",
        "link Sent",
        "link Drafts",
        "textbox Search mail",
        "button Compose",
        "listitem Prasad, Invoice for March, 10:42",
        "listitem Asha, Lunch on Friday?, 09:15",
    ];
    const GM_NEW: &[&str] = &[
        "textbox Search mail",
        "textbox To recipients",
        "textbox Subject",
        "textbox Message Body",
        "button Send",
        "button Discard draft",
    ];
    const NP: &str = "notes.txt - Notepad";
    const NP_ON: &[&str] = &["menu File", "menu Edit", "menu View", "textbox Text editor"];
    const CG: &str = "ChatGPT - Microsoft Edge";
    const CG_ON: &[&str] =
        &["link New chat", "link Search chats", "textbox Ask anything", "button Send prompt", "button Start voice"];
    const YT: &str = "Lofi beats - YouTube - Microsoft Edge";
    const YT_ON: &[&str] = &[
        "button Pause (k)",
        "button Unmute (m)",
        "button Full screen (f)",
        "link Lofi Girl",
        "button Subscribe",
        "textbox Search",
    ];
    const EX: &str = "Documents - File Explorer";
    const EX_ON: &[&str] = &[
        "button New",
        "button Sort",
        "button View",
        "listitem Report.docx",
        "listitem Photos",
        "textbox Search Documents",
    ];
    const EX_CAN: &[&str] = &[
        "property",
        "address bar",
        "search",
        "preview pane",
        "parent folder",
        "rename file",
        "large icon",
        "list view",
        "detail view",
    ];
    const WD: &str = "Report.docx - Word";
    const WD_ON: &[&str] =
        &["button Bold", "button Italic", "button Underline", "tab Home", "tab Insert", "textbox Page 1 content"];
    const WD_CAN: &[&str] = &["bold", "italic", "underline", "align center", "bullet", "heading 1", "page break"];
    const BR_CAN: &[&str] = &["download", "history", "bookmark", "setting", "extension", "find on page", "address bar"];
    const SL: &str = "general - Slack";
    const SL_ON: &[&str] = &[
        "link Threads",
        "link Direct messages",
        "textbox Message #general",
        "button Send now",
        "listitem Ravi: standup moved to 11",
    ];
    const ST: &str = "Settings";
    const ST_ON: &[&str] = &[
        "listitem System",
        "listitem Bluetooth & devices",
        "listitem Network & internet",
        "listitem Personalization",
        "textbox Find a setting",
    ];
    const PD: &str = "Q3 plan.pdf - Microsoft Edge";
    const PD_ON: &[&str] = &[
        "button Zoom in (Ctrl+Plus)",
        "button Zoom out (Ctrl+Minus)",
        "button Print (Ctrl+P)",
        "textbox Page number",
        "button Draw",
    ];
    /// Apps this pretend computer has.
    const APPS: &[&str] = &["terminal", "whatsapp", "notepad", "gmail", "spotify", "youtube", "calculator"];

    /// Window, controls, features, said, what a right answer contains.
    type Case = (&'static str, &'static [&'static str], &'static [&'static str], &'static str, &'static str);
    const TUNED: &[Case] = &[
        (VS, VS_ON, VS_CAN, "open a new terminal", "terminal (a feature"),
        (VS, VS_ON, VS_CAN, "open terminal", "terminal (a feature"),
        (EX, EX_ON, EX_CAN, "open a new terminal", "open the app or site terminal"),
        (GM, GM_NEW, BR_CAN, "move the cursor to the body of the email", "Message Body"),
        (CG, CG_ON, BR_CAN, "move the mouse cursor to the text input", "Ask anything"),
        (NP, NP_ON, &[], "move the cursor to the end of the text", "very end"),
        (GM, GM_LIST, BR_CAN, "open the mails that I have starred", "Starred"),
        (GM, GM_LIST, BR_CAN, "open the mail from Prasad", "Prasad"),
        (YT, YT_ON, BR_CAN, "unmute the video", "Unmute"),
        (WD, WD_ON, WD_CAN, "make this text bold", "bold"),
        (VS, VS_ON, VS_CAN, "show me the command palette", "command palette"),
        (EX, EX_ON, EX_CAN, "show the details of these files", "detail view"),
        (CG, CG_ON, BR_CAN, "start a fresh conversation", "New chat"),
        ("Google Chrome - Inbox", &["link Inbox"], BR_CAN, "have a look at WhatsApp", "whatsapp"),
        ("Google Chrome - Inbox", &["link Inbox"], BR_CAN, "I was telling him yesterday about it", "nothing"),
        (YT, YT_ON, BR_CAN, "it is too loud", "volume down"),
        (NP, NP_ON, &[], "go to the top of the page", "very top"),
    ];
    const HELD_OUT: &[Case] = &[
        (SL, SL_ON, BR_CAN, "write something in the general channel box", "Message #general"),
        (SL, SL_ON, BR_CAN, "see what Ravi said", "Ravi"),
        (ST, ST_ON, &[], "I need to change my wallpaper", "Personalization"),
        (ST, ST_ON, &[], "connect my headphones", "Bluetooth"),
        (PD, PD_ON, BR_CAN, "make it bigger", "Zoom in"),
        (PD, PD_ON, BR_CAN, "jump to a page", "Page number"),
        (VS, VS_ON, VS_CAN, "tidy up the code formatting", "format document"),
        (VS, VS_ON, VS_CAN, "hide the left panel", "sidebar"),
        (EX, EX_ON, EX_CAN, "go up one folder", "parent folder"),
        (CG, CG_ON, BR_CAN, "I want to talk to it with my voice", "voice"),
        (YT, YT_ON, BR_CAN, "stop the video for a sec", "ause"),
        (YT, YT_ON, BR_CAN, "yeah I saw that one last week", "nothing"),
        (NP, NP_ON, &[], "scroll down a bit", "scroll down"),
        (GM, GM_LIST, BR_CAN, "write a new email", "Compose"),
        (EX, EX_ON, EX_CAN, "I need a command prompt", "terminal"),
        (GM, GM_LIST, BR_CAN, "it is too quiet", "volume up"),
    ];

    fn ask(body: &Value) -> Option<Value> {
        let url = std::env::var("MODEL_URL").unwrap_or_else(|_| "http://127.0.0.1:8099".into());
        let mut reply = ureq::post(format!("{url}/v1/chat/completions"))
            .header("Content-Type", "application/json")
            .send(body.to_string().as_bytes())
            .ok()?;
        serde_json::from_str(&reply.body_mut().read_to_string().ok()?).ok()
    }

    fn content(reply: &Value) -> String {
        reply["choices"][0]["message"]["content"].as_str().unwrap_or("").to_string()
    }

    fn run((window, on, can, said, right): &Case) -> (bool, String, u128) {
        let start = std::time::Instant::now();
        let Some(hints) = ask(&naming(window, "", said)).map(|r| content(&r)) else {
            return (false, "no server".into(), 0);
        };
        let Some(hints) = named(&hints) else {
            return (*right == "nothing", "talk".into(), start.elapsed().as_millis());
        };
        let controls: Vec<Control> = on
            .iter()
            .map(|c| {
                let (kind, name) = c.split_once(' ').unwrap();
                let kind =
                    ["menu", "tab", "textbox", "listitem", "link"].into_iter().find(|k| *k == kind).unwrap_or("button");
                Control { kind, name: name.into(), rect: [0, 0, 10, 10] }
            })
            .collect();
        let words = format!("{said} {hints}").to_lowercase();
        let apps: Vec<String> = APPS.iter().filter(|a| words.contains(*a)).map(|a| a.to_string()).collect();
        let list = options("", &controls, can, &[], &apps, said, &hints);
        let picked = ask(&picking(window, "", said, &list)).and_then(|r| super::picked(&r, list.len()));
        let text = picked.map_or("no pick".to_string(), |(n, _, _)| list[n - 1].text.clone());
        let sure = picked.map_or(0.0, |(_, sure, _)| sure);
        let held = !text.starts_with("nothing") && !trusted(sure, said, &text, crate::asked::worth_asking(said));
        let text = if held { format!("(left alone, {sure:.2}) {text}") } else { format!("({sure:.2}) {text}") };
        (
            text.to_lowercase().contains(&right.to_lowercase()),
            format!("{text}   [names: {}]", hints.trim()),
            start.elapsed().as_millis(),
        )
    }

    #[test]
    #[ignore]
    fn model() {
        for (name, cases) in [("tuned", TUNED), ("held_out", HELD_OUT)] {
            let (mut won, mut left, mut times) = (0, 0, Vec::new());
            for case in cases {
                let (ok, got, ms) = run(case);
                won += usize::from(ok);
                times.push(ms);
                let held = got.starts_with("(left alone");
                left += usize::from(held);
                won -= usize::from(ok && held && case.4 != "nothing");
                let mark = if held {
                    "held"
                } else if ok {
                    "pass"
                } else {
                    "FAIL"
                };
                println!("{mark} {:?} -> {got}", case.3);
            }
            times.sort();
            println!(
                "== {name}: {won}/{} right, {left} left alone, median {} ms\n",
                cases.len(),
                times[times.len() / 2]
            );
        }
    }
}
