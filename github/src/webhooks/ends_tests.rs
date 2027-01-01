//! Each way a watch ends, once and with its reason.
use super::ends::StoppedBecause;
use super::notifications::{CompactEvent, NotificationPolicy};
use super::*;

async fn watched(dir: &Path) -> (Service, NotificationPolicy) {
    let mut s = tests::service(dir).await;
    s.bus = Some(lifecycle_tests::MockBus::agreeing());
    // Without `ignore_self`, which would ask GitHub who is signed in.
    let policy = NotificationPolicy {
        ignore_self: false,
        ..NotificationPolicy::actionable()
    };
    let mut cfg = (**s.cell.read().await).clone();
    cfg.webhooks.notifications = policy.clone();
    *s.cell.write().await = Arc::new(cfg);
    tests::seed(&s);
    let sub = Subscriber {
        id: "s".into(),
        topic: Default::default(),
        filter: EventFilter {
            watch_id: Some("w1".into()),
            ..Default::default()
        },
    };
    change(&s, |d| {
        d.subscribers.insert("s".into(), sub);
    });
    (s, policy)
}
fn change(s: &Service, f: impl FnOnce(&mut Data)) {
    let change = |d: &mut Data| {
        f(d);
        Ok(())
    };
    s.store().unwrap().change(change).unwrap();
}
fn persist(s: &Service, policy: &NotificationPolicy, category: Category, kind: &str, n: u64) {
    persist_by("other[bot]", s, policy, (category, kind), n);
}
fn persist_by(
    actor: &str,
    s: &Service,
    policy: &NotificationPolicy,
    (category, kind): (Category, &str),
    n: u64,
) {
    change(s, |d| {
        let entity = n.to_string();
        let w = &d.watches["w1"];
        let mut event = normalize::make_event(w, category, kind, &entity, 0, false);
        event.detail.actor = Some(actor.into());
        event.detail.body = Some(format!("answer {n}"));
        normalize::persist_event_with_policy(d, event, &entity, policy);
    });
}
/// Delivers the one digest that waits.
async fn round(s: &Service) -> CompactEvent {
    deliver(s).await;
    last_round(s)
}
async fn issue_round(s: &Service) -> issues::IssueEvent {
    deliver(s).await;
    last_round(s)
}
async fn deliver(s: &Service) {
    change(s, |d| {
        for job in d.jobs.values_mut() {
            if let Job::ReviewNotify { due_at, .. } = job {
                *due_at = 0;
            }
        }
    });
    let jobs = s.store().unwrap().read().unwrap().jobs;
    assert_eq!(jobs.len(), 1);
    s.process(jobs.keys().next().unwrap()).await.unwrap();
}
fn last_round<T: serde::de::DeserializeOwned>(s: &Service) -> T {
    let calls = s.bus.as_ref().unwrap().calls();
    let functions = [ON_EVENT_FN, issues::ON_ISSUE_EVENT_FN];
    let mut told = calls.into_iter();
    let last = told.rfind(|c| functions.contains(&c.function.as_str()));
    serde_json::from_value(last.unwrap().payload).unwrap()
}
const COMMENT: (Category, &str) = (Category::Comments, "issue_comment:created");

#[tokio::test]
async fn ten_rounds_of_comments_end_it_with_the_tenth() {
    let dir = tempfile::tempdir().unwrap();
    let (s, policy) = watched(dir.path()).await;
    for n in 1..=9 {
        persist(&s, &policy, COMMENT.0, COMMENT.1, n);
        assert!(!round(&s).await.final_event, "{n}");
    }
    // A conflict is something to act on: it starts over.
    persist(&s, &policy, Category::Pr, standing::CONFLICTING, 10);
    round(&s).await;
    for n in 11..=15 {
        persist(&s, &policy, COMMENT.0, COMMENT.1, n);
        assert!(!round(&s).await.final_event, "{n}");
    }
    // So does a push.
    change(&s, |d| {
        d.watches.get_mut("w1").unwrap().snapshot.head_sha = Some("next".into());
    });
    for n in 16..=24 {
        persist(&s, &policy, COMMENT.0, COMMENT.1, n);
        assert!(!round(&s).await.final_event, "{n}");
    }
    // Somebody who asked for every event keeps the watch going.
    let everything = Subscriber {
        id: "all".into(),
        topic: Default::default(),
        filter: EventFilter {
            notifications: Some(NotificationPolicy::default()),
            ..Default::default()
        },
    };
    let d = s.store().unwrap().read().unwrap();
    let digest: CompactEvent = last_round(&s);
    let another = CompactEvent {
        event_id: "another".into(),
        ..digest
    };
    assert!(ends::exhausted(&d, "w1", &another, &policy));
    let mut with = d.clone();
    with.subscribers.insert("all".into(), everything);
    assert!(!ends::exhausted(&with, "w1", &another, &policy));
    persist(&s, &policy, COMMENT.0, COMMENT.1, 25);
    let last = round(&s).await;
    let kinds: Vec<_> = last.items.iter().map(|i| i.kind.as_str()).collect();
    assert_eq!(kinds, [COMMENT.1, "no_progress"]);
    assert!(last.final_event);
    assert_eq!(last.stopped_because, Some(StoppedBecause::NoProgress));
    let status = s.status("w1").unwrap();
    assert_eq!(status.status, WatchState::Stopped);
    assert_eq!(status.stopped_because, Some(StoppedBecause::NoProgress));
    assert!(s.store().unwrap().read().unwrap().jobs.is_empty(), "once");
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn people_who_talk_never_end_the_watch_of_an_issue() {
    let dir = tempfile::tempdir().unwrap();
    let (s, policy) = watched(dir.path()).await;
    change(&s, |d| {
        d.watches.get_mut("w1").unwrap().spec.topic = Topic::Issue;
        d.subscribers.get_mut("s").unwrap().topic = Topic::Issue;
    });
    for n in 1..=12 {
        persist_by("reviewer", &s, &policy, COMMENT, n);
        assert!(!issue_round(&s).await.final_event, "{n}");
    }
    // Two bots do. A person who joins in starts the count over.
    for n in 21..=29 {
        persist(&s, &policy, COMMENT.0, COMMENT.1, n);
        assert!(!issue_round(&s).await.final_event, "{n}");
    }
    persist(&s, &policy, COMMENT.0, COMMENT.1, 30);
    persist_by("reviewer", &s, &policy, COMMENT, 31);
    assert!(!issue_round(&s).await.final_event);
    for n in 41..=49 {
        persist(&s, &policy, COMMENT.0, COMMENT.1, n);
        assert!(!issue_round(&s).await.final_event, "{n}");
    }
    persist(&s, &policy, COMMENT.0, COMMENT.1, 50);
    let last = issue_round(&s).await;
    assert!(last.final_event);
    assert_eq!(last.stopped_because, Some(StoppedBecause::NoProgress));
    // That only the watch ended is no change of the issue.
    let kinds: Vec<_> = last.items.iter().map(|i| i.kind.as_str()).collect();
    assert_eq!(kinds, [COMMENT.1]);
    let because = s.issue_status("w1").unwrap().stopped_because;
    assert_eq!(because, Some(StoppedBecause::NoProgress));
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn an_expired_watch_says_so_once_and_unwatch_says_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = watched(dir.path()).await;
    change(&s, |d| {
        d.repos.clear();
        let w = d.watches.get_mut("w1").unwrap();
        w.spec.expires_at = Utc::now() - chrono::Duration::seconds(1);
    });
    s.maintain().await.unwrap();
    let last = round(&s).await;
    assert!(last.final_event);
    assert_eq!(last.stopped_because, Some(StoppedBecause::Expired));
    assert_eq!(last.items[0].kind, "expired");
    s.maintain().await.unwrap();
    assert!(s.store().unwrap().read().unwrap().jobs.is_empty());
    let because = |id| s.status(id).unwrap().stopped_because;
    assert_eq!(because("w1"), Some(StoppedBecause::Expired));

    let request = serde_json::from_value(json!({ "watch_id": "w2" })).unwrap();
    s.unwatch(request).await.unwrap();
    assert_eq!(because("w2"), Some(StoppedBecause::Unwatched));
    assert!(s.store().unwrap().read().unwrap().jobs.is_empty());
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn a_watch_that_started_again_says_its_next_end_to_the_same_observer() {
    use super::notifications::NotificationProfile::{AgentActionable, ReviewAssistant};
    for profile in [AgentActionable, ReviewAssistant] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut policy) = watched(dir.path()).await;
        policy.profile = profile;
        change(&s, |d| {
            let sub = d.subscribers.get_mut("s").unwrap();
            sub.filter.notifications = Some(policy.clone());
        });
        for head in ["first", "second"] {
            change(&s, |d| {
                let w = d.watches.get_mut("w1").unwrap();
                w.resume();
                w.snapshot.head_sha = Some(head.into());
                ends::end(d, "w1", StoppedBecause::Expired, &policy);
            });
            let last = round(&s).await;
            assert!(last.final_event, "{profile:?} {head}");
            assert_eq!(last.stopped_because, Some(StoppedBecause::Expired));
        }
        s.iii.shutdown_async().await;
    }
}

/// The id of the last event of `w1` in `d`, once it has ended.
fn end_id(d: &mut Data, because: StoppedBecause) -> String {
    let before: Vec<String> = d.event_history.keys().cloned().collect();
    ends::end(d, "w1", because, &NotificationPolicy::actionable());
    let mut new = d.event_history.keys().filter(|id| !before.contains(id));
    let id = new.next().expect("an event of its own").clone();
    assert!(new.next().is_none());
    id
}

#[tokio::test]
async fn the_same_end_has_one_id_whenever_it_is_processed_and_the_next_another() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = watched(dir.path()).await;
    let mut before: Vec<String> = Vec::new();
    for because in [
        StoppedBecause::Expired,
        StoppedBecause::Unreadable,
        StoppedBecause::NoProgress,
    ] {
        let mut d = s.store().unwrap().read().unwrap();
        // It stopped before this was stored, and did it again later.
        let mut again: Data = serde_json::from_value(serde_json::to_value(&d).unwrap()).unwrap();
        let first = end_id(&mut d, because);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert_eq!(end_id(&mut again, because), first);
        // It has ended: there is no second last event.
        let events = d.event_history.len();
        ends::end(&mut d, "w1", because, &Default::default());
        assert_eq!(d.event_history.len(), events);
        // Started again it ends the same way at once, with nothing else changed.
        let w = d.watches["w1"].clone();
        let spec = w.spec.clone();
        again::start_again(&mut d, w, &spec);
        let second = end_id(&mut d, because);
        assert!(!before.contains(&first) && !before.contains(&second));
        assert_ne!(first, second);
        before.extend([first, second]);
    }
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn a_digest_keeps_the_rest_when_the_watch_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let (s, policy) = watched(dir.path()).await;
    persist(&s, &policy, COMMENT.0, COMMENT.1, 1);
    change(&s, |d| {
        ends::end(d, "w1", StoppedBecause::Unreadable, &policy);
        held::take_back_end(d, "w1");
    });
    let digest = round(&s).await;
    let kinds: Vec<_> = digest.items.iter().map(|i| i.kind.as_str()).collect();
    assert_eq!(kinds, [COMMENT.1]);
    assert!(!digest.final_event && digest.stopped_because.is_none());
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn what_passes_by_itself_never_makes_a_watch_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = watched(dir.path()).await;
    let watch = s.store().unwrap().read().unwrap().watches["w1"].clone();
    let ends_with = |code: &str| {
        let e = Failure::Read {
            code: code.into(),
            message: String::new(),
        };
        let mut w = watch.clone();
        // Each long after the one before.
        (1..=20).find(|_| {
            w.limits.failed_at = None;
            w.unread(&e)
        })
    };
    for code in [
        "offline",
        "rate_limited",
        "timeout",
        "github_error",
        "token_unavailable",
        "token_failed",
        "spawn_failed",
    ] {
        assert_eq!(ends_with(code), None, "{code}");
    }
    for code in ["not_found", "forbidden", "bad_token", "too_big"] {
        assert_eq!(ends_with(code), Some(8), "{code}");
    }
    s.iii.shutdown_async().await;
}
