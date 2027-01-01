//! A schedule whose model is at its usage limit.

use super::*;
use crate::log::Reason;

const LIMITS: &str = "harness::usage-limits::check";
const SEND: &str = "harness::send";
const STATUS: &str = "harness::status";

/// A harness whose turns end well, and which says this about limits.
fn with_limits(answer: Value) -> Arc<World> {
    let world = World::new();
    let sent = json!({ "accepted": true, "turn_id": "t-1" });
    world.serves(SEND, Duration::ZERO, Ok(sent));
    ends(&world, "completed");
    says(&world, answer);
    world
}

fn ends(world: &World, status: &str) {
    let status = json!({ "status": status, "turn_id": "t-1", "result_error": "limit" });
    world.serves(STATUS, Duration::ZERO, Ok(status));
}

fn says(world: &World, answer: Value) {
    world.serves(LIMITS, Duration::ZERO, Ok(answer));
}

fn no_limit() -> Value {
    json!({ "ready": true })
}

fn lifted(world: &World) {
    says(world, no_limit());
}

/// The model is at its limit, which is back at `until`.
fn used_up(until: i64) -> Value {
    json!({ "ready": false, "reason": "limit", "until_ms": until, "provider_named": true })
}

fn in_an_hour() -> i64 {
    now_ms() + 3_600_000
}

fn starts(more: Value) -> Option<Work> {
    let mut agent = json!({ "prompt": "Look", "model": "acme::small" });
    let more = more.as_object().unwrap().clone();
    agent.as_object_mut().unwrap().extend(more);
    Some(serde_json::from_value(json!({ "agent": agent })).unwrap())
}

fn waking(expression: &str) -> Wanted {
    Wanted {
        target: starts(json!({})),
        ..wanted(expression)
    }
}

/// `count` seconds one after the other, in a moment: the first, epoch ms, and
/// an expression that names them once a day.
async fn seconds(count: u32) -> (i64, String) {
    use chrono::Timelike;
    if Utc::now().second() + count + 3 >= 60 {
        let left = 60 - u64::from(Utc::now().second());
        tokio::time::sleep(Duration::from_secs(left)).await;
    }
    let first = Utc::now() + TimeDelta::seconds(2);
    let first = instant(first.timestamp() * 1000);
    let (from, to) = (first.second(), first.second() + count - 1);
    let expression = format!("{from}-{to} {} {} * * *", first.minute(), first.hour());
    (first.timestamp_millis(), expression)
}

fn waiting(keeper: &Arc<Keeper>, id: &str) -> Option<Waiting> {
    log(keeper, id).waiting.clone()
}

async fn passed(keeper: &Arc<Keeper>, id: &str, count: u64) {
    until("the fires wait", || {
        waiting(keeper, id).is_some_and(|waiting| waiting.passed == count)
    })
    .await;
}

/// The prompt of a send, but for the time each run is told.
fn prompt_of(sent: &Value) -> &str {
    let message = sent["message"].as_str().unwrap();
    message.split("\n\n(It is now ").next().unwrap()
}

fn sent(world: &World) -> usize {
    world.calls_of(SEND).len()
}

/// Longer than a schedule takes to look again.
async fn a_while() {
    tokio::time::sleep(Duration::from_millis(1500)).await;
}

/// One fire that waits.
async fn one_that_waits(world: &Arc<World>, more: Wanted) -> (Worker, String, i64) {
    let keeper = start(world).await;
    let (at, expression) = seconds(1).await;
    let wanted = Wanted {
        expression: Some(expression),
        target: more.target.or(starts(json!({}))),
        name: Some("Look".to_string()),
        ..more
    };
    let id = create(&keeper, wanted).await;
    passed(&keeper, &id, 1).await;
    (keeper, id, at)
}

#[tokio::test(start_paused = true)]
async fn changes_together_mean_one_check_and_a_pause_ends_the_wait_at_once() {
    let world = with_limits(used_up(in_an_hour()));
    let once = Wanted {
        missed: Some(Missed::RunOnce),
        ..waking(HOURLY)
    };
    let id = left_behind(&world, once, TimeDelta::hours(2), None);
    let keeper = start(&world).await;
    until("it waits", || waiting(&keeper, &id).is_some()).await;
    let checks = || world.calls_of(LIMITS).len();
    assert_eq!(checks(), 1);
    let changes = keeper.bus.chat_changes();
    let start = tokio::time::Instant::now();
    changes.model_changed();
    tokio::time::sleep(Duration::from_millis(50)).await;
    for _ in 1..50 {
        changes.model_changed();
    }
    assert_eq!(checks(), 1);
    until("one more check", || checks() == 2).await;
    assert!(start.elapsed() < patience().look.to_std().unwrap());
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!((checks(), sent(&world)), (2, 0));
    assert!(waiting(&keeper, &id).is_some());

    // Another burst while the harness is answering asks once, after it answers.
    let slow = Duration::from_secs(1);
    world.serves(LIMITS, slow, Ok(used_up(in_an_hour())));
    changes.model_changed();
    until("the slow check starts", || checks() == 3).await;
    for _ in 0..50 {
        changes.model_changed();
    }
    tokio::time::sleep(slow / 2).await;
    assert_eq!(checks(), 3);
    says(&world, used_up(in_an_hour()));
    until("it checks once more", || checks() == 4).await;

    changes.model_changed();
    let paused = keeper.pause(&id).await.unwrap();
    assert!(paused.kept.waiting().is_none());
    assert!(lock(&keeper.entry(&id).unwrap().waits).task.is_none());
    lifted(&world);
    changes.model_changed();
    a_while().await;
    assert_eq!((checks(), sent(&world)), (4, 0));
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_sent_while_the_limit_holds_and_one_run_is_made_after_seven_fires() {
    let back = in_an_hour();
    let world = with_limits(used_up(back));
    let keeper = start(&world).await;
    let (first, expression) = seconds(7).await;
    let id = create(&keeper, waking(&expression)).await;
    passed(&keeper, &id, 7).await;
    let last = first + 6000;
    let waits = waiting(&keeper, &id).unwrap();
    assert_eq!((waits.reason, waits.until), (Reason::Limit, Some(back)));
    assert!(waits.provider_named);
    assert_eq!((waits.since, waits.at), (first, last));
    let held = log(&keeper, &id);
    assert!(held.runs.is_empty() && held.active.is_empty(), "{held:?}");
    assert_eq!((held.fired, sent(&world)), (0, 0));
    assert!(world.events_of(ON_RUN_FN).is_empty());
    let changes = world.events_of(ON_SCHEDULE_CHANGED_FN);
    let said = changes.iter().filter(|change| change["change"] == "waits");
    assert_eq!(said.count(), 7);

    // The limit is back long before its time.
    lifted(&world);
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    a_while().await;
    assert_eq!(sent(&world), 1);
    assert_eq!(prompt_of(&world.calls_of(SEND)[0].payload), "Look");
    let log = log(&keeper, &id);
    assert_eq!(
        (log.fired, log.totals.skipped, log.totals.missed),
        (1, 6, 0)
    );
    assert_eq!(log.waiting, None);
    let ran = &with_status(&log, RunStatus::Ok)[0];
    assert_eq!((ran.scheduled_at, ran.late), (Some(last), false));
    let others = &with_status(&log, RunStatus::Skipped)[..];
    assert_eq!(others.len(), 1, "one line for all of them");
    assert_eq!(others[0].waited_for, Some(Reason::Limit));
    assert_eq!(
        (others[0].count, others[0].until),
        (Some(6), Some(last - 1000))
    );
    let told = world.events_of(ON_RUN_FN);
    assert_eq!(told[0]["run"]["waited_for"], "limit");
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_harness_that_knows_no_limits_and_a_function_wait_for_nothing() {
    let world = with_limits(no_limit());
    lock(&world.targets).remove(LIMITS);
    let keeper = start(&world).await;
    let (_, expression) = seconds(1).await;
    let id = create(&keeper, waking(&expression)).await;
    until("it is sent", || sent(&world) == 1).await;
    assert_eq!(waiting(&keeper, &id), None);

    says(&world, used_up(in_an_hour()));
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let asked = world.calls_of(LIMITS).len();
    let (_, expression) = seconds(1).await;
    create(&keeper, wanted(&expression)).await;
    until("it is called", || world.calls_of(SYNC).len() == 1).await;
    assert_eq!(world.calls_of(LIMITS).len(), asked, "nobody is asked");
    // The one name that is asked.
    let calls = lock(&world.calls).clone();
    let other = calls
        .iter()
        .find(|it| it.function_id.contains("limits") && it.function_id != LIMITS);
    assert!(other.is_none(), "{other:?}");
    keeper.shutdown();
}

/// Also a quiet one, and one whose runs have a chat each.
#[tokio::test(flavor = "multi_thread")]
async fn it_waits_whatever_its_runs_are() {
    let world = with_limits(used_up(in_an_hour()));
    for more in [json!({ "quiet": true }), json!({ "each_run": "new_chat" })] {
        let target = starts(more);
        let more = Wanted {
            target,
            ..Wanted::default()
        };
        let (keeper, _, _) = one_that_waits(&world, more).await;
        assert_eq!(sent(&world), 0);
        assert!(
            world.events_of(ON_RUN_FN).is_empty(),
            "the wait is no finding"
        );
        keeper.shutdown();
        *lock(&world.stored) = HashMap::new();
    }
}

/// Whatever the schedule does about what it missed.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_the_wait_and_the_one_run_it_owes() {
    for (missed, waits, written_off) in [(Missed::RunOnce, 5, 0), (Missed::Skip, 2, 3)] {
        let back = in_an_hour();
        let world = with_limits(used_up(back));
        let keeper = start(&world).await;
        let (first, expression) = seconds(5).await;
        let wanted = Wanted {
            missed: Some(missed),
            ..waking(&expression)
        };
        let id = create(&keeper, wanted).await;
        passed(&keeper, &id, 2).await;
        keeper.kill();
        // The harness comes back later than this worker.
        lock(&world.targets).remove(LIMITS);
        let _ = sleep_until(Utc::now, instant(first + 5000)).await;
        let keeper = start(&world).await;
        until("the rest is dealt with", || {
            log(&keeper, &id).last_scheduled_at == Some(first + 4000)
        })
        .await;
        a_while().await;
        assert_eq!(sent(&world), 0, "{missed:?}: its time stands");
        let held = waiting(&keeper, &id).unwrap();
        assert_eq!((held.until, held.passed), (Some(back), waits));
        assert_eq!(log(&keeper, &id).totals.missed, written_off);
        lifted(&world);
        until("it ran", || log(&keeper, &id).totals.ok == 1).await;
        a_while().await;
        let log = log(&keeper, &id);
        assert_eq!((sent(&world), log.fired), (1, 1), "{missed:?}");
        assert_eq!(log.totals.skipped, waits - 1);
        keeper.shutdown();
    }
}

/// Prevents: the run after a wait made twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_crash_between_the_claim_and_the_call_interrupts_the_run_it_owes() {
    let world = with_limits(used_up(in_an_hour()));
    let (keeper, id, at) = one_that_waits(&world, Wanted::default()).await;
    let dead = keeper.dead.clone();
    let killed: Hook = Arc::new(move |event: &Value| {
        if event["run"]["status"] == "running" {
            dead.store(true, Ordering::SeqCst);
        }
    });
    *lock(&world.on_event) = Some(killed);
    lifted(&world);
    until("it was claimed", || keeper.dead.load(Ordering::SeqCst)).await;
    *lock(&world.on_event) = None;
    keeper.kill();
    assert_eq!(sent(&world), 0, "nothing was called yet");
    // The claim and the end of the wait are one write, and on the disk.
    let stored = world.on_disk(&runs_of(&id), &id);
    assert!(stored.get("waiting").is_none(), "{stored}");
    assert_eq!(stored["active"][0]["scheduled_at"], json!(at));

    let keeper = start(&world).await;
    until("it is interrupted", || {
        log(&keeper, &id).totals.interrupted == 1
    })
    .await;
    a_while().await;
    assert_eq!(sent(&world), 0, "and is not made again");
    assert_eq!(waiting(&keeper, &id), None);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_ends_the_wait_and_nothing_is_owed_afterwards() {
    let world = with_limits(used_up(in_an_hour()));
    let (keeper, id, at) = one_that_waits(&world, Wanted::default()).await;
    let paused = keeper.pause(&id).await.ok().unwrap();
    assert_eq!(paused.kept.waiting(), None);
    let log_of = log(&keeper, &id);
    assert_eq!((&log_of.waiting, log_of.totals.skipped), (&None, 1));
    assert_eq!(log_of.runs[0].scheduled_at, Some(at));
    assert_eq!(log_of.runs[0].waited_for, Some(Reason::Limit));
    keeper.resume(&id, None).await.ok().unwrap();
    lifted(&world);
    a_while().await;
    assert_eq!(sent(&world), 0);
    let (next, _) = keeper.entry(&id).unwrap().ahead(Utc::now());
    assert_eq!(next, Some(at + 86_400_000));
    keeper.shutdown();
}

/// A change of the times keeps the run, one of the model looks at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_keeps_the_run_and_looks_again_with_what_is_set_now() {
    let world = with_limits(used_up(in_an_hour()));
    let (keeper, id, at) = one_that_waits(&world, Wanted::default()).await;
    let times = Wanted {
        expression: Some(HOURLY.to_string()),
        ..Wanted::default()
    };
    keeper.update(&id, None, times).await.ok().unwrap();
    a_while().await;
    let held = waiting(&keeper, &id).unwrap();
    assert_eq!((held.at, sent(&world)), (at, 0));
    let model = Wanted {
        target: starts(json!({ "model": "acme::large" })),
        ..Wanted::default()
    };
    keeper.update(&id, None, model).await.ok().unwrap();
    until("it asks about the new one", || {
        let asked = world.calls_of(LIMITS);
        asked.last().unwrap().payload["model"] == "large"
    })
    .await;
    lifted(&world);
    until("it is sent", || sent(&world) == 1).await;
    assert_eq!(world.calls_of(SEND)[0].payload["model"], "acme::large");
    assert_eq!(log(&keeper, &id).active[0].scheduled_at, Some(at));
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_end_that_passes_ends_the_wait_and_one_time_is_not_lost() {
    let world = with_limits(used_up(in_an_hour()));
    let soon = now_ms() + 120_000;
    let ends_soon = Wanted {
        expires_at: Some(Some(soon)),
        ..Wanted::default()
    };
    let (keeper, id, _) = one_that_waits(&world, ends_soon).await;
    let ended = Wanted {
        expires_at: Some(Some(now_ms() + 700)),
        ..Wanted::default()
    };
    keeper.update(&id, None, ended).await.ok().unwrap();
    assert!(waiting(&keeper, &id).is_some());
    until("the wait is over", || waiting(&keeper, &id).is_none()).await;
    lifted(&world);
    a_while().await;
    assert_eq!((sent(&world), log(&keeper, &id).totals.skipped), (0, 1));

    // The run it owes is one of those it may make, and its only one.
    says(&world, used_up(in_an_hour()));
    let at = (Utc::now() + TimeDelta::seconds(2)).timestamp();
    let once = instant(at * 1000).format("%-S %-M %-H %-d %-m * %Y");
    let one_time = Wanted {
        max_fires: Some(Some(1)),
        ..waking(&once.to_string())
    };
    let id = create(&keeper, one_time).await;
    passed(&keeper, &id, 1).await;
    assert_eq!(log(&keeper, &id).fired, 0);
    lifted(&world);
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    let log = log(&keeper, &id);
    assert_eq!((log.fired, log.runs.len()), (1, 1));
    assert_eq!(log.runs[0].scheduled_at, Some(at * 1000));
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_by_hand_asks_nothing_and_ends_the_wait_once_it_gets_through() {
    let world = with_limits(used_up(in_an_hour()));
    let (keeper, id, at) = one_that_waits(&world, Wanted::default()).await;
    ends(&world, "failed");
    keeper.run_now(&id, None).await.ok().unwrap();
    until("it failed", || log(&keeper, &id).totals.failed == 1).await;
    assert_eq!(log(&keeper, &id).runs[0].error.as_deref(), Some("limit"));
    assert_eq!(waiting(&keeper, &id).unwrap().at, at, "it waits on");

    ends(&world, "completed");
    keeper.run_now(&id, None).await.ok().unwrap();
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    let after = log(&keeper, &id);
    assert_eq!((&after.waiting, after.totals.skipped), (&None, 1));
    lifted(&world);
    a_while().await;
    assert_eq!((sent(&world), after.fired), (2, 0), "nothing is owed");
    keeper.shutdown();
}

/// The chat's own answer comes first.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_goes_into_a_chat_that_waits_before_it_carried_on() {
    let due_at = |due: i64| json!({ "ready": false, "reason": "limit", "until_ms": due });
    let world = with_limits(due_at(in_an_hour()));
    let target = starts(json!({ "session_id": "chat-7" }));
    let more = Wanted {
        target,
        ..Wanted::default()
    };
    let (keeper, id, at) = one_that_waits(&world, more).await;
    // Its harness puts it on another time.
    let due = now_ms() + 2000;
    says(&world, due_at(due));
    until("it knows", || {
        waiting(&keeper, &id).is_some_and(|waiting| waiting.until == Some(due))
    })
    .await;
    // Its time is past, and its harness has not started it yet.
    until("its time is past", || now_ms() > due).await;
    a_while().await;
    assert_eq!(sent(&world), 0);
    lifted(&world);
    until("it is sent", || sent(&world) == 1).await;
    let run = log(&keeper, &id).active[0].clone();
    assert_eq!(run.scheduled_at, Some(at));
    assert!(
        run.started_at.unwrap() >= due + 50,
        "a moment after: {run:?}"
    );
    keeper.shutdown();
}

/// At the time that was named and at one before it.
#[tokio::test(flavor = "multi_thread")]
async fn schedules_that_wait_for_the_same_limit_start_one_after_the_other() {
    for early in [false, true] {
        let world = with_limits(used_up(in_an_hour()));
        let keeper = start(&world).await;
        let (_, expression) = seconds(1).await;
        let mut ids = Vec::new();
        for _ in 0..3 {
            ids.push(create(&keeper, waking(&expression)).await);
        }
        for id in &ids {
            passed(&keeper, id, 1).await;
        }
        if early {
            lifted(&world);
        } else {
            let back = now_ms() + 3000;
            says(&world, used_up(back));
            until("they know", || {
                let heard = |id: &String| waiting(&keeper, id).unwrap().until == Some(back);
                ids.iter().all(heard)
            })
            .await;
        }
        until("all are sent", || sent(&world) == 3).await;
        // All came at the same time: then it goes by their ids.
        ids.sort();
        let chats: Vec<Value> = ids.iter().map(|id| json!(format!("cron-{id}"))).collect();
        let sends = world.calls_of(SEND);
        let went: Vec<Value> = sends
            .iter()
            .map(|it| it.payload["session_id"].clone())
            .collect();
        assert_eq!(went, chats, "early: {early}");
        if !early {
            let started = |id: &String| log(&keeper, id).active[0].started_at.unwrap();
            let started: Vec<i64> = ids.iter().map(started).collect();
            let apart = started.windows(2).all(|two| two[1] - two[0] >= 250);
            assert!(apart, "{started:?}");
        }
        keeper.shutdown();
    }
}

/// Nobody names a time, so each tries at a time of its own.
#[tokio::test(flavor = "multi_thread")]
async fn schedules_that_wait_without_a_time_start_one_after_the_other_too() {
    let world = with_limits(json!({ "ready": true, "met_at_ms": now_ms() }));
    let keeper = start(&world).await;
    let (_, expression) = seconds(1).await;
    let mut made = Vec::new();
    for prompt in ["One", "Two", "Three"] {
        let wanted = Wanted {
            target: starts(json!({ "session_id": "c", "prompt": prompt })),
            ..waking(&expression)
        };
        made.push((create(&keeper, wanted).await, prompt));
    }
    for (id, _) in &made {
        passed(&keeper, id, 1).await;
        assert!(!waiting(&keeper, id).unwrap().provider_named);
    }
    lifted(&world);
    until("all are sent", || sent(&world) == 3).await;
    // All came at the same time: then it goes by their ids.
    made.sort_by(|(one, _), (two, _)| one.cmp(two));
    let sends = world.calls_of(SEND);
    let went: Vec<&str> = sends.iter().map(|it| prompt_of(&it.payload)).collect();
    let prompts: Vec<&str> = made.iter().map(|(_, prompt)| *prompt).collect();
    assert_eq!(went, prompts);
    let started = |(id, _): &(String, &str)| {
        let log = log(&keeper, id);
        log.active[0].started_at.unwrap()
    };
    let started: Vec<i64> = made.iter().map(started).collect();
    // Back early, they are found at different looks: one look apart at least.
    let apart = started.windows(2).all(|two| two[1] - two[0] >= 100);
    assert!(apart, "{started:?}");
    keeper.shutdown();
}

/// While the run it owed is in progress, the next wait keeps up with the limit.
#[tokio::test(flavor = "multi_thread")]
async fn a_wait_behind_the_run_it_owed_hears_of_a_new_time() {
    let (back, later) = (in_an_hour(), in_an_hour() + 60_000);
    let world = with_limits(used_up(back));
    ends(&world, "working");
    let keeper = start(&world).await;
    let (_, expression) = seconds(9).await;
    let queued = Wanted {
        overlap: Some(Overlap::Queue),
        ..waking(&expression)
    };
    let id = create(&keeper, queued).await;
    passed(&keeper, &id, 1).await;
    lifted(&world);
    until("the run it owes is sent", || sent(&world) == 1).await;
    says(&world, used_up(back));
    until("the next ones wait", || waiting(&keeper, &id).is_some()).await;
    says(&world, used_up(later));
    until("the new time is known", || {
        waiting(&keeper, &id).unwrap().until == Some(later)
    })
    .await;
    let log = log(&keeper, &id);
    assert_eq!((log.active.len(), sent(&world)), (1, 1));
    keeper.shutdown();
}

/// The harness carries the run on, and the fires meanwhile make one more.
#[tokio::test(flavor = "multi_thread")]
async fn fires_behind_a_run_at_its_limit_are_owed_one_run() {
    let world = with_limits(no_limit());
    let keeper = start(&world).await;
    let (first, expression) = seconds(5).await;
    let queued = Wanted {
        overlap: Some(Overlap::Queue),
        ..waking(&expression)
    };
    let id = create(&keeper, queued).await;
    until("the first is sent", || sent(&world) == 1).await;
    let back = in_an_hour();
    says(&world, used_up(back));
    let at_its_limit = json!({
        "status": "failed", "turn_id": "t-1", "observing": true, "result_error": "limit",
        "waiting_for_limit": { "until_ms": back, "provider_named": true },
    });
    world.serves(STATUS, Duration::ZERO, Ok(at_its_limit));
    passed(&keeper, &id, 4).await;
    a_while().await;
    let held = log(&keeper, &id);
    assert_eq!((held.active.len(), held.runs.len()), (1, 0), "{held:?}");

    ends(&world, "completed");
    lifted(&world);
    until("the first ends well", || log(&keeper, &id).totals.ok == 1).await;
    until("one more", || log(&keeper, &id).totals.ok == 2).await;
    a_while().await;
    let log = log(&keeper, &id);
    assert_eq!((sent(&world), log.fired, log.totals.skipped), (2, 2, 3));
    assert_eq!(
        log.latest.as_ref().unwrap().scheduled_at,
        Some(first + 4000)
    );
    never_twice(&world, &log);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_schedule_waits_for_nothing() {
    let world = with_limits(used_up(in_an_hour()));
    let (keeper, id, _) = one_that_waits(&world, Wanted::default()).await;
    let entry = keeper.entry(&id).unwrap();
    keeper.delete(&id).await.ok().unwrap();
    assert!(lock(&entry.waits).task.is_none(), "its clock is gone");
    lifted(&world);
    a_while().await;
    assert_eq!(sent(&world), 0);
    keeper.shutdown();
}

/// A schedule whose run waits: its provider does not answer.
async fn one_whose_run_waits(world: &Arc<World>) -> (Worker, String, String) {
    let keeper = start(world).await;
    let (_, expression) = seconds(1).await;
    let id = create(&keeper, waking(&expression)).await;
    until("it is sent", || sent(world) == 1).await;
    let away = json!({
        "status": "failed", "turn_id": "t-1", "result_error": "no answer",
        "waiting_for_provider": {
            "reason": "provider_away", "since_ms": 1, "until_ms": in_an_hour(), "tries": 0,
        },
    });
    world.serves(STATUS, Duration::ZERO, Ok(away));
    until("it is known that it waits", || {
        carried(&keeper, &id).is_some()
    })
    .await;
    let run = carried(&keeper, &id).unwrap().0.clone();
    (keeper, id, run)
}

fn carried(keeper: &Arc<Keeper>, id: &str) -> Option<Arc<(String, crate::fire::Carried)>> {
    keeper.get(id).ok().unwrap().carried
}

fn told_that_it_waits(world: &World) -> usize {
    let events = world.events_of(ON_SCHEDULE_CHANGED_FN);
    events.iter().filter(|it| it["change"] == "waits").count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_whose_provider_is_away_is_tried_again_by_hand_without_a_second_prompt() {
    let world = with_limits(no_limit());
    let (keeper, id, run) = one_whose_run_waits(&world).await;
    until("it is told", || told_that_it_waits(&world) == 1).await;
    // An agent's own run asks the harness for its leave, and a retry does not.
    let refusal = keeper
        .run_now(&id, Some(grant("mine")))
        .await
        .err()
        .unwrap();
    assert_eq!(refusal.code, codes::ALREADY_RUNNING);
    assert!(world.calls_of("harness::retry").is_empty());

    // The harness refuses: nothing changes, and it says why.
    let busy = Err(("harness/rejected", "busy"));
    world.serves("harness::retry", Duration::ZERO, busy);
    let refusal = keeper.run_now(&id, None).await.err().unwrap();
    assert_eq!(refusal.code, codes::ALREADY_RUNNING);
    assert!(refusal.message.contains("busy"), "{}", refusal.message);

    world.serves(
        "harness::retry",
        Duration::ZERO,
        Ok(json!({ "turn_id": "t-2" })),
    );
    let started = keeper.run_now(&id, None).await.ok().unwrap();
    assert_eq!(started.run.id, run, "the same run");
    let retried = world.calls_of("harness::retry");
    assert_eq!(
        retried[1].payload,
        json!({ "session_id": format!("cron-{id}") })
    );

    ends(&world, "completed");
    until("it ends well", || log(&keeper, &id).totals.ok == 1).await;
    assert!(carried(&keeper, &id).is_none());
    until("that is told too", || told_that_it_waits(&world) == 2).await;
    assert_eq!(sent(&world), 1);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_and_a_deletion_end_the_wait_of_the_run_on_its_way() {
    const DONT_WAIT: &str = "harness::usage-limits::dont-wait";
    for deleted in [false, true] {
        let world = with_limits(no_limit());
        world.serves(DONT_WAIT, Duration::ZERO, Ok(Value::Null));
        let (keeper, id, _) = one_whose_run_waits(&world).await;
        match deleted {
            true => keeper.delete(&id).await.ok().unwrap(),
            false => drop(keeper.pause(&id).await.ok().unwrap()),
        }
        until("the harness hears of it", || {
            !world.calls_of(DONT_WAIT).is_empty()
        })
        .await;
        let asked = &world.calls_of(DONT_WAIT)[0].payload;
        assert_eq!(
            asked,
            &json!({ "session_id": format!("cron-{id}"), "by": "send" })
        );
        if !deleted {
            // The wait is over without another turn.
            ends(&world, "failed");
            until("it failed", || log(&keeper, &id).totals.failed == 1).await;
        }
        keeper.shutdown();
    }
}

/// Paused and resumed while its agent works, the schedule is one that waits.
#[tokio::test(flavor = "multi_thread")]
async fn a_resume_has_the_run_in_progress_carried_on_again() {
    let world = with_limits(no_limit());
    let working = json!({ "status": "running", "turn_id": "t-1" });
    world.serves(STATUS, Duration::ZERO, Ok(working));
    let keeper = start(&world).await;
    let (_, expression) = seconds(1).await;
    let id = create(&keeper, waking(&expression)).await;
    until("it is sent", || sent(&world) == 1).await;
    keeper.pause(&id).await.ok().unwrap();
    keeper.resume(&id, None).await.ok().unwrap();
    let away = json!({
        "status": "failed", "turn_id": "t-1", "result_error": "no answer",
        "waiting_for_provider": { "reason": "provider_away", "until_ms": in_an_hour() },
    });
    world.serves(STATUS, Duration::ZERO, Ok(away));
    until("it waits", || carried(&keeper, &id).is_some()).await;
    a_while().await;
    let ended = world.calls_of("harness::usage-limits::dont-wait");
    assert!(ended.is_empty(), "{ended:?}");
    keeper.shutdown();
}

/// The provider goes away only after the pause, or this worker started anew
/// while the run waited: the harness hears of it all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_holds_for_a_wait_nobody_knew_of() {
    const DONT_WAIT: &str = "harness::usage-limits::dont-wait";
    let world = with_limits(no_limit());
    world.serves(DONT_WAIT, Duration::ZERO, Ok(Value::Null));
    let working = json!({ "status": "running", "turn_id": "t-1" });
    world.serves(STATUS, Duration::ZERO, Ok(working));
    let keeper = start(&world).await;
    let (_, expression) = seconds(1).await;
    let id = create(&keeper, waking(&expression)).await;
    until("it is sent", || sent(&world) == 1).await;
    keeper.pause(&id).await.ok().unwrap();
    assert!(world.calls_of(DONT_WAIT).is_empty(), "nothing waits yet");
    let away = json!({
        "status": "failed", "turn_id": "t-1", "result_error": "no answer",
        "waiting_for_provider": { "reason": "signed_out", "until_ms": in_an_hour() },
    });
    world.serves(STATUS, Duration::ZERO, Ok(away));
    until("the harness hears of it", || {
        world.calls_of(DONT_WAIT).len() == 1
    })
    .await;
    keeper.resume(&id, None).await.ok().unwrap();
    keeper.shutdown();

    let keeper = start(&world).await;
    until("the run is cut off", || {
        log(&keeper, &id).totals.interrupted == 1
    })
    .await;
    keeper.pause(&id).await.ok().unwrap();
    until("the harness hears of it again", || {
        world.calls_of(DONT_WAIT).len() == 2
    })
    .await;
    keeper.shutdown();
}

/// These answers, one after the other, and the last one from then on.
fn says_in_turn(world: &World, delay: Duration, answers: Vec<Value>) {
    let nth = AtomicUsize::new(0);
    let answer = move |_| {
        let nth = nth.fetch_add(1, Ordering::SeqCst).min(answers.len() - 1);
        (delay, Ok(answers[nth].clone()))
    };
    world.serves_with(LIMITS, Arc::new(answer));
}

/// Prevents: the limit of the model it had, or no question about the one it has
/// now, when somebody changes it while the harness answers.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_about_another_target_counts_for_nothing() {
    let world = with_limits(no_limit());
    let keeper = start(&world).await;
    let id = create(&keeper, waking(HOURLY)).await;
    let entry = keeper.entry(&id).ok().unwrap();
    let used = || used_up(in_an_hour());
    let answers = vec![used(), used(), no_limit()];
    says_in_turn(&world, Duration::from_millis(800), answers);
    assert!(keeper.held_back(&entry).await.is_some(), "it is used up");
    let change = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let large = Wanted {
            target: starts(json!({ "model": "acme::large" })),
            ..Wanted::default()
        };
        keeper.update(&id, None, large).await.ok().unwrap();
    };
    let (held, ()) = tokio::join!(keeper.held_back(&entry), change);
    assert!(held.is_none(), "the other one is not");
    keeper.shutdown();
}

/// Prevents: a run owed from before a pause, when its end could not be written
/// at the pause, nor at the resume, nor before the worker stopped.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_ends_the_wait_also_when_only_the_schedule_could_be_written() {
    for (restarted, other_times) in [(false, false), (true, false), (true, true)] {
        let world = with_limits(used_up(in_an_hour()));
        let (mut keeper, id, _) = one_that_waits(&world, Wanted::default()).await;
        world.refuses_runs.store(true, Ordering::SeqCst);
        keeper.pause(&id).await.ok().unwrap();
        let on = Wanted {
            enabled: Some(true),
            expression: other_times.then(|| HOURLY.to_string()),
            ..Wanted::default()
        };
        keeper.update(&id, None, on).await.ok().unwrap();
        let stored = || !world.record(&runs_of(&id), &id)["waiting"].is_null();
        assert!(stored(), "State still has it");
        assert_eq!(waiting(&keeper, &id), None, "and it counts no more");
        if restarted {
            keeper.kill();
            keeper = start(&world).await;
        }
        lifted(&world);
        world.refuses_runs.store(false, Ordering::SeqCst);
        until("that is written down", || !stored()).await;
        a_while().await;
        assert_eq!((sent(&world), log(&keeper, &id).totals.skipped), (0, 1));
        keeper.shutdown();
    }
}

/// Prevents: the run a schedule owes lost to a new name, after a change of its
/// times whose answer was lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_after_one_whose_answer_was_lost_is_no_pause() {
    let world = with_limits(used_up(in_an_hour()));
    let (keeper, id, at) = one_that_waits(&world, Wanted::default()).await;
    *lock(&world.state) = StateIs::MuteToWrites;
    let times = Wanted {
        expression: Some(HOURLY.to_string()),
        ..Wanted::default()
    };
    assert!(keeper.update(&id, None, times).await.is_err());
    *lock(&world.state) = StateIs::Up;
    until("the new times are known", || {
        keeper.get(&id).ok().unwrap().definition.expression == HOURLY
    })
    .await;
    let name = Wanted {
        name: Some("Other".to_string()),
        ..Wanted::default()
    };
    keeper.update(&id, None, name).await.ok().unwrap();
    a_while().await;
    assert_eq!(waiting(&keeper, &id).map(|waiting| waiting.at), Some(at));
    lifted(&world);
    until("the run it owes is made", || sent(&world) == 1).await;
    keeper.shutdown();
}

/// A new chat starts on the model its profile names by now, not on the one the
/// chat before it met its limit with.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_chat_goes_by_the_model_its_profile_names_now() {
    let world = with_limits(no_limit());
    let keeper = start(&world).await;
    let own = json!({ "model": null, "profile": "ops", "each_run": "new_chat" });
    let by_profile = Wanted {
        target: starts(own),
        ..wanted(HOURLY)
    };
    let id = create(&keeper, by_profile).await;
    keeper.run_now(&id, None).await.ok().unwrap();
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    let chat = log(&keeper, &id).latest.clone().unwrap().session_id;
    let entry = keeper.entry(&id).ok().unwrap();
    let used = || used_up(in_an_hour());
    for (model, waits) in [("acme::small", true), ("acme::large", false)] {
        let listed = json!({ "agents": [{ "id": "ops", "model": model }] });
        world.serves("directory::agents::list", Duration::ZERO, Ok(listed));
        // First what the last chat met, then what the profile's model does.
        let next = if waits { used() } else { no_limit() };
        says_in_turn(&world, Duration::ZERO, vec![used(), next]);
        assert_eq!(keeper.held_back(&entry).await.is_some(), waits, "{model}");
        let asked = world.calls_of(LIMITS).pop().unwrap().payload;
        assert_eq!(asked["session_id"], json!(chat));
        assert_eq!(format!("acme::{}", asked["model"].as_str().unwrap()), model);
    }
    // Nobody says which it is: what is known counts.
    world.serves("directory::agents::list", Duration::ZERO, Err(("gone", "")));
    says(&world, used());
    assert!(keeper.held_back(&entry).await.is_some());
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn when_free_a_newer_fire_replaces_a_run_waiting_for_an_answer() {
    for overlap in [Overlap::Queue, Overlap::Skip] {
        let world = with_limits(no_limit());
        let busy = json!({"accepted":false, "busy":true, "open_asks":1});
        world.serves(SEND, Duration::ZERO, Ok(busy));
        let keeper = start(&world).await;
        let (_, expression) = seconds(1).await;
        let id = create(
            &keeper,
            Wanted {
                overlap: Some(overlap),
                ..waking(&expression)
            },
        )
        .await;
        let manual = keeper.run_now(&id, None).await.ok().unwrap().run.id;
        until("the run by hand waits", || {
            carried(&keeper, &id)
                .is_some_and(|wait| wait.0 == manual && wait.1.reason == Reason::Answer)
        })
        .await;
        assert_eq!(
            code(keeper.run_now(&id, None).await),
            codes::ALREADY_RUNNING
        );
        assert!(world.calls_of("harness::retry").is_empty());
        until("the fire is accounted for", || {
            let log = log(&keeper, &id);
            match overlap {
                Overlap::Queue => {
                    log.totals.failed == 1
                        && carried(&keeper, &id).is_some_and(|wait| wait.0 != manual)
                }
                Overlap::Skip => log.totals.skipped == 1,
            }
        })
        .await;
        let log = log(&keeper, &id);
        match overlap {
            Overlap::Queue => {
                let failed = with_status(&log, RunStatus::Failed);
                assert_eq!(failed[0].id, manual);
                assert_eq!(
                    failed[0].error.as_deref(),
                    Some("a newer run took its place")
                );
            }
            Overlap::Skip => assert_eq!(carried(&keeper, &id).unwrap().0, manual),
        }
        assert_eq!(log.active.len(), 1);
        assert!(world.calls_of("harness::unqueue").is_empty());
        keeper.shutdown();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn when_free_sees_a_newer_fire_already_waiting_for_its_model() {
    let world = with_limits(used_up(in_an_hour()));
    let queued = Wanted {
        overlap: Some(Overlap::Queue),
        ..Wanted::default()
    };
    let (keeper, id, at) = one_that_waits(&world, queued).await;
    let entry = keeper.entry(&id).ok().unwrap();
    let started = entry.definition();
    assert_eq!(
        entry.newer(&started, at - 1, true),
        Some("a newer run took its place")
    );
    assert_eq!(entry.newer(&started, at, true), None);
    assert_eq!(entry.newer(&started, at - 1, false), None);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn when_free_stops_only_for_changes_since_the_run_started() {
    let world = with_limits(no_limit());
    let keeper = start(&world).await;
    let mut runs = Vec::new();
    for change in ["deleted", "paused", "changed", "already paused"] {
        let wanted = Wanted {
            enabled: Some(change != "already paused"),
            ..waking(HOURLY)
        };
        let id = create(&keeper, wanted).await;
        let open = usize::from(change != "changed");
        world.serves(
            SEND,
            Duration::ZERO,
            Ok(json!({"accepted":false,"busy":true,"open_asks":open})),
        );
        let entry = keeper.entry(&id).ok().unwrap();
        let started = entry.definition();
        keeper.run_now(&id, None).await.ok().unwrap();
        until("the first try", || sent(&world) > runs.len()).await;
        match change {
            "deleted" => keeper.delete(&id).await.ok().unwrap(),
            "paused" => drop(keeper.pause(&id).await.ok().unwrap()),
            "changed" => {
                let rename = Wanted {
                    name: Some("Other".into()),
                    ..Wanted::default()
                };
                keeper.update(&id, None, rename).await.ok().unwrap();
            }
            _ => (),
        }
        let why = (change != "already paused")
            .then(|| format!("the schedule was {change} before its message was sent"));
        assert_eq!(entry.newer(&started, now_ms(), false), why.as_deref());
        runs.push((id, why));
    }
    world.serves(
        SEND,
        Duration::ZERO,
        Ok(json!({"accepted":true,"turn_id":"t-1"})),
    );
    for (id, why) in runs {
        let status = if why.is_some() { "failed" } else { "ok" };
        until("the run ended", || {
            world
                .events_of(ON_RUN_FN)
                .iter()
                .any(|event| event["schedule_id"] == id && event["run"]["status"] == status)
        })
        .await;
        if why.is_some() && keeper.get(&id).is_ok() {
            assert_eq!(log(&keeper, &id).latest.as_ref().unwrap().error, why);
        }
    }
    assert_eq!(sent(&world), 5);
    assert!(world.calls_of("harness::unqueue").is_empty());
    keeper.shutdown();
}
