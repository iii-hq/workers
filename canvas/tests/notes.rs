//! Notes: from the person who writes them to the agent that answers.

mod support;

use iii_canvas::error::codes;
use iii_canvas::folder::Event;
use serde_json::{Value, json};
use support::{Desk, desk};

async fn note(desk: &Desk, canvas: &str, words: &str) -> String {
    let payload =
        json!({ "canvas_id": canvas, "board": "cart", "x": 0.5, "y": 0.9, "words": words });
    let added = desk.call("canvas::notes::add", payload).await;
    added["note"]["id"].as_str().unwrap().to_string()
}

/// A canvas whose first round is over.
async fn drawn(desk: &Desk) -> String {
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart</h1>").await;
    finish(desk, &canvas).await;
    canvas
}

async fn finish(desk: &Desk, canvas: &str) -> Value {
    let payload = json!({ "canvas_id": canvas, "session_id": "s-1" });
    desk.call("canvas::rounds::finish", payload).await
}

async fn send(desk: &Desk, canvas: &str) -> Value {
    desk.call("canvas::notes::send", json!({ "canvas_id": canvas }))
        .await
}

async fn read(desk: &Desk, canvas: &str) -> Value {
    let payload = json!({ "canvas_id": canvas, "session_id": "s-1" });
    desk.call("canvas::notes::read", payload).await
}

#[tokio::test]
async fn five_notes_are_one_round() {
    let desk = desk();
    let canvas = drawn(&desk).await;
    let mut events = desk.worker.events();
    let mut ids = Vec::new();
    for n in 1..=5 {
        ids.push(note(&desk, &canvas, &format!("Note {n}")).await);
    }
    let sent = send(&desk, &canvas).await;
    assert_eq!(
        sent,
        json!({ "round": 2, "count": 5, "next": false, "reaches": true })
    );
    let mut told = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let Event::Notes { round, count, .. } = event {
            told.push((round, count));
        }
    }
    assert_eq!(told, [(2, 5)]);

    let taken = read(&desk, &canvas).await;
    assert_eq!(taken["details"]["round"], 2);
    assert_eq!(taken["details"]["notes"].as_array().unwrap().len(), 5);
    let words = taken["content"][0]["text"].as_str().unwrap();
    assert!(
        words.contains("> Note 3") && words.contains("on cart (\"Cart\")"),
        "{words}"
    );
    let seen = desk.get(&canvas).await;
    assert_eq!(seen["drawing"]["notes"][0]["state"], "doing");
    assert_eq!(seen["drawing"]["notes"][1]["state"], "waiting");

    // One answer that is wrong leaves none of them said.
    let one = json!({ "note": ids[0], "text": "Done" });
    let bad = json!({ "canvas_id": canvas, "session_id": "s-1", "answers": [one, { "note": "n-99", "text": "x" }] });
    desk.refused("canvas::notes::answer", bad).await;
    let open = desk.get(&canvas).await;
    assert_eq!(open["drawing"]["notes"][0]["answer"], Value::Null);

    let four = ids[..4]
        .iter()
        .map(|id| json!({ "note": id, "text": "Done" }));
    let answers =
        json!({ "canvas_id": canvas, "session_id": "s-1", "answers": four.collect::<Vec<_>>() });
    let left = desk.call("canvas::notes::answer", answers).await;
    assert_eq!(left["left"], json!([ids[4]]));
    let payload = json!({ "canvas_id": canvas, "session_id": "s-1" });
    let refused = desk.refused("canvas::rounds::finish", payload).await;
    assert_eq!(refused.code, codes::UNANSWERED);
    assert!(refused.message.contains("Note 5"), "{refused}");
    let done = finish(&desk, &canvas).await;
    assert_eq!(done["unanswered"][0]["note"], json!(ids[4]));
    let list = json!({ "canvas_id": canvas, "round": 2 });
    let notes = desk.call("canvas::notes::list", list).await;
    assert_eq!(notes["notes"][3]["state"], "done");
    assert_eq!(notes["notes"][4]["state"], "not_answered");
}

#[tokio::test]
async fn notes_sent_while_it_draws_are_the_next_round() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart</h1>").await;
    note(&desk, &canvas, "Larger").await;
    let sent = send(&desk, &canvas).await;
    assert_eq!((&sent["round"], &sent["next"]), (&json!(2), &json!(true)));
    note(&desk, &canvas, "And blue").await;
    assert_eq!(send(&desk, &canvas).await["count"], 2, "they go together");
    let ended = finish(&desk, &canvas).await;
    assert_eq!(ended["next"], json!({ "round": 2, "notes": 2 }));
    assert_eq!(read(&desk, &canvas).await["details"]["round"], 2);
}

#[tokio::test]
async fn a_question_is_answered_with_a_note() {
    let desk = desk();
    let canvas = drawn(&desk).await;
    let first = note(&desk, &canvas, "Make it clearer").await;
    send(&desk, &canvas).await;
    read(&desk, &canvas).await;
    let asks = json!({ "note": first, "text": "The total is larger", "question": "The price or the button?" });
    let payload = json!({ "canvas_id": canvas, "session_id": "s-1", "answers": [asks] });
    let answered = desk.call("canvas::notes::answer", payload).await;
    assert_eq!(answered["left"], json!([]));
    let next = answered["next"].as_str().unwrap();
    assert!(next.contains("canvas::rounds::finish"), "{next}");
    let end = json!({ "canvas_id": canvas, "session_id": "s-1", "title": "A clearer cart" });
    assert_eq!(
        desk.call("canvas::rounds::finish", end).await["title"],
        "A clearer cart"
    );
    let of = json!({ "canvas_id": canvas, "round": 2 });
    let notes = desk.call("canvas::notes::list", of).await;
    assert_eq!(
        notes["notes"][0]["state"], "asked",
        "it is the person's turn"
    );
    assert_eq!(notes["notes"][0]["answer"]["text"], "The total is larger");
    let row = desk.call("canvas::list", json!({})).await["canvases"][0].clone();
    assert_eq!(row["news"]["questions"], 1);
    let reply = json!({ "canvas_id": canvas, "words": "The price", "reply_to": first });
    desk.call("canvas::notes::add", reply).await;
    send(&desk, &canvas).await;
    let taken = read(&desk, &canvas).await;
    let note = &taken["details"]["notes"][0];
    assert_eq!(note["answers"], "The price or the button?");
    assert_eq!(note["board"], "cart");
}

#[tokio::test]
async fn an_agent_outside_waits_for_them() {
    let desk = desk();
    let canvas = drawn(&desk).await;
    let wait = json!({ "canvas_id": canvas, "timeout_ms": 20 });
    assert_eq!(desk.call("canvas::notes::wait", wait).await["came"], false);
    let wait = json!({ "canvas_id": canvas, "timeout_ms": 20_000 });
    let begun = std::time::Instant::now();
    let (came, _) = tokio::join!(desk.call("canvas::notes::wait", wait.clone()), async {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        note(&desk, &canvas, "Larger").await;
        send(&desk, &canvas).await;
    });
    assert_eq!((&came["came"], &came["round"]), (&json!(true), &json!(2)));
    assert!(begun.elapsed().as_secs() < 10);
    // One that comes late still hears.
    assert_eq!(desk.call("canvas::notes::wait", wait).await["came"], true);
}

#[tokio::test]
async fn a_conversation_that_cant_be_reached_says_why() {
    let desk = desk();
    let made = json!({ "title": "A", "session_id": "s-closed" });
    let made = desk.call("canvas::create", made).await;
    assert_eq!(made["notes"]["reach_you"], false);
    assert!(
        made["notes"]["why_not"]
            .as_str()
            .unwrap()
            .contains("isn't open")
    );
    let canvas = made["canvas_id"].as_str().unwrap();
    let payload = json!({ "canvas_id": canvas, "words": "Hello" });
    desk.call("canvas::notes::add", payload).await;
    let sent = send(&desk, canvas).await;
    assert_eq!(sent["reaches"], false);
    assert!(sent["why_not"].is_string());
}

#[tokio::test]
async fn what_was_agreed_goes_with_the_notes() {
    let desk = desk();
    let canvas = drawn(&desk).await;
    let add = json!({ "canvas_id": canvas, "add": ["Prices are in euros"], "session_id": "s-1" });
    desk.call("canvas::agreed::write", add).await;
    note(&desk, &canvas, "Larger").await;
    send(&desk, &canvas).await;
    let taken = read(&desk, &canvas).await;
    let agreed = taken["details"]["agreed"].to_string();
    assert!(agreed.contains("Prices are in euros"), "{agreed}");
    assert_eq!(desk.get(&canvas).await["agreed"], 1);
    let change = |change: Value| json!({ "canvas_id": canvas, "remove": change, "add": ["Prices in R$, but in the list"] });
    let wrong = desk
        .refused("canvas::agreed::write", change(json!(["Prices"])))
        .await;
    assert_eq!(wrong.code, codes::NOT_FOUND);
    let gone = change(json!(["Prices are in euros"]));
    let left = desk.call("canvas::agreed::write", gone).await;
    assert_eq!(left["lines"], json!(["Prices in R$, but in the list"]));
}
