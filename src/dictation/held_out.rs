//! Written before the rules it scores. First score: see the note at the test.
use super::*;

#[test]
#[ignore]
fn held_out() {
    let mut wrong = Vec::new();
    for (said, want) in [
        ("milk comma eggs comma and bread", "Milk, eggs, and bread"),
        ("see attached open bracket page two close bracket", "See attached (page two)"),
        ("he said open quote hello close quote", "He said \"hello\""),
        ("mail me at sam at sign example.com", "Mail me at sam@example.com"),
        ("the growth was ten percent sign", "The growth was ten%"),
        ("um so we should uh probably leave", "So we should probably leave"),
        ("that was the worst period of my life", "That was the worst period of my life"),
        ("we had a dash of salt", "We had a dash of salt"),
        ("is this right question mark new line yes", "Is this right?\nYes"),
        ("Put a comma after the name", "Put a comma after the name"),
    ] {
        let got = tidy(said);
        if got != want {
            wrong.push(format!("{said:?} -> {got:?}, wanted {want:?}"));
        }
    }
    for (before, next, want) in [
        ("I went to the", "Shop yesterday.", " Shop yesterday."),
        ("We left early", "And went home.", " and went home."),
        ("It is done.", "now rest", " Now rest"),
        ("Hello", ", world", ", world"),
        ("First line\n", "second", "Second"),
    ] {
        let got = join(Some(before), next);
        if got != want {
            wrong.push(format!("{before:?} + {next:?} -> {got:?}, wanted {want:?}"));
        }
    }
    for (said, silent) in
        [("Mm-hmm.", true), ("Uh, um.", true), ("...", true), ("Oh no.", false), ("Hum a tune", false)]
    {
        if wordless(said) != silent {
            wrong.push(format!("wordless({said:?})"));
        }
    }
    println!("held out 20: {} wrong {wrong:#?}", wrong.len());
}
