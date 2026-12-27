//! Light and dark against a real Chromium: what the page reads from
//! `prefers-color-scheme`, and that it is the tab's for good. The tab of a
//! person's own browser is in `integration.rs`, beside the CDP proxy.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::sleep;

#[path = "support/bus.rs"]
mod bus;
#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/required.rs"]
mod required;

use bus::{Bus, serve_html};

/// Keeps what it read while it loaded, before anybody could set it.
const PAGE: &str = "<!doctype html><title>scheme</title><script>\
    const dark = matchMedia('(prefers-color-scheme: dark)');\
    window.atLoad = dark.matches; window.changes = 0;\
    dark.addEventListener('change', () => window.changes++);</script>";

async fn set(bus: &Bus, id: &str, appearance: &str) -> Value {
    bus.call(
        "browser::appearance",
        json!({ "session_id": id, "appearance": appearance }),
    )
    .await
}

async fn dark_at_load(bus: &Bus, id: &str) -> Value {
    bus.evaluate(id, "window.atLoad").await
}

const DARK_NOW: &str = "matchMedia('(prefers-color-scheme: dark)').matches";

/// The page's own listener hears of a change with the next frame, which can be
/// after the answer that it is dark.
async fn heard_a_change(bus: &Bus, id: &str) {
    for _ in 0..100 {
        if bus.evaluate(id, "window.changes").await.as_u64() >= Some(1) {
            return;
        }
        sleep(Duration::from_millis(50)).await;
    }
    panic!("the page's listener heard of no change");
}

#[tokio::test]
async fn a_tab_stays_dark_over_navigation_sleep_and_a_restart() {
    let Some(mut bus) = Bus::boot("  inactive_after_ms: 2000\n", &[]).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let (page, other) = (serve_html(PAGE), serve_html(PAGE));
    let id = bus.open(json!({ "url": page })).await;
    let own = bus.evaluate(&id, DARK_NOW).await;
    assert_eq!(bus.listed(&id).await["appearance"], "system");

    // The open page hears of it at once.
    assert_eq!(set(&bus, &id, "light").await["appearance"], "light");
    assert_eq!(bus.evaluate(&id, DARK_NOW).await, false);
    assert_eq!(set(&bus, &id, "dark").await["appearance"], "dark");
    assert_eq!(bus.evaluate(&id, DARK_NOW).await, true);
    heard_a_change(&bus, &id).await;

    // A page of another origin, which gets a renderer of its own.
    bus.call(
        "browser::navigate",
        json!({ "session_id": id, "url": other }),
    )
    .await;
    assert_eq!(dark_at_load(&bus, &id).await, true);

    // Asleep, and awake again: the page has it while it loads.
    bus.wait_listed(&id, |tab| tab["active"] == false).await;
    assert_eq!(bus.listed(&id).await["appearance"], "dark");
    assert_eq!(dark_at_load(&bus, &id).await, true);

    // Set while it sleeps: it stays asleep and wakes with it.
    bus.wait_listed(&id, |tab| tab["active"] == false).await;
    set(&bus, &id, "light").await;
    assert_eq!(bus.listed(&id).await["active"], false);
    assert_eq!(dark_at_load(&bus, &id).await, false);
    set(&bus, &id, "dark").await;

    bus.restart_worker().await;
    let listed = bus.listed(&id).await;
    assert_eq!(listed["appearance"], "dark", "{listed}");
    assert_eq!(dark_at_load(&bus, &id).await, true);

    // Back to what the browser itself said before anybody touched it.
    set(&bus, &id, "system").await;
    assert_eq!(bus.evaluate(&id, DARK_NOW).await, own);
    bus.client.shutdown_async().await;
}

#[tokio::test]
async fn tabs_have_their_own_and_a_read_only_one_refuses() {
    let Some(bus) = Bus::boot("  headless: true\n", &[]).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let page = serve_html(PAGE);
    let dark = bus.open(json!({ "url": page })).await;
    let private = bus.open(json!({ "url": page, "incognito": true })).await;
    let watched = bus.open(json!({ "url": page, "read_only": true })).await;
    set(&bus, &dark, "dark").await;
    set(&bus, &private, "light").await;
    assert_eq!(bus.evaluate(&dark, DARK_NOW).await, true);
    assert_eq!(bus.evaluate(&private, DARK_NOW).await, false);
    bus.call(
        "browser::navigate",
        json!({ "session_id": private, "url": serve_html(PAGE) }),
    )
    .await;
    assert_eq!(dark_at_load(&bus, &private).await, false);
    assert_eq!(bus.listed(&private).await["appearance"], "light");

    let refused = bus
        .try_call(
            "browser::appearance",
            json!({ "session_id": watched, "appearance": "dark" }),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("read-only"), "{refused}");
    assert_eq!(bus.listed(&watched).await["appearance"], "system");

    // Nothing of an incognito tab reaches the disk.
    sleep(Duration::from_millis(500)).await;
    let saved =
        std::fs::read_to_string(bus.data_dir.join("data/browser/tabs.json")).expect("saved tabs");
    assert!(saved.contains(&format!("\"{dark}\"")), "{saved}");
    assert!(!saved.contains(&format!("\"{private}\"")), "{saved}");
    bus.client.shutdown_async().await;
}
