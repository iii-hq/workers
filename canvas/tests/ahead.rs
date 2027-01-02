//! Pictures that are there before anybody asks for them.

mod support;

use std::sync::Arc;
use std::time::Duration;

use iii_canvas::ahead::Ahead;
use iii_canvas::error::{codes, refuse};
use iii_canvas::folder::{Event, What};
use serde_json::{Value, json};
use support::{Desk, desk};
use tokio::sync::Semaphore;

fn event(canvas: &str, what: What) -> Event {
    Event::Changed {
        canvas_id: canvas.to_string(),
        round: None,
        what,
    }
}

/// How wide each picture was that the browser drew, the first one first.
fn widths(desk: &Desk) -> Vec<u32> {
    let drawn = desk.around.drawn.lock().unwrap();
    let width = |page: &iii_canvas::pictures::Render| {
        (page.scale.unwrap_or(1.0) * f64::from(page.width)).round() as u32
    };
    drawn.iter().map(width).collect()
}

async fn finish(desk: &Desk, canvas: &str) -> Value {
    let ask = json!({ "canvas_id": canvas, "session_id": "s-1" });
    desk.call("canvas::rounds::finish", ask).await
}

async fn two_screens(desk: &Desk) -> String {
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<p>Cart").await;
    desk.draw(&canvas, "pay", "<p>Pay").await;
    canvas
}

#[tokio::test]
async fn when_a_round_ends_its_pictures_are_made() {
    let desk = desk();
    let ahead = Ahead::new(desk.worker.clone());
    let canvas = two_screens(&desk).await;
    // While it goes on they may change at any moment.
    ahead.hear(&event(&canvas, What::Round));
    ahead.catch_up().await;
    assert!(widths(&desk).is_empty());

    finish(&desk, &canvas).await;
    ahead.hear(&event(&canvas, What::Round));
    ahead.catch_up().await;
    // The small one of each first: the table shows it.
    let made = widths(&desk);
    let each = made.len() / 2;
    assert!(each >= 2 && made.len() == each * 2, "{made:?}");
    assert_eq!(made[0], made[1]);
    assert!(made[2] > made[1], "{made:?}");

    // They are there when the browser isn't.
    let missing = refuse(codes::OFFLINE, "chromium_missing: install Chrome");
    *desk.around.no_browser.lock().unwrap() = Some(missing);
    let seen = desk.get(&canvas).await;
    for board in seen["boards"].as_array().unwrap() {
        for file in board["files"].as_array().unwrap() {
            assert!(!desk.fetch(file).await.unwrap().0.is_empty());
        }
    }
    // And none is made twice.
    ahead.hear(&event(&canvas, What::Round));
    ahead.catch_up().await;
    assert_eq!(widths(&desk).len(), made.len());
}

#[tokio::test]
async fn they_wait_for_a_browser() {
    let desk = desk();
    let ahead = Ahead::new(desk.worker.clone());
    let canvas = two_screens(&desk).await;
    finish(&desk, &canvas).await;
    let other = desk.canvas().await;
    let missing = refuse(codes::OFFLINE, "chromium_missing: install Chrome");
    *desk.around.no_browser.lock().unwrap() = Some(missing);
    ahead.hear(&event(&canvas, What::Round));
    ahead.catch_up().await;
    *desk.around.no_browser.lock().unwrap() = None;
    // Every canvas hears that it came, and only this one lacks any.
    for id in [&canvas, &other] {
        ahead.hear(&event(id, What::Pictures));
    }
    ahead.catch_up().await;
    assert!(widths(&desk).len() >= 4);
}

/// One at a time, and none begins while somebody waits for another.
#[tokio::test]
async fn whoever_asks_goes_first() {
    let desk = Arc::new(desk());
    let canvas = two_screens(&desk).await;
    finish(&desk, &canvas).await;
    let permits = Arc::new(Semaphore::new(0));
    *desk.around.permits.lock().unwrap() = Some(permits.clone());
    // A person waits for the large one of the first screen.
    let files = desk.get(&canvas).await["boards"][0]["files"].clone();
    let large = files.as_array().unwrap().last().unwrap().clone();
    let (person, its) = (desk.clone(), large.clone());
    let person = tokio::spawn(async move { person.fetch(&its).await.unwrap() });
    tokio::time::sleep(Duration::from_millis(100)).await;

    let ahead = Arc::new(Ahead::new(desk.worker.clone()));
    ahead.hear(&event(&canvas, What::Round));
    let quiet = ahead.clone();
    let quiet = tokio::spawn(async move { quiet.catch_up().await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(permits.available_permits(), 0);
    permits.add_permits(1);
    person.await.unwrap();
    let first = widths(&desk);
    assert_eq!(json!(first), json!([large["w"]]), "only what was asked for");
    permits.add_permits(1);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(widths(&desk).len(), 2, "one at a time");
    permits.add_permits(20);
    quiet.await.unwrap();
    let all = files.as_array().unwrap().len() * 2;
    assert_eq!(widths(&desk).len(), all, "and each one once");
}

/// The end of a round names what changed after the last look.
#[tokio::test]
async fn a_round_that_ends_says_what_nobody_looked_at() {
    let desk = desk();
    let canvas = two_screens(&desk).await;
    let look = |boards: Value| json!({ "canvas_id": canvas, "boards": boards });
    desk.call("canvas::look", look(json!([]))).await;
    desk.draw(&canvas, "pay", "<p>Pay now").await;
    let ended = finish(&desk, &canvas).await;
    assert_eq!(ended["not_looked_at"], json!(["pay"]));
    // `check` shows nothing.
    desk.call("canvas::check", look(json!([]))).await;
    assert_eq!(
        finish(&desk, &canvas).await["not_looked_at"],
        json!(["pay"])
    );
    desk.call("canvas::look", look(json!(["pay"]))).await;
    let again = finish(&desk, &canvas).await;
    assert_eq!(again["already"], true);
    assert_eq!(again.get("not_looked_at"), None);

    // One nobody touched in the round isn't its matter, nor is one nobody can
    // see.
    desk.draw(&canvas, "tip", "<p>Tip").await;
    assert_eq!(
        finish(&desk, &canvas).await["not_looked_at"],
        json!(["tip"])
    );
    desk.draw(&canvas, "tip", "<p>A tip").await;
    let missing = refuse(codes::OFFLINE, "chromium_missing: install Chrome");
    *desk.around.no_browser.lock().unwrap() = Some(missing);
    let blind = json!({ "canvas_id": canvas, "boards": ["tip"] });
    desk.try_call("canvas::look", blind).await.unwrap_err();
    assert_eq!(finish(&desk, &canvas).await.get("not_looked_at"), None);
}

/// A section is called what somebody called it.
#[tokio::test]
async fn a_section_keeps_its_name() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let plan = |board: &str, section: &str| json!({ "canvas_id": canvas, "boards": [{ "board": board, "section": section }] });
    let first = desk.call("canvas::plan", plan("day", "Agenda")).await;
    assert_eq!(first["boards"][0]["section"], "Agenda");
    // The same one, however it is written.
    let second = desk.call("canvas::plan", plan("week", "AGENDA")).await;
    assert_eq!(second["boards"][0]["section"], "Agenda");
    let sections = desk.get(&canvas).await["sections"].clone();
    assert_eq!(sections.as_array().unwrap().len(), 1);
    assert_eq!(sections[0]["title"], "Agenda");
}

/// The first call may come without a conversation, and the notes find it as
/// soon as one says which it is: the answer promises no less, and no more.
#[tokio::test]
async fn a_canvas_made_by_nobody_says_how_notes_will_come() {
    let desk = desk();
    let made = desk
        .call("canvas::create", json!({ "title": "The salon" }))
        .await;
    assert_eq!(made["notes"]["reach_you"], false);
    let why = made["notes"]["why_not"].as_str().unwrap();
    assert!(
        why.starts_with("not yet") && why.contains("`session_id`"),
        "{why}"
    );
}
