//! Speech to written text: what was meant to be typed, not every sound that was made.
use crate::intent::Step;

/// Dictated text without the "uh"s and words broken off: "I, uh, ca- can" is "I can".
pub fn fluent(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        let hesitation = ["uh", "um", "uhh", "umm", "er", "erm"].contains(&bare.as_str());
        let broken = word.trim_end_matches([',', '.']).ends_with('-') && !bare.is_empty();
        if hesitation || broken {
            if let Some(last) = out.last_mut() {
                if hesitation && word.ends_with('.') {
                    *last = format!("{}.", last.trim_end_matches([',', '.']));
                } else {
                    // The comma belonged to the pause.
                    *last = last.trim_end_matches(',').to_string();
                }
            }
            continue;
        }
        out.push(word.to_string());
    }
    out.join(" ")
}

fn bare(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

fn said(words: &str) -> String {
    words.split_whitespace().map(bare).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Commands about dictating itself.
pub fn command(words: &str) -> Option<Step> {
    let line = said(&fluent(words));
    Some(match line.as_str() {
        "start dictation" | "start dictating" | "start typing" | "start writing" | "dictation mode"
        | "dictation on" | "take a note" | "take dictation" => Step::Dictate(true),
        "stop dictation" | "stop dictating" | "stop typing" | "stop writing" | "end dictation" | "dictation off"
        | "done typing" | "done dictating" => Step::Dictate(false),
        "scratch that" | "delete that" | "remove that" | "undo that" | "take that back" => Step::Unwrite,
        "delete last sentence" | "delete the last sentence" | "remove the last sentence" => {
            Step::Trim { sentence: true }
        }
        _ => {
            // "Continue typing, it cannot process."
            let rest = ["continue typing", "keep typing", "continue writing", "keep writing", "also type", "then type"]
                .iter()
                .find(|lead| line.starts_with(&format!("{lead} ")))?;
            let skip = rest.split(' ').count();
            Step::Type(words.split_whitespace().skip(skip).collect::<Vec<_>>().join(" "))
        }
    })
}

/// Spoken marks and line breaks, longest first.
const MARKS: [(&str, &str); 20] = [
    ("new paragraph", "\n\n"),
    ("exclamation point", "!"),
    ("exclamation mark", "!"),
    ("question mark", "?"),
    ("bullet point", "\n- "),
    ("next line", "\n"),
    ("new line", "\n"),
    ("full stop", "."),
    ("semicolon", ";"),
    ("comma", ","),
    ("open bracket", "("),
    ("close bracket", ")"),
    ("open quote", "\""),
    ("close quote", "\""),
    ("at sign", "@"),
    ("hash sign", "#"),
    ("percent sign", "%"),
    ("dollar sign", "$"),
    ("ampersand sign", "&"),
    ("underscore", "_"),
];

/// Marks the next word sits against, and marks that also sit against the word before.
const BEFORE_NEXT: &[&str] = &["open bracket", "open quote", "at sign", "hash sign", "dollar sign", "underscore"];
const BOTH_SIDES: &[&str] = &["at sign", "underscore"];
const APART: &[&str] = &["open bracket", "open quote", "hash sign", "dollar sign"];

/// Sounds that are not words.
pub fn wordless(text: &str) -> bool {
    const NOISE: &[&str] = &[
        "", "mm", "mmm", "hm", "hmm", "uh", "um", "uhh", "umm", "er", "erm", "ah", "eh", "oh", "huh", "mm-hmm", "mhm",
        "uh-huh",
    ];
    let words: Vec<String> = text.split_whitespace().map(bare).collect();
    // "oh" before a word is speech; alone it is a sound.
    words.iter().all(|w| NOISE.contains(&w.as_str()))
}

/// Words that open a clause, safe to lower when a sentence is carried on.
const CARRIED: &[&str] = &[
    "and", "but", "or", "so", "because", "then", "the", "a", "an", "to", "of", "with", "for", "which", "that", "when",
    "while", "if", "also", "as", "at", "in", "on",
];

/// `next` as it should follow `before` in the same box: the space and the capital.
pub fn join(before: Option<&str>, next: &str) -> String {
    let Some(before) = before.filter(|b| !b.is_empty()) else { return next.to_string() };
    let ended = before.trim_end_matches(' ').ends_with(['.', '?', '!', '\n']);
    let first = next.split_whitespace().next().map(bare).unwrap_or_default();
    let mut chars = next.chars();
    let mut text = match chars.next() {
        Some(c) if ended => c.to_uppercase().chain(chars).collect::<String>(),
        Some(c) if CARRIED.contains(&first.as_str()) => c.to_lowercase().chain(chars).collect(),
        _ => next.to_string(),
    };
    let against = before.ends_with([' ', '\n', '(', '@', '_', '#', '$'])
        || text.starts_with(['\n', ' ', ',', '.', '?', '!', ';', ':', ')', '%', '@', '_']);
    if !against {
        text.insert(0, ' ');
    }
    text
}

/// Tidy text without a model: marks, doubled words, capitals.
pub fn tidy(text: &str) -> String {
    let words: Vec<String> = fluent(text).split_whitespace().map(str::to_string).collect();
    let mut out = String::new();
    let mut last = String::new();
    let mut glue = false; // the next word sits against what is there
    let mut quoted = false;
    let mut i = 0;
    while i < words.len() {
        let mark = MARKS.iter().find(|(name, _)| {
            let n = name.split(' ').count();
            // "a question mark" is talked about, not asked for.
            i + n <= words.len() && said(&words[i..i + n].join(" ")) == **name && !["a", "the"].contains(&last.as_str())
        });
        if let Some((name, mark)) = mark {
            let opening = if *mark == "\"" { !quoted } else { APART.contains(name) };
            quoted ^= *mark == "\"";
            if opening {
                if !out.is_empty() && !out.ends_with([' ', '\n', '(']) {
                    out.push(' ');
                }
            } else {
                // Speech has often put its own full stop or comma there already.
                let keep = out.trim_end_matches([' ', ',', if mark.starts_with('\n') { ',' } else { '.' }]).len();
                out.truncate(keep);
            }
            out.push_str(mark);
            glue = if *mark == "\"" { opening } else { BEFORE_NEXT.contains(name) || BOTH_SIDES.contains(name) };
            i += name.split(' ').count();
            last.clear();
            continue;
        }
        let word = &words[i];
        let this = bare(word);
        i += 1;
        // "I I asked": a stumble. Some words are doubled on purpose.
        let doubled = !this.is_empty()
            && this == last
            && !["very", "really", "no", "bye", "ha", "had", "that", "so"].contains(&this.as_str());
        if doubled && !out.trim_end().ends_with(['.', ',', '?', '!']) {
            let ending = word.trim_start_matches(|c: char| c.is_alphanumeric());
            out.push_str(if ending.len() == 1 { ending } else { "" });
            continue;
        }
        if !glue && !out.is_empty() && !out.ends_with([' ', '\n']) {
            out.push(' ');
        }
        glue = false;
        out.push_str(if word == "i" { "I" } else { word });
        last = this;
    }
    // A sentence starts with a capital.
    let mut start = true;
    let mut result = String::new();
    let chars: Vec<char> = out.trim_end_matches(' ').chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if start && c.is_alphabetic() {
            result.extend(c.to_uppercase());
        } else {
            result.push(c);
        }
        if c.is_alphanumeric() {
            start = false;
        } else if c == '\n' || ".?!".contains(c) && chars.get(i + 1).is_none_or(|n| n.is_whitespace()) {
            start = true;
        }
    }
    result
}

/// What stays and what goes when the last word or sentence is taken off.
pub fn split_last(text: &str, sentence: bool) -> (&str, &str) {
    let end = text.trim_end();
    let cut = if sentence {
        let inner = end.trim_end_matches(['.', '?', '!']);
        inner.rfind(['.', '?', '!', '\n']).map_or(0, |i| i + 1)
    } else {
        end.rfind([' ', '\n']).map_or(0, |i| if end[i..].starts_with('\n') { i + 1 } else { i })
    };
    text.split_at(cut)
}

#[cfg(test)]
mod held_out;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_like_writing() {
        for (raw, want) in [
            (
                "I I asked, uh, to open LinkedIn. uh, I ca- it cannot process.",
                "I asked to open LinkedIn. I it cannot process.",
            ),
            ("hello there new line how are you question mark", "Hello there\nHow are you?"),
            ("first point. New paragraph. second point full stop", "First point.\n\nSecond point."),
            ("add a question mark here", "Add a question mark here"),
            ("i think i am very very sure", "I think I am very very sure"),
            ("visit example.com today", "Visit example.com today"),
        ] {
            assert_eq!(tidy(raw), want, "{raw}");
        }
    }

    #[test]
    fn carried_on_and_taken_back() {
        assert_eq!(join(Some("We met"), "And talked."), " and talked.");
        assert_eq!(join(Some("We met."), "then left"), " Then left");
        assert_eq!(join(None, "Hello"), "Hello");
        assert_eq!(split_last("One two. Three four.", true), ("One two.", " Three four."));
        assert_eq!(split_last("One two three", false), ("One two", " three"));
        assert_eq!(split_last("Only", false), ("", "Only"));
        assert_eq!(tidy("write to sam at sign example.com comma today"), "Write to sam@example.com, today");
    }

    #[test]
    fn dictation_commands() {
        assert_eq!(command("Start dictation."), Some(Step::Dictate(true)));
        assert_eq!(command("Scratch that."), Some(Step::Unwrite));
        assert_eq!(command("Continue typing, it cannot process."), Some(Step::Type("it cannot process.".into())));
        assert_eq!(command("open notepad"), None);
    }
}
