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
    CHANNEL_CONTRACT, ChannelAction, ChannelItem, ChannelQuestion, ConnectRequest, DeliverRequest,
    DeliverTo, LinkRequest, WithdrawRequest,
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
    /// What `channels::pair` answers.
    pair_ok: bool,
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
    let slack = standin::start(|r| match r.path.as_str() {
        "/api/conversations.open" => Response::json(json!({ "ok": true, "channel": { "id": "D1" } })),
        "/api/conversations.info" => {
            Response::json(json!({ "ok": true, "channel": { "id": "C7", "name": "alerts" } }))
        }
        "/api/auth.test" => Response::json(
            json!({ "ok": true, "team": "Acme", "team_id": "T1", "user_id": "UINST" }),
        ),
        "/api/chat.postMessage" => Response::json(json!({ "ok": true, "ts": "100.1" })),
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
    let bus = Arc::new(Mutex::new(Bus {
        pair_ok,
        ..Bus::default()
    }));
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
        let result = match function_id.as_str() {
            "state::get" => Ok(bus.kv.get(&key(&data)).cloned().unwrap_or(Value::Null)),
            "state::set" => {
                bus.kv.insert(key(&data), data["value"].clone());
                Ok(Value::Null)
            }
            "state::delete" => {
                bus.kv.remove(&key(&data));
                Ok(Value::Null)
            }
            "control-plane::channels::pair" => Ok(if bus.pair_ok {
                json!({ "paired": true, "machine_name": "Work laptop" })
            } else {
                json!({ "paired": false })
            }),
            "control-plane::channels::reply" => Ok(if data["item_ref"] == "r_closed" {
                json!({ "result": "refused", "reason": "item_closed" })
            } else {
                json!({ "result": "applied" })
            }),
            "harness::send" => {
                Ok(json!({ "session_id": "s_1", "turn_id": "t_1", "accepted": true }))
            }
            "approval::resolve" => Ok(json!({ "resolved": data["pending_at"] != 1_900 })),
            other => Err(other.to_string()),
        };
        let mut reply = json!({
            "type": "invocationresult",
            "invocation_id": message["invocation_id"],
            "function_id": function_id,
        });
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
    serde_json::from_value(json!({
        "team_id": "T1",
        "event_id": format!("Ev{ts}"),
        "event": { "type": "message", "user": user, "text": text, "channel": "D1",
                   "channel_type": "im", "ts": ts, "thread_ts": thread_ts }
    }))
    .unwrap()
}

fn click(user: &str, action_id: &str, value: &str) -> InteractionPayload {
    serde_json::from_value(json!({
        "type": "block_actions",
        "user": { "id": user, "team_id": "T1" },
        "team": { "id": "T1" },
        "channel": { "id": "D1" },
        "message": { "ts": "1.1" },
        "actions": [{ "action_id": action_id, "value": value }]
    }))
    .unwrap()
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
    let connect = |connected| channel::connect(&rig.deps, ConnectRequest { connected });
    connect(false).await.unwrap();
    assert_eq!(rig.stored("channel:sender"), None);
    // A message to the bot is for the agent: the channel stays disconnected.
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

#[tokio::test]
async fn with_nowhere_configured_the_next_dm_connects_slack_again() {
    let rig = rig(true).await;
    slack::dispatch::process_event(&rig.deps, message("UANA", "hello", "1.1", None)).await;
    channel::connect(&rig.deps, ConnectRequest { connected: false })
        .await
        .unwrap();
    slack::dispatch::process_event(&rig.deps, message("UANA", "again", "1.2", None)).await;
    assert_eq!(rig.calls_of("control-plane::channels::pair").len(), 2);
    assert_eq!(rig.stored("channel:sender"), Some(json!("D1")));
}

/// Disconnected while the worker was off: the control plane does not take where
/// it posts, and the worker forgets it.
#[tokio::test]
async fn a_worker_that_was_off_learns_of_the_disconnect_as_it_starts() {
    let rig = rig(false).await;
    with_config(&rig, |cfg| cfg.default_channel = Some("C7".into()));
    rig.store("channel:sender", json!("C7"));
    channel::announce(&rig.deps, true).await;
    assert_eq!(rig.stored("channel:sender"), None);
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
async fn a_control_plane_that_does_not_take_the_channel_leaves_nothing_remembered() {
    let rig = rig(false).await;
    with_config(&rig, |cfg| cfg.default_channel = Some("C7".into()));
    assert_eq!(
        channel::announce(&rig.deps, true).await,
        channel::Announced::NoTarget
    );
    assert_eq!(rig.stored("channel:sender"), None);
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

#[tokio::test]
async fn anybodys_click_is_applied_and_carries_who_pressed_with_their_name() {
    let rig = rig(true).await;
    channel::deliver(&rig.deps, approval("r_1")).await;
    slack::dispatch::process_interaction(&rig.deps, click("UBOB", "iii_approve", "r_1")).await;
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(
        *reply,
        json!({ "channel": "slack", "item_ref": "r_1", "action_id": "approve",
                "sender": { "id": "T1:UBOB", "verified": true, "label": "@ana" } })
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
async fn the_buttons_of_a_session_thread_accept_anybody() {
    let rig = rig(true).await;
    rig.store("channel:sender", json!(DEST));
    rig.store(
        "cb:c_1",
        json!({ "session_id": "s_9", "function_call_id": "c_1",
                "function_id": "shell::exec", "channel": "C9", "message_ts": "5.5" }),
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
        slack::functions::bindings::post_approval(&rig.deps, &hold(at))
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
        (&json!("D1"), &json!("1.1"))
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
    assert_eq!(told["text"], "Approval resolved: approve");

    // Held again before its card came: the gate refuses, and the card does not say approved.
    slack::functions::bindings::post_approval(&rig.deps, &hold(1_900))
        .await
        .unwrap();
    let last = rig.slack_calls("chat.postMessage").pop().unwrap();
    let value = last["blocks"][1]["elements"][0]["value"].as_str().unwrap();
    slack::dispatch::process_interaction(&rig.deps, click("UANA", "slack_approve", value)).await;
    let told = rig.slack_calls("chat.update").pop().unwrap();
    assert!(
        told["text"]
            .as_str()
            .unwrap()
            .starts_with("Nothing was decided")
    );
}

#[tokio::test]
async fn an_approval_resolved_elsewhere_loses_its_buttons_in_the_thread() {
    let rig = rig(true).await;
    rig.store(
        "cb:c_1",
        json!({ "session_id": "s_9", "function_call_id": "c_1",
                "function_id": "shell::exec", "channel": "C9", "message_ts": "5.5" }),
    );
    let event = serde_json::from_value(json!({
        "session_id": "s_9", "function_call_id": "c_1", "outcome": "approved" }))
    .unwrap();
    slack::functions::bindings::clear_prompt(&rig.deps, &event).await;
    let update = &rig.slack_calls("chat.update")[0];
    assert_eq!(
        (update["channel"].as_str(), update["ts"].as_str()),
        (Some("C9"), Some("5.5"))
    );
    assert_eq!(update["blocks"], json!([]));
    assert!(rig.stored("cb:c_1").is_none());
    // Nothing left to clear the second time.
    slack::functions::bindings::clear_prompt(&rig.deps, &event).await;
    assert_eq!(rig.slack_calls("chat.update").len(), 1);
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
async fn the_message_ends_by_you_where_you_answered_and_by_where_otherwise() {
    let rig = rig(true).await;
    channel::deliver(&rig.deps, approval("r_1")).await;
    channel::withdraw(
        &rig.deps,
        WithdrawRequest {
            item_ref: "r_1".into(),
            outcome: "approved".into(),
            resolved_in: "slack".into(),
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
            answer: Some("dev".into()),
        },
    )
    .await
    .unwrap();
    let updates = rig.slack_calls("chat.update");
    assert!(
        serde_json::to_string(&updates[0]["blocks"])
            .unwrap()
            .contains("Approved by you.")
    );
    assert!(
        serde_json::to_string(&updates[1]["blocks"])
            .unwrap()
            .contains("You answered dev.")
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
