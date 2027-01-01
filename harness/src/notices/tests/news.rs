//! `news`: the revision a console compares with the one it closed, or rang for.

use super::*;

/// `news` and the revision of the only notice that is open.
fn news(w: &World) -> (u64, u64) {
    let open = w.state.notices();
    assert_eq!(open.len(), 1, "{open:?}");
    (open[0].news, open[0].revision)
}

fn two(first: ItemKind, second: ItemKind) -> Items {
    let mut items = items(&["q1", "q2"]);
    items.get_mut("q1").unwrap().kind = first;
    items.get_mut("q2").unwrap().kind = second;
    items
}

fn waits(w: &mut World, items: Items) {
    let chat = "a".to_owned();
    w.hear(Event::Waits { chat, items });
}

/// Something else that waits is news; that one of them is settled is not, nor is
/// the end.
#[test]
fn what_needs_the_person() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]).waits("a", &["q1"]);
    w.at(5 * SECOND);
    let first = news(&w);
    assert_eq!(first.0, first.1);
    waits(&mut w, two(ItemKind::Question, ItemKind::Approval));
    w.at(10 * SECOND);
    let second = news(&w);
    assert_eq!(second.0, second.1);
    assert!(second.0 > first.1);
    w.waits("a", &["q1"]);
    let third = news(&w);
    assert_eq!(third.0, second.0);
    assert!(third.1 > second.1);
    w.waits("a", &[]);
    let Some((_, Action::TakeBack { notice })) = w.log.last() else {
        panic!("it goes: {:?}", w.log);
    };
    assert_eq!(notice.news, second.0);
    assert!(notice.revision > third.1);
}

/// One more that is done is news; one that was opened is not.
#[test]
fn a_bundle() {
    let mut w = world();
    w.awake = vec!["mac"];
    w.present("mac", 0, &[]);
    w.ended("a", Kind::Done).ended("b", Kind::Done);
    w.at(5 * SECOND);
    let both = news(&w);
    let (chat, at) = ("a".to_owned(), T0 + w.now);
    w.hear(Event::Wrote { chat, at });
    let one = news(&w);
    assert_eq!(one.0, both.0);
    assert!(one.1 > both.1);
    w.ended("c", Kind::Done).at(MINUTE);
    let more = news(&w);
    assert_eq!(more.0, more.1);
    assert!(more.0 > one.1);
}

/// The first device never says that it showed it, and what is asked for changes
/// meanwhile: the next one rings for the same.
#[test]
fn the_next_device() {
    let mut w = world();
    w.present("mac", 0, &[]).present("desk", SECOND, &[]);
    waits(&mut w, two(ItemKind::Approval, ItemKind::Question));
    w.at(5 * SECOND);
    waits(&mut w, two(ItemKind::Question, ItemKind::Question));
    w.at(MINUTE);
    let devices: Vec<&str> = w.rings().iter().map(|ring| ring.1).collect();
    assert_eq!(devices, ["mac", "desk"]);
    let rang = |(_, action): &(i64, Action)| match action {
        Action::Show {
            notice,
            ring: Some(_),
            ..
        } => Some((notice.news, notice.revision)),
        _ => None,
    };
    let rang: Vec<(u64, u64)> = w.log.iter().filter_map(rang).collect();
    assert_eq!(rang[0].0, rang[1].0);
    assert!(rang[0].1 < rang[1].1);
}

/// The phone is asked first, and no console is told to do anything. When it
/// refuses, the console rings for the same news.
#[test]
fn the_phone_first() {
    let mut w = with_phone(PhoneChoice::NeedsYou);
    w.present("mac", HOUR, &[]).waits("a", &["q1"]);
    w.at(2 * SECOND);
    let (notice, ring, all) = w.last_shown();
    assert_eq!((ring, all), (None, false));
    assert_eq!(notice.news, notice.revision);
    let news = notice.news;
    w.phone_says(Answer::Refused);
    let (notice, ring, _) = w.last_shown();
    assert_eq!((ring, notice.news), (Some("mac"), news));
}
