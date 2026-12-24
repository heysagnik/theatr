//! What the person means, before any look at the screen. Pure: words in, steps out.

#[derive(Clone, Debug, PartialEq)]
pub enum Volume {
    Up(u8), // percentage points
    Down(u8),
    Set(u8), // 0-100
    Mute,
    Unmute,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Media {
    Play,
    Pause,
    /// "the music": not the video that also plays.
    PauseMusic,
    PauseSpotify,
    Next,
    Previous,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verb {
    Close,
    Minimize,
    Maximize,
    Restore,
    Focus,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Who {
    Front,       // "minimize", "close it", "this window"
    All,         // "minimize everything", "show the desktop"
    App(String), // "browser", "file explorer", "chrome": lower case, no filler
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Video,
    Link, // also a search result
    Chat, // a conversation in a list of them
    Song,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Which {
    Nth(usize), // "the first playlist"
    Named(String),
}

/// "the playlist that was playing before", "the first playlist", "my chill playlist".
/// `None` if the words are not about playing a playlist.
pub(crate) fn playlist(said: &[&str]) -> Option<Step> {
    let rest = match said {
        ["play" | "start" | "resume" | "continue", rest @ ..] | ["put", "on", rest @ ..] => rest,
        ["open" | "launch" | "go" | "show" | "search" | "find" | "create" | "make" | "delete" | "add" | "click", ..] => {
            return None
        }
        _ => said,
    };
    if !rest.iter().any(|w| ["playlist", "playlists"].contains(w)) {
        return None;
    }
    if ["youtube", "video", "videos"].iter().any(|w| rest.contains(w)) {
        return None;
    }
    let nth = rest.iter().find_map(|w| match *w {
        "first" | "1st" => Some(1),
        "second" | "2nd" => Some(2),
        "third" | "3rd" => Some(3),
        _ => None,
    });
    if let Some(n) = nth {
        return Some(Step::Playlist(Which::Nth(n)));
    }
    // What is left of "the playlist that was playing before" is nothing.
    const EMPTY: &[&str] = &[
        "playlist",
        "playlists",
        "the",
        "a",
        "an",
        "my",
        "that",
        "this",
        "some",
        "me",
        "one",
        "on",
        "in",
        "from",
        "spotify",
        "was",
        "were",
        "is",
        "been",
        "had",
        "have",
        "i",
        "we",
        "playing",
        "played",
        "listening",
        "listened",
        "to",
        "before",
        "earlier",
        "previous",
        "previously",
        "last",
        "recent",
        "recently",
        "current",
        "same",
        "again",
        "called",
        "named",
        "of",
        "for",
        "please",
        "music",
    ];
    let name: Vec<&str> = rest.iter().copied().filter(|w| !EMPTY.contains(w)).collect();
    Some(match name.is_empty() {
        true => Step::Play(None),
        false => Step::Playlist(Which::Named(name.join(" "))),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Volume(Volume),
    /// The screen's brightness, by the same steps as the volume.
    Brightness(Volume),
    /// The track that is already loaded, in whatever is playing.
    Media(Media),
    /// Play on Spotify: only when Spotify was said.
    PlayMusic(Option<String>),
    /// Close the pop-up or dialog, and see that it has gone.
    Dismiss,
    /// Play something: what is on screen, the player in front, or else YouTube.
    Play(Option<String>),
    /// The sound of the video on the page, or of the browser's tab.
    Sound {
        on: bool,
        tab: bool,
    },
    /// The tab showing a site, never the whole window.
    CloseSite(String),
    /// A tab by its place: 1 is the first, -1 the last, 0 the one named "New tab".
    Tab {
        at: i32,
        close: bool,
    },
    /// "close this": the tab in front, or a window that has no tabs.
    CloseThis,
    /// Writing, research, timers, notes and the like.
    Assist(crate::assistant::Task),
    /// Reads the text of what is in front, to sum it up or answer from it.
    Digest(crate::digest::Wanted),
    /// A question about what is in front, answered from a picture of it.
    Ask(String),
    /// A Spotify playlist, by place or by name.
    Playlist(Which),
    /// An app, a website or "browser", by name; lower case, no filler.
    Open(String),
    /// "open it", "double click": what is selected in File Explorer.
    OpenSelected,
    /// Two windows side by side, left then right: "" is the one in front. None named: the
    /// one in front and the one before it.
    Split(Vec<String>),
    /// "create a folder called x": an ending of "" is a folder.
    Create {
        name: Option<String>,
        ending: &'static str,
        place: Option<crate::app_win::Known>,
    },
    /// "edit the notes file"
    EditFile(String),
    /// "copy the notes file": the item of that name in the folder in front.
    CopyFile {
        name: String,
        cut: bool,
    },
    /// A part of an app or something it does: "VS Code settings", "new slide". No app: the
    /// one in front. `said` is what to look for on screen where the app is not known.
    Feature {
        app: String,
        what: String,
        said: String,
    },
    /// Looks through the menus of the app in front to learn what it can do; then does what
    /// was said, if anything was.
    Explore(Option<String>),
    /// A command, from the menu it was learned to be in.
    Menu {
        menu: &'static str,
        item: &'static str,
    },
    /// A page of the site in front, by the address its own link gave.
    Visit {
        name: &'static str,
        url: &'static str,
    },
    /// "search for x": the window's own search box if it has one, else the web.
    Search(String),
    /// "google x", "search the web for x": always the web.
    SearchWeb(String),
    Window(Verb, Who),
    /// A keyboard shortcut, by what it does (virtual key codes).
    Keys(&'static str, &'static [u16]),
    /// "backspace": this many whole words before the cursor.
    Backspace(u8),
    /// Something on screen; the planner works it out from these words.
    Screen(String),
    /// Search inside a well-known site: "search youtube for x", "find x on amazon".
    SearchSite {
        site: String,
        query: String,
    },
    /// Dictation: "type hello" into the box that has the keyboard, else the planner finds one.
    Type(String),
    /// "scratch that": takes back what was dictated last.
    Unwrite,
    /// The last word or sentence of what was typed, and of nothing else.
    Trim {
        sentence: bool,
    },
    /// "start dictation": everything said is typed until "stop dictation".
    Dictate(bool),
    /// "play the first video", "open the third chat": counted from the top, 1 is the first.
    Item {
        n: usize,
        kind: Kind,
    },
    /// "open the first mail", "open the mail from Sam": the `n`th row of the mail list
    /// that says all of `about`.
    Mail {
        n: usize,
        about: String,
    },
    /// Selects all the text of the mail that is open, ready to be copied.
    SelectMail,
    /// Words for whoever is in the open chat, sent only if `send`.
    Message {
        text: String,
        send: bool,
    },
    /// "send it": what is already in the message box.
    Send,
    /// "snap this to the left"
    Snap {
        left: bool,
        who: Who,
    },
    /// "take a screenshot"
    Screenshot,
    /// "lock the screen / my computer"
    Lock,
}

/// `None`: not something to act on (filler, thinking aloud).
/// Otherwise one or more steps, in order. Anything unsure is a `Screen` step.
pub fn parse(words: &str) -> Option<Vec<Step>> {
    let tokens = tokens(words);
    if let Some(step) = split(strip_leads(&words_of(&tokens))) {
        return Some(vec![step]);
    }
    let mut steps = Vec::new();
    // "In a new tab, open x": the tab first, then whatever follows.
    let all = words_of(&tokens);
    let said = strip_leads(&all);
    let phrase = new_tab_phrase(said).filter(|&n| said.len() > n);
    let tabbed = phrase.map_or(0, |n| all.len() - said.len() + n);
    let tokens = &tokens[tabbed..];
    let mut from = 0;
    for at in 1..tokens.len() {
        if at > from && splits(tokens, from, at) {
            steps.extend(clause(words, &tokens[from..at]));
            from = at;
        }
    }
    steps.extend(clause(words, &tokens[from..]));
    if tabbed > 0 && !steps.is_empty() {
        steps.insert(0, NEW_TAB);
    }
    let steps = tidy(steps);
    (!steps.is_empty()).then_some(steps)
}

/// The words without "Theatr," in front of them, for those who still call it by name.
/// The word stays where it is talked about: "theater tickets", "the theater is closed".
pub fn unnamed(words: &str) -> &str {
    const NAMES: [&str; 6] = ["theatr", "theater", "theatre", "theator", "theatar", "thiatr"];
    const VERBS: [&str; 30] = [
        "open", "click", "close", "play", "pause", "scroll", "type", "search", "mute", "unmute", "take", "minimize",
        "minimise", "maximize", "go", "press", "show", "turn", "set", "volume", "stop", "start", "write", "read",
        "what", "remind", "lock", "switch", "find", "please",
    ];
    let words = words.trim();
    let bare = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let mut rest = words;
    let mut greeted = false;
    loop {
        let (first, after) = rest.split_once([' ', ',']).unwrap_or((rest, ""));
        let after = after.trim_start_matches([' ', ',', '.']);
        let word = bare(first);
        if ["hey", "hi", "ok", "okay"].contains(&word.as_str()) {
            (rest, greeted) = (after, true);
            continue;
        }
        if !NAMES.contains(&word.as_str()) {
            return words;
        }
        let next = bare(after.split([' ', ',']).next().unwrap_or(""));
        let marked = greeted || rest[first.len()..].starts_with([',', '.']) || first.ends_with(['.', '!']);
        return if after.is_empty() || marked || VERBS.contains(&next.as_str()) { after } else { words };
    }
}

/// "No", "don't close it", "no, stop": calls off what is about to happen, and asks for
/// nothing else.
pub fn refuses(words: &str) -> bool {
    let line = words.to_lowercase().replace(['\'', '’'], "").replace("do not", "dont");
    let all: Vec<&str> = line
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !FILLER.contains(w) && !["hey", "okay", "ok"].contains(w))
        .collect();
    const NO: &[&str] = &["no", "nope", "dont", "stop", "cancel", "wait"];
    const REST: &[&str] = &["it", "that", "this", "them", "do", "close", "closing", "not", "now", "all", "i", "said"];
    if !all.iter().any(|w| NO.contains(w)) {
        return false;
    }
    if all.iter().all(|w| NO.contains(w) || REST.contains(w)) {
        // "No, close it", "close all, no wait".
        let last_no = all.iter().rposition(|w| NO.contains(w)).unwrap_or(0);
        return !all[last_no + 1..].contains(&"close") || all[last_no] == "dont";
    }
    let start = all.iter().take_while(|w| ["no", "nope", "wait", "stop"].contains(w)).count();
    match &all[start..] {
        ["dont", "close" | "open" | "click" | "play" | "delete" | "send" | "press" | "do" | "touch", rest @ ..] => {
            rest.len() <= 5 && !rest.iter().any(|w| VERBS.contains(w) && !NO.contains(w))
        }
        _ => false,
    }
}

fn words_only(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && !FILLER.contains(w)).collect()
}

/// The words ask for a state that this control already shows, so pressing it would undo
/// it: what to say instead. A switch reads "on"/"off", a part that opens
/// "expanded"/"collapsed"; anything else is pressed as asked.
pub fn already(words: &str, name: &str, state: &str) -> Option<String> {
    let line = words.to_lowercase();
    let all = words_only(&line);
    let line = format!(" {} ", all.join(" "));
    let asks = |ways: &[&str]| ways.iter().any(|w| line.contains(&format!(" {w} ")));
    let split = |verb: &str| all.iter().position(|w| *w == verb).is_some_and(|at| all[at + 1..].contains(&"on"));
    let split_off = |verb: &str| all.iter().position(|w| *w == verb).is_some_and(|at| all[at + 1..].contains(&"off"));
    let want = if asks(&["turn off", "switch off", "disable", "uncheck", "untick"]) || split_off("turn") {
        "off"
    } else if asks(&["turn on", "switch on", "enable", "check", "tick"]) || split("turn") {
        "on"
    } else if asks(&["collapse"]) {
        "collapsed"
    } else if asks(&["expand"]) {
        "expanded"
    } else {
        return None;
    };
    (state == want).then(|| format!("{name} is already {want}"))
}

/// "Wait", "hold on": stop for now, more is coming.
pub fn asks_to_wait(words: &str) -> bool {
    let line = words.to_lowercase();
    let line = words_only(&line).join(" ");
    ["wait", "hold on", "hang on", "one second", "one moment", "wait a second", "wait a moment", "wait wait"]
        .contains(&line.as_str())
}

/// "Go on": carry on with what was held.
pub fn goes_on(words: &str) -> bool {
    let line = words.to_lowercase();
    let line = words_only(&line).join(" ");
    ["go on", "carry on", "continue", "resume", "go ahead", "keep going", "proceed", "continue it"]
        .contains(&line.as_str())
}

/// What was held and what was said next, as one request, when the words only make sense
/// as a change to it: "no, the second one", "actually on youtube".
pub fn redirected(held: &str, words: &str) -> Option<String> {
    let line = words.to_lowercase();
    let all: Vec<&str> = line.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect();
    let rest: &[&str] = match all.as_slice() {
        ["no" | "nope" | "actually" | "instead", rest @ ..] => rest,
        ["i", "meant" | "mean", rest @ ..] => rest,
        ["not", ..] | ["the", ..] => &all,
        _ => return None,
    };
    // A whole new order stands on its own, and "no, don't" only refuses.
    const ORDERS: [&str; 16] = [
        "open", "click", "close", "play", "pause", "scroll", "type", "search", "go", "press", "show", "turn", "set",
        "start", "stop", "switch",
    ];
    if rest.is_empty() || refuses(words) || ORDERS.contains(&rest[0]) {
        return None;
    }
    Some(format!("{}, no, {}", held.trim().trim_end_matches(['.', '!', '?']), rest.join(" ")))
}

/// "open x", "double click x": x is to be opened, where "click x" and "select x" only pick it.
pub fn opens(words: &str) -> bool {
    let line = words.to_lowercase();
    let all = words_only(&line);
    matches!(strip_leads(&all), ["open", _, ..] | ["double", "click" | "tap", ..] | ["go", "into" | "inside", ..])
}

/// "double click to open the x" as the search for a thing on screen reads it: "open the x".
pub fn undoubled(words: &str) -> String {
    let line = words.to_lowercase();
    let all = words_only(&line);
    match strip_leads(&all) {
        ["double", "click" | "tap", "to", "open", rest @ ..]
        | ["double", "click" | "tap", "on", rest @ ..]
        | ["double", "click" | "tap", rest @ ..]
        | ["go", "into" | "inside", rest @ ..]
            if !rest.is_empty() =>
        {
            format!("open {}", rest.join(" "))
        }
        _ => words.to_string(),
    }
}

/// Did the person correct themselves part way? The grammar would act on the wrong half,
/// so the model reads it, as it was said.
pub fn corrects(words: &str) -> bool {
    let line = words.to_lowercase();
    let all: Vec<&str> = line.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let first = strip_leads(&all).first().copied().unwrap_or("");
    // "Type sorry I'm late" is all dictation.
    if [
        "type", "write", "dictate", "draft", "compose", "reply", "note", "remember", "research", "remind", "say",
        "send", "tell", "text", "message", "ask",
    ]
    .contains(&first)
    {
        return false;
    }
    // "Uh, no, open the folder": a new request, with nothing before it to take back.
    let line = match line.split_once("no,") {
        Some((before, rest)) if strip_leads(&words_only(before)).is_empty() => rest.to_string(),
        _ => line.clone(),
    };
    let flat = format!(" {} ", all.join(" "));
    ["actually no", "no wait", "wait no", "i mean", "i meant", "scratch that"]
        .iter()
        .any(|p| flat.contains(&format!(" {p} ")))
        || [", no,", ", no ", ", sorry,", ", actually,"].iter().any(|p| line.contains(p))
}

/// "A bit more", "again", "too much": about what was just done.
pub fn follow_up(words: &str, last: &[Step]) -> Option<Vec<Step>> {
    let tokens = tokens(words);
    let all = words_of(&tokens);
    let said = strip_leads(&all).join(" ");
    let again =
        ["again", "do it again", "do that again", "once more", "one more time", "repeat that"].contains(&said.as_str());
    let more = [
        "more",
        "a bit more",
        "a little more",
        "a little bit more",
        "even more",
        "some more",
        "keep going",
        "still more",
        "not enough",
    ]
    .contains(&said.as_str());
    let less = ["less", "a bit less", "a little less", "too much", "that's too much", "not that much"]
        .contains(&said.as_str());
    let undo = |step: &Step| {
        Some(match step {
            Step::Volume(Volume::Up(_)) => Step::Volume(Volume::Down(5)),
            Step::Volume(Volume::Down(_)) => Step::Volume(Volume::Up(5)),
            Step::Volume(Volume::Set(_)) => Step::Volume(Volume::Down(5)),
            Step::Brightness(Volume::Down(_)) => Step::Brightness(Volume::Up(5)),
            Step::Brightness(_) => Step::Brightness(Volume::Down(5)),
            _ => return None,
        })
    };
    let repeats = |step: &&Step| match step {
        // Never close or delete a second thing on a vague word.
        Step::Volume(_) | Step::Brightness(_) | Step::Media(Media::Next | Media::Previous) => true,
        Step::Keys(name, _) => [
            "undo",
            "redo",
            "paste",
            "backspace",
            "go back",
            "go forward",
            "refresh",
            "next tab",
            "previous tab",
            "zoom in",
            "zoom out",
            "page up",
            "page down",
            "scroll to top",
            "scroll to bottom",
        ]
        .contains(name),
        Step::Screen(words) => words.to_lowercase().starts_with("scroll"),
        Step::Backspace(_) => true,
        _ => false,
    };
    // Just paused it: "play the music" means that, not something new on Spotify.
    let resume = ["play music", "play the music", "play the song", "start the music", "play it", "play"];
    if last.contains(&Step::Media(Media::PauseSpotify)) && resume.contains(&said.as_str()) {
        return Some(vec![Step::PlayMusic(None)]);
    }
    if (last.contains(&Step::Media(Media::Pause)) || last.contains(&Step::Media(Media::PauseMusic)))
        && resume.contains(&said.as_str())
    {
        return Some(vec![Step::Media(Media::Play)]);
    }
    let step = last.last()?;
    if again || more {
        Some(step).filter(repeats).map(|s| vec![s.clone()])
    } else if less {
        undo(step).map(|s| vec![s])
    } else {
        None
    }
}

/// False for a guess at something on screen: the model should look at the words first.
pub fn confident(steps: &[Step]) -> bool {
    steps.iter().all(|step| match step {
        Step::Screen(words) => {
            let words = words.to_lowercase();
            let first = words.split(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty()).unwrap_or("");
            ["click", "tap", "press", "select", "scroll", "right", "double"].contains(&first)
                && !words.contains("video")
        }
        // "find the actor in this video": the page's own search box does not know what "this" is.
        Step::Search(query) => !tokens(query).iter().any(|t| t.word == "this"),
        _ => true,
    })
}

/// How long to wait after these words before taking the sentence as over, in ms.
/// A complete command need not wait; one that breaks off gets time to go on.
pub fn patience(words: &str) -> u32 {
    let tokens = tokens(words);
    let all = words_of(&tokens);
    let said = strip_leads(&all);
    let Some(last) = all.last() else { return 320 };
    let hanging = ["and", "then", "the", "a", "an", "for", "to", "my", "on", "in", "by", "with", "of", "or", "also"];
    let bare = matches!(
        said,
        ["open"
            | "launch"
            | "start"
            | "search"
            | "type"
            | "write"
            | "click"
            | "go"
            | "increase"
            | "decrease"
            | "set"
            | "turn"
            | "switch"
            | "find"
            | "google"
            | "press"
            | "hit"]
    );
    let trailing = ["uh", "um", "uhh", "umm", "er"].contains(
        &words.to_lowercase().trim_end_matches(|c: char| !c.is_alphabetic()).rsplit(' ').next().unwrap_or(""),
    );
    // "write a letter to the manager asking him ...": more is coming.
    let open = [
        "about",
        "from",
        "at",
        "into",
        "regarding",
        "asking",
        "telling",
        "saying",
        "because",
        "but",
        "your",
        "his",
        "their",
        "our",
    ];
    let asked = matches!(all.as_slice(), [.., "asking" | "telling" | "ask" | "tell", "him" | "her" | "them"]);
    if bare
        || trailing
        || asked
        || (hanging.contains(last) || open.contains(last)) && !words.trim_end().ends_with(['?', '!'])
    {
        return 900;
    }
    // Something to be written is rarely said in one breath, and takes seconds to do anyway.
    if matches!(said.first(), Some(&("write" | "draft" | "compose")))
        && matches!(parse(words).as_deref(), Some([.., Step::Assist(_)]))
    {
        return 1200;
    }
    match parse(words).as_deref() {
        // Dictation and searches pause between words.
        Some([.., Step::Type(_) | Step::SearchSite { .. } | Step::SearchWeb(_) | Step::Assist(_)]) => 500,
        Some([Step::Snap { .. } | Step::Screenshot | Step::Lock]) => 200,
        // Names and searches often go on after a breath; these do not.
        Some(
            [Step::Volume(_)
            | Step::Brightness(_)
            | Step::Media(_)
            | Step::Keys(..)
            | Step::Dismiss
            | Step::Backspace(_)
            | Step::Window(..)],
        ) => 200,
        _ => 320,
    }
}

/// One spoken word, and where it sits in the original text.
pub(crate) struct Token {
    pub(crate) word: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
    /// Punctuation followed it.
    pause: bool,
}

const FILLER: &[&str] = &["mm", "uh", "um", "uhh", "umm", "er", "erm", "ah", "eh", "oh", "hmm", "please", "yeah"];

pub(crate) fn tokens(words: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    for chunk in words.split(|c: char| c.is_whitespace() || c == ',') {
        // `split` hands out slices of `words`, so the offset is the pointer distance.
        let at = chunk.as_ptr() as usize - words.as_ptr() as usize;
        let comma = words[at + chunk.len()..].starts_with(',');
        let body = chunk.trim_end_matches(['.', '!', '?', ';', ':', '…', '"']);
        let pause = comma || chunk[body.len()..].contains(['.', '!', '?', ';', '…']);
        let start = at + (body.len() - body.trim_start_matches(|c: char| !c.is_alphanumeric()).len());
        let word = body.to_lowercase().replace('’', "'");
        let word = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '%' && c != '-');
        // "ex- ex- existing": a word broken off is a false start.
        if word.is_empty() || word.ends_with('-') || FILLER.contains(&word) {
            if let (true, Some(last)) = (pause, out.last_mut()) {
                last.pause = true;
            }
            continue;
        }
        out.push(Token { word: word.trim_matches('-').to_string(), start, end: at + body.len(), pause });
    }
    out
}

/// Words that can begin a command.
const VERBS: &[&str] = &[
    "summarize",
    "summarise",
    "open",
    "launch",
    "start",
    "go",
    "take",
    "visit",
    "switch",
    "close",
    "minimize",
    "minimise",
    "maximize",
    "maximise",
    "restore",
    "focus",
    "bring",
    "show",
    "hide",
    "play",
    "pause",
    "resume",
    "continue",
    "stop",
    "next",
    "skip",
    "previous",
    "search",
    "google",
    "look",
    "find",
    "click",
    "tap",
    "press",
    "hit",
    "type",
    "write",
    "draft",
    "compose",
    "reply",
    "answer",
    "scroll",
    "volume",
    "brightness",
    "split",
    "brighten",
    "dim",
    "increase",
    "decrease",
    "raise",
    "lower",
    "reduce",
    "turn",
    "mute",
    "unmute",
    "set",
    "put",
    "make",
    "copy",
    "paste",
    "cut",
    "undo",
    "redo",
    "select",
    "refresh",
    "reload",
    "delete",
    "remove",
    "erase",
    "clear",
    "backspace",
    "send",
    "save",
    "new",
    "reopen",
    "archive",
    "get",
    "create",
    "add",
    "insert",
    "enable",
    "disable",
    "toggle",
    "check",
    "uncheck",
    "download",
    "upload",
    "rename",
    "move",
    "drag",
    "forward",
    "share",
    "fill",
    "choose",
    "zoom",
    "highlight",
    "change",
    "accept",
    "cancel",
    "confirm",
    "submit",
    "mark",
    "star",
    "like",
    "subscribe",
    "follow",
    "post",
    "attach",
    "dismiss",
    "expand",
    "collapse",
    "print",
    "pin",
    "bookmark",
    "run",
    "install",
    "update",
    "empty",
    "read",
    "sign",
    "log",
    "escape",
    "enter",
    "pull",
    "shut",
    "quit",
    "exit",
    "kill",
    "bump",
    "listen",
    "dictate",
    "snap",
    "capture",
    "grab",
    "screenshot",
    "lock",
    "define",
    "page",
    "directions",
];

const DICTATE: &[&str] = &["type", "write", "dictate"];

/// Other ways to say the same thing.
const SAME: &[(&[&str], &[&str])] = &[
    (&["pull", "up"], &["open"]),
    (&["open", "up"], &["open"]),
    (&["bring", "up"], &["open"]),
    (&["shut", "down", "the"], &["close"]), // "shut down" alone is the computer
    (&["shut"], &["close"]),
    (&["quit"], &["close"]),
    (&["exit"], &["close"]),
    (&["kill"], &["close"]),
    (&["get", "rid", "of", "this", "window"], &["close", "window"]),
    (&["bump", "up"], &["turn", "up"]),
    (&["bump", "down"], &["turn", "down"]),
    (&["listen", "to"], &["play"]),
    (&["put", "on"], &["play"]),
];

fn same<'a>(said: &[&'a str]) -> Vec<&'a str> {
    if said == ["shut", "down"] || said.starts_with(&["shut", "down", "the", "computer"]) {
        return said.to_vec();
    }
    match SAME.iter().find(|(from, _)| said.starts_with(from)) {
        Some((from, to)) if said.len() > from.len() || from.len() == 1 || from.len() == 5 => {
            to.iter().copied().chain(said[from.len()..].iter().copied()).collect()
        }
        _ => said.to_vec(),
    }
}

/// Ways of asking that say nothing about what is asked.
const LEADS: &[&str] = &[
    "no",
    "nope",
    "can you",
    "could you",
    "would you",
    "will you",
    "i want you to",
    "i want to",
    "i would like to",
    "i'd like to",
    "i need you to",
    "i asked you to",
    "i asked to",
    "i am asking you to",
    "i am asking to",
    "i'm asking you to",
    "i'm asking to",
    "i said",
    "i",
    "go ahead and",
    "go ahead",
    "you should",
    "means",
    "let's",
    "you",
    "and",
    "then",
    "after that",
    "also",
    "no",
    "okay",
    "ok",
    "so",
    "now",
    "hey",
    "hello",
    "hi",
    "just",
    "yes",
];

pub(crate) fn strip_leads<'a, 'b>(mut said: &'a [&'b str]) -> &'a [&'b str] {
    'again: loop {
        for lead in LEADS {
            let count = lead.split(' ').count();
            if said.len() >= count && lead.split(' ').eq(said[..count].iter().copied()) {
                said = &said[count..];
                continue 'again;
            }
        }
        return said;
    }
}

fn words_of(tokens: &[Token]) -> Vec<&str> {
    tokens.iter().map(|t| t.word.as_str()).collect()
}

/// Does a new command start at `at`, inside the one that started at `from`?
fn splits(tokens: &[Token], from: usize, at: usize) -> bool {
    let before = &tokens[at - 1];
    let word = tokens[at].word.as_str();
    let joined = before.pause
        || ["and", "then"].contains(&before.word.as_str())
        || ["and", "then"].contains(&word)
        || (before.word == "that" && at >= 2 && tokens[at - 2].word == "after");
    if !joined {
        return false;
    }
    let all = words_of(&tokens[at..]);
    let rest = strip_leads(&all);
    let Some(first) = rest.first() else { return false };
    if !VERBS.contains(first) {
        return false;
    }
    let head = words_of(&tokens[from..at]);
    match strip_leads(&head).first().copied() {
        // Dictation takes everything that follows.
        Some(
            "type" | "write" | "dictate" | "draft" | "compose" | "reply" | "research" | "note" | "remind" | "remember"
            | "forget" | "explain",
        ) => false,
        // A song or a search may hold "and": only a complete command ends it.
        Some(
            "play" | "search" | "google" | "find" | "look" | "what" | "what's" | "who" | "who's" | "when" | "where"
            | "how" | "define" | "news",
        ) => {
            let next = (at + 1..tokens.len()).find(|&i| tokens[i - 1].pause || tokens[i].word == "and");
            let next = &all[..next.map_or(all.len(), |i| i - at)];
            let next = strip_leads(next);
            next.len() > 1 && command(next).is_some()
        }
        _ => true,
    }
}

/// The steps for one command.
fn clause(words: &str, tokens: &[Token]) -> Vec<Step> {
    let all = words_of(tokens);
    let said = strip_leads(&all);
    let skipped = all.len() - said.len();
    let mut said = said;
    while let [head @ .., "and" | "then" | "after" | "that" | "maybe" | "now"] = said {
        // "close that" keeps its "that".
        if said.last() == Some(&"that") && head.last() != Some(&"after") {
            break;
        }
        said = head;
    }
    if said.is_empty() {
        return Vec::new();
    }
    if let ["learn", "this" | "the", "app" | "application" | "program"]
    | ["learn" | "read", "the" | "its" | "all", "menus"]
    | ["look" | "go", "through", "the" | "its" | "all", "menus"]
    | ["learn", "how", "to", "use", "this", "app" | "application" | "program"] = said
    {
        return vec![Step::Explore(None)];
    }
    let rest = &tokens[skipped..];
    let whole = &words[tokens[0].start..tokens[tokens.len() - 1].end];
    let mark = if words[tokens[tokens.len() - 1].end..].starts_with('?') { "?" } else { "" };
    if let Some(steps) = unread_mails(said).map(|s| vec![s]).or_else(|| crate::digest::parse(said)) {
        return steps;
    }
    if let Some(topic) = crate::assistant::research_topic(whole) {
        return vec![Step::SearchWeb(topic)];
    }
    if let Some(task) = crate::assistant::parse(&format!("{whole}{mark}")) {
        return vec![Step::Assist(task)];
    }
    if let Some(text) = into_chat(words, &rest[..said.len()]) {
        return vec![Step::Message { text, send: false }];
    }
    if let Some(text) = reply(words, &rest[..said.len()]) {
        return vec![Step::Message { text, send: true }];
    }
    if let Some(text) = dictation(words, rest) {
        // "write it again and send it" is not something to type.
        if text.to_lowercase().starts_with("again") {
            return Vec::new();
        }
        return vec![Step::Type(text)];
    }
    if matches!(
        said,
        ["open", "it" | "this" | "that"]
            | ["open", "this" | "that" | "the", "folder" | "file"]
            | ["open", "the", "selected", "folder" | "file" | "item" | "one"]
            | ["double", "click" | "tap"]
            | ["double", "click" | "tap", "it" | "this" | "that"]
            | ["double", "click" | "tap", "on", "it" | "this" | "that"]
    ) {
        return vec![Step::OpenSelected];
    }
    let heard: Vec<&str> = rest[..said.len()].iter().map(|t| &words[t.start..t.end]).collect();
    if let Some(step) = crate::files::parse(said, &heard) {
        return vec![step];
    }
    if let [verb @ ("copy" | "cut"), name @ .., "file" | "folder"] = said {
        let name: Vec<&str> = name.iter().copied().filter(|w| !["the", "my"].contains(w)).collect();
        if !name.is_empty() && !["this", "that", "selected"].contains(&name[0]) {
            return vec![Step::CopyFile { name: name.join(" "), cut: *verb == "cut" }];
        }
    }
    if let ["copy", "everything" | "all"] | ["copy", "all", "the", "text"] | ["copy", "all", "text"] = said {
        return vec![Step::Keys("select all", &[CTRL, 0x41]), Step::Keys("copy", &[CTRL, 0x43])];
    }
    if let ["copy", "paste"] | ["copy", "and", "paste"] | ["copy", "and", "paste", "it" | "this" | "that"] = said {
        return vec![Step::Keys("copy", &[CTRL, 0x43]), Step::Keys("paste", &[CTRL, 0x56])];
    }
    if let Some(asked) = about_screen(words, &rest[..said.len()]) {
        return vec![Step::Ask(asked)];
    }
    if let Some(query) = question(words, &rest[..said.len()]) {
        return vec![Step::SearchWeb(query)];
    }
    // "Open x in full screen": x, and then its window made big.
    if let ["open" | "launch" | "start", name @ .., "in", "full", "screen"]
    | ["open" | "launch" | "start", name @ .., "in", "fullscreen"]
    | ["open" | "launch" | "start", name @ .., "maximized" | "maximised"] = said
    {
        let name: Vec<&str> = name.iter().copied().filter(|w| !["the", "my"].contains(w)).collect();
        if !name.is_empty() && !["it", "this", "that", "video"].iter().any(|w| name.contains(w)) {
            let name = app_name(&name);
            return vec![Step::Open(name.clone()), Step::Window(Verb::Maximize, Who::App(name))];
        }
    }
    if let Some(step) = mail(said) {
        return vec![step];
    }
    if let Some(steps) = copy_mail(said).or_else(|| copy_into(said)) {
        return steps;
    }
    if let Some(step) = crate::know::part_of_app(said) {
        return vec![step];
    }
    if let Some(steps) = command(said) {
        return steps;
    }
    if let Some(step) = crate::know::command(said).or_else(|| close_named(said)) {
        return vec![step];
    }
    let bare =
        ["select", "open", "click", "search", "go", "turn", "set", "get", "make", "type", "press", "hit", "play"];
    let mouse = said.starts_with(&["right", "click"]) || said.starts_with(&["double", "click"]);
    let asks = (mouse || VERBS.contains(&said[0])) && !(said.len() == 1 && bare.contains(&said[0]));
    // "start with windows" is a label being read out, not a request.
    if !asks || said.starts_with(&["go", "ahead"]) || said.starts_with(&["start", "with"]) {
        return Vec::new();
    }
    let text = &words[tokens[skipped].start..tokens[skipped + said.len() - 1].end];
    vec![Step::Screen(text.to_string())]
}

/// A mail in the list, by place, by what marks it, or by who sent it.
fn mail(said: &[&str]) -> Option<Step> {
    let rest = match said {
        ["open" | "click" | "read" | "select" | "check" | "show", rest @ ..] => rest,
        ["go", "to", rest @ ..] => rest,
        _ => return None,
    };
    let rest: Vec<&str> = rest.iter().copied().filter(|w| !["the", "my", "me", "a", "on", "ma"].contains(w)).collect();
    let at = rest.iter().position(|w| ["mail", "email", "e-mail", "gmail"].contains(w))?;
    let (before, after) = (&rest[..at], &rest[at + 1..]);
    let n = before.iter().find_map(|w| match *w {
        "first" | "1st" | "latest" | "newest" | "top" => Some(1),
        "second" | "2nd" => Some(2),
        "third" | "3rd" => Some(3),
        "fourth" | "4th" => Some(4),
        "fifth" | "5th" => Some(5),
        _ => None,
    });
    // "Starred" is often heard as something near it.
    let mut about: Vec<&str> = before
        .iter()
        .filter_map(|w| match *w {
            "starred" | "started" | "starter" | "stardom" | "start" => Some("starred"),
            "unread" | "hundred" => Some("unread"),
            _ => None,
        })
        .collect();
    match after {
        [] => {}
        ["from" | "by" | "about", who @ ..] | ["sent", "from" | "by", who @ ..] if !who.is_empty() => about.extend(who),
        _ => return None,
    }
    // "Open mail" and "open gmail" open the app.
    (n.is_some() || !about.is_empty()).then(|| Step::Mail { n: n.unwrap_or(1), about: about.join(" ") })
}

/// "Open my unread mails": all of them, found by the mail site's own search.
fn unread_mails(said: &[&str]) -> Option<Step> {
    let mails = ["mails", "emails", "e-mails"];
    let one = ["mail", "email", "e-mail", "gmail"];
    let asks = ["open", "show", "check", "see", "read", "find", "list", "get", "what", "what's", "which", "are", "any"];
    if !asks.contains(said.first()?) {
        return None;
    }
    let (at, many) = said.iter().enumerate().find_map(|(i, w)| {
        let (many, one) = (mails.contains(w), one.contains(w));
        (many || one).then_some((i, many))
    })?;
    // "Unread" is often heard as "hundred".
    let kind = said[..at].iter().find_map(|w| match *w {
        "unread" | "hundred" => Some("is:unread"),
        "starred" if many => Some("is:starred"),
        "important" if many => Some("is:important"),
        _ => None,
    })?;
    // One mail, or a counted one, is opened from the list.
    let counted =
        said[..at].iter().any(|w| ["first", "second", "third", "latest", "newest", "top", "last"].contains(w));
    let around = ["the", "my", "me", "all", "of", "is", "are", "there", "any", "do", "i", "have", "a", "new"];
    let known =
        |w: &&str| asks.contains(w) || around.contains(w) || ["unread", "hundred", "starred", "important"].contains(w);
    let ends = matches!(&said[at + 1..], [] | ["in", "gmail"] | ["in", "my", "gmail" | "inbox"] | ["i", "have"]);
    ((many || said[0] != "open") && !counted && ends && said[..at].iter().all(known))
        .then(|| Step::SearchSite { site: "gmail".into(), query: kind.into() })
}

/// "Copy the full mail", and where to put it if that is said too.
fn copy_mail(said: &[&str]) -> Option<Vec<Step>> {
    let ["copy", rest @ ..] = said else { return None };
    let at = rest.iter().position(|w| ["mail", "email", "e-mail"].contains(w))?;
    let around = ["the", "this", "that", "my", "full", "whole", "entire", "complete", "content", "text", "of"];
    if !rest[..at].iter().all(|w| around.contains(w)) {
        return None;
    }
    let mut steps = vec![Step::SelectMail, Step::Keys("copy", &[CTRL, 0x43])];
    match &rest[at + 1..] {
        [] | ["content" | "text"] => {}
        ["to" | "into", app @ ..] | ["and", "paste", "it" | "that", "in" | "into", app @ ..] => {
            let app: Vec<&str> = app.iter().copied().filter(|w| *w != "the").collect();
            if app.is_empty() || app.len() > 3 {
                return None;
            }
            steps.extend([Step::Open(app.join(" ")), Step::Keys("paste", &[CTRL, 0x56])]);
        }
        _ => return None,
    }
    Some(steps)
}

/// "Copy everything to Notepad": taken from the window in front and put in the other.
fn copy_into(said: &[&str]) -> Option<Vec<Step>> {
    let (all, rest) = match said {
        ["copy", "everything" | "all", rest @ ..] => (true, rest),
        ["copy", "this" | "that" | "it", rest @ ..] => (false, rest),
        _ => return None,
    };
    let app = match rest {
        ["to" | "into", "the", app @ ..]
        | ["to" | "into", app @ ..]
        | ["and", "paste", "it" | "that", "in" | "into", app @ ..]
            if (1..=3).contains(&app.len()) =>
        {
            app.join(" ")
        }
        _ => return None,
    };
    let mut steps = if all { vec![Step::Keys("select all", &[CTRL, 0x41])] } else { Vec::new() };
    steps.extend([Step::Keys("copy", &[CTRL, 0x43]), Step::Open(app), Step::Keys("paste", &[CTRL, 0x56])]);
    Some(steps)
}

/// "type hello in the chat": written there, not sent.
fn into_chat(words: &str, tokens: &[Token]) -> Option<String> {
    let all = words_of(tokens);
    let ["type" | "write", text @ .., "in", "the" | "this", "chat"] = all.as_slice() else { return None };
    // "write a poem in this chat" is to be composed.
    if text.is_empty() || all[0] == "write" && ["a", "an", "me", "something"].contains(&text[0]) {
        return None;
    }
    let mut out = words[tokens[0].end..tokens[text.len() + 1].start].trim_matches([' ', ',', ':', '.']).to_string();
    if words[tokens[tokens.len() - 1].end..].starts_with('?') {
        out.push('?');
    }
    Some(out)
}

/// "reply sure, see you then". Who to and what about is left to the model.
fn reply(words: &str, tokens: &[Token]) -> Option<String> {
    let all = words_of(tokens);
    let ["reply", first, ..] = all.as_slice() else { return None };
    const NOT_TEXT: &[&str] = &[
        "to", "this", "that", "it", "all", "him", "her", "them", "back", "with", "a", "an", "the", "button", "in",
        "on", "and",
    ];
    if NOT_TEXT.contains(first) {
        return None;
    }
    let text = words[tokens[0].end..].trim_start_matches([' ', ',', ':', '.']).trim_end();
    Some(text.strip_suffix('.').unwrap_or(text).to_string())
}

/// The words to type, as they were said; `None` when a box is named or something is to be composed.
fn dictation(words: &str, tokens: &[Token]) -> Option<String> {
    const BOXES: &[&str] = &[
        "subject",
        "box",
        "field",
        "bar",
        "message",
        "body",
        "title",
        "search",
        "chat",
        "comment",
        "description",
        "password",
    ];
    let all = words_of(tokens);
    let (&verb, said) = all.split_first()?;
    if !DICTATE.contains(&verb) || said.is_empty() {
        return None;
    }
    // "write down x" types x.
    let down = verb == "write" && said.len() > 1 && said[0] == "down";
    let said = if down { &said[1..] } else { said };
    // "write a letter" asks for one to be composed.
    if verb == "write" && ["a", "an", "me", "to", "back", "something"].contains(&said[0]) {
        return None;
    }
    let into = |w: &str| w == "in" || w == "into";
    let det = |w: &str| ["the", "my", "a", "this"].contains(&w);
    let boxed = |w: &str| BOXES.contains(&w);
    let named = match said {
        [.., a, b] if into(a) && boxed(b) => true,
        [.., a, b, c] if into(a) && det(b) && boxed(c) => true,
        [.., a, b, _, c] if into(a) && det(b) && boxed(c) => true,
        [a, b, c, ..] if into(a) && det(b) && boxed(c) => true,
        _ => false,
    };
    if named {
        return None;
    }
    // Kept as spoken: it is cleaned up when it is typed.
    let text = words[tokens[usize::from(down)].end..].trim_start_matches([' ', ',', ':', '.']).trim_end();
    if crate::dictation::fluent(text).is_empty() {
        return None;
    }
    let short = text.split_whitespace().count() <= 3;
    let text = match text.strip_suffix('.') {
        Some(cut) if short && !cut.ends_with('.') => cut,
        _ => text,
    };
    Some(text.to_string())
}

/// "whose account is this", "what does this page say": answered by looking, never sent.
fn about_screen(words: &str, tokens: &[Token]) -> Option<String> {
    let said = words_of(tokens);
    let asked = matches!(
        said.as_slice(),
        ["whose", ..]
            | ["check", "whose" | "what" | "who" | "whether" | "if", ..]
            | ["what" | "what's" | "who" | "who's" | "which", ..]
            | ["read", "this" | "that", ..]
            | ["read", "the", "screen" | "page"]
            | ["summarize" | "describe", ..]
    );
    let here = said.iter().any(|w| ["this", "screen", "page", "here"].contains(w));
    // A song or a film named "this" is for the web.
    let elsewhere = said.iter().any(|w| ["weather", "time", "date", "week", "year", "month", "today"].contains(w));
    // "what is this" alone is too little to go on.
    let enough = said.len() > 3 || said.iter().any(|w| ["screen", "page", "account"].contains(w));
    (asked && here && enough && !elsewhere).then(|| words[tokens[0].start..tokens[tokens.len() - 1].end].to_string())
}

/// "unmute this", "mute the video", "mute the tab". A bare "mute" is the computer's.
fn sound(said: &[&str]) -> Option<Step> {
    let core: Vec<&str> = said
        .iter()
        .copied()
        .filter(|w| !["the", "a", "my", "on", "click", "tap", "press", "current", "button"].contains(w))
        .collect();
    let (on, rest) = match core.as_slice() {
        ["unmute", rest @ ..] => (true, rest),
        ["unmuted"] => return Some(Step::Volume(Volume::Unmute)),
        ["mute", rest @ ..] => (false, rest),
        _ => return None,
    };
    match rest {
        ["this" | "that"]
        | ["video" | "reel" | "short" | "clip" | "story"]
        | ["this" | "that" | "the" | "a", "video" | "reel" | "short" | "clip" | "story"] => {
            Some(Step::Sound { on, tab: false })
        }
        ["tab"] | ["this" | "that", "tab"] => Some(Step::Sound { on, tab: true }),
        // "click the unmute button" is about what is on the page.
        [] if said.contains(&"button") => Some(Step::Sound { on, tab: false }),
        _ => None,
    }
}

/// Sites, as opposed to programs with a window of their own.
pub(crate) fn web_only(name: &str) -> bool {
    KNOWN_PLACES.contains(&name) && !APPS.contains(&name)
}

/// "close the last tab", "go to the second last tab", "close the last two tabs".
fn tab_by_place(said: &[&str]) -> Option<Vec<Step>> {
    let (close, rest) = match said {
        ["close", rest @ ..] => (true, rest),
        ["open" | "show" | "select", rest @ ..] | ["go" | "switch" | "move", "to", rest @ ..] => (false, rest),
        ["switch", rest @ ..] => (false, rest),
        _ => return None,
    };
    let rest: Vec<&str> =
        rest.iter().copied().filter(|w| !["the", "my", "also", "too", "to", "browser", "opened"].contains(w)).collect();
    let place = |w: &str| {
        Some(match w {
            "first" | "1st" | "one" => 1,
            "second" | "2nd" | "two" => 2,
            "third" | "3rd" | "three" => 3,
            "fourth" | "4th" | "four" => 4,
            "fifth" | "5th" | "five" => 5,
            "sixth" | "6th" | "six" => 6,
            "seventh" | "7th" | "seven" => 7,
            "eighth" | "8th" | "eight" => 8,
            "last" | "rightmost" => -1,
            _ => return None,
        })
    };
    let one = |at| Some(vec![Step::Tab { at, close }]);
    match rest.as_slice() {
        ["new", "tab"] if close => one(0),
        [w, "tab"] => one(place(w)?),
        ["tab", w] | ["tab", "number", w] => one(place(w).or_else(|| w.parse().ok().filter(|n| (1..100).contains(n)))?),
        [w, "last", "tab"] => one(-place(w).filter(|n| *n > 1)?),
        ["last", n, "tabs"] if close => {
            let n = place(n).or_else(|| n.parse().ok())?;
            // More than a few is a lot to lose to one misheard word.
            (2..=5).contains(&n).then(|| vec![Step::Tab { at: -1, close }; n as usize])
        }
        _ => None,
    }
}

/// "close x" where x is no app that is known: a tab of that name, never the window in front.
fn close_named(said: &[&str]) -> Option<Step> {
    // Parts of a window, which are looked for on screen.
    const PARTS: &[&str] = &[
        "sidebar",
        "side",
        "bar",
        "panel",
        "menu",
        "chat",
        "notification",
        "notifications",
        "ad",
        "ads",
        "video",
        "all",
        "everything",
        "banner",
        "message",
        "file",
        "folder",
        "document",
        "section",
        "popup",
        "dialog",
        "box",
        "button",
        "pane",
        "tabs",
        "comment",
        "comments",
        "account",
        "door",
        "and",
        "deal",
        "search",
        "player",
        "photo",
        "image",
    ];
    let ["close", name @ ..] = said else { return None };
    let name: Vec<&str> = name
        .iter()
        .copied()
        .filter(|w| {
            !["the", "my", "this", "that", "a", "an", "these", "those", "also", "too", "tab", "page"].contains(w)
        })
        .collect();
    let plain = !name.is_empty() && name.len() <= 5 && !name.iter().any(|w| PARTS.contains(w));
    plain.then(|| Step::CloseSite(app_name(&name)))
}

/// "close YouTube", "close the Spotify tab": that tab, not the browser.
fn close_site(said: &[&str]) -> Option<Step> {
    let ["close", rest @ ..] = said else { return None };
    if let [name @ .., "tab", "also" | "too" | "to" | "as" | "now"] = rest {
        return close_site(&[&["close"], name, &["tab"]].concat());
    }
    let rest: Vec<&str> =
        rest.iter().copied().filter(|w| !["the", "my", "this", "that", "a", "an"].contains(w)).collect();
    // Words that say which tab only as "the one in front".
    const FRONT: &[&str] = &[
        "current",
        "active",
        "open",
        "opened",
        "browser",
        "chrome",
        "edge",
        "firefox",
        "brave",
        "incognito",
        "private",
        "it",
        "one",
        "new",
        "same",
        "whole",
        "last",
        "popup",
        "pop-up",
        "dialog",
    ];
    let (name, tab) = match rest.as_slice() {
        // A tab called by its name: never the one that happens to be in front.
        [name @ .., "tab"] if !name.is_empty() && !name.iter().any(|w| FRONT.contains(w)) => {
            return Some(Step::CloseSite(app_name(name)));
        }
        [name @ .., "tab" | "page"] => (app_name(name), true),
        name => (app_name(name), false),
    };
    (web_only(&name) || tab && KNOWN_PLACES.contains(&name.as_str())).then_some(Step::CloseSite(name))
}

/// A question for the web, in the words it was asked in.
fn question(words: &str, tokens: &[Token]) -> Option<String> {
    // These make it talk, or a question about what is on screen.
    const NOT_WEB: &[&str] = &[
        "it",
        "this",
        "that",
        "these",
        "those",
        "here",
        "there",
        "you",
        "your",
        "we",
        "us",
        "again",
        "he",
        "she",
        "they",
        "them",
        "going",
        "happening",
        "button",
        "menu",
        "icon",
        "option",
        "setting",
        "settings",
        "tab",
        "window",
        "screen",
        "page",
        "link",
        "file",
        "folder",
        "cursor",
        "mouse",
    ];
    let mut from = 0;
    let mut said = words_of(tokens);
    if said.starts_with(&["tell", "me"]) {
        from = 2;
        said.drain(..2);
    }
    let long = said.len() >= 3;
    let asks = match said.as_slice() {
        ["define", _, ..] => true,
        ["news", "about" | "on", ..] => long,
        ["what's" | "who's" | "where's" | "when's", ..] => long,
        ["how's", "the", "weather", ..] => true,
        ["how", "is", "the", "weather", ..] => true,
        ["what", "is" | "are" | "was" | "were" | "does" | "time", ..] => long,
        ["who", "is" | "was" | "are" | "were" | "invented" | "won" | "wrote", ..] => long,
        ["when", "is" | "was" | "does" | "did" | "are", ..] => long,
        ["where", "is" | "are" | "can", ..] => long,
        ["how", "do" | "to" | "can" | "does" | "much" | "many" | "long" | "far" | "old" | "tall", ..] => long,
        _ => false,
    };
    let clock = said.starts_with(&["what", "time"]);
    if !asks || said.iter().any(|w| NOT_WEB.contains(w) && !(clock && *w == "it")) {
        return None;
    }
    // "what's the weather in Delhi" searches as "weather in Delhi".
    if let Some(at) = said.iter().position(|w| *w == "weather") {
        let asking = ["what's", "what", "is", "the", "how's", "how"];
        if said[..at].iter().all(|w| asking.contains(w)) {
            from += at;
        }
    }
    let text = &words[tokens[from].start..tokens[tokens.len() - 1].end];
    Some(text.trim_end_matches(['.', '?', '!']).to_string())
}

/// A command understood without looking at the screen.
fn command(said: &[&str]) -> Option<Vec<Step>> {
    if let Some(steps) = plain(said) {
        return Some(steps);
    }
    let said = &same(said)[..];
    let one = |step| Some(vec![step]);
    if let Some(steps) = tab_by_place(said) {
        return Some(steps);
    }
    // "Switch to the Spotify tab"
    if let ["switch" | "go", "to", name @ .., "tab"] | ["switch", name @ .., "tab"] = said {
        let name: Vec<&str> = name.iter().copied().filter(|w| !["the", "my"].contains(w)).collect();
        const PLACES: &[&str] = &[
            "new",
            "next",
            "previous",
            "other",
            "last",
            "incognito",
            "private",
            "a",
            "this",
            "that",
            "to",
            "in",
            "and",
            "another",
            "fresh",
            "blank",
            "back",
        ];
        if !name.is_empty() && name.len() < 5 && !name.iter().any(|w| PLACES.contains(w)) {
            return one(Step::Open(app_name(&name)));
        }
    }
    if let Some(step) = playlist(said) {
        return one(step);
    }
    if let Some(step) = sound(said).or_else(|| close_site(said)) {
        return one(step);
    }
    if let Some(change) = brightness(said) {
        return one(Step::Brightness(change));
    }
    if let Some(volume) = volume(said) {
        return one(Step::Volume(volume));
    }
    if let Some(step) = screen_and_snap(said) {
        return Some(step);
    }
    if let Some(step) = site_search(said) {
        // Playing on YouTube means starting what was found.
        return match &step {
            Step::SearchSite { site, .. } if said[0] == "play" && site == "youtube" => Some(vec![step, FIRST_VIDEO]),
            _ => one(step),
        };
    }
    if let Some(step) = media(said) {
        return one(step);
    }
    if let Some(steps) = keys(said) {
        return Some(steps);
    }
    // "Open.spotify.com" comes through as one word.
    if let [word] = said {
        // Just a name: "Spotify."
        if APPS.contains(word) && !["word", "code", "zoom", "settings"].contains(word) {
            return one(Step::Open(word.to_string()));
        }
        if let Some(site) = word.strip_prefix("open.") {
            return one(Step::Open(site.to_string()));
        }
    }
    // Explicit click wording always means on screen.
    if ["click", "tap", "press", "type", "write"].contains(&said.first()?) {
        return None;
    }
    if let Some(steps) = search(said) {
        return Some(steps);
    }
    window(said).or_else(|| open(said)).map(|step| vec![step])
}

const NEW_TAB: Step = Step::Keys("new tab", &[CTRL, 0x54]);
const FIRST_VIDEO: Step = Step::Item { n: 1, kind: Kind::Video };

/// How many words "in a new tab" takes at the start of `said`.
fn new_tab_phrase(said: &[&str]) -> Option<usize> {
    match said {
        ["in" | "on", "new", "tab", ..] => Some(3),
        ["in" | "on", "a" | "the" | "another", "new", "tab", ..] => Some(4),
        ["in" | "on", "another", "tab", ..] => Some(3),
        _ => None,
    }
}

/// Words that change nothing about an everyday request.
const PADDING: &[&str] = &["the", "a", "an", "my", "this", "that", "some", "me", "please", "just"];

/// The requests made all day long, in the ways they are usually put.
fn everyday(said: &[&str]) -> Option<Step> {
    let core: Vec<&str> = said.iter().copied().filter(|w| !PADDING.contains(w)).collect();
    // "delete what you have written in notepad": only what was typed by this program,
    // which is checked against the box before anything is removed.
    if let ["delete" | "remove" | "erase", rest @ ..] | ["select", rest @ ..] = core.as_slice() {
        let ours = rest.iter().position(|w| *w == "you").is_some_and(|at| {
            let verb = rest.iter().rposition(|w| ["written", "typed", "wrote"].contains(w)).filter(|&v| v > at);
            verb.is_some_and(|v| match &rest[v + 1..] {
                [] | ["it"] | ["just", "now"] | ["and", "delete", "it"] => true,
                ["in" | "on" | "there", place @ ..] => place.len() <= 2,
                _ => false,
            })
        });
        let selecting = core[0] == "select" && !core.contains(&"delete");
        if ours
            && !selecting
            && matches!(rest.first(), Some(&("what" | "text" | "thing" | "everything" | "all" | "you")))
        {
            return Some(Step::Unwrite);
        }
    }
    let key = |name, codes| Some(Step::Keys(name, codes));
    let private = |w: &str| ["incognito", "private", "inprivate"].contains(&w);
    match core.as_slice() {
        rest if rest.iter().any(|w| private(w))
            && rest.iter().all(|w| {
                private(w)
                    || [
                        "open", "new", "go", "start", "in", "into", "to", "turn", "switch", "on", "enable", "enter",
                        "use", "and", "mode", "window", "tab", "browsing", "browser", "another", "chrome", "edge",
                        "firefox", "brave",
                    ]
                    .contains(w)
            }) =>
        {
            Some(Step::Open("private window".into()))
        }
        ["new" | "another", "window"]
        | ["open", "new" | "another", "window"]
        | ["i", "want", "new" | "another", "window"]
        | ["want", "new" | "another", "window"] => key("new window", &[CTRL, 0x4E]),
        ["go", "back", "one", "page"] | ["go", "back", "one"] => key("go back", &[ALT, 0x25]),
        ["open" | "show", folder @ ("downloads" | "documents" | "pictures")]
        | ["open" | "show", folder @ ("downloads" | "documents" | "pictures"), "folder"]
        | ["go", "to", folder @ ("downloads" | "documents" | "pictures"), "folder"] => {
            Some(Step::Open(folder.to_string()))
        }
        ["copy", "selected" | "selection"] | ["copy", "selected", "text"] => key("copy", &[CTRL, 0x43]),
        ["paste", "here"] | ["paste", "it", "here"] => key("paste", &[CTRL, 0x56]),
        ["save", "file" | "document" | "work"] => key("save", &[CTRL, 0x53]),
        _ => None,
    }
}

/// Fixed phrasings, checked before anything else.
fn plain(said: &[&str]) -> Option<Vec<Step>> {
    let one = |step| Some(vec![step]);
    if let Some(step) = everyday(said) {
        return one(step);
    }
    // "open x in a new tab"
    if let Some(at) = (1..said.len()).find(|&at| new_tab_phrase(&said[at..]) == Some(said.len() - at)) {
        let steps = command(&said[..at])?;
        let goes =
            |s: &Step| matches!(s, Step::Open(_) | Step::Search(_) | Step::SearchWeb(_) | Step::SearchSite { .. });
        return steps.iter().all(goes).then(|| std::iter::once(NEW_TAB).chain(steps).collect());
    }
    if let Some(step) = item(said) {
        return one(step);
    }
    match said {
        ["play", "the", "video"]
        | ["click" | "tap" | "play", "the", "video", "thumbnail"]
        | ["click" | "tap" | "play", "on", "the", "video", "thumbnail"]
        | ["click" | "tap", "the", "thumbnail"] => return one(FIRST_VIDEO),
        ["send"] | ["send", "it" | "that" | "this" | "message"] | ["send", "the" | "this" | "that", "message"] => {
            return one(Step::Send)
        }
        _ => {}
    }
    let core: Vec<&str> =
        said.iter().copied().filter(|w| !["the", "a", "an", "it", "this", "that", "my", "of"].contains(w)).collect();
    match core.as_slice() {
        ["exit" | "leave" | "close", "full", "screen"]
        | ["exit" | "leave", "fullscreen"]
        | ["turn", "off", "full", "screen"]
        | ["turn", "off", "fullscreen"]
        | ["make" | "go", "small", "screen"]
        | ["make", "screen", "small"] => return one(Step::Keys("exit full screen", &[0x1B])),
        _ => {}
    }
    // "check telegram", "go back to linkedin"
    if let ["check", rest @ ..] | ["go", "to", rest @ ..] | ["go", "back", "to", rest @ ..] = core.as_slice() {
        let name = app_name(rest);
        if KNOWN_PLACES.contains(&name.as_str()) {
            return one(Step::Open(name));
        }
    }
    if let Some(count) = backspaces(core.as_slice()) {
        return one(Step::Backspace(count));
    }
    // "remove the word send", "remove send word", "backspace send"
    let thing = |w: &&str| !["document", "file", "doc", "key", "button"].contains(w);
    match core.as_slice() {
        ["remove" | "delete" | "erase" | "backspace", "word", rest @ ..]
            if rest.len() <= 2 && rest.iter().all(thing) =>
        {
            one(Step::Keys("delete word", &[CTRL, 0x08]))
        }
        ["remove" | "delete" | "erase" | "backspace", _, "word"] => one(Step::Keys("delete word", &[CTRL, 0x08])),
        ["backspace", word] if !["key", "button", "once", "twice"].contains(word) => {
            one(Step::Keys("delete word", &[CTRL, 0x08]))
        }
        _ => None,
    }
}

/// "backspace", "backspace twice", "press backspace three times", "backspace 2 words".
fn backspaces(said: &[&str]) -> Option<u8> {
    let said = match said {
        ["press" | "hit" | "click", rest @ ..] => rest,
        rest => rest,
    };
    let rest = match said {
        ["backspace" | "back-space", rest @ ..] | ["back", "space", rest @ ..] => rest,
        _ => return None,
    };
    let count =
        |w: &str| crate::assistant::number(w).filter(|n| n.fract() == 0.0 && (1.0..=20.0).contains(n)).map(|n| n as u8);
    match rest {
        [] | ["key"] | ["once"] => Some(1),
        ["twice"] => Some(2),
        ["thrice"] => Some(3),
        [n, "times" | "time" | "words" | "word"] => count(n),
        [n] => count(n),
        _ => None,
    }
}

/// Places "check x" and "go back to x" can only mean opening.
const KNOWN_PLACES: &[&str] = &[
    "telegram",
    "whatsapp",
    "linkedin",
    "instagram",
    "facebook",
    "youtube",
    "gmail",
    "twitter",
    "reddit",
    "github",
    "amazon",
    "netflix",
    "chatgpt",
    "spotify",
    "discord",
    "slack",
    "teams",
    "outlook",
    "google drive",
    "google maps",
];

/// "play the first video", "the second one", "open the third chat".
fn item(said: &[&str]) -> Option<Step> {
    let (verb, mut rest) = match said {
        [v @ ("play" | "open" | "click" | "tap" | "select" | "check"), rest @ ..] => (*v, rest),
        ["go", "to", rest @ ..] => ("open", rest),
        _ => ("", said),
    };
    if let ["on" | "up", tail @ ..] = rest {
        rest = tail;
    }
    // "... in the telegram"
    const WHERE: &[&str] = &["telegram", "whatsapp", "youtube", "page", "list", "screen"];
    rest = match rest {
        [head @ .., "in" | "on", "the" | "this", place] | [head @ .., "in" | "on", place] if WHERE.contains(place) => {
            head
        }
        _ => rest,
    };
    if let ["the", tail @ ..] = rest {
        rest = tail;
    }
    let (first, rest) = rest.split_first()?;
    let n = match *first {
        "first" | "1st" => 1,
        "second" | "2nd" => 2,
        "third" | "3rd" => 3,
        "fourth" | "4th" => 4,
        "fifth" | "5th" => 5,
        _ => return None,
    };
    let kind = match rest {
        ["video"] | ["music" | "youtube", "video"] => Kind::Video,
        ["link" | "result" | "news" | "article" | "story"] => Kind::Link,
        ["chat" | "message" | "conversation"] => Kind::Chat,
        ["song" | "track"] if !verb.is_empty() => Kind::Song,
        ["one"] if verb == "play" => Kind::Video,
        ["one"] => Kind::Link,
        _ => return None,
    };
    Some(Step::Item { n, kind })
}

/// Two windows side by side, however it is put: "split the screen", "make x and y in split
/// view", "keep x on the left side and y on the right". Read from the whole sentence, as
/// its parts mean nothing alone. The names are left then right; "" is the window in front.
fn split(said: &[&str]) -> Option<Step> {
    const ASKS: &[&str] = &[
        "open", "make", "put", "show", "keep", "split", "go", "use", "set", "arrange", "place", "move", "have", "turn",
        "start", "enter", "display", "view", "side", "on", "bring", "launch", "do",
    ];
    const SMALL: &[&str] = &[
        "the", "a", "an", "my", "in", "into", "to", "as", "of", "at", "for", "me", "please", "both", "two", "them",
        "also", "then", "side", "sides", "half", "mode", "view", "screen", "screens", "window", "windows", "app",
        "apps", "together", "up", "other", "one", "using", "between", "is", "be", "should",
    ];
    let said: Vec<&str> = said.iter().copied().filter(|w| !FILLER.contains(w)).collect();
    if !said.first().is_some_and(|w| ASKS.contains(w)) {
        return None;
    }
    // Where "split screen" or "side by side" is said, and how many words that takes.
    let shown = |w: &&str| ["screen", "screens", "mode", "view", "window", "windows"].contains(w);
    let named = said.windows(3).position(|w| w == ["side", "by", "side"]).map(|at| (at, 3));
    let named = named.or_else(|| {
        let at = said.iter().position(|w| ["split", "split-screen", "splitscreen"].contains(w))?;
        // "split the bill" is not about windows.
        let next = said[at + 1..].iter().find(|w| !["the", "my", "this"].contains(w));
        (said[at] != "split" || next.is_none_or(|w| shown(w) || at > 0 && SMALL.contains(w))).then_some((at, 1))
    });
    let has = |word: &str| said.contains(&word);
    let mut words = said.clone();
    match named {
        Some((at, count)) => {
            // "the article about split screen" is a thing to open, not a way to open it.
            let before = said[..at].iter().rev().find(|w| !["the", "a", "my"].contains(w));
            let joins = |w: &&str| ["in", "into", "on", "as", "to", "and", "with"].contains(w) || ASKS.contains(w);
            if count == 1 && !before.is_none_or(joins) {
                return None;
            }
            words.splice(at..at + count, ["and"]);
        }
        None if has("left") && has("right") => {}
        None => return None,
    }
    enum Part {
        Name(String),
        Side(bool),
    }
    let mut parts: Vec<Part> = Vec::new();
    let mut name: Vec<&str> = Vec::new();
    for word in words.into_iter().chain(["and"]) {
        let side = ["left", "right"].contains(&word);
        let apart = side || ["and", "with", "on", "beside", "next", "keep", "put", "place"].contains(&word);
        if !apart {
            // "File Explorer window" is File Explorer, and a verb is only one before a name.
            if !SMALL.contains(&word) && !(name.is_empty() && ASKS.contains(&word)) {
                name.push(word);
            }
            continue;
        }
        if !name.is_empty() {
            let known = app_name(&name);
            parts.push(Part::Name(if ["it", "this", "that"].contains(&known.as_str()) {
                String::new()
            } else {
                known
            }));
            name.clear();
        }
        if side {
            parts.push(Part::Side(word == "left"));
        }
    }
    // "On the left x, on the right y", or "x on the left and y on the right".
    let side_first = matches!(parts.first(), Some(Part::Side(_)));
    let mut names: Vec<(String, Option<bool>)> = Vec::new();
    let mut side = None;
    for part in parts {
        match part {
            Part::Side(left) if side_first => side = Some(left),
            Part::Side(left) => {
                if let Some(last) = names.last_mut() {
                    last.1 = Some(left);
                }
            }
            Part::Name(name) => names.push((name, side.take())),
        }
    }
    let names = match names.as_slice() {
        [] if named.is_some() => Vec::new(),
        [(name, _)] if named.is_some() && name.is_empty() => Vec::new(),
        [(name, Some(true))] if named.is_some() => vec![name.clone(), String::new()],
        [(name, _)] if named.is_some() => vec![String::new(), name.clone()],
        [(first, a), (second, b)] if *a == Some(false) || *b == Some(true) => vec![second.clone(), first.clone()],
        [(first, _), (second, _)] => vec![first.clone(), second.clone()],
        _ => return None,
    };
    Some(Step::Split(names))
}

/// "increase the brightness", "make the screen dimmer", "the screen is too bright".
fn brightness(said: &[&str]) -> Option<Volume> {
    let screen = |w: &&str| ["screen", "display", "monitor"].contains(w);
    match said {
        [.., "too", "bright"] if said.iter().any(&screen) => return Some(Volume::Down(10)),
        [.., "too", "dark" | "dim"] if said.iter().any(&screen) => return Some(Volume::Up(10)),
        ["dim" | "darken", rest @ ..] if rest.iter().any(&screen) => {
            return brightness(&[&["decrease", "brightness"], rest].concat())
        }
        ["brighten", rest @ ..] if rest.iter().any(&screen) => {
            return brightness(&[&["increase", "brightness"], rest].concat())
        }
        _ => {}
    }
    if !said.iter().any(|w| ["brightness", "brighter", "dimmer", "darker"].contains(w)) {
        return None;
    }
    // The amounts are said as they are for the volume.
    let same: Vec<&str> = said
        .iter()
        .map(|w| match *w {
            "brightness" => "volume",
            "brighter" => "louder",
            "dimmer" | "darker" => "quieter",
            w if screen(&w) => "the",
            w => w,
        })
        .collect();
    volume(&same).filter(|change| !matches!(change, Volume::Mute | Volume::Unmute))
}

fn volume(said: &[&str]) -> Option<Volume> {
    const KNOWN: &[&str] = &[
        "increase",
        "decrease",
        "raise",
        "lower",
        "reduce",
        "turn",
        "bring",
        "put",
        "set",
        "make",
        "volume",
        "sound",
        "audio",
        "it",
        "that",
        "up",
        "down",
        "louder",
        "quieter",
        "softer",
        "the",
        "my",
        "a",
        "an",
        "by",
        "to",
        "at",
        "percent",
        "%",
        "lot",
        "much",
        "bit",
        "little",
        "slightly",
        "system",
        "computer",
        "pc",
        "laptop",
        "of",
        "some",
        "more",
        "full",
        "max",
        "maximum",
        "half",
        "level",
        "on",
        "off",
        "back",
        "mute",
        "unmute",
        "everything",
        "for",
        "me",
        "all",
        "way",
    ];
    let line = said.join(" ");
    if line.contains("too loud") {
        return Some(Volume::Down(10));
    }
    if [
        "can barely hear",
        "can hardly hear",
        "can't hear",
        "cannot hear",
        "can not hear",
        "too quiet",
        "volume is too low",
    ]
    .iter()
    .any(|p| line.contains(p))
    {
        return Some(Volume::Up(10));
    }
    let has = |any: &[&str]| said.iter().any(|w| any.contains(w));
    let number = number(said);
    let known = |w: &&str| KNOWN.contains(w) || word_number(w).is_some();
    if !said.iter().all(known) {
        return None;
    }
    let sound = has(&["volume", "sound", "audio"]);
    if has(&["unmute"]) || (sound && has(&["on"]) && has(&["back", "turn"])) {
        return Some(Volume::Unmute);
    }
    if has(&["mute"]) || (sound && has(&["off"])) {
        return Some(Volume::Mute);
    }
    if !sound && !has(&["it", "that", "louder", "quieter", "softer"]) {
        return None;
    }
    let up = has(&["increase", "raise", "up", "louder"]);
    let down = has(&["decrease", "lower", "reduce", "down", "quieter", "softer"]);
    let by = has(&["by"]);
    if !by && (has(&["to", "at", "set"]) || (!up && !down)) {
        if let Some(n) = number {
            return Some(Volume::Set(n));
        }
    }
    if sound && has(&["full", "max", "maximum"]) {
        return Some(Volume::Set(100));
    }
    if sound && has(&["half"]) {
        return Some(Volume::Set(50));
    }
    if has(&["all"]) && has(&["way"]) {
        return Some(Volume::Set(if down { 0 } else { 100 }));
    }
    let amount = number.unwrap_or(if has(&["lot", "much"]) {
        25
    } else if has(&["bit", "little", "slightly"]) {
        5
    } else {
        10
    });
    match (up, down) {
        (true, false) => Some(Volume::Up(amount)),
        (false, true) => Some(Volume::Down(amount)),
        _ => None,
    }
}

/// Screenshot, lock and snapping windows to a side.
fn screen_and_snap(said: &[&str]) -> Option<Vec<Step>> {
    let core: Vec<&str> = said.iter().copied().filter(|w| !["the", "a", "an", "my", "this"].contains(w)).collect();
    match core.as_slice() {
        ["screenshot"]
        | ["take" | "grab" | "capture", "screenshot"]
        | ["take", "screen", "shot"]
        | ["capture", "screen"] => return Some(vec![Step::Screenshot]),
        ["lock", "screen" | "computer" | "pc" | "laptop"] => return Some(vec![Step::Lock]),
        _ => {}
    }
    let (&verb, mut rest) = said.split_first()?;
    if !["snap", "move", "put", "place"].contains(&verb) {
        return None;
    }
    let who = |said: &[&str]| {
        let small = ["the", "my", "this", "that", "window", "app", "a"];
        let name: Vec<&str> = said.iter().copied().filter(|w| !small.contains(w)).collect();
        let name = app_name(&name);
        match name.as_str() {
            "" | "it" => Some(Who::Front),
            _ => (APPS.contains(&name.as_str())).then_some(Who::App(name)),
        }
    };
    loop {
        rest = match rest {
            [head @ .., "side" | "half"] | [head @ .., "of", "the", "screen"] => head,
            _ => break,
        };
    }
    let (mut head, side) = match rest {
        [head @ .., "left"] => (head, true),
        [head @ .., "right"] => (head, false),
        _ => return None,
    };
    if let [h @ .., "to" | "on", "the"] | [h @ .., "to" | "on"] = head {
        head = h;
    } else if verb != "snap" && head.last() != Some(&"it") {
        return None;
    }
    // "move left" alone says nothing about a window.
    if verb != "snap" && head.is_empty() {
        return None;
    }
    Some(vec![Step::Snap { left: side, who: who(head)? }])
}

/// The name of a well-known site at the start of `said`, and how many words it took.
fn site(said: &[&str]) -> Option<(&'static str, usize)> {
    let skip = usize::from(matches!(said.first(), Some(&("the" | "my"))));
    let (name, count) = match &said[skip..] {
        ["you", "tube", ..] => ("youtube", 2),
        ["google", "maps", ..] => ("maps", 2),
        ["google", "drive", ..] => ("drive", 2),
        ["google", "images", ..] => ("images", 2),
        ["youtube", ..] => ("youtube", 1),
        ["amazon", ..] => ("amazon", 1),
        ["wikipedia", ..] => ("wikipedia", 1),
        ["github", ..] => ("github", 1),
        ["reddit", ..] => ("reddit", 1),
        ["netflix", ..] => ("netflix", 1),
        ["instagram" | "insta", ..] => ("instagram", 1),
        ["facebook", ..] => ("facebook", 1),
        ["flipkart", ..] => ("flipkart", 1),
        ["stack", "overflow", ..] => ("stack overflow", 2),
        ["linkedin", ..] => ("linkedin", 1),
        ["maps", ..] => ("maps", 1),
        ["drive", ..] => ("drive", 1),
        ["images", ..] => ("images", 1),
        ["gmail" | "email" | "emails" | "mail" | "inbox", ..] => ("gmail", 1),
        ["twitter" | "x", ..] => ("twitter", 1),
        _ => return None,
    };
    Some((name, skip + count))
}

fn site_search(said: &[&str]) -> Option<Step> {
    let found = |site: &str, query: &[&str]| {
        let query = joined(query);
        (!query.is_empty()).then(|| Step::SearchSite { site: site.to_string(), query })
    };
    match said {
        ["directions", "to", q @ ..]
        | ["get" | "find" | "show", "directions", "to", q @ ..]
        | ["show" | "get" | "give", "me", "directions", "to", q @ ..] => return found("maps", q),
        ["find" | "search", "email" | "emails" | "mail", "from" | "about", q @ ..]
        | ["find" | "search", "the" | "my" | "that", "email" | "emails" | "mail", "from" | "about", q @ ..] => {
            return found("gmail", q)
        }
        _ => {}
    }
    let (verb, mut rest) = match said {
        ["look", "up", rest @ ..] => ("search", rest),
        ["show", "me", rest @ ..] => ("show", rest),
        [verb @ ("search" | "find" | "play"), rest @ ..] => (*verb, rest),
        _ => return None,
    };
    while let [head @ .., "for", "me"] = rest {
        rest = head;
    }
    // "search youtube for x"
    if verb == "search" {
        if let Some((name, count)) = site(rest) {
            let tail = &rest[count..];
            if let ["for", q @ ..] = tail {
                return found(name, q);
            }
            if ["youtube", "amazon", "wikipedia", "github", "reddit"].contains(&name)
                && !matches!(tail.first(), Some(&("on" | "in")))
            {
                return found(name, tail);
            }
        }
    }
    // "find x on amazon"
    let at = rest.iter().rposition(|w| ["on", "in", "at"].contains(w))?;
    let (name, count) = site(&rest[at + 1..])?;
    if at + 1 + count != rest.len() {
        return None;
    }
    let mut query = &rest[..at];
    while let ["for" | "it", tail @ ..] = query {
        query = tail;
    }
    if verb == "play" {
        if name != "youtube" {
            return None;
        }
        while let ["some" | "a" | "an" | "the", tail @ ..] = query {
            query = tail;
        }
        // "play the first video on youtube" is on screen.
        let pointing = ["first", "second", "third", "link", "button", "it", "this", "that"];
        let vague = ["song", "video", "music", "something", "anything"];
        if query.iter().any(|w| pointing.contains(w)) || query.iter().all(|w| vague.contains(w)) {
            return None;
        }
    }
    found(name, query)
}

/// "50", "50%", "fifty", "twenty-five".
fn word_number(word: &str) -> Option<u32> {
    const SMALL: [&str; 20] = [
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
    ];
    const TENS: [&str; 8] = ["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    if let Ok(n) = word.trim_end_matches('%').parse() {
        return Some(n);
    }
    if let Some((tens, unit)) = word.split_once('-') {
        return Some(word_number(tens)? + word_number(unit)?);
    }
    if word == "hundred" {
        return Some(100);
    }
    let small = SMALL.iter().position(|w| *w == word).map(|n| n as u32);
    small.or_else(|| TENS.iter().position(|w| *w == word).map(|n| 20 + 10 * n as u32))
}

fn number(said: &[&str]) -> Option<u8> {
    let mut total = None;
    for n in said.iter().filter_map(|w| word_number(w)) {
        total = Some(match total {
            // "one hundred" is 100; "twenty five" adds up.
            Some(t) if n == 100 => 100u32.max(t),
            Some(t) => u32::saturating_add(t, n),
            None => n,
        });
    }
    total.map(|n| n.min(100) as u8)
}

fn media(said: &[&str]) -> Option<Step> {
    let said = match said {
        ["start", "playing", ..] => &said[1..],
        other => other,
    };
    let core: Vec<&str> =
        said.iter().copied().filter(|w| !["the", "my", "this", "that", "current", "it"].contains(w)).collect();
    let media = |m| Some(Step::Media(m));
    if core.starts_with(&["hold", "music"]) || core.starts_with(&["hold", "song"]) {
        return media(Media::PauseMusic);
    }
    if said.contains(&"bored") && said.iter().any(|w| ["song", "track"].contains(w)) {
        return media(Media::Next);
    }
    match core.as_slice() {
        ["resume" | "unpause"]
        | ["resume", "music" | "song" | "playing" | "playback" | "video"]
        | ["continue", "playing" | "music" | "song"] => media(Media::Play),
        ["start", "music" | "song"] => Some(Step::Play(None)),
        ["pause"]
        | ["pause" | "stop", "video" | "playback" | "trailer" | "movie" | "youtube"]
        | ["pause" | "stop", "youtube", "video"]
        | ["stop", "playing"] => media(Media::Pause),
        ["pause" | "stop", "music" | "song" | "songs" | "track"] => media(Media::PauseMusic),
        ["pause" | "stop", "spotify"]
        | ["pause" | "stop", "spotify", "music" | "song" | "songs" | "track"]
        | ["pause" | "stop", "music" | "song" | "songs" | "track", "on" | "in" | "from", "spotify"] => {
            media(Media::PauseSpotify)
        }
        // "start this x trailer": one that is on screen.
        ["start" | "play" | "watch", .., "trailer" | "episode" | "clip"]
            if said.len() > 3 && ["this", "that"].contains(&said[1]) =>
        {
            Some(Step::Screen(format!("click {}", core[1..].join(" "))))
        }
        ["next"]
        | ["skip"]
        | ["next" | "skip", "song" | "track" | "one"]
        | ["play", "next"]
        | ["play", "next", "song" | "track"]
        | ["skip", "to", "next"]
        | ["skip", "to", "next", "song" | "track"] => media(Media::Next),
        ["previous"]
        | ["previous" | "last", "song" | "track"]
        | ["play", "previous" | "last", "song" | "track"]
        | ["play", "previous"]
        | ["go", "back", "to", "previous" | "last", "song" | "track"] => media(Media::Previous),
        ["playing" | "play", rest @ ..] => play(rest, said),
        _ => None,
    }
}

/// What follows "play"; `said` is the whole clause, small words and all.
fn play(core: &[&str], said: &[&str]) -> Option<Step> {
    const LOADED: &[&str] = &["music", "song", "songs", "track", "video", "playing", "currently", "paused", "play"];
    const ANY: &[&str] = &["a", "an", "any", "some", "one", "something", "anything"];
    // These point at something on screen, or somewhere other than Spotify.
    const ON_SCREEN: &[&str] = &["first", "second", "third", "link", "button", "video", "youtube", "again"];
    let mut rest: Vec<&str> = said[1..].to_vec();
    let mut spotify = false;
    while let [head @ .., "on" | "in" | "from" | "using", "spotify"] = rest.as_slice() {
        rest = head.to_vec();
        spotify = true;
    }
    while let [head @ .., "for", "me"] = rest.as_slice() {
        rest = head.to_vec();
    }
    if let ["me", ..] = rest.as_slice() {
        rest.remove(0);
    }
    let vague = rest.iter().any(|w| ANY.contains(w));
    let unnamed = rest
        .iter()
        .all(|w| LOADED.contains(w) || ANY.contains(w) || ["the", "my", "this", "that", "current", "it"].contains(w));
    if unnamed {
        // "play the music" means music, so Spotify; "play it", "play the video" and
        // "play the current music" mean what is already there.
        let music = rest.iter().any(|w| ["music", "songs", "song"].contains(w))
            && !rest.iter().any(|w| ["current", "currently", "paused", "this", "that", "video", "playing"].contains(w));
        return Some(match (spotify, vague || music) {
            (true, _) => Step::PlayMusic(None),
            (false, true) => Step::Play(None),
            (false, false) => Step::Media(Media::Play),
        });
    }
    if core.iter().any(|w| ON_SCREEN.contains(w)) {
        return None;
    }
    let song = |w: &str| w == "song" || w == "songs" || w == "track";
    let det = |w: &str| ["a", "an", "any", "some", "the", "one"].contains(&w);
    // "a song by x", "the song x"
    let lead = usize::from(rest.first().is_some_and(|w| det(w)));
    if rest.get(lead).is_some_and(|w| song(w)) {
        rest.drain(..=lead);
        if let ["by" | "called" | "named" | "from" | "of", ..] = rest.as_slice() {
            rest.remove(0);
        }
    } else if rest.last().is_some_and(|w| song(w)) && rest.first().is_some_and(|w| det(w)) {
        // "a young bs song"
        rest.remove(0);
        rest.pop();
    } else if rest.first() == Some(&"some") {
        rest.remove(0);
    }
    let query = joined(&rest);
    let query = (!query.is_empty()).then_some(query);
    Some(if spotify { Step::PlayMusic(query) } else { Step::Play(query) })
}

fn joined(said: &[&str]) -> String {
    said.join(" ").replace(" dot com", ".com")
}

const CTRL: u16 = 0x11;
const SHIFT: u16 = 0x10;
const ALT: u16 = 0x12;
const WIN: u16 = 0x5B;

/// Keyboard shortcuts.
fn keys(said: &[&str]) -> Option<Vec<Step>> {
    let core: Vec<&str> = said.iter().copied().filter(|w| !["the", "a", "my", "this", "that"].contains(w)).collect();
    let one = |name, codes| Some(vec![Step::Keys(name, codes)]);
    match said {
        ["zoom", "in"] => return one("zoom in", &[CTRL, 0xBB]),
        ["zoom", "out"] => return one("zoom out", &[CTRL, 0xBD]),
        ["reset", "zoom"] => return one("reset zoom", &[CTRL, 0x30]),
        ["find", query @ .., "on", "this" | "the", "page"] if !query.is_empty() => {
            return Some(vec![Step::Keys("find", &[CTRL, 0x46]), Step::Type(joined(query))]);
        }
        _ => {}
    }
    match core.as_slice() {
        ["scroll" | "go", "to", "top"] | ["scroll" | "go", "to", "top", "of", "page"] => {
            one("scroll to top", &[CTRL, 0x24])
        }
        ["scroll" | "go", "to", "bottom"] | ["scroll" | "go", "to", "bottom", "of", "page"] => {
            one("scroll to bottom", &[CTRL, 0x23])
        }
        ["page", "down"] => one("page down", &[0x22]),
        ["page", "up"] => one("page up", &[0x21]),
        ["new", "line" | "paragraph"] | ["next", "line"] => one("new line", &[SHIFT, 0x0D]),
        ["save"] | ["save", "it" | "file"] => one("save", &[CTRL, 0x53]),
        ["delete", "last", "word"] => one("delete word", &[CTRL, 0x08]),
        ["show", "all", "windows"] | ["task", "view"] | ["open" | "show", "task", "view"] => {
            one("task view", &[WIN, 0x09])
        }
        ["start", "menu"] | ["open" | "show", "start", "menu"] | ["open", "windows"] => one("start menu", &[WIN]),
        ["bookmark", "page"] => one("bookmark", &[CTRL, 0x44]),
        ["print"] | ["print", "page" | "it"] => one("print", &[CTRL, 0x50]),
        ["new" | "another", "tab"] | ["open", "new" | "another", "tab"] | ["go" | "switch", "to", "new", "tab"] => {
            one("new tab", &[CTRL, 0x54])
        }
        ["reopen", "it" | "that" | "them"]
        | ["undo", "close" | "closing"]
        | ["reopen", .., "tab"]
        | ["restore" | "open", .., "closed", "tab"] => one("reopen closed tab", &[CTRL, SHIFT, 0x54]),
        ["next", "tab"] | ["switch", "tab" | "tabs"] | ["go" | "switch", "to", "next", "tab"] => {
            one("next tab", &[CTRL, 0x09])
        }
        ["previous", "tab"] | ["go" | "switch", "to", "previous" | "last", "tab"] => {
            one("previous tab", &[CTRL, SHIFT, 0x09])
        }
        ["go", "back"] | ["go", "back", "page" | "one"] => one("go back", &[ALT, 0x25]),
        ["go", "forward"] | ["go", "forward", "page"] => one("go forward", &[ALT, 0x27]),
        ["refresh" | "reload"] | ["refresh" | "reload", "page" | "it" | "tab"] => one("refresh", &[0x74]),
        ["copy"]
        | ["copy", "it" | "text" | "file" | "folder" | "selected"]
        | ["copy", "selected", "file" | "folder" | "files"] => one("copy", &[CTRL, 0x43]),
        ["paste"] | ["paste", "it" | "text" | "file" | "folder" | "here"] => one("paste", &[CTRL, 0x56]),
        ["cut"] | ["cut", "it" | "text" | "file" | "folder" | "selected"] => one("cut", &[CTRL, 0x58]),
        ["undo"] | ["undo", "it"] => one("undo", &[CTRL, 0x5A]),
        ["redo"] | ["redo", "it"] => one("redo", &[CTRL, 0x59]),
        ["select", "all"]
        | ["select", "all", "text"]
        | ["select", "everything"]
        | ["select", "what", "you", .., "written" | "typed" | "wrote"] => one("select all", &[CTRL, 0x41]),
        ["switch", "window" | "windows"] | ["switch", "to", "next", "window"] | ["alt", "tab"] => {
            one("switch window", &[ALT, 0x09])
        }
        ["clear", "it" | "text" | "box"] | ["clear", "text", "box" | "field"] => {
            Some(vec![Step::Keys("clear text", &[CTRL, 0x41]), Step::Keys("delete text", &[0x2E])])
        }
        ["escape"] => one("escape", &[0x1B]),
        ["press" | "hit" | "click", key] | ["press" | "hit" | "click", key, "key"] => match *key {
            "enter" => one("press enter", &[0x0D]),
            "escape" | "esc" => one("escape", &[0x1B]),
            "tab" => one("press tab", &[0x09]),
            "space" | "spacebar" => one("press space", &[0x20]),
            "delete" => one("press delete", &[0x2E]),
            _ => None,
        },
        _ => None,
    }
}

fn search(said: &[&str]) -> Option<Vec<Step>> {
    let (web, mut rest) = match said {
        ["google", rest @ ..] | ["look", "up", rest @ ..] | ["find", "out", rest @ ..] => (true, rest),
        ["search", "google" | "online", rest @ ..]
        | ["search", "the", "web" | "internet", rest @ ..]
        | ["search", "on", "google", rest @ ..] => (true, rest),
        ["search" | "find", rest @ ..] => (false, rest),
        _ => return None,
    };
    if said == ["search", "google"] {
        return Some(vec![Step::Open("google".into())]);
    }
    let youtube = matches!(rest, ["youtube" | "you", ..]);
    if let ["youtube", tail @ ..] | ["you", "tube", tail @ ..] = rest {
        rest = tail;
    }
    while let ["for" | "it", tail @ ..] = rest {
        rest = tail;
    }
    let mut web = web;
    loop {
        rest = match rest {
            [head @ .., "on" | "in", "google"]
            | [head @ .., "on", "the", "web" | "internet"]
            | [head @ .., "online"] => {
                web = true;
                head
            }
            [head @ .., "for", "me"] => head,
            _ => break,
        };
    }
    let query = joined(rest);
    let mut steps = Vec::new();
    if youtube {
        steps.push(Step::Open("youtube".into()));
    }
    if !query.is_empty() {
        steps.push(if web { Step::SearchWeb(query) } else { Step::Search(query) });
    }
    (!steps.is_empty()).then_some(steps)
}

/// Names that are surely a program's window.
pub(crate) const APPS: &[&str] = &[
    "browser",
    "chrome",
    "edge",
    "firefox",
    "brave",
    "opera",
    "spotify",
    "notepad",
    "file explorer",
    "terminal",
    "powershell",
    "vs code",
    "visual studio code",
    "code",
    "word",
    "excel",
    "powerpoint",
    "outlook",
    "teams",
    "discord",
    "slack",
    "whatsapp",
    "telegram",
    "zoom",
    "calculator",
    "paint",
    "settings",
    "task manager",
    "vlc",
];

/// One name for the things people call by several.
pub(crate) fn app_name(said: &[&str]) -> String {
    let name = said.join(" ");
    match name.as_str() {
        "default browser" | "web browser" | "internet browser" => "browser",
        "microsoft edge" | "edge browser" | "browser edge" => "edge",
        "google chrome" | "chrome browser" | "browser chrome" => "chrome",
        "chat gpt" => "chatgpt",
        "clod" | "clot" | "claud" => "claude",
        // As it is often misheard.
        "wheel score" | "your score" | "vs score" | "v s code" | "bs code" | "vs court" | "visual studio code" => {
            "vs code"
        }
        "you tube" => "youtube",
        "command line" | "command prompt" | "console" => "terminal",
        _ => return name,
    }
    .to_string()
}

fn window(said: &[&str]) -> Option<Step> {
    const SMALL: &[&str] = &[
        "the",
        "my",
        "this",
        "that",
        "a",
        "an",
        "whole",
        "entire",
        "current",
        "existing",
        "window",
        "windows",
        "app",
        "apps",
        "application",
        "applications",
        "down",
        "of",
        "up",
        "back",
        "maybe",
        "for",
        "me",
        "on",
    ];
    if said == ["show", "desktop"]
        || said == ["show", "the", "desktop"]
        || said == ["go", "to", "the", "desktop"]
        || said == ["go", "to", "desktop"]
    {
        return Some(Step::Window(Verb::Minimize, Who::All));
    }
    let full = said.contains(&"fullscreen") || said.join(" ").contains("full screen");
    let filling = [
        "make",
        "it",
        "go",
        "full",
        "screen",
        "fullscreen",
        "the",
        "this",
        "window",
        "put",
        "in",
        "into",
        "to",
        "enter",
    ];
    if full && said.iter().all(|w| filling.contains(w)) {
        return Some(Step::Window(Verb::Maximize, Who::Front));
    }
    let (&first, rest) = said.split_first()?;
    let (verb, rest) = match (first, rest) {
        ("close", rest) => (Verb::Close, rest),
        ("minimize" | "minimise" | "hide", rest) => (Verb::Minimize, rest),
        ("maximize" | "maximise", rest) => (Verb::Maximize, rest),
        ("restore" | "show", rest) => (Verb::Restore, rest),
        ("bring", rest) if rest.contains(&"back") || rest.contains(&"up") => (Verb::Restore, rest),
        ("focus", rest) => (Verb::Focus, rest),
        _ => return None,
    };
    let has = |w| rest.contains(&w);
    if verb == Verb::Close {
        if has("tabs") {
            return None;
        }
        if has("tab") {
            return Some(Step::Keys("close tab", &[CTRL, 0x57]));
        }
        if has("popup") || has("dialog") || has("dialogue") || has("pop-up") || (has("pop") && has("up")) {
            return Some(Step::Dismiss);
        }
    }
    if has("all") || has("everything") {
        // Closing everything is too much to do unasked.
        return (verb == Verb::Minimize).then_some(Step::Window(verb, Who::All));
    }
    // "minimize the screen" is the window in front.
    let sized = matches!(first, "minimize" | "minimise" | "maximize" | "maximise");
    let name: Vec<&str> = rest.iter().copied().filter(|w| !SMALL.contains(w) && !(sized && *w == "screen")).collect();
    let name = match app_name(&name) {
        n if n == "explorer" => "file explorer".to_string(),
        n => n,
    };
    if ["", "it", "folder"].contains(&name.as_str()) {
        if verb == Verb::Close && !has("window") && !has("windows") && !has("app") && !has("application") {
            return Some(Step::CloseThis);
        }
        let pointed = !rest.is_empty() || matches!(first, "close" | "minimize" | "minimise" | "maximize" | "maximise");
        return pointed.then_some(Step::Window(verb, Who::Front));
    }
    let part = ["sidebar", "panel", "menu", "chat", "bar", "section", "video"];
    let sizing = matches!(first, "minimize" | "minimise" | "maximize" | "maximise")
        && name.split(' ').count() <= 3
        && !name.split(' ').any(|w| part.contains(&w));
    (APPS.contains(&name.as_str()) || sizing).then_some(Step::Window(verb, Who::App(name)))
}

fn open(said: &[&str]) -> Option<Step> {
    // These name a thing on screen, not a program or a site.
    const ON_SCREEN: &[&str] = &[
        "it", "first", "second", "third", "last", "next", "previous", "link", "message", "result", "page", "top",
        "bottom", "mode", "tab", "one", "and",
    ];
    let mut rest = match said {
        ["reopen", "them" | "it", rest @ ..] if !rest.is_empty() => rest,
        ["open" | "launch" | "start" | "visit" | "reopen", rest @ ..]
        | ["go" | "switch", "to", rest @ ..]
        | ["take", "me", "to", rest @ ..] => rest,
        _ => return None,
    };
    while let ["my" | "the" | "a" | "an", tail @ ..] = rest {
        rest = tail;
    }
    loop {
        rest = match rest {
            [head @ .., "app" | "application" | "website"] | [head @ .., "for", "me"] => head,
            [head @ .., "in", "new", "tab"] | [head @ .., "in", "a", "new", "tab"] => head,
            [head @ .., "in" | "on", "browser"]
            | [head @ .., "in" | "on", "my" | "the" | "default", "browser"]
            | [head @ .., "in" | "on", "my" | "the", "default", "browser"] => head,
            _ => break,
        };
    }
    let name = app_name(rest);
    let pointing = matches!(rest.first(), Some(&("this" | "that")));
    if name.is_empty() || pointing || rest.len() > 5 || rest.iter().any(|w| ON_SCREEN.contains(w)) {
        return None;
    }
    Some(Step::Open(name.replace(" dot com", ".com")))
}

/// Is this name, all of it, a site that can be searched?
fn site_named(name: &str) -> Option<&'static str> {
    let words: Vec<&str> = name.split(' ').collect();
    site(&words).filter(|(_, count)| *count == words.len()).map(|(site, _)| site)
}

/// Joins up steps that say the same thing.
pub(crate) fn tidy(steps: Vec<Step>) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    for step in steps {
        match (out.last(), &step) {
            // Playing opens Spotify by itself.
            (Some(Step::Open(app)), Step::PlayMusic(_)) if app == "spotify" => {
                out.pop();
            }
            // "Open Spotify and play x" names Spotify.
            (Some(Step::Open(app)), Step::Play(query)) if app == "spotify" => {
                let query = query.clone();
                out.pop();
                out.push(Step::PlayMusic(query));
                continue;
            }
            (Some(Step::Open(app)), Step::Media(Media::Play)) if app == "spotify" => {
                out.pop();
                out.push(Step::PlayMusic(None));
                continue;
            }
            // "Switch to Spotify and pause it": not the video playing elsewhere.
            (Some(Step::Open(app)), Step::Media(Media::Pause)) if app == "spotify" => {
                out.push(Step::Media(Media::PauseSpotify));
                continue;
            }
            // "Open my browser and go to incognito mode" is one private window.
            (Some(Step::Open(app)), Step::Open(next))
                if next == "private window"
                    && ["browser", "chrome", "edge", "firefox", "brave"].contains(&app.as_str()) =>
            {
                out.pop();
            }
            (Some(Step::Open(app)), Step::Search(query))
                if ["google", "browser", "chrome", "edge"].contains(&app.as_str()) =>
            {
                out.pop();
                out.push(Step::SearchWeb(query.clone()));
                continue;
            }
            // Searching already submits.
            (Some(Step::Search(_) | Step::SearchWeb(_) | Step::SearchSite { .. }), Step::Keys("press enter", _)) => {
                continue
            }
            // "open youtube and search for x" is one search.
            (Some(Step::Open(app)), Step::Search(query)) if site_named(app).is_some() => {
                let site = site_named(app).unwrap_or_default().to_string();
                let query = query.clone();
                out.pop();
                out.push(Step::SearchSite { site, query });
                continue;
            }
            (Some(Step::Open(app)), Step::Play(Some(query))) if app == "youtube" => {
                // "play in and search" is a sentence that broke down: just open it.
                if query.split(' ').all(|w| ["in", "and", "search", "the"].contains(&w)) {
                    continue;
                }
                let query = query.clone();
                out.pop();
                out.push(Step::SearchSite { site: "youtube".into(), query });
                out.push(FIRST_VIDEO);
                continue;
            }
            (Some(Step::Open(app)), Step::SearchSite { site, .. }) if site_named(app) == Some(site.as_str()) => {
                out.pop();
            }
            (Some(Step::Keys("select all", _)), Step::Screen(words)) if words.eq_ignore_ascii_case("delete it") => {
                out.push(Step::Keys("delete text", &[0x2E]));
                continue;
            }
            // Said twice, once with the name: "close chrome. close the window."
            (Some(Step::Window(a, Who::App(_))), Step::Window(b, Who::Front)) if a == b => continue,
            (Some(Step::Window(a, Who::Front)), Step::Window(b, Who::App(_))) if a == b => {
                out.pop();
            }
            (Some(last @ (Step::Open(_) | Step::Window(..))), _) if *last == step => continue,
            _ => {}
        }
        out.push(step);
    }
    out
}

#[cfg(test)]
mod everyday;

#[cfg(test)]
mod tests {
    use super::Step::{
        Ask, CloseSite, Item, Keys, Media as M, Open, Play, PlayMusic, Playlist, Screen, Search, SearchWeb, Sound,
        Window,
    };
    use super::Volume::{Down, Mute, Set, Unmute, Up};
    use super::*;

    use crate::assistant::Task;

    fn assist(task: Task) -> Vec<Step> {
        vec![Step::Assist(task)]
    }

    fn check(cases: &[(&str, Vec<Step>)]) {
        let mut wrong = Vec::new();
        for (said, want) in cases {
            let got = parse(said).unwrap_or_default();
            if &got != want {
                wrong.push(format!("{said:?}: got {got:?}, want {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    fn v(volume: Volume) -> Vec<Step> {
        vec![Step::Volume(volume)]
    }
    fn open_(name: &str) -> Vec<Step> {
        vec![Open(name.into())]
    }
    fn song(q: &str) -> Vec<Step> {
        vec![Play(Some(q.into()))]
    }
    fn win(verb: Verb, app: &str) -> Vec<Step> {
        let who = match app {
            "" => Who::Front,
            "*" => Who::All,
            app => Who::App(app.into()),
        };
        vec![Window(verb, who)]
    }
    fn key(name: &'static str, codes: &'static [u16]) -> Vec<Step> {
        vec![Keys(name, codes)]
    }
    fn screen(words: &str) -> Vec<Step> {
        vec![Screen(words.into())]
    }
    fn clear() -> Vec<Step> {
        vec![Keys("clear text", &[CTRL, 0x41]), Keys("delete text", &[0x2E])]
    }

    #[test]
    fn a_refusal_calls_it_off() {
        for said in [
            "No.",
            "No, don't close.",
            "Don't close stop, stop",
            "Don't...",
            "No, stop.",
            "Cancel.",
            "do not close that window",
            "Close all, no, wait",
            "Don’t close the garden tab",
        ] {
            assert!(refuses(said), "{said}");
        }
        for said in [
            "No, close it",
            "stop the music",
            "don't close this, close the other tab",
            "no, open Notepad",
            "close it",
            "I don't know",
            "don't stop the music",
            "cancel the order",
        ] {
            assert!(!refuses(said), "{said}");
        }
    }

    #[test]
    fn closing_means_the_tab_that_was_named() {
        let site = |name: &str| vec![CloseSite(name.into())];
        let tab = |at: i32, close: bool| vec![Step::Tab { at, close }];
        check(&[
            ("Close garden portal.", site("garden portal")),
            ("Close garden workbench", site("garden workbench")),
            ("Close Gemini", site("gemini")),
            ("Close these two", site("two")),
            ("Close the new tab.", tab(0, true)),
            ("Close the last tab.", tab(-1, true)),
            ("Close last tab to", tab(-1, true)),
            ("Open the second last tab.", tab(-2, false)),
            ("close the third tab", tab(3, true)),
            ("close the last two tabs", [tab(-1, true), tab(-1, true)].concat()),
            ("Close this tab also", vec![Keys("close tab", &[CTRL, 0x57])]),
            ("Close.", vec![Step::CloseThis]),
            ("Close this.", vec![Step::CloseThis]),
            ("Close this window.", win(Verb::Close, "")),
            ("Switch the Spotify tab.", vec![Open("spotify".into())]),
            ("Switch to the garden plans tab", vec![Open("garden plans".into())]),
            ("Reopen Spotify.", vec![Open("spotify".into())]),
            ("Reopen the Microsoft Edge", vec![Open("edge".into())]),
            ("Reopen them my browser", vec![Open("browser".into())]),
        ]);
    }

    #[test]
    fn music_is_not_the_video() {
        check(&[
            ("Pause the Spotify music.", vec![M(Media::PauseSpotify)]),
            ("Pause the music", vec![M(Media::PauseMusic)]),
            ("Pause the video", vec![M(Media::Pause)]),
            ("Switch to Spotify and pause it.", vec![Open("spotify".into()), M(Media::PauseSpotify)]),
            (
                "Yeah, pause the music and start this Garden trailer.",
                vec![M(Media::PauseMusic), Screen("click garden trailer".into())],
            ),
        ]);
    }

    #[test]
    fn parts_of_apps_and_full_screen() {
        let feature = |app: &str, what: &str, said: &str| {
            Some(vec![Step::Feature { app: app.into(), what: what.into(), said: said.into() }])
        };
        assert_eq!(parse("Open VS Code settings"), feature("vs code", "settings", "open settings"));
        assert_eq!(
            parse("Open VS Code extension and click Update."),
            Some(vec![
                Step::Feature { app: "vs code".into(), what: "extension".into(), said: "open extension".into() },
                Screen("click Update".into())
            ])
        );
        assert_eq!(parse("Format the document."), feature("", "format the document", "format the document"));
        let big = Some(vec![Open("vs code".into()), Step::Window(Verb::Maximize, Who::App("vs code".into()))]);
        assert_eq!(parse("Open VS Code in full screen."), big);
        assert_eq!(parse("Open your score in full screen."), big);
        assert_eq!(
            parse("Maximize wheel score."),
            Some(vec![Step::Window(Verb::Maximize, Who::App("vs code".into()))])
        );
        assert_eq!(parse("Open VS Code"), Some(vec![Open("vs code".into())]));
        assert_eq!(parse("open bluetooth settings"), Some(vec![Open("bluetooth settings".into())]));
    }

    #[test]
    fn splits_copies_and_makes() {
        let split = |names: &[&str]| Some(vec![Step::Split(names.iter().map(|n| n.to_string()).collect())]);
        assert_eq!(parse("Open in split mode."), split(&[]));
        assert_eq!(parse("Split the screen."), split(&[]));
        assert_eq!(parse("Open Notepad in split screen."), split(&["", "notepad"]));
        for said in [
            "Make VS Code and File Explorer in split mode view.",
            "put VS Code and File Explorer side by side",
            "Keep VS Code on the left side and File Explorer on the right side.",
            "Open File Explorer on the right and VS Code on the left in split screen",
        ] {
            assert_eq!(parse(said), split(&["vs code", "file explorer"]), "{said}");
        }
        assert_eq!(
            parse("Open split mode and, uh, on the left side, keep the file explorer and on the right side, keep the VS Code."),
            split(&["file explorer", "vs code"])
        );
        assert_eq!(parse("put this on the left and Notepad on the right"), split(&["", "notepad"]));
        assert_eq!(parse("split screen with Notepad"), split(&["", "notepad"]));
        for said in
            ["open the article about split screen", "type split the screen", "split the bill", "snap this to the left"]
        {
            assert!(!matches!(parse(said).as_deref(), Some([Step::Split(_)])), "{said}");
        }
        assert_eq!(parse("open Chrome and Notepad side by side"), split(&["chrome", "notepad"]));
        assert_eq!(parse("Copy this."), Some(vec![Keys("copy", &[CTRL, 0x43])]));
        assert_eq!(parse("copy the text"), Some(vec![Keys("copy", &[CTRL, 0x43])]));
        assert_eq!(parse("copy and paste it"), Some(vec![Keys("copy", &[CTRL, 0x43]), Keys("paste", &[CTRL, 0x56])]));
        assert_eq!(
            parse("Copy the Galileo folder."),
            Some(vec![Step::CopyFile { name: "galileo".into(), cut: false }])
        );
        let made =
            |name: Option<&str>, ending| Some(vec![Step::Create { name: name.map(String::from), ending, place: None }]);
        assert_eq!(parse("Create a new file."), made(None, "txt"));
        assert_eq!(parse("Uh, make a new folder called Summer Trips."), made(Some("Summer Trips"), ""));
        assert_eq!(parse("Edit the Notes file."), Some(vec![Step::EditFile("Notes".into())]));
    }

    #[test]
    fn brightness_is_not_volume() {
        for (said, change) in [
            ("Increase the brightness.", Up(10)),
            ("increase brightness", Up(10)),
            ("Set the brightness to 70 percent", Set(70)),
            ("turn the screen brightness down a little", Down(5)),
            ("make the screen brighter", Up(10)),
            ("dim the screen", Down(10)),
            ("the screen is too bright", Down(10)),
            ("full brightness", Set(100)),
        ] {
            assert_eq!(parse(said), Some(vec![Step::Brightness(change)]), "{said}");
        }
        assert_eq!(parse("increase the volume"), Some(v(Up(10))));
        assert_eq!(follow_up("a bit more", &[Step::Brightness(Up(10))]), Some(vec![Step::Brightness(Up(10))]));
    }

    #[test]
    fn opening_is_not_selecting() {
        for said in
            ["Open Galileo folder.", "Uh, no, open the Galileo folder.", "Double click to open the Galileo folder"]
        {
            assert!(opens(said), "{said}");
            assert!(!corrects(said), "{said}");
        }
        for said in ["click Galileo", "select the Galileo folder", "open"] {
            assert!(!opens(said), "{said}");
        }
        assert!(corrects("open the red folder, no, the blue one"));
        assert_eq!(undoubled("Double click to open the Galileo folder"), "open the galileo folder");
        assert_eq!(undoubled("double click on Galileo"), "open galileo");
        assert_eq!(undoubled("click Galileo"), "click Galileo");
        for said in ["Yeah, open it.", "Open it.", "Uh, double click.", "Double click it.", "open this folder"] {
            assert_eq!(parse(said), Some(vec![Step::OpenSelected]), "{said}");
        }
        assert_eq!(parse("Uh, no, open the Galileo folder."), Some(vec![Step::Open("galileo folder".into())]));
    }

    #[test]
    fn sound() {
        check(&[
            ("Increase the volume.", v(Up(10))),
            ("turn it up", v(Up(10))),
            ("Uh, louder please", v(Up(10))),
            ("volume up", v(Up(10))),
            ("raise the sound", v(Up(10))),
            ("turn up the volume a lot", v(Up(25))),
            ("make it a little quieter", v(Down(5))),
            ("Can you turn it down?", v(Down(10))),
            ("lower the volume by 20", v(Down(20))),
            ("increase the volume by twenty five", v(Up(25))),
            ("set volume to 50 percent", v(Set(50))),
            ("volume fifty", v(Set(50))),
            ("set the sound to 30%", v(Set(30))),
            ("full volume", v(Set(100))),
            ("max volume please", v(Set(100))),
            ("mute", v(Mute)),
            ("mute the sound", v(Mute)),
            ("unmute it", v(Unmute)),
            ("it's too loud", v(Down(10))),
            ("I can't hear anything", v(Up(10))),
            ("increase the font size", screen("increase the font size")),
            ("open volume settings", open_("volume settings")),
            ("make it bigger", screen("make it bigger")),
        ]);
    }

    #[test]
    fn music() {
        check(&[
            ("play", vec![M(Media::Play)]),
            ("Play the music.", vec![Play(None)]),
            ("Play the playlist that was playing before.", vec![Play(None)]),
            ("start the playlist", vec![Play(None)]),
            ("Play the first playlist.", vec![Playlist(Which::Nth(1))]),
            ("play my chill playlist", vec![Playlist(Which::Named("chill".into()))]),
            ("resume the music", vec![M(Media::Play)]),
            ("hold the music for a sec", vec![M(Media::PauseMusic)]),
            ("I'm bored of this song", vec![M(Media::Next)]),
            ("Unmute this.", vec![Sound { on: true, tab: false }]),
            ("Unmute the video.", vec![Sound { on: true, tab: false }]),
            ("Click the unmute button.", vec![Sound { on: true, tab: false }]),
            ("mute the tab", vec![Sound { on: false, tab: true }]),
            ("Close YouTube.", vec![CloseSite("youtube".into())]),
            ("Close YouTube tab.", vec![CloseSite("youtube".into())]),
            ("Close Spotify a tab.", vec![CloseSite("spotify".into())]),
            ("Close the Spotify tab.", vec![CloseSite("spotify".into())]),
            ("Close the garden plans tab.", vec![CloseSite("garden plans".into())]),
            ("Close the current tab.", vec![Keys("close tab", &[CTRL, 0x57])]),
            ("Check whose, uh, account is this.", vec![Ask("Check whose, uh, account is this".into())]),
            ("Open Windows.", vec![Keys("start menu", &[0x5B])]),
            ("Go to the first news.", vec![Item { n: 1, kind: Kind::Link }]),
            ("Play the current music.", vec![M(Media::Play)]),
            ("Play it play.", vec![M(Media::Play)]),
            ("resume", vec![M(Media::Play)]),
            ("continue playing", vec![M(Media::Play)]),
            ("pause the song", vec![M(Media::PauseMusic)]),
            ("stop the music", vec![M(Media::PauseMusic)]),
            ("next track", vec![M(Media::Next)]),
            ("skip this song", vec![M(Media::Next)]),
            ("previous song", vec![M(Media::Previous)]),
            ("last song", vec![M(Media::Previous)]),
            ("play a song", vec![Play(None)]),
            ("Play one song.", vec![Play(None)]),
            ("play music on Spotify", vec![PlayMusic(None)]),
            ("play a young BS song.", song("young bs")),
            ("play shape of you", song("shape of you")),
            (
                "can you play Blinding Lights by The Weeknd on spotify",
                vec![PlayMusic(Some("blinding lights by the weeknd".into()))],
            ),
            ("play some Arijit Singh", song("arijit singh")),
            ("play the song Believer", song("believer")),
            ("play salt and pepper", song("salt and pepper")),
            ("play despacito and turn it up", vec![Play(Some("despacito".into())), Step::Volume(Up(10))]),
            ("open Spotify and play shape of you", vec![PlayMusic(Some("shape of you".into()))]),
            ("open spotify and play a song", vec![PlayMusic(None)]),
            ("Open Spotify, then play the song", vec![PlayMusic(None)]),
            ("open spotify and play music", vec![PlayMusic(None)]),
            ("click next", screen("click next")),
            ("press play", screen("press play")),
            ("next page", screen("next page")),
            ("play the first video", item_(1, Kind::Video)),
        ]);
    }

    #[test]
    fn opening_and_searching() {
        check(&[
            ("Open my browser.", open_("browser")),
            ("open browser", open_("browser")),
            ("launch the default browser", open_("browser")),
            ("Uh, I asked to open my browser.", open_("browser")),
            ("I am asking to open my browser Edge.", open_("edge")),
            ("Microsoft Edge. Open Microsoft Edge.", open_("edge")),
            ("start google chrome", open_("chrome")),
            ("Open Chrome browser.", open_("chrome")),
            ("Hello, Open Chrome.", open_("chrome")),
            ("Open Chat GPT.", open_("chatgpt")),
            ("take me to You Tube", open_("youtube")),
            ("switch to VS Code", open_("vs code")),
            ("go to the whatsapp app", open_("whatsapp")),
            ("open a new document", open_("new document")),
            ("Open.spotify.com.", open_("spotify.com")),
            ("open spotify in my default browser", open_("spotify")),
            ("Go to Microsoft Edge and open Spotify.", vec![Open("edge".into()), Open("spotify".into())]),
            ("open the first link", item_(1, Kind::Link)),
            ("open this message", screen("open this message")),
            ("Search for Spotify.", vec![Search("spotify".into())]),
            ("Search Spotify dot com.", vec![Search("spotify.com".into())]),
            ("Search Spotify and hit enter.", vec![Search("spotify".into())]),
            ("Yeah, search for it: Young DSA.", vec![Search("young dsa".into())]),
            ("find cheap flights", vec![Search("cheap flights".into())]),
            ("google the weather today", vec![SearchWeb("the weather today".into())]),
            ("search the web for rust lifetimes", vec![SearchWeb("rust lifetimes".into())]),
            ("look up pasta recipes", vec![SearchWeb("pasta recipes".into())]),
            ("Uh, search Google.", open_("google")),
            ("search youtube for lofi beats", at("youtube", "lofi beats")),
            ("search for cats and dogs", vec![Search("cats and dogs".into())]),
            ("open youtube and search for cats", at("youtube", "cats")),
        ]);
    }

    #[test]
    fn windows() {
        use Verb::{Close, Maximize, Minimize, Restore};
        check(&[
            ("minimize the browser", win(Minimize, "browser")),
            ("minimize", win(Minimize, "")),
            ("minimize it", win(Minimize, "")),
            ("Minimize the window.", win(Minimize, "")),
            ("Minimize, uh, all the apps.", win(Minimize, "*")),
            ("minimise everything", win(Minimize, "*")),
            ("show the desktop", win(Minimize, "*")),
            ("Minimize a file explorer.", win(Minimize, "file explorer")),
            ("Uh, minimize the VS Code.", win(Minimize, "vs code")),
            ("Minimize this, uh, command line.", win(Minimize, "terminal")),
            ("hide spotify", win(Minimize, "spotify")),
            ("bring back the browser", win(Restore, "browser")),
            ("restore Chrome", win(Restore, "chrome")),
            ("make it full screen", win(Maximize, "")),
            ("maximise the browser", win(Maximize, "browser")),
            ("Close it, please.", vec![Step::CloseThis]),
            ("No, close the whole window.", win(Close, "")),
            ("Close Chrome app.", win(Close, "chrome")),
            ("Close the whole window of the Chrome.", win(Close, "chrome")),
            ("Close the terminal maybe.", win(Close, "terminal")),
            ("Uh, close my ex- ex- existing browser window.", win(Close, "browser")),
            ("Uh, no, I, I asked to close the Chrome whole window. Close the whole window.", win(Close, "chrome")),
            ("close everything", screen("close everything")),
            ("close the sidebar", screen("close the sidebar")),
            ("close the popup", vec![Step::Dismiss]),
            ("Close the tab.", key("close tab", &[CTRL, 0x57])),
        ]);
    }

    #[test]
    fn shortcuts() {
        check(&[
            ("open new tab", key("new tab", &[CTRL, 0x54])),
            ("Go to new tab.", key("new tab", &[CTRL, 0x54])),
            ("reopen the closed tab", key("reopen closed tab", &[CTRL, SHIFT, 0x54])),
            ("next tab", key("next tab", &[CTRL, 0x09])),
            ("go back", key("go back", &[ALT, 0x25])),
            ("Go forward.", key("go forward", &[ALT, 0x27])),
            ("reload the page", key("refresh", &[0x74])),
            ("copy that", key("copy", &[CTRL, 0x43])),
            ("select all", key("select all", &[CTRL, 0x41])),
            ("switch window", key("switch window", &[ALT, 0x09])),
            ("uh, backspace", vec![Step::Backspace(1)]),
            ("backspace twice", vec![Step::Backspace(2)]),
            ("Backspace three words.", vec![Step::Backspace(3)]),
            ("press backspace", vec![Step::Backspace(1)]),
            ("type backspace", vec![Step::Type("backspace".into())]),
            ("type hello world backspace", vec![Step::Type("hello world backspace".into())]),
            ("write down close the window", vec![Step::Type("close the window".into())]),
            ("type close the window", vec![Step::Type("close the window".into())]),
            ("and hit enter.", key("press enter", &[0x0D])),
            ("press the escape key", key("escape", &[0x1B])),
            ("Clear it.", clear()),
            ("Clear the, uh, text box.", clear()),
            ("Delete what you have written.", vec![Step::Unwrite]),
            ("Remove what you have written it.", vec![Step::Unwrite]),
            (
                "Select, uh, select what you have written and delete it.",
                vec![Keys("select all", &[CTRL, 0x41]), Keys("delete text", &[0x2E])],
            ),
        ]);
    }

    #[test]
    fn screen_and_compound() {
        check(&[
            ("Click OK.", screen("Click OK")),
            ("Uh, click the first link.", item_(1, Kind::Link)),
            ("click undo", screen("click undo")),
            ("right click the folder", screen("right click the folder")),
            ("delete it", screen("delete it")),
            ("delete this message", screen("delete this message")),
            ("save", key("save", &[CTRL, 0x53])),
            ("Scroll down.", screen("Scroll down")),
            ("set the subject to weekly update", screen("set the subject to weekly update")),
            ("turn on dark mode", screen("turn on dark mode")),
            ("answer this one", screen("answer this one")),
            ("get rid of this message", screen("get rid of this message")),
            ("No, you draft a letter.", assist(Task::Write("draft a letter".into()))),
            ("type salt and then open chrome", typed("salt and then open chrome")),
            (
                "open notepad and type hello and goodbye",
                vec![Open("notepad".into()), Step::Type("hello and goodbye".into())],
            ),
            (
                "close the new tab and search for Spotify dot com.",
                vec![Step::Tab { at: 0, close: true }, Search("spotify.com".into())],
            ),
            ("copy it, then paste it", vec![Keys("copy", &[CTRL, 0x43]), Keys("paste", &[CTRL, 0x56])]),
            ("open chrome after that mute", vec![Open("chrome".into()), Step::Volume(Mute)]),
        ]);
    }

    #[test]
    fn chatter_is_ignored() {
        for said in [
            "",
            "uh",
            "Uh...",
            "um, let me think",
            "there we go",
            "you",
            "okay",
            "and two",
            "yes",
            "thanks",
            "Hello.",
            "No, no, no, no, no.",
            "I come get now, but hey guys.",
            "And I say what was it again?",
            "You gotta become good at the way.",
            "It's okay. It's dependent on panel.",
            "See, the terminal, right?",
            "Go.",
            "Go ahead.",
            "Can you open?",
            "Why can't you search?",
        ] {
            assert_eq!(parse(said), None, "{said}");
        }
    }

    fn item_(n: usize, kind: Kind) -> Vec<Step> {
        vec![Step::Item { n, kind }]
    }
    fn played(query: &str) -> Vec<Step> {
        vec![at("youtube", query).remove(0), FIRST_VIDEO]
    }
    fn at(site: &str, query: &str) -> Vec<Step> {
        vec![Step::SearchSite { site: site.into(), query: query.into() }]
    }
    fn typed(text: &str) -> Vec<Step> {
        vec![Step::Type(text.into())]
    }
    fn web(query: &str) -> Vec<Step> {
        vec![SearchWeb(query.into())]
    }
    fn snap(left: bool, app: &str) -> Step {
        Step::Snap { left, who: if app.is_empty() { Who::Front } else { Who::App(app.into()) } }
    }

    #[test]
    fn dictation_is_kept_as_spoken() {
        for (said, typed) in [
            ("Type I asked, uh, to open LinkedIn.", "I asked, uh, to open LinkedIn."),
            ("Uh, type, uh, I ca- it cannot process.", "uh, I ca- it cannot process."),
            ("type a well-known, tested idea - really", "a well-known, tested idea - really"),
        ] {
            assert_eq!(parse(said), Some(vec![Step::Type(typed.into())]), "{said}");
        }
    }

    #[test]
    fn sites() {
        check(&[
            ("Search for lofi beats on YouTube.", at("youtube", "lofi beats")),
            ("find wireless earbuds on amazon", at("amazon", "wireless earbuds")),
            ("look up Alan Turing on Wikipedia", at("wikipedia", "alan turing")),
            ("play despacito on youtube", played("despacito")),
            ("play some lofi on You Tube", played("lofi")),
            ("show me pizza places on maps", at("maps", "pizza places")),
            ("directions to the airport", at("maps", "the airport")),
            ("search google maps for coffee", at("maps", "coffee")),
            ("search github for voice agent", at("github", "voice agent")),
            ("search reddit for rust jobs", at("reddit", "rust jobs")),
            ("search images for red pandas", at("images", "red pandas")),
            ("search google drive for budget", at("drive", "budget")),
            ("search my email for the invoice", at("gmail", "the invoice")),
            ("search gmail for flight ticket", at("gmail", "flight ticket")),
            ("find the email from Priya", at("gmail", "priya")),
            ("find stranger things on netflix", at("netflix", "stranger things")),
            ("search for rust developers on linkedin", at("linkedin", "rust developers")),
            ("search twitter for election news", at("twitter", "election news")),
            ("go to youtube and search lo-fi beats", at("youtube", "lo-fi beats")),
            ("open amazon and search for a desk lamp and hit enter", at("amazon", "a desk lamp")),
            ("open youtube and play believer", played("believer")),
            ("play the first video on youtube", item_(1, Kind::Video)),
            ("search for cats on google", web("cats")),
        ]);
    }

    #[test]
    fn questions() {
        check(&[
            ("What's the weather?", web("weather")),
            ("what's the weather in Delhi", web("weather in Delhi")),
            ("What is the weather today?", web("weather today")),
            ("how do I copy and paste", web("how do I copy and paste")),
            ("Who is Elon Musk?", web("Who is Elon Musk")),
            ("what is the capital of France", web("what is the capital of France")),
            ("when is Diwali", web("when is Diwali")),
            ("how much is a Tesla", web("how much is a Tesla")),
            ("Uh, where is the Eiffel Tower?", web("where is the Eiffel Tower")),
            ("news about the election", web("news about the election")),
            ("define serendipity", web("define serendipity")),
            ("what time is it in Tokyo", web("what time is it in Tokyo")),
        ]);
        for said in [
            "what was it again?",
            "how are you",
            "what are you doing",
            "and I say what was it again",
            "you know what I mean",
            "who cares",
            "what the",
            "what is this",
            "where is the save button",
            "what is going on",
            "how is it going",
            "what do you want",
        ] {
            assert_eq!(parse(said), None, "{said}");
        }
    }

    #[test]
    fn assistant_requests_are_not_cut_at_and() {
        check(&[
            ("write an essay about cats and dogs", assist(Task::Write("write an essay about cats and dogs".into()))),
            ("research salt and pepper", vec![Step::SearchWeb("salt and pepper".into())]),
            ("look into electric scooters and report back", vec![Step::SearchWeb("electric scooters".into())]),
            ("note that I need milk and eggs", assist(Task::Note("I need milk and eggs".into()))),
            (
                "remind me in 5 minutes to call and book",
                assist(Task::Timer { seconds: 300, label: "call and book".into() }),
            ),
            (
                "open notepad and write a poem",
                vec![Step::Open("notepad".into()), Step::Assist(Task::Write("write a poem".into()))],
            ),
        ]);
    }

    #[test]
    fn typing() {
        check(&[
            ("type hello world", typed("hello world")),
            ("Type Hello World.", typed("Hello World")),
            ("write Hello there, how are you doing today.", typed("Hello there, how are you doing today.")),
            ("dictate meet me at five", typed("meet me at five")),
            ("can you type sorry I'm running late", typed("sorry I'm running late")),
            ("type x in the subject", screen("type x in the subject")),
            ("write hi in message", screen("write hi in message")),
            ("type cats into the search box", screen("type cats into the search box")),
            ("enter cats in the address bar", screen("enter cats in the address bar")),
            ("write a new email", assist(Task::Write("write a new email".into()))),
            ("write a letter to my boss", assist(Task::Write("write a letter to my boss".into()))),
            ("draft a reply", assist(Task::Write("draft a reply".into()))),
            ("new line", key("new line", &[SHIFT, 0x0D])),
            ("new paragraph", key("new line", &[SHIFT, 0x0D])),
        ]);
    }

    #[test]
    fn snapping_capture_and_lock() {
        check(&[
            ("snap this window left", vec![snap(true, "")]),
            ("Snap this to the left.", vec![snap(true, "")]),
            ("snap chrome to the right", vec![snap(false, "chrome")]),
            ("move the browser on the left side", vec![snap(true, "browser")]),
            ("put it on the right", vec![snap(false, "")]),
            ("put chrome and notepad side by side", vec![Step::Split(vec!["chrome".into(), "notepad".into()])]),
            ("move the cursor left", screen("move the cursor left")),
            ("take a screenshot", vec![Step::Screenshot]),
            ("Screenshot.", vec![Step::Screenshot]),
            ("lock the screen", vec![Step::Lock]),
            ("lock my computer", vec![Step::Lock]),
            ("lock the laptop", vec![Step::Lock]),
            ("take a screenshot and lock the pc", vec![Step::Screenshot, Step::Lock]),
        ]);
    }

    #[test]
    fn more_shortcuts() {
        check(&[
            ("scroll to the top", key("scroll to top", &[CTRL, 0x24])),
            ("go to the bottom", key("scroll to bottom", &[CTRL, 0x23])),
            ("page down", key("page down", &[0x22])),
            ("page up", key("page up", &[0x21])),
            ("zoom in", key("zoom in", &[CTRL, 0xBB])),
            ("zoom out", key("zoom out", &[CTRL, 0xBD])),
            ("reset zoom", key("reset zoom", &[CTRL, 0x30])),
            ("zoom in on the map", screen("zoom in on the map")),
            ("save this file", key("save", &[CTRL, 0x53])),
            ("click save", screen("click save")),
            ("save as", vec![Step::Feature { app: "".into(), what: "save as".into(), said: "save as".into() }]),
            ("delete the last word", key("delete word", &[CTRL, 0x08])),
            ("show all windows", key("task view", &[WIN, 0x09])),
            ("open the start menu", key("start menu", &[WIN])),
            ("bookmark this page", key("bookmark", &[CTRL, 0x44])),
            ("print this", key("print", &[CTRL, 0x50])),
            ("find budget on this page", vec![Keys("find", &[CTRL, 0x46]), Step::Type("budget".into())]),
            ("send it", vec![Step::Send]),
            ("send the email", screen("send the email")),
            ("submit", screen("submit")),
        ]);
    }

    #[test]
    fn new_steps_wait_and_repeat() {
        for (words, ms) in [
            ("type hello there", 500),
            ("what's the weather", 500),
            ("find socks on amazon", 500),
            ("take a screenshot", 200),
            ("lock the screen", 200),
            ("snap this left", 200),
            ("type", 900),
        ] {
            assert_eq!(patience(words), ms, "{words}");
        }
        let zoom = [Step::Keys("zoom in", &[CTRL, 0xBB])];
        assert_eq!(follow_up("more", &zoom), Some(zoom.to_vec()));
        assert_eq!(follow_up("again", &[Step::Lock]), None);
    }

    #[test]
    fn a_leading_name_is_read_past() {
        for (heard, want) in [
            ("Theatr, open Chrome.", "open Chrome."),
            ("Theater. Pause the music.", "Pause the music."),
            ("Hey theatre mute", "mute"),
            ("Theatre open notepad", "open notepad"),
            ("Theater.", ""),
            ("theater tickets near me", "theater tickets near me"),
            ("open theatr", "open theatr"),
            ("The theater is closed.", "The theater is closed."),
            ("okay close it", "okay close it"),
        ] {
            assert_eq!(unnamed(heard), want, "{heard}");
        }
    }

    #[test]
    fn follow_ups_repeat_only_what_is_safe() {
        let up = [Step::Volume(Volume::Up(10))];
        assert_eq!(follow_up("A little more.", &up), Some(up.to_vec()));
        assert_eq!(follow_up("too much", &up), Some(vec![Step::Volume(Volume::Down(5))]));
        assert_eq!(follow_up("again", &[Step::Window(Verb::Close, Who::Front)]), None);
        assert_eq!(follow_up("open notepad", &up), None);
    }

    #[test]
    fn waits_for_the_rest_of_a_sentence() {
        for (words, ms) in [
            ("Open Spotify and", 900),
            ("Search for", 900),
            ("Open.", 900),
            ("Minimize this, uh...", 900),
            ("Increase the volume.", 200),
            ("Minimize the browser.", 200),
            ("Open Spotify.", 320),
            ("click save", 320),
            ("write an email", 1200),
            ("write a note to the manager asking him", 900),
            ("tell me about", 900),
            ("click the", 900),
            ("open the file from", 900),
            ("scroll down", 320),
        ] {
            assert_eq!(patience(words), ms, "{words}");
        }
    }

    #[test]
    fn what_was_said_and_failed() {
        use Verb::Minimize;
        let msg = |text: &str, send| vec![Step::Message { text: text.into(), send }];
        let exit = || key("exit full screen", &[0x1B]);
        let word = || key("delete word", &[CTRL, 0x08]);
        let tab = |then: Step| vec![NEW_TAB, then];
        check(&[
            ("Open YouTube and play in and search, uh", open_("youtube")),
            ("Open YouTube.", open_("youtube")),
            ("Open New tab.", key("new tab", &[CTRL, 0x54])),
            ("Pause this, open new tab.", vec![M(Media::Pause), NEW_TAB]),
            ("Uh, search YouTube.", open_("youtube")),
            ("No, on a new tab search YouTube.", tab(Open("youtube".into()))),
            ("In the new tab, open Telegram.", tab(Open("telegram".into()))),
            ("open gmail in a new tab", tab(Open("gmail".into()))),
            ("search cats in a new tab", tab(Search("cats".into()))),
            ("Go to a new tab and search.", key("new tab", &[CTRL, 0x54])),
            ("Type youtube.com", typed("youtube.com")),
            ("Hit Enter.", key("press enter", &[0x0D])),
            ("Play the first music video.", item_(1, Kind::Video)),
            ("Play the first video.", item_(1, Kind::Video)),
            ("Click the first video.", item_(1, Kind::Video)),
            ("the second one", item_(2, Kind::Link)),
            ("open the third chat", item_(3, Kind::Chat)),
            ("Play the video.", item_(1, Kind::Video)),
            ("Click the video thumbnail.", item_(1, Kind::Video)),
            ("Click the first video of Sony Music India.", screen("Click the first video of Sony Music India")),
            ("open the last one", screen("open the last one")),
            ("Uh, go back.", key("go back", &[ALT, 0x25])),
            ("Reduce the volume.", v(Down(10))),
            ("Minimize the screen.", win(Minimize, "")),
            ("Make it small screen.", exit()),
            ("Turn off full screen.", exit()),
            ("exit full screen", exit()),
            ("Minimize the browser.", win(Minimize, "browser")),
            ("Open the browser.", open_("browser")),
            ("Pause the video.", vec![M(Media::Pause)]),
            ("Check Telegram.", open_("telegram")),
            ("Open Telegram.", open_("telegram")),
            ("Go back to a Telegram.", open_("telegram")),
            ("check LinkedIn", open_("linkedin")),
            ("Check the first message in the, uh, Telegram.", item_(1, Kind::Chat)),
            ("Type hello.", typed("hello")),
            ("Type hello in the chat.", msg("hello", false)),
            ("Type what is your name in this chat?", msg("what is your name?", false)),
            ("Send it.", vec![Step::Send]),
            ("Just send it.", vec![Step::Send]),
            ("Okay, send.", vec![Step::Send]),
            ("send the message", vec![Step::Send]),
            ("Click send.", screen("Click send")),
            ("reply sure, see you then.", msg("sure, see you then", true)),
            ("Mm, remove send word.", word()),
            ("Backspace send.", word()),
            ("delete the word tomorrow", word()),
            ("Delete what you have written.", vec![Step::Unwrite]),
        ]);
        // The model reads these.
        for said in [
            "Tell what is your name.",
            "Ask, uh, what is your name in the chat?",
            "They're back in here.",
            "There we go.",
            "about the actor.",
            "What is your name?",
            "Dot org.",
            "he is going to send it tomorrow",
            "in a new tab",
        ] {
            assert_eq!(parse(said), None, "{said}");
        }
    }

    #[test]
    fn guesses_at_the_screen_are_not_confident() {
        for (said, sure) in [
            ("Click OK.", true),
            ("Scroll down.", true),
            ("Click send.", true),
            ("Find a actor in this, uh, video.", false),
            ("Check the message from Instinct.", false),
            ("Open Drive D, the tab.", false),
            ("delete it", false),
        ] {
            assert_eq!(confident(&parse(said).unwrap()), sure, "{said}");
        }
    }

    /// Phrases written after the parser, to see how it copes with new ones.
    #[test]
    #[ignore]
    fn held_out() {
        for words in [
            "Hey, can you open my browser please?",
            "launch the browser",
            "pull up spotify",
            "Bring up Chrome",
            "open spotify and play believer",
            "open Spotify, and play the song.",
            "put on some Arijit Singh",
            "I want to listen to Coldplay",
            "play believer by imagine dragons on spotify",
            "play the next song",
            "make it louder",
            "Volume down a little bit",
            "set the volume to thirty",
            "turn the volume all the way up",
            "bump up the volume",
            "minimize the browser window please",
            "minimize spotify",
            "get rid of this window",
            "shut the browser",
            "quit chrome",
            "exit",
            "switch to notepad",
            "go to youtube and search for lo-fi beats",
            "open google and search weather in Delhi",
            "what's the weather",
            "open notepad and type hello world",
            "scroll down a bit",
            "click on the play button",
            "delete the last word",
            "close all the tabs",
            "stop the music and minimize the browser",
            "increase the brightness",
            "take a screenshot",
            "lock the screen",
            "Open the downloads folder",
            "open whatsapp",
            "hide this",
            "Spotify",
            "Notepad.",
            "increase",
            "increase volume by five",
            "the volume is too low",
            "open gmail in a new tab",
            "turn off the sound",
            "full screen",
        ] {
            println!("{words:55} {:?}", parse(words));
        }
        let start = std::time::Instant::now();
        for _ in 0..1000 {
            parse("open spotify and play shape of you");
        }
        println!("{:?} each", start.elapsed() / 1000);
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;

    #[test]
    fn waiting_and_changing() {
        assert!(asks_to_wait("Hold on.") && asks_to_wait("wait") && !asks_to_wait("wait for the page"));
        assert!(goes_on("Go on.") && !goes_on("go on youtube"));
        let held = "open the first video.";
        assert_eq!(redirected(held, "No, the second one").as_deref(), Some("open the first video, no, the second one"));
        assert_eq!(redirected(held, "actually on youtube").as_deref(), Some("open the first video, no, on youtube"));
        for alone in ["open notepad", "no", "no, don't", "actually open notepad", "that was fun"] {
            assert_eq!(redirected(held, alone), None, "{alone}");
        }
    }

    #[test]
    fn a_state_already_shown_is_left_alone() {
        assert!(already("turn on dark mode", "Dark mode", "on").is_some());
        assert!(already("turn dark mode on", "Dark mode", "on").is_some());
        assert!(already("disable bluetooth", "Bluetooth", "off").is_some());
        assert!(already("turn off dark mode", "Dark mode", "on").is_none());
        assert!(already("click dark mode", "Dark mode", "on").is_none());
        assert!(already("expand the menu", "Menu", "collapsed").is_none());
        assert!(already("check the message", "Message", "selected").is_none());
    }
}

#[cfg(test)]
mod said_in_use {
    use super::*;

    fn mail(n: usize, about: &str) -> Step {
        Step::Mail { n, about: about.into() }
    }

    #[test]
    fn mail_is_counted_and_found_by_sender() {
        for (said, step) in [
            ("open the first mail", mail(1, "")),
            ("Open the first starred ma email.", mail(1, "starred")),
            ("Open the mail sent from Prasad.", mail(1, "prasad")),
            ("open the second email", mail(2, "")),
        ] {
            assert_eq!(parse(said), Some(vec![step]), "{said}");
        }
        assert_eq!(parse("open mail"), Some(vec![Step::Open("mail".into())]));
        assert_eq!(parse("Open starter mail."), Some(vec![mail(1, "starred")]));
    }

    #[test]
    fn a_mail_is_copied_whole() {
        for said in ["copy the full mail", "Copy this email.", "copy the whole mail content"] {
            let steps = parse(said).unwrap();
            assert_eq!(steps[0], Step::SelectMail, "{said}");
            assert_eq!(steps.len(), 2, "{said}");
        }
        assert_eq!(parse("copy the full mail to notepad").unwrap().len(), 4);
    }

    #[test]
    fn a_reel_is_unmuted_and_text_is_copied_across() {
        for said in ["unmute a reel", "unmute the reel", "Unmute this reel."] {
            assert_eq!(parse(said), Some(vec![Step::Sound { on: true, tab: false }]), "{said}");
        }
        let steps = parse("copy everything to notepad").unwrap();
        assert_eq!(steps.len(), 4, "{steps:?}");
    }

    #[test]
    #[ignore]
    fn probe_long_requests() {
        for said in [
            "open my mail and then open the first mail",
            "open instagram and go to reels and unmute the reel",
            "open youtube, search for lofi music and play the first video",
            "can you open gmail and after that open the mail from Prasad and read it",
            "go to whatsapp and check the message from mum then reply I will be late",
            "I want you to open the downloads folder and open the latest file",
            "copy everything to notepad and save it",
        ] {
            println!("{said:?}\n    {:?}", parse(said));
        }
    }
}
