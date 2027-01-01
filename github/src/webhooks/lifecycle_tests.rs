#[path = "lifecycle_review_tests.rs"]
mod review;

use super::*;
use std::{collections::VecDeque, sync::Mutex as StdMutex};

#[derive(Clone, Debug)]
pub(super) struct Call {
    pub function: String,
    pub payload: Value,
    namespace: Option<String>,
    pub metadata: Option<Value>,
}
#[derive(Default)]
pub(super) struct MockBus {
    calls: StdMutex<Vec<Call>>,
    replies: StdMutex<VecDeque<(&'static str, Result<Value>)>>,
    /// Every call is answered with null instead of the next reply.
    agrees: bool,
}
impl MockBus {
    pub(super) fn agreeing() -> Self {
        Self {
            agrees: true,
            ..Default::default()
        }
    }
    pub(super) fn reply(&self, function: &'static str, reply: Result<Value>) {
        self.replies.lock().unwrap().push_back((function, reply));
    }
    pub(super) fn invoke(
        &self,
        function: &str,
        payload: Value,
        namespace: Option<&str>,
        metadata: Option<Value>,
    ) -> Result<Value> {
        self.calls.lock().unwrap().push(Call {
            function: function.into(),
            payload,
            namespace: namespace.map(str::to_owned),
            metadata,
        });
        if self.agrees {
            return Ok(Value::Null);
        }
        let (expected, reply) = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected bus invocation");
        assert_eq!(function, expected);
        reply
    }
    pub(super) fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}
fn offline() -> Failure {
    Failure::Invalid("mock dependency unavailable".into())
}
fn tunnel(status: &str, url: Option<&str>, generation: &str) -> TunnelSnapshot {
    TunnelSnapshot {
        tunnel_id: "webhooks".into(),
        status: status.into(),
        public_url: url.map(str::to_owned),
        generation: generation.into(),
        error: None,
    }
}
async fn service(dir: &Path) -> Service {
    let mut s = tests::service(dir).await;
    s.bus = Some(MockBus::default());
    s
}
pub(super) fn subscriber(s: &Service) {
    s.store()
        .unwrap()
        .change(|d| {
            d.subscribers.insert(
                "s".into(),
                Subscriber {
                    id: "s".into(),
                    topic: Default::default(),
                    filter: EventFilter::default(),
                },
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn max_length_consumer_id_is_stable_bounded_and_unambiguous() {
    let installation = "a".repeat(64);
    let watch_id = "b".repeat(128);
    let id = lifecycle::consumer_id(&installation, &watch_id);
    assert_eq!(id.len(), 71);
    assert_eq!(id, lifecycle::consumer_id(&installation, &watch_id));
    assert_ne!(id, lifecycle::consumer_id(&"c".repeat(64), &watch_id));
    assert_ne!(
        lifecycle::consumer_id("ab", "c"),
        lifecycle::consumer_id("a", "bc")
    );
}

#[tokio::test]
async fn expiry_over_thirty_days_is_rejected_before_persistence() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let request = serde_json::from_value(json!({
        "watch_id":"new", "repo":"owner/repo", "number":1,
        "expires_at": Utc::now() + chrono::Duration::days(31),
    }))
    .unwrap();
    let error = s.watch(request).await.unwrap_err();
    assert!(error.to_string().contains("30 days"));
    let data = s.store().unwrap().read().unwrap();
    assert!(data.watches.is_empty() && data.repos.is_empty());
    assert!(s.bus.as_ref().unwrap().calls().is_empty());
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn tunnel_callback_is_durable_without_waiting_for_operations_or_network() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let guard = s.operations.lock().await;
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        s.tunnel_changed(tunnel("ready", Some("https://old.example"), "old")),
    )
    .await
    .unwrap()
    .unwrap();
    let data = s.store().unwrap().read().unwrap();
    assert_eq!(data.jobs.len(), 1);
    assert!(s.bus.as_ref().unwrap().calls().is_empty());
    drop(guard);
    s.iii.shutdown_async().await;
    drop(s);
    // Read committed bytes without reclaiming the installation lock: parallel
    // subprocess tests can transiently inherit its flock between fork and exec.
    let persisted = Store::inspect(&dir.path().join("store.sqlite3")).unwrap();
    assert_eq!(persisted.jobs.len(), 1);
}

#[tokio::test]
async fn delayed_ready_and_failure_never_regress_current_hook_url_or_generation() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    tests::seed(&s);
    // Deliberately lexically smaller current generation: UUIDs are not ordered.
    s.ensure_hook("owner/repo", "https://current.example", "000-current")
        .await
        .unwrap();
    let current = tunnel("ready", Some("https://current.example"), "000-current");
    for stale in [
        tunnel("ready", Some("https://old.example"), "fff-old"),
        tunnel("failed", None, "fff-old"),
    ] {
        s.bus.as_ref().unwrap().reply(
            "tunnel::status",
            Ok(serde_json::to_value(&current).unwrap()),
        );
        s.process_tunnel(&stale).await.unwrap();
    }
    let data = s.store().unwrap().read().unwrap();
    assert_eq!(
        data.repos["owner/repo"].url.as_deref(),
        Some("https://current.example/webhooks/github/endpoint")
    );
    assert_eq!(
        data.repos["owner/repo"].generation.as_deref(),
        Some("000-current")
    );
    assert_eq!(data.tunnel_status, "ready");
    assert_eq!(s.bus.as_ref().unwrap().calls().len(), 2);
    let gh: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("mock.json")).unwrap()).unwrap();
    assert_eq!(
        gh["calls"].as_array().unwrap().len(),
        1,
        "no stale PATCH or PR GET"
    );
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn queued_tunnel_job_uses_authoritative_status_and_acknowledges_only_success() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    s.tunnel_changed(tunnel("ready", Some("https://old.example"), "old"))
        .await
        .unwrap();
    let id = s
        .store()
        .unwrap()
        .read()
        .unwrap()
        .jobs
        .keys()
        .next()
        .unwrap()
        .clone();
    s.bus
        .as_ref()
        .unwrap()
        .reply("tunnel::status", Err(offline()));
    assert!(s.process(&id).await.is_err());
    assert!(s.store().unwrap().read().unwrap().jobs.contains_key(&id));
    s.bus.as_ref().unwrap().reply(
        "tunnel::status",
        Ok(serde_json::to_value(tunnel("reconnecting", None, "current")).unwrap()),
    );
    s.process(&id).await.unwrap();
    let data = s.store().unwrap().read().unwrap();
    assert_eq!(data.tunnel_status, "reconnecting");
    assert!(data.jobs.is_empty());
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn notification_calls_on_event_naming_the_subscriber() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    tests::seed(&s);
    subscriber(&s);
    s.store()
        .unwrap()
        .change(|d| {
            let event =
                normalize::make_event(&d.watches["w1"], Category::Pr, "snapshot", "pr", 0, false);
            normalize::persist_event(d, event, "test");
            Ok(())
        })
        .unwrap();
    let id = s
        .store()
        .unwrap()
        .read()
        .unwrap()
        .jobs
        .keys()
        .next()
        .unwrap()
        .clone();
    s.bus.as_ref().unwrap().reply(ON_EVENT_FN, Ok(Value::Null));
    s.process(&id).await.unwrap();
    let calls = s.bus.as_ref().unwrap().calls();
    assert_eq!(calls[0].function, ON_EVENT_FN);
    // The engine routes to the subscriber's target; only its observer id rides along.
    assert_eq!(calls[0].namespace, None);
    assert_eq!(calls[0].metadata, Some(json!({"subscriber":"s"})));
    assert_eq!(calls[0].payload["watch_id"], "w1");
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn merged_fallback_publishes_and_cleans_up_even_without_queue() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    subscriber(&s);
    std::fs::write(
        dir.path().join("mock.json"),
        // Only the second look can read it: what the first one sees the answer says.
        json!({"pr":{"head":{"sha":"current"},"state":"closed","merged":true},"fail_pr":1})
            .to_string(),
    )
    .unwrap();
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::acquire", Err(offline()));
    bus.reply("iii::durable::publish", Err(offline()));
    let request = serde_json::from_value(json!({"watch_id":"merged","repo":"owner/repo","number":1,"expires_at":Utc::now()+chrono::Duration::days(1)})).unwrap();
    assert!(s.watch(request).await.is_err());
    let data = s.store().unwrap().read().unwrap();
    assert_eq!(data.watches["merged"].status, WatchState::Completed);
    assert!(data.watches["merged"].error.is_some());
    assert!(
        data.repos.is_empty(),
        "cleanup must run despite queue failure"
    );
    assert!(data.jobs.values().any(|job| matches!(job, Job::Notify { event, .. } if event.final_event && event.kind == "merged")));
    assert_eq!(
        bus.calls()
            .iter()
            .filter(|c| c.function == "iii::durable::publish")
            .count(),
        1
    );
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn starting_snapshot_stays_preparing_and_failed_hook_never_looks_ready() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    tests::seed(&s);
    s.apply_tunnel(&tunnel("starting", None, "one"))
        .await
        .unwrap();
    s.reconcile_watch("w1", "initial").await.unwrap();
    assert_eq!(s.status("w1").unwrap().status, WatchState::Preparing);
    s.ensure_hook("owner/repo", "https://current.example", "one")
        .await
        .unwrap();
    s.store()
        .unwrap()
        .change(|d| {
            d.tunnel_status = "ready".into();
            Ok(())
        })
        .unwrap();
    s.reconcile_watch("w1", "hook-ready").await.unwrap();
    assert!(s.status("w1").unwrap().health.hook_ready);
    s.store()
        .unwrap()
        .change(|d| {
            d.repos.get_mut("owner/repo").unwrap().error = Some("patch failed".into());
            Ok(())
        })
        .unwrap();
    assert!(!s.status("w1").unwrap().health.hook_ready);
    s.apply_tunnel(&tunnel("failed", None, "two"))
        .await
        .unwrap();
    assert_eq!(s.status("w1").unwrap().status, WatchState::Preparing);
    assert_eq!(s.status("w1").unwrap().health.tunnel_status, "failed");
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn cleanup_failure_does_not_block_other_repositories_or_releases() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    tests::seed(&s);
    s.store()
        .unwrap()
        .change(|d| {
            let mut good = d.repos["owner/repo"].clone();
            good.endpoint_id = "other".into();
            d.repos.insert("z/good".into(), good);
            d.repos.get_mut("owner/repo").unwrap().create_started = true;
            d.watches.get_mut("w1").unwrap().status = WatchState::Stopped;
            let w = d.watches.get_mut("w2").unwrap();
            w.status = WatchState::Stopped;
            w.spec.repo = "z/good".into();
            w.lease_id = Some("good-lease".into());
            Ok(())
        })
        .unwrap();
    s.bus
        .as_ref()
        .unwrap()
        .reply("tunnel::release", Ok(Value::Null));
    assert!(matches!(s.cleanup().await, Err(Failure::AmbiguousHook)));
    let data = s.store().unwrap().read().unwrap();
    assert!(data.repos.contains_key("owner/repo"));
    assert!(!data.repos.contains_key("z/good"));
    assert!(data.watches["w2"].lease_id.is_none());
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn release_failure_does_not_block_next_watch_and_closed_retry_restores_completed() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    tests::seed(&s);
    s.store()
        .unwrap()
        .change(|d| {
            d.repos.clear();
            for (id, w) in &mut d.watches {
                w.spec.stop_on = StopOn::Closed;
                w.snapshot.state = Some("closed".into());
                w.status = WatchState::Completed;
                w.lease_id = Some(id.clone());
            }
            Ok(())
        })
        .unwrap();
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::release", Err(offline()));
    bus.reply("tunnel::release", Ok(Value::Null));
    assert!(s.cleanup().await.is_err());
    assert_eq!(s.status("w1").unwrap().status, WatchState::CleanupPending);
    assert!(
        s.store().unwrap().read().unwrap().watches["w2"]
            .lease_id
            .is_none()
    );
    bus.reply("tunnel::release", Ok(Value::Null));
    s.cleanup().await.unwrap();
    assert_eq!(s.status("w1").unwrap().status, WatchState::Completed);
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn recover_waits_for_lock_before_reset_and_does_not_deadlock() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    s.store()
        .unwrap()
        .change(|d| {
            d.publications.insert("pending".into(), (0, 5));
            Ok(())
        })
        .unwrap();
    let guard = s.operations.lock().await;
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(30), s.recover(None))
            .await
            .is_err()
    );
    assert!(
        s.store()
            .unwrap()
            .read()
            .unwrap()
            .publications
            .contains_key("pending")
    );
    drop(guard);
    tokio::time::timeout(std::time::Duration::from_secs(1), s.recover(None))
        .await
        .unwrap()
        .unwrap();
    assert!(s.store().unwrap().read().unwrap().publications.is_empty());
    s.iii.shutdown_async().await;
}

#[test]
fn defaults_are_valid_but_zero_capacity_is_rejected() {
    let mut config = WebhookConfig::default();
    assert!(wiring::validate_config(&config).is_ok());
    config.max_pending = 0;
    assert!(wiring::validate_config(&config).is_err());
}

async fn set_grace(s: &Service, minutes: u32) {
    let mut config = (**s.cell.read().await).clone();
    config.webhooks.orphan_grace_minutes = minutes;
    *s.cell.write().await = std::sync::Arc::new(config);
}
fn listen(d: &mut Data, id: &str, watch_id: &str) {
    d.subscribers.insert(
        id.into(),
        Subscriber {
            id: id.into(),
            topic: Default::default(),
            filter: EventFilter {
                watch_id: Some(watch_id.into()),
                ..Default::default()
            },
        },
    );
}

#[tokio::test]
async fn zero_grace_stops_watch_releases_lease_and_deletes_hook_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    set_grace(&s, 0).await;
    tests::seed(&s);
    s.store()
        .unwrap()
        .change(|d| {
            let w1 = d.watches.get_mut("w1").unwrap();
            w1.status = WatchState::Active;
            w1.lease_id = Some("lease-w1".into());
            let w2 = d.watches.get_mut("w2").unwrap();
            w2.status = WatchState::Stopped;
            w2.lease_id = None;
            listen(d, "chat", "w1");
            Ok(())
        })
        .unwrap();
    s.bus
        .as_ref()
        .unwrap()
        .reply("tunnel::release", Ok(Value::Null));
    let stopped = s.drop_subscribers(&["chat".into()]).await.unwrap();
    assert_eq!(stopped, ["w1"]);
    let data = s.store().unwrap().read().unwrap();
    assert_eq!(data.watches["w1"].status, WatchState::Stopped);
    assert!(data.watches["w1"].lease_id.is_none(), "lease released");
    assert!(data.subscribers.is_empty());
    assert!(data.repos.is_empty(), "no live watch left: hook deleted");
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn a_remaining_listener_keeps_the_watch_lease_and_hook() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    tests::seed(&s);
    s.store()
        .unwrap()
        .change(|d| {
            let w1 = d.watches.get_mut("w1").unwrap();
            w1.status = WatchState::Active;
            w1.lease_id = Some("lease-w1".into());
            listen(d, "chat", "w1");
            listen(d, "other-chat", "w1");
            Ok(())
        })
        .unwrap();
    // No bus reply queued: any release or hook call would fail the test.
    assert!(
        s.drop_subscribers(&["chat".into()])
            .await
            .unwrap()
            .is_empty()
    );
    let data = s.store().unwrap().read().unwrap();
    assert!(data.watches["w1"].live());
    assert_eq!(data.watches["w1"].lease_id.as_deref(), Some("lease-w1"));
    assert!(data.repos.contains_key("owner/repo"));
    assert!(data.subscribers.contains_key("other-chat"));
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn watch_expiry_follows_configured_max_watch_days() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let mut config = (**s.cell.read().await).clone();
    config.webhooks.max_watch_days = 2;
    *s.cell.write().await = std::sync::Arc::new(config);
    let request = serde_json::from_value(json!({"watch_id":"long","repo":"owner/repo","number":1,"expires_at":Utc::now()+chrono::Duration::days(3)})).unwrap();
    let error = s.watch(request).await.unwrap_err().to_string();
    assert!(error.contains("at most 2 days"), "{error}");
    assert!(error.contains("tunnel"));
    assert!(!crate::webhooks::valid_watch_days(0));
    assert!(!crate::webhooks::valid_watch_days(91));
    assert!(crate::webhooks::valid_watch_days(90));
    s.iii.shutdown_async().await;
}

// Prevents: a watch from before webhooks that the tunnel gives no lease, so that it
// never hears anything again.
#[tokio::test]
async fn a_longer_watch_from_before_webhooks_ends_with_its_lease() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    tests::seed(&s);
    let until = Utc::now() + chrono::Duration::days(60);
    let change = |d: &mut Data| {
        d.watches.remove("w2");
        let w = d.watches.get_mut("w1").unwrap();
        w.spec.expires_at = until;
        // An issue is looked at with webhooks too, and has no lease.
        let mut issue = w.clone();
        issue.spec.watch_id = "i1".into();
        issue.spec.topic = Topic::Issue;
        d.watches.insert("i1".into(), issue);
        Ok(())
    };
    s.store().unwrap().change(change).unwrap();
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::acquire", Err(offline()));
    assert!(s.recover_on_startup().await.is_err());
    let watches = s.store().unwrap().read().unwrap().watches;
    let ends = watches["w1"].spec.expires_at;
    let days = (ends - Utc::now()).num_hours() / 24;
    assert!(ends < until && (29..=30).contains(&days), "{ends}");
    assert_eq!(bus.calls()[0].payload["expires_at"], ends.to_rfc3339());
    assert_eq!(watches["i1"].spec.expires_at, until);
    s.iii.shutdown_async().await;
}

fn seed_one_listener(s: &Service) {
    tests::seed(s);
    s.store()
        .unwrap()
        .change(|d| {
            let w1 = d.watches.get_mut("w1").unwrap();
            w1.status = WatchState::Active;
            w1.lease_id = Some("lease-w1".into());
            let w2 = d.watches.get_mut("w2").unwrap();
            w2.status = WatchState::Stopped;
            w2.lease_id = None;
            listen(d, "observer", "w1");
            Ok(())
        })
        .unwrap();
}

#[tokio::test]
async fn one_shot_observer_leaving_only_marks_and_observing_again_keeps_the_watch() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    seed_one_listener(&s);
    // Default grace: the fired one-shot observer leaves, nothing is released.
    assert_eq!(
        s.drop_subscribers(&["observer".into()]).await.unwrap(),
        ["w1"]
    );
    let data = s.store().unwrap().read().unwrap();
    assert!(data.watches["w1"].live());
    assert!(data.watches["w1"].orphaned_at.is_some());
    assert_eq!(data.watches["w1"].lease_id.as_deref(), Some("lease-w1"));
    // The agent observes again at the end of its turn: maintenance clears the mark.
    s.store()
        .unwrap()
        .change(|d| {
            listen(d, "observer-2", "w1");
            Ok(())
        })
        .unwrap();
    s.maintain().await.unwrap();
    let data = s.store().unwrap().read().unwrap();
    assert!(data.watches["w1"].live());
    assert!(data.watches["w1"].orphaned_at.is_none());
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn watch_without_listeners_past_grace_is_stopped_and_released() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    seed_one_listener(&s);
    s.drop_subscribers(&["observer".into()]).await.unwrap();
    s.store()
        .unwrap()
        .change(|d| {
            d.watches.get_mut("w1").unwrap().orphaned_at =
                Some(Utc::now() - chrono::Duration::minutes(61));
            Ok(())
        })
        .unwrap();
    s.bus
        .as_ref()
        .unwrap()
        .reply("tunnel::release", Ok(Value::Null));
    s.maintain().await.unwrap();
    let data = s.store().unwrap().read().unwrap();
    assert_eq!(data.watches["w1"].status, WatchState::Stopped);
    assert!(data.watches["w1"].lease_id.is_none());
    assert!(data.repos.is_empty(), "last live watch gone: hook deleted");
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn rewatching_the_same_spec_resumes_a_stopped_watch() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let expires_at = Utc::now() + chrono::Duration::days(1);
    let request = || {
        serde_json::from_value::<WatchRequest>(
            json!({"watch_id":"resume","repo":"owner/repo","number":1,"expires_at":expires_at}),
        )
        .unwrap()
    };
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::acquire", Err(offline()));
    let _ = s.watch(request()).await;
    s.store()
        .unwrap()
        .change(|d| {
            d.watches.get_mut("resume").unwrap().status = WatchState::Stopped;
            d.repos.remove("owner/repo");
            Ok(())
        })
        .unwrap();
    bus.reply("tunnel::acquire", Err(offline()));
    let _ = s.watch(request()).await;
    let data = s.store().unwrap().read().unwrap();
    assert!(data.watches["resume"].live(), "stopped watch resumed");
    assert!(
        data.repos.contains_key("owner/repo"),
        "repository hook re-planned"
    );
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn a_watch_that_goes_on_longer_takes_a_lease_that_does() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    tests::seed(&s);
    s.store()
        .unwrap()
        .change(|d| {
            d.watches.get_mut("w1").unwrap().lease_id = Some("lease-1".into());
            Ok(())
        })
        .unwrap();
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::acquire", Ok(json!({"lease_id":"lease-2"})));
    bus.reply("tunnel::status", Err(offline()));
    let expires_at = Utc::now() + chrono::Duration::days(9);
    let request = json!({"watch_id":"w1","repo":"owner/repo","number":1,"expires_at":expires_at});
    let _ = s.watch(serde_json::from_value(request).unwrap()).await;
    assert_eq!(
        bus.calls()[0].payload["expires_at"],
        expires_at.to_rfc3339()
    );
    let data = s.store().unwrap().read().unwrap();
    assert_eq!(data.watches["w1"].lease_id.as_deref(), Some("lease-2"));
    assert_eq!(data.watches["w1"].spec.expires_at, expires_at);
    s.iii.shutdown_async().await;
}

fn not_found(function: &str) -> Failure {
    Failure::Engine(iii_sdk::Error::Remote {
        code: "function_not_found".into(),
        message: format!("Function {function} not found in namespace default."),
        stacktrace: None,
    })
}
fn listener_on() -> Value {
    json!({"value": {"port": 3111, "webhook_listener": {"host": "127.0.0.1", "port": 3112}}})
}
/// Queue the three reads of a fully ready setup-status.
fn reply_ready(bus: &MockBus) {
    bus.reply("tunnel::status", Ok(ready_tunnel()));
    bus.reply("http::configuration-id", Ok(json!({"id": "default-http"})));
    bus.reply("configuration::get", Ok(listener_on()));
    bus.reply(
        "http::webhook-listener::status",
        Ok(applied("127.0.0.1", 3112)),
    );
}
fn applied(host: &str, port: u16) -> Value {
    json!({"applied": {"host": host, "port": port}, "last_reload_error": null})
}
fn ready_tunnel() -> Value {
    json!({"status": "stopped", "leases": [], "prerequisites": {"cloudflared": {"found": true, "path": "/usr/local/bin/cloudflared", "version": "cloudflared version 2026.9.1"}}})
}

#[tokio::test]
async fn enabling_the_http_listener_writes_it_and_keeps_other_http_settings() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    bus.reply("http::configuration-id", Ok(json!({"id": "default-http"})));
    bus.reply(
        "configuration::get",
        Ok(json!({"id": "default-http", "value": {"port": 3111, "webhook_listener": null}})),
    );
    bus.reply("configuration::set", Ok(json!({})));
    bus.reply(
        "http::webhook-listener::status",
        Ok(applied("127.0.0.1", 3112)),
    );
    bus.reply("tunnel::status", Ok(ready_tunnel()));
    bus.reply("http::configuration-id", Ok(json!({"id": "default-http"})));
    bus.reply(
        "configuration::get",
        Ok(json!({"value": {"port": 3111, "webhook_listener": {"host": "127.0.0.1", "port": 3112}}})),
    );
    bus.reply(
        "http::webhook-listener::status",
        Ok(applied("127.0.0.1", 3112)),
    );
    let status = s
        .enable_http_listener(setup::EnableListenerRequest::default())
        .await
        .unwrap();
    assert!(status.ready, "{status:?}");
    let set = bus
        .calls()
        .into_iter()
        .find(|c| c.function == "configuration::set")
        .unwrap();
    assert_eq!(set.payload["id"], "default-http");
    assert_eq!(set.payload["value"]["port"], 3111);
    assert_eq!(
        set.payload["value"]["webhook_listener"],
        json!({"host": "127.0.0.1", "port": 3112})
    );
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn enabling_webhooks_without_prerequisites_is_refused_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::status", Err(not_found("tunnel::status")));
    bus.reply(
        "compose::status",
        Ok(json!({"containers": [{"container": "http"}]})),
    );
    bus.reply("http::configuration-id", Ok(json!({"id": "default-http"})));
    bus.reply(
        "configuration::get",
        Ok(json!({"value": {"webhook_listener": null}})),
    );
    let error = s
        .enable_webhooks(setup::EnableWebhooksRequest { enabled: true })
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("tunnel worker"), "{error}");
    assert!(error.contains("http webhook listener"), "{error}");
    assert!(
        bus.calls()
            .iter()
            .all(|c| c.function != "configuration::set")
    );
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn watch_gate_refuses_a_missing_tunnel_with_the_fix() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::status", Err(not_found("tunnel::status")));
    bus.reply("compose::status", Ok(json!({"containers": []})));
    bus.reply("http::configuration-id", Ok(json!({"id": "default-http"})));
    bus.reply("configuration::get", Ok(listener_on()));
    bus.reply(
        "http::webhook-listener::status",
        Ok(applied("127.0.0.1", 3112)),
    );
    let error = s.require_setup().await.unwrap_err().to_string();
    assert!(error.contains("tunnel worker"), "{error}");
    assert!(error.contains("github::setup::webhooks-status"), "{error}");
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn watch_gate_passes_while_tunnel_restarts_or_http_is_old() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    // Declared in compose but its functions are briefly gone: restarting.
    bus.reply("tunnel::status", Err(not_found("tunnel::status")));
    bus.reply(
        "compose::status",
        Ok(json!({"containers": [{"container": "tunnel", "state": "starting"}]})),
    );
    // An http older than the webhook listener cannot be verified. Compose
    // confirms it is declared, so the checklist offers Update rather than Install.
    bus.reply(
        "http::configuration-id",
        Err(not_found("http::configuration-id")),
    );
    bus.reply(
        "compose::status",
        Ok(json!({"containers": [{"container": "http", "state": "running"}]})),
    );
    s.require_setup().await.unwrap();
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn missing_http_is_classified_from_compose_and_offers_install() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::status", Ok(ready_tunnel()));
    bus.reply(
        "http::configuration-id",
        Err(not_found("http::configuration-id")),
    );
    bus.reply("compose::status", Ok(json!({"containers": []})));

    let status = s.setup_status(setup::SetupStatusRequest {}).await.unwrap();
    let http = status
        .checks
        .iter()
        .find(|check| check.id == "http_listener")
        .unwrap();
    assert_eq!(http.state, setup::CheckState::Missing);
    assert!(matches!(
        &http.fix,
        Some(setup::SetupFix::InstallWorker { worker, .. }) if worker == "http"
    ));
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn enabling_webhooks_keeps_placeholders_and_other_keys() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    reply_ready(bus);
    bus.reply(
        "configuration::get",
        Ok(json!({"value": {"token": "${GH_TOKEN}", "max_output_bytes": 7, "webhooks": {"enabled": false, "queue": "custom"}}})),
    );
    bus.reply("configuration::set", Ok(json!({})));
    reply_ready(bus);
    let status = s
        .enable_webhooks(setup::EnableWebhooksRequest { enabled: true })
        .await
        .unwrap();
    assert!(status.enabled);
    // The test service already has storage open (active), so no restart is due.
    assert!(!status.restart_required);
    let set = bus
        .calls()
        .into_iter()
        .find(|c| c.function == "configuration::set")
        .unwrap();
    let value = &set.payload["value"];
    assert_eq!(
        value["token"], "${GH_TOKEN}",
        "env placeholder written back raw"
    );
    assert_eq!(value["max_output_bytes"], 7);
    assert_eq!(value["webhooks"]["queue"], "custom");
    assert_eq!(value["webhooks"]["enabled"], true);
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn disabling_while_active_requires_a_restart_without_prechecks() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    // Disabling never checks prerequisites first.
    bus.reply(
        "configuration::get",
        Ok(json!({"value": {"webhooks": {"enabled": true}}})),
    );
    bus.reply("configuration::set", Ok(json!({})));
    reply_ready(bus);
    let status = s
        .enable_webhooks(setup::EnableWebhooksRequest { enabled: false })
        .await
        .unwrap();
    assert!(!status.enabled);
    assert!(status.active);
    assert!(status.restart_required, "storage stays open until restart");
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn turning_on_the_listener_keeps_an_existing_one_unless_a_port_is_asked() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    let custom = json!({"value": {"webhook_listener": {"host": "10.0.0.5", "port": 4000}}});
    bus.reply("http::configuration-id", Ok(json!({"id": "default-http"})));
    bus.reply("configuration::get", Ok(custom.clone()));
    reply_ready(bus);
    s.enable_http_listener(setup::EnableListenerRequest::default())
        .await
        .unwrap();
    assert!(
        bus.calls()
            .iter()
            .all(|c| c.function != "configuration::set")
    );
    // An explicit port changes only the port and keeps the host.
    bus.reply("http::configuration-id", Ok(json!({"id": "default-http"})));
    bus.reply("configuration::get", Ok(custom));
    bus.reply("configuration::set", Ok(json!({})));
    bus.reply(
        "http::webhook-listener::status",
        Ok(applied("10.0.0.5", 3113)),
    );
    reply_ready(bus);
    s.enable_http_listener(setup::EnableListenerRequest { port: Some(3113) })
        .await
        .unwrap();
    let set = bus
        .calls()
        .into_iter()
        .find(|c| c.function == "configuration::set")
        .unwrap();
    assert_eq!(
        set.payload["value"]["webhook_listener"],
        json!({"host": "10.0.0.5", "port": 3113})
    );
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn watch_gate_passes_when_compose_cannot_be_asked() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    bus.reply("tunnel::status", Err(not_found("tunnel::status")));
    // An unreachable compose is never proof that tunnel is absent.
    bus.reply("compose::status", Err(not_found("compose::status")));
    bus.reply("http::configuration-id", Ok(json!({"id": "default-http"})));
    bus.reply("configuration::get", Ok(listener_on()));
    bus.reply(
        "http::webhook-listener::status",
        Ok(applied("127.0.0.1", 3112)),
    );
    s.require_setup().await.unwrap();
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn readiness_compares_resolved_config_while_writes_keep_raw_placeholders() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    reply_ready(bus);
    s.require_setup().await.unwrap();
    let gets: Vec<_> = bus
        .calls()
        .into_iter()
        .filter(|c| c.function == "configuration::get")
        .collect();
    assert_eq!(gets.len(), 1);
    assert_eq!(
        gets[0].payload["raw"], false,
        "readiness uses resolved values"
    );
    assert_eq!(
        gets[0].namespace.as_deref(),
        Some("default"),
        "configuration is shared in the default namespace"
    );
    // Writing the listener reads raw so env placeholders survive.
    bus.reply("http::configuration-id", Ok(json!({"id": "default-http"})));
    bus.reply(
        "configuration::get",
        Ok(json!({"value": {"port": "${HTTP_PORT}", "webhook_listener": null}})),
    );
    bus.reply("configuration::set", Ok(json!({})));
    bus.reply(
        "http::webhook-listener::status",
        Ok(applied("127.0.0.1", 3112)),
    );
    reply_ready(bus);
    s.enable_http_listener(setup::EnableListenerRequest::default())
        .await
        .unwrap();
    let calls = bus.calls();
    let raw_get = calls
        .iter()
        .filter(|c| c.function == "configuration::get")
        .nth(1)
        .unwrap();
    assert_eq!(raw_get.payload["raw"], true);
    assert_eq!(raw_get.namespace.as_deref(), Some("default"));
    let set = calls
        .iter()
        .find(|c| c.function == "configuration::set")
        .unwrap();
    assert_eq!(set.payload["value"]["port"], "${HTTP_PORT}");
    assert_eq!(set.namespace.as_deref(), Some("default"));
    s.iii.shutdown_async().await;
}

#[tokio::test]
async fn an_explicit_port_zero_is_refused_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let s = service(dir.path()).await;
    let bus = s.bus.as_ref().unwrap();
    bus.reply("http::configuration-id", Ok(json!({"id": "default-http"})));
    bus.reply(
        "configuration::get",
        Ok(json!({"value": {"port": 3111, "webhook_listener": null}})),
    );
    let error = s
        .enable_http_listener(setup::EnableListenerRequest { port: Some(0) })
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("must be fixed"), "{error}");
    assert!(
        bus.calls()
            .iter()
            .all(|c| c.function != "configuration::set")
    );
    s.iii.shutdown_async().await;
}
