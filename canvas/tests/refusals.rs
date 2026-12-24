//! What a call that can't be done says: what is wrong, and what to do next.

mod support;

use iii_canvas::error::codes;
use serde_json::{Value, json};
use support::desk;

#[tokio::test]
async fn each_refusal_says_the_next_step() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<p>1").await;
    desk.call("canvas::rounds::finish", json!({ "canvas_id": canvas }))
        .await;
    let draft = json!({ "canvas_id": canvas, "board": "cart", "words": "Bigger" });
    let draft = desk.call("canvas::notes::add", draft).await;
    let draft = draft["note"]["id"].as_str().unwrap().to_string();
    let answer = |note: &str| json!({ "answers": [{ "note": note, "text": "Done" }] });
    let cases: Vec<(&str, Value, &str, &str)> = vec![
        (
            "canvas::get",
            json!({ "canvas_id": "no-such-1234" }),
            codes::NOT_FOUND,
            "canvas::list",
        ),
        (
            "canvas::notes::answer",
            answer("nope"),
            codes::NOT_FOUND,
            "canvas::notes::read",
        ),
        (
            "canvas::notes::answer",
            answer(&draft),
            codes::NOT_FOUND,
            "it comes when they do",
        ),
        (
            "canvas::hand",
            json!({ "to": { "session_id": "s-gone" } }),
            codes::NOT_FOUND,
            "canvas::agents",
        ),
        (
            "canvas::rounds::bring-back",
            json!({ "round": -1 }),
            codes::BAD_REQUEST,
            "a whole number, 0 or more",
        ),
        (
            "canvas::rounds::bring-back",
            json!({ "round": 9 }),
            codes::NOT_FOUND,
            "canvas::rounds::list",
        ),
        (
            "canvas::rounds::bring-back",
            json!({ "round": 1, "boards": ["carts"] }),
            codes::NOT_FOUND,
            "It has cart",
        ),
        (
            "canvas::plan",
            json!({}),
            codes::BAD_REQUEST,
            "(The screens you will draw or change now, in the order you will)",
        ),
        (
            "canvas::plan",
            json!({ "board": [] }),
            codes::BAD_REQUEST,
            "expected",
        ),
        (
            "canvas::board::read",
            json!({ "board": "carts" }),
            codes::NOT_FOUND,
            "There are cart",
        ),
        (
            "canvas::notes::read",
            json!({}),
            codes::NOT_FOUND,
            "there is nothing to do about it",
        ),
    ];
    for (function, mut ask, code, says) in cases {
        if ask.get("canvas_id").is_none() {
            ask["canvas_id"] = json!(canvas);
        }
        let refused = desk.try_call(function, ask.clone()).await.unwrap_err();
        assert_eq!(refused.code, code, "{function} {ask}: {refused}");
        assert!(
            refused.message.contains(says),
            "{function} {ask}: {refused}"
        );
    }
}
