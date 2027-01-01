//! What of a change can still be taken back: the later change of a thing wins.
//!
//! A thing is what an op sets: a widget's being there, its size, its settings
//! or its place; a view's being there, its place or one of its keys. Each has a
//! version. A change gives what it touches a new one, and a change that takes
//! another back gives back the one there was. So a change can be taken back
//! from a thing while the thing has the version that the change gave it. The
//! records tell, where two values that are the same would not.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};

use crate::dashboard::model::Board;

/// A change, as its record has it.
#[derive(Debug, Clone, Copy)]
pub struct Past<'a> {
    pub n: u64,
    pub ops: &'a [Value],
    /// What takes each of `ops` back, the last first.
    pub back: &'a [Value],
    /// The number of the change it took back.
    pub undo_of: Option<u64>,
}

/// What takes a change back.
#[derive(Debug, Default, PartialEq)]
pub struct Undoing {
    /// Each with the place, in the change, of the op it takes back.
    pub ops: Vec<(usize, Value)>,
    pub left: Vec<Left>,
}

/// An op that is not taken back, or not all of it.
#[derive(Debug, PartialEq)]
pub struct Left {
    pub index: usize,
    /// The number of the later change that it is left for.
    pub by: u64,
    /// The inverse op that is not done, of what the later change set.
    pub op: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Thing {
    view: String,
    /// `None`: it is of the view itself.
    widget: Option<String>,
    what: What,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum What {
    There,
    Place,
    Key(String),
}

impl Thing {
    fn of(op: &Value, view: &str, what: What) -> Self {
        Self {
            view: text(op, view).to_string(),
            widget: Some(text(op, "id").to_string()),
            what,
        }
    }

    fn of_view(view: &str, what: What) -> Self {
        Self {
            view: view.to_string(),
            widget: None,
            what,
        }
    }
}

/// All that the widget of `op` has in the view that it names by `view`.
fn of_widget(op: &Value, view: &str) -> [Thing; 4] {
    let key = |key: &str| What::Key(key.to_string());
    [What::There, What::Place, key("size"), key("params")].map(|what| Thing::of(op, view, what))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Version {
    /// The one that a thing had before all these changes.
    Before(Thing),
    /// The `nth` there was, given by the change `n`.
    Given { n: u64, nth: usize },
}

/// A thing that an op touched, and the versions it had before and after.
#[derive(Debug, Clone)]
struct Touch {
    thing: Thing,
    was: Version,
    is: Version,
}

/// A later change, by its number, and the inverse op that is not done for it.
type Stays = (u64, Value);

#[derive(Debug, Clone, Default)]
struct Things {
    now: BTreeMap<Thing, Version>,
    /// Where each version is.
    at: HashMap<Version, Thing>,
    /// Who took a version off its thing last, and the one that came for it.
    taken: HashMap<Version, (u64, Version)>,
    given: usize,
}

/// What takes back the first of `changes`, which are all there were since.
/// `board` is what they made.
pub fn undoing(board: &Board, changes: &[Past]) -> Undoing {
    let mut things = Things::default();
    let mut touches: HashMap<u64, Vec<Vec<Touch>>> = HashMap::new();
    for change in changes {
        let target = change.undo_of.and_then(|n| touches.get(&n));
        let target = target.map(|each| before(each)).unwrap_or_default();
        let ops = change.ops.iter().zip(change.back.iter().rev());
        let each = ops.map(|(op, back)| things.touch(change.n, op, back, &target));
        let each = each.collect();
        touches.insert(change.n, each);
    }
    let Some(first) = changes.first() else {
        return Undoing::default();
    };
    let own = touches.remove(&first.n).unwrap_or_default();
    // A view or a widget is known to stay after some of its parts went, so it
    // is all done once more, without them.
    let mut whole = HashMap::new();
    loop {
        let known = whole.len();
        let undoing = things.clone().undo(board, first, &own, &mut whole);
        if whole.len() == known {
            return undoing;
        }
    }
}

/// The version there was before each that a change gave.
fn before(touches: &[Vec<Touch>]) -> HashMap<Version, Version> {
    let touches = touches.iter().flatten();
    touches
        .map(|touch| (touch.is.clone(), touch.was.clone()))
        .collect()
}

impl Things {
    fn version(&self, thing: &Thing) -> Version {
        let now = self.now.get(thing).cloned();
        now.unwrap_or_else(|| Version::Before(thing.clone()))
    }

    fn set(&mut self, thing: Thing, version: Version) {
        let was = self.now.insert(thing.clone(), version.clone());
        if let Some(was) = was.filter(|was| self.at.get(was) == Some(&thing)) {
            self.at.remove(&was);
        }
        self.at.insert(version, thing);
    }

    /// What is known of a view and of all in it.
    fn known(&self, view: &str) -> impl Iterator<Item = (&Thing, &Version)> {
        let known = self.now.range(Thing::of_view(view, What::There)..);
        known.take_while(move |(thing, _)| thing.view == view)
    }

    /// Does `op`, that `back` takes back, as a part of the change `n`, which
    /// gives back what is `before` a version.
    fn touch(
        &mut self,
        n: u64,
        op: &Value,
        back: &Value,
        before: &HashMap<Version, Version>,
    ) -> Vec<Touch> {
        // A widget has all that is its own in the other view too.
        if op["to_view"].is_string() {
            let there = of_widget(op, "to_view");
            for (from, to) in of_widget(op, "view").into_iter().zip(there) {
                let (goes, comes) = (self.version(&from), self.version(&to));
                self.set(to, goes);
                self.set(from, comes);
            }
        }
        let touched = self.touched(op, back).into_iter().map(|thing| {
            let was = self.version(&thing);
            let is = before.get(&was).cloned().unwrap_or_else(|| {
                self.given += 1;
                Version::Given { n, nth: self.given }
            });
            self.set(thing.clone(), is.clone());
            self.taken.insert(was.clone(), (n, is.clone()));
            Touch { thing, was, is }
        });
        touched.collect()
    }

    /// The things that `op`, that `back` takes back, sets.
    fn touched(&self, op: &Value, back: &Value) -> BTreeSet<Thing> {
        let key = |key: &str| What::Key(key.to_string());
        let view = text(op, "view");
        match text(op, "op") {
            "add" | "remove" => of_widget(op, "view").into(),
            "resize" => [Thing::of(op, "view", key("size"))].into(),
            "params" => [Thing::of(op, "view", key("params"))].into(),
            "move" if op["to_view"].is_string() => {
                let from = Thing::of(op, "view", What::There);
                [from, Thing::of(op, "to_view", What::Place)].into()
            }
            "move" => [Thing::of(op, "view", What::Place)].into(),
            "move_view" => [Thing::of_view(view, What::Place)].into(),
            "set_view" => {
                let keys = keys(op).filter(|key| *key != "view");
                keys.map(|name| Thing::of_view(view, key(name))).collect()
            }
            "add_view" => self.in_view(op),
            _ => self.in_view(back),
        }
    }

    /// Everything of the view that `op` adds: what it says, and what is known
    /// of one that was there before.
    fn in_view(&self, op: &Value) -> BTreeSet<Thing> {
        let view = text(op, "id");
        let known = self.known(view).map(|(thing, _)| thing.clone());
        let mut things: BTreeSet<_> = known.collect();
        let no_keys = ["id", "at", "items", "made_by", "created_at"];
        let own = keys(op).filter(|key| !no_keys.contains(key));
        let own = own.chain(["name", "on", "opens", "temp"]);
        let own = own.map(|key| What::Key(key.to_string()));
        let own = own.chain([What::There, What::Place]);
        things.extend(own.map(|what| Thing::of_view(view, what)));
        for item in op["items"].as_array().into_iter().flatten() {
            things.extend(of_widget(item, "view").map(|thing| Thing {
                view: view.to_string(),
                ..thing
            }));
        }
        things
    }

    /// Takes the change `first` back, which touched `own`, but for what stays:
    /// `whole` are the views and the widgets it made that do, by the version of
    /// their being there. One that is found to stay is put there.
    fn undo(
        mut self,
        board: &Board,
        first: &Past,
        own: &[Vec<Touch>],
        whole: &mut HashMap<Version, Stays>,
    ) -> Undoing {
        let before = before(own);
        let mut undoing = Undoing::default();
        let ops = first.ops.iter().enumerate().zip(own).rev();
        for (((index, op), touched), back) in ops.zip(first.back) {
            let mut back = back.clone();
            // It may be in another view since, with what it was given.
            if ["resize", "params"].contains(&text(&back, "op"))
                && let Some(thing) = touched.first().and_then(|touch| self.at.get(&touch.is))
            {
                back["view"] = thing.view.clone().into();
            }
            let (back, stays) = match self.part_of(&back, touched, whole) {
                Some(stays) => (None, vec![stays.clone()]),
                None => self.left_of(board, back, touched),
            };
            for (by, op_left) in stays {
                // For itself is for whom a part of it stays.
                let last = undoing.left.last().map(|left| left.by);
                let by = last.filter(|_| by == first.n).unwrap_or(by);
                let made = ["add", "add_view"].contains(&text(op, "op"));
                let there = touched.iter().find(|touch| touch.thing.what == What::There);
                if let Some(there) = there.filter(|_| made) {
                    let there = whole.entry(there.is.clone());
                    there.or_insert_with(|| (by, op_left.clone()));
                }
                undoing.left.push(Left {
                    index,
                    by,
                    op: op_left,
                });
            }
            if let Some(back) = back {
                self.touch(first.n, &back, op, &before);
                undoing.ops.push((index, back));
            }
        }
        undoing
    }

    /// Why an op is not done that is about, or in, what stays whole.
    fn part_of<'a>(
        &self,
        op: &Value,
        touched: &[Touch],
        whole: &'a HashMap<Version, Stays>,
    ) -> Option<&'a Stays> {
        let views = ["view", "to_view"].into_iter();
        let views = views.filter(|key| op[*key].is_string());
        let about = views.flat_map(|key| {
            let view = Thing::of_view(text(op, key), What::There);
            [view, Thing::of(op, key, What::There)]
        });
        let about = about.map(|thing| self.version(&thing));
        let mut about = about.chain(touched.iter().map(|touch| touch.is.clone()));
        about.find_map(|version| whole.get(&version))
    }

    /// What can be done of `back`, the inverse of an op that touched `touched`,
    /// and what stays.
    fn left_of(
        &self,
        board: &Board,
        back: Value,
        touched: &[Touch],
    ) -> (Option<Value>, Vec<Stays>) {
        let gone = touched
            .iter()
            .filter(|touch| !self.at.contains_key(&touch.is));
        let gone: Vec<_> = gone.map(|touch| (touch, self.since(&touch.is))).collect();
        if text(&back, "op") == "set_view" {
            let mut some = back.clone();
            let mut stays = Vec::new();
            for (touch, by) in &gone {
                let What::Key(key) = &touch.thing.what else {
                    continue;
                };
                let value = some.as_object_mut().and_then(|some| some.remove(key));
                let mut op = json!({ "op": "set_view", "view": back["view"] });
                op[key] = value.unwrap_or_default();
                stays.push((*by, op));
            }
            return ((gone.len() < touched.len()).then_some(some), stays);
        }
        let by = gone.iter().map(|(_, by)| *by).max();
        let by = by.or_else(|| match text(&back, "op") {
            "remove_view" => self.last_in(board, text(&back, "view"), touched),
            _ => None,
        });
        match by {
            Some(by) => (None, vec![(by, back)]),
            None => (Some(back), Vec::new()),
        }
    }

    /// Who gave the thing that had the version `gone` the one it has.
    fn since(&self, gone: &Version) -> u64 {
        let (mut by, mut gone) = (0, gone);
        // One after the other, each once.
        for _ in 0..self.taken.len() {
            let Some((n, next)) = self.taken.get(gone) else {
                break;
            };
            (by, gone) = (*n, next);
            if self.at.contains_key(gone) {
                break;
            }
        }
        by
    }

    /// Who was the last to set anything that is in a view, or of it, besides
    /// what made it, which touched `touched`.
    fn last_in(&self, board: &Board, view: &str, touched: &[Touch]) -> Option<u64> {
        let there = |thing: &Thing| {
            let id = thing.widget.as_ref();
            let view = board.view(view);
            id.is_none_or(|id| view.is_some_and(|view| view.item(id).is_some()))
        };
        let made: HashSet<_> = touched.iter().map(|touch| &touch.is).collect();
        let things = self.known(view);
        let things = things.filter(|(thing, version)| !made.contains(version) && there(thing));
        let by = things.filter_map(|(_, version)| match version {
            Version::Given { n, .. } => Some(*n),
            Version::Before(_) => None,
        });
        by.max()
    }
}

fn text<'a>(op: &'a Value, key: &str) -> &'a str {
    op[key].as_str().unwrap_or_default()
}

/// The keys of an op, but for its name.
fn keys(op: &Value) -> impl Iterator<Item = &str> {
    let keys = op.as_object().into_iter().flat_map(|op| op.keys());
    keys.map(String::as_str).filter(|key| *key != "op")
}
