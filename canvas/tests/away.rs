//! Screens that leave the canvas, the settings, and who can draw.

mod support;

use iii_canvas::error::codes;
use serde_json::{Value, json};
use support::{Desk, desk, png};

async fn two(desk: &Desk) -> String {
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart</h1><a href=pay.html>Pay</a>")
        .await;
    let picture =
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png(780, 1_688));
    let payload = json!({ "canvas_id": canvas, "board": "pay", "image": picture });
    desk.call("canvas::board::write", payload).await;
    canvas
}

#[tokio::test]
async fn files_to_fetch_are_there() {
    let desk = desk();
    let canvas = two(&desk).await;
    let pictures = desk
        .call(
            "canvas::export",
            json!({ "canvas_id": canvas, "as": "png" }),
        )
        .await;
    let files = pictures["files"].as_array().unwrap();
    assert_eq!(
        (&files[0]["name"], &files[1]["name"]),
        (&json!("cart.png"), &json!("pay.png"))
    );
    for file in files {
        let (bytes, mime) = desk.fetch(&file["file"]).await.unwrap();
        assert_eq!(
            (bytes, json!(mime)),
            (png(780, 1_688), file["mime"].clone())
        );
    }
    let pages = json!({ "canvas_id": canvas, "as": "html", "boards": ["cart"] });
    let pages = desk.call("canvas::export", pages).await;
    let (bytes, _) = desk.fetch(&pages["files"][0]["file"]).await.unwrap();
    assert!(String::from_utf8(bytes).unwrap().contains("<h1>Cart</h1>"));
    let zip = desk
        .call(
            "canvas::export",
            json!({ "canvas_id": canvas, "as": "zip" }),
        )
        .await;
    assert_eq!(zip["files"][0]["name"], "checkout.zip");
    let (bytes, mime) = desk.fetch(&zip["files"][0]["file"]).await.unwrap();
    assert!(bytes.starts_with(b"PK"));
    assert_eq!(mime, "application/zip");
}

#[tokio::test]
async fn a_repository_gets_the_folder() {
    let desk = desk();
    let canvas = two(&desk).await;
    let to = desk
        .folder
        .path()
        .canonicalize()
        .unwrap()
        .join("shop/screens");
    let ask = json!({ "canvas_id": canvas, "as": "folder" });
    assert_eq!(
        desk.refused("canvas::export", ask.clone()).await.code,
        codes::BAD_REQUEST
    );
    let mut there = ask.clone();
    there["to"] = json!(to);
    let written = desk.call("canvas::export", there.clone()).await;
    assert_eq!(written["folder"], json!(to));
    assert!(to.join("boards/cart.html").is_file() && to.join("boards/pay.png").is_file());
    std::fs::write(to.join("boards/cart.html"), "mine").unwrap();
    assert_eq!(
        desk.refused("canvas::export", there.clone()).await.code,
        codes::CHANGED
    );
    there["replace"] = json!(true);
    desk.call("canvas::export", there).await;

    // With a folder in the settings, each canvas has one of its own in it.
    let all = desk.folder.path().canonicalize().unwrap().join("all");
    desk.call("canvas::settings", json!({ "exports_folder": all }))
        .await;
    let written = desk.call("canvas::export", ask).await;
    assert_eq!(written["folder"], json!(all.join("checkout")));
    assert_eq!(desk.around.saved.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn the_canvases_themselves_are_no_place_for_an_export() {
    let desk = desk();
    let canvas = two(&desk).await;
    let inside = desk.worker.store.folder().join("other");
    let ask = json!({ "canvas_id": canvas, "as": "html", "to": inside });
    assert_eq!(
        desk.refused("canvas::export", ask).await.code,
        codes::FORBIDDEN
    );
    let empty = desk
        .call("canvas::create", json!({ "title": "Empty" }))
        .await;
    let ask = json!({ "canvas_id": empty["canvas_id"], "as": "zip" });
    assert_eq!(
        desk.refused("canvas::export", ask).await.code,
        codes::BAD_REQUEST
    );
}

#[tokio::test]
async fn settings_are_checked_before_they_are_saved() {
    let desk = desk();
    let now = desk.call("canvas::settings", json!({})).await;
    assert_eq!(now["exports_folder"], Value::Null);
    for wrong in [
        json!({ "keep_days": 0 }),
        json!({ "exports_folder": "screens" }),
    ] {
        assert_eq!(
            desk.refused("canvas::settings", wrong).await.code,
            codes::BAD_REQUEST
        );
    }
    assert!(desk.around.saved.lock().unwrap().is_empty());
    let new = desk
        .call(
            "canvas::settings",
            json!({ "fetch_google_fonts": false, "keep_days": 7 }),
        )
        .await;
    assert_eq!(
        (&new["fetch_google_fonts"], &new["keep_days"]),
        (&json!(false), &json!(7))
    );
    assert_eq!(desk.call("canvas::settings", json!({})).await, new);
    // The rest isn't written again: a person may have put it as `${VAR}`.
    let changed = json!({ "fetch_google_fonts": false, "keep_days": 7 });
    assert_eq!(*desk.around.saved.lock().unwrap(), [changed]);
}

#[tokio::test]
async fn who_can_draw() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let who = desk
        .call(
            "canvas::agents",
            json!({ "canvas_id": canvas, "text": "cafe" }),
        )
        .await;
    assert_eq!(who["now"]["session_id"], "s-1");
    assert_eq!(who["conversations"].as_array().unwrap().len(), 1);
    assert_eq!(who["conversations"][0]["title"], "Café menu");
    assert_eq!(who["harnesses"][0]["accounts"][0]["name"], "Studio");
    for to in [
        json!({}),
        json!({ "session_id": "s-2", "harness": "x" }),
        json!({ "session_id": "s-2", "model": "x" }),
    ] {
        let ask = json!({ "canvas_id": canvas, "to": to });
        assert_eq!(
            desk.refused("canvas::hand", ask).await.code,
            codes::BAD_REQUEST
        );
    }
}
