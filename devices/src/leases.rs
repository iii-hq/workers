//! What this server holds in its sources: who opened it, how far a device is that
//! was asked for, keeping it, and noticing that it ended elsewhere.
//!
//! The source decides who gets what and for how long. It knows only this
//! server's token, though, so between the chats of this server a device
//! belongs to the chat that opened it.
//!
//! This server names each lease itself, before it asks. So a device has one id
//! from the first question to its end, and is found again after a restart in
//! the middle. A device nobody wants any more is owed to the source until the
//! source says it has it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;

pub use crate::held::{Coming, Held, Limits, Owner, Stage, Who};
use crate::held::{Due, opened_by};
use crate::models::{Model, mark};
use crate::source::{Closing, Failure, Lease, Progress, Source};

mod owed;
mod restart;

use owed::{MAY_COME_FOR, Owed, UNKNOWN_FOR, owed_for};
use restart::{Note, name_in, source_in, to_ms};

/// Why something didn't come or is gone is told for this long.
const TOLD_FOR: Duration = Duration::from_secs(10 * 60);
/// After so many misses in a row nobody is kept waiting for a source.
const MISSES: u32 = 6;

/// Told of every change, so that pages can read the list again.
pub type Tell = Box<dyn Fn(&str) + Send + Sync>;

/// A request, and the source that has it.
type Request = (Arc<Source>, String);

type Notes = HashMap<String, Note>;

/// By the device's id.
type Listed<T> = Vec<(String, T)>;

#[derive(Default)]
struct State {
    held: HashMap<String, Held>,
    coming: HashMap<String, Coming>,
    owed: Vec<Owed>,
    /// What this server had before a restart, until its source was asked for it.
    before: Notes,
    /// Why a device is gone, for whoever asks for it next.
    gone: HashMap<String, (String, Instant)>,
    asked: u32,
}

pub struct Leases {
    state: Mutex<State>,
    /// Where it is written down which chat has what, for a restart.
    notes: PathBuf,
    tell: Tell,
}

fn has_room(state: &State, source_id: &str, limits: Limits) -> Result<(), String> {
    let held = state.held.values().filter(|h| h.source == source_id);
    let coming = state.coming.values();
    let coming = coming.filter(|c| c.source == source_id && !matches!(c.stage, Stage::Failed(_)));
    let here = held.count() + coming.count();
    if here >= limits.at_once {
        return Err(format!(
            "this server already has {here} of that source's devices, as many as it may; give one \
             back first"
        ));
    }
    // They are taken up again, and then there would be too many.
    let before = state.before.values();
    let before = before.filter(|n| n.source == source_id && n.takes_a_place());
    if here + before.count() >= limits.at_once {
        return Err(
            "this worker just started, and still looks for the devices it had at that source; try \
             again in a moment"
                .into(),
        );
    }
    Ok(())
}

fn held_in(state: &State) -> Listed<Held> {
    let mut held: Vec<_> = state.held.clone().into_iter().collect();
    held.sort_by_key(|(_, h)| h.opened);
    held
}

/// Those somebody waits for, and for a while why one didn't come.
fn coming_in(state: &mut State) -> Listed<Coming> {
    let is_told = |c: &Coming| {
        let why = matches!(&c.stage, Stage::Failed(why) if !why.is_empty());
        why && c.changed.elapsed() < TOLD_FOR
    };
    // One that is still asked for stays, for its note.
    state
        .coming
        .retain(|_, c| !matches!(c.stage, Stage::Failed(_)) || c.unwanted || is_told(c));
    let mut coming: Vec<_> = state
        .coming
        .iter()
        .filter(|(_, c)| is_told(c) || !c.unwanted)
        .map(|(id, c)| (id.clone(), c.clone()))
        .collect();
    coming.sort_by_key(|(_, c)| c.asked);
    coming
}

impl Leases {
    pub fn new(notes: PathBuf, tell: Tell) -> Arc<Self> {
        let state = State {
            before: restart::read(&notes),
            ..State::default()
        };
        Arc::new(Self {
            state: Mutex::new(state),
            notes,
            tell,
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn held(&self) -> Listed<Held> {
        held_in(&self.state())
    }

    pub fn coming(&self) -> Listed<Coming> {
        coming_in(&mut self.state())
    }

    /// Both at one moment: one that just arrives is in one of them.
    pub fn all(&self) -> (Listed<Held>, Listed<Coming>) {
        let mut state = self.state();
        (held_in(&state), coming_in(&mut state))
    }

    pub fn device(&self, id: &str, who: &Who) -> Result<Held, String> {
        let mut state = self.state();
        state.gone.retain(|_, (_, at)| at.elapsed() < TOLD_FOR);
        let Some(held) = state.held.get(id) else {
            return Err(match state.gone.get(id) {
                Some((why, _)) => format!("this device is gone: {why}"),
                None if state.coming.contains_key(id) => {
                    "this device isn't there yet: see devices::list".to_string()
                }
                None => "unknown device: see devices::list".to_string(),
            });
        };
        who.may_use(held.owner.as_ref())?;
        Ok(held.clone())
    }

    /// Somebody did something on it, or watches it. True when nobody had for so
    /// long that its lease has to be renewed at once, until it [was](Self::renewed).
    pub fn used(&self, id: &str) -> bool {
        let mut state = self.state();
        state.held.get_mut(id).is_some_and(Held::is_used)
    }

    /// Its source heard that it is used.
    pub fn renewed(&self, id: &str) {
        if let Some(held) = self.state().held.get_mut(id) {
            held.is_there(true);
        }
    }

    // ── asking for one ──────────────────────────────────────────────────

    /// Ask a source for a device. Answers at once with its id; the device comes
    /// later, as [`Self::coming`] and [`Self::held`] tell.
    pub fn open(
        self: &Arc<Self>,
        source_id: &str,
        client: Arc<Source>,
        limits: Limits,
        model: Model,
        owner: Option<Owner>,
    ) -> Result<String, String> {
        let id = self.new_id(source_id, model.phone);
        self.open_as(&id, client, limits, model, owner)?;
        Ok(id)
    }

    /// What the next device of a source is called, here and there.
    pub fn new_id(&self, source_id: &str, phone: bool) -> String {
        let mut state = self.state();
        state.asked = state.asked.wrapping_add(1);
        let now = to_ms(SystemTime::now());
        format!("{source_id}/iii-{now:x}-{}{}", state.asked, mark(phone))
    }

    /// Something about a source is another now.
    pub fn changed(&self, source_id: &str) {
        (self.tell)(source_id);
    }

    /// Whether this server may have one more of a source's devices.
    pub fn has_room(&self, source_id: &str, limits: Limits) -> Result<(), String> {
        has_room(&self.state(), source_id, limits)
    }

    /// The same under a name from [`Self::new_id`].
    pub fn open_as(
        self: &Arc<Self>,
        id: &str,
        client: Arc<Source>,
        limits: Limits,
        model: Model,
        owner: Option<Owner>,
    ) -> Result<(), String> {
        let source_id = source_in(id);
        {
            let mut state = self.state();
            has_room(&state, source_id, limits)?;
            let coming = Coming {
                source: source_id.to_string(),
                client,
                model,
                owner,
                stage: Stage::Asking,
                request: None,
                again: false,
                unwanted: false,
                asked: SystemTime::now(),
                changed: Instant::now(),
            };
            state.coming.insert(id.to_string(), coming);
            // What isn't noted isn't asked for: a restart would lose it.
            if let Err(error) = self.note(&state) {
                tracing::warn!(%error, "could not write down which chat has which device");
                state.coming.remove(id);
                return Err(
                    "could not note that this device is asked for, so it isn't; look at the \
                     disk of the devices worker"
                        .into(),
                );
            }
        }
        (self.tell)(id);
        tokio::spawn(self.clone().fetch(id.to_string()));
        Ok(())
    }

    /// Bring a device here, or see to it that it goes back. Ends only when the
    /// source said how it ended, or can't be reached for as long as leases last.
    async fn fetch(self: Arc<Self>, id: String) {
        let Some(coming) = self.state().coming.get(&id).cloned() else {
            return;
        };
        // Called off before it was asked for: there is nothing to give back.
        if coming.request.is_none() && !coming.again && self.is_unwanted(&id) {
            return self.forget(&id);
        }
        let (client, name) = (coming.client, name_in(&id).to_string());
        // Only a machine of ours hears it: who has a device there.
        let label = coming.owner.and_then(|o| o.name).unwrap_or_default();
        let mut misses = 0;
        let request = match coming.request {
            Some(request) => request,
            // The same question again is the same wish to the source.
            None => loop {
                let asked = if coming.again {
                    client.ask_again(&coming.model, &label, &name).await
                } else {
                    client.ask(&coming.model, &label, &name).await
                };
                match asked {
                    Ok(request) => break request,
                    Err(Failure::Unreachable(why)) => {
                        if !self.missed(&id, &client, &mut misses, why).await {
                            return;
                        }
                    }
                    Err(failure) => return self.failed(&id, &failure),
                }
            },
        };
        {
            let mut state = self.state();
            if let Some(coming) = state.coming.get_mut(&id) {
                coming.request = Some(request.clone());
            }
            self.write_down(&state);
        }
        loop {
            // Nobody waits: it is off the source's line, or comes and goes back.
            if self.is_unwanted(&id) && matches!(client.cancel(&request).await, Ok(true)) {
                return self.forget(&id);
            }
            match client.progress(&request, true).await {
                Ok(Progress::Granted(lease)) => return self.arrived(&id, lease, &client).await,
                Ok(Progress::Failed(failure)) => return self.failed(&id, &failure),
                Ok(Progress::Cancelled) => return self.forget(&id),
                Ok(Progress::Queued(place)) => self.stage(&id, Stage::Queued(place)),
                Ok(Progress::Preparing) => self.stage(&id, Stage::Preparing),
                Err(Failure::Unreachable(why)) => {
                    if !self.missed(&id, &client, &mut misses, why).await {
                        return;
                    }
                    continue;
                }
                // It lost sight of the wish, and may grant it all the same.
                Err(failure) => {
                    self.owe(&id, name_in(&id), &client, MAY_COME_FOR);
                    return self.failed(&id, &failure);
                }
            }
            misses = 0;
        }
    }

    /// One the person put away isn't there any more.
    fn is_unwanted(&self, id: &str) -> bool {
        self.state().coming.get(id).is_none_or(|c| c.unwanted)
    }

    /// The source didn't answer. After a while nobody is kept waiting, but the
    /// source is still asked, as it may have begun. False when it is over.
    async fn missed(&self, id: &str, client: &Source, misses: &mut u32, why: String) -> bool {
        *misses += 1;
        if *misses == MISSES {
            self.give_up(id, why);
        }
        tokio::time::sleep(Duration::from_secs(u64::from((*misses).min(30)))).await;
        // About half a minute for each miss.
        if Duration::from_secs(30) * *misses < owed_for(client) {
            return true;
        }
        self.forget(id);
        false
    }

    /// Nobody is kept waiting for it any more. Noted before its source is asked
    /// again: a restart must not bring back what was told as failed.
    fn give_up(&self, id: &str, why: String) {
        {
            let mut state = self.state();
            let Some(coming) = state.coming.get_mut(id).filter(|c| !c.unwanted) else {
                return;
            };
            coming.stage = Stage::Failed(why);
            coming.changed = Instant::now();
            coming.unwanted = true;
            self.write_down(&state);
        }
        (self.tell)(id);
    }

    fn stage(&self, id: &str, stage: Stage) {
        {
            let mut state = self.state();
            let Some(coming) = state.coming.get_mut(id) else {
                return;
            };
            // Why it was given up stays, whatever the source says afterwards.
            if coming.stage == stage || matches!(coming.stage, Stage::Failed(_)) {
                return;
            }
            coming.stage = stage;
            coming.changed = Instant::now();
        }
        (self.tell)(id);
    }

    /// The source said no.
    fn failed(&self, id: &str, failure: &Failure) {
        if self.is_unwanted(id) {
            return self.forget(id);
        }
        self.stage(id, Stage::Failed(failure.to_string()));
        self.write_down(&self.state());
    }

    /// Nothing comes any more. Why it was given up is still told.
    fn forget(&self, id: &str) {
        {
            let mut state = self.state();
            match state.coming.get_mut(id) {
                Some(coming) if matches!(coming.stage, Stage::Failed(_)) => {
                    coming.unwanted = false;
                }
                _ => {
                    state.coming.remove(id);
                }
            }
            self.write_down(&state);
        }
        (self.tell)(id);
    }

    async fn arrived(&self, id: &str, lease: Lease, client: &Arc<Source>) {
        // The pool is asked for a model, and has several of some. Only one was
        // meant, and allowed.
        let another = {
            let state = self.state();
            let coming = state.coming.get(id).filter(|c| c.model.phone);
            coming.is_some_and(|c| lease.udid.as_deref() != c.model.serial())
        };
        if another {
            self.owe(id, &lease.id, client, UNKNOWN_FOR);
            let why = "the pool lent another phone of the same kind, and it went back. Try again \
                       when the one you mean is free";
            self.failed(id, &Failure::Other(why.into()));
            return self.settle().await;
        }
        let wanted = {
            let mut state = self.state();
            let coming = state.coming.get(id).filter(|c| !c.unwanted).cloned();
            match &coming {
                Some(coming) => {
                    state.coming.remove(id);
                    let now = Instant::now();
                    let held = Held {
                        source: coming.source.clone(),
                        client: client.clone(),
                        lease,
                        owner: coming.owner.clone(),
                        opened: SystemTime::now(),
                        used: now,
                        looked: now,
                        to_renew: false,
                        unknown: None,
                    };
                    state.held.insert(id.to_string(), held);
                }
                None => {
                    let owed = Owed::new(source_in(id), client, &lease.id, UNKNOWN_FOR);
                    state.owed.push(owed);
                }
            }
            self.write_down(&state);
            coming.is_some()
        };
        if wanted {
            (self.tell)(id);
        } else {
            self.forget(id);
            self.settle().await;
        }
    }

    // ── giving back ─────────────────────────────────────────────────────

    /// Close a device for the chat that opened it. Another's, or a person's, is
    /// refused with the call that asks a person first.
    pub async fn close_own(&self, id: &str, who: &Who) -> Result<bool, String> {
        let Some((model, owner, closing)) = self.whose(id) else {
            return Ok(false);
        };
        if !who.owns(owner.as_ref()) {
            let call = json!({
                "device": id, "model": model, "opened_by": opened_by(owner.as_ref()),
                "closing": closing
            });
            return Err(format!(
                "devices::close closes only what this chat opened. To close this one too, which \
                 {}, call devices::close-any with {call}: it needs a person's approval unless \
                 their settings allow it",
                closing.in_words()
            ));
        }
        self.close(id).await
    }

    /// Close any device. What the person who is asked gets to see has to be true
    /// of it.
    pub async fn close_any(
        &self,
        id: &str,
        model: &str,
        by: &str,
        told: Option<Closing>,
    ) -> Result<bool, String> {
        let Some((is, owner, closing)) = self.whose(id) else {
            return Ok(false);
        };
        let owner = opened_by(owner.as_ref());
        if is != model || owner != by {
            return Err(format!(
                "this device is another one: a model '{is}', opened by '{owner}'. Nothing was closed"
            ));
        }
        if told.is_some_and(|told| told != closing) {
            return Err(format!(
                "closing this device does something else: it {}. Nothing was closed",
                closing.in_words()
            ));
        }
        self.close(id).await
    }

    /// A device's model, its chat, and what closing it does to it, there or on
    /// its way.
    fn whose(&self, id: &str) -> Option<(String, Option<Owner>, Closing)> {
        let state = self.state();
        if let Some(held) = state.held.get(id) {
            let closing = held.client.closing(id, &held.lease.id);
            return Some((held.lease.device.clone(), held.owner.clone(), closing));
        }
        let coming = state.coming.get(id)?;
        let closing = coming.client.closing(id, name_in(id));
        Some((coming.model.name.clone(), coming.owner.clone(), closing))
    }

    /// Give one back that may not be used from here any more.
    pub async fn give_back(&self, id: &str) {
        if let Err(why) = self.close(id).await {
            // Tried again at the next look.
            tracing::warn!(device = id, %why, "could not give a device back");
        }
    }

    /// Give a device back, or stop waiting for one, or put away why it didn't
    /// come. What becomes of it is the source's: see [`Closing`]. False when there
    /// is no such device.
    async fn close(&self, id: &str) -> Result<bool, String> {
        // In this order: what arrives in between is found among the held.
        if let Some(waiting) = self.stop_waiting(id) {
            (self.tell)(id);
            if let Some((client, request)) = waiting {
                // Too late or not heard: `fetch` sees to it.
                let _ = client.cancel(&request).await;
            }
            return Ok(true);
        }
        let Some(held) = self.state().held.get(id).cloned() else {
            return Ok(false);
        };
        match held.client.release(&held.lease.id).await {
            Ok(()) | Err(Failure::LeaseEnded) => {}
            // Most likely it is over. If not, the source gets it back.
            Err(Failure::Unknown) => self.owe(id, &held.lease.id, &held.client, UNKNOWN_FOR),
            // Nobody uses it any more, so it isn't kept until somebody tries again.
            Err(failure) if held.client.costs() => {
                self.owe(id, &held.lease.id, &held.client, UNKNOWN_FOR);
                self.ended(id, "it was closed");
                return Err(format!(
                    "{failure}. The device is closed here, and its source is asked to stop it \
                     until it did; until then it may still be running and cost money"
                ));
            }
            Err(failure) => return Err(failure.to_string()),
        }
        self.ended(id, "it was given back");
        Ok(true)
    }

    /// `None` when it isn't on its way; else the request to call off, if the
    /// source has one.
    fn stop_waiting(&self, id: &str) -> Option<Option<Request>> {
        let mut state = self.state();
        let coming = state.coming.get_mut(id)?;
        if matches!(coming.stage, Stage::Failed(_)) {
            if coming.unwanted {
                // Its source is still asked for it: only why isn't told any more.
                coming.stage = Stage::Failed(String::new());
            } else {
                state.coming.remove(id);
            }
            return Some(None);
        }
        coming.unwanted = true;
        let request = coming.request.clone().map(|r| (coming.client.clone(), r));
        self.write_down(&state);
        Some(request)
    }

    /// It is over, by whomever: `why` is told to who asks for it next.
    pub fn ended(&self, id: &str, why: &str) {
        {
            let mut state = self.state();
            if state.held.remove(id).is_none() {
                return;
            }
            let gone = (why.to_string(), Instant::now());
            state.gone.insert(id.to_string(), gone);
            self.write_down(&state);
        }
        (self.tell)(id);
    }

    // ── time passes ─────────────────────────────────────────────────────

    /// Look after everything, called every half minute. A source that isn't among
    /// `limits` is not to be used any more, and gets its devices back.
    pub async fn look_after(&self, limits: &HashMap<String, Limits>) {
        self.leave(|source| !limits.contains_key(source));
        self.settle().await;
        for (id, held) in self.held() {
            let Some(limit) = limits.get(&held.source) else {
                continue;
            };
            let (client, lease) = (&held.client, &held.lease.id);
            let due = held.due(limit.longest);
            let answer = match due {
                Due::Nothing => continue,
                Due::Renew => client.renew(lease).await,
                Due::Check => client.lease(lease).await.map(|_| ()),
                Due::GiveBack => match client.release(lease).await {
                    Ok(()) => {
                        self.ended(&id, "it was open for the longest time allowed");
                        continue;
                    }
                    Err(failure) => Err(failure),
                },
            };
            match answer {
                Ok(()) => {
                    if let Some(held) = self.state().held.get_mut(&id) {
                        held.is_there(due == Due::Renew);
                    }
                }
                Err(Failure::Unknown) => {
                    if held.unknown.is_some_and(|at| at.elapsed() >= UNKNOWN_FOR) {
                        self.ended(&id, client.over());
                    } else if let Some(held) = self.state().held.get_mut(&id) {
                        held.unknown.get_or_insert_with(Instant::now);
                    }
                }
                Err(Failure::LeaseEnded) => self.ended(&id, client.over()),
                Err(Failure::NoToken(why)) => self.ended(&id, &why),
                // Asked again at the next look; the lease lasts longer than one.
                Err(error) => tracing::warn!(%error, "could not look after a leased device"),
            }
        }
    }
}

#[cfg(test)]
mod tests;
