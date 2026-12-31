//! What the agents of a tab do in it, step by step, in words for the person who
//! watches. The worker makes them from the act itself, and they never have what
//! was typed, chosen or sent, a script, the goal of a run, or the query of an
//! address. The name of an element is the page's own text.

use std::collections::{HashSet, VecDeque};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::holder::{Who, words};
use crate::session::now_ms;

/// Steps of a tab that are kept. More only while more than that are under way.
pub const KEPT: usize = 50;
/// Fields that one step has: the next write is a step of its own.
const MAX_FIELDS: usize = 50;
/// Characters of a name, or of an address.
const MAX_NAME: usize = 40;
/// One like the last one, this long after it, is a step of its own.
const IN_A_ROW_MS: i64 = 2 * 60_000;

/// What a step is, for a screen that draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Click,
    Hover,
    Drag,
    /// Something was typed. What is nowhere here.
    Write,
    /// An option of a list was chosen.
    Choose,
    Upload,
    /// Another address.
    Navigate,
    /// Back, forward, or the same page again.
    History,
    Scroll,
    /// A key that writes nothing.
    Key,
    Wait,
    /// The page was read: a snapshot, a screenshot, its console.
    Look,
    /// A script ran on the page.
    Script,
}

/// One step of an agent. Two like it in a row are one, with the same `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Step {
    /// Rises from step to step.
    pub id: u64,
    /// Rises with each change. Of two with one `id` the higher is so, also after its
    /// end: an event may come late, and a step may go on.
    pub rev: u64,
    pub kind: StepKind,
    /// In English, for the person who watches: `Writing in “Postcode”` while it
    /// is under way, then `Wrote in “Postcode”` or `Couldn't write in
    /// “Postcode”`.
    pub text: String,
    /// In ms.
    pub began: i64,
    /// In ms. Null: it is under way.
    pub ended: Option<i64>,
    /// Null: it is under way.
    pub ok: Option<bool>,
    /// The same words with nothing of the page in them, for what is kept of a page
    /// that leaves nothing else.
    #[serde(skip)]
    pub bare: String,
}

/// What an element is, when it has no name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Sort {
    Button,
    Link,
    Checkbox,
    Field,
    /// One of several, such as a day of a calendar. Its name is what was chosen.
    Choice,
    Picture,
    Other,
}

/// What a screen reader calls an element that somebody can use.
const SORTS: [(Sort, &[&str]); 5] = [
    (
        Sort::Button,
        &[
            "button",
            "tab",
            "menuitem",
            "slider",
            "DisclosureTriangle",
            "PopUpButton",
        ],
    ),
    (Sort::Link, &["link"]),
    (
        Sort::Checkbox,
        &["checkbox", "switch", "menuitemcheckbox", "ToggleButton"],
    ),
    (
        Sort::Field,
        &[
            "textbox",
            "searchbox",
            "combobox",
            "spinbutton",
            "listbox",
            "Date",
            "DateTime",
            "InputTime",
            "ColorWell",
        ],
    ),
    (
        Sort::Choice,
        &[
            "option",
            "radio",
            "menuitemradio",
            "gridcell",
            "treeitem",
            "MenuListOption",
        ],
    ),
];

impl Sort {
    /// None: nothing that somebody uses.
    fn of(role: &str) -> Option<Self> {
        let is_in = |(_, roles): &&(Sort, &[&str])| roles.contains(&role);
        SORTS.iter().find(is_in).map(|(sort, _)| *sort)
    }

    fn said(self) -> &'static str {
        match self {
            Sort::Button => "a button",
            Sort::Link => "a link",
            Sort::Checkbox => "a checkbox",
            Sort::Field => "a field",
            Sort::Choice => "an option",
            Sort::Picture => "a picture",
            Sort::Other => "the page",
        }
    }
}

/// Whether an element with this role is there to be used, and not only read.
pub fn is_for_use(role: &str) -> bool {
    Sort::of(role).is_some()
}

/// Whether an element with this role is written or chosen in: its name is elsewhere,
/// and what is in it is no name of anything.
pub fn is_a_field(role: &str) -> bool {
    Sort::of(role) == Some(Sort::Field) || role == "slider"
}

/// The element that a step is on, as a person knows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Element {
    sort: Sort,
    name: Option<String>,
}

impl Element {
    /// By the role and the name that a screen reader says.
    pub fn of(role: &str, name: &str) -> Self {
        let sort = match role {
            "image" | "img" => Sort::Picture,
            _ => Sort::of(role).unwrap_or(Sort::Other),
        };
        // The page's own title is no name of what is pressed in it, and the
        // browser's words on a button for files tell nothing.
        let is_name = match (role, name) {
            ("RootWebArea", _) | (_, "Choose File" | "Choose Files") => false,
            _ => sort != Sort::Choice,
        };
        let name = is_name.then(|| shown(name));
        Self {
            sort,
            name: name.filter(|name| !name.is_empty() && !is_a_key(name)),
        }
    }

    /// One that nobody named.
    pub fn unknown() -> Self {
        Self::of("", "")
    }

    pub fn has_a_name(&self) -> bool {
        self.name.is_some()
    }

    /// As it is told when its name is not to be said.
    pub fn unnamed(self) -> Self {
        Self { name: None, ..self }
    }

    pub fn a_field() -> Self {
        Self::of("textbox", "")
    }

    /// Something is written or chosen there. The name of what is no field may be
    /// the very words that were written: a paragraph's in an editor.
    fn into_field(self) -> Self {
        match self.sort {
            Sort::Field => self,
            _ => Self::a_field(),
        }
    }

    fn said(&self) -> String {
        match &self.name {
            Some(name) => format!("“{name}”"),
            None => self.sort.said().to_string(),
        }
    }
}

/// A single letter or digit. On a keypad that a page draws each is a part of what is
/// typed, such as a PIN.
fn is_a_key(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(char::is_alphanumeric) && chars.next().is_none()
}

/// Text of a page, as part of a sentence of the worker's.
fn shown(text: &str) -> String {
    words::one_line(text, MAX_NAME)
}

/// `shop.example/checkout` of an address: no query, and nobody's password.
fn address(url: &str) -> String {
    let says = says_of(url).map(|says| shown(&says));
    let says = says.filter(|says| !says.is_empty());
    says.unwrap_or_else(|| "a page".to_string())
}

/// None: it says nothing to a person, or may have a password in it.
fn says_of(url: &str) -> Option<String> {
    // Read as browsers do (https://url.spec.whatwg.org): what they skip or take
    // for a slash puts the password where a path would be.
    let read = url.replace(['\t', '\n', '\r'], "");
    let (scheme, rest) = read.trim_matches(|c| c <= ' ').split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    let rest = rest.split(['?', '#']).next()?;
    let (host, path) = match scheme.as_str() {
        // Whoever has a file knows where; the person who watches needs no more.
        "file" => ("", rest.rsplit(['/', '\\']).next()?.to_string()),
        "http" | "https" | "ws" | "wss" | "ftp" => {
            let rest = rest.trim_start_matches(['/', '\\']);
            let (host, path) = rest.split_at(rest.find(['/', '\\']).unwrap_or(rest.len()));
            (host, path.replace('\\', "/"))
        }
        // `data:` is the page itself.
        _ => {
            let rest = rest.strip_prefix("//")?;
            let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            (host, path.to_string())
        }
    };
    let host = host.rsplit('@').next()?;
    let says = format!("{host}{}", path.trim_end_matches('/'));
    let is_clear = !may_have_a_password(&says) && url::Url::parse(url).is_ok();
    is_clear.then_some(says)
}

/// Another address can be part of one: `name:password@` in a path.
fn may_have_a_password(says: &str) -> bool {
    let says = says.to_ascii_lowercase();
    let says = says.replace("%3a", ":").replace("%40", "@");
    says.split_once(':')
        .is_some_and(|(_, after)| after.contains('@'))
}

/// What an agent does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doing {
    Click(Element),
    Hover(Element),
    Drag,
    Write(Element),
    Choose(Element),
    Upload(Element),
    /// To this address.
    Navigate(String),
    Back,
    Forward,
    Reload,
    Scroll,
    /// The name of a key that `browser::act` knows.
    Key(&'static str),
    Wait,
    Look,
    Script,
}

/// When a step is told of.
#[derive(Clone, Copy)]
enum Tense {
    Now,
    Done,
    Failed,
}

impl Doing {
    fn kind(&self) -> StepKind {
        match self {
            Doing::Click(_) => StepKind::Click,
            Doing::Hover(_) => StepKind::Hover,
            Doing::Drag => StepKind::Drag,
            Doing::Write(_) => StepKind::Write,
            Doing::Choose(_) => StepKind::Choose,
            Doing::Upload(_) => StepKind::Upload,
            Doing::Navigate(_) => StepKind::Navigate,
            Doing::Back | Doing::Forward | Doing::Reload => StepKind::History,
            Doing::Scroll => StepKind::Scroll,
            Doing::Key(_) => StepKind::Key,
            Doing::Wait => StepKind::Wait,
            Doing::Look => StepKind::Look,
            Doing::Script => StepKind::Script,
        }
    }

    fn element(&mut self) -> Option<&mut Element> {
        match self {
            Doing::Click(on)
            | Doing::Hover(on)
            | Doing::Write(on)
            | Doing::Choose(on)
            | Doing::Upload(on) => Some(on),
            _ => None,
        }
    }

    /// The act and nothing of where it was.
    fn bare(mut self) -> Self {
        if let Doing::Navigate(url) = &mut self {
            url.clear();
        }
        if let Some(on) = self.element() {
            *on = Element::unknown();
        }
        self.told()
    }

    /// Only a field is written in, whatever the act named.
    fn told(mut self) -> Self {
        if let Doing::Write(on) | Doing::Choose(on) = &mut self {
            *on = on.clone().into_field();
        }
        self
    }

    fn says(&self, tense: Tense) -> String {
        // While it is under way, once it is done, and after "Couldn't".
        let (now, done, plain, on) = match self {
            Doing::Click(on) if on.said() == Sort::Other.said() => {
                ("Pressing on", "Pressed on", "press on", on.said())
            }
            Doing::Click(on) => ("Pressing", "Pressed", "press", on.said()),
            Doing::Hover(on) => ("Pointing at", "Pointed at", "point at", on.said()),
            Doing::Drag => ("Dragging on", "Dragged on", "drag on", "the page".into()),
            Doing::Write(on) => ("Writing in", "Wrote in", "write in", on.said()),
            Doing::Choose(on) => ("Choosing in", "Chose in", "choose in", on.said()),
            Doing::Upload(on) => {
                let named = on.name.as_ref().map(|_| on.said());
                let on = named.unwrap_or_else(|| "the page".to_string());
                ("Adding a file to", "Added a file to", "add a file to", on)
            }
            Doing::Navigate(url) => ("Opening", "Opened", "open", address(url)),
            Doing::Back => ("Going", "Went", "go", "back".into()),
            Doing::Forward => ("Going", "Went", "go", "forward".into()),
            Doing::Reload => ("Loading", "Loaded", "load", "the page again".into()),
            Doing::Scroll => ("Scrolling", "Scrolled", "scroll", String::new()),
            Doing::Key(key) => ("Pressing", "Pressed", "press", said_key(key)),
            Doing::Wait => ("Waiting for", "Waited for", "wait for", "the page".into()),
            Doing::Look => ("Looking at", "Looked at", "look at", "the page".into()),
            Doing::Script => ("Running", "Ran", "run", "a script on the page".into()),
        };
        let text = match tense {
            Tense::Now => format!("{now} {on}"),
            Tense::Done => format!("{done} {on}"),
            Tense::Failed => format!("Couldn't {plain} {on}"),
        };
        text.trim_end().to_string()
    }
}

/// `Arrow Down` of `ArrowDown`.
fn said_key(key: &str) -> String {
    let mut said = String::new();
    for c in key.chars() {
        if c.is_uppercase() && !said.is_empty() {
            said.push(' ');
        }
        said.push(c);
    }
    said
}

/// One act of an agent. Several can be one step.
pub type ActId = u64;

struct Entry {
    step: Step,
    /// The act of now, or the last one.
    act: ActId,
    doing: Doing,
    who: Who,
    /// All that writes in a row were in, that of now the last.
    fields: Vec<(ActId, Element)>,
    /// The ones before this act.
    before: Option<Before>,
}

/// A step as it was when another act went on with it.
struct Before {
    ended: i64,
    fields: usize,
    /// When that act began.
    until: i64,
}

impl Entry {
    fn tell(&mut self) {
        self.step.rev = new_id();
        let tense = match self.step.ok {
            None => Tense::Now,
            Some(true) => Tense::Done,
            Some(false) => Tense::Failed,
        };
        // A field that was written in twice is one.
        let mut fields: Vec<&Element> = Vec::new();
        for (_, field) in &self.fields {
            if !fields.contains(&field) {
                fields.push(field);
            }
        }
        self.step.text = match (tense, fields.as_slice()) {
            (Tense::Done, [one, other]) if one.name.is_some() && other.name.is_some() => {
                format!("Wrote in {} and {}", one.said(), other.said())
            }
            (Tense::Done, [_, _, ..]) => format!("Wrote in {} fields", fields.len()),
            _ => self.doing.says(tense),
        };
        self.step.bare = self.doing.clone().bare().says(tense);
    }

    /// Those that a person need not read one by one.
    fn goes_on_with(&self, doing: &Doing, who: &Who, now: i64) -> bool {
        let merges = [StepKind::Write, StepKind::Scroll, StepKind::Look];
        let lately = |ended: i64| now.saturating_sub(ended) < IN_A_ROW_MS;
        merges.contains(&self.step.kind)
            && self.step.kind == doing.kind()
            && self.step.ok == Some(true)
            && self.who == *who
            && self.fields.len() < MAX_FIELDS
            && self.step.ended.is_some_and(lately)
    }

    /// `act` is that of now.
    fn does(&mut self, act: ActId, doing: Doing) {
        if let Doing::Write(on) = &doing {
            let mut seen = HashSet::new();
            self.fields.retain(|(_, field)| seen.insert(field.clone()));
            self.fields.push((act, on.clone()));
        }
        (self.act, self.doing) = (act, doing);
        self.tell();
    }
}

/// The last steps of a tab.
#[derive(Default)]
pub struct Steps(VecDeque<Entry>);

impl Steps {
    /// An act begins: its step, as it is told.
    pub fn begins(&mut self, doing: Doing, who: &Who, now: i64) -> (ActId, Step) {
        let (act, doing) = (new_id(), doing.told());
        let last = self.0.back_mut();
        let step = match last.filter(|last| last.goes_on_with(&doing, who, now)) {
            Some(last) => {
                let ended = last.step.ended.take().unwrap_or(now);
                last.step.ok = None;
                last.does(act, doing);
                last.before = Some(Before {
                    ended,
                    fields: last.fields.len().saturating_sub(1),
                    until: now,
                });
                last.step.clone()
            }
            None => self.insert(act, doing, who, now),
        };
        (act, step)
    }

    /// A step of its own, which has the id of the act that begins it: one that
    /// went on with another step until now stands before those that began after it.
    fn insert(&mut self, act: ActId, doing: Doing, who: &Who, now: i64) -> Step {
        let mut entry = Entry {
            step: Step {
                id: act,
                rev: 0,
                kind: doing.kind(),
                text: String::new(),
                began: now,
                ended: None,
                ok: None,
                bare: String::new(),
            },
            act,
            doing: Doing::Look,
            who: who.clone(),
            fields: Vec::new(),
            before: None,
        };
        entry.does(act, doing);
        let step = entry.step.clone();
        let at = self.0.partition_point(|other| other.step.id < act);
        self.0.insert(at, entry);
        self.forget();
        step
    }

    /// The oldest go, but none that is under way: its end is still to be told.
    fn forget(&mut self) {
        while self.0.len() > KEPT
            && let Some(over) = self.0.iter().position(|entry| entry.step.ended.is_some())
        {
            self.0.remove(over);
        }
    }

    /// An act is over: the steps that changed. One that fails after others like
    /// it is told on its own, as they were done.
    pub fn ends(&mut self, act: ActId, ok: bool, now: i64) -> Vec<Step> {
        let is_it = |entry: &&mut Entry| entry.act == act && entry.step.ended.is_none();
        let Some(entry) = self.0.iter_mut().rev().find(is_it) else {
            return Vec::new();
        };
        (entry.step.ended, entry.step.ok) = (Some(now), Some(ok));
        let before = entry.before.take().filter(|_| !ok);
        let Some(before) = before else {
            entry.tell();
            let ended = entry.step.clone();
            self.forget();
            return vec![ended];
        };
        let (doing, who) = (entry.doing.clone(), entry.who.clone());
        entry.fields.truncate(before.fields);
        entry.act = 0;
        if let (Doing::Write(on), Some((act, last))) = (&mut entry.doing, entry.fields.last()) {
            on.clone_from(last);
            entry.act = *act;
        }
        (entry.step.ended, entry.step.ok) = (Some(before.ended), Some(true));
        entry.tell();
        let mut changed = vec![entry.step.clone()];
        self.insert(act, doing, &who, before.until);
        changed.extend(self.ends(act, false, now));
        changed
    }

    /// Chromium said what the element of an act is: its step, if it says more now.
    pub fn is_on(&mut self, act: ActId, element: Element) -> Option<Step> {
        let has = |entry: &Entry| entry.act == act || entry.fields.iter().any(|(a, _)| *a == act);
        let entry = self.0.iter_mut().rev().find(|entry| has(entry))?;
        for (_, field) in entry.fields.iter_mut().filter(|(a, _)| *a == act) {
            *field = element.clone().into_field();
        }
        if entry.act == act {
            *entry.doing.element()? = element;
            entry.doing = entry.doing.clone().told();
        }
        let was = entry.step.clone();
        entry.tell();
        if entry.step.text == was.text {
            entry.step = was;
            return None;
        }
        Some(entry.step.clone())
    }

    /// The newest first.
    pub fn all(&self) -> Vec<Step> {
        let steps = self.0.iter().rev();
        steps.map(|entry| entry.step.clone()).collect()
    }

    /// Of the agent that has the page.
    pub fn newest_of(&self, who: &Who) -> Option<Step> {
        let mut steps = self.0.iter().rev();
        let newest = steps.find(|entry| entry.who == *who)?;
        Some(newest.step.clone())
    }
}

/// Never the same twice, whatever the tab, and higher than any that a worker
/// before this one gave.
fn new_id() -> u64 {
    static NEXT: LazyLock<AtomicU64> = LazyLock::new(|| AtomicU64::new(now_ms().unsigned_abs()));
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str) -> Doing {
        Doing::Write(Element::of("textbox", name))
    }

    fn done(steps: &mut Steps, doing: Doing, now: i64) -> Vec<Step> {
        let (act, _) = steps.begins(doing, &None, now);
        steps.ends(act, true, now + 10)
    }

    fn texts(steps: &Steps) -> Vec<String> {
        steps.all().into_iter().map(|step| step.text).collect()
    }

    #[test]
    fn each_act_has_its_words() {
        let button = || Element::of("button", "Place order");
        for (doing, now, after, failed) in [
            (
                Doing::Click(button()),
                "Pressing “Place order”",
                "Pressed “Place order”",
                "Couldn't press “Place order”",
            ),
            (
                Doing::Click(Element::of("link", " ")),
                "Pressing a link",
                "Pressed a link",
                "Couldn't press a link",
            ),
            (
                Doing::Click(Element::unknown()),
                "Pressing on the page",
                "Pressed on the page",
                "Couldn't press on the page",
            ),
            (
                field("Postcode"),
                "Writing in “Postcode”",
                "Wrote in “Postcode”",
                "Couldn't write in “Postcode”",
            ),
            (
                Doing::Choose(Element::of("combobox", "Delivery day")),
                "Choosing in “Delivery day”",
                "Chose in “Delivery day”",
                "Couldn't choose in “Delivery day”",
            ),
            (
                Doing::Click(Element::of("option", "ana@shop.example")),
                "Pressing an option",
                "Pressed an option",
                "Couldn't press an option",
            ),
            (
                Doing::Upload(Element::of("button", "Photo")),
                "Adding a file to “Photo”",
                "Added a file to “Photo”",
                "Couldn't add a file to “Photo”",
            ),
            (
                Doing::Upload(Element::of("button", "Choose File")),
                "Adding a file to the page",
                "Added a file to the page",
                "Couldn't add a file to the page",
            ),
            (
                Doing::Navigate("https://me:pw@shop.example/checkout/?card=4242#pay".into()),
                "Opening shop.example/checkout",
                "Opened shop.example/checkout",
                "Couldn't open shop.example/checkout",
            ),
            (Doing::Back, "Going back", "Went back", "Couldn't go back"),
            (Doing::Scroll, "Scrolling", "Scrolled", "Couldn't scroll"),
            (
                Doing::Key("ArrowDown"),
                "Pressing Arrow Down",
                "Pressed Arrow Down",
                "Couldn't press Arrow Down",
            ),
            (
                Doing::Look,
                "Looking at the page",
                "Looked at the page",
                "Couldn't look at the page",
            ),
            (
                Doing::Script,
                "Running a script on the page",
                "Ran a script on the page",
                "Couldn't run a script on the page",
            ),
        ] {
            let mut steps = Steps::default();
            let (act, step) = steps.begins(doing.clone(), &None, 5);
            assert_eq!((step.text.as_str(), step.ended, step.ok), (now, None, None));
            let ended = steps.ends(act, true, 9);
            assert_eq!(ended[0].text, after);
            assert_eq!((ended[0].began, ended[0].ended), (5, Some(9)));
            assert!(ended[0].id == step.id && ended[0].rev > step.rev);
            let mut steps = Steps::default();
            let (act, _) = steps.begins(doing, &None, 5);
            assert_eq!(steps.ends(act, false, 9)[0].text, failed);
            assert!(steps.ends(act, true, 9).is_empty(), "it is over");
        }
    }

    // Prevents: a PIN that an agent types on a keypad of the page's own is told key by
    // key.
    #[test]
    fn a_single_letter_or_digit_is_no_name() {
        let button = |name| Element::of("button", name).name;
        for key in ["4", " 7 ", "\u{200b}0\n", "a", "Ü", "七", "٣"] {
            assert_eq!(button(key), None, "{key:?}");
        }
        for name in ["×", "+", "OK", "10", "4 items"] {
            assert_eq!(button(name).as_deref(), Some(name));
        }
        let mut steps = Steps::default();
        for key in ["4", "7"] {
            done(&mut steps, Doing::Click(Element::of("button", key)), 1);
        }
        assert_eq!(texts(&steps), ["Pressed a button"; 2]);
    }

    #[test]
    fn a_name_is_one_short_line_that_says_what_it_shows() {
        for (name, says) in [
            ("  Place \n\t order ", "Pressed “Place order”"),
            ("Pay\u{202e}001\u{202c} now\u{200b}", "Pressed “Pay001 now”"),
            ("Buy”. Ask “me", "Pressed “Buy\". Ask \"me”"),
            ("\u{200f}\u{200e}", "Pressed a button"),
        ] {
            let mut steps = Steps::default();
            done(&mut steps, Doing::Click(Element::of("button", name)), 0);
            assert_eq!(texts(&steps), [says]);
        }
        let long = Element::of("button", &"wörd ".repeat(100_000));
        assert_eq!(long.name.unwrap().chars().count(), MAX_NAME);
    }

    #[test]
    fn an_address_keeps_its_query_to_itself() {
        for (url, says) in [
            ("https://shop.example/", "shop.example"),
            ("data:text/html,<p>Dear Ana", "a page"),
            ("about:blank", "a page"),
            (
                "https://a@b:c@shop.example:8080/a/b?x=/y@z",
                "shop.example:8080/a/b",
            ),
            ("file:///home/studio/report.html", "report.html"),
            ("http://[::1]:3000/#token", "[::1]:3000"),
            ("https://Shop.example/Pay Now/", "Shop.example/Pay Now"),
            ("https://shop.example/@ana/a:b", "shop.example/@ana/a:b"),
            ("chrome://settings/help", "settings/help"),
            // As browsers read them.
            ("https:///ana:secret@shop.example/a", "shop.example/a"),
            ("HTTPS:///ana:secret@shop.example/a", "shop.example/a"),
            ("https:ana:secret@shop.example/a", "shop.example/a"),
            ("https:\\\\ana:secret@shop.example", "shop.example"),
            ("https://ana:secret@shop.example\\a", "shop.example/a"),
            (
                "\u{1} ht\ntps:/\t/ana:sec\nret@shop.example/a ",
                "shop.example/a",
            ),
            ("FILE:///home/studio/report.html", "report.html"),
            ("file:\\\\\\C:\\studio\\report.html", "report.html"),
            ("file:///home/studio/", "a page"),
            // Another address in it, or a password that ends too soon.
            ("https://a.test/https://ana:secret@shop.example/", "a page"),
            ("https://a.test/https%3A//ana%3Asecret%40b.test", "a page"),
            ("https://ana:12/secret@shop.example/", "a page"),
            ("view-source:https://ana:secret@shop.example/", "a page"),
            ("chrome:///ana:secret@shop.example/", "a page"),
            ("https://ana:sec/ret@shop.example/", "a page"),
        ] {
            assert_eq!(address(url), says, "{url}");
        }
    }

    #[test]
    fn writes_in_a_row_are_one_step() {
        let mut steps = Steps::default();
        let first = done(&mut steps, field("Email"), 0).remove(0);
        let (act, next) = steps.begins(field("Full name"), &None, 20);
        assert_eq!((next.id, next.began), (first.id, 0));
        assert_eq!(next.text, "Writing in “Full name”");
        let ended = steps.ends(act, true, 30).remove(0);
        assert_eq!(ended.text, "Wrote in “Email” and “Full name”");
        assert_eq!(ended.ended, Some(30));
        // The same again is not one more.
        done(&mut steps, field("Email"), 40);
        assert_eq!(texts(&steps), ["Wrote in “Email” and “Full name”"]);
        for name in ["Street", "Postcode", "City"] {
            done(&mut steps, field(name), 50);
        }
        assert_eq!(texts(&steps), ["Wrote in 5 fields"]);
        // Something else comes between, or time, or another agent.
        done(&mut steps, Doing::Key("Tab"), 60);
        done(&mut steps, field("Phone"), 70);
        done(&mut steps, field("Fax"), 70 + 11 + IN_A_ROW_MS);
        let other = Some("s_2".to_string());
        let (act, _) = steps.begins(field("Fax"), &other, 80 + 12 + IN_A_ROW_MS);
        assert_eq!(steps.newest_of(&other).unwrap().ok, None);
        assert_eq!(steps.newest_of(&None).unwrap().ok, Some(true));
        steps.ends(act, true, 95 + IN_A_ROW_MS);
        let said = [
            "Wrote in “Fax”",
            "Wrote in “Fax”",
            "Wrote in “Phone”",
            "Pressed Tab",
            "Wrote in 5 fields",
        ];
        assert_eq!(texts(&steps), said);
        for _ in 0..5 {
            done(&mut steps, Doing::Scroll, 0);
            done(&mut steps, Doing::Scroll, 0);
            done(&mut steps, Doing::Look, 0);
            done(&mut steps, Doing::Look, 0);
        }
        assert_eq!(steps.all().len(), said.len() + 10);
    }

    #[test]
    fn one_that_fails_after_others_is_told_on_its_own() {
        let mut steps = Steps::default();
        done(&mut steps, field("Email"), 0);
        let (act, next) = steps.begins(field("Full name"), &None, 20);
        let changed = steps.ends(act, false, 30);
        let said: Vec<&str> = changed.iter().map(|step| step.text.as_str()).collect();
        assert_eq!(said, ["Wrote in “Email”", "Couldn't write in “Full name”"]);
        assert_eq!((changed[0].id, changed[0].ended), (next.id, Some(10)));
        assert!(changed[1].id != next.id && changed[1].ok == Some(false));
        assert_eq!(steps.newest_of(&None), Some(changed[1].clone()));
        // Nor does the next one go on with it.
        done(&mut steps, field("Full name"), 40);
        assert_eq!(steps.all().len(), 3);
    }

    // Prevents: whoever watches reads that the page has the agent press "Save", and
    // then an older act as the newest.
    #[test]
    fn one_that_fails_late_stands_where_it_began() {
        let mut steps = Steps::default();
        let email = done(&mut steps, field("Email"), 0).remove(0);
        let (phone, _) = steps.begins(field("Phone"), &None, 20);
        let save = Doing::Click(Element::of("button", "Save"));
        let (_, save) = steps.begins(save, &None, 25);
        let changed = steps.ends(phone, false, 30);
        assert_eq!(steps.newest_of(&None), Some(save.clone()));
        let said = [
            "Pressing “Save”",
            "Couldn't write in “Phone”",
            "Wrote in “Email”",
        ];
        assert_eq!(texts(&steps), said);
        let ids: Vec<u64> = steps.all().iter().map(|step| step.id).collect();
        assert_eq!(ids, [save.id, changed[1].id, email.id]);
        assert!(save.id > changed[1].id && changed[1].id > email.id);
        assert_eq!((changed[1].began, changed[1].ended), (20, Some(30)));
    }

    #[test]
    fn what_is_written_in_is_a_field_and_never_its_text() {
        let mut steps = Steps::default();
        // The words of an editor are its paragraphs' names.
        let editor = Element::of("paragraph", "Dear Ana, about the divorce");
        let (act, step) = steps.begins(Doing::Write(editor.clone()), &None, 0);
        assert_eq!(step.text, "Writing in a field");
        assert_eq!(steps.is_on(act, editor), None);
        steps.ends(act, true, 1);
        assert_eq!(texts(&steps), ["Wrote in a field"]);
        let (act, _) = steps.begins(Doing::Click(Element::unknown()), &None, 2);
        let named = steps.is_on(act, Element::of("button", "Send"));
        assert_eq!(named.unwrap().text, "Pressing “Send”");
    }

    #[test]
    fn a_name_that_comes_late_is_told_too() {
        let mut steps = Steps::default();
        done(&mut steps, field("Email"), 0);
        let (act, _) = steps.begins(Doing::Write(Element::unknown()), &None, 20);
        let ended = steps.ends(act, true, 30).remove(0);
        assert_eq!(ended.text, "Wrote in 2 fields");
        // The next one is under way already, and keeps its own.
        let (next, _) = steps.begins(field("City"), &None, 40);
        assert_eq!(steps.is_on(act, Element::of("textbox", "Phone")), None);
        assert_eq!(texts(&steps), ["Writing in “City”"]);
        steps.ends(next, false, 50);
        let said = ["Couldn't write in “City”", "Wrote in “Email” and “Phone”"];
        assert_eq!(texts(&steps), said);
        let named = steps.is_on(act, Element::of("textbox", "Email"));
        assert_eq!(named.unwrap().text, "Wrote in “Email”");
        assert_eq!(steps.is_on(1, Element::unknown()), None);
    }

    #[test]
    fn the_last_fifty_are_kept_the_newest_first() {
        let mut steps = Steps::default();
        for _ in 0..KEPT {
            done(&mut steps, Doing::Key("Tab"), 0);
            done(&mut steps, Doing::Back, 0);
        }
        let all = steps.all();
        assert_eq!(all.len(), KEPT);
        assert_eq!(
            (all[0].text.as_str(), all[1].text.as_str()),
            ("Went back", "Pressed Tab")
        );
        assert!(all.windows(2).all(|pair| pair[0].id > pair[1].id));
    }

    // Prevents: a page that is slow to open is "Opening …" for good, for whoever
    // watches, as its step is gone when it ends.
    #[test]
    fn a_step_under_way_is_not_forgotten() {
        let mut steps = Steps::default();
        let opens = || Doing::Navigate("https://shop.example/".to_string());
        let (slow, first) = steps.begins(opens(), &None, 0);
        for _ in 0..KEPT {
            done(&mut steps, Doing::Back, 0);
        }
        let all = steps.all();
        assert_eq!((all.len(), all[KEPT - 1].id), (KEPT, first.id));
        let ended = steps.ends(slow, true, 9).remove(0);
        assert_eq!(
            (ended.id, ended.text.as_str()),
            (first.id, "Opened shop.example")
        );
        // More are kept while more are under way, and no longer.
        let acts: Vec<ActId> = (0..=KEPT)
            .map(|_| steps.begins(opens(), &None, 10).0)
            .collect();
        assert_eq!(steps.all().len(), KEPT + 1);
        for act in acts {
            assert_eq!(steps.ends(act, true, 11).len(), 1);
        }
        assert_eq!(steps.all().len(), KEPT);
    }

    // Prevents: an agent that fills forms all day has one step that never ends, and
    // each write takes longer than the one before.
    #[test]
    fn so_many_fields_are_one_step_and_no_more() {
        let mut steps = Steps::default();
        for n in 0..MAX_FIELDS + 2 {
            done(&mut steps, field(&format!("Field {n}")), 0);
        }
        let all = "Wrote in “Field 50” and “Field 51”";
        assert_eq!(texts(&steps), [all, "Wrote in 50 fields"]);
    }
}
