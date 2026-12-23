//! `canvas::pictures`: whether the screens can have pictures, and the button
//! that brings what makes them.

mod support;

use std::time::Duration;

use iii_canvas::error::{codes, refuse};
use iii_canvas::folder::{Event, What};
use iii_canvas::ready::{Ready, State};
use serde_json::{Value, json};
use support::{Desk, desk};

fn is(state: State) -> Ready {
    Ready {
        state,
        ..Ready::default()
    }
}

fn says(desk: &Desk, coming: Vec<Ready>) {
    *desk.around.coming.lock().unwrap() = coming;
}

/// The canvases that heard of their pictures, one after the other.
async fn heard(events: &mut tokio::sync::broadcast::Receiver<Event>, wait: u64) -> Vec<String> {
    let mut heard = Vec::new();
    let end = tokio::time::Instant::now() + Duration::from_millis(wait);
    while let Ok(Ok(event)) = tokio::time::timeout_at(end, events.recv()).await {
        if let Event::Changed {
            canvas_id,
            what: What::Pictures,
            ..
        } = event
        {
            heard.push(canvas_id);
        }
    }
    heard.sort();
    heard
}

#[tokio::test]
async fn a_press_brings_the_browser_and_every_canvas_hears_of_it() {
    let desk = desk();
    let mut all = vec![desk.canvas().await, desk.canvas().await];
    all.sort();
    desk.draw(&all[0], "cart", "<h1>Cart").await;
    let missing = refuse(codes::OFFLINE, "chromium_missing: install Chrome");
    *desk.around.no_browser.lock().unwrap() = Some(missing);
    let file = desk.get(&all[0]).await["boards"][0]["files"][0].clone();
    desk.fetch(&file).await.unwrap_err();
    says(&desk, vec![is(State::Missing)]);
    let now = desk.call("canvas::pictures", json!({})).await;
    assert_eq!(now["state"], "missing");
    assert_eq!(*desk.around.installs.lock().unwrap(), 0, "nobody pressed");

    let mut events = desk.worker.events();
    let half = Ready {
        progress: Some(0.5),
        ..is(State::Installing)
    };
    says(
        &desk,
        vec![
            is(State::Missing),
            half.clone(),
            half.clone(),
            half,
            is(State::Ready),
        ],
    );
    let now = desk
        .call("canvas::pictures", json!({ "install": true }))
        .await;
    assert_eq!(now["state"], "installing");
    // Pressed again, by somebody else: one install, and how far it is.
    let now = desk
        .call("canvas::pictures", json!({ "install": true }))
        .await;
    assert_eq!(
        (&now["state"], &now["progress"]),
        (&json!("installing"), &json!(0.5))
    );
    assert_eq!(*desk.around.installs.lock().unwrap(), 1);

    *desk.around.no_browser.lock().unwrap() = None;
    assert_eq!(heard(&mut events, 4_000).await, all, "once each");
    assert_eq!(desk.get(&all[0]).await["no_pictures"], Value::Null);
    desk.fetch(&file).await.unwrap();
}

#[tokio::test]
async fn an_install_that_fails_says_why_and_can_be_pressed_again() {
    let desk = desk();
    let canvas = desk.canvas().await;
    let failed = Ready {
        why: Some("no space left".to_string()),
        ..is(State::Missing)
    };
    says(
        &desk,
        vec![is(State::Missing), is(State::Installing), failed],
    );
    let mut events = desk.worker.events();
    desk.call("canvas::pictures", json!({ "install": true }))
        .await;
    assert_eq!(heard(&mut events, 3_000).await, [canvas]);
    let now = desk.call("canvas::pictures", json!({})).await;
    assert_eq!(
        (&now["state"], &now["why"]),
        (&json!("missing"), &json!("no space left"))
    );
    desk.call("canvas::pictures", json!({ "install": true }))
        .await;
    assert_eq!(*desk.around.installs.lock().unwrap(), 2);
}

#[tokio::test]
async fn a_browser_that_came_by_itself_is_told_once() {
    let desk = desk();
    let canvas = desk.canvas().await;
    desk.draw(&canvas, "cart", "<h1>Cart").await;
    let missing = refuse(codes::OFFLINE, "pictures need the browser worker: add it");
    *desk.around.no_browser.lock().unwrap() = Some(missing);
    let file = desk.get(&canvas).await["boards"][0]["files"][0].clone();
    desk.fetch(&file).await.unwrap_err();
    assert!(desk.worker.pictures.wants_browser());
    let mut events = desk.worker.events();
    for _ in 0..3 {
        assert_eq!(desk.worker.readiness().await.state, State::Ready);
    }
    assert_eq!(heard(&mut events, 300).await, [canvas]);
}

#[tokio::test]
async fn where_nothing_can_be_installed_a_press_does_nothing() {
    let desk = desk();
    says(&desk, vec![is(State::Off)]);
    let now = desk
        .call("canvas::pictures", json!({ "install": true }))
        .await;
    assert_eq!(now["state"], "off");
    assert_eq!(*desk.around.installs.lock().unwrap(), 0);
}
