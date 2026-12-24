//! What the functions the apps call say of a canvas that came.

mod engines;
mod support;

use engines::Engine;
use iii_canvas::error::codes;
use iii_canvas::folder::{Canvas, objects};
use iii_canvas::share::{Arrived, Limits, receive};
use iii_sealed_package::unseal;
use serde_json::{Value, json};
use support::desk;

/// Takes away how a round ended, as if its days were over.
fn forget(canvas: &mut Canvas, n: u32) {
    for shown in canvas.scene_after(n).unwrap().boards {
        let version = shown.version.unwrap();
        assert!(objects::remove(&canvas.dir, &version).unwrap());
    }
}

/// A round whose screens didn't come isn't one whose screens were dropped here.
#[tokio::test]
async fn a_round_that_came_without_its_look_says_so() {
    let a = Engine::new();
    let there = a.create("Checkout");
    for n in 1..=3 {
        let page = format!("<p>{n}");
        a.round(&there, &format!("Round {n}"), &[("cart", &page)]);
    }
    a.with(&there, |canvas| {
        forget(canvas, 1);
        Ok(())
    });
    let (desk, b) = (desk(), Engine::new());
    let (package, _) = a.pack(&there, &b, None);
    let package = unseal(&package[..], &b.key, a.key.public()).unwrap();
    let store = &desk.worker.store;
    let Ok(Arrived::New { canvas_id }) = receive(store, package, "Ana", Limits::default()) else {
        panic!("it is good");
    };

    let round = |n: u32| {
        let ask = json!({ "canvas_id": canvas_id, "round": n });
        desk.call("canvas::rounds::get", ask)
    };
    let state = |round: &Value| (round["dropped"].clone(), round["without_look"].clone());
    let first = round(1).await;
    assert_eq!(state(&first), (json!(true), json!(true)));
    assert_eq!(first["summary"], "Round 1 is done");
    assert_eq!(first["boards"][0]["after"]["files"], json!([]));
    assert_eq!(state(&round(2).await), (Value::Null, Value::Null));

    let back = json!({ "canvas_id": canvas_id, "round": 1 });
    let refused = desk.refused("canvas::rounds::bring-back", back).await;
    assert_eq!(refused.code, codes::DROPPED);
    assert_eq!(
        refused.message,
        "only what this version said is here, not how it looked"
    );

    // And one whose screens were here is only dropped.
    let gone = |canvas: &mut Canvas| {
        forget(canvas, 2);
        Ok(())
    };
    store.with(&canvas_id, gone).unwrap();
    assert_eq!(state(&round(2).await), (json!(true), Value::Null));
    assert_eq!(state(&round(1).await), (json!(true), json!(true)));

    // Drawn here as it was then, there is nothing to miss any more.
    desk.draw(&canvas_id, "cart", "<p>1").await;
    assert_eq!(state(&round(1).await), (Value::Null, Value::Null));
}
