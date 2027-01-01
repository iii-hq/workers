//! What a clock, a lost answer, a second worker or an unlucky instant must
//! not break.

use super::*;

fn next_of(keeper: &Arc<Keeper>, id: &str) -> Option<i64> {
    keeper.entry(id).unwrap().ahead(Utc::now()).0
}

fn stored(world: &World, scope: &str, id: &str) -> Value {
    world.record(scope, id)
}

/// The expression of one time, `ms` from now, on the whole second.
fn once_in(ms: i64) -> String {
    let at = Utc::now() + TimeDelta::milliseconds(ms);
    at.format("%-S %-M %-H %-d %-m * %Y").to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_fire_runs_also_when_its_claims_answer_was_lost() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let last = Wanted {
        max_fires: Some(Some(1)),
        ..wanted(&once_in(2200))
    };
    let id = create(&keeper, last).await;
    world.state_is(StateIs::MuteToWrites);
    until("the claim is written", || {
        stored(&world, &runs_of(&id), &id)["active"][0]["id"].is_string()
    })
    .await;
    world.state_is(StateIs::Up);
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    assert_eq!(world.calls_of(SYNC).len(), 1);
    keeper.shutdown();
}

/// Prevents: the only time of a schedule being skipped for a run that somebody
/// asked for by hand.
#[tokio::test(flavor = "multi_thread")]
async fn a_single_time_comes_after_a_run_by_hand() {
    let world = World::new();
    world.serves(SYNC, Duration::from_secs(5), Ok(Value::Null));
    let keeper = start(&world).await;
    let at = Utc::now() + TimeDelta::milliseconds(4200);
    let request = json!({
        "name": "Call the customer back",
        "at": at.format("%Y-%m-%dT%H:%M:%S").to_string(),
        "target": { "function_id": SYNC },
    });
    let request = crate::manage::create_request(request).unwrap();
    let (wanted, _) = request.wanted(None, || None).unwrap();
    let id = create(&keeper, wanted).await;
    keeper.run_now(&id, None).await.unwrap();
    until("the one by hand ran", || log(&keeper, &id).totals.ok == 1).await;
    until("its time ran", || log(&keeper, &id).totals.ok == 2).await;
    let log = log(&keeper, &id);
    assert_eq!(
        (log.fired, log.totals.skipped, log.totals.missed),
        (1, 0, 0)
    );
    keeper.shutdown();
}

/// Prevents: one saved whose only time came while it waited for another to be
/// made.
#[tokio::test(flavor = "multi_thread")]
async fn a_time_that_passes_before_it_is_saved_is_refused() {
    let world = World::new();
    let keeper = start(&world).await;
    let another = keeper.membership.lock().await;
    let (refused, ()) = tokio::join!(
        keeper.create(None, wanted(&once_in(2200)), "test".to_string()),
        async {
            tokio::time::sleep(Duration::from_millis(2300)).await;
            drop(another);
        }
    );
    assert_eq!(code(refused), definition::codes::NO_FUTURE_FIRE);
    keeper.shutdown();
}

/// A machine that started with its clock ahead, and was put right.
#[tokio::test(flavor = "multi_thread")]
async fn a_clock_that_was_ahead_stops_nothing() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let ahead = now_ms() + 3 * 3_600_000;
    let ran_then = Log {
        last_scheduled_at: Some(ahead - ahead % 1000),
        ..Log::default()
    };
    let hours = TimeDelta::hours(5);
    let dealt_with = left_behind(&world, wanted(EVERY_SECOND), hours, Some(ran_then));
    let made_then = left_behind(&world, wanted(EVERY_SECOND), -TimeDelta::hours(3), None);
    let keeper = start(&world).await;
    for id in [&dealt_with, &made_then] {
        let next = next_of(&keeper, id).expect("a fire to come");
        assert!(next - now_ms() <= 1000, "in {} ms", next - now_ms());
        until("it runs", || log(&keeper, id).totals.ok >= 2).await;
    }
    keeper.shutdown();
}

/// A clock a few seconds off is put right all the time: no time runs twice
/// for that, and none is announced that will not run.
#[tokio::test(flavor = "multi_thread")]
async fn a_clock_a_little_ahead_waits_for_itself() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let cursor = (now_ms() / 1000 + 3) * 1000;
    let ran_then = Log {
        last_scheduled_at: Some(cursor),
        ..Log::default()
    };
    let hours = TimeDelta::hours(5);
    let dealt_with = left_behind(&world, wanted(EVERY_SECOND), hours, Some(ran_then));
    let made_then = left_behind(&world, wanted(EVERY_SECOND), -TimeDelta::seconds(3), None);
    let keeper = start(&world).await;
    assert_eq!(next_of(&keeper, &dealt_with), Some(cursor + 1000));
    assert!(next_of(&keeper, &made_then).unwrap() > now_ms() + 1000);
    for id in [&dealt_with, &made_then] {
        until("it runs", || log(&keeper, id).totals.ok >= 2).await;
    }
    let first = world.calls_of(SYNC).len();
    assert!(first >= 4);
    let log = log(&keeper, &dealt_with);
    assert!(log.last_scheduled_at.unwrap() > cursor);
    keeper.shutdown();
}

/// It ended days ago, and is given more: what passed in between is not made
/// up for.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_ended_and_is_given_more_starts_from_now() {
    let days = |days: i64| TimeDelta::days(days);
    let last = (Utc::now() - days(4)).timestamp_millis();
    let last = last - last.rem_euclid(3_600_000);
    let after_three = Wanted {
        max_fires: Some(Some(3)),
        missed: Some(Missed::RunOnce),
        ..wanted(HOURLY)
    };
    let until_then = Wanted {
        expires_at: Some(Some(last + 1)),
        missed: Some(Missed::RunOnce),
        ..wanted(HOURLY)
    };
    let more = Wanted {
        max_fires: Some(Some(10)),
        ..Wanted::default()
    };
    let no_end = Wanted {
        expires_at: Some(None),
        ..Wanted::default()
    };
    for (ended, extended) in [(after_three, more), (until_then, no_end)] {
        let world = World::new();
        world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
        let ran = Log {
            last_scheduled_at: Some(last),
            fired: 3,
            ..Log::default()
        };
        let id = left_behind(&world, ended, days(5), Some(ran));
        let keeper = start(&world).await;
        keeper.update(&id, None, extended).await.unwrap();
        assert!(next_of(&keeper, &id).is_some());
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(world.calls_of(SYNC).len(), 0);
        assert_eq!(log(&keeper, &id).totals.missed, 0);
        keeper.shutdown();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn run_once_after_the_end_is_missed() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let ended = (Utc::now() - TimeDelta::hours(72)).timestamp_millis();
    let until_then = Wanted {
        expires_at: Some(Some(ended)),
        missed: Some(Missed::RunOnce),
        ..wanted(HOURLY)
    };
    let id = left_behind(&world, until_then, TimeDelta::hours(80), None);
    let keeper = start(&world).await;
    until("what passed is written", || {
        log(&keeper, &id).totals.missed == 8
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(world.calls_of(SYNC).len(), 0);
    let told = world.events_of(ON_RUN_FN);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["run"]["status"], "missed");
    keeper.shutdown();
}

/// State is away while a run takes its time, and fires pass.
#[tokio::test(flavor = "multi_thread")]
async fn run_once_makes_up_for_what_passed_during_a_run() {
    let world = World::new();
    world.serves(SYNC, Duration::from_millis(9000), Ok(Value::Null));
    let keeper = start(&world).await;
    // Three times, the last two while the first one's run is in progress.
    if chrono::Timelike::second(&Utc::now()) > 50 {
        tokio::time::sleep(Duration::from_secs(12)).await;
    }
    let first = Utc::now() + TimeDelta::milliseconds(2000);
    let second = chrono::Timelike::second(&first);
    let times = format!(
        "{},{},{} {} {} * * *",
        second,
        second + 3,
        second + 4,
        chrono::Timelike::minute(&first),
        chrono::Timelike::hour(&first)
    );
    let made_up = Wanted {
        missed: Some(Missed::RunOnce),
        ..wanted(&times)
    };
    let id = create(&keeper, made_up).await;
    until("it runs", || world.calls_of(SYNC).len() == 1).await;
    world.state_is(StateIs::Away);
    tokio::time::sleep(Duration::from_millis(5000)).await;
    // Somebody finds State gone, and it is looked for again.
    let name = Wanted {
        name: Some("Sync".to_string()),
        ..Wanted::default()
    };
    let _ = keeper.update(&id, None, name).await;
    world.state_is(StateIs::Up);
    until("the run ends", || log(&keeper, &id).totals.ok == 1).await;
    until("one more, for both", || world.calls_of(SYNC).len() == 2).await;
    keeper.shutdown();
}

/// State takes long to keep a new schedule, and its first fire comes.
#[tokio::test(flavor = "multi_thread")]
async fn a_fire_that_comes_while_its_schedule_is_made_is_not_missed() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let at = (Utc::now() + TimeDelta::seconds(2)).timestamp();
    let hourly = instant(at * 1000).format("%-S %-M * * * *").to_string();
    let on_the_way = world.on_the_way.lock().await;
    let (making, asked) = (keeper.keeper.clone(), wanted(&hourly));
    let made = tokio::spawn(async move { making.create(None, asked, "Acme".into()).await });
    passed_by(at * 1000).await;
    drop(on_the_way);
    let id = made.await.unwrap().ok().unwrap().kept.definition.id.clone();
    until("it runs", || log(&keeper, &id).totals.ok == 1).await;
    assert_eq!(log(&keeper, &id).totals.missed, 0);
    assert_eq!(log(&keeper, &id).last_scheduled_at, Some(at * 1000));
    keeper.shutdown();
}

/// Changes that touch no time, made right at the fires.
#[tokio::test(flavor = "multi_thread")]
async fn a_rename_at_the_instant_of_a_fire_does_not_lose_it() {
    let stalls = Stalls::watch();
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let mut ids = Vec::new();
    for _ in 0..20 {
        ids.push(create(&keeper, wanted(EVERY_SECOND)).await);
    }
    for round in 0..8 {
        // The answer of the write comes at the second.
        let left = 997 - now_ms().rem_euclid(1000);
        tokio::time::sleep(Duration::from_millis(left.max(0) as u64)).await;
        let renames = ids.iter().map(|id| {
            let renamed = Wanted {
                name: Some(format!("Round {round}")),
                ..Wanted::default()
            };
            let (keeper, id) = (keeper.keeper.clone(), id.clone());
            tokio::spawn(async move { keeper.update(&id, None, renamed).await.map(|_| ()) })
        });
        for rename in renames.collect::<Vec<_>>() {
            rename.await.unwrap().unwrap();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let missed: u64 = ids.iter().map(|id| log(&keeper, id).totals.missed).sum();
    assert!(missed == 0 || stalls.held(), "{missed} missed");
    keeper.shutdown();
}

/// State, killed, comes back with what it had written a few seconds before.
#[tokio::test(flavor = "multi_thread")]
async fn a_state_that_went_back_in_time_does_not_take_the_runs_with_it() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let few = Wanted {
        max_fires: Some(Some(8)),
        ..wanted(EVERY_SECOND)
    };
    let id = create(&keeper, few).await;
    until("it runs", || log(&keeper, &id).totals.ok >= 2).await;
    let older = stored(&world, &runs_of(&id), &id);
    until("it runs on", || log(&keeper, &id).totals.ok >= 5).await;
    world.state_is(StateIs::Away);
    lock(&world.stored).insert((runs_of(&id), id.clone()), older);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    world.state_is(StateIs::Up);
    until("it ends", || log(&keeper, &id).fired == 8).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(world.calls_of(SYNC).len(), 8, "{:?}", log(&keeper, &id));
    keeper.shutdown();
}

/// Two workers over one State: a pause or a delete asked of either holds for
/// both.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_through_another_worker_holds_here() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let here = start(&world).await;
    let paused = create(&here, wanted(EVERY_SECOND)).await;
    let deleted = create(&here, wanted(EVERY_SECOND)).await;
    until("they run", || {
        log(&here, &paused).totals.ok >= 1 && log(&here, &deleted).totals.ok >= 1
    })
    .await;
    let there = start(&world).await;
    there.pause(&paused).await.unwrap();
    there.delete(&deleted).await.unwrap();
    // What was already being claimed.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let before = world.calls_of(SYNC).len();
    tokio::time::sleep(Duration::from_millis(3000)).await;
    assert_eq!(world.calls_of(SYNC).len(), before);
    assert!(!here.get(&paused).unwrap().definition.enabled);
    assert_eq!(code(here.get(&deleted)), codes::SCHEDULE_NOT_FOUND);
    here.shutdown();
    there.shutdown();
}

/// The grant an update replaced is released once it is known which one State
/// has.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_whose_answer_was_lost_releases_the_grant_it_replaced() {
    let world = with_harness("ok", None);
    let keeper = start(&world).await;
    let id = create(&keeper, by_an_agent(HOURLY)).await;
    let other = || Wanted {
        target: calling("acme::other", json!({})),
        authority: Some(Some(grant("second"))),
        ..Wanted::default()
    };
    world.state_is(StateIs::Mute);
    let refused = keeper.update(&id, None, other()).await;
    assert_eq!(code(refused), codes::OUTCOME_UNKNOWN);
    world.state_is(StateIs::Up);
    until("the first one is released", || released(&world) == ["made"]).await;
    let kept = keeper.get(&id).unwrap().definition.authority.clone();
    assert_eq!(kept, Some(grant("second")));
    // Not stored this time: what it brought is released.
    world.state_is(StateIs::Deaf);
    let third = Wanted {
        target: calling(SYNC, json!({})),
        authority: Some(Some(grant("third"))),
        ..Wanted::default()
    };
    let refused = keeper.update(&id, None, third).await;
    assert_eq!(code(refused), codes::OUTCOME_UNKNOWN);
    world.state_is(StateIs::Up);
    until("the third one is released", || {
        released(&world) == ["made", "third"]
    })
    .await;
    keeper.shutdown();
}

/// Whoever asks cannot tell a change that was not made from one whose answer
/// was lost, and is not told that nothing happened.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_state_that_is_not_there_changed_nothing_for_sure() {
    for (state, expected) in [
        (StateIs::Away, codes::STORE_UNAVAILABLE),
        (StateIs::Mute, codes::OUTCOME_UNKNOWN),
        (StateIs::Deaf, codes::OUTCOME_UNKNOWN),
    ] {
        for asked in ["update", "pause", "skip", "delete", "create"] {
            let world = World::new();
            let keeper = start(&world).await;
            let id = create(&keeper, wanted(HOURLY)).await;
            let next = Ask {
                at: next_of(&keeper, &id).unwrap(),
                undo: false,
                by: Asker {
                    name: Some("Acme".to_string()),
                    session_id: None,
                },
            };
            let name = Wanted {
                name: Some("Sync".to_string()),
                ..Wanted::default()
            };
            world.state_is(state);
            let refused = match asked {
                "update" => code(keeper.update(&id, None, name).await),
                "pause" => code(keeper.pause(&id).await),
                "skip" => code(keeper.skip(&id, &next).await),
                "delete" => code(keeper.delete(&id).await),
                _ => {
                    let again = keeper.create(None, wanted(HOURLY), "Acme".to_string());
                    code(again.await)
                }
            };
            assert_eq!(refused, expected, "{asked}");
            keeper.shutdown();
        }
    }
    let world = World::new();
    let keeper = start(&world).await;
    world.state_is(StateIs::Mute);
    let made = keeper.create(None, wanted(HOURLY), "Acme".to_string());
    assert_eq!(code(made.await), codes::OUTCOME_UNKNOWN);
    world.state_is(StateIs::Up);
    // It was written, and is kept like any other.
    until("it is there", || keeper.all().len() == 1).await;
    keeper.shutdown();
}

/// A form that is saved again after an answer that was lost, at either side of
/// this worker, makes one schedule.
#[tokio::test(flavor = "multi_thread")]
async fn asking_again_under_the_same_id_makes_one() {
    let world = with_harness("ok", None);
    let keeper = start(&world).await;
    let id = new_id();
    let ask = |wanted: Wanted| keeper.create(Some(id.clone()), wanted, "Acme".to_string());
    world.state_is(StateIs::Mute);
    assert_eq!(
        code(ask(wanted(HOURLY)).await),
        codes::OUTCOME_UNKNOWN,
        "written, with its answer lost"
    );
    world.state_is(StateIs::Up);
    until("ready", || keeper.store() == Store::Ready).await;
    let first = ask(wanted(HOURLY))
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    let again = ask(wanted(HOURLY))
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(first.kept.definition, again.kept.definition);
    assert_eq!(
        (first.kept.definition.id.as_str(), keeper.all().len()),
        (id.as_str(), 1)
    );
    // The form was changed in between, or it is somebody else's.
    let other = Wanted {
        name: Some("Sync it all".to_string()),
        ..wanted(HOURLY)
    };
    assert_eq!(code(ask(other).await), codes::ALREADY_EXISTS);
    assert_eq!(code(ask(by_an_agent(HOURLY)).await), codes::ALREADY_EXISTS);
    for odd in ["", "x", "41FA4E2FED7499BD8868437AEF4D36DD", "../../etc"] {
        let made = keeper.create(Some(odd.to_string()), wanted(HOURLY), "Acme".to_string());
        assert_eq!(code(made.await), "INVALID_SCHEDULE", "{odd}");
    }
    assert_eq!(
        world
            .events_of(ON_SCHEDULE_CHANGED_FN)
            .iter()
            .filter(|e| e["change"] == "created")
            .count(),
        0
    );
    keeper.shutdown();
}

/// An agent's second try brings a grant of its own.
#[tokio::test(flavor = "multi_thread")]
async fn asking_again_releases_the_grant_that_is_not_used() {
    let world = with_harness("ok", None);
    let keeper = start(&world).await;
    let id = new_id();
    for name in ["first", "second"] {
        let mine = Wanted {
            authority: Some(Some(grant(name))),
            ..wanted(HOURLY)
        };
        let made = keeper
            .create(Some(id.clone()), mine, "agent".to_string())
            .await;
        let kept = made.unwrap_or_else(|e| panic!("{e:?}")).kept;
        assert_eq!(kept.definition.authority, Some(grant("first")));
    }
    until("the second is released", || released(&world) == ["second"]).await;
    keeper.shutdown();
}

#[test]
fn a_clock_put_back_is_told_from_one_put_right() {
    let before = instant(1_797_793_200_000);
    let back = |seconds: i64| before + TimeDelta::seconds(seconds);
    let slept = Duration::from_secs(30);
    for (now, put_back) in [
        (back(30), false),
        (back(0), false),
        (back(-29), false),
        (back(-31), true),
        (back(-3 * 3600), true),
        (back(8 * 3600), false),
    ] {
        assert_eq!(was_put_back(before, now, slept), put_back, "{now}");
    }
}

/// What is not in the store it was read from was deleted, whether or not that
/// store outlives State.
#[tokio::test(flavor = "multi_thread")]
async fn a_deletion_through_another_worker_holds_here() {
    deleted_through_another(json!({ "durable": true })).await;
    deleted_through_another(json!({ "durable": true, "volatile": true })).await;
}

async fn deleted_through_another(says: Value) {
    let world = World::new();
    *lock(&world.says) = says;
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let running = create(&keeper, wanted(EVERY_SECOND)).await;
    let quiet = create(&keeper, wanted(HOURLY)).await;
    let kept = create(&keeper, wanted(HOURLY)).await;
    until("it runs", || log(&keeper, &running).totals.ok >= 1).await;
    let delete = |id: &str| lock(&world.stored).remove(&(SCHEDULES.to_string(), id.to_string()));
    delete(&running);
    until("its next time comes", || keeper.entry(&running).is_err()).await;
    let ran = world.calls_of(SYNC).len();
    delete(&quiet);
    assert_eq!(code(keeper.pause(&quiet).await), codes::SCHEDULE_NOT_FOUND);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(world.calls_of(SYNC).len(), ran);
    let left: Vec<_> = keeper
        .all()
        .iter()
        .map(|it| it.definition.id.clone())
        .collect();
    assert_eq!(left, [kept]);
    for id in [running, quiet] {
        until("its runs are gone", || {
            world.record(&runs_of(&id), &id).is_null()
        })
        .await;
    }
    keeper.shutdown();
}

/// The fire came while State wrote down other times: those do not name it.
#[tokio::test(flavor = "multi_thread")]
async fn a_fire_of_the_times_it_had_does_not_run_after_a_change() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let id = create(&keeper, wanted(EVERY_SECOND)).await;
    until("it runs", || log(&keeper, &id).totals.ok >= 1).await;
    let on_the_way = world.on_the_way.lock().await;
    let change = tokio::spawn({
        let (keeper, id) = (keeper.keeper.clone(), id.clone());
        async move {
            let yearly = Wanted {
                expression: Some(yearly_away_from_today()),
                ..Wanted::default()
            };
            keeper.update(&id, None, yearly).await.is_ok()
        }
    });
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let ran = world.calls_of(SYNC).len();
    drop(on_the_way);
    assert!(change.await.unwrap());
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(world.calls_of(SYNC).len(), ran, "{:?}", log(&keeper, &id));
    keeper.shutdown();
}

/// A run that makes up for others waits for its target; whoever says
/// meanwhile that they are not to be made up for is heard.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_run_is_not_made_once_nobody_wants_it() {
    let world = World::new();
    let late = Wanted {
        missed: Some(Missed::RunOnce),
        ..wanted(HOURLY)
    };
    let id = left_behind(&world, late, TimeDelta::hours(5), None);
    let keeper = start(&world).await;
    let skip = Wanted {
        missed: Some(Missed::Skip),
        ..Wanted::default()
    };
    keeper.update(&id, None, skip).await.unwrap();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    until("all are written off", || {
        log(&keeper, &id).totals.missed == 5
    })
    .await;
    assert!(world.calls_of(SYNC).is_empty());
    keeper.shutdown();
}

/// Every hour, at a minute that is not about to come or just gone.
fn hourly_away_from_now() -> String {
    let minute = (chrono::Timelike::minute(&Utc::now()) + 30) % 60;
    format!("0 {minute} * * * *")
}

/// Once a year, half a year from today: whatever the date, it neither fired of
/// late nor is about to.
fn yearly_away_from_today() -> String {
    let day = Utc::now() + TimeDelta::days(182);
    day.format("0 0 0 %-d %-m *").to_string()
}

/// Every day, at the time it was `ago`.
fn daily_since(ago: TimeDelta) -> String {
    (Utc::now() - ago).format("%-S %-M %-H * * *").to_string()
}

/// What a change made hours after the last fire makes of the time in between.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_long_after_the_last_fire_starts_from_now() {
    let hours = |hours: i64| TimeDelta::hours(hours);
    let yearly = || wanted(&yearly_away_from_today());
    let hourly = || wanted(&hourly_away_from_now());
    let at = |expression: String| Wanted {
        expression: Some(expression),
        ..Wanted::default()
    };
    let on = || Wanted {
        enabled: Some(true),
        ..Wanted::default()
    };
    let paused = Wanted {
        enabled: Some(false),
        ..hourly()
    };
    let after_three = Wanted {
        max_fires: Some(Some(3)),
        ..hourly()
    };
    let more = Wanted {
        max_fires: Some(Some(10)),
        ..Wanted::default()
    };
    let last = (Utc::now() - hours(6)).timestamp_millis();
    let until_then = Wanted {
        expires_at: Some(Some(last + 1)),
        ..hourly()
    };
    let no_end = Wanted {
        expires_at: Some(None),
        ..Wanted::default()
    };
    let changes = [
        ("a time of hours ago", yearly(), at(daily_since(hours(5)))),
        (
            "a time of a moment ago",
            yearly(),
            at(daily_since(TimeDelta::seconds(20))),
        ),
        ("a resume", paused, on()),
        ("more runs", after_three, more),
        ("a later end", until_then, no_end),
    ];
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let ran = || Log {
        last_scheduled_at: Some(last),
        fired: 3,
        ..Log::default()
    };
    let mut made = Vec::new();
    for missed in [Missed::Skip, Missed::RunOnce] {
        for (what, before, change) in &changes {
            let before = Wanted {
                missed: Some(missed),
                ..before.clone()
            };
            let id = left_behind(&world, before, hours(7), Some(ran()));
            made.push((format!("{what}, {missed:?}"), id, change.clone()));
        }
    }
    let keeper = start(&world).await;
    let mut changed = Vec::new();
    for (what, id, change) in made {
        // As its timer has it hours after a fire, which is when it was last
        // started or handed one on.
        *lock(&keeper.entry(&id).unwrap().handed) = Some(Utc::now() - hours(6));
        let from = now_ms();
        match change.enabled {
            Some(true) => keeper.resume(&id, None).await.unwrap(),
            _ => keeper.update(&id, None, change).await.unwrap(),
        };
        changed.push((what, id, from));
    }
    tokio::time::sleep(Duration::from_millis(800)).await;
    let wrong: Vec<_> = changed
        .iter()
        .filter_map(|(what, id, from)| {
            let kept = keeper.get(id).unwrap();
            let armed = kept.definition.armed_at >= *from;
            let quiet = kept.log.runs.is_empty() && kept.log.totals.missed == 0;
            let ahead = next_of(&keeper, id).is_some_and(|next| next > *from);
            (!(armed && quiet && ahead)).then(|| (what, armed, kept.log.runs.clone()))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(world.calls_of(SYNC).len(), 0);
    keeper.shutdown();
}

/// However often its time is kept anew while the run waits for its target.
#[tokio::test(flavor = "multi_thread")]
async fn one_outage_is_made_up_for_once() {
    let world = World::new();
    let once = Wanted {
        missed: Some(Missed::RunOnce),
        ..wanted(&hourly_away_from_now())
    };
    let id = left_behind(&world, once, TimeDelta::hours(5), None);
    let keeper = start(&world).await;
    let looks = || world.calls_of(crate::fire::FUNCTION_INFO_FN).len();
    until("it waits for its target", || looks() == 1).await;
    for name in ["Sync", "Sync all"] {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let renamed = Wanted {
            name: Some(name.to_string()),
            ..Wanted::default()
        };
        keeper.update(&id, None, renamed).await.unwrap();
    }
    keeper.lost.notify_one();
    tokio::time::sleep(Duration::from_millis(150)).await;
    // Back right after the first one looked: another would find it first.
    let before = looks();
    until("it looks again", || looks() > before).await;
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    until("it ran", || log(&keeper, &id).totals.ok >= 1).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(world.calls_of(SYNC).len(), 1);
    let totals = &log(&keeper, &id).totals;
    assert_eq!((totals.ok, totals.missed), (1, 4));
    keeper.shutdown();
}

/// The computer sleeps again before the late run has its turn.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_run_makes_up_also_for_what_passed_while_it_waited() {
    let world = World::new();
    let once = Wanted {
        missed: Some(Missed::RunOnce),
        ..wanted(&hourly_away_from_now())
    };
    let id = left_behind(&world, once, TimeDelta::hours(5), None);
    let keeper = start(&world).await;
    let entry = keeper.entry(&id).unwrap();
    until("it waits for its target", || lock(&entry.late).is_some()).await;
    // It was asked for before the last two hours.
    *lock(&entry.late) = Some(Utc::now() - TimeDelta::hours(2));
    keeper.make_up_to(&entry, Utc::now()).await;
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    until("it ran", || log(&keeper, &id).totals.ok >= 1).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(world.calls_of(SYNC).len(), 1);
    assert_eq!(log(&keeper, &id).totals.missed, 4);
    keeper.shutdown();
}

/// What State has when it is read again counts, whoever wrote it.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_through_another_worker_is_found_when_state_is_read_again() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let resumed = create(&keeper, wanted(EVERY_SECOND)).await;
    let ruined = create(&keeper, wanted(&hourly_away_from_now())).await;
    let same = create(&keeper, wanted(&hourly_away_from_now())).await;
    keeper.pause(&resumed).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ran = world.calls_of(SYNC).len();
    tamper(&world, SCHEDULES, &resumed, |record| {
        record["enabled"] = json!(true);
        record["revision"] = json!(3);
        record["armed_at"] = json!(now_ms());
    });
    tamper(&world, SCHEDULES, &ruined, |record| {
        record["expression"] = json!("every now and then");
    });
    let told = world.events_of(ON_SCHEDULE_CHANGED_FN).len();
    keeper.lost.notify_one();
    until("it runs again", || world.calls_of(SYNC).len() > ran).await;
    assert_eq!(keeper.get(&resumed).unwrap().definition.revision, 3);
    let broken: Vec<_> = keeper.broken().into_iter().map(|it| it.id).collect();
    assert_eq!(broken, [ruined.as_str()]);
    assert_eq!(code(keeper.get(&ruined)), codes::BROKEN_SCHEDULE);
    let events = world.events_of(ON_SCHEDULE_CHANGED_FN);
    let of = |id: &str| events[told..].iter().filter(|it| it["id"] == id).count();
    assert_eq!((of(&resumed), of(&ruined), of(&same)), (1, 1, 0));
    keeper.shutdown();
}

/// An hourly schedule that missed five fires and has the next at the time
/// that is answered, in a few seconds. The late run waits behind one made by
/// hand, which goes on past that time.
async fn late_behind_a_long_run(world: &Arc<World>) -> (Worker, String, i64) {
    let at = (Utc::now() + TimeDelta::seconds(4)).timestamp();
    let hourly = instant(at * 1000).format("%-S %-M * * * *").to_string();
    let once = Wanted {
        missed: Some(Missed::RunOnce),
        ..wanted(&hourly)
    };
    let id = left_behind(world, once, TimeDelta::hours(5), None);
    let keeper = start(world).await;
    let entry = keeper.entry(&id).unwrap();
    until("the late run waits", || lock(&entry.late).is_some()).await;
    // The first call takes long, and the others do not.
    let slow_once = |nth| {
        let delay = Duration::from_secs(if nth == 0 { 6 } else { 0 });
        (delay, Ok(Value::Null))
    };
    // The late run waits for its target, until the other one has its turn.
    world.unlisted.store(true, Ordering::SeqCst);
    world.serves_with(SYNC, Arc::new(slow_once));
    keeper.run_now(&id, None).await.ok().unwrap();
    world.unlisted.store(false, Ordering::SeqCst);
    assert!(now_ms() < at * 1000, "the fire is still to come");
    (keeper, id, at * 1000)
}

async fn passed_by(at: i64) {
    let left = at + 300 - now_ms();
    tokio::time::sleep(Duration::from_millis(left.max(0) as u64)).await;
}

/// A fire that comes meanwhile is made up for with the others.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_run_is_made_once_the_run_in_front_ends() {
    let world = World::new();
    let (keeper, id, at) = late_behind_a_long_run(&world).await;
    passed_by(at).await;
    assert_eq!(world.calls_of(SYNC).len(), 1, "one at a time");
    until("both ran", || log(&keeper, &id).totals.ok == 2).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(world.calls_of(SYNC).len(), 2);
    let log = log(&keeper, &id);
    assert_eq!((log.totals.missed, log.totals.skipped), (5, 0));
    let late: Vec<_> = log.runs.iter().filter(|run| run.late).collect();
    assert_eq!(late.len(), 1);
    assert_eq!(late[0].scheduled_at, Some(at));
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_run_behind_another_is_made_once_after_a_restart() {
    let world = World::new();
    let (keeper, id, at) = late_behind_a_long_run(&world).await;
    passed_by(at).await;
    keeper.kill();
    let keeper = start(&world).await;
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    assert_eq!(log(&keeper, &id).totals.interrupted, 1, "the one in front");
    keeper.kill();
    let keeper = start(&world).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(world.calls_of(SYNC).len(), 2);
    let totals = &log(&keeper, &id).totals;
    assert_eq!((totals.ok, totals.missed, totals.skipped), (1, 5, 0));
    keeper.shutdown();
}

fn skip_at(at: i64) -> Ask {
    Ask {
        at,
        undo: false,
        by: Asker {
            name: Some("Ana".to_string()),
            session_id: None,
        },
    }
}

/// Nothing is made up for, and the history still tells what was not run.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_run_behind_another_is_not_made_after_a_change() {
    /// The calls made, and the fires told as missed and as skipped.
    async fn changed(what: &str, skips: bool) -> (usize, u64, u64) {
        let world = World::new();
        let (keeper, id, at) = late_behind_a_long_run(&world).await;
        if skips {
            keeper.skip(&id, &skip_at(at)).await.unwrap();
        }
        passed_by(at).await;
        let yearly = Wanted {
            expression: Some(yearly_away_from_today()),
            ..Wanted::default()
        };
        match what {
            "other times" => drop(keeper.update(&id, None, yearly).await.unwrap()),
            "deleted" => keeper.delete(&id).await.unwrap(),
            _ => drop(keeper.pause(&id).await.unwrap()),
        }
        if what == "resumed" {
            keeper.resume(&id, None).await.unwrap();
        }
        tokio::time::sleep(Duration::from_secs(6)).await;
        let totals = match keeper.get(&id) {
            Ok(kept) => kept.log.totals.clone(),
            Err(_) => crate::log::Totals::default(),
        };
        keeper.shutdown();
        let calls = world.calls_of(SYNC).len();
        (calls, totals.missed, totals.skipped)
    }
    let (times, paused, resumed, deleted, times_skip, paused_skip) = tokio::join!(
        changed("other times", false),
        changed("paused", false),
        changed("resumed", false),
        changed("deleted", false),
        changed("other times", true),
        changed("paused", true)
    );
    assert_eq!([times, paused, resumed], [(1, 6, 0); 3]);
    assert_eq!(deleted, (1, 0, 0));
    assert_eq!([times_skip, paused_skip], [(1, 5, 1); 2]);
}

/// What its times named after it ended was not missed, nor was a time skipped
/// that somebody asked to skip of the times it had before.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_while_a_late_run_waits_tells_only_what_was_missed() {
    let world = World::new();
    let hourly = |max| Wanted {
        missed: Some(Missed::RunOnce),
        max_fires: Some(max),
        ..wanted(&hourly_away_from_now())
    };
    let ago = TimeDelta::hours(5);
    let ended = Log {
        fired: 2,
        ..Log::of("ended")
    };
    let ended = left_behind(&world, hourly(Some(2)), ago, Some(ended));
    let other_times = left_behind(&world, hourly(None), ago, None);
    let keeper = start(&world).await;

    let pause = async |id: &str, skip: bool| {
        let entry = keeper.entry(id).unwrap();
        let turn = entry.turn.lock().await;
        keeper.make_up_to(&entry, Utc::now()).await;
        *lock(&entry.late) = Some(Utc::now());
        if skip {
            let passed = gap(&entry.definition(), &entry.log(), Utc::now());
            let outdated = Skip {
                id: new_id(),
                at: passed.unwrap().last,
                times_revision: entry.definition().times_revision + 1,
                by: skip_at(0).by,
            };
            let log = Log {
                skip: Some(outdated),
                ..Log::clone(&entry.log())
            };
            Entry::write(&entry.log, log, Value::Null);
        }
        keeper.pause(id).await.unwrap();
        drop(turn);
        let totals = log(&keeper, id).totals.clone();
        (totals.missed, totals.skipped)
    };
    assert_eq!(pause(&ended, false).await, (0, 0));
    assert_eq!(pause(&other_times, true).await, (5, 0));
    keeper.shutdown();
}

/// The time that comes meanwhile is one somebody asked to skip.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_run_behind_another_leaves_a_skip_as_asked() {
    let world = World::new();
    let (keeper, id, at) = late_behind_a_long_run(&world).await;
    keeper.skip(&id, &skip_at(at)).await.unwrap();
    passed_by(at).await;
    let next = skip_at(at + 3_600_000);
    let refused = keeper.skip(&id, &next).await.err().unwrap();
    assert_eq!(refused.code, codes::INVALID_SKIP);
    assert!(refused.message.contains("waits for a late run"));
    until("both ran", || log(&keeper, &id).totals.ok == 2).await;
    let log = log(&keeper, &id);
    assert_eq!((log.totals.missed, log.totals.skipped), (4, 1));
    assert!(log.skip.is_none(), "another time can be skipped");
    let late = log.runs.iter().find(|run| run.late).unwrap();
    assert_eq!(late.scheduled_at, Some(at - 3_600_000));
    keeper.skip(&id, &next).await.unwrap();
    keeper.shutdown();
}

/// State is slow to take a claim, and the next fire comes.
#[tokio::test(flavor = "multi_thread")]
async fn a_fire_on_its_way_is_not_missed_for_the_one_after_it() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let keeper = start(&world).await;
    let id = create(&keeper, wanted("0 0 * * * *")).await;
    let entry = keeper.entry(&id).unwrap();
    let hour = 3_600_000;
    let first = (now_ms() / hour + 1) * hour;
    let claimed = Due::new(&entry, first).with_its_turn();
    let turn = entry.turn.lock().await;
    let (busy, next) = (keeper.clone(), Due::new(&entry, first + hour));
    let next = tokio::spawn(async move { busy.on_time(next, Utc::now()).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*log(&keeper, &id), Log::of(&id));

    // It was claimed, and the one that found it there is skipped then.
    let run = Run::new(new_id(), RunStatus::Running, Some(first));
    let claim = |_: &Definition, log: &Log| log.claimed(&run, None, "");
    assert!(keeper.write_log(&entry, on_disk, claim).await.unwrap());
    drop(claimed);
    next.await.unwrap();
    let after = log(&keeper, &id);
    assert_eq!((after.totals.missed, after.totals.skipped), (0, 1));
    drop(turn);
    keeper.shutdown();
}

/// The schedule ends while its late run waits, with a skip asked for of the
/// last time that passed.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_run_given_up_tells_the_skip_behind_it() {
    let world = World::new();
    let ends = Utc::now() + TimeDelta::seconds(2);
    let once = Wanted {
        missed: Some(Missed::RunOnce),
        expires_at: Some(Some(ends.timestamp_millis())),
        ..wanted(&hourly_away_from_now())
    };
    let ago = TimeDelta::hours(5);
    let made = Definition::new(new_id(), once.clone(), "Acme".to_string(), Utc::now() - ago);
    let made = made.unwrap();
    let passed = gap(&made, &Log::of(&made.id), Utc::now()).unwrap();
    let skips = Log {
        skip: Some(Skip {
            id: new_id(),
            at: passed.last,
            times_revision: made.times_revision,
            by: skip_at(0).by,
        }),
        ..Log::of("skips")
    };
    let id = left_behind(&world, once, ago, Some(skips));
    let keeper = start(&world).await;
    // Its target never comes: it has its turn once the schedule ended.
    until("it is given up", || log(&keeper, &id).totals.missed > 0).await;
    let log = log(&keeper, &id);
    assert_eq!((log.totals.missed, log.totals.skipped), (4, 1));
    assert_eq!(log.skip, None);
    assert!(world.calls_of(SYNC).is_empty());
    keeper.shutdown();
}

/// The fires that wait for their turn are not made any more, for the one that
/// finds them there.
#[tokio::test(flavor = "multi_thread")]
async fn fires_that_wait_are_written_off_when_overlaps_are_skipped() {
    let world = World::new();
    let slow_once = |nth| {
        let delay = Duration::from_secs(if nth == 0 { 8 } else { 0 });
        (delay, Ok(Value::Null))
    };
    world.serves_with(SYNC, Arc::new(slow_once));
    let keeper = start(&world).await;
    let queued = Wanted {
        overlap: Some(Overlap::Queue),
        ..wanted(EVERY_SECOND)
    };
    let id = create(&keeper, queued).await;
    let entry = keeper.entry(&id).unwrap();
    until("three wait", || lock(&entry.due).len() >= 3).await;
    let skip = Wanted {
        overlap: Some(Overlap::Skip),
        ..Wanted::default()
    };
    keeper.update(&id, None, skip).await.unwrap();
    until("one is skipped", || log(&keeper, &id).totals.skipped >= 1).await;
    assert_eq!(world.calls_of(SYNC).len(), 1, "the first still runs");
    assert!(log(&keeper, &id).totals.missed >= 3);
    keeper.shutdown();
}

/// What the late run is made for, by the time it has its turn.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_run_is_for_the_last_fire_that_passed() {
    let world = World::new();
    let once = Wanted {
        missed: Some(Missed::RunOnce),
        ..wanted(&hourly_away_from_now())
    };
    let id = left_behind(&world, once, TimeDelta::hours(5), None);
    let keeper = start(&world).await;
    let entry = keeper.entry(&id).unwrap();
    until("the late run waits", || lock(&entry.late).is_some()).await;
    let passed = entry.passed(&entry.definition(), &entry.log(), Utc::now());
    let last = passed.unwrap().last;
    let hour = 3_600_000;

    // Its clock was put back by two hours since.
    *lock(&entry.late) = Some(Utc::now() + TimeDelta::hours(2));
    assert_eq!(entry.late_due().map(|due| due.at), Some(last));

    // One that waited for its turn when overlaps began to be skipped goes
    // with the one that comes next.
    *lock(&entry.late) = Some(instant(last - 2 * hour));
    let turn = entry.turn.lock().await;
    let waits = Due::new(&entry, last - hour);
    keeper.on_time(Due::new(&entry, last), Utc::now()).await;
    assert_eq!(*log(&keeper, &id), Log::of(&id));
    assert_eq!(entry.late_due().map(|due| due.at), Some(last));
    drop((turn, waits));
    keeper.shutdown();
}

/// The late run has its turn, and a change comes before its claim is written:
/// what it was for is told once, by the change.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_before_the_late_claim_is_written_tells_what_it_was_for() {
    for change in ["paused", "other times"] {
        let world = World::new();
        let once = Wanted {
            missed: Some(Missed::RunOnce),
            ..wanted(&hourly_away_from_now())
        };
        let id = left_behind(&world, once, TimeDelta::hours(5), None);
        let keeper = start(&world).await;
        let entry = keeper.entry(&id).unwrap();
        until("the late run waits", || lock(&entry.late).is_some()).await;
        // As the late run does once it has its turn.
        let turn = entry.turn.lock().await;
        let due = entry.late_due().unwrap();
        let yearly = Wanted {
            expression: Some(yearly_away_from_today()),
            ..Wanted::default()
        };
        match change {
            "paused" => drop(keeper.pause(&id).await.unwrap()),
            _ => drop(keeper.update(&id, None, yearly).await.unwrap()),
        }
        let give_up = Utc::now() + TimeDelta::seconds(4);
        keeper.run(&entry, Cause::Late(due.at), give_up, due).await;
        drop(turn);
        let log = log(&keeper, &id);
        let missed = with_status(&log, RunStatus::Missed);
        assert_eq!(
            (log.totals.missed, missed.len()),
            (5, 1),
            "{change}: {log:?}"
        );
        assert!(world.calls_of(SYNC).is_empty(), "{change}");
        keeper.shutdown();
    }
}

/// The late run is made for a fire whose own fire comes once the late run has
/// its turn: that one waits for the late claim, and is not told as skipped.
#[tokio::test(flavor = "multi_thread")]
async fn a_fire_the_late_run_is_made_for_is_not_skipped_by_its_own() {
    let world = World::new();
    let once = Wanted {
        missed: Some(Missed::RunOnce),
        ..wanted(&hourly_away_from_now())
    };
    let id = left_behind(&world, once, TimeDelta::hours(5), None);
    let keeper = start(&world).await;
    let entry = keeper.entry(&id).unwrap();
    until("the late run waits", || lock(&entry.late).is_some()).await;
    let passed = entry.passed(&entry.definition(), &entry.log(), Utc::now());
    let last = passed.unwrap().last;
    // Its own fire was handed on, and is slow to come.
    let own = Due::new(&entry, last);
    let turn = entry.turn.lock().await;
    let due = entry.late_due().unwrap();
    assert_eq!(due.at, last);
    let busy = keeper.clone();
    let own = tokio::spawn(async move { busy.on_time(own, Utc::now()).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        *log(&keeper, &id),
        Log::of(&id),
        "it waits for the late claim"
    );

    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let give_up = Utc::now() + TimeDelta::seconds(4);
    keeper.run(&entry, Cause::Late(due.at), give_up, due).await;
    own.await.unwrap();
    drop(turn);
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    let log = log(&keeper, &id);
    let totals = (log.totals.ok, log.totals.missed, log.totals.skipped);
    assert_eq!(totals, (1, 4, 0), "{log:?}");
    assert_eq!(world.calls_of(SYNC).len(), 1);
    keeper.shutdown();
}

/// A change is being written when the late run gets its turn: it takes what it
/// is for once the change is written, never between the schedule and the
/// writing off.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_run_takes_what_it_is_for_once_a_change_is_written() {
    let world = World::new();
    let once = Wanted {
        missed: Some(Missed::RunOnce),
        ..wanted(&hourly_away_from_now())
    };
    let id = left_behind(&world, once, TimeDelta::hours(5), None);
    let keeper = start(&world).await;
    let entry = keeper.entry(&id).unwrap();
    until("the late run waits", || lock(&entry.late).is_some()).await;
    // As a change holds it, from the schedule to what it writes off.
    let change = entry.logging.lock().await;
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    until("it has its turn", || entry.turn.try_lock().is_err()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        lock(&entry.late).is_some(),
        "the change can still write it off"
    );
    drop(change);
    until("it ran", || log(&keeper, &id).totals.ok == 1).await;
    assert_eq!(log(&keeper, &id).totals.missed, 4);
    keeper.shutdown();
}

/// Two fires find a run in progress and hand themselves on to the late run,
/// the newer one first: the older one does not take it back.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_fire_does_not_take_a_newer_one_back_from_the_late_run() {
    let world = World::new();
    let once = Wanted {
        missed: Some(Missed::RunOnce),
        ..wanted(&hourly_away_from_now())
    };
    let id = left_behind(&world, once, TimeDelta::hours(5), None);
    let keeper = start(&world).await;
    let entry = keeper.entry(&id).unwrap();
    until("the late run waits", || lock(&entry.late).is_some()).await;
    let passed = entry.passed(&entry.definition(), &entry.log(), Utc::now());
    let last = passed.unwrap().last;
    let turn = entry.turn.lock().await;
    *lock(&entry.late) = Some(instant(last));
    keeper
        .on_time(Due::new(&entry, last - 3_600_000), Utc::now())
        .await;
    assert_eq!(*log(&keeper, &id), Log::of(&id));
    assert_eq!(entry.late_due().map(|due| due.at), Some(last));
    drop(turn);
    keeper.shutdown();
}

/// No chat gets the id of a deleted one again: the schedule goes on in a new
/// one, and stays in it.
#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_whose_own_chat_was_deleted_makes_a_new_one() {
    let world = World::new();
    world.serves("harness::send", Duration::ZERO, Err(("BUSY", "not now")));
    let keeper = start(&world).await;
    let of_chat = |chosen: Option<&str>| Wanted {
        target: Some(Work::Agent {
            agent: AgentWork {
                prompt: "Look at the failed runs".to_string(),
                session_id: chosen.map(str::to_string),
                profile: None,
                model: Some("m".to_string()),
                harness: None,
                each_run: None,
                quiet: None,
                only_if: None,
            },
        }),
        ..wanted(HOURLY)
    };
    let there = || Ok(json!({ "meta": {} }));
    for chosen in [None, Some("chat-7")] {
        let id = create(&keeper, of_chat(chosen)).await;
        let mut went_to = Vec::new();
        let answers = [
            Ok(Value::Null),
            there(),
            Ok(Value::Null),
            Err(("GONE", "?")),
        ];
        for (nth, chat) in (1u64..).zip(answers) {
            world.serves("session::get", Duration::ZERO, chat);
            let run = keeper.run_now(&id, None).await.unwrap().run;
            until("it ended", || log(&keeper, &id).totals.failed == nth).await;
            went_to.push((run.session_id.unwrap(), run.id));
        }
        let own = format!("cron-{id}");
        let expected = match chosen {
            Some(chosen) => [
                chosen.to_string(),
                chosen.into(),
                chosen.into(),
                chosen.into(),
            ],
            None => {
                let third = format!("{own}-new-{}", went_to[2].1);
                [own.clone(), own, third.clone(), third]
            }
        };
        let chats: Vec<_> = went_to.iter().map(|(chat, _)| chat.clone()).collect();
        assert_eq!(chats, expected, "{chosen:?}");
        let sent = world.calls_of("harness::send");
        let sent: Vec<_> = sent[sent.len() - 4..]
            .iter()
            .map(|call| call.payload["session_id"].as_str().unwrap())
            .collect();
        assert_eq!(sent, expected);
    }
    keeper.shutdown();
}
