//! The phone beside the consoles: who gets it, what happens when one of them says
//! nothing, and a restart in the middle.

use super::*;

/// Every call that is under way is answered with "sent".
fn answer_all(w: &mut World) {
    let calls: Vec<phone::Call> = w.calls().iter().map(|(_, call)| (*call).clone()).collect();
    for call in calls {
        w.hear(Event::Phone {
            id: call.id,
            call: (call.op, call.revision),
            answer: Answer::Sent,
        });
    }
}

#[test]
fn n10_on_screen_with_somebody_there_it_makes_none() {
    let mut w = with_phone(PhoneChoice::All);
    w.awake = vec!["mac", "tablet"];
    w.present("mac", 0, &["a"])
        .present("tablet", HOUR, &[])
        .ended("a", Kind::Done)
        .waits("a", &["q1"])
        .at(20 * SECOND)
        .present("mac", 0, &["a"])
        .at(HOUR);
    assert!(w.is_silent(), "{:?}", w.log);
}

/// On screen, and nobody touches that device: it isn't seen, and the phone gets
/// it two minutes after it came.
#[test]
fn n10_n13_on_screen_with_nobody_there_goes_to_the_phone() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.awake = vec!["mac"];
    w.present("mac", 10 * SECOND, &["a"])
        .waits("a", &["q1"])
        .at(119 * SECOND);
    assert!(w.is_silent(), "{:?}", w.log);
    w.at(HOUR);
    assert_eq!(w.phoned(), [(120 * SECOND, Op::Send)]);
    assert!(w.rings().is_empty());
}

#[test]
fn n11_only_the_device_in_use_rings() {
    let mut w = with_phone(PhoneChoice::All);
    w.awake = vec!["desk", "laptop", "tablet"];
    w.present("desk", HOUR, &["a"])
        .present("tablet", 5 * MINUTE, &[])
        .present("laptop", 30 * SECOND, &["b"])
        .ended("a", Kind::Done)
        .at(MINUTE);
    assert_eq!(w.rings(), [(4 * SECOND, "laptop", Kind::Done)]);
    assert!(!w.last_shown().2, "nowhere else");
    assert!(w.phoned().is_empty());
}

/// An open tab alone is never in use, whatever it has on screen.
#[test]
fn n12_n33_with_nobody_there_it_is_the_phone_at_once() {
    let mut w = with_phone(PhoneChoice::All);
    w.awake = vec!["desk", "laptop"];
    w.present("desk", 3 * HOUR, &["a"])
        .present("laptop", 5 * MINUTE, &[])
        .waits("a", &["q1"])
        .ended("b", Kind::Done)
        .at(MINUTE);
    assert_eq!(w.phoned(), [(2 * SECOND, Op::Send), (4 * SECOND, Op::Send)]);
    assert!(w.rings().is_empty());
}

#[test]
fn n12_a_phone_that_wants_no_done_leaves_it_to_the_devices() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.awake = vec!["desk"];
    w.present("desk", HOUR, &[]).ended("a", Kind::Done).at(HOUR);
    assert_eq!(w.rings(), [(4 * SECOND, "desk", Kind::Done)]);
    assert!(w.phoned().is_empty());
}

#[test]
fn n13_n34_nobody_reacts_for_two_minutes() {
    let mut w = with_phone(PhoneChoice::All);
    w.awake = vec!["mac"];
    w.present("mac", 5 * SECOND, &[])
        .waits("a", &["q1"])
        .ended("b", Kind::Done)
        .at(HOUR);
    assert_eq!(w.rings().len(), 2);
    // The question goes to the phone too, once. What is done does not.
    assert_eq!(w.phoned(), [(122 * SECOND, Op::Send)]);
}

#[test]
fn n34_a_touch_after_it_and_the_phone_stays_silent() {
    let mut w = with_phone(PhoneChoice::All);
    w.awake = vec!["mac"];
    w.present("mac", 5 * SECOND, &[])
        .waits("a", &["q1"])
        .at(30 * SECOND)
        .present("mac", 0, &["b"])
        .at(HOUR);
    assert!(w.phoned().is_empty());
    assert_eq!(w.state.notices().len(), 1, "it stays until it is settled");
}

/// The same touch, said again and a little slower on its way, is none.
#[test]
fn n34_a_slow_word_of_an_old_touch_is_no_reaction() {
    let mut w = with_phone(PhoneChoice::All);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(30 * SECOND);
    w.present("mac", 27_500, &[]).at(HOUR);
    assert_eq!(w.phoned().len(), 1);
}

/// The laptop was closed a moment ago, with the console in front.
#[test]
fn n32_a_device_that_does_not_say_it_showed_it() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.present("laptop", 20 * SECOND, &[])
        .waits("a", &["q1"])
        .at(HOUR);
    assert_eq!(w.rings(), [(2 * SECOND, "laptop", Kind::NeedsYou)]);
    assert_eq!(w.phoned(), [(12 * SECOND, Op::Send)]);
}

#[test]
fn n32_a_console_that_closes_is_not_waited_for() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.present("laptop", 0, &[])
        .waits("a", &["q1"])
        .at(5 * SECOND);
    w.gone("laptop");
    assert_eq!(w.phoned(), [(5 * SECOND, Op::Send)]);
}

/// The word of the console comes after the phone was called: nobody is told
/// twice more.
#[test]
fn n32_a_late_word_changes_nothing() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.present("laptop", 0, &[])
        .waits("a", &["q1"])
        .at(13 * SECOND);
    w.phone_says(Answer::Sent);
    let notice = w.state.notices().remove(0);
    let told = w.log.len();
    for revision in [notice.revision, notice.revision - 1] {
        w.hear(Event::Shown {
            device: "laptop".into(),
            id: notice.id.clone(),
            revision,
        });
    }
    w.at(HOUR);
    assert_eq!(w.log.len(), told, "{:?}", w.log);
}

/// N28: a device on which everything is off is not asked, and one that only
/// takes what needs the person not for what is done.
#[test]
fn n28_a_device_is_asked_for_what_it_shows() {
    let only = Shows {
        only_needs_you: true,
        ..Shows::default()
    };
    let mut w = with_phone(PhoneChoice::All);
    w.awake = vec!["off", "only"];
    w.present_as("only", 30 * SECOND, &[], only)
        .present_as("off", 0, &[], SILENT)
        .waits("a", &["q1"])
        .ended("b", Kind::Done)
        .at(10 * SECOND);
    assert_eq!(w.rings(), [(2 * SECOND, "only", Kind::NeedsYou)]);
    assert_eq!(w.phoned(), [(4 * SECOND, Op::Send)]);
}

/// Past the question: told on the console, or on the phone.
#[test]
fn n18_nothing_rings_a_second_time() {
    let mut told = world();
    told.awake = vec!["mac"];
    told.present("mac", 0, &[]);
    for mut w in [told, with_phone(PhoneChoice::All)] {
        w.waits("a", &["q1"])
            .ended("b", Kind::Failed)
            .at(10 * SECOND);
        answer_all(&mut w);
        let (rings, calls) = (w.rings().len(), w.phoned().len());
        w.restart().waits("a", &["q1"]);
        w.at(20 * SECOND).present("mac", HOUR, &[]);
        w.at(HOUR);
        assert_eq!(w.rings().len(), rings);
        assert_eq!(w.phoned().len(), calls);
        assert_eq!(w.state.notices().len(), 2);
    }
}

/// The console was asked, and its word finds no harness. It says it again, or
/// the phone gets it.
#[test]
fn n18_n32_a_restart_while_a_console_is_waited_for() {
    for says_it_again in [true, false] {
        let mut w = with_phone(PhoneChoice::NeedsYou);
        w.present("mac", 0, &[]).waits("a", &["q1"]).at(5 * SECOND);
        let notice = w.last_shown().0.clone();
        w.at(9 * SECOND).restart().waits("a", &["q1"]);
        w.at(18 * SECOND);
        assert!(w.phoned().is_empty());
        if says_it_again {
            w.hear(Event::Shown {
                device: "mac".into(),
                id: notice.id,
                revision: notice.revision,
            });
        }
        w.at(HOUR);
        assert_eq!(w.rings().len(), 1);
        let at = if says_it_again { 122 } else { 19 };
        assert_eq!(w.phoned(), [(at * SECOND, Op::Send)]);
    }
}

/// A send was under way: nobody can say whether it rang, so not again. The
/// consoles show it.
#[test]
fn n18_n19_a_restart_while_a_send_is_under_way() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.waits("a", &["q1"]).at(5 * SECOND);
    assert_eq!(w.phoned().len(), 1);
    w.restart().waits("a", &["q1"]);
    assert!(w.last_shown().2, "on every console");
    w.at(HOUR);
    assert_eq!(w.phoned().len(), 1);
}

/// The same, and it was answered while the harness was away: a console that
/// showed it once doesn't ring for it, and the phone is told to take it back.
#[test]
fn n17_n18_a_send_cut_off_and_settled_meanwhile() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(12 * SECOND);
    assert_eq!(
        w.phoned().len(),
        1,
        "the console did not say that it showed it"
    );
    let notice = w.last_shown().0.clone();
    w.awake = vec!["mac"];
    w.hear(Event::Shown {
        device: "mac".into(),
        id: notice.id,
        revision: notice.revision,
    });
    let rings = w.rings().len();
    w.restart_with(vec![("a".into(), Items::new())]);
    assert_eq!(w.rings().len(), rings);
    assert!(w.state.notices().is_empty());
    let last = w.phoned().last().copied();
    assert_eq!(last, Some((12 * SECOND, Op::TakeBack)));
}

/// Between two tries of what was refused.
#[test]
fn n18_n37_a_restart_between_two_tries() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.waits("a", &["q1"]).at(2 * SECOND);
    w.phone_says(Answer::Refused).at(10 * SECOND);
    w.restart().waits("a", &["q1"]).at(HOUR);
    assert_eq!(
        w.phoned(),
        [(2 * SECOND, Op::Send), (22 * SECOND, Op::Send)]
    );
}

/// While a take-back is under way. It rings nothing, so it is tried again.
#[test]
fn n18_a_restart_while_a_take_back_is_under_way() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.waits("a", &["q1"]).at(2 * SECOND);
    w.phone_says(Answer::Sent).waits("a", &[]);
    assert_eq!(w.phoned().len(), 2);
    w.restart().at(MINUTE);
    assert_eq!(w.phoned().len(), 3);
    assert_eq!(w.phoned()[2], (22 * SECOND, Op::TakeBack));
    assert_eq!(w.calls()[1].1, w.calls()[2].1);
    w.phone_says(Answer::Sent).at(HOUR);
    assert_eq!(w.phoned().len(), 3);
    assert!(w.state.phone.is_empty());
}

/// Nobody reacted, and the two minutes end in another process.
#[test]
fn n13_n18_a_restart_within_the_two_minutes() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(MINUTE);
    w.restart().waits("a", &["q1"]).at(HOUR);
    assert_eq!(w.phoned(), [(122 * SECOND, Op::Send)]);
}

/// On screen when the harness went. After it nobody counts as there.
#[test]
fn n10_n35_a_restart_with_it_on_screen() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.present("mac", 0, &["a"])
        .waits("a", &["q1"])
        .at(5 * SECOND);
    assert!(w.is_silent());
    w.restart().waits("a", &["q1"]).at(HOUR);
    assert_eq!(w.phoned(), [(120 * SECOND, Op::Send)]);
}

#[test]
fn n35_after_a_restart_nobody_counts_as_there() {
    let mut w = with_phone(PhoneChoice::All);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).restart();
    w.waits("a", &["q1"]).at(10 * SECOND);
    assert_eq!(w.phoned(), [(2 * SECOND, Op::Send)]);
    assert!(w.rings().is_empty());
}

/// The gate restarts: what it holds goes and comes back with the same ids. It
/// shows again without a sound, and the phone gets it if nobody reacts.
#[test]
fn what_was_told_and_comes_back_does_not_ring() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(10 * SECOND);
    w.waits("a", &[]).at(20 * SECOND).waits("a", &["q1"]);
    assert_eq!(w.rings().len(), 1);
    assert_eq!(w.last_shown().1, None);
    assert_eq!(w.state.notices().len(), 1);
    w.at(HOUR);
    assert_eq!(w.phoned(), [(140 * SECOND, Op::Send)]);
}

/// On screen with nobody there, and at two minutes there is no phone any more.
#[test]
fn the_phone_goes_away_before_its_turn() {
    for switched_off in [true, false] {
        let mut w = with_phone(PhoneChoice::NeedsYou);
        w.awake = vec!["mac"];
        w.present("mac", 10 * SECOND, &["a"]);
        w.waits("a", &["q1"]).at(MINUTE);
        assert!(w.is_silent());
        if switched_off {
            w.rules.wants = PhoneChoice::Off;
        } else {
            w.rules.there = false;
        }
        w.at(10 * MINUTE);
        assert_eq!(w.rings(), [(2 * MINUTE, "mac", Kind::NeedsYou)]);
        assert!(w.last_shown().2, "on every console");
        assert!(w.phoned().is_empty());
        // One that was only away gets it when it is back.
        w.rules.there = true;
        w.at(HOUR);
        assert_eq!(w.phoned().len(), if switched_off { 0 } else { 1 });
    }
}

/// A console rang, nobody reacted, and the phone may not have it: then the other
/// consoles show it too, without a sound.
#[test]
fn the_phone_fails_after_a_console_rang() {
    for answer in [Answer::Unknown, Answer::Refused] {
        let mut w = with_phone(PhoneChoice::NeedsYou);
        w.awake = vec!["desk", "mac"];
        w.present("desk", HOUR, &[]).present("mac", 0, &[]);
        w.waits("a", &["q1"]).at(125 * SECOND);
        assert!(!w.last_shown().2);
        w.phone_says(answer);
        assert_eq!(w.last_shown().1, None);
        assert!(w.last_shown().2, "on every console");
        w.at(3 * MINUTE);
        assert_eq!(w.rings().len(), 1);
    }
}

/// The clock is set back by an hour in the two seconds of patience, with a
/// device in use.
#[test]
fn a_clock_that_is_set_back() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(SECOND);
    w.set_back(HOUR).at(MINUTE - HOUR);
    // Nobody can say any more when the device was used.
    assert_eq!(w.phoned(), [(2 * SECOND - HOUR, Op::Send)]);
    assert!(w.rings().is_empty());
}

/// Every wait of a notice goes on for as long as it had left.
#[test]
fn a_clock_that_is_set_back_makes_no_wait_longer() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(MINUTE);
    w.set_back(HOUR).at(0);
    assert_eq!(w.phoned(), [(122 * SECOND - HOUR, Op::Send)]);
    w.phone_says(Answer::Refused);
    // The first two minutes of trying are over: 40 seconds.
    w.set_back(HOUR).at(39 * SECOND - HOUR);
    assert_eq!(w.phoned().len(), 1);
    w.at(41 * SECOND - HOUR);
    assert_eq!(w.phoned().len(), 2);
}

/// The phone refuses to take it back for a day: then that is left alone.
#[test]
fn a_take_back_that_never_works_is_forgotten() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.waits("a", &["q1"]).at(2 * SECOND);
    w.phone_says(Answer::Sent).waits("a", &[]);
    let mut tries = 0;
    while !w.state.phone.is_empty() && tries < 1_000 {
        // Refused or lost: neither says that it is gone.
        let answers = [Answer::Refused, Answer::Unknown];
        w.phone_says(answers[tries % 2]);
        let next = w.now + 10 * MINUTE;
        w.at(next);
        tries += 1;
    }
    assert!(w.state.phone.is_empty());
    assert!(w.now > 23 * HOUR && w.now < 25 * HOUR);
}

/// N29: what is done in quiet hours with nobody there makes no sound anywhere.
/// It is told when somebody is there again, whether the console was away or only
/// not in use.
#[test]
fn n29_done_in_quiet_hours_is_told_afterwards() {
    for until in [8 * HOUR, 20 * SECOND] {
        let mut w = with_phone(PhoneChoice::All);
        w.rules.quiet = true;
        w.awake = vec!["desk"];
        w.present("desk", HOUR, &[]).ended("a", Kind::Done);
        w.at(5 * SECOND).ended("b", Kind::Done).at(until);
        assert!(w.rings().is_empty() && w.phoned().is_empty());
        w.present("desk", 0, &[]).at(until + MINUTE);
        assert_eq!(w.rings(), [(until, "desk", Kind::Done)]);
        assert_eq!(w.last_shown().0.chats, ["a", "b"]);
    }
}
