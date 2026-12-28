//! What only the person can do: one sound while it waits, and the next one an
//! hour later at the earliest.

use super::super::rest::PAUSE_MS;
use super::*;

fn to_do(raised_at: i64) -> Event {
    said(one(ItemKind::Action, raised_at))
}

fn said(waiting: Waiting) -> Event {
    Event::Waits {
        chat: "a".into(),
        items: Items::from([("m".into(), waiting)]),
    }
}

/// [`to_do`] of `first`, in other words at `raised_at`.
fn reworded(first: i64, raised_at: i64) -> Event {
    said(Waiting {
        raised_at,
        ..one(ItemKind::Action, first)
    })
}

/// The same, on another timer.
fn looked_again(first: i64, raised_at: i64) -> Event {
    let mut waiting = one(ItemKind::Action, raised_at);
    waiting.need.since_ms = first;
    said(waiting)
}

/// A world where "Wake the Mac" was told at two seconds, and is over at ten.
fn told_what_to_do() -> World {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).hear(to_do(1)).at(10 * SECOND);
    assert_eq!(w.rings(), [(2 * SECOND, "mac", Kind::NeedsYou)]);
    w.waits("a", &[]);
    w
}

/// An agent words it anew again and again, for half a day.
#[test]
fn other_words_for_what_the_person_has_to_do_are_no_news() {
    let mut w = world();
    w.awake = vec!["mac"];
    for words in 0..20 {
        w.present("mac", 0, &[]).hear(reworded(1, 1 + words));
        w.at((words + 1) * 35 * MINUTE);
    }
    assert_eq!(w.rings().len(), 1);
    assert_eq!((w.state.notices().len(), w.taken_back()), (1, 0));
}

/// Something else to do after twenty minutes: every console shows it, and it
/// makes its sound when the hour is over. With a restart in between, too.
#[test]
fn what_to_do_next_shows_at_once_and_rings_an_hour_after_the_last() {
    for restarts in [false, true] {
        let mut w = told_what_to_do();
        w.at(20 * MINUTE).hear(to_do(2));
        let (notice, ring, all) = w.last_shown();
        assert_eq!((notice.asks, ring, all), (Some(Asks::Action), None, true));
        if restarts {
            w.at(30 * MINUTE).restart().present("mac", 0, &[]);
        }
        w.at(HOUR + SECOND);
        assert_eq!((w.rings().len(), w.state.notices().len()), (1, 1));
        w.at(3 * HOUR);
        assert_eq!(w.rings()[1..], [(HOUR + 2 * SECOND, "mac", Kind::NeedsYou)]);
    }
}

/// Said and taken back, over and over: one sound an hour at most, and none for
/// what is over by then.
#[test]
fn what_to_do_said_and_taken_back_rings_once_an_hour() {
    let mut w = told_what_to_do();
    for again in 1..12 {
        w.at(again * 5 * MINUTE).hear(to_do(again));
        w.at(again * 5 * MINUTE + MINUTE).waits("a", &[]);
    }
    w.at(3 * HOUR);
    assert_eq!(w.rings().len(), 1);
    w.present("mac", 0, &[]).hear(to_do(99)).at(4 * HOUR);
    assert_eq!(
        w.rings()[1..],
        [(3 * HOUR + 2 * SECOND, "mac", Kind::NeedsYou)]
    );
}

/// A sub-agent has an item of its own, and it is the same conversation. In
/// another one it is news.
#[test]
fn what_to_do_counts_by_main_conversation() {
    let of = |ids: &[&str]| -> Items {
        let (kind, raised_at) = (ItemKind::Action, 1);
        let item = |id: &&str| ((*id).to_owned(), one(kind, raised_at));
        ids.iter().map(item).collect()
    };
    let waits = |chat: &str, items| Event::Waits {
        chat: chat.into(),
        items,
    };
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).hear(waits("a", of(&["main"])));
    w.at(10 * SECOND).hear(waits("a", of(&["main", "sub"])));
    w.at(20 * SECOND).hear(waits("a", of(&["sub"])));
    w.at(30 * SECOND);
    assert_eq!(w.rings().len(), 1);
    w.hear(waits("b", of(&["other"]))).at(40 * SECOND);
    assert_eq!(w.rings().len(), 2);
}

/// Within the hour everything else rings as ever, and rings for itself alone:
/// what the person has to do still has its turn.
#[test]
fn a_question_rings_while_what_to_do_is_silent() {
    let mut w = told_what_to_do();
    w.at(20 * MINUTE).hear(to_do(2)).at(30 * MINUTE);
    let mut both = items(&["q2"]);
    let (kind, raised_at) = (ItemKind::Action, 2);
    both.insert("m".into(), one(kind, raised_at));
    let chat = "a".to_owned();
    w.present("mac", 0, &[]);
    w.hear(Event::Waits { chat, items: both }).at(3 * HOUR);
    let at: Vec<i64> = w.rings().iter().map(|(at, ..)| *at).collect();
    let question = 30 * MINUTE + 2 * SECOND;
    assert_eq!(at, [2 * SECOND, question, HOUR + 2 * SECOND]);
}

/// The turn that says it ends, or fails: that would have made its sound, so
/// what to do next does, and only once.
#[test]
fn the_end_of_the_turn_is_heard_through_what_to_do_next() {
    for (kind, pause) in [(Kind::Done, 4), (Kind::Failed, 2)] {
        let mut w = told_what_to_do();
        w.at(20 * MINUTE).started("a").hear(to_do(2));
        w.at(21 * MINUTE).ended("a", kind).at(HOUR);
        let at = 21 * MINUTE + pause * SECOND;
        assert_eq!(w.rings()[1..], [(at, "mac", Kind::NeedsYou)]);
        assert_eq!(w.last_shown().0.asks, Some(Asks::Action));
        w.at(5 * HOUR);
        assert_eq!(w.rings().len(), 2, "{kind:?}");
    }
}

/// Nobody was there for the first one, so the second isn't one too many.
#[test]
fn what_nobody_heard_starts_no_pause() {
    let mut w = world();
    w.hear(to_do(1)).at(10 * SECOND).waits("a", &[]);
    w.at(20 * SECOND).hear(to_do(2)).at(30 * SECOND);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(3 * HOUR);
    assert_eq!(w.rings(), [(30 * SECOND, "mac", Kind::NeedsYou)]);
}

/// Told to nobody at first: the hour counts from the sound.
#[test]
fn the_pause_counts_from_the_sound() {
    let mut w = world();
    w.hear(to_do(1)).at(50 * MINUTE);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(55 * MINUTE).waits("a", &[]);
    w.at(56 * MINUTE).hear(to_do(2)).at(5 * HOUR);
    let at: Vec<i64> = w.rings().iter().map(|(at, ..)| *at).collect();
    assert_eq!(at, [50 * MINUTE, 50 * MINUTE + PAUSE_MS]);
}

/// The state is lost, and the marks are read only after that: what waited is
/// told already, in other words too.
#[test]
fn a_lost_state_makes_no_news_of_other_words() {
    let mut w = world();
    w.now = HOUR;
    w.state = State::unknown_past(std::iter::empty(), T0 + w.now);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).hear(to_do(T0 + 1));
    let later = HOUR + MINUTE;
    w.at(later).hear(reworded(T0 + 1, T0 + later)).at(3 * HOUR);
    assert!(w.rings().is_empty());
    assert_eq!(w.state.notices().len(), 1);
}

/// One end is heard once, however many come after it.
#[test]
fn one_end_of_a_turn_ends_one_rest() {
    let mut w = told_what_to_do();
    w.at(20 * MINUTE).started("a").hear(to_do(2));
    w.at(21 * MINUTE).ended("a", Kind::Done);
    w.at(22 * MINUTE).waits("a", &[]);
    w.at(22 * MINUTE + SECOND).hear(to_do(3)).at(5 * HOUR);
    let at: Vec<i64> = w.rings()[1..].iter().map(|(at, ..)| *at).collect();
    let heard = 21 * MINUTE + 4 * SECOND;
    assert_eq!(at, [heard, heard + PAUSE_MS]);
}

/// The notice nobody heard asks for what rests by the time somebody comes: that
/// is its sound.
#[test]
fn what_rests_and_is_heard_after_all_rings_once() {
    let waits = |ids: &[&str], raised_at: Option<i64>| {
        let mut items = items(ids);
        let kind = ItemKind::Action;
        items.extend(raised_at.map(|raised_at| ("m".to_owned(), one(kind, raised_at))));
        Event::Waits {
            chat: "a".into(),
            items,
        }
    };
    let mut w = world();
    w.hear(waits(&["q1"], Some(1))).at(MINUTE);
    w.hear(waits(&["q1"], None)).at(2 * MINUTE);
    w.hear(waits(&["q1"], Some(2))).at(150 * SECOND);
    w.hear(waits(&[], Some(2))).at(3 * MINUTE);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(5 * HOUR);
    assert_eq!(w.rings(), [(3 * MINUTE, "mac", Kind::NeedsYou)]);
}

/// A question nobody heard, after what was heard: the pause stays.
#[test]
fn an_unheard_question_ends_no_pause() {
    let mut w = told_what_to_do();
    w.awake.clear();
    w.gone("mac").at(5 * MINUTE).waits("a", &["q1"]);
    w.at(6 * MINUTE).waits("a", &[]);
    w.at(7 * MINUTE).hear(to_do(2)).at(8 * MINUTE);
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).at(5 * HOUR);
    let again = PAUSE_MS + 2 * SECOND;
    assert_eq!(w.rings()[1..], [(again, "mac", Kind::NeedsYou)]);
}

/// It rang and still waits: neither the end of a turn nor other words make
/// another sound, however many of them there are.
#[test]
fn the_end_of_a_turn_is_silent_while_what_rang_still_waits() {
    for kind in [Kind::Done, Kind::Failed] {
        let mut w = world();
        w.awake = vec!["mac"];
        w.present("mac", 0, &[]).started("a").hear(to_do(1));
        w.at(10 * SECOND).ended("a", kind);
        for turn in 1..=12 {
            w.at(turn * 20 * MINUTE)
                .started("a")
                .hear(reworded(1, 1 + turn));
            w.at(turn * 20 * MINUTE + MINUTE).ended("a", kind);
        }
        w.at(6 * HOUR);
        assert_eq!(w.rings(), [(2 * SECOND, "mac", Kind::NeedsYou)], "{kind:?}");
    }
}

/// The Mac is awake, that starts a turn, and in it the agent says what is next:
/// the card was never gone.
#[test]
fn the_next_one_in_the_place_of_the_last_is_heard() {
    // Long after the first: at once.
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).hear(to_do(1)).at(5 * HOUR);
    w.started("a").hear(to_do(2)).at(10 * HOUR);
    let again = 5 * HOUR + 2 * SECOND;
    assert_eq!(w.rings()[1..], [(again, "mac", Kind::NeedsYou)]);

    // Within the hour: when that turn ends, or when the hour is over.
    for ends in [true, false] {
        let mut w = world();
        w.awake = vec!["mac"];
        w.present("mac", 0, &[]).hear(to_do(1)).at(20 * MINUTE);
        w.started("a").hear(to_do(2)).at(21 * MINUTE);
        if ends {
            w.ended("a", Kind::Done);
        }
        w.at(10 * HOUR);
        let again = match ends {
            true => 21 * MINUTE + 4 * SECOND,
            false => PAUSE_MS + 2 * SECOND,
        };
        assert_eq!(w.rings()[1..], [(again, "mac", Kind::NeedsYou)]);
    }
}

/// An agent looks every ten minutes, and finds other words each time. Whether
/// that is the next thing nobody can say: once an hour, and at no turn's end.
#[test]
fn looking_again_in_other_words_rings_once_an_hour() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).hear(to_do(1));
    for turn in 1..=18 {
        w.at(turn * 10 * MINUTE).started("a");
        w.hear(looked_again(1, 1 + turn)).ended("a", Kind::Done);
    }
    let at: Vec<i64> = w.rings().iter().map(|(at, ..)| *at).collect();
    let first = 2 * SECOND;
    assert_eq!(at, [first, first + PAUSE_MS, first + 2 * PAUSE_MS]);
}

/// Gone for a moment, and it is the same one: no news, after the hour neither.
#[test]
fn the_same_one_back_again_is_no_news() {
    let mut w = told_what_to_do();
    w.at(10 * MINUTE).hear(to_do(1)).at(10 * HOUR);
    assert_eq!((w.rings().len(), w.state.notices().len()), (1, 1));
}

/// The main turn is over long ago. What a sub-agent says is next has nothing to
/// do with that end.
#[test]
fn an_earlier_end_of_a_turn_ends_no_rest() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).hear(to_do(T0)).at(10 * SECOND);
    w.ended("a", Kind::Done).at(5 * MINUTE);
    w.hear(to_do(T0 + 5 * MINUTE)).at(5 * HOUR);
    let again = PAUSE_MS + 2 * SECOND;
    assert_eq!(w.rings()[1..], [(again, "mac", Kind::NeedsYou)]);
}
