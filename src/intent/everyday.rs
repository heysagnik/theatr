//! Everyday requests, which must never depend on a model. HELD was written before the
//! rules it scores. First score: nothing wrong, two missed ("I want a new window",
//! "go back one page"), both added after.
use super::*;

/// What each phrase must do, as `name` writes it.
const TUNED: &[(&str, &str)] = &[
    ("Open incognito mode.", "private"),
    ("open a new incognito window", "private"),
    ("go incognito", "private"),
    ("open incognito", "private"),
    ("private window", "private"),
    ("open a new tab", "new tab"),
    ("new tab please", "new tab"),
    ("open a new window", "new window"),
    ("close this tab", "close tab"),
    ("reopen the closed tab", "reopen closed tab"),
    ("open downloads", "open downloads"),
    ("show me my downloads", "open downloads"),
    ("go to the downloads folder", "open downloads"),
    ("open my documents", "open documents"),
    ("copy", "copy"),
    ("copy that", "copy"),
    ("copy the selected text", "copy"),
    ("paste", "paste"),
    ("paste it here", "paste"),
    ("undo", "undo"),
    ("undo that", "undo"),
    ("save", "save"),
    ("save the file", "save"),
    ("save this document", "save"),
    ("select all", "select all"),
    ("minimise this window", "minimize"),
    ("minimize", "minimize"),
    ("maximize the window", "maximize"),
    ("close this window", "close"),
    ("show the desktop", "minimize"),
    ("delete what you have written", "unwrite"),
    ("delete what you have written in the notepad", "unwrite"),
    ("please delete that thing you have written in the notepad.", "unwrite"),
    ("remove what you wrote", "unwrite"),
    ("go back", "go back"),
    ("refresh the page", "refresh"),
    ("open notepad", "open notepad"),
    ("open settings", "open settings"),
    ("take a screenshot", "screenshot"),
    ("lock my computer", "lock"),
];

const HELD: &[(&str, &str)] = &[
    ("Can you open an incognito tab?", "private"),
    ("open private browsing", "private"),
    ("I want a new window", "new window"),
    ("please open another tab", "new tab"),
    ("show downloads", "open downloads"),
    ("open my pictures folder", "open pictures"),
    ("copy this", "copy"),
    ("paste that", "paste"),
    ("undo it please", "undo"),
    ("save my work", "save"),
    ("minimize the browser", "minimize"),
    ("could you minimise it", "minimize"),
    ("erase what you just typed", "unwrite"),
    ("delete the text you wrote", "unwrite"),
    ("reload this page", "refresh"),
    ("go back one page", "go back"),
    ("open the calculator", "open calculator"),
    ("grab a screenshot", "screenshot"),
    ("select everything", "select all"),
    ("open file explorer", "open file explorer"),
];

fn name(steps: &[Step]) -> String {
    match steps {
        [Step::Keys(name, _)] => name.to_string(),
        [Step::Open(app)] if app == "private window" => "private".into(),
        [Step::Open(app)] => format!("open {app}"),
        [Step::Window(verb, _)] => format!("{verb:?}").to_lowercase(),
        [Step::Unwrite] => "unwrite".into(),
        [Step::Screenshot] => "screenshot".into(),
        [Step::Lock] => "lock".into(),
        other => format!("{other:?}"),
    }
}

/// (wrong actions, misses). A miss goes on to the model; a wrong action is carried out.
fn score(cases: &[(&str, &str)]) -> (Vec<String>, Vec<String>) {
    let (mut wrong, mut missed) = (Vec::new(), Vec::new());
    for (words, want) in cases {
        match parse(words).filter(|steps| confident(steps)) {
            Some(steps) if name(&steps) == *want => {}
            Some(steps) => wrong.push(format!("{words:?} -> {}, wanted {want}", name(&steps))),
            None => missed.push(format!("{words:?}, wanted {want}")),
        }
    }
    (wrong, missed)
}

#[test]
fn everyday_requests() {
    assert_eq!(score(TUNED), (Vec::new(), Vec::new()));
}

#[test]
#[ignore]
fn held_out_everyday() {
    let (wrong, missed) = score(HELD);
    println!("held out {}: wrong {wrong:#?}\nmissed {missed:#?}", HELD.len());
}

/// What failed in real use, in the exact words heard: these must not come back.
#[test]
fn failed_in_real_use() {
    use Step::{Dismiss, Open, Play};
    for (said, want) in [
        ("close the pop-up", Dismiss),
        ("Uh, close the pop-up.", Dismiss),
        ("Close the pop-up.", Dismiss),
        ("please close the pop-up", Dismiss),
        ("Open Deco.fun", Open("deco.fun".into())),
        ("please open incognito mode.", Open("private window".into())),
        ("please open my browser and go to incognito mode.\"", Open("private window".into())),
        ("Turn on incognito mode.", Open("private window".into())),
        ("Play the episode", Play(Some("the episode".into()))),
    ] {
        assert_eq!(parse(said), Some(vec![want]), "{said}");
    }
    // Refusals and questions stay what they are.
    for said in
        ["don't turn on incognito mode", "turn off incognito mode", "is incognito mode on", "what is incognito mode"]
    {
        let steps = parse(said).unwrap_or_default();
        assert!(!steps.contains(&Open("private window".into())), "{said}: {steps:?}");
    }
    // A click on something in the window is left to the tree.
    for said in
        ["Open, uh, the first, uh, uh, card.", "please click episode one.", "click the episode one on my screen."]
    {
        assert!(matches!(parse(said).as_deref(), Some([Step::Screen(_)])), "{said}: {:?}", parse(said));
    }
    assert!(crate::desktop::is_site("deco.fun") && !crate::desktop::is_site("notes.txt"));
}
