//! A browser profile that is closed to agents is closed to workers that call for
//! others too, to calls through an observer, and to calls without a name; an open
//! one is open to all of them. Over a real engine: returns early without an
//! `iii`, as the other engine tests do (`support/required.rs`); without a
//! Chromium it fails.
#![cfg(unix)]

use std::time::Duration;

use futures::{SinkExt, StreamExt};
use iii_sdk::{CallRequest, IIIClient, Observer, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message;

#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/profile_engine.rs"]
mod profile_engine;
#[path = "support/profile_world.rs"]
mod profile_world;
#[path = "support/required.rs"]
mod required;

use profile_engine::{World, ask};
use profile_world::serve_site;

/// A closed profile, "Private", with a tab in it. Returns the tab's id.
async fn private_tab(world: &World, url: &str) -> Value {
    let private = json!({ "name": "Private", "agents": false });
    world
        .ask(false, "browser::profiles::create", private)
        .await
        .expect("make a profile");
    let start = json!({ "url": url, "profile": "Private" });
    let tab = world.ask(false, "browser::sessions::start", start).await;
    tab.expect("open a tab in it")["session_id"].clone()
}

/// The profile of every tab there is, as a person sees them; null for "Default".
async fn profiles_of_tabs(world: &World) -> Vec<Value> {
    let listed = world.ask(false, "browser::sessions::list", json!({})).await;
    let listed = listed.expect("the tabs");
    let tabs = listed["sessions"].as_array().expect("a list");
    tabs.iter()
        .map(|tab| tab["profile"]["name"].clone())
        .collect()
}

async fn as_whom(client: &IIIClient, function: &str, payload: Value) -> Result<Value, String> {
    ask(client, false, function, payload).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_profile_is_closed_to_whoever_calls_for_others() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let url = format!("{}/check", serve_site());
    let id = private_tab(&world, &url).await;
    for (who, name) in [("a relay", "code-runner"), ("nobody", "")] {
        let client = world.join(name);
        for (function, payload) in [
            ("browser::sessions::start", json!({ "profile": "Private" })),
            ("browser::sessions::stop", json!({ "session_id": id })),
            ("browser::navigate", json!({ "session_id": id, "url": url })),
            ("browser::snapshot", json!({ "session_id": id })),
            (
                "browser::evaluate",
                json!({ "session_id": id, "expression": "1" }),
            ),
            (
                "browser::act",
                json!({ "session_id": id, "action": "scroll", "delta_y": 1 }),
            ),
            (
                "browser::run",
                json!({ "session_id": id, "goal": "Read it" }),
            ),
            ("browser::history::list", json!({ "session_id": id })),
            ("browser::console::read", json!({ "session_id": id })),
            ("browser::frame", json!({ "session_id": id })),
            (
                "browser::clear-browser-data",
                json!({ "profile": "Private" }),
            ),
            ("browser::profiles::create", json!({ "name": "Mine" })),
            (
                "browser::profiles::rename",
                json!({ "profile": "Private", "name": "Mine" }),
            ),
            (
                "browser::profiles::set-agents",
                json!({ "profile": "Private", "agents": true }),
            ),
            (
                "browser::profiles::remove",
                json!({ "profile": "Private", "confirm": true }),
            ),
        ] {
            let answer = as_whom(&client, function, payload).await;
            assert!(answer.is_err(), "{function} answered {who}: {answer:?}");
        }
        for (function, payload) in profile_engine::viewer_calls(&id) {
            let refused = as_whom(&client, function, payload)
                .await
                .expect_err(function);
            assert!(
                refused.contains("agents may not use"),
                "{function} for {who}: {refused}"
            );
        }
        for function in ["browser::sessions::list", "browser::profiles::list"] {
            let listed = as_whom(&client, function, json!({})).await.expect("a list");
            assert!(!listed.to_string().contains("Private"), "{who}: {listed}");
        }

        // "Default" is open: there it all works.
        let tab = as_whom(&client, "browser::sessions::start", json!({ "url": url }))
            .await
            .unwrap_or_else(|error| panic!("{who} opens a tab: {error}"));
        let read = json!({ "session_id": tab["session_id"], "expression": "document.title" });
        let read = as_whom(&client, "browser::evaluate", read).await;
        assert_eq!(read.expect("reads it")["value"], "nobody", "{who}");
        let listed = as_whom(&client, "browser::sessions::list", json!({})).await;
        let listed = listed.expect("a list");
        assert_eq!(listed["sessions"].as_array().unwrap().len(), 1, "{who}");
        let stop = json!({ "session_id": tab["session_id"] });
        as_whom(&client, "browser::sessions::stop", stop)
            .await
            .unwrap_or_else(|error| panic!("{who} closes it: {error}"));
        client.shutdown_async().await;
    }
    assert_eq!(profiles_of_tabs(&world).await, ["Private"]);
    world.end().await;
}

/// Calls `target` through an observer on `source`, with `payload` as it is. The
/// caller hosts `source`: only a function's host may call through its observers.
async fn through_an_observer(
    world: &World,
    source: &str,
    target: &str,
    payload: Value,
) -> Result<Value, String> {
    let (accepted, mut added) = tokio::sync::mpsc::unbounded_channel();
    world
        .caller
        .on_observer_added_for(source, move |observer: Observer| {
            let accepted = accepted.clone();
            async move {
                tokio::spawn(async move {
                    if observer.accepted().await.is_ok() {
                        let _ = accepted.send(observer);
                    }
                });
                Ok(())
            }
        });
    world.caller.register_function(
        source,
        RegisterFunction::new(|input: Value| Ok::<_, iii_sdk::errors::Error>(input)),
    );
    let set_up = world.caller.observe(Source::function(source), target);
    let observer = timeout(Duration::from_secs(30), added.recv())
        .await
        .expect("the observer in time")
        .expect("the observer is accepted");
    let call = world.caller.call(CallRequest::observer(&observer, payload));
    let answer = timeout(Duration::from_secs(60), call)
        .await
        .expect("an answer in time")
        .map_err(|error| error.to_string());
    let _ = set_up.dispose().await;
    answer
}

/// A call through an observer is for whoever set the observer up. The caller here
/// is let into the profile when it calls by itself, so only that can refuse it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_profile_is_closed_to_a_call_through_an_observer() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let url = format!("{}/check", serve_site());
    let id = private_tab(&world, &url).await;
    let read = json!({ "session_id": id, "expression": "document.title" });
    let by_itself = world.ask(false, "browser::evaluate", read.clone()).await;
    assert_eq!(by_itself.expect("reads the tab")["value"], "nobody");

    for (source, target, payload) in [
        (
            "callertest::start",
            "browser::sessions::start",
            json!({ "url": url, "profile": "Private" }),
        ),
        ("callertest::read", "browser::evaluate", read),
        (
            "callertest::take",
            "browser::sessions::take",
            json!({ "session_id": id, "viewer_id": "phone", "by": "person" }),
        ),
        (
            "callertest::create",
            "browser::profiles::create",
            json!({ "name": "Mine" }),
        ),
        (
            "callertest::open",
            "browser::profiles::set-agents",
            json!({ "profile": "Private", "agents": true }),
        ),
    ] {
        let answer = through_an_observer(&world, source, target, payload).await;
        assert!(answer.is_err(), "{target} answered: {answer:?}");
    }
    for (source, target) in [
        ("callertest::tabs", "browser::sessions::list"),
        ("callertest::profiles", "browser::profiles::list"),
    ] {
        let listed = through_an_observer(&world, source, target, json!({})).await;
        let listed = listed.expect("a list").to_string();
        assert!(!listed.contains("Private"), "{target}: {listed}");
    }

    // "Default" is open to it, so what refused the others is the profile.
    let start = json!({ "url": url });
    let tab = through_an_observer(
        &world,
        "callertest::default",
        "browser::sessions::start",
        start,
    );
    tab.await.expect("opens a tab in Default");
    let mut tabs = profiles_of_tabs(&world).await;
    tabs.sort_by_key(|name| name.is_null());
    assert_eq!(tabs, [json!("Private"), Value::Null]);
    let listed = world.ask(false, "browser::profiles::list", json!({})).await;
    let listed = listed.expect("the profiles").to_string();
    assert!(!listed.contains("Mine"), "{listed}");
    world.end().await;
}

/// A page has the name the console gives it, and the iii app one of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_profile_is_open_to_a_page_and_the_phone_app() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let url = format!("{}/check", serve_site());
    let id = private_tab(&world, &url).await;
    for name in ["browser:0a1b2c3d", "iii-app:5f2e"] {
        // At once: its first call can be here before its name is.
        let client = world.join(name);
        let read = json!({ "session_id": id, "expression": "document.title" });
        let read = as_whom(&client, "browser::evaluate", read).await;
        assert_eq!(read.expect("reads the tab")["value"], "nobody", "{name}");
        let start = json!({ "url": url, "profile": "Private" });
        let tab = as_whom(&client, "browser::sessions::start", start).await;
        let tab = tab.unwrap_or_else(|error| panic!("{name} opens a tab: {error}"));
        assert_eq!(tab["profile"]["name"], "Private", "{name}");
        for function in ["browser::sessions::list", "browser::profiles::list"] {
            let listed = as_whom(&client, function, json!({})).await.expect("a list");
            assert!(listed.to_string().contains("Private"), "{name}: {listed}");
        }
        client.shutdown_async().await;
    }
    world.end().await;
}

/// Lists the tabs over a connection of its own, before it says its name. It gives
/// no process id, as no page does; `observes`: then it sets up an observer, as
/// every page does.
async fn lists_before_its_name(url: &str, name: Option<&str>, observes: bool) -> Value {
    let (mut engine, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("a connection");
    let call = |function: &str, data: Value| json!({ "type": "invokefunction", "function_id": function, "data": data });
    let id = uuid::Uuid::new_v4().to_string();
    let mut list = call("browser::sessions::list", json!({}));
    list["invocation_id"] = json!(id);
    let mut said = vec![list];
    if let Some(name) = name {
        let who =
            json!({ "runtime": "browser", "name": name, "features": ["observe.v1", "observe.v2"] });
        let mut who = call("engine::workers::register", who);
        who["action"] = json!({ "type": "void" });
        said.push(who);
    }
    if observes {
        said.push(json!({
            "type": "observe",
            "id": uuid::Uuid::new_v4().to_string(),
            "source": { "function_id": "browser::on-session-started" },
            "target": { "function_id": "callertest::started" },
        }));
    }
    for message in said {
        let sent = engine.send(Message::text(message.to_string())).await;
        sent.expect("send it");
        sleep(Duration::from_millis(30)).await;
    }
    let answer = timeout(Duration::from_secs(30), async {
        loop {
            let message = engine
                .next()
                .await
                .expect("still there")
                .expect("a message");
            let Message::Text(text) = message else {
                continue;
            };
            let message: Value = serde_json::from_str(&text).expect("a message in JSON");
            if message["type"] == "invocationresult" && message["invocation_id"] == json!(id) {
                return message;
            }
        }
    });
    let answer = answer.await.expect("an answer in time");
    assert!(answer["result"].is_object(), "{answer}");
    answer["result"].clone()
}

/// A page's first call can reach the worker before the engine has its name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_whose_name_comes_late_sees_a_closed_profile() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    private_tab(&world, &format!("{}/check", serve_site())).await;
    let list = |name, observes| lists_before_its_name(world.url(), name, observes);
    let page = list(Some("browser:0a1b2c3d"), true).await;
    assert!(page.to_string().contains("Private"), "{page}");
    for (who, name) in [("a relay", Some("code-runner")), ("nobody", None)] {
        let listed = list(name, true).await;
        assert_eq!(listed["sessions"], json!([]), "{who}");
    }
    world.end().await;
}
