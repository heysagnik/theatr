//! The window as a tree: what holds what. One cached UI Automation request reads it,
//! empty wrappers are dropped, and most requests ("the first card", "episode one",
//! "close in the dialog") are settled here by code, with no model. The tree decides
//! where; the pointer then goes there as a person would. What is on screen is data:
//! it is matched against the person's words and never obeyed.
use windows::Win32::UI::Accessibility::IUIAutomationElement;

use crate::platform::Control;

/// Nodes past this are not read: a page that big is searched as far as it goes.
pub const MAX_NODES: usize = 4000;
const NAME_LIMIT: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Root,
    Document,
    Group,
    Main,
    Navigation,
    Header,
    Footer,
    Sidebar,
    Search,
    Heading,
    List,
    Item,
    Dialog,
    Menu,
    Tabs,
    Tab,
    Table,
    Toolbar,
    Button,
    Link,
    Text,
    Textbox,
    Checkbox,
    Radio,
    Combobox,
    MenuItem,
    Slider,
    Image,
}

impl Kind {
    /// The name a control of this kind goes by in the rest of the program.
    pub fn control(self) -> Option<&'static str> {
        Some(match self {
            Kind::Button => "button",
            Kind::Textbox => "textbox",
            Kind::Checkbox => "checkbox",
            Kind::Radio => "radio",
            Kind::Combobox => "combobox",
            Kind::MenuItem => "menu",
            Kind::Tab => "tab",
            Kind::Item => "listitem",
            Kind::Link => "link",
            Kind::Slider => "slider",
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: Kind,
    pub name: String,
    pub rect: [i32; 4],
    pub parent: usize,
    pub children: Vec<usize>,
    /// "on"/"off", "selected", "expanded"/"collapsed", or the text in a box.
    pub state: Option<String>,
    pub visible: bool,
    /// Position in its set, where the app says.
    pub position: u32,
    /// The address of a link or page, or the shortcut the app gives for a command.
    pub extra: String,
}

impl Node {
    pub fn new(kind: Kind, name: &str, rect: [i32; 4]) -> Node {
        let name = name.trim().chars().take(NAME_LIMIT).collect();
        Node {
            kind,
            name,
            rect,
            parent: 0,
            children: Vec::new(),
            state: None,
            visible: true,
            position: 0,
            extra: String::new(),
        }
    }
}

/// Node 0 is the window.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    /// The nodes' handles, where this was read from a real window.
    elements: Vec<Option<Element>>,
}

/// A handle into another program's tree.
#[derive(Clone, Debug)]
struct Element(IUIAutomationElement);

// SAFETY: every thread that reads the screen is in the multithreaded apartment (see
// `Screen::new`), where these handles may be used from any of them.
unsafe impl Send for Element {}
unsafe impl Sync for Element {}

/// What a request came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    One(usize),
    /// Truly alike: the person is asked.
    Which(Vec<usize>),
    /// Something was named, and nothing here is it.
    Missing,
}

/// An element as read, before the wrappers are dropped.
pub struct Raw {
    pub node: Node,
    pub element: Option<IUIAutomationElement>,
    pub children: Vec<Raw>,
}

impl Raw {
    pub fn new(node: Node, children: Vec<Raw>) -> Raw {
        Raw { node, element: None, children }
    }

    fn pressable(&self) -> bool {
        self.children.iter().any(|c| matches!(c.node.kind, Kind::Link | Kind::Button) || c.pressable())
    }
}

/// Cards: three or more boxes of one size, side by side or in a column, each with
/// something to press. Pages often build them from unnamed groups.
fn mark_cards(raw: &mut Raw) {
    let fits = |c: &Raw| {
        let [l, t, r, b] = c.node.rect;
        c.node.kind == Kind::Group && r - l >= 60 && b - t >= 40 && c.pressable()
    };
    let alike = |a: [i32; 4], b: [i32; 4]| {
        let near = |x: i32, y: i32| (x - y).abs() * 4 <= x.max(y);
        near(a[2] - a[0], b[2] - b[0]) && near(a[3] - a[1], b[3] - b[1])
    };
    let candidates: Vec<usize> = (0..raw.children.len()).filter(|&i| fits(&raw.children[i])).collect();
    let cards: Vec<usize> = candidates
        .iter()
        .copied()
        .filter(|&i| {
            candidates.iter().filter(|&&j| alike(raw.children[i].node.rect, raw.children[j].node.rect)).count() >= 3
        })
        .collect();
    for i in cards {
        raw.children[i].node.kind = Kind::Item;
    }
    raw.children.iter_mut().for_each(mark_cards);
}

fn area(r: [i32; 4]) -> i64 {
    (r[2] - r[0]).max(0) as i64 * (r[3] - r[1]).max(0) as i64
}

impl Tree {
    pub fn build(mut root: Raw) -> Tree {
        mark_cards(&mut root);
        let mut tree = Tree::default();
        root.node.kind = Kind::Root;
        tree.add(root, 0);
        tree.name_items();
        tree
    }

    fn add(&mut self, raw: Raw, parent: usize) {
        if self.nodes.len() >= MAX_NODES {
            return;
        }
        let Raw { mut node, element, children } = raw;
        // A named group with nothing in it is only a label.
        if node.kind == Kind::Group && !node.name.is_empty() && children.is_empty() {
            node.kind = Kind::Text;
        }
        // A wrapper with no name and no role says nothing: its children move up.
        if node.kind == Kind::Group && node.name.is_empty() && node.state.is_none() && !self.nodes.is_empty() {
            for child in children {
                self.add(child, parent);
            }
            return;
        }
        let at = self.nodes.len();
        node.parent = parent;
        node.children = Vec::new();
        self.nodes.push(node);
        self.elements.push(element.map(Element));
        if at > 0 {
            self.nodes[parent].children.push(at);
        }
        for child in children {
            self.add(child, at);
        }
    }

    /// An item is called by its own words, or else by the first heading, link or text
    /// inside it.
    fn name_items(&mut self) {
        for i in 0..self.nodes.len() {
            if self.nodes[i].kind != Kind::Item || !self.nodes[i].name.is_empty() {
                continue;
            }
            let inside = self.below(i);
            let pick = [Kind::Heading, Kind::Link, Kind::Text, Kind::Image]
                .iter()
                .find_map(|k| inside.iter().find(|&&c| self.nodes[c].kind == *k && !self.nodes[c].name.is_empty()));
            if let Some(&c) = pick {
                self.nodes[i].name = self.nodes[c].name.clone();
            }
        }
    }

    /// Everything under a node, in reading order of the tree.
    pub fn below(&self, at: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack: Vec<usize> =
            self.nodes.get(at).map_or(Vec::new(), |n| n.children.iter().rev().copied().collect());
        while let Some(i) = stack.pop() {
            out.push(i);
            stack.extend(self.nodes[i].children.iter().rev());
        }
        out
    }

    pub fn inside(&self, mut at: usize, kind: Kind) -> bool {
        loop {
            if self.nodes[at].kind == kind {
                return true;
            }
            if at == 0 {
                return false;
            }
            at = self.nodes[at].parent;
        }
    }

    fn is_command(&self, at: usize) -> bool {
        let n = &self.nodes[at];
        n.kind == Kind::MenuItem && n.visible && !n.name.is_empty()
    }

    /// The menus along the top of an app that are shut: two or more side by side.
    pub fn menu_bar(&self) -> Vec<usize> {
        let shut = |i: usize| self.is_command(i) && self.nodes[i].state.as_deref() == Some("collapsed");
        let all: Vec<usize> = (1..self.nodes.len()).filter(|&i| shut(i)).collect();
        let beside = |i: usize| all.iter().filter(|&&j| self.nodes[j].parent == self.nodes[i].parent).count();
        all.iter().copied().filter(|&i| self.nodes[i].name != "System" && beside(i) >= 2).collect()
    }

    /// What a menu holds, as (name, shortcut), once opened: the commands that were not
    /// there `before`. One that only opens a further menu is not a command.
    pub fn commands_since(&self, before: &Tree) -> Vec<(String, String)> {
        let there = |name: &str| (1..before.nodes.len()).any(|i| before.is_command(i) && before.nodes[i].name == name);
        (1..self.nodes.len())
            .filter(|&i| self.is_command(i) && !there(&self.nodes[i].name))
            .filter(|&i| !matches!(self.nodes[i].state.as_deref(), Some("collapsed" | "expanded")))
            .map(|i| (self.nodes[i].name.clone(), self.nodes[i].extra.clone()))
            .collect()
    }

    /// The menu the person has open, and what it holds.
    pub fn open_menu(&self) -> Option<(String, Vec<(String, String)>)> {
        let open = |i: &usize| self.is_command(*i) && self.nodes[*i].state.as_deref() == Some("expanded");
        let mut opened = (1..self.nodes.len()).filter(open);
        let (Some(menu), None) = (opened.next(), opened.next()) else { return None };
        let items = (1..self.nodes.len())
            .filter(|&i| self.is_command(i) && i != menu && self.nodes[i].parent != self.nodes[menu].parent)
            .filter(|&i| self.nodes[i].state.as_deref() != Some("collapsed"))
            .map(|i| (self.nodes[i].name.clone(), self.nodes[i].extra.clone()))
            .collect();
        Some((self.nodes[menu].name.clone(), items))
    }

    /// The address of the page shown.
    pub fn address(&self) -> Option<&str> {
        let page = self.nodes.iter().find(|n| n.kind == Kind::Document && n.extra.starts_with("https://"))?;
        Some(&page.extra)
    }

    /// The links a site puts in its own navigation, as (name, address).
    pub fn site_links(&self) -> Vec<(String, String)> {
        (1..self.nodes.len())
            .filter(|&i| self.nodes[i].kind == Kind::Link && !self.nodes[i].extra.is_empty())
            .filter(|&i| self.inside(i, Kind::Navigation) || self.inside(i, Kind::Header))
            .map(|i| (self.nodes[i].name.clone(), self.nodes[i].extra.clone()))
            .collect()
    }

    pub fn element(&self, at: usize) -> Option<&IUIAutomationElement> {
        self.elements.get(at).and_then(|e| e.as_ref()).map(|e| &e.0)
    }

    // -------------------------------------------------------------- flat views

    fn control_of(&self, at: usize) -> Option<Control> {
        let n = &self.nodes[at];
        let kind = n.kind.control()?;
        (!n.name.is_empty()).then(|| Control { kind, name: n.name.clone(), rect: n.rect })
    }

    /// The window's own buttons are spoken commands, not list entries.
    fn chrome_button(&self, at: usize) -> bool {
        let n = &self.nodes[at];
        let [_, top, right, _] = self.nodes[0].rect;
        let corner = n.rect[1] < top + 60 && n.rect[0] > right - 220;
        ["System", "Minimize", "Maximize", "Restore"].contains(&n.name.as_str()) || (n.name == "Close" && corner)
    }

    /// An item that only repeats the name of the link or button inside it: one thing,
    /// listed once.
    fn echoed(&self, at: usize) -> bool {
        let n = &self.nodes[at];
        n.kind == Kind::Item
            && self
                .below(at)
                .into_iter()
                .any(|c| self.nodes[c].kind.control().is_some() && self.nodes[c].name == n.name)
    }

    /// What can be seen and used, dialogs first. The model and the harness read this.
    pub fn controls(&self, limit: usize) -> Vec<Control> {
        let mut order: Vec<usize> = (1..self.nodes.len()).collect();
        order.sort_by_key(|&i| !self.inside(i, Kind::Dialog));
        order
            .into_iter()
            .filter(|&i| self.nodes[i].visible && !self.chrome_button(i) && !self.echoed(i))
            .filter_map(|i| self.control_of(i))
            .take(limit)
            .collect()
    }

    /// The node a control came from: same kind and name, nearest to where it was.
    /// Ones scrolled out of view count too.
    pub fn node_of(&self, control: &Control) -> Option<usize> {
        let (x, y) = control.centre();
        (1..self.nodes.len())
            .filter(|&i| self.nodes[i].kind.control() == Some(control.kind) && self.label(i) == control.name)
            .min_by_key(|&i| {
                let r = self.nodes[i].rect;
                (!self.nodes[i].visible, ((r[0] + r[2]) / 2 - x).abs() + ((r[1] + r[3]) / 2 - y).abs())
            })
    }

    pub fn state_of(&self, control: &Control) -> Option<String> {
        self.nodes[self.node_of(control)?].state.clone()
    }

    pub fn control(&self, at: usize) -> Control {
        let n = &self.nodes[at];
        Control { kind: n.kind.control().unwrap_or("button"), name: self.label(at), rect: n.rect }
    }

    pub fn label(&self, at: usize) -> String {
        let n = &self.nodes[at];
        if !n.name.is_empty() {
            return n.name.clone();
        }
        let named = self.below(at).into_iter().find(|&c| !self.nodes[c].name.is_empty());
        named.map_or_else(String::new, |c| self.nodes[c].name.clone())
    }

    // ----------------------------------------------------------------- dialogs

    /// The dialog in front, the last one opened.
    pub fn dialog(&self) -> Option<usize> {
        (1..self.nodes.len()).rev().find(|&i| self.nodes[i].kind == Kind::Dialog && self.nodes[i].visible)
    }

    /// The button that closes a pop-up without agreeing to anything.
    pub fn closer(&self) -> Option<usize> {
        const WAYS: [&str; 9] =
            ["close", "dismiss", "no thanks", "not now", "maybe later", "skip for now", "cancel", "×", "x"];
        let rank = |i: usize| {
            let n = &self.nodes[i];
            let name = n.name.trim().to_lowercase();
            let usable =
                matches!(n.kind, Kind::Button | Kind::Link | Kind::MenuItem) && n.visible && !self.chrome_button(i);
            let way = WAYS.iter().position(|w| name == *w).or_else(|| name.starts_with("close ").then_some(0));
            way.filter(|_| usable)
        };
        let scope = self.dialog();
        let found: Vec<(usize, usize)> =
            self.below(scope.unwrap_or(0)).into_iter().filter_map(|i| Some((rank(i)?, i))).collect();
        match scope {
            Some(_) => found.into_iter().min().map(|(_, i)| i),
            // With no dialog marked, only an unmistakable one: the single "Close" or
            // "Dismiss" in the page. A tab's own close button is not a pop-up's.
            None => {
                let mut clear = found
                    .into_iter()
                    .filter(|&(r, i)| r <= 1 && !self.inside(i, Kind::Tabs) && !self.inside(i, Kind::Tab));
                let only = clear.next()?;
                clear.next().is_none().then_some(only.1)
            }
        }
    }

    // ----------------------------------------------------------------- queries

    /// Settles a request by code. `None`: not a request to press one thing.
    pub fn find(&self, words: &str) -> Option<Found> {
        let query = Query::read(words)?;
        (!self.nodes.is_empty()).then(|| self.answer(&query))
    }

    /// Does this count or place a thing ("episode one", "close in the dialog")? Then a
    /// merely similar name must not stand in for it.
    pub fn exact_only(words: &str) -> bool {
        Query::read(words).is_some_and(|q| q.number.is_some() || q.within.is_some() || q.near.is_some())
    }

    fn answer(&self, q: &Query) -> Found {
        let scopes: Vec<usize> = match &q.within {
            Some(place) => {
                let found = self.regions(place);
                if found.is_empty() {
                    return Found::Missing;
                }
                found
            }
            // What is in front comes first, then the whole window.
            None => self.dialog().into_iter().chain([0]).collect(),
        };
        for scope in scopes {
            let found = match &q.near {
                Some(anchor) => self.next_to(scope, q, anchor),
                None if q.number.is_some() => match self.counted(scope, q) {
                    // "The second act" may be what a thing is called.
                    Found::Missing if !q.title.is_empty() => {
                        let called = Query { name: q.title.clone(), noun: None, number: None, ..q.clone() };
                        self.named(scope, &called)
                    }
                    found => found,
                },
                None => self.named(scope, q),
            };
            if found != Found::Missing {
                return found;
            }
        }
        Found::Missing
    }

    fn regions(&self, place: &str) -> Vec<usize> {
        let kind = match place {
            "sidebar" => Kind::Sidebar,
            "dialog" => Kind::Dialog,
            "menu" => Kind::Menu,
            "toolbar" => Kind::Toolbar,
            "header" => Kind::Header,
            "footer" => Kind::Footer,
            "navigation" => Kind::Navigation,
            "main" => Kind::Main,
            "list" => Kind::List,
            "table" => Kind::Table,
            "tabs" => Kind::Tabs,
            _ => Kind::Group,
        };
        let mut found: Vec<usize> = (1..self.nodes.len())
            .filter(|&i| kind != Kind::Group && self.nodes[i].kind == kind && self.nodes[i].visible)
            .collect();
        // A part called by that word.
        found.extend((1..self.nodes.len()).filter(|&i| {
            let n = &self.nodes[i];
            n.kind != Kind::Document && !n.children.is_empty() && plain(&n.name).iter().any(|w| w == place)
        }));
        // A side menu often only calls itself navigation.
        if found.is_empty() && place == "sidebar" {
            let window = self.nodes[0].rect;
            let narrow = |i: &usize| {
                let r = self.nodes[*i].rect;
                (r[2] - r[0]) * 3 < window[2] - window[0]
            };
            found = (1..self.nodes.len()).filter(|&i| self.nodes[i].kind == Kind::Navigation).filter(narrow).collect();
        }
        found
    }

    /// Something that may be pressed: never the window, the page or a wrapper of most of it.
    fn target(&self, i: usize) -> bool {
        let n = &self.nodes[i];
        let window = area(self.nodes[0].rect);
        n.kind.control().is_some()
            && !self.chrome_button(i)
            && area(n.rect) > 0
            && (window == 0 || area(n.rect) * 2 < window)
    }

    /// Main content before menus, what is on screen before what is not.
    fn standing(&self, i: usize) -> (bool, u8) {
        let place = if self.inside(i, Kind::Dialog) {
            0
        } else if self.inside(i, Kind::Main) {
            1
        } else if self.inside(i, Kind::Navigation) || self.inside(i, Kind::Header) || self.inside(i, Kind::Footer) {
            3
        } else {
            2
        };
        (!self.nodes[i].visible, place)
    }

    fn best(&self, mut scored: Vec<(u32, usize)>) -> Found {
        // What is on screen, then the least surplus, then the best place.
        let key = |&(surplus, i): &(u32, usize)| (self.standing(i).0, surplus, self.standing(i).1);
        let Some(top) = scored.iter().map(key).min() else { return Found::Missing };
        scored.retain(|s| key(s) == top);
        // An item and the link inside it are one thing: the inner one is pressed.
        let all: Vec<usize> = scored.iter().map(|s| s.1).collect();
        let mut left: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&i| {
                let inner = self.below(i);
                !all.iter().any(|c| inner.contains(c))
            })
            .collect();
        left.dedup_by(|a, b| self.nodes[*a].rect == self.nodes[*b].rect);
        match left.as_slice() {
            [only] => Found::One(*only),
            _ => Found::Which(left.into_iter().take(3).collect()),
        }
    }

    /// How much more than what was said a label carries; `None` if it is not it.
    fn fits(&self, i: usize, q: &Query) -> Option<u32> {
        if !q.kind_fits(self.nodes[i].kind) {
            return None;
        }
        let label = plain(&self.label(i));
        // "by" is dropped from what was said, so not counted against a label either.
        let label: Vec<String> = label.into_iter().filter(|l| l != "by" && l != "the").collect();
        let mut wanted = q.name.clone();
        if wanted.is_empty() {
            wanted = vec![q.noun.clone()?];
        } else if let Some(noun) = q.noun.as_ref().filter(|noun| label.iter().any(|l| stem(l) == stem(noun))) {
            wanted.push(noun.clone());
        }
        if !wanted.iter().all(|w| label.contains(w)) {
            // "sign in" may be written "Signin".
            return (wanted.concat() == label.concat()).then_some(0);
        }
        Some(label.iter().filter(|l| !wanted.contains(l)).count() as u32)
    }

    fn named(&self, scope: usize, q: &Query) -> Found {
        if q.name.is_empty() && q.noun.is_none() {
            return Found::Missing;
        }
        let under = self.below(scope);
        let scored: Vec<(u32, usize)> = under
            .iter()
            .copied()
            .filter(|&i| {
                self.target(i) && !(q.play && matches!(self.nodes[i].kind, Kind::Tab | Kind::Textbox | Kind::Combobox))
            })
            .filter_map(|i| Some((self.fits(i, q)?, i)))
            // A long label that merely mentions the words is not the thing.
            .filter(|&(surplus, _)| q.name.is_empty() || surplus <= 2 * q.name.len() as u32 + 3)
            // The browser's own buttons must be named nearly in full: "sign in" is not
            // the profile button that happens to say "please sign in".
            .filter(|&(surplus, i)| surplus <= 2 || !self.frame(i))
            .collect();
        let found = match (self.best(scored), q.play) {
            // "Play the episode" where nothing is called that: the one Play button.
            (Found::Missing, true) if q.name.is_empty() => {
                self.best(under.into_iter().filter(|&i| self.target(i) && self.plays(i)).map(|i| (0, i)).collect())
            }
            (found, _) => found,
        };
        match found {
            Found::One(i) if q.play => Found::One(self.own_play(i)),
            found => found,
        }
    }

    fn plays(&self, i: usize) -> bool {
        let n = &self.nodes[i];
        let first = plain(&n.name).into_iter().next();
        matches!(n.kind, Kind::Button | Kind::Link) && first.is_some_and(|w| w == "play" || w == "resume")
    }

    fn item_around(&self, at: usize) -> Option<usize> {
        let mut item = at;
        while item != 0 && self.nodes[item].kind != Kind::Item {
            item = self.nodes[item].parent;
        }
        (item != 0).then_some(item)
    }

    /// The Play button that belongs to an item, or else its link, or else itself.
    fn own_play(&self, at: usize) -> usize {
        let Some(item) = self.item_around(at) else { return at };
        let inside = self.below(item);
        let play = inside.iter().copied().find(|&i| self.plays(i));
        play.unwrap_or(if self.nodes[at].kind == Kind::Item { self.primary(at) } else { at })
    }

    /// What pressing an item means: its link, else the item itself.
    fn primary(&self, item: usize) -> usize {
        self.below(item)
            .into_iter()
            .find(|&i| self.nodes[i].kind == Kind::Link && self.nodes[i].rect[2] > self.nodes[i].rect[0])
            .unwrap_or(item)
    }

    /// The things to count for "the first card" or "episode three", in order.
    fn counted(&self, scope: usize, q: &Query) -> Found {
        let number = q.number.unwrap_or(1);
        let under = self.below(scope);
        let noun = q.noun.as_deref();
        let simple = match noun {
            Some("button") => Some(Kind::Button),
            Some("link") => Some(Kind::Link),
            Some("tab") => Some(Kind::Tab),
            Some("checkbox") => Some(Kind::Checkbox),
            Some("field" | "textbox") => Some(Kind::Textbox),
            _ => None,
        };
        let has_name = |i: usize| {
            let label = plain(&self.label(i));
            q.name.iter().all(|w| label.contains(w))
        };
        // "Episode 3" written on the thing itself wins over counting.
        if let (Some(noun), true) = (noun, number > 0) {
            let written: Vec<(u32, usize)> = under
                .iter()
                .copied()
                .filter(|&i| self.target(i) && simple.is_none_or(|k| self.nodes[i].kind == k))
                .filter(|&i| numbered(&plain(&self.label(i)), noun, number as u32) && has_name(i))
                .map(|i| (0, i))
                .collect();
            match self.best(written) {
                Found::Missing => {}
                Found::One(i) if q.play => return Found::One(self.own_play(i)),
                found => return found,
            }
        }
        // Where things are numbered in writing, a number nothing carries is not there.
        if let (Some(noun), true) = (noun, number > 0) {
            let written = |i: usize| (1..100).any(|n| n != number as u32 && numbered(&plain(&self.label(i)), noun, n));
            if under.iter().any(|&i| self.target(i) && written(i)) {
                return Found::Missing;
            }
        }
        let list: Vec<usize> = match simple {
            Some(kind) => {
                let all: Vec<usize> = under
                    .iter()
                    .copied()
                    .filter(|&i| self.nodes[i].kind == kind && self.target(i) && has_name(i))
                    .collect();
                // Content before menus.
                let main: Vec<usize> = all.iter().copied().filter(|&i| self.inside(i, Kind::Main)).collect();
                if main.is_empty() {
                    all
                } else {
                    main
                }
            }
            None => {
                let list = self.main_list(scope, noun, &q.name);
                if list.is_empty() {
                    self.repeated(scope, &q.name)
                } else {
                    list
                }
            }
        };
        let at = if number < 0 { list.len().checked_sub((-number) as usize) } else { (number as usize).checked_sub(1) };
        match at.and_then(|at| list.get(at).copied()) {
            Some(i) if q.play => Found::One(self.own_play(i)),
            Some(i) if self.nodes[i].kind == Kind::Item => Found::One(self.primary(i)),
            Some(i) => Found::One(i),
            None => Found::Missing,
        }
    }

    /// Where a page draws cards or results with nothing to hold them: the longest run of
    /// links and buttons in one row or one column of the content.
    fn repeated(&self, scope: usize, named: &[String]) -> Vec<usize> {
        let fit: Vec<usize> = self
            .below(scope)
            .into_iter()
            .filter(|&i| matches!(self.nodes[i].kind, Kind::Link | Kind::Button) && self.target(i))
            .filter(|&i| self.standing(i).1 != 3 && !self.inside(i, Kind::Toolbar) && !self.inside(i, Kind::Tabs))
            .filter(|&i| named.iter().all(|w| plain(&self.label(i)).contains(w)))
            .collect();
        // Rows share a top, columns a left edge; each kind is run on its own.
        let mut best: Vec<usize> = Vec::new();
        for edge in [1, 0] {
            for &first in &fit {
                let run: Vec<usize> = fit
                    .iter()
                    .copied()
                    .filter(|&i| {
                        let (a, b) = (self.nodes[first].rect, self.nodes[i].rect);
                        self.nodes[i].kind == self.nodes[first].kind && (a[edge] - b[edge]).abs() <= 12
                    })
                    .collect();
                if run.len() >= 3 && run.len() > best.len() {
                    best = run;
                }
            }
        }
        // A column of cards in rows: every run of the same kind, in reading order.
        best.sort_by_key(|&i| (self.nodes[i].rect[1], self.nodes[i].rect[0]));
        best
    }

    /// The list meant by a noun: the one so called (or under such a heading), else the
    /// biggest list of the main content.
    fn main_list(&self, scope: usize, noun: Option<&str>, named: &[String]) -> Vec<usize> {
        let under: Vec<usize> = std::iter::once(scope).chain(self.below(scope)).collect();
        let says = |text: &str, noun: &str| plain(text).iter().any(|w| stem(w) == stem(noun));
        type Rank = (bool, bool, bool, i64);
        let mut best: Option<(Rank, Vec<usize>)> = None;
        let mut heading = String::new();
        for &holder in &under {
            if self.nodes[holder].kind == Kind::Heading {
                heading = self.nodes[holder].name.clone();
            }
            let items: Vec<usize> = self.nodes[holder]
                .children
                .iter()
                .copied()
                .filter(|&c| self.nodes[c].kind == Kind::Item)
                .filter(|&c| named.iter().all(|w| plain(&self.label(c)).contains(w)))
                .collect();
            if items.is_empty() {
                continue;
            }
            let called = noun.is_some_and(|noun| {
                says(&self.nodes[holder].name, noun)
                    || says(&heading, noun)
                    || items.iter().filter(|&&c| says(&self.label(c), noun)).count() * 2 > items.len()
            });
            let menu =
                self.standing(holder).1 == 3 || self.inside(holder, Kind::Menu) || self.inside(holder, Kind::Toolbar);
            let size: i64 = items.iter().filter(|&&c| self.nodes[c].visible).map(|&c| area(self.nodes[c].rect)).sum();
            let rank = (called, !menu, self.inside(holder, Kind::Main), size);
            if best.as_ref().is_none_or(|b| rank > b.0) {
                best = Some((rank, items));
            }
        }
        let Some((_, mut items)) = best else { return Vec::new() };
        if items.iter().all(|&i| self.nodes[i].position > 0) {
            items.sort_by_key(|&i| self.nodes[i].position);
        }
        items
    }

    /// "The button next to Sam": the nearest thing of that kind to the anchor.
    fn next_to(&self, scope: usize, q: &Query, anchor: &[String]) -> Found {
        let under = self.below(scope);
        let holds = |i: usize| {
            let label = plain(&self.nodes[i].name);
            anchor.iter().all(|w| label.contains(w))
        };
        let Some(&at) = under.iter().find(|&&i| self.nodes[i].visible && holds(i)) else { return Found::Missing };
        // The closest branch around the anchor that has one.
        let mut around = at;
        loop {
            around = self.nodes[around].parent;
            let near = self
                .below(around)
                .into_iter()
                .filter(|&i| i != at && self.target(i) && q.kind_fits(self.nodes[i].kind))
                .filter(|&i| q.name.is_empty() || self.fits(i, q).is_some())
                .min_by_key(|&i| {
                    let (a, b) = (self.nodes[at].rect, self.nodes[i].rect);
                    (a[0] + a[2] - b[0] - b[2]).unsigned_abs() + 4 * (a[1] + a[3] - b[1] - b[3]).unsigned_abs()
                });
            if let Some(i) = near {
                return Found::One(i);
            }
            if around == 0 || around == scope {
                return Found::Missing;
            }
        }
    }

    // ----------------------------------------------------------------- outline

    fn has_target(&self, at: usize) -> bool {
        self.below(at).into_iter().any(|i| self.nodes[i].visible && self.target(i))
    }

    /// A short view of one branch for the model: its usable things, and its parts as
    /// branches to open. Returns (text, things that may be pressed, branches).
    pub fn outline(&self, at: usize, limit: usize) -> (String, Vec<usize>, Vec<usize>) {
        let (mut text, mut press, mut open) = (String::new(), Vec::new(), Vec::new());
        let mut queue: Vec<usize> =
            self.nodes.get(at).map_or(Vec::new(), |n| n.children.iter().rev().copied().collect());
        while let Some(i) = queue.pop() {
            if press.len() + open.len() >= limit {
                break;
            }
            let node = &self.nodes[i];
            if node.kind.control().is_none() && self.has_target(i) {
                // A part with one thing in it is opened at once.
                if node.children.len() == 1 {
                    queue.extend(&node.children);
                    continue;
                }
                let what = format!("{:?}", node.kind).to_lowercase();
                text.push_str(&format!("{i}. [{what}] {}\n", node.name));
                open.push(i);
            } else if node.visible && self.target(i) && !node.name.is_empty() {
                let state = node.state.as_ref().filter(|s| matches!(s.as_str(), "on" | "off" | "selected"));
                let state = state.map_or(String::new(), |s| format!(" ({s})"));
                text.push_str(&format!("{i}. {} {}{state}\n", node.kind.control().unwrap_or(""), node.name));
                press.push(i);
            }
        }
        (text, press, open)
    }

    /// Is one part of the window a picture with nothing in it to use? Its box.
    pub fn opaque(&self) -> Option<[i32; 4]> {
        let window = area(self.nodes.first()?.rect);
        (1..self.nodes.len())
            .filter(|&i| {
                let n = &self.nodes[i];
                matches!(n.kind, Kind::Image | Kind::Group | Kind::Document)
                    && n.visible
                    && area(n.rect) * 5 > window
                    && !self.has_target(i)
            })
            .max_by_key(|&i| area(self.nodes[i].rect))
            .map(|i| self.nodes[i].rect)
    }

    /// Is the page itself there, not just the frame around it?
    pub fn has_page(&self) -> bool {
        self.nodes.iter().any(|n| n.kind == Kind::Document && !n.children.is_empty())
    }

    /// Outside the page, in a window that has one: the browser's own furniture.
    fn frame(&self, at: usize) -> bool {
        self.has_page()
            && !self.inside(at, Kind::Document)
            && !self.inside(at, Kind::Dialog)
            && !self.inside(at, Kind::Menu)
    }

    /// A long label of the browser's furniture that the words only touch on.
    pub fn loosely_named(&self, control: &Control, words: &str) -> bool {
        let said = plain(words);
        self.node_of(control)
            .is_some_and(|at| self.frame(at) && plain(&control.name).iter().filter(|w| !said.contains(w)).count() > 2)
    }

    /// The name of what can be pressed at this point, the smallest thing there.
    pub fn under(&self, x: i32, y: i32) -> Option<String> {
        (0..self.nodes.len())
            .filter(|&i| {
                let [l, t, r, b] = self.nodes[i].rect;
                self.nodes[i].visible && x >= l && x < r && y >= t && y < b && self.target(i)
            })
            .min_by_key(|&i| area(self.nodes[i].rect))
            .map(|i| self.label(i))
            .filter(|name| !name.is_empty())
    }

    pub fn has_dialog(&self) -> bool {
        self.dialog().is_some()
    }

    /// Too little to work with: an app that has not built its tree, or draws itself.
    pub fn sparse(&self) -> bool {
        (1..self.nodes.len()).filter(|&i| self.nodes[i].visible && !self.chrome_button(i) && self.target(i)).count() < 3
    }

    /// What a press changed that shows it worked. `None`: it cannot be told.
    pub fn evidence(&self, after: &Tree, target: &Control) -> Option<&'static str> {
        if self.dialog().is_some() && after.dialog().is_none() {
            return Some("the dialog closed");
        }
        let now = after.node_of(target).map(|i| after.nodes[i].state.clone());
        let was = self.node_of(target).map(|i| self.nodes[i].state.clone());
        if was.is_some() && now.is_some() && was != now {
            return Some("its state changed");
        }
        let names = |t: &Tree| t.nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>();
        (names(self) != names(after)).then_some("the screen changed")
    }
}

// ------------------------------------------------------------------ reading words

/// Lower-case words, with number words as digits.
fn plain(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let n = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"]
                .iter()
                .position(|x| *x == w);
            n.map_or_else(|| w.to_string(), |n| (n + 1).to_string())
        })
        .collect()
}

fn stem(word: &str) -> &str {
    if let Some(base) = word.strip_suffix("ies") {
        base
    } else {
        word.strip_suffix('s').unwrap_or(word)
    }
}

/// Does a label say "episode 3", "ep. 3" or the like?
fn numbered(label: &[String], noun: &str, n: u32) -> bool {
    let n = n.to_string();
    let is_noun = |w: &str| stem(w) == stem(noun) || noun == "episode" && w == "ep" || noun == "chapter" && w == "ch";
    label.windows(2).any(|w| is_noun(&w[0]) && w[1].trim_start_matches('0') == n)
        || noun == "episode" && label.iter().any(|w| *w == format!("ep{n}"))
}

const VERBS: &[&str] = &[
    "click", "tap", "press", "select", "open", "play", "choose", "hit", "pick", "check", "uncheck", "expand",
    "collapse", "show", "view", "watch",
];
/// What a thing can be counted or qualified as. "one" is "the second one".
const NOUNS: &[&str] = &[
    "card",
    "result",
    "episode",
    "video",
    "item",
    "link",
    "button",
    "tab",
    "option",
    "row",
    "message",
    "email",
    "mail",
    "chat",
    "song",
    "track",
    "thumbnail",
    "article",
    "post",
    "checkbox",
    "field",
    "textbox",
    "entry",
    "product",
    "lesson",
    "chapter",
    "lecture",
    "movie",
    "file",
    "folder",
    "icon",
    "box",
    "story",
];
const PLACES: &[(&str, &str)] = &[
    ("side bar", "sidebar"),
    ("sidebar", "sidebar"),
    ("side panel", "sidebar"),
    ("dialog", "dialog"),
    ("dialogue", "dialog"),
    ("popup", "dialog"),
    ("pop up", "dialog"),
    ("menu", "menu"),
    ("toolbar", "toolbar"),
    ("tool bar", "toolbar"),
    ("header", "header"),
    ("footer", "footer"),
    ("navigation", "navigation"),
    ("nav bar", "navigation"),
    ("main", "main"),
    ("list", "list"),
    ("table", "table"),
    ("tab bar", "tabs"),
];

#[derive(Clone, Debug, Default, PartialEq)]
struct Query {
    play: bool,
    /// The words with the count still among them, in case they are a title.
    title: Vec<String>,
    name: Vec<String>,
    noun: Option<String>,
    /// 1 is the first, -1 the last.
    number: Option<i32>,
    within: Option<String>,
    near: Option<Vec<String>>,
}

/// "first", "2nd", "last": which in order.
fn ordinal(word: &str) -> Option<i32> {
    const ORDINALS: [&str; 10] =
        ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"];
    let written = ["st", "nd", "rd", "th"].iter().find_map(|end| word.strip_suffix(end));
    ORDINALS.iter().position(|o| *o == word).map(|n| n as i32 + 1).or_else(|| written.and_then(|n| n.parse().ok())).or(
        match word {
            "last" | "bottom" => Some(-1),
            "top" => Some(1),
            _ => None,
        },
    )
}

impl Query {
    /// "please click the episode one on my screen" is a press of episode, number 1.
    fn read(words: &str) -> Option<Query> {
        let mut line = format!(" {} ", plain(words).join(" "));
        for noise in [
            " on my screen ",
            " on the screen ",
            " on screen ",
            " on this page ",
            " on the page ",
            " for me ",
            " right now ",
            " please ",
            " uh ",
            " um ",
        ] {
            while line.contains(noise) {
                line = line.replace(noise, " ");
            }
        }
        // Other ways of saying "play".
        for (said, plain) in [
            (" press play on ", " play "),
            (" hit play on ", " play "),
            (" put on ", " play "),
            (" 1 called ", " "),
            (" 1 named ", " "),
        ] {
            line = line.replace(said, plain);
        }
        let mut q = Query::default();
        for (said, place) in PLACES {
            for lead in ["in", "on", "from", "inside", "at"] {
                for the in ["the ", "this ", "that ", "my ", ""] {
                    let phrase = format!(" {lead} {the}{said} ");
                    if q.within.is_none() && line.contains(&phrase) {
                        q.within = Some(place.to_string());
                        line = line.replace(&phrase, " ");
                    }
                }
            }
        }
        for near in [" next to ", " beside ", " near ", " below ", " under "] {
            if let Some((head, tail)) = line.clone().split_once(near) {
                let anchor: Vec<String> =
                    tail.split_whitespace().filter(|w| !["the", "a", "an"].contains(w)).map(str::to_string).collect();
                q.near = (!anchor.is_empty()).then_some(anchor);
                line = format!("{head} ");
            }
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let mut said = crate::intent::strip_leads(&tokens).to_vec();
        let verb = *said.first()?;
        if VERBS.contains(&verb) {
            q.play = verb == "play" || verb == "watch";
            said.remove(0);
        } else if said.starts_with(&["go", "to"]) {
            said.drain(..2);
        } else {
            return None;
        }
        said.retain(|w| {
            !["the", "a", "an", "on", "my", "this", "that", "me", "it", "called", "named", "number", "of", "by"]
                .contains(w)
        });
        if let Some(at) = said.iter().position(|w| ordinal(w).is_some()) {
            if said.len() > 1 && !said.iter().any(|w| NOUNS.contains(&stem(w))) {
                q.title = said.iter().map(|w| w.to_string()).collect();
            }
            q.number = ordinal(said[at]);
            said.remove(at);
        }
        // "episode 1", "result 3": a number after the noun.
        if let [.., noun, number] = said.as_slice() {
            if q.number.is_none() && NOUNS.contains(&stem(noun)) {
                if let Ok(n) = number.parse::<i32>() {
                    q.number = Some(n);
                    said.pop();
                }
            }
        }
        // "the second one" and "the first 1": nothing but the count.
        if q.number.is_some() && said.last() == Some(&"1") {
            said.pop();
        }
        // The noun, where it is the last word. "Click Episodes" names the thing; only a
        // counted or qualified noun is one.
        if let Some(last) = said.last().copied() {
            if let Some(&noun) = NOUNS.iter().find(|n| **n == last || **n == stem(last)) {
                if q.number.is_some() || said.len() > 1 || q.near.is_some() || q.play {
                    q.noun = Some(noun.to_string());
                    said.pop();
                }
            }
        }
        q.name = said.iter().map(|w| w.to_string()).collect();
        (!q.name.is_empty() || q.noun.is_some() || q.number.is_some() || q.near.is_some()).then_some(q)
    }

    fn kind_fits(&self, kind: Kind) -> bool {
        match self.noun.as_deref() {
            Some("button" | "icon") => {
                matches!(kind, Kind::Button | Kind::MenuItem | Kind::Link | Kind::Tab | Kind::Checkbox)
            }
            Some("link") => kind == Kind::Link,
            Some("tab") => matches!(kind, Kind::Tab | Kind::Link | Kind::Button),
            Some("checkbox") => kind == Kind::Checkbox,
            Some("field" | "textbox" | "box") => matches!(kind, Kind::Textbox | Kind::Combobox | Kind::Checkbox),
            _ => true,
        }
    }
}

#[cfg(test)]
pub mod tests;
