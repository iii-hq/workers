//! What is kept, and what is never lost: the keeper over a store that fails.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::store::{Fault, Store, Wire};
use iii_home::change::Answer;
use iii_home::keeper::{Asked, Keeper, now_ms};
use iii_home::kinds::Kinds;
use iii_home::model::{Board, By, DeviceName, Who};
use iii_home::presence::Device;
use iii_home::refusal::{self, Refusal};
use serde_json::{Value, json};

/// Ana, on one of her devices.
fn on(device: &str) -> By {
    By {
        kind: Who::Person,
        device: Some(DeviceName {
            id: device.into(),
            name: format!("Ana's {device}"),
        }),
        session_id: None,
        harness: None,
    }
}

fn ana() -> By {
    on("mac")
}

/// An agent, in a chat or in none that is known.
fn agent(chat: Option<&str>) -> By {
    By {
        kind: Who::Agent,
        device: None,
        session_id: chat.map(str::to_string),
        harness: chat.map(|_| "codex".into()),
    }
}

fn asked(ops: Value, id: &str) -> Asked {
    Asked {
        ops: ops.as_array().unwrap().clone(),
        change_id: (!id.is_empty()).then(|| id.to_string()),
        note: None,
        strict: true,
        if_rev: None,
        by: ana(),
        device: Some("mac".into()),
    }
}

/// A worker over `store`: what a restart makes anew.
struct Worker {
    wire: Arc<Wire>,
    keeper: Arc<Keeper>,
}

impl Worker {
    fn on(store: &Arc<Store>) -> Self {
        let wire = Wire::to(store);
        let keeper = Keeper::new(wire.clone());
        Self { wire, keeper }
    }

    async fn apply(&self, ops: Value, id: &str) -> Result<Answer, Refusal> {
        let kinds = Kinds::default();
        self.keeper.apply(asked(ops, id), &kinds).await
    }

    async fn undo(&self, id: Option<&str>) -> Result<Answer, Refusal> {
        self.keeper.undo(id.map(str::to_string), ana()).await
    }

    /// "Undo that", said by somebody.
    async fn undo_by(&self, by: By) -> Result<Answer, Refusal> {
        self.keeper.undo(None, by).await
    }

    async fn apply_by(&self, by: By, ops: Value, id: &str, note: &str) {
        let asked = Asked {
            by,
            note: Some(note.into()),
            ..asked(ops, id)
        };
        self.keeper.apply(asked, &Kinds::default()).await.unwrap();
    }

    async fn board(&self) -> Board {
        self.keeper.stored().await.unwrap().board.clone()
    }

    /// The views, each as its name and the kinds in it.
    async fn shows(&self) -> Vec<String> {
        shows(&self.board().await)
    }
}

fn shows(board: &Board) -> Vec<String> {
    let views = board.views.iter().map(|view| {
        let kinds: Vec<_> = view.items.iter().map(|item| item.kind.as_str()).collect();
        format!("{}: {}", view.name, kinds.join(" "))
    });
    views.collect()
}

fn today() -> Value {
    json!([{ "op": "add_view", "name": "Today", "items": [{ "kind": "chat" }] }])
}

fn add(kind: &str) -> Value {
    json!([{ "op": "add", "view": "Today", "kind": kind }])
}

fn code<T: std::fmt::Debug>(answer: Result<T, Refusal>) -> &'static str {
    answer.unwrap_err().code
}

#[tokio::test]
async fn a_change_is_kept_told_and_answered() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let first = worker.apply(today(), "a").await.unwrap();
    assert_eq!((first.prev_rev, first.rev), (0, 1));
    assert_eq!(first.change.id, "a");
    let second = worker.apply(add("tmux"), "").await.unwrap();
    assert_eq!((second.prev_rev, second.rev), (1, 2));
    assert_eq!(second.views.len(), 1);
    assert!(!second.change.id.is_empty());
    assert_eq!(worker.wire.told(), [1, 2]);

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
    let first = worker.apply(today(), "a").await.unwrap();
    let second = worker.apply(add("tmux"), "b").await.unwrap();
    assert_eq!(worker.apply(today(), "a").await.unwrap(), first);
    let restarted = Worker::on(&store);
    assert_eq!(restarted.apply(add("tmux"), "b").await.unwrap(), second);
    assert_eq!(restarted.board().await.rev, 2);
}

#[tokio::test]
async fn a_change_that_changes_nothing_is_no_revision() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "").await.unwrap();
    worker.wire.told();
    let ops = json!([{ "op": "set_view", "view": "Today", "name": "Today" }]);
    let nothing = worker.apply(ops, "").await.unwrap();
    assert_eq!((nothing.prev_rev, nothing.rev), (1, 1));
    assert!(nothing.change.ops.is_empty());
    assert!(worker.wire.told().is_empty());
}

#[tokio::test]
async fn dying_before_the_board_is_written_leaves_nothing_behind() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "a").await.unwrap();
    // What the change was is written, and the board is not.
    store.fails([Fault::None, Fault::Away]);
    let refused = worker.apply(add("tmux"), "b").await;
    assert_eq!(code(refused), refusal::STATE_UNAVAILABLE);

    let restarted = Worker::on(&store);
    assert_eq!(restarted.shows().await, ["Today: chat"]);
    // The next change takes its place, and it was never made.
    let other = restarted.apply(add("engine"), "c").await.unwrap();
    assert_eq!(other.rev, 2);
    restarted.apply(add("tmux"), "b").await.unwrap();
    assert_eq!(restarted.shows().await, ["Today: chat engine tmux"]);
    restarted.undo(Some("c")).await.unwrap();
    assert_eq!(restarted.shows().await, ["Today: chat tmux"]);
}

#[tokio::test]
async fn dying_before_the_event_is_told_tells_it_after_the_restart() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "a").await.unwrap();
    drop(worker);
    let restarted = Worker::on(&store);
    restarted.board().await;
    assert_eq!(restarted.wire.told(), [1]);
}

#[tokio::test]
async fn a_write_nobody_heard_of_is_found_when_it_is_sent_again() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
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
    assert_eq!((again.prev_rev, again.rev), (1, 2));
    assert_eq!(worker.wire.told(), [2], "told once");
    assert_eq!(worker.shows().await, ["Today: chat tmux"]);
}

#[tokio::test]
async fn two_workers_over_one_store_lose_no_change() {
    let store = Arc::new(Store::default());
    let (one, two) = (Worker::on(&store), Worker::on(&store));
    one.apply(today(), "").await.unwrap();
    two.board().await;
    one.apply(add("tmux"), "").await.unwrap();
    // It starts from an older board, and does it on the one there is.
    let done = two.apply(add("engine"), "").await.unwrap();
    assert_eq!((done.prev_rev, done.rev), (2, 3));
    assert_eq!(two.shows().await, ["Today: chat tmux engine"]);
    assert_eq!(two.wire.told(), [1, 2, 3], "the other's too, in order");
    let done = one.apply(add("folders"), "").await.unwrap();
    assert_eq!(done.rev, 4);
    assert_eq!(one.shows().await, ["Today: chat tmux engine folders"]);
}

#[tokio::test]
async fn undo_takes_back_the_last_change_then_the_one_before() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "a").await.unwrap();
    worker.apply(add("tmux"), "b").await.unwrap();
    worker.apply(add("engine"), "c").await.unwrap();
    let undone = worker.undo(None).await.unwrap();
    assert_eq!((undone.prev_rev, undone.rev), (3, 4));
    let told = worker
        .wire
        .told
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .event
        .clone();
    assert_eq!(told["undo"], true);
    assert_eq!(worker.shows().await, ["Today: chat tmux"]);

    // A restart in between forgets nothing.
    let worker = Worker::on(&store);
    worker.undo(None).await.unwrap();
    assert_eq!(worker.shows().await, ["Today: chat"]);
    // The first view is the last one there is: it stays, and is not in the way.
    let kept = worker.undo(None).await.unwrap();
    assert_eq!(kept.skipped[0].code, refusal::LAST_VIEW);
    assert_eq!(kept.prev_rev, kept.rev);
    assert_eq!(code(worker.undo(None).await), refusal::NOTHING_TO_UNDO);
}

#[tokio::test]
async fn undo_that_is_about_ones_own_changes_and_no_others() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "a").await.unwrap();
    worker
        .apply_by(agent(Some("s-1")), add("engine"), "b", "The engine")
        .await;
    worker
        .apply_by(on("phone"), add("tmux"), "c", "Terminals")
        .await;
    worker
        .apply_by(agent(Some("s-2")), add("folders"), "d", "")
        .await;

    // Its own, though two came after it, and said twice it takes no other's.
    let undone = worker.undo_by(agent(Some("s-1"))).await.unwrap();
    assert_eq!(undone.change.ops[0]["id"], "engine");
    let refused = worker.undo_by(agent(Some("s-1"))).await.unwrap_err();
    assert_eq!(refused.code, refusal::NOTHING_TO_UNDO);
    assert_eq!(
        refused.message,
        "none of the changes left to undo is yours. The last change of Home is folders added to \"Today\", \
         by an agent of codex in the chat s-2, just now, and has the change_id \"d\": give it if that one is meant"
    );
    assert_eq!(worker.shows().await, ["Today: chat tmux folders"]);
    // A device's, after a restart too.
    let worker = Worker::on(&store);
    worker.undo_by(on("phone")).await.unwrap();
    assert_eq!(worker.shows().await, ["Today: chat folders"]);
    assert_eq!(
        code(worker.undo_by(on("phone")).await),
        refusal::NOTHING_TO_UNDO
    );
    // Another's, said on purpose.
    worker.undo(Some("d")).await.unwrap();
    assert_eq!(worker.shows().await, ["Today: chat"]);
}

#[tokio::test]
async fn who_says_no_chat_takes_nothing_back_without_naming_it() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let nobody = worker.undo_by(agent(None)).await.unwrap_err();
    assert_eq!(
        nobody.message,
        "there is nothing to undo: no change of Home is left that was not undone"
    );
    worker.apply(today(), "a").await.unwrap();
    // Not even what it did itself: another may have done it the same way.
    worker
        .apply_by(agent(None), add("engine"), "b", "The engine")
        .await;
    let a_worker = By {
        kind: Who::Worker,
        ..agent(None)
    };
    for by in [agent(None), a_worker] {
        let refused = worker.undo_by(by).await.unwrap_err();
        assert_eq!(refused.code, refusal::NOTHING_TO_UNDO);
        let said = &refused.message;
        assert!(said.contains("session_id"), "{said}");
        assert!(
            said.contains("\"The engine\", by an agent, just now, and has the change_id \"b\""),
            "{said}"
        );
    }
    let named = worker.keeper.undo(Some("b".into()), agent(None)).await;
    named.unwrap();
    assert_eq!(worker.shows().await, ["Today: chat"]);
}

#[tokio::test]
async fn an_undo_can_be_undone_and_asking_twice_undoes_once() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "a").await.unwrap();
    worker.apply(add("tmux"), "b").await.unwrap();
    let undone = worker.undo(Some("b")).await.unwrap();
    assert_eq!(worker.undo(Some("b")).await.unwrap(), undone);
    assert_eq!(worker.board().await.rev, 3);

    worker.undo(Some(&undone.change.id)).await.unwrap();
    assert_eq!(worker.shows().await, ["Today: chat tmux"]);
    // It holds again, so it is the last change once more.
    worker.undo(None).await.unwrap();
    assert_eq!(worker.shows().await, ["Today: chat"]);
    assert_eq!(
        code(worker.undo(Some("nobody")).await),
        refusal::NOTHING_TO_UNDO
    );
}

#[tokio::test]
async fn an_undo_leaves_alone_what_later_changes_took_away() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "").await.unwrap();
    let night = json!([
        { "op": "add_view", "id": "night", "name": "Night", "items": [{ "kind": "engine" }] },
        { "op": "add", "view": "Today", "kind": "tmux" },
    ]);
    worker.apply(night, "a").await.unwrap();
    let gone = json!([{ "op": "remove_view", "view": "Night" }]);
    worker.apply(gone, "b").await.unwrap();
    let undone = worker.undo(Some("a")).await.unwrap();
    assert_eq!(undone.skipped.len(), 1);
    assert_eq!(worker.shows().await, ["Today: chat"]);
}

#[tokio::test]
async fn the_last_200_changes_are_kept() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "first").await.unwrap();
    for at in 0..205 {
        let size = if at % 2 == 0 { "S" } else { "L" };
        let ops = json!([{ "op": "resize", "view": "Today", "id": "chat", "size": size }]);
        worker.apply(ops, &format!("c{at}")).await.unwrap();
    }
    assert_eq!(store.records().len(), 201, "200 changes and the board");
    assert_eq!(
        code(worker.undo(Some("c4")).await),
        refusal::NOTHING_TO_UNDO
    );
    worker.undo(Some("c5")).await.unwrap();
    let restarted = Worker::on(&store);
    let ops = json!([{ "op": "resize", "view": "Today", "id": "chat", "size": "S" }]);
    let again = restarted.apply(ops, "c204").await.unwrap();
    assert_eq!(again.rev, 206, "as it was answered then");
}

#[tokio::test]
async fn without_state_home_is_read_from_memory_and_not_changed() {
    let store = Arc::new(Store::default());
    store.goes_away();
    let worker = Worker::on(&store);
    // Never read: an empty Home would be taken for the real one.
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
    written.expect("Home is written again");
    tending.abort();
    let restarted = Worker::on(&store);
    assert_eq!(restarted.shows().await, ["Today: chat"]);
    assert_eq!(restarted.board().await.rev, 1);
    restarted.apply(add("tmux"), "").await.unwrap();
    assert_eq!(restarted.board().await.rev, 2);
}

#[tokio::test]
async fn what_a_newer_worker_wrote_is_left_alone() {
    let store = Arc::new(Store::default());
    let newer = json!({ "v": 2, "tabs": [] });
    // The scopes are claimed by whoever wrote it.
    Worker::on(&store).board().await;
    store.put("home_board/board", newer.clone());
    let worker = Worker::on(&store);
    assert_eq!(
        code(worker.apply(today(), "").await),
        refusal::STATE_UNAVAILABLE
    );
    assert_eq!(store.records()["home_board/board"], newer);
}

#[tokio::test]
async fn a_change_can_ask_for_the_revision_it_saw() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "a").await.unwrap();
    let kinds = Kinds::default();
    let at = |rev| Asked {
        if_rev: Some(rev),
        ..asked(add("tmux"), "b")
    };
    assert_eq!(
        code(worker.keeper.apply(at(0), &kinds).await),
        refusal::STALE
    );
    worker.keeper.apply(at(1), &kinds).await.unwrap();
    // Sent again it is still the change that was made, at a revision gone by.
    worker.keeper.apply(at(1), &kinds).await.unwrap();
}

#[tokio::test]
async fn a_call_has_limits() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "").await.unwrap();
    assert_eq!(code(worker.apply(json!([]), "").await), refusal::BAD_OP);
    let many = vec![add("tmux")[0].clone(); 201];
    assert_eq!(code(worker.apply(json!(many), "").await), refusal::LIMIT);
    let long = "x".repeat(65);
    assert_eq!(
        code(worker.apply(add("tmux"), &long).await),
        refusal::BAD_OP
    );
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
    // Nobody asked for that, so "undo" is not about it.
    let undone = worker.undo(None).await.unwrap();
    assert_eq!(undone.change.id, "b", "{undone:?}");
    assert_eq!(undone.prev_rev, undone.rev);
}

mod imports {
    use super::*;

    fn device(id: &str, name: &str) -> Device {
        Device {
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
        // As it came: nothing to bring.
        let (view, board) = bring(&worker, "Tablet", &["engine"], false).await;
        assert_eq!((view, board.rev), (first.clone(), 1));
        // The same as a view there is.
        let (view, board) = bring(&worker, "Laptop", &["chat", "tmux"], true).await;
        assert_eq!((view, board.rev), (first.clone(), 1));
        // Another order is another Home.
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
            assert_eq!((&again, board.rev), (view, 2), "{id}");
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
        let chat = json!([{ "op": "add", "view": "Today", "kind": "chat" }]);
        worker.apply(chat, "").await.unwrap();
        let (view, board) = bring(&worker, "Phone", &[], true).await;
        assert_eq!((view, board.rev), (first, 2));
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
        assert_eq!(worker.wire.told(), [1]);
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
