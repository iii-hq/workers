//! A disk that takes nothing more, and files somebody spoiled.
#![cfg(unix)]

mod support;

use std::os::unix::fs::PermissionsExt;

use iii_canvas::error::codes;
use serde_json::{Value, json};
use support::{Desk, desk};

/// Nothing can be made in these folders of a canvas any more, or it can again.
fn full(desk: &Desk, canvas: &str, folders: &[&str], full: bool) {
    let of = |folder: &&str| desk.worker.store.folder_of(canvas).join(folder);
    let folders: Vec<_> = folders.iter().map(of).collect();
    for folder in folders.iter().filter(|_| full) {
        std::fs::create_dir_all(folder).unwrap();
    }
    for path in folders {
        let mode = std::fs::Permissions::from_mode(if full { 0o555 } else { 0o755 });
        std::fs::set_permissions(path, mode).unwrap();
    }
}

#[tokio::test]
async fn a_full_disk_still_shows_what_is_there() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart</h1>").await;
    let all = ["", "boards", "rounds", "objects", "shots", "assets"];
    full(&desk, &canvas, &all, true);
    // Something to write: a screen's own file changed.
    let page = desk
        .worker
        .store
        .folder_of(&canvas)
        .join("boards/cart.html");
    std::fs::write(&page, "<h1>Cart, larger</h1>").unwrap();

    let ask = json!({ "canvas_id": canvas });
    let told = |answer: &Value| {
        let told = answer["disk_trouble"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert!(told.contains("can't write to its disk"), "{answer}");
    };
    let seen = desk.get(&canvas).await;
    assert_eq!(seen["boards"][0]["state"], "ready");
    told(&seen);
    let list = desk.call("canvas::list", json!({})).await;
    told(&list["canvases"][0]);
    told(&desk.call("canvas::rounds::list", ask.clone()).await);
    let round = json!({ "canvas_id": canvas, "round": 1 });
    told(&desk.call("canvas::rounds::get", round).await);
    // The picture is made, and is in the answer: it has no file to be in.
    let looked = desk.call("canvas::look", ask.clone()).await;
    told(&looked["details"]);
    let blocks = looked["content"].as_array().unwrap();
    assert!(blocks.iter().any(|block| block["type"] == "image"));
    assert_eq!(looked["details"]["boards"][0]["path"], Value::Null);
    desk.fetch(&seen["boards"][0]["files"][0]).await.unwrap();

    let draw = json!({ "canvas_id": canvas, "board": "pay", "html": "<h1>Pay</h1>" });
    let refused = desk.refused("canvas::board::write", draw).await;
    assert_eq!(refused.code, codes::DISK);
    assert!(refused.message.contains("Nothing was kept"), "{refused}");
    assert!(!page.with_file_name("pay.html").exists());

    full(&desk, &canvas, &all, false);
    let seen = desk.get(&canvas).await;
    assert_eq!(seen["disk_trouble"], Value::Null);
    let read = json!({ "canvas_id": canvas, "board": "cart" });
    let read = desk.call("canvas::board::read", read).await;
    assert!(read.to_string().contains("Cart, larger"));
}

#[tokio::test]
async fn what_cant_be_read_is_named() {
    let desk = desk();
    let canvas = desk.canvas().await;
    for page in ["<p>1", "<p>2"] {
        desk.draw(&canvas, "cart", page).await;
        let done = json!({ "canvas_id": canvas, "session_id": "s-1" });
        desk.call("canvas::rounds::finish", done).await;
    }
    let folder = desk.worker.store.folder_of(&canvas);
    std::fs::write(folder.join("rounds/001.json"), "{\"n\":").unwrap();
    let rounds = desk
        .call("canvas::rounds::list", json!({ "canvas_id": canvas }))
        .await;
    assert_eq!(rounds["rounds"].as_array().unwrap().len(), 1);
    let lost = &rounds["unreadable"][0];
    assert_eq!(lost["round"], 1);
    assert!(lost["file"].as_str().unwrap().ends_with("/rounds/001.json"));
    assert!(lost["why"].as_str().unwrap().contains("can't be read"));

    let other = desk.canvas().await;
    let broken = desk.worker.store.folder_of(&other).join("canvas.json");
    std::fs::write(broken, "{").unwrap();
    let list = desk.call("canvas::list", json!({})).await;
    assert_eq!(list["canvases"].as_array().unwrap().len(), 1);
    assert_eq!(list["unreadable"][0]["canvas_id"], json!(other));
    assert!(list["unreadable"][0]["why"].is_string());
}
