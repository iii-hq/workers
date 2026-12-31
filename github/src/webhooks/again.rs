//! `watch` with the id of a watch that has ended. It starts again, whatever
//! ended it, or its thing is done and nothing starts. Either way the
//! answer names what was found and nobody was told, and no event follows for it.

use std::collections::BTreeSet;

use super::actionable::state_key;
use super::ends::StoppedBecause;
use super::held::left_key;
use super::listeners::counts;
use super::notifications::{DigestItem, NotificationPolicy, NotificationState};
use super::*;

/// What a watch found and nobody was told.
#[derive(Debug, Default)]
pub(crate) struct Untold {
    /// The oldest first.
    items: Vec<DigestItem>,
    /// What a full notification had left out already.
    omitted: usize,
    /// How many an answer names: as many as a digest.
    max_items: usize,
    /// Every event that waits, also what is not worth telling, and the end.
    ids: BTreeSet<String>,
}

impl Untold {
    /// What the answer names of it now that `head` is the newest commit, and how
    /// many it leaves out.
    pub(crate) fn named(mut self, head: Option<&str>) -> (Vec<DigestItem>, usize) {
        self.items.retain(|i| notifications::is_current(i, head));
        let left_out = self.items.len().saturating_sub(self.max_items);
        // How the checks are is in the snapshot; the rest is named nowhere else.
        for _ in 0..left_out {
            let check = self.items.iter().position(|i| i.category == Category::Ci);
            self.items.remove(check.unwrap_or(self.items.len() - 1));
        }
        (self.items, self.omitted + left_out)
    }
    /// Nobody waits for it any more: it is named in an answer, or the watch was
    /// stopped. What an automation waits for besides stays.
    pub(crate) fn withdraw(&self, d: &mut Data, id: &str) {
        answered(d, id, &self.ids);
    }
}

/// An answer names these events: nobody the watch is for hears them again. An
/// automation beside them that hears of every watch had no answer, and does.
pub(super) fn answered(d: &mut Data, id: &str, events: &BTreeSet<String>) {
    let Some(w) = d.watches.get(id) else {
        return;
    };
    let there = d.subscribers.values().filter(|s| counts(d, s, id, w));
    let there: Vec<String> = there.map(|s| s.id.clone()).collect();
    held::withdraw(d, id, events, |target| there.contains(&target.id));
}

/// The ended watch `w` goes on with the values of `spec`, and its last event is
/// none any more.
pub(crate) fn start_again(d: &mut Data, mut w: Watch, spec: &WatchSpec) {
    w.spec = spec.clone();
    w.resume();
    d.watches.insert(spec.watch_id.clone(), w);
    held::take_back_end(d, &spec.watch_id);
}

/// What is held for the next observer of a watch, and what waits to be delivered
/// to those that are there, by the rules of each.
pub(crate) fn untold(d: &Data, id: &str, default: &NotificationPolicy) -> Untold {
    let Some(w) = d.watches.get(id) else {
        return Untold::default();
    };
    let is_there = |s: &&Subscriber| counts(d, s, id, w);
    let there = d.subscribers.values().filter(is_there);
    let mut there: Vec<Subscriber> = there.cloned().collect();
    if there.is_empty() {
        there.push(Subscriber {
            id: String::new(),
            topic: w.spec.topic,
            filter: EventFilter::default(),
        });
    }
    // Held events are routed as they will be, but aside. What an observer or the
    // one before it was told is no news.
    let mut aside = Data::default();
    let mut max_items = 0;
    for sub in &there {
        let policy = notifications::effective(sub, default);
        max_items = max_items.max(policy.max_items);
        // What is cut depends on the newest commit: see `named`.
        let whole = NotificationPolicy {
            max_items: usize::MAX,
            ..policy
        };
        let mut told = NotificationState::default();
        let key = state_key(&sub.id, id);
        for key in [&key, &left_key(id)] {
            if let Some(state) = d.notification_state.get(key) {
                told.seen.extend(state.seen.iter().cloned());
            }
        }
        aside.notification_state.insert(key, told);
        for stored in w.held.iter().filter_map(|id| d.event_history.get(id)) {
            notifications::route(&mut aside, &stored.event, sub, &whole, 0);
        }
    }
    let waits = d.jobs.values().filter(|job| match job {
        Job::Notify { event, target } | Job::ReviewNotify { event, target, .. } => {
            let target = d.subscribers.get(&target.id);
            event.watch_id == id && target.is_some_and(|s| is_there(&s))
        }
        Job::Inbox(_) => false,
    });

    let mut found = Untold {
        ids: w.held.iter().cloned().collect(),
        max_items,
        ..Default::default()
    };
    for job in waits.chain(aside.jobs.values()) {
        match job {
            Job::Notify { event, target } => {
                found.ids.insert(event.event_id.clone());
                let policy = notifications::effective(target, default);
                let full = items::FullEvent::new(event, &policy);
                found.items.extend(full.items);
            }
            Job::ReviewNotify { payload, .. } => {
                let mut event = (**payload).clone();
                items::list(&mut event);
                let ids = event.items.iter().map(|i| i.event_id.clone());
                found.ids.extend(ids);
                found.omitted += event.omitted_items;
                found.items.extend(event.items);
            }
            Job::Inbox(_) => {}
        }
    }
    // The end is in `stopped_because`, and a state is in the answer.
    let news = |kind: &str| kind != "snapshot" && StoppedBecause::told_as(kind).is_none();
    let mut seen = BTreeSet::new();
    let items = &mut found.items;
    items.retain(|i| news(&i.kind) && seen.insert(i.event_id.clone()));
    items.sort_by_cached_key(|i| {
        let at = d.event_history.get(&i.event_id).map(|e| e.created_at);
        (at, w.held.iter().position(|id| *id == i.event_id))
    });
    found
}

impl Service {
    /// `watch-status`. It never asks GitHub, also not who is signed in.
    pub(super) async fn watch_status(&self, id: &str) -> Result<WatchResponse> {
        Ok(self.status(id)?.naming(self.untold_after_end(id).await?))
    }

    /// What an ended watch found and nobody was told. A running one tells it.
    pub(super) async fn untold_after_end(&self, id: &str) -> Result<Untold> {
        let d = self.store()?.read()?;
        if d.watches.get(id).is_none_or(Watch::live) {
            return Ok(Untold::default());
        }
        let mut policy = self.cell.read().await.webhooks.notifications.clone();
        let epoch = crate::token::installed().epoch();
        let me = SELF_LOGIN.lock().unwrap().clone();
        policy.resolved_self = me.filter(|(_, seen)| *seen == epoch).map(|(me, _)| me);
        Ok(untold(&d, id, &policy))
    }

    /// With webhooks: how the pull request of an ended watch is now, when the call
    /// for it with this `stop_on` has nothing left to wait for. A read that fails
    /// leaves the watch as it ended.
    pub(super) async fn done_by_now(&self, w: &Watch, stop_on: StopOn) -> Result<Option<Snapshot>> {
        let endpoint = format!("repos/{}/pulls/{}", w.spec.repo, w.spec.number);
        let pr = self.api("GET", &endpoint, None).await;
        match pr.and_then(|pr| normalize::snapshot(&pr, &w.snapshot)) {
            Ok(now) => Ok(normalize::done(&now, stop_on).then_some(now)),
            Err(e) => {
                self.watch_error(&w.spec.watch_id, &e)?;
                Err(e)
            }
        }
    }

    /// What the ended watch `w` was about is done: `now` is how it is.
    pub(super) async fn already_done(&self, mut w: Watch, now: Snapshot) -> Result<Untold> {
        let policy = self.policy(&self.store()?.read()?).await;
        w.snapshot = now;
        // A cleanup that still has to be done stays to be done.
        let cleanup = w.status == WatchState::CleanupPending;
        w.end(StoppedBecause::Done);
        if cleanup {
            w.status = WatchState::CleanupPending;
        } else {
            w.error = None;
        }
        self.store()?.change(|d| {
            let id = w.spec.watch_id.clone();
            d.watches.insert(id.clone(), w);
            let found = untold(d, &id, &policy);
            found.withdraw(d, &id);
            Ok(found)
        })
    }
}
