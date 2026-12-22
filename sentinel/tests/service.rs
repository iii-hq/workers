//! The surface the console calls, over a real store.

#[path = "support/busy_db.rs"]
mod busy_db;
#[path = "support/db.rs"]
mod db;

use std::sync::Arc;

use async_trait::async_trait;
use busy_db::BusyDb;
use db::TestDb;
use sentinel::service::TraceAvailability;
use sentinel::store::Db;
use sentinel::{
    Actor, ErrorSourceV1, GroupActionRequestV1, GroupChangeReasonV1, GroupGetRequestV1,
    GroupHistoryRequestV1, GroupLinkRequestV1, GroupStatusV1, GroupsListRequestV1, IgnoreRequestV1,
    IgnoreRuleV1, OccurrenceWrite, OccurrencesListRequestV1, RecordOutcome, ResolveRequestV1,
    SentinelError, Service, Store,
};
use serde_json::{Value, json};

const NOW: i64 = 1_789_000_000_000;

struct AlwaysGone;

#[async_trait]
impl TraceAvailability for AlwaysGone {
    async fn trace_exists(&self, _trace_id: &str) -> bool {
        false
    }
}

struct AlwaysThere;

#[async_trait]
impl TraceAvailability for AlwaysThere {
    async fn trace_exists(&self, _trace_id: &str) -> bool {
        true
    }
}

async fn fixture(traces: Arc<dyn TraceAvailability>) -> (Arc<Store<TestDb>>, Service<TestDb>) {
    let store = Arc::new(Store::new(db::test_db().await));
    store.migrate().await.expect("migrate");
    let service = Service::new(store.clone(), traces);
    (store, service)
}

fn write(fingerprint: &str, dedupe: &str, service_name: &str, at_ms: i64) -> OccurrenceWrite {
    OccurrenceWrite {
        fingerprint: fingerprint.into(),
        source: ErrorSourceV1::Trace,
        dedupe_key: dedupe.into(),
        at_ms,
        namespace: "default".into(),
        service_name: service_name.into(),
        function_id: Some(format!("{service_name}::work")),
        exception_type: Some("CasMismatch".into()),
        title: format!("CasMismatch: {service_name} failed"),
        message: "expected version 41, found 42".into(),
        trace_id: Some(format!("trace-{dedupe}")),
        span_id: Some("span".into()),
        session_id: Some(format!("s_{service_name}")),
        turn_id: None,
        worker_version: Some("0.23.0".into()),
        evidence: Some(r#"{"version":1,"captured_at_ms":1,"settled":false,"trace_id":"t","origin_span_id":"s","propagated_through":[],"trace_tags":{},"spans":[],"logs":[],"worker":{"service_name":"harness"},"truncated":{"spans":0,"logs":0,"attributes":0}}"#.into()),
        never_versioned: false,
        namespace_ambiguous: false,
        pending_occurrence_id: None,
    }
}

async fn create(store: &Store<TestDb>, write: &OccurrenceWrite) -> String {
    match store.record_occurrence(write).await.expect("record") {
        RecordOutcome::Created { group_id } => group_id,
        other => panic!("expected a new group, got {other:?}"),
    }
}

async fn set_status(store: &Store<TestDb>, group_id: &str, sql: &str) {
    store
        .db()
        .execute(
            &format!("UPDATE sentinel_groups SET {sql} WHERE id = ?"),
            vec![json!(group_id)],
        )
        .await
        .expect("update");
}

#[tokio::test]
async fn the_list_puts_regressions_first_because_they_are_the_news() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let old = create(&store, &write("fp_old", "a", "queue", NOW)).await;
    let recent = create(&store, &write("fp_recent", "b", "state", NOW + 10_000)).await;
    let regressed = create(
        &store,
        &write("fp_regressed", "c", "harness", NOW - 100_000),
    )
    .await;
    set_status(
        &store,
        &regressed,
        &format!("status = 'regressed', regressed_at_ms = {}", NOW - 1),
    )
    .await;

    let listed = service
        .list(GroupsListRequestV1::default())
        .await
        .expect("list");
    let ids: Vec<&str> = listed.groups.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(ids[0], regressed, "a failure that came back leads: {ids:?}");
    assert_eq!(ids[1], recent, "then the most recent");
    assert_eq!(ids[2], old);
    assert_eq!(listed.total, 3);
}

#[tokio::test]
async fn the_default_list_is_the_open_states_and_filters_narrow_it() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let open = create(&store, &write("fp_open", "a", "queue", NOW)).await;
    let resolved = create(&store, &write("fp_resolved", "b", "state", NOW)).await;
    set_status(&store, &resolved, "status = 'resolved'").await;

    let default = service
        .list(GroupsListRequestV1::default())
        .await
        .expect("list");
    assert_eq!(default.groups.len(), 1);
    assert_eq!(default.groups[0].id, open);

    let closed = service
        .list(GroupsListRequestV1 {
            status: Some(vec![GroupStatusV1::Resolved]),
            ..GroupsListRequestV1::default()
        })
        .await
        .expect("list");
    assert_eq!(closed.groups[0].id, resolved);

    let by_worker = service
        .list(GroupsListRequestV1 {
            service_name: Some("queue".into()),
            ..GroupsListRequestV1::default()
        })
        .await
        .expect("list");
    assert_eq!(by_worker.groups.len(), 1);
    assert_eq!(by_worker.groups[0].service_name, "queue");

    let searched = service
        .list(GroupsListRequestV1 {
            search: Some("queue::work".into()),
            ..GroupsListRequestV1::default()
        })
        .await
        .expect("list");
    assert_eq!(searched.groups.len(), 1);

    let nothing = service
        .list(GroupsListRequestV1 {
            search: Some("nothing matches this".into()),
            ..GroupsListRequestV1::default()
        })
        .await
        .expect("list");
    assert!(nothing.groups.is_empty());
}

#[tokio::test]
async fn a_summary_carries_the_counts_the_row_cannot_hold() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    let mut second = write("fp", "b", "queue", NOW + 1_000);
    second.session_id = Some("s_other".into());
    store.record_occurrence(&second).await.expect("record");

    let listed = service
        .list(GroupsListRequestV1::default())
        .await
        .expect("list");
    let summary = &listed.groups[0];
    assert_eq!(summary.id, group);
    assert_eq!(summary.occurrence_count, 2);
    assert_eq!(
        summary.sessions_affected, 2,
        "counted from its own table, so retention cannot make it lie"
    );
    assert_eq!(summary.sparkline.len(), 24, "one bar per hour of the day");
}

#[tokio::test]
async fn the_detail_says_whether_the_trace_is_still_readable() {
    let (store, gone) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;

    let detail = gone.get(GroupGetRequestV1::new(&group)).await.expect("get");
    assert_eq!(detail.group.id, group);
    assert_eq!(detail.message_sample, "expected version 41, found 42");
    assert!(detail.latest_occurrence.is_some());
    assert!(
        !detail.trace_available,
        "the engine's ring dropped it: the snapshot is all there is"
    );

    let there = Service::new(store.clone(), Arc::new(AlwaysThere));
    let detail = there
        .get(GroupGetRequestV1::new(&group))
        .await
        .expect("get");
    assert!(detail.trace_available);
}

#[tokio::test]
async fn occurrences_page_newest_first_and_report_their_evidence() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    store
        .record_occurrence(&write("fp", "b", "queue", NOW + 1_000))
        .await
        .expect("record");

    let page = service
        .occurrences(OccurrencesListRequestV1 {
            group_id: group.clone(),
            limit: Some(1),
            ..OccurrencesListRequestV1::default()
        })
        .await
        .expect("occurrences");
    assert_eq!(page.total, 2);
    assert_eq!(page.occurrences.len(), 1);
    assert_eq!(page.occurrences[0].at_ms, NOW + 1_000);
    assert!(page.occurrences[0].has_evidence);
}

#[tokio::test]
async fn a_pruned_bundle_reads_as_pruned_rather_than_missing() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    let occurrence_id = service
        .occurrences(OccurrencesListRequestV1 {
            group_id: group,
            ..OccurrencesListRequestV1::default()
        })
        .await
        .expect("occurrences")
        .occurrences
        .remove(0)
        .id;

    let kept = service
        .evidence(sentinel::EvidenceGetRequestV1 {
            occurrence_id: occurrence_id.clone(),
            ..Default::default()
        })
        .await
        .expect("evidence");
    assert!(kept.evidence.is_some());
    assert!(!kept.pruned);

    store
        .db()
        .execute(
            "UPDATE sentinel_occurrences SET evidence = NULL WHERE id = ?",
            vec![json!(occurrence_id)],
        )
        .await
        .expect("prune");

    let pruned = service
        .evidence(sentinel::EvidenceGetRequestV1 {
            occurrence_id,
            ..Default::default()
        })
        .await
        .expect("evidence");
    assert!(pruned.pruned, "the row stays and says the bundle went");
    assert!(pruned.evidence.is_none());
}

#[tokio::test]
async fn a_page_of_long_messages_comes_cut_and_one_is_read_whole() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let said = format!("não respondeu {}", "x".repeat(20_000));
    let mut long = write("fp", "a", "queue", NOW);
    long.message = said.clone();
    let group = create(&store, &long).await;
    let list = |message_max_chars| OccurrencesListRequestV1 {
        group_id: group.clone(),
        message_max_chars,
        ..Default::default()
    };

    let whole = service.occurrences(list(None)).await.expect("whole");
    assert_eq!(whole.occurrences[0].message, said);
    assert!(!whole.occurrences[0].message_cut);

    let cut = service.occurrences(list(Some(3))).await.expect("cut");
    assert_eq!(cut.occurrences[0].message, "não", "letters, not bytes");
    assert!(cut.occurrences[0].message_cut);

    let read = |with_message| sentinel::EvidenceGetRequestV1 {
        occurrence_id: whole.occurrences[0].id.clone(),
        with_message,
        ..Default::default()
    };
    let plain = service.evidence(read(false)).await.expect("evidence");
    assert_eq!(plain.message, None, "asked for, or not there");
    let both = service.evidence(read(true)).await.expect("evidence");
    assert_eq!(both.message.as_deref(), Some(said.as_str()));
}

#[tokio::test]
async fn resolving_records_the_version_it_was_resolved_on() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;

    let response = service
        .resolve(ResolveRequestV1 {
            group_id: group.clone(),
            until_version_change: true,
            ..Default::default()
        })
        .await
        .expect("resolve");
    assert_eq!(response.status, GroupStatusV1::Resolved);

    let row = store
        .db()
        .query(
            "SELECT resolved_version, resolve_until_version_change FROM sentinel_groups WHERE id = ?",
            vec![json!(group)],
        )
        .await
        .expect("query");
    assert_eq!(row[0]["resolved_version"], json!("0.23.0"));
    assert_eq!(row[0]["resolve_until_version_change"], json!(1));
}

#[tokio::test]
async fn ignoring_captures_its_baseline_from_the_moment_somebody_said_so() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    store
        .record_occurrence(&write("fp", "b", "queue", NOW + 1))
        .await
        .expect("record");

    service
        .ignore(IgnoreRequestV1 {
            group_id: group.clone(),
            rule: IgnoreRuleV1::Occurrences { count: 50 },
            _caller_worker_id: None,
        })
        .await
        .expect("ignore");

    let row = store
        .db()
        .query(
            "SELECT ignore_baseline FROM sentinel_groups WHERE id = ?",
            vec![json!(group)],
        )
        .await
        .expect("query");
    let baseline: Value =
        serde_json::from_str(row[0]["ignore_baseline"].as_str().expect("stored")).expect("json");
    assert_eq!(
        baseline["occurrence_count"],
        json!(2),
        "50 more counts from now, not from the group's first occurrence"
    );
}

#[tokio::test]
async fn a_silenced_group_says_what_its_rule_counts_from() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    service
        .ignore(ignore(&group, IgnoreRuleV1::Occurrences { count: 50 }))
        .await
        .expect("ignore");
    for at in 1..=3 {
        store
            .record_occurrence(&write("fp", &format!("more-{at}"), "queue", NOW + at))
            .await
            .expect("record");
    }

    let listed = service
        .list(GroupsListRequestV1 {
            status: Some(vec![GroupStatusV1::Ignored]),
            ..Default::default()
        })
        .await
        .expect("list");
    let got = service
        .get(GroupGetRequestV1::new(&group))
        .await
        .expect("get");
    for summary in [&listed.groups[0], &got.group] {
        let baseline = summary.ignore_baseline.as_ref().expect("a baseline");
        assert_eq!(baseline.occurrence_count, 1);
        assert_eq!(baseline.worker_version.as_deref(), Some("0.23.0"));
        assert_eq!(summary.occurrence_count - baseline.occurrence_count, 3);
    }

    service
        .unignore(GroupActionRequestV1::new(&group))
        .await
        .expect("unignore");
    let open = service
        .get(GroupGetRequestV1::new(&group))
        .await
        .expect("get");
    assert_eq!(open.group.ignore_baseline, None);
}

#[tokio::test]
async fn a_search_finds_a_worker_by_its_name() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let mut mail = write("fp_mail", "a", "mailer", NOW);
    mail.title = "SMTP 421".into();
    mail.function_id = None;
    let mail = create(&store, &mail).await;
    create(&store, &write("fp_queue", "b", "queue", NOW)).await;

    let found = service
        .list(GroupsListRequestV1 {
            search: Some("mailer".into()),
            ..Default::default()
        })
        .await
        .expect("list");
    let ids: Vec<&str> = found.groups.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(ids, [mail.as_str()]);
}

/// The columns a decision writes, as the store has them.
async fn decision(store: &Store<TestDb>, group_id: &str) -> Value {
    let rows = store
        .db()
        .query(
            "SELECT status, previous_status, ignore_rule, ignore_baseline, resolved_version, \
             resolve_until_version_change FROM sentinel_groups WHERE id = ?",
            vec![json!(group_id)],
        )
        .await
        .expect("query");
    let row = &rows[0];
    let parsed = |column: &str| {
        row[column]
            .as_str()
            .map(|text| serde_json::from_str::<Value>(text).expect("json"))
    };
    json!({
        "status": row["status"],
        "previous": row["previous_status"],
        "rule": parsed("ignore_rule"),
        "since": parsed("ignore_baseline").map(|baseline| baseline["occurrence_count"].clone()),
        "resolved_version": row["resolved_version"],
        "until_version_change": db::plain(row["resolve_until_version_change"].clone()),
    })
}

fn ignore(group_id: &str, rule: IgnoreRuleV1) -> IgnoreRequestV1 {
    IgnoreRequestV1 {
        group_id: group_id.into(),
        rule,
        _caller_worker_id: None,
    }
}

#[tokio::test]
async fn a_new_rule_on_an_ignored_group_is_saved_and_counts_from_now() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    set_status(&store, &group, "status = 'regressed'").await;
    service
        .ignore(ignore(&group, IgnoreRuleV1::Forever))
        .await
        .expect("ignore");
    store
        .record_occurrence(&write("fp", "b", "queue", NOW + 1))
        .await
        .expect("record");

    let changed = service
        .ignore(ignore(&group, IgnoreRuleV1::Occurrences { count: 5 }))
        .await
        .expect("the rule changes");
    assert_eq!(changed.status, GroupStatusV1::Ignored);
    assert_eq!(
        changed.reason,
        Some(GroupChangeReasonV1::Ignored),
        "a change nobody announces is one no open page shows"
    );

    let saved = decision(&store, &group).await;
    assert_eq!(saved["rule"], json!({"kind": "occurrences", "count": 5}));
    assert_eq!(saved["since"], json!(2), "five more, counted from now");
    assert_eq!(
        saved["previous"],
        json!("regressed"),
        "what it was before it was ignored, not `ignored`"
    );
}

#[tokio::test]
async fn the_same_rule_again_changes_nothing() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    let rule = || ignore(&group, IgnoreRuleV1::Occurrences { count: 50 });
    service.ignore(rule()).await.expect("ignore");
    store
        .record_occurrence(&write("fp", "b", "queue", NOW + 1))
        .await
        .expect("record");
    let before = decision(&store, &group).await;

    let again = service.ignore(rule()).await.expect("a second click");
    assert_eq!(again.status, GroupStatusV1::Ignored);
    assert_eq!(again.reason, None);
    assert_eq!(
        decision(&store, &group).await,
        before,
        "the count does not start over"
    );
}

#[tokio::test]
async fn resolving_again_with_another_scope_is_saved() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    let resolve = |until_version_change| ResolveRequestV1 {
        group_id: group.clone(),
        until_version_change,
        ..Default::default()
    };
    service.resolve(resolve(false)).await.expect("resolve");

    let changed = service.resolve(resolve(true)).await.expect("the scope");
    assert_eq!(changed.status, GroupStatusV1::Resolved);
    assert_eq!(changed.reason, Some(GroupChangeReasonV1::Resolved));
    let saved = decision(&store, &group).await;
    assert_eq!(saved["until_version_change"], json!(1));
    assert_eq!(saved["resolved_version"], json!("0.23.0"));
    assert_eq!(saved["previous"], json!("new"));

    let again = service
        .resolve(resolve(true))
        .await
        .expect("a second click");
    assert_eq!(again.reason, None);
    let back = service.resolve(resolve(false)).await.expect("and back");
    assert_eq!(back.reason, Some(GroupChangeReasonV1::Resolved));
    assert_eq!(
        decision(&store, &group).await["until_version_change"],
        json!(0)
    );
}

/// Everything a decision may change on a group's row.
async fn whole(store: &Store<TestDb>, group_id: &str) -> Value {
    let rows = store
        .db()
        .query(
            "SELECT status, previous_status, ignore_rule, ignore_baseline, resolved_at_ms, \
             resolved_version, resolve_until_version_change, regressed_at_ms \
             FROM sentinel_groups WHERE id = ?",
            vec![json!(group_id)],
        )
        .await
        .expect("query");
    Value::Object(
        rows[0]
            .iter()
            .map(|(column, value)| (column.clone(), db::plain(value.clone())))
            .collect(),
    )
}

/// A group that was resolved on one version and came back.
async fn came_back(store: &Store<TestDb>, service: &Service<TestDb>) -> String {
    let group = create(store, &write("fp", "a", "queue", NOW)).await;
    service
        .resolve(ResolveRequestV1 {
            group_id: group.clone(),
            ..Default::default()
        })
        .await
        .expect("resolve");
    store
        .record_occurrence(&write("fp", "back", "queue", after_the_close()))
        .await
        .expect("record");
    group
}

/// A moment after any decision of a test: the service stamps them with the
/// clock, which is years past `NOW`.
fn after_the_close() -> i64 {
    sentinel::ids::now_ms() + 60_000
}

#[tokio::test]
async fn undo_puts_back_exactly_what_the_last_decision_changed() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = came_back(&store, &service).await;
    // A version that looks like a number stays a text.
    set_status(&store, &group, "resolved_version = '7'").await;
    let regressed = whole(&store, &group).await;
    assert_eq!(regressed["status"], json!("regressed"));
    let undo = || service.undo(GroupActionRequestV1::new(&group));

    // Each decision a page offers an Undo after, from the state it finds.
    service
        .resolve(ResolveRequestV1 {
            group_id: group.clone(),
            until_version_change: true,
            ..Default::default()
        })
        .await
        .expect("resolve");
    let undone = undo().await.expect("undo");
    assert_eq!(undone.status, GroupStatusV1::Regressed);
    assert_eq!(undone.reason, Some(GroupChangeReasonV1::Undone));
    assert_eq!(whole(&store, &group).await, regressed);

    service
        .ignore(ignore(&group, IgnoreRuleV1::Occurrences { count: 50 }))
        .await
        .expect("ignore");
    let silenced = whole(&store, &group).await;
    // Counting is not a move: an error meanwhile takes nothing from an undo.
    store
        .record_occurrence(&write("fp", "meanwhile", "queue", NOW + 2))
        .await
        .expect("record");
    service
        .ignore(ignore(&group, IgnoreRuleV1::Forever))
        .await
        .expect("another rule");
    undo().await.expect("undo the change");
    assert_eq!(whole(&store, &group).await, silenced);

    service
        .unignore(GroupActionRequestV1::new(&group))
        .await
        .expect("hear it again");
    undo().await.expect("undo");
    assert_eq!(whole(&store, &group).await, silenced);
}

#[tokio::test]
async fn undo_is_refused_once_anything_else_happened() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    let resolve = || {
        service.resolve(ResolveRequestV1 {
            group_id: group.clone(),
            ..Default::default()
        })
    };
    let undo = || service.undo(GroupActionRequestV1::new(&group));
    let refused = |error: sentinel::SentinelError| {
        assert_eq!(error.code(), "invalid_request");
        assert!(error.to_string().contains("nothing to undo"), "{error}");
    };

    refused(undo().await.expect_err("no decision yet"));

    // One that failed before the decision and was read after it: it counts,
    // and moves nothing.
    resolve().await.expect("resolve");
    store
        .record_occurrence(&write("fp", "late", "queue", NOW - 5))
        .await
        .expect("record");
    assert_eq!(whole(&store, &group).await["status"], json!("resolved"));
    undo().await.expect("nothing happened since");

    // The failure came back.
    resolve().await.expect("resolve");
    store
        .record_occurrence(&write("fp", "back", "queue", after_the_close()))
        .await
        .expect("record");
    refused(undo().await.expect_err("it came back meanwhile"));

    // An undo asked twice, as a retry does, does not bring the decision back.
    resolve().await.expect("resolve");
    undo().await.expect("once");
    let after = whole(&store, &group).await;
    refused(undo().await.expect_err("twice"));
    assert_eq!(whole(&store, &group).await, after);

    // A diagnosis landed on the resolved group.
    resolve().await.expect("resolve");
    set_status(&store, &group, "diagnosis_id = 'dgn_late'").await;
    refused(undo().await.expect_err("a diagnosis landed"));

    let missing = service
        .undo(GroupActionRequestV1::new("grp_nope"))
        .await
        .expect_err("no such group");
    assert_eq!(missing.code(), "not_found");
}

#[tokio::test]
async fn a_link_goes_on_a_group_is_replaced_and_comes_off() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    let link = |url: Option<&str>, title: Option<&str>| GroupLinkRequestV1 {
        group_id: group.clone(),
        url: url.map(str::to_string),
        title: title.map(str::to_string),
        ..Default::default()
    };

    service
        .link(link(Some("https://github.com/acme/shop/pull/40"), None))
        .await
        .expect("link");
    let linked = service
        .link(link(
            Some(" https://github.com/acme/shop/pull/41 "),
            Some("Try twice before giving up"),
        ))
        .await
        .expect("replace")
        .link
        .expect("a link");
    assert_eq!(linked.url, "https://github.com/acme/shop/pull/41");
    assert_eq!(linked.title, "Try twice before giving up");

    let listed = service
        .list(GroupsListRequestV1::default())
        .await
        .expect("list");
    assert_eq!(listed.groups[0].link.as_ref(), Some(&linked));
    let got = service
        .get(GroupGetRequestV1::new(&group))
        .await
        .expect("get");
    assert_eq!(got.group.link, Some(linked));
    assert_eq!(got.group.status, GroupStatusV1::New, "it resolves nothing");

    for bad in [
        "javascript:alert(1)",
        "https://",
        "https://github.com@evil.example/pull/41",
        "https://github.com/a b",
        "file:///etc/passwd",
    ] {
        let error = service.link(link(Some(bad), None)).await.expect_err(bad);
        assert_eq!(error.code(), "invalid_request", "{bad}");
    }

    let off = service.link(link(None, None)).await.expect("off");
    assert_eq!(off.link, None);
    let got = service
        .get(GroupGetRequestV1::new(&group))
        .await
        .expect("get");
    assert_eq!(got.group.link, None);
}

#[tokio::test]
async fn reopening_clears_everything_the_closing_decision_set() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    service
        .resolve(ResolveRequestV1 {
            group_id: group.clone(),
            until_version_change: true,
            ..Default::default()
        })
        .await
        .expect("resolve");

    let reopened = service
        .reopen(GroupActionRequestV1::new(&group))
        .await
        .expect("reopen");
    assert_eq!(reopened.status, GroupStatusV1::New);

    let row = store
        .db()
        .query(
            "SELECT resolved_version, resolve_until_version_change, ignore_rule \
             FROM sentinel_groups WHERE id = ?",
            vec![json!(group)],
        )
        .await
        .expect("query");
    assert_eq!(row[0]["resolved_version"], Value::Null);
    assert_eq!(row[0]["resolve_until_version_change"], json!(0));
    assert_eq!(row[0]["ignore_rule"], Value::Null);
}

#[tokio::test]
async fn a_decision_the_lifecycle_refuses_comes_back_as_an_invalid_transition() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    set_status(&store, &group, "status = 'investigating'").await;

    let error = service
        .resolve(ResolveRequestV1 {
            group_id: group.clone(),
            ..Default::default()
        })
        .await
        .expect_err("refused while a first pass is running");
    assert_eq!(error.code(), "invalid_transition");

    let missing = service
        .unignore(GroupActionRequestV1::new("grp_nope"))
        .await
        .expect_err("no such group");
    assert_eq!(missing.code(), "not_found");
}

/// A decision is taken on what the person saw. When the group moved in
/// between, it is taken again on what is there, and its undo gives that back.
#[tokio::test]
async fn a_decision_on_a_group_that_moved_meanwhile_does_not_write_over_the_move() {
    let db = BusyDb::new(db::test_db().await);
    let store = Arc::new(Store::new(db.clone()));
    store.migrate().await.expect("migrate");
    let service = Service::new(store.clone(), Arc::new(AlwaysGone));
    let RecordOutcome::Created { group_id } = store
        .record_occurrence(&write("fp", "a", "mail", 1_000))
        .await
        .expect("record")
    else {
        panic!("expected a new group");
    };
    db.slip_in(
        "UPDATE sentinel_groups SET status = 'diagnosed', updated_ms = updated_ms + 1 WHERE id = ?",
        vec![json!(group_id)],
    );
    service
        .resolve(ResolveRequestV1 {
            group_id: group_id.clone(),
            ..Default::default()
        })
        .await
        .expect("closed");
    let moves = db
        .query(
            "SELECT from_status, to_status FROM sentinel_transitions \
             WHERE group_id = ? AND from_status IS NOT NULL",
            vec![json!(group_id)],
        )
        .await
        .unwrap();
    assert_eq!(moves.len(), 1, "one decision is one line: {moves:?}");
    assert_eq!(moves[0]["from_status"], "diagnosed");

    service
        .undo(sentinel::GroupActionRequestV1 {
            group_id: group_id.clone(),
            _caller_worker_id: None,
        })
        .await
        .expect("undone");
    let group = store.group_by_id(&group_id).await.unwrap().unwrap();
    assert_eq!(group.state.status, GroupStatusV1::Diagnosed);
}

/// Taken, it would end with the next error and nobody would have been told.
#[tokio::test]
async fn waiting_for_a_version_is_refused_where_there_is_none_to_wait_for() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let mut unversioned = write("fp", "a", "shop", NOW);
    unversioned.worker_version = None;
    unversioned.never_versioned = true;
    let group = create(&store, &unversioned).await;
    let resolve = |until_version_change| ResolveRequestV1 {
        group_id: group.clone(),
        until_version_change,
        ..Default::default()
    };
    let refusals = [
        service.resolve(resolve(true)).await.unwrap_err(),
        service
            .ignore(ignore(&group, IgnoreRuleV1::VersionChange))
            .await
            .unwrap_err(),
    ];
    for refusal in refusals {
        assert!(
            matches!(refusal, SentinelError::InvalidRequest(_)),
            "{refusal:?}"
        );
        let said = refusal.to_string();
        assert!(said.contains("`shop` says no version"), "{said}");
        assert!(said.contains("Nothing was changed"), "{said}");
    }
    assert_eq!(decision(&store, &group).await["status"], "new");
    let closed = service.resolve(resolve(false)).await.expect("resolve");
    assert_eq!(closed.status, GroupStatusV1::Resolved);
}

/// Taking a silence back and opening again ask nobody, so the history is what
/// says whether a person did it or an agent.
#[tokio::test]
async fn an_agent_that_opens_a_problem_again_is_not_taken_for_a_person() {
    use sentinel::functions::{reopen, unignore};
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    let action = || GroupActionRequestV1 {
        group_id: group.clone(),
        _caller_worker_id: None,
    };
    let called = |metadata: Value| iii_sdk::InvocationCtx {
        function_id: "sentinel::groups::unignore".into(),
        invocation_id: "call_1".into(),
        caller: None,
        activation: None,
        observe_depth: 0,
        metadata: Some(metadata),
        traceparent: None,
        baggage: None,
    };
    let by_agent = || called(json!({ "__harness_session": "s_1" }));
    let silence = || service.ignore(ignore(&group, IgnoreRuleV1::Forever));

    silence().await.expect("ignore");
    let taken = iii_sdk::scope(by_agent(), unignore(&service, action())).await;
    taken.expect("unignore");
    silence().await.expect("ignore");
    let taken = iii_sdk::scope(called(json!({})), unignore(&service, action())).await;
    taken.expect("unignore");
    silence().await.expect("ignore");
    let taken = iii_sdk::scope(by_agent(), reopen(&service, action())).await;
    taken.expect("reopen");
    silence().await.expect("ignore");
    reopen(&service, action()).await.expect("reopen");

    let history = service.history(GroupHistoryRequestV1 {
        group_id: group.clone(),
        ..Default::default()
    });
    let history = history.await.expect("history");
    let who: Vec<_> = history
        .transitions
        .iter()
        .rev()
        .filter(|row| row.from_status == Some(GroupStatusV1::Ignored))
        .map(|row| (row.actor.as_str(), row.asked_in.as_deref()))
        .collect();
    let agent = ("agent", Some("s_1"));
    let person = ("console", None);
    assert_eq!(who, [agent, person, agent, person]);
}

#[tokio::test]
async fn the_history_says_which_agent_asked_and_whether_a_person_approved() {
    let (store, service) = fixture(Arc::new(AlwaysGone)).await;
    let group = create(&store, &write("fp", "a", "queue", NOW)).await;
    let asked = |session_id: &str, by_person| Actor::Asked {
        session_id: session_id.into(),
        by_person,
    };
    let action = || GroupActionRequestV1 {
        group_id: group.clone(),
        _caller_worker_id: None,
    };
    let forever = || ignore(&group, IgnoreRuleV1::Forever);
    let close = ResolveRequestV1 {
        group_id: group.clone(),
        ..Default::default()
    };
    let approved = service.deciding_as(asked("s_1", true));
    approved.resolve(close).await.expect("resolve");
    approved.undo(action()).await.expect("undo");
    let allowed = service.deciding_as(asked("s_2", false));
    allowed.ignore(forever()).await.expect("ignore");
    allowed.unignore(action()).await.expect("unignore");
    let nameless = service.deciding_as(asked("", true));
    nameless.ignore(forever()).await.expect("ignore");
    service.unignore(action()).await.expect("unignore");

    let history = service
        .history(GroupHistoryRequestV1 {
            group_id: group.clone(),
            ..Default::default()
        })
        .await
        .expect("history");
    let who: Vec<_> = history
        .transitions
        .iter()
        .rev()
        .map(|row| {
            (
                row.actor.as_str(),
                row.asked_in.as_deref(),
                row.approved_by_person,
            )
        })
        .collect();
    assert_eq!(
        who,
        [
            ("ingest", None, false),
            ("agent", Some("s_1"), true),
            ("agent", Some("s_1"), true),
            ("agent", Some("s_2"), false),
            ("agent", Some("s_2"), false),
            ("agent", None, true),
            ("console", None, false),
        ]
    );
}
