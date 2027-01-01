use super::*;

#[test]
fn a_store_that_is_in_use_gets_no_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite3");
    let first = Store::open(&path).unwrap();
    std::fs::rename(&path, dir.path().join("moved")).unwrap();
    assert!(matches!(Store::open(&path), Err(Failure::InUse(_))));
    assert!(!path.exists());
    drop(first);
}

#[test]
fn settings_that_cannot_be_used_need_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite3");
    let config = WebhookConfig {
        storage_path: path.display().to_string(),
        queue: String::new(),
        ..Default::default()
    };
    let Err(e) = start::open(&config) else {
        panic!("a queue needs a name")
    };
    let said = e.to_string();
    assert!(said.contains("correct them, then restart it"), "{said}");
    assert!(!said.contains("github::pr::watch"), "{said}");
    assert!(!path.exists());
}

/// A worker without webhooks on the store at `path`, which reaches no engine.
async fn started(path: &Path) -> Arc<IIIClient> {
    let config = crate::config::Config {
        gh_executable: "/no/gh/here".into(),
        webhooks: WebhookConfig {
            storage_path: path.display().to_string(),
            ..Default::default()
        },
        ..Default::default()
    };
    let iii = iii_sdk::register_worker("ws://127.0.0.1:1", iii_sdk::InitOptions::default());
    let iii = Arc::new(iii);
    let cell = Arc::new(tokio::sync::RwLock::new(Arc::new(config)));
    register(&iii, &cell).await;
    iii
}
/// One that nobody observes: the worker has nothing to ask or tell anybody,
/// which would wait for a time that stands still.
fn keep_a_watch(store: &Store) {
    let watch = json!({
        "spec": { "watch_id": "kept", "repo": "owner/repo", "number": 1, "events": [],
            "stop_on": "merged", "expires_at": "2099-01-01T00:00:00Z" },
        "status": "active", "snapshot": { "merged": false, "ci": {} }, "seen": [],
    });
    let watch: Watch = serde_json::from_value(watch).unwrap();
    let change = |d: &mut Data| {
        d.watches.insert("kept".into(), watch);
        Ok(())
    };
    store.change(change).unwrap();
}
/// The lock says whether the worker has the store.
fn in_use(path: &Path) -> bool {
    matches!(Store::open(path), Err(Failure::InUse(_)))
}
async fn seconds(n: u64) {
    tokio::time::sleep(std::time::Duration::from_secs(n)).await;
}

#[tokio::test(start_paused = true)]
async fn a_worker_opens_the_store_once_the_one_before_it_has_ended() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite3");
    let before = Store::open(&path).unwrap();
    keep_a_watch(&before);
    let _iii = started(&path).await;
    // Three tries, which take nothing from the one that has it.
    seconds(95).await;
    assert!(before.read().unwrap().watches.contains_key("kept"));
    drop(before);
    seconds(20).await;
    assert!(!in_use(&path), "not before the next try");
    seconds(10).await;
    assert!(in_use(&path));
    let kept = Store::inspect(&path).unwrap();
    assert!(kept.watches.contains_key("kept"));
}

#[tokio::test(start_paused = true)]
async fn a_try_makes_no_store_while_somebody_brings_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let (path, backup) = (dir.path().join("store.sqlite3"), dir.path().join("backup"));
    keep_a_watch(&Store::open(&path).unwrap());
    std::fs::rename(&path, &backup).unwrap();
    std::fs::write(&path, "no store").unwrap();
    let _iii = started(&path).await;
    std::fs::remove_file(&path).unwrap();
    seconds(35).await;
    assert!(!path.exists());
    std::fs::rename(&backup, &path).unwrap();
    seconds(30).await;
    assert!(in_use(&path));
}

#[tokio::test]
async fn a_job_that_arrives_twice_is_told_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = tests::service(dir.path()).await;
    s.config.enabled = false;
    s.bus = Some(lifecycle_tests::MockBus::agreeing());
    tests::seed(&s);
    let sub =
        json!({ "id": "s", "filter": { "watch_id": "w1", "notifications": { "profile": "all" } } });
    let sub: Subscriber = serde_json::from_value(sub).unwrap();
    let change = |d: &mut Data| {
        d.subscribers.insert("s".into(), sub);
        let watch = d.watches.get("w1").unwrap();
        let event = normalize::make_event(watch, Category::Pr, "merged", "pr", 0, true);
        normalize::persist_event(d, event, "source");
        Ok(d.jobs.keys().next().unwrap().clone())
    };
    let job = s.store().unwrap().change(change).unwrap();
    s.process(&job).await.unwrap();
    s.process(&job).await.unwrap();
    let calls = s.bus.as_ref().unwrap().calls();
    let told = calls.iter().filter(|c| c.function == ON_EVENT_FN);
    assert_eq!(told.count(), 1);
}
