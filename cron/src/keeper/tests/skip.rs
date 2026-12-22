//! One fire that somebody asked to skip.

use super::*;

/// A time that comes in a moment, and the expression that fires then, once a
/// day.
fn in_a_moment(left: TimeDelta) -> (i64, String) {
    let at = DateTime::from_timestamp((Utc::now() + left).timestamp(), 0).unwrap();
    (
        at.timestamp_millis(),
        at.format("%-S %-M %-H * * *").to_string(),
    )
}

fn ask(at: i64) -> Ask {
    Ask {
        at,
        undo: false,
        by: Asker {
            name: Some("Acme app".to_string()),
            session_id: None,
        },
    }
}

fn undo(at: i64) -> Ask {
    Ask {
        undo: true,
        ..ask(at)
    }
}

async fn skip(keeper: &Arc<Keeper>, id: &str, at: i64) -> Outcomes<Kept> {
    keeper
        .skip_fire(id, &ask(at))
        .await
        .map(|written| written.kept)
}

async fn gone_by(at: i64) {
    let _ = sleep_until(instant(at + 400)).await;
}

/// The rows of the history for the fire at `at`.
fn rows_of(log: &Log, at: i64) -> Vec<Run> {
    let runs = log.active.iter().chain(&log.runs);
    runs.filter(|run| run.scheduled_at == Some(at))
        .cloned()
        .collect()
}

/// It is written down once, as skipped by who asked, and nothing was called.
fn was_skipped(world: &World, log: &Log, at: i64) {
    let rows = rows_of(log, at);
    assert_eq!(rows.len(), 1, "{log:?}");
    assert_eq!(rows[0].status, RunStatus::Skipped);
    assert_eq!(rows[0].skipped_by.as_ref(), Some(&ask(at).by));
    assert_eq!((log.totals.skipped, log.totals.missed), (1, 0));
    assert_eq!((log.fired, &log.skip), (0, &None));
    assert!(world.calls_of(SYNC).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skipped_time_calls_nothing_and_spends_no_grant() {
    let world = with_harness("ok", None);
    let keeper = start(&world).await;
    let (at, expression) = in_a_moment(TimeDelta::seconds(2));
    let id = create(&keeper, by_an_agent(&expression)).await;
    let before = keeper.get(&id).unwrap().definition.revision;
    let kept = skip(&keeper, &id, at).await.ok().unwrap();
    assert_eq!(kept.skipped_at(Utc::now()), Some(at));
    assert_eq!(
        kept.definition.revision, before,
        "no change to the schedule"
    );
    // Asked again, or undone twice, it is as it was asked.
    skip(&keeper, &id, at).await.ok().unwrap();
    let changes = world.events_of(ON_SCHEDULE_CHANGED_FN);
    let day = 86_400_000;
    assert_eq!(
        changes[2..],
        [json!({
            "change": "skipped", "id": id, "revision": 1, "enabled": true,
            "next_at": at + day, "skipped_at": at,
        })]
    );
    gone_by(at).await;
    was_skipped(&world, &log(&keeper, &id), at);
    assert!(world.calls_of(crate::fire::HARNESS_FIRE_FN).is_empty());
    assert!(released(&world).is_empty());
    let run_id = log(&keeper, &id).runs[0].id.clone();
    assert_eq!(
        world.events_of(ON_RUN_FN),
        [json!({
            "schedule_id": id,
            "run": {
                "id": run_id, "status": "skipped", "scheduled_at": at, "on_request": true,
            },
        })]
    );
    assert_eq!(keeper.get(&id).unwrap().skipped_at(Utc::now()), None);
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skip_can_be_undone_until_its_time_comes() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let (at, expression) = in_a_moment(TimeDelta::seconds(2));
    let id = create(&keeper, wanted(&expression)).await;
    // What is not skipped is not skipped after it either.
    keeper.skip_fire(&id, &undo(at)).await.ok().unwrap();
    skip(&keeper, &id, at).await.ok().unwrap();
    let other = keeper.skip_fire(&id, &undo(at + 86_400_000)).await;
    assert_eq!(code(other), codes::INVALID_SKIP);
    let undone = keeper.skip_fire(&id, &undo(at)).await.ok().unwrap();
    assert_eq!(undone.kept.skipped_at(Utc::now()), None);
    let said = world.events_of(ON_SCHEDULE_CHANGED_FN).pop().unwrap();
    assert_eq!(said["change"], "unskipped");
    assert_eq!(
        (&said["next_at"], said.get("skipped_at")),
        (&json!(at), None)
    );
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    assert_eq!(log(&keeper, &id).runs[0].scheduled_at, Some(at));
    for late in [ask(at), undo(at)] {
        assert_eq!(code(keeper.skip_fire(&id, &late).await), codes::TOO_LATE);
    }
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_next_time_can_be_skipped() {
    let world = World::new();
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(HOURLY)).await;
    let hour = 3_600_000;
    let next = now_ms() - now_ms() % hour + hour;
    for (at, expected) in [
        (next + hour, codes::INVALID_SKIP),
        (next + 1000, codes::INVALID_SKIP),
        (next + 1, codes::INVALID_SKIP),
        (next - hour, codes::TOO_LATE),
        (0, codes::TOO_LATE),
    ] {
        assert_eq!(code(skip(&keeper, &id, at).await), expected, "{at}");
    }
    assert_eq!(
        code(skip(&keeper, "nope", next).await),
        codes::SCHEDULE_NOT_FOUND
    );
    keeper.pause(&id).await.ok().unwrap();
    assert_eq!(code(skip(&keeper, &id, next).await), codes::INVALID_SKIP);
    assert!(
        world.record(&runs_of(&id), &id).is_null(),
        "nothing was written"
    );
    keeper.resume(&id, None).await.ok().unwrap();
    skip(&keeper, &id, next).await.ok().unwrap();
    // One at a time: the one after it waits until this one is past.
    let another = skip(&keeper, &id, next + hour).await;
    assert_eq!(code(another), codes::INVALID_SKIP);

    // Pausing for a while does not bring it back, other times do.
    let skipped = |id: &str| keeper.get(id).unwrap().skipped_at(Utc::now());
    keeper.pause(&id).await.ok().unwrap();
    assert_eq!(skipped(&id), None, "paused, none is to come");
    keeper.resume(&id, None).await.ok().unwrap();
    assert_eq!(skipped(&id), Some(next));
    let change = |change: Wanted| keeper.update(&id, None, change);
    let name = Wanted {
        name: Some("Orders".to_string()),
        ..Wanted::default()
    };
    change(name).await.ok().unwrap();
    assert_eq!(skipped(&id), Some(next));
    for expression in ["0 0,30 * * * *", HOURLY] {
        let times = Wanted {
            expression: Some(expression.to_string()),
            ..Wanted::default()
        };
        change(times).await.ok().unwrap();
        assert_eq!(skipped(&id), None, "{expression}");
    }
    skip(&keeper, &id, next).await.ok().unwrap();
    let zone = Wanted {
        timezone: Some("Asia/Kolkata".to_string()),
        ..Wanted::default()
    };
    change(zone).await.ok().unwrap();
    assert_eq!(skipped(&id), None);

    tamper(&world, SCHEDULES, &id, |record| {
        record["colour"] = json!("red")
    });
    keeper.kill();
    let again = start(&world).await;
    let broken = skip(&again, &id, next).await;
    assert_eq!(code(broken), codes::BROKEN_SCHEDULE);
    again.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_the_skip_whether_or_not_the_time_passed() {
    for away in [false, true] {
        let world = World::new();
        world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
        let keeper = start(&world).await;
        let (at, expression) = in_a_moment(TimeDelta::seconds(2));
        let once = Wanted {
            missed: Some(Missed::RunOnce),
            ..wanted(&expression)
        };
        let id = create(&keeper, once).await;
        skip(&keeper, &id, at).await.ok().unwrap();
        keeper.kill();
        if away {
            gone_by(at).await;
        }
        let again = start(&world).await;
        until("it went by", || log(&again, &id).totals.skipped == 1).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        was_skipped(&world, &log(&again, &id), at);
        let told = world.events_of(ON_RUN_FN);
        assert_eq!(told.len(), 1, "{told:?}");
        again.shutdown();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_missed_around_a_skipped_time_is_made_up_for_without_it() {
    let hour = 3_600_000;
    let first = now_ms() - now_ms() % hour - 4 * hour;
    let skipping = Log {
        last_scheduled_at: Some(first - hour),
        skip: Some(Skip {
            at: first,
            id: "skipped".to_string(),
            times_revision: 1,
            by: ask(first).by,
        }),
        ..Log::default()
    };
    for missed in [Missed::Skip, Missed::RunOnce] {
        let world = World::new();
        world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
        let wanted = Wanted {
            missed: Some(missed),
            ..wanted(HOURLY)
        };
        let ago = TimeDelta::hours(6);
        let id = left_behind(&world, wanted, ago, Some(skipping.clone()));
        let keeper = start(&world).await;
        until("it made up", || {
            let totals = &log(&keeper, &id).totals;
            totals.ok + totals.missed >= 4
        })
        .await;
        let log = log(&keeper, &id);
        let rows = rows_of(&log, first);
        assert_eq!(rows.len(), 1, "{log:?}");
        assert!(rows[0].skipped_by.is_some());
        let (ran, not) = match missed {
            Missed::Skip => (0, 4),
            Missed::RunOnce => (1, 3),
        };
        assert_eq!((log.totals.ok, log.totals.missed), (ran, not), "{log:?}");
        assert_eq!(world.calls_of(SYNC).len() as u64, ran);
        keeper.shutdown();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skip_is_not_one_of_the_limited_runs() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let twice = Wanted {
        max_fires: Some(Some(2)),
        ..wanted("*/2 * * * * *")
    };
    let id = create(&keeper, twice).await;
    let next = loop {
        let next = keeper.entry(&id).unwrap().ahead(Utc::now()).0.unwrap();
        if next - now_ms() > 500 {
            break next;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let before = log(&keeper, &id).fired;
    assert!(before < 2);
    skip(&keeper, &id, next).await.ok().unwrap();
    until("both ran", || log(&keeper, &id).totals.ok == 2).await;
    let log = log(&keeper, &id);
    assert_eq!((log.fired, log.totals.skipped), (2, 1));
    assert_eq!(
        rows_of(&log, next).len(),
        1,
        "kept though it is a dense one"
    );
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skipped_time_during_a_run_is_skipped_for_who_asked() {
    for overlap in [Overlap::Skip, Overlap::Queue] {
        let world = World::new();
        world.serves(SYNC, Duration::from_secs(3), Ok(Value::Null));
        let keeper = start(&world).await;
        let (at, expression) = in_a_moment(TimeDelta::seconds(2));
        let wanted = Wanted {
            overlap: Some(overlap),
            ..wanted(&expression)
        };
        let id = create(&keeper, wanted).await;
        skip(&keeper, &id, at).await.ok().unwrap();
        keeper.run_now(&id, None).await.ok().unwrap();
        until("it went by", || log(&keeper, &id).totals.skipped == 1).await;
        let log = log(&keeper, &id);
        assert!(rows_of(&log, at)[0].skipped_by.is_some());
        let skips = world.events_of(ON_RUN_FN).into_iter();
        let skips: Vec<_> = skips.filter(|e| e["run"]["status"] == "skipped").collect();
        assert_eq!(skips.len(), 1, "{skips:?}");
        assert_eq!(skips[0]["run"]["on_request"], true);
        assert_eq!(world.calls_of(SYNC).len(), 1, "only the one by hand");
        keeper.shutdown();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_skip_state_did_not_answer_is_read_again_and_counts() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let (at, expression) = in_a_moment(TimeDelta::seconds(3));
    let id = create(&keeper, wanted(&expression)).await;
    world.state_is(StateIs::Mute);
    let refused = skip(&keeper, &id, at).await;
    assert_eq!(code(refused), codes::OUTCOME_UNKNOWN);
    // Its time comes with State away: it waits to be written, and is not
    // missed.
    world.state_is(StateIs::Away);
    gone_by(at).await;
    world.state_is(StateIs::Up);
    until("it went by", || log(&keeper, &id).totals.skipped == 1).await;
    was_skipped(&world, &log(&keeper, &id), at);
    keeper.shutdown();
}

/// Sixty schedules fire in the same second, and each is asked to skip it
/// around then, half of them through another worker on the same State, as
/// when one takes over from another. Who is told it is skipped never sees it
/// run, and who is told it is too late does.
#[tokio::test(flavor = "multi_thread")]
async fn a_skip_and_the_run_of_the_same_time_never_both_win() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let first = start(&world).await;
    let (at, expression) = in_a_moment(TimeDelta::seconds(4));
    let mut ids = Vec::new();
    for _ in 0..60 {
        ids.push(create(&first, wanted(&expression)).await);
    }
    let second = start(&world).await;
    assert!(now_ms() + 500 < at, "made in time");
    let asking = ids.iter().enumerate().map(|(n, id)| {
        let keeper = if n % 2 == 0 { &first } else { &second };
        let (keeper, id) = (keeper.keeper.clone(), id.clone());
        // From 30 ms before to 30 ms after.
        let ask_at = instant(at + n as i64 - 30);
        tokio::spawn(async move {
            let _ = sleep_until(ask_at).await;
            let told = skip(&keeper, &id, at).await;
            (id, told.map(|_| ()).map_err(|refusal| refusal.code))
        })
    });
    let asking: Vec<_> = asking.collect();
    let mut won = 0;
    let mut answers = Vec::new();
    for asked in asking {
        answers.push(asked.await.unwrap());
    }
    // Read in State: each worker knows only what it last wrote or read.
    until("every run ended", || {
        ids.iter().all(|id| {
            let stored = world.record(&runs_of(id), id);
            stored["active"] == json!([]) && stored["last_scheduled_at"] == json!(at)
        })
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let called: HashSet<String> = world
        .calls_of(SYNC)
        .into_iter()
        .filter_map(|call| call.trace_id)
        .collect();
    for (id, told) in answers {
        let stored = world.record(&runs_of(&id), &id);
        let log = read_log(&id, &stored).unwrap();
        let rows = rows_of(&log, at);
        assert_eq!(rows.len(), 1, "{log:?}");
        let skipped = rows[0].skipped_by.is_some();
        assert_eq!(rows[0].status.started(), !skipped);
        assert_eq!(called.contains(&rows[0].id), !skipped, "{log:?}");
        match told {
            Ok(()) => assert!(skipped, "told it was skipped, and it ran: {log:?}"),
            Err(refused) => {
                assert_eq!(refused, codes::TOO_LATE);
                assert!(!skipped);
            }
        }
        won += u32::from(skipped);
    }
    assert!(
        won > 5 && won < 55,
        "not much of a race: {won} of 60 skipped"
    );
    first.shutdown();
    second.shutdown();
}
