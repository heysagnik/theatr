//! For sentences the grammar does not know: a small local model says what was meant, and
//! every step it names is checked against the words before it is believed. Pure.

use std::sync::OnceLock;

use serde_json::{json, Value};

use crate::intent::{self, Kind, Media, Step, Token, Verb, Volume, Who};
use crate::planner;

const SYSTEM: &str = r#"You control a Windows computer by voice for one person. Turn what they said into the steps that do what they MEAN, as a person sitting at the computer would. Speech is messy: ignore hesitation, and expect misheard words.
You are told what is in front, the open tabs, and what was done last. "it", "this", "the chat" mean what is in front.
Steps:
{"do":"open","what":NAME} go to an app, website or open tab, by name. Also for "check X", "show me X", "go back to X"
{"do":"search","where":SITE or "web" or "here","what":TEXT}
{"do":"play","what":TEXT,"where":"youtube", or "spotify" only if Spotify was said}
{"do":"item","n":N,"kind":"video" or "link" or "message" or "result"} open the Nth one on the page
{"do":"message","text":TEXT,"send":true or false} write to the person or bot in the open chat. "ask", "tell", "reply" send it
{"do":"send"} send what is already written
{"do":"type","text":TEXT}
{"do":"click","what":LABEL} press something on the page, by what it says
{"do":"window","verb":"minimize" or "maximize" or "close" or "left" or "right","what":NAME or "this"}
{"do":"media","verb":"play" or "pause" or "next" or "previous"}
{"do":"volume","by":N} from -100 to 100
{"do":"key","name":"new tab" or "close tab" or "back" or "forward" or "refresh" or "full screen" or "exit full screen" or "undo" or "delete word" or "clear text" or "enter" or "scroll down" or "scroll up"}
{"do":"none"} not a request: talking to someone else, thinking aloud, or a fragment
Most speech that names no app, site, sound, window or thing to press is background talk: "none".
Rules: Nearly always ONE step. Two only when two things were asked for. Never add steps that were not asked for.
"message" text is only the words meant for the other person, never the command itself. A quoted or dictated text with "type" or "write" has "send":false.
Reply with {"steps":[...]} only."#;

// What is in front, the tabs, what was done last, what was said, the steps.
const FRONT: &str = "Google Chrome - Inbox";
const TABS: &str = "Inbox, YouTube, WhatsApp";
const CHAT: &str = "WhatsApp - Priya";
const NONE: &str = "nothing";

#[rustfmt::skip]
const EXAMPLES: &[(&str, &str, &str, &str, &str)] = &[
    (FRONT, TABS, NONE, "have a look at WhatsApp", r#"{"do": "open", "what": "whatsapp"}"#),
    (FRONT, TABS, NONE, "um in another tab bring me to reddit", r#"{"do": "key", "name": "new tab"}, {"do": "open", "what": "reddit"}"#),
    (CHAT, "WhatsApp, Docs", NONE, "tell her I will be late", r#"{"do": "message", "text": "I will be late", "send": true}"#),
    (CHAT, "WhatsApp", "typed I will be late", "okay send", r#"{"do": "send"}"#),
    ("lofi - YouTube", "lofi - YouTube", "searched youtube for lofi", "put on the second one", r#"{"do": "item", "n": 2, "kind": "video"}"#),
    (FRONT, TABS, NONE, "I was saying to him yesterday that", r#"{"do": "none"}"#),
    ("Inception trailer - YouTube", "Inception trailer - YouTube", NONE, "find out who directed this film", r#"{"do": "search", "where": "web", "what": "Inception director"}"#),
    (FRONT, TABS, NONE, "it's hard to hear", r#"{"do": "volume", "by": 15}"#),
    ("WhatsApp", "WhatsApp", NONE, "see what Rahul wrote", r#"{"do": "click", "what": "Rahul"}"#),
    ("song - YouTube", "song - YouTube", "full screen", "make the video smaller", r#"{"do": "key", "name": "exit full screen"}"#),
    (CHAT, "WhatsApp, Budget - Google Docs", NONE, "return to the docs one", r#"{"do": "open", "what": "google docs"}"#),
    (CHAT, "WhatsApp", NONE, "read what mum sent", r#"{"do": "click", "what": "mum"}"#),
    (CHAT, "WhatsApp", NONE, "go into the third chat", r#"{"do": "item", "n": 3, "kind": "message"}"#),
    (CHAT, "WhatsApp", NONE, "put see you soon in the box", r#"{"do": "message", "text": "see you soon", "send": false}"#),
    (CHAT, "WhatsApp", NONE, "ask where are you", r#"{"do": "message", "text": "Where are you?", "send": true}"#),
    (CHAT, "WhatsApp", "typed tomorrow", "rub out the word tomorrow", r#"{"do": "key", "name": "delete word"}"#),
    (CHAT, "WhatsApp", "typed see you soon", "push it out to them", r#"{"do": "send"}"#),
    (FRONT, TABS, NONE, "get this out of my face", r#"{"do": "window", "verb": "minimize", "what": "this"}"#),
    ("cats - YouTube", "cats - YouTube", "searched youtube for cats", "tap the picture of the clip", r#"{"do": "item", "n": 1, "kind": "video"}"#),
    (FRONT, TABS, NONE, "play Yellow by Coldplay in YouTube", r#"{"do": "play", "what": "Yellow by Coldplay", "where": "youtube"}"#),
    (FRONT, TABS, NONE, "some jazz would be nice", r#"{"do": "play", "what": "jazz", "where": "youtube"}"#),
    (FRONT, TABS, NONE, "how do I get to the station", r#"{"do": "search", "where": "maps", "what": "station"}"#),
    (FRONT, TABS, NONE, "where did my screenshots go", r#"{"do": "open", "what": "screenshots folder"}"#),
    ("song - Spotify", "song - Spotify", "playing song", "don't like this track", r#"{"do": "media", "verb": "next"}"#),
    (FRONT, TABS, NONE, "put this on one side of the screen", r#"{"do": "window", "verb": "left", "what": "this"}"#),
    (FRONT, TABS, NONE, "yeah he told me that already", r#"{"do": "none"}"#),
    (FRONT, TABS, NONE, "a bit softer", r#"{"do": "volume", "by": -10}"#),
    (FRONT, TABS, NONE, "and then he just left, you know", r#"{"do": "none"}"#),
    (FRONT, TABS, NONE, "let's see what happens", r#"{"do": "none"}"#),
    (FRONT, TABS, NONE, "let me look at Facebook", r#"{"do": "open", "what": "facebook"}"#),
    ("song - Spotify", "song - Spotify", "playing song", "pause that for a moment", r#"{"do": "media", "verb": "pause"}"#),
    ("song - Spotify", "song - Spotify", NONE, "I've heard this one too many times", r#"{"do": "media", "verb": "next"}"#),
    (FRONT, TABS, NONE, "the sound is too low for me", r#"{"do": "volume", "by": 15}"#),
    (FRONT, TABS, NONE, "take me back a page", r#"{"do": "key", "name": "back"}"#),
    (FRONT, TABS, NONE, "I'd like to hear something calm", r#"{"do": "play", "what": "calm music", "where": "youtube"}"#),
    (FRONT, TABS, NONE, "I am not sure about that one", r#"{"do": "none"}"#),
];

/// Said after someone changed their mind: a small model follows the first thing it
/// hears unless that is all the prompt is about.
const CHANGED: &str = r#"Someone controlling a computer by voice changed their mind while speaking. Everything before the change ("no", "I mean", "sorry", "actually", "scratch that") is cancelled. Reply with the one step for what they said AFTER it, never for what came before. If after it they only call it off, "none".
{"do":"click","what":LABEL} press the thing they settled on, named by their later words
{"do":"open","what":NAME} or {"do":"volume","by":N} or {"do":"none"}
Reply with {"steps":[...]} only."#;

#[rustfmt::skip]
const SECOND_THOUGHTS: &[(&str, &str)] = &[
    ("open photos, I mean videos", r#"{"do": "click", "what": "videos"}"#),
    ("pin this, actually no, duplicate it", r#"{"do": "click", "what": "duplicate"}"#),
    ("zoom in, no wait, zoom out", r#"{"do": "click", "what": "zoom out"}"#),
    ("remove that, no, keep it", r#"{"do": "none"}"#),
    ("accept, sorry, I meant decline", r#"{"do": "click", "what": "decline"}"#),
    ("print it, scratch that, export it", r#"{"do": "click", "what": "export"}"#),
    ("turn it up, I mean down", r#"{"do": "volume", "by": -10}"#),
    ("go to home, no, go to settings", r#"{"do": "click", "what": "settings"}"#),
    ("close it, wait no, never mind", r#"{"do": "none"}"#),
    ("lock it, actually, unlock it", r#"{"do": "click", "what": "unlock"}"#),
    ("open reddit, sorry, youtube", r#"{"do": "open", "what": "youtube"}"#),
    ("click the first one, no, the help page", r#"{"do": "click", "what": "help"}"#),
];

fn context(front: &str, tabs: &str, last: &str, words: &str) -> String {
    format!("Front: {front}\nTabs: {tabs}\nLast: {last}\nSaid: {words}")
}

fn schema() -> Value {
    let text = json!({"type": "string"});
    let number = json!({"type": "integer"});
    let one_of = |names: &[&str]| json!({"type": "string", "enum": names});
    let step = |name: &str, fields: &[(&str, Value)]| {
        let mut properties = serde_json::Map::new();
        properties.insert("do".into(), one_of(&[name]));
        for (key, value) in fields {
            properties.insert((*key).into(), value.clone());
        }
        let required: Vec<&String> = properties.keys().collect();
        json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
    };
    let steps = [
        step("open", &[("what", text.clone())]),
        step("search", &[("where", text.clone()), ("what", text.clone())]),
        step("play", &[("what", text.clone()), ("where", one_of(&["spotify", "youtube"]))]),
        step("item", &[("n", number.clone()), ("kind", one_of(&["video", "link", "message", "result"]))]),
        step("message", &[("text", text.clone()), ("send", json!({"type": "boolean"}))]),
        step("send", &[]),
        step("type", &[("text", text.clone())]),
        step("click", &[("what", text.clone())]),
        step(
            "window",
            &[("verb", one_of(&["minimize", "maximize", "close", "left", "right"])), ("what", text.clone())],
        ),
        step("media", &[("verb", one_of(&["play", "pause", "next", "previous"]))]),
        step("volume", &[("by", number)]),
        step(
            "key",
            &[(
                "name",
                one_of(&[
                    "new tab",
                    "close tab",
                    "back",
                    "forward",
                    "refresh",
                    "full screen",
                    "exit full screen",
                    "undo",
                    "delete word",
                    "clear text",
                    "enter",
                    "scroll down",
                    "scroll up",
                ]),
            )],
        ),
        step("none", &[]),
    ];
    json!({"type": "object",
        "properties": {"steps": {"type": "array", "minItems": 1, "maxItems": 2, "items": {"anyOf": steps}}},
        "required": ["steps"], "additionalProperties": false})
}

/// Everything but the last message, the same bytes every time so the server can keep it cached.
fn fixed() -> &'static Value {
    static BODY: OnceLock<Value> = OnceLock::new();
    BODY.get_or_init(|| {
        let mut messages = vec![json!({"role": "system", "content": SYSTEM})];
        for (front, tabs, last, said, reply) in EXAMPLES {
            messages.push(json!({"role": "user", "content": context(front, tabs, last, said)}));
            messages.push(json!({"role": "assistant", "content": format!("{{\"steps\": [{reply}]}}")}));
        }
        json!({
            "messages": messages,
            "temperature": 0,
            "max_tokens": 120,
            "cache_prompt": true,
            "chat_template_kwargs": {"enable_thinking": false},
            "id_slot": 1,
            "response_format": {"type": "json_schema", "json_schema": {"name": "s", "schema": schema()}},
        })
    })
}

/// The chat-completions body that asks what `words` mean.
pub fn request(front: &str, tabs: &[String], last: &str, words: &str) -> Value {
    let line = |s: &str| s.replace(['\r', '\n'], " ");
    let tabs: Vec<String> = tabs.iter().take(8).map(|t| line(&t.chars().take(30).collect::<String>())).collect();
    let last = if last.is_empty() { NONE.to_string() } else { line(last) };
    let mut body = fixed().clone();
    let mut said = context(&line(front), &tabs.join(", "), &last, &line(words));
    if changed_request(words) {
        let turn = |role: &str, content: String| json!({"role": role, "content": content});
        let mut messages = vec![turn("system", CHANGED.to_string())];
        for (heard, reply) in SECOND_THOUGHTS {
            messages.push(turn("user", format!("Said: {heard}")));
            messages.push(turn("assistant", format!("{{\"steps\": [{reply}]}}")));
        }
        body["messages"] = messages.into();
        said = format!("Said: {}", line(words));
    }
    if let Some(messages) = body["messages"].as_array_mut() {
        messages.push(json!({"role": "user", "content": said}));
    }
    body
}

/// The sentence, as the checks look at it.
struct Said<'a> {
    text: &'a str,
    tokens: Vec<Token>,
    /// Where the request starts, after "okay, can you ...".
    start: usize,
    sure: bool,
}

impl Said<'_> {
    fn all(&self) -> impl Iterator<Item = &str> {
        self.tokens.iter().map(|t| t.word.as_str())
    }
    fn words(&self) -> Vec<&str> {
        self.all().skip(self.start).collect()
    }
    fn has(&self, any: &[&str]) -> bool {
        self.all().any(|w| any.contains(&w))
    }
}

/// Words that only ask.
const ASKING: &[&str] = &[
    "okay", "ok", "so", "hey", "please", "just", "now", "and", "then", "no", "yes", "hmm", "also", "can", "could",
    "would", "will", "you",
];

/// The model's reply as steps, each one checked against what was said. `sure` is false when
/// the grammar took the sentence for chatter: then more is asked of it.
pub fn steps(reply: &str, words: &str, sure: bool) -> Option<Vec<Step>> {
    if !sure && !worth_asking(words) && !changed_request(words) {
        return None;
    }
    let tokens = intent::tokens(words);
    let start = tokens.iter().take_while(|t| ASKING.contains(&t.word.as_str())).count();
    let said = Said { text: words, tokens, start, sure };
    // Someone's past talk is being retold.
    let retold = said.has(&["he", "she", "they", "you", "i"])
        && said.has(&["told", "said", "saying", "asked", "talked", "mentioned", "yesterday"]);
    if !sure && (said.tokens.len() < 3 || retold && verb(&said).is_none()) {
        return None;
    }
    if said.has(&["tab"])
        && said.has(&["fresh", "blank", "new"])
        && said.tokens.len() < 8
        && !said.has(&["open", "search", "go"])
    {
        return Some(vec![Step::Keys("new tab", &[0x11, 0x54])]);
    }
    let reply: Value = serde_json::from_str(reply.trim()).ok()?;
    let mut out: Vec<Step> = Vec::new();
    for named in reply["steps"].as_array()?.iter().take(2) {
        let mut new = checked(named, &said);
        // Every step needs words of its own: better to say it was not understood than to
        // do something else in its place.
        let youtube = matches!(new.as_slice(), [Step::SearchSite { .. }, Step::Item { .. }]);
        if !new.iter().all(|step| borne_out(step, &said))
            || youtube
                && !said.has(&["play", "watch", "listen", "put", "hear", "song", "music", "some", "something", "want"])
        {
            new.clear();
        }
        if new.is_empty() || out.first().is_some_and(|first| clashes(first, &new[0])) {
            continue;
        }
        out.extend(new);
    }
    if intent::corrects(words) {
        out.retain_mut(|step| stands(step, words));
    }
    let out = intent::tidy(out);
    (!out.is_empty()).then_some(out)
}

/// In a sentence where the speaker changed their mind, nothing that cannot be undone
/// goes through, and nothing that was only named before they took it back.
fn stands(step: &mut Step, words: &str) -> bool {
    match step {
        Step::Send => false,
        Step::Message { send, .. } => {
            *send = false;
            true
        }
        Step::Keys(name, _) if ["delete word", "clear text", "delete text"].contains(name) => {
            let said = plain(words);
            said.iter().any(|w| ["word", "words", "text", "backspace"].contains(&w.as_str()))
        }
        Step::Screen(said) => match said.strip_prefix("click ") {
            Some(what) => !planner::risky(what) && !taken_back(words, what),
            None => true,
        },
        _ => true,
    }
}

/// Was this label named in what the speaker settled on, after the change of mind?
pub fn settled_on(words: &str, label: &str) -> bool {
    let (_, after) = halves(words);
    plain(label).iter().any(|w| after.contains(w))
}

/// What was said up to the last "no" or "I mean", and what after. Without one, or with
/// only a comma to go by, everything counts as said after.
fn halves(words: &str) -> (Vec<String>, Vec<String>) {
    let line = format!(" {} ", plain(words).join(" "));
    let after = [" no ", " i mean ", " i meant ", " sorry ", " actually ", " scratch that ", " wait "]
        .iter()
        .filter_map(|marker| line.rfind(marker).map(|at| at + marker.len()))
        .max()
        .unwrap_or(0);
    (plain(&line[..after]), plain(&line[after..]))
}

/// Every word of the label comes before the last "no" or "I mean", and none after.
fn taken_back(words: &str, what: &str) -> bool {
    let (before, after) = halves(words);
    let label = plain(what);
    !label.is_empty() && label.iter().all(|w| before.contains(w)) && !label.iter().any(|w| after.contains(w))
}

/// Words that ask for something when a sentence starts with them.
const REQUESTS: &[&str] = &[
    "open",
    "go",
    "take",
    "get",
    "bring",
    "show",
    "let",
    "give",
    "see",
    "check",
    "glance",
    "read",
    "find",
    "look",
    "search",
    "google",
    "play",
    "put",
    "turn",
    "make",
    "tell",
    "ask",
    "reply",
    "respond",
    "send",
    "say",
    "wish",
    "text",
    "message",
    "write",
    "type",
    "enter",
    "click",
    "tap",
    "press",
    "select",
    "pause",
    "hold",
    "resume",
    "continue",
    "skip",
    "next",
    "previous",
    "stop",
    "close",
    "shut",
    "minimize",
    "minimise",
    "maximize",
    "maximise",
    "move",
    "snap",
    "scroll",
    "return",
    "switch",
    "jump",
    "head",
    "visit",
    "pull",
    "launch",
    "start",
    "rub",
    "delete",
    "remove",
    "erase",
    "clear",
    "push",
    "fire",
    "submit",
    "refresh",
    "reload",
    "undo",
    "need",
    "want",
    "raise",
    "lower",
    "increase",
    "decrease",
    "reduce",
    "mute",
    "unmute",
    "hide",
    "who",
    "what",
    "where",
    "when",
    "how",
    "why",
    "which",
    "directions",
];

/// A request in which the speaker changed their mind, not talk with "I mean" in it.
pub fn changed_request(words: &str) -> bool {
    let tokens = intent::tokens(words);
    let first = tokens.iter().map(|t| t.word.as_str()).find(|w| !ASKING.contains(w));
    intent::corrects(words) && tokens.len() <= 14 && first.is_some_and(|w| REQUESTS.contains(&w) || planner::asks(w))
}

/// For a sentence the grammar took for talk: is it shaped like a request at all? If not,
/// the model is not even asked.
pub fn worth_asking(words: &str) -> bool {
    let tokens = intent::tokens(words);
    let said: Vec<&str> = tokens.iter().map(|t| t.word.as_str()).collect();
    if said.len() < 3 || said.len() > 16 {
        return false;
    }
    let start =
        said.iter().take_while(|w| ASKING.contains(w) || ["i", "i'd", "but", "hmm", "well"].contains(w)).count();
    let asks = said.get(start).is_some_and(|w| REQUESTS.contains(w));
    // "Oh, but how to get him? He is good to go." is about somebody else.
    let wondering =
        said.get(start).is_some_and(|w| ["how", "what", "why", "when", "where", "who", "which"].contains(w));
    if (!asks || wondering) && said.iter().any(|w| ["he", "she", "they", "he's", "she's", "they're"].contains(w)) {
        return false;
    }
    let line = format!(" {} ", said.join(" "));
    const PHRASES: &[&str] = &[
        " i want ",
        " i need ",
        " i would like ",
        " i'd like ",
        " can you ",
        " could you ",
        " would be nice ",
        " would be good ",
        " would be great ",
        " in my way ",
        " bored of ",
        " don't like this ",
        " too loud ",
        " too quiet ",
        " can't hear ",
        " cannot hear ",
        " hard to hear ",
        " is deafening ",
        " way too ",
    ];
    // "the fourth result", "a bit softer"
    let pointing = ["the", "a"].contains(&said[0])
        && said
            .iter()
            .any(|w| ["first", "second", "third", "fourth", "fifth", "softer", "louder", "quieter"].contains(w));
    asks || pointing || PHRASES.iter().any(|p| line.contains(p))
}

/// Does the sentence itself speak of what this step would do?
fn borne_out(step: &Step, said: &Said) -> bool {
    let any = |list: &str| said.all().any(|w| list.split(' ').any(|l| l == w));
    // "screenshots folder" for "my screenshots", "downloads" for "I downloaded"
    let near = |name: &str| {
        intent::tokens(name).iter().filter(|t| t.word.len() > 2).any(|t| {
            let stem: String = t.word.chars().take(5).collect();
            said.all().any(|w| w == t.word || (stem.len() >= 4 && w.starts_with(&stem)))
        })
    };
    match step {
        Step::Open(name) => {
            near(name)
                || match name.as_str() {
                    "gmail" => any("mail email emails inbox"),
                    "browser" | "chrome" | "edge" => any("browser internet web"),
                    "file explorer" => any("files folder explorer"),
                    "visual studio code" | "vs code" | "code" => any("code vs editor"),
                    "youtube" => any("videos music song"),
                    _ => false,
                }
        }
        Step::Keys(name, _) => match *name {
            "new tab" => any("tab"),
            "close tab" => any("tab close shut quit exit kill rid"),
            "go back" => any("back previous return"),
            "go forward" => any("forward next"),
            "undo" => any("undo revert back"),
            "press enter" => any("enter return send submit"),
            "delete word" | "clear text" | "delete text" => any("delete remove erase backspace rub wipe clear"),
            "refresh" => any("refresh reload again update"),
            "full screen" | "exit full screen" => any("full screen fullscreen bigger big smaller small"),
            _ => true, // checked against its own words already
        },
        Step::Media(_) => {
            any("music song track video playing play pause resume stop hold skip next previous bored this")
        }
        Step::PlayMusic(_) | Step::Play(_) | Step::Playlist(_) => {
            any("play listen put hear music song something some playlist watch start want nice")
        }
        Step::Volume(_) => any("volume sound loud louder quiet quieter softer soft hear deafening noisy up down"),
        Step::Brightness(_) => any("brightness brighter brighten bright dim dimmer dark darker darken"),
        // The words for this very thing, not merely words about windows.
        Step::Window(Verb::Minimize, _) => {
            any("minimize minimise minimized hide away out way face down small smaller shrink \
            everything desktop")
        }
        Step::Window(Verb::Maximize, _) => any("maximize maximise bigger big larger full fill whole enlarge"),
        Step::Window(Verb::Close, _) | Step::CloseSite(_) | Step::CloseThis => {
            any("close shut quit exit kill rid dismiss")
        }
        Step::Window(..) => any("restore show bring back focus switch"),
        Step::Snap { .. } => any("left right side half split beside next"),
        Step::SearchWeb(_) | Step::Search(_) | Step::SearchSite { .. } => {
            any("find look search google directions who what where when how why which need want play put listen")
        }
        _ => true,
    }
}

/// Does the second step repeat the first, or go against it?
fn clashes(first: &Step, next: &Step) -> bool {
    use Step::*;
    if first == next {
        return true;
    }
    match (first, next) {
        (Message { send: true, .. } | Send, Send | Message { .. }) => true,
        (Keys("delete word" | "clear text" | "delete text", _), Send) => true,
        (Volume(_), Volume(_)) | (Brightness(_), Brightness(_)) | (Media(_), Media(_)) => true,
        (Window(_, a), Window(_, b)) => a == b,
        (Keys(a, _), Keys(b, _)) => [("go back", "go forward"), ("full screen", "exit full screen")]
            .iter()
            .any(|(x, y)| (a, b) == (x, y) || (a, b) == (y, x)),
        (Item { .. }, Screen(_) | Item { .. }) | (Screen(_), Item { .. }) => true,
        _ => false,
    }
}

/// One step of the reply; nothing if the words do not bear it out.
fn checked(named: &Value, said: &Said) -> Vec<Step> {
    let field = |key: &str| named[key].as_str().unwrap_or("").trim();
    let one = |step: Option<Step>| step.into_iter().collect::<Vec<_>>();
    match field("do") {
        "open" => one(open(field("what"))),
        "search" => one(search(field("where"), field("what"), said)),
        // Where it plays is the person's to name, not the model's.
        "play" => {
            let place = ["spotify", "youtube"].into_iter().find(|p| said.has(&[p])).unwrap_or("");
            play(place, field("what"))
        }
        "item" => one(item(named["n"].as_u64().unwrap_or(0), field("kind"), said)),
        "message" => one(message(field("text"), named["send"].as_bool().unwrap_or(false), said)),
        "send" => one(asked_to_send(said).then_some(Step::Send)),
        "type" => one(typed(field("text"), said)),
        "click" => one(click(field("what"), said)),
        "window" => one(window(field("verb"), &field("what").to_lowercase(), said)),
        "media" => one(match field("verb") {
            "play" => Some(Step::Media(Media::Play)),
            "pause" => Some(Step::Media(Media::Pause)),
            "next" => Some(Step::Media(Media::Next)),
            // "I'm bored of this song"
            "previous" if !said.has(&["previous", "last", "back", "before", "again", "earlier"]) => {
                Some(Step::Media(Media::Next))
            }
            "previous" => Some(Step::Media(Media::Previous)),
            _ => None,
        }),
        "volume" => one(volume(named["by"].as_i64().unwrap_or(0), said)),
        "key" => key(field("name"), said),
        _ => Vec::new(),
    }
}

fn open(what: &str) -> Option<Step> {
    let name = what.to_lowercase();
    let mut name = name.trim_end_matches('.').trim();
    name = name.strip_prefix("the ").unwrap_or(name);
    name = name.strip_suffix(" web").or_else(|| name.strip_suffix(" tab")).unwrap_or(name);
    // "start the playlist" is something to play, not somewhere to go.
    if let Some(step) = intent::playlist(&name.split_whitespace().collect::<Vec<_>>()) {
        return Some(step);
    }
    let name = match name {
        "gmail" | "google mail" | "mail" | "email" => "gmail".to_string(),
        other => intent::app_name(&other.split_whitespace().collect::<Vec<_>>()),
    };
    (!name.is_empty()).then_some(Step::Open(name))
}

fn search(place: &str, what: &str, said: &Said) -> Option<Step> {
    if what.is_empty() {
        return None;
    }
    if !said.sure {
        const ASKS: &[&str] =
            &["find", "look", "search", "need", "want", "who", "what", "how", "where", "when", "which", "why"];
        let past = said.has(&["he", "she", "they", "you"]) && said.has(&["said", "saying", "told", "asked", "were"]);
        if !said.has(ASKS) || past {
            return None;
        }
    }
    let lower = what.to_lowercase();
    let shared = intent::tokens(&lower).iter().any(|t| t.word.len() > 2 && said.has(&[&t.word]));
    if !shared && !said.has(&["this", "it", "that", "these", "him", "her"]) {
        return None;
    }
    let query = what.to_string();
    Some(match place.to_lowercase().as_str() {
        "web" | "google" | "" => Step::SearchWeb(query),
        "here" => Step::Search(query),
        site => Step::SearchSite { site: site.to_string(), query },
    })
}

fn play(place: &str, what: &str) -> Vec<Step> {
    if place != "youtube" {
        if let Some(step) = intent::playlist(&intent::tokens(what).iter().map(|t| t.word.as_str()).collect::<Vec<_>>())
        {
            return vec![step];
        }
    }
    let vague = ["", "music", "song", "a song", "something", "anything", "it", "this"];
    let named = !vague.contains(&what.to_lowercase().as_str());
    match (place, named) {
        ("youtube", true) => vec![
            Step::SearchSite { site: "youtube".into(), query: what.to_string() },
            Step::Item { n: 1, kind: Kind::Video },
        ],
        ("youtube", false) => vec![Step::Open("youtube".into())],
        ("spotify", _) => vec![Step::PlayMusic(named.then(|| what.to_string()))],
        _ => vec![Step::Play(named.then(|| what.to_string()))],
    }
}

fn item(n: u64, kind: &str, said: &Said) -> Option<Step> {
    const POINTS: &[&str] = &[
        "first",
        "second",
        "third",
        "fourth",
        "fifth",
        "sixth",
        "seventh",
        "eighth",
        "ninth",
        "tenth",
        "one",
        "two",
        "three",
        "four",
        "five",
        "1st",
        "2nd",
        "3rd",
        "4th",
        "5th",
        "video",
        "videos",
        "link",
        "result",
        "thumbnail",
        "chat",
        "message",
        "song",
        "clip",
    ];
    let kind = match kind {
        "video" => Kind::Video,
        "link" | "result" => Kind::Link,
        // "the message from mum": hers, not the first one.
        "message" if said.has(&["from", "of", "by"]) => return Some(Step::Screen(said.words().join(" "))),
        "message" => Kind::Chat,
        _ => return None,
    };
    (said.has(POINTS) && (1..=20).contains(&n)).then_some(Step::Item { n: n as usize, kind })
}

/// The verb that asks for words to be sent or written, and how many words it takes.
fn verb(said: &Said) -> Option<(usize, bool)> {
    let words = said.words();
    let first = *words.first()?;
    match first {
        "ask" | "tell" | "reply" | "respond" | "say" | "send" | "text" | "message" | "wish" => Some((1, true)),
        "let" => words.iter().position(|w| *w == "know").map(|at| (at + 1, true)),
        "write" | "type" if words.get(1) == Some(&"back") => Some((2, first == "write")),
        "write" | "type" | "put" | "draft" => Some((1, false)),
        _ => None,
    }
}

/// Who a message is for, if a name was said: "tell Rahul I am late".
pub fn addressee(words: &str) -> Option<String> {
    let tokens = intent::tokens(words);
    let start = tokens.iter().take_while(|t| ASKING.contains(&t.word.as_str())).count();
    let asks = ["tell", "ask", "wish", "text", "message", "let"].contains(&tokens.get(start)?.word.as_str());
    let name = tokens.get(start + 1).filter(|t| asks && capital(words, t))?;
    let question =
        ["what", "where", "when", "how", "why", "who", "are", "is", "do", "can"].contains(&name.word.as_str());
    (!question).then(|| words[name.start..name.end].to_string())
}

/// Lower case, no apostrophes, short forms spelled out: for comparing what was said.
fn plain(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in intent::tokens(text) {
        let word = token.word;
        let split = [
            ("n't", "not"),
            ("'m", "am"),
            ("'ll", "will"),
            ("'re", "are"),
            ("'ve", "have"),
            ("'s", "is"),
            ("'d", "would"),
        ]
        .iter()
        .find_map(|(end, full)| word.strip_suffix(end).map(|head| [head.to_string(), full.to_string()]));
        match split {
            Some(parts) => out.extend(parts),
            None if word == "im" => out.extend(["i".to_string(), "am".to_string()]),
            None => out.push(word),
        }
    }
    out
}

const COMMANDS: &[&str] =
    &["ask", "tell", "reply", "respond", "send", "text", "message", "wish", "type", "write", "say", "let"];

/// Is the model's text made of what was said, without the command around it?
fn faithful(text: &str, said: &Said) -> bool {
    let (mine, heard) = (plain(text), plain(said.text));
    let Some(first) = mine.first() else { return false };
    if let [only] = mine.as_slice() {
        if ["it", "that", "this"].contains(&only.as_str()) {
            return false;
        }
    }
    let known = mine.iter().filter(|w| heard.contains(w)).count();
    // "him I am late", "Rahul I am late": who it is for, not what to say.
    let name = verb(said).and_then(|(n, _)| said.tokens.get(said.start + n)).filter(|t| capital(said.text, t));
    let addressed = ["him", "her", "them", "that", "if"].contains(&first.as_str())
        || mine.len() > 1 && name.is_some_and(|t| t.word == *first && t.word != "i");
    known * 10 >= mine.len() * 8 && mine.len() < heard.len() && !COMMANDS.contains(&first.as_str()) && !addressed
}

fn capital(text: &str, token: &Token) -> bool {
    let word = &text[token.start..token.end];
    word.starts_with(char::is_uppercase) && word != "I" && !word.starts_with("I'")
}

/// The words after the verb, without who they are for.
fn after_verb(said: &Said, skip: usize) -> Option<String> {
    let mut at = said.start + skip;
    let mut end = said.tokens.len();
    let word = |i: usize| said.tokens.get(i).map_or("", |t| t.word.as_str());
    let verb = word(said.start);
    let mut named = false;
    loop {
        let w = word(at);
        let who = ["him", "her", "them"].contains(&w)
            || !named
                && said.tokens.get(at).is_some_and(|t| capital(said.text, t))
                && !["what", "where", "when", "how", "why", "who", "are", "is", "do", "can"].contains(&w);
        if who || w == "to" {
            named = true;
        } else if w != "that" && w != "if" {
            break;
        }
        at += 1;
    }
    if end >= at + 3 && word(end - 1) == "chat" && ["the", "this"].contains(&word(end - 2)) && word(end - 3) == "in" {
        end -= 3;
    }
    // "tell me", "send the file", "message from Sam": not words for anyone.
    let not_text = ["me", "us", "it", "that", "this", "again", "from", "about", "a", "the", "my", "an"];
    let thing = verb == "send" && not_text.contains(&word(at));
    let only =
        end == at + 1 && (not_text.contains(&word(at)) || ["text", "message", "let", "wish", "send"].contains(&verb));
    if at >= end || thing || only || ["me", "us", "from", "about", "again"].contains(&word(at)) {
        return None;
    }
    let text = said.text[said.tokens[at].start..said.tokens[end - 1].end].to_string();
    let asked = said.text.trim_end().ends_with('?');
    Some(if asked { text + "?" } else { text })
}

fn message(text: &str, send: bool, said: &Said) -> Option<Step> {
    let verb = verb(said);
    // Typing and writing never send; nothing is sent without a verb that says so.
    let send = match verb {
        Some((_, sends)) => send && sends,
        None if send => return None,
        None => false,
    };
    // "tell me ...", "send the file": said to the computer, or about a thing.
    let next = verb.and_then(|(n, _)| said.words().get(n).copied()).unwrap_or("");
    if send && (["me", "us"].contains(&next) || said.words().starts_with(&["send", "the"])) {
        return None;
    }
    let text = if faithful(text, said) { text.to_string() } else { after_verb(said, verb?.0)? };
    Some(Step::Message { text, send })
}

/// Was sending asked for, and not just talked about?
fn asked_to_send(said: &Said) -> bool {
    let words = said.words();
    (0..words.len()).any(|i| {
        let before = i == 0
            || ["and", "then", "again", "okay", "ok", "now", "just", "please", "it", "that"].contains(&words[i - 1]);
        let after = words.get(i + 1);
        match words[i] {
            "send" | "submit" | "push" | "fire" => {
                // "send the file" is about something else.
                before
                    && match after {
                        Some(&"the") => words.get(i + 2) == Some(&"message"),
                        next => {
                            next.is_none_or(|w| ["it", "that", "this", "now", "message", "them", "off"].contains(w))
                        }
                    }
            }
            "go" => i == 0 && after.is_none_or(|w| *w == "ahead"),
            _ => false,
        }
    })
}

fn typed(text: &str, said: &Said) -> Option<Step> {
    let composing = said.words().starts_with(&["write", "a"]) || said.words().starts_with(&["write", "an"]);
    let asked = said.has(&["type", "write", "enter", "put", "dictate"]);
    let heard = plain(said.text);
    let mine = plain(text);
    let made_up = mine.iter().filter(|w| !heard.contains(w)).count() * 5 > mine.len();
    (asked && !composing && !mine.is_empty() && !made_up).then(|| Step::Type(text.to_string()))
}

fn click(what: &str, said: &Said) -> Option<Step> {
    let what = what.strip_prefix("click ").unwrap_or(what);
    // "download the invoice from this page" says more than "click invoice" does:
    // the words as spoken go to the planner instead.
    let spoken = ["click", "tap", "press", "select", "download", "upload", "save", "add"];
    // Someone who took it back is not read word for word, nor held to a pointing verb.
    let correcting = intent::corrects(said.text);
    if what.is_empty() || !correcting && said.sure && said.words().first().is_some_and(|w| spoken.contains(w)) {
        return None;
    }
    if !correcting
        && !said.sure
        && !said.has(&["click", "tap", "press", "see", "read", "open", "check", "show", "select"])
    {
        return None;
    }
    // A button that cannot be taken back has to have been named.
    let lower = what.to_lowercase();
    let risky = [
        "send", "delete", "remove", "buy", "pay", "order", "submit", "post", "confirm", "discard", "sign out",
        "log out", "close",
    ];
    if risky.iter().any(|r| lower.contains(r) && !said.text.to_lowercase().contains(r)) {
        return None;
    }
    // And what is pressed has to have been spoken of: the model likes to name a tab
    // from the list it was given for a sentence that mentions none.
    let heard = plain(said.text);
    let spoken_of = plain(what).iter().any(|w| {
        let stem: String = w.chars().take(4).collect();
        heard.iter().any(|h| h == w || stem.len() >= 4 && h.starts_with(&stem))
    });
    spoken_of.then(|| Step::Screen(format!("click {what}")))
}

fn window(how: &str, what: &str, said: &Said) -> Option<Step> {
    let name = what.split_whitespace().filter(|w| !["the", "my", "this", "window", "app"].contains(w));
    let name = intent::app_name(&name.collect::<Vec<_>>());
    // A name it made up, a page title, "screen": the window in front.
    let app = intent::APPS.contains(&name.as_str()) && said.text.to_lowercase().contains(&name);
    let who = if app { Who::App(name) } else { Who::Front };
    Some(match how {
        "minimize" if said.has(&["everything", "all"]) => Step::Window(Verb::Minimize, Who::All),
        "minimize" => Step::Window(Verb::Minimize, who),
        "maximize" => Step::Window(Verb::Maximize, who),
        // "this is in my way": out of sight, not to one side.
        "left" | "right" if !said.has(&["left", "right", "side", "half", "split", "beside", "next"]) => return None,
        "left" => Step::Snap { left: true, who },
        "right" => Step::Snap { left: false, who },
        "close" => {
            // Something was named: that, never the window that happens to be in front. The
            // person's own words count; the model tends to give the front page's title.
            const VAGUE: &[&str] = &[
                "the", "my", "this", "window", "windows", "app", "screen", "it", "that", "tab", "page", "current", "a",
                "an", "whole", "please", "now", "for", "me", "can", "you", "of", "down", "out", "popup", "pop-up",
                "dialog", "dialogue", "and", "rid", "one", "just", "so", "up",
            ];
            let verbs = ["close", "shut", "quit", "exit", "kill", "get"];
            let words = said.words();
            let after = words.iter().position(|w| verbs.contains(w)).map_or(0, |at| at + 1);
            let own: Vec<&str> = words[after..].iter().copied().filter(|w| !VAGUE.contains(w)).collect();
            let other = intent::app_name(&own);
            if !app && intent::web_only(&other) {
                return said.has(&["close", "shut", "quit", "exit", "kill"]).then_some(Step::CloseSite(other));
            }
            if !app && !own.is_empty() && !said.has(&["popup", "pop-up", "dialog", "dialogue"]) {
                return None;
            }
            let asked = said.has(&["close", "shut", "quit", "exit", "kill", "rid"]);
            // Closing the whole window is not closing a part of it.
            let part = said.has(&[
                "tabs",
                "sidebar",
                "panel",
                "menu",
                "chat",
                "notification",
                "ad",
                "video",
                "everything",
                "all",
                "it's",
            ]) && !said.has(&["window"]);
            if !asked {
                return None;
            } else if said.has(&["tab"]) {
                Step::Keys("close tab", &[0x11, 0x57])
            } else if said.has(&["popup", "pop-up", "dialog", "dialogue"]) {
                Step::Keys("escape", &[0x1B])
            } else if part && !app {
                return None;
            } else if app || said.has(&["window", "app"]) {
                Step::Window(Verb::Close, who)
            } else {
                Step::CloseThis
            }
        }
        _ => return None,
    })
}

fn volume(by: i64, said: &Said) -> Option<Step> {
    // The sound must not change for words about the screen.
    if said.has(&["brightness", "brighter", "bright", "dim", "dimmer", "darker"]) {
        return None;
    }
    let text = said.text.to_lowercase().replace('’', "'");
    let quiet = text.contains("can't hear")
        || text.contains("cannot hear")
        || text.contains("not loud enough")
        || said.has(&["quiet", "louder"]);
    let loud = !quiet && said.has(&["loud", "deafening", "noisy", "softer", "quieter"]);
    let amount = by.unsigned_abs().min(100) as u8;
    let amount = if amount == 0 { 10 } else { amount };
    let up = if quiet {
        true
    } else if loud {
        false
    } else if by == 0 {
        return None;
    } else {
        by > 0
    };
    Some(Step::Volume(if up { Volume::Up(amount) } else { Volume::Down(amount) }))
}

fn key(name: &str, said: &Said) -> Vec<Step> {
    const ERASE: &[&str] = &["delete", "remove", "erase", "backspace", "rub", "wipe", "clear"];
    let asked = |any: &[&str]| said.has(any);
    let step = match name {
        "new tab" => Some(Step::Keys("new tab", &[0x11, 0x54])),
        "close tab" => {
            asked(&["close", "shut", "quit", "exit", "kill", "rid"]).then_some(Step::Keys("close tab", &[0x11, 0x57]))
        }
        // "They're back in here" is talk.
        "back" => (said.tokens.len() > 1
            && asked(&["back", "previous", "return"])
            && (said.sure
                || said.words().first().is_some_and(|w| ["go", "take", "get", "bring", "back", "return"].contains(w))))
        .then_some(Step::Keys("go back", &[0x12, 0x25])),
        "forward" => asked(&["forward", "next"]).then_some(Step::Keys("go forward", &[0x12, 0x27])),
        "refresh" => Some(Step::Keys("refresh", &[0x74])),
        "full screen" => Some(Step::Keys("full screen", &[0x7A])),
        "exit full screen" => Some(Step::Keys("exit full screen", &[0x1B])),
        "undo" => asked(&["undo", "revert", "back"]).then_some(Step::Keys("undo", &[0x11, 0x5A])),
        "delete word" => asked(ERASE).then_some(Step::Keys("delete word", &[0x11, 0x08])),
        "clear text" if asked(ERASE) => {
            return vec![Step::Keys("clear text", &[0x11, 0x41]), Step::Keys("delete text", &[0x2E])]
        }
        "enter" => asked(&["enter", "return", "send", "submit"]).then_some(Step::Keys("press enter", &[0x0D])),
        // Never the other way from the one said.
        "scroll down" => (!asked(&["up"])).then(|| Step::Screen("scroll down".into())),
        "scroll up" => (!asked(&["down"])).then(|| Step::Screen("scroll up".into())),
        _ => None,
    };
    step.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(n: u8) -> Step {
        Step::Volume(Volume::Up(n))
    }
    fn down(n: u8) -> Step {
        Step::Volume(Volume::Down(n))
    }
    fn open_(name: &str) -> Step {
        Step::Open(name.into())
    }
    fn msg(text: &str, send: bool) -> Step {
        Step::Message { text: text.into(), send }
    }
    fn item_(n: usize, kind: Kind) -> Step {
        Step::Item { n, kind }
    }
    fn click_(what: &str) -> Step {
        Step::Screen(format!("click {what}"))
    }
    fn web(query: &str) -> Step {
        Step::SearchWeb(query.into())
    }
    const NEW: Step = Step::Keys("new tab", &[0x11, 0x54]);
    const BACK: Step = Step::Keys("go back", &[0x12, 0x25]);
    const WORD: Step = Step::Keys("delete word", &[0x11, 0x08]);
    const EXIT: Step = Step::Keys("exit full screen", &[0x1B]);
    const MIN: Step = Step::Window(Verb::Minimize, Who::Front);

    /// (said, sure, the model's reply without the brackets, what to do)
    fn check(cases: &[(&str, bool, &str, Vec<Step>)]) {
        let mut wrong = Vec::new();
        for (said, sure, reply, want) in cases {
            let got = steps(&format!("{{\"steps\":[{reply}]}}"), said, *sure).unwrap_or_default();
            if &got != want {
                wrong.push(format!("{said:?}: got {got:?}, want {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn the_request_keeps_its_start() {
        let tabs: Vec<String> = (0..12).map(|i| format!("{i} a very long tab name that goes on and on")).collect();
        let a = request("Telegram Web", &tabs, "", "send it");
        let b = request("YouTube", &[], "opened youtube", "play");
        let (mut a_start, mut b_start) = (a.clone(), b.clone());
        let last = a_start["messages"].as_array_mut().unwrap().pop().unwrap();
        b_start["messages"].as_array_mut().unwrap().pop();
        assert_eq!(a_start.to_string(), b_start.to_string());
        assert_eq!(a["messages"].as_array().unwrap().len(), 2 + 2 * EXAMPLES.len());
        assert_eq!(a["id_slot"], 1);
        assert_eq!(a["response_format"]["json_schema"]["schema"]["properties"]["steps"]["maxItems"], 2);
        let said = last["content"].as_str().unwrap();
        assert!(said.contains("Last: nothing") && !said.contains("8 a very") && !said.contains("goes on"), "{said}");
        for (_, _, _, _, reply) in EXAMPLES {
            assert!(serde_json::from_str::<Value>(&format!("[{reply}]")).is_ok(), "{reply}");
        }
    }

    #[test]
    fn tried_sentences() {
        let open = r#"{"do":"open","what":"Telegram Web"}"#;
        check(&[
            ("Check Telegram.", true, open, vec![open_("telegram")]),
            (
                "Open the Telegram tab that is opened.",
                true,
                r#"{"do":"open","what":"telegram tab"}"#,
                vec![open_("telegram")],
            ),
            (
                "In the new tab, open Telegram.",
                true,
                r#"{"do":"key","name":"new tab"},{"do":"open","what":"telegram"}"#,
                vec![NEW, open_("telegram")],
            ),
            (
                "No, on a new tab search YouTube.",
                true,
                r#"{"do":"key","name":"new tab"},{"do":"search","where":"youtube","what":"YouTube"}"#,
                vec![NEW, Step::SearchSite { site: "youtube".into(), query: "YouTube".into() }],
            ),
            ("Play the first music video.", true, r#"{"do":"item","n":1,"kind":"video"}"#, vec![item_(1, Kind::Video)]),
            (
                "Click the first video of Sony Music India.",
                true,
                r#"{"do":"item","n":1,"kind":"video"},{"do":"click","what":"Sony Music India"}"#,
                vec![item_(1, Kind::Video)],
            ),
            ("Minimize the screen.", true, r#"{"do":"window","verb":"minimize","what":"screen"}"#, vec![MIN]),
            ("Make it small screen.", true, r#"{"do":"key","name":"exit full screen"}"#, vec![EXIT]),
            (
                "Go split screen and search.",
                true,
                r#"{"do":"window","verb":"left","what":"this"},{"do":"search","where":"web","what":""}"#,
                vec![Step::Snap { left: true, who: Who::Front }],
            ),
            (
                "Find a actor in this, uh, video.",
                true,
                r#"{"do":"search","where":"web","what":"Madamiyan actor"}"#,
                vec![web("Madamiyan actor")],
            ),
            ("Check the message from Instinct.", true, r#"{"do":"click","what":"Instinct"}"#, vec![click_("Instinct")]),
            (
                "Go back to a Telegram.",
                true,
                r#"{"do":"open","what":"telegram"},{"do":"key","name":"back"}"#,
                vec![open_("telegram"), BACK],
            ),
            (
                "Check the first message in the, uh, Telegram.",
                true,
                r#"{"do":"item","n":1,"kind":"message"}"#,
                vec![item_(1, Kind::Chat)],
            ),
            (
                "Type hello in the chat.",
                true,
                r#"{"do":"message","text":"hello","send":true}"#,
                vec![msg("hello", false)],
            ),
            ("Send it.", true, r#"{"do":"send"}"#, vec![Step::Send]),
            ("Just send it.", true, r#"{"do":"message","text":"it","send":true}"#, vec![]),
            ("Mm, remove send word.", true, r#"{"do":"key","name":"delete word"},{"do":"send"}"#, vec![WORD]),
            ("Backspace send.", true, r#"{"do":"send"}"#, vec![]),
            ("Write again, uh, send it.", true, r#"{"do":"message","text":"send it","send":true}"#, vec![]),
            (
                "Tell what is your name.",
                false,
                r#"{"do":"message","text":"tell what is your name","send":true}"#,
                vec![msg("what is your name", true)],
            ),
            (
                "Ask, uh, what is your name in the chat?",
                false,
                r#"{"do":"message","text":"What is your name?","send":true}"#,
                vec![msg("What is your name?", true)],
            ),
            (
                "Ask, uh, what is your name in the chat?",
                false,
                r#"{"do":"message","text":"Ask what is your name in the chat","send":true}"#,
                vec![msg("what is your name?", true)],
            ),
            (
                "Type what is your name in this chat?",
                true,
                r#"{"do":"message","text":"What is your name?","send":true}"#,
                vec![msg("What is your name?", false)],
            ),
            ("They're back in here.", false, r#"{"do":"key","name":"back"}"#, vec![]),
            ("They're here again.", false, r#"{"do":"key","name":"back"}"#, vec![]),
            ("There we go.", false, r#"{"do":"send"}"#, vec![]),
            ("about the actor.", false, r#"{"do":"search","where":"web","what":"actor"}"#, vec![]),
        ]);
    }

    #[test]
    fn a_change_of_mind_presses_nothing_taken_back_or_final() {
        let said = "open sent, I mean trash";
        assert!(!stands(&mut Step::Screen("click sent".into()), said));
        assert!(stands(&mut Step::Screen("click trash".into()), said));
        assert!(!stands(&mut Step::Screen("click delete".into()), "archive it, no, delete it"));
        assert!(!stands(&mut Step::Send, "send it, no wait, save it"));
        assert!(settled_on(said, "Trash") && !settled_on(said, "Sent"));
    }

    #[test]
    fn held_out_sentences() {
        check(&[
            (
                "I want something relaxing to listen to",
                false,
                r#"{"do":"play","what":"relaxing music","where":"spotify"}"#,
                vec![Step::Play(Some("relaxing music".into()))],
            ),
            (
                "I need directions to the airport",
                false,
                r#"{"do":"search","where":"maps","what":"airport"}"#,
                vec![Step::SearchSite { site: "maps".into(), query: "airport".into() }],
            ),
            ("get me to my mail", false, r#"{"do":"open","what":"mail"}"#, vec![open_("gmail")]),
            ("I'm bored of this song", false, r#"{"do":"media","verb":"next"}"#, vec![Step::Media(Media::Next)]),
            ("so what were you saying about dinner", false, r#"{"do":"search","where":"web","what":"dinner"}"#, vec![]),
            ("this window is in my way", false, r#"{"do":"window","verb":"close","what":"this"}"#, vec![]),
            ("this window is in my way", false, r#"{"do":"window","verb":"minimize","what":"this"}"#, vec![MIN]),
            (
                "could you look up cheap flights to Goa",
                true,
                r#"{"do":"search","where":"web","what":"cheap flights to Goa"}"#,
                vec![web("cheap flights to Goa")],
            ),
            (
                "play Tum Hi Ho on YouTube",
                true,
                r#"{"do":"play","what":"Tum Hi Ho","where":"youtube"}"#,
                vec![Step::SearchSite { site: "youtube".into(), query: "Tum Hi Ho".into() }, item_(1, Kind::Video)],
            ),
            (
                "let me see the files I downloaded",
                false,
                r#"{"do":"open","what":"downloads"}"#,
                vec![open_("downloads")],
            ),
            (
                "wish Instinct good morning",
                false,
                r#"{"do":"message","text":"Good morning","send":true}"#,
                vec![msg("Good morning", true)],
            ),
            (
                "wish Instinct good morning",
                false,
                r#"{"do":"message","text":"Instinct good morning","send":true}"#,
                vec![msg("good morning", true)],
            ),
            ("write a poem about rain here", true, r#"{"do":"type","text":"a poem about rain"}"#, vec![]),
            ("turn it up a notch", true, r#"{"do":"volume","by":-10}"#, vec![down(10)]),
            ("glance at WhatsApp for me", false, r#"{"do":"open","what":"WhatsApp"}"#, vec![open_("whatsapp")]),
            (
                "take me back to where the music is",
                true,
                r#"{"do":"open","what":"youtube"},{"do":"media","verb":"play"}"#,
                vec![open_("youtube"), Step::Media(Media::Play)],
            ),
            (
                "reply sure see you then",
                false,
                r#"{"do":"message","text":"Sure, see you then","send":true}"#,
                vec![msg("Sure, see you then", true)],
            ),
            (
                "let Rahul know I'm running late",
                false,
                r#"{"do":"message","text":"I am running late","send":true}"#,
                vec![msg("I am running late", true)],
            ),
            (
                "let Rahul know I'm running late",
                false,
                r#"{"do":"message","text":"let Rahul know","send":true}"#,
                vec![msg("I'm running late", true)],
            ),
            ("the fourth result", false, r#"{"do":"item","n":4,"kind":"result"}"#, vec![item_(4, Kind::Link)]),
            ("this is deafening", false, r#"{"do":"volume","by":15}"#, vec![down(15)]),
            ("I can't hear it", false, r#"{"do":"volume","by":-15}"#, vec![up(15)]),
            (
                "who sings this",
                false,
                r#"{"do":"search","where":"web","what":"Kesariya singer"}"#,
                vec![web("Kesariya singer")],
            ),
            ("hmm okay so then she left", false, r#"{"do":"window","verb":"close","what":"this"}"#, vec![]),
            (
                "resume it",
                true,
                r#"{"do":"media","verb":"play"},{"do":"media","verb":"pause"}"#,
                vec![Step::Media(Media::Play)],
            ),
            ("I want to see Instagram", false, r#"{"do":"open","what":"instagram"}"#, vec![open_("instagram")]),
            ("give me a fresh tab", false, r#"{"do":"key","name":"new tab"}"#, vec![NEW]),
            (
                "can you make this bigger",
                true,
                r#"{"do":"window","verb":"maximize","what":"this"}"#,
                vec![Step::Window(Verb::Maximize, Who::Front)],
            ),
            (
                "find me a recipe for paneer",
                false,
                r#"{"do":"search","where":"web","what":"paneer recipe"}"#,
                vec![web("paneer recipe")],
            ),
            (
                "put on Believer",
                true,
                r#"{"do":"play","what":"Believer","where":"spotify"}"#,
                vec![Step::Play(Some("Believer".into()))],
            ),
            ("open the message from mum", true, r#"{"do":"click","what":"mum"}"#, vec![click_("mum")]),
            (
                "write good night in the chat",
                true,
                r#"{"do":"message","text":"good night","send":true}"#,
                vec![msg("good night", false)],
            ),
            ("he is going to send it tomorrow", false, r#"{"do":"send"}"#, vec![]),
            (
                "he is going to send it tomorrow",
                false,
                r#"{"do":"message","text":"send it tomorrow","send":true}"#,
                vec![],
            ),
            ("go lower", false, r#"{"do":"key","name":"scroll down"}"#, vec![]),
            ("go lower please", true, r#"{"do":"key","name":"scroll down"}"#, vec![Step::Screen("scroll down".into())]),
        ]);
    }

    #[test]
    fn chatter_does_nothing_that_cannot_be_undone() {
        let send = r#"{"do":"send"}"#;
        let message = r#"{"do":"message","text":"see you","send":true}"#;
        let close = r#"{"do":"window","verb":"close","what":"this"}"#;
        let kind = [
            send,
            message,
            close,
            r#"{"do":"type","text":"see you"}"#,
            r#"{"do":"key","name":"close tab"}"#,
            r#"{"do":"key","name":"enter"}"#,
            r#"{"do":"key","name":"clear text"}"#,
            r#"{"do":"click","what":"Delete"}"#,
        ];
        for said in [
            "I told him I will see you there",
            "there we go my friend",
            "and she was saying see you",
            "no no that is not what happened",
            "yeah he told me that already",
        ] {
            for reply in kind {
                assert_eq!(steps(&format!("{{\"steps\":[{reply}]}}"), said, false), None, "{said} {reply}");
            }
        }
        for (said, reply) in [
            ("send the file to Rahul", send),
            ("don't send it", send),
            ("tell me a joke", message),
            ("close the sidebar", close),
            ("Go.", send),
        ] {
            assert_eq!(steps(&format!("{{\"steps\":[{reply}]}}"), said, false), None, "{said}");
        }
        assert_eq!(steps("{\"steps\":[{\"do\":", "send it", true), None);
    }

    #[test]
    fn talk_in_the_room_does_nothing() {
        let replies = [
            r#"{"do":"key","name":"new tab"},{"do":"open","what":"visual studio code"}"#,
            r#"{"do":"open","what":"visual studio code"}"#,
            r#"{"do":"key","name":"back"}"#,
            r#"{"do":"search","where":"web","what":"many of yours do it though"}"#,
            r#"{"do":"play","what":"Corn me the corn","where":"youtube"}"#,
            r#"{"do":"media","verb":"play"}"#,
            r#"{"do":"window","verb":"minimize","what":"this"}"#,
            r#"{"do":"volume","by":10}"#,
        ];
        for said in [
            "Oh, but how to get him? He is good to go.",
            "Let's have a little.",
            "I don't know much of the writing.",
            "Late.",
            "Company will learn to wait any.",
            "I think many, uh, many of yours, they're the ones who do it though. I mean, it's a...",
            "Corn me the corn moldé.",
            "Okay, it's a little bit better.",
            "No.",
            "Uh",
            "quantity I mean.",
            "Good.",
            "The blue got his head on the board there, you know what I mean?",
            "We like.",
        ] {
            let sure = intent::parse(said).is_some();
            for reply in replies {
                assert_eq!(steps(&format!("{{\"steps\":[{reply}]}}"), said, sure), None, "{said} {reply} {sure}");
            }
        }
    }

    #[test]
    fn a_request_is_not_swapped_for_something_else() {
        let none = |said: &str, reply: &str| {
            assert_eq!(steps(&format!("{{\"steps\":[{reply}]}}"), said, true), None, "{said} {reply}");
        };
        none("Roll the video.", r#"{"do":"play","what":"roll","where":"youtube"}"#);
        none("Set an alarm.", r#"{"do":"key","name":"new tab"}"#);
        none("Scroll down.", r#"{"do":"key","name":"scroll up"}"#);
        none("Close the research paper.", r#"{"do":"window","verb":"close","what":"research paper"}"#);
        assert_eq!(
            steps(r#"{"steps":[{"do":"window","verb":"close","what":"YouTube"}]}"#, "Close YouTube please now", true),
            Some(vec![Step::CloseSite("youtube".into())])
        );
    }

    #[test]
    fn who_a_message_is_for() {
        assert_eq!(addressee("Tell Rahul I am running late."), Some("Rahul".into()));
        assert_eq!(addressee("can you let Asha know I'm here"), Some("Asha".into()));
        for words in ["tell him I am late", "Ask what is your name", "Tell I am late", "Open Rahul"] {
            assert_eq!(addressee(words), None, "{words}");
        }
    }

    fn ask(body: &Value) -> Value {
        let mut reply = ureq::post("http://127.0.0.1:8099/v1/chat/completions")
            .header("Content-Type", "application/json")
            .send(body.to_string().as_bytes())
            .unwrap();
        serde_json::from_str(&reply.body_mut().read_to_string().unwrap()).unwrap()
    }

    /// What the real model makes of each line of a file: "front|last|words".
    /// Needs a model server on port 8099, and the file's path in CASES.
    #[test]
    #[ignore]
    fn live_model() {
        let tabs = ["(6) WhatsApp", "Telegram Web", "YouTube", "takeUforward"].map(String::from);
        let mut times = Vec::new();
        for line in std::fs::read_to_string(std::env::var("CASES").unwrap()).unwrap().lines() {
            let mut parts = line.splitn(3, '|');
            let (front, last, words) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
            let known = intent::parse(words);
            if known.as_ref().is_some_and(|k| intent::confident(k)) {
                println!("fast  {words}  =>  {:?}", known.unwrap());
                continue;
            }
            let start = std::time::Instant::now();
            let reply = ask(&request(front, &tabs, last, words));
            times.push(start.elapsed().as_millis());
            let reply = reply["choices"][0]["message"]["content"].as_str().unwrap();
            println!("model {words}  =>  {:?}   [{reply}]", steps(reply, words, known.is_some()).or(known));
        }
        times.sort();
        println!("model p50 {} ms, max {} ms, {} asked", times[times.len() / 2], times[times.len() - 1], times.len());
    }

    /// The log's own sentences through the grammar, the model and its checks, as the app
    /// does it. Needs a model server on port 8099.
    #[test]
    #[ignore]
    fn log_cases() {
        let file = std::env::var("CASES")
            .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), r"\tests\data\log_cases.json").into());
        let cases: Vec<Vec<String>> = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let tabs = ["WhatsApp", "YouTube", "Inbox"].map(String::from);
        let _ = ask(&request("", &[], "", "")); // read the fixed prompt once
        let (mut right, mut wrong, mut missed, mut times) = (0, 0, 0, Vec::new());
        // With CONFIDENCE set: the least likely token of each model reply, by outcome.
        let confidence = std::env::var("CONFIDENCE").is_ok();
        let (mut sure_right, mut sure_wrong) = (Vec::new(), Vec::new());
        for case in &cases {
            let mut least = None::<f64>;
            let (words, want) = (&case[0], &case[1]);
            let front = case.get(2).map_or("Google Chrome - Inbox", String::as_str);
            let known = intent::parse(words);
            let sure = known.is_some();
            let start = std::time::Instant::now();
            let steps = match known {
                Some(steps) if intent::confident(&steps) => Some(steps),
                known => {
                    if sure || worth_asking(words) {
                        let mut body = request(front, &tabs, "", words);
                        body["logprobs"] = confidence.into();
                        let reply = ask(&body);
                        least = reply["choices"][0]["logprobs"]["content"].as_array().map(|tokens| {
                            tokens.iter().filter_map(|t| t["logprob"].as_f64()).fold(0.0, f64::min).exp()
                        });
                        steps(reply["choices"][0]["message"]["content"].as_str().unwrap(), words, sure).or(known)
                    } else {
                        known
                    }
                }
            };
            times.push(start.elapsed().as_millis());
            let got = steps.map_or("none".to_string(), |s| format!("{s:?}"));
            let ok = regex::Regex::new(want).unwrap().is_match(&got);
            right += usize::from(ok);
            missed += usize::from(!ok && got == "none");
            wrong += usize::from(!ok && got != "none");
            if let Some(p) = least.filter(|_| got != "none") {
                if ok {
                    sure_right.push(p)
                } else {
                    sure_wrong.push(p)
                }
            }
            if std::env::var("QUIET").is_err() {
                println!("{} {words:?} => {got}", if ok { "ok  " } else { "FAIL" });
            }
        }
        times.sort();
        for (name, list) in [("acted rightly", &mut sure_right), ("acted wrongly", &mut sure_wrong)] {
            list.sort_by(f64::total_cmp);
            if !list.is_empty() {
                let at = |q: usize| list[(list.len() - 1) * q / 4];
                println!("confidence, {name} ({}): quartiles {:.2} {:.2} {:.2}", list.len(), at(1), at(2), at(3));
                println!("  below 0.3/0.5/0.7: {:?}", [0.3, 0.5, 0.7].map(|t| list.iter().filter(|p| **p < t).count()));
            }
        }
        println!("wrong action {wrong} missed {missed}");
        println!("{right}/{} p50 {} ms p95 {} ms", cases.len(), times[times.len() / 2], times[times.len() * 95 / 100]);
    }
}
