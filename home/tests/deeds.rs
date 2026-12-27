//! What a call did, in the sentence that a person reads of it.

mod common;

use std::sync::Arc;

use common::store::Store;
use common::worker::{Worker, ana, asked, today};
use iii_home::change::Answer;
use iii_home::keeper::Asked;
use iii_home::kinds::Kinds;
use iii_home::said::Titles;
use serde_json::{Value, json};

fn titles() -> Titles {
    let each = [
        ("queue/live", "Queue"),
        ("system/machine", "Machine"),
        ("acme/long", "Everything that\nleft the shop today"),
    ];
    Titles::with(each.map(|(kind, title)| (kind.to_string(), title.to_string())))
}

struct Shop(Worker);

impl Shop {
    /// Today, with a chat and tmux, and the view Shop, with a queue and a machine.
    async fn open() -> Self {
        let shop = Self(Worker::on(&Arc::new(Store::default())));
        shop.does(json!([
            { "op": "add_view", "id": "today", "name": "Today", "items": [
                { "id": "chat", "kind": "chat", "size": "M" },
                { "id": "tmux", "kind": "tmux", "size": "M" } ] },
            { "op": "add_view", "id": "shop", "name": "Shop", "items": [
                { "id": "live", "kind": "queue/live", "size": "M" },
                { "id": "machine", "kind": "system/machine", "size": "M" } ] },
        ]))
        .await;
        shop
    }

    async fn answer(&self, ops: Value) -> Answer {
        let asked = Asked {
            titles: titles(),
            strict: false,
            ..asked(ops, "")
        };
        let done = self.0.keeper.apply(asked, &Kinds::default()).await;
        done.unwrap()
    }

    async fn does(&self, ops: Value) -> String {
        self.answer(ops).await.change.did.unwrap()
    }

    /// What `ops` do to a Home as it is in the beginning.
    async fn at_first(ops: Value) -> String {
        Self::open().await.does(ops).await
    }

    async fn undo(&self, id: Option<&str>) -> Answer {
        let id = id.map(str::to_string);
        self.0.keeper.undo(id, ana(), &titles()).await.unwrap()
    }
}

#[tokio::test]
async fn one_thing_is_said_as_it_was_done() {
    let live =
        |op: &str, with: Value| merged(json!({ "op": op, "view": "shop", "id": "live" }), with);
    let shop = |with: Value| merged(json!({ "op": "set_view", "view": "shop" }), with);
    let more = json!([{ "op": "add", "view": "today", "kind": "engine" },
        { "op": "add", "view": "today", "kind": "folders" },
        { "op": "add", "view": "today", "kind": "workers" }]);
    for (ops, did) in [
        (
            json!([{ "op": "add", "view": "today", "kind": "engine" }]),
            "Added Engine to Today",
        ),
        (more, "Added 3 widgets to Today"),
        (
            json!([live("remove", json!({}))]),
            "Removed Queue from Shop",
        ),
        (
            json!([live("move", json!({ "to_view": "today" }))]),
            "Moved Queue to Today",
        ),
        (json!([live("move", json!({ "at": 1 }))]), "Moved Queue"),
        (
            json!([live("resize", json!({ "size": "L" }))]),
            "Made Queue bigger",
        ),
        (
            json!([live("resize", json!({ "size": "S" }))]),
            "Made Queue smaller",
        ),
        (
            json!([live(
                "params",
                json!({ "params": { "queue": "inventory.sync" } })
            )]),
            "Changed the settings of Queue",
        ),
        (
            json!([{ "op": "add_view", "name": "Release 2.4", "items": [{ "kind": "chat" }] }]),
            "Made the view Release 2.4, 1 widget",
        ),
        (
            json!([{ "op": "add_view", "name": "Later" }]),
            "Made the view Later",
        ),
        (
            json!([{ "op": "remove_view", "view": "shop" }]),
            "Removed the view Shop",
        ),
        (
            json!([{ "op": "move_view", "view": "shop", "at": 0 }]),
            "Moved the view Shop",
        ),
        (
            json!([shop(json!({ "name": "Store" }))]),
            "Renamed Shop to Store",
        ),
        (
            json!([shop(json!({ "on": ["phone"] }))]),
            "Changed where Shop shows",
        ),
        (
            json!([shop(json!({ "opens": { "from": "08:00", "to": "12:00" } }))]),
            "Changed the hours of Shop",
        ),
        (
            json!([shop(json!({ "name": "Store", "on": ["phone"] }))]),
            "Changed the view Store",
        ),
        // It is there already.
        (
            json!([live("resize", json!({ "size": "M" }))]),
            "Changed nothing",
        ),
    ] {
        assert_eq!(Shop::at_first(ops.clone()).await, did, "{ops}");
    }
}

fn merged(mut one: Value, other: Value) -> Value {
    let (into, from) = (one.as_object_mut().unwrap(), other);
    into.extend(from.as_object().unwrap().clone());
    one
}

#[tokio::test]
async fn several_ops_are_told_as_what_was_meant_by_them() {
    // What fills a new view is part of making it.
    let made = json!([
        { "op": "add_view", "id": "new", "name": "Release 2.4" },
        { "op": "add", "view": "new", "kind": "chat" },
        { "op": "move", "view": "shop", "id": "live", "to_view": "new" },
        { "op": "move_view", "view": "new", "at": 0 },
    ]);
    assert_eq!(
        Shop::at_first(made).await,
        "Made the view Release 2.4, 2 widgets"
    );
    let arranged = json!([
        { "op": "move", "view": "today", "id": "chat", "at": 1 },
        { "op": "resize", "view": "today", "id": "tmux", "size": "L" },
    ]);
    assert_eq!(Shop::at_first(arranged).await, "Rearranged Today");
    let both = json!([
        { "op": "resize", "view": "shop", "id": "live", "size": "L" },
        { "op": "resize", "view": "shop", "id": "machine", "size": "S" },
    ]);
    assert_eq!(Shop::at_first(both).await, "Changed the size of 2 widgets");
    let changed = json!([
        { "op": "add", "view": "today", "kind": "engine" },
        { "op": "remove", "view": "today", "id": "tmux" },
        { "op": "resize", "view": "today", "id": "chat", "size": "L" },
    ]);
    assert_eq!(Shop::at_first(changed).await, "Changed Today, 2 widgets");
    // Of what has nothing to do with each other, the first.
    let apart = json!([
        { "op": "add", "view": "today", "kind": "engine" },
        { "op": "resize", "view": "shop", "id": "live", "size": "L" },
    ]);
    let did = Shop::at_first(apart).await;
    assert_eq!(did, "Added Engine to Today, and 1 more change");
    let apart = json!([
        { "op": "add", "view": "today", "kind": "engine" },
        { "op": "remove", "view": "shop", "id": "live" },
        { "op": "move_view", "view": "shop", "at": 0 },
    ]);
    let did = Shop::at_first(apart).await;
    assert_eq!(did, "Added Engine to Today, and 2 more changes");
}

#[tokio::test]
async fn an_answers_view_takes_the_place_of_the_one_before_it() {
    let shop = Shop::open().await;
    let answer = |id: &str, name: &str| json!([{ "op": "add_view", "id": id, "name": name, "temp": true, "items": [{ "kind": "chat" }] }]);
    // As many as a device may have, then one more.
    for id in ["b", "c", "d"] {
        let did = shop.does(answer(id, id)).await;
        assert_eq!(did, format!("Made the view {id}, 1 widget"));
    }
    let last = shop.answer(answer("e", "Queues")).await;
    let removed = |op: &Value| op["op"] == "remove_view";
    assert!(last.change.ops.iter().any(removed), "{last:?}");
    assert_eq!(last.change.did.unwrap(), "Made the view Queues, 1 widget");
    let keep = json!([{ "op": "set_view", "view": "e", "temp": false }]);
    assert_eq!(shop.does(keep).await, "Kept the view Queues");
}

#[tokio::test]
async fn an_undo_says_what_it_took_back_and_goes_back_and_forth() {
    let shop = Shop::open().await;
    let done = shop
        .answer(json!([{ "op": "resize", "view": "shop", "id": "live", "size": "L" }]))
        .await;
    let first = done.change.id;
    let mut last = first.clone();
    for did in [
        "Undid “Made Queue bigger”",
        "Did “Made Queue bigger” again",
        "Undid “Made Queue bigger”",
    ] {
        let undone = shop.undo(Some(&last)).await;
        assert_eq!(undone.change.did.as_deref(), Some(did));
        let told = shop.0.wire.told.lock().unwrap().last().unwrap().clone();
        assert_eq!(told.event["did"], did);
        // A screen that offers to undo `last` learns that it is taken back.
        assert_eq!(told.event["undo_of"], last);
        assert_eq!(told.event["undo"], true);
        last = undone.change.id;
    }

    // What somebody changed since stays, and it is not said to be undone whole.
    let two = shop
        .answer(json!([
            { "op": "add", "view": "today", "id": "engine", "kind": "engine" },
            { "op": "resize", "view": "today", "id": "chat", "size": "L" },
        ]))
        .await;
    shop.does(json!([{ "op": "resize", "view": "today", "id": "chat", "size": "S" }]))
        .await;
    let undone = shop.undo(Some(&two.change.id)).await;
    assert_eq!(undone.skipped.len(), 1);
    let said = "Undid part of “Changed Today, 3 widgets”";
    assert_eq!(undone.change.did.as_deref(), Some(said));
    let again = shop.undo(Some(&undone.change.id)).await;
    let said = "Did “Changed Today, 3 widgets” again";
    assert_eq!(again.change.did.as_deref(), Some(said));
}

#[tokio::test]
async fn it_is_told_kept_and_said_again() {
    let shop = Shop::open().await;
    let ops = json!([{ "op": "add", "view": "today", "kind": "engine" }]);
    let ask = Asked {
        titles: titles(),
        ..asked(ops, "once")
    };
    let kinds = Kinds::default();
    let first = shop.0.keeper.apply(ask.clone(), &kinds).await.unwrap();
    let told = shop.0.wire.told.lock().unwrap().last().unwrap().clone();
    assert_eq!(told.event["did"], "Added Engine to Today");
    assert!(told.event.get("undo_of").is_none());
    let again = shop.0.keeper.apply(ask, &kinds).await.unwrap();
    assert_eq!(again, first);
}

#[tokio::test]
async fn it_is_one_line_whatever_the_names_are() {
    let long = json!([{ "op": "add", "view": "today", "kind": "acme/long" }]);
    let did = Shop::at_first(long).await;
    assert_eq!(did, "Added Everything that left the shop today to Today");
    // One that no worker here gives a title goes by its worker.
    let gone = json!([{ "op": "add", "view": "today", "kind": "tides/next" }]);
    let did = Shop::at_first(gone).await;
    assert_eq!(did, "Added tides's next to Today");
    let endless = Titles::with([("acme/x".to_string(), "blue ".repeat(100))]);
    let ask = Asked {
        titles: endless,
        ..asked(today(), "")
    };
    let worker = Worker::on(&Arc::new(Store::default()));
    let kinds = Kinds::default();
    worker.keeper.apply(ask.clone(), &kinds).await.unwrap();
    let ops = json!([{ "op": "add", "view": "Today", "kind": "acme/x" }]);
    let ops = ops.as_array().unwrap().clone();
    let ask = Asked {
        ops,
        strict: false,
        ..ask
    };
    let done = worker.keeper.apply(ask, &kinds).await.unwrap();
    let did = done.change.did.unwrap();
    assert!(did.chars().count() <= 160 && did.ends_with('…'), "{did}");
}
