//! What the looks take of the login's hour, and that they wait when that is used
//! up. Against `tests/fixtures/graph-gh.py`.
use std::time::Duration;

use super::tests::{Fake, check, comment, pr, set_checks};
use super::*;

pub(super) const MINUTE: Duration = Duration::from_secs(60);
const NONE: [&str; 0] = [];

/// The clock goes on, and gh runs at its own pace.
pub(super) async fn later(by: Duration) {
    tokio::time::pause();
    tokio::time::advance(by).await;
    tokio::time::resume();
}

async fn may_use(fake: &Fake, points: u64) {
    let mut cfg = (**fake.s.cell.read().await).clone();
    cfg.max_look_points_per_hour = points;
    *fake.s.cell.write().await = Arc::new(cfg);
}

/// What GitHub says from now on of the hour, which it starts over in 40 minutes.
/// When that is, as `health` writes it.
fn says(fake: &Fake, remaining: u64, cost: u64) -> String {
    let reset = Utc::now() + chrono::Duration::minutes(40);
    fake.edit(|state| {
        state["rate"] = json!({ "limit": 5000, "remaining": remaining, "cost": cost,
            "resetAt": reset.to_rfc3339() });
    });
    reset.format("until %H:%M UTC").to_string()
}

fn writes(fake: &Fake, number: u64, id: u64) {
    let at = format!("2026-01-01T0{id}:00:00Z");
    fake.edit(|state| {
        let pr = &mut state["nodes"][format!("owner/repo#{number}")];
        pr["comments"]["nodes"] = json!([comment(id, &at, "hi")]);
    });
}

pub(super) async fn watches(fake: &Fake, numbers: std::ops::RangeInclusive<u64>) {
    fake.edit(|state| {
        for number in numbers.clone() {
            state["nodes"][format!("owner/repo#{number}")] = pr(number);
        }
    });
    for number in numbers {
        let id = format!("w{number}");
        fake.observe(&id);
        fake.watch(&id, number).await.unwrap();
    }
    fake.told();
}

// Prevents: looks that use up the login's hour, that hold up a call, or that lose
// what happens while they wait.
#[tokio::test]
async fn looks_that_used_their_points_wait_until_the_hour_is_over() {
    let fake = Fake::started().await;
    may_use(&fake, 10).await;
    let until = says(&fake, 4000, 5);
    for _ in 0..2 {
        later(2 * MINUTE).await;
        fake.s.look_by_itself(false).await.unwrap();
    }
    let asked = fake.calls().len();
    writes(&fake, 1, 1);
    later(2 * MINUTE).await;
    fake.s.look_by_itself(false).await.unwrap();
    assert_eq!(fake.calls().len(), asked);
    assert_eq!(fake.kinds(), NONE);
    let error = || fake.s.status("w1").unwrap().health.last_error;
    let why = error().unwrap();
    assert!(
        why.contains(&until) && why.contains("max_look_points_per_hour"),
        "{why}"
    );
    let looks = || async {
        let status = fake.s.setup_status(setup::SetupStatusRequest {}).await;
        status.unwrap().looks
    };
    let now = looks().await;
    assert_eq!((now.used, now.most, now.waits), (10, 10, Some(why)));
    // A call asks all the same, and takes nothing from the looks.
    watches(&fake, 2..=2).await;
    assert!(fake.calls().len() > asked);
    assert_eq!(looks().await.used, 10);
    later(37 * MINUTE).await;
    assert_eq!(error(), None);
    fake.s.look_by_itself(false).await.unwrap();
    assert_eq!(fake.kinds(), ["issue_comment:created"]);
    assert_eq!(looks().await.used, 5);
}

// Prevents: looks that take the last points of the hour from a person.
#[tokio::test]
async fn looks_leave_the_last_tenth_of_the_hour_alone() {
    let fake = Fake::started().await;
    let until = says(&fake, 500, 1);
    later(2 * MINUTE).await;
    // It is the answer to this one that says so.
    fake.s.look_by_itself(false).await.unwrap();
    let asked = fake.calls().len();
    writes(&fake, 1, 1);
    later(10 * MINUTE).await;
    fake.s.look_by_itself(false).await.unwrap();
    assert_eq!(fake.calls().len(), asked);
    let why = fake.s.status("w1").unwrap().health.last_error.unwrap();
    assert!(
        why.contains(&until) && why.contains("nearly used up"),
        "{why}"
    );
    // Somebody asks for it.
    fake.s.recover_polling(true).await.unwrap();
    assert_eq!(fake.kinds(), ["issue_comment:created"]);
    writes(&fake, 1, 2);
    says(&fake, 4990, 1);
    later(41 * MINUTE).await;
    fake.s.look_by_itself(false).await.unwrap();
    assert_eq!(fake.kinds(), ["issue_comment:created"]);
    assert_eq!(fake.s.status("w1").unwrap().health.last_error, None);
}

// Prevents: points that do for a part of them only, and always the same part.
#[tokio::test]
async fn each_has_its_turn_when_the_points_do_not_do_for_all() {
    let fake = Fake::new().await;
    // One more than fit in a request.
    watches(&fake, 1..=21).await;
    may_use(&fake, 1).await;
    fake.s.clock.lock().await.looked.clear();
    writes(&fake, 1, 1);
    writes(&fake, 21, 1);
    let mut told = Vec::new();
    for _ in 0..2 {
        fake.s.look_by_itself(false).await.unwrap();
        let events = fake.told();
        assert_eq!(events.len(), 1, "{events:?}");
        told.push(events[0].number);
        later(61 * MINUTE).await;
    }
    told.sort_unstable();
    assert_eq!(told, [1, 21]);
}

/// A thing that happens while the looks have no points, and the next hour.
pub(super) async fn used_up(fake: &Fake) {
    may_use(fake, 1).await;
    later(2 * MINUTE).await;
    fake.s.look_by_itself(false).await.unwrap();
    assert!(fake.s.trouble(&stored(fake)).is_some());
}
fn stored(fake: &Fake) -> Watch {
    fake.s.store().unwrap().read().unwrap().watches["w1"].clone()
}

// Prevents: a watch whose time is over while the looks wait, which ends without
// what happened meanwhile.
#[tokio::test]
async fn a_watch_that_runs_out_while_the_looks_wait_ends_after_the_next_one() {
    for reads in [true, false] {
        let fake = Fake::started().await;
        used_up(&fake).await;
        writes(&fake, 1, 1);
        let past = Utc::now() - chrono::Duration::seconds(1);
        fake.change(|d| d.watches.get_mut("w1").unwrap().spec.expires_at = past);
        fake.s.maintain().await.unwrap();
        fake.s.look_by_itself(false).await.unwrap();
        assert_eq!(fake.kinds(), NONE);
        assert!(stored(&fake).live());
        // Also when the worker starts anew meanwhile.
        fake.restart().await;
        later(61 * MINUTE).await;
        fake.s.maintain().await.unwrap();
        assert!(stored(&fake).live());
        let expected: &[&str] = if reads {
            fake.s.look_by_itself(false).await.unwrap();
            &["expired", "issue_comment:created"]
        } else {
            fake.edit(|state| state["fail"] = json!("error connecting to api.github.com"));
            assert!(fake.s.look_by_itself(false).await.is_err());
            &["expired"]
        };
        assert_eq!(fake.kinds(), expected);
        let because = fake.s.status("w1").unwrap().stopped_because;
        assert_eq!(because, Some(ends::StoppedBecause::Expired));
    }
    // Nobody hears it, so no look follows.
    let fake = Fake::started().await;
    used_up(&fake).await;
    let past = Utc::now() - chrono::Duration::seconds(1);
    fake.change(|d| {
        d.subscribers.clear();
        d.watches.get_mut("w1").unwrap().spec.expires_at = past;
    });
    fake.s.maintain().await.unwrap();
    assert!(!stored(&fake).live());
}

// Prevents: somebody who signs in and waits for the hour of whoever was before.
#[tokio::test]
async fn another_login_does_not_wait() {
    let fake = Fake::started().await;
    used_up(&fake).await;
    writes(&fake, 1, 1);
    later(2 * MINUTE).await;
    fake.s.look_by_itself(false).await.unwrap();
    assert_eq!(fake.kinds(), NONE);
    fake.edit(|state| state["as"] = json!("gho_leo"));
    later(MINUTE).await;
    fake.s.look_by_itself(false).await.unwrap();
    assert_eq!(fake.kinds(), ["issue_comment:created"]);
}

// Prevents: a pull request of which half is told, or none of it ever.
#[tokio::test]
async fn one_that_cannot_be_read_to_its_end_is_left_for_later() {
    let fake = Fake::started().await;
    may_use(&fake, 1).await;
    fake.edit(|state| {
        state["pages"]["next"] = json!({ "pageInfo": { "hasNextPage": false, "endCursor": null },
            "nodes": [check(8, "lint", Some("FAILURE"))] });
    });
    fake.pr(|pr| {
        set_checks(pr, json!([check(7, "tests", Some("FAILURE"))]));
        pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]["pageInfo"] =
            json!({ "hasNextPage": true, "endCursor": "next" });
    });
    later(2 * MINUTE).await;
    let asked = fake.calls().len();
    fake.s.look_by_itself(false).await.unwrap();
    assert_eq!((fake.calls().len(), fake.kinds()), (asked + 1, vec![]));
    may_use(&fake, 100).await;
    fake.s.look_by_itself(false).await.unwrap();
    assert_eq!(fake.kinds(), ["check_run:completed", "check_run:completed"]);
}

/// The requests and the points of so many minutes of ticks, thirty seconds apart.
async fn takes(fake: &Fake, minutes: usize) -> (usize, u64) {
    let cfg = fake.s.cell.read().await.clone();
    let now = || {
        let calls = fake.calls().into_iter();
        let asked = calls.filter(|call| call["variables"].is_object());
        (asked.count(), budget::used(&cfg, None))
    };
    // All of them are due, and nothing is known of any.
    fake.s.clock.lock().await.looked.clear();
    let before = now();
    for _ in 0..minutes * 2 {
        fake.s.look_by_itself(false).await.unwrap();
        later(MINUTE / 2).await;
    }
    let after = now();
    (after.0 - before.0, after.1 - before.1)
}

// Prevents: a change after which the looks take much more of the hour. All of
// them are read once in 14 minutes, and then it begins again.
#[tokio::test]
async fn what_the_looks_take() {
    let mut found = Vec::new();
    for watched in [50, 200] {
        let fake = Fake::new().await;
        watches(&fake, 1..=watched).await;
        fake.edit(|state| {
            state["rate"] = json!({ "limit": 5000, "remaining": 4990, "cost": "formula",
                "resetAt": "2099-01-01T00:00:00Z" });
        });
        let quiet = takes(&fake, 14).await;
        fake.edit(|state| {
            for number in 1..=watched / 10 {
                let pr = &mut state["nodes"][format!("owner/repo#{number}")];
                set_checks(pr, json!([check(number, "tests", None)]));
            }
        });
        let busy = takes(&fake, 14).await;
        for (how, (requests, points)) in [("all quiet", quiet), ("checks run in a tenth", busy)] {
            println!(
                "{watched} watched, {how}: {requests} requests and {points} points in 14 minutes, {} and {} an hour",
                requests * 60 / 14,
                points * 60 / 14
            );
        }
        found.extend([quiet, busy]);
    }
    assert_eq!(found, [(9, 25), (30, 46), (22, 86), (43, 107)]);
}
