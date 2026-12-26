//! A turn's replies in the thread, driven the way the engine drives them: a fake
//! engine delivers session-manager's events to the registered observer targets,
//! and a local stand-in for Slack shows what reached the thread.

#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;
mod support;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::{RwLock, mpsc};
use tokio::time::timeout;

use slack::WorkerConfig;
use slack::config::ModelRef;
use slack::deps::Deps;
use slack::functions::bindings::{
    ON_MESSAGE_ADDED_ID, ON_MESSAGE_UPDATED_ID, ON_TURN_COMPLETED_ID,
};
use support::standin::{self, Response, fetch};

type Event = (&'static str, Value);

fn now_ms() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_millis() as i64
}

fn added(entry_id: &str, text: &str) -> Event {
    let content = json!([{ "type": "text", "text": text }]);
    let message = json!({ "role": "assistant", "content": content, "timestamp": now_ms() });
    let event = json!({ "session_id": "s1", "entry_id": entry_id, "message": message });
    (ON_MESSAGE_ADDED_ID, event)
}

fn updated(entry_id: &str, text: &str, revision: u64) -> Event {
    let (_, mut event) = added(entry_id, text);
    event["revision"] = json!(revision);
    (ON_MESSAGE_UPDATED_ID, event)
}

/// `event` about a message written at `ms`.
fn written_at(ms: i64, (function_id, mut event): Event) -> Event {
    event["message"]["timestamp"] = json!(ms);
    (function_id, event)
}

fn started_at(ms: i64) -> Event {
    let event = json!({ "session_id": "s1", "turn_id": "t1", "timestamp": ms, "depth": 0 });
    ("slack::on-turn-started", event)
}

fn completed() -> Event {
    let event = json!({ "session_id": "s1", "turn_id": "t1", "status": "completed" });
    (ON_TURN_COMPLETED_ID, event)
}

/// A turn that ended without reply text.
fn silent() -> Event {
    let (function_id, mut event) = completed();
    event["result"] = json!("");
    (function_id, event)
}

/// The `n`th event as the engine hands it to an observer target.
fn delivery(n: usize, (function_id, event): Event) -> Value {
    json!({
        "type": "invokefunction",
        "invocation_id": format!("00000000-0000-0000-0000-{n:012}"),
        "function_id": function_id,
        "data": {
            "observer_id": "o", "activation_id": "a", "function_id": "session::on-message",
            "invocation_id": "i", "status": "success", "started_at_ms": 1, "duration_ms": 0.0,
            "output": event,
        },
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Workspace {
    Streams,
    /// `chat.startStream` is refused.
    NoStreams,
    /// The first `chat.appendStream` is refused.
    LosesFirstAppend,
}

/// Deliver `events` one after the other; what Slack was asked, as
/// `(method, message ts, text)`.
async fn thread(workspace: Workspace, events: Vec<Event>) -> Vec<(String, String, String)> {
    run(workspace, events).await.0
}

/// `thread`, and what the harness was sent.
async fn run(
    workspace: Workspace,
    events: Vec<Event>,
) -> (Vec<(String, String, String)>, Vec<Value>) {
    let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sends = asked.clone();
    let (messages, appends) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let slack = standin::start(move |request| {
        let refused = Response::json(json!({ "ok": false, "error": "ratelimited" }));
        let method = request.path.rsplit('.').next().unwrap();
        match method {
            "startStream" if workspace == Workspace::NoStreams => return refused,
            "appendStream"
                if appends.fetch_add(1, Ordering::SeqCst) == 0
                    && workspace == Workspace::LosesFirstAppend =>
            {
                return refused;
            }
            "startStream" | "postMessage" => {
                messages.fetch_add(1, Ordering::SeqCst);
            }
            _ => {}
        }
        let ts = format!("ts{}", messages.load(Ordering::SeqCst));
        Response::json(json!({ "ok": true, "ts": ts }))
    })
    .await;

    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut events: VecDeque<Event> = events.into();
    let mut delivered = 0;
    let mut next = move || {
        delivered += 1;
        events.pop_front().map(|event| delivery(delivered, event))
    };
    let engine = fake_engine::start(move |message| match message["type"].as_str() {
        // The last of the observer targets this test calls.
        Some("registerfunction") if message["id"] == ON_TURN_COMPLETED_ID => {
            next().into_iter().collect()
        }
        // The session's thread, from `state::get`; nothing for any other call.
        Some("invokefunction") => vec![json!({
            "type": "invocationresult",
            "invocation_id": message["invocation_id"],
            "function_id": message["function_id"],
            "result": match message["function_id"].as_str() {
                Some("state::get") => json!({ "team": "T1", "channel": "D1", "thread_ts": "1.0" }),
                Some("harness::send") => {
                    sends.lock().unwrap().push(message["data"].clone());
                    json!({ "session_id": "s1", "turn_id": "t2", "accepted": true })
                }
                _ => Value::Null,
            },
        })],
        Some("invocationresult") => {
            let event = next();
            if event.is_none() {
                tx.send(message).unwrap();
            }
            event.into_iter().collect()
        }
        _ => vec![],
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
        ..WorkerConfig::default()
    };
    let deps = Arc::new(Deps::with_secret_fetch(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(cfg))),
        fetch(Arc::default()),
    ));
    slack::functions::bindings::register(&iii, &deps);
    let last = timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("every event is answered")
        .unwrap();
    iii.shutdown_async().await;
    assert!(last.get("error").is_none_or(Value::is_null), "{last}");

    let said = slack
        .requests()
        .iter()
        .filter_map(|request| {
            let method = request.path.strip_prefix("/api/chat.")?;
            let sent: Value = serde_json::from_slice(&request.body).unwrap();
            let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
            let ts = text(&sent["message_ts"]) + &text(&sent["ts"]);
            let said = text(&sent["chunks"][0]["text"]) + &text(&sent["markdown_text"]);
            Some((method.to_string(), ts, said))
        })
        .collect();
    let asked = asked.lock().unwrap().clone();
    (said, asked)
}

fn calls(sent: &[(String, String, String)]) -> Vec<(&str, &str, &str)> {
    sent.iter()
        .map(|(method, ts, text)| (method.as_str(), ts.as_str(), text.as_str()))
        .collect()
}

/// The prose before a function call and the reply after it are two entries, and
/// each one's revisions count from its own start.
#[tokio::test]
async fn each_piece_of_prose_in_a_turn_is_a_message_of_its_own() {
    let sent = thread(
        Workspace::Streams,
        vec![
            updated("e1", "Looking", 1),
            updated("e1", "Looking it up.", 7),
            updated("e2", "Found it.", 1),
            completed(),
        ],
    )
    .await;
    assert_eq!(
        calls(&sent),
        [
            ("startStream", "", ""),
            ("appendStream", "ts1", "Looking"),
            ("appendStream", "ts1", " it up."),
            ("stopStream", "ts1", ""),
            ("startStream", "", ""),
            ("appendStream", "ts2", "Found it."),
            ("stopStream", "ts2", ""),
        ]
    );
}

#[tokio::test]
async fn without_streaming_a_later_piece_overwrites_no_earlier_one() {
    let sent = thread(
        Workspace::NoStreams,
        vec![
            updated("e1", "Looking", 1),
            updated("e2", "Found", 1),
            // Late, out of order: it edits its own message.
            updated("e1", "Looking it up.", 2),
            updated("e2", "Found it.", 2),
            completed(),
        ],
    )
    .await;
    assert_eq!(
        calls(&sent),
        [
            ("startStream", "", ""),
            ("postMessage", "", "Looking"),
            ("startStream", "", ""),
            ("postMessage", "", "Found"),
            ("update", "ts1", "Looking it up."),
            ("update", "ts2", "Found it."),
        ]
    );
}

#[tokio::test]
async fn words_that_come_after_the_next_entry_are_neither_lost_nor_repeated() {
    let sent = thread(
        Workspace::Streams,
        vec![
            updated("e1", "Looking", 1),
            added("e2", "Found it."),
            updated("e1", "Looking it up.", 2),
            updated("e1", "Looking it up.", 2),
            added("e1", "Look"),
            completed(),
        ],
    )
    .await;
    assert_eq!(
        calls(&sent),
        [
            ("startStream", "", ""),
            ("appendStream", "ts1", "Looking"),
            ("stopStream", "ts1", ""),
            ("startStream", "", ""),
            ("appendStream", "ts2", "Found it."),
            ("stopStream", "ts2", ""),
            ("startStream", "", ""),
            ("appendStream", "ts3", " it up."),
            ("stopStream", "ts3", ""),
        ]
    );
}

/// A change of session-manager's storage replays every entry of every session.
#[tokio::test]
async fn a_replay_of_an_idle_session_posts_nothing() {
    let sent = thread(
        Workspace::Streams,
        vec![
            written_at(1_000, added("e1", "An old reply.")),
            written_at(2_000, updated("e2", "Another one.", 4)),
            completed(),
        ],
    )
    .await;
    assert!(sent.is_empty(), "{sent:?}");
}

#[tokio::test]
async fn a_reply_of_an_earlier_turn_neither_returns_nor_splits_the_running_one() {
    let sent = thread(
        Workspace::Streams,
        vec![
            started_at(10_000),
            written_at(10_500, updated("e2", "Looking", 1)),
            // Replayed, or rewritten now: the time it was written stays.
            written_at(9_000, updated("e1", "An old reply.", 8)),
            // The turn's first step ran again.
            started_at(12_000),
            written_at(11_000, updated("e3", "Found it.", 1)),
            completed(),
        ],
    )
    .await;
    assert_eq!(
        calls(&sent),
        [
            ("startStream", "", ""),
            ("appendStream", "ts1", "Looking"),
            ("stopStream", "ts1", ""),
            ("startStream", "", ""),
            ("appendStream", "ts2", "Found it."),
            ("stopStream", "ts2", ""),
        ]
    );
}

#[tokio::test]
async fn a_refused_first_append_goes_on_in_the_message_it_opened() {
    let sent = thread(
        Workspace::LosesFirstAppend,
        vec![
            updated("e1", "Looking", 1),
            updated("e1", "Looking it up.", 2),
            completed(),
        ],
    )
    .await;
    assert_eq!(
        calls(&sent),
        [
            ("startStream", "", ""),
            ("appendStream", "ts1", "Looking"),
            ("appendStream", "ts1", "Looking it up."),
            ("stopStream", "ts1", ""),
        ]
    );
}

#[tokio::test]
async fn blank_prose_opens_no_message() {
    let sent = thread(
        Workspace::Streams,
        vec![updated("e1", "\n\n", 1), completed()],
    )
    .await;
    assert!(sent.is_empty(), "{sent:?}");
}

/// The model called a function and stopped: the person would read nothing.
#[tokio::test]
async fn a_turn_without_a_reply_is_asked_for_it_once() {
    let events = vec![updated("e1", "Looking it up.", 1), silent()];
    let (said, asked) = run(Workspace::Streams, events).await;
    assert_eq!(said.last().unwrap().0, "stopStream", "{said:?}");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["session_id"], "s1");
    assert_eq!(asked[0]["idempotency_key"], "slack-reply-t1");
    assert!(asked[0]["options"]["functions"]["allow"].is_array());

    // Silent again: the person is told, and nothing is asked anymore.
    let (said, asked) = run(Workspace::Streams, vec![silent(), silent()]).await;
    assert_eq!((said.len(), asked.len()), (1, 1), "{said:?}");
    assert_eq!(said[0].0, "postMessage");

    // A reply in between: the next silent turn is asked again.
    let mut answered = completed();
    answered.1["result"] = json!("Found it.");
    let (said, asked) = run(Workspace::Streams, vec![silent(), answered, silent()]).await;
    assert_eq!((said.len(), asked.len()), (0, 2), "{said:?}");
}

#[tokio::test]
async fn a_turn_that_replied_or_goes_on_is_asked_for_nothing() {
    let mut observing = silent();
    observing.1["terminal"] = json!(false);
    let mut stopped = silent();
    stopped.1["status"] = json!("cancelled");
    let (said, asked) = run(Workspace::Streams, vec![completed(), observing, stopped]).await;
    assert!(asked.is_empty());
    assert_eq!(said.len(), 1, "only the stopped turn is reported: {said:?}");
}
