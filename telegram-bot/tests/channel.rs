//! Telegram as an attention channel, against a stand-in for the Bot API and a
//! fake bus: the bus keeps `state::*` in memory, records every call the worker
//! makes (the baggage included) and plays the control plane's `channels::pair`
//! and `reply`.

#[allow(dead_code)]
#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;
mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_activity::channel::{
    ACCEPT_FIRST, CANNOT_ANSWER, CHANNEL_CONTRACT, ChannelAction, ChannelItem, ChannelQuestion,
    ConnectRequest, DeliverRequest, DeliverTo, InboundReplyRequest, InboundReplyResponse,
    LinkRequest, WithdrawRequest,
};
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use support::standin::{self, StandIn};
use telegram_bot::WorkerConfig;
use telegram_bot::approval_gate::ApprovalGateStatus;
use telegram_bot::channel;
use telegram_bot::config::{ModelRef, UpdatesAdapter, WebhookConfig};
use telegram_bot::deps::Deps;
use telegram_bot::functions::bindings::{pending_created, pending_resolved};
use telegram_bot::functions::webhook;
use telegram_bot::types::TelegramUpdate;

/// The chat the channel sends to (the person's private chat id too).
const PAIRED: i64 = 77;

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
    /// Without it, the person disconnected the channel.
    pair_ok: bool,
    /// Where the control plane says the channel sends already; without it, it
    /// does not say (an older one, or none).
    sends_to: Option<&'static str>,
    /// Functions (or whole workers, `harness::`) that are not up yet.
    missing: Vec<&'static str>,
    /// The code `messages::received` refuses with.
    refuse_received: Option<&'static str>,
    /// What `approval::list-pending` answers.
    pending: Vec<Value>,
    /// The functions that fail, with the error each gives; `null` never answers.
    fail: HashMap<&'static str, Value>,
}

struct Rig {
    deps: Arc<Deps>,
    telegram: StandIn,
    bus: Arc<Mutex<Bus>>,
    /// The updates Telegram holds until `getUpdates` confirms them.
    waiting: Arc<Mutex<Vec<Value>>>,
    _engine: fake_engine::FakeEngine,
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

    fn stored(&self, key: &str) -> Option<Value> {
        self.bus.lock().unwrap().kv.get(key).cloned()
    }

    fn store(&self, key: &str, value: Value) {
        self.bus.lock().unwrap().kv.insert(key.into(), value);
    }
}

async fn rig(pair_ok: bool, updates: UpdatesAdapter) -> Rig {
    let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
    let waiting = sent.clone();
    let telegram = standin::start(move |r| match r.method() {
        // Like Telegram: what the offset passed is gone, the rest comes again.
        "getUpdates" => {
            let offset = r.body["offset"].as_i64().unwrap_or(0);
            let mut waiting = waiting.lock().unwrap();
            waiting.retain(|u| u["update_id"].as_i64().unwrap() >= offset);
            if waiting.is_empty() {
                std::thread::sleep(Duration::from_millis(50));
            }
            json!({ "ok": true, "result": waiting.clone() })
        }
        "sendMessage" if r.body["chat_id"] == 888 => {
            json!({ "ok": false, "error_code": 403, "description": "Forbidden: bot was blocked by the user" })
        }
        "sendMessage" => json!({ "ok": true, "result": { "message_id": 500 } }),
        "getMe" => json!({ "ok": true, "result": { "username": "iii_bot" } }),
        "getChat" if r.body["chat_id"] == 123 => {
            json!({ "ok": true, "result": { "type": "private", "first_name": "Ada" } })
        }
        "getChat" if r.body["chat_id"] == 300 => {
            json!({ "ok": true, "result": { "type": "private", "first_name": "Bob", "username": "bob" } })
        }
        "getChat" if r.body["chat_id"] == 999 => {
            json!({ "ok": false, "error_code": 400, "description": "Bad Request: chat not found" })
        }
        "getChat" => {
            let public = r.body["chat_id"] == 555;
            json!({ "ok": true, "result": if public { json!({ "username": "teamchat" }) } else { json!({}) } })
        }
        _ => json!({ "ok": true, "result": true }),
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
            missing if bus.missing.iter().any(|name| missing.starts_with(name)) => {
                Err(missing.to_string())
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
            "control-plane::channels::destination" if !bus.pair_ok => {
                Ok(json!({ "disconnected": true }))
            }
            "control-plane::channels::destination" if bus.sends_to.is_some() => {
                Ok(json!({ "sends_to": bus.sends_to }))
            }
            "control-plane::channels::pair" if bus.sends_to.is_some() => {
                let asks = data["by"] == "request";
                Ok(json!({ "paired": false, "sends_to": bus.sends_to, "pending": asks }))
            }
            "control-plane::channels::pair" => Ok(if bus.pair_ok {
                json!({ "paired": true, "machine_name": "Work laptop" })
            } else {
                json!({ "paired": false })
            }),
            "control-plane::channels::reply" => Ok(if data["item_ref"] == "r_closed" {
                json!({ "result": "refused", "reason": "item_closed" })
            } else if data["given_in"] != "77" {
                json!({ "result": "refused", "reason": "not_destination" })
            } else if data["item_ref"] == "r_denied" {
                json!({ "result": "refused", "reason": "item_closed", "standing": "denied" })
            } else {
                json!({ "result": "applied" })
            }),
            "harness::send" => {
                Ok(json!({ "session_id": "s_1", "turn_id": "t_1", "accepted": true }))
            }
            "control-plane::messages::received" => match bus.refuse_received {
                Some(code) => Err(code.to_string()),
                None => Ok(json!({ "accepted": true, "thread_id": "th_1" })),
            },
            "approval::approve-always" => Ok(json!({})),
            "approval::list-pending" => Ok(json!({ "pending": bus.pending })),
            // The call held since 1600 was approved already, and it ran.
            "approval::resolve" if data["pending_at"] == 1_600 => {
                Ok(json!({ "resolved": data["decision"] == "allow", "standing": "ran" }))
            }
            // The gate holds the call since 1800.
            "approval::resolve" => {
                Ok(json!({ "resolved": data["pending_at"].as_i64().is_none_or(|at| at == 1_800) }))
            }
            other => Err(other.to_string()),
        };
        match result {
            Ok(value) => reply["result"] = value,
            Err(code) if code == "invalid_request" => {
                reply["error"] = json!({ "code": code, "message": "refused" })
            }
            Err(function) => {
                reply["error"] = json!({ "code": "function_not_found", "message": function })
            }
        }
        vec![reply]
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let cfg = WorkerConfig {
        bot_token: "TOKEN".into(),
        api_base_url: telegram.api_base.clone(),
        updates,
        timeout_ms: 5_000,
        ..WorkerConfig::default()
    };
    let gate = Arc::new(ApprovalGateStatus::new());
    gate.set_present(true);
    gate.finish_loading();
    let deps = Arc::new(Deps::new(iii, Arc::new(RwLock::new(Arc::new(cfg))), gate));
    Rig {
        deps,
        telegram,
        bus,
        waiting: sent,
        _engine: engine,
    }
}

fn polling() -> UpdatesAdapter {
    UpdatesAdapter::default()
}

fn webhook_with(secret: Option<&str>) -> UpdatesAdapter {
    UpdatesAdapter::Webhook(WebhookConfig {
        base_url: "https://engine.example".into(),
        secret: secret.map(str::to_string),
    })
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
            sender_id: PAIRED.to_string(),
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

fn update(value: Value) -> TelegramUpdate {
    serde_json::from_value(value).unwrap()
}

fn private_message(user: i64, text: &str, reply_to: Option<i64>) -> TelegramUpdate {
    let mut message = json!({
        "message_id": 600, "chat": { "id": user, "type": "private" },
        "from": { "id": user, "username": "ana", "first_name": "Ana" }, "text": text });
    if let Some(id) = reply_to {
        message["reply_to_message"] = json!({ "message_id": id, "chat": { "id": user } });
    }
    update(json!({ "update_id": 1, "message": message }))
}

fn press(user: i64, data: &str) -> TelegramUpdate {
    press_in(PAIRED, user, data)
}

fn press_in(chat: i64, user: i64, data: &str) -> TelegramUpdate {
    update(json!({ "update_id": 2, "callback_query": {
        "id": "cbq1", "from": { "id": user }, "data": data,
        "message": { "message_id": 500, "chat": { "id": chat, "type": "private" } } } }))
}

/// What the bot wrote, chat by chat.
fn said(rig: &Rig) -> Vec<(i64, String)> {
    let sent = rig.telegram.calls("sendMessage");
    let one = |m: &Value| {
        (
            m["chat_id"].as_i64().unwrap(),
            m["text"].as_str().unwrap().to_owned(),
        )
    };
    sent.iter().map(one).collect()
}

fn answered_with(rig: &Rig) -> String {
    let answers = rig.telegram.calls("answerCallbackQuery");
    answers.last().unwrap()["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[tokio::test]
async fn a_delivered_item_is_a_message_with_buttons() {
    let rig = rig(true, polling()).await;
    let answer = channel::deliver(&rig.deps, approval("r_1")).await;
    assert!(answer.delivered, "{answer:?}");

    let sent = &rig.telegram.calls("sendMessage")[0];
    assert_eq!(sent["chat_id"], PAIRED);
    let text = sent["text"].as_str().unwrap();
    assert!(
        text.contains("github::pr::create") && text.contains("my-app"),
        "{text}"
    );
    let keyboard = serde_json::to_string(&sent["reply_markup"]).unwrap();
    assert!(
        keyboard.contains("\"callback_data\":\"i:a:r_1\""),
        "{keyboard}"
    );
    assert!(
        keyboard.contains("\"callback_data\":\"i:d:r_1\""),
        "{keyboard}"
    );
    assert!(rig.stored("channel:item:r_1").is_some());
}

#[tokio::test]
async fn an_item_ref_that_cannot_fit_telegrams_limit_is_refused_not_cut() {
    let rig = rig(true, polling()).await;
    let long = format!("r_{}", "a".repeat(80));
    let answer = channel::deliver(&rig.deps, approval(&long)).await;
    assert_eq!(
        (answer.delivered, answer.reason.as_deref()),
        (false, Some("item_ref_too_long"))
    );
    assert!(rig.telegram.calls("sendMessage").is_empty());
}

#[tokio::test]
async fn withdrawing_takes_the_keyboard_away_and_says_where() {
    let rig = rig(true, polling()).await;
    channel::deliver(&rig.deps, approval("r_1")).await;
    channel::withdraw(
        &rig.deps,
        WithdrawRequest {
            item_ref: "r_1".into(),
            outcome: "answered".into(),
            resolved_in: "slack".into(),
            by: None,
            answer: None,
        },
    )
    .await
    .unwrap();
    let edit = &rig.telegram.calls("editMessageText")[0];
    assert_eq!(
        (edit["chat_id"].as_i64(), edit["message_id"].as_i64()),
        (Some(PAIRED), Some(500))
    );
    assert!(
        edit["text"]
            .as_str()
            .unwrap()
            .ends_with("Answered on Slack.")
    );
    assert_eq!(
        rig.telegram.calls("editMessageReplyMarkup")[0]["reply_markup"],
        json!({ "inline_keyboard": [] })
    );
    assert!(rig.stored("channel:item:r_1").is_none());
    assert!(rig.stored("channel:msg:77:500").is_none());
}

fn group_message(text: &str) -> TelegramUpdate {
    update(json!({ "update_id": 3, "message": {
        "message_id": 1, "chat": { "id": -100, "type": "group", "title": "Team" },
        "from": { "id": 88, "username": "bo" }, "text": text } }))
}

#[tokio::test]
async fn start_says_where_the_channel_sends_every_time_and_the_bot_names_the_machine() {
    let rig = rig(true, polling()).await;
    for _ in 0..2 {
        let _ = webhook::process_update(&rig.deps, private_message(PAIRED, "/start", None)).await;
    }
    let pairs = rig.calls_of("control-plane::channels::pair");
    assert_eq!(pairs.len(), 2);
    assert_eq!(
        pairs[0].data,
        json!({ "channel": "telegram", "sender": { "id": "77", "label": "Ana (@ana)" }, "by": "request" })
    );
    let said = rig.telegram.calls("sendMessage")[0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(said.contains("Linked to Work laptop"), "{said}");
    assert!(!said.contains("code"), "{said}");
}

#[tokio::test]
async fn start_in_a_group_sends_there_with_the_groups_title() {
    let rig = rig(true, polling()).await;
    let _ = webhook::process_update(&rig.deps, group_message("/start")).await;
    let pairs = rig.calls_of("control-plane::channels::pair");
    assert_eq!(
        pairs[0].data,
        json!({ "channel": "telegram", "sender": { "id": "-100", "label": "Team" }, "by": "request" })
    );
}

#[tokio::test]
async fn the_first_private_message_links_the_chat_and_later_ones_do_not() {
    let rig = rig(true, polling()).await;
    let _ = webhook::process_update(&rig.deps, private_message(PAIRED, "hello", None)).await;
    assert_eq!(rig.calls_of("control-plane::channels::pair").len(), 1);
    assert_eq!(rig.stored("channel:sender"), Some(json!("77")));
    let _ = webhook::process_update(&rig.deps, private_message(PAIRED, "again", None)).await;
    assert_eq!(rig.calls_of("control-plane::channels::pair").len(), 1);
}

/// D-81: a bot the person disconnected takes no chat, runs nothing and lets
/// nobody decide, also when it lost that it was disconnected. What anybody
/// writes is a message for the person. After Connect the first message links.
#[tokio::test]
async fn a_disconnected_bot_takes_nobody_until_the_person_connects_it() {
    for lost in [false, true] {
        let rig = linked_rig(&[]).await;
        rig.store("chat:77:session", json!("s_1"));
        rig.bus.lock().unwrap().pair_ok = false;
        channel::connect(&rig.deps, ConnectRequest::default())
            .await
            .unwrap();
        assert_eq!(rig.stored("chat:77:session"), None);
        if lost {
            rig.bus.lock().unwrap().kv.remove("channel:sender");
        }
        // Bob first, then the chat of before: neither is taken.
        for update in [
            from_chat(300, "private", 300, "hello"),
            private_message(PAIRED, "are you there?", None),
        ] {
            webhook::process_update(&rig.deps, update).await.unwrap();
        }
        assert!(said(&rig).is_empty(), "{lost}: {:?}", said(&rig));
        for update in [
            from_chat(300, "private", 300, "/start"),
            from_chat(300, "private", 300, "/model"),
            group_message("/start"),
        ] {
            webhook::process_update(&rig.deps, update).await.unwrap();
        }
        let first = ACCEPT_FIRST.to_string();
        assert_eq!(
            said(&rig),
            [(300, first.clone()), (300, first.clone()), (-100, first)],
            "{lost}"
        );
        let received = rig.calls_of("control-plane::messages::received");
        let texts: Vec<_> = received.iter().map(|r| r.data["text"].clone()).collect();
        assert_eq!(texts, ["hello", "are you there?"], "{lost}");
        assert!(rig.calls_of("harness::send").is_empty());

        // An approval asked before is answered by nobody, here or there.
        let held =
            json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec" });
        rig.store("cb:t1", held);
        for missing in [vec![], vec!["control-plane::"]] {
            rig.bus.lock().unwrap().missing = missing;
            for chat in [PAIRED, 300] {
                webhook::process_update(&rig.deps, press_in(chat, chat, "a:t1"))
                    .await
                    .unwrap();
                assert_eq!(answered_with(&rig), CANNOT_ANSWER);
            }
        }
        assert!(rig.calls_of("approval::resolve").is_empty(), "{lost}");
        rig.bus.lock().unwrap().missing = Vec::new();

        rig.bus.lock().unwrap().pair_ok = true;
        channel::connect(&rig.deps, connected()).await.unwrap();
        webhook::process_update(&rig.deps, private_message(PAIRED, "hi", None))
            .await
            .unwrap();
        assert_eq!(rig.stored("channel:sender"), Some(json!("77")), "{lost}");
        let last = said(&rig)
            .into_iter()
            .find(|(_, text)| text.contains("Linked"));
        assert_eq!(last.unwrap().0, PAIRED);
    }
}

/// The person's Connect, on a channel that sends nowhere.
fn connected() -> ConnectRequest {
    ConnectRequest {
        connected: true,
        ..ConnectRequest::default()
    }
}

/// D-81: a worker that lost where it sends learns it from the control plane, and
/// who wrote first is one more who writes to the person.
#[tokio::test]
async fn a_strangers_message_does_not_take_the_link_the_control_plane_still_has() {
    let rig = linked_rig(&[]).await;
    rig.bus.lock().unwrap().kv.remove("channel:sender");
    rig.bus.lock().unwrap().sends_to = Some("123");
    webhook::process_update(&rig.deps, from_chat(300, "private", 300, "hello"))
        .await
        .unwrap();
    assert_eq!(rig.stored("channel:sender"), Some(json!("123")));
    assert!(rig.telegram.calls("sendMessage").is_empty());
    assert!(rig.calls_of("harness::send").is_empty());
    let received = rig.calls_of("control-plane::messages::received");
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].data["text"], "hello");
}

#[tokio::test]
async fn a_first_message_in_a_group_does_not_take_the_destination() {
    let rig = rig(true, polling()).await;
    let _ = webhook::process_update(&rig.deps, group_message("hi")).await;
    assert!(rig.calls_of("control-plane::channels::pair").is_empty());
}

#[tokio::test]
async fn while_the_control_plane_is_away_the_next_message_asks_again() {
    let rig = rig(true, polling()).await;
    rig.bus.lock().unwrap().missing = vec!["control-plane::"];
    let _ = webhook::process_update(&rig.deps, private_message(PAIRED, "hello", None)).await;
    let _ = webhook::process_update(&rig.deps, private_message(PAIRED, "hello", None)).await;
    assert_eq!(rig.calls_of("control-plane::channels::pair").len(), 2);
    assert_eq!(rig.stored("channel:sender"), None);
}

#[tokio::test]
async fn a_webhook_without_a_secret_is_no_channel() {
    let rig = rig(true, webhook_with(None)).await;
    // Nothing is delivered...
    let answer = channel::deliver(&rig.deps, approval("r_1")).await;
    assert_eq!(answer.reason.as_deref(), Some("webhook_secret_required"));
    assert!(rig.telegram.calls("sendMessage").is_empty());
    // ...a /start does not say where to send...
    let _ = webhook::process_update(&rig.deps, private_message(PAIRED, "/start", None)).await;
    assert!(rig.calls_of("control-plane::channels::pair").is_empty());
    let said = rig.telegram.calls("sendMessage")[0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(said.contains("webhook secret"), "{said}");
    // ...and a press on an item's button is not an answer.
    webhook::process_update(&rig.deps, press(PAIRED, "i:a:r_1"))
        .await
        .unwrap();
    assert!(rig.calls_of("control-plane::channels::reply").is_empty());

    // With a secret it is a channel.
    let rig = self::rig(true, webhook_with(Some("s3cret"))).await;
    assert!(channel::deliver(&rig.deps, approval("r_1")).await.delivered);
}

#[tokio::test]
async fn anybody_there_may_press_and_the_reply_carries_who_and_where() {
    let rig = rig(true, polling()).await;
    channel::deliver(&rig.deps, approval("r_1")).await;
    let other = update(json!({ "update_id": 2, "callback_query": {
        "id": "cbq1", "from": { "id": 88, "username": "bo" }, "data": "i:a:r_1",
        "message": { "message_id": 500, "chat": { "id": PAIRED, "type": "private" } } } }));
    webhook::process_update(&rig.deps, other).await.unwrap();
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(
        *reply,
        json!({ "channel": "telegram", "item_ref": "r_1", "action_id": "approve",
                "sender": { "id": "88", "verified": true, "label": "@bo" }, "given_in": "77" })
    );
    assert_eq!(answered_with(&rig), "Sent");
}

#[tokio::test]
async fn a_closed_item_is_told_so_without_naming_it() {
    let rig = rig(true, polling()).await;
    webhook::process_update(&rig.deps, press(PAIRED, "i:a:r_closed"))
        .await
        .unwrap();
    assert_eq!(answered_with(&rig), "That one is already closed.");
}

/// Answered somewhere else first, and this machine knows how.
#[tokio::test]
async fn an_item_decided_before_is_told_by_that_decision() {
    let rig = rig(true, polling()).await;
    webhook::process_update(&rig.deps, press(PAIRED, "i:a:r_denied"))
        .await
        .unwrap();
    assert_eq!(answered_with(&rig), "It was already denied.");
}

#[tokio::test]
async fn an_option_button_answers_with_that_option() {
    let rig = rig(true, polling()).await;
    channel::deliver(&rig.deps, question("r_2")).await;
    webhook::process_update(&rig.deps, press(PAIRED, "i:o1:r_2"))
        .await
        .unwrap();
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(reply["action_id"], "answer");
    assert_eq!(reply["input"], json!({ "option_index": 1 }));
}

#[tokio::test]
async fn a_text_reply_to_the_items_message_answers_it_and_starts_no_turn() {
    let rig = rig(true, polling()).await;
    channel::deliver(&rig.deps, question("r_2")).await;
    webhook::process_update(
        &rig.deps,
        private_message(PAIRED, " use the release branch ", Some(500)),
    )
    .await
    .unwrap();
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(reply["item_ref"], "r_2");
    assert_eq!(reply["action_id"], "answer");
    assert_eq!(reply["input"], json!({ "text": "use the release branch" }));
    assert_eq!(
        reply["sender"],
        json!({ "id": "77", "verified": true, "label": "@ana" })
    );
    assert!(rig.calls_of("harness::send").is_empty());

    // Someone else in the chat may answer too.
    let colleague = update(json!({ "update_id": 4, "message": {
        "message_id": 601, "chat": { "id": PAIRED, "type": "private" },
        "from": { "id": 88, "username": "bo" }, "text": "dev",
        "reply_to_message": { "message_id": 500, "chat": { "id": PAIRED } } } }));
    webhook::process_update(&rig.deps, colleague).await.unwrap();
    let replies = rig.calls_of("control-plane::channels::reply");
    assert_eq!(replies.len(), 2);
    assert_eq!(replies[1].data["sender"]["label"], "@bo");
}

#[tokio::test]
async fn the_approval_buttons_of_the_linked_chat_accept_anybody_there() {
    let rig = rig(true, polling()).await;
    rig.store("channel:sender", json!(PAIRED.to_string()));
    rig.store(
        "cb:t1",
        json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec" }),
    );
    webhook::process_update(&rig.deps, press(88, "a:t1"))
        .await
        .unwrap();
    assert_eq!(rig.calls_of("approval::resolve").len(), 1);
}

#[tokio::test]
async fn a_message_answers_only_the_hold_it_shows() {
    let rig = rig(true, polling()).await;
    rig.store("session:s_9:chat", json!(PAIRED));
    // The same call is held twice: the second time for something else.
    for at in [1_700, 1_800] {
        let record =
            serde_json::from_value(json!({ "session_id": "s_9", "function_call_id": "c_1",
            "function_id": "shell::fs::rm", "pending_at": at }))
            .unwrap();
        pending_created::handle_internal(&rig.deps, record)
            .await
            .unwrap();
    }
    let buttons: Vec<String> = (rig.telegram.calls("sendMessage").iter())
        .map(|m| {
            m["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(buttons.len(), 2);
    assert_ne!(buttons[0], buttons[1]);
    for (button, at, said) in [
        (&buttons[0], 1_700, "Nothing was decided"),
        (&buttons[1], 1_800, "Approved"),
    ] {
        webhook::process_update(&rig.deps, press(PAIRED, button))
            .await
            .unwrap();
        let asked = rig.calls_of("approval::resolve").pop().unwrap();
        assert_eq!(asked.data["pending_at"], at);
        assert!(
            answered_with(&rig).starts_with(said),
            "{}",
            answered_with(&rig)
        );
    }
    // Only the message that decided nothing loses its buttons here.
    assert_eq!(rig.telegram.calls("editMessageReplyMarkup").len(), 1);
}

/// "Approve always" becomes a rule only when the decision counted.
#[tokio::test]
async fn only_an_answer_that_counted_makes_a_rule() {
    let rig = rig(true, polling()).await;
    rig.store("session:s_9:chat", json!(PAIRED));
    let press_always = async |pending_at: i64| {
        rig.store(
            "cb:t1",
            json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec",
                    "pending_at": pending_at }),
        );
        let _ = webhook::process_update(&rig.deps, press(PAIRED, "w:t1")).await;
        answered_with(&rig)
    };
    let rules = || rig.calls_of("approval::approve-always");

    // The gate holds the call since 1800, for something else than this shows.
    let said = press_always(1_700).await;
    assert!(said.starts_with("Nothing was decided"), "{said}");
    assert!(rules().is_empty(), "nothing was allowed");

    rig.missing(&["approval::resolve"]);
    press_always(1_800).await;
    assert_eq!(rig.calls_of("approval::resolve").len(), 2);
    assert!(rules().is_empty(), "nobody took the answer");

    rig.missing(&[]);
    assert_eq!(press_always(1_800).await, "Approved always");
    assert_eq!(rules().len(), 1);
    assert_eq!(rules()[0].data["function_id"], "shell::exec");

    rig.missing(&["approval::approve-always"]);
    let said = press_always(1_800).await;
    assert!(said.contains("was not saved"), "{said}");
}

/// The same call held since `at`, sent to the chat.
async fn hold(rig: &Rig, at: i64) {
    rig.store("session:s_9:chat", json!(PAIRED));
    let record = serde_json::from_value(json!({ "session_id": "s_9", "function_call_id": "c_1",
        "function_id": "shell::fs::rm", "pending_at": at }))
    .unwrap();
    pending_created::handle_internal(&rig.deps, record)
        .await
        .unwrap();
}

/// How many messages say how their hold ended, once `event` was heard.
async fn end(rig: &Rig, mut event: Value) -> usize {
    event["session_id"] = json!("s_9");
    event["function_call_id"] = json!("c_1");
    event["outcome"] = json!("allow");
    pending_resolved::handle(&rig.deps, serde_json::from_value(event).unwrap())
        .await
        .unwrap();
    rig.telegram.calls("editMessageText").len()
}

/// The events come in any order: the end of a hold can be heard after the call
/// was held again, for something else, and its new message was sent.
#[tokio::test]
async fn the_end_of_a_hold_leaves_the_message_of_the_next_one() {
    let rig = rig(true, polling()).await;
    hold(&rig, 1_800).await;
    // The first hold's: named by the gate, and by an older one, which gives
    // the time of the end alone.
    let named = json!({ "pending_at": 1_700, "resolved_at": 1_790 });
    assert_eq!(end(&rig, named).await, 0);
    assert_eq!(end(&rig, json!({ "resolved_at": 1_790 })).await, 0);
    assert!(rig.telegram.calls("editMessageReplyMarkup").is_empty());
    // Its own closes it, late as it may be.
    let own = json!({ "pending_at": 1_800, "resolved_at": 1_850 });
    assert_eq!(end(&rig, own).await, 1);
    assert_eq!(rig.telegram.calls("editMessageReplyMarkup").len(), 1);
}

#[tokio::test]
async fn the_end_an_older_gate_tells_closes_the_message_that_was_open_by_then() {
    let rig = rig(true, polling()).await;
    hold(&rig, 1_700).await;
    assert_eq!(end(&rig, json!({ "resolved_at": 1_790 })).await, 1);
    // A message sent before this one kept the hold: its id alone is on record.
    rig.store("approval:s_9:c_1:msg", json!(499));
    let named = json!({ "pending_at": 1_700, "resolved_at": 1_790 });
    assert_eq!(end(&rig, named).await, 2);
    assert_eq!(
        rig.telegram.calls("editMessageText")[1]["message_id"],
        json!(499)
    );
}

#[tokio::test]
async fn a_call_held_again_while_the_bot_was_off_is_asked_at_the_next_message() {
    let rig = rig(true, polling()).await;
    hold(&rig, 1_700).await;
    rig.store(&format!("chat:{PAIRED}:session"), json!("s_9"));
    let keyboards = || {
        let sent = rig.telegram.calls("sendMessage");
        let asks = |m: &&Value| m["reply_markup"].to_string().contains("\"a:");
        sent.iter().filter(asks).count()
    };
    // Its own message is there: nothing to ask again. Then another hold's.
    for (at, asked) in [(1_700, 1), (1_800, 2), (1_800, 2)] {
        rig.bus.lock().unwrap().pending = vec![json!({ "session_id": "s_9",
            "function_call_id": "c_1", "function_id": "shell::fs::rm", "pending_at": at })];
        webhook::process_update(&rig.deps, private_message(PAIRED, "go on", None))
            .await
            .unwrap();
        assert_eq!(keyboards(), asked, "{at}");
    }
}

/// A tap that decided nothing allows the function for later calls no more
/// than it allowed this one.
#[tokio::test]
async fn approve_always_on_a_hold_that_is_over_saves_no_rule() {
    let rig = rig(true, polling()).await;
    // The gate holds the call since 1800: the first message's hold is over.
    for (at, said, rules) in [
        (1_700, "Nothing was decided", 0),
        (1_800, "Approved always", 1),
    ] {
        hold(&rig, at).await;
        let sent = rig.telegram.calls("sendMessage").pop().unwrap();
        let button = &sent["reply_markup"]["inline_keyboard"][1][0]["callback_data"];
        webhook::process_update(&rig.deps, press(PAIRED, button.as_str().unwrap()))
            .await
            .unwrap();
        assert!(
            answered_with(&rig).starts_with(said),
            "{}",
            answered_with(&rig)
        );
        assert_eq!(rig.calls_of("approval::approve-always").len(), rules);
    }
}

/// The approval counted and its reply was lost: whoever denies it next reads
/// that it was approved and ran, never "Nothing was decided", nor "Denied".
#[tokio::test]
async fn a_tap_that_came_second_is_told_the_decision_that_stands() {
    let rig = rig(true, polling()).await;
    hold(&rig, 1_600).await;
    let sent = rig.telegram.calls("sendMessage").pop().unwrap();
    let rows = sent["reply_markup"]["inline_keyboard"].to_string();
    let deny = rows
        .split('"')
        .find(|data| data.starts_with("d:"))
        .expect("a button that denies");
    webhook::process_update(&rig.deps, press(PAIRED, deny))
        .await
        .unwrap();
    assert_eq!(answered_with(&rig), "It was already approved, and it ran.");
}

/// Taps "Approve always" on the last message sent, and gives what the person reads.
async fn approve_always(rig: &Rig) -> String {
    let sent = rig.telegram.calls("sendMessage").pop().unwrap();
    let button = &sent["reply_markup"]["inline_keyboard"][1][0]["callback_data"];
    let tap = press(PAIRED, button.as_str().unwrap());
    webhook::process_update(&rig.deps, tap).await.unwrap();
    answered_with(rig)
}

/// A tap the gate did not take is not said to count: the message keeps its
/// buttons, and whoever tapped reads what happened in plain words.
#[tokio::test]
async fn a_tap_the_gate_did_not_answer_leaves_the_message_to_try_again() {
    let rig = rig(true, polling()).await;
    {
        let mut cfg = rig.deps.config.write().await;
        *cfg = Arc::new(WorkerConfig {
            timeout_ms: 300,
            ..(**cfg).clone()
        });
    }
    hold(&rig, 1_800).await;
    // The control plane says who may decide.
    rig.bus.lock().unwrap().sends_to = Some("77");
    let missing = json!({ "code": "function_not_found", "message": "approval::resolve" });
    // The gate's own call, to the harness, ran out of time.
    let late = json!({ "code": "invocation_failed", "message": "handler error: \
        approval/harness_unavailable: harness::function::resolve failed: invocation timed out" });
    for (at, error, said) in [
        ("approval::resolve", missing.clone(), "Nothing was decided"),
        ("state::get", missing.clone(), "Nothing was decided"),
        (
            "approval::resolve",
            Value::Null,
            "may or may not have counted",
        ),
        ("approval::resolve", late, "may or may not have counted"),
    ] {
        rig.bus.lock().unwrap().fail = HashMap::from([(at, error)]);
        let text = approve_always(&rig).await;
        assert!(text.contains(said) && text.contains("ry again"), "{text}");
        // Telegram cuts what a tap answers at 200 characters.
        assert!(!text.contains("::") && text.len() <= 200, "{text}");
        assert!(rig.telegram.calls("editMessageReplyMarkup").is_empty());
        assert!(rig.calls_of("approval::approve-always").is_empty());
    }
    // Nobody says who may decide, as while the machine starts: Telegram keeps
    // the tap, so nothing is said of it yet.
    {
        let mut bus = rig.bus.lock().unwrap();
        bus.sends_to = None;
        bus.fail = HashMap::from([("state::get", missing)]);
    }
    let said = rig.telegram.calls("answerCallbackQuery").len();
    let sent = rig.telegram.calls("sendMessage").pop().unwrap();
    let button = &sent["reply_markup"]["inline_keyboard"][1][0]["callback_data"];
    let tap = press(PAIRED, button.as_str().unwrap());
    let kept = webhook::process_update(&rig.deps, tap).await;
    assert!(
        matches!(&kept, Err(iii_sdk::Error::Remote { code, .. }) if code == "not_taken"),
        "{kept:?}"
    );
    assert_eq!(rig.telegram.calls("answerCallbackQuery").len(), said);
    // The gate is back: the same button answers.
    rig.bus.lock().unwrap().fail.clear();
    assert_eq!(approve_always(&rig).await, "Approved always");
    assert_eq!(rig.calls_of("approval::approve-always").len(), 1);
}

/// The end of the hold closes the message when the answer had counted after all.
#[tokio::test]
async fn the_end_of_a_hold_closes_a_message_whose_answer_was_not_heard() {
    let rig = rig(true, polling()).await;
    hold(&rig, 1_800).await;
    let late = json!({ "code": "TIMEOUT", "message": "invocation timed out" });
    rig.bus.lock().unwrap().fail = HashMap::from([("approval::resolve", late)]);
    approve_always(&rig).await;
    let own = json!({ "pending_at": 1_800, "resolved_at": 1_850 });
    assert_eq!(end(&rig, own).await, 1);
    assert_eq!(rig.telegram.calls("editMessageReplyMarkup").len(), 1);
}

#[tokio::test]
async fn an_approval_whose_rule_was_not_saved_says_so() {
    let rig = rig(true, polling()).await;
    for (error, said) in [
        (
            json!({ "code": "function_not_found", "message": "approval::approve-always" }),
            "Approved. The rule for later calls was not saved.",
        ),
        (
            json!({ "code": "TIMEOUT", "message": "invocation timed out" }),
            "Approved. The rule for later calls may not have been saved.",
        ),
    ] {
        hold(&rig, 1_800).await;
        rig.bus.lock().unwrap().fail = HashMap::from([("approval::approve-always", error)]);
        assert_eq!(approve_always(&rig).await, said);
    }
}

#[tokio::test]
async fn the_session_a_chat_opens_says_where_it_came_from_by_an_opaque_ref() {
    let rig = rig(true, polling()).await;
    let model = ModelRef {
        provider: "p".into(),
        id: "m".into(),
    };
    let cfg = rig.deps.cfg().await;
    webhook::send_user_message(
        &rig.deps,
        123456789,
        None,
        "fix the build",
        Some(9),
        &cfg,
        &model,
    )
    .await
    .unwrap();
    let sends = rig.calls_of("harness::send");
    assert_eq!(sends.len(), 1);
    let baggage = sends[0].baggage.clone().expect("the send carries baggage");
    assert!(baggage.contains("iii.started_from=telegram"), "{baggage}");
    assert!(
        baggage.contains(&format!(
            "iii.started_from.ref={}",
            webhook::origin_ref(123456789)
        )),
        "{baggage}"
    );
    assert!(!baggage.contains("123456789") && !baggage.contains("fix the build"));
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
    let deps = Arc::new(Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(WorkerConfig::default()))),
        Arc::new(ApprovalGateStatus::new()),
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
    let manifest = &seen["telegram-bot::attention::deliver"]["metadata"]["iii.attention_channel"];
    assert_eq!(manifest["channel"], "telegram");
    assert_eq!(manifest["label"], "Telegram");
    assert_eq!(manifest["pairing"], "message");
    assert_eq!(manifest["deliver"], "telegram-bot::attention::deliver");
    assert_eq!(manifest["withdraw"], "telegram-bot::attention::withdraw");
    assert!(seen.contains_key("telegram-bot::attention::withdraw"));
    assert_eq!(manifest["status"], "telegram-bot::attention::status");
    assert_eq!(manifest["link"], "telegram-bot::origin::link");
    assert_eq!(manifest["connect"], "telegram-bot::attention::connect");
    assert!(seen.contains_key("telegram-bot::attention::connect"));
    assert!(seen.contains_key("telegram-bot::attention::status"));
    assert!(seen.contains_key("telegram-bot::origin::link"));
    assert_eq!(
        manifest["inbound"],
        json!({ "reply": "telegram-bot::inbound::reply", "sends_as": "bot" })
    );
    assert!(seen.contains_key("telegram-bot::inbound::reply"));
    iii.shutdown_async().await;
}

#[tokio::test]
async fn the_message_ends_by_who_answered_here_and_by_where_otherwise() {
    let rig = rig(true, polling()).await;
    channel::deliver(&rig.deps, approval("r_1")).await;
    channel::withdraw(
        &rig.deps,
        WithdrawRequest {
            item_ref: "r_1".into(),
            outcome: "approved".into(),
            resolved_in: "telegram".into(),
            by: Some("@bob".into()),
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
            resolved_in: "telegram".into(),
            by: Some("@bob".into()),
            answer: Some("dev".into()),
        },
    )
    .await
    .unwrap();
    channel::deliver(&rig.deps, approval("r_3")).await;
    channel::withdraw(
        &rig.deps,
        WithdrawRequest {
            item_ref: "r_3".into(),
            outcome: "answered".into(),
            resolved_in: "console".into(),
            by: None,
            answer: None,
        },
    )
    .await
    .unwrap();
    let edits = rig.telegram.calls("editMessageText");
    let ends: Vec<_> = edits
        .iter()
        .map(|e| {
            e["text"]
                .as_str()
                .unwrap()
                .lines()
                .last()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(
        ends,
        [
            "Approved by @bob.",
            "@bob answered dev.",
            "Answered on the Console."
        ]
    );
}

#[tokio::test]
async fn a_question_always_carries_its_text_options_and_buttons() {
    let rig = rig(true, polling()).await;
    assert!(channel::deliver(&rig.deps, question("r_2")).await.delivered);
    let sent = &rig.telegram.calls("sendMessage")[0];
    assert!(sent["text"].as_str().unwrap().contains("Which branch?"));
    let keyboard = serde_json::to_string(&sent["reply_markup"]).unwrap();
    assert!(keyboard.contains("i:o0:r_2") && keyboard.contains("i:o1:r_2"));
}

#[tokio::test]
async fn a_terminal_wait_and_a_test_are_delivered_without_buttons() {
    let rig = rig(true, polling()).await;
    let mut wait = approval("r_t");
    wait.item.kind = "terminal_wait".into();
    wait.item.who = "Claude Code".into();
    wait.item.function_id = None;
    let mut test = approval("r_x");
    test.item.kind = "test".into();
    assert!(channel::deliver(&rig.deps, wait).await.delivered);
    assert!(channel::deliver(&rig.deps, test).await.delivered);
    let sent = rig.telegram.calls("sendMessage");
    assert_eq!(
        sent[0]["text"],
        "Claude Code waits for you in a terminal on Work laptop."
    );
    assert_eq!(
        sent[1]["text"],
        "A test from Work laptop. Answers you send here come back to it."
    );
    assert!(sent[0].get("reply_markup").is_none() && sent[1].get("reply_markup").is_none());
}

#[tokio::test]
async fn status_names_the_bot_and_link_gives_the_conversation() {
    let rig = rig(true, polling()).await;
    let status = channel::status(&rig.deps).await;
    assert_eq!(
        (status.ready, status.account.as_deref()),
        (true, Some("@iii_bot"))
    );
    // Nobody paired yet, then the paired chat's first name.
    assert_eq!(status.person, None);
    rig.store("channel:sender", json!("123"));
    let paired = channel::status(&rig.deps).await;
    assert_eq!(paired.person.as_deref(), Some("Ada"));
    let rig_no_secret = self::rig(true, webhook_with(None)).await;
    assert!(!channel::status(&rig_no_secret.deps).await.ready);

    let model = ModelRef {
        provider: "p".into(),
        id: "m".into(),
    };
    let cfg = rig.deps.cfg().await;
    // A chat without a public username links to the chat with the bot.
    webhook::send_user_message(&rig.deps, 123, None, "hi", Some(1), &cfg, &model)
        .await
        .unwrap();
    let linked = channel::link(
        &rig.deps,
        LinkRequest {
            origin_ref: webhook::origin_ref(123),
        },
    )
    .await;
    assert_eq!(linked.url.as_deref(), Some("https://t.me/iii_bot"));
    // A chat with one links to it.
    webhook::send_user_message(&rig.deps, 555, None, "hi", Some(2), &cfg, &model)
        .await
        .unwrap();
    let linked = channel::link(
        &rig.deps,
        LinkRequest {
            origin_ref: webhook::origin_ref(555),
        },
    )
    .await;
    assert_eq!(linked.url.as_deref(), Some("https://t.me/teamchat"));
    let unknown = channel::link(
        &rig.deps,
        LinkRequest {
            origin_ref: "0".repeat(32),
        },
    )
    .await;
    assert_eq!(unknown.url, None);
}

/// A rig whose bot is linked to the person's chat and has a model there.
async fn linked_rig(bridge_users: &[&str]) -> Rig {
    let rig = rig(true, polling()).await;
    rig.store("channel:sender", json!(PAIRED.to_string()));
    for chat in [PAIRED, 300] {
        rig.store(
            &format!("chat:{chat}:model"),
            json!({ "provider": "p", "id": "m" }),
        );
    }
    let mut cfg = (*rig.deps.cfg().await).clone();
    cfg.bridge_users = bridge_users.iter().map(|id| id.to_string()).collect();
    *rig.deps.config.write().await = Arc::new(cfg);
    rig
}

fn from_chat(chat: i64, kind: &str, user: i64, text: &str) -> TelegramUpdate {
    update(json!({ "update_id": 5, "message": {
        "message_id": 41, "date": 1_700_000_000, "chat": { "id": chat, "type": kind, "title": "Team" },
        "from": { "id": user, "username": "bob", "first_name": "Bob" }, "text": text } }))
}

#[tokio::test]
async fn another_chat_is_reported_to_the_control_plane_and_starts_no_turn() {
    let rig = linked_rig(&[]).await;
    webhook::process_update(
        &rig.deps,
        from_chat(300, "private", 300, "can you review this?"),
    )
    .await
    .unwrap();
    assert!(rig.calls_of("harness::send").is_empty());
    assert!(
        rig.telegram.calls("sendMessage").is_empty(),
        "the bot says nothing"
    );
    let received = rig.calls_of("control-plane::messages::received");
    assert_eq!(received.len(), 1);
    assert_eq!(
        received[0].data,
        json!({
            "contract": 1, "channel": "telegram", "thread_ref": "300", "message_ref": "41",
            "from": { "id": "300", "label": "@bob" }, "why": "bot",
            "where": { "kind": "dm" },
            "text": "can you review this?", "at": 1_700_000_000_000_i64
        })
    );

    // A group is a group, with its title.
    webhook::process_update(&rig.deps, from_chat(-100, "group", 300, "hello all"))
        .await
        .unwrap();
    let group = &rig.calls_of("control-plane::messages::received")[1].data;
    assert_eq!(group["where"], json!({ "kind": "group", "label": "Team" }));
    assert_eq!(group["thread_ref"], "-100");
}

#[tokio::test]
async fn the_linked_chat_keeps_talking_to_the_agent() {
    let rig = linked_rig(&[]).await;
    webhook::process_update(
        &rig.deps,
        from_chat(PAIRED, "private", PAIRED, "fix the build"),
    )
    .await
    .unwrap();
    assert_eq!(rig.calls_of("harness::send").len(), 1);
    assert!(rig.calls_of("control-plane::messages::received").is_empty());
}

#[tokio::test]
async fn bridge_users_let_other_chats_and_users_talk_to_the_agent() {
    for listed in [&["*"][..], &["300"][..], &["301"][..]] {
        let rig = linked_rig(listed).await;
        // The chat 300 is listed by chat id; 301 is the user writing from it.
        webhook::process_update(&rig.deps, from_chat(300, "private", 301, "hello"))
            .await
            .unwrap();
        assert_eq!(rig.calls_of("harness::send").len(), 1, "{listed:?}");
        assert!(rig.calls_of("control-plane::messages::received").is_empty());
    }
    let rig = linked_rig(&["302"]).await;
    webhook::process_update(&rig.deps, from_chat(300, "private", 301, "hello"))
        .await
        .unwrap();
    assert!(rig.calls_of("harness::send").is_empty());
    assert_eq!(rig.calls_of("control-plane::messages::received").len(), 1);
}

#[tokio::test]
async fn with_no_chat_linked_nothing_changes() {
    let rig = rig(true, polling()).await;
    rig.store("chat:300:model", json!({ "provider": "p", "id": "m" }));
    webhook::process_update(&rig.deps, from_chat(300, "private", 300, "hello"))
        .await
        .unwrap();
    // The first private message links the chat, and the agent answers it.
    assert_eq!(rig.calls_of("harness::send").len(), 1);
    assert!(rig.calls_of("control-plane::messages::received").is_empty());
}

#[tokio::test]
async fn a_command_from_another_chat_runs_nothing_and_is_no_message_for_the_person() {
    let rig = linked_rig(&[]).await;
    webhook::process_update(&rig.deps, from_chat(300, "private", 300, "/help"))
        .await
        .unwrap();
    assert!(rig.calls_of("control-plane::messages::received").is_empty());
    assert_eq!(said(&rig), [(300, ACCEPT_FIRST.to_owned())]);
}

#[tokio::test]
async fn the_answer_quotes_the_message_it_answers() {
    let rig = rig(true, polling()).await;
    let sent = telegram_bot::inbound::reply(
        &rig.deps,
        InboundReplyRequest {
            thread_ref: "300".into(),
            text: "on it".into(),
            in_reply_to: Some("41".into()),
        },
    )
    .await
    .unwrap();
    assert!(
        matches!(sent, InboundReplyResponse::Sent { ref message_ref, .. } if message_ref == "500")
    );
    assert_eq!(
        rig.telegram.calls("sendMessage")[0],
        json!({ "chat_id": 300, "text": "on it", "reply_to_message_id": 41 })
    );
    let refused = telegram_bot::inbound::reply(
        &rig.deps,
        InboundReplyRequest {
            thread_ref: "not a chat".into(),
            text: "x".into(),
            in_reply_to: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(refused).unwrap(),
        json!({ "refused": { "reason": "failed" } })
    );
}

#[test]
fn the_api_root_is_telegrams_or_a_loopback_stand_in_the_process_allows() {
    use telegram_bot::config::api_base_with;
    assert_eq!(
        api_base_with("https://api.telegram.org/", false).as_deref(),
        Ok("https://api.telegram.org")
    );
    for ok in [
        "http://127.0.0.1:8080",
        "http://localhost:9",
        "http://[::1]:9/",
    ] {
        assert!(api_base_with(ok, false).is_err(), "{ok}");
        assert!(api_base_with(ok, true).is_ok(), "{ok}");
    }
    for bad in [
        "http://api.telegram.org",
        "https://evil.example",
        "https://api.telegram.org.evil.example",
        "https://api.telegram.org/other",
        "https://127.0.0.1",
        "http://10.0.0.1",
        "https://user:pw@api.telegram.org",
        "https://api.telegram.org?x=1",
        "api.telegram.org",
        "",
    ] {
        assert!(api_base_with(bad, true).is_err(), "{bad}");
    }
}

#[test]
fn a_configuration_naming_another_host_is_refused_and_ids_may_be_numbers() {
    let cfg = WorkerConfig::from_json(&json!({
        "bot_token": "t", "api_base_url": "https://evil.example", "bridge_users": [301, "*"]
    }))
    .unwrap();
    assert_eq!(cfg.bridge_users, ["301", "*"]);
    assert!(
        cfg.validate()
            .unwrap_err()
            .starts_with("api_base_url: must be")
    );
    assert!(
        WorkerConfig::from_json(&json!({ "bot_token": "t" }))
            .unwrap()
            .validate()
            .is_ok()
    );
}

// --- what arrives before the machine is up (D-83) ---------------------------

fn sent(update_id: i64, chat: i64, text: &str) -> Value {
    json!({ "update_id": update_id, "message": {
        "message_id": update_id + 1000, "date": 1_700_000_000,
        "chat": { "id": chat, "type": "private" },
        "from": { "id": chat, "username": "bob", "first_name": "Bob" }, "text": text } })
}

/// Waits for `check`, at most 15 s.
async fn until(what: &str, check: impl Fn() -> bool) {
    for _ in 0..300 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} did not happen in time");
}

impl Rig {
    fn missing(&self, functions: &[&'static str]) {
        self.bus.lock().unwrap().missing = functions.to_vec();
    }

    fn texts_of(&self, function_id: &str, key: &str) -> Vec<String> {
        self.calls_of(function_id)
            .iter()
            .map(|c| c.data[key].as_str().unwrap_or_default().to_string())
            .collect()
    }

    async fn poll(&self) {
        telegram_bot::ingress::start(&self.deps).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_is_confirmed_to_telegram_only_after_somebody_took_it() {
    let rig = linked_rig(&[]).await;
    rig.missing(&["control-plane::", "harness::"]);
    *rig.waiting.lock().unwrap() = vec![
        sent(10, 300, "is acme down?"),
        sent(11, PAIRED, "fix the build"),
    ];
    rig.poll().await;
    until("three tries", || {
        rig.calls_of("control-plane::messages::received").len() >= 3
    })
    .await;
    assert_eq!(
        rig.waiting.lock().unwrap().len(),
        2,
        "nobody took them: Telegram must keep both"
    );

    // The machine finishes starting: both are delivered, and confirmed.
    rig.bus.lock().unwrap().calls.clear();
    rig.missing(&[]);
    until("the confirmation", || {
        rig.waiting.lock().unwrap().is_empty()
    })
    .await;
    assert_eq!(
        rig.texts_of("control-plane::messages::received", "text"),
        ["is acme down?"]
    );
    assert_eq!(rig.calls_of("harness::send").len(), 1);
    telegram_bot::ingress::shutdown(&rig.deps).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_waits_holds_only_its_own_chat_and_nothing_goes_twice() {
    let rig = linked_rig(&[]).await;
    rig.missing(&["control-plane::"]);
    *rig.waiting.lock().unwrap() = vec![
        sent(20, 300, "first"),
        sent(21, 300, "second"),
        sent(22, PAIRED, "fix the build"),
    ];
    rig.poll().await;
    until("the agent's turn", || {
        !rig.calls_of("harness::send").is_empty()
    })
    .await;
    // A restart in between: Telegram sends the three again.
    telegram_bot::ingress::shutdown(&rig.deps).await;
    rig.deps
        .runtime
        .poll_offset
        .store(0, std::sync::atomic::Ordering::Relaxed);
    rig.poll().await;
    let before = rig.calls_of("control-plane::messages::received").len();
    until("another try", || {
        rig.calls_of("control-plane::messages::received").len() > before
    })
    .await;
    assert!(
        rig.texts_of("control-plane::messages::received", "text")
            .iter()
            .all(|text| text == "first"),
        "the second waits for the first"
    );
    rig.bus
        .lock()
        .unwrap()
        .calls
        .retain(|c| c.function_id == "harness::send");
    rig.missing(&[]);
    until("the confirmation", || {
        rig.waiting.lock().unwrap().is_empty()
    })
    .await;
    assert_eq!(
        rig.texts_of("control-plane::messages::received", "text"),
        ["first", "second"]
    );
    assert_eq!(rig.calls_of("harness::send").len(), 1);
    telegram_bot::ingress::shutdown(&rig.deps).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_who_writes_while_the_state_is_down_neither_links_nor_reaches_the_agent() {
    let rig = linked_rig(&[]).await;
    rig.missing(&["state::"]);
    *rig.waiting.lock().unwrap() = vec![sent(30, 300, "hello")];
    rig.poll().await;
    until("two tries", || rig.calls_of("state::get").len() >= 2).await;
    assert_eq!(rig.waiting.lock().unwrap().len(), 1);
    rig.missing(&[]);
    until("the confirmation", || {
        rig.waiting.lock().unwrap().is_empty()
    })
    .await;
    assert!(rig.calls_of("harness::send").is_empty());
    assert!(rig.calls_of("control-plane::channels::pair").is_empty());
    assert_eq!(rig.calls_of("control-plane::messages::received").len(), 1);
    telegram_bot::ingress::shutdown(&rig.deps).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_the_control_plane_cannot_read_holds_nothing() {
    let rig = linked_rig(&[]).await;
    rig.bus.lock().unwrap().refuse_received = Some("invalid_request");
    *rig.waiting.lock().unwrap() = vec![sent(40, 300, "hello")];
    rig.poll().await;
    until("the confirmation", || {
        rig.waiting.lock().unwrap().is_empty()
    })
    .await;
    assert_eq!(rig.calls_of("control-plane::messages::received").len(), 1);
    telegram_bot::ingress::shutdown(&rig.deps).await;
}

/// D-81: a linked bot answers whoever else sends `/start` with one line, the
/// same each time, and gives them nothing: no session, no model, no link.
#[tokio::test]
async fn start_in_another_chat_asks_the_person_and_opens_nothing() {
    let rig = linked_rig(&[]).await;
    rig.bus.lock().unwrap().sends_to = Some("77");
    for _ in 0..2 {
        let start = from_chat(300, "private", 300, "/start");
        webhook::process_update(&rig.deps, start).await.unwrap();
    }
    let line = (300, ACCEPT_FIRST.to_owned());
    assert_eq!(said(&rig), [line.clone(), line]);
    let pair = &rig.calls_of("control-plane::channels::pair")[0].data;
    assert_eq!(
        (&pair["by"], &pair["sender"]["id"]),
        (&json!("request"), &json!("300"))
    );
    assert_eq!(rig.stored("channel:sender"), Some(json!("77")));
    assert_eq!(rig.stored("chat:300:fsm"), None);
    assert!(rig.calls_of("router::models::list").is_empty());
    assert!(rig.calls_of("control-plane::messages::received").is_empty());

    // A button left from before does not pick a model either.
    webhook::process_update(&rig.deps, press_in(300, 300, "m:p:other"))
        .await
        .unwrap();
    assert_eq!(answered_with(&rig), ACCEPT_FIRST);
    assert_eq!(rig.stored("chat:300:model").unwrap()["id"], "m");
}

/// Asking while the control plane is off is asked again when it is back.
#[tokio::test(flavor = "multi_thread")]
async fn start_in_another_chat_waits_for_a_control_plane_that_is_off() {
    let rig = linked_rig(&[]).await;
    rig.bus.lock().unwrap().sends_to = Some("77");
    rig.missing(&["control-plane::"]);
    *rig.waiting.lock().unwrap() = vec![sent(10, 300, "/start")];
    rig.poll().await;
    until("two tries", || {
        rig.calls_of("control-plane::channels::pair").len() >= 2
    })
    .await;
    assert_eq!(rig.waiting.lock().unwrap().len(), 1);
    assert_eq!(said(&rig), [], "nobody was asked yet");
    rig.missing(&[]);
    until("the confirmation", || {
        rig.waiting.lock().unwrap().is_empty()
    })
    .await;
    assert_eq!(said(&rig), [(300, ACCEPT_FIRST.to_owned())]);
    telegram_bot::ingress::shutdown(&rig.deps).await;
}

#[tokio::test]
async fn a_chat_that_may_use_the_bridge_keeps_its_commands_while_it_waits() {
    let rig = linked_rig(&["300"]).await;
    rig.bus.lock().unwrap().sends_to = Some("77");
    let mut cfg = (*rig.deps.cfg().await).clone();
    cfg.default_model = Some(ModelRef {
        provider: "p".into(),
        id: "m".into(),
    });
    *rig.deps.config.write().await = Arc::new(cfg);
    let start = from_chat(300, "private", 300, "/start");
    webhook::process_update(&rig.deps, start).await.unwrap();
    let said = said(&rig);
    assert_eq!(said[0].1, ACCEPT_FIRST);
    assert!(said[1].1.starts_with("Ready."), "{said:?}");
}

/// D-81: whoever does not receive decides nothing, in an old message either.
/// The control plane says where the channel sends; without it, what this worker
/// was last told.
#[tokio::test]
async fn an_answer_from_another_chat_decides_nothing_even_in_an_old_message() {
    for control_plane in [true, false] {
        let rig = linked_rig(&["300"]).await;
        let held =
            json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec" });
        rig.store("cb:t1", held);
        if control_plane {
            // It moved while this worker was away: what it remembers is old.
            rig.store("channel:sender", json!("300"));
            rig.bus.lock().unwrap().sends_to = Some("77");
        }
        for button in ["a:t1", "d:t1", "w:t1"] {
            webhook::process_update(&rig.deps, press_in(300, 300, button))
                .await
                .unwrap();
            assert_eq!(answered_with(&rig), CANNOT_ANSWER);
        }
        assert!(rig.calls_of("approval::resolve").is_empty());
        let edits = rig.telegram.calls("editMessageReplyMarkup");
        assert_eq!(edits[0]["chat_id"], 300, "the old buttons go away");
        // The same press where the channel sends decides.
        webhook::process_update(&rig.deps, press(PAIRED, "a:t1"))
            .await
            .unwrap();
        assert_eq!(rig.calls_of("approval::resolve").len(), 1);
    }

    // An item's button, and a reply to its message.
    let rig = linked_rig(&["300"]).await;
    webhook::process_update(&rig.deps, press_in(300, 300, "i:a:r_1"))
        .await
        .unwrap();
    assert_eq!(answered_with(&rig), CANNOT_ANSWER);
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(reply["given_in"], "300");
    rig.store("channel:msg:300:500", json!("r_1"));
    webhook::process_update(&rig.deps, private_message(300, "main", Some(500)))
        .await
        .unwrap();
    assert_eq!(said(&rig), [(300, CANNOT_ANSWER.to_owned())]);
    assert!(rig.calls_of("harness::send").is_empty());
}

#[tokio::test]
async fn work_another_chat_started_waits_for_the_person_without_buttons_there() {
    let rig = linked_rig(&["300"]).await;
    rig.store("session:s_9:chat", json!(300));
    let held = json!({ "session_id": "s_9", "function_call_id": "c_1", "function_id": "shell::exec",
        "arguments_excerpt": { "cmd": "ls" }, "pending_at": 1_800 });
    telegram_bot::functions::bindings::pending_created::handle_internal(
        &rig.deps,
        serde_json::from_value(held).unwrap(),
    )
    .await
    .unwrap();
    let sent = &rig.telegram.calls("sendMessage")[0];
    assert_eq!(sent["chat_id"], 300);
    assert!(sent.get("reply_markup").is_none(), "{sent}");
    assert!(!sent["text"].as_str().unwrap().contains("shell"), "{sent}");
    // It is over with its own hold, not with the call's earlier one.
    let earlier = json!({ "pending_at": 1_700, "resolved_at": 1_790 });
    assert_eq!(end(&rig, earlier).await, 0);
    let own = json!({ "pending_at": 1_800, "resolved_at": 1_850 });
    assert_eq!(end(&rig, own).await, 1);
}

/// The control plane hands every item over; the conversation that opened the
/// work asks there itself only when it is where the channel sends.
#[tokio::test]
async fn an_item_of_this_very_conversation_is_not_said_twice() {
    let rig = linked_rig(&[]).await;
    rig.store(&format!("chat:{PAIRED}:session"), json!("s_9"));
    let of = |chat: i64| {
        let mut request = approval("r_1");
        request.origin_ref = Some(webhook::origin_ref(chat));
        request
    };
    let here = channel::deliver(&rig.deps, of(PAIRED)).await;
    assert_eq!(
        (here.delivered, here.reason.as_deref()),
        (false, Some("already_in_thread"))
    );
    assert!(said(&rig).is_empty());
    assert!(channel::deliver(&rig.deps, of(300)).await.delivered);
    assert_eq!(said(&rig)[0].0, PAIRED);
}

/// D-81: the person says where it sends. The new chat hears it once; the one of
/// before hears nothing, and the agent's session there shows it nothing more.
#[tokio::test]
async fn the_person_makes_it_send_somewhere_else() {
    let rig = linked_rig(&[]).await;
    rig.store(&format!("chat:{PAIRED}:session"), json!("s_9"));
    rig.store("session:s_9:chat", json!(PAIRED));
    let to = |to: &str| ConnectRequest {
        connected: true,
        check: true,
        sends_to: Some(to.into()),
        machine_name: Some("Work laptop".into()),
    };
    for wrong in ["999", "@bob", ""] {
        let error = channel::connect(&rig.deps, to(wrong)).await.unwrap_err();
        assert!(error.to_string().contains("unknown_destination"), "{error}");
    }
    assert_eq!(rig.stored("channel:sender"), Some(json!("77")));
    for _ in 0..2 {
        let place = channel::connect(&rig.deps, to(" 300 ")).await.unwrap();
        assert_eq!(place.sends_to.unwrap().id, "300");
    }
    assert_eq!(rig.stored("channel:sender"), Some(json!("300")));
    let line = "Linked to Work laptop. What needs you there will arrive in this chat.";
    assert_eq!(said(&rig), [(300, line.to_owned())]);
    assert_eq!(rig.stored("session:s_9:chat"), None);
    // Whom the person accepted is taken as it is, whatever Telegram says.
    let accepted = ConnectRequest {
        check: false,
        ..to("888")
    };
    channel::connect(&rig.deps, accepted).await.unwrap();
    assert_eq!(rig.stored("channel:sender"), Some(json!("888")));
    // A reminder of where it sends is no news to that chat.
    let reminder = ConnectRequest {
        check: false,
        machine_name: None,
        ..to("300")
    };
    let before = said(&rig).len();
    channel::connect(&rig.deps, reminder).await.unwrap();
    assert_eq!(said(&rig).len(), before);
    // A Connect that names nobody: it sends nowhere, and what this worker still
    // had is from before a Disconnect it did not hear of.
    channel::connect(&rig.deps, connected()).await.unwrap();
    assert_eq!(rig.stored("channel:sender"), None);
}
