//! What an answer must not say when it is not so.

use super::*;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

/// Times are UTC, and it was made a month ago.
fn of(expression: &str, more: Value, log: Value) -> Planned {
    let mut fields = json!({ "timezone": "UTC" });
    for (key, value) in more.as_object().unwrap() {
        fields[key] = value.clone();
    }
    saved(definition(expression, fields), log)
}

fn row(planned: &Planned) -> Value {
    json!(planned.row(&Viewer::new(Tz::UTC, now()), now()))
}

fn last_hours(planned: &Planned, hours: i64, max: usize) -> Value {
    let from = now() - Duration::hours(hours);
    json!(fires_row(
        planned,
        from,
        now() + Duration::hours(1),
        now(),
        max
    ))
}

/// The hours from `first` to `last` ago, each with `ran` runs, newest first.
fn hours(last: i64, first: i64, ran: u64) -> Vec<Value> {
    let this = ms(now()) / HOUR * HOUR;
    let each = (last..=first).map(|ago| json!({ "from": this - ago * HOUR, "ok": ran }));
    each.collect()
}

fn spans(fires: &Value) -> Vec<(i64, i64)> {
    let ago = |at: &Value| (ms(now()) - at.as_i64().unwrap()) / MINUTE;
    let spans = fires["band"]["spans"].as_array().expect("a band");
    spans
        .iter()
        .map(|s| (ago(&s["from"]), ago(&s["to"])))
        .collect()
}

#[test]
fn a_band_stops_where_the_schedule_did() {
    let six_hours_ago = ms(now() - Duration::hours(6)) / 10_000 * 10_000;
    // Paused: the last time it dealt with is the last it ran at.
    let paused = of(
        "*/10 * * * * *",
        json!({ "enabled": false }),
        json!({ "last_scheduled_at": six_hours_ago }),
    );
    let fires = last_hours(&paused, 12, 200);
    assert_eq!(spans(&fires), [(719, 360)]);
    assert_eq!(fires["band"]["count"], 6 * 360);
    // Off for five hours, and back since one.
    let hour_ago = ms(now() - Duration::hours(1)) / 10_000 * 10_000;
    let was_off = of(
        "*/10 * * * * *",
        json!({}),
        json!({
            "last_scheduled_at": ms(now()) / 10_000 * 10_000,
            "runs": [{
                "id": "m", "status": "missed", "scheduled_at": six_hours_ago, "until": hour_ago,
                "count": 5 * 360 + 1,
            }],
        }),
    );
    let fires = last_hours(&was_off, 12, 200);
    assert_eq!(spans(&fires), [(719, 360), (59, -59)]);
    assert_eq!(fires["band"]["count"], 8 * 360 - 1);
    // Each one that ran, when there are few.
    let just = ms(now()) / 10_000 * 10_000;
    let few = of(
        "*/10 * * * * *",
        json!({}),
        json!({
            "last_scheduled_at": just,
            "runs": [{
                "id": "m", "status": "missed", "scheduled_at": just - 30_000, "count": 2,
                "until": just - 20_000,
            }],
        }),
    );
    let minute = (now() - Duration::seconds(50), now());
    let fires = json!(fires_row(&few, minute.0, minute.1, now(), 200));
    assert_eq!(fires["fires"], json!([just - 40_000, just - 10_000, just]));
}

/// It counts by the hour, for a week: before that nobody knows.
#[test]
fn a_dense_one_ran_as_its_hours_say() {
    let just = ms(now()) / 10_000 * 10_000;
    // Resumed two hours and some ago, after a day's pause.
    let resumed = of(
        "*/10 * * * * *",
        json!({ "armed_at": ms(now() - Duration::hours(2)) }),
        json!({
            "last_scheduled_at": just,
            "hours": ([hours(0, 2, 360), hours(27, 40, 360)].concat()),
        }),
    );
    let fires = last_hours(&resumed, 48, 48);
    let minutes = |spans: Vec<(i64, i64)>| -> Vec<_> {
        spans.iter().map(|(a, b)| (a / 60, b / 60)).collect()
    };
    assert_eq!(minutes(spans(&fires)), [(40, 26), (2, 0)]);
    assert_eq!(fires["known_from"], Value::Null);
    // Its whole week, and nothing about the one before.
    let old = of(
        "*/10 * * * * *",
        json!({}),
        json!({ "last_scheduled_at": just, "hours": hours(0, 167, 360) }),
    );
    let fires = last_hours(&old, 14 * 24, 200);
    assert_eq!(minutes(spans(&fires)), [(167, 0)]);
    assert_eq!(fires["known_from"], ms(now()) / HOUR * HOUR - 167 * HOUR);
    assert_eq!(last_hours(&old, 24, 200)["known_from"], Value::Null);
}

/// An every-minute one that failed all night and has been well since: two
/// hundred runs reach three hours and twenty minutes back.
#[test]
fn what_the_history_does_not_reach_is_not_said_to_have_run() {
    let minute = ms(now()) / MINUTE * MINUTE;
    let ran = |ago: i64| {
        let at = minute - ago * MINUTE;
        json!({ "id": format!("r{ago}"), "status": "ok", "scheduled_at": at })
    };
    let runs: Vec<Value> = (0..200).map(ran).collect();
    let log = json!({ "last_scheduled_at": minute, "fired": 14_000, "runs": runs });
    let planned = of("0 * * * * *", json!({}), log);
    let fires = last_hours(&planned, 12, 100);
    assert_eq!(fires["known_from"], minute - 199 * MINUTE);
    assert_eq!(spans(&fires), [(199, -59)]);
    assert_eq!(last_hours(&planned, 2, 100)["known_from"], Value::Null);
    // One with a short history is known from the start.
    let young = json!({ "last_scheduled_at": minute, "runs": [ran(0), ran(1)] });
    let fires = last_hours(&of("0 * * * * *", json!({}), young), 12, 100);
    assert_eq!(fires["known_from"], Value::Null);
    assert_eq!(fires["fires"].as_array().unwrap().len(), 2 + 60);
}

#[test]
fn the_last_failure_is_said_however_many_went_well_since() {
    let failed = json!({
        "id": "r1", "status": "failed", "scheduled_at": 5, "started_at": 6, "took_ms": 7,
        "error": "disk is full",
    });
    let well = json!({ "id": "r2", "status": "ok", "scheduled_at": 8, "started_at": 9 });
    let log = json!({ "latest": well, "latest_wrong": failed, "runs": [well] });
    let told = row(&of("0 0 9 * * *", json!({}), log));
    assert_eq!((&told["last"], &told["last_failed"]), (&well, &failed));
}

/// When it ends is a time somebody chose, not a guess at its last run.
#[test]
fn a_limit_of_fires_is_not_an_end() {
    let limited = json!({ "max_fires": 3 });
    let told = row(&of("0 0 9 * * *", limited.clone(), json!({ "fired": 1 })));
    assert_eq!((&told["max_fires"], &told["fired"]), (&json!(3), &json!(1)));
    assert_eq!(told["ends_at"], Value::Null);
    let over = row(&of("0 0 9 * * *", limited, json!({ "fired": 3 })));
    assert_eq!(
        (&over["ends_at"], &over["next_at"]),
        (&Value::Null, &Value::Null)
    );
    let expires = ms(now() + Duration::days(3));
    let until = row(&of(
        "0 0 9 * * *",
        json!({ "expires_at": expires }),
        json!({}),
    ));
    assert_eq!(until["ends_at"], expires);
    let twice = observer("acme::twice", "0 0 9 * * *", json!({ "max_fires": 2 }));
    assert_eq!(json!(rows(&[twice])[0])["ends_at"], Value::Null);
}

/// A clock that was a little ahead: what it dealt with does not run again.
#[test]
fn the_next_run_is_after_what_was_dealt_with() {
    let cursor = (ms(now()) / 1000 + 20) * 1000;
    let planned = of(
        "* * * * * *",
        json!({}),
        json!({ "last_scheduled_at": cursor }),
    );
    assert_eq!(row(&planned)["next_at"], cursor + 1000);
    let ahead = fires_row(
        &planned,
        now() + Duration::seconds(1),
        now() + Duration::seconds(30),
        now(),
        200,
    );
    assert_eq!(ahead.fires.unwrap()[0], cursor + 1000);
}

/// The chat somebody chose is theirs to send back; the one it uses is told
/// apart.
#[test]
fn the_chat_a_schedule_makes_is_not_one_that_was_chosen() {
    let agent_after = |more: Value, log: Value| {
        let mut agent = json!({ "prompt": "Look at the failed runs", "model": "m" });
        for (key, value) in more.as_object().unwrap() {
            agent[key] = value.clone();
        }
        let target = json!({ "target": { "agent": agent } });
        row(&of("0 0 9 * * *", target, log))["target"]["agent"].clone()
    };
    let agent = |more: Value| agent_after(more, json!({}));
    assert_eq!(agent(json!({})), json!({ "model": "m", "chat": "cron-s1" }));
    assert_eq!(
        agent(json!({ "session_id": "s-7" })),
        json!({ "model": "m", "chat": "s-7", "session_id": "s-7" })
    );
    // Where its newest run went, of those that went to a chat of its own.
    let run = |id: &str, started_at: i64, chat: &str| json!({ "id": id, "status": "ok", "started_at": started_at, "session_id": chat });
    let runs = [
        run("r3", 3, "s-7"),
        run("r2", 2, "cron-s1-new-r2"),
        run("r1", 1, "cron-s1"),
    ];
    assert_eq!(
        agent_after(json!({}), json!({ "runs": runs })),
        json!({ "model": "m", "chat": "cron-s1-new-r2" })
    );
    let runs = [
        run("r4", 4, "cron-s1-new-r4"),
        run("r3", 3, "cron-s1-claude-code-new-r3"),
    ];
    let history = json!({ "runs": runs });
    assert_eq!(
        agent_after(json!({ "harness": "claude-code" }), history.clone())["chat"],
        "cron-s1-claude-code-new-r3"
    );
    assert!(
        agent_after(json!({ "each_run": "new_chat" }), history)
            .get("chat")
            .is_none()
    );
}

/// The five times it shows are not the five it could clash at.
#[test]
fn a_clash_is_looked_for_beyond_the_times_shown() {
    let others = [
        observer("first", "0 0 9 1 * *", json!({})),
        observer("sundays", "0 0 3,9 * * Sun", json!({})),
        observer("noon", "0 0 12 * * *", json!({})),
        observer("yearly", "0 0 9 20 12 *", json!({})),
    ];
    let previewed = preview(json!({ "expression": "0 0 9 * * *" }), &others).unwrap();
    let clashes: Vec<_> = previewed
        .clashes
        .iter()
        .map(|c| (c.name.as_deref(), c.at))
        .collect();
    let at = |year, month, day| ms(utc(year, month, day, 9, 0, 0));
    assert_eq!(
        clashes,
        [
            (Some("sundays"), at(2026, 12, 27)),
            (Some("first"), at(2027, 1, 1)),
            (Some("yearly"), at(2027, 12, 20)),
        ]
    );
    // It ends before the two meet.
    let ends = json!({ "expires_in_ms": 3 * 86_400_000_i64 });
    let sunday = observer("sundays", "0 0 9 * * Sun", ends);
    let previewed = preview(json!({ "expression": "0 0 9 * * *" }), &[sunday]).unwrap();
    assert_eq!(previewed.clashes, []);
}

#[test]
fn an_expression_with_nothing_ahead_is_not_a_wrong_one() {
    let refused = preview(json!({ "expression": "0 0 0 1 1 * 2025" }), &[]);
    assert_eq!(code(refused), "NO_FUTURE_FIRE");
}

/// Whoever reads has no timezones: each time listed needs its offset.
#[test]
fn the_listed_clock_reaches_every_time_listed() {
    let far = of("0 0 9 1 7 * 2030", json!({}), json!({}));
    let old = of(
        "0 0 9 * * *",
        json!({ "created_at": ms(utc(2024, 7, 1, 9, 0, 0)) }),
        json!({}),
    );
    let listed = list_at(&[far, old], Tz::America__New_York, now());
    let offset = |at: i64| {
        let mut before = listed.clock.offsets.iter().filter(|o| o.from <= at);
        before.next_back().map(|o| o.seconds / 3600)
    };
    assert_eq!(offset(ms(utc(2030, 7, 1, 9, 0, 0))), Some(-4));
    assert_eq!(offset(ms(utc(2024, 7, 1, 9, 0, 0))), Some(-4));
    assert_eq!(offset(ms(utc(2025, 1, 1, 9, 0, 0))), Some(-5));
    let never_ends = of(
        "0 0 9 * * *",
        json!({ "expires_at": i64::MAX / 2 }),
        json!({}),
    );
    let clock = list_at(&[never_ends], Tz::America__New_York, now()).clock;
    assert!(clock.offsets.len() < 500);
}

/// Whatever is left of its limit, no time past the last of its runs is said.
#[test]
fn a_limit_of_fires_cuts_what_is_ahead_however_many_are_left() {
    let limited = |left: u64, log: Value| {
        let max = log["fired"].as_u64().unwrap_or(0) + left;
        of("* * * * * *", json!({ "max_fires": max }), log)
    };
    let ahead = |planned: &Planned, hours: i64| {
        let fires = fires_row(planned, now(), now() + Duration::hours(hours), now(), 200);
        json!(fires)
    };
    let fires = ahead(&limited(5000, json!({ "fired": 7 })), 12);
    assert_eq!(fires["band"]["count"], 5000);
    let end = ms(now()) + 5_000_000;
    assert_eq!(fires["band"]["spans"][0]["to"], end);
    // One it skips is not one of them.
    let skip = json!({ "skip": {
        "at": ms(now()) + 1000, "id": "r9", "times_revision": 3, "by": {},
    } });
    let mut skips = skip.clone();
    skips["fired"] = json!(7);
    let planned = of(
        "* * * * * *",
        json!({ "max_fires": 5007, "times_revision": 3 }),
        skips,
    );
    assert_eq!(ahead(&planned, 12)["band"]["spans"][0]["to"], end + 1000);
    // With none left there is no next one, not even within a second.
    let over = limited(0, json!({ "fired": 7 }));
    let soon = now() + Duration::milliseconds(800);
    let viewer = Viewer::new(Tz::UTC, soon);
    let planned = Planned::saved(over.kept.clone().unwrap(), soon).unwrap();
    assert_eq!(planned.row(&viewer, soon).next_at, None);
    // Nor past the time it expires at, whichever comes first.
    let expires = ms(now()) + 60_000;
    let both = of(
        "* * * * * *",
        json!({ "max_fires": 5000, "expires_at": expires }),
        json!({}),
    );
    assert_eq!(ahead(&both, 1)["fires"].as_array().unwrap().len(), 59);
}

/// Every one of the next 400 days is looked at, and none after them.
#[test]
fn a_clash_is_looked_for_in_400_days_and_no_further() {
    let clash = |expression: &str, other: &str| {
        let other = observer("other", other, json!({}));
        let previewed = preview(json!({ "expression": expression }), &[other]).unwrap();
        previewed.clashes.first().map(|clash| clash.at)
    };
    // Every other hour, here and in New York: an hour apart until the clock
    // there changes, a thousand fires of each from now.
    let odd = "0 0 1,3,5,7,9,11,13,15,17,19,21,23 * * *";
    let there = of(odd, json!({ "timezone": "America/New_York" }), json!({}));
    let request = serde_json::from_value(json!({ "expression": odd })).unwrap();
    let previewed = Previewed::of(&request, now()).unwrap();
    let clashes = previewed.against(&[there], None, now()).clashes;
    assert_eq!(clashes[0].at, ms(utc(2027, 3, 14, 7, 0, 0)));
    // The first of February of 2028 is more than 400 days away.
    assert_eq!(
        clash("0 0 9 1 2 *", "0 0 9 1 * *"),
        Some(ms(utc(2027, 2, 1, 9, 0, 0)))
    );
    assert_eq!(clash("0 0 9 1 2 * 2028", "0 0 9 1 * *"), None);
}

/// One whose runs take longer than its interval passes over fires: the hours
/// say how many ran, and nobody knows which.
#[test]
fn a_dense_one_that_passes_over_fires_ran_only_as_often_as_it_did() {
    let just = ms(now()) / 10_000 * 10_000;
    let this = ms(now()) / HOUR * HOUR;
    let some = |ago: i64, ran: u64, not: u64| json!({ "from": this - ago * HOUR, "ok": ran, "skipped": not });
    let hours = [vec![some(0, 54, 107), some(1, 120, 240)], hours(2, 5, 360)].concat();
    let planned = of(
        "*/10 * * * * *",
        json!({ "enabled": false }),
        json!({ "last_scheduled_at": just, "hours": hours }),
    );
    let fires = last_hours(&planned, 4, 48);
    // The end of the first hour, the two whole ones, and what the last two say.
    assert_eq!(fires["band"]["count"], 199 + 720 + 120 + 54);
    // They are of all of their hour, without a silence at its end.
    let told = spans(&fires);
    assert!(matches!(told[..], [(239, last)] if last <= 1), "{told:?}");
}

/// A run that has not ended is in no hour yet.
#[test]
fn a_run_in_progress_is_told_beside_the_hours() {
    let this = ms(now()) / HOUR * HOUR;
    let at = |ago: i64| ms(now()) / 10_000 * 10_000 - ago * 10_000;
    let ran = |running: Value| {
        let planned = of(
            "*/10 * * * * *",
            json!({ "enabled": false }),
            json!({
                "last_scheduled_at": at(0),
                "active": running,
                "hours": [{ "from": this, "ok": 60, "skipped": 100 }],
            }),
        );
        let band = last_hours(&planned, 1, 20)["band"].clone();
        let end = band["spans"].as_array().unwrap().last().unwrap()["to"].clone();
        (band["count"].as_u64().unwrap(), end)
    };
    let (settled, end) = ran(json!([]));
    assert_eq!(settled, 60);
    let running = json!([{ "id": "r1", "status": "running", "scheduled_at": at(30) }]);
    // Nor does the stretch end where the run began.
    assert_eq!(ran(running), (61, end));
}

/// While it waits for its model the history has no row yet of what passed.
#[test]
fn the_times_that_wait_for_a_limit_did_not_run() {
    let at = |ago: i64| ms(now()) / 10_000 * 10_000 - ago * 10_000;
    let ran = |waiting: Value| {
        let planned = of(
            "*/10 * * * * *",
            json!({ "enabled": false, "armed_at": at(1000) }),
            json!({ "last_scheduled_at": at(0), "waiting": waiting }),
        );
        last_hours(&planned, 2, 20)["band"]["count"]
            .as_u64()
            .unwrap()
    };
    let waiting = json!({
        "id": "w", "reason": "limit", "since": at(300), "until": ms(now()) + HOUR,
        "provider_named": true, "tries": 0, "at": at(0), "before": at(1), "passed": 301,
    });
    assert_eq!(ran(Value::Null) - ran(waiting.clone()), 301);
    // One of them was skipped before: it did not run once, not twice.
    let short = |runs: Value| {
        let mut wait = waiting.clone();
        (wait["since"], wait["passed"]) = (json!(at(5)), json!(6));
        let planned = of(
            "*/10 * * * * *",
            json!({ "enabled": false, "armed_at": at(1000) }),
            json!({ "last_scheduled_at": at(0), "waiting": wait, "runs": runs }),
        );
        last_hours(&planned, 2, 20)["band"]["count"].clone()
    };
    let skipped = json!([{ "id": "s", "status": "skipped", "scheduled_at": at(3) }]);
    assert_eq!(short(json!([])), json!(ran(Value::Null) - 6));
    assert_eq!(short(skipped), json!(ran(Value::Null) - 6));

    let told = |more: Value| {
        let log = json!({ "last_scheduled_at": at(0), "waiting": waiting });
        row(&of("*/10 * * * * *", more, log))
    };
    let on = told(json!({}));
    assert_eq!(
        on["waiting"],
        json!({
            "reason": "limit", "since": at(300), "until": ms(now()) + HOUR,
            "provider_named": true, "passed": 301,
        })
    );
    assert_eq!(on["next_at"], json!(at(-1)));
    // A paused one waits for nothing.
    assert_eq!(told(json!({ "enabled": false })).get("waiting"), None);
}
