//! What an older version stored goes through the redactor again.

#[path = "support/db.rs"]
mod db;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use db::{SqliteDb, TestDb};
use sentinel::fingerprint::trace_fingerprint;
use sentinel::normalize::Normalizer;
use sentinel::rescan::{keep, rescan};
use sentinel::service::{Service, TraceAvailability};
use sentinel::store::Db;
use sentinel::store::schema::WHOLE_VALUES_SINCE_KEY;
use sentinel::{
    ConfigCell, Counters, ErrorSourceV1, GroupGetRequestV1, GroupsListRequestV1, IgnoreRuleV1,
    NamedRow, OccurrenceWrite, RecordOutcome, Redactor, SentinelError, Statement, StepResult,
    Store, WorkerConfig,
};
use serde_json::{Value, json};
use tokio::sync::Mutex;

const OLD: &str = "exited 1: DB_PASSWORD=hunter2horse";
const NEW: &str = "exited 1: DB_[redacted:key_value]";
/// What an older version left of a value, and then the id of a trace.
const LEFT: &str = "[redacted:key_value] S3cr3tV4lue9xQb7T 4bf92f3577b34da6a3ce929d0e0e4736";
const TAKEN: &str = "[redacted:key_value] 4bf92f3577b34da6a3ce929d0e0e4736";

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
    static FAILURES: AtomicUsize = AtomicUsize::new(0);
    let failure = FAILURES.fetch_add(1, Ordering::Relaxed);
    let write = OccurrenceWrite {
        fingerprint: fingerprint.into(),
        source: ErrorSourceV1::Trace,
        dedupe_key: format!("trace:{failure}"),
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
        never_versioned: false,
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

/// One pass, and how many rows lost something.
async fn go<D: Db>(store: &Store<D>) -> u64 {
    let counters = Counters::default();
    rescan(store, &Normalizer::new(&[]), &counters)
        .await
        .expect("rescan");
    counters.pass().rows_rewritten
}

struct NoTraces;

#[async_trait]
impl TraceAvailability for NoTraces {
    async fn trace_exists(&self, _: &str) -> bool {
        false
    }
}

/// What `sentinel::groups::get` says takes the failures of a group.
async fn same_as<D: Db + 'static>(store: &Arc<Store<D>>, group_id: &str) -> Option<String> {
    let request = GroupGetRequestV1 {
        group_id: group_id.into(),
        _caller_worker_id: None,
    };
    let service = Service::new(store.clone(), Arc::new(NoTraces));
    service.get(request).await.expect("the group").same_as
}

async fn samples<D: Db>(store: &Store<D>) -> Vec<String> {
    let select = "SELECT message_sample FROM sentinel_groups ORDER BY id";
    let rows = store.db().query(select, vec![]).await.unwrap();
    rows.iter()
        .map(|row| row["message_sample"].as_str().unwrap().to_string())
        .collect()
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
        let message = format!("{name} {LEFT}");
        stored(&store, &message, &identity(&message)).await;
    }
    upgrade(&store).await;
    assert_eq!(go(&store).await, 6, "three groups and their occurrences");
    let all = everything(&store).await;
    assert!(!all.contains("S3cr3t"), "{all}");
    assert!(all.contains(&format!("void {TAKEN}")), "{all}");
    assert_eq!(go(&store).await, 0, "and nothing the day after");
    assert_eq!(everything(&store).await, all);
}

/// `token=… 4bf92f35…` holds a token and the id of a trace: only an
/// older version's mark says nothing about what follows it. The version that
/// captured this one took values whole and had no pass over the store yet: the
/// next one starts later, and its first pass leaves it as it is.
#[tokio::test]
async fn what_was_captured_whole_is_not_taken_for_what_an_older_version_left() {
    let store = store().await;
    let message = format!("refused {TAKEN}");
    stored(&store, &message, &identity(&message)).await;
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

/// A database that lets `past` calls with these words go and fails the `left`
/// after them.
struct Stops<D> {
    db: D,
    at: &'static str,
    past: AtomicUsize,
    left: AtomicUsize,
}

impl<D> Stops<D> {
    fn new(db: D, at: &'static str, left: usize) -> Self {
        Self::after(0, db, at, left)
    }

    fn after(past: usize, db: D, at: &'static str, left: usize) -> Self {
        let (past, left) = (AtomicUsize::new(past), AtomicUsize::new(left));
        Self { db, at, past, left }
    }

    fn at(&self, sql: &str) -> Result<(), SentinelError> {
        let one = |of: &AtomicUsize| {
            of.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
                .is_ok()
        };
        if sql.contains(self.at) && !one(&self.past) && one(&self.left) {
            return Err(SentinelError::dependency("stopped"));
        }
        Ok(())
    }
}

#[async_trait]
impl<D: Db> Db for Stops<D> {
    async fn is_sqlite(&self) -> Result<bool, SentinelError> {
        self.db.is_sqlite().await
    }

    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<NamedRow>, SentinelError> {
        self.at(sql)?;
        self.db.query(sql, params).await
    }

    async fn execute(&self, sql: &str, params: Vec<Value>) -> Result<u64, SentinelError> {
        self.at(sql)?;
        self.db.execute(sql, params).await
    }

    async fn transaction(
        &self,
        statements: &[Statement],
    ) -> Result<Vec<StepResult>, SentinelError> {
        for (index, statement) in statements.iter().enumerate() {
            if let Err(error) = self.at(&statement.sql) {
                // What came before it was written, and is taken back.
                let mut begun = statements[..index].to_vec();
                begun.push(Statement::new("SELECT nothing FROM nowhere", vec![]));
                self.db.transaction(&begun).await.expect_err("taken back");
                return Err(error);
            }
        }
        self.db.transaction(statements).await
    }
}

/// A page of groups is one transaction. It stops at the third of five.
#[tokio::test]
async fn a_stop_in_the_middle_leaves_a_page_all_old_or_all_new() {
    let store = Store::new(Stops::after(2, db::test_db().await, "SET fingerprint", 1));
    store.migrate().await.expect("migrate");
    let texts = |of: &str| ["a", "b", "c", "d", "e"].map(|one| format!("{one} {of}"));
    let mut groups = Vec::new();
    for text in texts(OLD) {
        groups.push(stored(&store, &text, &identity(&text)).await);
    }
    let counters = Counters::default();
    rescan(&store, &Normalizer::new(&[]), &counters)
        .await
        .expect_err("stopped");
    assert_eq!(samples(&store).await, texts(OLD), "none went alone");
    assert_eq!(
        counters.pass().rows_rewritten,
        0,
        "and none is said to have"
    );
    assert_eq!(go(&store).await, 10);
    for (text, group) in texts(NEW).iter().zip(groups) {
        assert_eq!(stored(&store, text, &identity(text)).await, group);
    }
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
    let store = Arc::new(store().await);
    let first = stored(&store, OLD, &identity(OLD)).await;
    let other = "exited 1: DB_PASSWORD=battery-staple";
    let second = stored(&store, other, &identity(other)).await;
    assert_ne!(first, second);
    go(&store).await;
    assert_eq!(samples(&store).await, [NEW, NEW]);
    // The next failure is counted in the first, and the second says so.
    assert_eq!(stored(&store, NEW, &identity(NEW)).await, first);
    assert_eq!(same_as(&store, &second).await, Some(first));
}

/// What a person left of a problem. `resolved` with a rule is solved until a
/// version, which is no rule of its own in the store.
async fn left<D: Db>(store: &Store<D>, group: &str, status: &str, rule: Option<&IgnoreRuleV1>) {
    let until = i32::from(status == "resolved" && rule.is_some());
    let rule = rule.filter(|_| until == 0);
    let rule = rule.map(|rule| serde_json::to_string(rule).unwrap());
    let update = "UPDATE sentinel_groups SET status = ?, ignore_rule = ?, \
                  resolve_until_version_change = ? WHERE id = ?";
    let params = vec![json!(status), json!(rule), json!(until), json!(group)];
    store.db().execute(update, params).await.expect("left");
}

/// Two problems read the same after a pass, and one of them goes on counting.
/// Whatever was decided about the two, it is not one that nobody hears of
/// while the other would be heard of.
#[tokio::test]
async fn of_two_that_read_the_same_the_one_people_hear_of_goes_on() {
    use IgnoreRuleV1::{Forever, Occurrences, VersionChange};
    // How soon the next failure is heard of: it is open, that failure opens it
    // again, it waits for more than that, never.
    let states = [
        ("new", None, 0),
        ("investigating", None, 0),
        ("diagnosed", None, 0),
        ("regressed", None, 0),
        ("resolved", None, 1),
        ("resolved", Some(VersionChange), 2),
        ("ignored", Some(VersionChange), 2),
        ("ignored", Some(Occurrences { count: 50 }), 2),
        ("ignored", Some(Forever), 3),
    ];
    let named = |(status, rule, _): &(&str, Option<IgnoreRuleV1>, i32)| match rule {
        Some(Forever) => format!("{status} for ever"),
        Some(VersionChange) => format!("{status} until a version"),
        Some(_) => format!("{status} until some more"),
        None => status.to_string(),
    };
    let store = Arc::new(store().await);
    let mut pairs = Vec::new();
    for older in &states {
        for newer in &states {
            // The newer one lost its secret in this pass as well, or it was
            // opened without one, by a failure that came before the pass.
            for secret in ["DB_PASSWORD=battery-staple", "DB_[redacted:key_value]"] {
                let how = if secret.contains('=') { "both" } else { "one" };
                let text = |secret: &str| {
                    let (older, newer) = (named(older), named(newer));
                    format!("{how} old, {older} before {newer}: {secret}")
                };
                let (old, new) = (text("DB_PASSWORD=hunter2horse"), text(secret));
                let first = stored(&store, &old, &identity(&old)).await;
                left(&store, &first, older.0, older.1.as_ref()).await;
                let second = stored(&store, &new, &identity(&new)).await;
                left(&store, &second, newer.0, newer.1.as_ref()).await;
                assert_ne!(first, second);
                let now = text("DB_[redacted:key_value]");
                pairs.push(if newer.2 < older.2 {
                    (now, second, first)
                } else {
                    (now, first, second)
                });
            }
        }
    }
    go(&store).await;
    let once = everything(&store).await;
    assert_eq!(go(&store).await, 0);
    assert_eq!(everything(&store).await, once, "it is decided once");
    let same = pairs.len() as u64;
    assert_eq!(store.same_as_count().await.unwrap(), same);
    for (text, goes_on, other) in pairs {
        assert_eq!(
            stored(&store, &text, &identity(&text)).await,
            goes_on,
            "{text}"
        );
        assert_eq!(same_as(&store, &goes_on).await, None, "{text}");
        assert_eq!(same_as(&store, &other).await, Some(goes_on), "{text}");
    }
}

/// The lists show no problem that is archived.
#[tokio::test]
async fn of_two_solved_ones_the_archived_one_steps_aside() {
    let store = Arc::new(store().await);
    let archived = stored(&store, OLD, &identity(OLD)).await;
    let listed = stored(&store, NEW, &identity(NEW)).await;
    for group in [&archived, &listed] {
        left(&store, group, "resolved", None).await;
    }
    let update = "UPDATE sentinel_groups SET archived = 1 WHERE id = ?";
    let params = vec![json!(archived)];
    store.db().execute(update, params).await.expect("archived");
    go(&store).await;
    assert_eq!(stored(&store, NEW, &identity(NEW)).await, listed);
    assert_eq!(same_as(&store, &archived).await, Some(listed));
}

/// An open one that was archived counts for the two, so its next failure has to
/// bring it back to the lists.
#[tokio::test]
async fn an_archived_one_that_fails_again_is_listed_again() {
    let store = Arc::new(store().await);
    let archived = stored(&store, OLD, &identity(OLD)).await;
    let silent = stored(&store, NEW, &identity(NEW)).await;
    left(&store, &silent, "ignored", Some(&IgnoreRuleV1::Forever)).await;
    let update = "UPDATE sentinel_groups SET archived = 1 WHERE id = ?";
    let params = vec![json!(archived)];
    store.db().execute(update, params).await.expect("archived");
    go(&store).await;
    let service = Service::new(store.clone(), Arc::new(NoTraces));
    let listed = async || {
        let list = service.list(GroupsListRequestV1::default()).await;
        let groups = list.expect("list").groups.into_iter();
        groups.map(|group| group.id).collect::<Vec<_>>()
    };
    assert_eq!(listed().await, Vec::<String>::new());
    assert_eq!(stored(&store, NEW, &identity(NEW)).await, archived);
    assert_eq!(listed().await, [archived]);
}

/// One that stepped aside says who counts now, and not who did for a moment.
#[tokio::test]
async fn of_three_that_read_the_same_two_point_to_the_third() {
    let store = Arc::new(store().await);
    let mut groups = Vec::new();
    for (secret, status, rule) in [
        ("hunter2horse", "ignored", Some(IgnoreRuleV1::Forever)),
        ("battery-staple", "resolved", None),
        ("correct-staple", "new", None),
    ] {
        let text = format!("exited 1: DB_PASSWORD={secret}");
        let group = stored(&store, &text, &identity(&text)).await;
        left(&store, &group, status, rule.as_ref()).await;
        groups.push(group);
    }
    go(&store).await;
    let open = groups.pop().unwrap();
    assert_eq!(stored(&store, NEW, &identity(NEW)).await, open);
    assert_eq!(same_as(&store, &open).await, None);
    for other in groups {
        assert_eq!(same_as(&store, &other).await, Some(open.clone()));
    }
}

fn config(patterns: &[&str]) -> ConfigCell {
    let mut config = WorkerConfig::default();
    config.redaction.patterns = patterns.iter().map(|one| one.to_string()).collect();
    Arc::new(tokio::sync::RwLock::new(Arc::new(config)))
}

/// The database worker restarts, a disk fills up, a call takes too long: the
/// pass goes on by itself, and the status says why it stands still until then.
#[tokio::test(start_paused = true)]
async fn a_pass_that_stops_is_tried_again_within_minutes() {
    let db = Stops::new(SqliteDb::in_memory(), "row_key, message", 5);
    let store = Arc::new(Store::new(db));
    store.migrate().await.expect("migrate");
    stored(&store, OLD, &identity(OLD)).await;
    let counters = Arc::new(Counters::default());
    let pass = tokio::spawn(keep(store.clone(), config(&[]), counters.clone()));

    tokio::time::sleep(Duration::from_millis(500)).await;
    let now = counters.pass();
    assert_eq!((now.finished_ms, now.rows_rewritten), (None, 1), "{now:?}");
    assert!(now.error.unwrap().contains("stopped"));

    tokio::time::sleep(Duration::from_secs(60)).await;
    let now = counters.pass();
    assert!(now.finished_ms.is_some() && now.error.is_none(), "{now:?}");
    assert_eq!((now.rows_read, now.rows_rewritten), (2, 2));
    assert!(!everything(&store).await.contains("hunter2horse"));

    // The day counts from there.
    stored(&store, "again: DB_PASSWORD=hunter2horse", "fp-older").await;
    tokio::time::sleep(Duration::from_secs(23 * 60 * 60)).await;
    assert!(everything(&store).await.contains("hunter2horse"));
    tokio::time::sleep(Duration::from_secs(60 * 60)).await;
    assert!(!everything(&store).await.contains("hunter2horse"));
    pass.abort();
}

/// On a busy machine a call takes too long every few minutes, and a pass that
/// began again each time would never come to the last row.
#[tokio::test(start_paused = true)]
async fn a_pass_goes_on_from_where_it_stopped() {
    let mid = "row_key, message";
    let db = Stops::after(7, Stops::after(3, SqliteDb::in_memory(), mid, 1), mid, 2);
    let store = Arc::new(Store::new(db));
    store.migrate().await.expect("migrate");
    for n in 10..70 {
        stored(&store, &format!("{OLD} {n}"), &format!("fp-{n}")).await;
    }
    let counters = Arc::new(Counters::default());
    let pass = tokio::spawn(keep(store.clone(), config(&[]), counters.clone()));
    tokio::time::sleep(Duration::from_secs(60)).await;
    let now = counters.pass();
    assert!(now.finished_ms.is_some(), "{now:?}");
    assert_eq!(
        (now.rows_read, now.rows_rewritten),
        (120, 120),
        "no row twice"
    );
    assert!(!everything(&store).await.contains("hunter2horse"));
    pass.abort();
}

/// A failure looks for its problem by what that says now, so the jobs of the
/// queue wait for the problems, and not for every failure ever kept.
#[tokio::test(start_paused = true)]
async fn the_problems_go_before_the_first_job_and_the_failures_after() {
    let db = Stops::new(SqliteDb::in_memory(), "row_key, title", 3);
    let db = Stops::new(db, "row_key, message", usize::MAX);
    let store = Arc::new(Store::new(db));
    store.migrate().await.expect("migrate");
    let group = stored(&store, OLD, &identity(OLD)).await;
    let counters = Arc::new(Counters::default());
    let pass = tokio::spawn(keep(store.clone(), config(&[]), counters.clone()));

    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(!counters.may_jobs_go());
    assert_eq!(samples(&store).await, [OLD]);
    tokio::time::timeout(Duration::from_secs(5), counters.jobs_may_go())
        .await
        .expect("a job that waits goes on");
    assert_eq!(stored(&store, NEW, &identity(NEW)).await, group);
    assert_eq!(counters.pass().finished_ms, None);
    pass.abort();
}

/// The groups take longer than the queue waits: the jobs go on, and a failure
/// of a group that is not through opens another. Both say so once it is.
#[tokio::test(start_paused = true)]
async fn after_ten_minutes_the_jobs_go_on_and_what_splits_is_said() {
    let db = Stops::new(SqliteDb::in_memory(), "row_key, title", 10);
    let store = Arc::new(Store::new(db));
    store.migrate().await.expect("migrate");
    let older = stored(&store, OLD, &identity(OLD)).await;
    let calm = stored(&store, "calm", &identity("calm")).await;
    let counters = Arc::new(Counters::default());
    let pass = tokio::spawn(keep(store.clone(), config(&[]), counters.clone()));

    let began = tokio::time::Instant::now();
    counters.jobs_may_go().await;
    assert_eq!(began.elapsed().as_secs(), 10 * 60);
    assert!(counters.pass().error.is_some());
    let newer = stored(&store, NEW, &identity(NEW)).await;
    assert_ne!(newer, older);
    assert_eq!(store.same_as_count().await.unwrap(), 0);

    // The next try is within five minutes.
    tokio::time::sleep(Duration::from_secs(5 * 60)).await;
    assert!(counters.pass().finished_ms.is_some());
    assert_eq!(samples(&store).await, [NEW, "calm", NEW]);
    assert_eq!(store.same_as_count().await.unwrap(), 1);
    assert_eq!(same_as(&store, &newer).await, Some(older.clone()));
    for other in [older, calm] {
        assert_eq!(same_as(&store, &other).await, None);
    }
    pass.abort();
}

/// One that takes too much would take it from all there ever was.
#[tokio::test(start_paused = true)]
async fn a_pattern_of_the_operators_is_not_for_the_past() {
    let store = Arc::new(Store::new(SqliteDb::in_memory()));
    store.migrate().await.expect("migrate");
    stored(&store, "card 4929 refused", "fp-card").await;
    let counters = Arc::new(Counters::default());
    let pass = tokio::spawn(keep(store.clone(), config(&["[0-9]+"]), counters.clone()));
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(counters.pass().finished_ms.is_some());
    assert_eq!(samples(&store).await, ["card 4929 refused"]);
    pass.abort();
}

/// What is kept under the name of a secret goes whole in a document, and only
/// there does a name say what is under it.
#[tokio::test]
async fn a_document_is_read_by_the_names_in_it() {
    let store = store().await;
    stored(&store, "refused", "fp-document").await;
    let evidence = json!({ "headers": { "authorization": { "is": ["swordfish"] } } }).to_string();
    let write = "UPDATE sentinel_occurrences SET evidence = ?";
    store
        .db()
        .execute(write, vec![json!(evidence)])
        .await
        .unwrap();
    assert_eq!(go(&store).await, 1);
    let all = everything(&store).await;
    assert!(!all.contains("swordfish"), "{all}");
    assert!(all.contains("authorization"), "{all}");
}

/// What an agent writes on the way holds what it read.
#[tokio::test]
async fn an_agents_notes_go_too() {
    let store = store().await;
    let group = stored(&store, "refused", "fp-note").await;
    let write = async |sql: &str, params: Vec<Value>| {
        store.db().execute(sql, params).await.unwrap();
    };
    write(
        "INSERT INTO sentinel_investigations \
         (id, group_id, occurrence_id, session_id, mode, model, status, created_ms) \
         VALUES ('inv', ?, '', 's', 'first_pass', 'm', 'completed', 1)",
        vec![json!(group)],
    )
    .await;
    write(
        "INSERT INTO sentinel_notes (id, investigation_id, text, at_ms) VALUES ('note', 'inv', ?, 1)",
        vec![json!(format!("It logs {OLD}"))],
    )
    .await;
    go(&store).await;
    let notes = "SELECT text FROM sentinel_notes";
    let notes = store.db().query(notes, vec![]).await.unwrap();
    assert_eq!(notes[0]["text"], format!("It logs {NEW}"));
}

type Meanwhile = Pin<Box<dyn Future<Output = ()> + Send>>;

/// A database where somebody else does something right before the first call
/// that holds these words.
struct Between {
    db: TestDb,
    at: &'static str,
    meanwhile: Mutex<Option<Meanwhile>>,
}

impl Between {
    fn new(db: TestDb, at: &'static str, does: impl Future<Output = ()> + Send + 'static) -> Self {
        let meanwhile = Mutex::new(Some(Box::pin(does) as Meanwhile));
        Self { db, at, meanwhile }
    }

    async fn at(&self, sql: &str) {
        if sql.contains(self.at)
            && let Some(does) = self.meanwhile.lock().await.take()
        {
            does.await;
        }
    }
}

#[async_trait]
impl Db for Between {
    async fn is_sqlite(&self) -> Result<bool, SentinelError> {
        self.db.is_sqlite().await
    }

    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<NamedRow>, SentinelError> {
        self.at(sql).await;
        self.db.query(sql, params).await
    }

    async fn execute(&self, sql: &str, params: Vec<Value>) -> Result<u64, SentinelError> {
        self.at(sql).await;
        self.db.execute(sql, params).await
    }

    async fn transaction(
        &self,
        statements: &[Statement],
    ) -> Result<Vec<StepResult>, SentinelError> {
        for statement in statements {
            self.at(&statement.sql).await;
        }
        self.db.transaction(statements).await
    }
}

/// Two sentinels of a team on one store, started by the same update. Wherever
/// the pass of one stands when the other goes through everything, the rest of
/// a value goes once, and the word behind it stays.
#[tokio::test]
async fn two_sentinels_on_one_store_take_the_rest_of_a_value_once() {
    // More than one page, or neither ever comes to a row the other has passed.
    let names: Vec<String> = (10..38).map(|n| format!("step {n}")).collect();
    for at in [
        "row_key, title",
        "UPDATE sentinel_groups",
        "row_key, message",
        "UPDATE sentinel_occurrences",
    ] {
        let (one, other) = db::two_dbs().await;
        let other = Arc::new(Store::new(other));
        other.migrate().await.expect("migrate");
        for name in &names {
            let message = format!("{name} {LEFT}");
            stored(&other, &message, name).await;
        }
        upgrade(&other).await;
        let theirs = other.clone();
        let one = Store::new(Between::new(one, at, async move {
            go(&theirs).await;
        }));
        go(&one).await;
        let want = names.iter().map(|name| format!("{name} {TAKEN}"));
        assert_eq!(samples(&other).await, want.collect::<Vec<_>>(), "{at}");
        for (table, name) in [
            ("sentinel_groups", "group"),
            ("sentinel_occurrences", "one"),
        ] {
            let last = format!(
                "SELECT value FROM sentinel_meta WHERE key = ? \
                 AND value = (SELECT MAX(id) FROM {table})"
            );
            let note = json!(format!("whole_values_through:{table}"));
            let rows = other.db().query(&last, vec![note]).await.unwrap();
            assert_eq!(rows.len(), 1, "the last {name} is noted: {at}");
        }
        assert_eq!(go(&one).await, 0, "{at}");
    }
}

/// The same at the same time, and not one after the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_passes_at_once_take_the_rest_of_a_value_once() {
    if std::env::var("SENTINEL_TEST_POSTGRES_URL").is_err() {
        return; // SQLite writes one at a time.
    }
    let (one, other) = db::two_dbs().await;
    let (one, other) = (Store::new(one), Store::new(other));
    one.migrate().await.expect("migrate");
    for n in 0..200 {
        let message = format!("step{n} {LEFT}");
        stored(&one, &message, &format!("fp-{n}")).await;
    }
    upgrade(&one).await;
    let (some, others) = tokio::join!(go(&one), go(&other));
    assert_eq!(some + others, 400);
    let samples = samples(&one).await;
    assert!(samples.iter().all(|text| text.ends_with(TAKEN)));
    assert_eq!(go(&one).await, 0);
}

/// A row somebody writes between its reading and its writing keeps what they
/// wrote and still loses its secret, also when that is what an older version
/// left behind a mark.
#[tokio::test]
async fn what_somebody_writes_meanwhile_stays() {
    for (text, without) in [
        (OLD.to_string(), NEW.to_string()),
        (format!("refused {LEFT}"), format!("refused {TAKEN}")),
    ] {
        let (one, other) = db::two_dbs().await;
        let other = Arc::new(Store::new(other));
        other.migrate().await.expect("migrate");
        let group = stored(&other, &text, &identity(&text)).await;
        // The page goes on after it, with others that lose something.
        for name in ["a", "b"] {
            stored(&other, &format!("{name} {text}"), name).await;
        }
        upgrade(&other).await;
        let (theirs, id) = (other.clone(), json!(group));
        let one = Store::new(Between::new(one, "UPDATE sentinel_groups", async move {
            let write = "UPDATE sentinel_groups SET title = ? WHERE id = ?";
            let params = vec![json!("The payment stopped"), id];
            theirs.db().execute(write, params).await.unwrap();
        }));
        for _ in 0..2 {
            go(&one).await;
            let titles = other
                .db()
                .query("SELECT title FROM sentinel_groups ORDER BY id", vec![])
                .await
                .unwrap();
            assert_eq!(titles[0]["title"], "The payment stopped");
            assert_eq!(
                samples(&other).await,
                [
                    without.clone(),
                    format!("a {without}"),
                    format!("b {without}")
                ]
            );
        }
        assert_eq!(stored(&other, &without, &identity(&without)).await, group);
    }
}

/// More text than one transaction carries.
#[tokio::test]
async fn rows_of_a_megabyte_go_too() {
    let store = store().await;
    let long = "a step ".repeat(100_000);
    for n in 0..7 {
        stored(&store, &format!("{OLD} {n} {long}"), &format!("fp-{n}")).await;
    }
    assert_eq!(go(&store).await, 14);
    assert!(!everything(&store).await.contains("hunter2horse"));
    assert_eq!(go(&store).await, 0);
}

/// SQLite gives the place of an old text back to the file and leaves the text
/// in it, for whoever opens the file.
#[tokio::test]
async fn the_file_of_the_store_does_not_hold_what_went() {
    let file = db::db_file();
    let store = Store::new(SqliteDb::file(&file));
    store.migrate().await.expect("migrate");
    let holds = || {
        let bytes = std::fs::read(&file).unwrap();
        let secret = b"hunter2horse";
        bytes.windows(secret.len()).any(|part| part == secret)
    };
    // Longer than a page of the file, as evidence is.
    let long = format!("{OLD} after {}", "a step ".repeat(2_000));
    stored(&store, &long, &identity(&long)).await;
    assert!(holds());
    assert_eq!(go(&store).await, 2);
    assert!(!holds());
}
