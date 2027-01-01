use super::super::tests::{Desk, about, own, withdraw};
use super::*;
use crate::decide::{Event, SHOWN_MS};

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;

fn desk() -> Desk {
    let mut desk = Desk::new();
    desk.rules.way = Some("ntfy::tell".into());
    desk
}

fn calls(desk: &Desk) -> Vec<(Op, String, u64)> {
    let calls = desk.actions.iter().filter_map(|action| match action {
        Action::Way(call) => Some((call.op, call.id.clone(), call.revision)),
        _ => None,
    });
    calls.collect()
}

fn call(desk: &Desk) -> (Op, String, u64) {
    let calls = calls(desk);
    assert_eq!(calls.len(), 1, "{:?}", desk.actions);
    calls[0].clone()
}

fn answer(desk: &mut Desk, (op, id, revision): (Op, String, u64), reached: Reached) {
    desk.step(Event::Way {
        id,
        op,
        revision,
        reached,
    });
}

fn is_quiet(desk: &Desk) -> bool {
    calls(desk).is_empty() && desk.ringing().is_none()
}

#[test]
fn with_nobody_at_a_device_the_way_is_told_and_no_device_rings() {
    let mut desk = desk();
    desk.here("mac", Some(10 * MINUTE), &[]);
    desk.send("a", Urgency::Normal);
    let sent = call(&desk);
    assert_eq!(sent.0, Op::Send);
    assert_eq!(desk.ringing(), None);
    assert_eq!(desk.outcome, Some(crate::decide::Outcome::Told));
    answer(&mut desk, sent, Reached::Sent);
    // Somebody is back: it rang already.
    desk.after(MINUTE).here("mac", Some(0), &[]);
    assert!(is_quiet(&desk), "{:?}", desk.actions);
}

#[test]
fn the_device_in_use_rings_and_the_way_hears_nothing() {
    let mut desk = desk();
    desk.here("mac", Some(0), &[]).send("a", Urgency::Normal);
    assert_eq!(desk.ringing().as_deref(), Some("mac"));
    assert!(calls(&desk).is_empty());
    desk.confirm().after(10 * MINUTE).step(Event::Tick);
    assert!(is_quiet(&desk));
}

#[test]
fn a_device_that_does_not_say_that_it_showed_it_is_followed_by_the_way() {
    let mut desk = desk();
    desk.here("mac", Some(0), &[]).send("a", Urgency::Normal);
    desk.after(SHOWN_MS).step(Event::Tick);
    assert_eq!(call(&desk).0, Op::Send);
}

#[test]
fn an_urgent_one_goes_on_to_the_way_when_nobody_reacts() {
    let mut desk = desk();
    desk.here("mac", Some(0), &[]).send("a", Urgency::Urgent);
    desk.confirm().after(REACTION_MS - 1).step(Event::Tick);
    assert!(is_quiet(&desk));
    desk.after(1).step(Event::Tick);
    assert_eq!(call(&desk).0, Op::Send);

    // Somebody used the device after it was shown.
    let mut desk = self::desk();
    desk.here("mac", Some(0), &[]).send("a", Urgency::Urgent);
    desk.confirm().after(30 * SECOND).here("mac", Some(0), &[]);
    desk.after(REACTION_MS).step(Event::Tick);
    assert!(is_quiet(&desk));
}

#[test]
fn a_silent_one_never_goes_there() {
    let mut desk = desk();
    desk.send("a", Urgency::Low);
    assert!(is_quiet(&desk));
}

/// Consoles say every half minute that they are there. Until then nobody can
/// say that nobody is.
#[test]
fn after_a_start_it_waits_for_the_devices() {
    let mut desk = desk();
    desk.restart().send("a", Urgency::Normal);
    assert!(is_quiet(&desk));
    desk.after(30 * SECOND).here("mac", Some(0), &[]);
    assert_eq!(desk.ringing().as_deref(), Some("mac"));
    desk.confirm().after(5 * MINUTE).step(Event::Tick);
    assert!(is_quiet(&desk));

    let mut desk = self::desk();
    desk.restart().send("a", Urgency::Normal);
    desk.after(THERE_MS).step(Event::Tick);
    assert_eq!(call(&desk).0, Op::Send);
}

#[test]
fn what_is_over_is_taken_back_there() {
    let mut desk = desk();
    desk.send("a", Urgency::Normal);
    let sent = call(&desk);
    answer(&mut desk, sent.clone(), Reached::Sent);
    desk.step(withdraw("a"));
    let back = call(&desk);
    assert_eq!((back.0, &back.1), (Op::TakeBack, &sent.1));
    assert!(back.2 > sent.2);
    // It rings nothing, so it is tried until it is surely done.
    for reached in [Reached::Unknown, Reached::Refused] {
        answer(&mut desk, back.clone(), reached);
        assert!(is_quiet(&desk));
        desk.after(LONGEST_PAUSE_MS).step(Event::Tick);
        assert_eq!(call(&desk), back);
    }
    answer(&mut desk, back, Reached::Sent);
    desk.after(DAY_MS).step(Event::Tick);
    assert!(is_quiet(&desk) && desk.state.lines.is_empty());
}

#[test]
fn it_is_over_while_the_way_is_being_told() {
    for (reached, taken_back) in [
        (Reached::Sent, true),
        (Reached::Unknown, true),
        (Reached::Refused, false),
    ] {
        let mut desk = desk();
        desk.send("a", Urgency::Normal);
        let sent = call(&desk);
        desk.step(withdraw("a"));
        assert!(is_quiet(&desk), "one after the other");
        answer(&mut desk, sent, reached);
        assert_eq!(calls(&desk).len(), usize::from(taken_back), "{reached:?}");
        assert_eq!(desk.state.lines.is_empty(), !taken_back);
    }
}

#[test]
fn a_refusal_is_tried_again_and_then_a_device_rings() {
    let mut desk = desk();
    desk.here("mac", Some(10 * MINUTE), &[]);
    desk.send("a", Urgency::Normal);
    let mut tries = 0;
    let start = desk.now;
    while desk.ringing().is_none() {
        if let Some(sent) = calls(&desk).pop() {
            tries += 1;
            answer(&mut desk, sent, Reached::Refused);
        }
        desk.after(5 * SECOND).step(Event::Tick);
        assert!(desk.now < start + 5 * MINUTE, "nobody rings");
    }
    assert!((2..=5).contains(&tries), "{tries}");
    assert_eq!(desk.ringing().as_deref(), Some("mac"));
    assert!(desk.state.lines.is_empty());
}

#[test]
fn a_lost_answer_may_have_rung() {
    let mut desk = desk();
    desk.send("a", Urgency::Normal);
    let sent = call(&desk);
    answer(&mut desk, sent, Reached::Unknown);
    desk.after(HOUR).step(Event::Tick);
    assert!(is_quiet(&desk));
    desk.here("mac", Some(0), &[]);
    assert!(is_quiet(&desk));
}

const HOUR: i64 = 60 * MINUTE;

/// The call was made and the process is gone before its answer.
#[test]
fn a_restart_in_the_middle_of_a_call() {
    let mut desk = desk();
    desk.send("a", Urgency::Normal);
    assert_eq!(call(&desk).0, Op::Send);
    desk.restart();
    desk.after(HOUR).step(Event::Tick);
    assert!(is_quiet(&desk), "it may have rung");
    desk.step(withdraw("a"));
    let back = call(&desk);
    assert_eq!(back.0, Op::TakeBack);
    desk.restart();
    desk.after(HOUR).step(Event::Tick);
    assert_eq!(call(&desk), back, "it is made again");
}

/// Somebody is there before the next try: they hear it once, from the device.
#[test]
fn a_device_that_is_back_before_the_next_try() {
    let mut desk = desk();
    desk.send("a", Urgency::Normal);
    let sent = call(&desk);
    answer(&mut desk, sent, Reached::Refused);
    desk.after(5 * SECOND).here("mac", Some(0), &[]);
    assert_eq!(desk.ringing().as_deref(), Some("mac"));
    desk.confirm().after(5 * MINUTE).step(Event::Tick);
    assert!(is_quiet(&desk));
}

#[test]
fn a_device_that_is_back_while_the_way_is_told_does_not_ring_too() {
    let mut desk = desk();
    desk.send("a", Urgency::Normal);
    let sent = call(&desk);
    desk.after(SECOND).here("mac", Some(0), &[]);
    assert!(is_quiet(&desk));
    answer(&mut desk, sent, Reached::Sent);
    desk.after(MINUTE).here("mac", Some(0), &[]);
    assert!(is_quiet(&desk));
}

/// It is switched off, or another one is on. The old one is called for nothing
/// more, not for a take-back either.
#[test]
fn a_way_that_is_off_is_never_called() {
    for other in [None, Some("other::tell".to_string())] {
        let mut desk = desk();
        for key in ["a", "b", "c"] {
            desk.send(key, Urgency::Normal);
            let sent = call(&desk);
            let refused = key == "b";
            let reached = if refused {
                Reached::Refused
            } else {
                Reached::Sent
            };
            answer(&mut desk, sent, reached);
        }
        desk.step(withdraw("c"));
        let back = call(&desk);
        answer(&mut desk, back, Reached::Refused);
        desk.rules.way = other.clone();
        desk.step(withdraw("a"));
        for _ in 0..100 {
            assert!(calls(&desk).is_empty(), "{other:?}: {:?}", desk.actions);
            desk.after(20 * MINUTE).step(Event::Tick);
        }
        assert!(desk.state.lines.is_empty());
    }
}

#[test]
fn in_a_quiet_hour_only_what_the_person_let_through() {
    let mut desk = desk();
    desk.rules.quiet = true;
    desk.rules.but = vec!["needs-you".into()];
    desk.send("a", Urgency::Urgent);
    assert!(calls(&desk).is_empty(), "urgent is what the sender says");
    let topic = |topic: &str| {
        Event::Send(crate::decide::Sending {
            topic: Some(topic.into()),
            ..about(topic, Urgency::Normal)
        })
    };
    desk.step(topic("build-red"));
    assert!(calls(&desk).is_empty());
    desk.step(own("b", Urgency::Urgent));
    assert_eq!(call(&desk).0, Op::Send);
}

/// The hour began between the refusal and the next try.
#[test]
fn a_try_does_not_fall_into_a_quiet_hour() {
    let mut desk = desk();
    desk.send("a", Urgency::Normal);
    let sent = call(&desk);
    answer(&mut desk, sent, Reached::Refused);
    desk.rules.quiet = true;
    desk.after(MINUTE).step(Event::Tick);
    assert!(calls(&desk).is_empty());
}

#[test]
fn sounds_there_count_with_the_others() {
    let mut desk = desk();
    let mut sent = 0;
    for nth in 0..20 {
        let of_agent = crate::decide::Sending {
            by_agent: true,
            ..about(&format!("k{nth}"), Urgency::Normal)
        };
        desk.after(SECOND).step(Event::Send(of_agent));
        for call in calls(&desk) {
            sent += 1;
            answer(&mut desk, call, Reached::Sent);
        }
    }
    assert_eq!(sent, crate::decide::MOST_OF_CHAT);
}

#[test]
fn sent_again_with_a_sound_it_goes_there_again_under_the_same_id() {
    let mut desk = desk();
    desk.send("a", Urgency::Normal);
    let first = call(&desk);
    answer(&mut desk, first.clone(), Reached::Sent);
    desk.send("a", Urgency::Normal);
    assert!(calls(&desk).is_empty());
    let again = crate::decide::Sending {
        again: true,
        ..about("a", Urgency::Normal)
    };
    desk.step(Event::Send(again));
    let second = call(&desk);
    assert_eq!(second.1, first.1);
    assert!(second.2 > first.2);
}

/// An answer that comes when something newer is wanted, or twice.
#[test]
fn an_answer_nobody_waits_for_changes_nothing() {
    let mut desk = desk();
    desk.send("a", Urgency::Normal);
    let sent = call(&desk);
    answer(&mut desk, sent.clone(), Reached::Sent);
    let before = desk.state.clone();
    answer(&mut desk, sent.clone(), Reached::Refused);
    answer(&mut desk, (Op::Send, "nobody".into(), 1), Reached::Sent);
    assert!(desk.state.is_the_same_on_disk(&before));
    assert!(is_quiet(&desk));
}

/// Two wait for the devices after a start. A console nobody uses says that it is
/// there: both still go to the way.
#[test]
fn a_console_nobody_uses_takes_no_sound_away_from_the_way() {
    let mut desk = desk();
    desk.restart().send("a", Urgency::Normal);
    desk.send("b", Urgency::Urgent);
    desk.after(30 * SECOND).here("mac", Some(HOUR), &[]);
    assert!(is_quiet(&desk));
    desk.after(THERE_MS).step(Event::Tick);
    assert_eq!(calls(&desk).len(), 2, "{:?}", desk.actions);
}

/// Seen on a console that made no sound for it: the next try is not made.
#[test]
fn what_was_seen_before_the_next_try_is_not_sent() {
    let mut desk = desk();
    desk.here("mac", Some(10 * MINUTE), &[]);
    desk.send("a", Urgency::Urgent);
    let sent = call(&desk);
    answer(&mut desk, sent.clone(), Reached::Refused);
    let shown = Event::Shown {
        device: "mac".into(),
        id: sent.1,
        revision: sent.2,
    };
    desk.step(shown).after(5 * SECOND);
    desk.here("mac", Some(0), &[])
        .after(5 * MINUTE)
        .step(Event::Tick);
    assert!(is_quiet(&desk), "{:?}", desk.actions);
}

/// Somebody came back while the way was being told, and it refuses.
#[test]
fn a_refusal_with_somebody_there_rings_at_once() {
    let mut desk = desk();
    desk.send("a", Urgency::Normal);
    let sent = call(&desk);
    desk.after(SECOND).here("mac", Some(0), &[]);
    assert!(is_quiet(&desk));
    answer(&mut desk, sent, Reached::Refused);
    assert_eq!(desk.ringing().as_deref(), Some("mac"));
    desk.confirm().after(5 * MINUTE).step(Event::Tick);
    assert!(is_quiet(&desk));
}

/// The way was gone when it was to be told: a device does it. Of what was
/// switched off meanwhile nobody hears.
#[test]
fn without_the_way_a_device_rings_and_for_what_is_off_none_does() {
    for (reached, rings) in [(Reached::NoWay, true), (Reached::Off, false)] {
        let mut desk = desk();
        desk.here("mac", Some(10 * MINUTE), &[]);
        desk.send("a", Urgency::Normal);
        let sent = call(&desk);
        answer(&mut desk, sent, reached);
        assert_eq!(desk.ringing().is_some(), rings, "{reached:?}");
        desk.after(HOUR).step(Event::Tick);
        assert!(calls(&desk).is_empty());
    }
}

/// What was due before the start waits for the devices too.
#[test]
fn what_was_waiting_before_a_start_waits_for_the_devices() {
    let mut desk = desk();
    desk.here("mac", Some(0), &[]).send("a", Urgency::Urgent);
    desk.confirm().after(REACTION_MS + MINUTE).restart();
    desk.step(Event::Tick);
    assert!(is_quiet(&desk));
    desk.after(THERE_MS).step(Event::Tick);
    assert_eq!(call(&desk).0, Op::Send);

    let mut desk = self::desk();
    desk.send("a", Urgency::Normal);
    let sent = call(&desk);
    answer(&mut desk, sent.clone(), Reached::Refused);
    desk.after(MINUTE).restart().step(Event::Tick);
    assert!(is_quiet(&desk));
    desk.after(THERE_MS).step(Event::Tick);
    assert_eq!(call(&desk), sent);
}

/// Many wait for the devices after a start, and a quiet hour begins: a console
/// makes no more sounds of them than of any others.
#[test]
fn what_waited_after_a_start_rings_no_more_often_than_the_rest() {
    let mut desk = desk();
    desk.restart();
    for nth in 0..20 {
        let of_agent = crate::decide::Sending {
            by_agent: true,
            ..about(&format!("k{nth}"), Urgency::Normal)
        };
        desk.step(Event::Send(of_agent));
    }
    desk.here("mac", Some(HOUR), &[]);
    desk.rules.quiet = true;
    desk.after(THERE_MS).step(Event::Tick);
    let sounds = desk
        .actions
        .iter()
        .filter(|action| matches!(action, Action::Show { ring: Some(_), .. }));
    assert_eq!(sounds.count(), crate::decide::MOST_OF_CHAT);
}

/// It was sent again to ring once more, while the way was still being told.
#[test]
fn an_answer_to_the_call_before_is_none_to_the_news() {
    let mut desk = desk();
    desk.here("mac", Some(HOUR), &[]);
    desk.send("a", Urgency::Normal);
    let first = call(&desk);
    let again = crate::decide::Sending {
        again: true,
        ..about("a", Urgency::Normal)
    };
    desk.step(Event::Send(again));
    assert!(calls(&desk).is_empty());
    answer(&mut desk, first, Reached::Sent);
    let second = call(&desk);
    answer(&mut desk, second, Reached::NoWay);
    assert_eq!(desk.ringing().as_deref(), Some("mac"));
}

#[test]
fn a_take_back_says_what_it_was_about() {
    let mut desk = desk();
    desk.step(own("a", Urgency::Urgent));
    let sent = call(&desk);
    answer(&mut desk, sent, Reached::Sent);
    desk.step(withdraw("a"));
    let topic = desk.actions.iter().find_map(|action| match action {
        Action::Way(call) => call.own_topic.clone(),
        _ => None,
    });
    assert_eq!(topic.as_deref(), Some("needs-you"));
}

/// A way that never manages to take anything back.
#[test]
fn what_is_not_taken_back_does_not_pile_up() {
    let mut desk = desk();
    for nth in 0..crate::decide::MOST_LINES + 20 {
        let key = format!("k{nth}");
        desk.after(REACTION_MS).send(&key, Urgency::Normal);
        for sent in calls(&desk) {
            let refused = sent.0 == Op::TakeBack;
            let reached = if refused {
                Reached::Refused
            } else {
                Reached::Sent
            };
            answer(&mut desk, sent, reached);
        }
        desk.step(withdraw(&key));
        for back in calls(&desk) {
            answer(&mut desk, back, Reached::Refused);
        }
        assert!(desk.state.lines.len() <= crate::decide::MOST_LINES);
    }
}

/// A call that was written down as made, and was not: the write was in doubt.
#[test]
fn a_call_that_was_not_made_is_made() {
    let mut desk = desk();
    desk.send("a", Urgency::Normal);
    let sent = call(&desk);
    let now = desk.now;
    desk.state.only_made(|_, _, _| true, now);
    desk.step(Event::Tick);
    assert!(calls(&desk).is_empty(), "it is on its way");
    desk.state.only_made(|_, _, _| false, now);
    desk.step(Event::Tick);
    assert_eq!(call(&desk), sent);
}
