//! What the person switched off, by conversation: nothing rings for it, and it
//! is told once when it is switched on while it still waits.

use super::How::{Quiet, Silent};
use super::Kind::{Done, Failed, Limit, NeedsYou};
use super::*;
use crate::notices::Asks;
use crate::notices::rest::PAUSE_MS;

fn with(off: &[(&'static str, Kind, How)]) -> World {
    let mut w = world();
    w.awake = vec!["mac"];
    w.off = off.to_vec();
    w.present("mac", 0, &[]);
    w
}

fn needs(w: &mut World, chat: &str, id: &str, raised_at: i64) {
    let items = Items::from([(id.to_owned(), one(ItemKind::Action, raised_at))]);
    w.hear(Event::Waits {
        chat: chat.into(),
        items,
    });
}

/// Every kind, in every way: only that one, and only in that conversation.
#[test]
fn what_is_off_makes_no_sound() {
    for kind in [NeedsYou, Failed, Limit, Done] {
        for how in [Quiet, Silent] {
            let mut w = with(&[("a", kind, how)]);
            for chat in ["a", "b"] {
                match kind {
                    // Its id is its own: what was told is known by that.
                    NeedsYou => w.waits(chat, &[&format!("of-{chat}")]),
                    kind => w.ended(chat, kind),
                };
                let next = w.now + MINUTE;
                w.at(next);
            }
            assert_eq!(w.rings().len(), 1, "{kind:?} {how:?}: {:?}", w.log);
            let of_a: Vec<&Action> = w
                .log
                .iter()
                .map(|(_, action)| action)
                .filter(|action| {
                    matches!(action, Action::Show { notice, .. } if notice.session_id == "a")
                })
                .collect();
            if how == Silent || kind == Done {
                assert!(of_a.is_empty(), "{kind:?} {how:?}: {of_a:?}");
                continue;
            }
            // On every open console, which is told to be quiet about it.
            let [Action::Show { notice, ring, all }] = of_a.as_slice() else {
                panic!("{kind:?}: {of_a:?}");
            };
            assert!(notice.quiet && *all && ring.is_none());
        }
    }
}

/// `notifications` is away, or does not answer: everything is loud.
#[test]
fn without_an_answer_it_rings() {
    let mut w = with(&[("a", NeedsYou, Silent), ("a", Failed, Silent)]);
    w.alone = true;
    w.waits("a", &["q1"]).at(MINUTE);
    w.waits("a", &[]).ended("a", Failed).at(2 * MINUTE);
    assert_eq!(w.rings().len(), 2);
    assert!(!w.last_shown().0.quiet);
}

/// It is asked when it is told, not when it began to wait.
#[test]
fn switched_off_in_the_two_seconds_before() {
    let mut w = with(&[]);
    w.waits("a", &["q1"]).at(SECOND);
    w.switch(&[("a", NeedsYou, Silent)]).at(HOUR);
    assert!(w.is_silent(), "{:?}", w.log);
}

#[test]
fn switched_on_while_it_waits_it_is_told_once() {
    let mut w = with(&[("a", NeedsYou, Silent)]);
    w.waits("a", &["q1"]).at(MINUTE);
    // What waits elsewhere changes, and all is compared again.
    w.waits("a", &["q1"]).restart().at(2 * MINUTE);
    assert!(w.is_silent(), "{:?}", w.log);
    w.present("mac", 0, &[]).switch(&[]).at(3 * MINUTE);
    w.switch(&[]).at(HOUR);
    assert_eq!(w.rings().len(), 1);
}

/// The same with one that every console showed, and nobody was there to read.
#[test]
fn one_that_was_shown_quietly_rings_when_it_is_switched_on() {
    let off: &[(&'static str, Kind, How)] = &[("a", NeedsYou, Quiet)];
    let mut w = with(off);
    w.waits("a", &["q1"]).at(10 * MINUTE);
    assert!(w.rings().is_empty());
    w.switch(off).at(11 * MINUTE);
    assert_eq!(w.log.len(), 1, "it is there already: {:?}", w.log);
    w.switch(&[]).at(HOUR);
    w.switch(&[]).at(2 * HOUR);
    assert_eq!(w.rings().len(), 1);
    assert!(!w.last_shown().0.quiet);
}

/// A console in use since then: the person has read it, and needs no sound.
#[test]
fn one_that_was_read_does_not_ring_when_it_is_switched_on() {
    let mut w = with(&[("a", NeedsYou, Quiet)]);
    w.waits("a", &["q1"]).at(MINUTE);
    w.present("mac", 0, &[]).switch(&[]).at(HOUR);
    assert!(w.rings().is_empty(), "{:?}", w.log);
}

/// `notifications` stops answering just as something is switched: what was
/// shown quietly does not ring for that.
#[test]
fn no_answer_is_no_switching_on() {
    let mut w = with(&[("a", NeedsYou, Quiet)]);
    w.waits("a", &["q1"]).at(MINUTE);
    w.alone = true;
    w.hear(Event::Switched).at(HOUR);
    assert!(w.rings().is_empty(), "{:?}", w.log);
}

#[test]
fn switched_off_it_goes_where_it_was_shown() {
    let mut w = with(&[]);
    w.waits("a", &["q1"]).ended("b", Failed).at(MINUTE);
    assert_eq!(w.rings().len(), 2);
    let off = [("a", NeedsYou, Silent), ("b", Failed, Silent)];
    w.switch(&off).at(2 * MINUTE);
    assert_eq!(w.taken_back(), 2);
    // The same question, and the person was told of it: no second sound.
    w.waits("a", &["q1"]).at(3 * MINUTE);
    assert_eq!(w.log.len(), 4);
    w.switch(&[]).at(HOUR);
    assert_eq!(w.rings().len(), 2);
    assert!(w.last_shown().2, "it still waits, so it is there again");
}

/// Nobody was there to hear of it before it was switched off, so it is news
/// when it is switched on.
#[test]
fn switched_off_before_anybody_heard() {
    let mut w = world();
    w.waits("a", &["q1"]).at(MINUTE);
    w.switch(&[("a", NeedsYou, Silent)]).at(2 * MINUTE);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(3 * MINUTE);
    assert!(w.rings().is_empty(), "{:?}", w.log);
    w.present("mac", 0, &[]).switch(&[]).at(HOUR);
    assert_eq!(w.rings().len(), 1);
}

/// A device was asked and says nothing. Meanwhile it was switched off, so the
/// next one is not asked.
#[test]
fn the_next_device_is_not_asked() {
    for how in [Quiet, Silent] {
        let mut w = with(&[]);
        w.awake = Vec::new();
        w.present("tablet", MINUTE, &[]);
        w.waits("a", &["q1"]).at(5 * SECOND);
        assert_eq!(w.rings().len(), 1);
        w.switch(&[("a", NeedsYou, how)]).at(HOUR);
        assert_eq!(w.rings().len(), 1, "{how:?}");
        // The same without the word that something was switched.
        let mut w = with(&[]);
        w.awake = Vec::new();
        w.present("tablet", MINUTE, &[]);
        w.waits("a", &["q1"]).at(5 * SECOND);
        w.off = vec![("a", NeedsYou, how)];
        w.at(HOUR);
        assert_eq!(w.rings().len(), 1, "{how:?}");
    }
}

/// Several turns that are done are one notice; the one that is off leaves it.
#[test]
fn one_of_a_bundle_is_switched_off() {
    let mut w = with(&[]);
    w.ended("a", Done).ended("b", Done).at(MINUTE);
    assert_eq!(w.last_shown().0.members(), ["a", "b"]);
    w.switch(&[("a", Done, Silent)]);
    assert_eq!(w.last_shown().0.members(), ["b"]);
    w.switch(&[("a", Done, Silent), ("b", Done, Silent)]);
    assert_eq!(w.taken_back(), 1);
    assert_eq!(w.rings().len(), 1);
}

/// A turn went on after it had failed, and is done: that the last one failed is
/// no longer true, also where "done" is off.
#[test]
fn what_is_off_still_ends_the_notice_before() {
    let mut w = with(&[("a", Done, Silent)]);
    w.ended("a", Failed).at(MINUTE);
    w.started("a").ended("a", Done).at(2 * MINUTE);
    assert_eq!((w.rings().len(), w.taken_back()), (1, 1));
}

/// What only the person can do rings once an hour. What is off was no sound, so
/// the next one after it is switched on is not held back.
#[test]
fn what_is_off_does_not_begin_the_hour() {
    for how in [Quiet, Silent] {
        let mut w = with(&[("a", NeedsYou, how)]);
        needs(&mut w, "a", "wake", T0);
        w.at(MINUTE);
        assert!(w.rings().is_empty());
        w.present("mac", 0, &[]).waits("a", &[]);
        w.switch(&[]).at(2 * MINUTE);
        needs(&mut w, "a", "sign", T0 + 2 * MINUTE);
        w.at(3 * MINUTE);
        assert_eq!(w.rings().len(), 1, "{how:?}: {:?}", w.log);
        assert_eq!(w.last_shown().0.asks, Some(Asks::Action));
        // From here on the hour holds.
        w.waits("a", &[]);
        needs(&mut w, "a", "call", T0 + 3 * MINUTE);
        w.at(4 * MINUTE);
        assert_eq!(w.rings().len(), 1, "{how:?}");
        w.at(2 * PAUSE_MS);
        assert_eq!(w.rings().len(), 2, "{how:?}");
    }
}

/// A restart of the harness, with `notifications` not there yet, rings for
/// nothing that is there already.
#[test]
fn a_restart_does_not_ring_for_what_is_quiet() {
    let mut w = with(&[("a", NeedsYou, Quiet)]);
    w.waits("a", &["q1"]).at(MINUTE);
    w.alone = true;
    w.restart().present("mac", 0, &[]).at(HOUR);
    assert!(w.rings().is_empty(), "{:?}", w.log);
}

/// An approval of a sub-agent waits without a sound, and the turn fails: that is
/// told now, beside it, and what waits is told when it is switched on.
#[test]
fn how_a_turn_ends_does_not_wait_for_what_is_off() {
    for how in [Quiet, Silent] {
        for (kind, off) in [(Failed, Done), (Done, Failed)] {
            let mut w = with(&[("a", NeedsYou, how), ("a", off, Silent)]);
            w.waits("a", &["q1"]).at(MINUTE);
            w.ended("a", kind).at(2 * MINUTE);
            let kinds: Vec<Kind> = w.rings().iter().map(|(_, _, kind)| *kind).collect();
            assert_eq!(kinds, [kind], "{how:?}");
            w.switch(&[]).at(HOUR);
            let kinds: Vec<Kind> = w.rings().iter().map(|(_, _, kind)| *kind).collect();
            assert_eq!(kinds, [kind, NeedsYou], "{how:?}");
        }
    }
}

/// Nobody was there, or the device that was asked is asleep, when it was
/// switched off. A device is there again once it is on: the sound is still due.
#[test]
fn a_sound_nobody_heard_is_due_when_it_is_on_again() {
    for how in [Quiet, Silent] {
        for asleep in [false, true] {
            let mut w = world();
            if asleep {
                w.present("mac", 0, &[]);
            }
            w.waits("a", &["q1"]).at(5 * SECOND);
            let asked = w.rings().len();
            assert_eq!(asked, usize::from(asleep));
            w.switch(&[("a", NeedsYou, how)]).at(HOUR);
            w.switch(&[]).at(HOUR + 5 * SECOND);
            w.awake = vec!["mac"];
            w.present("mac", 0, &[]).at(2 * HOUR);
            assert!(w.rings().len() > asked, "{how:?} {asleep}: {:?}", w.log);
            let heard = w.rings().len();
            w.switch(&[("a", NeedsYou, how)]).switch(&[]).at(3 * HOUR);
            assert_eq!(w.rings().len(), heard, "{how:?} {asleep}");
        }
    }
}

/// It rang, and is switched off and on, in whatever order: no second sound.
#[test]
fn off_and_on_does_not_ring_twice() {
    let mut w = with(&[]);
    w.waits("a", &["q1"]).at(MINUTE);
    for how in [Quiet, Silent, Quiet, Silent] {
        for off in [&[("a", NeedsYou, how)][..], &[("a", NeedsYou, Quiet)], &[]] {
            let next = w.now + MINUTE;
            w.switch(off).at(next);
        }
    }
    assert_eq!(w.rings().len(), 1, "{:?}", w.log);
}

/// An agent says the next thing only the person can do within the hour, and
/// switches its conversation off and on: the hour holds.
#[test]
fn switching_does_not_get_around_the_hour() {
    let mut w = with(&[]);
    needs(&mut w, "a", "wake", T0);
    w.at(MINUTE);
    for turn in 2..20 {
        w.waits("a", &[]).switch(&[("a", NeedsYou, Quiet)]);
        needs(&mut w, "a", "next", T0 + turn * MINUTE);
        w.at(turn * MINUTE);
        w.switch(&[]).at(turn * MINUTE + 10 * SECOND);
    }
    assert_eq!(w.rings().len(), 1, "{:?}", w.rings());
}

/// The harness was down when it was switched on.
#[test]
fn switched_on_while_the_harness_was_down() {
    let mut w = with(&[("a", NeedsYou, Quiet)]);
    w.waits("a", &["q1"]).at(MINUTE);
    w.off = Vec::new();
    w.restart().at(2 * MINUTE);
    w.present("mac", 0, &[]).at(HOUR);
    assert_eq!(w.rings().len(), 1, "{:?}", w.log);
}

/// Consoles are told when a notice turns quiet, or they would leave the system's
/// notice of it up.
#[test]
fn that_it_turned_quiet_is_a_change() {
    let mut w = with(&[]);
    w.waits("a", &["q1"]).at(MINUTE);
    let before = w.last_shown().0.revision;
    w.switch(&[("a", NeedsYou, Quiet)]);
    let (notice, ring, all) = w.last_shown();
    assert!(notice.quiet && notice.revision > before && notice.news <= before);
    assert_eq!((ring, all), (None, false));
    let before = notice.revision;
    w.switch(&[]);
    let (notice, ring, _) = w.last_shown();
    assert!(!notice.quiet && notice.revision > before && ring.is_none());
}

/// Two are due at once, and `notifications` answers for one and then no more:
/// the other one is loud.
#[test]
fn an_answer_for_one_of_two() {
    let mut w = with(&[("a", NeedsYou, Silent), ("b", NeedsYou, Silent)]);
    w.mute = vec![("b", NeedsYou)];
    w.waits("a", &["q1"]).waits("b", &["q2"]).at(MINUTE);
    assert_eq!(w.rings().len(), 1);
    assert_eq!(w.last_shown().0.session_id, "b");
}

/// The turn failed first, with nobody there to hear of it. A question that waits
/// without a sound does not take its place.
#[test]
fn a_quiet_question_leaves_a_failure_to_be_told() {
    for kind in [Failed, Done] {
        let mut w = world();
        w.off = vec![("a", NeedsYou, Quiet)];
        w.ended("a", kind).at(MINUTE);
        w.waits("a", &["q1"]).at(2 * MINUTE);
        w.awake = vec!["mac"];
        w.present("mac", 0, &[]).at(3 * MINUTE);
        let kinds: Vec<Kind> = w.rings().iter().map(|(_, _, kind)| *kind).collect();
        assert_eq!(kinds, [kind], "{:?}", w.log);
    }
}

/// The gate goes away for a while and is back with the same approval, all while
/// it is off: the sound is still due.
#[test]
fn what_is_off_goes_and_comes_back() {
    let mut w = with(&[("a", NeedsYou, Quiet)]);
    w.waits("a", &["q1"]).at(MINUTE);
    w.waits("a", &[]).at(2 * MINUTE);
    w.waits("a", &["q1"]).at(3 * MINUTE);
    assert!(w.rings().is_empty());
    w.switch(&[]).at(HOUR);
    assert_eq!(w.rings().len(), 1, "{:?}", w.log);
}

/// A device rings and never says so. It isn't asked again as often as somebody
/// switches off and on.
#[test]
fn switching_does_not_ask_the_same_device_again() {
    let mut w = with(&[]);
    w.awake = Vec::new();
    w.waits("a", &["q1"]).at(3 * SECOND);
    for _ in 0..10 {
        w.switch(&[("a", NeedsYou, Quiet)]).switch(&[]);
    }
    assert_eq!(w.rings().len(), 1, "{:?}", w.rings());
}

/// It rang, and says so only after it was switched off: nothing is due then. That
/// it showed the quiet one says nothing of a sound.
#[test]
fn a_device_that_says_it_after_it_was_switched_off() {
    for (of_the_loud_one, rings) in [(true, 1), (false, 2)] {
        let mut w = with(&[]);
        w.awake = Vec::new();
        w.present("tablet", MINUTE, &[]);
        w.waits("a", &["q1"]).at(3 * SECOND);
        let loud = w.last_shown().0.clone();
        w.switch(&[("a", NeedsYou, Quiet)]);
        let quiet = w.last_shown().0.clone();
        assert!(quiet.quiet && quiet.revision > loud.revision);
        let said = if of_the_loud_one { loud } else { quiet };
        w.hear(Event::Shown {
            device: "mac".into(),
            id: said.id,
            revision: said.revision,
        });
        w.awake = vec!["mac", "tablet"];
        w.switch(&[]).at(MINUTE);
        assert_eq!(w.rings().len(), rings, "{:?}", w.log);
    }
}

/// It is on screen, and not told yet that nobody is there: a console that loads
/// meanwhile hears that it is quiet.
#[test]
fn one_that_is_on_screen_is_listed_as_quiet() {
    let mut w = with(&[("a", NeedsYou, Quiet)]);
    w.waits("a", &["q1"]).at(MINUTE);
    w.present("mac", 0, &["a"]);
    w.waits("a", &["q1", "q2"]).at(MINUTE + 5 * SECOND);
    let listed = w.state.notices();
    assert!(!listed.is_empty() && listed.iter().all(|notice| notice.quiet));
}
