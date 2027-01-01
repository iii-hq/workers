use serde_json::json;

use super::super::rules::tests::{go_by, message, restarted, watch};
use super::super::types::Status;
use super::*;

const HOUR: i64 = 3_600_000;
/// When `watch` is called again.
const NOW: i64 = 3 * HOUR;

fn asked(as_person: bool) -> Asked {
    Asked {
        watch_id: "w1".into(),
        thing: watch(None, None).thing,
        as_person,
        expires_at: DateTime::from_timestamp_millis(20 * HOUR).unwrap(),
        since: "500.0".into(),
    }
}

fn open() -> Standing {
    Standing::Open { channel_name: None }
}

fn archived() -> Standing {
    Standing::Done("C1 is archived".into())
}

fn unclear() -> Standing {
    Standing::Unclear("no answer from Slack".into())
}

fn readable() -> Standing {
    Standing::Readable("missing_scope".into())
}

/// A watch that holds one message and has ended because of `why`, with nobody
/// there for its last event.
fn ended(why: StoppedBecause) -> Watch {
    let mut watch = watch(None, None);
    watch.offer(&message("101.0", json!({})), 0);
    watch.end(why, 0);
    go_by(&mut watch, false, 0, HOUR);
    assert!(!watch.live() && !watch.final_due);
    restarted(&watch)
}

const ENDS: [StoppedBecause; 5] = [
    StoppedBecause::Done,
    StoppedBecause::Expired,
    StoppedBecause::NoObserver,
    StoppedBecause::Unreadable,
    StoppedBecause::NoProgress,
];

#[test]
fn an_ended_watch_starts_again_whatever_ended_it_and_names_what_was_never_told() {
    for why in ENDS {
        let ended = ended(why);
        assert_eq!(ended.response(true).untold.len(), 1, "{why:?}");
        let again = call(Some(&ended), asked(true), open(), NOW).unwrap();
        assert_eq!(again.does, Does::Starts, "{why:?}");
        assert_eq!(again.untold, (vec![message("101.0", json!({}))], 0));

        let mut watch = again.watch;
        let answer = watch.response(true);
        assert_eq!(
            (answer.status, answer.stopped_because),
            (Status::Preparing, None)
        );
        assert!(answer.use_user_token, "the values of this request");
        assert_eq!(answer.expires_at, asked(true).expires_at);
        assert!(answer.untold.is_empty() && answer.health.held_messages == 0);
        // Slack's clock runs ahead, or the other source finds it only now.
        watch.since = "100.0".into();
        watch.offer(&message("101.0", json!({})), NOW);
        assert_eq!(watch.due(NOW + HOUR), None, "it is not told again");
        watch.offer(&message("501.0", json!({})), NOW);
        assert_eq!(watch.due(NOW + HOUR).unwrap().items.len(), 1);
        // A refusal or a `state` that is away would have changed nothing.
        assert_eq!(ended.response(true).untold.len(), 1);
    }
}

#[test]
fn no_event_has_the_id_of_one_from_before_the_end() {
    let mut first = watch(None, None);
    first.end(StoppedBecause::Expired, HOUR);
    let last = first.due(HOUR).unwrap();
    first.told(HOUR);
    let mut again = call(Some(&first), asked(false), open(), NOW).unwrap().watch;
    again.end(StoppedBecause::Expired, NOW + HOUR);
    let next = again.due(NOW + HOUR).unwrap();
    assert_eq!((last.items.len(), next.items.len()), (0, 0));
    assert_ne!(last.event_id, next.event_id);
}

#[test]
fn a_last_event_nobody_heard_yet_is_named_and_does_not_follow() {
    let mut watch = watch(None, None);
    watch.offer(&message("101.0", json!({})), 0);
    watch.end(StoppedBecause::Done, 0);
    assert!(watch.final_due);
    for standing in [open(), archived()] {
        let again = call(Some(&watch), asked(false), standing, NOW).unwrap();
        assert_eq!(again.untold.0.len(), 1);
        assert_eq!(again.watch.due(NOW + HOUR), None);
    }
}

#[test]
fn a_thing_that_is_done_starts_nothing() {
    for why in ENDS {
        let outcome = call(Some(&ended(why)), asked(false), archived(), NOW).unwrap();
        assert_eq!(outcome.does, Does::IsDone, "{why:?}");
        assert_eq!(outcome.untold.0.len(), 1);
        let watch = restarted(&outcome.watch);
        assert_eq!(watch.due(NOW + HOUR), None, "no event follows");
        let answer = watch.response(true);
        assert_eq!(
            (answer.status, answer.stopped_because),
            (Status::Completed, Some(StoppedBecause::Done))
        );
        assert_eq!(answer.health.last_error.as_deref(), Some("C1 is archived"));
        assert!(answer.untold.is_empty(), "named once");
    }
    let new = call(None, asked(false), archived(), NOW);
    assert_eq!(new.unwrap_err(), "C1 is archived");
}

#[test]
fn a_running_watch_whose_thing_is_done_ends_with_its_last_event() {
    let mut running = watch(None, None);
    running.as_person = true;
    running.offer(&message("101.0", json!({})), 0);
    let outcome = call(Some(&running), asked(false), archived(), NOW).unwrap();
    assert!(outcome.untold.0.is_empty(), "an event follows");
    let last = outcome.watch.due(NOW).unwrap();
    assert!(last.final_event);
    assert_eq!(last.items.len(), 1);
}

/// It was archived or deleted. An error says nothing about whether it still is,
/// and the history of an archived channel can be read too.
#[test]
fn what_was_done_starts_again_only_when_slack_says_that_it_is_not() {
    let done = ended(StoppedBecause::Done);
    let why = call(Some(&done), asked(false), unclear(), NOW).unwrap_err();
    assert!(why.contains("no answer from Slack"), "{why}");
    let why = call(Some(&done), asked(false), readable(), NOW).unwrap_err();
    assert!(why.contains("missing_scope"), "{why}");
    let expired = ended(StoppedBecause::Expired);
    for standing in [unclear(), readable()] {
        let again = call(Some(&expired), asked(false), standing, NOW).unwrap();
        assert_eq!(again.does, Does::Starts);
    }
}

#[test]
fn a_running_watch_changes_only_who_reads() {
    let mut running = watch(None, None);
    running.offer(&message("101.0", json!({})), 0);
    let same = call(Some(&running), asked(false), open(), NOW).unwrap();
    assert_eq!((same.does, &same.watch), (Does::Nothing, &running));

    let person = call(Some(&running), asked(true), unclear(), NOW).unwrap();
    assert_eq!(person.does, Does::ReadsAsAnother);
    running.as_person = true;
    assert_eq!(person.watch, running, "what is held and seen stays");
}

#[test]
fn it_goes_back_to_the_bot_only_when_slack_lets_the_bot_read() {
    let mut running = watch(None, None);
    running.as_person = true;
    let why = call(Some(&running), asked(false), unclear(), NOW).unwrap_err();
    assert!(why.contains("goes on as the person"), "{why}");
    for standing in [open(), readable()] {
        let back = call(Some(&running), asked(false), standing, NOW).unwrap();
        assert_eq!(back.does, Does::ReadsAsAnother);
        assert!(!back.watch.as_person);
    }
}

#[test]
fn an_id_stands_for_one_thing_also_after_the_end() {
    let mut running = watch(None, None);
    let elsewhere = || Asked {
        thing: watch(Some("50.0"), None).thing,
        ..asked(false)
    };
    assert!(call(Some(&running), elsewhere(), open(), NOW).is_err());
    running.unwatch(0);
    let why = call(Some(&running), elsewhere(), open(), NOW).unwrap_err();
    assert!(why.contains("choose another one"), "{why}");
    let same = call(Some(&running), asked(false), open(), NOW).unwrap();
    assert_eq!(same.does, Does::Starts);
    assert!(same.untold.0.is_empty(), "nothing is untold after unwatch");
}
