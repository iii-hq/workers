//! What a notice says that a conversation waits for, and that nobody is told
//! when only that changes.

use super::*;

/// What waits in `a`, by id and kind.
fn waits(w: &mut World, what: &[(&str, ItemKind)]) {
    let waiting = |kind| Waiting {
        kind,
        raised_at: T0,
    };
    let items = what
        .iter()
        .map(|(id, kind)| ((*id).to_owned(), waiting(*kind)))
        .collect();
    let chat = "a".to_owned();
    w.hear(Event::Waits { chat, items });
}

fn asks(w: &World) -> Option<Asks> {
    let open = w.state.notices();
    open.first().expect("a notice is open").asks
}

#[test]
fn an_approval_or_input() {
    use ItemKind::*;
    for (kinds, asks, word) in [
        (vec![Approval], Asks::Approval, "approval"),
        (vec![Permission], Asks::Approval, "approval"),
        (vec![Question], Asks::Input, "input"),
        (vec![RelayFailed], Asks::Input, "input"),
        (vec![Trust, Terminal, Message], Asks::Input, "input"),
        // One is enough, wherever it stands.
        (vec![Approval, Question], Asks::Approval, "approval"),
        (vec![Question, Permission], Asks::Approval, "approval"),
    ] {
        let ids = ["q1", "q2", "q3"];
        let what: Vec<(&str, ItemKind)> = ids.into_iter().zip(kinds).collect();
        let mut w = world();
        waits(&mut w, &what);
        w.at(2 * SECOND);
        let notice = w.last_shown().0;
        assert_eq!(notice.asks, Some(asks), "{what:?}");
        assert_eq!(serde_json::to_value(notice).unwrap()["asks"], word);
        assert_eq!(w.state.notices(), std::slice::from_ref(notice));
    }
}

/// Nor does one that needed the person, and tells how the turn ended now.
#[test]
fn only_what_needs_the_person_asks() {
    for kind in [Kind::Done, Kind::Failed, Kind::Limit] {
        let mut w = world();
        waits(&mut w, &[("q1", ItemKind::Approval)]);
        w.at(2 * SECOND).ended("a", kind).waits("a", &[]);
        w.at(MINUTE);
        let notice = serde_json::to_value(w.last_shown().0).unwrap();
        assert!(notice.get("asks").is_none(), "{notice}");
    }
}

/// The approval is given and a question is left: the console hears that at once,
/// and what it says of the revision it showed still counts.
#[test]
fn a_change_is_told_to_nobody() {
    let mut w = world();
    w.present("mac", 0, &[]);
    waits(
        &mut w,
        &[("q1", ItemKind::Approval), ("q2", ItemKind::Question)],
    );
    w.at(2 * SECOND);
    let rang = w.last_shown().0.clone();
    w.at(5 * SECOND);
    waits(&mut w, &[("q2", ItemKind::Question)]);
    let (notice, ring, all) = w.last_shown();
    assert_eq!((ring, all), (None, false));
    let changed = Notice {
        asks: Some(Asks::Input),
        revision: notice.revision,
        ..rang.clone()
    };
    assert_eq!(*notice, changed);
    assert!(notice.revision > rang.revision);
    assert_eq!(notice.news, rang.revision);
    let device = "mac".to_owned();
    w.hear(Event::Shown {
        device,
        id: rang.id,
        revision: rang.revision,
    });
    // The same again is no change.
    waits(&mut w, &[("q2", ItemKind::Question)]);
    w.at(HOUR).present("mac", 0, &[]).at(2 * HOUR);
    assert_eq!(w.rings(), [(2 * SECOND, "mac", Kind::NeedsYou)]);
    assert_eq!(w.log.len(), 2, "{:?}", w.log);
}

/// What came just now may be settled at once: it is in the notice when it rings.
#[test]
fn an_approval_that_comes_later() {
    for stays in [false, true] {
        let mut w = world();
        w.awake = vec!["mac"];
        w.present("mac", 0, &[]).waits("a", &["q1"]);
        w.at(10 * SECOND);
        waits(
            &mut w,
            &[("q1", ItemKind::Question), ("q2", ItemKind::Approval)],
        );
        w.at(11 * SECOND);
        assert_eq!(asks(&w), Some(Asks::Input));
        if !stays {
            w.waits("a", &["q1"]);
        }
        w.at(MINUTE);
        assert_eq!(w.log.len(), 1 + usize::from(stays), "{:?}", w.log);
        assert_eq!(w.rings().len(), 1 + usize::from(stays));
        assert_eq!(asks(&w) == Some(Asks::Approval), stays);
    }
}

/// While its chat is on screen no console was told of it, and none is of this.
/// It is right when it rings.
#[test]
fn a_change_of_what_is_on_screen() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &["a"]);
    waits(
        &mut w,
        &[("q1", ItemKind::Approval), ("q2", ItemKind::Question)],
    );
    w.at(10 * SECOND);
    waits(&mut w, &[("q2", ItemKind::Question)]);
    assert!(w.is_silent(), "{:?}", w.log);
    w.at(HOUR);
    assert_eq!(w.rings().len(), 1);
    assert_eq!(w.last_shown().0.asks, Some(Asks::Input));
}

/// The state of a harness that did not know this yet.
#[test]
fn a_state_without_it_is_read() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]);
    w.ended("b", Kind::Failed).at(10 * SECOND);
    let before = w.log.len();
    let mut old = serde_json::to_value(&w.state).unwrap();
    for open in old["open"].as_array_mut().unwrap() {
        open["notice"].as_object_mut().unwrap().remove("asks");
    }
    w.state = serde_json::from_value(old).unwrap();
    assert!(w.state.notices().iter().all(|notice| notice.asks.is_none()));
    w.restart().at(HOUR);
    // Said once, without a sound.
    assert_eq!(w.log.len(), before + 1, "{:?}", w.log);
    let (notice, ring, all) = w.last_shown();
    assert_eq!((ring, all), (None, false));
    assert_eq!(
        (notice.kind, notice.asks),
        (Kind::NeedsYou, Some(Asks::Input))
    );
}

/// Nobody reacts for two minutes: they go on when only this changes, and the
/// phone is not told again when it does afterwards.
#[test]
fn the_phone_keeps_its_time() {
    for (given, left) in [(60 * SECOND, 1), (130 * SECOND, 2)] {
        let mut w = with_phone(PhoneChoice::NeedsYou);
        w.awake = vec!["mac"];
        w.present("mac", 0, &[]);
        waits(
            &mut w,
            &[("q1", ItemKind::Approval), ("q2", ItemKind::Question)],
        );
        w.at(given);
        waits(&mut w, &[("q2", ItemKind::Question)]);
        w.at(HOUR).phone_says(Answer::Sent).at(5 * HOUR);
        assert_eq!(w.phoned(), [(122 * SECOND, Op::Send)]);
        assert_eq!(w.calls()[0].1.items.as_ref().map(Vec::len), Some(left));
        assert_eq!(w.rings().len(), 1);
        assert_eq!(asks(&w), Some(Asks::Input));
    }
}
