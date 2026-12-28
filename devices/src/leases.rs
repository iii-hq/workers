//! What this server holds in its pools: who opened it, how far a device is that
//! was asked for, keeping it, and noticing that it ended elsewhere.
//!
//! The pool decides who gets what and for how long. It knows only this
//! server's token, though, so between the chats of this server a device
//! belongs to the chat that opened it.
//!
//! This server names each lease itself, before it asks. So a device has one id
//! from the first question to its end, and is found again after a restart in
//! the middle. A device nobody wants any more is owed to the pool until the
//! pool says it has it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;

pub use crate::held::{Coming, Held, Limits, Owner, Stage, Who};
use crate::held::{Due, opened_by};
use crate::models::Model;
use crate::pool::{Failure, Lease, Pool, Progress};

mod owed;
mod restart;

use owed::{MAY_COME_FOR, OWED_FOR, Owed, UNKNOWN_FOR};
use restart::{Note, name_in, pool_in, to_ms};

/// Why something didn't come or is gone is told for this long.
const TOLD_FOR: Duration = Duration::from_secs(10 * 60);
/// After so many misses in a row nobody is kept waiting for a pool.
const MISSES: u32 = 6;

/// Told of every change, so that pages can read the list again.
pub type Tell = Box<dyn Fn(&str) + Send + Sync>;

/// A request, and the pool that has it.
type Request = (Arc<Pool>, String);

type Notes = HashMap<String, Note>;

#[derive(Default)]
struct State {
    held: HashMap<String, Held>,
    coming: HashMap<String, Coming>,
    owed: Vec<Owed>,
    /// What this server had before a restart, until its pool was asked for it.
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

    pub fn held(&self) -> Vec<(String, Held)> {
        let mut held: Vec<_> = self.state().held.clone().into_iter().collect();
        held.sort_by_key(|(_, h)| h.opened);
        held
    }

    pub fn coming(&self) -> Vec<(String, Coming)> {
        let failed = |c: &Coming| matches!(c.stage, Stage::Failed(_));
        let mut state = self.state();
        state
            .coming
            .retain(|_, c| !failed(c) || c.changed.elapsed() < TOLD_FOR);
        let mut coming: Vec<_> = state
            .coming
            .iter()
            .filter(|(_, c)| failed(c) || !c.unwanted)
            .map(|(id, c)| (id.clone(), c.clone()))
            .collect();
        coming.sort_by_key(|(_, c)| c.asked);
        coming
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
    /// long that its lease has to be renewed at once.
    pub fn used(&self, id: &str) -> bool {
        let mut state = self.state();
        let Some(held) = state.held.get_mut(id) else {
            return false;
        };
        let left_alone = held.left_alone();
        held.used = Instant::now();
        left_alone
    }

    // ── asking for one ──────────────────────────────────────────────────

    /// Ask a pool for a device. Answers at once with its id; the device comes
    /// later, as [`Self::coming`] and [`Self::held`] tell.
    pub fn open(
        self: &Arc<Self>,
        pool_id: &str,
        client: Arc<Pool>,
        limits: Limits,
        model: Model,
        owner: Option<Owner>,
    ) -> Result<String, String> {
        let id = {
            let mut state = self.state();
            let here = state.held.values().filter(|h| h.pool == pool_id).count()
                + state
                    .coming
                    .values()
                    .filter(|c| c.pool == pool_id && !matches!(c.stage, Stage::Failed(_)))
                    .count();
            if here >= limits.at_once {
                return Err(format!(
                    "this server already has {here} of that pool's devices, as many as it may; \
                     give one back first"
                ));
            }
            state.asked = state.asked.wrapping_add(1);
            let asked = SystemTime::now();
            let id = format!("{pool_id}/iii-{:x}-{}", to_ms(asked), state.asked);
            let coming = Coming {
                pool: pool_id.to_string(),
                client,
                model,
                owner,
                stage: Stage::Asking,
                request: None,
                unwanted: false,
                asked,
                changed: Instant::now(),
            };
            state.coming.insert(id.clone(), coming);
            self.write_down(&state);
            id
        };
        (self.tell)(&id);
        tokio::spawn(self.clone().fetch(id.clone()));
        Ok(id)
    }

    /// Bring a device here, or see to it that it goes back. Ends only when the
    /// pool said how it ended, or can't be reached for as long as leases last.
    async fn fetch(self: Arc<Self>, id: String) {
        let Some(coming) = self.state().coming.get(&id).cloned() else {
            return;
        };
        let (client, name) = (coming.client, name_in(&id).to_string());
        let mut misses = 0;
        let request = match coming.request {
            Some(request) => request,
            // The same question again is the same wish to the pool.
            None => loop {
                match client.ask(&coming.model, &name).await {
                    Ok(request) => break request,
                    Err(Failure::Unreachable(why)) => {
                        if !self.missed(&id, &mut misses, why).await {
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
            // Nobody waits: it is off the pool's line, or comes and goes back.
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
                    if !self.missed(&id, &mut misses, why).await {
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

    /// The pool didn't answer. After a while nobody is kept waiting, but the
    /// pool is still asked, as it may have begun. False when it is over.
    async fn missed(&self, id: &str, misses: &mut u32, why: String) -> bool {
        *misses += 1;
        if *misses == MISSES && !self.is_unwanted(id) {
            self.stage(id, Stage::Failed(why));
            if let Some(coming) = self.state().coming.get_mut(id) {
                coming.unwanted = true;
            }
        }
        tokio::time::sleep(Duration::from_secs(u64::from((*misses).min(30)))).await;
        // About half a minute for each miss.
        if Duration::from_secs(30) * *misses < OWED_FOR {
            return true;
        }
        self.forget(id);
        false
    }

    fn stage(&self, id: &str, stage: Stage) {
        {
            let mut state = self.state();
            let Some(coming) = state.coming.get_mut(id) else {
                return;
            };
            // Why it was given up stays, whatever the pool says afterwards.
            if coming.stage == stage || matches!(coming.stage, Stage::Failed(_)) {
                return;
            }
            coming.stage = stage;
            coming.changed = Instant::now();
        }
        (self.tell)(id);
    }

    /// The pool said no.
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
            if let Some(coming) = state.coming.get(id)
                && !matches!(coming.stage, Stage::Failed(_))
            {
                state.coming.remove(id);
            }
            self.write_down(&state);
        }
        (self.tell)(id);
    }

    async fn arrived(&self, id: &str, lease: Lease, client: &Arc<Pool>) {
        let wanted = {
            let mut state = self.state();
            let coming = state.coming.get(id).filter(|c| !c.unwanted).cloned();
            match &coming {
                Some(coming) => {
                    state.coming.remove(id);
                    let now = Instant::now();
                    let held = Held {
                        pool: coming.pool.clone(),
                        client: client.clone(),
                        lease,
                        owner: coming.owner.clone(),
                        opened: SystemTime::now(),
                        used: now,
                        looked: now,
                        unknown: None,
                    };
                    state.held.insert(id.to_string(), held);
                }
                None => {
                    let owed = Owed::new(pool_in(id), client, &lease.id, UNKNOWN_FOR);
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
        let Some((model, owner)) = self.whose(id) else {
            return Ok(false);
        };
        if !who.owns(owner.as_ref()) {
            let call = json!({
                "device": id, "model": model, "opened_by": opened_by(owner.as_ref())
            });
            return Err(format!(
                "devices::close closes only what this chat opened. To close this one too, which \
                 deletes everything on it, call devices::close-any with {call}: it needs a \
                 person's approval unless their settings allow it"
            ));
        }
        self.close(id).await
    }

    /// Close any device. What the person who is asked gets to see has to be true
    /// of it.
    pub async fn close_any(&self, id: &str, model: &str, by: &str) -> Result<bool, String> {
        let Some((is, owner)) = self.whose(id) else {
            return Ok(false);
        };
        let owner = opened_by(owner.as_ref());
        if is != model || owner != by {
            return Err(format!(
                "this device is another one: a model '{is}', opened by '{owner}'. Nothing was closed"
            ));
        }
        self.close(id).await
    }

    /// A device's model and its chat, there or on its way.
    fn whose(&self, id: &str) -> Option<(String, Option<Owner>)> {
        let state = self.state();
        if let Some(held) = state.held.get(id) {
            return Some((held.lease.device.clone(), held.owner.clone()));
        }
        let coming = state.coming.get(id)?;
        Some((coming.model.name.clone(), coming.owner.clone()))
    }

    /// Give a device back, or stop waiting for one, or put away why it didn't
    /// come. The pool deletes a simulator with all that is on it. False when
    /// there is no such device.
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
            // Most likely it is over. If not, the pool gets it back.
            Err(Failure::Unknown) => self.owe(id, &held.lease.id, &held.client, UNKNOWN_FOR),
            Err(failure) => return Err(failure.to_string()),
        }
        self.ended(id, "it was given back");
        Ok(true)
    }

    /// `None` when it isn't on its way; else the request to call off, if the
    /// pool has one.
    fn stop_waiting(&self, id: &str) -> Option<Option<Request>> {
        let mut state = self.state();
        let coming = state.coming.get_mut(id)?;
        if matches!(coming.stage, Stage::Failed(_)) {
            state.coming.remove(id);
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

    /// Look after everything, called every half minute. A pool that isn't among
    /// `limits` is not to be used any more, and gets its devices back.
    pub async fn look_after(&self, limits: &HashMap<String, Limits>) {
        self.leave(|pool| !limits.contains_key(pool));
        self.settle().await;
        for (id, held) in self.held() {
            let Some(limit) = limits.get(&held.pool) else {
                continue;
            };
            let (client, lease) = (&held.client, &held.lease.id);
            let answer = match held.due(limit.longest) {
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
                        held.looked = Instant::now();
                        held.unknown = None;
                    }
                }
                Err(Failure::Unknown) => {
                    if held.unknown.is_some_and(|at| at.elapsed() >= UNKNOWN_FOR) {
                        self.ended(&id, "the pool ended the lease");
                    } else if let Some(held) = self.state().held.get_mut(&id) {
                        held.unknown.get_or_insert_with(Instant::now);
                    }
                }
                Err(Failure::LeaseEnded) => self.ended(&id, "the pool ended the lease"),
                Err(Failure::NoToken(why)) => self.ended(&id, &why),
                // Asked again at the next look; the lease lasts longer than one.
                Err(error) => tracing::warn!(%error, "could not look after a leased device"),
            }
        }
    }
}
