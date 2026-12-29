//! What a bot changes in a comment it wrote before, which some do again and
//! again. It waits until the comment stands still, and then only the last text is
//! told: without webhooks once a later look finds it unchanged, with them after
//! `max_wait_ms` without another edit.
//!
//! It waits as a job of its own, so it goes where a digest goes: over a restart,
//! and to the next observer when this one leaves. Nobody publishes that job.

use std::collections::BTreeSet;

use super::actionable::{Actionable, actionable, digest_of, state_key, tell};
use super::notifications::{NotificationPolicy, effective};
use super::types::{Data, Job, PrEvent, Subscriber};

/// A bot that never stops editing is told after so long, in milliseconds.
const LONGEST: i64 = 30 * 60 * 1000;
/// How long an edit has to be known before a look says that it stands still: no
/// two looks of the clock are closer together, but one of a `watch` call can be.
pub(super) const STILL: i64 = 60 * 1000;
const WAITS: &str = "edit:";

/// Whether this job is an edit that waits. Its `payload` lists the last one, and
/// has the `event_id` of the first: a next observer goes on counting from there.
pub(super) fn waits(job_id: &str) -> bool {
    job_id.starts_with(WAITS)
}
fn job_id(state_key: &str, comment: &str) -> String {
    format!("{WAITS}{state_key}:{comment}")
}

/// The watches with an edit that waits. Only a whole look says that it stands
/// still.
pub(super) fn watches(data: &Data) -> BTreeSet<&str> {
    let waiting = data.jobs.iter().filter(|(id, _)| waits(id));
    let of = waiting.filter_map(|(_, job)| match job {
        Job::ReviewNotify { event, .. } => Some(event.watch_id.as_str()),
        _ => None,
    });
    of.collect()
}

/// Whether a later text than that of `event` waits in this job: a delivery that
/// failed comes again, and what was held comes late.
fn has_later(data: &Data, job_id: &str, event: &PrEvent) -> bool {
    let Some(Job::ReviewNotify { event: last, .. }) = data.jobs.get(job_id) else {
        return false;
    };
    event.changed_at.is_some() && event.changed_at < last.changed_at
}

/// Under which it is remembered when the last text that was told of a comment was
/// written.
fn told_of(comment: &str) -> String {
    format!("edit-told:{comment}:")
}
/// The same with the time of `event`.
pub(super) fn told_mark(event: &PrEvent) -> String {
    let at = event.changed_at.as_deref().unwrap_or_default();
    format!("{}{at}", told_of(&event.entity))
}
/// Whether a later text of the same comment was told already.
pub(super) fn is_outdated(data: &Data, event: &PrEvent, sub: &Subscriber) -> bool {
    let state = data
        .notification_state
        .get(&state_key(&sub.id, &event.watch_id));
    let (Some(at), Some(state)) = (event.changed_at.as_deref(), state) else {
        return false;
    };
    let told = told_of(&event.entity);
    let mut last = state.seen.iter().filter_map(|s| s.strip_prefix(&told));
    event.kind.starts_with("issue_comment:") && last.any(|last| at < last)
}

/// Puts an edit in the place of the one before it.
pub(super) fn wait(
    data: &mut Data,
    event: &PrEvent,
    sub: &Subscriber,
    policy: &NotificationPolicy,
    now: i64,
    found: Actionable,
) {
    let key = state_key(&sub.id, &event.watch_id);
    let id = job_id(&key, &event.entity);
    if has_later(data, &id, event) {
        return;
    }
    let state = data.notification_state.get(&key);
    if state.is_some_and(|s| s.seen.contains(&found.semantic)) {
        // It is back to what was told.
        data.jobs.remove(&id);
        return;
    }
    // One that was held for this observer is older than now.
    let stored = data.event_history.get(&event.event_id);
    let at = stored.map_or(now, |e| e.created_at);
    let mut since = at;
    let mut payload = digest_of(event);
    payload.items.push(found.item);
    if let Some(Job::ReviewNotify {
        event: last,
        payload: before,
        first_at,
        ..
    }) = data.jobs.get(&id)
    {
        if last.detail == event.detail {
            return;
        }
        payload.event_id.clone_from(&before.event_id);
        since = first_at.unwrap_or(at);
    }
    let quiet = at.saturating_add(policy.max_wait_ms as i64);
    data.jobs.insert(
        id,
        Job::ReviewNotify {
            event: Box::new(event.clone()),
            target: Box::new(sub.clone()),
            payload: Box::new(payload),
            due_at: quiet.min(since.saturating_add(LONGEST)),
            first_at: Some(since),
        },
    );
}

/// The comment of `event` says something else now, or is gone: what it said
/// before is no news any more. A later text stays.
pub(super) fn forget(data: &mut Data, event: &PrEvent, sub: &Subscriber) {
    if event.kind.starts_with("issue_comment:") {
        let id = job_id(&state_key(&sub.id, &event.watch_id), &event.entity);
        if !has_later(data, &id, event) {
            data.jobs.remove(&id);
        }
    }
}

/// A look found all `comments` there are: what waits of another one is gone.
pub(super) fn drop_gone(data: &mut Data, watch_id: &str, comments: &BTreeSet<String>) {
    data.jobs.retain(|id, job| match job {
        Job::ReviewNotify { event, .. } if waits(id) && event.watch_id == watch_id => {
            comments.contains(&event.entity)
        }
        _ => true,
    });
}

/// Tells an edit that waited.
fn let_out(data: &mut Data, id: &str, sub: &Subscriber, policy: &NotificationPolicy, now: i64) {
    let Some(Job::ReviewNotify { event, .. }) = data.jobs.get(id).cloned() else {
        return;
    };
    data.jobs.remove(id);
    if let Some(found) = actionable(&event, policy) {
        tell(data, &event, sub, policy, now, found);
        let key = state_key(&sub.id, &event.watch_id);
        if let Some(state) = data.notification_state.get_mut(&key) {
            let told = told_of(&event.entity);
            state.seen.retain(|s| !s.starts_with(&told));
            state.seen.insert(told_mark(&event));
        }
    }
}

/// The watch ends: whatever waits for this observer is told before that.
pub(super) fn let_all_out(
    data: &mut Data,
    watch_id: &str,
    sub: &Subscriber,
    policy: &NotificationPolicy,
    now: i64,
) {
    let all = job_id(&state_key(&sub.id, watch_id), "");
    let ids = data.jobs.keys().filter(|id| id.starts_with(&all));
    let ids: Vec<String> = ids.cloned().collect();
    for id in ids {
        let_out(data, &id, sub, policy, now);
    }
}

/// Tells the edits that have waited for too long, and those that `stood_still`,
/// which gets the last edit, when its quiet time is over and when it came.
pub(super) fn settle(
    data: &mut Data,
    default: &NotificationPolicy,
    now: i64,
    stood_still: impl Fn(&PrEvent, i64, i64) -> bool,
) {
    let mut ready = Vec::new();
    for (id, job) in data.jobs.iter().filter(|(id, _)| waits(id)) {
        if let Job::ReviewNotify {
            event,
            target,
            due_at,
            first_at,
            ..
        } = job
        {
            let too_long = first_at.is_some_and(|since| now - since >= LONGEST);
            let stored = data.event_history.get(&event.event_id);
            let came = stored.map_or(now, |e| e.created_at);
            if too_long || stood_still(event, *due_at, came) {
                ready.push((id.clone(), target.id.clone()));
            }
        }
    }
    for (id, target) in ready {
        let Some(sub) = data.subscribers.get(&target).cloned() else {
            data.jobs.remove(&id);
            continue;
        };
        let policy = effective(&sub, default);
        let_out(data, &id, &sub, &policy, now);
    }
}
