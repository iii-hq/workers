//! What the store asks of `state`, and what it does when that says no.

use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::json;

use super::fake_state::FakeState;
use super::reading::Reading;
use super::store::Store;
use super::types::{Part, StopOn, Watch, WatchSpec};

const CLAIM: &str = "state::claim-namespace";
const LIST: &str = "web::state::list";
const GET: &str = "web::state::get";
const WRITE: &str = "web::state::compare-and-set";

fn watch(id: &str) -> Watch {
    let now: DateTime<Utc> = "2026-01-05T08:00:00Z".parse().unwrap();
    let spec = WatchSpec {
        watch_id: id.into(),
        part: Part {
            url: "https://site.test/".into(),
            selector: None,
            ignore: Vec::new(),
            text_appears: None,
            text_disappears: None,
        },
        every_minutes: 15,
        stop_on: StopOn::Gone,
        expires_at: now + TimeDelta::days(1),
    };
    let reading = Reading {
        lines: vec!["x".into()],
        characters: 1,
        beginning: "x".into(),
    };
    Watch::start(spec, reading, 0, now)
}

/// What a worker that starts now finds.
async fn found(state: &Arc<FakeState>) -> Vec<String> {
    let watches = Store::new(state.clone()).load().await.unwrap();
    watches.into_iter().map(|w| w.spec.watch_id).collect()
}

// Prevents: a call of a function that the namespace does not have, or one that
// goes to another scope.
#[tokio::test]
async fn it_claims_its_namespace_and_calls_nothing_else_of_state() {
    let state = Arc::new(FakeState::default());
    let store = Store::new(state.clone());
    assert!(store.load().await.unwrap().is_empty());
    assert_eq!(state.asked(), [CLAIM, LIST]);

    let (mut one, two) = (watch("w1"), watch("w2"));
    store.save(&one).await.unwrap();
    assert_eq!(state.asked(), [WRITE, WRITE], "its id, then the watch");
    one.last_error = Some("away".into());
    store.save(&one).await.unwrap();
    assert_eq!(state.asked(), [WRITE; 3], "its id, and over what is there");
    store.save(&two).await.unwrap();
    state.asked();

    let started_again = Store::new(state.clone());
    let stored = started_again.load().await.unwrap();
    assert_eq!(json!(stored), json!([one, two]));
    assert_eq!(state.asked(), [CLAIM, LIST, GET, GET]);

    started_again.forget("w1").await.unwrap();
    assert_eq!(state.asked(), [WRITE; 4]);
    assert_eq!(json!(*state.watches.lock().unwrap()), json!({ "w2": two }));
    assert_eq!(json!(*state.ids.lock().unwrap()), json!({ "w2": "w2" }));
}

// Prevents: a watch that starts without a place to be kept, and one that never
// starts again once `state` was updated.
#[tokio::test]
async fn without_the_claim_nothing_is_read_or_written() {
    for (old, why) in [(true, "older than 0.21.5"), (false, "FORBIDDEN")] {
        let state = Arc::new(FakeState::default());
        state.old.store(old, SeqCst);
        state.refuses.store(!old, SeqCst);
        let store = Store::new(state.clone());
        let error = store.load().await.unwrap_err();
        assert!(error.contains(why), "{error}");
        let error = store.save(&watch("w1")).await.unwrap_err();
        assert!(error.contains(why), "{error}");
        assert!(store.forget("w1").await.is_err());
        assert_eq!(state.asked(), [CLAIM; 3]);
        assert!(state.watches.lock().unwrap().is_empty());
        assert!(state.ids.lock().unwrap().is_empty());

        state.old.store(false, SeqCst);
        state.refuses.store(false, SeqCst);
        store.save(&watch("w1")).await.unwrap();
        assert_eq!(found(&state).await, ["w1"]);
    }
}

// Prevents: every later save failing after a restart of `state`.
#[tokio::test]
async fn a_state_that_starts_again_without_the_claim_gets_it_again() {
    let state = Arc::new(FakeState::default());
    let store = Store::new(state.clone());
    store.save(&watch("w1")).await.unwrap();
    state.asked();

    state.loses_the_records(false);
    store.save(&watch("w1")).await.unwrap();
    let again = [WRITE, CLAIM, WRITE, WRITE];
    assert_eq!(state.asked(), again, "its id, then the watch");
    assert_eq!(found(&state).await, ["w1"]);

    state.down.store(true, SeqCst);
    assert!(store.save(&watch("w2")).await.is_err());
    state.down.store(false, SeqCst);
    store.save(&watch("w2")).await.unwrap();
    assert_eq!(found(&state).await, ["w1", "w2"]);
}

// Prevents: a watch stored without its id, which the next start of this worker
// does not find.
#[tokio::test]
async fn a_state_that_lost_records_and_kept_the_claim_gets_the_id_again() {
    let state = Arc::new(FakeState::default());
    let store = Store::new(state.clone());
    store.save(&watch("w1")).await.unwrap();
    state.asked();

    state.loses_the_records(true);
    store.save(&watch("w1")).await.unwrap();
    assert_eq!(state.asked(), [WRITE, WRITE], "it did not say so");
    assert_eq!(found(&state).await, ["w1"]);

    // The id alone.
    state.ids.lock().unwrap().clear();
    store.save(&watch("w1")).await.unwrap();
    assert_eq!(found(&state).await, ["w1"]);
}

// Prevents: ids that pile up, each asked for at every start.
#[tokio::test]
async fn an_id_without_its_watch_is_removed() {
    let state = Arc::new(FakeState::default());
    // The worker stopped before the second write.
    state.ids.lock().unwrap().insert("w1".into(), json!("w1"));
    let store = Store::new(state.clone());
    assert!(store.load().await.unwrap().is_empty());
    assert!(state.ids.lock().unwrap().is_empty());
    store.save(&watch("w1")).await.unwrap();
    assert_eq!(found(&state).await, ["w1"]);
}
