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
    CHANNEL_CONTRACT, ChannelAction, ChannelItem, ChannelQuestion, DeliverRequest, DeliverTo,
    LinkRequest, WithdrawRequest,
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

/// The person the fake control plane has paired.
const PAIRED: &str = "T1:UANA";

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
            "control-plane::channels::reply" => {
                let applied = data["sender"]["id"] == PAIRED && data["sender"]["verified"] == true;
                Ok(if data["item_ref"] == "r_notify" {
                    json!({ "result": "refused", "reason": "level" })
                } else if applied {
                    json!({ "result": "applied" })
                } else {
                    json!({ "result": "refused", "reason": "not_paired" })
                })
            }
            "harness::send" => {
                Ok(json!({ "session_id": "s_1", "turn_id": "t_1", "accepted": true }))
            }
            "approval::resolve" => Ok(Value::Null),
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
            sender_id: PAIRED.into(),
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
        "actions": [{ "action_id": action_id, "value": value }]
    }))
    .unwrap()
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}

#[tokio::test]
async fn a_delivered_item_is_a_dm_with_buttons_and_remembers_who_it_went_to() {
    let rig = rig(true).await;
    let answer = channel::deliver(&rig.deps, approval("r_1")).await;
    assert!(answer.delivered, "{answer:?}");

    assert_eq!(rig.slack_calls("conversations.open")[0]["users"], "UANA");
    let posted = &rig.slack_calls("chat.postMessage")[0];
    assert_eq!(posted["channel"], "D1");
    let blocks = serde_json::to_string(&posted["blocks"]).unwrap();
    assert!(blocks.contains("github::pr::create") && blocks.contains("my-app"));
    assert!(blocks.contains("\"value\":\"r_1\"") && blocks.contains("iii_approve"));
    assert!(!blocks.contains("Which branch"), "nothing outside the item");
    assert_eq!(rig.stored("channel:sender"), Some(json!(PAIRED)));
    assert!(rig.stored("channel:item:r_1").is_some());
}

#[tokio::test]
async fn a_delivery_to_nobody_is_refused_with_a_reason() {
    let rig = rig(true).await;
    let mut request = approval("r_1");
    request.to.sender_id = "garbage".into();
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

#[tokio::test]
async fn a_code_in_a_dm_pairs_the_sender_slack_proved_and_the_bot_confirms() {
    let rig = rig(true).await;
    slack::dispatch::process_event(
        &rig.deps,
        message("UANA", "here: iii-ab12-cd34", "1.1", None),
    )
    .await;

    let pairs = rig.calls_of("control-plane::channels::pair");
    assert_eq!(pairs.len(), 1);
    assert_eq!(
        pairs[0].data,
        json!({ "channel": "slack", "code": "iii-AB12-CD34",
                "sender": { "id": "T1:UANA", "label": "@ana" } })
    );
    let said = &rig.slack_calls("chat.postMessage")[0];
    assert!(
        said["text"]
            .as_str()
            .unwrap()
            .contains("Paired with Work laptop")
    );
    assert_eq!(rig.stored("channel:sender"), Some(json!("T1:UANA")));
    assert!(
        rig.calls_of("harness::send").is_empty(),
        "a code never starts a turn"
    );
}

#[tokio::test]
async fn a_code_that_does_not_work_says_so_and_where_to_get_another() {
    let rig = rig(false).await;
    slack::dispatch::process_event(&rig.deps, message("UANA", "iii-AB12-CD34", "1.1", None)).await;
    let said = rig.slack_calls("chat.postMessage")[0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        said.contains("did not work") && said.contains("Sharing > Channels"),
        "{said}"
    );
    assert_eq!(rig.stored("channel:sender"), None);
}

#[tokio::test]
async fn another_persons_click_is_refused_and_only_they_are_told() {
    let rig = rig(true).await;
    channel::deliver(&rig.deps, approval("r_1")).await;

    slack::dispatch::process_interaction(&rig.deps, click("UBOB", "iii_approve", "r_1")).await;
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(
        *reply,
        json!({ "channel": "slack", "item_ref": "r_1", "action_id": "approve",
                "sender": { "id": "T1:UBOB", "verified": true } })
    );
    let told = &rig.slack_calls("chat.postEphemeral")[0];
    assert_eq!(told["user"], "UBOB");
    let text = told["text"].as_str().unwrap();
    assert!(
        !text.contains("github") && !text.contains("my-app"),
        "{text}"
    );

    // The paired person's click is applied: nobody is told off.
    slack::dispatch::process_interaction(&rig.deps, click("UANA", "iii_deny", "r_1")).await;
    assert_eq!(rig.calls_of("control-plane::channels::reply").len(), 2);
    assert_eq!(rig.slack_calls("chat.postEphemeral").len(), 1);
}

#[tokio::test]
async fn an_option_button_answers_with_that_option() {
    let rig = rig(true).await;
    channel::deliver(&rig.deps, question("r_2")).await;
    slack::dispatch::process_interaction(&rig.deps, click("UANA", "iii_option_1", "r_2")).await;
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(reply["action_id"], "answer");
    assert_eq!(reply["input"], json!({ "option_index": 1 }));
    assert_eq!(reply["sender"], json!({ "id": PAIRED, "verified": true }));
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
    assert_eq!(reply["sender"], json!({ "id": PAIRED, "verified": true }));
    assert!(rig.calls_of("harness::send").is_empty());

    // Someone else's reply in that thread is refused in the thread.
    slack::dispatch::process_event(&rig.deps, message("UBOB", "nope", "100.3", Some("100.1")))
        .await;
    let posts = rig.slack_calls("chat.postMessage");
    let last = posts.last().unwrap();
    assert_eq!(last["thread_ts"], "100.1");
    assert_eq!(
        last["text"],
        "Only the owner of this machine can answer. Nothing was approved."
    );
}

#[tokio::test]
async fn the_buttons_of_a_session_thread_follow_the_paired_person() {
    let rig = rig(true).await;
    let callback = json!({ "session_id": "s_9", "function_call_id": "c_1",
        "function_id": "shell::exec", "channel": "C9", "message_ts": "5.5" });

    // Unpaired: anyone approves, as before.
    rig.store("cb:c_1", callback.clone());
    slack::dispatch::process_interaction(&rig.deps, click("UBOB", "slack_approve", "c_1")).await;
    assert_eq!(rig.calls_of("approval::resolve").len(), 1);

    // Paired: only the paired person.
    rig.store("channel:sender", json!(PAIRED));
    rig.store("cb:c_2", callback);
    slack::dispatch::process_interaction(&rig.deps, click("UBOB", "slack_approve", "c_2")).await;
    assert_eq!(
        rig.calls_of("approval::resolve").len(),
        1,
        "a colleague's click is refused"
    );
    assert!(
        rig.stored("cb:c_2").is_some(),
        "the buttons stay for the right person"
    );
    let told = &rig.slack_calls("chat.postEphemeral")[0];
    assert_eq!(told["user"], "UBOB");
    assert_eq!(
        told["text"],
        "Only the owner of this machine can answer. Nothing was approved."
    );
    slack::dispatch::process_interaction(&rig.deps, click("UANA", "slack_approve", "c_2")).await;
    assert_eq!(rig.calls_of("approval::resolve").len(), 2);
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
    while seen.len() < 4 {
        let message = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("registered")
            .unwrap();
        seen.insert(message["id"].as_str().unwrap().to_string(), message);
    }
    let manifest = &seen["slack::attention::deliver"]["metadata"]["iii.attention_channel"];
    assert_eq!(manifest["channel"], "slack");
    assert_eq!(manifest["pairing"], "dm");
    assert_eq!(manifest["withdraw"], "slack::attention::withdraw");
    assert!(seen.contains_key("slack::attention::withdraw"));
    assert_eq!(manifest["status"], "slack::attention::status");
    assert_eq!(manifest["link"], "slack::origin::link");
    assert!(seen.contains_key("slack::attention::status"));
    assert!(seen.contains_key("slack::origin::link"));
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
async fn at_the_notify_level_a_question_has_no_text_no_buttons_and_a_reply_says_how_to_turn_answers_on()
 {
    let rig = rig(true).await;
    let mut request = question("r_notify");
    request.item.question = None;
    request.item.actions = vec![];
    assert!(channel::deliver(&rig.deps, request).await.delivered);
    let posted = &rig.slack_calls("chat.postMessage")[0];
    let shown = serde_json::to_string(&posted["blocks"]).unwrap();
    assert!(
        shown.contains("in my-app asks you something. Answer it on Work laptop or in iii cloud."),
        "{shown}"
    );
    assert!(!shown.contains("\"actions\""));

    slack::dispatch::process_event(&rig.deps, message("UANA", "dev", "100.2", Some("100.1"))).await;
    let posts = rig.slack_calls("chat.postMessage");
    assert_eq!(
        posts.last().unwrap()["text"],
        "Turn on answers for this channel on Work laptop: Activity › Sharing › Channels."
    );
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
