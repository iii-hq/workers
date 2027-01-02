//! Keeps the side bar: one change at a time, on disk before anybody hears of it.
//!
//! All of it is one record of State, which a compare-and-set writes whole. A
//! change is made or it is not, wherever this worker, State or the engine stops:
//! there is nothing in between.
//!
//! The newest change is always told, at the latest at the next start. Those before
//! it mostly are: each goes to the engine before the next one is written. But when
//! the engine does not take one and another follows, only that other is told, and
//! one that the engine took as the worker was killed may not get to who observes.
//! An event has the whole list, so nobody is left with an old one. A note beside
//! the list says which change was told last, so that a start with nothing to tell
//! tells nothing.

use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{Mutex, Notify};

use crate::dashboard::bus::{Bus, Outgoing};
use crate::dashboard::deeds::{NOTHING, undid};
use crate::dashboard::keeper::{Whose, now_ms};
use crate::dashboard::model::{By, DeviceName};
use crate::dashboard::records::{Records, SIDEBAR, SIDEBAR_TOLD, SIDEBAR_UNREADABLE, Unavailable};
use crate::dashboard::refusal::{
    LIMIT, NO_SIDEBAR, NOTHING_TO_UNDO, Refusal, STALE, STATE_UNAVAILABLE, STAYS, bad_op,
};
use crate::dashboard::words::{ago, line, unquoted};
use crate::sidebar::list::{
    Bringing, Change, Done, How, KEPT, List, Made, Skipped, Step, TakenBack,
};
use crate::sidebar::said::by_whom;
use crate::sidebar::{Answer, Changed, Imported, ON_CHANGED_FN};

/// How often a change is made again on what somebody else wrote meanwhile.
const TRIES: usize = 5;
/// After State did not answer, or the engine did not take an event.
const RETRY: Duration = Duration::from_secs(5);
/// For an event to be out. Its observers are not waited for.
const DELIVERY: Duration = Duration::from_secs(2);
/// A change is noted as told once its observers had the time to hear it. A
/// worker that dies before tells it again, with the same revision.
const HEARD: Duration = Duration::from_secs(5);
/// Characters in a change's id, and in its note.
const MAX_CHANGE_ID: usize = 64;
const MAX_NOTE: usize = 200;
/// Reasons in a refusal.
const WHYS: usize = 3;

/// Who asks for a change.
#[derive(Debug, Clone)]
pub struct Asking {
    pub by: By,
    /// Whose "undo that" means it: a chat, or a device by each name that it is
    /// known by, the best first.
    pub own: Vec<Whose>,
}

/// Some ops, and how they are asked for.
pub struct Asked<Steps> {
    pub asking: Asking,
    /// The ops with the keys of what they name, for the list as it is.
    pub steps: Steps,
    /// The print of the ops as they were sent: a repeat is known by it.
    pub sent: String,
    pub change_id: Option<String>,
    pub note: Option<String>,
    pub if_rev: Option<u64>,
    /// As [`How::by_itself`].
    pub by_itself: bool,
}

/// What is stored, and as what: a compare-and-set names it whole.
struct Doc {
    raw: Value,
    list: Option<List>,
}

#[derive(Default)]
struct Held {
    /// As it is on State's disk, by what was read or written last. `None`: never
    /// read.
    doc: Option<Doc>,
    /// What is stored may be newer: a write whose answer did not come.
    unsure: bool,
    /// The revision that observers heard of last.
    told: u64,
}

pub struct SideBar {
    bus: Arc<dyn Bus>,
    records: Records,
    /// One change at a time.
    held: Mutex<Held>,
    /// What reads answer, State being there or not. `None`: never read.
    last: RwLock<Option<Option<Arc<List>>>>,
    /// Read the store again.
    look_again: Notify,
    /// A change was asked for: there may be something to note, or to tell.
    asked: Notify,
}

/// Nothing was asked of State yet but what there is.
fn unavailable(Unavailable { why, .. }: Unavailable) -> Refusal {
    let message = format!("the side bar cannot be read or changed now: {why}. Nothing was changed");
    Refusal::new(STATE_UNAVAILABLE, message)
}

/// The change was sent to State. `again` says how to ask for it without having it
/// done twice.
fn unwritten(error: Unavailable, again: &str) -> Refusal {
    if !error.perhaps_done {
        return unavailable(error);
    }
    let message = format!(
        "nobody knows whether the side bar was changed: {}. {again}, or read cockpit::sidebar::get first",
        error.why
    );
    Refusal::new(STATE_UNAVAILABLE, message)
}

fn crowded() -> Refusal {
    unavailable(Unavailable::nothing_done("others change it all the time"))
}

fn none() -> Refusal {
    Refusal::new(
        NO_SIDEBAR,
        "no device has brought its side bar to this engine yet, so there is nothing to change. An iii app that knows this \
         list brings its own when it opens, and an older one doesn't: update the app and open it on this engine first",
    )
}

fn nothing_to_undo(message: impl Into<String>) -> Refusal {
    Refusal::new(NOTHING_TO_UNDO, message)
}

fn new_change_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A change's id as somebody gives it: a line, as it is.
fn change_id(id: &str) -> Result<String, Refusal> {
    let id = id.trim();
    let fits = !id.is_empty() && id.chars().count() <= MAX_CHANGE_ID;
    match fits && !id.chars().any(char::is_control) {
        true => Ok(id.to_string()),
        false => Err(bad_op(format!(
            "change_id is a line of 1 to {MAX_CHANGE_ID} characters"
        ))),
    }
}

impl SideBar {
    pub fn new(bus: Arc<dyn Bus>) -> Arc<Self> {
        Arc::new(Self {
            records: Records::new(bus.clone()),
            bus,
            held: Mutex::default(),
            last: RwLock::default(),
            look_again: Notify::new(),
            asked: Notify::new(),
        })
    }

    /// Reads the list as soon as State is there, and again whenever
    /// [`SideBar::look_again`] is called, and notes what was told. Does not end.
    pub async fn tend(&self) {
        let mut reading = true;
        let mut noted = None;
        loop {
            if reading {
                reading = match self.refresh().await {
                    Ok(()) => false,
                    Err(error) => {
                        tracing::debug!(why = %error.why, "no side bar from State yet");
                        true
                    }
                };
            }
            let (told, all) = {
                let mut held = self.held.lock().await;
                let all = self.tell_rest(&mut held).await;
                (held.told, all)
            };
            let again = reading || !all;
            let behind = !again && told > 0 && noted != Some(told);
            let wait = match (again, behind) {
                (true, _) => RETRY,
                (_, true) => HEARD,
                _ => Duration::MAX,
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {
                    if behind {
                        match self.note(told).await {
                            Ok(()) => noted = Some(told),
                            Err(error) => tracing::debug!(why = %error.why, "what was told is not noted yet"),
                        }
                    }
                }
                () = self.look_again.notified() => reading = true,
                () = self.asked.notified() => {}
            }
        }
    }

    /// The store may have changed: a worker came or went.
    pub fn look_again(&self) {
        self.look_again.notify_one();
    }

    // ---- reading ------------------------------------------------------------

    /// The list, as far as this worker knows; `None` while no device brought
    /// one. Without State, the last it was; a refusal when it never read it.
    pub async fn list(&self) -> Result<Option<Arc<List>>, Refusal> {
        if let Some(last) = self.last() {
            return Ok(last);
        }
        let mut held = self.held.lock().await;
        if held.doc.is_none() {
            self.read(&mut held).await.map_err(unavailable)?;
        }
        drop(held);
        Ok(self.last().flatten())
    }

    fn last(&self) -> Option<Option<Arc<List>>> {
        let last = self.last.read().unwrap_or_else(PoisonError::into_inner);
        last.clone()
    }

    fn hold(&self, held: &mut Held, doc: Doc) {
        let list = doc.list.clone().map(Arc::new);
        *self.last.write().unwrap_or_else(PoisonError::into_inner) = Some(list);
        held.doc = Some(doc);
    }

    /// Holds what the store has. State changes its memory before its disk, so a
    /// list that this worker does not know yet may be lost with State: it is
    /// written over itself first, which flushes it, and only then told, answered
    /// or built on.
    async fn read(&self, held: &mut Held) -> Result<(), Unavailable> {
        let mut raw = self.records.get(SIDEBAR).await?;
        if held.doc.as_ref().is_none_or(|doc| doc.raw != raw) {
            if !raw.is_null() {
                let swap = self.records.swap(SIDEBAR, &raw, &raw).await?;
                if !swap.swapped {
                    raw = swap.current;
                }
            }
            self.adopt(held, raw).await?;
        }
        held.unsure = false;
        Ok(())
    }

    /// Holds what the store has from now on, and tells of it what was not told.
    async fn adopt(&self, held: &mut Held, raw: Value) -> Result<(), Unavailable> {
        let first = held.doc.is_none();
        let ours = held.doc.as_ref().and_then(|doc| doc.list.clone());
        let (raw, list) = match raw {
            // A store that lost everything: the bar stays as it is, and goes
            // there with the next write.
            Value::Null => (Value::Null, ours),
            raw => self.parsed(raw, ours).await?,
        };
        if first {
            // What is there may have been written by a worker that did not live
            // to say it.
            let noted = self.records.get(SIDEBAR_TOLD).await?;
            held.told = noted["rev"].as_u64().unwrap_or_default();
        }
        self.hold(held, Doc { raw, list });
        self.tell_rest(held).await;
        Ok(())
    }

    /// The list that `raw` is. One that cannot be read is put aside, and what
    /// can be read of it, or `ours`, is written in its place.
    async fn parsed(
        &self,
        raw: Value,
        ours: Option<List>,
    ) -> Result<(Value, Option<List>), Unavailable> {
        if List::is_newer(&raw) {
            let why = "a newer cockpit worker wrote it: update this one";
            return Err(Unavailable::nothing_done(why));
        }
        if let Some(list) = List::read(&raw) {
            return Ok((raw, Some(list)));
        }
        let there = self.records.get(SIDEBAR_UNREADABLE).await?;
        let aside = self.records.swap(SIDEBAR_UNREADABLE, &there, &raw).await?;
        let list = ours.or_else(|| List::of_parts(&raw, new_change_id()));
        let mended = list.as_ref().map_or(Value::Null, List::to_raw);
        let swap = self.records.swap(SIDEBAR, &raw, &mended).await?;
        if !aside.stored(&raw) || !swap.stored(&mended) {
            let why = "another worker is mending it";
            return Err(Unavailable::nothing_done(why));
        }
        tracing::error!(
            "the side bar was made again of what can be read of it; what was stored is under cockpit_sidebar/unreadable"
        );
        Ok((mended, list))
    }

    /// Tells the newest change, if it was not, and waits until it is out. Older
    /// ones that were not told are left: a device takes the list whole.
    /// `false`: the engine did not take it, and [`SideBar::tend`] tries again.
    async fn tell_rest(&self, held: &mut Held) -> bool {
        let list = held.doc.as_ref().and_then(|doc| doc.list.as_ref());
        let Some(list) = list.filter(|list| list.rev > held.told) else {
            return true;
        };
        if let Some(change) = list.newest() {
            let changed = json!(Changed {
                rev: list.rev,
                items: list.items.clone(),
                change: change.done.clone(),
            });
            let told = Outgoing::new(ON_CHANGED_FN, changed, DELIVERY);
            if let Err(error) = self.bus.call(told).await {
                tracing::debug!(%error, "a change of the side bar is not told yet");
                return false;
            }
        }
        held.told = list.rev;
        true
    }

    /// Notes that observers heard of the revision `rev`.
    async fn note(&self, rev: u64) -> Result<(), Unavailable> {
        let there = self.records.get(SIDEBAR_TOLD).await?;
        let noted = json!({ "rev": rev });
        if there != noted {
            self.records.swap(SIDEBAR_TOLD, &there, &noted).await?;
        }
        Ok(())
    }

    /// Reads the store again, and gives it what it lost.
    pub async fn refresh(&self) -> Result<(), Unavailable> {
        let mut held = self.held.lock().await;
        self.read(&mut held).await?;
        let doc = held.doc.as_ref();
        let lost = doc
            .filter(|doc| doc.raw.is_null())
            .map(|doc| doc.list.clone());
        if let Some(list) = lost.flatten() {
            tracing::warn!("State came back empty; the side bar is written to it again");
            self.write(&mut held, list).await?;
        }
        Ok(())
    }

    // ---- writing ------------------------------------------------------------

    /// What a change starts from.
    async fn current(&self, held: &mut Held) -> Result<Option<List>, Refusal> {
        if held.unsure || held.doc.is_none() {
            self.read(held).await.map_err(unavailable)?;
        }
        Ok(held.doc.as_ref().and_then(|doc| doc.list.clone()))
    }

    /// Writes `next` over what is held. `false`: somebody else wrote first, and
    /// theirs is held now.
    async fn write(&self, held: &mut Held, next: List) -> Result<bool, Unavailable> {
        let raw = next.to_raw();
        let expected = held.doc.as_ref().map_or(&Value::Null, |doc| &doc.raw);
        match self.records.swap(SIDEBAR, expected, &raw).await {
            Ok(swap) if swap.stored(&raw) => {
                let list = Some(next);
                self.hold(held, Doc { raw, list });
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

    /// Changes the list into what `make` makes of it, which is `None` while no
    /// device brought one, and tells it.
    async fn change<T>(
        &self,
        make: impl Fn(Option<&List>) -> Result<Next<T>, Refusal>,
    ) -> Result<T, Refusal> {
        self.asked.notify_one();
        let mut held = self.held.lock().await;
        for _ in 0..TRIES {
            let list = self.current(&mut held).await?;
            self.tell_rest(&mut held).await;
            let (next, answer, again) = match make(list.as_ref())? {
                Next::Same(answer) => return Ok(answer),
                Next::List(next, answer, again) => (next, answer, again),
            };
            let written = self.write(&mut held, next).await;
            if written.map_err(|error| unwritten(error, &again))? {
                self.tell_rest(&mut held).await;
                return Ok(answer);
            }
        }
        Err(crowded())
    }

    /// Puts ops on the bar. Asked again with the same id, it does nothing, and
    /// answers the change that it made then and the bar as it is now.
    pub async fn apply<Steps>(&self, asked: Asked<Steps>) -> Result<Answer, Refusal>
    where
        Steps: Fn(&List) -> Result<Vec<Step>, Refusal>,
    {
        let Asking { by, own } = &asked.asking;
        let id = match &asked.change_id {
            Some(id) => change_id(id)?,
            None => new_change_id(),
        };
        let note = asked.note.as_ref().map(|note| line(note, MAX_NOTE));
        let note = note.filter(|note| !note.is_empty());
        self.change(|list| {
            let list = list.ok_or_else(none)?;
            if let Some(change) = list.change(&id) {
                if change.is(by, &asked.sent) {
                    return Ok(Next::Same(Answer::of(list, change)));
                }
                return Err(bad_op(format!(
                    "the change_id \"{id}\" was used for another change. Give each change its own, or leave it out"
                )));
            }
            if let Some(rev) = asked.if_rev.filter(|rev| *rev != list.rev) {
                let message = format!(
                    "the side bar is at revision {}, not {rev}: somebody changed it. Read cockpit::sidebar::get again",
                    list.rev
                );
                return Err(Refusal::new(STALE, message));
            }
            let steps = (asked.steps)(list)?;
            let now = now_ms();
            let how = How {
                by,
                by_itself: asked.by_itself,
                now,
            };
            let (draft, skipped) = list.arranged(&steps, &how)?;
            let made = Made {
                id: id.clone(),
                did: None,
                by: by.clone(),
                at: now,
                note: note.clone(),
                undo_of: None,
                skipped,
                asked: Some(asked.sent.clone()),
                whose: own.first().cloned(),
                quiet: false,
            };
            if !list.differs(&draft) {
                return Ok(Next::Same(Answer::nothing(list, made)));
            }
            let again = format!(
                "Send the same call again with the change_id \"{id}\", which is not done twice"
            );
            Ok(Next::made(list.clone().with(draft, made), again))
        })
        .await
    }

    /// Takes a change back: the one with the id `target`, else the last one of
    /// the chat or the device that asks, and never somebody else's. What
    /// somebody changed since stays as they left it. Taking an undo back does
    /// the change again.
    pub async fn undo(
        &self,
        target: Option<&str>,
        Asking { by, own }: Asking,
    ) -> Result<Answer, Refusal> {
        self.change(|list| {
            let list = list.ok_or_else(none)?;
            let change = match target.map(str::trim) {
                Some(id) => list.change(id).ok_or_else(|| {
                    nothing_to_undo(format!(
                        "there is no change \"{}\" to undo: the last {KEPT} are kept",
                        unquoted(id, MAX_CHANGE_ID)
                    ))
                })?,
                None => list
                    .last_of(Some(&own))
                    .ok_or_else(|| none_is_own(list, &own))?,
            };
            if change.is_undone() {
                return match list.undo_of(change) {
                    Some(back) => Ok(Next::Same(Answer::of(list, back))),
                    None => Err(nothing_to_undo("that change was taken back already")),
                };
            }
            if change.is_the_first() {
                return Err(nothing_to_undo(
                    "that change made the side bar itself, and there is none before it to go back to. Take off what is not wanted",
                ));
            }
            let TakenBack { draft, left } = list.taken_back(change, &by, &own);
            if !list.differs(&draft) {
                return Err(nothing_left(list, change, &left, &by, &own));
            }
            let made = Made {
                id: new_change_id(),
                did: Some(undid(Some(&change.done.did), left.is_empty())),
                by: by.clone(),
                at: now_ms(),
                note: None,
                undo_of: Some(change.done.id.clone()),
                skipped: left,
                asked: None,
                whose: own.first().cloned(),
                quiet: false,
            };
            let again = format!(
                "Undo it again with the change_id \"{}\", which is not taken back twice",
                change.done.id
            );
            Ok(Next::made(list.clone().with(draft, made), again))
        })
        .await
    }

    /// Takes the bar of a device, once: the first there is makes the list, and
    /// each other adds to its end what the list lacks. `unread`: what is no item.
    pub async fn import(
        &self,
        device: DeviceName,
        bringing: &[Bringing],
        unread: &[Skipped],
        Asking { by, own }: Asking,
    ) -> Result<Imported, Refusal> {
        self.change(|list| {
            if let Some(list) = list.filter(|list| list.knows(&device.id)) {
                return Ok(Next::Same(Imported::of(list, Vec::new())));
            }
            let again = || "Send the same call again: a device brings its bar once".to_string();
            let now = now_ms();
            let made = Made {
                id: new_change_id(),
                did: None,
                by: by.clone(),
                at: now,
                note: None,
                undo_of: None,
                skipped: unread.to_vec(),
                asked: None,
                whose: own.first().cloned(),
                quiet: true,
            };
            let mut next = match list {
                None => {
                    let did = format!("Brought the side bar of {}", by_whom(&by, false));
                    let did = Some(did);
                    List::first(bringing, Made { did, ..made })
                }
                Some(list) => {
                    let (draft, skipped) = list.joined(bringing);
                    let mut made = made;
                    made.skipped.extend(skipped);
                    made.skipped.sort_by_key(|one| one.index);
                    if !list.differs(&draft) {
                        // Only that it came is written, which is no change.
                        let mut next = list.clone();
                        next.brought_by(&device, now);
                        let answer = Imported::of(&next, made.skipped);
                        return Ok(Next::List(next, answer, again()));
                    }
                    list.clone().with(draft, made)
                }
            };
            next.brought_by(&device, now);
            let skipped = next.newest().map(|change| change.skipped.clone());
            let answer = Imported::of(&next, skipped.unwrap_or_default());
            Ok(Next::List(next, answer, again()))
        })
        .await
    }
}

/// What a call makes of the list.
enum Next<T> {
    /// Nothing, and there is this to say.
    Same(T),
    /// Another list, what is answered once it is written, and what to say when
    /// nobody knows whether it was.
    List(List, T, String),
}

impl Next<Answer> {
    /// The list that has just been changed.
    fn made(list: List, again: String) -> Self {
        let change = list.newest().expect("the change that made it");
        let answer = Answer::of(&list, change);
        Self::List(list, answer, again)
    }
}

impl Answer {
    fn of(list: &List, change: &Change) -> Self {
        Self {
            rev: list.rev,
            items: list.items.clone(),
            change: change.done.clone(),
            skipped: change.skipped.clone(),
        }
    }

    fn nothing(list: &List, made: Made) -> Self {
        Self {
            rev: list.rev,
            items: list.items.clone(),
            change: Done {
                id: made.id,
                did: NOTHING.to_string(),
                by: made.by,
                at: made.at,
                note: made.note,
                undo_of: None,
            },
            skipped: made.skipped,
        }
    }
}

impl Imported {
    fn of(list: &List, skipped: Vec<Skipped>) -> Self {
        Self {
            rev: list.rev,
            items: list.items.clone(),
            skipped,
        }
    }
}

/// `change`, as something that can be named to `cockpit::sidebar::undo`.
fn named(change: &Change) -> String {
    format!("“{}” (change_id \"{}\")", change.done.did, change.done.id)
}

/// Why an undo without a change's id does nothing. It names the last change there
/// is, so that taking back somebody else's is said on purpose.
fn none_is_own(list: &List, own: &[Whose]) -> Refusal {
    let Some(last) = list.last_of(None) else {
        return nothing_to_undo(
            "there is nothing to undo: no change of the side bar is left that was not undone",
        );
    };
    let why = match own {
        [] => {
            "nobody can tell which changes are yours, as this call says no chat: give session_id, or the change.id that cockpit::sidebar::apply answered"
        }
        _ => "none of the changes left to undo is yours",
    };
    let ago = ago(now_ms().saturating_sub(last.done.at));
    nothing_to_undo(format!(
        "{why}. The last change of the side bar is {}, by {}, {ago}: give its change_id only if that is the one that is meant",
        named(last),
        by_whom(&last.done.by, false)
    ))
}

/// Why nothing of `change` is taken back, and the one before it that still can be:
/// it is named and never done, as who asks may mean another.
fn nothing_left(list: &List, change: &Change, left: &[Skipped], by: &By, own: &[Whose]) -> Refusal {
    let message = match left {
        [] => "the side bar is as it was before that change already".to_string(),
        left => {
            let why = left.iter().take(WHYS).map(|one| one.message.clone());
            let why: Vec<_> = why.collect();
            why.join(". ")
        }
    };
    let code = match left {
        [] => NOTHING_TO_UNDO,
        left => [STAYS, LIMIT]
            .into_iter()
            .find(|code| left.iter().all(|one| one.code == *code))
            .unwrap_or(NOTHING_TO_UNDO),
    };
    let earlier = list.earlier(change, by, own);
    let earlier = earlier.map(|earlier| {
        format!(
            ". An earlier change of yours, {}, can still be taken back",
            named(earlier)
        )
    });
    Refusal::new(code, format!("{message}{}", earlier.unwrap_or_default()))
}
