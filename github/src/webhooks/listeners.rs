//! A watch lives only while someone listens to it.
//!
//! Observers of `github::pr::on-event` are the listeners. When the last
//! observer that matched a watch goes away (its chat was deleted, or it was
//! disposed), the watch is stopped; cleanup then releases its tunnel lease and deletes the
//! repository hook once no live watch remains there. The tunnel stops
//! with its last lease.
//!
//! Somebody who observes every watch for good, such as an automation, neither
//! keeps the watch of a chat alive nor hears its news in its place: once an
//! observer has named a watch, only those that name it count.

use super::ends::StoppedBecause;
use super::types::{Data, EventFilter, Subscriber, Watch};
use chrono::{DateTime, Duration, Utc};
use std::collections::BTreeSet;

/// Whether an observer with this filter receives events of this watch.
/// Categories are ignored: a narrowed observer still listens to the watch.
pub fn listens(filter: &EventFilter, watch_id: &str, watch: &Watch) -> bool {
    filter.watch_id.as_ref().is_none_or(|v| v == watch_id)
        && filter
            .repo
            .as_ref()
            .is_none_or(|v| v.eq_ignore_ascii_case(&watch.spec.repo))
        && filter.number.is_none_or(|v| v == watch.spec.number)
}

/// Whether this observer receives events of this watch: it observes the
/// function of its kind, and its args match.
pub fn hears(sub: &Subscriber, watch_id: &str, watch: &Watch) -> bool {
    sub.topic == watch.spec.topic && listens(&sub.filter, watch_id, watch)
}

/// Whether an observer names this watch, as that of a chat does. One that
/// observes every watch, such as an automation, does not.
fn names(sub: &Subscriber, watch_id: &str, watch: &Watch) -> bool {
    sub.filter.watch_id.is_some() && hears(sub, watch_id, watch)
}

/// Remembers which watches a leaving observer named: nobody who does not name
/// them stands in for it.
pub fn remember_named(data: &mut Data, sub: &Subscriber) {
    if let Some(id) = &sub.filter.watch_id
        && data.watches.get(id).is_some_and(|w| names(sub, id, w))
        && let Some(w) = data.watches.get_mut(id)
    {
        w.named = true;
    }
}

/// Whether a watch lives for this observer and holds its news for it: for the
/// ones that name it. A watch that never had one goes by whoever hears it.
pub fn counts(data: &Data, sub: &Subscriber, watch_id: &str, watch: &Watch) -> bool {
    let named = || {
        let mut all = data.subscribers.values();
        watch.named || all.any(|s| names(s, watch_id, watch))
    };
    hears(sub, watch_id, watch) && (names(sub, watch_id, watch) || !named())
}

/// Whether an observer that the watch lives for is there now.
pub fn observed(data: &Data, watch_id: &str, watch: &Watch) -> bool {
    let mut all = data.subscribers.values();
    all.any(|s| counts(data, s, watch_id, watch))
}

/// Whether anybody receives the events of this watch now, an automation too.
pub fn heard(data: &Data, watch_id: &str, watch: &Watch) -> bool {
    let mut all = data.subscribers.values();
    all.any(|s| hears(s, watch_id, watch))
}

/// Live watches that a removed observer counted for and for which no remaining
/// one does. A watch nobody ever observed is never selected: only losing a
/// listener can orphan a watch.
pub fn orphaned(data: &Data, removed: &[Subscriber]) -> Vec<String> {
    data.watches
        .iter()
        .filter(|(id, w)| w.live() && removed.iter().any(|s| counts(data, s, id, w)))
        .filter(|(id, w)| !observed(data, id, w))
        .map(|(id, _)| id.clone())
        .collect()
}

/// Local subscribers to drop: those without an observer in `observed` that
/// were also absent at the previous reconciliation (`absent_before`), so an
/// observer the engine has not announced yet after a restart is never
/// dropped. `known` must be read before `observed`, so an observer added
/// meanwhile is never dropped. Returns the subscribers to drop and the ones
/// absent for the first time, to check again next time.
pub fn stale(
    known: &BTreeSet<String>,
    observed: &BTreeSet<String>,
    absent_before: &BTreeSet<String>,
) -> (Vec<String>, BTreeSet<String>) {
    let (stale, absent): (Vec<String>, Vec<String>) = known
        .difference(observed)
        .cloned()
        .partition(|id| absent_before.contains(id));
    (stale, absent.into_iter().collect())
}

/// Mark the watches a removed observer left without listeners (an earlier mark
/// is kept). They are not stopped yet: a one-shot observer is disposed
/// right after it fires, and its agent observes again at the end of its turn.
pub fn mark_orphans(data: &mut Data, removed: &[Subscriber], now: DateTime<Utc>) -> Vec<String> {
    let ids = orphaned(data, removed);
    for id in &ids {
        if let Some(w) = data.watches.get_mut(id) {
            w.orphaned_at.get_or_insert(now);
        }
    }
    ids
}

/// Stop marked watches still without listeners after `grace`; clear the mark
/// of those an observer listens to again. Returns the stopped ids.
pub fn expire_orphans(data: &mut Data, now: DateTime<Utc>, grace: Duration) -> Vec<String> {
    let marked: Vec<String> = data
        .watches
        .iter()
        .filter(|(_, w)| w.live() && w.orphaned_at.is_some())
        .map(|(id, _)| id.clone())
        .collect();
    let mut stopped = Vec::new();
    for id in marked {
        let Some(w) = data.watches.get(&id) else {
            continue;
        };
        let listened = observed(data, &id, w);
        let since = w.orphaned_at;
        let Some(w) = data.watches.get_mut(&id) else {
            continue;
        };
        if listened {
            w.orphaned_at = None;
        } else if since.is_some_and(|t| now - t >= grace) {
            w.end(StoppedBecause::NoObserver);
            stopped.push(id);
        }
    }
    stopped
}
