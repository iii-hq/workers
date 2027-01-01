use super::*;

fn status(state: &str, started_at: u64, revision: u64) -> CloneStatus {
    CloneStatus {
        id: "clone-1".into(),
        state: state.into(),
        started_at,
        revision,
        ..CloneStatus::default()
    }
}

#[test]
fn an_event_that_comes_late_or_twice_changes_nothing() {
    let clones = Clones::default();
    assert!(clones.take(status("running", 1, 5), None));
    assert!(!clones.take(status("running", 1, 5), None), "twice");
    assert!(!clones.take(status("running", 1, 4), None), "late");
    assert_eq!(clones.last("clone-1").unwrap().revision, 5);
    assert!(clones.take(status("failed", 1, 6), None));
    assert!(!clones.take(status("running", 1, 7), None), "after its end");
    assert_eq!(clones.last("clone-1").unwrap().state, "failed");
    // Another try.
    assert!(clones.take(status("waiting", 2, 7), None));
    assert!(
        !clones.take(status("failed", 1, 6), None),
        "of the first try"
    );
    assert_eq!(clones.last("clone-1").unwrap().state, "waiting");
}

#[test]
fn an_answer_counts_unless_something_was_heard_meanwhile() {
    let clones = Clones::default();
    clones.take(status("running", 9, 500), None);
    // The worker's clock was set back, and it counts from what it had kept.
    std::thread::sleep(Duration::from_millis(5));
    let asked = Instant::now();
    assert!(clones.take(status("waiting", 3, 2), Some(asked)));
    assert_eq!(clones.last("clone-1").unwrap().started_at, 3);

    let asked = Instant::now();
    std::thread::sleep(Duration::from_millis(5));
    clones.take(status("failed", 3, 9), None);
    assert!(!clones.take(status("running", 3, 8), Some(asked)));
    assert_eq!(clones.last("clone-1").unwrap().state, "failed");
}

#[test]
fn what_was_under_way_is_doubted_and_what_ended_is_not() {
    let clones = Clones::default();
    clones.take(status("running", 1, 1), None);
    assert!(clones.is_fresh("clone-1"));
    std::thread::sleep(Duration::from_millis(5));
    assert!(clones.doubt("clone-1", Instant::now()));
    assert!(clones.last("clone-1").is_none());
    assert!(!clones.is_fresh("clone-1"));
    clones.take(status("stopped", 1, 2), None);
    std::thread::sleep(Duration::from_millis(5));
    assert!(!clones.doubt("clone-1", Instant::now()));
    assert_eq!(clones.last("clone-1").unwrap().state, "stopped");
}

fn invocation(observed: bool) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: ON_CLONE_CHANGED_ID.into(),
        invocation_id: "inv-1".into(),
        caller: None,
        activation: observed.then(|| iii_sdk::protocol::Activation {
            observer_id: "obs-1".into(),
            activation_id: None,
        }),
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    }
}

/// What calls the target itself is no news of a clone.
#[tokio::test]
async fn only_the_observed_event_counts() {
    let deps = crate::functions::observe::tests::disconnected_deps();
    let _project = super::super::repository::tests::waits_for_a_clone(&deps, "/w/web").await;
    let event = crate::observed::envelope(ide::ON_CHANGED_FN, json!(status("running", 1, 1)));
    for (observed, heard) in [(false, false), (true, true)] {
        let delivered = serde_json::from_value(event.clone()).unwrap();
        let call = watch::on_delivered(&deps, delivered);
        iii_sdk::scope(invocation(observed), call).await;
        assert_eq!(deps.clones.last("clone-1").is_some(), heard);
    }
}

#[test]
fn a_silence_is_over_when_something_was_heard() {
    let clones = Clones::default();
    let asked = Instant::now();
    clones.unanswered(asked);
    assert!(clones.is_quiet());
    std::thread::sleep(Duration::from_millis(5));
    clones.heard();
    assert!(!clones.is_quiet());
    // Asked before, and given up on after.
    clones.unanswered(asked);
    assert!(!clones.is_quiet());
    std::thread::sleep(Duration::from_millis(5));
    clones.unanswered(Instant::now());
    assert!(clones.is_quiet());
}
