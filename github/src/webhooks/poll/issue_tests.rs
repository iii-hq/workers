//! Watching an issue, against `tests/fixtures/graph-gh.py`.
use super::tests::{Fake, comment};
use super::*;
use crate::webhooks::ends::StoppedBecause;
use crate::webhooks::issues::{IssueWatchRequest, IssueWatchResponse, ON_ISSUE_EVENT_FN};
use crate::webhooks::notifications::NotificationPolicy;

const URL: &str = "https://github.com/owner/repo/issues/7";

fn issue() -> Value {
    json!({
        "title": "It crashes", "url": URL, "state": "OPEN", "stateReason": null,
        "updatedAt": "2026-01-01T00:00:00Z", "assignees": { "nodes": [] },
        "comments": { "nodes": [] }, "acts": { "nodes": [] }, "closers": { "nodes": [] },
    })
}
fn act(kind: &str, at: &str, actor: &str) -> Value {
    json!({ "__typename": kind, "id": format!("{kind}-{at}"), "createdAt": at,
        "actor": { "__typename": "User", "login": actor }, "assignee": { "login": "me" } })
}
fn set(fake: &Fake, f: impl FnOnce(&mut Value)) {
    fake.edit(|state| f(&mut state["nodes"]["owner/repo#7"]));
}
async fn watch(fake: &Fake, stop_on: &str) -> Result<IssueWatchResponse> {
    let request = json!({ "watch_id": "i1", "issue_url": URL, "stop_on": stop_on,
        "expires_at": Utc::now() + chrono::Duration::days(1) });
    let request: IssueWatchRequest = serde_json::from_value(request).unwrap();
    let untold = fake.s.start(request.validate()?).await?;
    Ok(fake.s.issue_status("i1")?.naming(untold))
}
/// An issue that somebody observes.
async fn observed() -> Fake {
    let fake = Fake::new().await;
    fake.edit(|state| state["nodes"]["owner/repo#7"] = issue());
    let filter = EventFilter {
        watch_id: Some("i1".into()),
        ..Default::default()
    };
    fake.change(|d| {
        let id = "observer-of-i1".to_string();
        let topic = Topic::Issue;
        d.subscribers
            .insert(id.clone(), Subscriber { id, topic, filter });
    });
    fake
}
/// And that is watched already.
async fn started(stop_on: &str) -> Fake {
    let fake = observed().await;
    watch(&fake, stop_on).await.unwrap();
    assert_eq!(fake.kinds(), ["snapshot"]);
    fake
}
const NONE: [&str; 0] = [];

#[tokio::test]
async fn an_issue_is_watched_until_it_is_closed() {
    let fake = started("closed").await;
    assert_eq!(fake.s.issue_status("i1").unwrap().title, "owner/repo#7");
    let at = "2026-01-01T01:00:00Z";
    set(&fake, |issue| {
        issue["comments"]["nodes"] = json!([comment(1, at, "me too")]);
        issue["acts"]["nodes"] = json!([act("AssignedEvent", at, "boss")]);
        issue["assignees"]["nodes"] = json!([{ "login": "me" }]);
        issue["closers"]["nodes"] = json!([{ "number": 9, "title": "Fix it", "merged": true,
            "url": "https://github.com/owner/repo/pull/9", "mergedAt": at,
            "mergedBy": { "__typename": "User", "login": "boss" }, "repository": { "nameWithOwner": "owner/repo" } }]);
    });
    fake.s.poll(true).await.unwrap();
    let news = [
        "issue_comment:created",
        "issues:assigned",
        "linked_pull_request:merged",
    ];
    assert_eq!(fake.kinds(), news);
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), NONE, "once");
    let snapshot = fake.s.issue_status("i1").unwrap().snapshot;
    assert_eq!(snapshot.assignees, ["me"]);
    assert!(snapshot.linked_pull_requests[0].merged);

    set(&fake, |issue| {
        issue["state"] = json!("CLOSED");
        issue["stateReason"] = json!("COMPLETED");
        issue["acts"]["nodes"] = json!([act("ClosedEvent", "2026-01-01T02:00:00Z", "boss")]);
    });
    fake.s.poll(true).await.unwrap();
    let told = fake.told();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].final_event && told[0].kind == "closed" && told[0].topic == Topic::Issue);
    assert_eq!(told[0].detail.actor.as_deref(), Some("boss"));
    let status = fake.s.issue_status("i1").unwrap();
    assert_eq!(status.status, WatchState::Completed);
    assert_eq!(status.stopped_because, Some(StoppedBecause::Done));
}

#[tokio::test]
async fn closing_and_reopening_are_told_while_the_watch_goes_on() {
    let fake = started("expiry").await;
    // Both between two looks.
    set(&fake, |issue| {
        issue["acts"]["nodes"] = json!([
            act("ClosedEvent", "2026-01-01T01:00:00Z", "boss"),
            act("ReopenedEvent", "2026-01-01T01:01:00Z", "boss"),
        ]);
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["issues:closed", "issues:reopened"]);
    assert_eq!(
        fake.s.issue_status("i1").unwrap().status,
        WatchState::Active
    );
}

/// The state of the look before must not end the watch: the issue is open.
#[tokio::test]
async fn a_reopened_issue_watched_until_it_is_closed_goes_on() {
    let fake = started("expiry").await;
    let closed = act("ClosedEvent", "2026-01-01T01:00:00Z", "boss");
    set(&fake, |issue| {
        issue["state"] = json!("CLOSED");
        issue["acts"]["nodes"] = json!([closed]);
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["issues:closed"]);

    let at = "2026-01-01T02:00:00Z";
    set(&fake, |issue| {
        issue["state"] = json!("OPEN");
        issue["comments"]["nodes"] = json!([comment(1, at, "still there")]);
        issue["acts"]["nodes"] = json!([closed, act("ReopenedEvent", at, "boss")]);
    });
    watch(&fake, "closed").await.unwrap();
    fake.s.poll(true).await.unwrap();
    let told = fake.told();
    assert!(told.iter().all(|event| !event.final_event), "{told:?}");
    let comment = told.iter().find(|e| e.kind == "issue_comment:created");
    assert_eq!(comment.unwrap().snapshot.state.as_deref(), Some("open"));
    let status = fake.s.issue_status("i1").unwrap();
    assert_eq!(status.status, WatchState::Active);
    assert_eq!(status.stopped_because, None);

    let again = act("ClosedEvent", "2026-01-01T03:00:00Z", "boss");
    set(&fake, |issue| {
        issue["state"] = json!("CLOSED");
        issue["acts"]["nodes"] = json!([closed, again]);
    });
    fake.s.poll(true).await.unwrap();
    let told = fake.told();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].final_event);
}

#[tokio::test]
async fn what_the_login_may_not_read_of_an_issue_is_said_in_health() {
    let fake = started("closed").await;
    let error = || fake.s.issue_status("i1").unwrap().health.last_error;
    fake.edit(|state| state["kept"]["owner/repo#7"] = json!("needs a wider scope"));
    fake.s.poll(true).await.unwrap();
    assert!(error().unwrap().contains("needs a wider scope"));
    fake.edit(|state| state["kept"] = json!({}));
    fake.s.poll(true).await.unwrap();
    assert_eq!(error(), None);
}

#[tokio::test]
async fn a_digest_leaves_out_the_own_doing_and_goes_to_the_issues_function() {
    let fake = started("expiry").await;
    let mine = |mut remark: Value| {
        remark["author"]["login"] = json!("me");
        remark
    };
    set(&fake, |issue| {
        let at = "2026-01-01T01:00:00Z";
        let comments = [mine(comment(1, at, "on it")), comment(2, at, "thanks")];
        issue["comments"]["nodes"] = json!(comments);
        issue["acts"]["nodes"] = json!([
            act("AssignedEvent", at, "me"),
            act("ReopenedEvent", at, "boss"),
        ]);
    });
    fake.s.poll(true).await.unwrap();
    // The full stream, on the function of issues.
    let data = fake.s.store().unwrap().read().unwrap();
    fake.s
        .process(data.jobs.keys().next().unwrap())
        .await
        .unwrap();
    let calls = fake.s.bus.as_ref().unwrap().calls();
    let told = calls.iter().find(|c| c.function == ON_ISSUE_EVENT_FN);
    let event = &told.unwrap().payload;
    // What it is about is in `items` alone.
    assert!(event.get("kind").is_none() && event.get("category").is_none());
    assert_eq!(event["items"].as_array().unwrap().len(), 1, "{event}");
    assert!(event["items"][0]["event_id"].is_string() && event["items"][0]["kind"].is_string());
    assert!(calls.iter().all(|c| c.function != ON_EVENT_FN));
    // The same events by the default rules.
    let policy = NotificationPolicy {
        resolved_self: Some("me".into()),
        ..NotificationPolicy::actionable()
    };
    let sub = &data.subscribers["observer-of-i1"];
    let mut digest = Data::default();
    for job in data.jobs.values() {
        if let Job::Notify { event, .. } = job {
            notifications::route(&mut digest, event, sub, &policy, 0);
        }
    }
    assert_eq!(digest.jobs.len(), 1);
    let Some(Job::ReviewNotify { payload, .. }) = digest.jobs.values().next() else {
        panic!("a digest");
    };
    let mut kinds: Vec<_> = payload.items.iter().map(|i| i.kind.as_str()).collect();
    kinds.sort();
    assert_eq!(kinds, ["issue_comment:created", "issues:reopened"]);
}

#[tokio::test]
async fn a_new_watch_of_a_closed_issue_says_so_in_its_answer_alone() {
    let fake = observed().await;
    set(&fake, |issue| issue["state"] = json!("CLOSED"));
    let answer = watch(&fake, "closed").await.unwrap();
    assert_eq!(answer.status, WatchState::Completed);
    assert_eq!(answer.stopped_because, Some(StoppedBecause::Done));
    assert_eq!(answer.snapshot.state, "closed");
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), NONE);
    // Opened again: what was written since is news.
    set(&fake, |issue| {
        issue["state"] = json!("OPEN");
        issue["updatedAt"] = json!("2026-01-01T02:00:00Z");
        issue["comments"]["nodes"] = json!([comment(1, "2026-01-01T01:00:00Z", "still broken")]);
    });
    let answer = watch(&fake, "closed").await.unwrap();
    assert_eq!(answer.status, WatchState::Active);
    let news = fake.kinds();
    assert!(
        news.contains(&"issue_comment:created".to_string()),
        "{news:?}"
    );
}

#[tokio::test]
async fn an_ended_watch_starts_again_unless_the_issue_is_closed() {
    let fake = started("closed").await;
    // It found a comment, and expired before anybody was told.
    let gone = ["observer-of-i1".to_string()];
    fake.s.drop_subscribers(&gone).await.unwrap();
    set(&fake, |issue| {
        issue["comments"]["nodes"] = json!([comment(1, "2026-01-01T01:00:00Z", "hi")]);
    });
    watch(&fake, "closed").await.unwrap();
    fake.change(|d| {
        let w = d.watches.get_mut("i1").unwrap();
        w.end(StoppedBecause::Expired);
    });
    let status = fake.s.issue_watch_status("i1").await.unwrap();
    assert_eq!(status.stopped_because, Some(StoppedBecause::Expired));
    assert_eq!(status.untold[0].kind, "issue_comment:created");

    set(&fake, |issue| {
        issue["state"] = json!("CLOSED");
        issue["updatedAt"] = json!("2026-01-01T02:00:00Z");
    });
    let answer = watch(&fake, "closed").await.unwrap();
    assert_eq!(answer.status, WatchState::Completed);
    assert_eq!(answer.stopped_because, Some(StoppedBecause::Done));
    assert_eq!(answer.snapshot.state, "closed");
    assert_eq!(answer.untold.len(), 1);
    assert_eq!(answer.health.held_events, 0);
    // Who asks to go on through closing and reopening gets that.
    let answer = watch(&fake, "expiry").await.unwrap();
    assert_eq!(answer.status, WatchState::Active);
    assert!(answer.untold.is_empty());
    // After unwatch nobody wants to know.
    set(&fake, |issue| {
        issue["comments"]["nodes"] = json!([comment(2, "2026-01-01T03:00:00Z", "still?")]);
    });
    watch(&fake, "expiry").await.unwrap();
    assert_eq!(fake.s.issue_status("i1").unwrap().health.held_events, 1);
    fake.s.unwatch_issue("i1").await.unwrap();
    let status = fake.s.issue_watch_status("i1").await.unwrap();
    assert_eq!(status.stopped_because, Some(StoppedBecause::Unwatched));
    assert!(status.untold.is_empty());
}

#[tokio::test]
async fn an_issue_is_no_pull_request() {
    let fake = started("closed").await;
    assert!(matches!(fake.s.status("i1"), Err(Failure::NotFound)));
    // One id is one watch, of whichever kind.
    assert!(matches!(fake.watch("i1", 1).await, Err(Failure::Conflict)));
    fake.watch("w1", 1).await.unwrap();
    fake.told();
    assert!(matches!(fake.s.issue_status("w1"), Err(Failure::NotFound)));
    // Both kinds share a request, and each observer hears its own.
    let asked = fake.calls().len();
    set(&fake, |issue| {
        issue["comments"]["nodes"] = json!([comment(1, "2026-01-01T01:00:00Z", "hi")]);
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.calls().len(), asked + 1);
    let told = fake.told();
    assert_eq!(told.len(), 1);
    assert_eq!(
        (told[0].watch_id.as_str(), told[0].topic),
        ("i1", Topic::Issue)
    );
    fake.s.unwatch_issue("i1").await.unwrap();
    let status = fake.s.issue_status("i1").unwrap();
    assert_eq!(status.stopped_because, Some(StoppedBecause::Unwatched));
    assert_eq!(fake.kinds(), NONE);
}

#[tokio::test]
async fn an_issue_is_looked_at_also_with_webhooks() {
    let mut fake = started("closed").await;
    fake.s.config.enabled = true;
    set(&fake, |issue| {
        issue["comments"]["nodes"] = json!([comment(1, "2026-01-01T01:00:00Z", "hi")]);
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(fake.kinds(), ["issue_comment:created"]);
    let data = fake.s.store().unwrap().read().unwrap();
    assert!(data.repos.is_empty(), "no hook for an issue");
}

// Prevents: a watched issue among many others that is only read now and then.
#[tokio::test]
async fn an_issue_that_moved_is_read_after_the_glance() {
    use super::budget_tests::{MINUTE, later, watches};
    let fake = started("closed").await;
    watches(&fake, 1..=6).await;
    let whole = || fake.calls().iter().filter(|c| c["whole"] == true).count();
    let before = whole();
    later(2 * MINUTE).await;
    fake.s.look_by_itself(false).await.unwrap();
    assert_eq!((whole(), fake.kinds()), (before, vec![]));
    let at = "2026-01-01T05:00:00Z";
    set(&fake, |issue| {
        issue["updatedAt"] = json!(at);
        issue["comments"]["nodes"] = json!([comment(1, at, "me too")]);
    });
    later(2 * MINUTE).await;
    fake.s.look_by_itself(false).await.unwrap();
    assert_eq!(whole(), before + 1);
    assert_eq!(fake.kinds(), ["issue_comment:created"]);
}

// Prevents: an issue that is watched for a month only because of webhooks, which do
// not bring it.
#[tokio::test]
async fn an_issue_can_be_watched_for_ninety_days_either_way() {
    let mut fake = started("closed").await;
    for webhooks in [false, true] {
        fake.s.config.enabled = webhooks;
        for (days, fits) in [(89, true), (91, false)] {
            let request = json!({ "watch_id": "i1", "issue_url": URL,
                "expires_at": Utc::now() + chrono::Duration::days(days) });
            let request: IssueWatchRequest = serde_json::from_value(request).unwrap();
            let started = fake.s.start(request.validate().unwrap()).await;
            assert_eq!(started.is_ok(), fits, "{webhooks}: {days}");
            if let Err(e) = started {
                assert!(e.to_string().contains("at most 90 days"), "{e}");
            }
        }
    }
}
