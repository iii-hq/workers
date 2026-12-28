//! Saved schedules against a real engine and a real State, with each of the
//! three processes killed as a crash would (`kill -9`) at the worst moment.
//!
//! What must hold through all of it: a scheduled time runs at most once, and
//! what was answered as saved is still there.

mod common;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{TimeDelta, Utc};
use common::live::{Live, call, call_stamped};
use iii_helpers::observability::opentelemetry::Context;
use iii_helpers::observability::opentelemetry::trace::TraceContextExt;
use iii_sdk::{Error, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use serial_test::serial;

const SYNC: &str = "acme::sync";

/// One call of the target, as the target saw it.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    input: Value,
    trace_id: String,
    /// The connection that called, as the engine names it.
    caller: Option<String>,
}

type Calls = Arc<Mutex<Vec<Seen>>>;

/// `function_id` takes `delay` and answers; every call of it is noted as soon
/// as it arrives.
fn serve(iii: &IIIClient, function_id: &str, delay: Duration, answer: Value) -> Calls {
    let calls = Calls::default();
    let seen = calls.clone();
    iii.register_function(
        function_id,
        RegisterFunction::new_async(move |mut input: Value| {
            // The engine's own, in every call.
            if let Some(fields) = input.as_object_mut() {
                fields.retain(|name, _| !name.starts_with('_'));
            }
            let trace_id = Context::current()
                .span()
                .span_context()
                .trace_id()
                .to_string();
            let caller = iii_sdk::current_invocation()
                .and_then(|ctx| ctx.caller)
                .and_then(|caller| caller.worker_id);
            seen.lock().unwrap().push(Seen {
                input,
                trace_id,
                caller,
            });
            let answer = answer.clone();
            async move {
                tokio::time::sleep(delay).await;
                Ok::<_, Error>(answer)
            }
        }),
    );
    calls
}

fn count(calls: &Calls) -> usize {
    calls.lock().unwrap().len()
}

fn schedule(expression: &str) -> Value {
    json!({
        "name": "Sync the orders",
        "expression": expression,
        "target": { "function_id": SYNC, "input": { "full": true } },
    })
}

/// The expression of one moment, about `seconds` from now.
fn once_in(seconds: i64) -> String {
    (Utc::now() + TimeDelta::seconds(seconds))
        .format("%-S %-M %-H %-d %-m * %Y")
        .to_string()
}

async fn create(iii: &IIIClient, schedule: Value) -> String {
    let created = call(iii, "cron::schedules::create", schedule)
        .await
        .expect("create");
    created["schedule"]["id"]
        .as_str()
        .expect("an id")
        .to_string()
}

async fn store(iii: &IIIClient) -> Value {
    call(iii, "cron::schedules::list", json!({}))
        .await
        .map_or(Value::Null, |listed| listed["store"].clone())
}

async fn ready(live: &Live, iii: &IIIClient) {
    live.until("the schedules are read", || async {
        store(iii).await == "ready"
    })
    .await;
}

async fn runs(iii: &IIIClient, id: &str) -> Value {
    call(iii, "cron::runs::list", json!({ "id": id, "limit": 200 }))
        .await
        .unwrap_or_default()
}

async fn total(iii: &IIIClient, id: &str, status: &str) -> u64 {
    runs(iii, id).await["totals"][status].as_u64().unwrap_or(0)
}

fn refused_with(result: Result<Value, Error>, code: &str) {
    let error = result.expect_err(code);
    assert!(error.to_string().contains(code), "{error}");
}

/// Each call the target saw was another run.
fn no_run_twice(calls: &Calls) {
    let calls = calls.lock().unwrap();
    let traces: HashSet<_> = calls.iter().map(|seen| &seen.trace_id).collect();
    assert_eq!(
        traces.len(),
        calls.len(),
        "a run called its target twice: {calls:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_saved_schedule_runs_and_says_how_it_went() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let acme = live.connect("acme-orders").await;
    let calls = serve(
        &acme,
        SYNC,
        Duration::from_millis(30),
        json!({ "synced": 3 }),
    );
    let changes = serve(&acme, "acme::changed", Duration::ZERO, Value::Null);
    let ran = serve(&acme, "acme::ran", Duration::ZERO, Value::Null);
    let failed = serve(&acme, "acme::failed", Duration::ZERO, Value::Null);
    ready(&live, &acme).await;
    for (event, target) in [
        ("cron::on-schedule-changed", "acme::changed"),
        ("cron::on-run", "acme::ran"),
    ] {
        let observer = acme.observe(Source::function(event), target);
        observer.ready().await.expect("the event is observed");
        std::mem::forget(observer);
    }

    let only_failures = Source::function("cron::on-run")
        .filters(json!({ "input.run.status": { "$eq": "failed" } }));
    let observer = acme.observe(only_failures, "acme::failed");
    observer.ready().await.expect("the event is observed");
    std::mem::forget(observer);

    let created = call(
        &acme,
        "cron::schedules::create",
        schedule("0 0 9 * * Mon-Fri"),
    )
    .await
    .expect("create");
    assert_eq!(created["durable"], true);
    let row = &created["schedule"];
    let id = row["id"].as_str().unwrap();
    assert_eq!(
        (&row["origin"], &row["revision"]),
        (&json!("saved"), &json!(1))
    );
    assert_eq!(row["owner"], json!({ "kind": "person" }));
    assert_eq!(row["created_by"], "acme-orders");
    assert_eq!(row["target"]["input"], json!({ "full": true }));
    assert_eq!(row["description"]["kind"], "weekdays");

    let run = call(&acme, "cron::schedules::run", json!({ "id": id }))
        .await
        .expect("run");
    assert_eq!(run["run"]["status"], "running");
    live.until("it ran", || async { total(&acme, id, "ok").await == 1 })
        .await;
    let history = runs(&acme, id).await;
    let last = &history["runs"][0];
    assert_eq!(last["id"], run["run"]["id"]);
    assert_eq!(last["status"], "ok");
    assert!(last["took_ms"].as_u64().unwrap() >= 30);
    let seen = calls.lock().unwrap()[0].clone();
    assert_eq!(seen.input, json!({ "full": true }));
    assert_eq!(
        json!(seen.trace_id),
        last["id"],
        "a run's id is its trace's"
    );

    let update = json!({ "id": id, "revision": 1, "expression": "0 30 9 * * *", "max_fires": 5 });
    let updated = call(&acme, "cron::schedules::update", update.clone())
        .await
        .expect("update");
    assert_eq!(updated["schedule"]["revision"], 2);
    assert_eq!(updated["schedule"]["max_fires"], 5);
    let again = call(&acme, "cron::schedules::update", update).await;
    refused_with(again, "REVISION_CONFLICT");
    let free = json!({ "id": id, "max_fires": null });
    let free = call(&acme, "cron::schedules::update", free)
        .await
        .expect("update");
    assert!(free["schedule"].get("max_fires").is_none());
    call(&acme, "cron::schedules::pause", json!({ "id": id }))
        .await
        .expect("pause");
    let got = call(&acme, "cron::schedules::get", json!({ "id": id }))
        .await
        .expect("get");
    assert_eq!(got["schedule"]["enabled"], false);
    assert!(got["schedule"].get("next_at").is_none());
    let stale = json!({ "id": id, "revision": 2 });
    let stale = call(&acme, "cron::schedules::resume", stale).await;
    refused_with(stale, "REVISION_CONFLICT");
    let read = json!({ "id": id, "revision": got["schedule"]["revision"] });
    call(&acme, "cron::schedules::resume", read)
        .await
        .expect("resume");

    // The next time is skipped, and then it is not.
    let next_at = updated["schedule"]["next_at"].clone();
    let skip = json!({ "id": id, "scheduled_at": next_at });
    let skipped = call(&acme, "cron::schedules::skip", skip.clone())
        .await
        .expect("skip");
    let row = &skipped["schedule"];
    assert_eq!(
        (&row["skipped_at"], &skipped["durable"]),
        (&next_at, &json!(true))
    );
    let day = 86_400_000;
    let after = next_at.as_i64().unwrap() + day;
    assert_eq!(row["next_at"], json!(after));
    let window = json!({ "from": next_at, "to": after + 1, "ids": [id] });
    let fires = call(&acme, "cron::schedules::fires", window)
        .await
        .expect("fires");
    assert_eq!(fires["schedules"][0]["fires"], json!([after]));
    let later = json!({ "id": id, "scheduled_at": after });
    refused_with(
        call(&acme, "cron::schedules::skip", later).await,
        "INVALID_SKIP",
    );
    let mut undo = skip;
    undo["undo"] = json!(true);
    let undone = call(&acme, "cron::schedules::skip", undo)
        .await
        .expect("undo");
    assert_eq!(undone["schedule"]["next_at"], next_at);
    assert!(undone["schedule"].get("skipped_at").is_none());
    let past = json!({ "id": id, "scheduled_at": 1 });
    refused_with(call(&acme, "cron::schedules::skip", past).await, "TOO_LATE");

    let deleted = call(&acme, "cron::schedules::delete", json!({ "id": id })).await;
    assert_eq!(
        deleted.expect("delete"),
        json!({ "deleted": true, "id": id })
    );
    for function in ["get", "pause", "run", "delete"] {
        let gone = call(
            &acme,
            &format!("cron::schedules::{function}"),
            json!({ "id": id }),
        )
        .await;
        refused_with(gone, "SCHEDULE_NOT_FOUND");
    }

    live.until("every change was told", || async { count(&changes) >= 8 })
        .await;
    let mut told: Vec<String> = changes
        .lock()
        .unwrap()
        .iter()
        .map(|seen| {
            event(&seen.input)["change"]
                .as_str()
                .unwrap_or("?")
                .to_string()
        })
        .collect();
    told.sort();
    assert_eq!(
        told,
        [
            "created",
            "deleted",
            "paused",
            "resumed",
            "skipped",
            "unskipped",
            "updated",
            "updated"
        ]
    );
    live.until("both ends of the run were told", || async {
        count(&ran) == 2
    })
    .await;
    // Anybody may hear of them: not what the schedule is called, or calls.
    for seen in changes.lock().unwrap().iter().chain(&*ran.lock().unwrap()) {
        let told = event(&seen.input).to_string();
        for secret in ["name", "target", "input", "acme"] {
            assert!(!told.contains(secret), "{told}");
        }
    }
    let ends = ran.lock().unwrap().clone();
    let end = ends
        .iter()
        .map(|seen| event(&seen.input))
        .find(|event| event["run"]["status"] == "ok")
        .expect("the end of the run");
    let took = &last["took_ms"];
    let started = &last["started_at"];
    assert_eq!(
        end,
        &json!({
            "schedule_id": id,
            "run": { "id": last["id"], "status": "ok", "started_at": started, "took_ms": took },
        })
    );
    assert_eq!(count(&failed), 0, "its filter leaves the good ones out");
    let mut gone = schedule("0 0 9 * * *");
    gone["target"] = json!({ "function_id": "acme::gone" });
    let gone = call(&acme, "cron::schedules::create", gone)
        .await
        .expect("create");
    let gone = &gone["schedule"]["id"];
    call(&acme, "cron::schedules::run", json!({ "id": gone }))
        .await
        .expect("run");
    live.until("the failure was told", || async { count(&failed) == 1 })
        .await;
    let told = event(&failed.lock().unwrap()[0].input).clone();
    assert_eq!(told["schedule_id"], *gone);
    assert!(told["run"].get("error").is_none());
    let history = runs(&acme, gone.as_str().unwrap()).await;
    assert!(history["runs"][0]["error"].is_string());

    for (bad, code) in [
        (
            json!({ "expression": "0 9 * * *" }),
            "INVALID_CRON_EXPRESSION",
        ),
        (json!({ "timezone": "Mars/Olympus" }), "INVALID_TIMEZONE"),
        (json!({ "timeout_ms": 1 }), "INVALID_SCHEDULE"),
        (
            json!({ "time_zone": "America/Sao_Paulo" }),
            "INVALID_SCHEDULE",
        ),
        (
            json!({ "target": { "function_id": "cron::schedules::run", "input": { "id": id } } }),
            "INVALID_TARGET",
        ),
    ] {
        let mut request = schedule("0 0 9 * * *");
        for (key, value) in bad.as_object().unwrap() {
            request[key] = value.clone();
        }
        refused_with(call(&acme, "cron::schedules::create", request).await, code);
    }
}

/// What an observer's target gets: the event, however it is wrapped.
fn event(input: &Value) -> &Value {
    ["output", "input"]
        .iter()
        .map(|key| &input[*key])
        .find(|value| value.is_object())
        .unwrap_or(input)
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_worker_killed_during_a_run_does_not_run_it_again() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let acme = live.connect("acme-orders").await;
    let calls = serve(&acme, SYNC, Duration::from_secs(5), Value::Null);
    ready(&live, &acme).await;
    let id = create(&acme, schedule(&once_in(3))).await;
    live.until("the target was called", || async { count(&calls) == 1 })
        .await;
    live.kill_cron();
    live.start_cron();
    ready(&live, &acme).await;
    live.until("it is written down", || async {
        total(&acme, &id, "interrupted").await == 1
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(count(&calls), 1);
    let history = runs(&acme, &id).await;
    assert_eq!(history["runs"].as_array().unwrap().len(), 1);
    assert_eq!(
        json!(calls.lock().unwrap()[0].trace_id),
        history["runs"][0]["id"]
    );

    // Killed over and over, one that fires each second runs no time twice.
    let calls = serve(&acme, "acme::poll", Duration::from_millis(400), Value::Null);
    let mut poll = schedule("* * * * * *");
    poll["target"] = json!({ "function_id": "acme::poll" });
    create(&acme, poll).await;
    for wait in [700, 1300, 900, 1600] {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        live.kill_cron();
        live.start_cron();
        ready(&live, &acme).await;
    }
    let before = count(&calls);
    live.until("it goes on", || async { count(&calls) > before })
        .await;
    no_run_twice(&calls);
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_engine_killed_during_a_run_does_not_run_it_again() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let acme = live.connect("acme-orders").await;
    let calls = serve(&acme, SYNC, Duration::from_secs(3), Value::Null);
    ready(&live, &acme).await;
    let id = create(&acme, schedule(&once_in(3))).await;
    // Not due while this runs: it has the same target, so one that fires would
    // count as a second call.
    let yearly = create(&acme, schedule("0 0 9 1 1 *")).await;
    live.until("the target was called", || async { count(&calls) == 1 })
        .await;
    live.kill_engine();
    tokio::time::sleep(Duration::from_secs(1)).await;
    live.start_engine().await;
    live.until("it is written down", || async {
        total(&acme, &id, "interrupted").await == 1
    })
    .await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(count(&calls), 1);
    // And the others go on.
    live.until("another one runs", || async {
        call(&acme, "cron::schedules::run", json!({ "id": yearly }))
            .await
            .is_ok()
    })
    .await;
    live.until("it ran", || async {
        total(&acme, &yearly, "ok").await == 1
    })
    .await;
    no_run_twice(&calls);
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn what_was_answered_as_saved_survives_everything_dying_at_once() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let acme = live.connect("acme-orders").await;
    let calls = serve(&acme, SYNC, Duration::ZERO, Value::Null);
    ready(&live, &acme).await;
    let mut late = schedule(&once_in(4));
    late["missed"] = json!("run_once");
    let late = create(&acme, late).await;
    let mut skipped = schedule(&once_in(4));
    skipped["missed"] = json!("run_once");
    let skipped = create(&acme, skipped).await;
    let next_at = call(&acme, "cron::schedules::get", json!({ "id": skipped }))
        .await
        .expect("get")["schedule"]["next_at"]
        .clone();
    // By an agent, of a harness that checks no schedule: it is like a pause.
    let asked = call_stamped(
        &acme,
        "cron::schedules::skip",
        json!({ "id": skipped, "scheduled_at": next_at }),
        json!({ "__harness_session": "s-1" }),
    )
    .await
    .expect("skip");
    assert_eq!(asked["schedule"]["skipped_at"], next_at);
    assert!(asked["schedule"].get("next_at").is_none());
    let missed = create(&acme, schedule(&once_in(4))).await;
    let paused = create(&acme, schedule("* * * * * *")).await;
    call(&acme, "cron::schedules::pause", json!({ "id": paused }))
        .await
        .expect("pause");
    live.kill_everything();
    assert_eq!(count(&calls), 0);
    tokio::time::sleep(Duration::from_secs(5)).await;
    live.start().await;
    ready(&live, &acme).await;
    live.until("one ran on return", || async {
        total(&acme, &late, "ok").await == 1
    })
    .await;
    live.until("the other was missed", || async {
        total(&acme, &missed, "missed").await == 1
    })
    .await;
    assert_eq!(runs(&acme, &late).await["runs"][0]["late"], true);
    let history = runs(&acme, &skipped).await;
    let run = &history["runs"][0];
    assert_eq!(
        run["skipped_by"],
        json!({ "name": "agent", "session_id": "s-1" })
    );
    assert_eq!(
        (&run["status"], &run["scheduled_at"]),
        (&json!("skipped"), &next_at)
    );
    assert_eq!(count(&calls), 1);
    let got = call(&acme, "cron::schedules::get", json!({ "id": paused }))
        .await
        .expect("get");
    assert_eq!(got["schedule"]["enabled"], false);

    // Once is once, however often it all dies.
    live.kill_everything();
    live.start().await;
    ready(&live, &acme).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(count(&calls), 1);
    assert_eq!(total(&acme, &missed, "missed").await, 1);
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn state_may_be_late_missing_or_restarted() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_cron();
    let acme = live.connect("acme-orders").await;
    let calls = serve(&acme, SYNC, Duration::ZERO, Value::Null);
    let ticks = serve(&acme, "acme::tick", Duration::ZERO, Value::Null);

    // Schedules in code do not wait for State.
    let every_second = json!({ "expression": "* * * * * *" });
    let observer = acme.observe(
        Source::function("cron::on-tick").args(every_second),
        "acme::tick",
    );
    observer.ready().await.expect("observed");
    live.until("it ticks", || async { count(&ticks) >= 2 })
        .await;
    assert_eq!(store(&acme).await, "starting");
    let refused = call(&acme, "cron::schedules::create", schedule("* * * * * *")).await;
    refused_with(refused, "STORE_UNAVAILABLE");
    live.until("State is given up on", || async {
        store(&acme).await == "none"
    })
    .await;
    let listed = call(&acme, "cron::schedules::list", json!({}))
        .await
        .expect("list");
    assert_eq!(listed["schedules"][0]["origin"], "code");
    // What was sent to it, with no word on how it went.
    let sent = runs(&acme, listed["schedules"][0]["id"].as_str().unwrap()).await;
    assert_eq!(
        (&sent["origin"], &sent["runs"][0]["status"]),
        (&json!("code"), &json!("sent"))
    );
    assert!(sent["runs"].as_array().unwrap().len() >= 2 && sent.get("totals").is_none());

    live.start_state();
    ready(&live, &acme).await;
    let id = create(&acme, schedule("* * * * * *")).await;
    live.until("it runs", || async { total(&acme, &id, "ok").await >= 2 })
        .await;

    live.kill_state();
    tokio::time::sleep(Duration::from_secs(3)).await;
    let called = count(&calls);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        count(&calls) <= called + 1,
        "nothing runs that cannot be written down"
    );
    live.start_state();
    live.until("it runs again", || async { count(&calls) > called + 2 })
        .await;
    assert!(total(&acme, &id, "missed").await >= 1);
    no_run_twice(&calls);
    // The records are private again after State's own restart.
    ready(&live, &acme).await;
    let peek = call(&acme, "state::list", json!({ "scope": "cron_schedules" })).await;
    assert!(peek.is_err(), "{peek:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_request_that_is_refused_changed_nothing() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_state();
    live.start_cron();
    let acme = live.connect("acme-orders").await;
    ready(&live, &acme).await;
    let named = |listed: &Value, name: &str| {
        listed["schedules"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["name"] == name)
            .count()
    };

    // A viewer's timezone that is no IANA name is refused before anything is
    // written, and the answer of a write is never this refusal.
    let mut brt = schedule("0 0 9 * * *");
    brt["name"] = json!("Read in BRT");
    brt["viewer_timezone"] = json!("BRT");
    refused_with(
        call(&acme, "cron::schedules::create", brt).await,
        "INVALID_TIMEZONE",
    );
    let listed = call(&acme, "cron::schedules::list", json!({}))
        .await
        .expect("list");
    assert_eq!(named(&listed, "Read in BRT"), 0, "{listed}");
    let id = create(&acme, schedule("0 0 9 * * *")).await;
    let revision = |answer: Value| answer["schedule"]["revision"].clone();
    let before = revision(
        call(&acme, "cron::schedules::get", json!({ "id": id }))
            .await
            .expect("get"),
    );
    for (function_id, request) in [
        (
            "cron::schedules::update",
            json!({ "id": id, "name": "Renamed", "viewer_timezone": "BRT" }),
        ),
        (
            "cron::schedules::pause",
            json!({ "id": id, "viewer_timezone": "BRT" }),
        ),
        (
            "cron::schedules::resume",
            json!({ "id": id, "viewer_timezone": "BRT" }),
        ),
    ] {
        refused_with(call(&acme, function_id, request).await, "INVALID_TIMEZONE");
    }
    let after = call(&acme, "cron::schedules::get", json!({ "id": id }))
        .await
        .expect("get");
    assert_eq!(revision(after.clone()), before, "{after}");
    assert_eq!(after["schedule"]["name"], "Sync the orders");

    // A body that does not parse is refused as a schedule that is not one,
    // with what is wrong: never a failure that may have saved it.
    let without_name = json!({ "expression": "0 0 9 * * *", "target": { "function_id": SYNC } });
    let with = |key: &str, value: Value| {
        let mut request = schedule("0 0 9 * * *");
        request[key] = value;
        request
    };
    for (function_id, request, wrong) in [
        ("cron::schedules::create", without_name, "name"),
        (
            "cron::schedules::create",
            with("missed", json!("run-once")),
            "run-once",
        ),
        (
            "cron::schedules::create",
            with("max_fires", json!("3")),
            "\"3\"",
        ),
        (
            "cron::schedules::update",
            json!({ "id": id, "max_fires": "3" }),
            "\"3\"",
        ),
        (
            "cron::schedules::resume",
            json!({ "id": id, "revision": "x" }),
            "\"x\"",
        ),
        ("cron::schedules::run", json!({ "id": 5 }), "5"),
    ] {
        let answer = call(&acme, function_id, request).await;
        let error = answer.expect_err(function_id).to_string();
        assert!(error.contains("INVALID_SCHEDULE"), "{function_id}: {error}");
        assert!(error.contains(wrong), "{function_id}: {error}");
    }
    let listed = call(&acme, "cron::schedules::list", json!({}))
        .await
        .expect("list");
    assert_eq!(
        listed["schedules"].as_array().map(Vec::len),
        Some(1),
        "{listed}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn asking_again_with_the_same_id_makes_one() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_state();
    live.start_cron();
    let acme = live.connect("acme-orders").await;
    ready(&live, &acme).await;
    let id = "0123456789abcdef0123456789abcdef";
    let mut asked = schedule("0 0 9 * * *");
    asked["id"] = json!(id);
    let first = call(&acme, "cron::schedules::create", asked.clone())
        .await
        .expect("create");
    let again = call(&acme, "cron::schedules::create", asked.clone())
        .await
        .expect("asked again");
    assert_eq!(first["schedule"]["id"], id);
    assert_eq!(again["schedule"], first["schedule"]);
    asked["name"] = json!("Something else");
    refused_with(
        call(&acme, "cron::schedules::create", asked.clone()).await,
        "ALREADY_EXISTS",
    );
    asked["id"] = json!("not-an-id");
    refused_with(
        call(&acme, "cron::schedules::create", asked).await,
        "INVALID_SCHEDULE",
    );
    let listed = call(&acme, "cron::schedules::list", json!({}))
        .await
        .expect("list");
    assert_eq!(
        listed["schedules"].as_array().map(Vec::len),
        Some(1),
        "{listed}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_state_in_memory_is_not_called_durable() {
    let Some(mut live) = Live::new() else { return };
    live.start_engine().await;
    live.start_state_with("in_memory");
    live.start_cron();
    let acme = live.connect("acme-orders").await;
    ready(&live, &acme).await;
    let probe = json!({
        "scope": "cron_runs_00", "key": "probe", "value": null, "durable": true,
    });
    let said = call(&acme, "cron::state::compare-and-set", probe)
        .await
        .expect("probe");
    if said.get("volatile").is_none() {
        eprintln!("[skip] this State does not say when it keeps everything in memory");
        return;
    }
    let created = call(&acme, "cron::schedules::create", schedule("0 0 9 * * *")).await;
    assert_eq!(created.expect("create")["durable"], false);
    let listed = call(&acme, "cron::schedules::list", json!({}))
        .await
        .expect("list");
    assert_eq!(
        (&listed["store"], &listed["durable"]),
        (&json!("ready"), &json!(false))
    );
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_target_that_is_away_fails_its_run() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let app = live.connect("acme-app").await;
    ready(&live, &app).await;
    let id = create(&app, schedule("0 0 9 * * *")).await;
    call(&app, "cron::schedules::run", json!({ "id": id }))
        .await
        .expect("run");
    live.until("it failed", || async {
        total(&app, &id, "failed").await == 1
    })
    .await;
    let error = runs(&app, &id).await["runs"][0]["error"].clone();
    assert!(error.as_str().unwrap().contains(SYNC), "{error}");
    let acme = live.connect("acme-orders").await;
    serve(&acme, SYNC, Duration::ZERO, Value::Null);
    live.until("its worker is back", || async {
        let _ = call(&app, "cron::schedules::run", json!({ "id": id })).await;
        total(&app, &id, "ok").await >= 1
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn an_agents_schedule_never_runs_without_the_harness() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let acme = live.connect("acme-orders").await;
    let calls = serve(&acme, SYNC, Duration::ZERO, Value::Null);
    ready(&live, &acme).await;
    let mut request = schedule("0 0 9 * * *");
    request["authority"] = json!({ "via": "harness", "grant": "g-1" });
    let created = call(&acme, "cron::schedules::create", request)
        .await
        .expect("create");
    let row = &created["schedule"];
    assert_eq!(
        row["authority"],
        json!({ "via": "harness" }),
        "never the grant"
    );
    assert_eq!(row["owner"], json!({ "kind": "agent" }));
    let id = row["id"].as_str().unwrap();
    call(&acme, "cron::schedules::run", json!({ "id": id }))
        .await
        .expect("run");
    live.until("it failed", || async {
        total(&acme, id, "failed").await == 1
    })
    .await;
    let listed = call(&acme, "cron::schedules::list", json!({}))
        .await
        .expect("list");
    assert!(!listed.to_string().contains("g-1"));

    // One in another namespace cannot check it either, and the run says so.
    let elsewhere = live.connect_in("harness", Some("elsewhere")).await;
    let reached = serve(
        &elsewhere,
        "harness::schedules::fire",
        Duration::ZERO,
        json!({ "status": "ok" }),
    );
    live.until("it says where the harness is", || async {
        let _ = call(&acme, "cron::schedules::run", json!({ "id": id })).await;
        runs(&acme, id)
            .await
            .to_string()
            .contains("is in another namespace (elsewhere)")
    })
    .await;
    elsewhere.shutdown_async().await;
    assert_eq!(count(&reached), 0);

    // One that stops halfway may have made the call: nobody makes it again.
    let harness = live.connect("harness").await;
    let halfway = serve(
        &harness,
        "harness::schedules::fire",
        Duration::from_secs(60),
        Value::Null,
    );
    live.until("the harness is asked", || async {
        let _ = call(&acme, "cron::schedules::run", json!({ "id": id })).await;
        count(&halfway) == 1
    })
    .await;
    harness.shutdown_async().await;
    live.until("it was interrupted", || async {
        total(&acme, id, "interrupted").await == 1
    })
    .await;
    let cut = runs(&acme, id).await["runs"][0].clone();
    assert_eq!(cut["status"], "interrupted");
    assert_eq!(
        cut["error"],
        "the harness stopped in the middle of this run: what it calls may have run or not"
    );

    // The harness's side, as the contract has it.
    let harness = live.connect("harness").await;
    let answer = json!({ "status": "blocked", "error": "acme::sync needs a person's approval" });
    let fires = serve(&harness, "harness::schedules::fire", Duration::ZERO, answer);
    let releases = serve(
        &harness,
        "harness::schedules::release",
        Duration::ZERO,
        json!({ "released": true }),
    );
    live.until("it is blocked", || async {
        let _ = call(&acme, "cron::schedules::run", json!({ "id": id })).await;
        total(&acme, id, "blocked").await >= 1
    })
    .await;
    let history = runs(&acme, id).await;
    let rows = history["runs"].as_array().unwrap();
    let blocked = rows.iter().find(|run| run["status"] == "blocked").unwrap();
    assert_eq!(blocked["error"], "acme::sync needs a person's approval");
    let fire = fires.lock().unwrap()[0].input.clone();
    assert_eq!(
        (&fire["grant"], &fire["schedule_id"]),
        (&json!("g-1"), &json!(id))
    );
    assert_eq!(
        (&fire["function_id"], &fire["input"]),
        (&json!(SYNC), &json!({ "full": true }))
    );
    assert!(fire["scheduled_at"].is_i64() && fire["timeout_ms"] == 600_000);
    // It answers only the connection that serves `create`, so the engine must
    // name this worker's own.
    let cron = call(&acme, "engine::workers::info", json!({ "name": "cron" }))
        .await
        .expect("info");
    assert_eq!(
        json!(fires.lock().unwrap()[0].caller),
        cron["worker"]["id"],
        "{cron}"
    );
    let serves = cron["functions"].as_array().unwrap();
    assert!(
        serves
            .iter()
            .any(|function| function["function_id"] == "cron::schedules::create")
    );

    // A person takes it over.
    let taken = call(
        &acme,
        "cron::schedules::update",
        json!({ "id": id, "authority": null }),
    )
    .await
    .expect("update");
    assert!(taken["schedule"].get("authority").is_none());
    live.until("its grant is released", || async { count(&releases) == 1 })
        .await;
    assert_eq!(releases.lock().unwrap()[0].input, json!({ "grant": "g-1" }));
    assert_eq!(count(&calls), 0);
    call(&acme, "cron::schedules::run", json!({ "id": id }))
        .await
        .expect("run");
    live.until("it ran", || async { total(&acme, id, "ok").await == 1 })
        .await;
    assert_eq!(count(&calls), 1);
}

/// D-38: the harness here does not check agents' schedules, so a call of the
/// person's conversation (the machine's chat, iii cloud's) makes, resumes and
/// runs a schedule as the person when the control plane says the session is
/// one; any other agent stays refused, and so does every one while no control
/// plane answers.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_persons_conversation_makes_resumes_and_runs_a_schedule_as_the_person() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let harness = live.connect("harness").await;
    ready(&live, &harness).await;
    let calls = serve(&harness, SYNC, Duration::ZERO, json!({ "synced": 1 }));
    let chat = json!({ "__harness_session": "s-chat" });
    let other = json!({ "__harness_session": "s-other" });
    let make = |stamps: &Value| {
        call_stamped(
            &harness,
            "cron::schedules::create",
            schedule("0 0 9 * * *"),
            stamps.clone(),
        )
    };
    refused_with(make(&chat).await, "HARNESS_OUTDATED");

    let plane = live.connect("control-plane-stand-in").await;
    plane.register_function(
        "control-plane::authority::of",
        RegisterFunction::new(|request: Value| {
            let acts_as = if request["session_id"] == "s-chat" {
                "person"
            } else {
                "agent"
            };
            Ok::<_, Error>(json!({ "acts_as": acts_as }))
        }),
    );
    let mut made = make(&chat).await;
    for _ in 0..50 {
        if made.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        made = make(&chat).await;
    }
    let made = made.expect("the person's chat makes a schedule");
    assert_eq!(made["schedule"]["owner"], json!({ "kind": "person" }));
    let id = made["schedule"]["id"].as_str().unwrap().to_owned();
    refused_with(make(&other).await, "HARNESS_OUTDATED");

    let by_id = json!({ "id": id });
    call_stamped(
        &harness,
        "cron::schedules::pause",
        by_id.clone(),
        chat.clone(),
    )
    .await
    .expect("pause");
    for stamps in [&other] {
        let refused = call_stamped(
            &harness,
            "cron::schedules::resume",
            by_id.clone(),
            stamps.clone(),
        )
        .await;
        refused_with(refused, "HARNESS_OUTDATED");
    }
    call_stamped(
        &harness,
        "cron::schedules::resume",
        by_id.clone(),
        chat.clone(),
    )
    .await
    .expect("resume");
    call_stamped(
        &harness,
        "cron::schedules::run",
        by_id.clone(),
        chat.clone(),
    )
    .await
    .expect("run");
    live.until("it ran", || async { count(&calls) == 1 }).await;
    refused_with(
        call_stamped(
            &harness,
            "cron::schedules::run",
            by_id.clone(),
            other.clone(),
        )
        .await,
        "HARNESS_OUTDATED",
    );
    call_stamped(&harness, "cron::schedules::delete", by_id, chat)
        .await
        .expect("delete");
}

/// What an agent asks for counts with the harness's word that it checked it,
/// and changes nothing without.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn an_agents_change_needs_the_harnesss_check() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let harness = live.connect("harness").await;
    ready(&live, &harness).await;
    let calls = serve(&harness, SYNC, Duration::ZERO, Value::Null);
    let theirs = create(&harness, schedule("0 0 9 * * *")).await;
    let before = call(&harness, "cron::schedules::list", json!({}))
        .await
        .expect("list");
    let by_id = json!({ "id": theirs });
    let asked = [
        ("create", schedule("0 0 9 * * *")),
        ("update", json!({ "id": theirs, "name": "Mine" })),
        ("resume", by_id.clone()),
        ("run", by_id.clone()),
    ];
    for (what, payload) in asked.clone() {
        let stamps = json!({ "__harness_session": "s-1" });
        let function_id = format!("cron::schedules::{what}");
        let refused = call_stamped(&harness, &function_id, payload, stamps).await;
        refused_with(refused, "HARNESS_OUTDATED");
    }
    // Checked, but with nothing that its runs would answer to.
    let checked = json!({ "__harness_session": "s-1", "__harness_schedule_checked": true });
    let other = json!({ "function_id": SYNC, "input": { "full": false } });
    let unanswered = [
        ("create", schedule("0 0 9 * * *")),
        ("update", json!({ "id": theirs, "target": other })),
        ("update", json!({ "id": theirs, "authority": null })),
        ("run", by_id.clone()),
    ];
    for (what, payload) in unanswered {
        let function_id = format!("cron::schedules::{what}");
        let refused = call_stamped(&harness, &function_id, payload, checked.clone()).await;
        refused_with(refused, "HARNESS_OUTDATED");
    }
    let after = call(&harness, "cron::schedules::list", json!({}))
        .await
        .expect("list");
    assert_eq!(before["schedules"], after["schedules"]);
    assert_eq!(count(&calls), 0);

    // With it they are made; whose it is comes from the stamp.
    for (what, mut payload) in asked {
        if what != "resume" {
            payload["authority"] =
                json!({ "via": "harness", "grant": format!("g-{what}"), "session_id": "s-other" });
        }
        let function_id = format!("cron::schedules::{what}");
        let answer = call_stamped(&harness, &function_id, payload, checked.clone())
            .await
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        if what == "create" {
            let owner = json!({ "kind": "agent", "session_id": "s-1" });
            assert_eq!(answer["schedule"]["owner"], owner);
            let id = answer["schedule"]["id"].as_str().unwrap();
            assert_eq!(runs(&harness, id).await["owner"], owner);
        }
    }
    let person = json!({ "kind": "person" });
    assert_eq!(runs(&harness, &theirs).await["owner"], person);
}

/// Every answer to an agent's call, about a schedule of another chat's or a
/// person's, leaves out what somebody wrote into it and what came out of it.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn an_agent_reads_of_others_when_and_how_it_went_only() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let harness = live.connect("harness").await;
    ready(&live, &harness).await;
    let fail = |_: Value| async { Err::<Value, _>(Error::Runtime("account hush-1".into())) };
    harness.register_function(SYNC, RegisterFunction::new_async(fail));
    let mut theirs = schedule("0 0 9 * * *");
    theirs["name"] = json!("Pay the rent");
    theirs["target"]["input"] = json!({ "account": "hush-2" });
    theirs["created_by"] = json!("hush-3");
    let id = create(&harness, theirs).await;
    call(&harness, "cron::schedules::run", json!({ "id": id }))
        .await
        .expect("run");
    live.until("it failed", || async {
        total(&harness, &id, "failed").await == 1
    })
    .await;
    let next = call(&harness, "cron::schedules::get", json!({ "id": id }))
        .await
        .expect("get")["schedule"]["next_at"]
        .clone();
    let window = json!({ "from": next.as_i64().unwrap() - 86_400_000 * 2, "to": next });
    let stamps = json!({ "__harness_session": "s-1", "__harness_schedule_checked": true });
    let asked = [
        ("schedules::get", json!({ "id": id })),
        ("schedules::list", json!({})),
        ("schedules::fires", window),
        ("schedules::preview", json!({ "expression": "0 0 9 * * *" })),
        ("runs::list", json!({ "id": id })),
        ("schedules::update", json!({ "id": id, "max_fires": 9 })),
        ("schedules::skip", json!({ "id": id, "scheduled_at": next })),
        ("schedules::pause", json!({ "id": id })),
        ("schedules::resume", json!({ "id": id })),
        (
            "schedules::run",
            json!({ "id": id, "authority": { "via": "harness", "grant": "g-run" } }),
        ),
    ];
    for (what, payload) in asked {
        let function_id = format!("cron::{what}");
        let answer = call_stamped(&harness, &function_id, payload.clone(), stamps.clone())
            .await
            .unwrap_or_else(|error| panic!("{what}: {error}"));
        let text = answer.to_string();
        assert!(!text.contains("hush"), "{what}: {text}");
        assert!(text.contains("\"redacted\":true"), "{what}: {text}");
        // The harness reads the target it is about to check by itself.
        if what == "schedules::get" {
            assert_eq!(answer["schedule"]["name"], "Pay the rent");
            assert_eq!(answer["schedule"]["target"], json!({ "function_id": SYNC }));
            let whole = call(&harness, &function_id, payload).await.expect("get");
            assert_eq!(whole["schedule"].get("redacted"), None);
            assert_eq!(
                whole["schedule"]["target"]["input"],
                json!({ "account": "hush-2" })
            );
        }
    }
    let mut own = schedule("0 0 9 * * *");
    own["authority"] = json!({ "via": "harness", "grant": "g-1" });
    let made = call_stamped(&harness, "cron::schedules::create", own, stamps)
        .await
        .expect("create");
    assert_eq!(made["schedule"].get("redacted"), None);
    assert_eq!(made["schedule"]["target"]["input"], json!({ "full": true }));
}

/// Who takes a schedule over by giving it another target reads the runs made
/// for who had it before as anybody does: when, and how they went.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn who_takes_a_schedule_over_reads_only_its_own_runs_whole() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let harness = live.connect("harness").await;
    ready(&live, &harness).await;
    let fail = |_: Value| async { Err::<Value, _>(Error::Runtime("hush-person".into())) };
    harness.register_function(SYNC, RegisterFunction::new_async(fail));
    // The harness makes an agent's call, and says how it went.
    let fire = |input: Value| async move {
        Ok::<Value, Error>(
            json!({ "status": "failed", "error": format!("of {}", input["grant"].as_str().unwrap_or_default()) }),
        )
    };
    harness.register_function(
        "harness::schedules::fire",
        RegisterFunction::new_async(fire),
    );
    serve(
        &harness,
        "harness::schedules::release",
        Duration::ZERO,
        json!({}),
    );
    let id = create(&harness, schedule("0 0 9 * * *")).await;
    let failed = |id: String, n: u64| {
        let (harness, live) = (&harness, &live);
        async move {
            call(harness, "cron::schedules::run", json!({ "id": id }))
                .await
                .expect("run");
            live.until("the run failed", || async {
                total(harness, &id, "failed").await >= n
            })
            .await;
        }
    };
    failed(id.clone(), 1).await;
    let stamped =
        |session: &str| json!({ "__harness_session": session, "__harness_schedule_checked": true });
    let take = |session: &'static str, grant: &'static str| {
        let (harness, id, stamps) = (&harness, id.clone(), stamped(session));
        async move {
            let change = json!({
                "id": id,
                "target": { "function_id": "acme::other", "input": { "grant": grant } },
                "authority": { "via": "harness", "grant": grant },
            });
            call_stamped(harness, "cron::schedules::update", change, stamps)
                .await
                .expect("taken")
        }
    };
    let read = |session: &str| {
        let (harness, id, stamps) = (&harness, id.clone(), stamped(session));
        async move {
            let runs = json!({ "id": id });
            let runs = call_stamped(harness, "cron::runs::list", runs, stamps.clone()).await;
            let row = json!({ "id": id });
            let row = call_stamped(harness, "cron::schedules::get", row, stamps).await;
            (runs.expect("runs"), row.expect("get")["schedule"].clone())
        }
    };

    // A person's, that an agent was allowed to change.
    take("s-1", "g-1").await;
    let (runs, row) = read("s-1").await;
    assert_eq!(runs["runs"].as_array().unwrap().len(), 1);
    assert_eq!(runs["runs"][0]["status"], "failed");
    for told in [&runs, &row] {
        assert!(!told.to_string().contains("hush-person"), "{told}");
        assert_eq!(told["redacted"], true, "{told}");
    }
    assert_eq!(runs["totals"]["failed"], 1);
    failed(id.clone(), 2).await;
    let (runs, row) = read("s-1").await;
    assert_eq!(runs["runs"][0]["error"], "of g-1");
    assert_eq!(row["last"]["error"], "of g-1");
    assert_eq!(row["last_failed"]["error"], "of g-1");
    assert!(!runs.to_string().contains("hush-person"));

    // An agent's, that another one takes.
    take("s-2", "g-2").await;
    for session in ["s-1", "s-2"] {
        let (runs, row) = read(session).await;
        let told = format!("{runs}{row}");
        assert!(
            !told.contains("of g-1") && !told.contains("hush"),
            "{session}: {told}"
        );
    }
    failed(id.clone(), 3).await;
    let (runs, _) = read("s-2").await;
    assert_eq!(runs["runs"][0]["error"], "of g-2");
    // Whoever has no mark reads all of it.
    let whole = call(&harness, "cron::runs::list", json!({ "id": id }))
        .await
        .expect("runs");
    let whole = whole.to_string();
    assert!(
        whole.contains("hush-person") && whole.contains("of g-1"),
        "{whole}"
    );
}

/// A stored record that fails the checks of a new schedule is listed with the
/// reason, never runs, and can be deleted.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_stored_record_that_fails_the_checks_never_runs() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let acme = live.connect("acme-orders").await;
    ready(&live, &acme).await;
    let calls = serve(&acme, SYNC, Duration::ZERO, Value::Null);
    let now = Utc::now().timestamp_millis();
    let record = json!({
        "id": "unreadable", "name": "Every second", "revision": 1, "expression": "* * * * * *",
        "timezone": "UTC", "target": { "function_id": SYNC, "input": {} }, "enabled": true,
        "missed": "run_once", "overlap": "skip", "timeout_ms": 1, "created_by": "Acme",
        "created_at": now, "updated_at": now, "armed_at": now,
    });
    let write = json!({ "scope": "cron_schedules", "key": "unreadable", "value": record });
    let written = call(&acme, "cron::state::compare-and-set", write)
        .await
        .expect("write");
    assert_eq!(written["swapped"], true);
    live.kill_cron();
    live.start_cron();
    live.until("it is shown broken", || async {
        let listed = call(&acme, "cron::schedules::list", json!({})).await;
        listed.is_ok_and(|listed| listed["schedules"][0]["broken"].is_string())
    })
    .await;
    let got = call(&acme, "cron::schedules::get", json!({ "id": "unreadable" }))
        .await
        .expect("get");
    let row = &got["schedule"];
    assert!(row["broken"].as_str().unwrap().contains("timeout_ms"));
    assert_eq!(
        (&row["enabled"], &row["next_at"]),
        (&json!(false), &Value::Null)
    );
    refused_with(
        call(&acme, "cron::schedules::run", json!({ "id": "unreadable" })).await,
        "BROKEN_SCHEDULE",
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(count(&calls), 0);
    call(
        &acme,
        "cron::schedules::delete",
        json!({ "id": "unreadable" }),
    )
    .await
    .expect("delete");
    let listed = call(&acme, "cron::schedules::list", json!({}))
        .await
        .expect("list");
    assert_eq!(listed["schedules"], json!([]));
}

/// The record of the saved schedule `id` in cron's activity snapshot, the
/// ones that ended too.
async fn activity(iii: &IIIClient, id: &str) -> Option<Value> {
    let page = call(iii, "cron::activities::snapshot", json!({ "since_ms": 0 }))
        .await
        .ok()?;
    page["activities"]
        .as_array()?
        .iter()
        .find(|record| record["external_id"] == id)
        .cloned()
}

/// A saved schedule is a scheduled task of the local control plane, with its
/// next run, and what a run calls says it came from it (ARCHITECTURE-empresa
/// A19).
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn a_saved_schedule_is_a_scheduled_task_and_its_runs_say_so() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let acme = live.connect("acme-activities").await;
    let origins = Arc::new(Mutex::new(Vec::<iii_activity::ExecutionContext>::new()));
    {
        let origins = origins.clone();
        acme.register_function(
            SYNC,
            RegisterFunction::new_async(move |_: Value| {
                let context = iii_activity::ExecutionContext::current();
                origins.lock().unwrap().push(context);
                async move { Ok::<_, Error>(json!({ "synced": 1 })) }
            }),
        );
    }
    ready(&live, &acme).await;
    let id = create(&acme, schedule("0 0 9 * * Mon-Fri")).await;
    let state_of = |record: &Value| {
        record["observed_state"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };

    live.until("the schedule is a scheduled task", || async {
        activity(&acme, &id)
            .await
            .is_some_and(|r| state_of(&r) == "waiting")
    })
    .await;
    let record = activity(&acme, &id).await.unwrap();
    assert_eq!(record["kind"], "schedule");
    assert_eq!(record["name"], "Sync the orders");
    assert_eq!(record["attributes"]["target"], SYNC);
    let next = record["attributes"]["next_run_at"]
        .as_i64()
        .expect("its next run");
    assert!(next > Utc::now().timestamp_millis(), "{record}");

    call(&acme, "cron::schedules::pause", json!({ "id": id }))
        .await
        .expect("pause");
    live.until("it is paused", || async {
        activity(&acme, &id)
            .await
            .is_some_and(|r| state_of(&r) == "paused")
    })
    .await;

    // A run, paused or not: the target hears where it came from.
    call(&acme, "cron::schedules::run", json!({ "id": id }))
        .await
        .expect("run");
    live.until("it ran", || async { !origins.lock().unwrap().is_empty() })
        .await;
    let origin = origins.lock().unwrap()[0].clone();
    assert_eq!(origin.started_from.as_deref(), Some("cron"));
    assert_eq!(
        origin.started_from_ref.as_deref(),
        record["id"].as_str(),
        "the schedule's own activity"
    );

    call(&acme, "cron::schedules::delete", json!({ "id": id }))
        .await
        .expect("delete");
    live.until("it is gone", || async {
        activity(&acme, &id)
            .await
            .is_some_and(|r| state_of(&r) == "stopped" && r["reason"] == "deleted")
    })
    .await;
}

/// The person controls a saved schedule from the company view: the control
/// plane asks `cron::activities::command`, each action is the one of
/// `cron::schedules::*`, and the schedule is in the project it was made in
/// (ARCHITECTURE-empresa A20).
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn the_control_plane_pauses_resumes_runs_and_stops_a_saved_schedule() {
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    // The stand-in for the control plane: only the worker that registers
    // `control-plane::status` may ask for an action.
    let plane = live.connect("control-plane-stand-in").await;
    plane.register_function(
        "control-plane::status",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "ok": true }))),
    );
    let synced = serve(&plane, SYNC, Duration::ZERO, json!({ "synced": 1 }));
    ready(&live, &plane).await;
    let in_p1 = iii_activity::ExecutionContext {
        project_id: Some("p1".into()),
        ..iii_activity::ExecutionContext::default()
    };
    let made = iii_activity::with_context(
        &in_p1,
        call(
            &plane,
            "cron::schedules::create",
            schedule("0 0 9 * * Mon-Fri"),
        ),
    )
    .await
    .expect("create");
    let id = made["schedule"]["id"].as_str().unwrap().to_string();
    let takes = |actions: Value| {
        let (plane, id) = (plane.clone(), id.clone());
        move || {
            let (plane, id, actions) = (plane.clone(), id.clone(), actions.clone());
            async move {
                activity(&plane, &id).await.is_some_and(|r| {
                    r["capabilities"] == actions && r["context"]["project_id"] == "p1"
                })
            }
        }
    };
    live.until("it waits, in p1", takes(json!(["pause", "run", "stop"])))
        .await;
    let record = activity(&plane, &id).await.unwrap();
    // A person's call with no tree and no origin: saved by you (D-31).
    assert_eq!(record["context"]["started_from"], "console");
    let command = |action: &str| {
        let request = iii_activity::CommandRequest {
            command_id: format!("c-{action}"),
            activity_id: record["id"].as_str().unwrap().to_string(),
            external_id: id.clone(),
            kind: "schedule".into(),
            action: action.into(),
            args: Value::Null,
            keep_external_ids: Vec::new(),
            lease_id: None,
            authority: iii_activity::Authority::local_user(),
        };
        let plane = plane.clone();
        async move {
            call(
                &plane,
                "cron::activities::command",
                serde_json::to_value(request).unwrap(),
            )
            .await
            .expect("an answer")
        }
    };
    let enabled = || async {
        call(&plane, "cron::schedules::get", json!({ "id": id }))
            .await
            .map(|got| got["schedule"]["enabled"].clone())
    };

    assert_eq!(command("pause").await["status"], "completed");
    assert_eq!(enabled().await.unwrap(), false);
    live.until("it is paused", takes(json!(["resume", "run", "stop"])))
        .await;

    assert_eq!(command("resume").await["status"], "completed");
    assert_eq!(enabled().await.unwrap(), true);
    live.until("it waits again", takes(json!(["pause", "run", "stop"])))
        .await;

    assert_eq!(command("run").await["status"], "completed");
    live.until("it ran", || async { count(&synced) == 1 }).await;

    assert_eq!(command("stop").await["status"], "completed");
    refused_with(
        call(&plane, "cron::schedules::get", json!({ "id": id })).await,
        "SCHEDULE_NOT_FOUND",
    );
    live.until("it is gone", || async {
        activity(&plane, &id)
            .await
            .is_some_and(|r| r["reason"] == "deleted" && r["capabilities"] == json!([]))
    })
    .await;
}
