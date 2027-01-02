//! The side bar as it is kept: what stands on it, what was taken off it, and its
//! last changes. Nothing here waits for anybody, and nothing is written.
//!
//! A change can be taken back from an item for as long as nobody changed that
//! item after it. Each item has the number of the change that touched it last. A
//! change notes the number that it found and the one that it gave, and one that
//! takes another back gives back the one that it had found, so that the change
//! before can be taken back too.

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::dashboard::keeper::{Whose, now_ms};
use crate::dashboard::model::{By, DeviceName, Who};
use crate::dashboard::refusal::{
    ALREADY_THERE, LIMIT, NOTHING_TO_UNDO, Refusal, STAYS, TAKEN_OFF, bad_op,
};
use crate::dashboard::words::ago;
use crate::sidebar::said::{by_whom, called};

/// The one that never leaves.
pub const CHAT: &str = "chat";
pub const DASHBOARD: &str = "dashboard";
/// Items at most.
pub const MOST: usize = 40;
/// How many changes can be taken back. As many of those that took one back are
/// kept beside them, so that taking all of them back in turn loses none.
pub const KEPT: usize = 50;
/// Devices that are known to have brought their bar.
const MAX_DEVICES: usize = 1000;
/// The format of the record.
const VERSION: u32 = 1;

/// One item of the bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Entry {
    /// A place of the app (`chat`, `dashboard`, `ide`, `tmux`, `storage`,
    /// `agents`, `workers`), or `worker:<ns>` for a worker's page.
    pub item: String,
    /// Who added it. Absent: a device brought it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<By>,
    /// Keys of a newer version, kept as they came.
    #[serde(flatten)]
    #[schemars(skip)]
    extra: Map<String, Value>,
}

impl Entry {
    pub fn new(item: impl Into<String>, by: Option<By>) -> Self {
        Self {
            item: item.into(),
            by,
            extra: Map::new(),
        }
    }
}

/// An op, with the keys of what it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Without `before`, at the end.
    Add {
        item: String,
        before: Option<String>,
    },
    Remove {
        item: String,
    },
    /// Without `before`, to the end.
    Move {
        item: String,
        before: Option<String>,
    },
}

/// How ops are done, and for whom.
#[derive(Debug, Clone)]
pub struct How<'a> {
    pub by: &'a By,
    /// Nobody asked for these items by name, so those that somebody took off are
    /// passed over.
    pub by_itself: bool,
    pub now: u64,
}

/// What was not done, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Skipped {
    /// Its place in the call's `ops`, or in the `items` that a device brought.
    /// Absent: an undo left it as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    /// The item, by its key.
    pub item: String,
    /// `COCKPIT_TAKEN_OFF`: somebody took it off, so it does not come back by
    /// itself. Else the code that a refusal has.
    pub code: String,
    /// Why, in a sentence.
    pub message: String,
    /// Who took it off, or changed it since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<By>,
}

impl Skipped {
    pub fn new(index: Option<usize>, item: &str, why: &Refusal, by: Option<By>) -> Self {
        Self {
            index,
            item: item.to_string(),
            code: why.code.to_string(),
            message: why.said(),
            by,
        }
    }
}

/// A change, as a call answers it and observers hear it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Done {
    /// What `cockpit::sidebar::undo` takes as `change_id`.
    pub id: String,
    /// What it did, as a sentence for the person, without a full stop: "Added
    /// kanban to the side bar".
    pub did: String,
    pub by: By,
    /// Milliseconds since 1970.
    pub at: u64,
    /// What it was for, in the words of who made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The `id` of the change that it takes back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_of: Option<String>,
}

/// That somebody took an item off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Off {
    pub at: u64,
    pub by: By,
}

/// An item that a change touched, and how it was before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Touch {
    item: String,
    /// The change that had touched it last, and the one that did after this:
    /// this one, or for an undo the one before the change that it took back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    was: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    is: Option<u64>,
    /// As it stood, in the place that [`Change::stood`] says. `None`: it was not
    /// there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    on: Option<Entry>,
    /// What was remembered of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    off: Option<Off>,
}

/// A change as it is kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    n: u64,
    /// The list's revision after it.
    pub rev: u64,
    #[serde(flatten)]
    pub done: Done,
    pub skipped: Vec<Skipped>,
    /// The print of what was asked. `None`: nobody gave it its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asked: Option<String>,
    /// Who means it by "undo that".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    whose: Option<Whose>,
    /// Nobody asked for it, so "undo that" does not mean it: a bar that came.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    quiet: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    undone: bool,
    /// Of an undo: the change that it is about in the end, however many undid
    /// one another between the two, and whether that one is undone by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    about: Option<About>,
    /// The items before it, in their order.
    stood: Vec<String>,
    touched: Vec<Touch>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct About {
    id: String,
    undone: bool,
}

/// A change that is being made, but for what it touches.
#[derive(Debug, Clone)]
pub struct Made {
    pub id: String,
    /// Said of what it touches when it is none.
    pub did: Option<String>,
    pub by: By,
    pub at: u64,
    pub note: Option<String>,
    pub undo_of: Option<String>,
    pub skipped: Vec<Skipped>,
    pub asked: Option<String>,
    pub whose: Option<Whose>,
    pub quiet: bool,
}

/// The list on its way to the next.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub items: Vec<Entry>,
    off: BTreeMap<String, Off>,
    touched: BTreeSet<String>,
    /// The number that an undo gives back to each item that it touches.
    gives: BTreeMap<String, Option<u64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Brought {
    name: String,
    at: u64,
}

/// What is kept. There is none until a device brought its bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct List {
    v: u32,
    /// Goes up by one with each change.
    pub rev: u64,
    pub items: Vec<Entry>,
    /// What somebody took off, for good.
    off: BTreeMap<String, Off>,
    /// The change that touched each item last, of those that are kept.
    last: BTreeMap<String, u64>,
    /// The newest last.
    changes: Vec<Change>,
    /// The number of the next one.
    next: u64,
    /// The devices that brought their bar, by id.
    devices: BTreeMap<String, Brought>,
    /// Keys of a newer version, kept as they came.
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn place_of(items: &[Entry], item: &str) -> Option<usize> {
    items.iter().position(|entry| entry.item == item)
}

fn stays(item: &str, agent: bool) -> Option<Refusal> {
    let why = match item {
        CHAT => "the Chat never leaves the side bar. It can be moved",
        DASHBOARD if agent => {
            "only the person takes the Dashboard off the side bar. It can be moved, or ask them to"
        }
        _ => return None,
    };
    Some(Refusal::new(STAYS, why))
}

fn full() -> Refusal {
    let message = format!(
        "the side bar has room for {MOST} items, and this would be more. Take one off in the same call, or add fewer"
    );
    Refusal::new(LIMIT, message)
}

impl Draft {
    fn place(&self, before: Option<&String>, passed: &BTreeSet<String>) -> Result<usize, Refusal> {
        let Some(before) = before else {
            return Ok(self.items.len());
        };
        match place_of(&self.items, before) {
            Some(at) => Ok(at),
            // What it was to stand before was to come in the same call.
            None if passed.contains(before) => Ok(self.items.len()),
            None => Err(bad_op(format!(
                "{} is not on the side bar, so nothing can stand before it. Leave `before` out of an add, or give a move null, for the end",
                called(before)
            ))),
        }
    }

    fn does(&mut self, step: &Step, how: &How, passed: &BTreeSet<String>) -> Result<(), Refusal> {
        let agent = how.by.kind != Who::Person;
        match step {
            Step::Add { item, before } => {
                if place_of(&self.items, item).is_some() {
                    let message = format!(
                        "{} is on the side bar already. To put it somewhere else, use a move",
                        called(item)
                    );
                    return Err(Refusal::new(ALREADY_THERE, message));
                }
                let at = self.place(before.as_ref(), passed)?;
                let entry = Entry::new(item, Some(how.by.clone()));
                self.items.insert(at, entry);
                self.off.remove(item);
                self.touched.insert(item.clone());
            }
            Step::Remove { item } => {
                let at = self.there(item)?;
                if let Some(why) = stays(item, agent) {
                    return Err(why);
                }
                self.items.remove(at);
                let off = Off {
                    at: how.now,
                    by: how.by.clone(),
                };
                self.off.insert(item.clone(), off);
                self.touched.insert(item.clone());
            }
            Step::Move { item, before } => {
                let at = self.there(item)?;
                // Before itself is where it is.
                if before.as_ref() == Some(item) {
                    return Ok(());
                }
                let entry = self.items.remove(at);
                let to = self.place(before.as_ref(), passed)?;
                self.items.insert(to, entry);
                self.touched.insert(item.clone());
            }
        }
        Ok(())
    }

    fn there(&self, item: &str) -> Result<usize, Refusal> {
        place_of(&self.items, item).ok_or_else(|| {
            bad_op(format!(
                "{} is not on the side bar. cockpit::sidebar::get says what is",
                called(item)
            ))
        })
    }

    /// Puts `entry` where it was among `stood`: before the nearest of those that
    /// came after it, else after the nearest of those before. What is where
    /// somebody put it since tells less of a place than what is not (`settled`),
    /// and is asked only when there is nothing else.
    fn put_back(&mut self, stood: &[String], entry: Entry, settled: impl Fn(&str) -> bool) {
        let was = stood.iter().position(|item| *item == entry.item);
        let (before, after) = stood.split_at(was.unwrap_or(stood.len()));
        let beside = |all: bool| {
            let there = |item: &String| {
                let counts = all || settled(item);
                counts.then(|| place_of(&self.items, item)).flatten()
            };
            let next = after.iter().skip(1).find_map(there);
            next.or_else(|| before.iter().rev().find_map(there).map(|at| at + 1))
        };
        let at = beside(false).or_else(|| beside(true));
        self.items.insert(at.unwrap_or(self.items.len()), entry);
    }
}

/// A bar that a device brings: the keys of its items, and which of them stand
/// there only because somebody new begins with them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bringing {
    /// Its place among the `items` of the call.
    pub index: usize,
    pub item: String,
    pub default: bool,
}

/// What is left of a change to take back.
pub struct TakenBack {
    pub draft: Draft,
    pub left: Vec<Skipped>,
}

impl List {
    /// The list that the first device brings, in its order, and what did not fit.
    /// Apps may know a list of before the store lost it, and drop what has a
    /// lower revision than that: the time, in milliseconds, is above what any
    /// count from an earlier one came to.
    pub fn first(bringing: &[Bringing], mut made: Made) -> Self {
        let mut list = Self {
            v: VERSION,
            rev: now_ms().saturating_sub(1),
            items: Vec::new(),
            off: BTreeMap::new(),
            last: BTreeMap::new(),
            changes: Vec::new(),
            next: 1,
            devices: BTreeMap::new(),
            extra: Map::new(),
        };
        let mut draft = list.draft();
        // On a phone some people had taken it out.
        if !bringing.iter().any(|one| one.item == CHAT) {
            draft.items.push(Entry::new(CHAT, None));
        }
        for one in bringing {
            list.brings(&mut draft, one, &mut made.skipped);
        }
        made.skipped.sort_by_key(|one| one.index);
        list = list.with(draft, made);
        // There is no list to go back to.
        list.changes[0].stood.clear();
        list.changes[0].touched.clear();
        list.last.clear();
        list
    }

    /// What a device has that the list lacks, at the end. Passed over: what
    /// stands on a bar only because somebody new begins with it, and what was
    /// taken off, which is said.
    pub fn joined(&self, bringing: &[Bringing]) -> (Draft, Vec<Skipped>) {
        let mut draft = self.draft();
        let mut skipped = Vec::new();
        for one in bringing.iter().filter(|one| !one.default) {
            if let Some(off) = self.off.get(&one.item) {
                skipped.push(passed_over(one.index, &one.item, off));
            } else {
                self.brings(&mut draft, one, &mut skipped);
            }
        }
        (draft, skipped)
    }

    fn brings(&self, draft: &mut Draft, one: &Bringing, skipped: &mut Vec<Skipped>) {
        if place_of(&draft.items, &one.item).is_some() {
            return;
        }
        // The Chat has its place, wherever in the bar it comes.
        let chat = one.item == CHAT || place_of(&draft.items, CHAT).is_some();
        if draft.items.len() + usize::from(!chat) >= MOST {
            let message = format!(
                "the side bar has room for {MOST} items, the Chat among them, and it is full"
            );
            let why = Refusal::new(LIMIT, message);
            skipped.push(Skipped::new(Some(one.index), &one.item, &why, None));
            return;
        }
        draft.items.push(Entry::new(&one.item, None));
        draft.touched.insert(one.item.clone());
    }

    pub fn draft(&self) -> Draft {
        Draft {
            items: self.items.clone(),
            off: self.off.clone(),
            touched: BTreeSet::new(),
            gives: BTreeMap::new(),
        }
    }

    pub fn has(&self, item: &str) -> bool {
        place_of(&self.items, item).is_some()
    }

    /// Does `steps` in their order: all of them, or none when one cannot be
    /// done. What nobody asked for by name, and was taken off, is passed over.
    pub fn arranged(&self, steps: &[Step], how: &How) -> Result<(Draft, Vec<Skipped>), Refusal> {
        let mut draft = self.draft();
        let mut skipped = Vec::new();
        let mut passed = BTreeSet::new();
        for (index, step) in steps.iter().enumerate() {
            if let Step::Add { item, .. } = step
                && how.by_itself
                && let Some(off) = draft.off.get(item)
            {
                skipped.push(passed_over(index, item, off));
                passed.insert(item.clone());
                continue;
            }
            let done = draft.does(step, how, &passed);
            done.map_err(|why| at(index, why))?;
        }
        // One that came and went in the same call was never taken off.
        let passing = |item: &&String| !self.has(item) && place_of(&draft.items, item).is_none();
        let passing: Vec<_> = draft.touched.iter().filter(passing).cloned().collect();
        for item in passing {
            match self.off.get(&item) {
                Some(off) => draft.off.insert(item, off.clone()),
                None => draft.off.remove(&item),
            };
        }
        if draft.items.len() > MOST && draft.items.len() > self.items.len() {
            return Err(full());
        }
        Ok((draft, skipped))
    }

    /// Takes `change` back from each item that nobody changed after it.
    pub fn taken_back(&self, change: &Change, by: &By, own: &[Whose]) -> TakenBack {
        let agent = by.kind != Who::Person;
        let mut draft = self.draft();
        let mut left = Vec::new();
        let leave = |left: &mut Vec<Skipped>, item: &str, why: Refusal, by: Option<By>| {
            left.push(Skipped::new(None, item, &why, by));
        };
        let place = |item: &str| change.stood.iter().position(|stood| stood == item);
        let mut back: Vec<&Touch> = Vec::new();
        for touch in &change.touched {
            let item = &touch.item;
            let last = self.last.get(item).copied();
            if last != touch.is {
                let later = last.and_then(|n| self.changes.iter().find(|one| one.n == n));
                let who = later.map_or_else(
                    || "a later change".to_string(),
                    |later| by_whom(&later.done.by, later.is_of(own)),
                );
                let why = Refusal::new(
                    NOTHING_TO_UNDO,
                    format!("{} stays as it is: {who} changed it since", called(item)),
                );
                let by = later.map(|later| later.done.by.clone());
                leave(&mut left, item, why, by);
            } else if let Some(why) = stays(item, agent).filter(|_| touch.on.is_none()) {
                leave(&mut left, item, why, None);
            } else {
                back.push(touch);
            }
        }
        // What was there comes back after what stays there is counted: an item
        // that was only moved is never lost for want of room.
        let goes = |item: &str| back.iter().any(|touch| touch.item == item);
        draft.items.retain(|entry| !goes(&entry.item));
        let moved = |touch: &&&Touch| self.has(&touch.item) && touch.on.is_some();
        let mut room = MOST.saturating_sub(draft.items.len() + back.iter().filter(moved).count());
        back.sort_by_key(|touch| place(&touch.item));
        let mut puts: Vec<&Touch> = Vec::new();
        for touch in back {
            if touch.on.is_some() && !self.has(&touch.item) {
                if room == 0 {
                    let message = format!(
                        "{} does not come back: the side bar has {MOST} items, which is the most there is room for. \
                         Take one off first",
                        called(&touch.item)
                    );
                    leave(&mut left, &touch.item, Refusal::new(LIMIT, message), None);
                    continue;
                }
                room -= 1;
            }
            puts.push(touch);
        }
        let settled = |item: &str| self.last.get(item).is_none_or(|n| *n <= change.n);
        for touch in puts.into_iter().rev() {
            let item = &touch.item;
            if let Some(entry) = &touch.on {
                draft.put_back(&change.stood, entry.clone(), settled);
            }
            match &touch.off {
                Some(off) => draft.off.insert(item.clone(), off.clone()),
                None => draft.off.remove(item),
            };
            draft.touched.insert(item.clone());
            draft.gives.insert(item.clone(), touch.was);
        }
        TakenBack { draft, left }
    }

    /// Whether `draft` is not the same as this.
    pub fn differs(&self, draft: &Draft) -> bool {
        draft.items != self.items || draft.off != self.off
    }

    /// The next list: this one, changed into `draft`.
    pub fn with(mut self, draft: Draft, made: Made) -> Self {
        let n = self.next;
        let undo = made.undo_of.is_some();
        // The order of those that are in both.
        let both = |items: &[Entry], other: &[Entry]| -> Vec<String> {
            let both = items
                .iter()
                .filter(|one| place_of(other, &one.item).is_some());
            both.map(|one| one.item.clone()).collect()
        };
        let moved = both(&self.items, &draft.items) != both(&draft.items, &self.items);
        let touched = draft.touched.iter().filter_map(|item| {
            let find = |items: &[Entry]| place_of(items, item).map(|at| items[at].clone());
            let (on, now) = (find(&self.items), find(&draft.items));
            let off = self.off.get(item);
            let same = on == now && off == draft.off.get(item);
            (!same || moved && on.is_some()).then(|| Touch {
                item: item.clone(),
                was: self.last.get(item).copied(),
                is: match undo {
                    true => draft.gives.get(item).copied().flatten(),
                    false => Some(n),
                },
                on,
                off: off.cloned(),
            })
        });
        let touched: Vec<_> = touched.collect();
        for touch in &touched {
            match touch.is {
                Some(n) => self.last.insert(touch.item.clone(), n),
                None => self.last.remove(&touch.item),
            };
        }
        let about = made.undo_of.as_ref().map(|target| self.take_back(target));
        let stood: Vec<_> = self.items.iter().map(|one| one.item.clone()).collect();
        let mut change = Change {
            n,
            rev: self.rev.saturating_add(1),
            done: Done {
                id: made.id,
                did: String::new(),
                by: made.by,
                at: made.at,
                note: made.note,
                undo_of: made.undo_of,
            },
            skipped: made.skipped,
            asked: made.asked,
            whose: made.whose,
            quiet: made.quiet,
            undone: false,
            about,
            stood,
            touched,
        };
        change.done.did = made.did.unwrap_or_else(|| change.did(&draft.items));
        self.rev = change.rev;
        self.next = n.saturating_add(1);
        self.items = draft.items;
        self.off = draft.off;
        self.changes.push(change);
        self.forget();
        self
    }

    /// Leaves the changes that are too many, and the numbers that no change
    /// speaks of.
    fn forget(&mut self) {
        for undo in [false, true] {
            let is = |change: &Change| change.done.undo_of.is_some() == undo;
            let all = self.changes.iter().filter(|change| is(change)).count();
            let mut over = all.saturating_sub(KEPT);
            self.changes.retain(|change| {
                let goes = over > 0 && is(change);
                over -= usize::from(goes);
                !goes
            });
        }
        let touched = self.changes.iter().flat_map(|change| &change.touched);
        let touched: BTreeSet<_> = touched.map(|touch| touch.item.as_str()).collect();
        self.last.retain(|item, _| touched.contains(item.as_str()));
    }

    /// The change `target` is undone. If it was an undo itself, the one that it
    /// took back holds again, and so on. Those between may be forgotten already,
    /// so the one that it is about in the end is marked by what the undo says.
    fn take_back(&mut self, target: &str) -> About {
        let before = self.change(target).and_then(|change| change.about.clone());
        let about = match before {
            Some(About { id, undone }) => About {
                id,
                undone: !undone,
            },
            None => About {
                id: target.to_string(),
                undone: true,
            },
        };
        let (mut next, mut undone) = (Some(target.to_string()), true);
        while let Some(id) = next.take() {
            let mut changes = self.changes.iter_mut().rev();
            if let Some(change) = changes.find(|change| change.done.id == id) {
                change.undone = undone;
                next.clone_from(&change.done.undo_of);
                undone = !undone;
            }
        }
        let root = self
            .changes
            .iter_mut()
            .find(|change| change.done.id == about.id);
        if let Some(root) = root {
            root.undone = about.undone;
        }
        about
    }

    // ---- devices -------------------------------------------------------------

    pub fn knows(&self, device: &str) -> bool {
        self.devices.contains_key(device)
    }

    /// `device` brought its bar, and will not again.
    pub fn brought_by(&mut self, device: &DeviceName, at: u64) {
        let brought = Brought {
            name: device.name.clone(),
            at,
        };
        self.devices.insert(device.id.clone(), brought);
        while self.devices.len() > MAX_DEVICES {
            let oldest = self.devices.iter().min_by_key(|(_, brought)| brought.at);
            let Some(oldest) = oldest.map(|(id, _)| id.clone()) else {
                return;
            };
            self.devices.remove(&oldest);
        }
    }

    // ---- changes -------------------------------------------------------------

    pub fn change(&self, id: &str) -> Option<&Change> {
        self.changes
            .iter()
            .rev()
            .find(|change| change.done.id == id)
    }

    /// The change that made the list what it is.
    pub fn newest(&self) -> Option<&Change> {
        self.changes.last().filter(|change| change.rev == self.rev)
    }

    /// The one that took `change` back.
    pub fn undo_of(&self, change: &Change) -> Option<&Change> {
        let id = Some(&change.done.id);
        let mut changes = self.changes.iter().rev();
        changes.find(|other| other.done.undo_of.as_ref() == id)
    }

    /// The last change that somebody asked for and nobody took back: of whoever
    /// is `own`, or of anybody.
    pub fn last_of(&self, own: Option<&[Whose]>) -> Option<&Change> {
        let mut changes = self.changes.iter().rev();
        changes.find(|change| change.holds() && own.is_none_or(|own| change.is_of(own)))
    }

    /// The last change of `own` before `change` that there is something left to
    /// take back of.
    pub fn earlier(&self, change: &Change, by: &By, own: &[Whose]) -> Option<&Change> {
        let mut changes = self.changes.iter().rev();
        changes.find(|other| {
            other.n < change.n
                && other.holds()
                && other.is_of(own)
                && self.differs(&self.taken_back(other, by, own).draft)
        })
    }

    // ---- reading -------------------------------------------------------------

    /// As it was written. `None`: it cannot be read.
    pub fn read(raw: &Value) -> Option<Self> {
        let list = Self::deserialize(raw);
        if let Err(why) = &list {
            tracing::error!(%why, "the stored side bar cannot be read");
        }
        list.ok()
    }

    /// Whether a later version of this worker wrote it.
    pub fn is_newer(raw: &Value) -> bool {
        raw["v"].as_u64().is_some_and(|v| v > VERSION.into())
    }

    /// What can be read of a list that as a whole cannot. Its changes are not
    /// told from what is broken, so none of them can be taken back. That it was
    /// made again is a change, called `id`: who observes may have had more of it.
    pub fn of_parts(broken: &Value, id: String) -> Option<Self> {
        fn part<T: DeserializeOwned + Default>(broken: &Value, key: &str) -> T {
            T::deserialize(&broken[key]).unwrap_or_default()
        }
        fn each<T: DeserializeOwned>(broken: &Value, key: &str) -> BTreeMap<String, T> {
            let all = broken[key].as_object().into_iter().flatten();
            let all =
                all.filter_map(|(key, value)| Some((key.clone(), T::deserialize(value).ok()?)));
            all.collect()
        }
        let mut items: Vec<Entry> = Vec::new();
        for entry in broken["items"].as_array()? {
            if let Ok(entry) = Entry::deserialize(entry)
                && place_of(&items, &entry.item).is_none()
            {
                items.push(entry);
            }
        }
        if place_of(&items, CHAT).is_none() {
            items.insert(0, Entry::new(CHAT, None));
        }
        items.truncate(MOST);
        // Apps have the revision there was.
        let rev = broken["rev"].as_u64().unwrap_or_default().max(now_ms());
        let rev = rev.saturating_add(1);
        let n = part::<u64>(broken, "next").max(1);
        let again = Change {
            n,
            rev,
            done: Done {
                id,
                did: "Made the side bar again of what could be read of it".to_string(),
                by: By {
                    kind: Who::Worker,
                    device: None,
                    session_id: None,
                    harness: None,
                },
                at: now_ms(),
                note: None,
                undo_of: None,
            },
            skipped: Vec::new(),
            asked: None,
            whose: None,
            quiet: true,
            undone: false,
            about: None,
            stood: Vec::new(),
            touched: Vec::new(),
        };
        Some(Self {
            v: VERSION,
            rev,
            items,
            off: each(broken, "off"),
            last: BTreeMap::new(),
            changes: vec![again],
            next: n.saturating_add(1),
            devices: each(broken, "devices"),
            extra: Map::new(),
        })
    }

    pub fn to_raw(&self) -> Value {
        json!(self)
    }
}

fn at(index: usize, why: Refusal) -> Refusal {
    Refusal {
        message: format!("ops[{index}]: {}", why.message),
        ..why
    }
}

fn passed_over(index: usize, item: &str, off: &Off) -> Skipped {
    let who = by_whom(&off.by, false);
    let ago = ago(now_ms().saturating_sub(off.at));
    let message = format!(
        "{who} took {} off the side bar, {ago}: it stays off until somebody adds it",
        called(item)
    );
    let why = Refusal::new(TAKEN_OFF, message);
    Skipped::new(Some(index), item, &why, Some(off.by.clone()))
}

impl Change {
    /// Whether "undo that" can mean it.
    fn holds(&self) -> bool {
        !self.undone && !self.quiet && self.done.undo_of.is_none()
    }

    pub fn is_undone(&self) -> bool {
        self.undone
    }

    /// One that made the list, or made it again: there is none to go back to.
    pub fn is_the_first(&self) -> bool {
        self.quiet && self.touched.is_empty()
    }

    fn is_of(&self, own: &[Whose]) -> bool {
        self.whose.as_ref().is_some_and(|whose| own.contains(whose))
    }

    /// Whether `by` asked for it with what has the print `asked`. A person's app
    /// that was opened again is still theirs, and a chat is only itself.
    pub fn is(&self, by: &By, asked: &str) -> bool {
        let same = match (&self.done.by.session_id, &by.session_id) {
            (Some(one), Some(other)) => one == other,
            _ => true,
        };
        same && self.done.by.kind == by.kind && self.asked.as_deref() == Some(asked)
    }

    /// What it did, as a sentence, `items` being there after it.
    fn did(&self, items: &[Entry]) -> String {
        let (mut added, mut gone, mut moved) = (Vec::new(), Vec::new(), Vec::new());
        // In the order of the bar, which is the one that a person reads.
        for one in items.iter().map(|entry| &entry.item).chain(&self.stood) {
            let Some(touch) = self.touched.iter().find(|touch| touch.item == *one) else {
                continue;
            };
            let to = match (&touch.on, place_of(items, one)) {
                (None, Some(_)) => &mut added,
                (Some(_), None) => &mut gone,
                _ => &mut moved,
            };
            if !to.contains(&one.as_str()) {
                to.push(one.as_str());
            }
        }
        crate::sidebar::said::did(&added, &gone, &moved)
    }
}
