//! What is said in Slack while the worker is off (D-83), over Socket Mode:
//! a stand-in Slack that keeps its messages, and a fake bus that keeps the
//! state and plays the control plane. Both outlive the worker.

#[allow(dead_code)]
#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;
mod support;

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{RwLock, broadcast};
use tokio_tungstenite::tungstenite::Message;

use slack::WorkerConfig;
use slack::config::ModelRef;
use slack::deps::Deps;
use support::standin::{self, Request, Response, StandIn};

const ANA: &str = "UANA";
const BOT: &str = "UBOT";
const BOB: &str = "UBOB";
/// The bot's DM with Ana, Ana's DM with Bob, and a channel both are in.
const WITH_BOT: &str = "D1";
const WITH_BOB: &str = "D0BOB";
const GENERAL: &str = "C0GERAL";

/// A `ts` of now, each after the last one.
fn stamp() -> String {
    static LAST: AtomicI64 = AtomicI64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros() as i64;
    let last = LAST.fetch_max(now, Ordering::SeqCst);
    let at = if last >= now {
        LAST.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        now
    };
    format!("{}.{:06}", at / 1_000_000, at % 1_000_000)
}

#[derive(Default)]
struct Bus {
    kv: HashMap<String, Value>,
    calls: Vec<(String, Value)>,
    missing: Vec<&'static str>,
}

struct World {
    said: Arc<Mutex<Vec<Value>>>,
    bus: Arc<Mutex<Bus>>,
    slack: StandIn,
    /// What Slack sends down the open sockets.
    events: broadcast::Sender<String>,
}

struct Worker {
    deps: Arc<Deps>,
    _engine: fake_engine::FakeEngine,
}

fn body_of(request: &Request) -> Value {
    serde_json::from_slice(&request.body).unwrap_or_else(|_| request.form())
}

fn page(mut messages: Vec<Value>, args: &Value) -> Response {
    // Two a page: Slack never gives everything at once.
    let from: usize = args["cursor"]
        .as_str()
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let rest = messages.split_off(from.min(messages.len()));
    let next = (rest.len() > 2).then(|| (from + 2).to_string());
    let two: Vec<Value> = rest.into_iter().take(2).collect();
    Response::json(json!({ "ok": true, "messages": two,
        "response_metadata": { "next_cursor": next.unwrap_or_default() } }))
}

fn answer(said: &[Value], ws_url: &str, r: &Request) -> Response {
    let as_bot = r.header("authorization") == Some("Bearer xoxb-bot");
    let args = body_of(r);
    let after = |m: &Value| m["ts"].as_str() > args["oldest"].as_str();
    let here = |m: &&Value| m["channel"] == args["channel"];
    match r.path.trim_start_matches("/api/") {
        "apps.connections.open" => Response::json(json!({ "ok": true, "url": ws_url })),
        "auth.test" => Response::json(json!({ "ok": true, "team": "Acme", "team_id": "T1",
            "user_id": if as_bot { BOT } else { ANA } })),
        "conversations.open" => {
            Response::json(json!({ "ok": true, "channel": { "id": WITH_BOT } }))
        }
        "users.conversations" => {
            let ids: Vec<&str> = match (args["types"].as_str(), as_bot) {
                (Some("im"), true) => vec![WITH_BOT],
                (Some("im"), false) => vec![WITH_BOB],
                (Some("public_channel"), _) => vec![GENERAL],
                _ => vec![],
            };
            let found: Vec<Value> = ids.iter().map(|id| json!({ "id": id })).collect();
            Response::json(json!({ "ok": true, "channels": found }))
        }
        "conversations.info" if as_bot && args["channel"] == WITH_BOB => {
            Response::json(json!({ "ok": false, "error": "channel_not_found" }))
        }
        "conversations.info" => Response::json(json!({ "ok": true,
            "channel": { "id": args["channel"], "name": "general", "user": ANA } })),
        "conversations.history" => {
            let mut roots: Vec<Value> = said
                .iter()
                .filter(here)
                .filter(|m| m["thread_ts"].is_null() && after(m))
                .cloned()
                .collect();
            for root in &mut roots {
                let replies = said.iter().filter(|m| m["thread_ts"] == root["ts"]).count();
                if replies > 0 {
                    root["reply_count"] = json!(replies);
                    root["thread_ts"] = root["ts"].clone();
                }
            }
            roots.reverse();
            page(roots, &args)
        }
        "conversations.replies" => page(
            said.iter()
                .filter(here)
                .filter(|m| m["ts"] == args["ts"] || (m["thread_ts"] == args["ts"] && after(m)))
                .cloned()
                .collect(),
            &args,
        ),
        "users.info" => Response::json(json!({ "ok": true, "user": { "name": "somebody" } })),
        "chat.postMessage" => Response::json(json!({ "ok": true, "ts": stamp() })),
        _ => Response::json(json!({ "ok": true })),
    }
}

impl World {
    async fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_url = format!("ws://{}/socket", listener.local_addr().unwrap());
        let (events, _) = broadcast::channel::<String>(64);
        let sockets = events.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let mut events = sockets.subscribe();
                tokio::spawn(async move {
                    let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                        return;
                    };
                    let hello = json!({ "type": "hello" }).to_string();
                    let _ = ws.send(Message::Text(hello.into())).await;
                    loop {
                        tokio::select! {
                            Ok(event) = events.recv() => {
                                if ws.send(Message::Text(event.into())).await.is_err() { return; }
                            }
                            read = ws.next() => match read {
                                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                                _ => {}
                            },
                        }
                    }
                });
            }
        });
        let said: Arc<Mutex<Vec<Value>>> = Arc::default();
        let kept = said.clone();
        let slack = standin::start(move |r| answer(&kept.lock().unwrap(), &ws_url, r)).await;
        Self {
            said,
            bus: Arc::default(),
            slack,
            events,
        }
    }

    /// Somebody says something: Slack keeps it, and sends it to open sockets.
    fn say(&self, channel: &str, user: &str, text: &str, thread_ts: Option<&str>) -> String {
        let ts = stamp();
        let mut message = json!({ "type": "message", "user": user, "text": text, "ts": ts,
            "channel": channel });
        if let Some(thread_ts) = thread_ts {
            message["thread_ts"] = json!(thread_ts);
        }
        self.said.lock().unwrap().push(message.clone());
        message["channel_type"] = json!(if channel.starts_with('D') {
            "im"
        } else {
            "channel"
        });
        let _ = self.events.send(
            json!({ "type": "events_api", "envelope_id": format!("E{ts}"),
                "payload": { "team_id": "T1", "event_id": format!("Ev{ts}"), "event": message } })
            .to_string(),
        );
        ts
    }

    async fn start(&self) -> Worker {
        let shared = self.bus.clone();
        let engine = fake_engine::start(move |message| {
            if message["type"] != "invokefunction" {
                return vec![];
            }
            let function = message["function_id"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let data = message["data"].clone();
            let mut bus = shared.lock().unwrap();
            let up = !bus.missing.iter().any(|name| function.starts_with(name));
            bus.calls.push((function.clone(), data.clone()));
            let key = data["key"].as_str().unwrap_or_default().to_string();
            let result = match function.as_str() {
                _ if !up => None,
                "state::get" => Some(bus.kv.get(&key).cloned().unwrap_or(Value::Null)),
                "state::entries" => {
                    let prefix = data["prefix"].as_str().unwrap_or_default();
                    let found: Vec<Value> = bus
                        .kv
                        .iter()
                        .filter(|(key, _)| key.starts_with(prefix))
                        .map(|(key, value)| json!({ "key": key, "value": value }))
                        .collect();
                    Some(json!({ "entries": found, "total": found.len() }))
                }
                "state::set" => {
                    bus.kv.insert(key, data["value"].clone());
                    Some(Value::Null)
                }
                "state::delete" => {
                    bus.kv.remove(&key);
                    Some(Value::Null)
                }
                "control-plane::channels::pair" => {
                    Some(json!({ "paired": true, "machine_name": "Work laptop" }))
                }
                "control-plane::messages::received" => {
                    Some(json!({ "accepted": true, "thread_id": "th_1" }))
                }
                "control-plane::channels::reply" => Some(json!({ "result": "applied" })),
                "harness::send" => {
                    Some(json!({ "session_id": "s_1", "turn_id": "t_1", "accepted": true }))
                }
                _ => None,
            };
            let mut reply = json!({ "type": "invocationresult",
                "invocation_id": message["invocation_id"], "function_id": function });
            match result {
                Some(value) => reply["result"] = value,
                None => {
                    reply["error"] = json!({ "code": "function_not_found", "message": function })
                }
            }
            vec![reply]
        })
        .await;
        let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
        let cfg = WorkerConfig {
            bot_token: "xoxb-bot".into(),
            user_token: Some("xoxp-ana".into()),
            app_token: Some("xapp-a".into()),
            api_base_url: format!("{}/api", self.slack.origin),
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
        slack::ingress::apply(&deps).await;
        tokio::spawn(slack::channel::announce_until_said(deps.clone(), true));
        Worker {
            deps,
            _engine: engine,
        }
    }

    fn missing(&self, names: &[&'static str]) {
        self.bus.lock().unwrap().missing = names.to_vec();
    }

    fn clear(&self) {
        self.bus.lock().unwrap().calls.clear();
    }

    fn texts(&self, function: &str, key: &str) -> Vec<String> {
        let bus = self.bus.lock().unwrap();
        bus.calls
            .iter()
            .filter(|(name, _)| name == function)
            .map(|(_, data)| data[key].as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn reported(&self) -> Vec<String> {
        self.texts("control-plane::messages::received", "text")
    }

    fn histories(&self) -> usize {
        self.slack
            .requests()
            .iter()
            .filter(|r| r.path.ends_with("conversations.history"))
            .count()
    }

    /// A worker that is linked and hears Bob, then is turned off. Gives the
    /// thread in #general where Ana was asked something.
    async fn after_a_first_run(&self) -> String {
        let worker = self.start().await;
        until("the link", || {
            !self
                .texts("control-plane::channels::pair", "channel")
                .is_empty()
        })
        .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        self.say(WITH_BOB, BOB, "while on", None);
        let thread = self.say(GENERAL, BOB, "<@UANA> is it up?", None);
        until("the live reports", || self.reported().len() == 2).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        worker.stop().await;
        self.clear();
        thread
    }
}

impl Worker {
    async fn stop(self) {
        slack::ingress::shutdown(&self.deps).await;
    }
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

fn sorted(mut texts: Vec<String>) -> Vec<String> {
    texts.sort();
    texts
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_said_while_the_worker_was_off_is_reported_once_when_it_connects() {
    let world = World::new().await;
    let thread = world.after_a_first_run().await;
    let off_at = (thread.split('.').next().unwrap().parse::<i64>().unwrap() + 1) * 1000;

    for n in 1..=5 {
        world.say(WITH_BOB, BOB, &format!("dm {n}"), None);
    }
    world.say(GENERAL, BOB, "lunch anyone?", None);
    let asked = world.say(GENERAL, BOB, "<@UANA> can you look?", None);
    world.say(GENERAL, BOB, "new thread, more", Some(&asked));
    world.say(GENERAL, BOB, "old thread, more", Some(&thread));
    world.say(WITH_BOT, ANA, "fix the build", None);
    // An answer in the thread of an item sent before.
    let item = world.say(WITH_BOT, BOT, "Which branch?", None);
    world
        .said
        .lock()
        .unwrap()
        .retain(|m| m["ts"] != item.as_str());
    let kept = format!("channel:ts:{WITH_BOT}:{item}");
    world.bus.lock().unwrap().kv.insert(kept, json!("r_1"));
    world.say(WITH_BOT, ANA, "main", Some(&item));
    let worker = world.start().await;
    until("the reports, the turn and the answer", || {
        world.reported().len() >= 8
            && !world.texts("harness::send", "message").is_empty()
            && !world
                .texts("control-plane::channels::reply", "item_ref")
                .is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let reported = world.reported();
    let dms: Vec<&String> = reported.iter().filter(|t| t.starts_with("dm")).collect();
    assert_eq!(dms, ["dm 1", "dm 2", "dm 3", "dm 4", "dm 5"], "in order");
    assert_eq!(
        sorted(reported.clone()),
        [
            "@you can you look?",
            "dm 1",
            "dm 2",
            "dm 3",
            "dm 4",
            "dm 5",
            "new thread, more",
            "old thread, more"
        ]
    );
    assert_eq!(world.texts("harness::send", "message").len(), 1);
    assert_eq!(
        world.texts("control-plane::channels::reply", "item_ref"),
        ["r_1"]
    );
    // Nothing is missing since before it went off.
    let status = serde_json::to_value(slack::channel::status(&worker.deps).await).unwrap();
    let since = status["read_since"].as_i64();
    assert!(since.is_some_and(|since| since <= off_at), "{status}");
    worker.stop().await;

    // Nothing goes twice.
    world.clear();
    let worker = world.start().await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    world.say(WITH_BOB, BOB, "on again", None);
    until("the next message", || !world.reported().is_empty()).await;
    assert_eq!(world.reported(), ["on again"]);
    assert!(world.texts("harness::send", "message").is_empty());
    worker.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_nobody_took_is_reported_when_the_control_plane_is_back() {
    let world = World::new().await;
    world.after_a_first_run().await;

    world.say(WITH_BOB, BOB, "while off", None);
    world.missing(&["control-plane::"]);
    let worker = world.start().await;
    until("a report nobody took", || !world.reported().is_empty()).await;
    world.missing(&[]);
    world.clear();
    until("the report", || !world.reported().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(world.reported(), ["while off"]);

    // The same while the worker is on: the event is not sent twice by Slack.
    world.missing(&["control-plane::"]);
    world.say(WITH_BOB, BOB, "while the control plane restarts", None);
    until("a report nobody took", || world.reported().len() >= 2).await;
    world.missing(&[]);
    world.clear();
    until("the report", || !world.reported().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(world.reported(), ["while the control plane restarts"]);
    worker.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_control_plane_no_history_is_read() {
    let world = World::new().await;
    world.missing(&["control-plane::"]);
    let worker = world.start().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    world.say(WITH_BOT, ANA, "fix the build", None);
    until("the turn", || {
        !world.texts("harness::send", "message").is_empty()
    })
    .await;
    worker.stop().await;
    let worker = world.start().await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(world.histories(), 0);
    assert!(!world.bus.lock().unwrap().kv.contains_key("inbound:read"));
    worker.stop().await;
}
