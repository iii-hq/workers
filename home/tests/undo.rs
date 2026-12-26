//! Undo: whose it is, there and back again, and that the later change of a
//! thing wins.

mod common;

use std::sync::Arc;

use common::chance::Chance;
use common::store::Store;
use common::worker::{Worker, add, agent, ana, asked, code, on, today};
use iii_home::change::Answer;
use iii_home::keeper::Asked;
use iii_home::kinds::Kinds;
use iii_home::model::{Board, By, Item, View, Who};
use iii_home::refusal;
use serde_json::{Value, json};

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
    // The first view is the last one there is: it stays, and so does the
    // change that made it, until there is another.
    let writes = store.writes();
    for id in [None, Some("a"), None] {
        assert_eq!(code(worker.undo(id).await), refusal::LAST_VIEW);
    }
    assert_eq!((worker.board().await.rev, store.writes()), (5, writes));
    let night = json!([{ "op": "add_view", "name": "Night" }]);
    worker.apply(night, "d").await.unwrap();
    worker.undo(Some("a")).await.unwrap();
    assert_eq!(worker.shows().await, ["Night: "]);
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

/// The agent whose changes are undone here.
fn codex() -> By {
    agent(Some("s-1"))
}

impl Worker {
    /// `ops` as a device does them.
    async fn does(&self, by: By, ops: Value) -> Answer {
        let asked = Asked {
            by,
            strict: false,
            ..asked(ops, "")
        };
        let done = self.keeper.apply(asked, &Kinds::default()).await.unwrap();
        assert_eq!(done.skipped, []);
        done
    }
}

/// Two views, and widgets of each sort.
async fn home() -> Worker {
    let worker = Worker::on(&Arc::new(Store::default()));
    let views = json!([
        { "op": "add_view", "id": "today", "name": "Today", "items": [
            { "kind": "chat", "size": "L" },
            { "kind": "tmux", "size": "M" },
            { "kind": "acme/jobs", "id": "jobs", "size": "S", "params": { "queue": "mail" } },
        ] },
        { "op": "add_view", "id": "night", "name": "Night", "colour": "blue", "items": [
            { "kind": "engine", "size": "S" },
        ] },
    ]);
    worker.does(ana(), views).await;
    worker
}

/// A board but for when it changed.
fn undated(board: &Board) -> Value {
    let mut board = json!(board);
    board["rev"] = json!(0);
    for view in board["views"].as_array_mut().unwrap() {
        view["updated_at"] = json!(0);
    }
    board
}

/// What an agent does, what Ana does after it, and what she is said to have
/// changed. An op's `op` is before the colon.
const TWICE: [(&str, &str, &str); 23] = [
    (
        r#"[{"op": "resize", "view": "today", "id": "tmux", "size": "L"}]"#,
        r#"[{"op": "resize", "view": "today", "id": "tmux", "size": "S"}]"#,
        "the size of tmux in \"Today\"",
    ),
    // As it was before, which is a change too.
    (
        r#"[{"op": "resize", "view": "today", "id": "tmux", "size": "L"}]"#,
        r#"[{"op": "resize", "view": "today", "id": "tmux", "size": "M"}]"#,
        "the size of tmux in \"Today\"",
    ),
    (
        r#"[{"op": "params", "view": "today", "id": "jobs", "params": {"queue": "stock"}}]"#,
        r#"[{"op": "params", "view": "today", "id": "jobs", "params": {"queue": "orders"}}]"#,
        "the settings of acme/jobs in \"Today\"",
    ),
    (
        r#"[{"op": "move", "view": "today", "id": "tmux", "at": 0}]"#,
        r#"[{"op": "move", "view": "today", "id": "tmux", "at": 9}]"#,
        "the place of tmux in \"Today\"",
    ),
    (
        r#"[{"op": "move", "view": "today", "id": "tmux", "at": 0}]"#,
        r#"[{"op": "move", "view": "today", "id": "tmux", "to_view": "night"}]"#,
        "the place of tmux in \"Today\"",
    ),
    (
        r#"[{"op": "move", "view": "today", "id": "tmux", "to_view": "night"}]"#,
        r#"[{"op": "add", "view": "today", "kind": "tmux"}]"#,
        "the place of tmux in \"Night\"",
    ),
    (
        r#"[{"op": "move", "view": "night", "id": "engine", "to_view": "today"}]"#,
        r#"[{"op": "remove_view", "view": "night"}]"#,
        "the place of engine in \"Today\"",
    ),
    (
        r#"[{"op": "resize", "view": "today", "id": "jobs", "size": "M"}]"#,
        r#"[{"op": "remove", "view": "today", "id": "jobs"}]"#,
        "the size of a widget in \"Today\"",
    ),
    (
        r#"[{"op": "resize", "view": "night", "id": "engine", "size": "M"}]"#,
        r#"[{"op": "remove_view", "view": "night"}]"#,
        "the size of a widget in that view",
    ),
    (
        r#"[{"op": "add", "view": "today", "kind": "engine"}]"#,
        r#"[{"op": "resize", "view": "today", "id": "engine", "size": "L"}]"#,
        "engine in \"Today\"",
    ),
    (
        r#"[{"op": "add", "view": "today", "kind": "acme/lag", "id": "lag"}]"#,
        r#"[{"op": "params", "view": "today", "id": "lag", "params": {"queue": "stock"}}]"#,
        "acme/lag in \"Today\"",
    ),
    (
        r#"[{"op": "add", "view": "today", "kind": "acme/lag", "id": "lag"}]"#,
        r#"[{"op": "move", "view": "today", "id": "lag", "to_view": "night"}]"#,
        "acme/lag in \"Today\"",
    ),
    (
        r#"[{"op": "remove", "view": "today", "id": "tmux"}]"#,
        r#"[{"op": "add", "view": "today", "kind": "tmux", "size": "S"}]"#,
        "tmux in \"Today\"",
    ),
    (
        r#"[{"op": "remove", "view": "night", "id": "engine"}]"#,
        r#"[{"op": "remove_view", "view": "night"}]"#,
        "engine in that view",
    ),
    (
        r#"[{"op": "set_view", "view": "night", "name": "Late"}]"#,
        r#"[{"op": "set_view", "view": "night", "name": "Evening"}]"#,
        "the name of \"Evening\"",
    ),
    (
        r#"[{"op": "set_view", "view": "night", "on": ["phone"]}]"#,
        r#"[{"op": "set_view", "view": "night", "on": ["computer"]}]"#,
        "where \"Night\" shows",
    ),
    (
        r#"[{"op": "set_view", "view": "night", "opens": {"from": "20:00", "to": "06:00"}}]"#,
        r#"[{"op": "set_view", "view": "night", "opens": {"from": "23:00", "to": "07:00"}}]"#,
        "the hours of \"Night\"",
    ),
    (
        r#"[{"op": "set_view", "view": "night", "colour": "red"}]"#,
        r#"[{"op": "set_view", "view": "night", "colour": null}]"#,
        "the colour of \"Night\"",
    ),
    (
        r#"[{"op": "move_view", "view": "night", "at": 0}]"#,
        r#"[{"op": "move_view", "view": "night", "at": 1}]"#,
        "the place of \"Night\"",
    ),
    (
        r#"[{"op": "add_view", "id": "shop", "name": "Shop", "items": [{"kind": "chat"}]}]"#,
        r#"[{"op": "add", "view": "shop", "kind": "tmux"}]"#,
        "\"Shop\"",
    ),
    (
        r#"[{"op": "add_view", "id": "shop", "name": "Shop", "items": [{"kind": "chat"}]}]"#,
        r#"[{"op": "remove", "view": "shop", "id": "chat"}]"#,
        "\"Shop\"",
    ),
    (
        r#"[{"op": "add_view", "id": "shop", "name": "Shop"}]"#,
        r#"[{"op": "set_view", "view": "shop", "colour": "green"}]"#,
        "\"Shop\"",
    ),
    (
        r#"[{"op": "add_view", "id": "shop", "name": "Shop"}]"#,
        r#"[{"op": "remove_view", "view": "shop"}]"#,
        "that view",
    ),
];

#[tokio::test]
async fn the_later_change_of_a_thing_wins() {
    for (first, then, what) in TWICE {
        let [first, then] = [first, then].map(|ops| serde_json::from_str::<Value>(ops).unwrap());
        let worker = home().await;
        let begin = undated(&worker.board().await);
        let changed = worker.does(codex(), first.clone()).await;
        worker.does(ana(), then.clone()).await;
        let hers = worker.board().await;
        for _ in 0..2 {
            let refused = worker.undo_by(codex()).await.unwrap_err();
            assert_eq!(refused.code, refusal::NOTHING_TO_UNDO);
            let said = format!(": the person on Ana's mac changed {what} since. Home is as it was");
            assert!(refused.message.contains(&said), "{said}: {refused:?}");
        }
        assert_eq!(worker.board().await, hers, "{first} then {then}");

        // It holds all the same: without hers, it can be taken back.
        worker.undo(None).await.unwrap();
        let undone = worker.undo_by(codex()).await.unwrap();
        assert_eq!(undone.skipped, [], "{first} then {then}");
        assert_eq!(undated(&worker.board().await), begin);
        assert!(changed.rev < undone.rev);
    }
}

/// What was left out for a later change, and for whose.
fn skipped(answer: &Answer) -> Vec<(usize, &str)> {
    let skipped = answer.skipped.iter();
    let each = skipped.map(|left| {
        assert_eq!(left.code, refusal::NOTHING_TO_UNDO);
        let device = left.by.as_ref().and_then(|by| by.device.as_ref()).unwrap();
        assert!(
            left.message
                .contains(&format!("person on {} ", device.name))
        );
        (left.index, left.message.as_str())
    });
    each.collect()
}

#[tokio::test]
async fn what_nobody_changed_since_is_taken_back_and_the_rest_is_said() {
    let worker = home().await;
    let ops = json!([
        { "op": "resize", "view": "today", "id": "tmux", "size": "S" },
        { "op": "resize", "view": "today", "id": "chat", "size": "S" },
        { "op": "set_view", "view": "night", "name": "Late", "opens": { "from": "20:00", "to": "06:00" }, "on": ["phone"] },
        { "op": "add", "view": "night", "kind": "chat" },
    ]);
    worker.does(codex(), ops).await;
    let ops = json!([{ "op": "resize", "view": "today", "id": "tmux", "size": "L" }]);
    worker.does(ana(), ops).await;
    let ops = json!([{ "op": "set_view", "view": "night", "opens": { "from": "23:00", "to": "07:00" }, "on": null }]);
    worker.does(on("phone"), ops).await;

    let undone = worker.undo_by(codex()).await.unwrap();
    assert_eq!(
        undone.change.ops,
        [
            json!({ "op": "remove", "view": "night", "id": "chat" }),
            json!({ "op": "set_view", "view": "night", "name": "Night" }),
            json!({ "op": "resize", "view": "today", "id": "chat", "size": "L" }),
        ]
    );
    assert_eq!(
        skipped(&undone),
        [
            (
                0,
                "the person on Ana's mac changed the size of tmux in \"Today\" since"
            ),
            (
                2,
                "the person on Ana's phone changed where \"Night\" shows since"
            ),
            (
                2,
                "the person on Ana's phone changed the hours of \"Night\" since"
            ),
        ]
    );
    // Done again, it is what it did, and theirs stays.
    let there = worker.undo(Some(&undone.change.id)).await.unwrap();
    assert_eq!(there.skipped, []);
    let board = worker.board().await;
    assert_eq!(board.views[1].name, "Late");
    assert_eq!(board.views[0].items[0].size, "S");
    assert_eq!(board.views[0].items[1].size, "L");
}

#[tokio::test]
async fn a_view_or_a_widget_that_stays_is_as_the_change_made_it() {
    let worker = home().await;
    let ops = json!([
        { "op": "add_view", "id": "shop", "name": "Shop", "items": [{ "kind": "chat", "size": "S" }] },
        { "op": "resize", "view": "shop", "id": "chat", "size": "L" },
        { "op": "set_view", "view": "shop", "on": ["phone"] },
        { "op": "add", "view": "shop", "kind": "acme/lag", "id": "lag" },
        { "op": "move", "view": "today", "id": "tmux", "to_view": "shop" },
        { "op": "add", "view": "today", "kind": "folders" },
    ]);
    worker.does(codex(), ops).await;
    let made = worker.board().await;
    let ops = json!([{ "op": "add", "view": "shop", "kind": "engine" }]);
    worker.does(ana(), ops).await;
    let undone = worker.undo_by(codex()).await.unwrap();
    let why = "the person on Ana's mac changed \"Shop\" since";
    assert_eq!(skipped(&undone), [0, 1, 2, 3, 4].map(|index| (index, why)));
    let shop = worker.board().await.views.remove(2);
    assert_eq!(shop.items[..3], made.views[2].items[..]);
    assert_eq!(
        worker.shows().await,
        [
            "Today: chat acme/jobs",
            "Night: engine",
            "Shop: chat acme/lag tmux engine"
        ]
    );

    let worker = home().await;
    let ops = json!([
        { "op": "add", "view": "today", "kind": "acme/lag", "id": "lag", "size": "S" },
        { "op": "params", "view": "today", "id": "lag", "params": { "queue": "stock" } },
        { "op": "move", "view": "today", "id": "lag", "to_view": "night" },
        { "op": "add", "view": "today", "kind": "folders" },
    ]);
    worker.does(codex(), ops).await;
    let ops = json!([{ "op": "resize", "view": "night", "id": "lag", "size": "L" }]);
    worker.does(ana(), ops).await;
    let undone = worker.undo_by(codex()).await.unwrap();
    assert_eq!(undone.skipped.len(), 3, "{:?}", undone.skipped);
    let board = worker.board().await;
    let lag = &board.views[1].items[1];
    assert_eq!(json!(lag.params), json!({ "queue": "stock" }));
    assert_eq!(
        worker.shows().await,
        ["Today: chat tmux acme/jobs", "Night: engine acme/lag"]
    );
}

#[tokio::test]
async fn a_view_that_stays_gets_nothing_back_that_the_change_took_out_of_it() {
    let worker = home().await;
    let ops = json!([
        { "op": "add_view", "id": "shop", "name": "Shop", "items": [{ "kind": "chat" }] },
        { "op": "move", "view": "shop", "id": "chat", "to_view": "night" },
    ]);
    worker.does(codex(), ops).await;
    let ops = json!([{ "op": "set_view", "view": "shop", "name": "Orders" }]);
    worker.does(ana(), ops).await;
    let undone = worker.undo_by(codex()).await;
    assert_eq!(code(undone), refusal::NOTHING_TO_UNDO);
    assert_eq!(
        worker.shows().await[1..],
        ["Night: engine chat", "Orders: "]
    );
}

#[tokio::test]
async fn what_came_and_went_since_keeps_no_view() {
    let worker = home().await;
    let ops =
        json!([{ "op": "add_view", "id": "shop", "name": "Shop", "items": [{ "kind": "chat" }] }]);
    worker.does(codex(), ops).await;
    let ops = json!([{ "op": "add", "view": "shop", "kind": "tmux" }]);
    worker.does(ana(), ops).await;
    let ops = json!([{ "op": "remove", "view": "shop", "id": "tmux" }]);
    worker.does(ana(), ops).await;
    worker.undo_by(codex()).await.unwrap();
    assert_eq!(worker.board().await.views.len(), 2);
}

#[tokio::test]
async fn it_is_the_last_who_changed_a_thing_that_is_named() {
    let worker = home().await;
    let engine = json!([{ "op": "add", "view": "today", "kind": "engine" }]);
    worker.does(codex(), engine).await;
    let size =
        |size: &str| json!([{ "op": "resize", "view": "today", "id": "engine", "size": size }]);
    let params = json!([{ "op": "params", "view": "today", "id": "engine", "params": { "a": 1 } }]);
    worker.does(on("mac"), size("L")).await;
    worker.does(on("tablet"), params).await;
    worker.does(on("phone"), size("S")).await;
    let refused = worker.undo_by(codex()).await.unwrap_err();
    let said = "back: the person on Ana's phone changed engine in \"Today\" since. Home";
    assert!(refused.message.contains(said), "{refused:?}");
}

#[tokio::test]
async fn an_undo_that_changes_nothing_by_now_is_done_all_the_same() {
    for (first, then) in [
        // Where it would go back to is where it is, as the others are gone.
        (
            json!([{ "op": "move", "view": "today", "id": "tmux", "at": 0 }]),
            json!([
                { "op": "remove", "view": "today", "id": "chat" },
                { "op": "remove", "view": "today", "id": "jobs" },
            ]),
        ),
        // The name it had is another's, so it would be the one it has.
        (
            json!([{ "op": "set_view", "view": "today", "name": "Today 2" }]),
            json!([{ "op": "set_view", "view": "night", "name": "Today" }]),
        ),
    ] {
        let worker = home().await;
        let size = json!([{ "op": "resize", "view": "today", "id": "tmux", "size": "L" }]);
        worker.does(codex(), size).await;
        worker.does(codex(), first).await;
        worker.does(ana(), then).await;
        let undone = worker.undo_by(codex()).await.unwrap();
        assert_eq!((undone.views.len(), undone.skipped.len()), (0, 0));
        assert_eq!(undone.rev, undone.prev_rev + 1);
        // "Undo that" is about the one before it then.
        let undone = worker.undo_by(codex()).await.unwrap();
        assert_eq!(undone.change.ops[0]["size"], "M");
    }
}

#[tokio::test]
async fn a_widget_is_found_in_the_view_it_went_to() {
    let worker = home().await;
    let ops = json!([
        { "op": "resize", "view": "today", "id": "tmux", "size": "L" },
        { "op": "params", "view": "today", "id": "jobs", "params": null },
    ]);
    worker.does(codex(), ops).await;
    let ops = json!([
        { "op": "move", "view": "today", "id": "tmux", "to_view": "night", "at": 0 },
        { "op": "move", "view": "today", "id": "jobs", "to_view": "night", "at": 1 },
        // Another one, that the change had nothing to do with.
        { "op": "add", "view": "today", "kind": "tmux", "size": "XL" },
    ]);
    worker.does(ana(), ops).await;
    let undone = worker.undo_by(codex()).await.unwrap();
    assert_eq!(undone.skipped, []);
    let board = worker.board().await;
    let [today, night] = [0, 1].map(|at| &board.views[at].items);
    assert_eq!(today[1].size, "XL");
    assert_eq!(
        (night[0].id.as_str(), night[0].size.as_str()),
        ("tmux", "M")
    );
    assert_eq!(json!(night[1].params), json!({ "queue": "mail" }));
}

#[tokio::test]
async fn two_devices_on_one_view_take_back_their_own() {
    let worker = home().await;
    let begin = undated(&worker.board().await);
    let night =
        |key: &str, value: Value| json!([{ "op": "set_view", "view": "night", key: value }]);
    worker.does(on("phone"), night("name", json!("Late"))).await;
    worker
        .does(
            ana(),
            night("opens", json!({ "from": "20:00", "to": "06:00" })),
        )
        .await;
    worker
        .does(
            on("phone"),
            json!([{ "op": "add", "view": "night", "kind": "chat" }]),
        )
        .await;
    worker
        .does(
            ana(),
            json!([{ "op": "resize", "view": "night", "id": "engine", "size": "L" }]),
        )
        .await;
    // In turns, each finds the other's as it was.
    for (by, name, sizes) in [
        (on("phone"), "Late", vec!["L"]),
        (on("phone"), "Night", vec!["L"]),
        (ana(), "Night", vec!["S"]),
    ] {
        let undone = worker.undo_by(by).await.unwrap();
        assert_eq!(undone.skipped, []);
        let night = worker.board().await.views.remove(1);
        let there: Vec<_> = night.items.iter().map(|item| item.size.as_str()).collect();
        assert_eq!((night.name.as_str(), there), (name, sizes));
        assert!(night.opens.is_some());
    }
    worker.undo_by(ana()).await.unwrap();
    assert_eq!(undated(&worker.board().await), begin);
}

#[tokio::test]
async fn an_undo_goes_back_and_forth_while_nobody_comes_between() {
    let worker = home().await;
    let begin = undated(&worker.board().await);
    let ops = json!([
        { "op": "resize", "view": "today", "id": "tmux", "size": "L" },
        { "op": "resize", "view": "today", "id": "tmux", "size": "S" },
        { "op": "move", "view": "today", "id": "tmux", "to_view": "night", "at": 0 },
        { "op": "remove_view", "view": "today" },
        { "op": "add_view", "id": "shop", "name": "Shop", "items": [{ "kind": "chat" }] },
        { "op": "remove", "view": "shop", "id": "chat" },
    ]);
    let mut last = worker.does(codex(), ops).await.change.id;
    let done = undated(&worker.board().await);
    for turn in 0..6 {
        let undone = worker.undo(Some(&last)).await.unwrap();
        assert_eq!(undone.skipped, [], "turn {turn}");
        let is = [&begin, &done][turn % 2];
        assert_eq!(undated(&worker.board().await), *is, "turn {turn}");
        last = undone.change.id;
    }
    // The change holds after all that, so it is what "undo that" means, once.
    worker.undo_by(codex()).await.unwrap();
    assert_eq!(undated(&worker.board().await), begin);
    let refused = worker.undo_by(codex()).await.unwrap_err();
    assert!(refused.message.starts_with("none of the changes left"));
    // Done again and taken back by its undos only, it does not hold either.
    let mut last = worker
        .does(codex(), json!([{ "op": "remove_view", "view": "night" }]))
        .await;
    for _ in 0..3 {
        last = worker.undo(Some(&last.change.id)).await.unwrap();
    }
    let refused = worker.undo_by(codex()).await.unwrap_err();
    assert!(refused.message.starts_with("none of the changes left"));
}

#[tokio::test]
async fn an_undo_that_somebody_changed_something_after_stays_too() {
    let worker = home().await;
    let size =
        |size: &str| json!([{ "op": "resize", "view": "today", "id": "tmux", "size": size }]);
    worker.does(codex(), size("L")).await;
    let undone = worker.undo_by(codex()).await.unwrap();
    worker.does(ana(), size("S")).await;
    // Neither does the undo of an undo write over hers.
    let refused = worker.undo(Some(&undone.change.id)).await.unwrap_err();
    assert_eq!(refused.code, refusal::NOTHING_TO_UNDO);
    assert_eq!(worker.board().await.views[0].items[1].size, "S");
    // An undo is a later change as any: the size is of the change before.
    let worker = home().await;
    let first = worker.does(codex(), size("L")).await.change.id;
    let second = worker.does(ana(), size("S")).await.change.id;
    worker.undo(Some(&second)).await.unwrap();
    worker.undo(Some(&first)).await.unwrap();
    let refused = worker.undo(Some(&second)).await.unwrap();
    assert_eq!(
        refused.change.ops[0]["size"], "L",
        "asked again, it answers as it did"
    );
    assert_eq!(worker.board().await.views[0].items[1].size, "M");
}

#[tokio::test]
async fn an_undo_pushes_nobodys_temporary_view_off() {
    let worker = home().await;
    let temp = |name: &str| json!([{ "op": "add_view", "id": name, "name": name, "temp": { "device": "mac" } }]);
    for name in ["One", "Two", "Three"] {
        worker.does(ana(), temp(name)).await;
    }
    worker
        .does(codex(), json!([{ "op": "remove_view", "view": "One" }]))
        .await;
    worker.does(ana(), temp("Four")).await;
    let refused = worker.undo_by(codex()).await.unwrap_err();
    assert_eq!(refused.code, refusal::LIMIT);
    let there = [
        "Today: chat tmux acme/jobs",
        "Night: engine",
        "Two: ",
        "Three: ",
        "Four: ",
    ];
    assert_eq!(worker.shows().await, there);
}

#[tokio::test]
async fn a_widget_that_has_no_room_to_go_back_to_is_not_lost() {
    let worker = home().await;
    let ops = json!([
        { "op": "add_view", "id": "shop", "name": "Shop" },
        { "op": "move", "view": "today", "id": "tmux", "to_view": "shop" },
        { "op": "resize", "view": "night", "id": "engine", "size": "L" },
    ]);
    worker.does(codex(), ops).await;
    let full = (2..60).map(|_| json!({ "op": "add", "view": "today", "kind": "acme/lag" }));
    worker.does(ana(), full.collect()).await;
    let undone = worker.undo_by(codex()).await.unwrap();
    let left: Vec<_> = undone
        .skipped
        .iter()
        .map(|left| (left.index, left.code.as_str()))
        .collect();
    assert!(undone.skipped.iter().all(|left| left.by.is_none()));
    assert_eq!(left, [(0, refusal::LIMIT), (1, refusal::LIMIT)]);
    assert_eq!(worker.shows().await[1..], ["Night: engine", "Shop: tmux"]);
}

#[tokio::test]
async fn a_change_that_nobody_knows_the_later_ones_of_is_not_undone() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    worker.apply(today(), "a").await.unwrap();
    worker.apply(add("tmux"), "b").await.unwrap();
    worker.apply(add("engine"), "c").await.unwrap();
    store.put("home_changes_02/002", json!(null));
    let refused = worker.undo(Some("b")).await;
    assert_eq!(code(refused), refusal::NOTHING_TO_UNDO);
    assert_eq!(worker.shows().await, ["Today: chat tmux engine"]);
}

// ---- whatever three of them do ----------------------------------------------

/// A change that was made, and what there was before it.
struct Made {
    id: String,
    by: By,
    ops: Vec<Value>,
    /// The one it took back, by its place in the list.
    undo_of: Option<usize>,
    undone: bool,
    before: Board,
    /// None of it was left out, then or when it was undone or done again.
    all: bool,
}

/// An op on what `board` has. The ids of widgets are of one widget each, in
/// every view, so that a test can tell where it went.
fn some_op(chance: &mut Chance, board: &Board) -> Value {
    let view = chance.of(&board.views);
    let to = chance.of(&board.views).id.clone();
    let hours = json!({ "from": format!("0{}:00", chance.below(9)), "to": "10:00" });
    let screens = chance.json(r#"[["phone"], ["computer"], null]"#);
    let name = *chance.of(&["Late", "Shop", "Work", "Orders"]);
    let size = *chance.of(&["S", "M", "L", "XL"]);
    let at = chance.below(5);
    let queue = chance.below(9);
    let on_view = match chance.below(12) {
        0..3 => json!({ "op": "add", "kind": "acme/orders", "size": size, "at": at }),
        3 => json!({ "op": "set_view", "name": name }),
        4 => json!({ "op": "set_view", "opens": hours, "on": screens }),
        5 => json!({ "op": "set_view", "colour": queue, "name": name }),
        6 => json!({ "op": "move_view", "at": at }),
        7 if board.views.len() > 3 => json!({ "op": "remove_view" }),
        8 | 9 if board.views.len() < 9 => {
            let items = json!([{ "kind": "acme/jobs" }, { "kind": "acme/lag" }]);
            let mut op = json!({ "op": "add_view", "name": name, "items": items, "at": at });
            if chance.one_in(3) {
                op["temp"] = json!({ "device": "mac" });
            }
            return op;
        }
        _ => Value::Null,
    };
    let mut op = match (on_view, view.items.as_slice()) {
        (Value::Null, []) => json!({ "op": "add", "kind": "acme/lag" }),
        (Value::Null, items) => {
            let id = &chance.of(items).id;
            match chance.below(8) {
                0..3 => json!({ "op": "resize", "id": id, "size": size }),
                3 | 4 => json!({ "op": "params", "id": id, "params": { "queue": queue } }),
                5 => json!({ "op": "move", "id": id, "at": at }),
                6 => json!({ "op": "move", "id": id, "to_view": to, "at": at }),
                _ => json!({ "op": "remove", "id": id }),
            }
        }
        (op, _) => op,
    };
    op["view"] = json!(view.id);
    op
}

fn widget<'a>(board: &'a Board, id: &Value) -> Option<(&'a View, &'a Item)> {
    let id = id.as_str()?;
    let mut views = board.views.iter();
    views.find_map(|view| Some((view, &view.items[view.item(id)?])))
}

/// What `op` set, as `board` has it.
fn set_by(op: &Value, board: &Board) -> Value {
    let widget = |id: &Value| {
        let there = widget(board, id);
        there.map(|(view, item)| json!([view.id, item]))
    };
    let view = |id: &Value| {
        let mut view = json!(board.view(id.as_str().unwrap()));
        if let Some(view) = view.as_object_mut() {
            view.retain(|key, _| !["items", "updated_at"].contains(&key.as_str()));
        }
        view
    };
    match op["op"].as_str().unwrap() {
        "add" | "remove" => json!(widget(&op["id"])),
        "resize" => json!(widget(&op["id"]).map(|there| there[1]["size"].clone())),
        "params" => json!(widget(&op["id"]).map(|there| there[1]["params"].clone())),
        "move" => json!(widget(&op["id"]).map(|there| there[0].clone())),
        "move_view" => json!(board.view(op["view"].as_str().unwrap()).is_some()),
        "add_view" => {
            let items = op["items"].as_array().into_iter().flatten();
            let items: Vec<_> = items.map(|item| widget(&item["id"])).collect();
            json!([view(&op["id"]), items])
        }
        "remove_view" => view(&op["view"]),
        _ => {
            let view = view(&op["view"]);
            let keys = op.as_object().unwrap().keys();
            let keys = keys.filter(|key| !["op", "view"].contains(&key.as_str()));
            keys.map(|key| view[key].clone()).collect()
        }
    }
}

/// What `op` puts somewhere: a widget or a view.
fn put_by(op: &Value) -> Option<&Value> {
    match op["op"].as_str().unwrap() {
        "add" | "move" | "add_view" => Some(&op["id"]).filter(|id| !id.is_null()),
        "move_view" => Some(&op["view"]),
        _ => None,
    }
}

/// The board without the order of anything, or the number after a name: places
/// are counted from the start, and a name that came between is taken.
fn unordered(board: &Board) -> Value {
    let mut board = undated(board);
    let by_id = |all: &mut Value| {
        let all = all.as_array_mut().unwrap();
        all.sort_by_key(|one| one["id"].as_str().unwrap().to_string());
    };
    for view in board["views"].as_array_mut().unwrap() {
        let name = view["name"].as_str().unwrap();
        let name = name.trim_end_matches(|c: char| c == ' ' || c.is_ascii_digit());
        view["name"] = json!(name);
        by_id(&mut view["items"]);
    }
    by_id(&mut board["views"]);
    board
}

/// The same at every run; `SEED` in the environment is another one.
#[tokio::test]
async fn whoever_undoes_whatever_what_was_set_later_stays() {
    let mut chance = Chance(std::env::var("SEED").map_or(20_261_227, |seed| seed.parse().unwrap()));
    let (mut some, mut none, mut all) = (0, 0, 0);
    for nth in 0..120 {
        let worker = home().await;
        // The first view is a change as the others, and nobody's here.
        let mut made: Vec<Made> = Vec::new();
        for _ in 0..50 {
            let before = worker.board().await;
            let by = chance.of(&[ana(), on("phone"), codex()]).clone();
            if chance.one_in(2) {
                let ops = (0..=chance.below(4)).map(|_| some_op(&mut chance, &before));
                let asked = Asked {
                    by: by.clone(),
                    strict: false,
                    ..asked(ops.collect(), "")
                };
                let done = worker.keeper.apply(asked, &Kinds::default()).await;
                let done = done.unwrap();
                if !done.change.ops.is_empty() {
                    made.push(Made {
                        id: done.change.id,
                        by,
                        ops: done.change.ops,
                        undo_of: None,
                        undone: false,
                        before,
                        all: true,
                    });
                }
                continue;
            }
            // The last of one's own, or any there is, an undo too.
            let own = |made: &Made| made.by == by && !made.undone && made.undo_of.is_none();
            let named = chance.one_in(2) && !made.is_empty();
            let target = match named {
                true => chance.below(made.len()),
                false => match made.iter().rposition(own) {
                    Some(own) => own,
                    None => continue,
                },
            };
            if made[target].undone {
                continue;
            }
            let id = named.then(|| made[target].id.clone());
            let undone = worker.keeper.undo(id, by.clone()).await;
            let after = worker.board().await;
            // Later ones that hold, all of them: an undo of one of them is as if
            // neither was.
            let later = made.iter().skip(target + 1);
            let of_them = |made: &Made| made.undo_of.is_some_and(|of| of >= target);
            let holds = |made: &&Made| made.all && !made.undone && !of_them(made);
            let later: Vec<_> = later.filter(holds).collect();
            let trail = || {
                let each = made
                    .iter()
                    .map(|made| (json!(made.ops), made.undo_of, made.undone));
                let each: Vec<_> = each.map(|made| format!("{made:?}")).collect();
                format!(
                    "home {nth}, undoing {target} of\n{}\n{undone:?}",
                    each.join("\n")
                )
            };
            // Alone, all of it is taken back.
            let alone = later.is_empty() && made[target..].iter().all(|made| made.all);
            let Ok(answer) = &undone else {
                let refused = undone.as_ref().unwrap_err();
                let codes = [refusal::NOTHING_TO_UNDO, refusal::LIMIT, refusal::LAST_VIEW];
                assert!(codes.contains(&refused.code), "{}", trail());
                assert!(!alone, "{}", trail());
                assert_eq!(after, before, "{}", trail());
                none += 1;
                continue;
            };
            if alone {
                assert_eq!(answer.skipped, [], "{}", trail());
                let was = unordered(&made[target].before);
                assert_eq!(unordered(&after), was, "{}", trail());
                all += 1;
            }
            for op in later.iter().flat_map(|made| &made.ops) {
                let set = [&before, &after].map(|board| set_by(op, board));
                assert_eq!(set[0], set[1], "{op} in {}", trail());
                let put =
                    |undoing: &Value| put_by(op).is_some_and(|id| put_by(undoing) == Some(id));
                assert!(!answer.change.ops.iter().any(put), "{op} in {}", trail());
            }
            some += usize::from(!answer.skipped.is_empty());
            for left in &answer.skipped {
                assert!(left.index < made[target].ops.len());
            }
            // An undo of an undo does the first change again.
            let (mut next, mut undone) = (Some(target), true);
            while let Some(at) = next {
                made[at].undone = undone;
                made[at].all &= answer.skipped.is_empty();
                (next, undone) = (made[at].undo_of, !undone);
            }
            made.push(Made {
                id: answer.change.id.clone(),
                by,
                ops: answer.change.ops.clone(),
                undo_of: Some(target),
                undone: false,
                before,
                all: answer.skipped.is_empty(),
            });
        }
    }
    let often = [some, none, all].iter().all(|count| *count > 100);
    assert!(often, "{some} in part, {none} not at all, {all} alone");
}
