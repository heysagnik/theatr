//! How a person gets common things done, whatever the app: where the thing usually is and
//! the way there when it is not in sight. The model is told this and chooses for itself;
//! code only turns down offers in the way and stops where the person is needed.
use crate::harness::Item;
use crate::platform::Control;

pub struct Flow {
    /// How a request for it begins.
    asks: &'static [&'static str],
    /// Names to look for, the thing itself first, then each place it is usually kept.
    path: &'static [&'static [&'static str]],
}

/// Menus that hold what is not on the page.
const MORE: &[&str] = &["more", "more options", "more actions", "menu", "settings"];
const ACCOUNT: &[&str] = &["account", "profile", "account menu", "your account", "account and profile"];

const FLOWS: &[Flow] = &[
    Flow { asks: &["sign out", "log out", "logout"], path: &[&["sign out", "log out", "logout"], ACCOUNT, MORE] },
    Flow { asks: &["download this", "download the", "download it"], path: &[&["download", "save as"], MORE] },
    Flow { asks: &["share this", "share the", "share it"], path: &[&["share", "copy link"], MORE] },
    Flow {
        asks: &["attach a file", "attach the file", "attach file"],
        path: &[&["attach file", "attach files", "attach", "upload from computer"], &["insert"], MORE],
    },
    Flow {
        asks: &["check for updates", "check for an update"],
        path: &[
            &["check for updates", "check for update"],
            &["about", "software update", "windows update", "updates"],
            &["help"],
            MORE,
        ],
    },
    Flow {
        asks: &["add this to cart", "add this to the cart", "add to cart", "add it to the cart", "add it to cart"],
        path: &[&["add to cart", "add to basket", "add to bag"]],
    },
    Flow { asks: &["unsubscribe"], path: &[&["unsubscribe"], MORE] },
    // Someone's page on a social site: found by searching for them, then opened.
    Flow {
        asks: &[
            "follow the account",
            "follow this account",
            "follow their account",
            "follow them",
            "follow him",
            "follow her",
            "follow this person",
            "follow this page",
        ],
        path: &[&["follow", "follow back"], &["search"]],
    },
    Flow {
        asks: &[
            "open the account",
            "open the user",
            "open the profile",
            "open their profile",
            "open his profile",
            "open her profile",
            "open their account",
            "open his account",
            "open her account",
            "go to the profile",
            "go to their profile",
            "go to the account",
            "show me the profile",
        ],
        path: &[&["profile", "view profile"], &["search"]],
    },
    Flow { asks: &["block this"], path: &[&["block"], MORE] },
    Flow { asks: &["report this"], path: &[&["report"], MORE] },
    Flow { asks: &["export this", "export the", "export it"], path: &[&["export", "export as"], &["file"], MORE] },
    Flow {
        asks: &["change the language", "change language"],
        path: &[&["language", "languages", "display language"], &["general", "language and region"], ACCOUNT, MORE],
    },
    Flow {
        asks: &["change the theme", "change theme"],
        path: &[&["theme", "themes"], &["appearance", "personalization", "display"], ACCOUNT, MORE],
    },
];

/// Buttons that only turn an offer down, so pressing one agrees to nothing.
const OFFERS: &[&str] = &["no thanks", "not now", "maybe later", "skip for now", "remind me later", "reject all"];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('&', " and ")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The workflow a request is for, if it is one of these.
pub fn find(goal: &str) -> Option<&'static Flow> {
    const POLITE: &[&str] = &["okay", "ok", "so", "hey", "please", "can", "could", "you", "now", "just", "uh", "um"];
    let all = words(goal);
    let line = all.iter().map(String::as_str).skip_while(|w| POLITE.contains(w)).collect::<Vec<_>>().join(" ");
    // "Open the settings and sign out": the last part says what is wanted.
    let part = line.rsplit(" and ").next()?.rsplit(" then ").next()?;
    let part = format!("{part} ");
    FLOWS.iter().find(|f| f.asks.iter().any(|ask| part.starts_with(&format!("{ask} "))))
}

/// Is this what the name says, give or take a word or two ("Download PDF")?
fn called(name: &str, wanted: &str) -> bool {
    let (name, wanted) = (words(name), words(wanted));
    name.len() <= wanted.len() + 2 && name.windows(wanted.len()).any(|w| w == wanted.as_slice())
}

impl Flow {
    /// How far from the thing itself a control of this name is: 0 is the thing.
    pub fn level(&self, name: &str) -> Option<usize> {
        self.path.iter().position(|names| names.iter().any(|wanted| called(name, wanted)))
    }

    /// Is the thing, or a way to it, on the screen?
    pub fn in_sight(&self, items: &[Item]) -> bool {
        items.iter().any(|i| i.control.kind != "textbox" && self.level(&i.control.name).is_some())
    }

    /// What the model is told: the names to look for, in the order to try them.
    pub fn advice(&self) -> String {
        let names: Vec<String> = self.path.iter().map(|level| level[..level.len().min(2)].join(" or ")).collect();
        match names.split_first() {
            Some((thing, ways)) if !ways.is_empty() => {
                format!("click {thing}; if it is not listed, first open {}", ways.join(", or "))
            }
            _ => format!("click {}", names.concat()),
        }
    }
}

pub fn an_offer(name: &str) -> bool {
    let name = words(name).join(" ");
    OFFERS.contains(&name.as_str())
}

/// Something in the way that is safe to turn down.
pub fn in_the_way(items: &[Item]) -> Option<Control> {
    items.iter().map(|i| &i.control).find(|c| c.kind != "textbox" && an_offer(&c.name)).cloned()
}

/// Why only the person can go on from this screen, if so.
pub fn needs_the_person(items: &[Item], goal: &str) -> Option<&'static str> {
    let goal = words(goal);
    let said = |w: &str| goal.iter().any(|g| g == w);
    let has = |kind: &str, wanted: &str| {
        items.iter().any(|i| (kind.is_empty() || i.control.kind == kind) && words(&i.control.name).join(" ") == wanted)
    };
    if (has("textbox", "password") || has("textbox", "enter your password")) && !said("password") {
        return Some("this wants you to sign in first, which I leave to you");
    }
    if (has("", "don t save") || has("", "discard changes")) && !said("save") && !said("discard") {
        return Some("it is asking whether to save your work. Say save, or don't save");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_matched_to_workflows() {
        for said in ["sign out", "please log out", "open the menu and sign out", "download this file"] {
            assert!(find(said).is_some(), "{said}");
        }
        for said in ["open downloads", "find the report", "we should sign out more often", "shared the news"] {
            assert!(find(said).is_none(), "{said}");
        }
    }

    #[test]
    fn a_name_must_be_about_the_thing() {
        assert!(called("Download PDF", "download") && called("Sign out", "sign out"));
        assert!(!called("Downloads", "download") && !called("How to download our app today", "download"));
        assert!(an_offer("No, thanks") && !an_offer("Accept all"));
    }
}
