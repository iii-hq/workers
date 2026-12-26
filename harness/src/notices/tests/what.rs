//! What makes a notice, and what becomes of it.

use super::*;

#[test]
fn n1_each_of_them_makes_one_notice() {
    for kind in [Kind::Done, Kind::Failed, Kind::Limit] {
        let mut w = world();
        w.awake = vec!["mac"];
        w.present("mac", 0, &[]).ended("a", kind).at(MINUTE);
        assert_eq!(w.rings().len(), 1, "{kind:?}");
        assert_eq!(w.rings()[0].2, kind);
    }
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(MINUTE);
    assert_eq!(w.rings(), [(2 * SECOND, "mac", Kind::NeedsYou)]);
}

/// The index lists a sub-agent's item under the main conversation, and two of
/// them are one notice.
#[test]
fn n2_what_a_sub_agent_asks_is_the_main_chats() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[])
        .waits("main", &["of-a-sub-agent", "of-another"])
        .at(MINUTE);
    assert_eq!(w.rings().len(), 1);
    assert_eq!(w.last_shown().0.session_id, "main");
}

#[test]
fn n4_a_quiet_run_makes_none() {
    let mut w = world();
    w.present("mac", 0, &[])
        .run("s", Run::Running)
        .ended_as("a", Kind::Done, false, Some("s"))
        .at(5 * SECOND)
        .run("s", Run::Over { quiet: true })
        .at(HOUR);
    assert!(w.is_silent(), "{:?}", w.log);
}

#[test]
fn n4_a_run_with_a_finding_is_told_when_it_is_over() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[])
        .ended_as("a", Kind::Done, false, Some("s"))
        .at(5 * SECOND)
        .run("s", Run::Over { quiet: false })
        .at(8 * SECOND);
    assert!(w.is_silent());
    w.at(MINUTE);
    assert_eq!(w.rings(), [(9 * SECOND, "mac", Kind::Done)]);
}

#[test]
fn n4_without_an_answer_it_is_shown_after_a_minute() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[])
        .ended_as("a", Kind::Done, false, Some("s"))
        .at(HOUR);
    assert_eq!(w.rings(), [(MINUTE, "mac", Kind::Done)]);
}

/// The end of the run is heard before the end of its turn.
#[test]
fn n4_cron_may_be_faster() {
    let mut w = world();
    w.present("mac", 0, &[])
        .run("s", Run::Over { quiet: true })
        .hear(Event::Ended {
            chat: "a".into(),
            kind: Kind::Done,
            at: T0 - 50,
            aside: false,
            schedule: Some("s".into()),
        })
        .at(HOUR);
    assert!(w.is_silent());
}

/// The person talks with a schedule's agent hours after its quiet run: that
/// answer is no run's, and nobody has to say so.
#[test]
fn n4_a_talk_after_the_run_waits_for_nothing() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.run("s", Run::Over { quiet: true })
        .at(HOUR)
        .present("mac", 0, &[])
        .ended_as("a", Kind::Done, false, Some("s"))
        .at(HOUR + MINUTE);
    assert_eq!(w.rings(), [(HOUR + 4 * SECOND, "mac", Kind::Done)]);
}

/// Two conversations of one schedule: nobody can say which one was quiet.
#[test]
fn n4_in_doubt_it_is_a_finding() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[])
        .ended_as("a", Kind::Done, false, Some("s"))
        .ended_as("b", Kind::Done, false, Some("s"))
        .run("s", Run::Over { quiet: true })
        .at(HOUR);
    assert_eq!(w.rings(), [(MINUTE, "mac", Kind::Done)]);
    assert_eq!(w.last_shown().0.chats, ["a", "b"]);
}

#[test]
fn n5_a_schedule_that_fails_or_asks_is_told_like_any_other() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[])
        .ended_as("a", Kind::Failed, false, Some("s"))
        .waits("b", &["q"])
        .at(10 * SECOND);
    assert_eq!(w.rings().len(), 2);
    assert!(w.rings().iter().all(|(at, ..)| *at == 2 * SECOND));
}

#[test]
fn n6_n7_a_chat_put_aside_is_only_told_when_it_needs_the_person() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[])
        .ended_as("a", Kind::Done, true, None)
        .at(HOUR);
    assert!(w.is_silent());
    w.present("mac", 0, &[])
        .ended_as("a", Kind::Failed, true, None);
    w.at(HOUR + 3 * SECOND).waits("b", &["q"]).at(HOUR + MINUTE);
    let kinds: Vec<Kind> = w.rings().iter().map(|ring| ring.2).collect();
    assert_eq!(kinds, [Kind::Failed, Kind::NeedsYou]);
}

#[test]
fn n8_nothing_in_between_when_another_turn_follows() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]);
    w.ended("a", Kind::Done).ended("b", Kind::Failed);
    w.at(SECOND).started("a").started("b").at(10 * SECOND);
    assert!(w.is_silent());
    w.ended("a", Kind::Done).at(MINUTE);
    assert_eq!(w.rings().len(), 1);
}

/// The end of a turn is heard after the start of the next.
#[test]
fn n8_an_end_that_comes_late_is_none() {
    let mut w = world();
    w.at(SECOND)
        .started("a")
        .hear(Event::Ended {
            chat: "a".into(),
            kind: Kind::Failed,
            at: T0 + 900,
            aside: false,
            schedule: None,
        })
        .at(MINUTE);
    assert!(w.is_silent());
}

#[test]
fn n9_answered_within_two_seconds_it_makes_none() {
    let mut w = world();
    w.present("mac", 0, &[])
        .waits("a", &["q1"])
        .at(1_900)
        .waits("a", &[])
        .at(HOUR);
    assert!(w.is_silent());
}

/// A second question gets its own two seconds.
#[test]
fn n9_the_patience_is_the_open_questions_own() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[])
        .waits("a", &["q1"])
        .at(1_900)
        .waits("a", &["q2"])
        .at(MINUTE);
    assert_eq!(w.rings(), [(3_900, "mac", Kind::NeedsYou)]);
}

#[test]
fn n15_what_is_done_within_four_seconds_is_one_notice() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]);
    for (at, chat) in [(0, "a"), (1, "b"), (2, "c"), (3, "d")] {
        w.at(at * SECOND).ended(chat, Kind::Done);
    }
    w.waits("e", &["q"]).waits("f", &["q"]).at(MINUTE);
    let done: Vec<_> = w
        .rings()
        .into_iter()
        .filter(|r| r.2 == Kind::Done)
        .collect();
    assert_eq!(done, [(4 * SECOND, "mac", Kind::Done)]);
    let notices = w.state.notices();
    let bundle = notices.iter().find(|n| n.kind == Kind::Done).unwrap();
    assert_eq!(bundle.chats, ["a", "b", "c", "d"]);
    // Those that need the person stay single.
    assert_eq!(notices.len(), 3);
}

#[test]
fn n16_a_second_event_replaces_the_first() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[])
        .ended("a", Kind::Failed)
        .at(10 * SECOND);
    let first = w.last_shown().0.clone();
    w.waits("a", &["q1"]).at(20 * SECOND);
    let second = w.last_shown().0.clone();
    w.waits("a", &["q1", "q2"]).at(30 * SECOND);
    let third = w.last_shown().0.clone();
    assert_eq!((&first.id, &first.id), (&second.id, &third.id));
    assert!(first.revision < second.revision && second.revision < third.revision);
    assert_eq!(second.kind, Kind::NeedsYou);
    assert_eq!(w.state.notices().len(), 1);
    assert_eq!(w.rings().len(), 3, "each was something new");
}

/// One of several answered is nothing new: no sound, and no new revision.
#[test]
fn n16_one_less_is_nothing_new() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[])
        .waits("a", &["q1", "q2"])
        .at(10 * SECOND);
    let (told, before) = (w.log.len(), w.state.notices());
    w.waits("a", &["q2"]).waits("a", &["q2"]).at(MINUTE);
    assert_eq!(w.log.len(), told);
    assert_eq!(w.state.notices(), before);
}

/// A failure whose turn takes its question with it: the question goes, and the
/// failure is told.
#[test]
fn n16_a_failure_is_not_lost_with_the_question() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(10 * SECOND);
    w.ended("a", Kind::Failed).waits("a", &[]).at(MINUTE);
    let kinds: Vec<Kind> = w.state.notices().iter().map(|n| n.kind).collect();
    assert_eq!(kinds, [Kind::Failed]);
}

#[test]
fn n17_settled_elsewhere_it_goes_everywhere() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(10 * SECOND);
    let shown = w.last_shown().0.clone();
    w.waits("a", &[]);
    let Some((_, Action::TakeBack { notice })) = w.log.last() else {
        panic!("{:?}", w.log);
    };
    assert_eq!(notice.id, shown.id);
    assert!(notice.revision > shown.revision);
    assert!(w.state.notices().is_empty());
    // Heard again, or late: nothing.
    let told = w.log.len();
    w.waits("a", &[]).at(HOUR);
    assert_eq!(w.log.len(), told);
}

/// Opening the conversation settles how it ended, one of a bundle too.
#[test]
fn n17_what_is_seen_goes() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]);
    w.ended("a", Kind::Done)
        .ended("b", Kind::Done)
        .at(10 * SECOND);
    w.present("mac", 0, &["a"]);
    assert_eq!(w.taken_back(), 0);
    let (notice, ring, all) = w.last_shown();
    assert_eq!((notice.session_id.as_str(), ring, all), ("b", None, false));
    assert!(notice.chats.is_empty());
    w.at(20 * SECOND).present("mac", 0, &["b"]);
    assert_eq!(w.taken_back(), 1);
    assert_eq!(w.rings().len(), 1);
}

#[test]
fn n17_writing_in_it_and_deleting_it_settle_it() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]);
    w.ended("a", Kind::Failed)
        .waits("b", &["q1"])
        .at(10 * SECOND);
    let at = T0 + w.now;
    w.hear(Event::Wrote {
        chat: "a".into(),
        at,
    });
    w.hear(Event::Wrote {
        chat: "b".into(),
        at,
    });
    assert_eq!(w.taken_back(), 1, "a question is settled by its answer");
    w.hear(Event::Deleted { chat: "b".into() });
    assert_eq!(w.taken_back(), 2);
}

/// The laptop slept, and twenty turns were done one after the other.
#[test]
fn n20_one_line_in_the_morning() {
    let mut w = world();
    w.present("laptop", 0, &[]).at(5 * MINUTE);
    for chat in 0..20 {
        w.ended(&format!("c{chat}"), Kind::Done);
        w.at(5 * MINUTE + (chat + 1) * 10 * MINUTE);
    }
    let night = w.rings().len();
    w.awake = vec!["laptop"];
    w.present("laptop", 0, &[]).at(5 * HOUR);
    assert_eq!(w.rings().len(), night + 1, "one sound");
    assert_eq!(w.state.notices().len(), 1);
    assert_eq!(w.state.notices()[0].chats.len(), 20);
}

/// What goes out holds ids and kinds, whatever the items were.
#[test]
fn n21_a_notice_holds_no_words() {
    let mut w = world();
    w.waits("a", &["q1"]).ended("b", Kind::Done).at(MINUTE);
    let shown = serde_json::to_value(w.last_shown().0).unwrap();
    assert_eq!(
        shown,
        serde_json::json!({
            "id": shown["id"], "revision": shown["revision"],
            "news": shown["revision"], "at_ms": T0, "kind": "done", "session_id": "b",
        })
    );
}
