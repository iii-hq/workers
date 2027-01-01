use super::*;
use serde_json::json;

const SECOND: i64 = 1000;

pub fn watch(thread_ts: Option<&str>, user: Option<&str>) -> Watch {
    let thing = Thing {
        workspace: "default".into(),
        channel: Some("C1".into()),
        thread_ts: thread_ts.map(str::to_string),
        user: user.map(str::to_string),
    };
    let expires_at = DateTime::from_timestamp_millis(10 * GRACE_MS).unwrap();
    Watch::new("w1".into(), thing, false, expires_at, "100.0")
}

/// The worker's loop from one time to another, without a break.
pub fn go_by(watch: &mut Watch, observed: bool, from: i64, to: i64) {
    for now in (from..=to).step_by(10_000) {
        watch.pass(observed, now);
    }
}

pub fn message(ts: &str, fields: serde_json::Value) -> MessageArrived {
    let mut message = json!({
        "event_id": format!("slack:default:C1:{ts}"), "workspace": "default", "channel": "C1",
        "ts": ts, "user": "U1", "own": false, "for_me": false, "kind": "message", "use_user_token": false,
        "bridge_answers": false,
    });
    let fields = fields.as_object().unwrap().clone();
    message.as_object_mut().unwrap().extend(fields);
    serde_json::from_value(message).unwrap()
}

pub fn restarted(watch: &Watch) -> Watch {
    serde_json::from_value(serde_json::to_value(watch).unwrap()).unwrap()
}

#[test]
fn a_burst_is_one_event_and_the_same_message_is_told_once() {
    let mut watch = watch(None, None);
    let (first, second) = (message("101.0", json!({})), message("102.0", json!({})));
    watch.offer(&first, 0);
    watch.offer(&second, 3 * SECOND);
    assert_eq!(watch.due(7 * SECOND), None, "more may come");
    let event = watch.due(8 * SECOND).unwrap();
    assert_eq!(event.items, [first, second], "one item each, as it arrived");
    assert_eq!((event.final_event, event.stopped_because), (false, None));
    assert_eq!(watch.due(9 * SECOND).unwrap().event_id, event.event_id);
    watch.told(8 * SECOND);
    // Found again by the other source, also after a restart.
    let mut watch = restarted(&watch);
    watch.offer(&message("102.0", json!({})), 9 * SECOND);
    assert_eq!(watch.due(60 * SECOND), None);
    watch.offer(&message("103.0", json!({})), 60 * SECOND);
    assert_ne!(watch.due(65 * SECOND).unwrap().event_id, event.event_id);
}

/// The call failed, or the worker stopped right after it.
#[test]
fn an_item_keeps_its_id_when_the_event_grew_before_it_was_told_again() {
    let mut watch = watch(None, None);
    watch.offer(&message("101.0", json!({})), 0);
    let first = watch.due(QUIET_MS).unwrap();
    let mut watch = restarted(&watch);
    let reply = json!({ "kind": "reply", "thread_ts": "101.0" });
    watch.offer(&message("102.0", reply), 6 * SECOND);
    let again = watch.due(6 * SECOND + QUIET_MS).unwrap();
    assert_ne!(again.event_id, first.event_id, "not the same news");
    assert_eq!(again.items[0], first.items[0]);
    let items = again.items.iter();
    let items: Vec<_> = items.map(|i| (i.event_id.as_str(), i.kind)).collect();
    assert_eq!(
        items,
        [
            ("slack:default:C1:101.0", Kind::Message),
            ("slack:default:C1:102.0", Kind::Reply)
        ]
    );
    let told = json!(again);
    assert!(told.get("kind").is_none(), "a kind belongs to an item");
    assert!(told.get("stopped_because").is_none(), "only the last one");
}

#[test]
fn a_long_list_says_how_many_it_leaves_out() {
    let mut watch = watch(None, None);
    for n in 0..60 {
        watch.offer(&message(&format!("{}.0", 200 + n), json!({})), 0);
    }
    let event = watch.due(QUIET_MS).unwrap();
    assert_eq!((event.items.len(), event.omitted), (LISTED, 10));
    assert_eq!(event.items[0].ts, "210.0", "the oldest are left out");
    go_by(&mut watch, false, 0, GRACE_MS);
    let over = watch.response(false);
    assert_eq!((over.untold.len(), over.untold_omitted), (LISTED, 10));
}

#[test]
fn a_burst_that_never_stops_is_told_after_half_a_minute() {
    let mut watch = watch(None, None);
    for n in 0..=10 {
        watch.offer(
            &message(&format!("{}.0", 101 + n), json!({})),
            3 * n * SECOND,
        );
    }
    assert!(watch.due(29 * SECOND).is_none());
    assert_eq!(watch.due(30 * SECOND).unwrap().items.len(), 11);
}

#[test]
fn what_nobody_should_hear_of() {
    let mut watch = watch(None, None);
    for fields in [
        json!({ "own": true }),
        json!({ "bridge_answers": true }),
        json!({ "kind": "notice", "subtype": "channel_join" }),
        json!({ "kind": "edited" }),
        json!({ "channel": "C2" }),
        json!({ "workspace": "partner" }),
        json!({ "ts": "099.0" }),
    ] {
        let id = fields.to_string();
        let mut message = message("101.0", fields);
        message.event_id = id.clone();
        watch.offer(&message, 0);
        assert!(watch.held.is_empty(), "{id}");
    }
    assert!(watch.live());
}

#[test]
fn a_thread_and_a_person_are_only_that() {
    let mut thread = watch(Some("50.0"), None);
    thread.offer(&message("101.0", json!({})), 0);
    thread.offer(
        &message("102.0", json!({ "thread_ts": "60.0", "kind": "reply" })),
        0,
    );
    assert!(thread.held.is_empty());
    thread.offer(
        &message("103.0", json!({ "thread_ts": "50.0", "kind": "reply" })),
        0,
    );
    assert_eq!(thread.held.len(), 1);

    let mut person = watch(None, Some("U1"));
    person.offer(&message("101.0", json!({ "user": "U2" })), 0);
    assert!(person.held.is_empty());
    person.offer(
        &message("102.0", json!({ "thread_ts": "60.0", "kind": "reply" })),
        0,
    );
    assert_eq!(person.held.len(), 1);
}

#[test]
fn news_without_an_observer_waits_and_is_told_once_together() {
    let mut watch = watch(None, None);
    watch.offer(&message("101.0", json!({})), 0);
    watch.pass(true, 5 * SECOND);
    assert!(watch.due(5 * SECOND).is_some());
    watch.told(5 * SECOND);
    // The observer delivered once and is gone; two more messages arrive.
    watch.pass(false, 6 * SECOND);
    watch.offer(&message("102.0", json!({})), 10 * SECOND);
    watch.offer(&message("103.0", json!({})), 900 * SECOND);
    watch.pass(false, 1000 * SECOND);
    assert!(watch.live());
    // The agent observes again at the end of its turn.
    watch.pass(true, 1200 * SECOND);
    let event = watch.due(1200 * SECOND).unwrap();
    let told: Vec<_> = event.items.iter().map(|m| m.ts.as_str()).collect();
    assert_eq!(told, ["102.0", "103.0"]);
    watch.told(1200 * SECOND);
    assert_eq!(watch.due(1300 * SECOND), None);
}

#[test]
fn it_ends_without_an_event_when_nobody_observes_for_an_hour_and_names_what_it_held() {
    let mut watch = watch(None, None);
    watch.offer(&message("101.0", json!({})), 0);
    go_by(&mut watch, false, 0, GRACE_MS - 10 * SECOND);
    assert!(watch.live());
    // Somebody looks in, and the hour begins again.
    watch.pass(true, GRACE_MS);
    go_by(&mut watch, false, GRACE_MS, 2 * GRACE_MS - 10 * SECOND);
    assert!(watch.live());
    let running = watch.response(false);
    assert_eq!((running.untold.len(), running.health.held_messages), (0, 1));
    watch.pass(false, 2 * GRACE_MS);
    assert_eq!(watch.stopped_because, Some(StoppedBecause::NoObserver));
    assert_eq!(watch.due(2 * GRACE_MS + SECOND), None);
    for watch in [&watch, &restarted(&watch)] {
        let over = watch.response(false);
        assert_eq!(over.untold, [message("101.0", json!({}))]);
        assert_eq!((over.untold_omitted, over.health.held_messages), (0, 0));
    }
}

#[test]
fn a_machine_that_sleeps_does_not_use_up_the_hour() {
    let mut watch = watch(None, None);
    watch.pass(false, 0);
    watch.pass(false, 8 * GRACE_MS);
    assert!(watch.live());
    go_by(&mut watch, false, 8 * GRACE_MS, 9 * GRACE_MS);
    assert!(!watch.live(), "awake, the hour counts");
}

#[test]
fn it_expires_once_with_what_was_held() {
    let mut watch = watch(None, None);
    let end = 10 * GRACE_MS;
    watch.offer(&message("101.0", json!({})), end - 1);
    watch.pass(true, end);
    let event = watch.due(end).unwrap();
    assert!(event.final_event);
    assert_eq!(event.stopped_because, Some(StoppedBecause::Expired));
    assert_eq!(event.items.len(), 1);
    assert!(watch.response(true).untold.is_empty(), "an event follows");
    watch.told(end);
    watch.pass(true, end + SECOND);
    assert_eq!(watch.due(end + SECOND), None);
    assert!(watch.response(true).untold.is_empty(), "it was told");
}

/// It was told, but `state` was away, so the restarted worker ends it again.
#[test]
fn an_end_that_is_told_again_after_a_restart_has_the_same_id() {
    for held in [false, true] {
        let mut watch = watch(None, None);
        if held {
            watch.offer(&message("101.0", json!({})), 0);
        }
        let mut stored = restarted(&watch);
        let news = watch.event().event_id;
        watch.end(StoppedBecause::Expired, GRACE_MS);
        stored.end(StoppedBecause::Expired, 2 * GRACE_MS);
        let (first, second) = (watch.event(), stored.event());
        assert_eq!(first.event_id, second.event_id);
        assert_ne!(first.event_id, news, "the end is news of its own");
    }
}

#[test]
fn the_last_event_waits_for_an_observer_too_but_not_for_ever() {
    let mut watch = watch(None, None);
    watch.offer(&message("101.0", json!({})), 0);
    watch.read(
        Read {
            gone: true,
            ..Read::default()
        },
        0,
    );
    assert_eq!(watch.status, Status::Completed);
    assert_eq!(watch.response(false).health.held_messages, 1);
    go_by(&mut watch, false, 0, GRACE_MS - 10 * SECOND);
    assert!(watch.final_due);
    watch.pass(false, GRACE_MS);
    assert!(!watch.final_due);
    assert_eq!(watch.stopped_because, Some(StoppedBecause::Done));
    assert_eq!(watch.response(false).untold.len(), 1, "never told");
}

#[test]
fn an_archived_channel_is_done() {
    let mut watch = watch(None, None);
    let archived = json!({ "kind": "notice", "subtype": "channel_archive", "own": true });
    watch.offer(&message("101.0", archived), 0);
    assert_eq!(watch.stopped_because, Some(StoppedBecause::Done));
    let last = watch.due(0).unwrap();
    assert!(last.final_event && last.items.is_empty());
    assert_eq!(last.stopped_because, Some(StoppedBecause::Done));

    // The notice is no reply; the thread is over all the same.
    let mut thread = self::watch(Some("50.0"), None);
    let archived = json!({ "kind": "notice", "subtype": "channel_archive" });
    thread.offer(&message("101.0", archived), 0);
    assert_eq!(thread.stopped_because, Some(StoppedBecause::Done));
}

#[test]
fn nothing_is_told_after_unwatch_not_even_an_end_that_was_due() {
    let mut watch = watch(None, None);
    watch.offer(&message("101.0", json!({})), 0);
    watch.end(StoppedBecause::Expired, SECOND);
    assert!(watch.due(SECOND).is_some());
    watch.unwatch(2 * SECOND);
    assert_eq!(watch.due(2 * SECOND), None);
    assert_eq!(watch.stopped_because, Some(StoppedBecause::Expired));
    assert!(watch.response(true).untold.is_empty());

    let mut running = self::watch(None, None);
    running.offer(&message("101.0", json!({})), 0);
    running.unwatch(SECOND);
    assert_eq!(running.stopped_because, Some(StoppedBecause::Unwatched));
    assert!(running.response(true).untold.is_empty());
}

#[test]
fn it_reads_as_the_person_only_when_the_caller_said_so() {
    let cfg = WorkerConfig {
        bot_token: "xoxb-1".into(),
        user_token: Some("xoxp-1".into()),
        ..WorkerConfig::default()
    };
    let mut as_bot = watch(None, None);
    assert!(as_bot.place(&cfg).unwrap().bot_only());
    // An observer of slack::on-message had it read as the person.
    let found = message("101.0", json!({ "use_user_token": true }));
    as_bot.offer(&found, 0);
    assert!(as_bot.held.is_empty());
    assert!(!as_bot.response(true).use_user_token);

    let mut as_person = watch(None, None);
    as_person.as_person = true;
    assert!(!as_person.place(&cfg).unwrap().bot_only());
    as_person.offer(&found, 0);
    assert_eq!(as_person.held.len(), 1);
    assert!(as_person.response(true).use_user_token);
}

#[test]
fn a_person_nothing_tells_of_any_more_is_an_error_in_the_status() {
    let mut watch = watch(None, Some("U1"));
    watch.thing.channel = None;
    watch.as_person = true;
    let bot = WorkerConfig {
        bot_token: "xoxb-1".into(),
        ..WorkerConfig::default()
    };
    assert!(watch.blind(&bot).is_some());
    let bridged = WorkerConfig {
        app_token: Some("xapp-1".into()),
        ..bot.clone()
    };
    assert_eq!(watch.blind(&bridged), None);
    let searching = WorkerConfig {
        user_token: Some("xoxp-1".into()),
        ..bot
    };
    assert_eq!(watch.blind(&searching), None);
}

#[test]
fn a_bot_token_that_is_gone_is_an_error_and_nobody_reads_as_the_person_instead() {
    let person = WorkerConfig {
        user_token: Some("xoxp-1".into()),
        ..WorkerConfig::default()
    };
    let mut watch = watch(None, None);
    assert_eq!(watch.place(&person), None);
    let why = watch.blind(&person).unwrap();
    assert!(why.contains("no bot token"), "{why}");
    let both = WorkerConfig {
        bot_token: "xoxb-1".into(),
        ..person.clone()
    };
    assert_eq!(watch.blind(&both), None);
    watch.as_person = true;
    assert_eq!(watch.blind(&person), None);
    assert!(watch.place(&person).is_some());
}

#[test]
fn eight_refused_reads_end_it_and_seven_do_not() {
    let mut watch = watch(None, None);
    let failed = |refusals| Read {
        refusals,
        last_error: Some("channel_not_found".into()),
        ..Read::default()
    };
    watch.read(failed(7), 0);
    assert!(watch.live());
    assert_eq!(watch.last_error.as_deref(), Some("channel_not_found"));
    watch.read(failed(8), 0);
    assert_eq!(watch.stopped_because, Some(StoppedBecause::Unreadable));
}

/// Rounds of an event each: somebody writes, `gap` seconds after the last one,
/// and this worker's account answers a second later, in `thread` or not.
fn rounds(count: i64, gap: i64, thread: bool, by: fn(i64) -> serde_json::Value) -> Watch {
    let mut talk = watch(None, None);
    for n in 0..count {
        let now = n * gap;
        let ts = |seconds: i64| format!("{}.000100", 1_700_000_000 + now + seconds);
        talk.offer(&message(&ts(0), by(n)), now * SECOND);
        if !talk.live() {
            break;
        }
        assert!(talk.due(now * SECOND + QUIET_MS).is_some(), "round {n}");
        talk.told(now * SECOND + QUIET_MS);
        let answer = match thread {
            true => json!({ "own": true, "kind": "reply", "thread_ts": ts(0) }),
            false => json!({ "own": true }),
        };
        talk.offer(&message(&ts(1), answer), now * SECOND + QUIET_MS);
    }
    talk
}

#[test]
fn two_apps_that_answer_each_other_stop_after_ten_rounds() {
    let app = |_: i64| json!({ "bot_id": "B2" });
    // The first message answers nobody.
    assert!(rounds(10, 60, false, app).live());
    let talk = rounds(11, 60, false, app);
    assert_eq!(talk.stopped_because, Some(StoppedBecause::NoProgress));
    assert!(talk.final_due);
}

#[test]
fn alerts_that_get_an_answer_are_no_loop() {
    let alert = |_: i64| json!({ "bot_id": "B2" });
    // Each answered in its own thread, however soon the next one comes.
    assert!(rounds(30, 60, true, alert).live());
    // Answered in the channel, with some time between them.
    assert!(rounds(30, 600, false, alert).live());
    // A person who joins in now and then.
    let helped = |n: i64| match n % 5 {
        0 => json!({}),
        _ => json!({ "bot_id": "B2" }),
    };
    assert!(rounds(30, 60, false, helped).live());
}

#[test]
fn an_app_that_answers_in_the_thread_under_our_message_is_an_answer() {
    let mut watch = watch(None, None);
    let ours = "1700000000.000100";
    watch.offer(&message(ours, json!({ "own": true })), 0);
    let under = |ts: &str, thread: &str| {
        let fields = json!({ "bot_id": "B2", "kind": "reply", "thread_ts": thread });
        message(ts, fields)
    };
    assert!(watch.answers_us(&under("1700000005.000100", ours)));
    assert!(!watch.answers_us(&under("1700000005.000100", "1699999999.000100")));
    assert!(
        !watch.answers_us(&under("1700000500.000100", ours)),
        "too late"
    );
}

#[test]
fn a_restart_keeps_what_is_held_and_where_reading_stopped() {
    let mut watch = watch(None, None);
    watch.offer(&message("101.0", json!({})), 0);
    let mut look = Look::from("100.0");
    look.top = "101.0".into();
    watch.read(
        Read {
            looked: true,
            look,
            ..Read::default()
        },
        0,
    );
    let watch = restarted(&watch);
    assert_eq!(watch.status, Status::Active);
    assert_eq!(watch.look.top, "101.0");
    assert_eq!(watch.due(QUIET_MS).unwrap().items.len(), 1);
}

#[test]
fn a_page_calls_the_watch_by_what_it_watches() {
    let title = |thread_ts, user| watch(thread_ts, user).response(true).title;
    assert_eq!(title(None, None), "C1");
    assert_eq!(title(Some("100.0"), None), "a thread in C1");
    assert_eq!(title(None, Some("U1")), "U1 in C1");
}
