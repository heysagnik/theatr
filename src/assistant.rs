//! What a personal assistant does beyond moving things on screen: writing,
//! timers, notes, the time and sums. All of it stays on this computer.
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::settings;

#[derive(Clone, Debug, PartialEq)]
pub enum Task {
    /// "write an email to Sam about Friday": composed and typed, never sent.
    Write(String),
    /// "make this shorter": the selected text, changed as asked.
    Rewrite(String),
    /// "summarize this": the selected text, summed up into a file.
    Summarize,
    Timer {
        seconds: u64,
        label: String,
    },
    /// "remind me at 5 pm": minutes after midnight.
    At {
        minutes: u32,
        either: bool,
        label: String,
    },
    /// A timer or reminder with no time that could be made out.
    NoTime,
    CancelTimers,
    Note(String),
    /// "remember that ...": kept for later, to fill in names and choices.
    Remember(String),
    Forget(String),
    AboutMe,
    ReadNotes,
    Time,
    Date,
    Sum(String),
    /// "explain x", "tell me x": answered by the model, which may be wrong.
    Question(String),
}

const LEADS: &[&str] = &[
    "okay", "ok", "so", "hey", "please", "can", "could", "you", "would", "will", "now", "and", "uh", "um", "also",
    "just", "yeah", "no",
];

/// Lower-case words with where each starts in the text.
fn words(text: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for chunk in text.split(|c: char| c.is_whitespace() || c == ',') {
        let word = chunk.trim_matches(|c: char| !c.is_alphanumeric() && !"%+-*/:".contains(c)).to_lowercase();
        let word = word.trim_end_matches([':', '-']).replace('’', "'");
        if !word.is_empty() && !["uh", "um", "please", "uhh", "umm"].contains(&word.as_str()) {
            out.push((word, chunk.as_ptr() as usize - text.as_ptr() as usize));
        }
    }
    out
}

/// The subject of "research x", which is an ordinary web search.
pub fn research_topic(text: &str) -> Option<String> {
    let all = words(text);
    let start = all.iter().take_while(|(w, _)| LEADS.contains(&w.as_str())).count();
    let line = all[start..].iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>().join(" ");
    for lead in ["do some research on", "do research on", "research about", "research on", "research", "look into"] {
        if line == lead || line.starts_with(&format!("{lead} ")) {
            // "look into X" alone is a way of speaking; with "and report" it is a job.
            if lead == "look into" && !(line.ends_with("report") || line.contains("report back")) {
                return None;
            }
            let at = all.get(start + lead.split(' ').count()).map_or(text.len(), |(_, at)| *at);
            let mut topic = text[at..].trim().trim_end_matches(['.', '!', '?']).to_string();
            for tail in [" and report back to me", " and report back", " and report", " and tell me", " for me"] {
                if topic.to_lowercase().ends_with(tail) {
                    topic.truncate(topic.len() - tail.len());
                }
            }
            // "research" alone says nothing.
            return (!topic.is_empty() && !["paper", "papers"].contains(&topic.as_str())).then_some(topic);
        }
    }
    None
}

/// The task asked for, if these words ask for one.
pub fn parse(text: &str) -> Option<Task> {
    let all = words(text);
    let mut start = all.iter().take_while(|(w, _)| LEADS.contains(&w.as_str())).count();
    // "I want you to ..." asks; "I need to write to him" is only talk.
    let wish: Vec<&str> = all[start..].iter().take(4).map(|(w, _)| w.as_str()).collect();
    if matches!(wish.as_slice(), ["i", "want" | "need", "you", "to"]) {
        start += 4;
    }
    let said: Vec<&str> = all[start..].iter().map(|(w, _)| w.as_str()).collect();
    let line = said.join(" ");
    let first = *said.first()?;
    // The text as it was said, from the n-th word of the request.
    let from = |n: usize| {
        let at = all.get(start + n).map_or(text.len(), |(_, at)| *at);
        text[at..].trim().trim_end_matches(['.', '!']).to_string()
    };
    let starts = |phrase: &str| line == phrase || line.starts_with(&format!("{phrase} "));
    let has = |w: &str| said.contains(&w);

    // Composing: a thing to be made up, not words to be typed as they are.
    const THINGS: &[&str] = &[
        "essay",
        "email",
        "mail",
        "letter",
        "poem",
        "story",
        "paragraph",
        "reply",
        "message",
        "article",
        "post",
        "summary",
        "list",
        "note",
        "application",
        "speech",
        "caption",
        "description",
        "response",
    ];
    if ["write", "draft", "compose", "create", "generate"].contains(&first) {
        let article = said.get(1).is_some_and(|w| ["a", "an", "me", "something", "another", "some"].contains(w));
        let thing = said.iter().skip(1).take(5).any(|w| THINGS.contains(w));
        if thing && (article || first == "draft" || first == "compose") {
            return Some(Task::Write(from(0)));
        }
    }
    let selected = has("this") || has("that") || has("selected") || has("selection") || has("it");
    if ["summarize", "summarise"].contains(&first) && selected && !has("page") && !has("screen") {
        return Some(Task::Summarize);
    }
    let rewrite = ["rewrite", "rephrase", "proofread", "paraphrase"].contains(&first)
        || ["fix the grammar", "fix grammar", "fix the spelling"].iter().any(|p| starts(p))
        || ["make this", "make that", "make it", "make the selected"].iter().any(|p| starts(p))
            && said.iter().any(|w| {
                ["shorter", "longer", "formal", "polite", "professional", "friendlier", "simpler", "clearer", "casual"]
                    .contains(w)
            });
    if rewrite {
        return Some(Task::Rewrite(from(0)));
    }

    if let Some(task) = timer(&said, &from) {
        return Some(task);
    }

    for lead in [
        "note that",
        "make a note that",
        "make a note to",
        "make a note of",
        "make a note",
        "take a note that",
        "add a note that",
        "add a note",
    ] {
        if starts(lead) {
            let note = from(lead.split(' ').count());
            if !note.is_empty() {
                return Some(Task::Note(note));
            }
        }
    }
    if starts("remember that")
        && !["remember that time", "remember that day", "remember that one"].iter().any(|p| starts(p))
    {
        let fact = from(2);
        if fact.split(' ').count() >= 2 {
            return Some(Task::Remember(fact));
        }
    }
    // "forget it" and "forget that" are how people change their mind: not these.
    for lead in ["forget that i", "forget that my", "forget my", "forget what you know about"] {
        if starts(lead) {
            let what = from(1);
            return Some(Task::Forget(what));
        }
    }
    if [
        "what do you know about me",
        "what do you remember about me",
        "what have you remembered about me",
        "what do you remember",
    ]
    .contains(&line.trim_end_matches('?'))
    {
        return Some(Task::AboutMe);
    }
    if ["read my notes", "show my notes", "open my notes", "what are my notes", "read the notes"]
        .contains(&line.as_str())
    {
        return Some(Task::ReadNotes);
    }
    if ["what time is it", "what's the time", "what is the time", "tell me the time", "what time is it now"]
        .contains(&line.as_str())
    {
        return Some(Task::Time);
    }
    if [
        "what's the date",
        "what is the date",
        "what day is it",
        "what's today's date",
        "what is today's date",
        "what day is today",
        "what date is it",
        "what day is it today",
        "tell me the date",
    ]
    .contains(&line.as_str())
    {
        return Some(Task::Date);
    }
    for lead in ["what is", "what's", "calculate", "how much is"] {
        if starts(lead) {
            if let Some(answer) = sum(&said[lead.split(' ').count()..]) {
                return Some(Task::Sum(answer));
            }
        }
    }
    if first == "explain" && said.len() > 1 && !has("screen") && !has("page") && !has("this")
        || starts("tell me a")
        || starts("tell me about") && said.len() > 3
    {
        return Some(Task::Question(from(0)));
    }
    None
}

pub(crate) fn number(word: &str) -> Option<f64> {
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
    let digits = word.trim_end_matches('%');
    if digits.starts_with(|c: char| c.is_ascii_digit()) {
        return digits.parse().ok();
    }
    if let Some((tens, unit)) = word.split_once('-') {
        return Some(number(tens)? + number(unit)?);
    }
    let small = SMALL.iter().position(|w| *w == word).map(|n| n as f64);
    small.or_else(|| TENS.iter().position(|w| *w == word).map(|n| 20.0 + 10.0 * n as f64))
}

fn unit(word: &str) -> Option<u64> {
    Some(match word.trim_end_matches('s') {
        "second" | "sec" => 1,
        "minute" | "min" => 60,
        "hour" => 3600,
        _ => return None,
    })
}

fn timer(said: &[&str], from: &dyn Fn(usize) -> String) -> Option<Task> {
    let line = said.join(" ");
    let timing = said.iter().any(|w| ["timer", "alarm", "timers", "alarms"].contains(w));
    let reminding = line.starts_with("remind me");
    if !(reminding
        || timing
            && said.first().is_some_and(|w| {
                ["set", "start", "put", "create", "cancel", "stop", "delete", "clear", "a", "an", "timer"].contains(w)
                    || number(w).is_some()
            }))
    {
        return None;
    }
    if ["cancel", "stop", "delete", "clear"].contains(&said[0]) {
        return Some(Task::CancelTimers);
    }
    // The span: "5 minutes", "an hour", "1 hour and 30 minutes", "half an hour".
    let mut seconds = 0.0;
    let mut used = vec![false; said.len()];
    for i in 0..said.len() {
        // "5-minute timer"
        let joined = said[i].split_once('-').and_then(|(n, u)| Some((number(n)?, unit(u)?)));
        if let Some((n, size)) = joined {
            seconds += n * size as f64;
            used[i] = true;
            continue;
        }
        let Some(size) = unit(said[i]) else { continue };
        let before = i.checked_sub(1).map(|p| said[p]);
        let n = match before {
            Some("a" | "an") if i >= 2 && said[i - 2] == "half" => 0.5,
            Some("a" | "an") => 1.0,
            Some("half") => 0.5,
            Some(w) => match number(w) {
                Some(n) => n,
                None => continue,
            },
            None => continue,
        };
        seconds += n * size as f64;
        used[i] = true;
    }
    // What to be reminded of: after "to" or "that", without the time.
    let label = said.iter().position(|w| *w == "to" || *w == "that" || *w == "about").map_or(String::new(), |at| {
        let text = from(at + 1);
        let lower = text.to_lowercase();
        let cut = [" in ", " at ", " after "]
            .iter()
            .filter_map(|p| lower.rfind(p))
            .filter(|&i| {
                lower[i..].chars().any(|c| c.is_ascii_digit())
                    || lower[i..].contains("hour")
                    || lower[i..].contains("minute")
            })
            .min();
        text[..cut.unwrap_or(text.len())].trim().to_string()
    });
    if seconds >= 1.0 {
        return Some(Task::Timer { seconds: seconds as u64, label });
    }
    // A clock time: "at 5", "at 5:30 pm", "for 7 am".
    for (i, w) in said.iter().enumerate() {
        if !["at", "for"].contains(w) {
            continue;
        }
        let Some(time) = said.get(i + 1) else { continue };
        let (hour, minute) = time.split_once(':').unwrap_or((time, "0"));
        let digits = hour.trim_end_matches(|c: char| c.is_alphabetic() || c == '.');
        let (Some(mut hour), Ok(minute)) =
            (number(digits).map(|n| n as u32), minute.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<u32>())
        else {
            continue;
        };
        if hour > 23 || minute > 59 {
            continue;
        }
        let rest = said[i + 1..].join(" ").replace('.', "");
        let halved = ["am", "pm", "a m", "p m", "morning", "evening", "tonight"].iter().any(|w| rest.contains(w));
        if (rest.contains("pm") || rest.contains("p m") || rest.contains("evening") || rest.contains("tonight"))
            && hour < 12
        {
            hour += 12;
        } else if (rest.contains("am") || rest.contains("a m") || rest.contains("morning")) && hour == 12 {
            hour = 0;
        }
        // "at 5" is whichever 5 comes next.
        return Some(Task::At { minutes: hour * 60 + minute, either: !halved && hour <= 12, label });
    }
    Some(Task::NoTime)
}

/// "12 times 4", "15 percent of 80": times and divided bind first.
fn sum(said: &[&str]) -> Option<String> {
    let mut values: Vec<f64> = Vec::new();
    let mut ops: Vec<char> = Vec::new();
    let mut i = 0;
    while i < said.len() {
        let (word, next) = (said[i], said.get(i + 1).copied().unwrap_or(""));
        let wants_value = values.len() == ops.len();
        if let (true, Some(n)) = (wants_value, number(word)) {
            values.push(n);
            if word.ends_with('%') {
                *values.last_mut()? /= 100.0;
                if next == "of" {
                    ops.push('*');
                    i += 1;
                }
            }
        } else {
            let op = match (word, next) {
                ("plus" | "+", _) => '+',
                ("minus" | "-", _) => '-',
                ("times" | "x" | "*", _) => '*',
                ("multiplied" | "divided", "by") => {
                    i += 1;
                    if word == "divided" {
                        '/'
                    } else {
                        '*'
                    }
                }
                ("/" | "over", _) => '/',
                ("percent", "of") => {
                    i += 1;
                    *values.last_mut()? /= 100.0;
                    '*'
                }
                _ => return None,
            };
            if wants_value {
                return None;
            }
            ops.push(op);
        }
        i += 1;
    }
    if ops.is_empty() || values.len() != ops.len() + 1 {
        return None;
    }
    let mut terms = vec![values[0]];
    let mut signs = Vec::new();
    for (op, &v) in ops.iter().zip(&values[1..]) {
        match op {
            '*' => *terms.last_mut()? *= v,
            '/' if v == 0.0 => return Some("You cannot divide by zero".into()),
            '/' => *terms.last_mut()? /= v,
            other => {
                signs.push(*other);
                terms.push(v);
            }
        }
    }
    let total = signs.iter().zip(&terms[1..]).fold(terms[0], |a, (op, b)| if *op == '+' { a + b } else { a - b });
    let shown = format!("{:.4}", total);
    Some(shown.trim_end_matches('0').trim_end_matches('.').to_string())
}

// ------------------------------------------------------------------ timers

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reminder {
    pub due: u64,
    pub label: String,
}

static FILE: Mutex<()> = Mutex::new(());

fn reminders_file() -> PathBuf {
    settings::dir().join("reminders.json")
}

fn read(path: &PathBuf) -> Vec<Reminder> {
    let list: Value = fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| Some(Reminder { due: r["due"].as_u64()?, label: r["label"].as_str()?.to_string() }))
        .collect()
}

fn write(path: &PathBuf, list: &[Reminder]) -> std::io::Result<()> {
    fs::create_dir_all(path.parent().unwrap_or(path))?;
    let list: Vec<Value> = list.iter().map(|r| json!({"due": r.due, "label": r.label})).collect();
    let part = path.with_extension("part");
    fs::write(&part, Value::from(list).to_string())?;
    fs::rename(part, path)
}

/// Saved before it is promised, so that it outlives the app.
pub fn add_reminder(due: u64, label: &str) -> Result<(), &'static str> {
    let _turn = FILE.lock().unwrap();
    let path = reminders_file();
    let mut list = read(&path);
    list.push(Reminder { due, label: label.to_string() });
    write(&path, &list).map_err(|_| "I could not save the timer")
}

/// How many were called off.
pub fn cancel_reminders() -> Result<usize, &'static str> {
    let _turn = FILE.lock().unwrap();
    let path = reminders_file();
    let count = read(&path).len();
    write(&path, &[]).map_err(|_| "I could not clear the timers")?;
    Ok(count)
}

/// Those that are due, taken off the list.
pub fn due_reminders(now: u64) -> Vec<Reminder> {
    let _turn = FILE.lock().unwrap();
    let path = reminders_file();
    let (due, later): (Vec<Reminder>, Vec<Reminder>) = read(&path).into_iter().partition(|r| r.due <= now);
    if due.is_empty() || write(&path, &later).is_err() {
        return Vec::new();
    }
    due
}

/// Seconds from `now` (seconds after midnight) to the next time it is `minutes`, and
/// which time of day that is.
pub fn until(minutes: u32, either: bool, now: u32) -> (u64, u32) {
    const DAY: u32 = 24 * 3600;
    let wait = |m: u32| ((m * 60 + DAY - now - 1) % DAY + 1, m);
    let other = (minutes + 12 * 60) % (24 * 60);
    let (seconds, at) = if either { wait(minutes).min(wait(other)) } else { wait(minutes) };
    (seconds as u64, at)
}

/// "1 hour 30 minutes"
pub fn span(seconds: u64) -> String {
    let parts = [(seconds / 3600, "hour"), (seconds % 3600 / 60, "minute"), (seconds % 60, "second")];
    let shown: Vec<String> = parts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, unit)| format!("{n} {unit}{}", if *n == 1 { "" } else { "s" }))
        .collect();
    shown.join(" ")
}

pub fn clock(minutes: u32) -> String {
    let (h, m) = (minutes / 60, minutes % 60);
    format!("{}:{m:02} {}", (h + 11) % 12 + 1, if h < 12 { "am" } else { "pm" })
}

// ------------------------------------------------------------------ files

/// A new file in Documents\Theatr, checked to be there.
pub fn save(folder: &std::path::Path, name: &str, text: &str) -> Result<PathBuf, &'static str> {
    fs::create_dir_all(folder).map_err(|_| "I could not make the Theatr folder in Documents")?;
    let path = folder.join(name);
    fs::write(&path, text).map_err(|_| "I could not save the file")?;
    path.is_file().then_some(path).ok_or("the file was not saved")
}

pub fn add_note(folder: &std::path::Path, stamp: &str, note: &str) -> Result<(), &'static str> {
    fs::create_dir_all(folder).map_err(|_| "I could not make the Theatr folder in Documents")?;
    let line = format!("- {stamp}  {note}\r\n");
    let path = folder.join("notes.md");
    let mut file =
        fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|_| "I could not open the notes")?;
    file.write_all(line.as_bytes()).map_err(|_| "I could not save the note")?;
    let kept = fs::read_to_string(path).map_err(|_| "I could not read the note back")?;
    kept.ends_with(&line).then_some(()).ok_or("the note was not saved")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timer_(seconds: u64, label: &str) -> Task {
        Task::Timer { seconds, label: label.into() }
    }

    #[test]
    fn what_is_asked_for() {
        use Task::*;
        for (said, want) in [
            ("Write an essay.", Some(Write("Write an essay".into()))),
            (
                "Can you write me an email to Sam about Friday?",
                Some(Write("write me an email to Sam about Friday?".into())),
            ),
            ("draft a reply saying I am busy", Some(Write("draft a reply saying I am busy".into()))),
            ("Make this shorter.", Some(Rewrite("Make this shorter".into()))),
            ("summarize this", Some(Summarize)),
            ("set a timer for 5 minutes", Some(timer_(300, ""))),
            ("set a 10-minute timer", Some(timer_(600, ""))),
            ("remind me in half an hour to call mum", Some(timer_(1800, "call mum"))),
            ("remind me to drink water in 20 minutes", Some(timer_(1200, "drink water"))),
            ("set an alarm for 7:30 am", Some(At { minutes: 450, either: false, label: String::new() })),
            ("remind me at 5 pm to leave", Some(At { minutes: 1020, either: false, label: "leave".into() })),
            ("Set an alarm.", Some(NoTime)),
            ("cancel the timer", Some(CancelTimers)),
            ("note that the rent is due Friday", Some(Note("the rent is due Friday".into()))),
            ("read my notes", Some(ReadNotes)),
            ("remember that my name is Sam", Some(Remember("my name is Sam".into()))),
            ("forget that I am vegetarian", Some(Forget("that I am vegetarian".into()))),
            ("forget my browser", Some(Forget("my browser".into()))),
            ("What do you know about me?", Some(AboutMe)),
            ("What time is it?", Some(Time)),
            ("what's 12 times 4 plus 2", Some(Sum("50".into()))),
            ("what is 15 percent of 80", Some(Sum("12".into()))),
            ("tell me a joke", Some(Question("tell me a joke".into()))),
            ("I want you to write a poem", Some(Write("write a poem".into()))),
        ] {
            assert_eq!(parse(said), want, "{said}");
        }
        for said in [
            "write hello there",
            "type a letter in the box",
            "write back sure",
            "open the research paper",
            "look into it",
            "what is the volume of a cone",
            "tell her I am late",
            "open my notes app",
            "close the alarm window",
            "I wrote an essay yesterday",
            "I need to write an email to him",
            "I want to set a timer on that oven",
            "forget it",
            "forget that",
            "forget about it",
            "remember that time",
            "make it bigger",
            "who is the prime minister of Japan",
        ] {
            assert_eq!(parse(said), None, "{said}");
        }
    }

    #[test]
    fn spans_and_clocks() {
        assert_eq!(span(5400), "1 hour 30 minutes");
        // at 4 pm, "at 5" is in an hour; at 6 pm it is 5 in the morning
        assert_eq!(until(300, true, 16 * 3600), (3600, 17 * 60));
        assert_eq!(until(300, true, 18 * 3600), (11 * 3600, 300));
        assert_eq!(clock(0), "12:00 am");
        assert_eq!(clock(17 * 60 + 5), "5:05 pm");
    }

    #[test]
    fn notes_and_reminders_are_kept() {
        let folder = std::env::temp_dir().join(format!("theatr-test-{}", std::process::id()));
        add_note(&folder, "today", "milk").unwrap();
        add_note(&folder, "today", "eggs").unwrap();
        assert!(fs::read_to_string(folder.join("notes.md")).unwrap().contains("milk\r\n- today  eggs"));
        let file = folder.join("reminders.json");
        write(&file, &[Reminder { due: 5, label: "a".into() }]).unwrap();
        assert_eq!(read(&file), [Reminder { due: 5, label: "a".into() }]);
        let _ = fs::remove_dir_all(folder);
    }
}
