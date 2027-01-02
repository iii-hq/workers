#![cfg(feature = "test-fixtures")]
//! `acp-<key>::harness::options::*`: the options a person picks for one
//! chat, the view the ADE shows, and the record kept in state.

mod support;

#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use acp_client::config::RawConfig;
use acp_client::configuration::reload;
use acp_client::host::Host;
use acp_client::manager::Manager;
use acp_client::options::SCOPE;
use acp_client::runtime::SESSION_SCOPE;
use serde_json::{Value, json};
#[cfg(unix)]
use support::fake_agent::as_program;
use support::{FakeHost, Started, boot, boot_with, eventually, fast_run, options};

const GET: &str = "acp-fake::harness::options::get";
const SET: &str = "acp-fake::harness::options::set";
const RESET: &str = "acp-fake::harness::options::reset";
const ON_CHANGED: &str = "acp-fake::harness::options::on-changed";
const STATE_SET: &str = "acp-client::state::compare-and-set";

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
        json!({"rev": 0, "options": [mode("auto")], "chosen": false, "asks": false,
            "auto_allow": true, "auto_allow_level": true, "mode_follows": false,
            "rules_follow": false})
    );

    let s = boot(json!({}), json!({}), fast_run()).await;
    let view = get(&s, "s1").await;
    assert_eq!(view["options"], json!([mode("default")]));
    assert_eq!(view["auto_allow"], false);
    assert_eq!(view["auto_allow_level"], false);

    let top = json!({"auto_allow": "edits"});
    let s = boot_with(json!({}), json!({}), top, fast_run(), None).await;
    let view = get(&s, "s1").await;
    // A boolean still, which an older ADE reads: it never reads this level as "asks".
    assert_eq!(view["auto_allow"], true);
    assert_eq!(view["auto_allow_level"], "edits");
}

#[tokio::test]
async fn the_view_says_what_the_chats_permission_mode_makes_of_the_default() {
    let top = json!({"auto_allow": null});
    let s = boot_with(json!({}), json!({}), top, fast_run(), None).await;
    let settings = |mode: &str| json!({"settings": {"mode": mode}, "source": "stored"});
    for (mode, allows) in [("manual", false), ("auto", false), ("full", true)] {
        s.host.answer("approval::get-settings", settings(mode));
        let view = get(&s, "s1").await;
        assert_eq!(view["auto_allow"], allows, "{mode}");
        assert_eq!(view["auto_allow_level"], "chat");
    }
    // No chat has no mode.
    let view = s.host.invoke(GET, json!({})).await.unwrap();
    assert_eq!(view["auto_allow"], false);
}

#[tokio::test]
async fn a_changed_auto_allow_is_told_to_the_chats_that_were_read() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    get(&s, "s1").await;
    let config = json!({"agents": {"fake": s.agent.entry()}, "auto_allow": true});
    s.manager.apply_config(RawConfig::from_value(&config)).await;
    eventually("the chat is told", || async { !on_changed(&s).is_empty() }).await;
    let told = on_changed(&s);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["session_id"], "s1");
    assert_eq!(told[0]["auto_allow_level"], true);
    // The same entry again changes nothing.
    s.manager.apply_config(RawConfig::from_value(&config)).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(on_changed(&s).len(), 1);
}

#[tokio::test]
async fn a_view_read_while_auto_allow_changes_has_the_new_level() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let config = |level: Value| json!({"agents": {"fake": s.agent.entry()}, "auto_allow": level});
    let chat = config(json!("chat"));
    s.manager.apply_config(RawConfig::from_value(&chat)).await;
    // The gate does not answer: the setting changes while it is waited for.
    s.host
        .answer_with("approval::get-settings", |_| Err(support::HANG.into()));
    let all = config(json!(true));
    let all = RawConfig::from_value(&all);
    let (view, ()) = tokio::join!(get(&s, "s1"), async {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        s.manager.apply_config(all).await;
    });
    assert_eq!(view["auto_allow_level"], true);
    assert_eq!(view["auto_allow"], true);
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
        json!({"rev": 1, "options": [mode("default")], "chosen": true, "asks": true,
            "auto_allow": false, "auto_allow_level": false, "mode_follows": false,
            "rules_follow": false})
    );
    let stored = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(
        stored,
        json!({"session_id": "s1", "agent": "fake", "rev": 1, "values": {"mode": "default"},
            "waiting": ["mode"], "picks": ["mode"]})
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
        json!({"id": "fast", "name": "Fast", "type": "boolean", "permission": false, "value": true,
            "model_option": {"id": "fastMode", "value": true}})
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
        json!({"rev": 2, "options": [mode("default")], "chosen": false, "asks": false,
            "auto_allow": false, "auto_allow_level": false, "mode_follows": false,
            "rules_follow": false})
    );
    let stored = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!((&stored["rev"], &stored["values"]), (&json!(2), &json!({})));
    // The dropped value waits, so a message sent during a turn waits too.
    assert_eq!(stored["waiting"], json!(["mode"]));
    eventually("on-changed told the reset", || async {
        on_changed(&s).iter().any(|c| c["rev"] == 2)
    })
    .await;
}

#[tokio::test]
async fn the_record_is_out_of_reach_of_the_public_state_functions() {
    let s = boot(with_switch(), json!({}), fast_run()).await;
    // One an earlier worker left stays, with a field this one does not know.
    let old = json!({"session_id": "s1", "agent": "fake", "rev": 4, "values": {"fast": true},
        "waiting": [], "picks": [], "later": 1});
    s.host.set_state_value(SCOPE, "s1", old);
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    let stored = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(stored["values"], json!({"fast": true, "mode": "auto"}));
    assert_eq!(stored["rev"], 5);
    let forged = json!({"scope": SCOPE, "key": "s1", "value": {}});
    let refused = s.host.call("state::set", forged, 1_000).await;
    assert_eq!(refused.unwrap_err(), format!("RESERVED_SCOPE: {SCOPE}"));

    // The state worker came back without the claim.
    s.host.forget_claims();
    set(&s, "s1", "mode", json!("default")).await.unwrap();
    assert_eq!(s.host.state_value(SCOPE, "s1").unwrap()["rev"], 6);
    s.host.forget_claims();
    set(&s, "s2", "mode", json!("auto")).await.unwrap();
    let public = |(id, p): &(String, Value)| id.starts_with("state::") && p["scope"] == SCOPE;
    assert_eq!(s.host.calls().iter().filter(|call| public(call)).count(), 1);
    // An answered pick is on disk.
    let calls = s.host.calls();
    let mut writes = calls.iter().filter(|(id, _)| id == STATE_SET);
    assert!(writes.all(|(_, p)| p["durable"] == true));
}

#[tokio::test]
async fn two_reads_at_once_after_a_lost_claim_both_answer() {
    let s = boot(with_switch(), json!({}), fast_run()).await;
    s.host.forget_claims();
    s.host
        .delay_state("state::claim-namespace", "", Duration::from_millis(200), 1);
    let read = |id: &str| s.host.invoke(GET, json!({"session_id": id}));
    let (one, two) = tokio::join!(read("s1"), read("s2"));
    one.unwrap();
    two.unwrap();
}

#[tokio::test]
async fn a_failed_write_changes_nothing() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let before = set(&s, "s1", "mode", json!("auto")).await.unwrap();
    s.host.fail_state(STATE_SET, SCOPE, None, 1);
    let error = set(&s, "s1", "mode", json!("default")).await.unwrap_err();
    assert!(error.contains("compare-and-set failed"), "{error}");
    assert_eq!(get(&s, "s1").await, before);
    assert_eq!(s.host.state_value(SCOPE, "s1").unwrap()["rev"], 1);
}

#[tokio::test]
async fn a_write_the_disk_refused_is_put_back() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    // A chat's first write is swapped at once.
    let fresh = get(&s, "s1").await;
    s.host.fail_flush_after(0);
    let error = set(&s, "s1", "mode", json!("auto")).await.unwrap_err();
    assert!(error.contains("FLUSH_ERROR"), "{error}");
    assert_eq!(get(&s, "s1").await, fresh);
    assert_eq!(
        s.host.state_value(SCOPE, "s1").unwrap()["values"],
        json!({})
    );

    // A later one is, after the read that tells what is stored.
    let before = set(&s, "s1", "mode", json!("auto")).await.unwrap();
    let stored = s.host.state_value(SCOPE, "s1");
    s.host.fail_flush_after(1);
    set(&s, "s1", "mode", json!("default")).await.unwrap_err();
    assert_eq!(get(&s, "s1").await, before);
    assert_eq!(s.host.state_value(SCOPE, "s1"), stored);
}

#[tokio::test]
async fn putting_a_refused_write_back_is_tried_again() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let fresh = get(&s, "s1").await;
    s.host.fail_flush_after(0);
    // The first write that puts it back does not reach the state worker.
    s.host.fail_state_after(STATE_SET, SCOPE, 1, 1);
    set(&s, "s1", "mode", json!("auto")).await.unwrap_err();
    assert_eq!(
        s.host.state_value(SCOPE, "s1").unwrap()["values"],
        json!({})
    );
    assert_eq!(get(&s, "s1").await, fresh);
}

#[tokio::test]
async fn a_write_never_put_back_is_put_back_when_the_chat_is_used_again() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let fresh = get(&s, "s1").await;
    s.host.fail_flush_after(0);
    // None of the writes that put it back reaches the state worker, nor
    // does the one of the first read after.
    s.host.fail_state_after(STATE_SET, SCOPE, 1, 4);
    set(&s, "s1", "mode", json!("auto")).await.unwrap_err();
    let stored = |id: &str| s.host.state_value(SCOPE, id).unwrap()["values"].clone();
    for _ in 0..2 {
        assert_eq!(stored("s1"), json!({"mode": "auto"}));
        assert_eq!(get(&s, "s1").await, fresh);
    }
    assert_eq!(stored("s1"), json!({}));

    // A change taken meanwhile is what stays, also the same one.
    s.host.fail_flush_after(0);
    s.host.fail_state_after(STATE_SET, SCOPE, 1, 3);
    set(&s, "s2", "mode", json!("auto")).await.unwrap_err();
    let taken = set(&s, "s2", "mode", json!("auto")).await.unwrap();
    assert_eq!(get(&s, "s2").await, taken);
    assert_eq!(stored("s2"), json!({"mode": "auto"}));
}

#[tokio::test]
async fn a_write_never_put_back_is_put_back_before_the_chats_next_turn() {
    let script = json!({"prompts": [{"updates": [msg("ok")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    get(&s, "s1").await;
    s.host.fail_flush_after(0);
    s.host.fail_state_after(STATE_SET, SCOPE, 1, 3);
    set(&s, "s1", "mode", json!("auto")).await.unwrap_err();
    // The harness waits for the turn to be taken, not for this.
    let slow = Duration::from_millis(600);
    s.host.delay_state(STATE_SET, SCOPE, slow, 1);
    let asked = std::time::Instant::now();
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert!(asked.elapsed() < slow / 2, "{:?}", asked.elapsed());
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        s.host.state_value(SCOPE, "s1").unwrap()["values"],
        json!({})
    );
    assert!(logged(&s, "session/set_config_option").is_empty());
}

#[tokio::test]
async fn a_write_whose_answer_never_came_is_put_back_when_the_chat_is_used_again() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let fresh = get(&s, "s1").await;
    s.host.lose_answer_after(0);
    set(&s, "s1", "mode", json!("auto")).await.unwrap_err();
    let stored = || s.host.state_value(SCOPE, "s1").unwrap()["values"].clone();
    assert_eq!(stored(), json!({"mode": "auto"}));
    assert_eq!(get(&s, "s1").await, fresh);
    assert_eq!(stored(), json!({}));
}

#[tokio::test]
async fn a_second_refused_write_keeps_the_first_to_put_back() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let fresh = get(&s, "s1").await;
    s.host.fail_flush_after(0);
    s.host.fail_state_after(STATE_SET, SCOPE, 1, 3);
    set(&s, "s1", "mode", json!("auto")).await.unwrap_err();
    // The next one never reaches the state worker, which still holds the first.
    s.host.fail_state_after(STATE_SET, SCOPE, 0, 1);
    set(&s, "s1", "mode", json!("default")).await.unwrap_err();
    let stored = || s.host.state_value(SCOPE, "s1").unwrap()["values"].clone();
    assert_eq!(stored(), json!({"mode": "auto"}));
    assert_eq!(get(&s, "s1").await, fresh);
    assert_eq!(stored(), json!({}));
}

#[tokio::test]
async fn a_state_worker_that_is_away_is_asked_once_for_all_that_is_left_to_put_back() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    get(&s, "s1").await;
    s.host.fail_state_after(STATE_SET, SCOPE, 0, 2);
    set(&s, "s1", "mode", json!("auto")).await.unwrap_err();
    set(&s, "s1", "mode", json!("default")).await.unwrap_err();

    // Every write of every chat waits while a chat's changes are put back.
    let asked = || s.host.calls().iter().filter(|c| c.0 == STATE_SET).count();
    let before = asked();
    s.host.fail_state_after(STATE_SET, SCOPE, 0, 1);
    get(&s, "s1").await;
    assert_eq!(asked() - before, 1);
    // Both are still tried once it answers.
    get(&s, "s1").await;
    assert_eq!(asked() - before, 3);
}

#[tokio::test]
async fn a_put_back_that_arrives_late_leaves_the_same_pick_taken_since() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    get(&s, "s1").await;
    // Swapped, not stored on disk, and no try to put it back gets an answer.
    s.host.fail_flush_after(0);
    s.host.fail_state_after(STATE_SET, SCOPE, 1, 3);
    set(&s, "s1", "mode", json!("auto")).await.unwrap_err();
    let mut tries = s.host.calls().into_iter().filter(|c| c.0 == STATE_SET);
    let late = tries.next_back().unwrap().1;
    assert!(late["expected"].is_object(), "{late}");

    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    let taken = s.host.state_value(SCOPE, "s1").unwrap();
    // The state worker gets to one of those tries only now.
    s.host.call(STATE_SET, late, 1_000).await.unwrap();
    assert_eq!(s.host.state_value(SCOPE, "s1").unwrap(), taken);
}

#[tokio::test]
async fn a_state_worker_that_does_not_store_a_pick_at_once_refuses_it() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let fresh = get(&s, "s1").await;
    s.host.old_state_worker();
    let refused = set(&s, "s1", "mode", json!("auto")).await.unwrap_err();
    assert!(refused.contains("update the state worker"), "{refused}");
    assert_eq!(get(&s, "s1").await, fresh);
    let stored = s.host.state_value(SCOPE, "s1").unwrap_or_default();
    assert_eq!(stored["values"], json!({}), "{stored}");
}

#[tokio::test]
async fn a_slow_write_of_one_chat_does_not_hold_another_chats() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let slow = Duration::from_millis(600);
    s.host.delay_state(STATE_SET, SCOPE, slow, 1);
    let (first, waited) = tokio::join!(set(&s, "s1", "mode", json!("auto")), async {
        tokio::time::sleep(slow / 6).await;
        let asked = std::time::Instant::now();
        set(&s, "s2", "mode", json!("auto")).await.unwrap();
        asked.elapsed()
    });
    first.unwrap();
    assert!(waited < slow / 2, "{waited:?}");
}

#[tokio::test]
async fn two_sets_at_once_keep_both() {
    let s = boot(with_switch(), json!({}), fast_run()).await;
    s.host
        .delay_state(STATE_SET, SCOPE, Duration::from_millis(300), 1);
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
async fn a_late_write_of_the_chats_former_agent_is_refused() {
    let s = boot(with_switch(), json!({}), fast_run()).await;
    let theirs = json!({"session_id": "s1", "agent": "other", "rev": 4, "values": {"mode": "auto"},
        "waiting": [], "picks": ["mode"]});
    s.host.set_state_value(SCOPE, "s1", theirs.clone());
    let reset = || s.host.invoke(RESET, json!({"session_id": "s1"}));
    for (chat, why) in [
        (
            Ok(json!({"meta": {"harness": "acp-other"}})),
            "This chat runs in another harness now.",
        ),
        (
            Err("no session-manager".to_string()),
            "Could not read which harness this chat runs in: no session-manager",
        ),
    ] {
        s.host.answer_with("session::get", move |_| chat.clone());
        assert_eq!(set(&s, "s1", "fast", json!(true)).await.unwrap_err(), why);
        assert_eq!(reset().await.unwrap_err(), why);
        assert_eq!(s.host.state_value(SCOPE, "s1").unwrap(), theirs);
    }
    // The chat moved here; and a draft, which no harness has yet.
    for chat in [json!({"meta": {"harness": "acp-fake"}}), Value::Null] {
        let mut old = theirs.clone();
        old["session_id"] = json!(format!("s-{chat}"));
        let session = old["session_id"].as_str().unwrap().to_string();
        s.host.set_state_value(SCOPE, &session, old);
        s.host
            .answer_with("session::get", move |_| Ok(chat.clone()));
        set(&s, &session, "fast", json!(true)).await.unwrap();
        assert_eq!(
            s.host.state_value(SCOPE, &session).unwrap()["agent"],
            "fake"
        );
    }
}

#[tokio::test]
async fn a_late_write_after_the_chat_left_is_refused() {
    let s = boot(with_switch(), json!({}), fast_run()).await;
    s.host
        .answer("session::get", json!({"meta": {"harness": "iii"}}));
    // Released: its own record, emptied. And the next agent's, with only a reset that waits.
    let released = json!({"session_id": "s1", "agent": "fake", "rev": 4, "values": {},
        "waiting": [], "picks": []});
    let theirs = json!({"session_id": "s2", "agent": "other", "rev": 4, "values": {},
        "waiting": ["mode"], "picks": []});
    for record in [released, theirs] {
        let session = record["session_id"].as_str().unwrap();
        s.host.set_state_value(SCOPE, session, record.clone());
        for late in [
            set(&s, session, "mode", json!("auto")).await,
            s.host.invoke(RESET, json!({"session_id": session})).await,
        ] {
            assert_eq!(late.unwrap_err(), "This chat runs in another harness now.");
        }
        assert_eq!(s.host.state_value(SCOPE, session).unwrap(), record);
    }
}

#[tokio::test]
async fn one_chats_slow_write_does_not_hold_anothers_read() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let slow = Duration::from_millis(600);
    s.host.delay_state(STATE_SET, SCOPE, slow, 1);
    let write = set(&s, "s1", "mode", json!("auto"));
    let read = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        tokio::time::timeout(Duration::from_millis(300), get(&s, "s2"))
            .await
            .expect("s2 waited for s1")
    };
    let (written, _) = tokio::join!(write, read);
    written.unwrap();
}

#[tokio::test]
async fn another_agents_record_is_not_shown() {
    let s = boot(with_switch(), json!({}), fast_run()).await;
    s.host.set_state_value(
        SCOPE,
        "s1",
        json!({"session_id": "s1", "agent": "other", "rev": 4, "values": {"mode": "auto", "fast": true},
            "waiting": [], "picks": ["mode"]}),
    );
    let view = get(&s, "s1").await;
    assert_eq!(
        (&view["chosen"], &view["asks"], &view["rev"]),
        (&json!(false), &json!(false), &json!(4))
    );
    assert_eq!(value(&view, "mode"), json!("default"));

    let view = set(&s, "s1", "fast", json!(true)).await.unwrap();
    assert_eq!(
        (value(&view, "mode"), &view["rev"]),
        (json!("default"), &json!(5))
    );
    let stored = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(stored["agent"], "fake");
    assert_eq!(stored["values"], json!({"fast": true}));
    assert_eq!(stored["picks"], json!([]));
}

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn says_ok() -> Value {
    json!({"prompts": [{"updates": [msg("ok")]}]})
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    let log = s.log().into_iter().filter(|f| f["method"] == method);
    log.map(|f| f["params"].clone()).collect()
}

async fn run(s: &Started, session: &str, turn: &str) -> Value {
    s.turn(session, turn, json!({})).await.unwrap();
    s.completed(session, turn).await
}

/// `options` as ACP v2 names their ids.
fn v2(options: Value) -> Value {
    let mut options = options;
    for option in options.as_array_mut().unwrap() {
        let id = option.as_object_mut().unwrap().remove("id").unwrap();
        option["configId"] = id;
    }
    options
}

/// A model and a mode of `modes`, in `current`.
fn modes(current: &str, modes: &[&str]) -> Value {
    json!([
        select("model", "fake-smart", &["fake-fast", "fake-smart"]),
        select("mode", current, modes)
    ])
}

/// An agent with v1's `modes`, in `current`, whose `set_mode` lists nothing
/// back; `told` is when it says that it is in `default`.
fn legacy_modes(current: &str, told: Value) -> Value {
    let mut script = json!({
        "answers": {"session/new": {"result": {"sessionId": "fake-1",
            "configOptions": [select("model", "fake-smart", &["fake-fast", "fake-smart"])],
            "modes": {"currentModeId": current, "availableModes": [
                {"id": "default", "name": "Default"}, {"id": "auto", "name": "Auto"}]}}}},
        "prompts": [{"updates": [msg("ok")]}],
    });
    for (when, method) in told.as_object().unwrap() {
        let says = json!({"session": "fake-1", "sessionUpdate": "current_mode_update", "currentModeId": "default"});
        script[when] = json!({method.as_str().unwrap(): [says]});
    }
    script
}

fn option_update(options: Value) -> Value {
    json!({"sessionUpdate": "config_option_update", "configOptions": options})
}

/// The record a worker that stopped left in state for `s1`, with the
/// permission options a person picked.
fn stored(values: Value, picks: Value) -> Value {
    json!({"session_id": "s1", "agent": "fake", "rev": 1, "values": values, "waiting": [], "picks": picks})
}

fn sets_once_before_the_prompt(s: &Started, sent: Value) {
    assert_eq!(logged(s, "session/set_config_option"), [sent]);
    let methods = s.methods();
    let set = methods
        .iter()
        .position(|m| m == "session/set_config_option");
    let prompt = methods.iter().position(|m| m == "session/prompt");
    assert!(set < prompt, "{methods:?}");
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["waiting"], json!([]), "{record}");
}

#[tokio::test]
async fn a_picked_mode_reaches_the_agent_once() {
    let s = boot(says_ok(), json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    for turn in ["t1", "t2"] {
        assert_eq!(run(&s, "s1", turn).await["status"], "completed");
    }
    let sent = json!({"sessionId": "fake-1", "configId": "mode", "value": "auto"});
    sets_once_before_the_prompt(&s, sent);
}

#[tokio::test]
async fn a_picked_mode_reaches_the_agent_once_on_v2() {
    let script = json!({"protocol": 2, "prompts": [{"updates": [msg("ok")]}]});
    let s = boot(script, support::wants_v2(), fast_run()).await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    for turn in ["t1", "t2"] {
        assert_eq!(run(&s, "s1", turn).await["status"], "completed");
    }
    let sent = json!({"sessionId": "fake-1", "configId": "mode", "type": "id", "value": "auto"});
    sets_once_before_the_prompt(&s, sent);
}

#[tokio::test]
async fn the_settings_mode_applies_without_a_pick() {
    let s = boot(says_ok(), json!({"mode": "auto"}), fast_run()).await;
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    // A pick wins over the settings, also when it is the session's value already.
    set(&s, "s2", "mode", json!("default")).await.unwrap();
    assert_eq!(run(&s, "s2", "t2").await["status"], "completed");
    assert_eq!(
        logged(&s, "session/set_config_option"),
        [json!({"sessionId": "fake-1", "configId": "mode", "value": "auto"})]
    );
    let record = s.host.state_value(SCOPE, "s2").unwrap();
    assert_eq!(record["waiting"], json!([]), "{record}");
}

/// After the turns of `s`: the agent's own `default` is in the record and
/// was told once, the chat still asks, and only the pick was sent.
async fn the_agents_change_stays(s: &Started, method: &str) {
    for turn in ["t1", "t2"] {
        assert_eq!(run(s, "s1", turn).await["status"], "completed");
    }
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(
        (&record["values"], &record["picks"]),
        (&json!({"mode": "default"}), &json!(["mode"]))
    );
    eventually("on-changed told the agent's change", || async {
        on_changed(s).iter().any(|c| value(c, "mode") == "default")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let told = on_changed(s);
    let told: Vec<&Value> = told
        .iter()
        .filter(|c| value(c, "mode") == "default")
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["asks"], true);
    assert_eq!(logged(s, method).len(), 1, "{:?}", s.methods());
}

#[tokio::test]
async fn what_the_agent_changed_itself_stays() {
    let legacy = json!({"availableModes": [{"id": "default", "name": "Default"}, {"id": "plan", "name": "Plan"}],
        "currentModeId": "default"});
    let session = json!({"sessionId": "leg-1", "modes": legacy});
    let back = json!({"sessionUpdate": "current_mode_update", "currentModeId": "default"});
    let script = json!({
        "answers": {"session/new": {"result": session}},
        "prompts": [{"updates": [back, msg("ok")]}, {"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("plan")).await.unwrap();
    the_agents_change_stays(&s, "session/set_mode").await;
}

#[tokio::test]
async fn what_the_agent_changed_itself_stays_on_v2() {
    let options = v2(modes("default", &["default", "plan"]));
    let session = json!({"sessionId": "fake-1", "configOptions": options});
    let back = option_update(options);
    let script = json!({
        "protocol": 2,
        "answers": {"session/new": {"result": session}},
        "prompts": [{"updates": [back, msg("ok")]}, {"updates": [msg("ok")]}],
    });
    let s = boot(script, support::wants_v2(), fast_run()).await;
    set(&s, "s1", "mode", json!("plan")).await.unwrap();
    the_agents_change_stays(&s, "session/set_config_option").await;
}

/// `options` as an update the agent sends in session `fake-1`.
fn session_update(options: Value) -> Value {
    let mut update = option_update(options);
    update["session"] = json!("fake-1");
    update
}

#[tokio::test]
async fn what_the_agent_said_while_opening_is_older_than_the_pick() {
    let two = ["default", "plan"];
    let session = json!({"sessionId": "fake-1", "configOptions": modes("default", &two)});
    let script = json!({
        "answers": {"session/new": {"result": session}},
        "before": {"session/new": [session_update(modes("default", &two))]},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("plan")).await.unwrap();
    for turn in ["t1", "t2"] {
        assert_eq!(run(&s, "s1", turn).await["status"], "completed");
    }
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["values"], json!({"mode": "plan"}), "{record}");
    let sent = json!({"sessionId": "fake-1", "configId": "mode", "value": "plan"});
    assert_eq!(logged(&s, "session/set_config_option"), [sent]);
}

#[tokio::test]
async fn what_the_agent_said_while_opening_keeps_the_settings_mode() {
    let two = ["default", "auto"];
    let session = json!({"sessionId": "fake-1", "configOptions": modes("default", &two)});
    let script = json!({
        "answers": {"session/new": {"result": session}},
        "before": {"session/new": [session_update(modes("default", &two))]},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({"mode": "auto"}), fast_run()).await;
    for turn in ["t1", "t2"] {
        assert_eq!(run(&s, "s1", turn).await["status"], "completed");
    }
    let record = s.host.state_value(SCOPE, "s1");
    assert!(
        record.as_ref().is_none_or(|r| r["values"] == json!({})),
        "{record:?}"
    );
    let sent = json!({"sessionId": "fake-1", "configId": "mode", "value": "auto"});
    assert_eq!(logged(&s, "session/set_config_option"), [sent]);
}

#[tokio::test]
async fn what_the_agent_said_before_the_mode_was_set_is_older_than_the_pick() {
    // A model change makes it say its mode, before or after its answer.
    for when in ["before", "after"] {
        let script = legacy_modes("default", json!({when: "session/set_config_option"}));
        let s = boot(script, json!({}), fast_run()).await;
        set(&s, "s1", "mode", json!("auto")).await.unwrap();
        s.turn("s1", "t1", json!({"model": "fake-fast"}))
            .await
            .unwrap();
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        let record = s.host.state_value(SCOPE, "s1").unwrap();
        assert_eq!(record["values"], json!({"mode": "auto"}), "{record}");
        assert!(on_changed(&s).iter().all(|c| value(c, "mode") == "auto"));
        assert_eq!(logged(&s, "session/set_config_option").len(), 1);
    }
}

#[tokio::test]
async fn a_pick_during_a_turn_waits_for_the_next_message() {
    let gate = tempfile::tempdir().unwrap();
    let gate = gate.path().join("go");
    let three = ["default", "auto", "plan"];
    let session = json!({"sessionId": "fake-1", "configOptions": modes("default", &three)});
    let script = json!({
        "answers": {"session/new": {"result": session}},
        "wait_for": {"session/prompt": gate},
        "prompts": [{"updates": [option_update(modes("plan", &three)), msg("ok")]}, {"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the prompt went out", || async {
        s.methods().iter().any(|m| m == "session/prompt")
    })
    .await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    std::fs::write(&gate, "").unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(logged(&s, "session/set_config_option").is_empty());
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["values"], json!({"mode": "auto"}));

    assert_eq!(run(&s, "s1", "t2").await["status"], "completed");
    assert_eq!(
        logged(&s, "session/set_config_option"),
        [json!({"sessionId": "fake-1", "configId": "mode", "value": "auto"})]
    );
}

#[tokio::test]
async fn a_new_process_gets_the_values_back() {
    let resumed = json!({"configOptions": modes("default", &["default", "auto"])});
    let script = json!({
        "answers": {"session/resume": {"result": resumed}},
        "prompts": [{"updates": [msg("ok")], "exit_after_end": 0}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    for turn in ["t1", "t2"] {
        assert_eq!(run(&s, "s1", turn).await["status"], "completed");
    }
    assert!(s.methods().iter().any(|m| m == "session/resume"));
    let sent = json!({"sessionId": "fake-1", "configId": "mode", "value": "auto"});
    assert_eq!(
        logged(&s, "session/set_config_option"),
        [sent.clone(), sent]
    );
}

#[tokio::test]
async fn a_resumed_session_that_lists_nothing_still_gets_the_mode() {
    let loads_only = json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}});
    let script = json!({
        "answers": {"initialize": {"result": loads_only}},
        "prompts": [{"updates": [msg("ok")], "exit_after_end": 0}],
    });
    let s = boot(script.clone(), json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    for turn in ["t1", "t2"] {
        assert_eq!(run(&s, "s1", turn).await["status"], "completed");
    }
    assert_eq!(logged(&s, "session/load").len(), 1);
    let sent = json!({"sessionId": "fake-1", "configId": "mode", "value": "auto"});
    assert_eq!(
        logged(&s, "session/set_config_option"),
        [sent.clone(), sent]
    );

    // The agent refuses the mode: the turn never runs without it.
    let mut refuses = script;
    refuses["answers"]["session/set_config_option"] =
        json!({"error": {"code": -32602, "message": "no such mode"}});
    s.agent.rewrite(refuses);
    assert_eq!(run(&s, "s1", "t3").await["status"], "failed");
    assert_eq!(logged(&s, "session/prompt").len(), 2);
}

#[tokio::test]
async fn a_resumed_session_that_lists_nothing_is_not_sent_the_settings_mode() {
    let loads_only = json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}});
    let script = json!({
        "answers": {"initialize": {"result": loads_only}},
        "prompts": [{"updates": [msg("ok")], "exit_after_end": 0}],
    });
    let s = boot(script, json!({"mode": "auto"}), fast_run()).await;
    for turn in ["t1", "t2"] {
        assert_eq!(run(&s, "s1", turn).await["status"], "completed");
    }
    assert_eq!(logged(&s, "session/load").len(), 1);
    // Only by the first turn, whose session listed it.
    assert_eq!(logged(&s, "session/set_config_option").len(), 1);

    // A reset does reach it.
    set(&s, "s1", "mode", json!("default")).await.unwrap();
    assert_eq!(run(&s, "s1", "t3").await["status"], "completed");
    s.host
        .invoke(RESET, json!({"session_id": "s1"}))
        .await
        .unwrap();
    assert_eq!(run(&s, "s1", "t4").await["status"], "completed");
    let sent = logged(&s, "session/set_config_option");
    assert_eq!(sent.last().unwrap()["value"], "auto", "{sent:?}");
    assert_eq!(sent.len(), 3, "{sent:?}");
}

/// `s` was booted with a mode of `default` and `auto`, and a switch `fast`
/// or none: `"on"` is a value of neither.
async fn a_lost_value_fails_or_is_skipped(s: &Started) {
    s.host.set_state_value(
        SCOPE,
        "s1",
        stored(json!({"mode": "plan"}), json!(["mode"])),
    );
    let failed = run(s, "s1", "t1").await;
    assert_eq!(failed["status"], "failed");
    assert_eq!(
        failed["reason"],
        "Fake has no mode \"plan\". It offers: default, auto. Pick a mode in the composer."
    );
    assert!(logged(s, "session/prompt").is_empty());

    let mut other = stored(json!({"fast": "on", "gone": true}), json!([]));
    other["session_id"] = json!("s2");
    s.host.set_state_value(SCOPE, "s2", other);
    assert_eq!(run(s, "s2", "t2").await["status"], "completed");
    assert!(logged(s, "session/set_config_option").is_empty());
}

#[tokio::test]
async fn a_mode_no_longer_offered_fails_the_turn() {
    let mut script = with_switch();
    script["prompts"] = says_ok()["prompts"].clone();
    let s = boot(script, json!({}), fast_run()).await;
    a_lost_value_fails_or_is_skipped(&s).await;
}

#[tokio::test]
async fn a_mode_no_longer_offered_fails_the_turn_on_v2() {
    let script = json!({"protocol": 2, "prompts": [{"updates": [msg("ok")]}]});
    let s = boot(script, support::wants_v2(), fast_run()).await;
    a_lost_value_fails_or_is_skipped(&s).await;
}

#[tokio::test]
async fn one_chats_mode_is_not_anothers_default() {
    let three = ["default", "auto", "plan"];
    let session = json!({"sessionId": "fake-1", "configOptions": modes("default", &three)});
    let script = json!({
        "answers": {
            "session/new": {"result": session},
            "session/set_config_option": {"result": {"configOptions": modes("auto", &three)}},
        },
        "prompts": [{"updates": [option_update(modes("plan", &three)), msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    // In `auto` by a pick, then in `plan` by the agent.
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    assert_eq!(value(&get(&s, "s1").await, "mode"), "plan");
    let view = s.host.invoke(GET, json!({})).await.unwrap();
    assert_eq!(value(&view, "mode"), "default");
}

#[tokio::test]
async fn a_picked_permission_option_that_is_gone_fails_whatever_its_id() {
    let s = boot(says_ok(), json!({}), fast_run()).await;
    let picked = stored(json!({"approval": "ask"}), json!(["approval"]));
    s.host.set_state_value(SCOPE, "s1", picked);
    let failed = run(&s, "s1", "t1").await;
    assert_eq!(failed["status"], "failed");
    assert_eq!(
        failed["reason"],
        "Fake has no approval \"ask\". Pick a mode in the composer."
    );
    assert!(logged(&s, "session/prompt").is_empty());
}

#[tokio::test]
async fn a_mode_nobody_picked_that_is_gone_gives_way_to_the_settings() {
    // The agent's own change, then no longer offered: never a failure.
    let lost = stored(json!({"mode": "plan"}), json!([]));
    let s = boot(says_ok(), json!({"mode": "auto"}), fast_run()).await;
    s.host.set_state_value(SCOPE, "s1", lost.clone());
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    let sent = json!({"sessionId": "fake-1", "configId": "mode", "value": "auto"});
    assert_eq!(logged(&s, "session/set_config_option"), [sent]);

    let s = boot(says_ok(), json!({}), fast_run()).await;
    s.host.set_state_value(SCOPE, "s1", lost);
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    assert!(logged(&s, "session/set_config_option").is_empty());
}

#[tokio::test]
async fn what_the_agent_says_while_a_set_runs_is_not_the_chats_change() {
    // A model change puts the agent back in its first mode.
    let script = legacy_modes("auto", json!({"before": "session/set_config_option"}));
    let s = boot(script, json!({}), fast_run()).await;
    s.host.set_state_value(
        SCOPE,
        "s1",
        stored(json!({"mode": "auto"}), json!(["mode"])),
    );
    s.turn("s1", "t1", json!({"model": "fake-fast"}))
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["values"], json!({"mode": "auto"}), "{record}");
    let sent = json!({"sessionId": "fake-1", "modeId": "auto"});
    assert_eq!(logged(&s, "session/set_mode"), [sent]);
}

#[tokio::test]
async fn what_the_agent_said_while_this_turn_opened_it_is_not_the_chats_change() {
    let two = ["default", "auto"];
    let session = json!({"sessionId": "fake-1", "configOptions": modes("default", &two)});
    let script = json!({
        "answers": {"session/new": {"result": session}},
        "before": {"session/new": [session_update(modes("auto", &two))]},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    s.host.set_state_value(
        SCOPE,
        "s1",
        stored(json!({"mode": "default"}), json!(["mode"])),
    );
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["values"], json!({"mode": "default"}), "{record}");
    // Read before anything is set: the session is in `auto`, so `default` goes out.
    let sent = json!({"sessionId": "fake-1", "configId": "mode", "value": "default"});
    assert_eq!(logged(&s, "session/set_config_option"), [sent]);
}

#[tokio::test]
async fn a_mode_the_agent_did_not_take_fails_the_turn() {
    let two = ["default", "auto"];
    let script = json!({
        "answers": {"session/set_config_option": {"result": {"configOptions": modes("default", &two)}}},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    let failed = run(&s, "s1", "t1").await;
    assert_eq!(failed["status"], "failed");
    assert_eq!(
        failed["reason"],
        "Fake did not take the mode \"auto\": it reports \"default\". Pick a mode in the composer."
    );
    assert!(logged(&s, "session/prompt").is_empty());
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["waiting"], json!(["mode"]), "{record}");
}

#[tokio::test]
async fn what_the_agent_says_after_its_answer_is_newer_than_the_answer() {
    let two = ["default", "auto"];
    // One write holds both lines, so both are here when the turn reads the answer.
    let answer =
        json!({"jsonrpc": "2.0", "id": 3, "result": {"configOptions": modes("auto", &two)}});
    let told = json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "fake-1", "update": option_update(modes("default", &two))}});
    let script = json!({
        "answers": {"session/set_config_option": {"hang": true}},
        "before": {"session/set_config_option": [format!("{answer}\n{told}\n")]},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    let failed = run(&s, "s1", "t1").await;
    assert_eq!(
        failed["reason"],
        "Fake did not take the mode \"auto\": it reports \"default\". Pick a mode in the composer."
    );
    assert!(logged(&s, "session/prompt").is_empty());
}

#[tokio::test]
async fn a_set_that_leaves_the_mode_no_choice_fails_the_turn() {
    let model = select("model", "fake-smart", &["fake-fast", "fake-smart"]);
    for (listed, reason) in [
        (
            modes("default", &["default"]),
            "Fake did not take the mode \"auto\": it reports \"default\". Pick a mode in the composer.",
        ),
        (
            json!([model]),
            "Fake has no mode \"auto\". Pick a mode in the composer.",
        ),
    ] {
        let script = json!({
            "answers": {"session/set_config_option": {"result": {"configOptions": listed}}},
            "prompts": [{"updates": [msg("ok")]}],
        });
        let s = boot(script, json!({}), fast_run()).await;
        set(&s, "s1", "mode", json!("auto")).await.unwrap();
        let failed = run(&s, "s1", "t1").await;
        assert_eq!(failed["reason"], reason, "{failed}");
        assert!(logged(&s, "session/prompt").is_empty());
    }
}

#[tokio::test]
async fn legacy_modes_do_not_speak_for_a_mode_option_that_is_gone() {
    let model = select("model", "fake-smart", &["fake-fast", "fake-smart"]);
    let both = [
        model.clone(),
        select("mode", "default", &["default", "auto"]),
    ];
    let available = json!([{"id": "default", "name": "Default"}, {"id": "auto", "name": "Auto"}]);
    for legacy in [
        json!({"availableModes": available}),
        json!({"availableModes": available, "currentModeId": "auto"}),
    ] {
        let session = json!({"sessionId": "fake-1", "configOptions": both, "modes": legacy});
        let script = json!({
            "answers": {
                "session/new": {"result": session},
                "session/set_config_option": {"result": {"configOptions": [model]}},
            },
            "prompts": [{"updates": [msg("ok")]}],
        });
        let s = boot(script, json!({}), fast_run()).await;
        set(&s, "s1", "mode", json!("auto")).await.unwrap();
        let failed = run(&s, "s1", "t1").await;
        assert_eq!(
            failed["reason"], "Fake has no mode \"auto\". Pick a mode in the composer.",
            "{failed}"
        );
        assert!(logged(&s, "session/prompt").is_empty());
    }
}

#[tokio::test]
async fn legacy_modes_do_not_speak_for_a_mode_taken_from_the_shared_list() {
    let model = select("model", "fake-smart", &["fake-fast", "fake-smart"]);
    let both = [
        model.clone(),
        select("mode", "default", &["default", "auto"]),
    ];
    let first = json!({
        "answers": {"session/new": {"result": {"sessionId": "fake-1", "configOptions": both}}},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(first, json!({}), fast_run()).await;
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    // The next chat's session lists no options, and its one legacy mode is no chat option.
    let alone = json!({"availableModes": [{"id": "auto", "name": "Auto"}]});
    let session = json!({"sessionId": "fake-2", "modes": alone});
    s.agent.rewrite(json!({
        "answers": {
            "session/new": {"result": session},
            "session/set_config_option": {"result": {"configOptions": [model]}},
        },
        "prompts": [{"updates": [msg("ok")]}],
    }));
    set(&s, "s2", "mode", json!("auto")).await.unwrap();
    let failed = run(&s, "s2", "t1").await;
    assert_eq!(logged(&s, "session/set_config_option").len(), 1);
    assert_eq!(
        failed["reason"], "Fake has no mode \"auto\". Pick a mode in the composer.",
        "{failed}"
    );
    assert_eq!(logged(&s, "session/prompt").len(), 1);
}

/// An agent like pi-acp, which builds both its legacy `modes` and its
/// `thought_level` option from pi's thinking levels; its `set_mode` sets the level.
fn thinking_levels_as_modes() -> Value {
    let levels = ["off", "low", "medium", "high", "xhigh", "max"];
    let as_modes: Vec<Value> = (levels.iter())
        .map(|id| json!({"id": id, "name": format!("Thinking: {id}"), "description": null}))
        .collect();
    let mut thinking = select("thought_level", "medium", &levels);
    thinking["name"] = json!("Thinking");
    let session = json!({"sessionId": "fake-1",
        "configOptions": [select("model", "fake-smart", &["fake-fast", "fake-smart"]), thinking],
        "modes": {"currentModeId": "medium", "availableModes": as_modes}});
    json!({
        "answers": {"session/new": {"result": session}},
        "prompts": [{"updates": [msg("ok")]}],
    })
}

#[tokio::test]
async fn thinking_levels_sent_as_legacy_modes_are_no_mode_of_the_chat() {
    let s = boot(
        thinking_levels_as_modes(),
        json!({"mode": "high"}),
        fast_run(),
    )
    .await;
    assert_eq!(get(&s, "s1").await["options"], json!([]));
    assert_eq!(
        set(&s, "s1", "mode", json!("high")).await.unwrap_err(),
        "Fake has no option \"mode\"."
    );
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    // The entry's `mode` would set the thinking level behind the chat's effort.
    assert!(logged(&s, "session/set_mode").is_empty());
    assert!(logged(&s, "session/set_config_option").is_empty());
}

#[tokio::test]
async fn a_thinking_level_a_chat_picked_as_its_mode_before_is_skipped() {
    let s = boot(thinking_levels_as_modes(), json!({}), fast_run()).await;
    let picked = stored(json!({"mode": "high"}), json!(["mode"]));
    s.host.set_state_value(SCOPE, "s1", picked);
    for turn in ["t1", "t2"] {
        let done = run(&s, "s1", turn).await;
        assert_eq!(done["status"], "completed", "{done}");
    }
    assert!(logged(&s, "session/set_mode").is_empty());
    assert!(logged(&s, "session/set_config_option").is_empty());
    // The pick still asks, as it did when it was offered.
    assert_eq!(get(&s, "s1").await["asks"], true);
}

#[tokio::test]
async fn a_real_mode_option_beside_thinking_levels_as_modes_the_agent_did_not_take_fails_the_turn()
{
    let mut script = thinking_levels_as_modes();
    let session = &mut script["answers"]["session/new"]["result"];
    let options = session["configOptions"].as_array_mut().unwrap();
    options.push(select("mode", "default", &["default", "plan"]));
    let kept = json!({"configOptions": options.clone()});
    script["answers"]["session/set_config_option"] = json!({"result": kept});
    let s = boot(script, json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("plan")).await.unwrap();
    let failed = run(&s, "s1", "t1").await;
    assert_eq!(
        failed["reason"],
        "Fake did not take the mode \"plan\": it reports \"default\". Pick a mode in the composer.",
        "{failed}"
    );
    assert!(logged(&s, "session/prompt").is_empty());
}

#[tokio::test]
async fn an_agent_that_says_it_kept_its_mode_is_asked_twice_then_fails_the_turn() {
    let s = boot(
        legacy_modes("default", json!({"before": "session/set_mode"})),
        json!({}),
        fast_run(),
    )
    .await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    let failed = run(&s, "s1", "t1").await;
    assert_eq!(
        failed["reason"],
        "Fake did not take the mode \"auto\": it reports \"default\". Pick a mode in the composer."
    );
    assert_eq!(logged(&s, "session/set_mode").len(), 2);
    assert!(logged(&s, "session/prompt").is_empty());
}

#[tokio::test]
async fn the_settings_mode_is_taken_at_the_agents_word() {
    let s = boot(
        legacy_modes("default", json!({"before": "session/set_mode"})),
        json!({"mode": "auto"}),
        fast_run(),
    )
    .await;
    for turn in ["t1", "t2"] {
        assert_eq!(run(&s, "s1", turn).await["status"], "completed");
    }
    assert_eq!(logged(&s, "session/set_mode").len(), 1);
}

#[tokio::test]
async fn a_mode_the_agent_adds_and_enters_is_told_with_its_name() {
    let added = option_update(modes("plan", &["default", "auto", "plan"]));
    let script = json!({"prompts": [{"updates": [added, msg("ok")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    eventually("on-changed told the new mode", || async {
        !on_changed(&s).is_empty()
    })
    .await;
    let told = &on_changed(&s)[0];
    assert_eq!(value(told, "mode"), "plan");
    let names = told["options"][0]["values"].as_array().unwrap();
    assert!(names.iter().any(|v| v["value"] == "plan"), "{told}");
}

#[tokio::test]
async fn the_settings_mode_the_agent_reports_is_not_the_chats_change() {
    let two = ["default", "auto"];
    let list = |mode: &str, fast: bool| {
        json!([
            select("model", "fake-smart", &["fake-fast", "fake-smart"]),
            select("mode", mode, &two),
            {"id": "fast", "name": "Fast", "type": "boolean", "currentValue": fast},
        ])
    };
    // Each set is answered with the list as it was; the prompt reports the sets.
    let script = json!({
        "answers": {
            "session/new": {"result": {"sessionId": "fake-1", "configOptions": list("default", false)}},
            "session/set_config_option": {"result": {"configOptions": list("default", false)}},
        },
        "prompts": [{"updates": [option_update(list("auto", true)), msg("ok")]}],
    });
    let s = boot(script, json!({"mode": "auto"}), fast_run()).await;
    s.host
        .set_state_value(SCOPE, "s1", stored(json!({"fast": true}), json!([])));
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["values"], json!({"fast": true}), "{record}");
}

#[tokio::test]
async fn a_pick_no_longer_offered_no_longer_waits() {
    let s = boot(with_switch(), json!({}), fast_run()).await;
    let mut lost = stored(json!({"fast": "on"}), json!([]));
    lost["waiting"] = json!(["fast"]);
    s.host.set_state_value(SCOPE, "s1", lost);
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["waiting"], json!([]), "{record}");
}

#[tokio::test]
async fn a_pick_while_the_turn_sets_options_still_waits() {
    let gate = tempfile::tempdir().unwrap();
    let gate = gate.path().join("go");
    let script = json!({
        "wait_for": {"session/set_config_option": gate},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the set went out", || async {
        s.methods().iter().any(|m| m == "session/set_config_option")
    })
    .await;
    set(&s, "s1", "mode", json!("default")).await.unwrap();
    std::fs::write(&gate, "").unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(
        (&record["values"], &record["waiting"]),
        (&json!({"mode": "default"}), &json!(["mode"]))
    );
}

#[tokio::test]
async fn a_reset_reaches_the_agent_with_the_next_message() {
    let mut script = with_switch();
    script["prompts"] = json!([{"updates": [msg("ok")]}]);
    let s = boot(script, json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    set(&s, "s1", "fast", json!(true)).await.unwrap();
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    s.host
        .invoke(RESET, json!({"session_id": "s1"}))
        .await
        .unwrap();
    assert_eq!(run(&s, "s1", "t2").await["status"], "completed");
    // The settings name no mode: back to what a new session starts with.
    let sent =
        |id: &str, value: Value| json!({"sessionId": "fake-1", "configId": id, "value": value});
    let switch = |on: bool| json!({"sessionId": "fake-1", "configId": "fast", "type": "boolean", "value": on});
    assert_eq!(
        logged(&s, "session/set_config_option"),
        [
            switch(true),
            sent("mode", json!("auto")),
            switch(false),
            sent("mode", json!("default")),
        ]
    );
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["waiting"], json!([]), "{record}");
}

#[tokio::test]
async fn the_mode_is_set_last() {
    let two = ["read-only", "auto"];
    let list = |mode: &str, fast: bool| {
        json!([
            select("model", "fake-smart", &["fake-fast", "fake-smart"]),
            select("mode", mode, &two),
            {"id": "fast", "name": "Fast", "type": "boolean", "currentValue": fast},
        ])
    };
    let answer = |mode: &str, fast: bool| json!({"result": {"configOptions": list(mode, fast)}});
    // Setting `fast` puts the agent back in its first mode, a looser one.
    let script = json!({
        "answers": {
            "session/new": {"result": {"sessionId": "fake-1", "configOptions": list("read-only", false)}},
            "session/set_config_option": [answer("auto", true), answer("read-only", true)],
        },
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({"mode": "read-only"}), fast_run()).await;
    s.host
        .set_state_value(SCOPE, "s1", stored(json!({"fast": true}), json!([])));
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    let set = logged(&s, "session/set_config_option");
    let ids: Vec<&Value> = set.iter().map(|p| &p["configId"]).collect();
    assert_eq!(ids, ["fast", "mode"], "{set:?}");
}

#[tokio::test]
async fn a_reset_default_the_session_does_not_offer_is_skipped() {
    let list = |mode: &str, modes: &[&str]| {
        json!({"configOptions": [
            select("model", "fake-smart", &["fake-fast", "fake-smart"]),
            select("mode", mode, modes),
        ]})
    };
    let first = ["default", "auto"];
    let mut session = list("default", &first);
    session["sessionId"] = json!("fake-1");
    // The second set of a session brings other modes, which the agent's shared list takes.
    let script = json!({
        "answers": {
            "session/new": {"result": session},
            "session/set_config_option": [
                {"result": list("auto", &first)},
                {"result": list("strict", &["strict", "plan"])},
            ],
        },
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    for chat in ["s1", "s2"] {
        set(&s, chat, "mode", json!("auto")).await.unwrap();
        assert_eq!(run(&s, chat, "t1").await["status"], "completed");
    }
    set(&s, "s2", "mode", json!("default")).await.unwrap();
    run(&s, "s2", "t2").await;
    s.host
        .invoke(RESET, json!({"session_id": "s1"}))
        .await
        .unwrap();
    assert_eq!(get(&s, "s1").await["options"][0]["value"], "strict");
    let ended = run(&s, "s1", "t2").await;
    assert_eq!(ended["status"], "completed", "{ended}");
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["waiting"], json!([]), "{record}");
}

#[tokio::test]
async fn a_settings_mode_outside_modes_that_are_no_chat_option_fails_the_turn() {
    let listed = |modes: &[&str]| json!({"sessionId": "fake-1", "configOptions": [select("mode", "default", modes)]});
    // v2 cannot set legacy modes, so a chat does not offer them.
    let legacy = json!({"sessionId": "fake-1", "modes": {"currentModeId": "default",
        "availableModes": [{"id": "default", "name": "Default"}, {"id": "auto", "name": "Auto"}]}});
    for (protocol, session, offers) in [
        (1, listed(&["default"]), "default"),
        (1, listed(&[]), ""),
        (2, legacy, "default, auto"),
    ] {
        let script = json!({
            "protocol": protocol,
            "answers": {"session/new": {"result": session}},
            "prompts": [{"updates": [msg("ok")]}],
        });
        let mut entry = match protocol {
            2 => support::wants_v2(),
            _ => json!({}),
        };
        entry["mode"] = json!("plan");
        let s = boot(script, entry, fast_run()).await;
        let failed = run(&s, "s1", "t1").await;
        assert_eq!(failed["status"], "failed", "{failed}");
        assert_eq!(
            failed["reason"],
            format!("Fake has no mode \"plan\". It offers: {offers}.")
        );
        assert!(logged(&s, "session/prompt").is_empty());
    }
}

const CODEX: [&str; 5] = [
    "read-only",
    "workspace-write",
    "agent",
    "agent-full-access",
    LOCKED,
];
/// A permission profile of the person's, as Codex's adapter offers it.
const LOCKED: &str = "permission-profile:locked";
const GATE: &str = "approval::get-settings";

/// An agent with Codex's modes that starts in `start`, one that keeps the
/// mode it is given, and answers each prompt.
fn codex(start: &str) -> Value {
    let session = json!({"sessionId": "fake-1", "configOptions": [select("mode", start, &CODEX)]});
    json!({
        "answers": {"session/new": {"result": session}},
        "prompts": [{"updates": [msg("ok")]}],
    })
}

/// `script` in chats that follow their permission mode, `chat` for now.
async fn following(script: Value, entry: Value, chat: &str) -> Started {
    let s = boot_with(script, entry, json!({"auto_allow": null}), fast_run(), None).await;
    on(&s, chat);
    s
}

fn on(s: &Started, chat: &str) {
    let settings = json!({"settings": {"mode": chat}, "source": "stored"});
    s.host.answer(GATE, settings);
}

/// What the harness is told of a new chat: left out where its permission mode
/// sets nothing.
async fn told_to_follow(s: &Started) -> bool {
    let described = s.host.invoke("acp-fake::harness::describe", json!({}));
    let capabilities = described.await.unwrap()["capabilities"].clone();
    match capabilities.get("mode_follows") {
        Some(follows) => {
            assert_eq!(follows, true);
            true
        }
        None => false,
    }
}

/// Each mode the agent was given, in order.
fn given(s: &Started) -> Vec<String> {
    let sets = logged(s, "session/set_config_option");
    let modes = sets.iter().filter(|set| set["configId"] == "mode");
    modes
        .map(|set| set["value"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn the_chats_permission_mode_sets_the_agents_before_the_prompt() {
    for (chat, start, wanted) in [
        ("manual", "agent", Some("read-only")),
        ("manual", "agent-full-access", Some("read-only")),
        ("manual", "workspace-write", Some("read-only")),
        ("auto", "agent-full-access", Some("agent")),
        // In force already, or the start mode to leave alone.
        ("manual", "read-only", None),
        ("auto", "agent", None),
        ("full", "agent", None),
        ("full", "agent-full-access", None),
        // Started stricter than the chat asks for: it stays so.
        ("auto", "read-only", None),
        ("auto", "workspace-write", None),
        ("manual", LOCKED, None),
        ("auto", LOCKED, None),
    ] {
        let s = following(codex(start), json!({}), chat).await;
        assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
        assert_eq!(given(&s), Vec::from_iter(wanted), "{chat}, {start}");
        let methods = s.methods();
        let set = methods
            .iter()
            .position(|m| m == "session/set_config_option");
        let prompt = methods.iter().position(|m| m == "session/prompt");
        assert!(set < prompt, "{methods:?}");
        let view = get(&s, "s1").await;
        assert_eq!(
            value(&view, "mode"),
            wanted.unwrap_or(start),
            "{chat}, {start}"
        );
        let own = start == LOCKED || (chat, start) == ("auto", "read-only");
        assert_eq!(view["mode_follows"], !own, "{chat}, {start}");
        assert_eq!(told_to_follow(&s).await, !own, "{chat}, {start}");
        assert_eq!(view["chosen"], false);
    }
}

#[tokio::test]
async fn a_change_of_the_chats_mode_reaches_the_agent_with_the_next_turn() {
    let s = following(codex("agent-full-access"), json!({}), "manual").await;
    run(&s, "s1", "t1").await;
    on(&s, "auto");
    run(&s, "s1", "t2").await;
    // Back to the mode it started in, once.
    on(&s, "full");
    run(&s, "s1", "t3").await;
    run(&s, "s1", "t4").await;
    on(&s, "manual");
    run(&s, "s1", "t5").await;
    let modes = ["read-only", "agent", "agent-full-access", "read-only"];
    assert_eq!(given(&s), modes);
}

/// Prevents: an update that changes what a chat asks about while its
/// permission mode stays the same.
#[tokio::test]
async fn a_chat_on_manual_from_before_keeps_its_mode_until_it_ran_on_another() {
    for (other, its_mode) in [("auto", "agent"), ("full", "agent-full-access")] {
        let s = following(codex("agent-full-access"), json!({}), "manual").await;
        run(&s, "s1", "t1").await;
        let mut row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
        assert_eq!(row["asks_edits"], true);
        // As the worker before this kept it.
        row.as_object_mut().unwrap().remove("asks_edits");
        s.host.set_state_value(SESSION_SCOPE, "s1", row);

        run(&s, "s1", "t2").await;
        run(&s, "s1", "t3").await;
        assert_eq!(given(&s), ["read-only", "workspace-write"]);
        let view = get(&s, "s1").await;
        assert_eq!(value(&view, "mode"), "workspace-write");
        assert_eq!(view["mode_follows"], true);
        // A new chat beside it asks.
        run(&s, "s2", "t4").await;
        assert_eq!(value(&get(&s, "s2").await, "mode"), "read-only");

        on(&s, other);
        run(&s, "s1", "t5").await;
        on(&s, "manual");
        run(&s, "s1", "t6").await;
        let modes = [
            "read-only",
            "workspace-write",
            "read-only",
            its_mode,
            "read-only",
        ];
        assert_eq!(given(&s), modes, "{other}");
    }
}

#[tokio::test]
async fn a_written_out_auto_allow_leaves_the_agents_mode_alone() {
    for level in [json!(true), json!("edits"), json!(false)] {
        let top = json!({"auto_allow": level});
        let s = boot_with(codex("agent-full-access"), json!({}), top, fast_run(), None).await;
        on(&s, "manual");
        assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
        assert_eq!(given(&s), Vec::<String>::new(), "{level}");
        assert_eq!(get(&s, "s1").await["mode_follows"], false);
        assert!(!told_to_follow(&s).await, "{level}");
    }
}

#[tokio::test]
async fn a_level_written_out_later_gives_the_agent_its_start_mode_back() {
    let s = following(codex("agent-full-access"), json!({}), "manual").await;
    run(&s, "s1", "t1").await;
    let all = json!({"agents": {"fake": s.agent.entry()}, "auto_allow": true});
    s.manager.apply_config(RawConfig::from_value(&all)).await;
    run(&s, "s1", "t2").await;
    assert_eq!(given(&s), ["read-only", "agent-full-access"]);
}

/// The strict fallback of the settings must not leave Codex asking nobody.
#[tokio::test]
async fn settings_that_cannot_be_read_keep_the_chats_mode_in_force() {
    let s = following(codex("agent-full-access"), json!({}), "manual").await;
    run(&s, "s1", "t1").await;
    assert_eq!(given(&s), ["read-only"]);

    reload(&s.manager, Err("timeout".into())).await;
    run(&s, "s1", "t2").await;
    assert_eq!(given(&s), ["read-only"]);
    let view = get(&s, "s1").await;
    assert_eq!(value(&view, "mode"), "read-only");
    assert_eq!(view["mode_follows"], true);
    assert_eq!(view["auto_allow"], false);

    let level = |level: Value| json!({"agents": {"fake": s.agent.entry()}, "auto_allow": level});
    let mistyped = RawConfig::from_value(&level(json!("Chat")));
    s.manager.apply_config(mistyped).await;
    run(&s, "s1", "t3").await;
    assert_eq!(given(&s), ["read-only"]);

    // `false` written out leaves the mode to Codex, as before.
    let off = RawConfig::from_value(&level(json!(false)));
    s.manager.apply_config(off).await;
    run(&s, "s1", "t4").await;
    assert_eq!(given(&s), ["read-only", "agent-full-access"]);
}

/// The change it missed may have been the one that turned `true` off.
#[tokio::test]
async fn a_failed_reload_after_allow_all_gives_the_agent_the_chats_mode() {
    let all = json!({"auto_allow": true});
    let s = boot_with(codex("agent-full-access"), json!({}), all, fast_run(), None).await;
    on(&s, "manual");
    run(&s, "s1", "t1").await;
    assert_eq!(given(&s), Vec::<String>::new());
    reload(&s.manager, Err("timeout".into())).await;
    run(&s, "s1", "t2").await;
    assert_eq!(given(&s), ["read-only"]);
}

#[tokio::test]
async fn a_message_after_the_chats_mode_changed_waits_for_the_next_turn() {
    let session = json!({"sessionId": "fake-1",
        "configOptions": v2(json!([select("mode", "agent", &CODEX)]))});
    let script = json!({
        "protocol": 2,
        "answers": {"session/new": {"result": session}},
        "prompts": [{"updates": [msg("before")], "steer": {"after": [msg("after")]}}],
    });
    let s = following(script, support::wants_v2(), "full").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the first reply", || async {
        let entries = s.host.transcript("s1");
        entries.iter().any(|e| e["id"] == "e_t1_1_assistant")
    })
    .await;
    let steer = || async {
        let text = json!([{"type": "text", "text": "also this"}]);
        let payload = json!({"session_id": "s1", "turn_id": "t1", "harness": "acp-fake",
            "message": {"role": "user", "content": text, "timestamp": 0},
            "user_entry_id": "e_steered", "_caller_worker_id": "w"});
        let id = "acp-fake::harness::steer";
        s.host.invoke(id, payload).await.unwrap()
    };
    on(&s, "manual");
    let refused = steer().await;
    assert_eq!(refused["accepted"], false, "{refused}");
    let why = "the chat's permission mode changed, which the next turn takes on";
    assert_eq!(refused["reason"], why);
    // Auto gives this Codex the mode it is in already.
    on(&s, "auto");
    assert_eq!(steer().await, json!({"accepted": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(logged(&s, "session/prompt").len(), 2);
}

#[tokio::test]
async fn a_picked_mode_and_the_entrys_win_over_the_chats() {
    let s = following(codex("agent"), json!({}), "manual").await;
    set(&s, "s1", "mode", json!("agent-full-access"))
        .await
        .unwrap();
    run(&s, "s1", "t1").await;
    // Back to the settings: the chat's permission mode sets it again.
    s.host
        .invoke(RESET, json!({"session_id": "s1"}))
        .await
        .unwrap();
    run(&s, "s1", "t2").await;
    assert_eq!(given(&s), ["agent-full-access", "read-only"]);
    // One chat's pick says nothing about the next chat.
    set(&s, "s1", "mode", json!("agent-full-access"))
        .await
        .unwrap();
    assert!(told_to_follow(&s).await);

    let s = following(
        codex("agent"),
        json!({"mode": "agent-full-access"}),
        "manual",
    )
    .await;
    run(&s, "s1", "t1").await;
    assert_eq!(given(&s), ["agent-full-access"]);
    assert_eq!(get(&s, "s1").await["mode_follows"], false);
    assert!(!told_to_follow(&s).await);
}

#[tokio::test]
async fn without_the_gate_or_codexs_modes_the_agent_keeps_its_own() {
    let s = following(codex("agent"), json!({}), "manual").await;
    let gone = "remote error (function_not_found): Function approval::get-settings not found in namespace default.";
    s.host.answer_with(GATE, move |_| Err(gone.into()));
    run(&s, "s1", "t1").await;
    assert_eq!(given(&s), Vec::<String>::new());
    assert_eq!(get(&s, "s1").await["mode_follows"], false);

    // The fake agent's own modes, `default` and `auto`.
    let script = json!({"prompts": [{"updates": [msg("ok")]}]});
    let s = following(script, json!({}), "manual").await;
    run(&s, "s1", "t1").await;
    assert_eq!(given(&s), Vec::<String>::new());
    assert_eq!(get(&s, "s1").await["mode_follows"], false);
    assert!(!told_to_follow(&s).await);
}

#[tokio::test]
async fn a_gate_that_fails_counts_as_manual() {
    let s = following(codex("agent"), json!({}), "full").await;
    s.host.answer_with(GATE, |_| {
        Err("remote error (invocation_failed): state is away".into())
    });
    run(&s, "s1", "t1").await;
    assert_eq!(given(&s), ["read-only"]);
}

#[tokio::test]
async fn an_agent_that_does_not_take_the_chats_mode_gets_no_prompt() {
    let mut script = codex("agent");
    let kept = json!({"configOptions": [select("mode", "agent", &CODEX)]});
    script["answers"]["session/set_config_option"] = json!({"result": kept});
    let s = following(script, json!({}), "manual").await;
    let failed = run(&s, "s1", "t1").await;
    assert_eq!(failed["status"], "failed");
    assert_eq!(
        failed["reason"],
        "Fake did not take the mode \"read-only\": it reports \"agent\". Pick a mode in the composer."
    );
    assert!(logged(&s, "session/prompt").is_empty());
}

#[tokio::test]
async fn a_reopened_session_is_set_again_also_with_the_gate_gone() {
    // The agent exits after each turn, and lists nothing when loaded again.
    let mut script = codex("agent");
    script["answers"]["initialize"] =
        json!({"result": {"protocolVersion": 1, "agentCapabilities": {"loadSession": true}}});
    script["prompts"][0]["exit_after_end"] = json!(0);
    let s = following(script, json!({}), "manual").await;
    run(&s, "s1", "t1").await;
    let gone = "remote error (function_not_found): Function approval::get-settings not found in namespace default.";
    s.host.answer_with(GATE, move |_| Err(gone.into()));
    run(&s, "s1", "t2").await;
    assert_eq!(logged(&s, "session/load").len(), 1);
    assert_eq!(given(&s), ["read-only", "read-only"]);
    assert_eq!(value(&get(&s, "s1").await, "mode"), "read-only");

    // Back on Full it returns to the mode it started in.
    let full = json!({"settings": {"mode": "full"}, "source": "stored"});
    s.host.answer_with(GATE, move |_| Ok(full.clone()));
    run(&s, "s1", "t3").await;
    assert_eq!(given(&s).last().unwrap(), "agent");
    assert_eq!(value(&get(&s, "s1").await, "mode"), "agent");
}

#[tokio::test]
async fn a_picked_collaboration_mode_leaves_the_mode_to_the_chat() {
    let mut script = codex("agent");
    let options = &mut script["answers"]["session/new"]["result"]["configOptions"];
    let plan = select("collaboration_mode", "default", &["default", "plan"]);
    options.as_array_mut().unwrap().push(plan);
    let s = following(script, json!({}), "manual").await;
    let plan = json!("plan");
    let view = set(&s, "s1", "collaboration_mode", plan).await.unwrap();
    assert_eq!(view["asks"], true);
    assert_eq!(view["mode_follows"], true);
    run(&s, "s1", "t1").await;
    assert_eq!(given(&s), ["read-only"]);
}

// Prevents: a model's view that shows the mode the agent starts in while the
// chat's decides, before the first turn, after one or after a reset.
#[tokio::test]
async fn a_models_view_shows_the_mode_the_chat_sets() {
    let mut script = codex("agent-full-access");
    let options = &mut script["answers"]["session/new"]["result"]["configOptions"];
    let models = select("model", "big", &["big", "small"]);
    options.as_array_mut().unwrap().push(models);
    let s = following(script, json!({}), "manual").await;
    let ask = |id: &'static str, model: &str, mut payload: Value| {
        payload["session_id"] = json!("s1");
        payload["model"] = json!(model);
        s.host.invoke(id, payload)
    };
    let shown = |view: &Value| (value(view, "mode"), view["mode_follows"].clone());
    let by_chat = (json!("read-only"), json!(true));
    let picked = (json!("agent-full-access"), json!(false));
    for turn in [None, Some("t1")] {
        if let Some(turn) = turn {
            assert_eq!(run(&s, "s1", turn).await["status"], "completed");
        }
        // The agent is in `big`; what it has in `small` it never said.
        for model in ["big", "small"] {
            let view = ask(GET, model, json!({})).await.unwrap();
            assert_eq!(shown(&view), by_chat, "{model}, {turn:?}");
            let pick = json!({"id": "mode", "value": "agent-full-access"});
            let view = ask(SET, model, pick).await.unwrap();
            assert_eq!(shown(&view), picked, "{model}, {turn:?}");
            let view = ask(RESET, model, json!({})).await.unwrap();
            assert_eq!(shown(&view), by_chat, "{model}, {turn:?}");
            assert_eq!(view["model"], model);
        }
    }
    assert_eq!(given(&s), ["read-only"]);
}

#[tokio::test]
async fn a_new_agent_session_with_the_gate_gone_is_still_set() {
    let s = following(codex("agent"), json!({}), "manual").await;
    run(&s, "s1", "t1").await;
    let gone = "remote error (function_not_found): Function approval::get-settings not found in namespace default.";
    s.host.answer_with(GATE, move |_| Err(gone.into()));
    // Another launch: the conversation starts a new agent session.
    let mut entry = s.agent.entry();
    entry["env"]["ANOTHER"] = json!("1");
    let config = json!({"agents": {"fake": entry}});
    s.manager.apply_config(RawConfig::from_value(&config)).await;
    eventually("the changed agent was probed", || async {
        s.manager.cache("fake").await.is_some()
    })
    .await;
    let before = logged(&s, "session/new").len();
    run(&s, "s1", "t2").await;
    assert_eq!(logged(&s, "session/new").len(), before + 1);
    assert_eq!(given(&s), ["read-only", "read-only"]);
}

#[tokio::test]
async fn a_reset_returns_to_the_mode_this_session_started_in() {
    let s = following(codex(LOCKED), json!({}), "manual").await;
    run(&s, "s1", "t1").await;
    // Another chat's session starts in another mode, as in another folder.
    s.agent.rewrite(codex("agent"));
    run(&s, "s2", "t2").await;
    assert_eq!(value(&get(&s, "s1").await, "mode"), LOCKED);
    set(&s, "s1", "mode", json!("read-only")).await.unwrap();
    run(&s, "s1", "t3").await;
    s.host
        .invoke(RESET, json!({"session_id": "s1"}))
        .await
        .unwrap();
    run(&s, "s1", "t4").await;
    assert_eq!(given(&s), ["read-only", "read-only", LOCKED]);
}

#[tokio::test]
async fn back_on_full_a_mode_the_agent_took_itself_does_not_return() {
    let mut script = codex("agent");
    let own = json!([select("mode", "agent-full-access", &CODEX)]);
    script["prompts"] = json!([
        {"updates": [option_update(own), msg("ok")]},
        {"updates": [msg("ok")]},
    ]);
    let s = following(script, json!({}), "manual").await;
    run(&s, "s1", "t1").await;
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["values"]["mode"], "agent-full-access", "{record}");
    on(&s, "full");
    for turn in ["t2", "t3"] {
        run(&s, "s1", turn).await;
        assert_eq!(given(&s), ["read-only", "agent"], "{turn}");
    }
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["values"], json!({}), "{record}");
}

/// Another chat's session brought the agent's shared list one without a mode.
#[tokio::test]
async fn a_reset_reaches_the_agent_when_its_last_list_had_no_mode() {
    let s = boot(says_ok(), json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    run(&s, "s1", "t1").await;
    let bare = json!({"sessionId": "fake-2", "configOptions": [
        select("model", "fake-smart", &["fake-fast", "fake-smart"]),
    ]});
    s.agent.rewrite(json!({
        "answers": {"session/new": {"result": bare}},
        "prompts": [{"updates": [msg("ok")]}],
    }));
    run(&s, "s2", "t2").await;
    let reset = json!({"session_id": "s1"});
    s.host.invoke(RESET, reset).await.unwrap();
    run(&s, "s1", "t3").await;
    assert_eq!(given(&s), ["auto", "default"]);
}

/// Neither the session, opened again, nor the shared list names a mode.
#[tokio::test]
async fn a_reset_the_agent_lists_no_mode_for_waits_until_it_does() {
    let loads_only = json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}});
    let script = json!({
        "answers": {"initialize": {"result": loads_only}},
        "prompts": [{"updates": [msg("ok")], "exit_after_end": 0}],
    });
    let s = boot(script.clone(), json!({}), fast_run()).await;
    set(&s, "s1", "mode", json!("auto")).await.unwrap();
    run(&s, "s1", "t1").await;
    let mut bare = script.clone();
    let models = json!([select("model", "fake-smart", &["fake-fast", "fake-smart"])]);
    bare["answers"]["session/new"] =
        json!({"result": {"sessionId": "fake-2", "configOptions": models}});
    s.agent.rewrite(bare);
    run(&s, "s2", "t2").await;
    let reset = json!({"session_id": "s1"});
    s.host.invoke(RESET, reset).await.unwrap();
    run(&s, "s1", "t3").await;
    assert_eq!(given(&s), ["auto"]);
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["waiting"], json!(["mode"]), "{record}");

    // A new session lists the mode again.
    s.agent.rewrite(script);
    run(&s, "s3", "t4").await;
    run(&s, "s1", "t5").await;
    assert_eq!(given(&s), ["auto", "default"]);
    let record = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(record["waiting"], json!([]), "{record}");
}

/// An agent with fx's modes that says it is in `ask`.
#[cfg(unix)]
fn fx(modes: &[&str]) -> Value {
    let session = json!({"sessionId": "fake-1", "configOptions": [select("mode", "ask", modes)]});
    json!({
        "answers": {
            "initialize": {"result": {"protocolVersion": 1, "agentCapabilities": {"loadSession": true}}},
            "session/new": {"result": session},
        },
        "prompts": [{"updates": [msg("ok")]}],
    })
}

#[cfg(unix)]
const FX: [&str; 2] = ["ask", "code"];

/// fx before 0.0.14 needs its mode written, also the one it reports.
#[cfg(unix)]
#[tokio::test]
async fn fx_gets_the_mode_it_reports_written_once_per_opened_session() {
    let (_dir, entry) = as_program("fx");
    let s = boot(fx(&FX), entry.clone(), fast_run()).await;
    run(&s, "s1", "t1").await;
    run(&s, "s1", "t2").await;
    assert_eq!(given(&s), ["ask"]);
    let methods = s.methods();
    let at = |method: &str| methods.iter().position(|m| m == method).unwrap();
    assert!(at("session/set_config_option") < at("session/prompt"));

    // A new process opens the session again: the mode is written again.
    let mut script = fx(&FX);
    script["prompts"][0]["exit_after_end"] = json!(0);
    let s = boot(script, entry, fast_run()).await;
    run(&s, "s1", "t1").await;
    run(&s, "s1", "t2").await;
    assert_eq!(logged(&s, "session/load").len(), 1);
    assert_eq!(given(&s), ["ask", "ask"]);

    // Another program that lists the same modes gets nothing written.
    let (_dir, other) = as_program("other");
    let s = boot(fx(&FX), other, fast_run()).await;
    run(&s, "s1", "t1").await;
    assert_eq!(given(&s), Vec::<String>::new());
}

/// As fx 0.0.13 does it: a session, new or loaded, says `ask`, and the answer
/// to a write says what counts now. A mode it doesn't know it leaves out of
/// account without a word.
#[cfg(unix)]
#[tokio::test]
async fn fxs_answer_to_a_write_is_what_counts() {
    let lists = |mode: &str| json!({"configOptions": [select("mode", mode, &FX)]});
    for (answers, status) in [("code", "completed"), ("ask", "failed")] {
        let mut script = fx(&FX);
        script["answers"]["session/load"] = json!({"result": lists("ask")});
        script["answers"]["session/set_config_option"] = json!({"result": lists(answers)});
        script["prompts"][0]["exit_after_end"] = json!(0);
        let (_dir, entry) = as_program("fx");
        let s = boot(script, entry, fast_run()).await;
        set(&s, "s1", "mode", json!("code")).await.unwrap();
        for turn in ["t1", "t2"] {
            assert_eq!(run(&s, "s1", turn).await["status"], status, "{answers}");
        }
        assert_eq!(given(&s), ["code", "code"], "{answers}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_mode_fx_refuses_sends_no_prompt_and_is_written_again() {
    let (_dir, entry) = as_program("fx");
    let mut script = fx(&FX);
    let taken = json!({"configOptions": [select("mode", "ask", &FX)]});
    script["answers"]["session/set_config_option"] =
        json!([{"error": {"code": -32602, "message": "not now"}}, {"result": taken}]);
    let s = boot(script, entry, fast_run()).await;
    assert_eq!(run(&s, "s1", "t1").await["status"], "failed");
    assert!(logged(&s, "session/prompt").is_empty());
    assert_eq!(run(&s, "s1", "t2").await["status"], "completed");
    assert_eq!(given(&s), ["ask", "ask"]);
}

/// Antigravity reports a model it has not set: its first prompt fails.
#[cfg(unix)]
#[tokio::test]
async fn antigravity_gets_its_model_written_once() {
    let session = json!({"sessionId": "fake-1", "configOptions": [
        select("model", "fake-smart", &["fake-fast", "fake-smart"]),
    ]});
    let script = json!({
        "answers": {"session/new": {"result": session}},
        "prompts": [{"updates": [msg("ok")]}],
    });
    for (name, wanted) in [("agy", 1), ("other", 0)] {
        let (_dir, entry) = as_program(name);
        let s = boot(script.clone(), entry, fast_run()).await;
        run(&s, "s1", "t1").await;
        run(&s, "s1", "t2").await;
        let sets = logged(&s, "session/set_config_option");
        assert_eq!(sets.len(), wanted, "{name}: {sets:?}");
        let model = |set: &Value| set["configId"] == "model" && set["value"] == "fake-smart";
        assert!(sets.iter().all(model), "{sets:?}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn fxs_mode_follows_the_chats_and_is_never_loosened() {
    for (chat, start, wanted) in [
        ("manual", "ask", "ask"),
        ("manual", "code", "ask"),
        ("auto", "ask", "ask"),
        ("auto", "code", "code"),
        ("full", "ask", "ask"),
        ("full", "code", "code"),
    ] {
        let (_dir, entry) = as_program("fx");
        let mut script = fx(&FX);
        let session = &mut script["answers"]["session/new"]["result"];
        session["configOptions"] = json!([select("mode", start, &FX)]);
        let s = following(script, entry, chat).await;
        assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
        run(&s, "s1", "t2").await;
        assert_eq!(given(&s), [wanted], "{chat}, {start}");
        let view = get(&s, "s1").await;
        assert_eq!(value(&view, "mode"), wanted, "{chat}, {start}");
        assert_eq!(view["mode_follows"], true, "{chat}, {start}");
        assert!(told_to_follow(&s).await, "{chat}, {start}");
    }
}

/// The options of a later fx that is in `now`.
#[cfg(unix)]
fn later_fx(now: &str) -> Value {
    json!([select("mode", now, &["auto", "ask", "full-access"])])
}

/// A later fx whose new sessions start in `saved` by themselves.
#[cfg(unix)]
fn later_script(saved: &str) -> Value {
    let mut script = fx(&FX);
    script["answers"]["session/new"]["result"]["configOptions"] = later_fx(saved);
    script["answers"]["session/load"] = json!({"result": {"configOptions": later_fx(saved)}});
    script
}

/// That one, in chats on `chat`.
#[cfg(unix)]
async fn later(saved: &str, chat: &str) -> (tempfile::TempDir, Started) {
    let (dir, entry) = as_program("fx");
    let s = following(later_script(saved), entry, chat).await;
    (dir, s)
}

/// The mode each process of a turn was started in, `-` for its own. A probe
/// takes no prompt and is left out by its folder.
#[cfg(unix)]
fn begun(s: &Started) -> Vec<String> {
    let given = |env: &Value| {
        env["FX_PERMISSION_MODE"]
            .as_str()
            .unwrap_or("-")
            .to_string()
    };
    s.agent.envs().iter().skip(1).map(given).collect()
}

/// From 0.0.14 on fx saves each mode it is given in a session as the person's
/// own, for their terminal too. It gets one with its start, and none there.
#[cfg(unix)]
#[tokio::test]
async fn a_later_fx_starts_in_what_the_chats_mode_needs_and_saves_nothing() {
    for (chat, saved, start, runs_in) in [
        ("manual", "ask", "ask", "ask"),
        ("manual", "auto", "ask", "ask"),
        ("manual", "full-access", "ask", "ask"),
        ("auto", "ask", "-", "ask"),
        ("auto", "auto", "-", "auto"),
        ("auto", "full-access", "auto", "auto"),
        ("full", "full-access", "-", "full-access"),
        ("full", "ask", "-", "ask"),
    ] {
        let label = format!("{chat}, {saved}");
        let (_dir, s) = later(saved, chat).await;
        // Known from the probe on, before the first message.
        assert!(told_to_follow(&s).await, "{label}");
        assert_eq!(run(&s, "s1", "t1").await["status"], "completed", "{label}");
        assert_eq!(run(&s, "s1", "t2").await["status"], "completed", "{label}");
        assert_eq!(begun(&s), [start], "{label}");
        let view = get(&s, "s1").await;
        assert_eq!(value(&view, "mode"), runs_in, "{label}");
        assert_eq!(view["mode_follows"], true, "{label}");
        assert_eq!(given(&s), Vec::<String>::new(), "{label}");
        // Another chat sees what fx itself starts in, not this process's mode.
        on(&s, "full");
        assert_eq!(value(&get(&s, "s2").await, "mode"), saved, "{label}");
    }
}

/// Each change of the chat's mode, or a pick, is a new process in the same
/// session.
#[cfg(unix)]
#[tokio::test]
async fn a_later_fx_starts_anew_when_the_chats_mode_or_a_pick_changes_it() {
    let (_dir, s) = later("full-access", "manual").await;
    let chat = &s;
    let completed = |turn: &'static str| async move {
        assert_eq!(run(chat, "s1", turn).await["status"], "completed", "{turn}");
    };
    completed("t1").await;
    on(&s, "full");
    completed("t2").await;
    on(&s, "auto");
    completed("t3").await;
    on(&s, "manual");
    completed("t4").await;
    // A pick wins over the chat's mode, and goes the same way.
    set(&s, "s1", "mode", json!("full-access")).await.unwrap();
    completed("t5").await;
    completed("t6").await;
    let reset = json!({"session_id": "s1"});
    s.host.invoke(RESET, reset).await.unwrap();
    completed("t7").await;
    let modes = ["ask", "-", "auto", "ask", "full-access", "ask"];
    assert_eq!(begun(&s), modes);
    assert_eq!(logged(&s, "session/load").len(), modes.len() - 1);
    assert_eq!(given(&s), Vec::<String>::new());
}

#[cfg(unix)]
#[tokio::test]
async fn a_mode_a_later_fx_leaves_by_itself_is_put_right_by_a_new_process() {
    for by in ["chat", "pick", "entry"] {
        let (_dir, mut entry) = as_program("fx");
        if by == "entry" {
            entry["mode"] = json!("ask");
        }
        let mut script = later_script("auto");
        let moves = json!({"updates": [msg("ok"), option_update(later_fx("auto"))]});
        script["prompts"] = json!([moves, {"updates": [msg("ok")]}]);
        let s = following(script, entry, "manual").await;
        if by == "pick" {
            set(&s, "s1", "mode", json!("ask")).await.unwrap();
        }
        assert_eq!(run(&s, "s1", "t1").await["status"], "completed", "{by}");
        assert_eq!(value(&get(&s, "s1").await, "mode"), "ask", "{by}");
        assert_eq!(run(&s, "s1", "t2").await["status"], "completed", "{by}");
        assert_eq!(begun(&s), ["ask", "ask"], "{by}");
        assert_eq!(given(&s), Vec::<String>::new(), "{by}");
    }
}

/// Set in the session, fx would save it for the person's terminal too.
#[cfg(unix)]
#[tokio::test]
async fn a_mode_picked_while_a_later_fx_starts_is_never_set_in_its_session() {
    let (_dir, s) = later("auto", "manual").await;
    let mut script = later_script("auto");
    script["wait_for"] = json!({"session/new": s.folder.path().join("go").to_str().unwrap()});
    s.agent.rewrite(script);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("fx starts", || async { begun(&s) == ["ask"] }).await;
    set(&s, "s1", "mode", json!("full-access")).await.unwrap();
    std::fs::write(s.folder.path().join("go"), "").unwrap();
    let end = s.completed("s1", "t1").await;
    assert_eq!(end["status"], "failed", "{end}");
    assert!(
        end["reason"].to_string().contains("Send it again."),
        "{end}"
    );
    assert_eq!(run(&s, "s1", "t2").await["status"], "completed");
    assert_eq!(begun(&s), ["ask", "full-access"]);
    assert_eq!(given(&s), Vec::<String>::new());
}

/// A mode of a version iii doesn't know yet.
#[cfg(unix)]
#[tokio::test]
async fn a_mode_iii_cannot_start_fx_in_is_refused_and_never_saved() {
    let lists = |now: &str| {
        json!([select(
            "mode",
            now,
            &["auto", "ask", "full-access", "newer"]
        )])
    };
    let mut script = later_script("auto");
    script["answers"]["session/new"]["result"]["configOptions"] = lists("auto");
    let (_dir, entry) = as_program("fx");
    let s = following(script, entry, "full").await;
    set(&s, "s1", "mode", json!("newer")).await.unwrap();
    let end = run(&s, "s1", "t1").await;
    assert_eq!(end["status"], "failed");
    assert!(
        end["reason"].to_string().contains("for this chat alone"),
        "{end}"
    );
    assert_eq!(given(&s), Vec::<String>::new());
}

/// On Full nothing is refused, so the list is learned without that.
#[cfg(unix)]
#[tokio::test]
async fn a_mode_saved_in_the_terminal_meanwhile_starts_no_fx_with_every_message() {
    let (_dir, s) = later("auto", "full").await;
    let mut script = later_script("auto");
    script["prompts"][0]["exit_after_end"] = json!(0);
    s.agent.rewrite(script);
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    s.agent.rewrite(later_script("full-access"));
    for turn in ["t2", "t3", "t4"] {
        assert_eq!(run(&s, "s1", turn).await["status"], "completed", "{turn}");
    }
    assert_eq!(begun(&s), ["-", "-"]);
    assert_eq!(value(&get(&s, "s2").await, "mode"), "full-access");
}

/// The person saved another mode in their terminal since the last look.
#[cfg(unix)]
#[tokio::test]
async fn a_later_fx_that_starts_in_less_than_known_is_started_right_the_next_time() {
    let (_dir, s) = later("auto", "auto").await;
    s.agent.rewrite(later_script("full-access"));
    let end = run(&s, "s1", "t1").await;
    assert_eq!(end["status"], "failed");
    let why = end["reason"].to_string();
    assert!(why.contains("work in its mode “full-access”"), "{end}");
    assert!(why.contains("Send it again."), "{end}");
    assert!(logged(&s, "session/prompt").is_empty());
    assert_eq!(run(&s, "s1", "t2").await["status"], "completed");
    assert_eq!(begun(&s), ["-", "auto"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_later_fx_gets_nothing_from_a_chat_put_on_manual_before_the_message_is_out() {
    let (_dir, s) = later("auto", "full").await;
    let late = Arc::new(AtomicBool::new(false));
    let fetched = late.clone();
    s.host.answer_with("harness::handoff::render", move |_| {
        fetched.store(true, Ordering::SeqCst);
        Ok(Value::Null)
    });
    s.host.answer_with(GATE, move |_| {
        let mode = if late.load(Ordering::SeqCst) {
            "manual"
        } else {
            "full"
        };
        Ok(json!({"settings": {"mode": mode}, "source": "stored"}))
    });
    let end = run(&s, "s1", "t1").await;
    assert_eq!(end["status"], "failed");
    assert!(
        end["reason"].to_string().contains("Send it again."),
        "{end}"
    );
    assert!(logged(&s, "session/prompt").is_empty());
    assert_eq!(run(&s, "s1", "t2").await["status"], "completed");
    assert_eq!(begun(&s), ["-", "ask"]);
}

/// The list all chats share is still of fx 0.0.13, whose mode iii sets.
#[cfg(unix)]
#[tokio::test]
async fn an_fx_updated_meanwhile_is_judged_by_its_own_list() {
    let (_dir, entry) = as_program("fx");
    let mut script = fx(&FX);
    script["prompts"][0]["exit_after_end"] = json!(0);
    script["answers"]["session/load"] = json!({"result": {"configOptions": later_fx("auto")}});
    let s = following(script, entry, "manual").await;
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    assert_eq!(given(&s), ["ask"]);
    assert_eq!(run(&s, "s1", "t2").await["status"], "failed");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
    // By then its list is known, and it starts right.
    assert_eq!(run(&s, "s1", "t3").await["status"], "completed");
    assert_eq!(begun(&s), ["-", "-", "ask"]);
    assert_eq!(given(&s), ["ask"]);
}

/// Settings of the person's decide without the chat's mode, as for any agent.
#[cfg(unix)]
#[tokio::test]
async fn a_later_fx_runs_in_a_mode_its_entry_names() {
    let (_dir, mut entry) = as_program("fx");
    entry["mode"] = json!("auto");
    let s = following(later_script("full-access"), entry, "manual").await;
    assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
    assert_eq!(begun(&s), ["auto"]);
    assert!(!told_to_follow(&s).await);

    // Its own variable stands, and no message goes to it where that asks less.
    let (_dir, mut entry) = as_program("fx");
    entry["env"]["FX_PERMISSION_MODE"] = json!("auto");
    let s = following(later_script("auto"), entry, "manual").await;
    let end = run(&s, "s1", "t1").await;
    assert_eq!(end["status"], "failed");
    let why = end["reason"].to_string();
    assert!(why.contains("Pick a mode for it in the composer"), "{end}");
    set(&s, "s1", "mode", json!("ask")).await.unwrap();
    assert_eq!(run(&s, "s1", "t2").await["status"], "completed");
    assert_eq!(begun(&s), ["auto", "ask"]);
}

/// An agent with Kiro's options: `mode` is its list of agents, and a switch,
/// as a list of `on` and `off` or as a boolean, is what it asks.
#[cfg(unix)]
fn kiro(switch: &Value) -> Value {
    let session = json!({"sessionId": "fake-1", "configOptions": [
        select("mode", "kiro_default", &["kiro_default", "planner"]), switch]});
    json!({
        "answers": {"session/new": {"result": session}},
        "prompts": [{"updates": [msg("ok")]}],
    })
}

#[cfg(unix)]
fn autopilot_forms() -> [(Value, Value, Value); 2] {
    let list = select("autopilot", "on", &["on", "off"]);
    let switch =
        json!({"id": "autopilot", "name": "Autopilot", "type": "boolean", "currentValue": true});
    [
        (list, json!("on"), json!("off")),
        (switch, json!(true), json!(false)),
    ]
}

/// Each option the agent was sent, with its value, in order.
#[cfg(unix)]
fn sent(s: &Started) -> Vec<(String, Value)> {
    let sets = logged(s, "session/set_config_option").into_iter();
    sets.map(|set| {
        (
            set["configId"].as_str().unwrap().to_string(),
            set["value"].clone(),
        )
    })
    .collect()
}

/// The mode is set before the earlier messages and the message's files are
/// fetched, which can take a while.
#[cfg(unix)]
#[tokio::test]
async fn a_chat_that_asks_more_before_the_message_is_out_sends_nothing() {
    for (was, now, goes) in [
        ("full", "manual", false),
        ("full", "auto", false),
        ("manual", "full", true),
        ("full", "full", true),
    ] {
        let [(switch, ..), _] = autopilot_forms();
        let (_dir, entry) = as_program("kiro-cli");
        let s = following(kiro(&switch), entry, was).await;
        let late = Arc::new(AtomicBool::new(false));
        let fetched = late.clone();
        s.host.answer_with("harness::handoff::render", move |_| {
            fetched.store(true, Ordering::SeqCst);
            Ok(Value::Null)
        });
        s.host.answer_with(GATE, move |_| {
            let mode = if late.load(Ordering::SeqCst) {
                now
            } else {
                was
            };
            Ok(json!({"settings": {"mode": mode}, "source": "stored"}))
        });
        let end = run(&s, "s1", "t1").await;
        let prompts = || logged(&s, "session/prompt").len();
        assert_eq!(prompts(), usize::from(goes), "{was}, {now}");
        if !goes {
            assert_eq!(end["status"], "failed");
            let why = end["reason"].to_string();
            assert!(why.contains("didn't get the message"), "{end}");
        }
        assert_eq!(run(&s, "s1", "t2").await["status"], "completed");
        assert_eq!(prompts(), usize::from(goes) + 1, "{was}, {now}");
        let last = sent(&s).pop().map(|(_, value)| value);
        let wanted = if now == "full" { "on" } else { "off" };
        assert_eq!(last.unwrap_or(json!("on")), wanted, "{was}, {now}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn kiros_autopilot_follows_the_chat_and_goes_back() {
    // Behind a wrapper too.
    let programs = ["kiro-cli", "wrapper"].into_iter();
    let cases = programs.flat_map(|program| autopilot_forms().map(|form| (program, form)));
    for (program, (switch, on_value, off_value)) in cases {
        let (_dir, entry) = as_program(program);
        let s = following(kiro(&switch), entry, "manual").await;
        run(&s, "s1", "t1").await;
        let view = get(&s, "s1").await;
        assert_eq!(value(&view, "autopilot"), off_value);
        assert_eq!(value(&view, "mode"), "kiro_default");
        assert_eq!(view["mode_follows"], true);
        assert!(told_to_follow(&s).await, "{program}");
        // Auto asks too.
        on(&s, "auto");
        run(&s, "s1", "t2").await;
        on(&s, "full");
        run(&s, "s1", "t3").await;
        assert_eq!(value(&get(&s, "s1").await, "autopilot"), on_value);
        let set = |value: &Value| ("autopilot".to_string(), value.clone());
        assert_eq!(sent(&s), [set(&off_value), set(&on_value)]);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn an_agent_of_kiros_leaves_autopilot_to_the_chat_and_a_picked_autopilot_wins() {
    for (switch, on_value, off_value) in autopilot_forms() {
        // The settings name one of Kiro's agents, which is no permission.
        let (_dir, mut entry) = as_program("kiro-cli");
        entry["mode"] = json!("planner");
        let s = following(kiro(&switch), entry, "manual").await;
        run(&s, "s1", "t1").await;
        let agent = ("mode".to_string(), json!("planner"));
        let off = ("autopilot".to_string(), off_value);
        assert_eq!(sent(&s), [agent, off]);
        assert!(told_to_follow(&s).await);

        let view = set(&s, "s1", "autopilot", on_value.clone()).await.unwrap();
        assert_eq!(view["asks"], true);
        assert_eq!(view["mode_follows"], false);
        run(&s, "s1", "t2").await;
        assert_eq!(sent(&s)[2], ("autopilot".to_string(), on_value));
    }
}

/// Picking one of Kiro's agents says nothing about what it asks.
#[cfg(unix)]
#[tokio::test]
async fn a_picked_agent_of_kiros_does_not_make_the_chat_ask() {
    for (switch, _, off_value) in autopilot_forms() {
        let (_dir, entry) = as_program("kiro-cli");
        let s = following(kiro(&switch), entry, "manual").await;
        let view = set(&s, "s1", "mode", json!("planner")).await.unwrap();
        assert_eq!(view["asks"], false);
        assert_eq!(view["mode_follows"], true);
        let options = view["options"].as_array().unwrap();
        let permission = |id: &str| {
            let option = options.iter().find(|o| o["id"] == id).unwrap();
            option["permission"].clone()
        };
        assert_eq!(permission("mode"), false);
        assert_eq!(permission("autopilot"), true);
        run(&s, "s1", "t1").await;
        let agent = ("mode".to_string(), json!("planner"));
        assert_eq!(sent(&s), [agent, ("autopilot".to_string(), off_value)]);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_written_out_auto_allow_leaves_autopilot_alone_and_so_does_one_that_is_no_switch() {
    let (switch, ..) = autopilot_forms().into_iter().next().unwrap();
    let (_dir, entry) = as_program("kiro-cli");
    let top = json!({"auto_allow": false});
    let s = boot_with(kiro(&switch), entry, top, fast_run(), None).await;
    on(&s, "manual");
    run(&s, "s1", "t1").await;
    assert!(sent(&s).is_empty());
    assert!(!told_to_follow(&s).await);

    let (_dir, other) = as_program("other");
    let more = select("autopilot", "on", &["on", "off", "careful"]);
    let s = following(kiro(&more), other, "manual").await;
    run(&s, "s1", "t1").await;
    assert!(sent(&s).is_empty());
    assert_eq!(get(&s, "s1").await["mode_follows"], false);
    assert!(!told_to_follow(&s).await);
}

/// An agent that lists its models only with an update after a model was set,
/// as Kiro does. `now` is the one it then reports.
#[cfg(unix)]
fn late_models(now: Option<&str>) -> Value {
    let list = |now: &str| json!([select("model", now, &["fast", "smart"])]);
    let update = |now| json!({"sessionUpdate": "config_option_update", "configOptions": list(now)});
    let after: Vec<Value> = now.into_iter().map(update).collect();
    json!({
        "answers": {"session/new": {"result": {"sessionId": "fake-1", "configOptions": []}},
            "session/set_config_option": {"result": {"configOptions": []}}},
        "after": {"session/set_config_option": after},
        "prompts": [{"updates": [msg("ok")]}],
    })
}

#[cfg(unix)]
async fn run_on(s: &Started, turn: &str, model: &str) -> Value {
    s.turn("s1", turn, json!({"model": model})).await.unwrap();
    s.completed("s1", turn).await
}

#[cfg(unix)]
#[tokio::test]
async fn a_model_kiro_does_not_list_yet_is_set_and_confirmed_before_the_prompt() {
    let (_dir, entry) = as_program("kiro-cli");
    let s = boot(late_models(Some("smart")), entry, fast_run()).await;
    assert_eq!(run_on(&s, "t1", "smart").await["status"], "completed");
    // Listed by now, and the current one.
    assert_eq!(run_on(&s, "t2", "smart").await["status"], "completed");
    let set = ("model".to_string(), json!("smart"));
    assert_eq!(sent(&s), [set]);
    let methods = s.methods();
    let at = |method: &str| methods.iter().position(|m| m == method).unwrap();
    assert!(at("session/set_config_option") < at("session/prompt"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_model_kiro_does_not_confirm_fails_the_turn() {
    for (now, reason) in [
        (None, "Fake has no model \"smart\": it listed none."),
        (
            Some("fast"),
            "Fake did not take the model \"smart\": it reports \"fast\".",
        ),
    ] {
        let (_dir, entry) = as_program("kiro-cli");
        let s = boot(late_models(now), entry, fast_run()).await;
        let failed = run_on(&s, "t1", "smart").await;
        assert_eq!(failed["status"], "failed");
        assert_eq!(failed["reason"], reason);
        assert!(logged(&s, "session/prompt").is_empty());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_stop_while_kiros_model_is_awaited_counts_at_once() {
    let (_dir, entry) = as_program("kiro-cli");
    let run = acp_client::runtime::RunTimings {
        model_listed: Duration::from_secs(60),
        ..fast_run()
    };
    let s = boot(late_models(None), entry, run).await;
    s.turn("s1", "t1", json!({"model": "smart"})).await.unwrap();
    eventually("the model was set", || async { !sent(&s).is_empty() }).await;
    let stop = json!({"session_id": "s1", "turn_id": "t1"});
    s.host
        .invoke("acp-fake::harness::cancel", stop)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(logged(&s, "session/prompt").is_empty());
}

/// Kiro's options but its models: the agent and the Autopilot it is at.
#[cfg(unix)]
fn kiro_at(agent: &str, autopilot: &str) -> Vec<Value> {
    vec![
        select("mode", agent, &["kiro_default", "planner"]),
        select("autopilot", autopilot, &["on", "off"]),
    ]
}

/// Kiro in the model `now`, whose answer to each set is `answer`, with no
/// models in it. `after` comes behind that answer.
#[cfg(unix)]
fn kiro_in(now: &str, answer: &[Value], after: &[Value]) -> Value {
    let mut listed = kiro_at("kiro_default", "on");
    listed.push(select("model", now, &["fast", "smart"]));
    json!({
        "answers": {"session/new": {"result": {"sessionId": "fake-1", "configOptions": listed}},
            "session/set_config_option": {"result": {"configOptions": answer}}},
        "after": {"session/set_config_option": after},
        "prompts": [{"updates": [msg("ok")]}],
    })
}

/// An agent of Kiro's brings its own model, so the picked one comes after it.
#[cfg(unix)]
#[tokio::test]
async fn kiros_agent_is_set_before_the_picked_model() {
    for by_entry in [true, false] {
        let (_dir, mut entry) = as_program("kiro-cli");
        if by_entry {
            entry["mode"] = json!("planner");
        }
        let script = kiro_in("smart", &kiro_at("planner", "on"), &[]);
        let s = boot(script, entry, fast_run()).await;
        if !by_entry {
            set(&s, "s1", "mode", json!("planner")).await.unwrap();
        }
        let done = run_on(&s, "t1", "smart").await;
        assert_eq!(done["status"], "completed", "{done}");
        // Also where it reported that model already. It says nothing more of
        // it, so it is taken at its word.
        let agent = ("mode".to_string(), json!("planner"));
        let model = ("model".to_string(), json!("smart"));
        assert_eq!(sent(&s), [agent, model], "{by_entry}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_changed_model_of_kiros_is_confirmed_too() {
    let at = kiro_at("kiro_default", "on");
    let mut still = at.clone();
    still.push(select("model", "fast", &["fast", "smart"]));
    let update = json!({"sessionUpdate": "config_option_update", "configOptions": still});
    let (_dir, entry) = as_program("kiro-cli");
    let s = boot(kiro_in("fast", &at, &[update]), entry, fast_run()).await;
    let failed = run_on(&s, "t1", "smart").await;
    assert_eq!(
        failed["reason"],
        "Fake did not take the model \"smart\": it reports \"fast\"."
    );
    assert!(logged(&s, "session/prompt").is_empty());
}

/// The older engine lists its models as ACP did before config options.
#[cfg(unix)]
#[tokio::test]
async fn a_kiro_with_the_older_list_of_models_is_set_the_older_way() {
    let (_dir, entry) = as_program("kiro-cli");
    let models = json!({"currentModelId": "fast", "availableModels": [
        {"modelId": "fast", "name": "Fast"}, {"modelId": "smart", "name": "Smart"}]});
    let session = json!({"sessionId": "fake-1", "configOptions": [], "models": models});
    let script = json!({
        "answers": {"session/new": {"result": session}},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, entry, fast_run()).await;
    assert_eq!(run_on(&s, "t1", "smart").await["status"], "completed");
    assert!(sent(&s).is_empty());
    let set = logged(&s, "session/set_model");
    assert_eq!(set.len(), 1);
    assert_eq!(set[0]["modelId"], "smart");
}

/// The answers of an agent that has no config options, and says so.
#[cfg(unix)]
fn older_kiro(session: Value) -> Value {
    let none = json!({"code": -32601, "message": "Method not found"});
    json!({
        "answers": {"session/new": {"result": session},
            "session/set_config_option": {"error": none}},
        "prompts": [{"updates": [msg("ok")]}],
    })
}

#[cfg(unix)]
#[tokio::test]
async fn an_older_kiro_that_lists_no_models_is_set_the_older_way_too() {
    let (_dir, entry) = as_program("kiro-cli");
    let s = boot(
        older_kiro(json!({"sessionId": "fake-1"})),
        entry,
        fast_run(),
    )
    .await;
    assert_eq!(run_on(&s, "t1", "smart").await["status"], "completed");
    let set = logged(&s, "session/set_model");
    assert_eq!(set.len(), 1);
    assert_eq!(set[0]["modelId"], "smart");
}

/// The person went back to Kiro's older engine: the list with Autopilot is
/// still the newer one's.
#[cfg(unix)]
#[tokio::test]
async fn a_chat_goes_on_when_kiros_engine_has_no_autopilot_any_more() {
    for (switch, _, off_value) in autopilot_forms() {
        let (_dir, entry) = as_program("kiro-cli");
        let s = following(kiro(&switch), entry, "manual").await;
        run(&s, "s1", "t1").await;
        assert_eq!(sent(&s), [("autopilot".to_string(), off_value)]);
        s.agent.rewrite(older_kiro(json!({"sessionId": "fake-2"})));
        for (turn, chat) in [("t1", "manual"), ("t2", "full"), ("t3", "auto")] {
            on(&s, chat);
            let done = run(&s, "s2", turn).await;
            assert_eq!(done["status"], "completed", "{chat}: {done}");
        }
        // Any other refusal still fails a chat that should ask.
        let mut refuses = older_kiro(json!({"sessionId": "fake-3"}));
        refuses["answers"]["session/set_config_option"]["error"]["code"] = json!(-32602);
        s.agent.rewrite(refuses);
        on(&s, "manual");
        assert_eq!(run(&s, "s3", "t1").await["status"], "failed");
    }
}

/// Nor is an autopilot a person picked dropped without a word.
#[cfg(unix)]
#[tokio::test]
async fn a_picked_autopilot_the_engine_does_not_have_fails_the_turn() {
    let (switch, on_value, _) = autopilot_forms().into_iter().next().unwrap();
    let (_dir, entry) = as_program("kiro-cli");
    let s = following(kiro(&switch), entry, "manual").await;
    run(&s, "s1", "t1").await;
    s.agent.rewrite(older_kiro(json!({"sessionId": "fake-2"})));
    set(&s, "s2", "autopilot", on_value).await.unwrap();
    assert_eq!(run(&s, "s2", "t1").await["status"], "failed");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
}

/// A message that names no model leaves the agent's own, which isn't known
/// then: the next one that names a model sets it.
#[cfg(unix)]
#[tokio::test]
async fn the_model_is_unknown_after_a_switch_of_kiros_agent() {
    let (_dir, entry) = as_program("kiro-cli");
    let script = kiro_in("smart", &kiro_at("planner", "on"), &[]);
    let s = boot(script, entry, fast_run()).await;
    set(&s, "s1", "mode", json!("planner")).await.unwrap();
    run(&s, "s1", "t1").await;
    assert_eq!(sent(&s), [("mode".to_string(), json!("planner"))]);
    assert_eq!(run_on(&s, "t2", "smart").await["status"], "completed");
    assert_eq!(sent(&s)[1], ("model".to_string(), json!("smart")));
}

/// The answer to the write of Autopilot leaves the models out: they stay known.
#[cfg(unix)]
#[tokio::test]
async fn kiros_models_stay_known_beside_autopilot() {
    let (_dir, entry) = as_program("kiro-cli");
    let script = kiro_in("smart", &kiro_at("kiro_default", "off"), &[]);
    let s = following(script, entry, "manual").await;
    for (turn, model) in [("t1", "smart"), ("t2", "fast")] {
        let done = run_on(&s, turn, model).await;
        assert_eq!(done["status"], "completed", "{turn}: {done}");
    }
    let autopilot = ("autopilot".to_string(), json!("off"));
    assert_eq!(sent(&s), [autopilot, ("model".to_string(), json!("fast"))]);
    let refused = run_on(&s, "t3", "other").await;
    assert_eq!(
        refused["reason"],
        "Fake has no model \"other\". It offers: fast, smart."
    );
}

/// Its code is the one other agents use for a missing sign-in.
#[cfg(unix)]
#[tokio::test]
async fn a_model_kiro_cannot_use_is_told_in_its_own_words() {
    let sentence = "The model 'x' is not available. Please select a different model and try again.";
    for (program, message, own) in [
        ("kiro-cli", sentence, true),
        ("kiro-cli", "Authentication required", false),
        ("other", sentence, false),
    ] {
        let (_dir, entry) = as_program(program);
        let error = json!({"error": {"code": -32000, "message": message}});
        let s = boot(
            json!({"answers": {"session/prompt": error}}),
            entry,
            fast_run(),
        )
        .await;
        s.turn("s1", "t1", json!({})).await.unwrap();
        let failed = s.completed("s1", "t1").await;
        assert_eq!(failed["status"], "failed");
        assert_eq!(
            failed["reason"] == json!(message),
            own,
            "{program}: {failed}"
        );
    }
}

/// Any other agent without models runs on its own, as before.
#[cfg(unix)]
#[tokio::test]
async fn another_agent_that_lists_no_model_is_sent_none() {
    let (_dir, entry) = as_program("other");
    let s = boot(late_models(Some("smart")), entry, fast_run()).await;
    assert_eq!(run_on(&s, "t1", "smart").await["status"], "completed");
    assert!(sent(&s).is_empty());
}
