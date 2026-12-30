//! Messages addressed to the person, against a stand-in for Slack and a fake bus:
//! the bus keeps `state::*` in memory, records every call the worker makes and
//! plays the control plane's `messages::received`.

#[allow(dead_code)]
#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;
mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_activity::channel::{InboundReplyRequest, InboundReplyResponse};
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use slack::WorkerConfig;
use slack::config::ModelRef;
use slack::deps::{Deps, Identity};
use slack::types::EventCallback;
use support::standin::{self, Request, Response, StandIn};

/// The person; the bot; somebody else.
const ANA: &str = "UANA";
const BOT: &str = "UBOT";
const BOB: &str = "UBOB";

#[derive(Clone, Debug)]
struct Call {
    function_id: String,
    data: Value,
}

#[derive(Default)]
struct Bus {
    kv: HashMap<String, Value>,
    calls: Vec<Call>,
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
    fn calls_of(&self, function_id: &str) -> Vec<Value> {
        self.bus
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| c.function_id == function_id)
            .map(|c| c.data.clone())
            .collect()
    }

    fn received(&self) -> Vec<Value> {
        self.calls_of("control-plane::messages::received")
    }

    fn requests(&self, method: &str) -> Vec<Request> {
        self.slack
            .requests()
            .into_iter()
            .filter(|r| r.path == format!("/api/{method}"))
            .collect()
    }

    fn stored(&self, key: &str) -> Option<Value> {
        self.bus.lock().unwrap().kv.get(key).cloned()
    }

    fn store(&self, key: &str, value: Value) {
        self.bus.lock().unwrap().kv.insert(key.into(), value);
    }
}

/// What the stand-in answers to one method, by the token that asked.
fn slack_answer(r: &Request) -> Response {
    let as_bot = r.header("authorization") == Some("Bearer xoxb-bot");
    let args = body_of(r);
    match r.path.as_str() {
        "/api/auth.test" if as_bot => {
            Response::json(json!({ "ok": true, "team": "Acme", "team_id": "T1", "user_id": BOT }))
        }
        "/api/auth.test" => {
            Response::json(json!({ "ok": true, "team": "Acme", "team_id": "T1", "user_id": ANA }))
        }
        "/api/conversations.info" => match args["channel"].as_str() {
            // The bot is in its own DM with the person and in #general.
            Some("D1") => Response::json(
                json!({ "ok": true, "channel": { "id": "D1", "is_im": true, "user": ANA } }),
            ),
            Some("C0GERAL") => Response::json(
                json!({ "ok": true, "channel": { "id": "C0GERAL", "name": "general" } }),
            ),
            // Not a member: a DM of two other people.
            _ if as_bot => Response::json(json!({ "ok": false, "error": "channel_not_found" })),
            Some(other) => Response::json(
                json!({ "ok": true, "channel": { "id": other, "is_im": true, "user": BOB } }),
            ),
            None => Response::json(json!({ "ok": false, "error": "channel_not_found" })),
        },
        "/api/users.info" => {
            let name = match args["user"].as_str() {
                Some(ANA) => "Ana",
                Some(BOB) => "Bob",
                _ => "Eve",
            };
            Response::json(json!({ "ok": true, "user": { "name": name.to_lowercase(),
                "profile": { "display_name": name } } }))
        }
        "/api/conversations.replies" if args["channel"] == "C0MARKUP" => {
            Response::json(json!({ "ok": true, "messages": [
                { "ts": "100.000100", "user": BOB, "text": "<@UANA> and <@UBOB>, look" },
            ] }))
        }
        "/api/conversations.replies" => Response::json(json!({ "ok": true, "messages": [
            { "ts": "100.000100", "user": BOB, "text": "root question" },
            { "ts": "100.000200", "user": ANA, "text": "my first answer" },
            { "ts": "100.000250", "user": BOT, "bot_id": "B1", "text": "a bot line" },
            { "ts": "100.000300", "user": BOB, "text": "the message being reported" },
        ] })),
        "/api/chat.postMessage" => match args["channel"].as_str() {
            Some("C_CLOSED") => Response::json(json!({ "ok": false, "error": "not_in_channel" })),
            _ => Response::json(json!({ "ok": true, "ts": "200.000500" })),
        },
        _ => Response::json(json!({ "ok": true })),
    }
}

/// A worker whose person is known by the user token (`with_user_token`), or by
/// the DM it is linked to (`D1`, the other side of which is Ana).
async fn rig(with_user_token: bool, bridge_users: &[&str]) -> Rig {
    let slack = standin::start(slack_answer).await;
    let bus = Arc::new(Mutex::new(Bus::default()));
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
        });
        let key = data["key"].as_str().unwrap_or_default().to_string();
        let result = match function_id.as_str() {
            "state::get" => Ok(bus.kv.get(&key).cloned().unwrap_or(Value::Null)),
            "state::set" => {
                bus.kv.insert(key, data["value"].clone());
                Ok(Value::Null)
            }
            "state::delete" => {
                bus.kv.remove(&key);
                Ok(Value::Null)
            }
            "control-plane::messages::received" => {
                Ok(json!({ "accepted": true, "thread_id": "th_1" }))
            }
            "harness::send" => {
                Ok(json!({ "session_id": "s_1", "turn_id": "t_1", "accepted": true }))
            }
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
        user_token: with_user_token.then(|| "xoxp-ana".to_string()),
        api_base_url: format!("{}/api", slack.origin),
        default_model: Some(ModelRef {
            provider: "p".into(),
            id: "m".into(),
        }),
        bridge_users: bridge_users.iter().map(|u| u.to_string()).collect(),
        timeout_ms: 5_000,
        ..WorkerConfig::default()
    };
    let deps = Arc::new(Deps::with_secret_fetch(
        iii,
        Arc::new(RwLock::new(Arc::new(cfg))),
        standin::fetch(Arc::default()),
    ));
    *deps.identity.write().await = Some(Identity {
        team: Some("Acme".into()),
        user_id: Some(BOT.into()),
        ..Identity::default()
    });
    let rig = Rig {
        deps,
        slack,
        bus,
        _engine: engine,
    };
    if !with_user_token {
        rig.store("channel:sender", json!("D1"));
    }
    rig
}

fn event(
    kind: &str,
    channel_type: Option<&str>,
    channel: &str,
    user: &str,
    text: &str,
    ts: &str,
) -> EventCallback {
    serde_json::from_value(json!({
        "team_id": "T1",
        "event_id": format!("Ev{kind}{channel}{ts}"),
        "event": { "type": kind, "user": user, "text": text, "channel": channel,
                   "channel_type": channel_type, "ts": ts }
    }))
    .unwrap()
}

fn in_thread(mut event: EventCallback, thread_ts: &str) -> EventCallback {
    match &mut event.event {
        slack::types::SlackEvent::Message(m) | slack::types::SlackEvent::AppMention(m) => {
            m.thread_ts = Some(thread_ts.to_string())
        }
        _ => unreachable!(),
    }
    event
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}

#[tokio::test]
async fn a_dm_the_bot_is_not_in_is_reported_and_never_reaches_the_agent() {
    let rig = rig(true, &[]).await;
    let dm = event(
        "message",
        Some("im"),
        "D0BOB",
        BOB,
        "can you review this?",
        "100.000100",
    );
    slack::dispatch::process_event(&rig.deps, dm).await;
    settle().await;

    let received = rig.received();
    assert_eq!(received.len(), 1, "{received:?}");
    let message = &received[0];
    assert_eq!(message["channel"], "slack");
    assert_eq!(message["account"], "Acme");
    assert_eq!(message["thread_ref"], "T1:D0BOB");
    assert_eq!(message["message_ref"], "100.000100");
    assert_eq!(message["from"], json!({ "id": BOB, "label": "Bob" }));
    assert_eq!(message["why"], "dm");
    assert_eq!(message["where"], json!({ "kind": "dm" }));
    assert_eq!(message["text"], "can you review this?");
    assert_eq!(message["at"], 100_000);
    assert!(rig.calls_of("harness::send").is_empty());
    assert!(
        rig.requests("chat.postMessage").is_empty(),
        "the bot says nothing"
    );
    assert!(rig.stored("inbound:thread:T1:D0BOB").is_some());
    // The bot's own token asked whether it is in that DM, once.
    let asked = rig.requests("conversations.info");
    assert_eq!(asked[0].header("authorization"), Some("Bearer xoxb-bot"));
}

#[tokio::test]
async fn a_mention_of_the_person_in_a_channel_is_reported_with_the_channel_name() {
    let rig = rig(true, &[]).await;
    let mention = event(
        "message",
        Some("channel"),
        "C0GERAL",
        BOB,
        "<@UANA> the deploy is yours",
        "100.000100",
    );
    slack::dispatch::process_event(&rig.deps, mention).await;
    settle().await;

    let message = &rig.received()[0];
    assert_eq!(message["why"], "mention");
    assert_eq!(
        message["where"],
        json!({ "kind": "channel", "label": "#general" })
    );
    // A message with no thread starts its own: the answer goes under it.
    assert_eq!(message["thread_ref"], "T1:C0GERAL:100.000100");
    assert!(message.get("earlier").is_none());
    assert!(rig.calls_of("harness::send").is_empty());
}

#[tokio::test]
async fn the_first_report_of_a_thread_carries_what_was_said_before_it() {
    let rig = rig(true, &[]).await;
    let reply = in_thread(
        event(
            "message",
            Some("channel"),
            "C0GERAL",
            BOB,
            "<@UANA> thoughts?",
            "100.000300",
        ),
        "100.000100",
    );
    slack::dispatch::process_event(&rig.deps, reply).await;
    settle().await;

    let message = &rig.received()[0];
    assert_eq!(message["thread_ref"], "T1:C0GERAL:100.000100");
    let earlier = message["earlier"].as_array().unwrap();
    // The root and the person's answer, not the bot's line and not this message.
    assert_eq!(earlier.len(), 2, "{earlier:?}");
    assert_eq!(earlier[0]["text"], "root question");
    assert_eq!(earlier[0]["from"], json!({ "id": BOB, "label": "Bob" }));
    assert_eq!(
        earlier[1]["from"],
        json!({ "id": ANA, "label": "Ana", "me": true })
    );

    // The second message of the thread does not repeat them.
    let again = in_thread(
        event(
            "message",
            Some("channel"),
            "C0GERAL",
            BOB,
            "<@UANA> ping",
            "100.000400",
        ),
        "100.000100",
    );
    slack::dispatch::process_event(&rig.deps, again).await;
    settle().await;
    assert!(rig.received()[1].get("earlier").is_none());
}

#[tokio::test]
async fn the_persons_own_message_in_a_reported_thread_is_from_me_and_elsewhere_is_as_before() {
    let rig = rig(true, &[]).await;
    let mention = event(
        "message",
        Some("channel"),
        "C0GERAL",
        BOB,
        "<@UANA> look",
        "100.000100",
    );
    slack::dispatch::process_event(&rig.deps, mention).await;
    // Ana answers in Slack, in the thread.
    let own = in_thread(
        event(
            "message",
            Some("channel"),
            "C0GERAL",
            ANA,
            "done",
            "100.000200",
        ),
        "100.000100",
    );
    slack::dispatch::process_event(&rig.deps, own).await;
    settle().await;

    let received = rig.received();
    assert_eq!(received.len(), 2);
    assert_eq!(
        received[1]["from"],
        json!({ "id": ANA, "label": "Ana", "me": true })
    );
    assert!(received[1].get("why").is_none());
    assert_eq!(received[1]["thread_ref"], "T1:C0GERAL:100.000100");

    // A message of hers in a thread nobody reported is not reported (it was
    // captured as context for the bot, as before).
    let other = in_thread(
        event(
            "message",
            Some("channel"),
            "C0GERAL",
            ANA,
            "hello",
            "300.000200",
        ),
        "300.000100",
    );
    slack::dispatch::process_event(&rig.deps, other).await;
    settle().await;
    assert_eq!(rig.received().len(), 2);
    assert!(rig.calls_of("harness::send").is_empty());
}

#[tokio::test]
async fn a_reply_by_somebody_else_in_a_reported_thread_is_a_reply() {
    let rig = rig(true, &[]).await;
    let mention = event(
        "message",
        Some("channel"),
        "C0GERAL",
        BOB,
        "<@UANA> look",
        "100.000100",
    );
    slack::dispatch::process_event(&rig.deps, mention).await;
    let reply = in_thread(
        event(
            "message",
            Some("channel"),
            "C0GERAL",
            "UEVE",
            "me too",
            "100.000200",
        ),
        "100.000100",
    );
    slack::dispatch::process_event(&rig.deps, reply).await;
    settle().await;
    assert_eq!(rig.received()[1]["why"], "reply");
}

#[tokio::test]
async fn the_persons_own_dm_to_the_bot_still_starts_the_agent() {
    let rig = rig(true, &[]).await;
    slack::dispatch::process_event(
        &rig.deps,
        event(
            "message",
            Some("im"),
            "D1",
            ANA,
            "fix the build",
            "7.000100",
        ),
    )
    .await;
    settle().await;
    assert_eq!(rig.calls_of("harness::send").len(), 1);
    assert!(rig.received().is_empty());
}

#[tokio::test]
async fn somebody_elses_dm_to_the_bot_is_reported_as_the_bot_s_and_starts_no_turn() {
    let rig = rig(true, &[]).await;
    slack::dispatch::process_event(
        &rig.deps,
        event(
            "message",
            Some("im"),
            "D1",
            BOB,
            "hey bot, run the tests",
            "7.000100",
        ),
    )
    .await;
    settle().await;
    assert!(rig.calls_of("harness::send").is_empty());
    let message = &rig.received()[0];
    assert_eq!(message["why"], "bot");
    assert_eq!(message["from"]["label"], "Bob");
    assert_eq!(message["where"], json!({ "kind": "dm" }));
}

#[tokio::test]
async fn a_mention_of_the_bot_by_somebody_else_is_reported_unless_the_sender_may_use_the_bridge() {
    let rig = rig(true, &[]).await;
    slack::dispatch::process_event(
        &rig.deps,
        event(
            "app_mention",
            None,
            "C0GERAL",
            BOB,
            "<@UBOT> deploy it",
            "7.000100",
        ),
    )
    .await;
    settle().await;
    assert!(rig.calls_of("harness::send").is_empty());
    assert_eq!(rig.received()[0]["why"], "bot");
    assert_eq!(rig.received()[0]["where"]["label"], "#general");

    // Ana mentioning the bot is the agent's, as before.
    slack::dispatch::process_event(
        &rig.deps,
        event(
            "app_mention",
            None,
            "C0GERAL",
            ANA,
            "<@UBOT> deploy it",
            "8.000100",
        ),
    )
    .await;
    settle().await;
    assert_eq!(rig.calls_of("harness::send").len(), 1);
    assert_eq!(rig.received().len(), 1);

    // A message that names both is the person's mention, once.
    slack::dispatch::process_event(
        &rig.deps,
        event(
            "app_mention",
            None,
            "C0GERAL",
            BOB,
            "<@UBOT> and <@UANA>",
            "9.000100",
        ),
    )
    .await;
    slack::dispatch::process_event(
        &rig.deps,
        event(
            "message",
            Some("channel"),
            "C0GERAL",
            BOB,
            "<@UBOT> and <@UANA>",
            "9.000100",
        ),
    )
    .await;
    settle().await;
    let received = rig.received();
    assert_eq!(received.len(), 2);
    assert_eq!(received[1]["why"], "mention");
}

#[tokio::test]
async fn bridge_users_let_others_talk_to_the_agent() {
    for listed in [&["*"][..], &[BOB][..]] {
        let rig = rig(true, listed).await;
        slack::dispatch::process_event(
            &rig.deps,
            event("message", Some("im"), "D1", BOB, "hey bot", "7.000100"),
        )
        .await;
        settle().await;
        assert_eq!(rig.calls_of("harness::send").len(), 1, "{listed:?}");
        assert!(rig.received().is_empty());
    }
    let rig = rig(true, &["UEVE"]).await;
    slack::dispatch::process_event(
        &rig.deps,
        event("message", Some("im"), "D1", BOB, "hey bot", "7.000100"),
    )
    .await;
    settle().await;
    assert!(rig.calls_of("harness::send").is_empty());
    assert_eq!(rig.received().len(), 1);
}

#[tokio::test]
async fn the_person_is_also_the_other_side_of_the_dm_the_channel_posts_to() {
    // No user token: Ana is known by the DM the bot is linked to.
    let rig = rig(false, &[]).await;
    slack::dispatch::process_event(
        &rig.deps,
        event(
            "message",
            Some("channel"),
            "C0GERAL",
            BOB,
            "<@UANA> look",
            "100.000100",
        ),
    )
    .await;
    settle().await;
    assert_eq!(rig.received()[0]["why"], "mention");
    assert!(rig.calls_of("harness::send").is_empty());
}

#[tokio::test]
async fn with_no_linked_person_nothing_changes() {
    let rig = rig(false, &[]).await;
    rig.bus.lock().unwrap().kv.clear();
    slack::dispatch::process_event(
        &rig.deps,
        event("message", Some("im"), "D9", BOB, "hey bot", "7.000100"),
    )
    .await;
    settle().await;
    assert_eq!(rig.calls_of("harness::send").len(), 1);
    assert!(rig.received().is_empty());
}

#[tokio::test]
async fn an_answer_with_the_user_token_is_posted_as_the_person_in_the_thread() {
    let rig = rig(true, &[]).await;
    rig.store("inbound:thread:T1:C0GERAL:100.000100", json!(1));
    let sent = slack::inbound::reply(
        &rig.deps,
        InboundReplyRequest {
            thread_ref: "T1:C0GERAL:100.000100".into(),
            text: "on it".into(),
            in_reply_to: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        sent,
        InboundReplyResponse::Sent {
            message_ref: "200.000500".into(),
            at: 200_000
        }
    );
    let posted = rig.requests("chat.postMessage");
    assert_eq!(posted[0].header("authorization"), Some("Bearer xoxp-ana"));
    assert_eq!(
        body_of(&posted[0]),
        json!({ "channel": "C0GERAL", "text": "on it", "thread_ts": "100.000100" })
    );
    // What comes back as an event written by Ana is not a new message.
    slack::dispatch::process_event(
        &rig.deps,
        in_thread(
            event(
                "message",
                Some("channel"),
                "C0GERAL",
                ANA,
                "on it",
                "200.000500",
            ),
            "100.000100",
        ),
    )
    .await;
    settle().await;
    assert!(rig.received().is_empty());
}

#[tokio::test]
async fn without_a_user_token_the_bot_posts_with_the_persons_name_on_the_first_line() {
    let rig = rig(false, &[]).await;
    let sent = slack::inbound::reply(
        &rig.deps,
        InboundReplyRequest {
            thread_ref: "T1:C0GERAL:100.000100".into(),
            text: "on it".into(),
            in_reply_to: None,
        },
    )
    .await
    .unwrap();
    assert!(matches!(sent, InboundReplyResponse::Sent { .. }));
    let posted = rig.requests("chat.postMessage");
    assert_eq!(posted[0].header("authorization"), Some("Bearer xoxb-bot"));
    let body = body_of(&posted[0]);
    assert_eq!(body["text"], "*Ana*\non it");
    assert_eq!(body["thread_ts"], "100.000100");
}

#[tokio::test]
async fn a_place_only_the_person_can_write_in_needs_the_user_token() {
    let rig = rig(false, &[]).await;
    let refused = slack::inbound::reply(
        &rig.deps,
        InboundReplyRequest {
            thread_ref: "T1:D0BOB".into(),
            text: "hi".into(),
            in_reply_to: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(refused).unwrap(),
        json!({ "refused": { "reason": "no_user_token" } })
    );
    assert!(rig.requests("chat.postMessage").is_empty());
}

#[tokio::test]
async fn slack_errors_become_the_contract_s_reasons() {
    let rig = rig(true, &[]).await;
    let not_in = slack::inbound::reply(
        &rig.deps,
        InboundReplyRequest {
            thread_ref: "T1:C_CLOSED:1.1".into(),
            text: "hi".into(),
            in_reply_to: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(not_in).unwrap(),
        json!({ "refused": { "reason": "not_allowed" } })
    );
    let bad = slack::inbound::reply(
        &rig.deps,
        InboundReplyRequest {
            thread_ref: "nonsense".into(),
            text: "hi".into(),
            in_reply_to: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(bad).unwrap(),
        json!({ "refused": { "reason": "failed" } })
    );
}

#[tokio::test]
async fn the_manifest_says_the_answer_goes_out_as_the_person_when_there_is_a_user_token() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let engine = fake_engine::start(move |message| {
        if message["type"] == "registerfunction" {
            tx.send(message).unwrap();
        }
        vec![]
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let cfg = WorkerConfig {
        user_token: Some("xoxp-ana".into()),
        ..WorkerConfig::default()
    };
    let deps = Arc::new(Deps::with_secret_fetch(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(cfg))),
        standin::fetch(Arc::default()),
    ));
    slack::channel::register(&iii, &deps);
    loop {
        let message = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("registered")
            .unwrap();
        if message["id"] == "slack::attention::deliver" {
            assert_eq!(
                message["metadata"]["iii.attention_channel"]["inbound"],
                json!({ "reply": "slack::inbound::reply", "sends_as": "person" })
            );
            break;
        }
    }
    iii.shutdown_async().await;
}

#[tokio::test]
async fn a_file_in_a_dm_the_bot_is_not_in_is_reported_with_its_name_and_other_subtypes_are_not() {
    let rig = rig(true, &[]).await;
    let shared: EventCallback = serde_json::from_value(json!({
        "team_id": "T1", "event_id": "EvFile",
        "event": { "type": "message", "subtype": "file_share", "user": BOB,
                   "text": "here is the log", "channel": "D0BOB", "channel_type": "im",
                   "ts": "100.000100",
                   "files": [
                       { "id": "F1", "name": "build.log", "mimetype": "text/plain" },
                       { "id": "F2", "title": "Screenshot", "mimetype": "image/png" },
                       { "id": "F3" }
                   ] }
    }))
    .unwrap();
    slack::dispatch::process_event(&rig.deps, shared).await;
    settle().await;
    let message = &rig.received()[0];
    assert_eq!(message["why"], "dm");
    assert_eq!(message["text"], "here is the log");
    assert_eq!(
        message["attachments"],
        json!([
            { "name": "build.log", "kind": "text" },
            { "name": "Screenshot", "kind": "image" },
            { "name": "file", "kind": "file" }
        ])
    );
    assert!(rig.calls_of("harness::send").is_empty());

    let edited: EventCallback = serde_json::from_value(json!({
        "team_id": "T1", "event_id": "EvEdit",
        "event": { "type": "message", "subtype": "message_changed", "user": BOB,
                   "text": "x", "channel": "D0BOB", "channel_type": "im", "ts": "101.000100" }
    }))
    .unwrap();
    slack::dispatch::process_event(&rig.deps, edited).await;
    settle().await;
    assert_eq!(rig.received().len(), 1);
}

#[tokio::test]
async fn status_says_the_persons_name_as_slack_shows_it() {
    let rig = rig(true, &[]).await;
    let status = slack::channel::status(&rig.deps).await;
    assert_eq!(status.person.as_deref(), Some("Ana"));
}

#[tokio::test]
async fn the_reported_text_is_plain_not_slack_markup() {
    let rig = rig(true, &[]).await;
    let reply = in_thread(
        event(
            "message",
            Some("channel"),
            "C0GERAL",
            BOB,
            "<@UANA> ask <@UEVE> or <@U0ZED|zed>, see <#C0GERAL|random> and <#C0GERAL>",
            "100.000300",
        ),
        "100.000100",
    );
    slack::dispatch::process_event(&rig.deps, reply).await;
    settle().await;

    let message = &rig.received()[0];
    // The person was still recognised in the raw text.
    assert_eq!(message["why"], "mention");
    assert_eq!(
        message["text"],
        "@you ask @Eve or @zed, see #random and #general"
    );
}

#[tokio::test]
async fn the_earlier_messages_of_a_thread_are_plain_too() {
    let rig = rig(true, &[]).await;
    let reply = in_thread(
        event(
            "message",
            Some("channel"),
            "C0MARKUP",
            BOB,
            "<@UANA|ana> thoughts?",
            "100.000300",
        ),
        "100.000100",
    );
    slack::dispatch::process_event(&rig.deps, reply).await;
    settle().await;

    let message = &rig.received()[0];
    assert_eq!(message["text"], "@you thoughts?");
    assert_eq!(message["earlier"][0]["text"], "@you and @Bob, look");
}
