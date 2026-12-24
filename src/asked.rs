//! What kind of thing was said, told from its words alone: a request or talk, a change of
//! mind and what it comes to, and who a message is for. No model.
use crate::intent::{self, Token};
use crate::planner;

/// Words that only ask.
const ASKING: &[&str] = &[
    "okay", "ok", "so", "hey", "please", "just", "now", "and", "then", "no", "yes", "hmm", "also", "can", "could",
    "would", "will", "you",
];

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

/// Asked to know something, not to have something done.
pub fn question(words: &str) -> bool {
    let tokens = intent::tokens(words);
    let first = tokens.iter().map(|t| t.word.as_str()).find(|w| !ASKING.contains(w));
    first.is_some_and(|w| ["how", "what", "what's", "why", "when", "where", "who", "which", "is", "are"].contains(&w))
}

/// Words that stand between what was said first and what is meant instead.
const TURNS: &[&[&str]] = &[
    &["scratch", "that"],
    &["i", "mean"],
    &["i", "meant"],
    &["actually", "no"],
    &["no", "wait"],
    &["wait", "no"],
    &["no"],
    &["sorry"],
    &["actually"],
];

/// "Open the red folder, no, the blue one" as the one request it comes to: "open the blue
/// folder". What was taken back is gone, so nothing later can act on it. `None` when there
/// is no saying what is wanted instead: then nothing is done.
pub fn settled(words: &str) -> Option<String> {
    let tokens = intent::tokens(words);
    let said: Vec<&str> = tokens.iter().map(|t| t.word.as_str()).collect();
    let turn = |at: usize| TURNS.iter().find(|t| said[at..].starts_with(t)).map(|t| t.len());
    // A lone "no" or "sorry" only turns the sentence after a pause: "there is no sound".
    let paused = |at: usize| at > 0 && words[tokens[at - 1].end..tokens[at].start].contains(',');
    let at = (1..said.len()).rev().find(|&i| turn(i).is_some_and(|n| n > 1 || paused(i)))?;
    let mut from = at;
    while from < said.len() {
        from += match turn(from) {
            Some(n) => n,
            None if ["uh", "um", "wait", "oh", "please", "just"].contains(&said[from]) => 1,
            None => break,
        };
    }
    // "no, wait" both end the first half and start the second.
    let mut end = at;
    while end > 0 && (["no", "wait", "sorry", "actually", "uh", "um"].contains(&said[end - 1])) {
        end -= 1;
    }
    let start = said.iter().take_while(|w| ASKING.contains(w) || ["uh", "um", "wait"].contains(w)).count();
    if start >= end || from >= said.len() {
        return None;
    }
    let (before, after) = (&said[start..end], &said[from..]);
    if ["not", "don't", "dont", "never", "stop", "cancel", "forget", "leave", "nothing"].contains(&after[0]) {
        return None;
    }
    // As they were said, with their capitals.
    let text = |a: usize, b: usize| if a < b { &words[tokens[a].start..tokens[b - 1].end] } else { "" };
    let instead = text(from, said.len());
    let up_to = |n: usize| text(start, start + n);
    let join = |parts: &[&str]| Some(parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" "));

    let picks = ["open", "click", "press", "select", "tap", "show", "go", "switch"].contains(&before[0]);
    const ORDERS: &[&str] = &["set", "save", "archive", "change", "add", "create", "rename", "sort", "lock"];
    let asks = |w: &str| REQUESTS.contains(&w) || ORDERS.contains(&w) || planner::asks(w);
    // "Click new, no, search" names a thing; "click play, no, pause it" is a new order.
    let named = after.len() == 1 && picks && !["close", "pause", "stop", "play", "undo", "refresh"].contains(&after[0]);
    // "Star it": whatever is done to "it" is an order, known or not.
    if asks(after[0]) && !named || matches!(after, [_, "it" | "this" | "that"]) {
        return Some(instead.to_string());
    }
    if !asks(before[0]) {
        return None;
    }
    // "Scroll down, no, up", "turn the lights on, no, off".
    const WAYS: &[&str] = &["up", "down", "left", "right", "on", "off", "back", "forward"];
    if after.len() == 1 && WAYS.contains(&after[0]) {
        let old = before.iter().rposition(|w| WAYS.contains(w))?;
        return join(&[up_to(old), instead, text(start + old + 1, end)]);
    }
    // "Set the volume to 30, no, 50 percent".
    let number = |w: &str| w.starts_with(|c: char| c.is_ascii_digit());
    if number(after[0]) {
        let old = before.iter().rposition(|w| number(w))?;
        return join(&[up_to(old), instead]);
    }
    const PLACES: &[&str] = &["on", "in", "at", "from", "to", "with", "for"];
    let place = before.iter().skip(1).rposition(|w| PLACES.contains(w)).map(|i| i + 1);
    // "Search cats on google, no, on youtube", "go to sent, no, trash".
    if PLACES.contains(&after[0]) {
        return join(&[up_to(place.unwrap_or(before.len())), instead]);
    }
    if let Some(to) = place.filter(|&i| before[i] == "to") {
        return join(&[up_to(to + 1), instead]);
    }
    let two = before.get(1).is_some_and(|w| WAYS.contains(w) || ["for", "click", "tap"].contains(w));
    let verb = up_to(1 + usize::from(two));
    // "The blue one": one of what was named before.
    if let [.., "one"] = after {
        let thing = place.unwrap_or(before.len()) - 1;
        if thing > usize::from(two) && before[thing] != "one" {
            return join(&[verb, text(from, said.len() - 1), text(start + thing, start + thing + 1)]);
        }
    }
    join(&[verb, instead])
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

fn capital(text: &str, token: &Token) -> bool {
    let word = &text[token.start..token.end];
    word.starts_with(char::is_uppercase) && word != "I" && !word.starts_with("I'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_of_mind_comes_to_one_request() {
        for (said, want) in [
            ("open sent, I mean trash", "open trash"),
            ("Open the red folder, no, the blue one.", "Open the blue folder"),
            ("open the first video, no, the second one", "open the second video"),
            ("open the first video on this page, sorry, the second one", "open the second video"),
            ("click new, no, sort", "click sort"),
            ("click new, no, search", "click search"),
            ("go to trash, no, inbox", "go to inbox"),
            ("search cats on google, no, on youtube", "search cats on youtube"),
            ("set the volume to 30, no, 50 percent", "set the volume to 50 percent"),
            ("scroll down, no, up", "scroll up"),
            ("turn the lights on, no, off", "turn the lights off"),
            ("turn off wifi, no, bluetooth", "turn off bluetooth"),
            ("open notepad, no wait, open Paint", "open Paint"),
            ("delete it, no wait, archive it", "archive it"),
            ("can you open notes, uh, no, sorry, Calendar", "open Calendar"),
            ("minimize this, no, maximize it", "maximize it"),
        ] {
            assert!(intent::corrects(said), "{said}");
            assert_eq!(settled(said).as_deref(), Some(want), "{said}");
        }
        for said in
            ["open drafts, actually, no", "open sent, no, don't", "it was red, no, blue", "open it, no, not that"]
        {
            assert_eq!(settled(said), None, "{said}");
        }
    }

    #[test]
    fn talk_is_not_worth_asking_about() {
        for said in ["there we go my friend", "and she was saying see you", "he is going to send it tomorrow", "also,"]
        {
            assert!(!worth_asking(said), "{said}");
        }
        for said in ["take me back to where the music is", "I want something to listen to", "this is way too loud"] {
            assert!(worth_asking(said), "{said}");
        }
        assert!(changed_request("open sent, I mean trash") && !changed_request("it was red, no, blue"));
    }

    #[test]
    fn who_a_message_is_for() {
        assert_eq!(addressee("tell Asha I am late").as_deref(), Some("Asha"));
        assert_eq!(addressee("tell me a joke"), None);
        assert_eq!(addressee("ask what is your name"), None);
    }
}
