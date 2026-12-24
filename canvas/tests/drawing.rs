//! An agent draws, and a person looks: from the first plan to the pictures.

mod support;

use iii_canvas::error::{codes, refuse};
use iii_canvas::folder::model::Agent;
use serde_json::{Value, json};
use support::{desk, desk_with, png};

fn ids(list: &Value, key: &str) -> Vec<String> {
    let ids = list.as_array().unwrap().iter();
    ids.map(|one| one[key].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_first_drawing_from_the_plan_to_the_end() {
    let desk = desk();
    let made = desk
        .call(
            "canvas::create",
            json!({
                "title": "Checkout in one page", "project": "Shop", "session_id": "s-1",
                "boards": [{ "board": "cart" }, { "board": "error", "section": "When it goes wrong" }],
            }),
        )
        .await;
    assert_eq!(made["notes"], json!({ "reach_you": true }));
    assert_eq!(made["round"], 1);
    let canvas = made["canvas_id"].as_str().unwrap();
    assert!(canvas.starts_with("checkout-in-one-page-"), "{canvas}");

    let seen = desk.get(canvas).await;
    assert_eq!(seen["canvas"]["agent"]["title"], "The checkout");
    assert_eq!(seen["canvas"]["agent"]["harness_name"], "Claude Code");
    assert_eq!(seen["boards"][0]["state"], "drawing");
    assert_eq!(seen["boards"][1]["state"], "planned");
    assert_eq!(seen["sections"][0]["title"], "When it goes wrong");
    assert_eq!(seen["drawing"]["round"]["title"], "First drawing");

    let written = desk
        .draw(
            canvas,
            "cart",
            "<h1>Cart</h1><a href=error.html>Pay</a><img src=https://a.test/x.png>",
        )
        .await;
    assert_eq!(written["wont_load"][0]["address"], "https://a.test/x.png");
    let on_disk = written["file"].as_str().unwrap();
    assert!(on_disk.ends_with("/boards/cart.html") && std::path::Path::new(on_disk).is_file());

    let seen = desk.get(canvas).await;
    let cart = &seen["boards"][0];
    assert_eq!(cart["state"], "ready");
    assert_eq!(
        cart["links"],
        json!([{ "href": "error.html", "board": "error" }])
    );
    let widths: Vec<_> = cart["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| &file["w"])
        .collect();
    assert_eq!(widths, [320, 780]);
    let (page, mime) = desk.fetch(&cart["page"]).await.unwrap();
    assert_eq!(mime, "text/html");
    let page = String::from_utf8(page).unwrap();
    assert!(page.contains("<h1>Cart</h1>"), "{page}");
    let (picture, mime) = desk.fetch(&cart["files"][1]).await.unwrap();
    assert_eq!((picture, mime.as_str()), (png(780, 1_688), "image/png"));

    let payload =
        json!({ "canvas_id": canvas, "summary": "The cart is there.", "session_id": "s-1" });
    let done = desk.call("canvas::rounds::finish", payload).await;
    assert_eq!(
        done["changed"],
        json!([{ "board": "cart", "title": "Cart", "what": "new" }])
    );
    assert_eq!(done["not_drawn"], json!(["error"]));

    let listed = desk
        .call("canvas::list", json!({ "text": "checkout" }))
        .await;
    let row = &listed["canvases"][0];
    assert_eq!(row["last"]["summary"], "The cart is there.");
    assert_eq!(row["news"], json!({ "rounds": 1, "round": 1, "boards": 1 }));
    assert_eq!(
        listed["projects"],
        json!([{ "name": "Shop", "canvases": 1 }])
    );
    let seen = json!({ "canvas_id": canvas, "seen_round": 1 });
    desk.call("canvas::update", seen).await;
    let listed = desk.call("canvas::list", json!({})).await;
    assert_eq!(listed["canvases"][0]["news"], Value::Null);
}

#[tokio::test]
async fn a_picture_is_drawn_once_whoever_asks() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart").await;
    let file = desk.get(&canvas).await["boards"][0]["files"][0].clone();
    let all = tokio::join!(desk.fetch(&file), desk.fetch(&file), desk.fetch(&file));
    assert_eq!(all.0.unwrap(), all.1.unwrap());
    all.2.unwrap();
    assert_eq!(desk.around.drawn.lock().unwrap().len(), 1);
    // The same screen again is the same picture; another one isn't.
    desk.draw(&canvas, "cart", "<h1>Cart").await;
    assert_eq!(desk.get(&canvas).await["boards"][0]["files"][0], file);
    desk.draw(&canvas, "cart", "<h1>The cart").await;
    let new = desk.get(&canvas).await["boards"][0]["files"][0].clone();
    assert_ne!(new["key"], file["key"]);
    desk.fetch(&new).await.unwrap();
    assert_eq!(desk.around.drawn.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn no_browser_takes_only_the_pictures() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart").await;
    let cart = desk.get(&canvas).await["boards"][0].clone();
    let missing = refuse(codes::OFFLINE, "chromium_missing: install Chrome");
    *desk.around.no_browser.lock().unwrap() = Some(missing);
    assert_eq!(
        desk.fetch(&cart["files"][0]).await.unwrap_err().code,
        codes::UNSUPPORTED
    );
    desk.fetch(&cart["page"]).await.unwrap();
    let seen = desk.get(&canvas).await;
    assert!(seen["no_pictures"].is_object(), "{}", seen["no_pictures"]);
    let looked = desk
        .refused("canvas::look", json!({ "canvas_id": canvas }))
        .await;
    assert_eq!(looked.code, codes::OFFLINE);
    let checked = desk
        .call("canvas::check", json!({ "canvas_id": canvas }))
        .await;
    assert_eq!(checked["measured"], false);
    *desk.around.no_browser.lock().unwrap() = None;
    desk.fetch(&cart["files"][0]).await.unwrap();
    assert_eq!(desk.get(&canvas).await["no_pictures"], Value::Null);
}

#[tokio::test]
async fn looking_shows_six_screens_and_names_the_rest() {
    let desk = desk();
    let canvas = desk.canvas().await;
    for n in 1..=8 {
        desk.draw(
            &canvas,
            &format!("s{n}"),
            &format!("<h1>{n}</h1><a href=gone.html>x</a>"),
        )
        .await;
    }
    let looked = desk
        .call(
            "canvas::look",
            json!({ "canvas_id": canvas, "bytes": true }),
        )
        .await;
    let content = looked["content"].as_array().unwrap();
    let pictures = content.iter().filter(|block| block["type"] == "image");
    assert_eq!(pictures.count(), 6);
    assert!(content[0]["text"].as_str().unwrap().contains("gone.html"));
    assert_eq!(looked["details"]["more"], json!(["s7", "s8"]));
    let path = looked["details"]["boards"][0]["path"].as_str().unwrap();
    assert!(std::path::Path::new(path).is_file(), "{path}");
    let two = json!({ "canvas_id": canvas, "boards": ["s7", "s8"] });
    let looked = desk.call("canvas::look", two).await;
    assert_eq!(ids(&looked["details"]["boards"], "board"), ["s7", "s8"]);
    let none = json!({ "canvas_id": canvas, "boards": ["s9"] });
    assert_eq!(
        desk.refused("canvas::look", none).await.code,
        codes::NOT_FOUND
    );
}

#[tokio::test]
async fn the_letters_are_there_before_anybody_judges_them() {
    let page = "<link rel=stylesheet href='https://fonts.googleapis.com/css2?family=Inter'><p>Pay";
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", page).await;
    desk.call("canvas::look", json!({ "canvas_id": canvas }))
        .await;
    let html = desk.around.drawn.lock().unwrap()[0].html.clone();
    assert!(html.contains("data:font/woff2;base64,"), "{html}");

    let without = desk_with(|settings| settings.fetch_google_fonts = false);
    let canvas = without.canvas().await;
    without.draw(&canvas, "cart", page).await;
    without
        .call("canvas::look", json!({ "canvas_id": canvas }))
        .await;
    assert!(without.around.fetched.lock().unwrap().is_empty());
}

#[tokio::test]
async fn two_agents_dont_write_over_each_other() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart</h1>\n<p class=line>One mug</p>")
        .await;
    let ask = json!({ "canvas_id": canvas, "board": "cart" });
    let read = desk.call("canvas::board::read", ask).await;
    assert_eq!(read["text"], "<h1>Cart</h1>\n<p class=line>One mug</p>");
    let edit = |old: &str, new: &str, version: &Value| json!({ "canvas_id": canvas, "board": "cart", "edits": [{ "old": old, "new": new }], "version": version, "session_id": "s-1" });
    let done = desk
        .call(
            "canvas::board::edit",
            edit("One mug", "Two mugs", &read["version"]),
        )
        .await;
    assert_eq!(done["changed"], 1);
    let late = desk
        .refused("canvas::board::edit", edit("Cart", "Bag", &read["version"]))
        .await;
    assert_eq!(late.code, codes::CHANGED);
    let lost = desk
        .refused(
            "canvas::board::edit",
            edit("<p class=line>One mug</p>", "x", &done["version"]),
        )
        .await;
    assert!(
        lost.message.contains("Two mugs"),
        "it says what is there: {lost}"
    );

    // The canvas goes to another conversation, and this one doesn't know yet.
    let given = Agent {
        session_id: "s-2".to_string(),
        title: Some("The menu".to_string()),
        ..Agent::default()
    };
    let give = desk.worker.on(&canvas, |canvas| {
        canvas.tie(given);
        Ok(())
    });
    give.await.unwrap();
    let late = edit("Two mugs", "x", &done["version"]);
    let refused = desk.refused("canvas::board::edit", late).await;
    assert_eq!(refused.code, codes::NOT_YOURS);
    assert!(refused.message.contains("The menu"), "{refused}");
}

#[tokio::test]
async fn what_isnt_a_canvas_is_refused_in_plain_words() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<p>x").await;
    for id in [
        "",
        "..",
        "../canvas",
        "a/b",
        "checkout/",
        "nothing",
        "CHECKOUT",
        "a\u{0}b",
    ] {
        let refused = desk
            .refused("canvas::get", json!({ "canvas_id": id }))
            .await;
        assert_eq!(refused.code, codes::NOT_FOUND, "{id:?}");
    }
    for board in ["../x", "a/b", "", "..", "con.html", "Ação"] {
        let payload = json!({ "canvas_id": canvas, "board": board, "html": "<p>x" });
        desk.refused("canvas::board::write", payload).await;
    }
    let none = json!({ "canvas_id": canvas, "board": "a" });
    assert_eq!(
        desk.refused("canvas::board::write", none).await.code,
        codes::BAD_REQUEST
    );
    let both = json!({ "canvas_id": canvas, "board": "a", "html": "<p>", "path": "/a.html" });
    assert_eq!(
        desk.refused("canvas::board::write", both).await.code,
        codes::BAD_REQUEST
    );
    let secret = json!({ "canvas_id": canvas, "board": "a", "path": "/etc/passwd" });
    assert_eq!(
        desk.refused("canvas::board::write", secret).await.code,
        codes::UNSUPPORTED
    );
    let wide = json!({ "canvas_id": canvas, "board": "a", "html": "<p>", "w": 9_000 });
    assert!(
        desk.refused("canvas::board::write", wide)
            .await
            .message
            .contains("3840")
    );
}

#[tokio::test]
async fn the_bytes_are_only_the_canvass_own() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<p>x").await;
    let secret = desk.folder.path().join("canvas/secret.html");
    std::fs::write(secret, "<p>secret").unwrap();
    let cart = desk.get(&canvas).await["boards"][0].clone();
    let version = cart["version"].as_str().unwrap();
    for wrong in ["..", "../secret.html", "a", "0123456789abcdef", "*", ""] {
        let ask = json!({ "canvas_id": canvas, "version": wrong });
        assert_eq!(
            desk.refused("canvas::file", ask).await.code,
            codes::NOT_FOUND,
            "{wrong}"
        );
        let ask = json!({ "canvas_id": canvas, "export": wrong });
        assert_eq!(
            desk.refused("canvas::file", ask).await.code,
            codes::NOT_FOUND,
            "{wrong}"
        );
    }
    // Past the end, and as long as a number can be.
    let far =
        json!({ "canvas_id": canvas, "version": version, "offset": u64::MAX, "length": u64::MAX });
    let far = desk.call("canvas::file", far).await;
    assert_eq!(far["data"], "");
    assert!(far["size"].as_u64().unwrap() > 0);
    for width in [0, 1, 97, 5_000, u32::MAX] {
        let ask = json!({ "canvas_id": canvas, "version": version, "width": width });
        assert_eq!(
            desk.refused("canvas::file", ask).await.code,
            codes::BAD_REQUEST,
            "{width}"
        );
    }
    assert!(desk.around.drawn.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_page_too_heavy_says_so_and_stays_on_the_canvas() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let big = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        [png(9, 9), vec![0; 1_600_000]].concat(),
    );
    let payload = json!({
        "canvas_id": canvas, "board": "cart", "html": "<img src=assets/big.png>",
        "assets": [{ "name": "big.png", "data": big }],
    });
    let written = desk.call("canvas::board::write", payload).await;
    assert!(
        written["too_heavy"]
            .as_str()
            .unwrap()
            .contains("assets/big.png")
    );
    let cart = desk.get(&canvas).await["boards"][0].clone();
    assert_eq!(
        desk.fetch(&cart["page"]).await.unwrap_err().code,
        codes::TOO_BIG
    );
    desk.fetch(&cart["files"][0]).await.unwrap();
}

#[tokio::test]
async fn rounds_go_back_and_forth() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let finish = json!({ "canvas_id": canvas, "session_id": "s-1" });
    desk.draw(&canvas, "cart", "<p>one").await;
    desk.call("canvas::rounds::finish", finish.clone()).await;
    let start =
        json!({ "canvas_id": canvas, "about": "Make it two", "title": "Two", "session_id": "s-1" });
    assert_eq!(desk.call("canvas::rounds::start", start).await["round"], 2);
    desk.draw(&canvas, "cart", "<p>two").await;
    desk.draw(&canvas, "pay", "<p>pay").await;
    desk.call("canvas::rounds::finish", finish).await;

    let round = desk
        .call(
            "canvas::rounds::get",
            json!({ "canvas_id": canvas, "round": 2 }),
        )
        .await;
    assert_eq!(round["title"], "Two");
    assert_eq!(ids(&round["boards"], "board"), ["cart", "pay"]);
    assert_eq!(round["boards"][1]["before"], Value::Null);
    let (before, _) = desk
        .fetch(&round["boards"][0]["before"]["files"][0])
        .await
        .unwrap();
    assert!(!before.is_empty());
    let then = desk
        .call("canvas::get", json!({ "canvas_id": canvas, "round": 1 }))
        .await;
    assert_eq!(ids(&then["boards"], "id"), ["cart"]);
    assert_eq!(then["shown"], 1);

    let back = json!({ "canvas_id": canvas, "round": 1 });
    let back = desk.call("canvas::rounds::bring-back", back).await;
    assert_eq!(back["round"]["title"], "Back to round 1");
    let now = desk.get(&canvas).await;
    assert_eq!(ids(&now["boards"], "id"), ["cart"]);
    assert_eq!(now["boards"][0]["version"], then["boards"][0]["version"]);
    let rounds = desk
        .call(
            "canvas::rounds::list",
            json!({ "canvas_id": canvas, "limit": 2 }),
        )
        .await;
    assert_eq!(rounds["rounds"][0]["round"], 3);
    assert_eq!(rounds["more"], true);
}

#[tokio::test]
async fn words_are_found_on_the_screens_of_every_canvas() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<style>.café{}</style><p>Um Café</p>")
        .await;
    desk.draw(&canvas, "pay", "<p>Pay</p>").await;
    let found = desk.call("canvas::find", json!({ "text": "cafe" })).await;
    let on = &found["canvases"][0]["boards"][0];
    assert_eq!((&on["w"], &on["h"]), (&json!(390), &json!(844)), "{on}");
    assert_eq!(found["found"], 1);
    assert_eq!(found["canvases"][0]["boards"][0]["board"], "cart");
    let none = json!({ "text": "cafe", "canvas_id": "other" });
    assert_eq!(
        desk.refused("canvas::find", none).await.code,
        codes::NOT_FOUND
    );
}

#[tokio::test]
async fn deleting_lets_the_conversation_go() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.call("canvas::delete", json!({ "canvas_id": canvas }))
        .await;
    assert_eq!(*desk.around.left.lock().unwrap(), ["s-1"]);
    assert_eq!(
        desk.refused("canvas::get", json!({ "canvas_id": canvas }))
            .await
            .code,
        codes::NOT_FOUND
    );
}

#[tokio::test]
async fn times_come_with_the_clock_of_who_reads_them() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart</h1>").await;
    let done = json!({ "canvas_id": canvas, "session_id": "s-1" });
    desk.call("canvas::rounds::finish", done).await;
    let asks = [
        ("canvas::list", json!({})),
        ("canvas::get", json!({ "canvas_id": canvas })),
        ("canvas::rounds::list", json!({ "canvas_id": canvas })),
        (
            "canvas::rounds::get",
            json!({ "canvas_id": canvas, "round": 1 }),
        ),
    ];
    let made = desk.get(&canvas).await["canvas"]["created_at"]
        .as_i64()
        .unwrap();
    for (function, mut ask) in asks {
        assert_eq!(desk.call(function, ask.clone()).await["clock"], Value::Null);
        ask["viewer_timezone"] = json!("America/Sao_Paulo");
        let clock = desk.call(function, ask.clone()).await["clock"].clone();
        assert_eq!(clock["offsets"][0]["seconds"], -3 * 3_600, "{function}");
        let from = clock["offsets"][0]["from"].as_i64().unwrap();
        assert!(from - made < 60_000 && from <= clock["now"].as_i64().unwrap());
        ask["viewer_timezone"] = json!("Mars/Olympus");
        assert_eq!(desk.refused(function, ask).await.code, "INVALID_TIMEZONE");
    }
}

/// A page's own files come from the disk as pictures do: what they are is
/// told by what is in them, and not by a name.
#[tokio::test]
async fn styles_scripts_and_fonts_come_from_the_disk_too() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let folder = tempfile::Builder::new().prefix("canvas").tempdir();
    let folder = folder.unwrap();
    let put = |name: &str, bytes: &[u8]| {
        let path = folder.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        json!({ "name": name, "path": path })
    };
    let assets = [
        put("shop.css", b"h1 { color: teal }"),
        put("shop.js", b"document.title = 'Shop'"),
        put("prices.json", br#"{"bread": 4}"#),
        put(
            "logo.svg",
            b"<svg xmlns='http://www.w3.org/2000/svg'></svg>",
        ),
        put("text.woff2", b"wOF2 and the rest"),
    ];
    let page = "<link rel=stylesheet href=assets/shop.css><script src=assets/shop.js></script><h1>Shop</h1>";
    let ask = json!({ "canvas_id": canvas, "board": "shop", "html": page, "assets": assets });
    let written = desk.call("canvas::board::write", ask).await;
    assert_eq!(written["wont_load"], Value::Null);
    let kept = desk.get(&canvas).await["canvas"]["folder"].clone();
    let kept = std::path::PathBuf::from(kept.as_str().unwrap());
    assert_eq!(
        std::fs::read(kept.join("assets/shop.css")).unwrap(),
        b"h1 { color: teal }"
    );

    // One that isn't what it says: the page isn't written either.
    let key = put("fake.woff2", b"-----BEGIN PRIVATE KEY-----");
    let ask = json!({ "canvas_id": canvas, "board": "other", "html": "<p>x", "assets": [key] });
    let refused = desk.refused("canvas::board::write", ask).await;
    assert!(
        refused.message.ends_with("Nothing was written"),
        "{refused}"
    );
    assert!(!kept.join("boards/other.html").exists());
    assert!(!kept.join("assets/fake.woff2").exists());
}

#[tokio::test]
async fn a_remark_is_told_apart_from_what_is_wrong() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "list", "<h1>Classes</h1>").await;
    let remark = "the page goes on below to 1200 points: fine if you meant it";
    desk.around.remarks.lock().unwrap().push(remark.to_string());
    let ask = json!({ "canvas_id": canvas });
    let looked = desk.call("canvas::look", ask.clone()).await;
    let board = &looked["details"]["boards"][0];
    assert_eq!(board["findings"], json!([]));
    assert_eq!(board["remarks"], json!([remark]));
    let said = looked["content"][0]["text"].as_str().unwrap();
    assert!(said.contains(&format!("- no fault: {remark}")), "{said}");
    let checked = desk.call("canvas::check", ask).await;
    assert_eq!(checked["boards"][0]["remarks"], json!([remark]));
}
