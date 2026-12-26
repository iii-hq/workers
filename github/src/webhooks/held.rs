//! What happens to a watch while its observer is away.
//!
//! An agent's observer usually delivers once and is gone until the agent
//! observes again at the end of its turn. What comes in between is held with
//! the watch, and told once when somebody listens again. So is what the
//! observer that left had not been told yet.

use super::actionable::{forget_told, state_key};
use super::listeners::{counts, observed, remember_named};
use super::notifications::{self, NotificationPolicy, NotificationProfile, StoredEvent};
use super::store::rows::Rows;
use super::types::{Category, Data, Job, Subscriber, Watch};

/// The most events a watch holds. Past it the oldest of the checks goes first:
/// a few pushes bring more of those than this, and none may cost a comment.
const HELD: usize = 1000;

/// Under which a watch keeps what the observer that left was told.
fn left_key(watch_id: &str) -> String {
    format!("left:{watch_id}")
}

fn hold(w: &mut Watch, history: &Rows<StoredEvent>, event_id: String) {
    if w.held.contains(&event_id) {
        return;
    }
    w.held.push(event_id);
    if w.held.len() > HELD {
        let of_a_check = |id: &String| {
            let stored = history.get(id);
            stored.is_some_and(|e| e.event.category == Category::Ci)
        };
        let first = w.held.iter().position(of_a_check).unwrap_or(0);
        w.held.remove(first);
    }
}

/// Holds an event that was just stored, when its watch has nobody to tell.
pub(crate) fn keep(d: &mut Data, watch_id: &str, event_id: &str) {
    let unheard = |w: &Watch| !observed(d, watch_id, w);
    if d.watches.get(watch_id).is_some_and(unheard)
        && let Some(w) = d.watches.get_mut(watch_id)
    {
        hold(w, &d.event_history, event_id.to_owned());
    }
}

/// What a job would have told: whom, of which watch, and the events in order.
fn untold(job: &Job, gone: &[String]) -> Option<(String, String, Vec<String>)> {
    let (event, target, ids) = match job {
        Job::Notify { event, target } => (event, target, vec![event.event_id.clone()]),
        Job::ReviewNotify {
            event,
            target,
            payload,
            ..
        } => {
            let items = payload.items.iter().map(|i| i.event_id.clone());
            let failures = payload.failures.iter().map(|f| f.event_id.clone());
            let mut ids: Vec<_> = items.chain(failures).collect();
            if ids.is_empty() {
                ids.push(payload.event_id.clone());
            }
            (event, target, ids)
        }
        Job::Inbox(_) => return None,
    };
    gone.contains(&target.id)
        .then(|| (target.id.clone(), event.watch_id.clone(), ids))
}

/// Removes subscribers and their notifications. What they had not been told yet
/// stays with the watch.
pub(crate) fn leave(d: &mut Data, gone: &[String], default: &NotificationPolicy) {
    let left: Vec<Subscriber> = gone
        .iter()
        .filter_map(|id| d.subscribers.get(id).cloned())
        .collect();
    let mut open: Vec<_> = d
        .jobs
        .values()
        .filter_map(|job| untold(job, gone))
        .collect();
    // Jobs are kept by id; tell them in the order they happened.
    let at = |id: &String| d.event_history.get(id).map_or(0, |e| e.created_at);
    open.sort_by_key(|(.., ids)| ids.first().map(at));
    for id in gone {
        d.subscribers.remove(id);
    }
    d.jobs.retain(|_, job| untold(job, gone).is_none());
    for sub in &left {
        remember_named(d, sub);
    }
    let watches: Vec<String> = d
        .watches
        .iter()
        .filter(|(id, w)| left.iter().any(|s| counts(d, s, id, w)))
        // The next observer can be here before the last one has left. One with
        // a digest knows what it was told; the full stream would hear it twice.
        .filter(|(id, w)| {
            let mut staying = d.subscribers.values().filter(|s| counts(d, s, id, w));
            staying.all(|s| {
                notifications::effective(s, default).profile == NotificationProfile::AgentActionable
            })
        })
        .map(|(id, _)| id.clone())
        .collect();
    for watch_id in watches {
        // What an automation missed is not for the next observer of a chat.
        let left = left.iter().filter(|s| {
            let w = d.watches.get(&watch_id);
            w.is_some_and(|w| counts(d, s, &watch_id, w))
        });
        let left: Vec<&Subscriber> = left.collect();
        let ids: Vec<String> = open
            .iter()
            .filter(|(whom, of, _)| *of == watch_id && left.iter().any(|s| s.id == *whom))
            .flat_map(|(.., ids)| ids.clone())
            .collect();
        for sub in left {
            let key = state_key(&sub.id, &watch_id);
            let Some(mut state) = d.notification_state.get(&key).cloned() else {
                continue;
            };
            d.notification_state.remove(&key);
            let policy = notifications::effective(sub, default);
            for event in ids.iter().filter_map(|id| d.event_history.get(id)) {
                forget_told(&mut state, &event.event, &policy);
            }
            let kept = d
                .notification_state
                .entry(left_key(&watch_id))
                .or_insert_with(Default::default);
            kept.seen.extend(state.seen);
            kept.created_at = kept.created_at.max(state.created_at);
        }
        if let Some(w) = d.watches.get_mut(&watch_id) {
            for id in ids {
                hold(w, &d.event_history, id);
            }
        }
    }
}

/// Watches that are observed again and that have something for who does.
pub(crate) fn heard_again(d: &Data) -> Vec<String> {
    d.watches
        .iter()
        .filter(|(id, w)| {
            (!w.held.is_empty() || d.notification_state.contains_key(&left_key(id)))
                && observed(d, id, w)
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// Tells who observes again what was held, as one notification where the policy
/// has one. An automation that was there meanwhile has heard it.
pub(crate) fn tell(d: &mut Data, default: &NotificationPolicy, now: i64) {
    for watch_id in heard_again(d) {
        let left = d.notification_state.get(&left_key(&watch_id)).cloned();
        d.notification_state.remove(&left_key(&watch_id));
        let Some(w) = d.watches.get_mut(&watch_id) else {
            continue;
        };
        let held = std::mem::take(&mut w.held);
        let w = w.clone();
        let events: Vec<StoredEvent> = held
            .iter()
            .filter_map(|id| d.event_history.get(id).cloned())
            .collect();
        let listening: Vec<Subscriber> = d
            .subscribers
            .values()
            .filter(|s| counts(d, s, &watch_id, &w))
            .cloned()
            .collect();
        for sub in listening {
            if let Some(left) = &left {
                let key = state_key(&sub.id, &watch_id);
                let state = d
                    .notification_state
                    .entry(key)
                    .or_insert_with(Default::default);
                state.seen.extend(left.seen.iter().cloned());
                state.created_at = now;
            }
            let policy = notifications::effective(&sub, default);
            for stored in &events {
                notifications::route(d, &stored.event, &sub, &policy, now);
            }
        }
    }
}
