//! What the observers of an archived conversation bring while the archive can
//! still be undone: one queue per binding, delivered in order once it is. Held
//! in this process only, so a restart loses the events, not the observer.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::Value;

use super::mark::{Mark, mark_of};
use crate::bindings::Binding;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::{delete_session_tree, observer_deliver};
use crate::types::message::AgentMessage;

/// After a failed read, for about a minute.
const RETRY_DELAYS_S: [u64; 6] = [1, 2, 4, 8, 16, 32];

/// The most events that wait in one queue while an archive can be undone; past
/// it the newest are dropped.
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
    /// An event was dropped, and that is logged.
    dropped: bool,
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
    /// delivered at once.
    pub(super) fn take_next(&self, binding_id: &str) -> Option<(i64, Value)> {
        let mut queues = self.lock();
        let next = queues.get_mut(binding_id)?.events.pop_front();
        if next.is_none() {
            queues.remove(binding_id);
        }
        next.map(|next| (next.came_at, next.event))
    }
}

impl Queue {
    /// `archived`: the conversation still is. Once it is not, nothing is dropped:
    /// a slow condition may let events come faster than they are delivered.
    fn push(&mut self, binding: &Binding, event: &Value, started_at: Option<i64>, archived: bool) {
        // The first event uses a once observer up, unless a condition or the
        // gate of a child report can refuse it.
        let first_is_enough = binding.lifecycle.once
            && binding.conditions.is_empty()
            && crate::child_report::mode(binding).is_none();
        if first_is_enough && !self.events.is_empty() {
            return;
        }
        if !archived || self.events.len() < HELD_MAX {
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
        } else if !std::mem::replace(&mut self.dropped, true) {
            tracing::warn!(
                binding = %binding.id,
                "{HELD_MAX} events wait for an archive to be undone; newer ones are dropped"
            );
        }
    }
}

/// Whether `event` has to wait, and then it is queued: the archive can be
/// undone until `undo_until`, or older events of the binding still wait, which
/// it must not overtake.
pub(super) fn hold(
    deps: &Deps,
    binding: &Binding,
    event: &Value,
    started_at: Option<i64>,
    undo_until: Option<i64>,
) -> bool {
    let mut queues = deps.archive.held.lock();
    let opens = !queues.contains_key(&binding.id);
    if opens && undo_until.is_none() {
        return false;
    }
    queues.entry(binding.id.clone()).or_default().push(
        binding,
        event,
        started_at,
        undo_until.is_some(),
    );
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
            let Some((came_at, event)) = deps.archive.held.take_next(&binding_id) else {
                break;
            };
            observer_deliver::deliver_held(&deps, binding, event, came_at).await;
        }
        // A deadline that passed meanwhile waited for this.
        deps.kicks.bindings.notify_one();
    })
}

/// The binding, as soon as its conversation is not archived. `None` when
/// nothing can be delivered any more: the binding is gone, or the undo time
/// is over, and the binding pass pauses it (a child report goes on to its
/// gate, which retires it). A failed read says neither and is repeated.
async fn once_undone(deps: &Deps, binding_id: &str) -> Option<Binding> {
    // From before the first look, so no unarchive falls in between.
    let mut undone = deps.archive.undone.subscribe();
    let mut delays = RETRY_DELAYS_S.iter();
    loop {
        match look(deps, binding_id).await {
            Ok(None) => return None,
            Ok(Some((binding, mark))) => match mark.undo_until() {
                Some(until) => {
                    let left = (until - AgentMessage::now_ms()).max(0) as u64;
                    let _ =
                        tokio::time::timeout(Duration::from_millis(left), undone.changed()).await;
                    delays = RETRY_DELAYS_S.iter();
                }
                None if super::is_on_hold(&binding, mark) => return None,
                None => return Some(binding),
            },
            Err(error) => {
                let Some(delay) = delays.next() else {
                    tracing::warn!(binding = %binding_id, %error, "held events dropped: their conversation stays unreadable");
                    return None;
                };
                tokio::time::sleep(Duration::from_secs(*delay)).await;
            }
        }
    }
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
    let mark = mark_of(deps, owner).await;
    if mark == Mark::Unreadable {
        return Err(HarnessError::Dependency(format!(
            "session {owner} or a parent could not be read"
        )));
    }
    Ok(Some((binding, mark)))
}
