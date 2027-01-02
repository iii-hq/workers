//! What changes were, and what a later one did, in sentences that an agent can
//! read to a person as they are: a widget by the title on its card, a view by
//! its name, a device by its own. An id is nothing to read aloud: it goes beside
//! the sentence, in the refusal's `data`.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::dashboard::change::Record;
use crate::dashboard::keeper::Whose;
use crate::dashboard::model::{Board, By, Item, View, Who};
use crate::dashboard::refusal::joined;
use crate::dashboard::table::TABLE;

/// Things that a sentence names; it counts the others.
const MOST_SAID: usize = 3;
/// The names that devices have which nobody named, in a sentence.
pub(crate) const PLAIN: [(&str, &str); 4] = [
    ("Phone", "a phone"),
    ("Tablet", "a tablet"),
    ("Computer", "a computer"),
    ("Device", "a device"),
];

/// The titles that widgets have on their cards, by kind, and the names that
/// people see of the workers that declare some.
#[derive(Debug, Clone)]
pub struct Titles {
    titles: BTreeMap<String, String>,
    workers: BTreeMap<String, String>,
}

/// What a widget is called.
struct Title {
    /// As its card has it.
    card: String,
    /// The same with its worker's name: "Live (Queue)".
    whole: String,
    /// It says by itself what it is.
    alone: bool,
}

impl Default for Titles {
    fn default() -> Self {
        Self::with([], [])
    }
}

impl Titles {
    /// Those of the iii app's own widgets, and the `declared` of `workers`.
    pub fn with(
        declared: impl IntoIterator<Item = (String, String)>,
        workers: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        let own = TABLE.built_in.iter();
        let own = own.map(|widget| (widget.kind.clone(), widget.title.clone()));
        Self {
            titles: own.chain(declared).collect(),
            workers: workers.into_iter().collect(),
        }
    }

    fn of(&self, kind: &str) -> Title {
        let own = TABLE.built_in.iter().find(|widget| widget.kind == kind);
        let alone = match own {
            Some(own) => own.alone,
            None => TABLE.declared.get(kind).is_some_and(|known| known.alone),
        };
        let (worker, id) = match kind.split_once('/') {
            Some((worker, id)) => (Some(worker), id),
            // Nobody sees the name of the worker of Chat.
            None => (
                own.filter(|_| !alone).and_then(|own| own.worker.as_deref()),
                kind,
            ),
        };
        let name = |worker: &str| {
            let name = self.workers.get(worker).cloned();
            name.unwrap_or_else(|| capital(worker))
        };
        // Without its worker here nobody knows its title: its id is the nearest.
        let card = self.titles.get(kind).cloned();
        let card = card.unwrap_or_else(|| capital(&id.replace(['-', '_'], " ")));
        let whole = match worker.map(name) {
            Some(name) if name != card => format!("{card} ({name})"),
            _ => card.clone(),
        };
        Title { card, whole, alone }
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

/// What sentences are made of.
pub struct Telling<'a> {
    /// The Dashboard, as whoever hears it sees it.
    pub board: &'a Board,
    /// The change it is about and all after it, the newest last. They know what
    /// is not on the Dashboard any more.
    pub changes: &'a [&'a Record],
    pub titles: &'a Titles,
    /// Whom it is said to.
    pub to: &'a By,
}

/// Why something is not taken back: what a later change did.
#[derive(Debug, Clone, PartialEq)]
pub enum Reason {
    Did {
        /// Who did it: in a sentence, and at the start of one.
        who: [String; 2],
        verb: &'static str,
        what: String,
        leaves: Leaves,
    },
    /// The time of the temporary view of this name came.
    Ended(String),
}

/// What there is after it.
#[derive(Debug, Clone, PartialEq)]
pub enum Leaves {
    It,
    /// Its settings, or its hours.
    Them,
    /// The view of this name, for what is in it.
    View(String),
    Nothing,
}

impl Telling<'_> {
    /// Who made a change.
    pub fn who(&self, by: &By) -> String {
        let [who, _] = self.who_and_starting(by);
        who
    }

    fn who_and_starting(&self, by: &By) -> [String; 2] {
        let own = Whose::of(by);
        if own.is_some() && own == Whose::of(self.to) {
            return ["you", "You"].map(str::to_string);
        }
        let device = by.device.as_ref().map(|device| device.name.as_str());
        let plain = PLAIN.iter().find(|(name, _)| Some(*name) == device);
        let who = match (by.kind, device, plain) {
            // As the person wrote it, wherever it is.
            (Who::Person, Some(name), None) => return [name, name].map(str::to_string),
            (Who::Person, _, Some((_, plain))) => plain.to_string(),
            (Who::Person, None, None) => "the person".to_string(),
            (Who::Agent, ..) => {
                let harness = by.harness.as_ref();
                let harness = harness.map_or(String::new(), |named| format!(" of {named}"));
                let chats = [by, self.to].map(|by| by.session_id.as_ref());
                let other = chats.iter().all(Option::is_some) && self.to.kind == Who::Agent;
                let chat = if other { " in another chat" } else { "" };
                let on = plain.map(|(_, plain)| *plain).or(device);
                let on = on.map_or(String::new(), |device| format!(" on {device}"));
                format!("an agent{harness}{chat}{on}")
            }
            (Who::Worker, ..) => "a worker".to_string(),
        };
        let mut letters = who.chars();
        let first = letters.next().map(|first| first.to_ascii_uppercase());
        let starting = first.into_iter().chain(letters).collect();
        [who, starting]
    }

    /// What a record's `ops` were, those of them that `back` takes back, each
    /// with its place: "the size of Engine and the settings of Live".
    pub fn what<'b>(
        &self,
        record: &Record,
        back: impl IntoIterator<Item = (usize, &'b Value)>,
    ) -> String {
        let mut each: Vec<String> = Vec::new();
        let mut back: Vec<_> = back.into_iter().collect();
        back.sort_by_key(|(at, _)| *at);
        for (at, back) in back {
            for what in self.each_of(&record.changed.ops[at], back) {
                if !each.contains(&what) {
                    each.push(what);
                }
            }
        }
        let more = each.split_off(each.len().min(MOST_SAID));
        if !more.is_empty() {
            each.push(format!("{} more", more.len()));
        }
        match each.is_empty() {
            true => "a change".to_string(),
            false => joined(each),
        }
    }

    /// What `op` was, of which `back` takes back all or some keys.
    fn each_of(&self, op: &Value, back: &Value) -> Vec<String> {
        let of = |key: &str| text(op, key);
        let view = || self.view(of("view"));
        let widget = || self.widget(of("id"), of("view"), back);
        vec![match of("op") {
            "add" => format!(
                "{} added to {}",
                self.called(of("id"), of("view"), op),
                view()
            ),
            "remove" => format!(
                "{} removed from {}",
                self.called(of("id"), of("view"), back),
                view()
            ),
            "move" if op["to_view"].is_string() => {
                let title = self.called(of("id"), of("view"), op);
                format!("{title} moved to {}", self.view(of("to_view")))
            }
            "move" => format!("the place of {}", widget()),
            "resize" => format!("the size of {}", widget()),
            "params" => format!("the settings of {}", widget()),
            "add_view" => format!("{} added", self.view(of("id"))),
            "remove_view" => format!("{} removed", view()),
            "move_view" => format!("the place of {}", view()),
            _ => return keys(back).map(|key| set(key, &view())).collect(),
        }]
    }

    /// What `later` did, so that `back`, which takes back something of an
    /// earlier change, is not done.
    pub fn why(&self, later: &Record, back: &Value) -> Reason {
        let is = |op: &Value, name: &str| text(op, "op") == name;
        let id = text(back, "id");
        let view = back["view"].as_str().unwrap_or(id);
        let to_view = back["to_view"].as_str().unwrap_or(view);
        let ended = |back: &&Value| {
            let until = back["temp"]["until"].as_u64();
            text(back, "id") == view && until.is_some_and(|until| until <= later.changed.at)
        };
        if later.back.iter().any(|back| ended(&back)) {
            return Reason::Ended(self.view(view));
        }

        // The last op about it is the one that holds.
        let ops = || later.changed.ops.iter().rev();
        let in_view = |op: &&Value| {
            let own = if is(op, "add_view") { "id" } else { "view" };
            let of = [text(op, own), text(op, "to_view")];
            of.contains(&view) || of.contains(&to_view)
        };
        let about = |op: &&Value| text(op, "id") == id && !is(op, "add_view");
        let same = |op: &&Value| is(op, text(back, "op"));
        let op = match text(back, "op") {
            "remove_view" => {
                let there = self.board.view(view);
                let there = |id: &str| there.is_some_and(|view| view.item(id).is_some());
                let puts = |op: &&Value| {
                    (is(op, "add") || text(op, "to_view") == view) && there(text(op, "id"))
                };
                ops().filter(in_view).find(puts)
            }
            "set_view" => {
                let key = keys(back).next().unwrap_or_default();
                ops().find(|op| same(op) && in_view(op) && op.get(key).is_some())
            }
            "move_view" => ops().find(|op| same(op) && in_view(op)),
            "add_view" => None,
            name => {
                // Whether it is there is what the last to put or take it says.
                let there = ["add", "remove"];
                let there = |op: &&Value| {
                    let puts = op["to_view"].is_string() || there.contains(&text(op, "op"));
                    there.contains(&name) && puts
                };
                let its = ops().find(|op| about(op) && in_view(op) && (same(op) || there(op)));
                let its = its.or_else(|| ops().find(|op| about(op) && in_view(op)));
                // It may be in another view since.
                its.or_else(|| ops().find(about))
            }
        };
        let op = op.or_else(|| ops().find(in_view));
        let stays = self.board.view(view).filter(|_| is(back, "remove_view"));
        let (verb, what) = match op {
            Some(op) => self.did(later, op, back, stays.is_some()),
            None if id.is_empty() || id == view => ("changed", self.view(view)),
            None => ("changed", self.widget(id, view, back)),
        };
        Reason::Did {
            who: self.who_and_starting(&later.changed.by),
            leaves: match (stays, verb) {
                (Some(_), "renamed") => Leaves::It,
                (Some(view), _) => Leaves::View(named(&view.name)),
                (None, "removed") => Leaves::Nothing,
                _ if is(back, "params") || back.get("opens").is_some() => Leaves::Them,
                _ => Leaves::It,
            },
            verb,
            what,
        }
    }

    /// What the op `op` of `later` did. `placed`: with the view that it did it
    /// in, always.
    fn did(
        &self,
        later: &Record,
        op: &Value,
        back: &Value,
        placed: bool,
    ) -> (&'static str, String) {
        let of = |key: &str| text(op, key);
        let view = || self.view(of("view"));
        let title = || self.called(of("id"), of("view"), op);
        let widget = || match placed {
            true => format!("{} in {}", title(), view()),
            false => self.widget(of("id"), of("view"), op),
        };
        match of("op") {
            "add" => ("put", format!("{} in {}", title(), view())),
            "remove" => ("removed", format!("{} from {}", title(), view())),
            "move" if op["to_view"].is_string() => {
                let to = self.view(of("to_view"));
                match placed {
                    true => ("put", format!("{} in {to}", title())),
                    false => ("moved", format!("{} to {to}", title())),
                }
            }
            "move" => ("moved", widget()),
            "resize" => ("changed", format!("the size of {}", widget())),
            "params" => ("changed", format!("the settings of {}", widget())),
            "add_view" => ("added", self.view(of("id"))),
            "remove_view" => ("removed", view()),
            "move_view" => ("moved", view()),
            _ => {
                let same = keys(back).find(|key| op.get(*key).is_some());
                let key = same.or(keys(op).next()).unwrap_or_default();
                let known = self.known(of("view"), later);
                match (known, of(key)) {
                    (Some(known), new) if key == "name" && known != new => {
                        ("renamed", format!("{} to {}", named(known), named(new)))
                    }
                    _ => ("changed", set(key, &view())),
                }
            }
        }
    }

    /// The name of a view that whoever hears it knew before `later`: the one in
    /// their own last change of it.
    fn known(&self, view: &str, later: &Record) -> Option<&str> {
        let own = Whose::of(self.to);
        let first = self.changes.first();
        let before = self.changes.iter().rev().filter(|change| {
            let own = own.is_some() && Whose::of(&change.changed.by) == own;
            change.n < later.n && (own || first.is_some_and(|first| first.n == change.n))
        });
        let mut views = before.flat_map(|change| &change.changed.views);
        let there = views.find(|known| known.id == view);
        there.map(|known| known.name.as_str())
    }

    /// A widget by its title, and by its view when another one has the same.
    fn widget(&self, id: &str, view: &str, op: &Value) -> String {
        let title = self.called(id, view, op);
        let at = |view: &&View| {
            let at = view.item(id);
            at.is_some_and(|at| self.titled(&view.items[at].kind) == title)
        };
        let there = self.board.view(view).filter(at);
        let Some(there) = there.or_else(|| self.board.views.iter().find(at)) else {
            return title;
        };
        let others = self.board.views.iter().filter(|view| view.id != there.id);
        let mut others = others.flat_map(|view| &view.items);
        let kind = |kind: &str| self.titled(kind);
        match others.any(|item| kind(&item.kind) == title) {
            true => format!("{title} in {}", named(&there.name)),
            false => title,
        }
    }

    /// The title of the widget `id` of `view`, that `op` may know the kind of.
    /// Another view can have another widget with that id, so it is looked for in
    /// its own first; it may be in none by now, or in another one.
    pub(crate) fn called(&self, id: &str, view: &str, op: &Value) -> String {
        let own = [view, text(op, "to_view")];
        let kind = op["kind"].as_str();
        let kind = kind.or_else(|| self.kind(id, |view| own.contains(&view)));
        match kind.or_else(|| self.kind(id, |_| true)) {
            Some(kind) => self.titled(kind),
            None => "a widget".to_string(),
        }
    }

    /// The kind of the widget `id` in the views that are `own`: on the
    /// Dashboard, else as the changes left it, else, of one that came and went
    /// in one, as it came.
    fn kind(&self, id: &str, own: impl Fn(&str) -> bool) -> Option<&str> {
        let changes = || self.changes.iter().rev();
        let changed = changes().flat_map(|change| &change.changed.views);
        let views = self.board.views.iter().chain(changed);
        let mut views = views.filter(|view| own(&view.id));
        let there = views.find_map(|view| Some(view.items[view.item(id)?].kind.as_str()));
        there.or_else(|| {
            let mut ops =
                changes().flat_map(|change| change.changed.ops.iter().chain(&change.back));
            ops.find_map(|op| {
                let view = if op["items"].is_array() { "id" } else { "view" };
                let mut put = op["items"].as_array().into_iter().flatten().chain([op]);
                let put = put.find(|put| text(put, "id") == id && put["kind"].is_string())?;
                put["kind"].as_str().filter(|_| own(text(op, view)))
            })
        })
    }

    /// A kind's title, with its worker's name when it does not say by itself what
    /// it is, or when another widget on the Dashboard has the same.
    fn titled(&self, kind: &str) -> String {
        let title = self.titles.of(kind);
        let items = self.board.views.iter().flat_map(|view| &view.items);
        let mut others = items.filter(|item| item.kind != kind);
        let same = |item: &Item| self.titles.of(&item.kind).card == title.card;
        match title.alone && !others.any(same) {
            true => title.card,
            false => title.whole,
        }
    }

    fn view(&self, id: &str) -> String {
        self.name(id).map_or("a view".to_string(), named)
    }

    /// The name of a view, the last it had when it is gone.
    pub(crate) fn name(&self, id: &str) -> Option<&str> {
        let changes = self.changes.iter().rev();
        let changed = changes.flat_map(|change| &change.changed.views);
        let known = self.board.views.iter().chain(changed);
        let mut names = known.filter(|view| view.id == id).map(|view| &*view.name);
        let taken_off = || {
            let mut back = self.changes.iter().flat_map(|change| &change.back);
            let back = back.find(|op| text(op, "op") == "add_view" && text(op, "id") == id);
            back.map(|op| text(op, "name"))
        };
        names.next().or_else(taken_off)
    }
}

fn named(name: &str) -> String {
    format!("\"{name}\"")
}

/// What the key of a view says of it.
fn set(key: &str, view: &str) -> String {
    match key {
        "on" => format!("where {view} shows"),
        "opens" => format!("the hours of {view}"),
        "temp" => format!("how long {view} stays"),
        key => format!("the {key} of {view}"),
    }
}

/// Why nothing was done, or not all, in one sentence: "Ana's phone changed the
/// size of tmux since, so it stays".
pub fn stays(reasons: &[Reason]) -> String {
    let mut ended = Vec::new();
    let mut did = Vec::new();
    for reason in reasons {
        let all = match reason {
            Reason::Did { .. } => &mut did,
            Reason::Ended(_) => &mut ended,
        };
        if !all.contains(&reason) {
            all.push(reason);
        }
    }

    // One who did several things is named once, and so is what was done.
    let mut clauses: Vec<(String, Vec<String>)> = Vec::new();
    let mut last = None;
    for reason in did.iter().take(MOST_SAID) {
        let Reason::Did {
            who: [who, starting],
            verb,
            what,
            ..
        } = reason
        else {
            continue;
        };
        match (last, clauses.last_mut()) {
            (Some((by, done)), Some((_, all))) if by == who && done == verb => {
                all.push(what.clone());
            }
            (Some((by, _)), _) if by == who => {
                clauses.push((verb.to_string(), vec![what.clone()]));
            }
            (before, _) => {
                let who = if before.is_none() { starting } else { who };
                clauses.push((format!("{who} {verb}"), vec![what.clone()]));
            }
        }
        last = Some((who, verb));
    }
    let clauses = clauses.into_iter();
    let clauses: Vec<_> = clauses
        .map(|(who, what)| format!("{who} {}", joined(what)))
        .collect();
    let more = match did.len().saturating_sub(MOST_SAID) {
        0 => String::new(),
        1 => ", and one more thing changed".to_string(),
        more => format!(", and {more} more things changed"),
    };
    let gone = |reason: &&Reason| {
        let gone = Leaves::Nothing;
        matches!(reason, Reason::Did { leaves, .. } if *leaves == gone)
    };
    let so = match did.as_slice() {
        [
            Reason::Did {
                leaves: Leaves::View(view),
                ..
            },
        ] => format!("so {view} stays"),
        did if did.iter().any(gone) => "so that stays as it is".to_string(),
        [
            Reason::Did {
                leaves: Leaves::It, ..
            },
        ] => "so it stays".to_string(),
        _ => "so they stay".to_string(),
    };
    let did = match clauses.is_empty() {
        true => None,
        false => Some(format!("{}{more} since, {so}", clauses.join(", and "))),
    };
    let ended = ended.into_iter().filter_map(|reason| match reason {
        Reason::Ended(view) => Some(format!("{view} was temporary, and its time came")),
        Reason::Did { .. } => None,
    });
    let each: Vec<_> = did.into_iter().chain(ended).collect();
    each.join(". ")
}

pub(crate) fn text<'a>(op: &'a Value, key: &str) -> &'a str {
    op[key].as_str().unwrap_or_default()
}

/// What an op of a view sets.
fn keys(op: &Value) -> impl Iterator<Item = &str> {
    let keys = op.as_object().into_iter().flat_map(|op| op.keys());
    let keys = keys.map(String::as_str);
    keys.filter(|key| !["op", "view"].contains(key))
}
