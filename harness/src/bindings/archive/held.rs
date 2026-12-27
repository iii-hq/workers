//! What the observers of a conversation bring while its archive can still be
//! undone, or while nobody can say whether it is archived: one queue per
//! binding, delivered in order once it is known to be active.
//!
//! The events are in this process only. That some wait is on the binding's
//! record ([`super::super::Gap`]), so when they are gone, with a restart or
//! because the queue was full, the binding pass finds it there and tells the
//! conversation ([`super::settle`]).

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::Value;

use super::mark::{Mark, read_mark};
use crate::bindings::{Binding, Gap};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::{delete_session_tree, observer_deliver};
use crate::types::message::AgentMessage;

/// The longest wait between two looks at a conversation that cannot be read.
/// What may have changed that ends it early ([`look_again`]).
const LOOK_MAX_S: u64 = 300;

/// The most events that wait in one queue; past it the newest are dropped, and
/// the conversation is told how many.
pub(super) const HELD_MAX: usize = 100;

/// The queues by binding id. One lasts from its first event until its last is
/// delivered, or until nothing can be delivered any more.
#[derive(Clone, Default)]
pub(super) struct Held {
    queues: Arc<Mutex<HashMap<String, Queue>>>,
}

pub(super) struct Waiting {
    /// When its call started, else when it came (epoch ms).
    started_at: i64,
    came_at: i64,
    pub(super) event: Value,
}

#[derive(Default)]
struct Queue {
    /// In the order of the calls that brought them.
    events: VecDeque<Waiting>,
    /// How many events were dropped.
    dropped: u64,
}

impl Held {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Queue>> {
        self.queues.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether events of `binding_id` wait or are being delivered.
    pub(super) fn contains(&self, binding_id: &str) -> bool {
        self.lock().contains_key(binding_id)
    }

    /// How many events of `binding_id` wait.
    pub(super) fn waiting(&self, binding_id: &str) -> usize {
        self.lock()
            .get(binding_id)
            .map_or(0, |queue| queue.events.len())
    }

    /// Take the next event; the queue stays. `Err` without one, with how many
    /// were dropped.
    pub(super) fn take(&self, binding_id: &str) -> Result<Waiting, u64> {
        let mut queues = self.lock();
        let queue = queues.get_mut(binding_id).ok_or(0_u64)?;
        queue.events.pop_front().ok_or(queue.dropped)
    }

    fn put_back(&self, binding_id: &str, event: Waiting) {
        if let Some(queue) = self.lock().get_mut(binding_id) {
            // It was the first, also of those that started in the same millisecond.
            let place = queue
                .events
                .partition_point(|earlier| earlier.started_at < event.started_at);
            queue.events.insert(place, event);
        }
    }

    /// Forget the events that came before `looked_at`, when the conversation
    /// was found to take none, and end the queue. `false` when some came since:
    /// that look says nothing about them.
    pub(super) fn discard(&self, binding_id: &str, looked_at: i64) -> bool {
        let mut queues = self.lock();
        if let Some(queue) = queues.get_mut(binding_id) {
            queue.events.retain(|event| event.came_at >= looked_at);
            if !queue.events.is_empty() {
                return false;
            }
            queues.remove(binding_id);
        }
        true
    }
}

impl Queue {
    /// `waits`: the conversation is not known to be active. Once it is, nothing
    /// is dropped: a slow condition may let events come faster than they are
    /// delivered.
    fn push(&mut self, binding: &Binding, event: &Value, started_at: Option<i64>, waits: bool) {
        let came_at = AgentMessage::now_ms();
        let started_at = started_at.unwrap_or(came_at);
        // One event uses a once observer up, the one whose call was first,
        // unless a condition or the gate of a child report can refuse it.
        let one_is_enough = binding.lifecycle.once
            && binding.conditions.is_empty()
            && crate::child_report::mode(binding).is_none();
        if one_is_enough {
            match self.events.front() {
                Some(first) if first.started_at <= started_at => return,
                _ => self.events.clear(),
            }
        }
        if !waits || self.events.len() < HELD_MAX {
            let event = event.clone();
            self.insert(Waiting {
                started_at,
                came_at,
                event,
            });
        } else {
            self.dropped += 1;
        }
    }

    /// Deliveries overlap: a later call's can get here first.
    fn insert(&mut self, event: Waiting) {
        let place = self
            .events
            .partition_point(|earlier| earlier.started_at <= event.started_at);
        self.events.insert(place, event);
    }
}

/// Whether `event` has to wait, and then it is queued: its conversation is not
/// known to be active (`waits`), or older events of the binding still wait,
/// which it must not overtake.
pub(super) fn hold(
    deps: &Deps,
    binding: &Binding,
    event: &Value,
    started_at: Option<i64>,
    waits: bool,
) -> bool {
    let mut queues = deps.archive.held.lock();
    let opens = !queues.contains_key(&binding.id);
    if opens && !waits {
        return false;
    }
    queues
        .entry(binding.id.clone())
        .or_default()
        .push(binding, event, started_at, waits);
    drop(queues);
    if opens {
        tokio::spawn(drain(deps.clone(), binding.id.clone()));
    }
    true
}

/// The task of one queue. A named `Send` future: a delivery leads back to
/// [`hold`], and the compiler cannot prove an inferred one `Send` through that.
fn drain(deps: Deps, binding_id: String) -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async move {
        let held = &deps.archive.held;
        let mut noted = Noted::default();
        let mut failures = 0;
        loop {
            // Asked before each event: the conversation can be archived again.
            let binding = match once_active(&deps, &binding_id, &mut noted).await {
                Ok(binding) => binding,
                Err(looked_at) if held.discard(&binding_id, looked_at) => break,
                Err(_) => continue,
            };
            let event = match held.take(&binding_id) {
                Ok(event) => event,
                Err(dropped) => {
                    // The record first: as long as the queue is there, no pass
                    // takes its gap for one to tell.
                    if let Err(error) = noted.over(&deps, &binding_id, dropped).await {
                        tracing::warn!(binding = %binding_id, dropped, %error, "could not note that no event waits any more; trying again");
                        tokio::time::sleep(look_again_in(failures)).await;
                        failures += 1;
                        continue;
                    }
                    if held.discard(&binding_id, i64::MIN) {
                        break;
                    }
                    continue;
                }
            };
            let report = crate::child_report::mode(&binding).is_some();
            let (payload, came_at) = (event.event.clone(), event.came_at);
            let result = observer_deliver::deliver_held(&deps, binding, payload, came_at).await;
            // Not claimed, because the store failed or the record is gone or paused:
            // it stays, and the next look says what becomes of it. A report tries
            // again itself.
            let unclaimed = match &result {
                Ok(done) => matches!(done.gate.as_deref(), Some("store" | "unknown-binding")),
                Err(_) => true,
            };
            if report || !unclaimed {
                failures = 0;
            } else {
                tracing::warn!(binding = %binding_id, ?result, "a held event could not be delivered yet");
                held.put_back(&binding_id, event);
                tokio::time::sleep(look_again_in(failures)).await;
                failures += 1;
            }
        }
        // A deadline that passed meanwhile waited for this, and a gap that is left.
        deps.kicks.bindings.notify_one();
    })
}

/// The gap a queue puts on its binding's record while events wait: if this
/// process ends, they are lost. It only ever takes off its own.
#[derive(Default)]
struct Noted {
    /// The same one until none waits any more, so a write whose answer got lost
    /// is known again.
    ours: Option<Gap>,
    done: bool,
}

impl Noted {
    /// Events wait from here on.
    async fn waiting(&mut self, deps: &Deps, binding_id: &str) {
        if self.done {
            return;
        }
        let ours = self.ours.get_or_insert_with(|| Gap {
            since: AgentMessage::now_ms(),
            lost: true,
            dropped: 0,
        });
        // One that is there already is told anyway, and stays.
        let noted = change_gap(deps, binding_id, |gap| {
            gap.is_none().then(|| Some(ours.clone()))
        })
        .await;
        match noted {
            Ok(()) => self.done = true,
            Err(error) => {
                tracing::warn!(binding = %binding_id, %error, "could not note that events wait");
            }
        }
    }

    /// None waits any more. `dropped` events did not fit: a gap to tell.
    async fn over(
        &mut self,
        deps: &Deps,
        binding_id: &str,
        dropped: u64,
    ) -> Result<(), HarnessError> {
        let left = (dropped > 0).then(|| Gap {
            since: AgentMessage::now_ms(),
            lost: true,
            dropped,
        });
        if left.is_some() || self.ours.is_some() {
            change_gap(deps, binding_id, |gap| {
                (left.is_some() || *gap == self.ours).then(|| left.clone())
            })
            .await?;
        }
        *self = Self::default();
        Ok(())
    }
}

/// Change the gap of an observer that notifies its conversation, unless
/// `change` leaves it alone. A child report has none: it is rebuilt from its
/// child.
async fn change_gap(
    deps: &Deps,
    binding_id: &str,
    change: impl Fn(&Option<Gap>) -> Option<Option<Gap>>,
) -> Result<(), HarnessError> {
    deps.bindings()
        .await
        .update(binding_id, |binding| {
            if !super::notifies_itself(binding) {
                return None;
            }
            let gap = change(&binding.gap)?;
            Some(Binding {
                gap,
                ..binding.clone()
            })
        })
        .await?;
    Ok(())
}

/// The binding, as soon as its conversation is known to be active. The error is
/// when a look found that nothing can be delivered any more: the binding is
/// gone, or the undo time is over (a child report goes on to its gate, which
/// retires it).
///
/// A failed look says neither. It is repeated for as long as it fails, each
/// time with a line in the log: the conversation cannot be told, and dropping
/// its events would be a guess.
async fn once_active(deps: &Deps, binding_id: &str, noted: &mut Noted) -> Result<Binding, i64> {
    // From before the first look, so no unarchive falls in between.
    let mut signals = Signals {
        undone: deps.archive.undone.subscribe(),
        workers: crate::engine_events::subscribe_changes(),
        functions: crate::discovery::subscribe_changes(),
    };
    let mut failures = 0;
    loop {
        let looked_at = AgentMessage::now_ms();
        match look(deps, binding_id).await {
            Ok(None) => return Err(looked_at),
            Ok(Some((binding, Mark::Undo(until)))) => {
                noted.waiting(deps, &binding.id).await;
                let left = (until - AgentMessage::now_ms()).max(0) as u64;
                let left = Duration::from_millis(left);
                let _ = tokio::time::timeout(left, signals.undone.changed()).await;
                failures = 0;
            }
            Ok(Some((binding, _))) if binding.paused_at.is_none() => return Ok(binding),
            looked => {
                // Active, but not back yet, is no failure: the pass is on its way.
                if let Err(error) = looked {
                    let wait = look_again_in(failures);
                    tracing::warn!(binding = %binding_id, %error, ?wait, "events wait until their conversation can be read");
                }
                noted.waiting(deps, binding_id).await;
                if signals.none_within(look_again_in(failures)).await {
                    failures += 1;
                }
            }
        }
    }
}

/// What may mean that a conversation can be read again, or is back.
struct Signals {
    /// An unarchive, a return, and a delivery that has just read it.
    undone: tokio::sync::watch::Receiver<()>,
    /// A worker connects, and later registers its functions: session-manager's
    /// return is both.
    workers: tokio::sync::watch::Receiver<u64>,
    functions: tokio::sync::watch::Receiver<u64>,
}

impl Signals {
    async fn none_within(&mut self, wait: Duration) -> bool {
        tokio::select! {
            () = tokio::time::sleep(wait) => true,
            _ = self.undone.changed() => false,
            _ = self.workers.changed() => false,
            _ = self.functions.changed() => false,
        }
    }
}

/// The wait after `failures` looks in a row that could not read.
pub(in crate::bindings) fn look_again_in(failures: u32) -> Duration {
    Duration::from_secs((1_u64 << failures.min(9)).min(LOOK_MAX_S))
}

/// The binding and its conversation's mark; `None` when nothing can be
/// delivered: the binding is gone, its owner is being deleted, or the archive
/// is final. Whether the binding is paused says nothing here: a pass may have
/// paused it for an archive that is over.
async fn look(deps: &Deps, binding_id: &str) -> Result<Option<(Binding, Mark)>, HarnessError> {
    let Some(binding) = deps.bindings().await.get(binding_id).await? else {
        return Ok(None);
    };
    let owner = &binding.owner.session_id;
    if delete_session_tree::guard_owner(deps, owner)
        .await?
        .is_some()
    {
        return Ok(None);
    }
    let mark = read_mark(deps, owner).await?;
    if mark == Mark::Final && !super::is_report(&binding) {
        return Ok(None);
    }
    Ok(Some((binding, mark)))
}
