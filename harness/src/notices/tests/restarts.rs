//! A restart in the middle of each wait: nothing rings twice, and nothing that
//! needs the person is forgotten.

use super::*;

#[test]
fn n18_what_was_settled_meanwhile_goes() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(10 * SECOND);
    let shown = w.state.notices().remove(0);
    w.restart_with(vec![("a".into(), Items::new())]);
    assert_eq!(w.taken_back(), 1);
    assert!(w.state.notices().is_empty());
    assert!(w.state.revision > shown.revision);
}

/// In the two seconds of patience, and in the four of a bundle.
#[test]
fn n18_a_restart_before_anybody_was_told() {
    let mut w = world();
    w.waits("a", &["q1"]).ended("b", Kind::Done).at(SECOND);
    w.restart().waits("a", &["q1"]);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(MINUTE);
    let rings: Vec<(i64, Kind)> = w.rings().iter().map(|r| (r.0, r.2)).collect();
    assert_eq!(
        rings,
        [(2 * SECOND, Kind::NeedsYou), (4 * SECOND, Kind::Done)]
    );
}

/// While a schedule's conversation waits for its run. The word of the run may
/// have been lost with the process: then it is shown.
#[test]
fn n18_a_restart_while_a_run_is_waited_for() {
    for (word, rings) in [
        (Some(Run::Over { quiet: true }), 0),
        (Some(Run::Over { quiet: false }), 1),
        (None, 1),
    ] {
        let mut w = world();
        w.awake = vec!["mac"];
        w.ended_as("a", Kind::Done, false, Some("s"))
            .at(5 * SECOND)
            .restart()
            .present("mac", 0, &[]);
        if let Some(run) = word {
            w.run("s", run);
        }
        w.at(HOUR);
        assert_eq!(w.rings().len(), rings, "{word:?}");
    }
}

/// A console that is open but did not say so yet shows
/// it, says that, and then makes the sound, once.
#[test]
fn n35_n36_after_a_restart_nobody_counts_as_there() {
    let mut w = world();
    w.awake = vec!["desk", "mac"];
    w.present("mac", HOUR, &[])
        .present("desk", HOUR, &[])
        .restart();
    w.waits("a", &["q1"]).at(HOUR);
    assert_eq!(w.rings().len(), 1, "{:?}", w.log);
    assert_eq!(w.rings()[0].0, 2 * SECOND);
}

/// Nobody was there at all: the first console that comes rings, once for all.
#[test]
fn n36_nobody_there() {
    let mut w = world();
    w.waits("a", &["q1"]).waits("b", &["q2"]).at(HOUR);
    assert!(w.rings().is_empty());
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(2 * HOUR).present("mac", 0, &[]);
    assert_eq!(w.rings().len(), 1);
    assert_eq!(w.state.notices().len(), 2);
}

/// An answer the agent did not take has the card's id, and is news.
#[test]
fn an_answer_that_was_not_taken_is_news() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(10 * SECOND);
    let mut failed = items(&["q1"]);
    failed.get_mut("q1").unwrap().kind = ItemKind::RelayFailed;
    let chat = "a".to_owned();
    w.hear(Event::Waits {
        chat,
        items: failed,
    })
    .at(20 * SECOND);
    assert_eq!(w.rings().len(), 2);
}

/// "Wake the Mac", told yesterday. After a start the marks are read a moment
/// later than the notices begin: it still waits, and nobody hears of it again.
#[test]
fn what_only_the_person_can_do_outlives_a_restart() {
    let kind = ItemKind::Action;
    let raised_at = T0;
    let mark = Items::from([("m".to_owned(), one(kind, raised_at))]);
    let waits = |items: &Items| Event::Waits {
        chat: "a".into(),
        items: items.clone(),
    };
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).hear(waits(&mark)).at(25 * HOUR);
    let told = w.state.notices();
    let index = |w: &World, marks_read| {
        let mut items = Items::new();
        super::super::keep_unread(&mut items, w.state.waits_in("a"), true, marks_read);
        items
    };
    let unread = index(&w, false);
    assert_eq!(unread, mark);
    w.restart_with(vec![("a".into(), unread)]);
    w.present("mac", 0, &[]).hear(waits(&mark)).at(26 * HOUR);
    assert_eq!((w.rings().len(), w.taken_back()), (1, 0));
    assert_eq!(w.state.notices(), told);
    // Read, and it isn't there: it was settled meanwhile.
    let gone = index(&w, true);
    w.hear(waits(&gone)).at(27 * HOUR);
    assert_eq!(w.taken_back(), 1);
}

/// The state on disk is lost: the revision rises all the same, and what waits
/// shows without a sound.
#[test]
fn the_revision_rises_when_the_state_is_lost() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]).at(10 * SECOND);
    let before = w.state.revision;
    let (chat, waits) = ("a".to_owned(), items(&["q1"]));
    w.state = State::unknown_past([(&chat, &waits)].into_iter(), T0 + w.now);
    w.at(11 * SECOND).waits("a", &["q1"]);
    assert!(w.state.revision > before);
    assert_eq!(w.rings().len(), 1);
    assert_eq!(w.state.notices().len(), 1);
}

/// Two changes in one millisecond are two revisions.
#[test]
fn every_change_is_a_revision_of_its_own() {
    let mut w = world();
    w.waits("a", &["q1"]).waits("b", &["q2"]).at(2 * SECOND);
    let revisions: Vec<u64> = w.state.notices().iter().map(|n| n.revision).collect();
    assert_eq!(revisions.len(), 2);
    assert!(revisions[0] < revisions[1]);
    assert!(revisions[0] >= (T0 + 2 * SECOND) as u64);
}

/// What a chat ended with is forgotten after a day, what waits is not.
#[test]
fn a_day_later_only_what_waits_is_left() {
    let mut w = world();
    w.waits("a", &["q1"]).ended("b", Kind::Failed).at(HOUR);
    assert_eq!(w.state.notices().len(), 2);
    w.at(50 * HOUR).waits("a", &["q1"]);
    let kinds: Vec<Kind> = w.state.notices().iter().map(|n| n.kind).collect();
    assert_eq!(kinds, [Kind::NeedsYou]);
    assert!(w.rings().is_empty());
}
