//! Keeps the board: one change at a time, on disk before anybody hears of it.
//!
//! The board is one record, with the names of the last changes. What each
//! change was (its answer, and the ops that take it back) is a record of its
//! own, written *before* the board that names it: a worker that dies between
//! the two left a record that nothing speaks of, and the next change is
//! written over it. Dying after the board but before the event, it says the
//! last change again when it is back; the revision tells who heard it already.
//!
//! What is written is what is read back, or it is not written. A stored board
//! that cannot be read all the same is made again of its last changes.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, Notify};
use tokio::time::Instant;

use crate::dashboard::bus::{Bus, Event};
use crate::dashboard::change::{Answer, Changed, Record, Skipped};
use crate::dashboard::deeds;
use crate::dashboard::functions::ON_CHANGED_FN;
use crate::dashboard::kinds::Kinds;
use crate::dashboard::model::{Board, By, DeviceName, Item, VERSION, View, Who};
use crate::dashboard::presence::Device;
use crate::dashboard::records::{KEPT, Records, Unavailable};
use crate::dashboard::reduce::{MAX_NAME, MAX_OPS, Putting, Reduced, Refused, reduce};
use crate::dashboard::refusal::{
    LIMIT, NOTHING_TO_UNDO, Refusal, STALE, STATE_UNAVAILABLE, UNKNOWN_VIEW, UNKNOWN_WIDGET, bad_op,
};
use crate::dashboard::said::{Reason, Telling, Titles, stays};
use crate::dashboard::since::{Left, Past, Undoing, undoing};
use crate::dashboard::words::{self, ago};

/// Characters in a change's id.
const MAX_CHANGE_ID: usize = 64;
/// How an id begins that the Dashboard gives where there is no change. Nobody's
/// change has such a one, as a device takes an event of its change's id for its
/// own.
const NO_CHANGE: &str = "home:";
/// Characters in a change's note.
const MAX_NOTE: usize = 200;
/// Bytes of the board, as JSON.
const MAX_BOARD: usize = 1024 * 1024;
/// Objects and lists in one another, in what a call brings. State and the engine
/// read 128, with all that they put around it.
const MAX_DEPTH: usize = 32;
/// Devices whose layout of before is known to be here.
const MAX_DEVICES: usize = 200;
/// How often a change is made again on what somebody else wrote meanwhile.
const TRIES: usize = 5;
/// A change that cannot be read for this long is not told: devices ask for the
/// board after the next one.
const STUCK: Duration = Duration::from_secs(60);
/// Records of one number that a place keeps, of writers at once.
const BESIDE: usize = 3;
/// After State did not answer.
const RETRY: Duration = Duration::from_secs(5);
/// The longest sleep until a temporary view's time: the clock may be changed,
/// or the machine asleep.
const LONGEST: Duration = Duration::from_secs(10 * 60);

/// What is stored under the board's key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stored {
    v: u32,
    pub board: Board,
    /// The last [`KEPT`] changes, the newest last.
    changes: Vec<Kept>,
    /// The number of the next one.
    next: u64,
    /// The devices that brought their layout, by id.
    devices: BTreeMap<String, Brought>,
    /// Keys of a newer version, kept as they came.
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// What the board says of a change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Kept {
    n: u64,
    id: String,
    rev: u64,
    /// The change it took back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    undo_of: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    undone: bool,
    /// Nobody asked for it on the Dashboard, so "undo" does not mean it: a
    /// device's layout that came, a temporary view that went.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    quiet: bool,
    /// Who means it by "undo that". `None`: nobody can be told to be who made
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    whose: Option<Whose>,
    /// [`print`] of what was asked. `None`: nobody gave it its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asked: Option<String>,
}

impl Kept {
    /// Whether `by` asked for it with the ops of which `sent` is the [`print`].
    /// Who nobody can be told to be is not another.
    fn is(&self, by: &By, sent: &str) -> bool {
        let other =
            Whose::of(by).is_some_and(|by| self.whose.as_ref().is_some_and(|own| *own != by));
        !other && self.asked.as_deref() == Some(sent)
    }
}

impl Kept {
    /// Whether "undo that" can mean it: somebody asked for it, and nobody took
    /// it back.
    fn holds(&self) -> bool {
        !self.undone && !self.quiet && self.undo_of.is_none()
    }

    fn holds_for(&self, own: &Whose) -> bool {
        self.holds() && self.whose.as_ref() == Some(own)
    }
}

/// The same for the same ops, and for no others.
pub fn print(ops: &[Value]) -> String {
    let text = json!(ops).to_string();
    let print = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, text.as_bytes());
    print.simple().to_string()
}

/// Whom a change is one's own to: a chat, whatever agent speaks in it, or a
/// device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Whose {
    Chat(String),
    Device(String),
}

impl Whose {
    pub fn of(by: &By) -> Option<Self> {
        match by.kind {
            Who::Agent => by.session_id.clone().map(Self::Chat),
            Who::Person => {
                let device = by.device.as_ref();
                device.map(|device| Self::Device(device.id.clone()))
            }
            Who::Worker => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Brought {
    name: String,
    /// The view its layout is in.
    view: String,
    at: u64,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            v: VERSION,
            board: Board::default(),
            changes: Vec::new(),
            next: 0,
            devices: BTreeMap::new(),
            extra: Map::new(),
        }
    }
}

impl Stored {
    /// Of a store with nothing in it. Devices may have a board of the one there
    /// was, and drop what comes with a revision under its own: the time, in
    /// milliseconds, is above what any count from an earlier one came to.
    fn of_nothing() -> Self {
        let board = Board {
            rev: now_ms(),
            ..Board::default()
        };
        Self {
            board,
            ..Self::default()
        }
    }

    /// `None`: it cannot be read.
    fn read(raw: &Value) -> Result<Option<Self>, Unavailable> {
        if raw["v"].as_u64().is_some_and(|v| v > VERSION.into()) {
            let why = "a newer cockpit worker wrote the board: update this one";
            return Err(Unavailable::nothing_done(why));
        }
        let stored = Self::deserialize(raw);
        if let Err(why) = &stored {
            tracing::error!(%why, "the stored board cannot be read");
        }
        Ok(stored.ok())
    }

    /// What can be read of a stored board, and the records of its last changes.
    /// Each view is as the last change of it left it; one that was not changed
    /// since the oldest is as the board has it.
    fn of_changes(broken: &Value, records: Vec<Value>) -> Self {
        fn part<T: DeserializeOwned + Default>(broken: &Value, key: &str) -> T {
            T::deserialize(&broken[key]).unwrap_or_default()
        }
        let changes: Vec<Kept> = part(broken, "changes");
        let rev = broken["board"]["rev"].as_u64();
        let records = records.into_iter().map(serde_json::from_value::<Record>);
        let records = records.filter_map(Result::ok).flat_map(Record::each);
        let mut records: Vec<_> = records.collect();
        // Of every one there is: the board may name the last of them no more.
        let highest = records.iter().map(|record| record.changed.rev).max();
        let newest = records.iter().map(|record| record.n).max();
        // A record that the board did not name yet is of no change. Without the
        // names its revision tells, and without that nobody can.
        let named = |record: &Record| match changes.last() {
            Some(last) => {
                let other = |kept: &Kept| kept.n == record.n && kept.id != record.changed.change_id;
                record.n <= last.n && !changes.iter().any(other)
            }
            None => rev.is_none_or(|rev| record.changed.rev <= rev),
        };
        records.retain(named);
        records.sort_by_key(|record| Reverse(record.n));

        let views = broken["board"]["views"].as_array();
        let views = views.into_iter().flatten().map(View::deserialize);
        let there: Vec<_> = views.filter_map(Result::ok).collect();
        let last = records.first();
        let order = match last {
            Some(last) => last.changed.order.clone(),
            None => there.iter().map(|view| view.id.clone()).collect(),
        };
        let changed = records.iter().flat_map(|record| &record.changed.views);
        let known: Vec<_> = changed.chain(&there).collect();
        let views = order.iter().filter_map(|id| {
            let view = known.iter().find(|view| view.id == *id);
            view.map(|view| (*view).clone())
        });
        // Devices have the revision there was, and ask for the board at one
        // they did not hear of. Making it again leaves no record, but revisions
        // begin at the time and go up by one, so the time is above that too.
        let rev = rev
            .unwrap_or_default()
            .max(highest.unwrap_or_default())
            .max(now_ms());
        let next = newest.map_or(0, |newest| newest.saturating_add(1));
        Self {
            board: Board {
                rev: rev.saturating_add(1),
                views: views.collect(),
                ..Board::default()
            },
            next: next.max(part(broken, "next")),
            devices: part(broken, "devices"),
            changes,
            ..Self::default()
        }
    }

    /// The names of the devices that were here, by id.
    pub fn devices(&self) -> impl Iterator<Item = (&str, &str)> {
        let each = self.devices.iter();
        each.map(|(id, brought)| (id.as_str(), brought.name.as_str()))
    }
}

/// What is stored, and as what: a compare-and-set names it whole.
struct Doc {
    raw: Value,
    stored: Stored,
}

#[derive(Default)]
struct Held {
    /// As it is on State's disk, by what was read or written last. `None`: never
    /// read.
    doc: Option<Doc>,
    /// What is stored may be newer: a write whose answer did not come, or
    /// another worker's.
    unsure: bool,
    /// The revision that observers heard of last.
    told: u64,
    /// Since when the change after that one cannot be read.
    stuck: Option<Instant>,
}

pub struct Keeper {
    bus: Arc<dyn Bus>,
    records: Records,
    /// One change at a time.
    held: Mutex<Held>,
    /// What reads answer, State being there or not.
    last: RwLock<Option<Arc<Stored>>>,
    /// Read the store again.
    look_again: Notify,
    /// A temporary view came or went.
    temps: Notify,
}

/// Some ops, and how they are asked for.
#[derive(Debug, Clone)]
pub struct Asked {
    pub ops: Vec<Value>,
    /// [`print`] of the ops as they were sent, before any name in them was
    /// looked up: a repeat is known by it, whatever the names are of by then.
    pub sent: String,
    pub change_id: Option<String>,
    pub note: Option<String>,
    pub strict: bool,
    pub if_rev: Option<u64>,
    pub by: By,
    /// Whose a temporary view is when the op does not say.
    pub device: Option<String>,
    /// For the sentence of what it did.
    pub titles: Titles,
}

/// What a commit says besides the ops.
struct Meant {
    id: String,
    by: By,
    note: Option<String>,
    undo_of: Option<String>,
    /// What an undo did. Any other change is told by its ops.
    did: Option<String>,
    titles: Titles,
    quiet: bool,
    brought: Option<DeviceName>,
    asked: Option<String>,
    /// What an undo leaves for later changes.
    left: Vec<Skipped>,
}

impl Meant {
    fn quietly(by: By) -> Self {
        Self {
            id: new_change_id(),
            by,
            note: None,
            undo_of: None,
            did: None,
            titles: Titles::default(),
            quiet: true,
            brought: None,
            asked: None,
            left: Vec::new(),
        }
    }
}

/// A change taken back, as far as it can be.
struct TakenBack {
    reduced: Reduced,
    /// Its ops that are, each by its place and with what takes it back.
    done: Vec<(usize, Value)>,
    /// What is left for later changes.
    left: Vec<Left>,
}

pub fn now_ms() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

fn new_change_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// 8 characters of `[a-z0-9]`.
fn new_id() -> String {
    const LETTERS: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let bytes = uuid::Uuid::new_v4().into_bytes();
    // Two bytes a letter, so that no letter comes up more than another.
    let letter = |at: usize| {
        let number = u16::from_be_bytes([bytes[at], bytes[at + 8]]);
        char::from(LETTERS[usize::from(number) % LETTERS.len()])
    };
    (0..8).map(letter).collect()
}

pub(crate) fn unavailable(error: Unavailable) -> Refusal {
    let Unavailable { why, perhaps_done } = error;
    let message = match perhaps_done {
        true => format!(
            "nobody knows whether the Dashboard was changed: {why}. Send the call again with the same change_id, which is not done twice, or look at the Dashboard first"
        ),
        false => format!("The Dashboard cannot be read or changed now: {why}. Nothing was changed"),
    };
    Refusal::new(STATE_UNAVAILABLE, message)
}

fn nothing_to_undo(message: &str) -> Refusal {
    Refusal::new(NOTHING_TO_UNDO, message)
}

/// Why nothing of a change is taken back: for the later changes that are in the
/// way, and for the first thing that the board does not take.
fn refused(later: &[Reason], skipped: Vec<Refused>) -> Refusal {
    let first = skipped.into_iter().next().map(|refused| refused.why);
    match (later, first) {
        ([], Some(why)) => why,
        ([], None) => nothing_to_undo("nothing is left of that change to take back"),
        (later, None) => nothing_to_undo(&stays(later)),
        (later, Some(why)) => nothing_to_undo(&format!("{}. {}", stays(later), why.message)),
    }
}

/// What a refusal says of a change beside its sentence: what
/// `cockpit::dashboard::undo` takes, and the change's own words.
fn beside(key: &str, change: &Changed) -> Option<Value> {
    let mut data = json!({ "change_id": change.change_id });
    if let Some(note) = &change.note {
        data["note"] = json!(note);
    }
    Some(json!({ key: data }))
}

fn shallow(values: &[Value]) -> Result<(), Refusal> {
    fn fits(value: &Value, left: usize) -> bool {
        let inner = |value: &Value| left > 0 && fits(value, left - 1);
        match value {
            Value::Array(values) => values.iter().all(inner),
            Value::Object(values) => values.values().all(inner),
            _ => true,
        }
    }
    let Some(deep) = values.iter().position(|value| !fits(value, MAX_DEPTH)) else {
        return Ok(());
    };
    let message = format!("ops[{deep}] is nested more than {MAX_DEPTH} levels deep");
    Err(Refusal::new(LIMIT, message))
}

/// Whether `board`, which comes after `before`, can be kept: read back it is the
/// same, and not too much.
fn keepable(board: &Board, before: &Board) -> Result<(), Refusal> {
    let raw = json!(board);
    if Board::deserialize(&raw).ok().as_ref() != Some(board) {
        tracing::error!(%raw, "this board would not be read back as it is");
        return Err(bad_op(
            "The Dashboard cannot keep what these ops make, so nothing was changed. This is a fault of the cockpit worker",
        ));
    }
    let bytes = |board: &Value| board.to_string().len();
    let bytes = (bytes(&raw), bytes(&json!(before)));
    if bytes.0 > MAX_BOARD && bytes.0 > bytes.1 {
        let message = format!(
            "The Dashboard would take {} bytes; {MAX_BOARD} is the most. Remove a view, or settings that are long",
            bytes.0
        );
        return Err(Refusal::new(LIMIT, message));
    }
    Ok(())
}

/// A line of up to `most` characters, as it is: a change's id.
fn exactly(text: String, what: &str, most: usize) -> Result<String, Refusal> {
    let text = text.trim().to_string();
    let fits = !text.is_empty() && text.chars().count() <= most;
    if fits && !text.chars().any(char::is_control) {
        return Ok(text);
    }
    Err(bad_op(format!(
        "{what} is a line of 1 to {most} characters"
    )))
}

impl Keeper {
    pub fn new(bus: Arc<dyn Bus>) -> Arc<Self> {
        Arc::new(Self {
            records: Records::new(bus.clone()),
            bus,
            held: Mutex::default(),
            last: RwLock::default(),
            look_again: Notify::new(),
            temps: Notify::new(),
        })
    }

    /// Reads the board as soon as State is there, again whenever
    /// [`Keeper::look_again`] is called, and takes temporary views off when
    /// their time comes. Does not end.
    pub async fn tend(&self) {
        let mut reading = true;
        loop {
            if reading {
                reading = match self.refresh().await {
                    Ok(()) => false,
                    Err(error) => {
                        tracing::debug!(why = %error.why, "no board from State yet");
                        true
                    }
                };
            }
            let expired = self.expire(now_ms()).await;
            if let Err(why) = &expired {
                tracing::warn!(why = %why.message, "a temporary view stays past its time");
            }
            let wait = match reading || expired.is_err() {
                true => RETRY,
                false => self.next_expiry(now_ms()),
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = self.look_again.notified() => reading = true,
                () = self.temps.notified() => {}
            }
        }
    }

    /// The store may have changed: a worker came or went.
    pub fn look_again(&self) {
        self.look_again.notify_one();
    }

    // ---- reading ------------------------------------------------------------

    /// What is stored, as far as this worker knows. Without State, the last it
    /// was; a refusal when it never read it, as an empty Dashboard would be
    /// taken for one.
    pub async fn stored(&self) -> Result<Arc<Stored>, Refusal> {
        if let Some(last) = self.last() {
            return Ok(last);
        }
        let mut held = self.held.lock().await;
        if held.doc.is_none() {
            self.read(&mut held).await.map_err(unavailable)?;
        }
        drop(held);
        self.last()
            .ok_or_else(|| unavailable(Unavailable::nothing_done("the board was not read")))
    }

    fn last(&self) -> Option<Arc<Stored>> {
        let last = self.last.read().unwrap_or_else(PoisonError::into_inner);
        last.clone()
    }

    /// Holds what the store has. State changes its memory before its disk, so a
    /// board that this worker does not know yet may be lost with State: it is
    /// written over itself first, which flushes it, and only then told, answered
    /// or built on.
    async fn read(&self, held: &mut Held) -> Result<(), Unavailable> {
        let mut raw = self.records.board().await?;
        if held.doc.as_ref().is_none_or(|doc| doc.raw != raw) {
            if !raw.is_null() {
                let swap = self.records.swap_board(&raw, &raw).await?;
                if !swap.swapped {
                    raw = swap.current;
                }
            }
            self.adopt(held, raw).await?;
        }
        held.unsure = false;
        Ok(())
    }

    /// Tells what was not told yet, in the order of the changes. `false`: some
    /// of it is left for the next time.
    async fn tell_rest(&self, held: &mut Held) -> bool {
        let Some(stored) = held.doc.as_ref().map(|doc| &doc.stored) else {
            return true;
        };
        let (rev, told) = (stored.board.rev, held.told);
        let untold = stored.changes.iter().filter(|kept| kept.rev > told);
        let mut missed = false;
        for kept in untold {
            let record = match self.record(kept).await {
                Ok(record) => record,
                Err(error) => {
                    let since = held.stuck.get_or_insert_with(Instant::now);
                    if since.elapsed() < STUCK {
                        return false;
                    }
                    tracing::warn!(why = %error.why, rev = kept.rev, "a change is not told");
                    None
                }
            };
            missed = record.is_none();
            if let Some(record) = record {
                self.tell(record.changed);
            }
            held.stuck = None;
            held.told = kept.rev;
        }
        // The next change shows devices that they missed one. After the last
        // there may be none for long, so the board goes in its place.
        if missed || held.told < rev {
            let last = stored.changes.last().filter(|last| last.rev == rev);
            let id = last.map_or_else(|| format!("{NO_CHANGE}{rev}"), |last| last.id.clone());
            self.tell(Changed::whole(&stored.board, id, now_ms()));
        }
        held.told = rev;
        true
    }

    /// Holds what the store has from now on.
    async fn adopt(&self, held: &mut Held, raw: Value) -> Result<(), Unavailable> {
        let first = held.doc.is_none();
        let ours = held.doc.as_ref().map(|doc| doc.stored.clone());
        let (raw, stored) = match (raw, ours) {
            // A store that lost everything, or a new one: the Dashboard stays
            // as it is, and goes there with the next write. The changes it
            // names are not there.
            (Value::Null, ours) => {
                let ours = ours.unwrap_or_else(Stored::of_nothing);
                let changes = Vec::new();
                (Value::Null, Stored { changes, ..ours })
            }
            (raw, ours) => match Stored::read(&raw)? {
                Some(stored) => (raw, stored),
                None => self.mend(&raw, ours).await?,
            },
        };
        if first {
            // What is there may have been written by a worker that did not live
            // to say it.
            let last = stored.changes.last();
            let last = last.map_or(stored.board.rev, |last| last.rev);
            held.told = last.saturating_sub(u64::from(!raw.is_null()));
        }
        self.hold(held, Doc { raw, stored });
        Ok(())
    }

    /// Puts a board that can be read where `broken` is, which is kept beside it:
    /// `ours`, when this worker knows what there was. Its revision is above any
    /// that a device has.
    async fn mend(
        &self,
        broken: &Value,
        ours: Option<Stored>,
    ) -> Result<(Value, Stored), Unavailable> {
        let seen = Stored::of_changes(broken, self.records.changes().await?);
        let stored = match ours {
            // Another worker may have written since: devices have its revision,
            // and its records are there.
            Some(mut ours) => {
                ours.board.rev = seen.board.rev.max(ours.board.rev.saturating_add(1));
                ours.next = ours.next.max(seen.next);
                ours
            }
            None => seen,
        };
        self.records.set_aside(broken).await?;
        let raw = json!(stored);
        let swap = self.records.swap_board(broken, &raw).await?;
        if !swap.stored(&raw) {
            let why = "another worker is mending the board";
            return Err(Unavailable::nothing_done(why));
        }
        tracing::error!(
            views = stored.board.views.len(),
            "The Dashboard was made again of its last changes; what was stored is under cockpit_board/unreadable"
        );
        Ok((raw, stored))
    }

    fn hold(&self, held: &mut Held, doc: Doc) {
        let stored = Arc::new(doc.stored.clone());
        *self.last.write().unwrap_or_else(PoisonError::into_inner) = Some(stored);
        held.doc = Some(doc);
        self.temps.notify_one();
    }

    fn tell(&self, changed: Changed) {
        self.bus.emit(Event {
            function_id: ON_CHANGED_FN,
            event: json!(changed),
            waits: true,
        });
    }

    /// What a change was, if that is still kept.
    async fn record(&self, kept: &Kept) -> Result<Option<Record>, Unavailable> {
        let raw = self.records.change(kept.n).await?;
        let there = serde_json::from_value::<Record>(raw).ok();
        let mut there = there.into_iter().flat_map(Record::each);
        Ok(there.find(|record| record.n == kept.n && record.changed.change_id == kept.id))
    }

    /// Reads the store again, and gives it what it lost.
    pub async fn refresh(&self) -> Result<(), Unavailable> {
        let mut held = self.held.lock().await;
        self.read(&mut held).await?;
        let lost = held.doc.as_ref();
        let lost = lost.filter(|doc| doc.raw.is_null() && !doc.stored.board.views.is_empty());
        if let Some(stored) = lost.map(|doc| doc.stored.clone()) {
            tracing::warn!("State came back empty; the Dashboard is written to it again");
            self.write(&mut held, stored).await?;
        }
        match self.tell_rest(&mut held).await {
            true => Ok(()),
            false => Err(Unavailable::nothing_done("a change cannot be read")),
        }
    }

    // ---- writing ------------------------------------------------------------

    /// What a change starts from.
    async fn current(&self, held: &mut Held) -> Result<Stored, Refusal> {
        if held.unsure || held.doc.is_none() {
            self.read(held).await.map_err(unavailable)?;
            if !self.tell_rest(held).await {
                self.look_again();
            }
        }
        Ok(held
            .doc
            .as_ref()
            .map_or_else(Stored::of_nothing, |doc| doc.stored.clone()))
    }

    /// Writes `next` over what is held. `false`: somebody else wrote first, and
    /// theirs is held now.
    async fn write(&self, held: &mut Held, next: Stored) -> Result<bool, Unavailable> {
        let raw = json!(next);
        let expected = held.doc.as_ref().map_or(&Value::Null, |doc| &doc.raw);
        match self.records.swap_board(expected, &raw).await {
            Ok(swap) if swap.stored(&raw) => {
                self.hold(held, Doc { raw, stored: next });
                Ok(true)
            }
            Ok(swap) => {
                self.adopt(held, swap.current).await?;
                Ok(false)
            }
            Err(error) => {
                if error.perhaps_done {
                    held.unsure = true;
                    self.look_again();
                }
                Err(error)
            }
        }
    }

    /// Makes a change of `stored`, which is held, into the next revision.
    /// `None`: somebody else wrote first.
    async fn commit(
        &self,
        held: &mut Held,
        stored: Stored,
        reduced: Reduced,
        now: u64,
        meant: Meant,
    ) -> Result<Option<Record>, Refusal> {
        let before = &stored.board;
        let mut board = reduced.board;
        board.rev = before.rev + 1;
        keepable(&board, before)?;
        let changed = board.views.iter();
        let changed = changed.filter(|view| before.view(&view.id) != Some(*view));
        let gone = before.views.iter();
        let gone = gone.filter(|view| board.view(&view.id).is_none());
        let skipped = reduced.skipped.into_iter().map(Skipped::from);
        let mut skipped: Vec<_> = skipped.chain(meant.left).collect();
        skipped.sort_by_key(|skipped| skipped.index);
        let mut record = Record {
            n: stored.next,
            changed: Changed {
                rev: board.rev,
                prev_rev: before.rev,
                change_id: meant.id,
                by: meant.by,
                note: meant.note,
                did: None,
                undo: meant.undo_of.is_some(),
                undo_of: meant.undo_of.clone(),
                ops: reduced.ops,
                views: changed.cloned().collect(),
                removed: gone.map(|view| view.id.clone()).collect(),
                order: board.order(),
                at: now,
            },
            skipped,
            back: reduced.undo,
            beside: Vec::new(),
        };
        let did = meant.did.unwrap_or_else(|| {
            let telling = Telling {
                board: &board,
                changes: &[&record],
                titles: &meant.titles,
                to: &record.changed.by,
            };
            deeds::of(&telling, &record)
        });
        record.changed.did = Some(did);
        let kept = self.keep(held, &record).await;
        if !kept.map_err(|error| unavailable(Unavailable::nothing_done(error.why)))? {
            return Ok(None);
        }

        let mut next = stored;
        if let Some(target) = &meant.undo_of {
            next.take_back(target);
        }
        if let Some(device) = meant.brought {
            let view = record.changed.views.first();
            next.brought(device, view.map_or("", |view| &view.id), now);
        }
        next.changes.push(Kept {
            n: record.n,
            id: record.changed.change_id.clone(),
            rev: board.rev,
            undo_of: meant.undo_of,
            undone: false,
            quiet: meant.quiet,
            whose: Whose::of(&record.changed.by),
            asked: meant.asked,
        });
        let most = usize::try_from(KEPT).unwrap_or(usize::MAX);
        next.changes
            .drain(..next.changes.len().saturating_sub(most));
        next.next = next.next.saturating_add(1);
        next.board = board;
        if !self.write(held, next).await.map_err(unavailable)? {
            return Ok(None);
        }
        // What came before it is told before it.
        if held.told == record.changed.prev_rev {
            held.told = record.changed.rev;
            self.tell(record.changed.clone());
        } else if !self.tell_rest(held).await {
            self.look_again();
        }
        Ok(Some(record))
    }

    /// Keeps what a change was. `false`: another worker made one meanwhile, and
    /// its board is read next.
    async fn keep(&self, held: &mut Held, record: &Record) -> Result<bool, Unavailable> {
        let there = self.records.change(record.n).await?;
        let mut record = record.clone();
        // One of this number is of a change that was not made, or of one that
        // this worker has not heard of. The board tells which; while it does
        // not, another worker may be about to name its own, which stays beside
        // this one.
        if there["n"].as_u64().is_some_and(|n| n >= record.n) {
            let raw = self.records.board().await?;
            let same = held
                .doc
                .as_ref()
                .map_or(raw.is_null(), |doc| doc.raw == raw);
            if !same {
                held.unsure = true;
                return Ok(false);
            }
            let others = serde_json::from_value::<Record>(there.clone()).ok();
            let others = others.into_iter().flat_map(Record::each);
            let others = others.filter(|other| other.changed.change_id != record.changed.change_id);
            record.beside = others.take(BESIDE).collect();
        }
        let kept = self
            .records
            .put_change(record.n, &there, &json!(record))
            .await?;
        held.unsure |= !kept;
        Ok(kept)
    }

    /// The first answer of the change `id`, if `by` made it by sending the ops
    /// of which `sent` is the [`print`]. `None`: it is not known.
    pub async fn answered(&self, id: &str, by: &By, sent: &str) -> Result<Option<Answer>, Refusal> {
        let mut held = self.held.lock().await;
        let stored = self.current(&mut held).await?;
        self.repeated(&stored, id.trim(), by, sent).await
    }

    async fn repeated(
        &self,
        stored: &Stored,
        id: &str,
        by: &By,
        sent: &str,
    ) -> Result<Option<Answer>, Refusal> {
        let Some(kept) = stored.change(id) else {
            return Ok(None);
        };
        if !kept.is(by, sent) {
            return Err(bad_op(format!(
                "the change_id \"{id}\" was used for another change. Give each change its own, or leave it out"
            )));
        }
        self.again(kept, &stored.board).await.map(Some)
    }

    /// Puts ops on the board. Asked again with the same id, answers as it did.
    pub async fn apply(&self, asked: Asked, kinds: &Kinds) -> Result<Answer, Refusal> {
        if asked.ops.is_empty() {
            return Err(bad_op("ops is empty: there is nothing to do"));
        }
        if asked.ops.len() > MAX_OPS {
            let message = format!("{} ops in one call; {MAX_OPS} is the most", asked.ops.len());
            return Err(Refusal::new(LIMIT, message));
        }
        shallow(&asked.ops)?;
        let id = match asked.change_id {
            Some(id) => exactly(id, "change_id", MAX_CHANGE_ID)?,
            None => new_change_id(),
        };
        if id.starts_with(NO_CHANGE) {
            return Err(bad_op(format!(
                "a change_id does not begin with \"{NO_CHANGE}\". Give the change another, or leave it out"
            )));
        }
        let note = asked.note.map(|note| words::line(&note, MAX_NOTE));
        let note = note.filter(|note| !note.is_empty());

        let mut held = self.held.lock().await;
        for _ in 0..TRIES {
            let stored = self.current(&mut held).await?;
            let repeated = self.repeated(&stored, &id, &asked.by, &asked.sent);
            if let Some(answer) = repeated.await? {
                return Ok(answer);
            }
            let now = now_ms();
            if !due(&stored.board, now).is_empty() {
                self.sweep(&mut held, now).await?;
                continue;
            }
            if let Some(rev) = asked.if_rev.filter(|rev| *rev != stored.board.rev) {
                let message = format!(
                    "The Dashboard is at revision {}, not {rev}: somebody changed it. Look at it again",
                    stored.board.rev
                );
                return Err(Refusal::new(STALE, message));
            }
            let how = Putting {
                strict: asked.strict,
                undo: false,
                now,
                by: &asked.by,
                device: asked.device.as_deref(),
                kinds,
                new_id: &mut new_id,
            };
            let reduced = reduce(&stored.board, &asked.ops, how).map_err(|refused| {
                let message = format!("ops[{}]: {}", refused.index, refused.why.message);
                Refusal::new(refused.why.code, message)
            })?;
            if reduced.ops.is_empty() {
                let mut answer = Answer::nothing(&stored.board, id, reduced.skipped);
                answer.change.did = Some(deeds::NOTHING.to_string());
                return Ok(answer);
            }
            let meant = Meant {
                id: id.clone(),
                by: asked.by.clone(),
                note: note.clone(),
                undo_of: None,
                did: None,
                titles: asked.titles.clone(),
                quiet: false,
                brought: None,
                asked: Some(asked.sent.clone()),
                left: Vec::new(),
            };
            let done = self.commit(&mut held, stored, reduced, now, meant).await?;
            if let Some(record) = done {
                return Ok(record.answer());
            }
        }
        Err(crowded())
    }

    /// The first answer of a change that was made already.
    async fn again(&self, kept: &Kept, board: &Board) -> Result<Answer, Refusal> {
        let record = self.record(kept).await.map_err(unavailable)?;
        Ok(match record {
            Some(record) => record.answer(),
            // Its record is gone, but it was made: whoever asks reads the
            // board, as its `rev` is not the one it had.
            None => Answer::nothing(board, kept.id.clone(), Vec::new()),
        })
    }

    /// Takes a change back: the one with the id `target`, else the last one of
    /// the chat or the device that asks, and never somebody else's. Taking an
    /// undo back does the change again. What a later change set stays as that one
    /// left it, and an undo that would do nothing is refused, with an earlier
    /// change of who asks that can still be taken back.
    pub async fn undo(
        &self,
        target: Option<String>,
        by: By,
        titles: &Titles,
    ) -> Result<Answer, Refusal> {
        let mut held = self.held.lock().await;
        for _ in 0..TRIES {
            let stored = self.current(&mut held).await?;
            let kept = match &target {
                Some(id) => stored.change(id.trim()).ok_or_else(|| {
                    nothing_to_undo(&format!(
                        "there is no change \"{id}\" to undo: the last {KEPT} are kept"
                    ))
                })?,
                None => match stored.last_of(Whose::of(&by).as_ref()) {
                    Some(own) => own,
                    None => return Err(self.none_is_own(&stored, &by, titles).await),
                },
            };
            if kept.undone {
                let back = stored.changes.iter().rev();
                let mut back = back.filter(|by| by.undo_of.as_ref() == Some(&kept.id));
                return match back.next() {
                    Some(back) => self.again(back, &stored.board).await,
                    None => Err(nothing_to_undo("that change was taken back already")),
                };
            }
            let now = now_ms();
            if !due(&stored.board, now).is_empty() {
                self.sweep(&mut held, now).await?;
                continue;
            }
            let id = kept.id.clone();
            let since = self.since(&stored, kept.n).await?;
            let TakenBack { reduced, left, .. } = stored.taken_back(&since, &by, now)?;
            let changes: Vec<_> = since.iter().map(|(_, record)| record).collect();
            let telling = Telling {
                board: &reduced.board,
                changes: &changes,
                titles,
                to: &by,
            };
            let left = left.into_iter().filter_map(|left| {
                let later = changes.iter().find(|record| record.n == left.by)?;
                let why = telling.why(later, &left.op);
                Some((left.index, later.changed.by.clone(), why))
            });
            let left: Vec<_> = left.collect();
            if reduced.ops.is_empty() {
                // It holds: when what is in its way is gone, it can be undone.
                let why: Vec<_> = left.into_iter().map(|(.., why)| why).collect();
                let refusal = refused(&why, reduced.skipped);
                return Err(self
                    .with_earlier(refusal, &stored, since, &by, titles)
                    .await);
            }
            let left = left.into_iter().map(|(index, by, why)| {
                let why = nothing_to_undo(&stays(&[why]));
                Skipped {
                    by: Some(by),
                    ..Refused { index, why }.into()
                }
            });
            let left: Vec<_> = left.collect();
            let whole = left.is_empty() && reduced.skipped.is_empty();
            let did = changes
                .first()
                .and_then(|record| record.changed.did.as_deref());
            let meant = Meant {
                id: new_change_id(),
                by: by.clone(),
                note: None,
                undo_of: Some(id),
                did: Some(deeds::undid(did, whole)),
                titles: titles.clone(),
                quiet: false,
                brought: None,
                asked: None,
                left,
            };
            let done = self.commit(&mut held, stored, reduced, now, meant).await?;
            if let Some(record) = done {
                return Ok(record.answer());
            }
        }
        Err(crowded())
    }

    /// `refusal`, of taking the first of `since` back, and the last change of
    /// `by` before that one that can still be: it is named and never done, as
    /// who asks may mean another.
    async fn with_earlier(
        &self,
        refusal: Refusal,
        stored: &Stored,
        mut since: Vec<(&Kept, Record)>,
        by: &By,
        titles: &Titles,
    ) -> Refusal {
        let (Some(own), Some(target)) = (Whose::of(by), since.first().map(|(kept, _)| kept.n))
        else {
            return refusal;
        };
        let mut between = false;
        for kept in stored.changes.iter().rev().filter(|kept| kept.n < target) {
            let Ok(Some(record)) = self.record(kept).await else {
                return refusal;
            };
            since.insert(0, (kept, record));
            if !kept.holds_for(&own) {
                continue;
            }
            let Ok(taken) = stored.taken_back(&since, by, now_ms()) else {
                continue;
            };
            // One that nobody would see is no way out.
            if taken.reduced.board.views == stored.board.views {
                between = true;
                continue;
            }
            let changes: Vec<_> = since.iter().map(|(_, record)| record).collect();
            let telling = Telling {
                board: &stored.board,
                changes: &changes,
                titles,
                to: by,
            };
            let done = taken.done.iter().map(|(at, back)| (*at, back));
            let what = telling.what(changes[0], done);
            let which = match between {
                true => "An earlier change of yours",
                false => "Your change before that",
            };
            return Refusal {
                message: format!(
                    "{}. {which}, {what}, can still be taken back.",
                    refusal.message
                ),
                data: beside("earlier", &changes[0].changed),
                ..refusal
            };
        }
        refusal
    }

    /// The changes from the `n`th on, each with its record.
    async fn since<'a>(
        &self,
        stored: &'a Stored,
        n: u64,
    ) -> Result<Vec<(&'a Kept, Record)>, Refusal> {
        let mut since = Vec::new();
        for kept in stored.changes.iter().filter(|kept| kept.n >= n) {
            let record = self.record(kept).await.map_err(unavailable)?;
            let record = record.ok_or_else(|| {
                nothing_to_undo(
                    "what that change was, or one after it, is no longer kept, so it cannot be undone",
                )
            })?;
            since.push((kept, record));
        }
        Ok(since)
    }

    /// Why an undo without a change's id does nothing. It names the last change
    /// there is, so that taking back somebody else's is said on purpose.
    async fn none_is_own(&self, stored: &Stored, by: &By, titles: &Titles) -> Refusal {
        let Some(last) = stored.last_asked() else {
            return nothing_to_undo(
                "there is nothing to undo: no change of the Dashboard is left that was not undone",
            );
        };
        let why = match Whose::of(by) {
            Some(_) => "none of the changes left to undo is yours",
            None => {
                "nobody can tell which changes are yours, as this call says no chat and no device: give session_id, or the change.id that cockpit::dashboard::apply answered"
            }
        };
        let Some(record) = self.record(last).await.ok().flatten() else {
            return nothing_to_undo(why);
        };
        let telling = Telling {
            board: &stored.board,
            changes: &[&record],
            titles,
            to: by,
        };
        let what = match &record.changed.note {
            Some(note) => format!("\"{note}\""),
            None => telling.what(&record, record.back.iter().rev().enumerate()),
        };
        let who = telling.who(&record.changed.by);
        let ago = ago(now_ms().saturating_sub(record.changed.at));
        Refusal {
            data: beside("last", &record.changed),
            ..nothing_to_undo(&format!(
                "{why}. The last change of the Dashboard is {what}, by {who}, {ago}"
            ))
        }
    }

    /// Brings a device's layout of before, once: the view the device opens, one
    /// it shows if there is any, and the board.
    pub async fn import(
        &self,
        device: Device,
        items: &[Value],
        saved: bool,
        by: By,
    ) -> Result<(String, Board), Refusal> {
        let op = [json!({ "op": "add_view", "items": items })];
        shallow(&op)?;
        let form = device.form.clone();
        let form = form.as_deref();
        let device = DeviceName::from(device);
        let mut held = self.held.lock().await;
        for _ in 0..TRIES {
            let stored = self.current(&mut held).await?;
            let board = &stored.board;
            let first = board.first_on(form);
            if let (Some(first), Some(brought)) = (first, stored.devices.get(&device.id)) {
                let own = board.view(&brought.view);
                let view = own.filter(|view| view.shows_on(form)).unwrap_or(first);
                return Ok((view.id.clone(), stored.board));
            }
            let name = match first {
                None => "Today".to_string(),
                Some(_) => words::line(&device.name, MAX_NAME),
            };
            let now = now_ms();
            let how = Putting {
                strict: false,
                undo: false,
                now,
                by: &by,
                device: None,
                kinds: &Kinds::default(),
                new_id: &mut new_id,
            };
            let mut op = op.clone();
            op[0]["name"] = json!(name);
            let reduced = reduce(board, &op, how).map_err(|refused| refused.why)?;
            let added = reduced
                .board
                .views
                .last()
                .filter(|_| !reduced.ops.is_empty());
            // A layout without widgets is nothing to bring, unless it is the
            // first: the Dashboard is then as empty as the device had it.
            let brings = saved && added.is_none_or(|added| !added.items.is_empty());
            let same = |view: &&View| {
                let same = |added: &View| alike(&view.items, &added.items);
                view.shows_on(form) && added.is_some_and(same)
            };
            let there = match first {
                Some(_) if brings => board.views.iter().find(same),
                first => first,
            };
            if let Some(there) = there {
                let view = there.id.clone();
                let mut next = stored;
                next.brought(device.clone(), &view, now);
                let board = next.board.clone();
                match self.write(&mut held, next).await.map_err(unavailable)? {
                    true => return Ok((view, board)),
                    false => continue,
                }
            }
            if let Some(refused) = reduced.skipped.into_iter().next() {
                return Err(refused.why);
            }
            let reduced = Reduced {
                skipped: Vec::new(),
                ..reduced
            };
            let meant = Meant {
                brought: Some(device.clone()),
                ..Meant::quietly(by.clone())
            };
            let done = self.commit(&mut held, stored, reduced, now, meant).await?;
            if done.is_some() {
                let stored = self.current(&mut held).await?;
                let view = stored.devices.get(&device.id);
                let view = view.map(|brought| brought.view.clone());
                return Ok((view.unwrap_or_default(), stored.board));
            }
        }
        Err(crowded())
    }

    // ---- temporary views ----------------------------------------------------

    /// How long to sleep until a temporary view's time comes.
    fn next_expiry(&self, now: u64) -> Duration {
        let last = self.last();
        let views = last.iter().flat_map(|stored| &stored.board.views);
        let next = views
            .filter_map(|view| Some(view.temp.as_ref()?.until))
            .min();
        next.map_or(LONGEST, |until| {
            Duration::from_millis(until.saturating_sub(now)).min(LONGEST)
        })
    }

    /// Takes off the temporary views whose time came.
    async fn expire(&self, now: u64) -> Result<(), Refusal> {
        if self
            .last()
            .is_none_or(|last| due(&last.board, now).is_empty())
        {
            return Ok(());
        }
        let mut held = self.held.lock().await;
        for _ in 0..TRIES {
            let stored = self.current(&mut held).await?;
            if due(&stored.board, now).is_empty() || self.sweep(&mut held, now).await? {
                return Ok(());
            }
        }
        Err(crowded())
    }

    /// Does it on what is held. `false`: somebody else wrote first.
    async fn sweep(&self, held: &mut Held, now: u64) -> Result<bool, Refusal> {
        let stored = self.current(held).await?;
        let by = By {
            kind: Who::Worker,
            device: None,
            session_id: None,
            harness: None,
        };
        let how = Putting {
            strict: false,
            undo: false,
            now,
            by: &by,
            device: None,
            kinds: &Kinds::default(),
            new_id: &mut new_id,
        };
        let ops = due(&stored.board, now);
        let reduced = reduce(&stored.board, &ops, how).map_err(|refused| refused.why)?;
        let meant = Meant::quietly(by.clone());
        let done = self.commit(held, stored, reduced, now, meant).await?;
        Ok(done.is_some())
    }
}

/// What takes off the temporary views whose time came.
fn due(board: &Board, now: u64) -> Vec<Value> {
    let due = board.views.iter().filter(|view| {
        let temp = view.temp.as_ref();
        temp.is_some_and(|temp| temp.until <= now)
    });
    due.map(|view| json!({ "op": "remove_view", "view": view.id }))
        .collect()
}

fn crowded() -> Refusal {
    let why = "somebody else keeps changing it";
    unavailable(Unavailable::nothing_done(why))
}

/// Whether two views show the same: kinds, sizes and settings, in order.
fn alike(a: &[Item], b: &[Item]) -> bool {
    let empty = Map::new();
    let of = |item: &Item| item.params.clone().unwrap_or_else(|| empty.clone());
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.kind == b.kind && a.size == b.size && of(a) == of(b))
}

impl Stored {
    fn change(&self, id: &str) -> Option<&Kept> {
        self.changes.iter().rev().find(|kept| kept.id == id)
    }

    /// The last change that "undo that" can mean, whoever says it.
    fn last_asked(&self) -> Option<&Kept> {
        self.changes.iter().rev().find(|kept| kept.holds())
    }

    /// The last one that is `whose` own.
    fn last_of(&self, whose: Option<&Whose>) -> Option<&Kept> {
        let own = whose?;
        self.changes.iter().rev().find(|kept| kept.holds_for(own))
    }

    /// What there is when the first of `since`, the changes from it on, is taken
    /// back.
    fn taken_back(
        &self,
        since: &[(&Kept, Record)],
        by: &By,
        now: u64,
    ) -> Result<TakenBack, Refusal> {
        let Undoing {
            ops: mut done,
            left,
        } = self.undoing(since);
        let ops: Vec<_> = done.iter().map(|(_, op)| op.clone()).collect();
        let how = Putting {
            strict: false,
            undo: true,
            now,
            by,
            device: None,
            kinds: &Kinds::default(),
            new_id: &mut new_id,
        };
        let mut reduced = reduce(&self.board, &ops, how).map_err(|refused| refused.why)?;
        for refused in &mut reduced.skipped {
            refused.index = done[refused.index].0;
            // The reducer's words are of what an op asked for: here, an id.
            let gone = match refused.why.code {
                UNKNOWN_VIEW => "its view is not on the Dashboard any more",
                UNKNOWN_WIDGET => "that widget is not on the Dashboard any more",
                _ => continue,
            };
            refused.why.message = gone.to_string();
        }
        done.retain(|(at, _)| reduced.skipped.iter().all(|refused| refused.index != *at));
        Ok(TakenBack {
            reduced,
            done,
            left,
        })
    }

    /// What takes back the first of `since`, the changes from it on.
    fn undoing(&self, since: &[(&Kept, Record)]) -> Undoing {
        let n = |id: &String| self.change(id).map(|kept| kept.n);
        let past = since.iter().map(|(kept, record)| Past {
            n: kept.n,
            ops: &record.changed.ops,
            back: &record.back,
            undo_of: kept.undo_of.as_ref().and_then(n),
        });
        undoing(&self.board, &past.collect::<Vec<_>>())
    }

    /// `target` holds no more. If it had taken another back, that one holds
    /// again, and what that one had taken back does not.
    fn take_back(&mut self, target: &str) {
        let (mut next, mut undone) = (Some(target.to_string()), true);
        while let Some(id) = next.take() {
            if let Some(kept) = self.changes.iter_mut().rev().find(|kept| kept.id == id) {
                kept.undone = undone;
                next = kept.undo_of.clone();
                undone = !undone;
            }
        }
    }

    fn brought(&mut self, device: DeviceName, view: &str, at: u64) {
        let brought = Brought {
            name: device.name,
            view: view.to_string(),
            at,
        };
        self.devices.insert(device.id, brought);
        while self.devices.len() > MAX_DEVICES {
            let oldest = self.devices.iter().min_by_key(|(_, brought)| brought.at);
            let Some(oldest) = oldest.map(|(id, _)| id.clone()) else {
                return;
            };
            self.devices.remove(&oldest);
        }
    }
}
