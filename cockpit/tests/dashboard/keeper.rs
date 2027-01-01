//! What is kept, and what is never lost: the keeper over a store that fails.

use std::sync::Arc;
use std::time::Duration;

use crate::common::device::Device;
use crate::common::store::{Fault, Store};
use crate::common::worker::{Worker, add, agent, ana, asked, code, shows, today};
use cockpit::dashboard::keeper::{Asked, now_ms};
use cockpit::dashboard::kinds::{Kinds, Shape};
use cockpit::dashboard::model::{Board, By};
use cockpit::dashboard::presence;
use cockpit::dashboard::refusal;
use serde_json::{Value, json};

#[tokio::test]
async fn a_change_is_kept_told_and_answered() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    let first = worker.apply(today(), "a").await.unwrap();
    assert_eq!((first.prev_rev, first.rev), (begin, begin + 1));
    assert_eq!(first.change.id, "a");
    let second = worker.apply(add("tmux"), "").await.unwrap();
    assert_eq!((second.prev_rev, second.rev), (begin + 1, begin + 2));
    assert_eq!(second.views.len(), 1);
    assert!(!second.change.id.is_empty());
    assert_eq!(worker.wire.told(), [begin + 1, begin + 2]);

    let again = Worker::on(&store);
    assert_eq!(again.board().await, worker.board().await);
    assert_eq!(again.shows().await, ["Today: chat tmux"]);
}

#[tokio::test]
async fn one_op_that_cannot_be_done_refuses_the_call_and_writes_nothing() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "").await.unwrap();
    let writes = store.writes();
    let ops = json!([
        { "op": "add", "view": "Today", "kind": "tmux" },
        { "op": "remove", "view": "Today", "id": "nobody" },
    ]);
    let refused = worker.apply(ops.clone(), "").await.unwrap_err();
    assert_eq!(refused.code, refusal::UNKNOWN_WIDGET);
    assert!(
        refused.message.starts_with("ops[1]: "),
        "{}",
        refused.message
    );
    assert_eq!(store.writes(), writes);
    assert_eq!(worker.shows().await, ["Today: chat"]);

    let lenient = Asked {
        strict: false,
        ..asked(ops, "")
    };
    let kinds = Kinds::default();
    let done = worker.keeper.apply(lenient, &kinds).await.unwrap();
    assert_eq!(done.skipped.len(), 1);
    assert_eq!(done.skipped[0].index, 1);
    assert_eq!(worker.shows().await, ["Today: chat tmux"]);
}

#[tokio::test]
async fn a_call_sent_again_is_done_once_and_answered_the_same_after_a_restart_too() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    let first = worker.apply(today(), "a").await.unwrap();
    let second = worker.apply(add("tmux"), "b").await.unwrap();
    assert_eq!(worker.apply(today(), "a").await.unwrap(), first);
    let restarted = Worker::on(&store);
    assert_eq!(restarted.apply(add("tmux"), "b").await.unwrap(), second);
    assert_eq!(restarted.board().await.rev, begin + 2);
}

#[tokio::test]
async fn a_change_that_changes_nothing_is_no_revision() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    worker.apply(today(), "").await.unwrap();
    worker.wire.told();
    let ops = json!([{ "op": "set_view", "view": "Today", "name": "Today" }]);
    let nothing = worker.apply(ops, "").await.unwrap();
    assert_eq!((nothing.prev_rev, nothing.rev), (begin + 1, begin + 1));
    assert!(nothing.change.ops.is_empty());
    assert!(worker.wire.told().is_empty());
}

#[tokio::test]
async fn dying_before_the_board_is_written_leaves_nothing_behind() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    worker.apply(today(), "a").await.unwrap();
    // What the change was is written, and the board is not.
    store.fails([Fault::None, Fault::Away]);
    let refused = worker.apply(add("tmux"), "b").await;
    assert_eq!(code(refused), refusal::STATE_UNAVAILABLE);

    let restarted = Worker::on(&store);
    assert_eq!(restarted.shows().await, ["Today: chat"]);
    // The next change takes its place, and it was never made.
    let other = restarted.apply(add("engine"), "c").await.unwrap();
    assert_eq!(other.rev, begin + 2);
    restarted.apply(add("tmux"), "b").await.unwrap();
    assert_eq!(restarted.shows().await, ["Today: chat engine tmux"]);
    restarted.undo(Some("c")).await.unwrap();
    assert_eq!(restarted.shows().await, ["Today: chat tmux"]);
}

#[tokio::test]
async fn dying_before_the_event_is_told_tells_it_after_the_restart() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    worker.apply(today(), "a").await.unwrap();
    drop(worker);
    let restarted = Worker::on(&store);
    restarted.keeper.refresh().await.unwrap();
    assert_eq!(restarted.wire.told(), [begin + 1]);
}

#[tokio::test]
async fn a_write_nobody_heard_of_is_found_when_it_is_sent_again() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    worker.apply(today(), "a").await.unwrap();
    worker.wire.told();
    store.fails([Fault::None, Fault::Unheard]);
    let refused = worker.apply(add("tmux"), "b").await.unwrap_err();
    assert_eq!(refused.code, refusal::STATE_UNAVAILABLE);
    assert!(
        refused.message.contains("same change_id"),
        "{}",
        refused.message
    );
    assert!(worker.wire.told().is_empty());

    let again = worker.apply(add("tmux"), "b").await.unwrap();
    assert_eq!((again.prev_rev, again.rev), (begin + 1, begin + 2));
    assert_eq!(worker.wire.told(), [begin + 2], "told once");
    assert_eq!(worker.shows().await, ["Today: chat tmux"]);
}

/// State changes its memory first, and answers with what it has there.
#[tokio::test]
async fn what_did_not_get_to_the_disk_is_neither_told_nor_answered() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    worker.apply(today(), "a").await.unwrap();
    worker.wire.told();
    store.fails([Fault::None].into_iter().chain([Fault::Unflushed; 4]));
    for _ in 0..2 {
        let refused = worker.apply(add("tmux"), "b").await;
        assert_eq!(code(refused), refusal::STATE_UNAVAILABLE);
        worker.keeper.refresh().await.unwrap_err();
    }
    store.goes_away();
    store.comes_back(false);
    worker.keeper.refresh().await.unwrap();
    assert_eq!(worker.shows().await, ["Today: chat"]);
    assert!(worker.wire.told().is_empty());

    // There is room on the disk when it is sent again.
    store.fails([Fault::None, Fault::Unflushed]);
    let refused = worker.apply(add("tmux"), "b").await;
    assert_eq!(code(refused), refusal::STATE_UNAVAILABLE);
    let again = worker.apply(add("tmux"), "b").await.unwrap();
    assert_eq!((again.prev_rev, again.rev), (begin + 1, begin + 2));
    assert_eq!(worker.wire.told(), [begin + 2]);
    store.goes_away();
    store.comes_back(false);
    let restarted = Worker::on(&store);
    assert_eq!(restarted.shows().await, ["Today: chat tmux"]);
}

#[tokio::test]
async fn a_restarted_worker_tells_what_is_on_the_disk() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "a").await.unwrap();
    store.fails([Fault::None, Fault::Unflushed, Fault::Unflushed]);
    let refused = worker.apply(add("tmux"), "b").await;
    assert_eq!(code(refused), refusal::STATE_UNAVAILABLE);
    // Devices keep their own copy meanwhile, with what they changed.
    let restarted = Worker::on(&store);
    let refused = restarted.keeper.stored().await;
    assert_eq!(code(refused), refusal::STATE_UNAVAILABLE);
    restarted.keeper.refresh().await.unwrap();
    assert_eq!(restarted.wire.told(), [restarted.board().await.rev]);
    store.goes_away();
    store.comes_back(false);
    assert_eq!(
        Worker::on(&store).shows().await,
        ["Today: chat tmux"],
        "it is on the disk"
    );
}

#[tokio::test]
async fn what_another_worker_wrote_is_told_when_it_is_on_the_disk() {
    let store = Arc::new(Store::default());
    let (one, two) = (Worker::on(&store), Worker::on(&store));
    let first = one.apply(today(), "").await.unwrap().rev;
    one.wire.told();
    two.board().await;
    store.fails([Fault::None].into_iter().chain([Fault::Unflushed; 2]));
    let refused = two.apply(add("tmux"), "a").await;
    assert_eq!(code(refused), refusal::STATE_UNAVAILABLE);
    one.keeper.refresh().await.unwrap_err();
    assert_eq!(one.shows().await, ["Today: chat"]);
    assert!(one.wire.told().is_empty());
    one.keeper.refresh().await.unwrap();
    assert_eq!(one.shows().await, ["Today: chat tmux"]);
    assert_eq!(one.wire.told(), [first + 1]);
}

#[tokio::test]
async fn a_change_that_cannot_be_read_is_told_when_it_can_be() {
    let store = Arc::new(Store::default());
    let (one, two) = (Worker::on(&store), Worker::on(&store));
    let first = one.apply(today(), "").await.unwrap().rev;
    two.keeper.refresh().await.unwrap();
    assert_eq!(two.wire.told(), [first]);

    one.apply(add("tmux"), "").await.unwrap();
    one.apply(add("engine"), "").await.unwrap();
    store.hides(Some("cockpit_changes_01/001"));
    two.keeper.refresh().await.unwrap_err();
    two.apply(add("folders"), "").await.unwrap();
    assert!(two.wire.told().is_empty(), "nothing goes past it");
    store.hides(None);
    // The board is the one it has.
    two.keeper.refresh().await.unwrap();
    assert_eq!(two.wire.told(), [first + 1, first + 2, first + 3]);
}

#[tokio::test]
async fn a_change_that_is_never_read_holds_the_others_for_a_minute() {
    let store = Arc::new(Store::default());
    let (one, two) = (Worker::on(&store), Worker::on(&store));
    let first = one.apply(today(), "").await.unwrap().rev;
    two.keeper.refresh().await.unwrap();
    two.wire.told();
    one.apply(add("tmux"), "").await.unwrap();
    one.apply(add("engine"), "").await.unwrap();
    store.hides(Some("cockpit_changes_01/001"));
    tokio::time::pause();
    two.keeper.refresh().await.unwrap_err();
    tokio::time::advance(Duration::from_secs(50)).await;
    two.keeper.refresh().await.unwrap_err();
    assert!(two.wire.told().is_empty());
    tokio::time::advance(Duration::from_secs(20)).await;
    two.keeper.refresh().await.unwrap();
    // Devices ask for the board, as one is missing.
    let told = two.wire.changes();
    assert_eq!(told.len(), 1);
    assert_eq!((told[0].prev_rev, told[0].rev), (first + 1, first + 2));
    assert_eq!(told[0].ops.len(), 1, "the change itself");
}

#[tokio::test]
async fn the_board_is_told_in_the_place_of_a_last_change_that_is_gone() {
    let store = Arc::new(Store::default());
    let (one, two) = (Worker::on(&store), Worker::on(&store));
    let first = one.apply(today(), "").await.unwrap().rev;
    two.keeper.refresh().await.unwrap();
    two.wire.told();
    let night = json!([{ "op": "add_view", "name": "Night", "items": [{ "kind": "chat" }] }]);
    one.apply(night, "").await.unwrap();
    let last = one.apply(add("tmux"), "mine").await.unwrap();
    for n in ["01/001", "02/002"] {
        store.put(&format!("cockpit_changes_{n}"), json!(null));
    }
    two.keeper.refresh().await.unwrap();
    let told = two.wire.changes();
    let board = two.board().await;
    // Once, for both, and it goes on whatever a device has of before.
    assert_eq!(told.len(), 1);
    assert_eq!((told[0].prev_rev, told[0].rev), (first + 1, last.rev));
    assert_eq!(
        (&told[0].views, &told[0].order),
        (&board.views, &board.order())
    );
    assert_eq!(told[0].change_id, "mine");
    assert!(told[0].ops.is_empty());
    two.keeper.refresh().await.unwrap();
    assert!(two.wire.told().is_empty());
}

/// And devices hear of it then, not with the next change.
#[tokio::test]
async fn the_board_is_told_in_the_place_of_a_last_change_that_is_never_read() {
    let store = Arc::new(Store::default());
    let (one, two) = (Worker::on(&store), Worker::on(&store));
    one.apply(today(), "").await.unwrap();
    two.keeper.refresh().await.unwrap();
    two.wire.told();
    let last = one.apply(add("tmux"), "").await.unwrap().rev;
    store.hides(Some("cockpit_changes_01/001"));
    tokio::time::pause();
    two.keeper.refresh().await.unwrap_err();
    tokio::time::advance(Duration::from_secs(61)).await;
    two.keeper.refresh().await.unwrap();
    let told = two.wire.changes();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].rev, last);
    assert_eq!(told[0].views, two.board().await.views);
}

#[tokio::test]
async fn a_write_nobody_heard_of_can_be_undone() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "a").await.unwrap();
    store.fails([Fault::None, Fault::Unheard]);
    worker.apply(add("tmux"), "b").await.unwrap_err();
    worker.undo(Some("b")).await.unwrap();
    assert_eq!(worker.shows().await, ["Today: chat"]);
}

#[tokio::test]
async fn two_workers_over_one_store_lose_no_change() {
    let store = Arc::new(Store::default());
    let (one, two) = (Worker::on(&store), Worker::on(&store));
    let begin = one.board().await.rev;
    one.apply(today(), "").await.unwrap();
    two.board().await;
    one.apply(add("tmux"), "").await.unwrap();
    // It starts from an older board, and does it on the one there is.
    let done = two.apply(add("engine"), "").await.unwrap();
    assert_eq!((done.prev_rev, done.rev), (begin + 2, begin + 3));
    assert_eq!(two.shows().await, ["Today: chat tmux engine"]);
    let told = [1, 2, 3].map(|nth| begin + nth);
    assert_eq!(two.wire.told(), told, "the other's too, in order");
    let done = one.apply(add("folders"), "").await.unwrap();
    assert_eq!(done.rev, begin + 4);
    assert_eq!(one.shows().await, ["Today: chat tmux engine folders"]);
}

#[tokio::test]
async fn a_change_id_is_of_one_change_and_of_who_made_it() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    worker.apply(today(), "a").await.unwrap();
    worker
        .apply_by(agent(Some("s-1")), add("tmux"), "b", "")
        .await;
    let kinds = Kinds::default();
    let send = async |by: By, ops: Value| {
        let asked = Asked {
            by,
            ..asked(ops, "b")
        };
        worker.keeper.apply(asked, &kinds).await
    };
    let first = send(agent(Some("s-1")), add("tmux")).await.unwrap();
    assert_eq!(first.rev, begin + 2);
    // A connection whose name came late is nobody yet, and may be who it was.
    assert_eq!(send(agent(None), add("tmux")).await.unwrap(), first);
    for (by, ops) in [
        (agent(Some("s-1")), add("engine")),
        (agent(Some("s-2")), add("tmux")),
        (ana(), add("tmux")),
    ] {
        let refused = send(by, ops).await.unwrap_err();
        assert_eq!(refused.code, refusal::BAD_OP);
        assert!(refused.message.contains("change_id \"b\" was used"));
    }
    // An undo has an id too, which nobody asked for with ops.
    let undone = worker.undo(Some("b")).await.unwrap();
    let again = worker.apply(add("tmux"), &undone.change.id).await;
    assert_eq!(code(again), refusal::BAD_OP);
}

/// Not the one of the change before.
fn another_size(nth: usize) -> Value {
    let size = ["S", "M", "L"][nth % 3];
    json!([{ "op": "resize", "view": "Today", "id": "chat", "size": size }])
}

#[tokio::test]
async fn the_last_200_changes_are_kept() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    worker.apply(today(), "first").await.unwrap();
    for at in 0..205 {
        let ops = match at {
            5 => add("tmux"),
            at => another_size(at),
        };
        worker.apply(ops, &format!("c{at}")).await.unwrap();
    }
    // Of 200 changes, of the one before them, and the board.
    assert_eq!(store.records().len(), 202);
    assert_eq!(
        code(worker.undo(Some("c4")).await),
        refusal::NOTHING_TO_UNDO
    );
    assert_eq!(worker.shows().await, ["Today: chat tmux"]);
    worker.undo(Some("c5")).await.unwrap();
    assert_eq!(worker.shows().await, ["Today: chat"]);
    let restarted = Worker::on(&store);
    let again = restarted.apply(another_size(204), "c204").await.unwrap();
    assert_eq!(again.rev, begin + 206, "as it was answered then");
}

#[tokio::test]
async fn a_change_that_was_not_made_costs_none_of_those_that_are_kept() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "first").await.unwrap();
    for at in 0..199 {
        worker
            .apply(another_size(at), &format!("c{at}"))
            .await
            .unwrap();
    }
    // Its record is written, and the board that names it is not.
    store.fails([Fault::None, Fault::Away]);
    let refused = worker.apply(add("tmux"), "c199").await;
    assert_eq!(code(refused), refusal::STATE_UNAVAILABLE);
    for worker in [&worker, &Worker::on(&store)] {
        let first = worker.apply(today(), "first").await.unwrap();
        assert_eq!(first.views.len(), 1, "as it was answered then");
        let refused = worker.undo(Some("first")).await.unwrap_err();
        let why = "You changed the size of Chat in \"Today\" since, so \"Today\" stays";
        assert_eq!(refused.message, why);
    }
}

#[tokio::test]
async fn a_worker_that_is_behind_writes_over_no_change_of_another() {
    let store = Arc::new(Store::default());
    let (one, two) = (Worker::on(&store), Worker::on(&store));
    one.apply(today(), "").await.unwrap();
    two.board().await;
    one.apply(add("tmux"), "a").await.unwrap();
    two.apply(add("engine"), "b").await.unwrap();
    assert_eq!(two.shows().await, ["Today: chat tmux engine"]);
    let undone = one.undo(Some("a")).await.unwrap();
    assert_eq!(undone.change.ops[0]["id"], "tmux");
    assert_eq!(one.shows().await, ["Today: chat engine"]);
}

/// Two workers that both keep what their change was before either board is
/// written: the first adds tmux, and its board comes before the next write.
async fn at_once() -> (Arc<Store>, Worker) {
    let store = Arc::new(Store::default());
    let (one, two) = (Worker::on(&store), Worker::on(&store));
    one.apply(today(), "").await.unwrap();
    two.keeper.refresh().await.unwrap();
    let before = store.records()["cockpit_board/board"].clone();
    one.apply(add("tmux"), "a").await.unwrap();
    let after = store.records()["cockpit_board/board"].clone();
    store.put("cockpit_board/board", before);
    store.is_overtaken_by("cockpit_board/board", after);
    two.wire.told();
    (store, two)
}

/// Breaks the views of the board that is stored.
fn breaks(store: &Store) {
    let mut raw = store.records()["cockpit_board/board"].clone();
    raw["board"]["views"] = json!(null);
    store.put("cockpit_board/board", raw);
}

#[tokio::test]
async fn a_change_that_lost_is_not_in_what_is_made_again() {
    let (store, two) = at_once().await;
    store.fails([Fault::None, Fault::None, Fault::Away]);
    let refused = two.apply(add("engine"), "b").await;
    assert_eq!(code(refused), refusal::STATE_UNAVAILABLE);
    breaks(&store);
    assert_eq!(Worker::on(&store).shows().await, ["Today: chat tmux"]);
}

#[tokio::test]
async fn a_change_that_lost_leaves_what_the_other_was() {
    let (store, two) = at_once().await;
    let done = two.apply(add("engine"), "b").await.unwrap();
    assert_eq!(two.wire.told(), [done.rev - 1, done.rev], "the other's too");
    assert_eq!(two.shows().await, ["Today: chat tmux engine"]);
    let undone = Worker::on(&store).undo(Some("a")).await.unwrap();
    assert_eq!(undone.change.ops[0]["id"], "tmux");
    breaks(&store);
    assert_eq!(Worker::on(&store).shows().await, ["Today: chat engine"]);
}

#[tokio::test]
async fn without_state_home_is_read_from_memory_and_not_changed() {
    let store = Arc::new(Store::default());
    store.goes_away();
    let worker = Worker::on(&store);
    // Never read: an empty Dashboard would be taken for the real one.
    assert_eq!(
        code(worker.keeper.stored().await),
        refusal::STATE_UNAVAILABLE
    );
    store.comes_back(false);
    worker.apply(today(), "").await.unwrap();
    store.goes_away();
    assert_eq!(worker.shows().await, ["Today: chat"]);
    let refused = worker.apply(add("tmux"), "x").await.unwrap_err();
    assert_eq!(refused.code, refusal::STATE_UNAVAILABLE);
    assert!(
        refused.message.contains("Nothing was changed"),
        "{}",
        refused.message
    );
    store.comes_back(false);
    worker.apply(add("tmux"), "x").await.unwrap();
    assert_eq!(worker.shows().await, ["Today: chat tmux"]);
}

#[tokio::test]
async fn a_state_that_came_back_empty_gets_home_again() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    worker.apply(today(), "a").await.unwrap();
    store.goes_away();
    store.comes_back(true);
    let keeper = worker.keeper.clone();
    let tending = tokio::spawn(async move { keeper.tend().await });
    let written = async {
        while store.records().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let written = tokio::time::timeout(Duration::from_secs(5), written).await;
    written.expect("The Dashboard is written again");
    tending.abort();
    let restarted = Worker::on(&store);
    assert_eq!(restarted.shows().await, ["Today: chat"]);
    assert_eq!(restarted.board().await.rev, begin + 1);
    restarted.apply(add("tmux"), "").await.unwrap();
    assert_eq!(restarted.board().await.rev, begin + 2);
}

/// The events of `worker` that `device` did not hear yet. It asks for the board
/// when it has to: how often.
async fn hears(device: &mut Device, worker: &Worker) -> usize {
    let events = std::mem::take(&mut *worker.wire.told.lock().unwrap());
    let mut asked = 0;
    for event in events {
        if device.hear(&serde_json::from_value(event.event).unwrap()) {
            let at = device.base.rev;
            device.board(worker.board().await, at);
            asked += 1;
        }
    }
    asked
}

#[tokio::test]
async fn devices_follow_a_home_that_begins_again_with_nothing() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let mut device = Device::default();
    for ops in [today(), add("tmux"), add("engine")] {
        worker.apply(ops, "").await.unwrap();
    }
    assert_eq!(hears(&mut device, &worker).await, 1);
    assert_eq!(device.base, worker.board().await);

    // State lost everything, and the worker began again.
    tokio::time::sleep(Duration::from_millis(20)).await;
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "").await.unwrap();
    let rev = worker.board().await.rev;
    assert!(rev > device.base.rev, "{rev} after {}", device.base.rev);
    assert_eq!(hears(&mut device, &worker).await, 1, "as after any gap");
    assert_eq!(shows(&device.base), ["Today: chat"]);
    worker.apply(add("tmux"), "").await.unwrap();
    assert_eq!(hears(&mut device, &worker).await, 0);
    assert_eq!(device.base, worker.board().await);
}

#[tokio::test]
async fn an_empty_home_has_one_revision_until_somebody_changes_it() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let mut device = Device {
        base: worker.board().await,
        ..Device::default()
    };
    let now = now_ms();
    assert!((now - 5_000..=now).contains(&device.base.rev));
    tokio::time::sleep(Duration::from_millis(5)).await;
    worker.keeper.look_again();
    let keeper = worker.keeper.clone();
    let tending = tokio::spawn(async move { keeper.tend().await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    tending.abort();
    let gone = json!([{ "op": "remove_view", "view": "Today" }]);
    worker.apply(gone, "").await.unwrap_err();
    assert_eq!(worker.board().await, device.base);
    assert_eq!(store.writes(), 0);

    // Another worker, before anything was written, and one more change.
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    assert!(begin > device.base.rev);
    let first = worker.apply(today(), "").await.unwrap();
    assert_eq!((first.prev_rev, first.rev), (begin, begin + 1));
    hears(&mut device, &worker).await;
    assert_eq!(device.base, worker.board().await);
}

#[tokio::test]
async fn a_board_made_again_without_any_revision_begins_at_the_time() {
    let store = Arc::new(Store::default());
    // The scopes are claimed by whoever wrote it.
    Worker::on(&store).board().await;
    store.put("cockpit_board/board", json!("Dashboard"));
    let before = now_ms();
    let rev = Worker::on(&store).board().await.rev;
    assert!((before..=now_ms() + 1).contains(&rev), "{rev}");
}

#[tokio::test]
async fn what_a_newer_worker_wrote_is_left_alone() {
    let store = Arc::new(Store::default());
    let newer = json!({ "v": 2, "tabs": [] });
    // The scopes are claimed by whoever wrote it.
    Worker::on(&store).board().await;
    store.put("cockpit_board/board", newer.clone());
    let worker = Worker::on(&store);
    assert_eq!(
        code(worker.apply(today(), "").await),
        refusal::STATE_UNAVAILABLE
    );
    assert_eq!(store.records()["cockpit_board/board"], newer);
}

type Breaks = fn(&mut Value);

/// The Dashboard with two views, the second changed last, and what is stored of
/// it.
async fn stored_home() -> (Arc<Store>, Worker, Value) {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "a").await.unwrap();
    let night = json!([{ "op": "add_view", "name": "Night", "items": [{ "kind": "engine" }] }]);
    worker.apply(night, "b").await.unwrap();
    let ops = json!([{ "op": "add", "view": "Night", "kind": "tmux" }]);
    worker.apply(ops, "c").await.unwrap();
    let raw = store.records()["cockpit_board/board"].clone();
    (store, worker, raw)
}

#[tokio::test]
async fn a_board_that_cannot_be_read_is_made_again_of_its_changes_and_kept_aside() {
    let home = ["Today: chat", "Night: engine tmux"];
    let broken: [(&str, Breaks); 5] = [
        ("a view", |raw| raw["board"]["views"][1]["items"] = json!(3)),
        ("a field", |raw| raw["board"]["rev"] = json!("three")),
        ("no views", |raw| raw["board"] = json!(null)),
        ("no changes", |raw| raw["changes"] = json!({})),
        ("all of it", |raw| *raw = json!("Dashboard")),
    ];
    for (what, breaks) in broken {
        let (store, worker, mut raw) = stored_home().await;
        let before = worker.board().await.rev;
        breaks(&mut raw);
        store.put("cockpit_board/board", raw.clone());
        let worker = Worker::on(&store);
        assert_eq!(worker.shows().await, home, "{what}");
        assert_eq!(store.records()["cockpit_board/unreadable"], raw, "{what}");
        // A device that has the board of before is behind this one, and hears
        // of it.
        let again = worker.board().await.rev;
        assert!(again > before, "{what}");
        worker.keeper.refresh().await.unwrap();
        let told = worker.wire.changes().pop().unwrap();
        assert_eq!((told.rev, told.views.len()), (again, 2), "{what}");
        worker.apply(add("folders"), "d").await.unwrap();
        worker.undo(None).await.unwrap();
        assert_eq!(Worker::on(&store).shows().await, home, "{what}");
        // The changes are still there when the board could name them.
        let undone = worker.undo(Some("c")).await;
        match raw["changes"].is_array() {
            true => assert_eq!(undone.unwrap().rev, again + 3, "{what}"),
            false => assert_eq!(code(undone), refusal::NOTHING_TO_UNDO, "{what}"),
        }
    }
}

#[tokio::test]
async fn a_view_that_did_not_change_lately_is_as_the_broken_board_has_it() {
    let (store, _, mut raw) = stored_home().await;
    raw["next"] = json!(-1);
    store.put("cockpit_board/board", raw);
    // The records of before the last change are gone.
    for n in ["00/000", "01/001"] {
        store.put(&format!("cockpit_changes_{n}"), json!(null));
    }
    let worker = Worker::on(&store);
    let home = ["Today: chat", "Night: engine tmux"];
    assert_eq!(worker.shows().await, home);
}

#[tokio::test]
async fn a_change_that_was_never_made_is_not_in_what_is_made_again() {
    let (store, worker, _) = stored_home().await;
    store.fails([Fault::None, Fault::Away]);
    let refused = worker.apply(add("storage"), "d").await;
    assert_eq!(code(refused), refusal::STATE_UNAVAILABLE);
    let raw = store.records()["cockpit_board/board"].clone();
    // The board's own revision tells when the names of the changes are broken.
    for broken in ["/board/v", "/changes"] {
        let mut raw = raw.clone();
        *raw.pointer_mut(broken).unwrap() = json!(null);
        store.put("cockpit_board/board", raw);
        let worker = Worker::on(&store);
        assert_eq!(worker.shows().await, ["Today: chat", "Night: engine tmux"]);
    }
}

#[tokio::test]
async fn a_board_broken_under_a_worker_is_the_one_it_has_again() {
    let (store, worker, raw) = stored_home().await;
    store.put("cockpit_board/board", json!({ "v": 1 }));
    // It finds out when it writes.
    worker.apply(add("folders"), "d").await.unwrap();
    assert_eq!(
        Worker::on(&store).shows().await,
        ["Today: chat folders", "Night: engine tmux"]
    );
    assert_eq!(
        store.records()["cockpit_board/unreadable"],
        json!({ "v": 1 })
    );
    worker.undo(Some("c")).await.unwrap();
    assert_eq!(raw["next"], 3);
}

/// Its new changes come after the other's in the records too.
#[tokio::test]
async fn what_follows_a_board_made_again_is_the_newest_there_is() {
    let (store, one, _) = stored_home().await;
    let behind = Worker::on(&store);
    behind.board().await;
    one.apply(add("folders"), "").await.unwrap();
    one.apply(add("agents"), "").await.unwrap();
    store.put("cockpit_board/board", json!("Dashboard"));
    behind.keeper.refresh().await.unwrap();
    let done = behind.apply(add("engine"), "").await.unwrap();
    let there = behind.shows().await;
    store.put("cockpit_board/board", json!("Dashboard"));
    let after = Worker::on(&store);
    assert_eq!(after.shows().await, there);
    assert!(after.board().await.rev > done.rev);
}

/// Nor does it write over one that the broken board does not name.
#[tokio::test]
async fn what_follows_a_board_made_again_goes_past_changes_it_did_not_name() {
    let (store, one, mut old) = stored_home().await;
    let behind = Worker::on(&store);
    behind.board().await;
    one.apply(add("folders"), "").await.unwrap();
    one.apply(add("agents"), "").await.unwrap();
    old["board"]["views"][0]["items"] = json!(3);
    store.put("cockpit_board/board", old);
    behind.keeper.refresh().await.unwrap();
    behind.apply(add("engine"), "").await.unwrap();
    let there = behind.shows().await;
    store.put("cockpit_board/board", json!("Dashboard"));
    assert_eq!(Worker::on(&store).shows().await, there);
}

/// The clock may be behind, so the time is not enough.
#[tokio::test]
async fn a_board_made_again_is_above_every_change_there_is() {
    let ahead = now_ms() + 1_000_000;
    // One that is not the last, and one that the board does not name.
    for (at, named) in [("01/001", 3), ("02/002", 1)] {
        let (store, _, mut raw) = stored_home().await;
        let at = format!("cockpit_changes_{at}");
        let mut change = store.records()[&at].clone();
        change["changed"]["rev"] = json!(ahead);
        store.put(&at, change);
        raw["changes"].as_array_mut().unwrap().truncate(named);
        raw["board"]["views"] = json!(null);
        store.put("cockpit_board/board", raw);
        assert_eq!(Worker::on(&store).board().await.rev, ahead + 1, "{at}");
    }
}

/// Making a board again leaves no record, so its revision is of the time.
#[tokio::test]
async fn two_that_are_behind_do_not_make_two_boards_of_one_revision() {
    let (store, one, _) = stored_home().await;
    let two = Worker::on(&store);
    two.board().await;
    one.apply(add("folders"), "").await.unwrap();
    let three = Worker::on(&store);
    three.board().await;
    one.apply(add("agents"), "").await.unwrap();
    store.put("cockpit_board/board", json!("Dashboard"));
    three.keeper.refresh().await.unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    store.put("cockpit_board/board", json!("Dashboard"));
    two.keeper.refresh().await.unwrap();
    assert!(two.board().await.rev > three.board().await.rev);
}

#[tokio::test]
async fn an_old_board_that_is_broken_does_not_bring_its_revision_back() {
    let (store, worker, mut raw) = stored_home().await;
    let before = worker.board().await.rev;
    raw["board"]["rev"] = json!(7);
    raw["board"]["views"] = json!(3);
    store.put("cockpit_board/board", raw);
    for n in ["00/000", "01/001", "02/002"] {
        store.put(&format!("cockpit_changes_{n}"), json!(null));
    }
    worker.keeper.refresh().await.unwrap();
    assert!(worker.board().await.rev > before);
}

/// Of two workers one wrote last, and the other finds the board broken.
#[tokio::test]
async fn a_worker_that_is_behind_makes_the_board_again_above_what_devices_have() {
    let breaks: [(&str, Breaks); 2] = [
        ("a view", |raw| raw["board"]["views"][0]["items"] = json!(3)),
        ("all of it", |raw| *raw = json!("Dashboard")),
    ];
    for (what, breaks) in breaks {
        let (store, one, _) = stored_home().await;
        let behind = Worker::on(&store);
        behind.keeper.refresh().await.unwrap();
        behind.wire.told();
        one.apply(add("folders"), "").await.unwrap();
        let last = one.apply(add("agents"), "").await.unwrap().rev;
        let mut raw = store.records()["cockpit_board/board"].clone();
        breaks(&mut raw);
        store.put("cockpit_board/board", raw);

        behind.keeper.refresh().await.unwrap();
        let board = behind.board().await;
        assert!(board.rev > last, "{what}");
        let told = behind.wire.changes();
        assert_eq!(told.len(), 1, "{what}");
        assert_eq!(told[0].rev, board.rev, "{what}");
        assert_eq!(told[0].views, board.views, "{what}");
        // Its id is no change's, so no device takes it for one of its own.
        let id = told[0].change_id.as_str();
        let refused = behind.apply(add("engine"), id).await;
        assert_eq!(code(refused), refusal::BAD_OP, "{what}: {id}");
        behind.apply(add("engine"), "").await.unwrap();
        assert_eq!(behind.wire.told(), [board.rev + 1], "{what}");
    }
}

#[tokio::test]
async fn numbers_that_make_no_sense_stop_nothing() {
    let (store, _, mut raw) = stored_home().await;
    for kept in raw["changes"].as_array_mut().unwrap() {
        kept["rev"] = json!(0);
    }
    store.put("cockpit_board/board", raw);
    let worker = Worker::on(&store);
    worker.board().await;
    worker.apply(add("folders"), "").await.unwrap();
}

#[tokio::test]
async fn a_key_named_after_a_field_does_not_take_its_place() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "").await.unwrap();
    let ops = json!([
        { "op": "set_view", "view": "Today", "id": "other", "items": [], "name": "Work", "tint": 1 },
        { "op": "add_view", "id": "night", "name": "Night",
          "items": [{ "id": "q", "kind": "acme/orders", "before": "chat", "at": 1.5 }] },
    ]);
    let lenient = Asked {
        strict: false,
        ..asked(ops, "")
    };
    let kinds = Kinds::default();
    worker.keeper.apply(lenient, &kinds).await.unwrap();
    assert_eq!(Worker::on(&store).board().await, worker.board().await);
    assert_eq!(worker.shows().await, ["Work: chat", "Night: acme/orders"]);
    // An item that says where it goes twice could not be put back.
    let gone = json!([{ "op": "remove_view", "view": "Night" }]);
    worker.apply(gone, "").await.unwrap();
    worker.undo(None).await.unwrap();
    assert_eq!(worker.shows().await, ["Work: chat", "Night: acme/orders"]);
}

#[tokio::test]
async fn home_takes_a_megabyte_at_most() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "").await.unwrap();
    let kinds = Kinds::default();
    let long = json!({ "text": "x".repeat(8_000) });
    let full = json!({ "op": "add_view", "name": "Full",
        "items": vec![json!({ "kind": "acme/orders", "params": long }); 60] });
    let send = |ops: Value| Asked {
        strict: false,
        ..asked(ops, "")
    };
    let two = worker.keeper.apply(send(json!([full, full])), &kinds);
    two.await.unwrap();
    let writes = store.writes();
    let refused = worker.keeper.apply(send(json!([full])), &kinds).await;
    let refused = refused.unwrap_err();
    assert_eq!(refused.code, refusal::LIMIT);
    assert!(refused.message.contains("1048576"), "{}", refused.message);
    assert_eq!(store.writes(), writes);
    assert_eq!(worker.board().await.views.len(), 3);
}

#[tokio::test]
async fn a_change_can_ask_for_the_revision_it_saw() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    worker.apply(today(), "a").await.unwrap();
    let kinds = Kinds::default();
    let at = |rev| Asked {
        if_rev: Some(rev),
        ..asked(add("tmux"), "b")
    };
    assert_eq!(
        code(worker.keeper.apply(at(begin), &kinds).await),
        refusal::STALE
    );
    worker.keeper.apply(at(begin + 1), &kinds).await.unwrap();
    // Sent again it is still the change that was made, at a revision gone by.
    worker.keeper.apply(at(begin + 1), &kinds).await.unwrap();
}

#[tokio::test]
async fn a_call_has_limits() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "").await.unwrap();
    assert_eq!(code(worker.apply(json!([]), "").await), refusal::BAD_OP);
    let many = vec![add("tmux")[0].clone(); 201];
    assert_eq!(code(worker.apply(json!(many), "").await), refusal::LIMIT);
    let nested = |levels: usize| {
        let deep = (0..levels).fold(json!(1), |inner, _| json!([inner]));
        let params = json!({ "text": deep });
        json!([{ "op": "add", "view": "Today", "kind": "acme/orders", "params": params }])
    };
    let kinds = Kinds::default();
    for (levels, fits) in [(30, true), (31, false), (100, false)] {
        let lenient = Asked {
            strict: false,
            ..asked(nested(levels), "")
        };
        let done = worker.keeper.apply(lenient, &kinds).await;
        assert_eq!(
            done.map_err(|refused| refused.code).err(),
            (!fits).then_some(refusal::LIMIT)
        );
    }
    let long = "x".repeat(65);
    assert_eq!(
        code(worker.apply(add("tmux"), &long).await),
        refusal::BAD_OP
    );
    // However long a list is, it is read up to where it is too long.
    let widgets = |kind: &str| {
        let ids = 0..10_000;
        let items: Vec<_> = ids
            .map(|id| json!({ "kind": kind, "id": format!("w{id}") }))
            .collect();
        json!([{ "op": "add_view", "name": "Many", "items": items }])
    };
    let names: Vec<_> = (0..10_000).map(|nth| format!("form {nth}")).collect();
    let named = json!([{ "op": "set_view", "view": "Today", "on": names }]);
    let kinds = Kinds::with([("acme/orders".to_string(), Shape::default())]);
    for (ops, why) in [
        (widgets("acme/orders"), refusal::LIMIT),
        (named, refusal::BAD_OP),
    ] {
        for strict in [false, true] {
            let asked = Asked {
                strict,
                ..asked(ops.clone(), "")
            };
            let done = worker.keeper.apply(asked, &kinds).await;
            let done = done.map(|done| done.skipped[0].code.clone());
            assert_eq!(done.unwrap_or_else(|refused| refused.code.into()), why);
        }
    }
}

#[tokio::test]
async fn a_temporary_view_goes_when_its_time_comes() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "a").await.unwrap();
    let until = now_ms() + 150;
    let temp = json!([{
        "op": "add_view", "name": "Why the sync failed",
        "temp": { "device": "mac", "until": until },
    }]);
    worker.apply(temp, "b").await.unwrap();
    worker.wire.told.lock().unwrap().clear();
    let keeper = worker.keeper.clone();
    let tending = tokio::spawn(async move { keeper.tend().await });
    let gone = async {
        while worker.wire.told.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let gone = tokio::time::timeout(Duration::from_secs(5), gone).await;
    gone.expect("the view goes");
    tending.abort();
    assert!(now_ms() >= until);
    let told = worker.wire.told.lock().unwrap()[0].event.clone();
    assert_eq!(told["by"], json!({ "kind": "worker" }));
    assert_eq!(told["removed"].as_array().unwrap().len(), 1);
    assert_eq!(worker.shows().await, ["Today: chat"]);
    // Nobody asked for that, so "undo" is about the view, which is gone.
    let refused = worker.undo(None).await.unwrap_err();
    assert_eq!(refused.code, refusal::NOTHING_TO_UNDO);
    assert!(
        refused.message.contains("temporary, and its time came"),
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_temporary_view_is_gone_when_its_time_comes_even_before_it_is_taken_off() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "").await.unwrap();
    let why = |until: u64| json!([{ "op": "add_view", "name": "Why", "temp": { "device": "mac", "until": until } }]);
    for id in ["a", "b"] {
        worker.apply(why(now_ms() + 40), id).await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        // Nobody tends the keeper here: a call finds it.
        match id {
            "a" => {
                let ops = json!([{ "op": "set_view", "view": "Why", "temp": false }]);
                assert_eq!(code(worker.apply(ops, "").await), refusal::UNKNOWN_VIEW);
            }
            _ => assert_eq!(code(worker.undo(None).await), refusal::NOTHING_TO_UNDO),
        }
        assert_eq!(worker.shows().await, ["Today: chat"]);
    }
    let told = worker.wire.told.lock().unwrap();
    let last = &told.last().unwrap().event;
    assert_eq!(last["by"], json!({ "kind": "worker" }));
}

mod imports {
    use super::*;

    fn device(id: &str, name: &str) -> presence::Device {
        presence::Device {
            id: id.into(),
            name: name.into(),
            form: Some("phone".into()),
        }
    }

    fn items(kinds: &[&str]) -> Vec<Value> {
        let each = kinds.iter();
        each.map(|kind| json!({ "id": kind, "kind": kind, "size": "M" }))
            .collect()
    }

    async fn bring(worker: &Worker, id: &str, kinds: &[&str], saved: bool) -> (String, Board) {
        let device = device(id, &format!("{id} of Ana"));
        let items = items(kinds);
        let brought = worker.keeper.import(device, &items, saved, ana()).await;
        brought.unwrap()
    }

    #[tokio::test]
    async fn every_device_finds_its_home_and_none_brings_it_twice() {
        let store = Arc::new(Store::default());
        let worker = Worker::on(&store);
        // The first is "Today", changed or not.
        let (first, board) = bring(&worker, "Mac", &["chat", "tmux"], false).await;
        assert_eq!(shows(&board), ["Today: chat tmux"]);
        let begin = board.rev;
        // As it came: nothing to bring.
        let (view, board) = bring(&worker, "Tablet", &["engine"], false).await;
        assert_eq!((view, board.rev), (first.clone(), begin));
        // The same as a view there is.
        let (view, board) = bring(&worker, "Laptop", &["chat", "tmux"], true).await;
        assert_eq!((view, board.rev), (first.clone(), begin));
        // Another order is another Dashboard.
        let (own, board) = bring(&worker, "Phone", &["tmux", "chat"], true).await;
        assert_eq!(
            shows(&board),
            ["Today: chat tmux", "Phone of Ana: tmux chat"]
        );
        assert_ne!(own, first);

        // Again, whatever it has now, after a restart too.
        let worker = Worker::on(&store);
        for (id, view) in [("Mac", &first), ("Tablet", &first), ("Phone", &own)] {
            let (again, board) = bring(&worker, id, &["storage"], true).await;
            assert_eq!((&again, board.rev), (view, begin + 1), "{id}");
        }
        // Its view is gone: the first one is as good as any.
        let gone = json!([{ "op": "remove_view", "view": own }]);
        worker.apply(gone, "").await.unwrap();
        assert_eq!(bring(&worker, "Phone", &["storage"], true).await.0, first);
    }

    #[tokio::test]
    async fn an_empty_layout_is_brought_only_when_it_is_the_first() {
        let store = Arc::new(Store::default());
        let worker = Worker::on(&store);
        let (first, board) = bring(&worker, "Mac", &[], true).await;
        assert_eq!(shows(&board), ["Today: "], "as the device had it");
        let begin = board.rev;
        let chat = json!([{ "op": "add", "view": "Today", "kind": "chat" }]);
        worker.apply(chat, "").await.unwrap();
        let (view, board) = bring(&worker, "Phone", &[], true).await;
        assert_eq!((view, board.rev), (first, begin + 1));
    }

    #[tokio::test]
    async fn a_device_that_shows_none_opens_the_first() {
        let store = Arc::new(Store::default());
        let worker = Worker::on(&store);
        bring(&worker, "Mac", &["chat"], true).await;
        let ops = json!([
            { "op": "set_view", "view": "Today", "on": ["computer"] },
            { "op": "add_view", "name": "Machine", "on": ["computer"] },
            { "op": "add_view", "name": "Sync", "temp": { "device": "Phone", "until": now_ms() + 60_000 }, "at": 0 },
        ]);
        worker.apply(ops, "").await.unwrap();
        for _ in 0..2 {
            let (view, board) = bring(&worker, "Phone", &["tmux"], false).await;
            assert_eq!(board.view(&view).unwrap().name, "Today");
        }
    }

    #[tokio::test]
    async fn a_layout_comes_as_it_was_and_undo_is_not_about_it() {
        let store = Arc::new(Store::default());
        let worker = Worker::on(&store);
        let items = vec![
            json!({ "id": "k3f9a2b1", "kind": "gone/widget", "size": "XL", "params": { "a": 1 }, "note": 7 }),
            json!({ "id": "chat", "kind": "chat", "size": "S" }),
        ];
        let mac = device("mac", "Mac");
        let brought = worker.keeper.import(mac, &items, true, ana()).await;
        let (_, board) = brought.unwrap();
        assert_eq!(json!(board.views[0].items), json!(items));
        assert_eq!(worker.wire.told(), [board.rev]);
        assert_eq!(code(worker.undo(None).await), refusal::NOTHING_TO_UNDO);
    }

    #[tokio::test]
    async fn a_view_is_named_after_its_device() {
        let store = Arc::new(Store::default());
        let worker = Worker::on(&store);
        bring(&worker, "Mac", &["chat"], true).await;
        let names = [
            ("a", "Today", "tmux", "Today 2"),
            ("b", "  Ana's\nphone ", "engine", "Ana's phone"),
        ];
        for (id, name, kind, named) in names {
            let items = items(&[kind]);
            let own = worker.keeper.import(device(id, name), &items, true, ana());
            let (view, board) = own.await.unwrap();
            assert_eq!(board.view(&view).unwrap().name, named);
        }
    }
}
