//! What an older version stored goes through the redactor once.

#[path = "support/db.rs"]
mod db;

use db::TestDb;
use sentinel::fingerprint::trace_fingerprint;
use sentinel::normalize::Normalizer;
use sentinel::rescan::rescan;
use sentinel::store::Db;
use sentinel::{ErrorSourceV1, OccurrenceWrite, RecordOutcome, Redactor, Store};
use serde_json::{Value, json};

const OLD: &str = "exited 1: DB_PASSWORD=hunter2horse";
const NEW: &str = "exited 1: DB_[redacted:key_value]";

async fn store() -> Store<TestDb> {
    let store = Store::new(db::test_db().await);
    store.migrate().await.expect("migrate");
    store
}

fn identity(message: &str) -> String {
    let message = Normalizer::new(&[]).normalize(message);
    trace_fingerprint("default", "shop", "shop::pay", Some("Exit"), &message)
}

/// A failure as a version from before these rules wrote it.
async fn stored(store: &Store<TestDb>, message: &str, fingerprint: &str) -> String {
    let write = OccurrenceWrite {
        fingerprint: fingerprint.into(),
        source: ErrorSourceV1::Trace,
        dedupe_key: format!("trace:{fingerprint}"),
        at_ms: 1_790_000_000_000,
        namespace: "default".into(),
        service_name: "shop".into(),
        function_id: Some("shop::pay".into()),
        exception_type: Some("Exit".into()),
        title: format!("Exit: {message}"),
        message: message.into(),
        trace_id: Some("t1".into()),
        span_id: Some("s1".into()),
        session_id: None,
        turn_id: None,
        worker_version: None,
        evidence: Some(
            json!({ "logs": [{ "body": message, "attributes": { "cookie": "s3cr3t" } }] })
                .to_string(),
        ),
        never_versioned: false,
        namespace_ambiguous: false,
        pending_occurrence_id: None,
    };
    match store.record_occurrence(&write).await.expect("record") {
        RecordOutcome::Created { group_id } | RecordOutcome::Counted { group_id, .. } => group_id,
        other => panic!("not recorded: {other:?}"),
    }
}

async fn everything(store: &Store<TestDb>) -> String {
    let mut all = Vec::new();
    for table in ["sentinel_groups", "sentinel_occurrences"] {
        let select = format!("SELECT * FROM {table}");
        let rows = store.db().query(&select, vec![]).await.unwrap();
        all.extend(rows.into_iter().map(Value::Object));
    }
    Value::Array(all).to_string()
}

async fn go(store: &Store<TestDb>) -> u64 {
    rescan(store, &Redactor::default(), &Normalizer::new(&[]))
        .await
        .expect("rescan")
}

#[tokio::test]
async fn what_an_older_version_stored_loses_its_secrets_once() {
    let store = store().await;
    // More than a page, and one with nothing to hide.
    for n in 0..60 {
        stored(&store, &format!("{OLD} at step {n}"), &format!("fp-{n}")).await;
    }
    stored(&store, "expected 41, found 42", "fp-calm").await;
    assert_eq!(go(&store).await, 121, "60 groups, and all 61 cookies");
    let all = everything(&store).await;
    assert!(!all.contains("hunter2horse"), "{all}");
    assert!(!all.contains("s3cr3t"), "{all}");
    assert!(all.contains("expected 41, found 42"), "the rest stays");

    // It is done: a row that slips in some other way is not looked for.
    store
        .db()
        .execute("UPDATE sentinel_groups SET summary = ?", vec![json!(OLD)])
        .await
        .unwrap();
    assert_eq!(go(&store).await, 0);
}

#[tokio::test]
async fn a_failure_people_already_have_does_not_open_a_second_problem() {
    let store = store().await;
    let group = stored(&store, OLD, &identity(OLD)).await;
    go(&store).await;
    assert_eq!(
        stored(&store, NEW, &identity(NEW)).await,
        group,
        "the next failure is captured redacted, and is the same problem"
    );
}

#[tokio::test]
async fn an_identity_this_version_does_not_recognise_is_left_alone() {
    let store = store().await;
    stored(&store, OLD, "fp-from-other-rules").await;
    go(&store).await;
    let all = everything(&store).await;
    assert!(all.contains("fp-from-other-rules"), "{all}");
    assert!(!all.contains("hunter2horse"), "{all}");
}

#[tokio::test]
async fn two_problems_that_differed_only_in_the_secret_both_survive() {
    let store = store().await;
    let first = stored(&store, OLD, &identity(OLD)).await;
    let other = "exited 1: DB_PASSWORD=battery-staple";
    let second = stored(&store, other, &identity(other)).await;
    assert_ne!(first, second);
    go(&store).await;
    let groups = store
        .db()
        .query("SELECT message_sample FROM sentinel_groups", vec![])
        .await
        .unwrap();
    assert_eq!(groups.len(), 2);
    assert!(groups.iter().all(|row| row["message_sample"] == json!(NEW)));
}
