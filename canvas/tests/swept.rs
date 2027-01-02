//! Months later: what a canvas shows of its old rounds once their screens
//! went, through the functions the apps call.

mod support;

use iii_canvas::error::codes;
use serde_json::{Value, json};
use support::{Desk, desk};

const DAY: i64 = 24 * 60 * 60 * 1_000;
/// As the settings come.
const KEEP_DAYS: u32 = 90;

/// A round for each note: `sign` was drawn in the first one and never again.
async fn rounds(desk: &Desk, canvas: &str, count: usize) {
    let agent = json!({ "canvas_id": canvas, "session_id": "s-1" });
    desk.draw(canvas, "sign", "<p>never again").await;
    desk.draw(canvas, "cart", "<p>1").await;
    desk.call("canvas::rounds::finish", agent.clone()).await;
    for n in 2..=count {
        let words = format!("Larger {n}");
        let note = json!({ "canvas_id": canvas, "board": "cart", "words": words });
        let note = desk.call("canvas::notes::add", note).await["note"]["id"].clone();
        let whole = json!({ "canvas_id": canvas });
        desk.call("canvas::notes::send", whole).await;
        desk.call("canvas::notes::read", agent.clone()).await;
        desk.draw(canvas, "cart", &format!("<p>{n}")).await;
        let mut answers = agent.clone();
        answers["answers"] = json!([{ "note": note, "text": format!("It is {n} now") }]);
        desk.call("canvas::notes::answer", answers).await;
        desk.call("canvas::rounds::finish", agent.clone()).await;
    }
}

async fn round(desk: &Desk, canvas: &str, n: usize) -> Value {
    let ask = json!({ "canvas_id": canvas, "round": n });
    desk.call("canvas::rounds::get", ask).await
}

#[tokio::test]
async fn an_old_round_still_says_what_was_asked_and_answered() {
    let desk = desk();
    let canvas = desk.canvas().await;
    rounds(&desk, &canvas, 25).await;
    let list = json!({ "canvas_id": canvas });
    let listed = desk.call("canvas::rounds::list", list.clone()).await;
    let recent = round(&desk, &canvas, 3).await;

    desk.worker.store.pass(i64::from(KEEP_DAYS + 1) * DAY);
    assert!(desk.worker.store.sweep(KEEP_DAYS).unwrap() > 0);

    // The list and the words are the same; only how it looked went.
    assert_eq!(desk.call("canvas::rounds::list", list).await, listed);
    let old = round(&desk, &canvas, 3).await;
    assert_eq!(old["items"], recent["items"]);
    assert_eq!(old["items"][0]["answer"]["text"], "It is 3 now");
    assert_eq!(
        (&recent["dropped"], &old["dropped"]),
        (&Value::Null, &json!(true))
    );
    let of =
        |round: &Value, side: &str| round["boards"][0][side]["files"].as_array().unwrap().len();
    assert!(of(&recent, "after") > 0);
    assert_eq!((of(&old, "before"), of(&old, "after")), (0, 0));

    // It can't come back, nothing changes, and why is said.
    let before = desk.get(&canvas).await;
    let back = |n: usize| json!({ "canvas_id": canvas, "round": n });
    let refused = desk.refused("canvas::rounds::bring-back", back(3)).await;
    assert_eq!(refused.code, codes::DROPPED);
    assert_eq!(desk.get(&canvas).await["boards"], before["boards"]);

    // The last 20 can, however old.
    let kept = round(&desk, &canvas, 6).await;
    assert_eq!(kept["dropped"], Value::Null);
    let (bytes, _) = desk
        .fetch(&kept["boards"][0]["after"]["files"][0])
        .await
        .unwrap();
    assert!(!bytes.is_empty());
    desk.call("canvas::rounds::bring-back", back(6)).await;
    let page = |board: &str| json!({ "canvas_id": canvas, "board": board });
    let cart = desk.call("canvas::board::read", page("cart")).await;
    assert!(cart["text"].as_str().unwrap().contains("<p>6"), "{cart}");
    // What nobody touched since the first round is still drawn.
    let sign = desk.call("canvas::board::read", page("sign")).await;
    assert!(sign["text"].as_str().unwrap().contains("never again"));
    for board in desk.get(&canvas).await["boards"].as_array().unwrap() {
        desk.fetch(&board["files"][0]).await.unwrap();
    }
}
