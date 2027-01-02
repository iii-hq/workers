//! A call whose answer was lost is made again: what it did isn't done twice,
//! and whoever repeats what went well isn't told that it failed.

mod support;

use iii_canvas::error::codes;
use serde_json::{Value, json};
use support::{Desk, desk};

async fn drawn() -> (Desk, String) {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<p>1").await;
    let done = json!({ "canvas_id": canvas, "session_id": "s-1", "summary": "A cart" });
    desk.call("canvas::rounds::finish", done).await;
    (desk, canvas)
}

#[tokio::test]
async fn a_note_and_a_batch_go_once() {
    let (desk, canvas) = drawn().await;
    let add = |id: &str| json!({ "canvas_id": canvas, "board": "cart", "words": "Larger", "request_id": id });
    let first = desk.call("canvas::notes::add", add("n-1")).await;
    let again = desk.call("canvas::notes::add", add("n-1")).await;
    assert_eq!(first, again);
    let other = desk.call("canvas::notes::add", add("n-2")).await;
    assert_ne!(first["note"]["id"], other["note"]["id"]);

    let send = json!({ "canvas_id": canvas, "request_id": "b-1" });
    let first = desk.call("canvas::notes::send", send.clone()).await;
    assert_eq!((&first["round"], &first["count"]), (&json!(2), &json!(2)));
    // The person writes another one before the answer is asked for again.
    desk.call("canvas::notes::add", add("n-3")).await;
    let again = desk.call("canvas::notes::send", send).await;
    assert_eq!(first, again);
    assert_eq!(
        desk.get(&canvas).await["notes"].as_array().unwrap().len(),
        1
    );
    // A note already sent isn't written again either.
    desk.call("canvas::notes::add", add("n-1")).await;
    assert_eq!(
        desk.get(&canvas).await["notes"].as_array().unwrap().len(),
        1
    );

    // The same id for another note: the first one's answer would say that this
    // one is kept.
    for (field, other) in [("words", json!("Smaller")), ("board", Value::Null)] {
        let mut ask = add("n-1");
        ask[field] = other;
        let refused = desk.refused("canvas::notes::add", ask).await;
        assert_eq!(refused.code, codes::BAD_REQUEST, "{field}");
        assert!(refused.message.contains("something else"), "{refused}");
    }

    let long = json!({ "canvas_id": canvas, "request_id": "x".repeat(65) });
    let refused = desk.refused("canvas::notes::send", long).await;
    assert_eq!(refused.code, codes::BAD_REQUEST);
}

/// The round is on the disk, and the crash came before `canvas.json`.
#[tokio::test]
async fn a_batch_goes_once_through_a_crash() {
    let (desk, canvas) = drawn().await;
    let add = json!({ "canvas_id": canvas, "board": "cart", "words": "Larger" });
    desk.call("canvas::notes::add", add).await;
    let file = desk.worker.store.folder_of(&canvas).join("canvas.json");
    let before = std::fs::read(&file).unwrap();
    let send = json!({ "canvas_id": canvas, "request_id": "b-1" });
    let first = desk.call("canvas::notes::send", send.clone()).await;
    std::fs::write(&file, before).unwrap();
    assert_eq!(desk.call("canvas::notes::send", send).await, first);
    let seen = desk.get(&canvas).await;
    assert_eq!(seen["notes"], json!([]));
    assert_eq!(seen["waiting"]["notes"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn sending_nothing_twice_is_no_fault() {
    let (desk, canvas) = drawn().await;
    let send = json!({ "canvas_id": canvas });
    let refused = desk.refused("canvas::notes::send", send.clone()).await;
    assert_eq!(refused.code, codes::BAD_REQUEST);
    assert!(refused.message.contains("canvas::notes::add"), "{refused}");
    let add = json!({ "canvas_id": canvas, "board": "cart", "words": "Larger" });
    desk.call("canvas::notes::add", add).await;
    let first = desk.call("canvas::notes::send", send.clone()).await;
    assert_eq!(first["nothing_new"], Value::Null);
    let again = desk.call("canvas::notes::send", send.clone()).await;
    assert_eq!(again["nothing_new"], true);
    assert_eq!((&again["round"], &again["count"]), (&json!(2), &json!(1)));
    desk.worker.store.pass(60_000);
    desk.refused("canvas::notes::send", send).await;
}

#[tokio::test]
async fn ending_a_round_twice_is_no_fault() {
    let (desk, canvas) = drawn().await;
    let done = json!({ "canvas_id": canvas, "session_id": "s-1", "title": "The cart", "summary": "Another" });
    let again = desk.call("canvas::rounds::finish", done.clone()).await;
    assert_eq!(
        (&again["round"], &again["already"]),
        (&json!(1), &json!(true))
    );
    assert_eq!(again["changed"][0]["board"], "cart");
    // What it said stays, and what it hadn't said it says now.
    assert_eq!(again["title"], "The cart");
    let round = json!({ "canvas_id": canvas, "round": 1 });
    let round = desk.call("canvas::rounds::get", round).await;
    assert_eq!(round["summary"], "A cart");
    // Notes that came meanwhile are told of as they were the first time.
    let add = json!({ "canvas_id": canvas, "board": "cart", "words": "Larger" });
    desk.call("canvas::notes::add", add).await;
    desk.call("canvas::notes::send", json!({ "canvas_id": canvas }))
        .await;
    let again = desk.call("canvas::rounds::finish", done.clone()).await;
    assert_eq!(again["round"], 1);
    assert_eq!(again["next"], json!({ "round": 2, "notes": 1 }));

    // Where no round ever ended there is nothing to say again.
    let empty = desk.canvas().await;
    let refused = json!({ "canvas_id": empty, "session_id": "s-1" });
    let refused = desk.refused("canvas::rounds::finish", refused).await;
    assert_eq!(refused.code, codes::NOT_FOUND);
}

#[tokio::test]
async fn a_canvas_is_given_once() {
    let (desk, canvas) = drawn().await;
    let new = json!({ "harness": "claude-code" });
    let hand = json!({ "canvas_id": canvas, "to": new, "words": "Calmer", "request_id": "h-1" });
    // The second comes while the first is at work.
    let (first, again) = tokio::join!(
        desk.call("canvas::hand", hand.clone()),
        desk.call("canvas::hand", hand.clone())
    );
    assert_eq!(first, again);
    assert_eq!(desk.call("canvas::hand", hand.clone()).await, first);
    let mut other = hand.clone();
    other["words"] = json!("Louder");
    let refused = desk.refused("canvas::hand", other).await;
    assert!(refused.message.contains("something else"), "{refused}");
    let begun = desk.around.begun.lock().unwrap().len();
    assert_eq!(begun, 1);
    let key = desk.around.keys.lock().unwrap()[0].clone();
    assert_eq!(key, format!("canvas-{canvas}-hand-h-1"));

    // To an open conversation: it hears it once, and once only.
    let hand = json!({ "canvas_id": canvas, "to": { "session_id": "s-2" }, "request_id": "h-2" });
    desk.call("canvas::hand", hand.clone()).await;
    desk.call("canvas::hand", hand).await;
    let said = desk.around.said.lock().unwrap();
    let said = said.iter().filter(|(to, _, _)| to == "s-2").count();
    assert_eq!(said, 1);
}
