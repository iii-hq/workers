#![cfg(feature = "test-fixtures")]
//! `acp-<key>::harness::options::*`: the options a person picks for one
//! chat, the view the ADE shows, and the record kept in state.

mod support;

use std::time::Duration;

use acp_client::config::RawConfig;
use acp_client::manager::Manager;
use acp_client::options::SCOPE;
use serde_json::{Value, json};
use support::{FakeHost, Started, boot, boot_with, eventually, fast_run, options};

const GET: &str = "acp-fake::harness::options::get";
const SET: &str = "acp-fake::harness::options::set";
const RESET: &str = "acp-fake::harness::options::reset";
const ON_CHANGED: &str = "acp-fake::harness::options::on-changed";

fn select(id: &str, current: &str, values: &[&str]) -> Value {
    let options: Vec<Value> = values
        .iter()
        .map(|v| json!({"value": v, "name": v}))
        .collect();
    json!({"id": id, "name": id, "category": id, "type": "select", "currentValue": current, "options": options})
}

/// The fake agent's own options and a switch `fast`.
fn with_switch() -> Value {
    let session = json!({"sessionId": "fake-1", "configOptions": [
        select("model", "fake-smart", &["fake-fast", "fake-smart"]),
        select("mode", "default", &["default", "auto"]),
        {"id": "fast", "name": "Fast", "type": "boolean", "currentValue": false},
    ]});
    json!({"answers": {"session/new": {"result": session}}})
}

fn mode(value: &str) -> Value {
    json!({
        "id": "mode", "name": "Mode", "type": "select", "permission": true, "value": value,
        "values": [{"value": "default", "name": "Default"}, {"value": "auto", "name": "Auto"}],
    })
}

async fn get(s: &Started, session: &str) -> Value {
    s.host
        .invoke(GET, json!({"session_id": session}))
        .await
        .unwrap()
}

async fn set(s: &Started, session: &str, id: &str, value: Value) -> Result<Value, String> {
    let payload = json!({"session_id": session, "id": id, "value": value});
    s.host.invoke(SET, payload).await
}

fn on_changed(s: &Started) -> Vec<Value> {
    let calls = s
        .host
        .calls()
        .into_iter()
        .filter(|(id, _)| id == ON_CHANGED);
    calls.map(|(_, payload)| payload).collect()
}

/// The view's value of option `id`.
fn value(view: &Value, id: &str) -> Value {
    let options = view["options"].as_array().unwrap();
    options.iter().find(|o| o["id"] == id).unwrap()["value"].clone()
}

#[tokio::test]
async fn get_shows_the_settings_default() {
    let top = json!({"auto_allow": true});
    let s = boot_with(json!({}), json!({"mode": "auto"}), top, fast_run(), None).await;
    let view = s.host.invoke(GET, json!({})).await.unwrap();
    assert_eq!(
        view,
        json!({"rev": 0, "options": [mode("auto")], "chosen": false, "asks": false, "auto_allow": true})
    );

    let s = boot(json!({}), json!({}), fast_run()).await;
    let view = get(&s, "s1").await;
    assert_eq!(view["options"], json!([mode("default")]));
    assert_eq!(view["auto_allow"], false);
}

#[tokio::test]
async fn an_agent_never_probed_answers_no_options() {
    let host = FakeHost::new();
    let manager = Manager::new(host.clone(), options(fast_run(), None));
    let agent =
        support::fake_agent::Scripted::new(json!({"answers": {"initialize": {"hang": true}}}));
    let config = json!({"agents": {"fake": agent.entry()}});
    manager.apply_config(RawConfig::from_value(&config)).await;
    assert!(manager.cache("fake").await.is_none());
    let view = host.invoke(GET, json!({"session_id": "s1"})).await.unwrap();
    assert_eq!(view["options"], json!([]));
    assert_eq!(view["chosen"], false);
}

#[tokio::test]
async fn a_picked_mode_asks() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    // The chat is in `default` already: picking it still asks.
    let view = set(&s, "s1", "mode", json!("default")).await.unwrap();
    assert_eq!(
        view,
        json!({"rev": 1, "options": [mode("default")], "chosen": true, "asks": true, "auto_allow": false})
    );
    let stored = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(
        stored,
        json!({"session_id": "s1", "agent": "fake", "rev": 1, "values": {"mode": "default"},
            "waiting": ["mode"], "asks": true})
    );
    assert_eq!(get(&s, "s1").await, view);
    eventually("on-changed was called", || async {
        !on_changed(&s).is_empty()
    })
    .await;
    let mut changed = view.clone();
    changed["session_id"] = json!("s1");
    assert_eq!(on_changed(&s), [changed]);
}

#[tokio::test]
async fn another_option_does_not_ask() {
    let s = boot(with_switch(), json!({}), fast_run()).await;
    let view = set(&s, "s1", "fast", json!(true)).await.unwrap();
    assert_eq!(
        (&view["asks"], &view["chosen"]),
        (&json!(false), &json!(true))
    );
    let ids: Vec<&Value> = view["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| &o["id"])
        .collect();
    assert_eq!(ids, [&json!("mode"), &json!("fast")]);
    assert_eq!(
        view["options"][1],
        json!({"id": "fast", "name": "Fast", "type": "boolean", "permission": false, "value": true})
    );
}

#[tokio::test]
async fn set_refuses_what_the_agent_does_not_offer() {
    let s = boot(with_switch(), json!({}), fast_run()).await;
    let refused = [
        ("s1", "nope", json!("x"), "Fake has no option \"nope\"."),
        (
            "s1",
            "mode",
            json!("plan"),
            "Fake's mode has no value \"plan\". It offers: default, auto.",
        ),
        (
            "s1",
            "mode",
            json!(true),
            "Fake's mode has no value true. It offers: default, auto.",
        ),
        (
            "s1",
            "fast",
            json!("yes"),
            "Fake's Fast is on or off: send true or false.",
        ),
        ("", "mode", json!("auto"), "The session_id is empty."),
    ];
    for (session, id, value, error) in refused {
        assert_eq!(set(&s, session, id, value).await.unwrap_err(), error);
    }
    assert_eq!(s.host.state_value(SCOPE, "s1"), None);
    assert_eq!(get(&s, "s1").await["rev"], 0);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(on_changed(&s).is_empty());
}

#[tokio::test]
async fn reset_goes_back_to_the_settings() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    let view = s
        .host
        .invoke(RESET, json!({"session_id": "s1"}))
        .await
        .unwrap();
    assert_eq!(
        view,
        json!({"rev": 2, "options": [mode("default")], "chosen": false, "asks": false, "auto_allow": false})
    );
    let stored = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!((&stored["rev"], &stored["values"]), (&json!(2), &json!({})));
    eventually("on-changed told the reset", || async {
        on_changed(&s).iter().any(|c| c["rev"] == 2)
    })
    .await;
}

#[tokio::test]
async fn a_failed_write_changes_nothing() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let before = set(&s, "s1", "mode", json!("auto")).await.unwrap();
    s.host.fail_state("state::set", SCOPE, None, 1);
    let error = set(&s, "s1", "mode", json!("default")).await.unwrap_err();
    assert!(error.contains("state::set failed"), "{error}");
    assert_eq!(get(&s, "s1").await, before);
    assert_eq!(s.host.state_value(SCOPE, "s1").unwrap()["rev"], 1);
}

#[tokio::test]
async fn two_sets_at_once_keep_both() {
    let s = boot(with_switch(), json!({}), fast_run()).await;
    s.host
        .delay_state("state::set", SCOPE, Duration::from_millis(300), 1);
    let (mode, fast) = tokio::join!(
        set(&s, "s1", "mode", json!("auto")),
        set(&s, "s1", "fast", json!(true))
    );
    mode.unwrap();
    fast.unwrap();
    let stored = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(stored["values"], json!({"mode": "auto", "fast": true}));
    assert_eq!(stored["rev"], 2);
    let view = get(&s, "s1").await;
    assert_eq!(
        (value(&view, "mode"), value(&view, "fast")),
        (json!("auto"), json!(true))
    );
}

#[tokio::test]
async fn another_agents_record_is_not_shown() {
    let s = boot(with_switch(), json!({}), fast_run()).await;
    s.host.set_state_value(
        SCOPE,
        "s1",
        json!({"session_id": "s1", "agent": "other", "rev": 4, "values": {"mode": "auto", "fast": true},
            "waiting": [], "asks": true}),
    );
    let view = get(&s, "s1").await;
    assert_eq!(
        (&view["chosen"], &view["asks"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(value(&view, "mode"), json!("default"));

    let view = set(&s, "s1", "fast", json!(true)).await.unwrap();
    assert_eq!(value(&view, "mode"), json!("default"));
    let stored = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(stored["agent"], "fake");
    assert_eq!(stored["values"], json!({"fast": true}));
    assert_eq!(stored["asks"], false);
}
