//! `groups::activity`: every bar and lane is drawn from it, so what it leaves
//! out has to be said.

#[path = "support/db.rs"]
mod db;

use std::sync::Arc;

use async_trait::async_trait;
use db::TestDb;
use sentinel::service::TraceAvailability;
use sentinel::store::Db;
use sentinel::{
    ActivityRequestV1, ErrorSourceV1, OccurrenceWrite, RecordOutcome, Service, Statement, Store,
};
use serde_json::json;

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
/// 18 December 2026, 17:26 UTC: 14:26 in São Paulo.
const NOW: i64 = 1_797_614_760_000;
/// The hour NOW is in.
const THIS_HOUR: i64 = NOW - 26 * 60_000;
const KEPT_DAYS: u32 = 30;

struct NoTrace;

#[async_trait]
impl TraceAvailability for NoTrace {
    async fn trace_exists(&self, _trace_id: &str) -> bool {
        false
    }
}

async fn fixture() -> (Arc<Store<TestDb>>, Service<TestDb>) {
    let store = Arc::new(Store::new(db::test_db().await));
    store.migrate().await.expect("migrate");
    let service = Service::new(store.clone(), Arc::new(NoTrace));
    (store, service)
}

/// One error of `worker` at each moment; the group they are in.
async fn errors(store: &Store<TestDb>, worker: &str, moments: &[i64]) -> String {
    let mut group = String::new();
    for (n, at_ms) in moments.iter().enumerate() {
        let outcome = store
            .record_occurrence(&OccurrenceWrite {
                fingerprint: format!("fp-{worker}"),
                source: ErrorSourceV1::Trace,
                dedupe_key: format!("{worker}-{n}"),
                at_ms: *at_ms,
                namespace: "default".into(),
                service_name: worker.into(),
                function_id: None,
                exception_type: None,
                title: format!("Error: {worker} failed after <n> s"),
                message: "failed".into(),
                trace_id: None,
                span_id: None,
                session_id: None,
                turn_id: None,
                worker_version: None,
                evidence: None,
                never_versioned: false,
                namespace_ambiguous: false,
                pending_occurrence_id: None,
            })
            .await
            .expect("record");
        if let RecordOutcome::Created { group_id } = outcome {
            group = group_id;
        }
    }
    group
}

fn hours(group: &sentinel::GroupActivityV1) -> Vec<(i64, u64)> {
    group.hours.iter().map(|h| (h.at_ms, h.count)).collect()
}

#[tokio::test]
async fn a_day_by_default_with_only_the_hours_that_had_errors() {
    let (store, service) = fixture().await;
    let mailer = [NOW - 4 * 60_000, NOW - 30 * 60_000, NOW - 31 * 60_000];
    let mail = errors(
        &store,
        "mailer",
        &[mailer[2], mailer[1], mailer[0], NOW - 40 * HOUR],
    )
    .await;
    let stock = errors(&store, "inventory", &[THIS_HOUR - 3 * HOUR]).await;

    let day = service
        .activity_at(ActivityRequestV1::default(), KEPT_DAYS, NOW)
        .await
        .expect("activity");
    assert_eq!(day.from_ms, THIS_HOUR - 24 * HOUR, "from a whole hour");
    assert_eq!((day.to_ms, day.cut), (NOW, false));
    let ids: Vec<_> = day.groups.iter().map(|g| g.group_id.as_str()).collect();
    assert_eq!(ids, [mail.as_str(), stock.as_str()], "the latest first");
    assert_eq!(
        hours(&day.groups[0]),
        [(THIS_HOUR - HOUR, 2), (THIS_HOUR, 1)],
        "oldest first, and none from before the range"
    );
    assert_eq!(hours(&day.groups[1]), [(THIS_HOUR - 3 * HOUR, 1)]);
    assert!(
        day.groups[0].times.is_empty() && !day.groups[0].times_cut,
        "the moments only when asked for"
    );
    assert_eq!(day.clock.timezone, "UTC");

    let with_times = service
        .activity_at(
            ActivityRequestV1 {
                times: true,
                group_ids: Some(vec![mail.clone()]),
                viewer_timezone: Some("America/Sao_Paulo".into()),
                ..Default::default()
            },
            KEPT_DAYS,
            NOW,
        )
        .await
        .expect("activity");
    assert_eq!(with_times.groups.len(), 1);
    assert_eq!(
        with_times.groups[0].times,
        [mailer[2], mailer[1], mailer[0]]
    );
    assert!(!with_times.groups[0].times_cut);
    assert_eq!(with_times.clock.offsets[0].seconds, -3 * 3600);
}

#[tokio::test]
async fn a_moment_that_retention_took_is_said() {
    let (store, service) = fixture().await;
    let group = errors(&store, "backup", &[NOW - 3 * HOUR, NOW - 2 * HOUR, NOW]).await;
    store
        .db()
        .execute(
            "DELETE FROM sentinel_occurrences WHERE at_ms = ?",
            vec![json!(NOW - 3 * HOUR)],
        )
        .await
        .expect("prune");

    let answer = service
        .activity_at(
            ActivityRequestV1 {
                times: true,
                ..Default::default()
            },
            KEPT_DAYS,
            NOW,
        )
        .await
        .expect("activity");
    assert_eq!(answer.groups[0].group_id, group);
    assert_eq!(answer.groups[0].hours.len(), 3, "the count stays");
    assert_eq!(answer.groups[0].times, [NOW - 2 * HOUR, NOW]);
    assert!(answer.groups[0].times_cut);
}

#[tokio::test]
async fn a_range_longer_than_what_is_kept_begins_where_the_counts_do() {
    let (store, service) = fixture().await;
    errors(&store, "backup", &[NOW - 29 * DAY, NOW]).await;
    let ask = |days: i64| ActivityRequestV1 {
        from_ms: Some(NOW - days * DAY),
        ..Default::default()
    };

    let month = service
        .activity_at(ask(29), KEPT_DAYS, NOW)
        .await
        .expect("activity");
    assert!(!month.cut);
    assert_eq!(month.groups[0].hours.len(), 2);

    let year = service
        .activity_at(ask(365), KEPT_DAYS, NOW)
        .await
        .expect("activity");
    assert!(year.cut, "it never says a year it can't know about");
    assert_eq!(year.from_ms, THIS_HOUR - 30 * DAY + HOUR);
}

#[tokio::test]
async fn an_answer_has_an_end_and_every_group_is_whole_in_what_it_covers() {
    let (store, service) = fixture().await;
    let mut groups = Vec::new();
    for n in 0..8 {
        groups.push(errors(&store, &format!("w{n}"), &[NOW]).await);
    }
    // 8 groups failing every hour of 29 days are 5,568 hours.
    let every_hour: Vec<Statement> = groups
        .iter()
        .flat_map(|group| (1..=696).map(move |back| (group, back)))
        .map(|(group, back)| {
            Statement::new(
                "INSERT INTO sentinel_buckets (group_id, hour_ms, count) VALUES (?, ?, 1)",
                vec![json!(group), json!(THIS_HOUR - back * HOUR)],
            )
        })
        .collect();
    store.db().transaction(&every_hour).await.expect("buckets");

    let ask = |group_ids: Option<Vec<String>>| ActivityRequestV1 {
        from_ms: Some(NOW - 29 * DAY),
        group_ids,
        ..Default::default()
    };
    let all = service
        .activity_at(ask(None), KEPT_DAYS, NOW)
        .await
        .expect("activity");
    assert!(all.cut);
    let whole = (THIS_HOUR - all.from_ms) / HOUR + 1;
    assert_eq!(whole, 625, "5,000 hours over 8 groups");
    for group in &all.groups {
        assert_eq!(group.hours.len() as i64, whole);
        assert_eq!(group.hours[0].at_ms, all.from_ms);
    }

    let one = service
        .activity_at(ask(Some(vec![groups[0].clone()])), KEPT_DAYS, NOW)
        .await
        .expect("activity");
    assert!(!one.cut, "one group goes all the way back");
    assert_eq!(one.groups[0].hours.len(), 697);
}

#[tokio::test]
async fn what_makes_no_sense_is_refused() {
    let (_store, service) = fixture().await;
    for request in [
        ActivityRequestV1 {
            group_ids: Some(vec!["g".into(); 201]),
            ..Default::default()
        },
        ActivityRequestV1 {
            from_ms: Some(NOW),
            to_ms: Some(NOW - 1),
            ..Default::default()
        },
    ] {
        let error = service
            .activity_at(request, KEPT_DAYS, NOW)
            .await
            .expect_err("refused");
        assert_eq!(error.code(), "invalid_request");
    }
    let none = service
        .activity_at(
            ActivityRequestV1 {
                group_ids: Some(vec![]),
                ..Default::default()
            },
            KEPT_DAYS,
            NOW,
        )
        .await
        .expect("no groups, no errors");
    assert!(none.groups.is_empty());
}

#[tokio::test]
async fn a_widget_chooses_among_the_groups_that_are_not_closed() {
    let (store, service) = fixture().await;
    let older = errors(&store, "backup", &[NOW - DAY]).await;
    let latest = errors(&store, "mailer", &[NOW]).await;
    let closed = errors(&store, "inventory", &[NOW - HOUR]).await;
    service
        .resolve(sentinel::ResolveRequestV1 {
            group_id: closed,
            until_version_change: false,
            _caller_worker_id: None,
        })
        .await
        .expect("resolve");

    let options = service.options().await.expect("options").options;

    let values: Vec<_> = options.iter().map(|option| option.value.clone()).collect();
    assert_eq!(values, ["any".to_string(), latest, older]);
    // The marks of the grouping are not for a person to read.
    assert_eq!(options[1].label, "mailer failed after … s");
    assert_eq!(options[1].detail.as_deref(), Some("mailer"));
}
