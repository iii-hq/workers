//! Devices that go silent and come back, a clock that is set back: the ways in which something that waits could be told to nobody, or
//! without end.

use super::*;

/// The console was given up, and shows it after all: it rings for it, once.
#[test]
fn a_console_that_speaks_late() {
    let mut w = world();
    w.present("laptop", 0, &[])
        .waits("a", &["q1"])
        .at(11 * SECOND);
    w.awake = vec!["laptop"];
    w.at(HOUR);
    let laptop = |at: i64| (at, "laptop", Kind::NeedsYou);
    assert_eq!(w.rings(), [laptop(2 * SECOND), laptop(12 * SECOND)]);
}

/// Everything is off on every device: each shows it, and that is all.
#[test]
fn with_every_device_off_it_is_shown_once() {
    let mut w = world();
    w.awake = vec!["mac", "tablet"];
    w.present_as("mac", 0, &[], SILENT);
    w.present_as("tablet", HOUR, &[], SILENT);
    w.waits("a", &["q1"]).at(HOUR);
    assert_eq!(w.log.len(), 1);
    assert!(w.last_shown().2, "on every console");
}

/// The connection was gone for half a minute, and the question came meanwhile.
#[test]
fn a_laptop_that_is_back_soon_rings() {
    let mut w = world();
    w.present("laptop", 0, &[]).at(10 * SECOND);
    w.waits("a", &["q1"]).at(40 * SECOND);
    w.awake = vec!["laptop"];
    w.present("laptop", 0, &[]).at(HOUR);
    let laptop = |at: i64| (at, "laptop", Kind::NeedsYou);
    assert_eq!(w.rings(), [laptop(12 * SECOND), laptop(40 * SECOND)]);
}

/// A console that says every half minute that it is there, and never that it
/// showed anything, does not ring for ever.
#[test]
fn a_console_that_never_says_it_showed_it() {
    let mut w = world();
    w.waits("a", &["q1"]);
    for half in 1..120 {
        w.present("odd", 0, &[]).at(half * 30 * SECOND);
    }
    assert_eq!(w.rings().len(), 3);
    // Back after a while, it does say so, and rings.
    w.at(2 * HOUR);
    w.awake = vec!["odd"];
    w.present("odd", 0, &[]).at(3 * HOUR);
    assert_eq!(w.rings().len(), 4);
}

/// The question was seen, and the turn ends while it still waits: that is told
/// when the question is settled.
#[test]
fn how_a_turn_ended_waits_for_the_question() {
    for (kind, pause) in [(Kind::Failed, 2), (Kind::Limit, 2), (Kind::Done, 4)] {
        let mut w = world();
        w.awake = vec!["mac"];
        w.present("mac", 0, &[]).waits("a", &["q1"]).at(10 * SECOND);
        w.ended("a", kind).at(HOUR);
        assert_eq!(w.rings().len(), 1);
        w.waits("a", &[]).at(2 * HOUR);
        assert_eq!(w.rings().len(), 2);
        assert_eq!(w.rings()[1], (HOUR + pause * SECOND, "mac", kind));
    }
}

/// It was held, so it has four seconds of its own: another one that is told
/// earlier does not take it along.
#[test]
fn what_was_held_gets_its_own_four_seconds() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.waits("a", &["q1"]).at(10 * SECOND);
    w.ended("a", Kind::Done).at(MINUTE);
    w.present("mac", 0, &[]).ended("b", Kind::Done);
    w.at(MINUTE + 3 * SECOND);
    w.waits("a", &[]).at(2 * MINUTE);
    let mut rings = w.rings();
    rings.retain(|ring| ring.2 == Kind::Done);
    let done = |at: i64| (at, "mac", Kind::Done);
    assert_eq!(
        rings,
        [done(MINUTE + 4 * SECOND), done(MINUTE + 7 * SECOND)]
    );
}

/// The console says so after its ten seconds: it rang there, and nobody else has
/// to.
#[test]
fn done_with_a_word_that_comes_late() {
    let mut w = world();
    w.present("mac", 0, &[])
        .ended("a", Kind::Done)
        .at(16 * SECOND);
    let notice = w.last_shown().0.clone();
    w.hear(Event::Shown {
        device: "mac".into(),
        id: notice.id,
        revision: notice.revision,
    });
    w.awake = vec!["tablet"];
    w.present("tablet", 0, &[]).at(HOUR);
    assert_eq!(w.rings(), [(4 * SECOND, "mac", Kind::Done)]);
}

/// The answer starts the next turn, or the person looked at it meanwhile.
#[test]
fn what_waited_for_the_question_may_be_no_news() {
    for (kind, looks) in [
        (Kind::Failed, true),
        (Kind::Failed, false),
        (Kind::Done, true),
        (Kind::Done, false),
    ] {
        let mut w = world();
        w.awake = vec!["mac"];
        w.present("mac", 0, &[]).waits("a", &["q1"]).at(10 * SECOND);
        w.ended("a", kind).at(HOUR);
        if looks {
            w.present("mac", 0, &["a"]).at(HOUR + MINUTE);
            w.waits("a", &[]);
        } else {
            w.waits("a", &[]).at(HOUR + SECOND);
            w.started("a");
        }
        w.at(2 * HOUR);
        assert_eq!(w.rings().len(), 1, "{kind:?} {looks}");
        assert!(w.state.notices().is_empty());
    }
}

/// No console says that it is there: today's never does. What is done does not
/// pile up until one comes.
#[test]
fn one_chat_a_day_for_three_weeks() {
    const DAY: i64 = 24 * HOUR;
    let mut w = world();
    for day in 0..21 {
        w.at(day * DAY).ended(&format!("c{day}"), Kind::Done);
        w.at(day * DAY + MINUTE);
        assert_eq!(w.state.open.len(), 1);
        assert_eq!(w.state.open[0].ends.len(), 1);
    }
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(21 * DAY);
    assert_eq!(w.rings().len(), 1);
    assert_eq!(w.last_shown().0.members(), ["c20"]);
    assert!(w.state.open.is_empty());
}

#[test]
fn each_chat_of_a_bundle_is_news_for_a_day() {
    let mut w = world();
    w.ended("a", Kind::Done).at(12 * HOUR);
    w.ended("b", Kind::Done).at(23 * HOUR);
    let notice = w.state.notices().remove(0);
    assert_eq!((notice.members().len(), notice.at_ms), (2, T0 + 12 * HOUR));
    w.at(25 * HOUR);
    let left = w.state.notices().remove(0);
    assert_eq!(left.members(), ["b"]);
    assert!(left.id == notice.id && left.revision > notice.revision);
    w.at(37 * HOUR);
    assert!(w.state.notices().is_empty());
}

/// "a" was told, "b" joins it with nobody there and is settled: that is no
/// reason to ring for "a" again.
#[test]
fn what_was_heard_does_not_ring_with_what_was_not() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[])
        .ended("a", Kind::Done)
        .at(10 * SECOND);
    w.gone("mac").ended("b", Kind::Done).at(20 * SECOND);
    assert_eq!(w.last_shown().0.members(), ["a", "b"]);
    w.started("b");
    let (chat, at) = ("b".to_owned(), T0 + w.now);
    w.hear(Event::Wrote { chat, at });
    w.present("mac", 0, &[]).at(MINUTE);
    assert_eq!(w.rings().len(), 1);
}

/// One of a bundle is settled while the console shows it. What the console says
/// is about the revision before, and counts.
#[test]
fn a_word_about_the_revision_before() {
    let mut w = world();
    w.present("mac", 0, &[]);
    w.ended("a", Kind::Done)
        .ended("b", Kind::Done)
        .at(5 * SECOND);
    let shown = w.last_shown().0.clone();
    let (chat, at) = ("a".to_owned(), T0 + w.now);
    w.hear(Event::Wrote { chat, at });
    assert!(w.last_shown().0.revision > shown.revision);
    w.hear(Event::Shown {
        device: "mac".into(),
        id: shown.id,
        revision: shown.revision,
    });
    w.present("tablet", HOUR, &[]).at(HOUR);
    assert_eq!(w.rings().len(), 1);
}

/// The first start, or the state was lost: approval-gate says a little later
/// what it held all along. That makes no sound, and what is new does.
#[test]
fn what_waited_before_a_lost_state_makes_no_sound() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.state = State::unknown_past(std::iter::empty(), T0);
    let approval = |raised_at: i64| {
        let kind = ItemKind::Approval;
        Items::from([(format!("ny_{raised_at}"), Waiting { kind, raised_at })])
    };
    w.present("mac", 0, &[]);
    let (chat, items) = ("a".to_owned(), approval(T0 - MINUTE));
    w.hear(Event::Waits { chat, items }).at(10 * SECOND);
    assert!(w.rings().is_empty());
    assert!(w.last_shown().2, "every console shows it");
    let (chat, items) = ("b".to_owned(), approval(T0 + 10 * SECOND));
    w.hear(Event::Waits { chat, items }).at(20 * SECOND);
    assert_eq!(w.rings(), [(12 * SECOND, "mac", Kind::NeedsYou)]);
}

/// The clock is set back by an hour in the two seconds of patience, with a
/// device in use: nobody can say any more when that was.
#[test]
fn a_clock_that_is_set_back_makes_nobody_wait() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(SECOND);
    w.set_back(HOUR).at(MINUTE - HOUR);
    assert_eq!(w.log[0].0, 2 * SECOND - HOUR);
    assert!(w.last_shown().2, "every console shows it");
}

/// It was seen on one device while another one is still waited for.
#[test]
fn what_was_noticed_is_told_nowhere_else() {
    let mut w = world();
    w.present("laptop", 0, &[])
        .waits("a", &["q1"])
        .at(5 * SECOND);
    w.awake = vec!["desk"];
    w.present("desk", 0, &["a"]).at(HOUR);
    assert_eq!(w.rings(), [(2 * SECOND, "laptop", Kind::NeedsYou)]);
}

/// Several wait, and the console that comes back is gone again at once: none of
/// them counts as told.
#[test]
fn every_one_that_waits_has_to_be_shown() {
    let mut w = world();
    w.waits("a", &["q1"]).waits("b", &["q2"]).at(HOUR);
    w.present("mac", 0, &[]).at(HOUR + 5 * MINUTE);
    assert!(w.state.nobody_heard(0) && w.state.nobody_heard(1));
    let before = w.rings().len();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(2 * HOUR);
    assert_eq!(w.rings().len(), before + 1, "one sound for both");
    assert!(!w.state.nobody_heard(0) && !w.state.nobody_heard(1));
}

fn not_taken(raised_at: i64) -> Event {
    raised(ItemKind::RelayFailed, raised_at)
}

fn raised(kind: ItemKind, raised_at: i64) -> Event {
    let waiting = Waiting { kind, raised_at };
    Event::Waits {
        chat: "a".into(),
        items: Items::from([("q1".into(), waiting)]),
    }
}

/// An answer the agent did not take, sent again, and not taken again.
#[test]
fn an_answer_that_is_not_taken_twice_is_news_twice() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).hear(not_taken(1)).at(10 * SECOND);
    w.hear(not_taken(1)).waits("a", &[]).at(20 * SECOND);
    assert_eq!(w.rings().len(), 1);
    w.hear(not_taken(2)).at(30 * SECOND);
    assert_eq!(w.rings().len(), 2);
}

/// "Wake your computer", and an hour later "plug the phone in": the same item,
/// something else to do. Said again in the same words it is the same.
#[test]
fn what_else_the_person_has_to_do_is_news() {
    let to_do = |since| raised(ItemKind::Action, since);
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).hear(to_do(1)).at(10 * SECOND);
    w.hear(to_do(1)).at(20 * SECOND);
    assert_eq!(w.rings().len(), 1);
    w.hear(to_do(2)).at(30 * SECOND);
    assert_eq!(w.rings().len(), 2, "in other words");
    w.waits("a", &[])
        .at(40 * SECOND)
        .hear(to_do(3))
        .at(50 * SECOND);
    assert_eq!(w.rings().len(), 3, "after the first was done");
}

/// It went before anybody heard it. Back again, it is as new as it was.
#[test]
fn what_nobody_heard_is_new_when_it_comes_back() {
    let mut w = world();
    w.waits("a", &["q1"]).at(10 * SECOND);
    w.waits("a", &[]).at(20 * SECOND);
    w.waits("a", &["q1"]).at(30 * SECOND);
    assert!(w.rings().is_empty());
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(MINUTE);
    assert_eq!(w.rings(), [(30 * SECOND, "mac", Kind::NeedsYou)]);
}

/// Something new in a notice that is out, while it is on screen on one device
/// and another one comes: told there, it is not told again a minute later.
#[test]
fn on_screen_here_and_told_there() {
    let mut w = world();
    w.awake = vec!["desk", "mac"];
    w.waits("a", &["q1"]).at(10 * SECOND);
    w.present("mac", 10 * SECOND, &["a"]);
    w.waits("a", &["q1", "q2"]).at(20 * SECOND);
    let revision = w.last_shown().0.revision;
    w.present("desk", 0, &[]).at(HOUR);
    let rings = |action: &Action| match action {
        Action::Show {
            notice,
            ring: Some(_),
            ..
        } => notice.revision == revision,
        _ => false,
    };
    let rang = w.log.iter().filter(|(_, action)| rings(action)).count();
    assert_eq!(rang, 1);
}
