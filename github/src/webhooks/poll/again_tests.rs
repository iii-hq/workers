//! `watch` with the id of a watch that has ended, without webhooks.
use super::tests::{Fake, again, ask_for_all_passed, check, comment, set_checks};
use super::*;
use crate::webhooks::ends::StoppedBecause;
use crate::webhooks::notifications::{DigestItem, NotificationPolicy};

const WORDS: &str = "one more thing";

/// Its observers get digests. Without `ignore_self`, which would ask GitHub who
/// is signed in.
pub(super) async fn watched() -> Fake {
    let fake = Fake::started().await;
    let mut cfg = (**fake.s.cell.read().await).clone();
    cfg.webhooks.notifications = NotificationPolicy {
        ignore_self: false,
        ..NotificationPolicy::actionable()
    };
    *fake.s.cell.write().await = Arc::new(cfg);
    fake
}
async fn finds(fake: &Fake, id: u64, at: &str, words: &str) {
    let found = comment(id, at, words);
    fake.pr(|pr| pr["comments"]["nodes"] = json!([found]));
    fake.s.poll(true).await.unwrap();
}
async fn observer_leaves(fake: &Fake) {
    let gone = ["observer-of-w1".to_string()];
    fake.s.drop_subscribers(&gone).await.unwrap();
}
/// `w1` had found a comment and told nobody when it expired. `back`: somebody
/// observes it again, and the comment waits for its digest.
async fn expired(back: bool) -> Fake {
    let fake = watched().await;
    finds(&fake, 1, "2026-01-01T04:00:00Z", WORDS).await;
    observer_leaves(&fake).await;
    fake.change(|d| {
        let w = d.watches.get_mut("w1").unwrap();
        w.spec.expires_at = Utc::now() - chrono::Duration::seconds(1);
    });
    fake.s.maintain().await.unwrap();
    if back {
        fake.observe("w1");
        fake.s.maintain().await.unwrap();
        assert_eq!(data(&fake).jobs.len(), 1);
    }
    fake
}
fn data(fake: &Fake) -> Data {
    fake.s.store().unwrap().read().unwrap()
}
/// What each comment says; of anything else its kind.
fn words(items: &[DigestItem]) -> Vec<String> {
    let body = |i: &'_ DigestItem| i.detail.as_ref().and_then(|d| d.body.clone());
    let said = items.iter().map(|i| body(i).unwrap_or(i.kind.clone()));
    said.collect()
}

#[tokio::test]
async fn whatever_ended_it_the_same_call_starts_it_with_its_values() {
    for because in [
        StoppedBecause::Done,
        StoppedBecause::Expired,
        StoppedBecause::Unwatched,
        StoppedBecause::NoObserver,
        StoppedBecause::Unreadable,
        StoppedBecause::NoProgress,
    ] {
        let fake = Fake::started().await;
        fake.change(|d| d.watches.get_mut("w1").unwrap().end(because));
        let later = Utc::now() + chrono::Duration::days(9);
        let fields = json!({ "expires_at": later, "events": ["comments"], "stop_on": "closed" });
        let answer = again(&fake, fields).await.unwrap();
        assert_eq!(answer.status, WatchState::Active, "{because:?}");
        assert_eq!(answer.stopped_because, None);
        let spec = data(&fake).watches["w1"].spec.clone();
        assert_eq!((spec.expires_at, spec.stop_on), (later, StopOn::Closed));
        assert!(spec.events.iter().eq([&Category::Comments]));
        finds(&fake, 1, "2026-01-01T04:00:00Z", WORDS).await;
        assert_eq!(fake.kinds(), ["issue_comment:created"], "{because:?}");
    }
}

#[tokio::test]
async fn what_nobody_was_told_is_in_the_answer_and_in_no_event() {
    for back in [false, true] {
        let fake = expired(back).await;
        // Asked as often as you like, and whoever is there.
        for _ in 0..2 {
            let status = fake.s.watch_status("w1").await.unwrap();
            assert_eq!(status.status, WatchState::Expired);
            assert_eq!(status.stopped_because, Some(StoppedBecause::Expired));
            assert_eq!(words(&status.untold), [WORDS], "{back}");
        }
        if !back {
            fake.observe("w1");
        }
        let answer = again(&fake, json!({})).await.unwrap();
        assert_eq!(answer.status, WatchState::Active);
        assert_eq!(answer.stopped_because, None);
        assert_eq!(words(&answer.untold), [WORDS], "{back}");
        fake.s.maintain().await.unwrap();
        let d = data(&fake);
        assert!(d.jobs.is_empty() && d.watches["w1"].held.is_empty());
        let running = again(&fake, json!({})).await.unwrap();
        assert!(running.untold.is_empty());
        // What comes now is an event, with an id of its own.
        finds(&fake, 2, "2026-01-01T05:00:00Z", "and another").await;
        let d = data(&fake);
        let Some(Job::ReviewNotify { payload, .. }) = d.jobs.values().next() else {
            panic!("a digest");
        };
        assert_eq!(words(&payload.items), ["and another"]);
        assert_ne!(payload.items[0].event_id, answer.untold[0].event_id);
        assert_ne!(payload.event_id, answer.untold[0].event_id);
    }
}

#[tokio::test]
async fn on_a_pull_request_that_is_done_nothing_starts() {
    for (state, merged, stop_on) in [
        ("MERGED", true, "merged"),
        ("MERGED", true, "closed"),
        ("CLOSED", false, "closed"),
    ] {
        let fake = expired(false).await;
        fake.observe("w1");
        fake.pr(|pr| {
            pr["state"] = json!(state);
            pr["merged"] = json!(merged);
            pr["updatedAt"] = json!("2026-01-02T00:00:00Z");
        });
        let call = json!({ "stop_on": stop_on });
        let answer = again(&fake, call.clone()).await.unwrap();
        assert_eq!(answer.status, WatchState::Completed, "{state} {stop_on}");
        assert_eq!(answer.stopped_because, Some(StoppedBecause::Done));
        assert_eq!(answer.snapshot.state.as_deref(), Some("closed"));
        assert_eq!(answer.snapshot.merged, merged);
        assert_eq!(words(&answer.untold), [WORDS]);
        let asked = fake.calls().len();
        fake.s.maintain().await.unwrap();
        fake.s.poll(true).await.unwrap();
        assert_eq!(fake.calls().len(), asked);
        let d = data(&fake);
        assert!(d.jobs.is_empty(), "no event follows");
        assert!(d.watches["w1"].held.is_empty());
        if !merged {
            // Opened again it can be watched again.
            fake.pr(|pr| {
                pr["state"] = json!("OPEN");
                pr["updatedAt"] = json!("2026-01-03T00:00:00Z");
            });
            let answer = again(&fake, call).await.unwrap();
            assert_eq!(answer.status, WatchState::Active);
        }
    }
}

/// Who is told what: the observer, and the kinds of what it hears.
fn heard(fake: &Fake) -> Vec<(String, String)> {
    let jobs = data(fake).jobs;
    let heard = jobs.values().flat_map(|job| match job {
        Job::Notify { event, target } => vec![(target.id.clone(), event.kind.clone())],
        Job::ReviewNotify {
            payload, target, ..
        } => {
            let kinds = payload.items.iter().map(|i| i.kind.clone());
            kinds.map(|kind| (target.id.clone(), kind)).collect()
        }
        Job::Inbox(_) => vec![],
    });
    heard.collect()
}
fn hears_every_watch(fake: &Fake) {
    fake.change(|d| {
        let every = Subscriber {
            id: "log".into(),
            topic: Default::default(),
            filter: EventFilter::default(),
        };
        d.subscribers.insert("log".into(), every);
    });
}
fn becomes(fake: &Fake, state: &str) {
    fake.pr(|pr| {
        pr["state"] = json!(state);
        pr["merged"] = json!(state == "MERGED");
        pr["updatedAt"] = json!("2026-01-02T00:00:00Z");
    });
}

// Prevents: an event, and with it a turn, that says once more what the answer to
// the same call has just said. An automation had no answer.
#[tokio::test]
async fn a_new_watch_of_one_that_is_done_says_so_in_its_answer_alone() {
    for (state, stop_on, end) in [
        ("MERGED", "merged", Some("merged")),
        ("MERGED", "closed", Some("merged")),
        ("CLOSED", "closed", Some("closed")),
        ("CLOSED", "merged", None),
    ] {
        let fake = Fake::new().await;
        hears_every_watch(&fake);
        becomes(&fake, state);
        let answer = again(&fake, json!({ "stop_on": stop_on })).await.unwrap();
        assert_eq!(answer.snapshot.state.as_deref(), Some("closed"));
        assert!(answer.untold.is_empty());
        fake.s.maintain().await.unwrap();
        fake.s.poll(true).await.unwrap();
        let heard = heard(&fake);
        let Some(end) = end else {
            assert_eq!(answer.status, WatchState::Active);
            assert!(heard.iter().all(|(_, kind)| kind == "snapshot"));
            continue;
        };
        assert_eq!(answer.status, WatchState::Completed, "{state} {stop_on}");
        assert_eq!(answer.stopped_because, Some(StoppedBecause::Done));
        assert_eq!(heard, [("log".to_string(), end.to_string())]);
        assert!(data(&fake).watches["w1"].held.is_empty());
    }
}

// Prevents: a merge that nobody hears of, because the worker stopped before it
// could answer the call that started the watch.
#[tokio::test]
async fn a_merge_that_no_answer_named_is_told() {
    for asks_again in [false, true] {
        let fake = Fake::new().await;
        becomes(&fake, "MERGED");
        fake.stopped_while_asking(fake.watch("w1", 1)).await;
        fake.restart().await;
        if asks_again {
            // Before the worker looked by itself: the answer names it after all.
            let answer = again(&fake, json!({})).await.unwrap();
            assert_eq!(answer.status, WatchState::Completed);
            assert!(heard(&fake).is_empty());
        } else {
            fake.s.poll(true).await.unwrap();
            let end = ("observer-of-w1".to_string(), "merged".to_string());
            assert_eq!(heard(&fake), [end]);
        }
    }
}

// Prevents: a comment written after such an answer that counts as an old one.
#[tokio::test]
async fn what_comes_after_an_answer_that_it_is_done_is_news() {
    let fake = Fake::new().await;
    becomes(&fake, "CLOSED");
    let call = json!({ "stop_on": "closed" });
    let answer = again(&fake, call.clone()).await.unwrap();
    assert_eq!(answer.status, WatchState::Completed);
    becomes(&fake, "OPEN");
    let found = comment(1, "2026-01-03T00:00:00Z", WORDS);
    fake.pr(|pr| {
        pr["comments"]["nodes"] = json!([found]);
        pr["updatedAt"] = json!("2026-01-03T00:00:00Z");
    });
    let answer = again(&fake, call).await.unwrap();
    assert_eq!(answer.status, WatchState::Active);
    let news = ("observer-of-w1".into(), "issue_comment:created".into());
    assert!(heard(&fake).contains(&news), "{:?}", heard(&fake));
}

#[tokio::test]
async fn on_a_closed_one_it_starts_again_to_wait_for_the_merge() {
    let fake = expired(false).await;
    fake.observe("w1");
    fake.pr(|pr| {
        pr["state"] = json!("CLOSED");
        pr["updatedAt"] = json!("2026-01-02T00:00:00Z");
    });
    let answer = again(&fake, json!({ "stop_on": "merged" })).await.unwrap();
    assert_eq!(answer.status, WatchState::Active);
    assert_eq!(answer.stopped_because, None);
    assert_eq!(answer.snapshot.state.as_deref(), Some("closed"));
    assert_eq!(words(&answer.untold), [WORDS]);
    fake.pr(|pr| {
        pr["state"] = json!("MERGED");
        pr["merged"] = json!(true);
        pr["updatedAt"] = json!("2026-01-03T00:00:00Z");
    });
    fake.s.poll(true).await.unwrap();
    let status = fake.s.status("w1").unwrap();
    assert_eq!(status.stopped_because, Some(StoppedBecause::Done));
    let d = data(&fake);
    let Some(Job::ReviewNotify { payload, .. }) = d.jobs.values().next() else {
        panic!("a digest");
    };
    assert!(payload.final_event);
    assert_eq!(payload.items.last().unwrap().kind, "merged");
}

#[tokio::test]
async fn a_merge_is_known_without_asking_again() {
    let fake = watched().await;
    fake.pr(|pr| {
        pr["state"] = json!("MERGED");
        pr["merged"] = json!(true);
        pr["updatedAt"] = json!("2026-01-02T00:00:00Z");
    });
    fake.s.poll(true).await.unwrap();
    fake.edit(|state| state["fail"] = json!("error connecting to api.github.com"));
    let asked = fake.calls().len();
    let answer = again(&fake, json!({})).await.unwrap();
    assert_eq!(answer.status, WatchState::Completed);
    assert_eq!(answer.stopped_because, Some(StoppedBecause::Done));
    assert!(answer.snapshot.merged);
    assert_eq!(fake.calls().len(), asked);
}

#[tokio::test]
async fn a_failed_check_of_an_older_commit_is_not_named_nor_takes_a_place() {
    let fake = watched().await;
    let mut cfg = (**fake.s.cell.read().await).clone();
    cfg.webhooks.notifications.max_items = 1;
    *fake.s.cell.write().await = Arc::new(cfg);
    observer_leaves(&fake).await;
    // The check comes first, but the answer has room for one: the comment.
    fake.pr(|pr| set_checks(pr, json!([check(7, "tests", Some("FAILURE"))])));
    again(&fake, json!({})).await.unwrap();
    let found = comment(1, "2026-01-01T04:00:00Z", WORDS);
    fake.pr(|pr| pr["comments"]["nodes"] = json!([found]));
    again(&fake, json!({})).await.unwrap();
    fake.change(|d| {
        let w = d.watches.get_mut("w1").unwrap();
        w.end(StoppedBecause::NoObserver);
    });
    let status = fake.s.watch_status("w1").await.unwrap();
    assert_eq!(words(&status.untold), [WORDS]);
    assert_eq!(status.omitted_untold, 1);
    // The agent has pushed when it asks again, so the check does not count.
    fake.pr(|pr| {
        pr["headRefOid"] = json!("head-2");
        pr["updatedAt"] = json!("2026-01-02T00:00:00Z");
        set_checks(pr, json!([]));
    });
    let answer = again(&fake, json!({})).await.unwrap();
    assert_eq!(answer.snapshot.head_sha.as_deref(), Some("head-2"));
    assert_eq!(words(&answer.untold), [WORDS]);
    assert_eq!(answer.omitted_untold, 0);
}

#[tokio::test]
async fn each_observer_that_is_there_has_its_news_named() {
    let fake = expired(false).await;
    // The first of them wants to hear of checks alone.
    let id = "checks-of-w1".to_string();
    let filter = EventFilter {
        watch_id: Some("w1".into()),
        categories: Some([Category::Ci].into()),
        ..Default::default()
    };
    fake.change(|d| {
        let topic = Default::default();
        d.subscribers
            .insert(id.clone(), Subscriber { id, topic, filter });
    });
    fake.observe("w1");
    let answer = again(&fake, json!({})).await.unwrap();
    assert_eq!(words(&answer.untold), [WORDS]);
}

#[tokio::test]
async fn a_worker_that_stops_during_the_look_leaves_the_watch_ended() {
    let fake = expired(true).await;
    fake.stopped_while_asking(again(&fake, json!({}))).await;
    let status = fake.s.watch_status("w1").await.unwrap();
    assert_eq!(status.status, WatchState::Expired);
    assert_eq!(status.stopped_because, Some(StoppedBecause::Expired));
    assert_eq!(words(&status.untold), [WORDS]);
    // So the last event that still waits for its observer is true.
    let d = data(&fake);
    let Some(Job::ReviewNotify { payload, .. }) = d.jobs.values().next() else {
        panic!("a digest");
    };
    assert!(payload.final_event);
    let answer = again(&fake, json!({})).await.unwrap();
    assert_eq!(answer.status, WatchState::Active);
    assert_eq!(words(&answer.untold), [WORDS]);
    assert!(data(&fake).jobs.is_empty());
}

// Prevents: news that is taken out of what waits and never named, because the
// worker stopped while it asked for the required checks.
#[tokio::test]
async fn a_worker_that_stops_while_it_asks_what_is_required_loses_no_news() {
    let fake = expired(false).await;
    fake.observe("w1");
    ask_for_all_passed(&fake);
    fake.pr(|pr| {
        pr["mergeStateStatus"] = json!("BLOCKED");
        set_checks(pr, json!([check(7, "tests", Some("SUCCESS"))]));
    });
    fake.stopped_at(json!("rules"), again(&fake, json!({})))
        .await;
    let status = fake.s.watch_status("w1").await.unwrap();
    assert_eq!(status.stopped_because, Some(StoppedBecause::Expired));
    assert_eq!(words(&status.untold), [WORDS]);
    let answer = again(&fake, json!({})).await.unwrap();
    assert_eq!(answer.status, WatchState::Active);
    assert_eq!(words(&answer.untold), [WORDS]);
}

#[tokio::test]
async fn a_call_that_cannot_read_costs_no_news() {
    let fake = expired(false).await;
    fake.edit(|state| state["nodes"].as_object_mut().unwrap().clear());
    assert!(again(&fake, json!({})).await.is_err());
    let status = fake.s.watch_status("w1").await.unwrap();
    assert_eq!(status.stopped_because, Some(StoppedBecause::Expired));
    assert_eq!(words(&status.untold), [WORDS]);
}

#[tokio::test]
async fn after_unwatch_nothing_is_untold() {
    for back in [false, true] {
        let fake = expired(back).await;
        let request = serde_json::from_value(json!({ "watch_id": "w1" })).unwrap();
        fake.s.unwatch(request).await.unwrap();
        let status = fake.s.watch_status("w1").await.unwrap();
        assert!(status.untold.is_empty(), "{back}");
        fake.observe("w1");
        fake.s.maintain().await.unwrap();
        assert!(data(&fake).jobs.is_empty(), "{back}");
    }
}

#[tokio::test]
async fn what_an_automation_waits_for_is_its_own() {
    let fake = watched().await;
    let id = "audit".to_string();
    let filter = EventFilter {
        notifications: Some(NotificationPolicy::default()),
        ..Default::default()
    };
    fake.change(|d| {
        let topic = Default::default();
        d.subscribers
            .insert(id.clone(), Subscriber { id, topic, filter });
    });
    finds(&fake, 1, "2026-01-01T04:00:00Z", WORDS).await;
    observer_leaves(&fake).await;
    fake.change(|d| {
        let w = d.watches.get_mut("w1").unwrap();
        w.end(StoppedBecause::NoObserver);
    });
    fake.observe("w1");
    let answer = again(&fake, json!({})).await.unwrap();
    assert_eq!(words(&answer.untold), [WORDS]);
    let d = data(&fake);
    let targets = d.jobs.values().map(|job| match job {
        Job::Notify { target, .. } | Job::ReviewNotify { target, .. } => target.id.as_str(),
        Job::Inbox(_) => "",
    });
    assert_eq!(targets.collect::<Vec<_>>(), ["audit"]);
}
