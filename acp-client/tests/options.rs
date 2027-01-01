#![cfg(feature = "test-fixtures")]
//! `acp-<key>::harness::options::*`: the options a person picks for one
//! chat, the view the ADE shows, and the record kept in state.

mod support;

use std::time::Duration;

use acp_client::config::RawConfig;
use acp_client::host::Host;
use acp_client::manager::Manager;
use acp_client::options::SCOPE;
use serde_json::{Value, json};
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
            "asks_more": false, "auto_allow": true, "auto_allow_level": true, "mode_follows": false})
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
            "asks_more": true, "auto_allow": false, "auto_allow_level": false, "mode_follows": false})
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
        json!({"rev": 2, "options": [mode("default")], "chosen": false, "asks": false,
            "asks_more": false, "auto_allow": false, "auto_allow_level": false, "mode_follows": false})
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
        (&json!(true), &json!(true), &json!(4)),
        "nothing of it but that the chat asks"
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
    assert_eq!(stored["asks"], true);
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

/// Each mode the agent was given, in order.
fn given(s: &Started) -> Vec<String> {
    let sets = logged(s, "session/set_config_option");
    let modes = sets.iter().filter(|set| set["configId"] == "mode");
    modes
        .map(|set| set["value"].as_str().unwrap().to_string())
        .collect()
}

/// The record of another ACP agent that `session` ran in before, where the person
/// picked `mode`; as its release left it when `released`.
fn came_from_another(s: &Started, session: &str, mode: &str, released: bool) {
    let record = match released {
        false => json!({"session_id": session, "agent": "other", "rev": 4,
            "values": {"mode": mode}, "waiting": [], "picks": ["mode"]}),
        true => json!({"session_id": session, "agent": "other", "rev": 5,
            "values": {}, "waiting": [], "picks": [], "asks": true}),
    };
    s.host.set_state_value(SCOPE, session, record);
}

/// Neither the settings nor a chat on Full lift what the person picked.
#[tokio::test]
async fn a_chat_that_asked_in_another_agent_asks_here() {
    for released in [false, true] {
        for level in [json!(true), json!("edits"), json!(null)] {
            let top = json!({"auto_allow": level});
            let script = codex("agent-full-access");
            let s = boot_with(script, json!({}), top, fast_run(), None).await;
            on(&s, "full");
            came_from_another(&s, "s1", "plan", released);
            let view = get(&s, "s1").await;
            assert_eq!(
                (&view["asks"], &view["chosen"], &view["auto_allow"]),
                (&json!(true), &json!(true), &json!(false)),
                "{level}"
            );
            assert_eq!(value(&view, "mode"), "read-only");
            assert_eq!(view["mode_follows"], false);
            // An agent with modes gets the strictest before the prompt.
            assert_eq!(run(&s, "s1", "t1").await["status"], "completed");
            assert_eq!(given(&s), ["read-only"], "{level}");
        }
    }
}

#[tokio::test]
async fn a_chat_that_asks_since_a_handover_shows_each_request() {
    let permission = json!({
        "toolCall": {"toolCallId": "c1", "title": "rm -r build", "kind": "execute"},
        "options": [
            {"optionId": "yes", "name": "Yes", "kind": "allow_once"},
            {"optionId": "no", "name": "No", "kind": "reject_once"},
        ],
    });
    let script = json!({"prompts": [{"permission": permission, "updates": [msg("ok")]}]});
    let all = json!({"auto_allow": true});
    let s = boot_with(script, json!({}), all, fast_run(), None).await;
    support::ask_open_echo(&s.host);
    let cards = || {
        let calls = s.host.calls().into_iter();
        calls.filter(|(id, _)| id == "harness::ask::open").count()
    };
    s.turn("s2", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s2", "t1").await["status"], "completed");
    assert_eq!(cards(), 0, "another chat follows the settings");

    came_from_another(&s, "s1", "auto", true);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the card opened", || async { cards() == 1 }).await;
}

#[tokio::test]
async fn a_pick_or_a_reset_ends_what_the_handover_kept() {
    let all = json!({"auto_allow": true});
    let s = boot_with(codex("agent"), json!({}), all, fast_run(), None).await;
    came_from_another(&s, "s1", "plan", true);
    run(&s, "s1", "t1").await;
    let view = set(&s, "s1", "mode", json!("agent-full-access"))
        .await
        .unwrap();
    assert_eq!(value(&view, "mode"), "agent-full-access");
    run(&s, "s1", "t2").await;

    // One already read stays in memory, so another chat.
    came_from_another(&s, "s2", "plan", true);
    run(&s, "s2", "t3").await;
    let stored = || s.host.state_value(SCOPE, "s2").unwrap();
    let view = s.host.invoke(RESET, json!({"session_id": "s2"})).await;
    let view = view.unwrap();
    assert_eq!(
        (&view["asks"], &view["chosen"], &view["auto_allow"]),
        (&json!(false), &json!(false), &json!(true))
    );
    assert!(stored().get("asks").is_none(), "{}", stored());
    run(&s, "s2", "t4").await;
    assert_eq!(
        given(&s),
        ["read-only", "agent-full-access", "read-only", "agent"]
    );
}

/// Only the one mode known to ask nothing: any other may have asked.
#[tokio::test]
async fn a_chat_in_full_access_before_asks_no_more_than_the_settings_say() {
    let all = json!({"auto_allow": true});
    let s = boot_with(codex("agent"), json!({}), all, fast_run(), None).await;
    came_from_another(&s, "s1", "agent-full-access", false);
    let view = get(&s, "s1").await;
    assert_eq!(
        (&view["asks"], &view["auto_allow"]),
        (&json!(false), &json!(true))
    );
    run(&s, "s1", "t1").await;
    assert_eq!(given(&s), Vec::<String>::new());
}

/// A turn as the harness starts it right after a handover.
async fn handed_over(s: &Started, session: &str, turn: &str) -> Value {
    let field = json!({"follow_chat_mode": true});
    s.turn(session, turn, field).await.unwrap();
    s.completed(session, turn).await
}

/// `true` and `"edits"` win over a chat's mode, but not after a handover.
#[tokio::test]
async fn after_a_handover_the_chats_mode_decides_whatever_the_settings_allow() {
    for level in [json!(true), json!("edits"), json!(null), json!(false)] {
        let top = json!({"auto_allow": level});
        let s = boot_with(codex("agent"), json!({}), top, fast_run(), None).await;
        on(&s, "manual");
        assert_eq!(handed_over(&s, "s1", "t1").await["status"], "completed");
        assert_eq!(given(&s), ["workspace-write"], "{level}");
        let stored = s.host.state_value(SCOPE, "s1").unwrap();
        assert_eq!(stored["follow_chat_mode"], true);
        // Kept: the field comes with the first turn alone, and a reset is
        // about what the person picked.
        s.host
            .invoke(RESET, json!({"session_id": "s1"}))
            .await
            .unwrap();
        let view = get(&s, "s1").await;
        assert_eq!(view["auto_allow"], false, "{level}");
        assert_eq!(
            (&view["asks"], &view["chosen"], &view["mode_follows"]),
            (&json!(false), &json!(false), &json!(true)),
            "{level}"
        );
        run(&s, "s1", "t2").await;
        assert_eq!(given(&s), ["workspace-write"], "{level}");

        // The person puts the chat on Full: only a written `false` still asks.
        on(&s, "full");
        let view = get(&s, "s1").await;
        assert_eq!(view["auto_allow"], level != json!(false), "{level}");
        run(&s, "s1", "t3").await;
        assert_eq!(given(&s), ["workspace-write", "agent"], "{level}");
    }
}

/// What the chat picked before holds until its mode is Full.
#[tokio::test]
async fn full_lifts_what_a_handover_kept_where_the_chats_mode_decides() {
    let all = json!({"auto_allow": true});
    let s = boot_with(codex("agent"), json!({}), all, fast_run(), None).await;
    came_from_another(&s, "s1", "read-only", true);
    on(&s, "manual");
    handed_over(&s, "s1", "t1").await;
    let view = get(&s, "s1").await;
    assert_eq!(
        (&view["asks"], &view["chosen"]),
        (&json!(true), &json!(true))
    );
    on(&s, "full");
    let view = get(&s, "s1").await;
    assert_eq!(
        (&view["asks"], &view["chosen"], &view["auto_allow"]),
        (&json!(false), &json!(false), &json!(true))
    );
    run(&s, "s1", "t2").await;
    assert_eq!(given(&s), ["read-only", "agent"]);
}

async fn release(s: &Started, session: &str) -> Value {
    let id = "acp-fake::harness::release";
    s.host
        .invoke(id, json!({"session_id": session}))
        .await
        .unwrap()
}

#[tokio::test]
async fn what_was_picked_after_a_handover_still_asks_once_the_agent_let_go() {
    let s = following(codex("agent"), json!({}), "full").await;
    handed_over(&s, "s1", "t1").await;
    set(&s, "s1", "mode", json!("read-only")).await.unwrap();
    // The view says what the release will, on the first try and on the next.
    for _ in 0..2 {
        assert_eq!(get(&s, "s1").await["asks_more"], true);
        let released = release(&s, "s1").await;
        assert_eq!(released, json!({"status": "released", "asks": true}));
    }
    let view = get(&s, "s1").await;
    assert_eq!(
        (
            &view["asks"],
            &view["asks_more"],
            &view["chosen"],
            &view["auto_allow"],
            &view["mode_follows"]
        ),
        (
            &json!(true),
            &json!(true),
            &json!(true),
            &json!(false),
            &json!(false)
        )
    );
    assert_eq!(value(&view, "mode"), "read-only");
    // A turn that says once more that the chat's mode decides changes nothing.
    handed_over(&s, "s1", "t2").await;
    assert_eq!(given(&s), ["read-only"]);
    assert_eq!(get(&s, "s1").await["asks_more"], true);

    // The person's reset ends it, and Full decides.
    s.host
        .invoke(RESET, json!({"session_id": "s1"}))
        .await
        .unwrap();
    let view = get(&s, "s1").await;
    assert_eq!(
        (&view["asks_more"], &view["chosen"], &view["auto_allow"]),
        (&json!(false), &json!(false), &json!(true))
    );
    let stored = s.host.state_value(SCOPE, "s1").unwrap();
    assert!(stored.get("asks_on_full").is_none(), "{stored}");
    run(&s, "s1", "t3").await;
    assert_eq!(given(&s), ["read-only", "agent"]);
}

#[tokio::test]
async fn full_lifts_in_the_next_agent_what_the_former_one_keeps() {
    let s = following(codex("agent"), json!({}), "manual").await;
    let left = json!({"session_id": "s1", "agent": "other", "rev": 5, "values": {},
        "waiting": [], "picks": [], "asks": true, "asks_on_full": true});
    s.host.set_state_value(SCOPE, "s1", left);
    handed_over(&s, "s1", "t1").await;
    assert_eq!(get(&s, "s1").await["asks_more"], true);
    on(&s, "full");
    let view = get(&s, "s1").await;
    assert_eq!(
        (&view["asks_more"], &view["auto_allow"]),
        (&json!(false), &json!(true))
    );
}

#[tokio::test]
async fn full_access_is_a_pick_that_asks_no_more() {
    let s = following(codex("agent"), json!({}), "full").await;
    for (session, picked, asks_more) in [
        ("s1", "agent-full-access", false),
        ("s2", "read-only", true),
    ] {
        let view = set(&s, session, "mode", json!(picked)).await.unwrap();
        assert_eq!(
            (&view["asks"], &view["asks_more"]),
            (&json!(true), &json!(asks_more)),
            "{picked}"
        );
        assert_eq!(release(&s, session).await["asks"], asks_more, "{picked}");
    }
}

#[tokio::test]
async fn a_pick_stands_when_the_mode_is_told_again() {
    let s = following(codex("agent"), json!({}), "manual").await;
    handed_over(&s, "s1", "t1").await;
    set(&s, "s1", "mode", json!("agent")).await.unwrap();
    let before = s.host.state_value(SCOPE, "s1").unwrap();
    for turn in ["t2", "t3"] {
        handed_over(&s, "s1", turn).await;
    }
    assert_eq!(given(&s), ["workspace-write", "agent"]);
    let after = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(
        (&after["picks"], &after["values"]),
        (&before["picks"], &before["values"])
    );
    assert_eq!(after["picks"], json!(["mode"]));
}

#[tokio::test]
async fn a_handover_that_cannot_be_kept_sends_no_prompt() {
    let all = json!({"auto_allow": true});
    let s = boot_with(codex("agent"), json!({}), all, fast_run(), None).await;
    s.host.answer_with("session::get", |_| Err("away".into()));
    let completed = handed_over(&s, "s1", "t1").await;
    assert_eq!(completed["status"], "failed", "{completed}");
    assert!(logged(&s, "session/prompt").is_empty());
}

#[tokio::test]
async fn the_new_agent_takes_the_released_chats_mode() {
    let s = following(codex("agent-full-access"), json!({}), "manual").await;
    s.add_agent("other").await;
    // A chat that stayed put keeps its starting mode.
    assert_eq!(run(&s, "s2", "t1").await["status"], "completed");
    assert!(given(&s).is_empty());

    set(&s, "s1", "mode", json!("read-only")).await.unwrap();
    assert_eq!(release(&s, "s1").await["asks"], true);
    s.host
        .answer("session::get", json!({"meta": {"harness": "acp-other"}}));
    s.turn_for("other", "s1", "t2", json!({"follow_chat_mode": true}))
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert_eq!(given(&s), ["read-only"]);
    let stored = s.host.state_value(SCOPE, "s1").unwrap();
    assert_eq!(stored["agent"], "other");
    assert_eq!(stored["values"], json!({}));
    assert_eq!(stored["asks"], true);
    assert_eq!(stored["follow_chat_mode"], true);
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
    s.turn("s1", "t1", json!({"follow_chat_mode": true}))
        .await
        .unwrap();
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
async fn an_agent_that_does_not_take_the_chats_mode_gets_no_prompt() {
    let mut script = codex("agent");
    let kept = json!({"configOptions": [select("mode", "agent", &CODEX)]});
    script["answers"]["session/set_config_option"] = json!({"result": kept});
    let s = following(script, json!({}), "manual").await;
    let failed = handed_over(&s, "s1", "t1").await;
    assert_eq!(failed["status"], "failed");
    assert_eq!(
        failed["reason"],
        "Fake did not take the mode \"workspace-write\": it reports \"agent\". Pick a mode in the composer."
    );
    assert!(logged(&s, "session/prompt").is_empty());
}
