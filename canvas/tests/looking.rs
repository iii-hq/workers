//! Seeing the screens: pictures, what is measured of them, and the places
//! notes point at.

mod support;

use iii_canvas::error::{codes, refuse};
use serde_json::{Value, json};
use support::{Desk, desk, png};

fn drawings(desk: &Desk) -> usize {
    desk.around.drawn.lock().unwrap().len()
}

fn pictures(answer: &Value) -> Vec<&Value> {
    let blocks = answer["content"].as_array().unwrap().iter();
    blocks.filter(|block| block["type"] == "image").collect()
}

fn words(answer: &Value) -> String {
    let blocks = answer["content"].as_array().unwrap().iter();
    let words = blocks.filter_map(|block| block["text"].as_str());
    words.collect::<Vec<_>>().join("\n")
}

#[tokio::test]
async fn one_drawing_is_the_picture_and_what_is_wrong_with_it() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let small = json!({
        "what": "small_text", "detail": "\"Total\" is 9 points: 11 is the least",
        "selector": "p.total", "place": { "x": 20, "y": 40, "w": 60, "h": 12 },
    });
    desk.around.found.lock().unwrap().push(small.clone());
    desk.draw(&canvas, "cart", "<a href=gone.html>x</a>").await;
    let ask = json!({ "canvas_id": canvas });
    let looked = desk.call("canvas::look", ask.clone()).await;
    // Whoever isn't the harness's gets the picture as a file, and not its bytes.
    assert!(pictures(&looked).is_empty());
    let path = looked["details"]["boards"][0]["path"].as_str().unwrap();
    assert!(words(&looked).contains(&format!("\nPicture: {path}")));
    let findings = &looked["details"]["boards"][0]["findings"];
    assert_eq!(
        (&findings[0]["selector"], &findings[1]["what"]),
        (&json!("p.total"), &json!("dead_link"))
    );
    let said = words(&looked);
    assert!(said.contains("11 is the least [p.total]"), "{said}");
    assert_eq!(drawings(&desk), 1);

    // Once is enough, until the screen changes.
    let checked = desk.call("canvas::check", ask.clone()).await;
    assert_eq!(checked["measured"], true);
    assert_eq!(&checked["boards"][0]["findings"], findings);
    desk.call("canvas::look", ask.clone()).await;
    desk.fetch(&desk.get(&canvas).await["boards"][0]["files"][1])
        .await
        .unwrap();
    assert_eq!(drawings(&desk), 2, "the small picture is another one");
    desk.around.found.lock().unwrap().clear();
    desk.draw(&canvas, "cart", "<p>x").await;
    let checked = desk.call("canvas::check", ask).await;
    assert_eq!(checked["boards"][0]["findings"], json!([]));
}

#[tokio::test]
async fn a_page_that_cant_be_measured_has_its_picture_all_the_same() {
    let desk = desk();
    let canvas = desk.canvas().await;
    *desk.around.unmeasured.lock().unwrap() = Some("odd");
    desk.draw(&canvas, "cart", "<p>fine").await;
    desk.draw(&canvas, "pay", "<p>odd<a href=gone.html>x</a>")
        .await;
    let ask = json!({ "canvas_id": canvas });
    let mut inside = ask.clone();
    inside["bytes"] = json!(true);
    let looked = desk.call("canvas::look", inside).await;
    assert_eq!(pictures(&looked).len(), 2);
    let cant_tell = |board: usize| looked["details"]["boards"][board]["cant_tell"].to_string();
    assert_eq!(cant_tell(0), "null");
    assert!(cant_tell(1).contains("doesn't let itself be measured"));
    let checked = desk.call("canvas::check", ask).await;
    assert_eq!(checked["measured"], false);
    assert_eq!(checked["boards"][0]["why_not"], Value::Null);
    assert!(checked["boards"][1]["why_not"].is_string());
    assert_eq!(checked["boards"][1]["findings"][0]["what"], "dead_link");
}

#[tokio::test]
async fn a_page_that_never_ends_is_tried_once() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "loop", "<script>while(true){}</script>")
        .await;
    let set = |refusal| *desk.around.no_browser.lock().unwrap() = refusal;
    let ask = json!({ "canvas_id": canvas, "boards": ["loop"] });
    set(Some(refuse(
        codes::UNSUPPORTED,
        "the browser can't draw this page (timeout)",
    )));
    let first = desk.refused("canvas::look", ask.clone()).await;
    set(None);
    assert_eq!(desk.refused("canvas::look", ask.clone()).await, first);
    assert_eq!(drawings(&desk), 0);
    // Changed, it is another page. And a browser that is away isn't its fault.
    set(Some(refuse(codes::OFFLINE, "away")));
    desk.draw(&canvas, "loop", "<p>Better</p>").await;
    desk.refused("canvas::look", ask.clone()).await;
    set(None);
    desk.call("canvas::look", ask).await;
    assert_eq!(drawings(&desk), 1);
}

#[tokio::test]
async fn a_page_that_draws_itself_late_is_waited_for() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(
        &canvas,
        "late",
        "<div id=r></div><script>setTimeout(show, 200)</script>",
    )
    .await;
    let looked = desk
        .call("canvas::look", json!({ "canvas_id": canvas }))
        .await;
    assert_eq!(looked["details"]["boards"][0]["findings"], json!([]));
    assert_eq!(drawings(&desk), 2);
}

#[tokio::test]
async fn a_still_screen_is_looked_at_as_it_is() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("mug.png");
    std::fs::write(&path, png(780, 1_688)).unwrap();
    let still = json!({ "canvas_id": canvas, "board": "still", "path": path });
    desk.call("canvas::board::write", still).await;
    let ask = json!({ "canvas_id": canvas });
    let mut inside = ask.clone();
    inside["bytes"] = json!(true);
    let looked = desk.call("canvas::look", inside).await;
    assert_eq!(pictures(&looked).len(), 1);
    let checked = desk.call("canvas::check", ask).await;
    assert_eq!((&checked["measured"], drawings(&desk)), (&json!(true), 0));
}

#[tokio::test]
async fn an_agent_held_to_a_folder_draws_from_nothing_outside() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let disk = tempfile::tempdir().unwrap();
    let shop = disk.path().join("shop");
    std::fs::create_dir(&shop).unwrap();
    std::fs::write(shop.join("mug.png"), png(9, 9)).unwrap();
    std::fs::write(disk.path().join("other.png"), png(9, 9)).unwrap();
    *desk.around.folder.lock().unwrap() = Some(shop.clone());
    let write = |path: std::path::PathBuf, session: Option<&str>| json!({ "canvas_id": canvas, "board": "a", "path": path, "session_id": session });
    let asset = |path: std::path::PathBuf| {
        json!({ "canvas_id": canvas, "board": "a", "html": "<img src=assets/a.png>", "session_id": "s-held",
            "assets": [{ "name": "a.png", "path": path }] })
    };
    let outside = disk.path().join("other.png");
    let function = "canvas::board::write";
    desk.call(function, write(shop.join("mug.png"), Some("s-held")))
        .await;
    desk.call(function, asset(shop.join("mug.png"))).await;
    for payload in [
        write(outside.clone(), Some("s-held")),
        asset(outside.clone()),
    ] {
        let refused = desk.refused(function, payload).await;
        assert_eq!(refused.code, codes::FORBIDDEN);
        assert!(
            refused
                .message
                .contains("the folder this conversation is held to"),
            "{refused}"
        );
    }
    // The person reads all of it anyway.
    desk.call(function, write(outside.clone(), None)).await;

    // One that is held to nothing, or that nobody knows, takes what is the
    // canvas's own, and is told of the two ways on.
    let own = desk.worker.store.folder_of(&canvas).join("assets/a.png");
    let of = |mut ask: Value, session: &str| {
        ask["session_id"] = json!(session);
        ask
    };
    for session in ["s-1", "s-nobody"] {
        desk.call(function, write(own.clone(), Some(session))).await;
        desk.call(function, of(asset(own.clone()), session)).await;
        for payload in [
            write(outside.clone(), Some(session)),
            of(asset(outside.clone()), session),
        ] {
            let refused = desk.refused(function, payload).await;
            assert_eq!(refused.code, codes::FORBIDDEN);
            for way in [
                "Send the bytes",
                "in `boards/` or `assets/`",
                "Nothing was written",
            ] {
                assert!(refused.message.contains(way), "{refused}");
            }
        }
    }

    // What it takes out goes in the folder too.
    let shop = shop.canonicalize().unwrap();
    let export = |to: std::path::PathBuf, session: Option<&str>| json!({ "canvas_id": canvas, "as": "html", "to": to, "session_id": session });
    let function = "canvas::export";
    desk.call(function, export(shop.join("screens"), Some("s-held")))
        .await;
    let away = shop.parent().unwrap().join("away");
    let refused = desk
        .refused(function, export(away.clone(), Some("s-held")))
        .await;
    assert_eq!(refused.code, codes::FORBIDDEN);
    assert!(!away.exists());
    desk.call(function, export(away, None)).await;
}

// ---- the places of the notes ----

async fn noted(desk: &Desk, notes: &[Value]) -> String {
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart</h1>").await;
    desk.draw(&canvas, "pay", "<h1>Pay</h1>").await;
    let done = json!({ "canvas_id": canvas, "session_id": "s-1" });
    desk.call("canvas::rounds::finish", done).await;
    for note in notes {
        let mut payload = note.clone();
        payload["canvas_id"] = json!(canvas);
        desk.call("canvas::notes::add", payload).await;
    }
    desk.call("canvas::notes::send", json!({ "canvas_id": canvas }))
        .await;
    canvas
}

async fn read(desk: &Desk, canvas: &str) -> Value {
    let payload = json!({ "canvas_id": canvas, "session_id": "s-1" });
    desk.call("canvas::notes::read", payload).await
}

/// As an agent of the harness gets them.
async fn read_inside(desk: &Desk, canvas: &str) -> Value {
    let payload = json!({ "canvas_id": canvas, "session_id": "s-1", "bytes": true });
    desk.call("canvas::notes::read", payload).await
}

#[tokio::test]
async fn each_note_comes_with_the_place_it_points_at() {
    let desk = desk();
    let canvas = noted(
        &desk,
        &[
            json!({ "board": "cart", "x": 0.5, "y": 0.75, "words": "Larger" }),
            json!({ "board": "cart", "x": 0.1, "y": 0.1, "words": "Blue" }),
            json!({ "board": "pay", "words": "Too much on it" }),
            json!({ "board": "pay", "words": "And slow" }),
            json!({ "words": "Prices in euros" }),
        ],
    )
    .await;
    let taken = read_inside(&desk, &canvas).await;
    let notes = &taken["details"]["notes"];
    assert_eq!(notes[0]["under"]["selector"], "#at-195.0-633.0");
    assert_eq!(notes[1]["under"]["selector"], "#at-39.0-84.4");
    assert_eq!(notes[2]["under"], Value::Null);
    assert_eq!(pictures(&taken).len(), 3, "a whole screen is shown once");
    assert_eq!(
        drawings(&desk),
        2,
        "a screen is drawn once for all its notes"
    );
    let said = words(&taken);
    assert!(
        said.contains("Under the point: #at-195.0-633.0\n> <b>Pay</b>"),
        "{said}"
    );
    assert!(
        said.contains("Note 2, on cart: it points at the pink ring."),
        "{said}"
    );
}

/// The answer is text only: a terminal has no use for a megabyte of letters.
#[tokio::test]
async fn whoever_calls_from_outside_gets_each_picture_as_a_file() {
    let desk = desk();
    let canvas = noted(
        &desk,
        &[
            json!({ "board": "cart", "x": 0.5, "y": 0.75, "words": "Larger" }),
            json!({ "board": "pay", "words": "Too much on it" }),
            json!({ "words": "Prices in euros" }),
        ],
    )
    .await;
    let taken = read(&desk, &canvas).await;
    assert!(pictures(&taken).is_empty());
    let notes = &taken["details"]["notes"];
    let said = words(&taken);
    let mut paths = Vec::new();
    for note in [&notes[0], &notes[1]] {
        let path = note["picture"].as_str().unwrap();
        assert!(said.contains(path), "{path} isn't in {said}");
        assert_eq!(&std::fs::read(path).unwrap()[..4], b"\x89PNG");
        paths.push(path.to_string());
    }
    assert_ne!(paths[0], paths[1]);
    assert_eq!(notes[2]["picture"], Value::Null);
    assert!(taken.to_string().len() < 8_000);
    // Read again, it is the same file.
    let again = read(&desk, &canvas).await;
    assert_eq!(again["details"]["notes"][0]["picture"], json!(paths[0]));
}

#[tokio::test]
async fn notes_never_wait_for_pictures() {
    let desk = desk();
    let note = json!({ "board": "cart", "x": 0.5, "y": 0.5, "words": "Larger" });
    let canvas = noted(&desk, &[note]).await;
    *desk.around.no_browser.lock().unwrap() =
        Some(refuse(codes::OFFLINE, "chromium_missing: install Chrome"));
    let taken = read(&desk, &canvas).await;
    assert_eq!(taken["details"]["notes"][0]["words"], "Larger");
    assert!(pictures(&taken).is_empty());
    let said = words(&taken);
    assert!(
        said.contains("Note 1: no picture of cart: chromium_missing"),
        "{said}"
    );
}

#[tokio::test]
async fn a_model_isnt_given_more_pictures_than_it_reads() {
    let desk = desk();
    let notes: Vec<Value> = (0..15)
        .map(|n| json!({ "board": "cart", "x": 0.5, "y": f64::from(n) / 15.0, "words": format!("{n}") }))
        .collect();
    let canvas = noted(&desk, &notes).await;
    let taken = read_inside(&desk, &canvas).await;
    assert_eq!(pictures(&taken).len(), 12);
    assert!(taken["details"]["notes"][14]["under"].is_object());
    assert!(words(&taken).contains("Note 15: no picture here"));
}

/// What an agent reads of a list is short; what a screen gets isn't.
#[tokio::test]
async fn an_agent_gets_a_short_list() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<p>Cart").await;
    let list = |ask: serde_json::Value| desk.call("canvas::list", ask);
    let screen = list(json!({})).await["canvases"][0].clone();
    assert_eq!(screen["boards"].as_array().unwrap().len(), 1);
    assert_eq!(screen["open"]["status"], "drawing");
    let agent = list(json!({ "session_id": "s-1", "text": "check" })).await;
    let row = agent["canvases"][0].clone();
    assert_eq!(
        (&row["title"], &row["board_count"]),
        (&json!("Checkout"), &json!(1))
    );
    assert_eq!(row["agent"]["title"], "The checkout");
    assert_eq!(row["boards"], json!([]));
    assert_eq!((row.get("open"), row.get("last")), (None, None));
    // Each may ask for the other.
    let whole = list(json!({ "session_id": "s-1", "brief": false })).await;
    assert_eq!(whole["canvases"][0], screen);
    let short = list(json!({ "brief": true })).await;
    assert_eq!(short["canvases"][0], row);
}
