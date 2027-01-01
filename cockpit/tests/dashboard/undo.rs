//! Undo: whose it is, there and back again, and that the later change of a
//! thing wins.

use std::sync::Arc;

use crate::common::chance::Chance;
use crate::common::store::Store;
use crate::common::worker::{Worker, add, agent, ana, asked, code, on, today};
use cockpit::dashboard::change::Answer;
use cockpit::dashboard::keeper::{Asked, now_ms};
use cockpit::dashboard::kinds::Kinds;
use cockpit::dashboard::model::{Board, By, Item, View, Who};
use cockpit::dashboard::refusal::{self, Refusal};
use cockpit::dashboard::said::Titles;
use serde_json::{Value, json};

#[tokio::test]
async fn undo_takes_back_the_last_change_then_the_one_before() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    worker.apply(today(), "a").await.unwrap();
    worker.apply(add("tmux"), "b").await.unwrap();
    worker.apply(add("engine"), "c").await.unwrap();
    let undone = worker.undo(None).await.unwrap();
    assert_eq!((undone.prev_rev, undone.rev), (begin + 3, begin + 4));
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
    assert_eq!(
        (worker.board().await.rev, store.writes()),
        (begin + 5, writes)
    );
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
        "none of the changes left to undo is yours. The last change of the Dashboard is Recent folders added to \
         \"Today\", by an agent of codex in another chat, just now"
    );
    assert_eq!(refused.data, Some(json!({ "last": { "change_id": "d" } })));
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
        "there is nothing to undo: no change of the Dashboard is left that was not undone"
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
            said.ends_with("\"The engine\", by an agent, just now"),
            "{said}"
        );
        let last = json!({ "last": { "change_id": "b", "note": "The engine" } });
        assert_eq!(refused.data, Some(last));
    }
    let named = worker.names("b", agent(None)).await;
    named.unwrap();
    assert_eq!(worker.shows().await, ["Today: chat"]);
}

#[tokio::test]
async fn an_undo_can_be_undone_and_asking_twice_undoes_once() {
    let store = Arc::new(Store::default());
    let worker = Worker::on(&store);
    let begin = worker.board().await.rev;
    worker.apply(today(), "a").await.unwrap();
    worker.apply(add("tmux"), "b").await.unwrap();
    let undone = worker.undo(Some("b")).await.unwrap();
    assert_eq!(worker.undo(Some("b")).await.unwrap(), undone);
    assert_eq!(worker.board().await.rev, begin + 3);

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
    /// The change `id` undone by its name.
    async fn names(&self, id: &str, by: By) -> Result<Answer, Refusal> {
        self.keeper
            .undo(Some(id.into()), by, &Titles::default())
            .await
    }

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
    let views = Asked {
        strict: false,
        ..asked(views, "home")
    };
    let made = worker.keeper.apply(views, &Kinds::default()).await;
    made.unwrap();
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

/// What an agent does, what Ana does after it, and what she is said to have done.
const TWICE: [(&str, &str, &str); 23] = [
    (
        r#"[{"op": "resize", "view": "today", "id": "tmux", "size": "L"}]"#,
        r#"[{"op": "resize", "view": "today", "id": "tmux", "size": "S"}]"#,
        "changed the size of tmux since, so it stays",
    ),
    // As it was before, which is a change too.
    (
        r#"[{"op": "resize", "view": "today", "id": "tmux", "size": "L"}]"#,
        r#"[{"op": "resize", "view": "today", "id": "tmux", "size": "M"}]"#,
        "changed the size of tmux since, so it stays",
    ),
    (
        r#"[{"op": "params", "view": "today", "id": "jobs", "params": {"queue": "stock"}}]"#,
        r#"[{"op": "params", "view": "today", "id": "jobs", "params": {"queue": "orders"}}]"#,
        "changed the settings of Jobs (Acme) since, so they stay",
    ),
    (
        r#"[{"op": "move", "view": "today", "id": "tmux", "at": 0}]"#,
        r#"[{"op": "move", "view": "today", "id": "tmux", "at": 9}]"#,
        "moved tmux since, so it stays",
    ),
    (
        r#"[{"op": "move", "view": "today", "id": "tmux", "at": 0}]"#,
        r#"[{"op": "move", "view": "today", "id": "tmux", "to_view": "night"}]"#,
        "moved tmux to \"Night\" since, so it stays",
    ),
    (
        r#"[{"op": "move", "view": "today", "id": "tmux", "to_view": "night"}]"#,
        r#"[{"op": "add", "view": "today", "kind": "tmux"}]"#,
        "put tmux in \"Today\" since, so it stays",
    ),
    (
        r#"[{"op": "move", "view": "night", "id": "engine", "to_view": "today"}]"#,
        r#"[{"op": "remove_view", "view": "night"}]"#,
        "removed \"Night\" since, so that stays as it is",
    ),
    (
        r#"[{"op": "resize", "view": "today", "id": "jobs", "size": "M"}]"#,
        r#"[{"op": "remove", "view": "today", "id": "jobs"}]"#,
        "removed Jobs (Acme) from \"Today\" since, so that stays as it is",
    ),
    (
        r#"[{"op": "resize", "view": "night", "id": "engine", "size": "M"}]"#,
        r#"[{"op": "remove_view", "view": "night"}]"#,
        "removed \"Night\" since, so that stays as it is",
    ),
    (
        r#"[{"op": "add", "view": "today", "kind": "engine"}]"#,
        r#"[{"op": "resize", "view": "today", "id": "engine", "size": "L"}]"#,
        "changed the size of Engine in \"Today\" since, so it stays",
    ),
    (
        r#"[{"op": "add", "view": "today", "kind": "acme/lag", "id": "lag"}]"#,
        r#"[{"op": "params", "view": "today", "id": "lag", "params": {"queue": "stock"}}]"#,
        "changed the settings of Lag (Acme) since, so it stays",
    ),
    (
        r#"[{"op": "add", "view": "today", "kind": "acme/lag", "id": "lag"}]"#,
        r#"[{"op": "move", "view": "today", "id": "lag", "to_view": "night"}]"#,
        "moved Lag (Acme) to \"Night\" since, so it stays",
    ),
    (
        r#"[{"op": "remove", "view": "today", "id": "tmux"}]"#,
        r#"[{"op": "add", "view": "today", "kind": "tmux", "size": "S"}]"#,
        "put tmux in \"Today\" since, so it stays",
    ),
    (
        r#"[{"op": "remove", "view": "night", "id": "engine"}]"#,
        r#"[{"op": "remove_view", "view": "night"}]"#,
        "removed \"Night\" since, so that stays as it is",
    ),
    (
        r#"[{"op": "set_view", "view": "night", "name": "Late"}]"#,
        r#"[{"op": "set_view", "view": "night", "name": "Evening"}]"#,
        "renamed \"Late\" to \"Evening\" since, so it stays",
    ),
    (
        r#"[{"op": "set_view", "view": "night", "on": ["phone"]}]"#,
        r#"[{"op": "set_view", "view": "night", "on": ["computer"]}]"#,
        "changed where \"Night\" shows since, so it stays",
    ),
    (
        r#"[{"op": "set_view", "view": "night", "opens": {"from": "20:00", "to": "06:00"}}]"#,
        r#"[{"op": "set_view", "view": "night", "opens": {"from": "23:00", "to": "07:00"}}]"#,
        "changed the hours of \"Night\" since, so they stay",
    ),
    (
        r#"[{"op": "set_view", "view": "night", "colour": "red"}]"#,
        r#"[{"op": "set_view", "view": "night", "colour": null}]"#,
        "changed the colour of \"Night\" since, so it stays",
    ),
    (
        r#"[{"op": "move_view", "view": "night", "at": 0}]"#,
        r#"[{"op": "move_view", "view": "night", "at": 1}]"#,
        "moved \"Night\" since, so it stays",
    ),
    (
        r#"[{"op": "add_view", "id": "shop", "name": "Shop", "items": [{"kind": "chat"}]}]"#,
        r#"[{"op": "add", "view": "shop", "kind": "tmux"}]"#,
        "put tmux in \"Shop\" since, so \"Shop\" stays",
    ),
    (
        r#"[{"op": "add_view", "id": "shop", "name": "Shop", "items": [{"kind": "chat"}]}]"#,
        r#"[{"op": "remove", "view": "shop", "id": "chat"}]"#,
        "removed Chat from \"Shop\" since, so \"Shop\" stays",
    ),
    (
        r#"[{"op": "add_view", "id": "shop", "name": "Shop"}]"#,
        r#"[{"op": "set_view", "view": "shop", "colour": "green"}]"#,
        "changed the colour of \"Shop\" since, so \"Shop\" stays",
    ),
    (
        r#"[{"op": "add_view", "id": "shop", "name": "Shop"}]"#,
        r#"[{"op": "remove_view", "view": "shop"}]"#,
        "removed \"Shop\" since, so that stays as it is",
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
            assert_eq!(refused.message, format!("Ana's mac {what}"));
            assert_eq!(refused.data, None, "the agent did nothing else");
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
        assert!(left.message.starts_with(&device.name), "{left:?}");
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
            (0, "Ana's mac changed the size of tmux since, so it stays"),
            (
                2,
                "Ana's phone changed where \"Night\" shows since, so it stays"
            ),
            (
                2,
                "Ana's phone changed the hours of \"Night\" since, so they stay"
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
    let why = "Ana's mac put Engine in \"Shop\" since, so \"Shop\" stays";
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
    let said = "Ana's phone changed the size of Engine in \"Today\" since, so it stays";
    assert_eq!(refused.message, said);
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
    store.put("cockpit_changes_02/002", json!(null));
    let refused = worker.undo(Some("b")).await;
    assert_eq!(code(refused), refusal::NOTHING_TO_UNDO);
    assert_eq!(worker.shows().await, ["Today: chat tmux engine"]);
}

// ---- what a refusal says ----------------------------------------------------

/// What `by` is told that wants the change `id` undone, or its last one, and the
/// change that is named beside it.
async fn told(worker: &Worker, id: Option<&str>, by: By) -> (String, Option<Value>) {
    let id = id.map(str::to_string);
    let refused = worker.keeper.undo(id, by, &Titles::default()).await;
    let refused = refused.unwrap_err();
    (refused.message, refused.data)
}

fn earlier(change: &Answer) -> Option<Value> {
    Some(json!({ "earlier": { "change_id": change.change.id } }))
}

fn size(id: &str, size: &str) -> Value {
    let view = if id == "engine" { "night" } else { "today" };
    json!([{ "op": "resize", "view": view, "id": id, "size": size }])
}

#[tokio::test]
async fn a_dead_end_names_the_change_before_it_that_can_be_undone() {
    let worker = home().await;
    let engine = worker.does(codex(), size("engine", "L")).await;
    worker.does(codex(), size("tmux", "L")).await;
    worker.does(on("phone"), size("tmux", "S")).await;
    let board = worker.board().await;
    let why = "Ana's phone changed the size of tmux since, so it stays";
    let said =
        format!("{why}. Your change before that, the size of Engine, can still be taken back.");
    for _ in 0..2 {
        let told = told(&worker, None, codex()).await;
        assert_eq!(told, (said.clone(), earlier(&engine)));
    }
    assert_eq!(worker.board().await, board, "it is named, and not done");

    let undone = worker.undo(Some(&engine.change.id)).await.unwrap();
    assert_eq!(undone.change.ops[0]["size"], "S");
    // Now there is none.
    assert_eq!(told(&worker, None, codex()).await, (why.into(), None));
}

#[tokio::test]
async fn an_earlier_change_is_ones_own_and_does_something() {
    let worker = home().await;
    let mine = worker
        .does(
            codex(),
            json!([{ "op": "remove", "view": "today", "id": "chat" }]),
        )
        .await;
    worker.does(codex(), size("engine", "L")).await;
    worker.does(codex(), size("jobs", "L")).await;
    let undone = worker.undo_by(codex()).await.unwrap();
    worker.does(agent(Some("s-2")), size("jobs", "M")).await;
    worker.does(codex(), size("tmux", "L")).await;
    let ops = json!([size("tmux", "S")[0], size("engine", "M")[0]]);
    worker.does(ana(), ops).await;
    // Another chat's, one that was undone and one that is overridden too are
    // passed over.
    let (said, which) = told(&worker, None, codex()).await;
    assert_eq!(
        said,
        "Ana's mac changed the size of tmux since, so it stays. An earlier change of yours, \
         Chat removed from \"Today\", can still be taken back."
    );
    assert_eq!(which, earlier(&mine));
    // Also when the change was named, and not to who has none.
    let (said, _) = told(&worker, Some(&undone.change.id), codex()).await;
    assert!(said.contains("An earlier change of yours, Chat"), "{said}");
    for by in [agent(None), agent(Some("s-3"))] {
        let (_, which) = told(&worker, Some(&undone.change.id), by).await;
        assert_eq!(which, None);
    }

    // One that would go back to where things are by now is no way out.
    let worker = home().await;
    let last = json!([{ "op": "move", "view": "today", "id": "tmux", "at": 0 }]);
    worker.does(codex(), last).await;
    worker.does(codex(), size("engine", "L")).await;
    let ops = json!([
        { "op": "remove", "view": "today", "id": "chat" },
        { "op": "remove", "view": "today", "id": "jobs" },
        size("engine", "M")[0],
    ]);
    worker.does(ana(), ops).await;
    assert_eq!(told(&worker, None, codex()).await.1, None);
}

#[tokio::test]
async fn an_earlier_change_is_what_can_be_undone_of_it() {
    let worker = home().await;
    let ops = json!([
        size("engine", "L")[0],
        size("tmux", "L")[0],
        { "op": "params", "view": "today", "id": "jobs", "params": null },
        { "op": "set_view", "view": "night", "name": "Late", "on": ["phone"] },
        { "op": "move", "view": "today", "id": "tmux", "at": 0 },
        { "op": "add", "view": "night", "kind": "tmux" },
    ]);
    let asked = Asked {
        by: codex(),
        note: Some("What runs, by night".into()),
        strict: false,
        ..asked(ops, "a")
    };
    let kinds = Kinds::default();
    worker.keeper.apply(asked, &kinds).await.unwrap();
    worker.does(codex(), size("chat", "S")).await;
    let ops = json!([
        size("chat", "M")[0],
        size("engine", "M")[0],
        { "op": "set_view", "view": "night", "name": "Night shift" },
    ]);
    worker.does(ana(), ops).await;
    let (said, which) = told(&worker, None, codex()).await;
    // tmux is in both views, so its view is said.
    assert_eq!(
        said,
        "Ana's mac changed the size of Chat since, so it stays. Your change before that, \
         the size of tmux in \"Today\", the settings of Jobs (Acme), where \"Night shift\" shows and 2 more, \
         can still be taken back."
    );
    let note = json!({ "change_id": "a", "note": "What runs, by night" });
    assert_eq!(which, Some(json!({ "earlier": note })));
}

#[tokio::test]
async fn the_last_view_is_a_dead_end_too() {
    let worker = home().await;
    let mine = worker
        .does(codex(), json!([{ "op": "remove_view", "view": "night" }]))
        .await;
    let shop = json!([{ "op": "add_view", "id": "shop", "name": "Shop" }]);
    worker.does(codex(), shop).await;
    worker
        .does(ana(), json!([{ "op": "remove_view", "view": "today" }]))
        .await;
    let (said, which) = told(&worker, None, codex()).await;
    assert_eq!(
        said,
        "\"Shop\" is the last view, and the Dashboard keeps one. Take its widgets off instead, or add another view \
         first. Your change before that, \"Night\" removed, can still be taken back."
    );
    assert_eq!(which, earlier(&mine));
}

/// Two queues' and one schedule's, as their workers name them.
fn titles() -> Titles {
    let each = [
        ("queue/live", "Live"),
        ("cron/live", "Live"),
        ("queue/failed", "Failed"),
    ];
    let each = each.map(|(kind, title)| (kind.to_string(), title.to_string()));
    Titles::with(each, [])
}

#[tokio::test]
async fn a_widget_goes_by_the_title_on_its_card() {
    let worker = home().await;
    let ops = json!([
        { "op": "add", "view": "today", "id": "live", "kind": "queue/live" },
        { "op": "add", "view": "today", "id": "failed", "kind": "queue/failed" },
    ]);
    worker.does(ana(), ops).await;
    let both = json!([size("live", "L")[0], size("failed", "L")[0]]);
    worker.does(codex(), both).await;
    let both = json!([size("live", "S")[0], size("failed", "S")[0]]);
    worker.does(ana(), both).await;
    let undo = async || {
        let refused = worker.keeper.undo(None, codex(), &titles()).await;
        refused.unwrap_err().message
    };
    let said = "Ana's mac changed the size of Failed (Queue) and the size of Live (Queue) since, so they stay";
    assert_eq!(undo().await, said);
    // The same one in another view: the view's name tells them apart.
    let ops = json!([
        { "op": "add", "view": "today", "id": "runs", "kind": "cron/live" },
        { "op": "add", "view": "night", "id": "other", "kind": "queue/failed" },
    ]);
    worker.does(on("phone"), ops).await;
    let said = "Ana's mac changed the size of Failed (Queue) in \"Today\" and the size of Live (Queue) since, so they stay";
    assert_eq!(undo().await, said);
}

#[tokio::test]
async fn a_widget_that_came_and_went_in_one_change_has_its_name() {
    let worker = home().await;
    let gone = json!({ "op": "remove", "view": "today", "id": "jobs" });
    let ops = json!([size("jobs", "L")[0], gone]);
    let mine = worker.does(codex(), ops).await;
    worker.does(codex(), size("tmux", "L")).await;
    worker.does(ana(), size("tmux", "S")).await;
    let (said, which) = told(&worker, None, codex()).await;
    assert_eq!(
        said,
        "Ana's mac changed the size of tmux since, so it stays. Your change before that, \
         the size of Jobs (Acme) and Jobs (Acme) removed from \"Today\", can still be taken back."
    );
    assert_eq!(which, earlier(&mine));
}

/// Ids are of one widget in a view, and not in all of them.
#[tokio::test]
async fn a_widget_has_its_own_title_beside_another_of_its_id() {
    let worker = home().await;
    let ops = json!([
        { "op": "add", "view": "today", "id": "x", "kind": "acme/orders" },
        { "op": "add", "view": "night", "id": "x", "kind": "acme/lag" },
    ]);
    worker.does(ana(), ops).await;
    let size = |size: &str| json!([{ "op": "resize", "view": "night", "id": "x", "size": size }]);
    let mine = worker.does(codex(), size("L")).await;
    worker.does(ana(), size("S")).await;
    let why = "Ana's mac changed the size of Lag (Acme) since, so it stays";
    assert_eq!(told(&worker, None, codex()).await.0, why);
    // Gone, it is not the other one either.
    let gone = json!([{ "op": "remove", "view": "night", "id": "x" }]);
    worker.does(ana(), gone).await;
    let (said, _) = told(&worker, Some(&mine.change.id), codex()).await;
    let why = "Ana's mac removed Lag (Acme) from \"Night\" since, so that stays as it is";
    assert_eq!(said, why);
}

#[tokio::test]
async fn a_widget_that_was_put_there_again_was_not_removed() {
    let worker = home().await;
    let add = |size: &str| json!({ "op": "add", "view": "night", "id": "x", "kind": "acme/lag", "size": size });
    let gone = json!({ "op": "remove", "view": "night", "id": "x" });
    worker.does(codex(), json!([add("S")])).await;
    worker.does(ana(), json!([gone, add("L")])).await;
    let why = "Ana's mac put Lag (Acme) in \"Night\" since, so it stays";
    assert_eq!(told(&worker, None, codex()).await.0, why);
}

/// Nothing of an undo that is left out names an id.
#[tokio::test]
async fn what_was_in_a_view_that_finds_no_room_is_said_in_words() {
    let worker = home().await;
    let temp = |name: &str| json!({ "op": "add_view", "id": name, "name": name, "temp": { "device": "mac" } });
    worker.does(codex(), json!([temp("first")])).await;
    let ops = json!([
        { "op": "add", "view": "first", "kind": "tmux" },
        { "op": "remove_view", "view": "first" },
        size("engine", "L")[0],
    ]);
    worker.does(codex(), ops).await;
    let ops = json!([temp("a"), temp("b"), temp("c")]);
    worker.does(ana(), ops).await;
    let undone = worker.undo_by(codex()).await.unwrap();
    let left = undone
        .skipped
        .iter()
        .map(|left| (left.index, left.message.as_str()));
    let expected = [
        (0, "its view is not on the Dashboard any more"),
        (
            1,
            "later temporary views took the place of the one that was there",
        ),
    ];
    assert_eq!(left.collect::<Vec<_>>(), expected);
}

#[tokio::test]
async fn a_view_that_stays_says_for_what() {
    let worker = home().await;
    let ops = json!([{ "op": "add_view", "id": "emails", "name": "Emails" }]);
    worker.does(codex(), ops).await;
    let ops = json!([
        { "op": "add", "view": "emails", "id": "live", "kind": "queue/live" },
        { "op": "add", "view": "emails", "id": "gone", "kind": "queue/failed" },
        { "op": "remove", "view": "emails", "id": "gone" },
        { "op": "set_view", "view": "emails", "colour": "red" },
    ]);
    worker.does(on("phone"), ops).await;
    let refused = worker.keeper.undo(None, codex(), &titles()).await;
    assert_eq!(
        refused.unwrap_err().message,
        "Ana's phone put Live (Queue) in \"Emails\" since, so \"Emails\" stays"
    );
}

#[tokio::test]
async fn a_view_had_the_name_that_who_asks_knew() {
    let worker = home().await;
    let named = |name: &str| json!([{ "op": "set_view", "view": "shop", "name": name }]);
    let ops = json!([{ "op": "add_view", "id": "shop", "name": "Shop" }]);
    let made = worker.does(codex(), ops).await;
    let renamed = worker.does(codex(), named("Machine")).await;
    for name in ["Computer", "Ana's"] {
        worker.does(ana(), named(name)).await;
    }
    for id in [&renamed.change.id, &made.change.id] {
        let (said, _) = told(&worker, Some(id), codex()).await;
        let why = "Ana's mac renamed \"Machine\" to \"Ana's\" since, so it stays";
        assert_eq!(said, why);
    }
    // The same name again is no other name.
    worker.does(ana(), named("Machine")).await;
    let (said, _) = told(&worker, None, codex()).await;
    let why = "Ana's mac changed the name of \"Machine\" since, so it stays";
    assert_eq!(said, why);
}

#[tokio::test]
async fn who_changed_it_is_named_as_a_person_would() {
    let device = |name: &str| {
        let mut by = on("other");
        by.device.as_mut().unwrap().name = name.into();
        by
    };
    let nobody = By {
        device: None,
        ..ana()
    };
    let there = By {
        device: ana().device,
        ..agent(Some("s-2"))
    };
    let a_worker = By {
        kind: Who::Worker,
        ..agent(None)
    };
    for (to, by, who) in [
        (codex(), device("iPad of Ana"), "iPad of Ana"),
        (codex(), device("ana's phone"), "ana's phone"),
        (codex(), device("Phone"), "A phone"),
        (codex(), nobody, "The person"),
        (
            codex(),
            agent(Some("s-2")),
            "An agent of codex in another chat",
        ),
        (
            codex(),
            there,
            "An agent of codex in another chat on Ana's mac",
        ),
        (codex(), agent(None), "An agent"),
        (codex(), codex(), "You"),
        (codex(), a_worker, "A worker"),
        (ana(), codex(), "An agent of codex"),
        (ana(), ana(), "You"),
    ] {
        let worker = home().await;
        let first = worker.does(to.clone(), size("tmux", "L")).await;
        worker.does(by, size("tmux", "S")).await;
        let (said, _) = told(&worker, Some(&first.change.id), to).await;
        let why = format!("{who} changed the size of tmux since, so it stays");
        assert!(said.starts_with(&why), "{said}");
    }
}

#[tokio::test]
async fn several_reasons_are_one_sentence() {
    let worker = home().await;
    let temp = json!({ "device": "mac", "until": now_ms() + 60_000 });
    let ops = json!([{ "op": "add_view", "id": "sync", "name": "Sync", "temp": temp }]);
    worker.does(ana(), ops).await;
    let ops = json!([
        size("tmux", "L")[0],
        size("jobs", "L")[0],
        { "op": "set_view", "view": "night", "name": "Late" },
    ]);
    worker.does(codex(), ops).await;
    let ops = json!([{ "op": "set_view", "view": "night", "name": "Ana's" }, size("tmux", "S")[0]]);
    worker.does(on("phone"), ops).await;
    worker
        .does(
            ana(),
            json!([{ "op": "remove", "view": "today", "id": "jobs" }]),
        )
        .await;
    assert_eq!(
        told(&worker, None, codex()).await.0,
        "Ana's phone renamed \"Late\" to \"Ana's\", and Ana's mac removed Jobs (Acme) from \"Today\", \
         and Ana's phone changed the size of tmux since, so that stays as it is"
    );

    // More than three are counted, and nobody is named twice in a row.
    let worker = home().await;
    let all = |of: &str| {
        let keys =
            json!({ "op": "set_view", "view": "night", "name": of, "colour": of, "shape": of });
        json!([size("tmux", of)[0], size("chat", of)[0], keys])
    };
    worker.does(codex(), all("XL")).await;
    worker.does(ana(), all("S")).await;
    assert_eq!(
        told(&worker, None, codex()).await.0,
        "Ana's mac changed the colour of \"S\", and renamed \"XL\" to \"S\", and changed the shape of \"S\", \
         and 2 more things changed since, so they stay"
    );
}

#[tokio::test]
async fn a_temporary_view_whose_time_came_is_nobodys_doing() {
    let worker = home().await;
    let temp = json!({ "device": "mac", "until": now_ms() + 60 });
    let ops = json!([{ "op": "add_view", "id": "sync", "name": "Sync", "temp": temp }]);
    worker.does(codex(), ops).await;
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let (said, _) = told(&worker, None, codex()).await;
    assert_eq!(said, "\"Sync\" was temporary, and its time came");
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

/// A sentence for a person: nothing in it is an id, a kind, or unknown.
fn speaks(said: &str, made: &[Made]) {
    let unknown = ["a widget", "a view", "a change", "acme/", "\"\"", "  "];
    let ids = made.iter().map(|made| made.id.as_str());
    let of_views = made.iter().flat_map(|made| &made.before.views);
    let of_views = of_views.flat_map(|view| {
        let items = view.items.iter().map(|item| item.id.as_str());
        items.chain([view.id.as_str()])
    });
    // Those of `home` are names too.
    let of_views = of_views.filter(|id| id.len() == 8);
    for no in unknown.into_iter().chain(ids).chain(of_views) {
        assert!(!said.contains(no), "{no} in: {said}");
    }
}

/// The first of `ids` whose undo changes what is on the Dashboard, tried on a
/// copy of what is stored.
async fn first_undone<'a>(store: &Store, ids: &[&'a str], by: &By) -> Option<&'a str> {
    for id in ids {
        let copy = Arc::new(Store::default());
        for (at, value) in store.records() {
            copy.put(&at, value);
        }
        let worker = Worker::on(&copy);
        let before = worker.board().await.views;
        let undone = worker.names(id, by.clone()).await;
        if undone.is_ok() && worker.board().await.views != before {
            return Some(id);
        }
    }
    None
}

/// The same at every run; `SEED` in the environment is another one.
#[tokio::test]
async fn whoever_undoes_whatever_what_was_set_later_stays() {
    let mut chance = Chance(std::env::var("SEED").map_or(20_261_227, |seed| seed.parse().unwrap()));
    let titles = Titles::default();
    let (mut some, mut none, mut all, mut named_one) = (0, 0, 0, 0);
    for nth in 0..120 {
        let worker = home().await;
        let store = worker.wire.store.clone();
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
            let undone = worker.keeper.undo(id, by.clone(), &titles).await;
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
                speaks(&refused.message, &made);
                let own = made[..target].iter().rev().filter(|made| own(made));
                let own = own.map(|made| made.id.as_str());
                let hers = (by == ana()).then_some("home");
                let own: Vec<_> = own.chain(hers).collect();
                let way_out = first_undone(&store, &own, &by).await;
                let named = refused
                    .data
                    .as_ref()
                    .map(|data| &data["earlier"]["change_id"]);
                let named = named.and_then(Value::as_str);
                assert_eq!(named, way_out, "{}", trail());
                named_one += usize::from(named.is_some());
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
                speaks(&left.message, &made);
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
    let often = [some, none, all].iter().all(|count| *count > 100) && named_one > 20;
    assert!(
        often,
        "{some} in part, {none} not at all, {all} alone, {named_one} with a way out"
    );
}
