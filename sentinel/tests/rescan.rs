//! What an older version stored goes through the redactor again.

#[path = "support/db.rs"]
mod db;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use db::TestDb;
use sentinel::fingerprint::trace_fingerprint;
use sentinel::normalize::Normalizer;
use sentinel::rescan::rescan;
use sentinel::store::Db;
use sentinel::store::schema::WHOLE_VALUES_SINCE_KEY;
use sentinel::{
    ErrorSourceV1, NamedRow, OccurrenceWrite, RecordOutcome, Redactor, SentinelError, Statement,
    StepResult, Store,
};
use serde_json::{Value, json};

const OLD: &str = "exited 1: DB_PASSWORD=hunter2horse";
const NEW: &str = "exited 1: DB_[redacted:key_value]";

async fn store() -> Store<TestDb> {
    let store = Store::new(db::test_db().await);
    store.migrate().await.expect("migrate");
    store
}

/// What is in `store` is from a version before the one that takes values whole,
/// and that one opens it now.
async fn upgrade<D: Db>(store: &Store<D>) {
    tokio::time::sleep(Duration::from_millis(2)).await;
    let note = json!(WHOLE_VALUES_SINCE_KEY);
    store
        .db()
        .execute("DELETE FROM sentinel_meta WHERE key = ?", vec![note])
        .await
        .expect("an older version wrote no note");
    store.migrate().await.expect("open the store");
}

fn identity(message: &str) -> String {
    let message = Normalizer::new(&[]).normalize(message);
    trace_fingerprint("default", "shop", "shop::pay", Some("Exit"), &message)
}

/// A failure as a version from before these rules wrote it.
async fn stored<D: Db>(store: &Store<D>, message: &str, fingerprint: &str) -> String {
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
        namespace_ambiguous: false,
        pending_occurrence_id: None,
    };
    match store.record_occurrence(&write).await.expect("record") {
        RecordOutcome::Created { group_id } | RecordOutcome::Counted { group_id, .. } => group_id,
        other => panic!("not recorded: {other:?}"),
    }
}

async fn everything<D: Db>(store: &Store<D>) -> String {
    let mut all = Vec::new();
    for table in ["sentinel_groups", "sentinel_occurrences"] {
        let select = format!("SELECT * FROM {table}");
        let rows = store.db().query(&select, vec![]).await.unwrap();
        all.extend(rows.into_iter().map(Value::Object));
    }
    Value::Array(all).to_string()
}

async fn go<D: Db>(store: &Store<D>) -> u64 {
    rescan(store, &[], &Normalizer::new(&[]))
        .await
        .expect("rescan")
}

#[tokio::test]
async fn what_an_older_version_stored_loses_its_secrets() {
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
    assert_eq!(go(&store).await, 0, "and a second pass finds nothing");
    assert_eq!(everything(&store).await, all);
}

/// An older sentinel on the same store goes on writing the way it did.
#[tokio::test]
async fn what_is_stored_after_a_pass_goes_at_the_next() {
    let store = store().await;
    go(&store).await;
    let group = stored(&store, OLD, &identity(OLD)).await;
    assert_eq!(go(&store).await, 2, "the group and its occurrence");
    assert!(!everything(&store).await.contains("hunter2horse"));
    assert_eq!(stored(&store, NEW, &identity(NEW)).await, group);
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

/// The redactor of 0.2.10 took a value up to its first space, comma or quote.
/// Each pair is what a failure said, and what that version stored of it.
#[tokio::test]
async fn a_value_of_which_only_the_beginning_went_goes_whole() {
    let pairs: Vec<(String, String)> =
        serde_json::from_str(include_str!("fixtures/redact/left_behind.json")).unwrap();
    assert!(pairs.len() >= 23);
    for (said, kept) in pairs {
        let store = store().await;
        let group = stored(&store, &kept, &identity(&kept)).await;
        upgrade(&store).await;
        go(&store).await;
        let all = everything(&store).await;
        for left in [
            "S3cr3t", "dXNlcjp", "9f86d08", "6629fae", "horse", "session=",
        ] {
            assert!(!all.contains(left), "{left} of {kept:?}: {all}");
        }
        let fresh = Redactor::default().redact(&said).0;
        assert_eq!(
            stored(&store, &fresh, &identity(&fresh)).await,
            group,
            "{said:?} is the problem it was"
        );
    }
}

/// What stands after the mark once the rest is gone is not a rest: a pass
/// every day would take one word more of the same row each time. A stop in
/// between changes nothing, since the row and the note go together.
#[tokio::test]
async fn the_rest_of_a_value_goes_once() {
    let store = store().await;
    for name in ["charge", "refund", "void"] {
        let message = format!("{name} [redacted:key_value] S3cr3tV4lue9xQ 0199f1a2b3c4");
        stored(&store, &message, &identity(&message)).await;
    }
    upgrade(&store).await;
    assert_eq!(go(&store).await, 6, "three groups and their occurrences");
    let all = everything(&store).await;
    assert!(!all.contains("S3cr3t"), "{all}");
    assert!(
        all.contains("void [redacted:key_value] 0199f1a2b3c4"),
        "{all}"
    );
    assert_eq!(go(&store).await, 0, "and nothing the day after");
    assert_eq!(everything(&store).await, all);
}

/// `token=… 0199f1a2b3c4` holds a token and the id of a request: only an
/// older version's mark says nothing about what follows it. The version that
/// captured this one took values whole and had no pass over the store yet: the
/// next one starts later, and its first pass leaves it as it is.
#[tokio::test]
async fn what_was_captured_whole_is_not_taken_for_what_an_older_version_left() {
    let store = store().await;
    let message = "refused [redacted:key_value] 0199f1a2b3c4";
    stored(&store, message, &identity(message)).await;
    tokio::time::sleep(Duration::from_millis(2)).await;
    store.migrate().await.expect("the next version opens it");
    assert_eq!(go(&store).await, 1, "the cookie of its evidence");
    let groups = store
        .db()
        .query("SELECT message_sample FROM sentinel_groups", vec![])
        .await
        .unwrap();
    assert_eq!(groups[0]["message_sample"], json!(message));
}

/// `[0-9]+` is in `[redacted:custom:0]` as well.
#[tokio::test]
async fn a_pattern_of_the_operators_does_not_take_its_own_mark() {
    let store = store().await;
    stored(&store, "card 4929 refused", "fp-card").await;
    let patterns = ["[0-9]+".to_string()];
    let normalizer = Normalizer::new(&[]);
    for _ in 0..3 {
        rescan(&store, &patterns, &normalizer)
            .await
            .expect("rescan");
        let groups = store
            .db()
            .query("SELECT message_sample FROM sentinel_groups", vec![])
            .await
            .unwrap();
        assert_eq!(
            groups[0]["message_sample"],
            json!("card [redacted:custom:0] refused")
        );
    }
}

/// A database that stops at the first write of an identity.
struct Stops(TestDb, AtomicBool);

impl Stops {
    fn at(&self, sql: &str) -> Result<(), SentinelError> {
        if sql.contains("SET fingerprint") && !self.1.swap(true, Ordering::Relaxed) {
            return Err(SentinelError::dependency("stopped"));
        }
        Ok(())
    }
}

#[async_trait]
impl Db for Stops {
    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<NamedRow>, SentinelError> {
        self.0.query(sql, params).await
    }

    async fn execute(&self, sql: &str, params: Vec<Value>) -> Result<u64, SentinelError> {
        self.at(sql)?;
        self.0.execute(sql, params).await
    }

    async fn transaction(
        &self,
        statements: &[Statement],
    ) -> Result<Vec<StepResult>, SentinelError> {
        for statement in statements {
            self.at(&statement.sql)?;
        }
        self.0.transaction(statements).await
    }
}

#[tokio::test]
async fn a_stop_in_the_middle_leaves_a_group_all_old_or_all_new() {
    let store = Store::new(Stops(db::test_db().await, AtomicBool::new(false)));
    store.migrate().await.expect("migrate");
    let group = stored(&store, OLD, &identity(OLD)).await;
    let normalizer = Normalizer::new(&[]);
    rescan(&store, &[], &normalizer).await.expect_err("stopped");
    go(&store).await;
    assert_eq!(stored(&store, NEW, &identity(NEW)).await, group);
}

#[tokio::test]
async fn an_identity_this_version_does_not_recognise_is_left_alone() {
    let store = store().await;
    stored(&store, OLD, "fp-from-other-rules").await;
    go(&store).await;
    let groups = store
        .db()
        .query(
            "SELECT fingerprint, message_sample FROM sentinel_groups",
            vec![],
        )
        .await
        .unwrap();
    assert_eq!(groups[0]["fingerprint"], json!("fp-from-other-rules"));
    assert_eq!(groups[0]["message_sample"], json!(NEW));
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
