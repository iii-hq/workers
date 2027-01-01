//! Where the reading stands and for whom an event waits. One look after another
//! is in `look_tests.rs`; that an observer gets it, in `tests/on_notification.rs`.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use serde_json::Value;

use super::place::Place;
use super::tell::Told;
use super::*;

/// Whole seconds, as GitHub writes them, and the same time however long a
/// test takes.
static NOW: LazyLock<DateTime<Utc>> =
    LazyLock::new(|| DateTime::from_timestamp(Utc::now().timestamp(), 0).unwrap());

pub(super) fn ago(minutes: i64) -> DateTime<Utc> {
    *NOW - TimeDelta::minutes(minutes)
}

fn item(thread: u64, at: DateTime<Utc>) -> NotificationItem {
    NotificationItem {
        event_id: format!("{thread}:changed:{}", at.timestamp()),
        kind: "changed".into(),
        at,
    }
}

pub(super) fn event(thread: u64, at: DateTime<Utc>) -> AccountNotification {
    AccountNotification {
        event_id: format!("{thread}:{}", at.timestamp()),
        thread_id: thread.to_string(),
        repo: "acme/shop".into(),
        subject: NotificationType::Issue,
        number: thread,
        reason: "mention".into(),
        updated_at: at,
        items: vec![item(thread, at)],
        omitted_items: 0,
    }
}

fn waiting(place: &Place) -> Vec<String> {
    let id = |thread: String| place.held[&thread].event.event_id.clone();
    place.oldest_first().into_iter().map(id).collect()
}

fn ids(observers: &[&str]) -> BTreeSet<String> {
    observers.iter().map(ToString::to_string).collect()
}

/// A place that looked `minutes` ago and saw nothing.
pub(super) fn looked(minutes: i64) -> Place {
    let mut place = Place::default();
    place.take_in(vec![], ago(minutes));
    place
}

#[test]
fn the_first_list_is_no_news_and_every_change_after_it_is_told_once() {
    let mut place = Place::default();
    let before = event(1, ago(6));
    place.take_in(vec![before.clone(), event(2, ago(300))], ago(5));
    assert!(place.held.is_empty());

    let changed = event(1, ago(3));
    assert_ne!(before.event_id, changed.event_id);
    place.take_in(vec![changed.clone(), before], ago(2));
    assert_eq!(waiting(&place), std::slice::from_ref(&changed.event_id));
    place.settle("1", "a", &ids(&["a"]));
    assert!(place.held.is_empty());
    // It is listed for as long as looks go back that far.
    for minutes in [1, 0] {
        place.take_in(vec![changed.clone()], ago(minutes));
        assert!(place.held.is_empty());
    }
}

#[test]
fn what_github_lists_late_is_told_too() {
    let mut place = looked(5);
    place.take_in(vec![event(1, ago(2))], ago(2));
    place.take_in(vec![event(1, ago(2)), event(2, ago(3))], ago(1));
    let late = [event(2, ago(3)).event_id, event(1, ago(2)).event_id];
    assert_eq!(waiting(&place), late, "the oldest first");
    // Never asked for again, so never repeated once it is forgotten.
    assert_eq!(place.since(ago(0)), Some(ago(11)));
}

#[test]
fn a_long_pause_brings_the_newest_state_of_the_newest_things() {
    let mut place = looked(3 * 24 * 60);
    place.take_in(vec![event(1, ago(2000)), event(2, ago(1000))], ago(900));
    place.take_in(vec![event(1, ago(100))], ago(90));
    let kept = [event(2, ago(1000)).event_id, event(1, ago(100)).event_id];
    assert_eq!(waiting(&place), kept, "one for each thing");

    let mut place = looked(10 * 24 * 60);
    assert_eq!(place.since(ago(0)), Some(ago(7 * 24 * 60)));
    let mut many = vec![event(900, ago(8 * 24 * 60))];
    many.extend((10..100).map(|n| event(n, ago(300 - n as i64))));
    place.take_in(many, ago(200));
    place.trim(ago(0));
    assert_eq!(place.held.len(), 90, "what is a week old is not told");
    place.take_in(
        (101..250).map(|n| event(n, ago(300 - n as i64))).collect(),
        ago(0),
    );
    place.trim(ago(0));
    assert_eq!(place.held.len(), 200);
    assert!(place.held.contains_key("249") && !place.held.contains_key("10"));
}

#[test]
fn an_event_that_grew_before_it_came_again_keeps_the_ids_of_its_items() {
    let mut place = looked(50);
    place.take_in(vec![event(1, ago(40))], ago(39));
    let mut newer = event(1, ago(30));
    // The one from before is in it once.
    newer.add(vec![item(1, ago(40))]);
    place.take_in(vec![newer], ago(29));
    let held = &place.held["1"].event;
    assert_eq!(held.event_id, event(1, ago(30)).event_id);
    assert_eq!(held.items, [item(1, ago(40)), item(1, ago(30))]);
    assert_eq!(held.omitted_items, 0);

    // A long list keeps the newest and says how many it left out.
    for minutes in (0..29).rev() {
        place.take_in(vec![event(1, ago(minutes))], ago(minutes));
    }
    let held = &place.held["1"].event;
    assert_eq!((held.items.len(), held.omitted_items), (30, 1));
    assert_eq!(held.items[0], item(1, ago(30)));
    assert_eq!(held.items[29], item(1, ago(0)));
}

#[test]
fn an_event_waits_for_everybody_who_was_there_and_for_nobody_new() {
    let mut place = looked(5);
    place.take_in(vec![event(1, ago(1))], ago(0));
    // Nobody had it: it is for whoever comes.
    place.wait_only_for(|_| false);
    assert!(place.held["1"].unheard() && place.held["1"].is_for("new"));

    // `b` is away for a moment while `a` hears it.
    place.settle("1", "a", &ids(&["a", "b"]));
    let held = &place.held["1"];
    assert!(held.is_for("b") && !held.unheard());
    assert!(!held.is_for("a") && !held.is_for("new"), "nobody twice");
    place.settle("1", "b", &ids(&["a", "b", "new"]));
    assert!(place.held.is_empty());

    // One that stays away, and one that came back with another filter.
    place.take_in(vec![event(2, ago(0)), event(3, ago(0))], ago(0));
    for thread in ["2", "3"] {
        place.settle(thread, "a", &ids(&["a", "b"]));
    }
    place.is_not_for("2", "b");
    assert!(!place.held.contains_key("2"));
    place.wait_only_for(|observer| observer == "a");
    assert!(place.held.is_empty());
}

#[test]
fn a_target_that_fails_is_tried_five_times_and_costs_nobody_else_the_event() {
    let mut place = looked(5);
    place.take_in(vec![event(1, ago(1))], ago(0));
    for _ in 0..4 {
        assert!(!place.failed("1", "a"));
    }
    assert!(!place.failed("1", "b"), "each has its own five");
    assert!(place.failed("1", "a"));
    place.settle("1", "a", &ids(&["a", "b"]));
    assert!(place.held["1"].is_for("b") && !place.held["1"].is_for("a"));

    // A new state starts over for everybody.
    place.take_in(vec![event(1, ago(0))], ago(0));
    assert!(place.held["1"].is_for("a"));
    assert!(!place.failed("1", "a"));
}

#[test]
fn an_observer_is_remembered_for_the_grace_period() {
    let mut book = Book::default();
    let grace = TimeDelta::minutes(60);
    let here = |ids: &[&str]| ids.iter().map(ToString::to_string).collect::<Vec<_>>();
    book.attend(&here(&["a", "b"]), BTreeMap::new(), grace, ago(90));
    let mut place = looked(5);
    place.take_in(vec![event(1, ago(1))], ago(0));
    place.settle("1", "a", &ids(&["a", "b"]));
    book.places.insert("mona".into(), place);

    // It left later than it was last seen in a round.
    let left = BTreeMap::from([("b".to_string(), ago(61))]);
    book.attend(&here(&["a"]), left, grace, ago(2));
    assert!(book.places["mona"].held["1"].is_for("b"));
    let mut gone = book.clone();
    gone.attend(&here(&["a"]), BTreeMap::new(), grace, ago(1));
    assert_eq!(gone.observers.keys().collect::<Vec<_>>(), ["a"]);
    assert!(gone.places["mona"].held.is_empty());
    book.forget("b");
    assert_eq!(book, {
        gone.observers = book.observers.clone();
        gone
    });
}

#[test]
fn what_somebody_had_makes_room_first() {
    let mut place = looked(400);
    let many = (1..=201).map(|n| event(n, ago(300 - n as i64))).collect();
    place.take_in(many, ago(0));
    place.settle("201", "a", &ids(&["a", "b"]));
    place.trim(ago(0));
    assert_eq!(place.held.len(), 200);
    assert!(place.held.contains_key("1") && !place.held.contains_key("201"));
}

#[test]
fn what_was_done_is_accounted_for_from_where_the_thread_stood() {
    let mut place = Place::default();
    let first = event(1, ago(6));
    assert!(place.news(std::slice::from_ref(&first)).is_empty());
    assert_eq!(place.accounted_until("1"), None);
    place.take_in(vec![first.clone()], ago(5));
    // A thread changes a little later than what was done in it.
    let lag = TimeDelta::minutes(1);
    assert_eq!(place.accounted_until("1"), Some(ago(6) - lag));
    assert_eq!(place.accounted_until("2"), Some(ago(15) - lag));

    let (older, newer) = (event(1, ago(4)), event(2, ago(3)));
    let listed = [first, older.clone(), newer.clone()];
    assert_eq!(place.news(&listed), [newer.clone(), older.clone()]);
    // Seen, and never news again.
    place.saw(&older, Some(ago(5)));
    assert_eq!(place.accounted_until("1"), Some(ago(5)));
    place.take_in(listed.to_vec(), ago(2));
    assert_eq!(waiting(&place), [newer.event_id]);
    place.account_for("2", Some(ago(4)));
    assert_eq!(place.accounted_until("2"), Some(ago(4)));
}

/// A process that another test starts shares the lock for a moment.
fn open(store: &Store) -> Opened {
    for _ in 0..200 {
        if let Some(opened) = store.open().unwrap() {
            return opened;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the store stays locked");
}

#[test]
fn the_book_outlives_the_worker_and_belongs_to_one_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("data/store.sqlite3");
    let store = Store::beside(store.to_str().unwrap(), "github");
    let mut place = looked(5);
    place.take_in(vec![event(1, ago(1)), event(2, ago(1))], ago(0));
    place.settle("1", "a", &ids(&["a", "b"]));
    place.failed("2", "a");
    let mut book = Book::default();
    book.places.insert("mona".into(), place);
    book.observers.insert("b".into(), ago(1));
    {
        let one = open(&store);
        assert_eq!(one.load().unwrap(), Book::default());
        one.save(&book).unwrap();
        assert!(store.open().unwrap().is_none(), "another worker has it");
    }
    let next = open(&store);
    assert_eq!(next.load().unwrap(), book);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(store.path()).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }
}

#[test]
fn a_book_that_cannot_be_read_is_kept_and_said() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::beside(dir.path().join("store").to_str().unwrap(), "github");
    let opened = open(&store);
    assert_eq!(store.loss(), None);
    std::fs::write(store.path(), "half a fi").unwrap();
    assert_eq!(opened.load().unwrap(), Book::default());
    assert!(!store.path().exists());
    // Nothing was saved yet, and a restart says it all the same. A second one,
    // even in the same second, does not take the place of the first.
    std::fs::write(store.path(), "another ha").unwrap();
    assert_eq!(opened.load().unwrap(), Book::default());
    let files = std::fs::read_dir(dir.path()).unwrap();
    let files = files.map(|file| file.unwrap().path());
    let kept: Vec<_> = files
        .filter(|file| file.to_str().unwrap().contains(".unreadable-"))
        .collect();
    let mut texts: Vec<_> = kept
        .iter()
        .map(|file| std::fs::read_to_string(file).unwrap())
        .collect();
    texts.sort();
    assert_eq!(texts, ["another ha", "half a fi"]);
    // It is said until somebody deletes them.
    opened.save(&Book::default()).unwrap();
    for file in kept {
        assert!(store.loss().unwrap().contains(file.to_str().unwrap()));
        std::fs::remove_file(file).unwrap();
    }
    assert_eq!(store.loss(), None);
}

#[test]
fn each_configuration_has_a_file_of_its_own() {
    let name = |id: &str| {
        let store = Store::beside("data/store.sqlite3", id);
        assert_eq!(store.path().parent(), Some(std::path::Path::new("data")));
        let name = store.path().file_name().unwrap();
        name.to_str().unwrap().to_owned()
    };
    assert_eq!(name("github"), "on-notification-github.json");
    assert_eq!(name("../work a"), "on-notification-%2E%2E%2Fwork%20a.json");
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().join("store").display().to_string();
    let (one, other) = (Store::beside(&at, "github"), Store::beside(&at, "work"));
    let _one = open(&one);
    assert!(other.open().unwrap().is_some());
}

#[test]
fn a_time_from_a_wrong_clock_does_not_stop_it() {
    let now = Utc::now();
    let mut book = Book::default();
    assert!(book.due(Some("key"), now));
    let mut next = |at| {
        book.last_look = Some(Look {
            key: Some("key".into()),
            next: at,
            trouble: None,
        });
        book.clone()
    };
    let soon = next(now + TimeDelta::minutes(1));
    assert!(!soon.due(Some("key"), now));
    assert!(soon.due(Some("key"), now + TimeDelta::minutes(1)));
    assert!(soon.due(Some("another"), now) && soon.due(None, now));
    assert!(next(now + TimeDelta::days(400)).due(Some("key"), now));
}

#[test]
fn only_what_a_target_was_asked_counts_as_a_failure() {
    let coded = |code: &str| {
        Told::of(&Err(Error::Remote {
            code: code.into(),
            message: String::new(),
            stacktrace: None,
        }))
    };
    assert_eq!(Told::of(&Ok(Value::Null)), Told::Yes);
    assert_eq!(coded("OBSERVER_NOT_FOUND"), Told::Gone);
    // Also what the engine says while its worker reconnects.
    assert_eq!(coded("OBSERVER_NOT_ACTIVE"), Told::NotNow);
    assert_eq!(coded("NOT_FUNCTION_OWNER"), Told::NotNow);
    assert_eq!(coded("invocation_failed"), Told::Failed);
    assert_eq!(Told::of(&Err(Error::NotConnected)), Told::NotNow);
    // The answer is lost: it may have arrived.
    assert_eq!(Told::of(&Err(Error::Timeout)), Told::Failed);
}
