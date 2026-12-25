//! Slack as an attention channel, against a stand-in for Slack and a fake bus:
//! the bus keeps `state::*` in memory, records every call the worker makes (the
//! baggage included) and plays the control plane's `channels::pair` and `reply`.

#[allow(dead_code)]
#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;
mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_activity::channel::{
    ACCEPT_FIRST, CANNOT_ANSWER, CHANNEL_CONTRACT, ChannelAction, ChannelItem, ChannelQuestion,
    ConnectRequest, DeliverRequest, DeliverTo, LinkRequest, WithdrawRequest,
};
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use slack::WorkerConfig;
use slack::channel;
use slack::config::ModelRef;
use slack::deps::Deps;
use slack::types::{EventCallback, InteractionPayload};
use support::standin::{self, Request, Response, StandIn};

/// The channel the app posts to (the person's DM).
const DEST: &str = "D1";
/// A person of the workspace, as the control plane names them.
const ANA: &str = "T1:UANA";

#[derive(Clone, Debug)]
struct Call {
    function_id: String,
    data: Value,
    baggage: Option<String>,
}

#[derive(Default)]
struct Bus {
    kv: HashMap<String, Value>,
    calls: Vec<Call>,
    /// What `channels::pair` answers. Without it, the person disconnected Slack.
    pair_ok: bool,
    /// The control plane does not answer.
    away: bool,
    /// Where the control plane says the channel sends already; without it, it
    /// does not say (an older one, or none).
    sends_to: Option<&'static str>,
    /// Stored while Slack takes the next `chat.update`: `(key, value)`.
    during_update: Option<(String, Value)>,
    /// The functions that fail, with the error each gives; `null` never answers.
    fail: HashMap<&'static str, Value>,
}

struct Rig {
    deps: Arc<Deps>,
    slack: StandIn,
    bus: Arc<Mutex<Bus>>,
    _engine: fake_engine::FakeEngine,
}

fn body_of(request: &Request) -> Value {
    serde_json::from_slice(&request.body).unwrap_or_else(|_| request.form())
}

impl Rig {
    fn calls_of(&self, function_id: &str) -> Vec<Call> {
        self.bus
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| c.function_id == function_id)
            .cloned()
            .collect()
    }

    fn slack_calls(&self, method: &str) -> Vec<Value> {
        self.slack
            .requests()
            .iter()
            .filter(|r| r.path == format!("/api/{method}"))
            .map(body_of)
            .collect()
    }

    fn stored(&self, key: &str) -> Option<Value> {
        self.bus.lock().unwrap().kv.get(key).cloned()
    }

    fn store(&self, key: &str, value: Value) {
        self.bus.lock().unwrap().kv.insert(key.into(), value);
    }
}

async fn rig(pair_ok: bool) -> Rig {
    let bus = Arc::new(Mutex::new(Bus {
        pair_ok,
        ..Bus::default()
    }));
    let shared = bus.clone();
    let slack = standin::start(move |r| match r.path.as_str() {
        "/api/chat.update" => {
            let mut bus = shared.lock().unwrap();
            if let Some((key, value)) = bus.during_update.take() {
                bus.kv.insert(key, value);
            }
            Response::json(json!({ "ok": true }))
        }
        "/api/conversations.open" => Response::json(match body_of(r)["users"].as_str() {
            Some("UBOB") => json!({ "ok": true, "channel": { "id": "DBOB" } }),
            Some("UNOBODY") => json!({ "ok": false, "error": "user_not_found" }),
            _ => json!({ "ok": true, "channel": { "id": "D1" } }),
        }),
        "/api/conversations.info" => Response::json(match body_of(r)["channel"].as_str() {
            Some("D1") => json!({ "ok": true, "channel": { "id": "D1", "user": "UANA" } }),
            Some("DBOB") => json!({ "ok": true, "channel": { "id": "DBOB", "user": "UBOB" } }),
            Some("DTWO" | "C404") => json!({ "ok": false, "error": "channel_not_found" }),
            _ => json!({ "ok": true, "channel": { "id": "C7", "name": "alerts" } }),
        }),
        "/api/auth.test" => Response::json(
            json!({ "ok": true, "team": "Acme", "team_id": "T1", "user_id": "UINST" }),
        ),
        "/api/chat.postMessage" => Response::json(match body_of(r)["channel"].as_str() {
            Some("CNOAPP") => json!({ "ok": false, "error": "not_in_channel" }),
            Some("#alerts") => json!({ "ok": true, "ts": "100.1", "channel": "C7" }),
            _ => json!({ "ok": true, "ts": "100.1" }),
        }),
        "/api/users.info" => Response::json(
            json!({ "ok": true, "user": { "name": "ana.s", "profile": { "display_name": "ana" } } }),
        ),
        "/api/chat.getPermalink" => Response::json(
            json!({ "ok": true, "permalink": "https://acme.slack.com/archives/D1/p71" }),
        ),
        "/api/conversations.replies" => Response::json(json!({ "ok": true, "messages": [] })),
        _ => Response::json(json!({ "ok": true })),
    })
    .await;
    let shared = bus.clone();
    let engine = fake_engine::start(move |message| {
        if message["type"] != "invokefunction" {
            return vec![];
        }
        let function_id = message["function_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let data = message["data"].clone();
        let mut bus = shared.lock().unwrap();
        bus.calls.push(Call {
            function_id: function_id.clone(),
            data: data.clone(),
            baggage: message["baggage"].as_str().map(str::to_string),
        });
        let key = |data: &Value| data["key"].as_str().unwrap_or_default().to_string();
        let mut reply = json!({
            "type": "invocationresult",
            "invocation_id": message["invocation_id"],
            "function_id": function_id,
        });
        if let Some(error) = bus.fail.get(function_id.as_str()) {
            reply["error"] = error.clone();
            return if error.is_null() { vec![] } else { vec![reply] };
        }
        let result = match function_id.as_str() {
            control_plane if bus.away && control_plane.starts_with("control-plane::") => {
                Err(control_plane.to_string())
            }
            "state::get" => Ok(bus.kv.get(&key(&data)).cloned().unwrap_or(Value::Null)),
            "state::set" => {
                bus.kv.insert(key(&data), data["value"].clone());
                Ok(Value::Null)
            }
            "state::delete" => {
                bus.kv.remove(&key(&data));
                Ok(Value::Null)
            }
            "state::entries" => {
                let prefix = data["prefix"].as_str().unwrap_or_default();
                let of = |(key, value): (&String, &Value)| json!({ "key": key, "value": value });
                let entries = bus.kv.iter().filter(|(key, _)| key.starts_with(prefix));
                Ok(json!({ "entries": entries.map(of).collect::<Vec<_>>() }))
            }
            "control-plane::channels::destination" if !bus.pair_ok => {
                Ok(json!({ "disconnected": true }))
            }
            "control-plane::messages::received" => {
                Ok(json!({ "accepted": true, "thread_id": "th_1" }))
            }
            "control-plane::channels::destination" if bus.sends_to.is_some() => {
                Ok(json!({ "sends_to": bus.sends_to }))
            }
            "control-plane::channels::pair" if bus.sends_to.is_some() => {
                let asks = data["by"] != "message";
                Ok(json!({ "paired": false, "sends_to": bus.sends_to, "pending": asks }))
            }
            "control-plane::channels::pair" => Ok(if bus.pair_ok {
                json!({ "paired": true, "machine_name": "Work laptop" })
            } else {
                json!({ "paired": false })
            }),
            "control-plane::channels::reply" => Ok(if data["item_ref"] == "r_closed" {
                json!({ "result": "refused", "reason": "item_closed" })
            } else if data["given_in"] != DEST && data["given_in"] != "#alerts" {
                json!({ "result": "refused", "reason": "not_destination" })
            } else if data["item_ref"] == "r_denied" {
                json!({ "result": "refused", "reason": "item_closed", "standing": "denied" })
            } else {
                json!({ "result": "applied" })
            }),
            "harness::send" => {
                Ok(json!({ "session_id": "s_1", "turn_id": "t_1", "accepted": true }))
            }
            // The call held since 1600 was approved already, and it ran.
            "approval::resolve" if data["pending_at"] == 1_600 => {
                Ok(json!({ "resolved": data["decision"] == "allow", "standing": "ran" }))
            }
            "approval::resolve" => Ok(json!({ "resolved": data["pending_at"] != 1_900 })),
            "approval::approve-always" => Ok(json!({})),
            other => Err(other.to_string()),
        };
        match result {
            Ok(value) => reply["result"] = value,
            Err(function) => {
                reply["error"] = json!({ "code": "function_not_found", "message": function })
            }
        }
        vec![reply]
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let cfg = WorkerConfig {
        bot_token: "xoxb-bot".into(),
        api_base_url: format!("{}/api", slack.origin),
        default_model: Some(ModelRef {
            provider: "p".into(),
            id: "m".into(),
        }),
        timeout_ms: 5_000,
        ..WorkerConfig::default()
    };
    let deps = Arc::new(Deps::with_secret_fetch(
        iii,
        Arc::new(RwLock::new(Arc::new(cfg))),
        standin::fetch(Arc::default()),
    ));
    Rig {
        deps,
        slack,
        bus,
        _engine: engine,
    }
}

fn approval(item_ref: &str) -> DeliverRequest {
    DeliverRequest {
        item: ChannelItem {
            contract: CHANNEL_CONTRACT,
            item_ref: item_ref.into(),
            machine: "Work laptop".into(),
            project: Some("my-app".into()),
            kind: "approval".into(),
            severity: "warning".into(),
            who: "Agent session".into(),
            asks: None,
            function_id: Some("github::pr::create".into()),
            question: None,
            actions: vec![
                ChannelAction {
                    id: "approve".into(),
                    label: "Approve".into(),
                },
                ChannelAction {
                    id: "deny".into(),
                    label: "Deny".into(),
                },
            ],
            created_at: 1,
        },
        to: DeliverTo {
            sender_id: DEST.into(),
        },
        origin_ref: None,
    }
}

fn question(item_ref: &str) -> DeliverRequest {
    let mut request = approval(item_ref);
    request.item.kind = "question".into();
    request.item.function_id = None;
    request.item.question = Some(ChannelQuestion {
        text: "Which branch?".into(),
        options: vec!["main".into(), "dev".into()],
        multiple: false,
    });
    request.item.actions = vec![ChannelAction {
        id: "answer".into(),
        label: "Answer".into(),
    }];
    request
}

fn message(user: &str, text: &str, ts: &str, thread_ts: Option<&str>) -> EventCallback {
    message_in("D1", user, text, ts, thread_ts)
}

fn message_in(
    channel: &str,
    user: &str,
    text: &str,
    ts: &str,
    thread_ts: Option<&str>,
) -> EventCallback {
    serde_json::from_value(json!({
        "team_id": "T1",
        "event_id": format!("Ev{ts}"),
        "event": { "type": "message", "user": user, "text": text, "channel": channel,
                   "channel_type": "im", "ts": ts, "thread_ts": thread_ts }
    }))
    .unwrap()
}

fn click(user: &str, action_id: &str, value: &str) -> InteractionPayload {
    click_in("D1", user, action_id, value)
}

fn click_in(channel: &str, user: &str, action_id: &str, value: &str) -> InteractionPayload {
    serde_json::from_value(json!({
        "type": "block_actions",
        "user": { "id": user, "team_id": "T1" },
        "team": { "id": "T1" },
        "channel": { "id": channel },
        "message": { "ts": "100.1" },
        "actions": [{ "action_id": action_id, "value": value }]
    }))
    .unwrap()
}

/// What a card says came of it: the foot in place of its buttons, or all that is
/// left of an older one.
fn outcome(update: &Value) -> &str {
    let blocks = update["blocks"].as_array().unwrap();
    let foot = blocks.last().map(|foot| &foot["elements"][0]["text"]);
    foot.unwrap_or(&update["text"]).as_str().unwrap()
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}

#[tokio::test]
async fn a_delivered_item_is_a_message_in_the_channel_with_buttons() {
    let rig = rig(true).await;
    let answer = channel::deliver(&rig.deps, approval("r_1")).await;
    assert!(answer.delivered, "{answer:?}");

    assert!(rig.slack_calls("conversations.open").is_empty());
    let posted = &rig.slack_calls("chat.postMessage")[0];
    assert_eq!(posted["channel"], "D1");
    let blocks = serde_json::to_string(&posted["blocks"]).unwrap();
    assert!(blocks.contains("github::pr::create") && blocks.contains("my-app"));
    assert!(blocks.contains("\"value\":\"r_1\"") && blocks.contains("iii_approve"));
    assert!(!blocks.contains("Which branch"), "nothing outside the item");
    assert!(rig.stored("channel:item:r_1").is_some());
}

#[tokio::test]
async fn a_delivery_to_nobody_is_refused_with_a_reason() {
    let rig = rig(true).await;
    let mut request = approval("r_1");
    request.to.sender_id = " ".into();
    let answer = channel::deliver(&rig.deps, request).await;
    assert!(!answer.delivered);
    assert_eq!(answer.reason.as_deref(), Some("bad_sender"));
}

#[tokio::test]
async fn withdrawing_takes_the_buttons_away_and_says_where() {
    let rig = rig(true).await;
    channel::deliver(&rig.deps, approval("r_1")).await;
    channel::withdraw(
        &rig.deps,
        WithdrawRequest {
            item_ref: "r_1".into(),
            outcome: "approved".into(),
            resolved_in: "console".into(),
            by: None,
            answer: None,
        },
    )
    .await
    .unwrap();

    let update = &rig.slack_calls("chat.update")[0];
    assert_eq!(update["channel"], "D1");
    assert_eq!(update["ts"], "100.1");
    let shown = serde_json::to_string(&update["blocks"]).unwrap();
    assert!(shown.contains("Approved on the Console."), "{shown}");
    assert!(!shown.contains("actions"), "no buttons are left");
    assert!(rig.stored("channel:item:r_1").is_none());
    // A second withdraw has nothing left to edit.
    channel::withdraw(
        &rig.deps,
        WithdrawRequest {
            item_ref: "r_1".into(),
            outcome: "closed".into(),
            resolved_in: "console".into(),
            by: None,
            answer: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(rig.slack_calls("chat.update").len(), 1);
}

fn with_config(rig: &Rig, edit: impl FnOnce(&mut WorkerConfig)) {
    let mut cfg = (*futures_cfg(rig)).clone();
    edit(&mut cfg);
    *rig.deps.config.try_write().unwrap() = Arc::new(cfg);
}

fn futures_cfg(rig: &Rig) -> Arc<WorkerConfig> {
    rig.deps.config.try_read().unwrap().clone()
}

#[tokio::test]
async fn the_configured_channel_is_where_the_app_posts_and_it_says_so_once() {
    let rig = rig(true).await;
    with_config(&rig, |cfg| cfg.default_channel = Some("C7".into()));
    assert_eq!(
        channel::announce(&rig.deps, true).await,
        channel::Announced::Said
    );
    let pairs = rig.calls_of("control-plane::channels::pair");
    assert_eq!(
        pairs[0].data,
        json!({ "channel": "slack", "sender": { "id": "C7", "label": "#alerts" }, "by": "config" })
    );
    let said = &rig.slack_calls("chat.postMessage")[0];
    assert_eq!(said["channel"], "C7");
    assert!(
        said["text"]
            .as_str()
            .unwrap()
            .contains("Linked to Work laptop")
    );
    assert_eq!(rig.stored("channel:sender"), Some(json!("C7")));

    // At start again: it says it, without a second confirmation.
    channel::announce(&rig.deps, true).await;
    assert_eq!(rig.calls_of("control-plane::channels::pair").len(), 2);
    assert_eq!(rig.slack_calls("chat.postMessage").len(), 1);
    // Nothing changed: nothing is said.
    channel::announce(&rig.deps, false).await;
    assert_eq!(rig.calls_of("control-plane::channels::pair").len(), 2);

    // The channel changes: it says the new one and confirms there.
    with_config(&rig, |cfg| cfg.default_channel = Some("C8".into()));
    channel::announce(&rig.deps, false).await;
    assert_eq!(rig.calls_of("control-plane::channels::pair").len(), 3);
    assert_eq!(rig.slack_calls("chat.postMessage").len(), 2);
}

#[tokio::test]
async fn a_disconnect_is_forgotten_at_once_and_connect_says_where_it_posts_again() {
    let rig = rig(true).await;
    with_config(&rig, |cfg| cfg.default_channel = Some("C7".into()));
    channel::announce(&rig.deps, true).await;
    let connect = |connected| {
        let request = ConnectRequest {
            connected,
            ..ConnectRequest::default()
        };
        channel::connect(&rig.deps, request)
    };
    connect(false).await.unwrap();
    assert_eq!(rig.stored("channel:sender"), Some(json!("")));
    // With a channel configured anybody talks to the agent, linked or not, and
    // that does not connect it.
    slack::dispatch::process_event(&rig.deps, message("UANA", "hello", "1.1", None)).await;
    assert_eq!(rig.calls_of("control-plane::channels::pair").len(), 1);

    connect(true).await.unwrap();
    let pairs = rig.calls_of("control-plane::channels::pair");
    assert_eq!(
        pairs[1].data,
        json!({ "channel": "slack", "sender": { "id": "C7", "label": "#alerts" }, "by": "request" })
    );
    assert_eq!(rig.stored("channel:sender"), Some(json!("C7")));
}

/// D-81: with nowhere configured, a Slack the person disconnected takes no DM,
/// runs nothing and lets nobody decide, also when the worker lost that it was
/// disconnected. What anybody writes to the bot is a message for the person.
/// After Connect the first DM links.
#[tokio::test]
async fn a_disconnected_slack_takes_nobody_until_the_person_connects_it() {
    for lost in [false, true] {
        let rig = rig(true).await;
        rig.store("channel:sender", json!(DEST));
        rig.store(
            "session:s_9:target",
            json!({ "channel": DEST, "thread_ts": "5.0" }),
        );
        rig.bus.lock().unwrap().pair_ok = false;
        channel::connect(&rig.deps, ConnectRequest::default())
            .await
            .unwrap();
        assert_eq!(rig.stored("session:s_9:target"), None);
        if lost {
            rig.bus.lock().unwrap().kv.remove("channel:sender");
        }
        // Bob first, then the person of before: neither is taken.
        for event in [
            message_in("DBOB", "UBOB", "hello", "1.1", None),
            message("UANA", "are you there?", "1.2", None),
        ] {
            slack::dispatch::process_event(&rig.deps, event).await;
        }
        assert!(rig.slack_calls("chat.postMessage").is_empty(), "{lost}");
        let start = message_in("DBOB", "UBOB", "start", "1.3", None);
        slack::dispatch::process_event(&rig.deps, start).await;
        let said = rig.slack_calls("chat.postMessage");
        assert_eq!(said.len(), 1, "{lost}: {said:?}");
        assert_eq!(said[0]["channel"], "DBOB");
        assert_eq!(said[0]["text"], ACCEPT_FIRST);
        let received = rig.calls_of("control-plane::messages::received");
        let texts: Vec<_> = received.iter().map(|r| r.data["text"].clone()).collect();
        assert_eq!(texts, ["hello", "are you there?"], "{lost}");
        assert!(rig.calls_of("harness::send").is_empty());

        // An approval asked before is answered by nobody, here or there.
        rig.store(
            "cb:c_1",
            json!({ "session_id": "s_9", "function_call_id": "c_1",
                    "function_id": "shell::exec", "channel": DEST, "message_ts": "100.1" }),
        );
        for away in [false, true] {
            rig.bus.lock().unwrap().away = away;
            for (place, user) in [(DEST, "UANA"), ("DBOB", "UBOB")] {
                let press = click_in(place, user, "slack_approve", "c_1");
                slack::dispatch::process_interaction(&rig.deps, press).await;
            }
        }
        let told = rig.slack_calls("chat.postEphemeral");
        assert_eq!(told.len(), 4);
        assert!(told.iter().all(|t| t["text"] == CANNOT_ANSWER), "{told:?}");
        assert!(rig.calls_of("approval::resolve").is_empty(), "{lost}");
        rig.bus.lock().unwrap().away = false;

        rig.bus.lock().unwrap().pair_ok = true;
        let connected = ConnectRequest {
            connected: true,
            ..ConnectRequest::default()
        };
        channel::connect(&rig.deps, connected).await.unwrap();
        slack::dispatch::process_event(&rig.deps, message("UANA", "hi", "1.4", None)).await;
        assert_eq!(rig.stored("channel:sender"), Some(json!(DEST)), "{lost}");
    }
}

/// Disconnected while the worker was off: the control plane does not take where
/// it posts, and the worker keeps that nobody receives.
#[tokio::test]
async fn a_worker_that_was_off_learns_of_the_disconnect_as_it_starts() {
    let rig = rig(false).await;
    with_config(&rig, |cfg| cfg.default_channel = Some("C7".into()));
    rig.store("channel:sender", json!("C7"));
    assert_eq!(
        channel::announce(&rig.deps, true).await,
        channel::Announced::NoTarget
    );
    assert_eq!(rig.stored("channel:sender"), Some(json!("")));
}

#[tokio::test]
async fn without_a_channel_the_installers_dm_is_where_it_posts() {
    let rig = rig(true).await;
    with_config(&rig, |cfg| cfg.user_token = Some("xoxp-installer".into()));
    assert_eq!(
        channel::announce(&rig.deps, true).await,
        channel::Announced::Said
    );
    assert_eq!(rig.slack_calls("conversations.open")[0]["users"], "UINST");
    let pairs = rig.calls_of("control-plane::channels::pair");
    assert_eq!(
        pairs[0].data,
        json!({ "channel": "slack", "sender": { "id": "D1", "label": "@ana" }, "by": "config" })
    );
}

#[tokio::test]
async fn with_a_bot_token_alone_the_first_dm_is_where_it_posts() {
    let rig = rig(true).await;
    assert_eq!(
        channel::announce(&rig.deps, true).await,
        channel::Announced::NoTarget
    );
    slack::dispatch::process_event(&rig.deps, message("UANA", "hello", "1.1", None)).await;
    let pairs = rig.calls_of("control-plane::channels::pair");
    assert_eq!(
        pairs[0].data,
        json!({ "channel": "slack", "sender": { "id": "D1", "label": "@ana" }, "by": "message" })
    );
    assert!(
        rig.slack_calls("chat.postMessage")[0]["text"]
            .as_str()
            .unwrap()
            .contains("Linked to Work laptop")
    );
    slack::dispatch::process_event(&rig.deps, message("UANA", "again", "1.2", None)).await;
    assert_eq!(rig.calls_of("control-plane::channels::pair").len(), 1);
}

/// D-81: a worker that lost where it posts learns it from the control plane.
#[tokio::test]
async fn a_strangers_dm_does_not_take_the_place_the_control_plane_still_has() {
    let rig = rig(true).await;
    rig.bus.lock().unwrap().sends_to = Some("DADA");
    slack::dispatch::process_event(&rig.deps, message("UBOB", "hello", "1.1", None)).await;
    assert_eq!(rig.stored("channel:sender"), Some(json!("DADA")));
    assert!(
        rig.slack_calls("chat.postMessage")
            .iter()
            .all(|m| { !m["text"].as_str().unwrap_or_default().contains("Linked to") })
    );
    // The next one asks nothing.
    slack::dispatch::process_event(&rig.deps, message("UBOB", "again", "1.2", None)).await;
    assert_eq!(rig.calls_of("control-plane::channels::pair").len(), 1);
}

#[tokio::test]
async fn anybodys_click_there_is_applied_and_carries_who_pressed_and_where() {
    let rig = rig(true).await;
    channel::deliver(&rig.deps, approval("r_1")).await;
    slack::dispatch::process_interaction(&rig.deps, click("UBOB", "iii_approve", "r_1")).await;
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(
        *reply,
        json!({ "channel": "slack", "item_ref": "r_1", "action_id": "approve",
                "sender": { "id": "T1:UBOB", "verified": true, "label": "@ana" }, "given_in": "D1" })
    );
    assert!(rig.slack_calls("chat.postEphemeral").is_empty());
}

#[tokio::test]
async fn a_closed_item_is_told_so_to_the_person_only_without_naming_it() {
    let rig = rig(true).await;
    slack::dispatch::process_interaction(&rig.deps, click("UBOB", "iii_approve", "r_closed")).await;
    let told = &rig.slack_calls("chat.postEphemeral")[0];
    assert_eq!(told["user"], "UBOB");
    assert_eq!(told["text"], "That one is already closed.");
}

/// Answered somewhere else first, and this machine knows how.
#[tokio::test]
async fn an_item_decided_before_is_told_by_that_decision() {
    let rig = rig(true).await;
    slack::dispatch::process_interaction(&rig.deps, click("UBOB", "iii_approve", "r_denied")).await;
    let told = &rig.slack_calls("chat.postEphemeral")[0];
    assert_eq!(told["text"], "It was already denied.");
}

#[tokio::test]
async fn an_option_button_answers_with_that_option() {
    let rig = rig(true).await;
    channel::deliver(&rig.deps, question("r_2")).await;
    slack::dispatch::process_interaction(&rig.deps, click("UANA", "iii_option_1", "r_2")).await;
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(reply["action_id"], "answer");
    assert_eq!(reply["input"], json!({ "option_index": 1 }));
    assert_eq!(
        reply["sender"],
        json!({ "id": ANA, "verified": true, "label": "@ana" })
    );
}

#[tokio::test]
async fn a_text_reply_in_the_items_thread_answers_it_and_starts_no_turn() {
    let rig = rig(true).await;
    channel::deliver(&rig.deps, question("r_2")).await;
    slack::dispatch::process_event(
        &rig.deps,
        message("UANA", "  use the release branch ", "100.2", Some("100.1")),
    )
    .await;
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(reply["item_ref"], "r_2");
    assert_eq!(reply["action_id"], "answer");
    assert_eq!(reply["input"], json!({ "text": "use the release branch" }));
    assert_eq!(
        reply["sender"],
        json!({ "id": ANA, "verified": true, "label": "@ana" })
    );
    assert!(rig.calls_of("harness::send").is_empty());

    // Someone else's reply in that thread answers too.
    slack::dispatch::process_event(&rig.deps, message("UBOB", "dev", "100.3", Some("100.1"))).await;
    let replies = rig.calls_of("control-plane::channels::reply");
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[1].data["sender"]["id"], "T1:UBOB");
}

#[tokio::test]
async fn a_session_threads_buttons_accept_anybody_where_the_channel_posts() {
    let rig = rig(true).await;
    rig.store("channel:sender", json!(DEST));
    rig.store(
        "cb:c_1",
        json!({ "session_id": "s_9", "function_call_id": "c_1",
                "function_id": "shell::exec", "channel": "C9", "message_ts": "100.1" }),
    );
    slack::dispatch::process_interaction(&rig.deps, click("UBOB", "slack_approve", "c_1")).await;
    assert_eq!(rig.calls_of("approval::resolve").len(), 1);
    assert!(rig.slack_calls("chat.postEphemeral").is_empty());
}

#[tokio::test]
async fn a_card_answers_only_the_hold_it_shows() {
    let rig = rig(true).await;
    rig.store(
        "session:s_9:target",
        json!({ "channel": "C9", "thread_ts": "5.0" }),
    );
    let hold = |at: i64| {
        serde_json::from_value(json!({ "session_id": "s_9", "function_call_id": "c_1",
            "function_id": "shell::fs::rm", "pending_at": at }))
        .unwrap()
    };
    // The same call is held twice: the second time for something else.
    for at in [1_700, 1_800] {
        slack::approvals::ask(&rig.deps, &hold(at))
            .await
            .unwrap();
    }
    let buttons: Vec<String> = (rig.slack_calls("chat.postMessage").iter())
        .map(|card| {
            card["blocks"][1]["elements"][0]["value"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(buttons.len(), 2);
    assert_ne!(buttons[0], buttons[1]);

    // A late click on the first card approves nothing, and the first card says so.
    slack::dispatch::process_interaction(&rig.deps, click("UANA", "slack_approve", &buttons[0]))
        .await;
    assert!(rig.calls_of("approval::resolve").is_empty());
    let told = rig.slack_calls("chat.update").pop().unwrap();
    assert_eq!(
        (&told["channel"], &told["ts"]),
        (&json!("D1"), &json!("100.1"))
    );
    assert!(
        told["text"]
            .as_str()
            .unwrap()
            .starts_with("Nothing was decided")
    );

    // The second still answers, for the hold it shows.
    slack::dispatch::process_interaction(&rig.deps, click("UANA", "slack_approve", &buttons[1]))
        .await;
    assert_eq!(
        rig.calls_of("approval::resolve")[0].data["pending_at"],
        1_800
    );
    let told = rig.slack_calls("chat.update").pop().unwrap();
    assert_eq!(outcome(&told), "Approved by <@UANA>");

    // Held again before its card came: the gate refuses, and the card does not say approved.
    slack::approvals::ask(&rig.deps, &hold(1_900))
        .await
        .unwrap();
    let last = rig.slack_calls("chat.postMessage").pop().unwrap();
    let value = last["blocks"][1]["elements"][0]["value"].as_str().unwrap();
    slack::dispatch::process_interaction(&rig.deps, click("UANA", "slack_approve", value)).await;
    let told = rig.slack_calls("chat.update").pop().unwrap();
    assert!(outcome(&told).starts_with("Nothing was decided"));
}

/// The call can be held again, for something else, while the gate is asked: the
/// newer card's buttons stay its own, whatever came of the answer.
#[tokio::test]
async fn a_newer_card_that_comes_during_an_answer_keeps_its_buttons() {
    for fail in [None, Some(("approval::resolve", gate_error("off")))] {
        let rig = rig(true).await;
        rig.store(
            "session:s_9:target",
            json!({ "channel": "C9", "thread_ts": "5.0" }),
        );
        waiting(&rig);
        rig.bus.lock().unwrap().fail = fail.into_iter().collect();
        let newer = serde_json::from_value(json!({ "session_id": "s_9",
            "function_call_id": "c_1", "function_id": "shell::fs::rm", "pending_at": 1_810 }))
        .unwrap();
        let (_, posted) = tokio::join!(
            slack::dispatch::process_interaction(
                &rig.deps,
                click("UANA", "slack_approve_always", "c_1@1800"),
            ),
            slack::approvals::ask(&rig.deps, &newer),
        );
        posted.unwrap();
        assert_eq!(rig.calls_of("approval::resolve").len(), 1);
        assert_eq!(rig.stored("cb:c_1").unwrap()["pending_at"], 1_810);
    }
}

/// "Approve always" becomes a rule only when the decision counted.
#[tokio::test]
async fn only_an_answer_that_counted_makes_a_rule() {
    let rig = rig(true).await;
    // The gate refuses the hold of 1900: it waits for something else by now.
    let press = async |pending_at: i64| {
        rig.store(
            "cb:c_1",
            json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec",
                    "pending_at": pending_at, "channel": "C9", "message_ts": "100.1" }),
        );
        let click = click("UANA", "slack_approve_always", &format!("c_1@{pending_at}"));
        slack::dispatch::process_interaction(&rig.deps, click).await;
        let told = rig.slack_calls("chat.update").pop();
        told.map(|told| outcome(&told).to_owned())
    };
    let rules = || rig.calls_of("approval::approve-always");

    let said = press(1_900).await.unwrap();
    assert!(said.starts_with("Nothing was decided"), "{said}");
    assert!(rules().is_empty(), "nothing was allowed");

    let fail = |at| rig.bus.lock().unwrap().fail = HashMap::from([(at, gate_error("off"))]);
    fail("approval::resolve");
    press(1_800).await;
    assert_eq!(rig.calls_of("approval::resolve").len(), 2);
    assert!(rules().is_empty(), "nobody took the answer");

    rig.bus.lock().unwrap().fail.clear();
    let always = "Approved by <@UANA>, and every later `shell::exec` in this thread";
    assert_eq!(press(1_800).await.unwrap(), always);
    assert_eq!(rules().len(), 1);
    assert_eq!(rules()[0].data["function_id"], "shell::exec");

    fail("approval::approve-always");
    let said = press(1_800).await.unwrap();
    assert!(said.contains("was not saved"), "{said}");
}

#[tokio::test]
async fn an_approval_resolved_elsewhere_loses_its_buttons_in_the_thread() {
    let rig = rig(true).await;
    rig.store(
        "cb:c_1",
        json!({ "session_id": "s_9", "function_call_id": "c_1",
                "function_id": "shell::exec", "channel": "C9", "message_ts": "100.1" }),
    );
    let event = serde_json::from_value(json!({
        "session_id": "s_9", "function_call_id": "c_1", "outcome": "allow" }))
    .unwrap();
    slack::approvals::resolved(&rig.deps, &event).await;
    let update = &rig.slack_calls("chat.update")[0];
    assert_eq!(
        (update["channel"].as_str(), update["ts"].as_str()),
        (Some("C9"), Some("100.1"))
    );
    assert_eq!(outcome(update), "Approved outside Slack");
    assert!(!update.to_string().contains("slack_approve"), "{update}");
    assert!(rig.stored("cb:c_1").is_none());
    // Nothing left to clear the second time.
    slack::approvals::resolved(&rig.deps, &event).await;
    assert_eq!(rig.slack_calls("chat.update").len(), 1);
}

/// The events come in any order: the end of a hold can be heard after the call
/// was held again, for something else, and its new card was posted.
#[tokio::test]
async fn the_end_of_a_hold_leaves_the_card_of_the_next_one() {
    let rig = rig(true).await;
    rig.store(
        "session:s_9:target",
        json!({ "channel": "C9", "thread_ts": "5.0" }),
    );
    let held = serde_json::from_value(json!({ "session_id": "s_9", "function_call_id": "c_1",
        "function_id": "shell::fs::rm", "pending_at": 1_800 }))
    .unwrap();
    slack::approvals::ask(&rig.deps, &held)
        .await
        .unwrap();
    let end = async |mut event: Value| {
        event["session_id"] = json!("s_9");
        event["function_call_id"] = json!("c_1");
        event["outcome"] = json!("allow");
        let event = serde_json::from_value(event).unwrap();
        slack::approvals::resolved(&rig.deps, &event).await;
        rig.slack_calls("chat.update").len()
    };
    // The first hold's: named by the gate, and by an older one, which gives
    // the time of the end alone.
    assert_eq!(
        end(json!({ "pending_at": 1_700, "resolved_at": 1_790 })).await,
        0
    );
    assert_eq!(end(json!({ "resolved_at": 1_790 })).await, 0);
    assert!(rig.stored("cb:c_1").is_some(), "its buttons still answer");
    // Its own closes it, late as it may be.
    assert_eq!(
        end(json!({ "pending_at": 1_800, "resolved_at": 1_850 })).await,
        1
    );
    assert!(rig.stored("cb:c_1").is_none());
}

#[tokio::test]
async fn the_end_an_older_gate_tells_closes_the_card_that_was_open_by_then() {
    let rig = rig(true).await;
    rig.store(
        "cb:c_1",
        json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec",
                "channel": "C9", "message_ts": "100.1", "pending_at": 1_700 }),
    );
    let event = serde_json::from_value(json!({ "session_id": "s_9", "function_call_id": "c_1",
        "outcome": "allow", "resolved_at": 1_790 }))
    .unwrap();
    slack::approvals::resolved(&rig.deps, &event).await;
    assert_eq!(rig.slack_calls("chat.update").len(), 1);
    assert!(rig.stored("cb:c_1").is_none());
}

#[tokio::test]
async fn a_card_posted_while_the_last_one_closes_still_answers() {
    let rig = rig(true).await;
    let card = |at: i64| {
        json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec",
                "channel": "C9", "message_ts": "100.1", "pending_at": at })
    };
    rig.store("cb:c_1", card(1_700));
    rig.bus.lock().unwrap().during_update = Some(("cb:c_1".into(), card(1_800)));
    let event = serde_json::from_value(json!({ "session_id": "s_9", "function_call_id": "c_1",
        "outcome": "allow", "pending_at": 1_700, "resolved_at": 1_790 }))
    .unwrap();
    slack::approvals::resolved(&rig.deps, &event).await;
    assert_eq!(rig.stored("cb:c_1"), Some(card(1_800)));
}

/// A click that decided nothing allows the function for later calls no more
/// than it allowed this one.
#[tokio::test]
async fn approve_always_on_a_hold_that_is_over_saves_no_rule() {
    let rig = rig(true).await;
    // The gate refuses the hold since 1900: the call is held for something else.
    for (at, resolved, rules) in [(1_900, 1, 0), (1_800, 2, 1)] {
        rig.store(
            "cb:c_1",
            json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec",
                    "channel": "C9", "message_ts": "100.1", "pending_at": at }),
        );
        let token = format!("c_1@{at}");
        slack::dispatch::process_interaction(
            &rig.deps,
            click("UANA", "slack_approve_always", &token),
        )
        .await;
        assert_eq!(rig.calls_of("approval::resolve").len(), resolved);
        assert_eq!(rig.calls_of("approval::approve-always").len(), rules);
    }
}

/// The approval counted and its reply was lost: whoever denies it next reads
/// that it was approved and ran, never "Nothing was decided", nor "deny".
#[tokio::test]
async fn a_click_that_came_second_is_told_the_decision_that_stands() {
    let rig = rig(true).await;
    for (action, said) in [
        ("slack_reject", "It was already approved, and it ran."),
        // The same decision again: it counted.
        ("slack_approve", "Approved by <@UANA>"),
    ] {
        rig.store(
            "cb:c_1",
            json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec",
                    "channel": "C9", "message_ts": "100.1", "pending_at": 1_600 }),
        );
        slack::dispatch::process_interaction(&rig.deps, click("UANA", action, "c_1@1600")).await;
        let told = rig.slack_calls("chat.update").pop().unwrap();
        assert_eq!(outcome(&told), said);
    }
}

/// The card of the call held since 1800, on record as `approvals::ask` leaves it.
fn waiting(rig: &Rig) {
    rig.store(
        "cb:c_1",
        json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec",
                "channel": "C9", "message_ts": "100.1", "pending_at": 1_800 }),
    );
}

/// The error of approval-gate, `inner` being that of its own call to the harness.
fn gate_error(inner: &str) -> Value {
    json!({ "code": "invocation_failed", "message": format!("handler error: \
        approval/harness_unavailable: harness::function::resolve failed: {inner}") })
}

/// The answers here wait for as long as `ms` for the engine.
async fn wait_up_to(rig: &Rig, ms: u64) {
    let mut cfg = rig.deps.config.write().await;
    *cfg = Arc::new(WorkerConfig {
        timeout_ms: ms,
        ..(**cfg).clone()
    });
}

/// An answer the gate did not take is not said to be one: the card stays, with
/// its buttons, and whoever clicked reads what happened in plain words.
#[tokio::test]
async fn a_click_the_gate_did_not_answer_leaves_the_card_to_try_again() {
    let rig = rig(true).await;
    wait_up_to(&rig, 300).await;
    waiting(&rig);
    let press = async || {
        let mut click = click("UANA", "slack_approve_always", "c_1@1800");
        click.message.as_mut().unwrap().thread_ts = Some("5.0".into());
        slack::dispatch::process_interaction(&rig.deps, click).await;
    };
    let missing = json!({ "code": "function_not_found", "message": "approval::resolve" });
    let down = "remote error (function_not_found): harness::function::resolve";
    for (at, error, said) in [
        ("approval::resolve", missing.clone(), "Nothing was decided"),
        ("approval::resolve", gate_error(down), "Nothing was decided"),
        ("state::get", missing, "Nothing was decided"),
        // Out of time here, or in the gate's own call: it may have counted.
        (
            "approval::resolve",
            Value::Null,
            "may or may not have counted",
        ),
        (
            "approval::resolve",
            gate_error("invocation timed out"),
            "may or may not have counted",
        ),
    ] {
        rig.bus.lock().unwrap().fail = HashMap::from([(at, error)]);
        press().await;
        let told = rig.slack_calls("chat.postEphemeral").pop().unwrap();
        let text = told["text"].as_str().unwrap();
        assert!(text.contains(said) && text.contains("ry again"), "{text}");
        for raw in ["::", "approval/", "invocation", "error"] {
            assert!(!text.contains(raw), "{text}");
        }
        assert_eq!(
            (&told["user"], &told["thread_ts"]),
            (&json!("UANA"), &json!("5.0"))
        );
        assert!(rig.slack_calls("chat.update").is_empty(), "{text}");
        assert!(rig.calls_of("approval::approve-always").is_empty());
    }
    assert_eq!(rig.slack_calls("chat.postEphemeral").len(), 5);

    // The gate is back: the same button answers.
    rig.bus.lock().unwrap().fail.clear();
    press().await;
    let told = rig.slack_calls("chat.update").pop().unwrap();
    assert!(outcome(&told).starts_with("Approved by <@UANA>, and every later"));
    assert_eq!(rig.calls_of("approval::approve-always").len(), 1);
    assert!(rig.stored("cb:c_1").is_none());
}

/// The end of the hold can be heard while its answer is still on the way: it
/// closes the card if that answer never comes back, and says nothing if it does.
#[tokio::test]
async fn the_end_heard_during_an_answer_closes_the_card_once() {
    let ended = json!({ "session_id": "s_9", "function_call_id": "c_1", "outcome": "allow",
        "pending_at": 1_800, "resolved_at": 1_850 });
    let ended = serde_json::from_value(ended).unwrap();
    for (error, said) in [
        // It may be that very answer: it is not said to come from elsewhere.
        (Some(Value::Null), "Approved"),
        (
            None,
            "Approved by <@UANA>, and every later `shell::exec` in this thread",
        ),
    ] {
        let rig = rig(true).await;
        wait_up_to(&rig, 300).await;
        waiting(&rig);
        let fail = error.map(|error| ("approval::resolve", error));
        rig.bus.lock().unwrap().fail = fail.into_iter().collect();
        tokio::join!(
            slack::dispatch::process_interaction(
                &rig.deps,
                click("UANA", "slack_approve_always", "c_1@1800"),
            ),
            slack::approvals::resolved(&rig.deps, &ended),
        );
        let told = rig.slack_calls("chat.update");
        assert_eq!(told.len(), 1, "{said}");
        assert_eq!(outcome(&told[0]), said);
        assert!(rig.stored("cb:c_1").is_none());
    }
}

#[tokio::test]
async fn an_approval_whose_rule_was_not_saved_says_so() {
    for (error, said) in [
        (
            json!({ "code": "function_not_found", "message": "approval::approve-always" }),
            "Approved by <@UANA>. The rule for later calls was not saved.",
        ),
        (
            json!({ "code": "TIMEOUT", "message": "invocation timed out" }),
            "Approved by <@UANA>. The rule for later calls may not have been saved.",
        ),
    ] {
        let rig = rig(true).await;
        waiting(&rig);
        rig.bus.lock().unwrap().fail = HashMap::from([("approval::approve-always", error)]);
        let click = click("UANA", "slack_approve_always", "c_1@1800");
        slack::dispatch::process_interaction(&rig.deps, click).await;
        assert_eq!(outcome(&rig.slack_calls("chat.update")[0]), said);
    }
}

#[tokio::test]
async fn the_session_a_thread_opens_says_where_it_came_from_by_an_opaque_ref() {
    let rig = rig(true).await;
    slack::dispatch::process_event(&rig.deps, message("UANA", "fix the build", "7.1", None)).await;
    settle().await;
    let sends = rig.calls_of("harness::send");
    assert_eq!(sends.len(), 1);
    let baggage = sends[0].baggage.clone().expect("the send carries baggage");
    let reference = slack::turn::origin_ref(Some("T1"), "D1", "7.1");
    assert!(baggage.contains("iii.started_from=slack"), "{baggage}");
    assert!(
        baggage.contains(&format!("iii.started_from.ref={reference}")),
        "{baggage}"
    );
    assert!(!baggage.contains("D1") && !baggage.contains("fix the build"));
}

#[tokio::test]
async fn the_worker_registers_the_two_channel_functions_with_the_manifest() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let engine = fake_engine::start(move |message| {
        if message["type"] == "registerfunction" {
            tx.send(message).unwrap();
        }
        vec![]
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let cfg = WorkerConfig::default();
    let deps = Arc::new(Deps::with_secret_fetch(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(cfg))),
        standin::fetch(Arc::default()),
    ));
    channel::register(&iii, &deps);
    let mut seen = HashMap::new();
    while seen.len() < 6 {
        let message = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("registered")
            .unwrap();
        seen.insert(message["id"].as_str().unwrap().to_string(), message);
    }
    let manifest = &seen["slack::attention::deliver"]["metadata"]["iii.attention_channel"];
    assert_eq!(manifest["channel"], "slack");
    assert_eq!(manifest["pairing"], "config");
    assert_eq!(manifest["withdraw"], "slack::attention::withdraw");
    assert!(seen.contains_key("slack::attention::withdraw"));
    assert_eq!(manifest["status"], "slack::attention::status");
    assert_eq!(manifest["link"], "slack::origin::link");
    assert_eq!(manifest["connect"], "slack::attention::connect");
    assert!(seen.contains_key("slack::attention::connect"));
    assert!(seen.contains_key("slack::attention::status"));
    assert!(seen.contains_key("slack::origin::link"));
    // No user token: an answer goes out as the bot.
    assert_eq!(
        manifest["inbound"],
        json!({ "reply": "slack::inbound::reply", "sends_as": "bot" })
    );
    assert!(seen.contains_key("slack::inbound::reply"));
    iii.shutdown_async().await;
}

#[tokio::test]
async fn the_message_ends_by_who_answered_here_and_by_where_otherwise() {
    let rig = rig(true).await;
    channel::deliver(&rig.deps, approval("r_1")).await;
    channel::withdraw(
        &rig.deps,
        WithdrawRequest {
            item_ref: "r_1".into(),
            outcome: "approved".into(),
            resolved_in: "slack".into(),
            by: Some("@Bob".into()),
            answer: None,
        },
    )
    .await
    .unwrap();
    channel::deliver(&rig.deps, question("r_2")).await;
    channel::withdraw(
        &rig.deps,
        WithdrawRequest {
            item_ref: "r_2".into(),
            outcome: "answered".into(),
            resolved_in: "slack".into(),
            by: Some("@Bob".into()),
            answer: Some("dev".into()),
        },
    )
    .await
    .unwrap();
    let updates = rig.slack_calls("chat.update");
    assert!(
        serde_json::to_string(&updates[0]["blocks"])
            .unwrap()
            .contains("Approved by @Bob.")
    );
    assert!(
        serde_json::to_string(&updates[1]["blocks"])
            .unwrap()
            .contains("@Bob answered dev.")
    );
}

#[tokio::test]
async fn a_question_always_carries_its_text_options_and_buttons() {
    let rig = rig(true).await;
    assert!(channel::deliver(&rig.deps, question("r_2")).await.delivered);
    let posted = &rig.slack_calls("chat.postMessage")[0];
    let shown = serde_json::to_string(&posted["blocks"]).unwrap();
    assert!(shown.contains("Which branch?") && shown.contains("iii_option_0"));
}

#[tokio::test]
async fn a_reply_in_the_thread_of_an_item_in_a_channel_answers_it() {
    let rig = rig(true).await;
    let mut request = question("r_2");
    request.to.sender_id = "C7".into();
    channel::deliver(&rig.deps, request).await;
    let in_channel: EventCallback = serde_json::from_value(json!({
        "team_id": "T1", "event_id": "Ev9",
        "event": { "type": "message", "user": "UBOB", "text": "dev", "channel": "C7",
                   "channel_type": "channel", "ts": "100.2", "thread_ts": "100.1" }
    }))
    .unwrap();
    slack::dispatch::process_event(&rig.deps, in_channel).await;
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(reply["item_ref"], "r_2");
    assert_eq!(reply["input"], json!({ "text": "dev" }));
}

#[tokio::test]
async fn a_terminal_wait_and_a_test_are_delivered_without_buttons() {
    let rig = rig(true).await;
    let mut wait = approval("r_t");
    wait.item.kind = "terminal_wait".into();
    wait.item.who = "Claude Code".into();
    wait.item.function_id = None;
    wait.item.actions = vec![];
    assert!(channel::deliver(&rig.deps, wait).await.delivered);
    let mut test = approval("r_x");
    test.item.kind = "test".into();
    test.item.actions = vec![];
    assert!(channel::deliver(&rig.deps, test).await.delivered);
    let posts = rig.slack_calls("chat.postMessage");
    let first = serde_json::to_string(&posts[0]["blocks"]).unwrap();
    assert!(
        first.contains("Claude Code")
            && first.contains("waits for you in a terminal on Work laptop")
    );
    let second = serde_json::to_string(&posts[1]["blocks"]).unwrap();
    assert!(second.contains("A test from Work laptop.") && second.contains("come back to it"));
    assert!(!first.contains("\"actions\"") && !second.contains("\"actions\""));
}

#[tokio::test]
async fn status_names_the_workspace_and_link_gives_the_threads_permalink() {
    let rig = rig(true).await;
    *rig.deps.identity.write().await = Some(slack::deps::Identity {
        team: Some("Acme".into()),
        ..Default::default()
    });
    let status = channel::status(&rig.deps).await;
    assert_eq!(
        (status.ready, status.account.as_deref()),
        (true, Some("Acme"))
    );

    slack::dispatch::process_event(&rig.deps, message("UANA", "fix the build", "7.1", None)).await;
    settle().await;
    let reference = slack::turn::origin_ref(Some("T1"), "D1", "7.1");
    let linked = channel::link(
        &rig.deps,
        LinkRequest {
            origin_ref: reference,
        },
    )
    .await;
    assert_eq!(
        linked.url.as_deref(),
        Some("https://acme.slack.com/archives/D1/p71")
    );
    assert_eq!(rig.slack_calls("chat.getPermalink")[0]["message_ts"], "7.1");
    let unknown = channel::link(
        &rig.deps,
        LinkRequest {
            origin_ref: "0".repeat(32),
        },
    )
    .await;
    assert_eq!(unknown.url, None);
}

fn posted(rig: &Rig) -> Vec<(String, String)> {
    let said = |m: &Value| {
        let of = |key: &str| m[key].as_str().unwrap().to_owned();
        (of("channel"), of("text"))
    };
    rig.slack_calls("chat.postMessage")
        .iter()
        .map(said)
        .collect()
}

/// D-81: a configuration that names another place does not move anything: the
/// control plane asks the person, and the app posts where it did.
#[tokio::test]
async fn a_changed_configuration_asks_and_moves_nothing() {
    let rig = rig(true).await;
    rig.store("channel:sender", json!("D1"));
    rig.bus.lock().unwrap().sends_to = Some("D1");
    with_config(&rig, |cfg| cfg.default_channel = Some("C7".into()));
    for force in [false, true] {
        assert_eq!(
            channel::announce(&rig.deps, force).await,
            channel::Announced::Said
        );
    }
    let asked = &rig.calls_of("control-plane::channels::pair")[0].data;
    assert_eq!(
        (&asked["by"], &asked["sender"]["id"]),
        (&json!("config"), &json!("C7"))
    );
    assert_eq!(rig.stored("channel:sender"), Some(json!("D1")));
    assert!(posted(&rig).is_empty());
}

/// D-81: `start` in another DM of the bot asks, with one line, the same each time.
#[tokio::test]
async fn start_in_another_dm_asks_the_person_and_nothing_else() {
    let rig = rig(true).await;
    rig.store("channel:sender", json!("D1"));
    rig.bus.lock().unwrap().sends_to = Some("D1");
    for (n, word) in ["start", " /Start "].into_iter().enumerate() {
        let start = message_in("DBOB", "UBOB", word, &format!("1.{n}"), None);
        slack::dispatch::process_event(&rig.deps, start).await;
    }
    let line = ("DBOB".to_owned(), ACCEPT_FIRST.to_owned());
    assert_eq!(posted(&rig), [line.clone(), line]);
    let pairs = rig.calls_of("control-plane::channels::pair");
    assert_eq!(
        pairs[0].data,
        json!({ "channel": "slack", "sender": { "id": "DBOB", "label": "@ana" }, "by": "request" })
    );
    assert_eq!(rig.stored("channel:sender"), Some(json!("D1")));
    assert!(rig.calls_of("harness::send").is_empty());
    assert!(rig.calls_of("control-plane::messages::received").is_empty());
    // Between two other people, the app is not who it is said to.
    let elsewhere = message_in("DTWO", "UBOB", "start", "2.1", None);
    slack::dispatch::process_event(&rig.deps, elsewhere).await;
    assert_eq!(rig.calls_of("control-plane::channels::pair").len(), 2);
}

/// D-81: a thread's buttons, old ones too, are for whoever the channel posts to
/// now: anybody in that place, and who that DM is with in any thread.
#[tokio::test]
async fn a_click_from_elsewhere_decides_nothing_even_on_an_old_card() {
    let card = |rig: &Rig| {
        rig.store(
            "cb:c_1",
            json!({ "session_id": "s_9", "function_call_id": "c_1",
                    "function_id": "shell::exec", "channel": "C9", "message_ts": "100.1" }),
        );
    };
    let refused = async |rig: &Rig, channel: &str, user: &str| {
        card(rig);
        let before = rig.slack_calls("chat.postEphemeral").len();
        for button in ["slack_approve", "slack_reject", "slack_approve_always"] {
            let click = click_in(channel, user, button, "c_1");
            slack::dispatch::process_interaction(&rig.deps, click).await;
        }
        assert!(rig.calls_of("approval::resolve").is_empty());
        assert!(rig.calls_of("approval::approve-always").is_empty());
        let told = rig.slack_calls("chat.postEphemeral");
        assert_eq!(told.len(), before + 3);
        assert_eq!(told.last().unwrap()["text"], CANNOT_ANSWER);
        assert!(rig.stored("cb:c_1").is_some(), "it still waits");
    };

    // The channel posts to Ana's DM, by the control plane or by memory alone.
    for control_plane in [true, false] {
        let rig = rig(true).await;
        rig.store("channel:sender", json!("D1"));
        if control_plane {
            rig.store("channel:sender", json!("DBOB"));
            rig.bus.lock().unwrap().sends_to = Some("D1");
        }
        refused(&rig, "C9", "UBOB").await;
        refused(&rig, "DBOB", "UBOB").await;
        let ana = click_in("C9", "UANA", "slack_approve", "c_1");
        slack::dispatch::process_interaction(&rig.deps, ana).await;
        assert_eq!(rig.calls_of("approval::resolve").len(), 1);
    }

    // It moved to #alerts: Ana's own DM, and whose token the app has, do not count.
    let rig = rig(true).await;
    with_config(&rig, |cfg| cfg.user_token = Some("xoxp-installer".into()));
    rig.store("channel:sender", json!("D1"));
    rig.bus.lock().unwrap().sends_to = Some("C7");
    refused(&rig, "D1", "UANA").await;
    refused(&rig, "C9", "UINST").await;
    let there = click_in("C7", "UBOB", "slack_approve", "c_1");
    slack::dispatch::process_interaction(&rig.deps, there).await;
    assert_eq!(rig.calls_of("approval::resolve").len(), 1);

    // The buttons of an item.
    let click = click_in("DBOB", "UBOB", "iii_approve", "r_1");
    slack::dispatch::process_interaction(&rig.deps, click).await;
    let told = rig.slack_calls("chat.postEphemeral");
    assert_eq!(told.last().unwrap()["text"], CANNOT_ANSWER);
}

#[tokio::test]
async fn work_somebody_else_started_waits_for_the_person_without_buttons_there() {
    let rig = rig(true).await;
    rig.store("channel:sender", json!("D1"));
    let held =
        json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec" });
    for (who, buttons) in [("UBOB", false), ("UANA", true)] {
        rig.store(
            "session:s_9:target",
            json!({ "channel": "C9", "thread_ts": "5.0", "recipient_user_id": who }),
        );
        let held = serde_json::from_value(held.clone()).unwrap();
        slack::approvals::ask(&rig.deps, &held)
            .await
            .unwrap();
        let card = rig.slack_calls("chat.postMessage").pop().unwrap();
        assert_eq!(card["channel"], "C9");
        assert_eq!(card.get("blocks").is_some(), buttons, "{card}");
        assert_eq!(card["text"].as_str().unwrap().contains("shell"), buttons);
    }
}

/// The control plane hands every item over; the thread that opened the work asks
/// there itself only when whoever the channel posts to may answer there.
#[tokio::test]
async fn an_item_of_the_persons_own_thread_is_not_said_twice() {
    let rig = rig(true).await;
    let origin =
        |channel: &str, user: &str| json!({ "channel": channel, "thread_ts": "5.0", "user": user });
    for (at, said) in [
        (origin("C9", "UANA"), false),
        (origin("D1", "UBOB"), false),
        (origin("C9", "UBOB"), true),
        (json!({ "channel": "C9", "thread_ts": "5.0" }), true),
    ] {
        rig.store("origin:o_1", at.clone());
        let mut request = approval("r_1");
        request.origin_ref = Some("o_1".into());
        let answer = channel::deliver(&rig.deps, request).await;
        assert_eq!(answer.delivered, said, "{at}: {answer:?}");
        if !said {
            assert_eq!(answer.reason.as_deref(), Some("already_in_thread"));
        }
    }
}

/// D-81: the person says where it posts. The new place hears it once; the DM of
/// before hears nothing, and the agent's threads there show nothing more.
#[tokio::test]
async fn the_person_makes_it_post_somewhere_else() {
    let rig = rig(true).await;
    rig.store("channel:sender", json!("D1"));
    rig.store(
        "session:s_9:target",
        json!({ "channel": "D1", "thread_ts": "5.0" }),
    );
    rig.store(
        "session:s_8:target",
        json!({ "channel": "C9", "thread_ts": "6.0" }),
    );
    let to = |to: &str| ConnectRequest {
        connected: true,
        check: true,
        sends_to: Some(to.into()),
        machine_name: Some("Work laptop".into()),
    };
    for wrong in ["#alerts", "C404", "UNOBODY", "CNOAPP", "bob"] {
        let error = channel::connect(&rig.deps, to(wrong)).await.unwrap_err();
        assert!(error.to_string().contains("unknown_destination"), "{error}");
    }
    assert_eq!(rig.stored("channel:sender"), Some(json!("D1")));
    let before = posted(&rig).len();

    let place = channel::connect(&rig.deps, to("UBOB")).await.unwrap();
    let place = place.sends_to.unwrap();
    assert_eq!(
        (place.id.as_str(), place.label.as_deref()),
        ("DBOB", Some("@ana"))
    );
    channel::connect(&rig.deps, to("DBOB")).await.unwrap();
    assert_eq!(rig.stored("channel:sender"), Some(json!("DBOB")));
    let line = "Linked to Work laptop. What needs you there will arrive in this chat.";
    assert_eq!(
        posted(&rig)[before..],
        [("DBOB".to_owned(), line.to_owned())]
    );
    assert_eq!(rig.stored("session:s_9:target"), None);
    assert!(rig.stored("session:s_8:target").is_some());

    let place = channel::connect(&rig.deps, to("C7")).await.unwrap();
    assert_eq!(place.sends_to.unwrap().label.as_deref(), Some("#alerts"));

    // Whom the person accepted is taken as it is, whatever Slack says.
    let accepted = ConnectRequest {
        check: false,
        ..to("CNOAPP")
    };
    channel::connect(&rig.deps, accepted).await.unwrap();
    assert_eq!(rig.stored("channel:sender"), Some(json!("CNOAPP")));
}

/// Slack takes a channel's name too, and answers its id: the answers given there
/// are the ones of that destination.
#[tokio::test]
async fn a_destination_written_by_name_still_answers() {
    let rig = rig(true).await;
    let mut request = approval("r_1");
    request.to.sender_id = "#alerts".into();
    assert!(channel::deliver(&rig.deps, request).await.delivered);
    let click = click_in("C7", "UBOB", "iii_approve", "r_1");
    slack::dispatch::process_interaction(&rig.deps, click).await;
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(reply["given_in"], "#alerts");
    assert!(rig.slack_calls("chat.postEphemeral").is_empty());
}

/// `internal_only`: a guest answers nothing and links nothing, by a button, in an
/// item's thread or with a word, and is told so each time.
#[tokio::test]
async fn who_may_not_use_the_app_answers_nothing_and_links_nothing() {
    // The stand-in's `users.info` does not say that anybody is a full member.
    let rig = rig(true).await;
    with_config(&rig, |cfg| cfg.internal_only = true);
    assert!(channel::deliver(&rig.deps, question("r_1")).await.delivered);
    waiting(&rig);
    for (action, value) in [("iii_approve", "r_1"), ("slack_approve", "c_1@1800")] {
        let before = rig.slack_calls("chat.postMessage").len();
        slack::dispatch::process_interaction(&rig.deps, click("UBOB", action, value)).await;
        assert_eq!(rig.slack_calls("chat.postMessage").len(), before + 1);
    }
    let reply = message("UBOB", "yes", "100.2", Some("100.1"));
    slack::dispatch::process_event(&rig.deps, reply).await;
    // With nowhere to post yet, the first one to write would make it that DM.
    let hello = message_in("DBOB", "UBOB", "hello", "2.1", None);
    slack::dispatch::process_event(&rig.deps, hello).await;
    rig.store("channel:sender", json!(DEST));
    let start = message_in("DBOB", "UBOB", "start", "3.1", None);
    slack::dispatch::process_event(&rig.deps, start).await;
    settle().await;

    for of in [
        "control-plane::channels::reply",
        "control-plane::channels::pair",
        "approval::resolve",
        "harness::send",
    ] {
        assert!(rig.calls_of(of).is_empty(), "{of}");
    }
    assert!(rig.stored("cb:c_1").is_some(), "it still waits");
    let told = rig.slack_calls("chat.postMessage");
    let refusal = slack::access::Refusal::Person.text();
    assert_eq!(told.iter().filter(|m| m["text"] == refusal).count(), 5);
}
