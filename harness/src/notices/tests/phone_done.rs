//! What is done has one sound: on a console or on the phone. A send that may have
//! been lost is worth a second one.

use super::phone_cases::refuse_until;
use super::*;

/// Done, refused by the phone, and then somebody is at a console: it rings
/// there, and the phone is left alone. Only if that console never says that it
/// showed it, the phone is asked again.
#[test]
fn done_is_told_on_the_console_or_on_the_phone() {
    for shows_it in [true, false] {
        let mut w = with_phone(PhoneChoice::All);
        w.ended("a", Kind::Done).at(4 * SECOND);
        w.phone_says(Answer::Refused).at(10 * SECOND);
        if shows_it {
            w.awake = vec!["mac"];
        }
        w.present("mac", 0, &[]).at(MINUTE);
        assert_eq!(w.rings(), [(10 * SECOND, "mac", Kind::Done)]);
        let again = (24 * SECOND, Op::Send);
        assert_eq!(w.phoned()[1..], if shows_it { vec![] } else { vec![again] });
    }
}

/// The phone's next try falls into the seconds a console has to say that it
/// showed it: it waits for that word.
#[test]
fn done_with_a_console_that_is_slow_to_say_so() {
    let mut w = with_phone(PhoneChoice::All);
    w.ended("a", Kind::Done).at(4 * SECOND);
    w.phone_says(Answer::Refused).at(20 * SECOND);
    w.present("mac", 0, &[]).at(26 * SECOND);
    let notice = w.last_shown().0.clone();
    w.hear(Event::Shown {
        device: "mac".into(),
        id: notice.id,
        revision: notice.revision,
    });
    w.at(HOUR);
    assert_eq!(w.rings(), [(20 * SECOND, "mac", Kind::Done)]);
    assert_eq!(w.phoned(), [(4 * SECOND, Op::Send)]);
}

/// A console opens with nobody at it: that is no reason to give up on the phone.
#[test]
fn done_with_a_console_nobody_uses() {
    let mut w = with_phone(PhoneChoice::All);
    w.awake = vec!["desk"];
    w.ended("a", Kind::Done).at(4 * SECOND);
    w.phone_says(Answer::Refused).at(10 * SECOND);
    w.present("desk", HOUR, &[]).at(MINUTE);
    assert!(w.rings().is_empty());
    let sends = [(4 * SECOND, Op::Send), (24 * SECOND, Op::Send)];
    assert_eq!(w.phoned(), sends);
}

/// It says so after its ten seconds: the phone is left alone all the same.
#[test]
fn done_with_a_console_that_says_so_too_late() {
    let mut w = with_phone(PhoneChoice::All);
    w.ended("a", Kind::Done).at(4 * SECOND);
    w.phone_says(Answer::Refused).at(5 * SECOND);
    w.present("mac", 0, &[]).at(16 * SECOND);
    let notice = w.last_shown().0.clone();
    w.hear(Event::Shown {
        device: "mac".into(),
        id: notice.id,
        revision: notice.revision,
    });
    w.at(HOUR);
    assert_eq!(w.phoned().len(), 1);
}

/// The ten minutes count from when it may be told, not from the end of the turn.
#[test]
fn done_that_was_held_still_reaches_the_phone() {
    let mut w = with_phone(PhoneChoice::All);
    w.waits("a", &["q1"]).at(2 * SECOND);
    w.phone_says(Answer::Sent).ended("a", Kind::Done).at(HOUR);
    w.waits("a", &[]);
    w.phone_says(Answer::Sent).at(2 * HOUR);
    let calls = [
        (2 * SECOND, Op::Send),
        (HOUR, Op::TakeBack),
        (HOUR + 4 * SECOND, Op::Send),
    ];
    assert_eq!(w.phoned(), calls);
}

/// The phone has "a", and refuses "b" with it until that is worth nothing any
/// more: the next console tells of it.
#[test]
fn done_that_the_phone_never_took() {
    let mut w = with_phone(PhoneChoice::All);
    w.ended("a", Kind::Done).at(4 * SECOND);
    w.phone_says(Answer::Sent).at(10 * SECOND);
    w.ended("b", Kind::Done).at(14 * SECOND);
    refuse_until(&mut w, HOUR);
    w.at(HOUR);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(2 * HOUR);
    assert_eq!(w.rings(), [(HOUR, "mac", Kind::Done)]);
}

/// "b" waits for the call about "a" to end, and the phone is switched off
/// meanwhile: it does not have "b", so the next console tells of it.
#[test]
fn done_when_the_phone_is_switched_off() {
    let mut w = with_phone(PhoneChoice::All);
    w.ended("a", Kind::Done).at(4 * SECOND);
    w.ended("b", Kind::Done).at(9 * SECOND);
    w.rules.wants = PhoneChoice::Off;
    w.phone_says(Answer::Sent).at(MINUTE);
    assert_eq!(w.phoned().len(), 1);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(HOUR);
    assert_eq!(w.rings(), [(MINUTE, "mac", Kind::Done)]);
}

/// The phone has "a", "b" is done in quiet hours, and in the morning a console
/// opens before anybody is at it. The phone's time is over: the console rings.
#[test]
fn done_in_quiet_hours_with_an_earlier_one_on_the_phone() {
    let mut w = with_phone(PhoneChoice::All);
    w.ended("a", Kind::Done).at(4 * SECOND);
    w.phone_says(Answer::Sent).at(10 * SECOND);
    w.rules.quiet = true;
    w.ended("b", Kind::Done).at(8 * HOUR);
    w.rules.quiet = false;
    w.awake = vec!["desk"];
    w.present("desk", HOUR, &[]).at(9 * HOUR);
    assert_eq!(w.rings(), [(8 * HOUR, "desk", Kind::Done)]);
    assert_eq!(w.phoned().len(), 1);
}

/// The phone rang for "a", and refuses "b" that joined it. "b" is opened: there
/// is nothing left to ring for.
#[test]
fn done_that_the_phone_told_already() {
    let mut w = with_phone(PhoneChoice::All);
    w.ended("a", Kind::Done).at(4 * SECOND);
    w.phone_says(Answer::Sent).at(10 * SECOND);
    w.ended("b", Kind::Done).at(14 * SECOND);
    w.phone_says(Answer::Refused).at(20 * SECOND);
    let (chat, at) = ("b".to_owned(), T0 + w.now);
    w.hear(Event::Wrote { chat, at }).at(HOUR);
    assert_eq!(w.phoned().len(), 2);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(2 * HOUR);
    assert!(w.rings().is_empty());
}

/// "b" joins while the phone is still being asked for "a", and is opened then:
/// whether anybody heard of "a" is what the phone says to that.
#[test]
fn done_while_the_phone_is_asked_for_an_earlier_one() {
    for (answer, calls) in [(Answer::Refused, 3), (Answer::Sent, 2)] {
        let mut w = with_phone(PhoneChoice::All);
        w.ended("a", Kind::Done).at(4 * SECOND);
        w.ended("b", Kind::Done).at(9 * SECOND);
        assert_eq!(w.phoned().len(), 1, "one call at a time");
        w.phone_says(answer);
        assert_eq!(w.phoned().len(), 2);
        let (chat, at) = ("b".to_owned(), T0 + w.now);
        w.hear(Event::Wrote { chat, at });
        w.phone_says(Answer::Refused).at(MINUTE);
        assert_eq!(w.phoned().len(), calls, "{answer:?}");
    }
}

/// Somebody comes while the phone is being asked: they are told if it says no.
#[test]
fn done_while_the_phone_is_asked() {
    for (first, answer, rings) in [
        (None, Answer::Sent, 0),
        (None, Answer::Refused, 1),
        (Some(Answer::Refused), Answer::Sent, 0),
        (Some(Answer::Refused), Answer::Refused, 1),
    ] {
        let mut w = with_phone(PhoneChoice::All);
        w.awake = vec!["mac"];
        w.ended("a", Kind::Done).at(4 * SECOND);
        if let Some(first) = first {
            w.phone_says(first).at(24 * SECOND);
        }
        let asked = w.phoned().len();
        w.present("mac", 0, &[]).at(26 * SECOND);
        assert!(w.rings().is_empty());
        w.phone_says(answer).at(HOUR);
        assert_eq!(w.rings().len(), rings, "{first:?} {answer:?}");
        assert_eq!(w.phoned().len(), asked);
    }
}
