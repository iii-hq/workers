use super::*;
use crate::config::{BridgeBackendConfig, StorageAdapter, WorkerConfig};
use crate::configuration::{
    apply_runtime,
    tests::{fs_config, fs_state},
};

fn connection() -> Caller {
    Caller {
        worker_id: Some("w_1".into()),
        ..Caller::default()
    }
}

fn bridge_config() -> WorkerConfig {
    WorkerConfig {
        adapter: StorageAdapter::Bridge(BridgeBackendConfig {
            url: "ws://127.0.0.1:59632".to_string(),
            timeout_ms: 1_000,
        }),
        ..WorkerConfig::default()
    }
}

/// The numbers of a new count, as a report answers them.
async fn count(state: &AppState) -> Value {
    let service = state.runtime.read().await.service.clone();
    json!(service.report_tool_output().await.unwrap().to_enable)
}

async fn turn(state: &AppState, on: bool) -> Option<Switch> {
    let agreed = if on { Some(count(state).await) } else { None };
    let done = set(state, agreed.as_ref(), &connection()).await;
    done.unwrap().0
}

async fn observer(state: &AppState) -> Option<ObserverHandle> {
    state.ctx.nightly.observer.lock().await.clone()
}

/// Prevents: a night that goes on deleting because the disk is full when it is
/// switched off.
#[tokio::test]
async fn switching_off_stops_a_pass_even_when_it_cannot_be_written() {
    let dir = tempfile::tempdir().unwrap();
    let state = fs_state(dir.path());
    std::fs::create_dir(dir.path().join(switch::FILE_NAME)).unwrap();
    let before = state.ctx.nightly.stop_count();
    assert!(set(&state, None, &connection()).await.is_err());
    assert_ne!(state.ctx.nightly.stop_count(), before);
}

/// Prevents: a second observer, or a new date, from switching on twice, and
/// one that outlives switching off.
#[tokio::test]
async fn the_observer_is_there_while_it_is_switched_on() {
    let dir = tempfile::tempdir().unwrap();
    let state = fs_state(dir.path());
    for _ in 0..2 {
        let on = turn(&state, true).await.expect("a file");
        assert!(on.on);
        let first = observer(&state).await.expect("an observer");
        assert_eq!(turn(&state, true).await, Some(on));
        let same = observer(&state).await.expect("an observer");
        assert_eq!(same.id(), first.id());

        let off = turn(&state, false).await.expect("a file");
        assert!(!off.on);
        assert!(observer(&state).await.is_none());
        assert_eq!(first.state(), ObserverState::Disposed);
        assert_eq!(turn(&state, false).await, Some(off));
        assert!(observer(&state).await.is_none());
    }
}

/// Prevents: the file not saying by which connection it was switched.
#[tokio::test]
async fn the_file_names_the_connection() {
    let dir = tempfile::tempdir().unwrap();
    let state = fs_state(dir.path());
    let by = Caller {
        worker_id: Some("w_1".into()),
        worker_name: Some("console".into()),
        ..Caller::default()
    };
    let agreed = count(&state).await;
    set(&state, Some(&agreed), &by).await.unwrap();
    let stored = switch::read(dir.path()).expect("a file");
    assert_eq!(stored.worker_id.as_deref(), Some("w_1"));
    assert_eq!(stored.worker_name.as_deref(), Some("console"));
}

/// Prevents: a restart forgetting the switch, or scheduling without one.
#[tokio::test]
async fn at_startup_the_observer_follows_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let state = fs_state(dir.path());
    follow(&state).await;
    assert!(observer(&state).await.is_none());
    turn(&state, true).await;

    let restarted = fs_state(dir.path());
    assert!(observer(&restarted).await.is_none());
    follow(&restarted).await;
    assert!(observer(&restarted).await.is_some());

    std::fs::write(dir.path().join(switch::FILE_NAME), "{").unwrap();
    follow(&restarted).await;
    assert!(observer(&restarted).await.is_none());
}

/// Prevents: switching on with anything but the numbers of a count, or a
/// refusal that writes something or does not say how to go on.
#[tokio::test]
async fn it_is_switched_on_only_with_the_numbers_of_a_count() {
    let dir = tempfile::tempdir().unwrap();
    let state = fs_state(dir.path());
    let refused = async |agreed: &Value| {
        let refused = set(&state, Some(agreed), &connection()).await;
        assert!(!dir.path().join(switch::FILE_NAME).exists());
        assert!(observer(&state).await.is_none());
        let refused = refused.unwrap_err();
        assert_eq!(refused.code(), "session/invalid_request");
        refused.to_string()
    };
    let again = "the numbers have to be counted again";
    for agreed in [Value::Null, json!({}), json!({ "chats": 0 })] {
        let why = refused(&agreed).await;
        assert!(why.contains(again), "{why}");
        assert!(why.contains("session::tool-output::report"), "{why}");
    }

    let numbers = count(&state).await;
    for nothing in [Value::Null, json!({})] {
        let why = refused(&nothing).await;
        assert!(why.contains("0 tool results in 0 chats"), "{why}");
        assert!(!why.contains(again), "{why}");
        // The call that works can be copied from it.
        let arguments = &why[why.find('{').expect("the arguments")..];
        let arguments: Value = serde_json::from_str(arguments).unwrap();
        assert_eq!(arguments, numbers);
    }
    for name in numbers.as_object().unwrap().keys() {
        for other in [json!(99), json!("0"), Value::Null] {
            let mut agreed = numbers.clone();
            agreed[name] = other;
            let why = refused(&agreed).await;
            assert!(why.contains(again), "{name}: {why}");
        }
        let mut agreed = numbers.clone();
        agreed.as_object_mut().unwrap().remove(name);
        refused(&agreed).await;
    }
    let mut agreed = numbers.clone();
    agreed["one_more"] = json!(1);
    refused(&agreed).await;

    let done = set(&state, Some(&numbers), &connection()).await;
    let (switch, count) = done.unwrap();
    let switch = switch.expect("a file");
    assert!(switch.on);
    assert_eq!(json!(switch.counted), numbers, "the yes keeps them");
    assert!(!count.expect("a count").large_enough);

    // It is on already, and the arguments are looked at all the same.
    let other = set(&state, Some(&json!({})), &connection()).await;
    assert!(other.is_err());
    assert_eq!(switch::read(dir.path()), Some(switch));
    let off = turn(&state, false).await.expect("a file");
    assert_eq!(off.counted, None);
}

/// Prevents: numbers of another folder, or from before a restart, counting.
#[tokio::test]
async fn a_count_is_of_one_folder_and_one_start() {
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let state = fs_state(first.path());
    let numbers = count(&state).await;
    let set_with = async |state: &AppState| {
        let done = set(state, Some(&numbers), &connection()).await;
        done.map(|_| ())
    };

    let restarted = fs_state(first.path());
    assert!(set_with(&restarted).await.is_err());
    for folder in [second.path(), first.path()] {
        let config = fs_config(folder);
        apply_runtime(&state, config).await.unwrap();
        assert!(set_with(&state).await.is_err());
        assert_eq!(switch::read(folder), None);
    }
}

/// Prevents: a yes to one folder deleting in another.
#[tokio::test]
async fn after_a_folder_change_the_observer_follows_the_new_file() {
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let state = fs_state(first.path());
    turn(&state, true).await;
    for other in [fs_config(second.path()), bridge_config()] {
        let before = observer(&state).await.expect("an observer");
        apply_runtime(&state, other).await.unwrap();
        assert!(observer(&state).await.is_none());
        assert_eq!(before.state(), ObserverState::Disposed);

        apply_runtime(&state, fs_config(first.path()))
            .await
            .unwrap();
        assert!(observer(&state).await.is_some());
    }
    assert_eq!(switch::read(second.path()), None);
}

/// Prevents: a bridged instance keeping a switch for chats it does not have.
#[tokio::test]
async fn a_bridged_instance_refuses_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let state = fs_state(dir.path());
    apply_runtime(&state, bridge_config()).await.unwrap();
    for agreed in [Some(&json!({})), None] {
        let refused = set(&state, agreed, &connection()).await.unwrap_err();
        assert_eq!(refused.code(), "session/invalid_request");
        assert!(refused.to_string().contains("in another one"), "{refused}");
        assert!(observer(&state).await.is_none());
    }
    assert!(!dir.path().join(switch::FILE_NAME).exists());
}

/// Prevents: two calls at the same moment leaving a file that says one thing
/// and an observer that says the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn calls_at_once_leave_file_and_observer_agreeing() {
    let dir = tempfile::tempdir().unwrap();
    let state = fs_state(dir.path());
    let yes = count(&state).await;
    for round in 0..20 {
        let calls: Vec<_> = (0..8)
            .map(|n| {
                let state = state.clone();
                let agreed = ((n + round) % 2 == 0).then(|| yes.clone());
                tokio::spawn(async move { set(&state, agreed.as_ref(), &connection()).await })
            })
            .collect();
        for call in calls {
            call.await.unwrap().unwrap();
        }
        let on = switch::is_on(Some(dir.path()));
        assert_eq!(observer(&state).await.is_some(), on);
    }
}

/// Prevents: an agent that calls the target by name, or observes something
/// with it, starting a pass.
#[tokio::test]
async fn only_the_workers_own_observer_starts_a_pass() {
    let from = |observer_id: &str| Activation {
        observer_id: observer_id.to_string(),
        activation_id: Some("a_1".to_string()),
    };
    let nightly = Nightly::default();
    assert!(!nightly.is_own_tick(None).await);
    assert!(!nightly.is_own_tick(Some(&from("another"))).await);

    let own = iii_sdk::register_worker("ws://127.0.0.1:9", iii_sdk::InitOptions::default())
        .observe(tick_source(), TICK_FN);
    let tick = from(own.id());
    *nightly.observer.lock().await = Some(own);
    assert!(nightly.is_own_tick(Some(&tick)).await);
    assert!(!nightly.is_own_tick(Some(&from("another"))).await);
    assert!(!nightly.is_own_tick(None).await);

    nightly.observer.lock().await.take();
    assert!(!nightly.is_own_tick(Some(&tick)).await);
}

/// A new adapter must not overlap an old pass or forget its outcome.
#[tokio::test]
async fn passes_and_reports_take_turns_across_reload() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let state = fs_state(first.path());
    let mut running = state.ctx.nightly.whole_store.lock().await;
    apply_runtime(&state, fs_config(second.path()))
        .await
        .unwrap();
    let service = state.runtime.read().await.service.clone();
    assert!(service.report_tool_output().await.is_err());
    let pass = DeletionPass {
        at: 123,
        ..Default::default()
    };
    *running = Some(pass.clone());
    drop(running);
    assert_eq!(
        service.report_tool_output().await.unwrap().last_deletion,
        Some(pass)
    );
}

/// An expired report must leave the switch and schedule untouched.
#[tokio::test]
async fn an_expired_count_cannot_enable() {
    use crate::service::{SessionService, UuidIds};
    use std::sync::atomic::{AtomicI64, Ordering};

    struct Time(AtomicI64);
    impl Clock for Time {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let state = fs_state(dir.path());
    let clock = Arc::new(Time(AtomicI64::new(0)));
    {
        let mut runtime = state.runtime.write().await;
        runtime.service = Arc::new(
            SessionService::with_parts(
                runtime.store.clone(),
                Arc::new(UuidIds),
                clock.clone(),
                &runtime.config,
            )
            .with_nightly(state.ctx.nightly.clone()),
        );
    }
    let numbers = count(&state).await;
    clock.0.store(crate::cleanup::DAY_MS + 1, Ordering::SeqCst);
    assert!(set(&state, Some(&numbers), &connection()).await.is_err());
    assert!(!dir.path().join(switch::FILE_NAME).exists());
    assert!(observer(&state).await.is_none());
}

/// Neither a configuration reload nor a stray boolean may enable deletion.
#[tokio::test]
async fn settings_cannot_enable_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let state = fs_state(dir.path());
    let mut config = fs_config(dir.path());
    config.default_list_limit = 12;
    apply_runtime(&state, config.clone()).await.unwrap();
    let mut value = config.to_json();
    value["delete_old_tool_output"] = json!(true);
    assert!(WorkerConfig::from_json(&value).is_err());
    follow(&state).await;
    assert!(observer(&state).await.is_none());
    assert!(!dir.path().join(switch::FILE_NAME).exists());
}
