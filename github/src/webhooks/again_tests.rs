//! `watch` with the id of a watch that has ended, with webhooks.
use super::ends::StoppedBecause;
use super::lifecycle_tests::{MockBus, subscriber};
use super::*;

/// `w1` has ended and has a comment that nobody was told.
async fn ended(dir: &Path) -> Service {
    let mut s = tests::service(dir).await;
    s.bus = Some(MockBus::default());
    tests::seed(&s);
    let ended = |d: &mut Data| {
        d.repos.clear();
        d.watches.remove("w2");
        let w = &d.watches["w1"];
        let kind = "issue_comment:created";
        let mut event = normalize::make_event(w, Category::Comments, kind, "7", 0, false);
        event.detail.body = Some("why?".into());
        normalize::persist_event(d, event, "7");
        let w = d.watches.get_mut("w1").unwrap();
        w.end(StoppedBecause::Expired);
        Ok(())
    };
    s.store().unwrap().change(ended).unwrap();
    s
}
fn github_says(dir: &Path, head: &str, state: &str, merged: bool) {
    let pr = json!({ "head": { "sha": head }, "state": state, "merged": merged });
    let github = json!({ "pr": pr }).to_string();
    std::fs::write(dir.join("mock.json"), github).unwrap();
}
async fn again(s: &Service) -> Result<WatchResponse> {
    let request = json!({ "watch_id": "w1", "repo": "owner/repo", "number": 1,
        "expires_at": Utc::now() + chrono::Duration::days(1) });
    s.watch(serde_json::from_value(request).unwrap()).await
}
fn tunnel_starts(s: &Service) {
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::acquire", Ok(json!({ "lease_id": "lease-1" })));
    let starting = json!({ "tunnel_id": "webhooks", "status": "starting", "public_url": null,
        "generation": "one", "error": null });
    bus.reply("tunnel::status", Ok(starting));
}
fn held(s: &Service) -> usize {
    s.store().unwrap().read().unwrap().watches["w1"].held.len()
}

#[tokio::test]
async fn an_ended_watch_starts_again_and_names_what_nobody_was_told() {
    // A closed one can be opened again: the call waits for the merge.
    for state in ["open", "closed"] {
        let dir = tempfile::tempdir().unwrap();
        let s = ended(dir.path()).await;
        github_says(dir.path(), "current", state, false);
        tunnel_starts(&s);
        let answer = again(&s).await.unwrap();
        assert_eq!(answer.status, WatchState::Preparing, "{state}");
        assert_eq!(answer.stopped_because, None);
        assert_eq!(answer.untold.len(), 1, "{:?}", answer.untold);
        assert_eq!(answer.untold[0].kind, "issue_comment:created");
        assert_eq!(held(&s), 0);
        let data = s.store().unwrap().read().unwrap();
        assert!(data.repos.contains_key("owner/repo"));
        assert_eq!(data.watches["w1"].lease_id.as_deref(), Some("lease-1"));
        s.iii.shutdown_async().await;
    }
}

#[tokio::test]
async fn a_conflict_of_an_older_commit_is_not_named() {
    let dir = tempfile::tempdir().unwrap();
    let s = ended(dir.path()).await;
    let policy = notifications::NotificationPolicy {
        ignore_self: false,
        ..notifications::NotificationPolicy::actionable()
    };
    let mut cfg = (**s.cell.read().await).clone();
    cfg.webhooks.notifications = policy.clone();
    *s.cell.write().await = Arc::new(cfg);
    let conflict = |d: &mut Data| {
        let w = &d.watches["w1"];
        let kind = standing::CONFLICTING;
        let event = normalize::make_event(w, Category::Pr, kind, "standing", 0, false);
        normalize::persist_event_with_policy(d, event, "standing", &policy);
        Ok(())
    };
    s.store().unwrap().change(conflict).unwrap();
    let kinds = |answer: &WatchResponse| -> Vec<String> {
        answer.untold.iter().map(|i| i.kind.clone()).collect()
    };
    let before = s.watch_status("w1").await.unwrap();
    let both = ["issue_comment:created", standing::CONFLICTING];
    assert_eq!(kinds(&before), both);
    github_says(dir.path(), "next", "open", false);
    tunnel_starts(&s);
    let answer = again(&s).await.unwrap();
    assert_eq!(answer.snapshot.head_sha.as_deref(), Some("next"));
    assert_eq!(kinds(&answer), ["issue_comment:created"]);
    assert_eq!(held(&s), 0);
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn a_check_of_an_older_commit_is_not_named_to_the_full_stream_either() {
    let dir = tempfile::tempdir().unwrap();
    let s = ended(dir.path()).await;
    let check = |d: &mut Data| {
        let w = &d.watches["w1"];
        let kind = "check_run:completed";
        let event = normalize::make_event(w, Category::Ci, kind, "8", 1, false);
        normalize::persist_event(d, event, "8");
        Ok(())
    };
    s.store().unwrap().change(check).unwrap();
    assert_eq!(s.watch_status("w1").await.unwrap().untold.len(), 2);
    github_says(dir.path(), "next", "open", false);
    tunnel_starts(&s);
    let answer = again(&s).await.unwrap();
    assert_eq!(answer.untold.len(), 1, "{:?}", answer.untold);
    assert_eq!(answer.untold[0].kind, "issue_comment:created");
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn a_comment_is_named_also_behind_more_checks_than_the_answer_has_room_for() {
    let dir = tempfile::tempdir().unwrap();
    let s = ended(dir.path()).await;
    let checks_and_a_comment = |d: &mut Data| {
        let w = d.watches["w1"].clone();
        for id in 0..30 {
            let (kind, id) = ("check_run:completed", format!("check-{id}"));
            let event = normalize::make_event(&w, Category::Ci, kind, &id, 1, false);
            normalize::persist_event(d, event, &id);
        }
        let kind = "issue_comment:created";
        let event = normalize::make_event(&w, Category::Comments, kind, "9", 0, false);
        normalize::persist_event(d, event, "9");
        Ok(())
    };
    s.store().unwrap().change(checks_and_a_comment).unwrap();
    let named = |answer: &WatchResponse| {
        let comments = answer.untold.iter();
        let comments = comments.filter(|i| i.category == Category::Comments);
        (comments.count(), answer.untold.len(), answer.omitted_untold)
    };
    assert_eq!(named(&s.watch_status("w1").await.unwrap()), (2, 30, 2));
    github_says(dir.path(), "current", "open", false);
    tunnel_starts(&s);
    assert_eq!(named(&again(&s).await.unwrap()), (2, 30, 2));
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn a_merge_is_known_without_asking_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = ended(dir.path()).await;
    let merged = |d: &mut Data| {
        d.watches.get_mut("w1").unwrap().snapshot.merged = true;
        Ok(())
    };
    s.store().unwrap().change(merged).unwrap();
    // It knows of no pull request: a question would fail.
    std::fs::write(dir.path().join("mock.json"), "{}").unwrap();
    let answer = again(&s).await.unwrap();
    assert_eq!(answer.status, WatchState::Completed);
    assert_eq!(answer.untold.len(), 1);
    let asked = std::fs::read_to_string(dir.path().join("mock.json")).unwrap();
    assert_eq!(asked, "{}");
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn a_tunnel_that_is_down_costs_no_news() {
    let dir = tempfile::tempdir().unwrap();
    let s = ended(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::acquire", Err(Failure::Disabled));
    assert!(again(&s).await.is_err());
    // The watch goes on by itself, and tells its next observer.
    assert!(s.store().unwrap().read().unwrap().watches["w1"].live());
    assert_eq!(held(&s), 1);
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn on_a_merged_pull_request_no_hook_and_no_lease_is_taken() {
    let dir = tempfile::tempdir().unwrap();
    let s = ended(dir.path()).await;
    github_says(dir.path(), "current", "closed", true);
    let answer = again(&s).await.unwrap();
    assert_eq!(answer.status, WatchState::Completed);
    assert_eq!(answer.stopped_because, Some(StoppedBecause::Done));
    assert_eq!(answer.untold.len(), 1);
    assert!(s.bus.as_ref().unwrap().calls().is_empty());
    let data = s.store().unwrap().read().unwrap();
    assert!(data.repos.is_empty() && data.jobs.is_empty());
    assert_eq!(held(&s), 0);
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn a_new_watch_of_a_merged_pull_request_takes_no_hook_and_tells_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = tests::service(dir.path()).await;
    s.bus = Some(MockBus::default());
    subscriber(&s);
    github_says(dir.path(), "current", "closed", true);
    let answer = again(&s).await.unwrap();
    assert_eq!(answer.status, WatchState::Completed);
    assert_eq!(answer.stopped_because, Some(StoppedBecause::Done));
    assert!(answer.snapshot.merged);
    assert!(s.bus.as_ref().unwrap().calls().is_empty());
    let data = s.store().unwrap().read().unwrap();
    assert!(data.repos.is_empty() && data.jobs.is_empty());
    s.iii.shutdown_async().await;
}

// Prevents: the merge told twice, or a lease that stays, when the first call could
// not read the pull request.
#[tokio::test]
async fn a_new_watch_of_a_merged_one_says_it_once_also_after_a_failed_call() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = tests::service(dir.path()).await;
    s.bus = Some(MockBus::default());
    subscriber(&s);
    let pr = json!({ "head": { "sha": "current" }, "state": "closed", "merged": true });
    let github = json!({ "pr": pr, "fail_pr": 2 }).to_string();
    std::fs::write(dir.path().join("mock.json"), github).unwrap();
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::acquire", Ok(json!({ "lease_id": "lease-1" })));
    bus.reply("tunnel::status", Err(Failure::NotFound));
    assert!(again(&s).await.is_err());
    let stored = || s.store().unwrap().read().unwrap();
    assert_eq!(stored().watches["w1"].lease_id.as_deref(), Some("lease-1"));

    bus.reply("tunnel::release", Ok(json!({ "released": true })));
    let answer = again(&s).await.unwrap();
    assert_eq!(answer.status, WatchState::Completed);
    assert_eq!(answer.stopped_because, Some(StoppedBecause::Done));
    let last = bus.calls().pop().unwrap();
    assert_eq!(last.function, "tunnel::release");
    assert_eq!(last.payload["lease_id"], "lease-1");
    let data = stored();
    assert!(data.jobs.is_empty() && data.repos.is_empty());
    assert_eq!(data.watches["w1"].lease_id, None);
    s.iii.shutdown_async().await;
}
