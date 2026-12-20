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
    CHANNEL_CONTRACT, ChannelAction, ChannelItem, ChannelQuestion, DeliverRequest, DeliverTo,
    WithdrawRequest,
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
use telegram_bot::functions::webhook;
use telegram_bot::types::TelegramUpdate;

/// The person the fake control plane has paired (their private chat id too).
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
    pair_ok: bool,
}

struct Rig {
    deps: Arc<Deps>,
    telegram: StandIn,
    bus: Arc<Mutex<Bus>>,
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
    let telegram = standin::start(|r| match r.method() {
        "sendMessage" => json!({ "ok": true, "result": { "message_id": 500 } }),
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
                let sender = data["sender"]["id"]
                    .as_str()
                    .and_then(|id| id.parse::<i64>().ok());
                let applied = sender == Some(PAIRED) && data["sender"]["verified"] == true;
                Ok(if applied {
                    json!({ "result": "applied" })
                } else {
                    json!({ "result": "refused", "reason": "not_paired" })
                })
            }
            "harness::send" => {
                Ok(json!({ "session_id": "s_1", "turn_id": "t_1", "accepted": true }))
            }
            "approval::resolve" => Ok(json!({ "resolved": true })),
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
        bot_token: "TOKEN".into(),
        updates,
        timeout_ms: 5_000,
        ..WorkerConfig::default()
    };
    let gate = Arc::new(ApprovalGateStatus::new());
    gate.set_present(true);
    gate.finish_loading();
    let deps = Arc::new(
        Deps::new(iii, Arc::new(RwLock::new(Arc::new(cfg))), gate)
            .with_api_base(&telegram.api_base),
    );
    Rig {
        deps,
        telegram,
        bus,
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
    update(json!({ "update_id": 2, "callback_query": {
        "id": "cbq1", "from": { "id": user }, "data": data,
        "message": { "message_id": 500, "chat": { "id": PAIRED, "type": "private" } } } }))
}

fn answered_with(rig: &Rig) -> String {
    let answers = rig.telegram.calls("answerCallbackQuery");
    answers.last().unwrap()["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[tokio::test]
async fn a_delivered_item_is_a_private_message_with_buttons_and_remembers_who_it_went_to() {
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
    assert_eq!(
        rig.stored("channel:sender"),
        Some(json!(PAIRED.to_string()))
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
            .ends_with("Answered in Slack.")
    );
    assert_eq!(
        rig.telegram.calls("editMessageReplyMarkup")[0]["reply_markup"],
        json!({ "inline_keyboard": [] })
    );
    assert!(rig.stored("channel:item:r_1").is_none());
    assert!(rig.stored("channel:msg:77:500").is_none());
}

#[tokio::test]
async fn a_code_in_a_private_chat_pairs_the_sender_telegram_sent_and_the_bot_confirms() {
    let rig = rig(true, polling()).await;
    webhook::process_update(&rig.deps, private_message(PAIRED, "iii-ab12-cd34", None))
        .await
        .unwrap();
    let pairs = rig.calls_of("control-plane::channels::pair");
    assert_eq!(
        pairs[0].data,
        json!({ "channel": "telegram", "code": "iii-AB12-CD34",
                "sender": { "id": "77", "label": "@ana" } })
    );
    let said = rig.telegram.calls("sendMessage")[0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(said.contains("Paired with Work laptop"), "{said}");
    assert_eq!(rig.stored("channel:sender"), Some(json!("77")));
    assert!(rig.calls_of("harness::send").is_empty());
}

#[tokio::test]
async fn a_code_in_a_group_is_not_a_pairing() {
    let rig = rig(true, polling()).await;
    let in_group = update(json!({ "update_id": 3, "message": {
        "message_id": 1, "chat": { "id": -100, "type": "group" },
        "from": { "id": PAIRED }, "text": "iii-AB12-CD34" } }));
    let _ = webhook::process_update(&rig.deps, in_group).await;
    assert!(rig.calls_of("control-plane::channels::pair").is_empty());
}

#[tokio::test]
async fn a_code_that_does_not_work_says_so_and_where_to_get_another() {
    let rig = rig(false, polling()).await;
    webhook::process_update(&rig.deps, private_message(PAIRED, "iii-AB12-CD34", None))
        .await
        .unwrap();
    let said = rig.telegram.calls("sendMessage")[0]["text"]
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
async fn a_webhook_without_a_secret_is_no_channel() {
    let rig = rig(true, webhook_with(None)).await;
    // Nothing is delivered...
    let answer = channel::deliver(&rig.deps, approval("r_1")).await;
    assert_eq!(answer.reason.as_deref(), Some("webhook_secret_required"));
    assert!(rig.telegram.calls("sendMessage").is_empty());
    // ...a pairing code is not read (and never reaches the harness)...
    webhook::process_update(&rig.deps, private_message(PAIRED, "iii-AB12-CD34", None))
        .await
        .unwrap();
    assert!(rig.calls_of("control-plane::channels::pair").is_empty());
    assert!(rig.calls_of("harness::send").is_empty());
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
async fn another_persons_press_is_refused_and_the_item_stays_unnamed() {
    let rig = rig(true, polling()).await;
    channel::deliver(&rig.deps, approval("r_1")).await;

    webhook::process_update(&rig.deps, press(88, "i:a:r_1"))
        .await
        .unwrap();
    let reply = &rig.calls_of("control-plane::channels::reply")[0].data;
    assert_eq!(
        *reply,
        json!({ "channel": "telegram", "item_ref": "r_1", "action_id": "approve",
                "sender": { "id": "88", "verified": true } })
    );
    let told = answered_with(&rig);
    assert!(
        told.contains("Only the person") && !told.contains("github"),
        "{told}"
    );

    webhook::process_update(&rig.deps, press(PAIRED, "i:d:r_1"))
        .await
        .unwrap();
    assert_eq!(rig.calls_of("control-plane::channels::reply").len(), 2);
    assert_eq!(answered_with(&rig), "Sent");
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
    assert_eq!(reply["input"], json!({ "option": "dev" }));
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
    assert_eq!(reply["sender"], json!({ "id": "77", "verified": true }));
    assert!(rig.calls_of("harness::send").is_empty());

    // Someone else's reply to it (the chat is the paired person's) is refused in the chat.
    let before = rig.telegram.calls("sendMessage").len();
    let intruder = update(json!({ "update_id": 4, "message": {
        "message_id": 601, "chat": { "id": PAIRED, "type": "private" },
        "from": { "id": 88 }, "text": "nope",
        "reply_to_message": { "message_id": 500, "chat": { "id": PAIRED } } } }));
    webhook::process_update(&rig.deps, intruder).await.unwrap();
    let sent = rig.telegram.calls("sendMessage");
    assert_eq!(sent.len(), before + 1);
    assert!(
        sent.last().unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("Only the person")
    );
}

#[tokio::test]
async fn the_approval_buttons_of_a_session_chat_follow_the_paired_person() {
    let rig = rig(true, polling()).await;
    let callback = |call: &str| json!({ "session_id": "s_9", "function_call_id": call, "function_id": "shell::exec" });

    // Unpaired: anyone approves, as before.
    rig.store("cb:t1", callback("c_1"));
    webhook::process_update(&rig.deps, press(88, "a:t1"))
        .await
        .unwrap();
    assert_eq!(rig.calls_of("approval::resolve").len(), 1);

    // Paired: only the paired person.
    rig.store("channel:sender", json!(PAIRED.to_string()));
    rig.store("cb:t2", callback("c_2"));
    webhook::process_update(&rig.deps, press(88, "a:t2"))
        .await
        .unwrap();
    assert_eq!(
        rig.calls_of("approval::resolve").len(),
        1,
        "a colleague's press is refused"
    );
    assert!(answered_with(&rig).contains("Only the person"));
    assert!(
        rig.stored("cb:t2").is_some(),
        "the buttons stay for the right person"
    );
    webhook::process_update(&rig.deps, press(PAIRED, "a:t2"))
        .await
        .unwrap();
    assert_eq!(rig.calls_of("approval::resolve").len(), 2);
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
    while seen.len() < 2 {
        let message = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("registered")
            .unwrap();
        seen.insert(message["id"].as_str().unwrap().to_string(), message);
    }
    let manifest = &seen["telegram-bot::attention::deliver"]["metadata"]["iii.attention_channel"];
    assert_eq!(manifest["channel"], "telegram");
    assert_eq!(manifest["label"], "Telegram");
    assert_eq!(manifest["pairing"], "dm");
    assert_eq!(manifest["deliver"], "telegram-bot::attention::deliver");
    assert_eq!(manifest["withdraw"], "telegram-bot::attention::withdraw");
    assert!(seen.contains_key("telegram-bot::attention::withdraw"));
    iii.shutdown_async().await;
}
