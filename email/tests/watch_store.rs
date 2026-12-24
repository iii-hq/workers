//! The mail watches in this repository's own `state` worker, on an isolated
//! real engine (`III_ENGINE_BIN` and `III_STATE_BIN`; the test skips when one
//! is not set): beside the listeners' marks in the email worker's private
//! namespace, never in a public scope, and there after a restart of `state`.

#[path = "common/real_engine.rs"]
mod real_engine;

use email::provider::imap::resume::{Mark, MarkStore, Place, Stored};
use email::provider::imap::state_marks::StateMarks;
use email::watch::store::{Store, WATCH_SCOPE};
use real_engine::{RealEngine, RealState, call, supplied};
use serde_json::{Value, json};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn watches_are_kept_beside_the_marks_and_outlive_a_restart_of_state() {
    let (Some(engine), Some(state_bin)) = (RealEngine::start().await, supplied("III_STATE_BIN"))
    else {
        eprintln!("skipping: set III_ENGINE_BIN and III_STATE_BIN to run against a real state");
        return;
    };
    let state = RealState::start(&state_bin, &engine).await;
    let iii = engine.client("email").await;
    let inbox = Place {
        account: "support".into(),
        host: "imap.example.com".into(),
        port: 993,
        login: "help".into(),
        folder: "INBOX".into(),
    };
    let mark = Mark {
        uid_validity: 7,
        uid: 42,
    };
    let (first, second) = (json!({ "looks": 1 }), json!({ "looks": 2 }));

    // Each claims a scope of its own, whichever comes first.
    StateMarks::new(iii.clone()).save(&inbox, mark).await;
    let store = Store::new(iii.clone());
    store.put("w", &Value::Null, &first).await.unwrap();
    store.put("over", &Value::Null, &first).await.unwrap();
    store.put("over", &first, &Value::Null).await.unwrap();
    assert_eq!(store.all().await.unwrap(), vec![first.clone()]);
    let marks = StateMarks::new(iii.clone());
    assert_eq!(marks.load(&inbox, 7).await, Stored::Mark(mark));

    let request = json!({ "scope": WATCH_SCOPE });
    let refused = call(&iii, "state::list", request).await.unwrap_err();
    assert!(refused.to_string().contains("RESERVED_SCOPE"), "{refused}");

    iii.shutdown_async().await;
    state.stop().await;
    let _state = RealState::start(&state_bin, &engine).await;
    let iii = engine.client("email").await;
    let store = Store::new(iii.clone());
    assert_eq!(store.all().await.unwrap(), vec![first.clone()]);
    store.put("w", &first, &second).await.unwrap();
    assert_eq!(store.all().await.unwrap(), vec![second]);
    let marks = StateMarks::new(iii.clone());
    assert_eq!(marks.load(&inbox, 7).await, Stored::Mark(mark));

    iii.shutdown_async().await;
}
