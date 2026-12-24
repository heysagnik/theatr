//! Built trees stand in for windows; the live timing test reads a real one.
use super::*;

/// Times the capture and a query on the window with this title, if it is there:
/// `TREE_TITLE=... cargo test --release tree::tests::timing -- --ignored --nocapture`
#[test]
#[ignore]
fn timing() {
    let wanted = std::env::var("TREE_TITLE").unwrap_or_default();
    let Some(window) = crate::desktop::windows().into_iter().find(|w| w.title.contains(&wanted)) else {
        panic!("no window titled {wanted}")
    };
    let screen = crate::platform::Screen::new().unwrap();
    let (mut captures, mut queries) = (Vec::new(), Vec::new());
    let mut tree = Tree::default();
    for _ in 0..15 {
        let start = std::time::Instant::now();
        tree = screen.tree(window.window).unwrap();
        captures.push(start.elapsed().as_millis());
        let start = std::time::Instant::now();
        let _ = tree.find(&std::env::var("TREE_SAY").unwrap_or_else(|_| "click the first card".into()));
        queries.push(start.elapsed().as_micros());
    }
    captures.sort();
    queries.sort();
    println!("nodes {} controls {} dialog {}", tree.nodes.len(), tree.controls(5000).len(), tree.has_dialog());
    println!(
        "capture p50 {} ms p95 {} ms; query p50 {} us p95 {} us",
        captures[7], captures[14], queries[7], queries[14]
    );
    for said in std::env::var("TREE_SAY").unwrap_or_default().split(';') {
        let found = tree.find(said);
        let shown = match &found {
            Some(Found::One(i)) => format!("{:?}", tree.control(*i)),
            Some(Found::Which(many)) => {
                format!("which {:?}", many.iter().map(|&i| tree.control(i).name).collect::<Vec<_>>())
            }
            other => format!("{other:?}"),
        };
        println!("{said:?} -> {shown}");
    }
    if std::env::var_os("TREE_DUMP").is_some() {
        for (i, n) in tree.nodes.iter().enumerate().take(300) {
            println!(
                "{i} <{} {:?} {:?} {} {:?}",
                n.parent,
                n.kind,
                n.name,
                if n.visible { "" } else { "hidden" },
                n.rect
            );
        }
    }
}

// ---------------------------------------------------------------- built windows

const WINDOW: [i32; 4] = [0, 0, 1600, 1000];

fn n(kind: Kind, name: &str, rect: [i32; 4], children: Vec<Raw>) -> Raw {
    Raw::new(Node::new(kind, name, rect), children)
}
fn leaf(kind: Kind, name: &str, x: i32, y: i32) -> Raw {
    n(kind, name, [x, y, x + 120, y + 30], vec![])
}
fn window(children: Vec<Raw>) -> Tree {
    Tree::build(n(Kind::Group, "", WINDOW, children))
}

/// A show's page: a menu with an "Episodes" link, the episode list, each with a Play.
fn show() -> Tree {
    let episode = |i: i32, title: &str| {
        let y = 200 + 100 * i;
        n(
            Kind::Item,
            "",
            [300, y, 1300, y + 90],
            vec![leaf(Kind::Link, title, 320, y + 10), n(Kind::Button, "Play", [1200, y + 20, 1260, y + 60], vec![])],
        )
    };
    window(vec![
        n(
            Kind::Navigation,
            "",
            [0, 80, 1600, 130],
            vec![leaf(Kind::Link, "Home", 20, 90), leaf(Kind::Link, "Episodes", 200, 90)],
        ),
        n(
            Kind::Main,
            "",
            [250, 140, 1350, 1000],
            vec![
                leaf(Kind::Heading, "Episodes", 300, 150),
                n(
                    Kind::List,
                    "",
                    [300, 200, 1300, 700],
                    vec![episode(0, "The pilot"), episode(1, "The second act"), episode(2, "Night train")],
                ),
            ],
        ),
    ])
}

fn pressed(tree: &Tree, said: &str) -> String {
    match tree.find(said) {
        Some(Found::One(at)) => {
            let c = tree.control(at);
            format!("{} {} @{}", c.kind, c.name, c.rect[1])
        }
        Some(Found::Which(many)) => format!("which {}", many.len()),
        Some(Found::Missing) => "missing".into(),
        None => "none".into(),
    }
}

/// The words from the log, as they were heard: "Episodes" the menu link must not be taken.
#[test]
fn episode_one_is_the_first_of_the_list_not_the_episodes_link() {
    let tree = show();
    for said in ["please click episode one.", "click the episode one on my screen."] {
        assert_eq!(pressed(&tree, said), "link The pilot @210", "{said}");
    }
    for said in ["Play the episode one", "play episode one", "please play the first episode"] {
        assert_eq!(pressed(&tree, said), "button Play @220", "{said}");
    }
    assert_eq!(pressed(&tree, "play episode three"), "button Play @420");
    assert_eq!(pressed(&tree, "open the last episode"), "link Night train @410");
    assert_eq!(pressed(&tree, "click Episodes"), "link Episodes @90");
    assert_eq!(pressed(&tree, "play night train"), "button Play @420");
}

/// "Open, uh, the first, uh, uh, card." once pressed a box the size of the page.
#[test]
fn the_first_card_is_a_card_not_the_page() {
    let card =
        |x: i32, name: &str| n(Kind::Group, "", [x, 300, x + 300, 500], vec![leaf(Kind::Link, name, x + 10, 320)]);
    let tree = window(vec![n(
        Kind::Document,
        "All sites",
        [0, 80, 1600, 1000],
        vec![
            leaf(Kind::Link, "accessibility", 20, 90),
            n(Kind::Group, "", [100, 300, 1400, 500], vec![card(100, "Aster"), card(450, "Birch"), card(800, "Cedar")]),
        ],
    )]);
    assert_eq!(pressed(&tree, "Open, uh, the first, uh, uh, card."), "link Aster @320");
    assert_eq!(pressed(&tree, "click the third card"), "link Cedar @320");
    assert_eq!(pressed(&tree, "click the last card"), "link Cedar @320");
}

#[test]
fn places_neighbours_and_equals() {
    let row = |y: i32, who: &str| {
        n(
            Kind::Item,
            "",
            [300, y, 1300, y + 60],
            vec![leaf(Kind::Text, who, 320, y + 10), leaf(Kind::Button, "Call", 900, y + 10)],
        )
    };
    let tree = window(vec![
        n(Kind::Sidebar, "", [0, 100, 250, 1000], vec![leaf(Kind::Link, "Downloads", 20, 200)]),
        n(
            Kind::Main,
            "",
            [300, 100, 1600, 1000],
            vec![
                leaf(Kind::Link, "Downloads", 700, 150),
                n(Kind::List, "", [300, 200, 1300, 400], vec![row(200, "Asha"), row(280, "Ben"), row(360, "Chen")]),
            ],
        ),
        n(
            Kind::Dialog,
            "Cookies",
            [500, 400, 1100, 700],
            vec![leaf(Kind::Button, "Accept all", 600, 600), leaf(Kind::Button, "Close", 900, 420)],
        ),
    ]);
    assert_eq!(pressed(&tree, "click downloads in the sidebar"), "link Downloads @200");
    assert_eq!(pressed(&tree, "click downloads"), "link Downloads @150");
    assert_eq!(pressed(&tree, "click the call button next to Ben"), "button Call @290");
    assert_eq!(pressed(&tree, "click call"), "which 3");
    assert_eq!(pressed(&tree, "click close in the dialog"), "button Close @420");
    assert_eq!(tree.closer().map(|at| tree.control(at).name), Some("Close".into()));
    assert_eq!(pressed(&tree, "click the export button"), "missing");
}

/// A pop-up with no dialog role: only an unmistakable close button; a browser tab's is not one.
#[test]
fn closing_a_pop_up_never_agrees_or_closes_a_tab() {
    let tree = window(vec![
        n(
            Kind::Tabs,
            "",
            [0, 0, 800, 40],
            vec![n(Kind::Tab, "News", [0, 0, 200, 40], vec![leaf(Kind::Button, "Close tab", 150, 5)])],
        ),
        leaf(Kind::Button, "Accept", 700, 500),
    ]);
    assert_eq!(tree.closer(), None);
}

#[test]
fn a_picture_pane_is_seen_as_one_and_names_are_data() {
    let tree = window(vec![
        leaf(Kind::Button, "Save", 20, 20),
        leaf(Kind::Button, "Load", 200, 20),
        leaf(Kind::Button, "Help", 380, 20),
        n(Kind::Image, "", [0, 100, 1600, 1000], vec![]),
    ]);
    assert_eq!(tree.opaque(), Some([0, 100, 1600, 1000]));
    assert!(!tree.sparse());
    let (text, press, open) = tree.outline(0, 30);
    assert_eq!((press.len(), open.len()), (3, 0), "{text}");
}

/// Natural phrasings written before the queries were run on them. Score, do not tune.
/// `cargo test --release tree::tests::held_out -- --ignored --nocapture`
#[test]
#[ignore]
fn held_out() {
    let tree = show();
    const SHOW: &[(&str, &str)] = &[
        ("could you play the second episode", "button Play @320"),
        ("play episode 2 for me", "button Play @320"),
        ("put on the third episode", "button Play @420"),
        ("click on the first episode", "link The pilot @210"),
        ("open episode two please", "link The second act @310"),
        ("I want to watch the last episode", "button Play @420"),
        ("go to the second episode", "link The second act @310"),
        ("can you click the pilot", "link The pilot @210"),
        ("select night train", "link Night train @410"),
        ("press play on the second one", "button Play @320"),
        ("hit home", "link Home @90"),
        ("um, play the second act", "button Play @320"),
        ("show me episode three", "link Night train @410"),
        ("tap the episodes tab", "link Episodes @90"),
        ("click the 3rd episode on screen", "link Night train @410"),
        ("play the one called night train", "button Play @420"),
        ("click the fifth episode", "missing"),
        ("click the settings button", "missing"),
        ("what is the first episode about", "none"),
        ("don't play episode one", "none"),
    ];
    let mut right = 0;
    let mut wrong_action = 0;
    for (said, want) in SHOW {
        let got = pressed(&tree, said);
        if got == *want {
            right += 1;
        } else {
            wrong_action += usize::from(got.starts_with("link") || got.starts_with("button"));
            println!("{said:?} -> {got}, wanted {want}");
        }
    }
    println!("held out: {right}/{} right, {wrong_action} wrong actions", SHOW.len());
}

#[test]
fn an_open_menu_says_what_it_holds() {
    let item = |name: &str, state: Option<&str>, keys: &str| {
        let mut n = Node::new(Kind::MenuItem, name, [0, 0, 50, 20]);
        n.state = state.map(str::to_string);
        n.extra = keys.into();
        Raw::new(n, Vec::new())
    };
    let app = |file: &str, popup: Vec<Raw>| {
        let bar = vec![item("File", Some(file), ""), item("View", Some("collapsed"), "")];
        window(vec![n(Kind::Menu, "bar", [0, 0, 100, 20], bar), n(Kind::Menu, "popup", [0, 20, 100, 90], popup)])
    };
    let before = app("collapsed", Vec::new());
    assert_eq!(before.menu_bar().len(), 2);
    assert_eq!(before.open_menu(), None);
    let after = app("expanded", vec![item("Save", None, "Ctrl+S"), item("Recent", Some("collapsed"), "")]);
    let save = vec![("Save".to_string(), "Ctrl+S".to_string())];
    assert_eq!(after.commands_since(&before), save);
    assert_eq!(after.open_menu(), Some(("File".to_string(), save)));
}
