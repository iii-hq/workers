//! The move of what `home` kept: nothing is lost, wherever it is cut.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::common::store::{Fault, Store, Wire};
use crate::common::worker::{Worker, add, asked, today};
use cockpit::dashboard::context::Contexts;
use cockpit::dashboard::keeper::Asked;
use cockpit::dashboard::kinds::Kinds;
use cockpit::dashboard::takeover::records::{Found, Inheritance};
use serde_json::{Value, json};

pub type Records = BTreeMap<String, Value>;

/// A store that `home` kept `changes` in, and the records it has to become.
pub async fn of_home(changes: usize) -> (Arc<Store>, Records) {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "first").await.unwrap();
    for n in 2..changes {
        let name = format!("Today {n}");
        let ops = json!([{ "op": "set_view", "view": "Today", "name": name }]);
        let back = json!([{ "op": "set_view", "view": name, "name": "Today" }]);
        let ops = if n % 2 == 0 { ops } else { back };
        let view = worker.board().await.views[0].id.clone();
        let mut ops = ops;
        ops[0]["view"] = json!(view);
        worker.apply(ops, "").await.unwrap();
    }
    let view = worker.board().await.views[0].id.clone();
    let half = json!([
        { "op": "set_view", "view": view, "name": "Today" },
        { "op": "remove", "view": view, "id": "nobody" },
    ]);
    let half = Asked {
        strict: false,
        ..asked(half, "last")
    };
    let done = worker.keeper.apply(half, &Kinds::default()).await.unwrap();
    assert_eq!(done.skipped[0].code, "COCKPIT_UNKNOWN_WIDGET");
    store.put("cockpit_chat/chat", json!({ "v": 1, "session_id": "s-1" }));
    let records = store.records();
    store.was_of_home();
    (store, records)
}

fn inheritance(store: &Arc<Store>) -> Inheritance {
    Inheritance::new(Wire::to(store))
}

fn of(records: &Records, worker: &str) -> Records {
    let records = records.iter().filter(|(at, _)| at.starts_with(worker));
    let records = records.map(|(at, value)| (at.clone(), value.clone()));
    records.collect()
}

fn is_moved(store: &Store, whole: &Records) -> bool {
    let records = store.records();
    let mut here = of(&records, "cockpit_");
    let done = here.remove("cockpit_board/moved").is_some();
    let fenced = |at: &str| {
        let was = whole.get(&format!("cockpit_{at}")).cloned();
        let fence = records.get(&format!("home_{at}"));
        fence.is_some_and(|fence| fence["v"] == 2 && fence["was"] == was.unwrap_or_default())
    };
    let fences = ["board/board", "chat/chat", "context/choices"];
    done && here == *whole && fences.into_iter().all(fenced)
}

fn assert_moved(store: &Store, whole: &Records, what: &str) {
    assert!(is_moved(store, whole), "{what}");
}

#[tokio::test]
async fn everything_that_home_kept_is_here_and_can_still_be_undone() {
    // More than are kept: each place has one.
    let (store, whole) = of_home(215).await;
    assert_eq!(whole.len(), 201 + 2);
    let move_it = inheritance(&store);
    assert_eq!(move_it.found().await.unwrap(), Found::Something);
    move_it.take().await.unwrap();
    assert_moved(&store, &whole, "moved");
    assert_eq!(move_it.found().await.unwrap(), Found::Moved);

    let worker = Worker::on(&store);
    let rev = worker.board().await.rev;
    assert_eq!(worker.shows().await, ["Today: chat"]);
    let again = worker.undo(Some("last")).await.unwrap();
    assert_eq!((again.prev_rev, again.rev), (rev, rev + 1));
    assert_eq!(worker.shows().await, ["Today 214: chat"]);
}

/// Killed, or without State, at each of its writes: the next start ends it.
#[tokio::test]
async fn a_move_that_is_cut_is_ended_by_the_next_start() {
    let (_, whole) = of_home(21).await;
    let mut cuts = 0;
    for at in 0.. {
        let mut cut = false;
        for fault in [Fault::Away, Fault::Unheard, Fault::Unflushed] {
            let (store, whole) = of_home(21).await;
            store.fails(std::iter::repeat_n(Fault::None, at).chain([fault]));
            cut = inheritance(&store).take().await.is_err();
            if !cut {
                break;
            }
            cuts += 1;
            // What was not on the disk is gone with State.
            store.fails([]);
            store.goes_away();
            store.comes_back(false);
            let next = inheritance(&store);
            let found = next.found().await.unwrap();
            let what = format!("{fault:?} at write {at}, then {found:?}");
            match found {
                Found::Something | Found::Begun => next.take().await.unwrap(),
                Found::Moved => {}
                Found::Nothing => panic!("{what}"),
            }
            assert_moved(&store, &whole, &what);
        }
        if !cut {
            break;
        }
    }
    // The fences, two copies, each change, and the word that it is done.
    assert_eq!(cuts, 3 * (3 + 2 + (whole.len() - 2) + 1));
}

/// State starts again at each call of the move, and answers for `cockpit` some
/// calls before it does for `home`: what it doesn't serve yet is not taken for
/// what `home` never kept.
#[tokio::test]
async fn a_state_that_is_half_back_loses_nothing() {
    let (kept, whole) = of_home(21).await;
    // `cockpit` has its scopes since it ran beside `home`.
    let beside = async || {
        let store = Arc::new(Store::default());
        store.was_of_home_too(&kept);
        let found = inheritance(&store).found().await.unwrap();
        assert_eq!(found, Found::Something);
        store
    };
    let store = beside().await;
    let before = store.calls();
    inheritance(&store).found().await.unwrap();
    let to_find = store.calls() - before;
    inheritance(&store).take().await.unwrap();
    let to_take = store.calls() - before - to_find;
    assert!(to_take > 201, "{to_take}");

    let mut lost = Vec::new();
    for half in 1..=4 {
        for at in 0..to_find {
            let store = beside().await;
            store.starts_again(at, half);
            let found = inheritance(&store).found().await;
            if !matches!(found, Ok(Found::Something) | Err(_)) {
                lost.push(format!("found, {half} calls from {at}: {found:?}"));
            }
        }
        for at in 0..to_take {
            let store = beside().await;
            store.starts_again(at, half);
            let move_it = inheritance(&store);
            if move_it.take().await.is_err() {
                store.starts_again(0, 0);
                let found = move_it.found().await.unwrap();
                assert!(matches!(found, Found::Something | Found::Begun));
                move_it.take().await.unwrap();
            }
            if !is_moved(&store, &whole) {
                lost.push(format!("take, {half} calls from {at}"));
            }
        }
    }
    assert!(lost.is_empty(), "{} times: {lost:#?}", lost.len());
}

/// State starts without its list of whose each scope is when that can't be read.
#[tokio::test]
async fn what_is_there_and_nobodys_is_not_left_behind() {
    let (store, whole) = of_home(5).await;
    store.knows_home(false);
    let move_it = inheritance(&store);
    let refused = move_it.found().await.unwrap_err();
    assert!(refused.why.contains("what `home` kept"), "{}", refused.why);
    assert!(move_it.take().await.is_err());

    // `home` ran again, and claimed them.
    store.knows_home(true);
    assert_eq!(move_it.found().await.unwrap(), Found::Something);
    move_it.take().await.unwrap();
    assert_moved(&store, &whole, "moved");
}

#[tokio::test]
async fn what_home_writes_meanwhile_is_moved_too() {
    let (store, mut whole) = of_home(5).await;
    let mut late = store.records()["home_board/board"].clone();
    late["board"]["views"][0]["name"] = json!("Late");
    store.is_overtaken_by("home_board/board", late.clone());
    inheritance(&store).take().await.unwrap();
    whole.insert("cockpit_board/board".into(), late);
    assert_moved(&store, &whole, "the last of it");
}

#[tokio::test]
async fn where_no_home_ran_there_is_nothing_to_move() {
    let store = Arc::new(Store::default());
    let none = inheritance(&store);
    store.goes_away();
    let away = none.found().await.unwrap_err();
    assert_eq!(away.why, "the state worker is not running");
    store.comes_back(true);
    assert_eq!(none.found().await.unwrap(), Found::Nothing);
    none.done().await.unwrap();
    assert_eq!(none.found().await.unwrap(), Found::Moved);
    none.fence_all().await.unwrap();
    assert_eq!(store.records().len(), 1);

    // One that ran and kept nothing.
    let store = Arc::new(Store::default());
    store.was_of_home();
    assert_eq!(inheritance(&store).found().await.unwrap(), Found::Nothing);
}

/// An older `home` that comes after the move can keep nothing of its own.
#[tokio::test]
async fn what_an_older_home_makes_after_the_move_is_fenced_and_not_copied() {
    let store = Arc::new(Store::default());
    inheritance(&store).done().await.unwrap();
    let worker = Worker::on(&store);
    worker.apply(today(), "").await.unwrap();
    let contexts = Contexts::new(Wire::to(&store));
    let choice = contexts.get().await.unwrap();

    let (late, _) = of_home(3).await;
    store.was_of_home_too(&late);
    inheritance(&store).fence_all().await.unwrap();
    for at in ["board/board", "chat/chat", "context/choices"] {
        let fence = &store.records()[&format!("home_{at}")];
        assert_eq!(fence["moved_to"], "cockpit");
    }
    assert!(store.records()["home_board/board"]["was"]["board"].is_object());
    assert_eq!(worker.shows().await, ["Today: chat"]);
    worker.apply(add("tmux"), "").await.unwrap();
    assert_eq!(contexts.get().await.unwrap(), choice);
}
