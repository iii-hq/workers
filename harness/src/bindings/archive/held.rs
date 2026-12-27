//! What the observers of a conversation bring while its archive can still be
//! undone, or while nobody can say whether it is archived: one queue per
//! binding, delivered in order once it is known to be active. Held in this
//! process only, so a restart loses the events, not the observer.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::Value;

use super::mark::{Mark, read_mark};
use crate::bindings::Binding;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::{delete_session_tree, observer_deliver};
use crate::types::message::AgentMessage;

/// The longest wait between two looks at a conversation that cannot be read.
/// What may have changed that ends it early ([`once_undone`]).
const LOOK_MAX_S: u64 = 300;

/// The most events that wait in one queue; past it the newest are dropped, and
/// the conversation is told how many.
pub(super) const HELD_MAX: usize = 100;

/// The queues by binding id. One lasts from its first event until its last is
/// delivered, or until its binding is gone.
#[derive(Clone, Default)]
pub(super) struct Held {
    queues: Arc<Mutex<HashMap<String, Queue>>>,
}

struct Waiting {
    /// When its call started, else when it came (epoch ms).
    started_at: i64,
    came_at: i64,
    event: Value,
}

#[derive(Default)]
struct Queue {
    /// In the order of the calls that brought them.
    events: VecDeque<Waiting>,
    /// How many events were dropped.
    dropped: usize,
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

    /// Take the next event and the time it came. Without one the queue ends,
    /// under the same lock, so an event that comes now is either in it or
    /// delivered at once; the error is how many events were dropped.
    pub(super) fn take_next(&self, binding_id: &str) -> Result<(i64, Value), usize> {
        let mut queues = self.lock();
        let queue = queues.get_mut(binding_id).ok_or(0_usize)?;
        match queue.events.pop_front() {
            Some(next) => Ok((next.came_at, next.event)),
            None => Err(queues.remove(binding_id).map_or(0, |queue| queue.dropped)),
        }
    }
}

impl Queue {
    /// `waits`: the conversation is not known to be active. Once it is, nothing
    /// is dropped: a slow condition may let events come faster than they are
    /// delivered.
    fn push(&mut self, binding: &Binding, event: &Value, started_at: Option<i64>, waits: bool) {
        // The first event uses a once observer up, unless a condition or the
        // gate of a child report can refuse it.
        let first_is_enough = binding.lifecycle.once
            && binding.conditions.is_empty()
            && crate::child_report::mode(binding).is_none();
        if first_is_enough && !self.events.is_empty() {
            return;
        }
        if !waits || self.events.len() < HELD_MAX {
            let came_at = AgentMessage::now_ms();
            let started_at = started_at.unwrap_or(came_at);
            // Deliveries overlap: a later call's can get here first.
            let place = self
                .events
                .partition_point(|earlier| earlier.started_at <= started_at);
            let event = event.clone();
            self.events.insert(
                place,
                Waiting {
                    started_at,
                    came_at,
                    event,
                },
            );
        } else {
            if self.dropped == 0 {
                tracing::warn!(binding = %binding.id, "{HELD_MAX} events wait for a conversation; newer ones are dropped");
            }
            self.dropped += 1;
        }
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
        tokio::spawn(deliver(deps.clone(), binding.id.clone()));
    }
    true
}

/// The task of one queue. A named `Send` future: a delivery leads back to
/// [`hold`], and the compiler cannot prove an inferred one `Send` through that.
fn deliver(deps: Deps, binding_id: String) -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async move {
        // Asked before each event: the conversation can be archived again.
        loop {
            let Some(binding) = once_undone(&deps, &binding_id).await else {
                deps.archive.held.lock().remove(&binding_id);
                break;
            };
            // The queue ends with its last event: one that is there now is new.
            match deps.archive.held.take_next(&binding_id) {
                Ok((came_at, event)) => {
                    observer_deliver::deliver_held(&deps, binding, event, came_at).await;
                }
                Err(0) => break,
                Err(dropped) => {
                    super::tell_dropped(&deps, &binding, dropped).await;
                    break;
                }
            }
        }
        // A deadline that passed meanwhile waited for this.
        deps.kicks.bindings.notify_one();
    })
}

/// The binding, as soon as its conversation is known not to be archived. `None`
/// when nothing can be delivered any more: the binding is gone, or the undo
/// time is over, and the binding pass pauses it (a child report goes on to its
/// gate, which retires it). A failed read says neither. It is repeated for as
/// long as it fails, each time with a line in the log: the conversation cannot
/// be told, and dropping its events would be a guess.
///
/// A wait between two looks ends early when session-manager may be back: a
/// worker connects, or functions are registered, which a worker does some time
/// after it connects. So it does when another delivery has just read the
/// conversation.
async fn once_undone(deps: &Deps, binding_id: &str) -> Option<Binding> {
    // From before the first look, so no unarchive falls in between.
    let mut undone = deps.archive.undone.subscribe();
    let mut workers = crate::engine_events::subscribe_changes();
    let mut functions = crate::discovery::subscribe_changes();
    let mut failures = 0;
    loop {
        match look(deps, binding_id).await {
            Ok(None) => return None,
            Ok(Some((binding, mark))) => match mark.undo_until() {
                Some(until) => {
                    let left = (until - AgentMessage::now_ms()).max(0) as u64;
                    let _ =
                        tokio::time::timeout(Duration::from_millis(left), undone.changed()).await;
                    failures = 0;
                }
                None if super::is_on_hold(&binding, mark) => return None,
                None => return Some(binding),
            },
            Err(error) => {
                let wait = look_again_in(failures);
                tracing::warn!(binding = %binding_id, %error, ?wait, "events wait until their conversation can be read");
                tokio::select! {
                    _ = tokio::time::sleep(wait) => failures += 1,
                    _ = undone.changed() => {}
                    _ = workers.changed() => {}
                    _ = functions.changed() => {}
                }
            }
        }
    }
}

/// The wait after `failures` looks in a row that could not read.
pub(in crate::bindings) fn look_again_in(failures: u32) -> Duration {
    Duration::from_secs((1_u64 << failures.min(9)).min(LOOK_MAX_S))
}

/// The binding and whether its conversation is archived; `None` when the
/// binding is gone or paused, or its owner is being deleted.
async fn look(deps: &Deps, binding_id: &str) -> Result<Option<(Binding, Mark)>, HarnessError> {
    let Some(binding) = deps.bindings().await.get(binding_id).await? else {
        return Ok(None);
    };
    if binding.paused_at.is_some() {
        return Ok(None);
    }
    let owner = &binding.owner.session_id;
    if delete_session_tree::guard_owner(deps, owner)
        .await?
        .is_some()
    {
        return Ok(None);
    }
    let mark = read_mark(deps, owner).await?;
    Ok(Some((binding, mark)))
}
