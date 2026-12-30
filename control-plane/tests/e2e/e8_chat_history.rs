//! D-80: iii cloud's chat opens on the newest messages of a conversation and
//! goes back from there while the agent goes on, with none missing and none twice.
//!
//! The browser and the iii-cloud worker are the test's; the engine, the
//! control plane, the harness and session-manager are the branch's.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hpke::{Kem as _, Serializable as _, kem::X25519HkdfSha256};
use iii_control_plane::federation::seal::{
    CHAT_INFO, chat_frame_aad, chat_request_aad, open_auth, seal_auth,
};
use iii_sdk::{Capture, Error, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};

use crate::support::router::Reply;
use crate::support::*;

const MACHINE: &str = "0b6c2a9e-4f1d-4e8a-a3c5-7d9e1f2b4c6a";
const KEY: &str = "5d1f8a40-0c1e-4c6e-9a55-9a3b1d0f7e11";
const SESSION: &str = "session-d80";

/// A turn: what was asked, `calls` calls with their results, and the answer.
fn turn(n: usize, calls: usize) -> Vec<Value> {
    let at = |step: usize| 1_000_000 + (n * 10_000 + step) as i64;
    let agent = |step: usize, content: Value| {
        json!({ "role": "assistant", "content": content, "stop_reason": "end", "model": "m",
            "provider": "p", "timestamp": at(step) })
    };
    let text = |text: String| json!([{ "type": "text", "text": text }]);
    let asked = text(format!("Ask {n}"));
    let mut messages = vec![json!({ "role": "user", "content": asked, "timestamp": at(0) })];
    for i in 0..calls {
        let id = format!("k{n}-{i}");
        messages.push(agent(
            2 * i + 1,
            json!([{ "type": "function_call", "id": id, "function_id": "shell::exec", "arguments": {} }]),
        ));
        messages.push(json!({ "role": "function_result", "function_call_id": id,
            "function_id": "shell::exec", "is_error": i % 4 == 0, "details": null,
            "content": [], "timestamp": at(2 * i + 2) }));
    }
    messages.push(agent(2 * calls + 1, text(format!("Answer {n}"))));
    messages
}

async fn append(iii: &IIIClient, messages: Vec<Value>) {
    let request = json!({ "session_id": SESSION, "messages": messages });
    ok(iii, "session::append-many", request).await;
}

/// The ids of the person's and the agent's messages, as the session has them.
async fn stored(iii: &IIIClient) -> Vec<String> {
    let mut ids = Vec::new();
    let mut request =
        json!({ "session_id": SESSION, "limit": 200, "roles": ["user", "assistant"] });
    loop {
        let page = ok(iii, "session::messages", request.clone()).await;
        let messages = page["messages"].as_array().unwrap().iter();
        ids.extend(messages.map(|m| m["entry_id"].as_str().unwrap().to_owned()));
        match page["next_cursor"].as_str() {
            Some(cursor) => request["cursor"] = json!(cursor),
            None => return ids,
        }
    }
}

struct Browser {
    cloud: Arc<IIIClient>,
    secret: String,
    public: String,
    machine: String,
    frames: Arc<Mutex<Vec<Value>>>,
    conversation: String,
}

impl Browser {
    async fn chat(&self, op: &str, fields: Value) -> String {
        let (msg, now) = (uuid::Uuid::new_v4().to_string(), now_ms());
        let mut request = json!({ "v": 1, "msg_id": msg, "machine_id": MACHINE, "key_id": KEY,
            "issued_at": now, "expires_at": now + 60_000, "op": op,
            "conversation": self.conversation });
        for (name, value) in fields.as_object().unwrap() {
            request[name] = value.clone();
        }
        let (enc, ct) = seal_auth(
            &self.secret,
            &self.public,
            &self.machine,
            request.to_string().as_bytes(),
            &chat_request_aad(&msg, MACHINE, KEY),
            CHAT_INFO,
        )
        .unwrap();
        let command = json!({ "id": format!("cmd-{msg}"), "machine_id": MACHINE, "kind": "chat",
            "payload": { "msg_id": msg, "key_id": KEY, "sealed": { "enc": enc, "ct": ct } },
            "issued_by": { "platform": "web" }, "issued_at": now, "expires_at": now + 30_000 });
        let execute = "control-plane::remote::execute";
        let answer = ok(&self.cloud, execute, json!({ "command": command })).await;
        assert_eq!(answer["status"], "completed", "{op}: {answer}");
        msg
    }

    /// The frames that answer `msg`, or with `None` the ones the watch sent.
    async fn frames(&self, msg: Option<&str>) -> Vec<Value> {
        let found = until(20, || async {
            let sealed = self.frames.lock().unwrap().clone();
            let frames: Vec<Value> = sealed
                .iter()
                .map(|f| {
                    let text = |name: &str| f[name].as_str().unwrap();
                    let aad = chat_frame_aad(text("frame_id"), MACHINE, KEY);
                    let (enc, ct) = (text("enc"), text("ct"));
                    let opened =
                        open_auth(&self.secret, &self.machine, enc, ct, &aad, CHAT_INFO).unwrap();
                    serde_json::from_slice::<Value>(&opened).unwrap()
                })
                .filter(|f| f["type"] == "messages" && f["in_reply_to"].as_str() == msg)
                .collect();
            (!frames.is_empty()).then_some(frames)
        });
        found.await.expect("the frames")
    }

    /// One page, and the frame that ends it.
    async fn read(&self, fields: Value) -> (Vec<Value>, Value) {
        let msg = self.chat("read", fields).await;
        let frames = self.frames(Some(&msg)).await;
        (messages(&frames), frames.last().unwrap().clone())
    }
}

fn messages(frames: &[Value]) -> Vec<Value> {
    let all = frames.iter().filter_map(|f| f["messages"].as_array());
    all.flatten().cloned().collect()
}

fn ids(messages: &[Value]) -> Vec<String> {
    let all = messages.iter().map(|m| m["id"].as_str().unwrap());
    all.map(str::to_owned).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_conversation_opens_at_its_end_and_is_read_back_while_it_goes_on() {
    let Some(mut stack) = Stack::start("e8", Parts::all()).await else {
        return;
    };
    let router_client = connect(&stack.url, "e2e-router").await;
    let router = router::Router::start(&router_client);
    let caller = stack.start_control_plane().await;

    // The iii-cloud worker: the one whose keys and commands this machine takes.
    let cloud = connect(&stack.url, "iii-cloud").await;
    cloud.register_function(
        "iii-cloud::machine::status",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "state": "linked", "machine_id": "cloud-1" }))
        }),
    );
    let frames: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = frames.clone();
    cloud.register_function(
        "iii-cloud::on-chat-frames",
        RegisterFunction::new(move |event: Value| {
            let sent = event["input"]["frames"].as_array().cloned();
            sink.lock().unwrap().extend(sent.unwrap_or_default());
            Ok::<_, Error>(json!({}))
        }),
    );
    cloud.observe(
        Source::function("control-plane::on-chat-frames").capture([Capture::Input]),
        "iii-cloud::on-chat-frames",
    );

    // A shared project, and an agent of it that has said and done a lot.
    let folders = [stack.root.join("data/work")];
    let project = json!({ "name": "Shop", "color": "blue", "folders": folders });
    let project = ok(&caller, "harness::projects::create", project).await["project"]["id"].clone();
    let project = project.as_str().unwrap();
    router.script("a", vec![Reply::text("done").into()]);
    send(&caller, SESSION, "a", Some(project), &[]).await;
    wait_turn_done(&caller, SESSION, 60).await;
    for n in 0..60 {
        append(&caller, turn(n, if n == 40 { 300 } else { n % 5 })).await;
    }
    let share = json!({ "sharing": true, "projects": { project: true }, "chat": true,
        "accept_work": { "enabled": true, "kinds": ["agent.session"] } });
    ok(&caller, "control-plane::federation::set", share).await;
    let (secret, public) = X25519HkdfSha256::gen_keypair();
    let (secret, public) = (B64.encode(secret.to_bytes()), B64.encode(public.to_bytes()));
    let keys = json!({ "keys": [{ "id": KEY, "public_key": public, "label": "Browser" }] });
    let taken = until(20, || async {
        let taken = call(&cloud, "control-plane::federation::chat_keys", keys.clone()).await;
        taken.ok()
    });
    taken.await.expect("the keys of the browser");
    let machine = ok(&caller, "control-plane::federation::get", json!({})).await;
    let browser = Browser {
        cloud,
        secret,
        public,
        machine: machine["public_key"].as_str().unwrap().to_owned(),
        frames,
        conversation: session_activity(SESSION),
    };
    wait_activity(&caller, &browser.conversation, 30).await;

    let before = stored(&caller).await;
    assert!(before.len() > 500, "{}", before.len());
    let (mut read, end) = browser.read(json!({ "limit": 50 })).await;
    assert_eq!(read.len(), 50);
    let after = json!({ "after": end["cursor"] });
    browser.chat("watch", after).await;

    // The agent goes on while the person goes up.
    let writing = Arc::new(AtomicBool::new(true));
    let (on, iii) = (writing.clone(), caller.clone());
    let agent = tokio::spawn(async move {
        let mut n = 100;
        while on.load(Ordering::SeqCst) {
            append(&iii, turn(n, n % 3)).await;
            n += 1;
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    });
    let mut earlier = end["earlier"].clone();
    let mut pages = 1;
    while earlier.is_string() {
        let (page, end) = browser
            .read(json!({ "limit": 50, "before": earlier }))
            .await;
        assert!(page.len() <= 50 && end.get("cursor").is_none(), "{end}");
        read.splice(0..0, page);
        earlier = end["earlier"].clone();
        pages += 1;
    }
    writing.store(false, Ordering::SeqCst);
    agent.await.unwrap();
    assert_eq!(earlier, Value::Null);
    let all = stored(&caller).await;
    assert_eq!(ids(&read), before, "what was there, in order, each once");
    assert_eq!(pages, before.len().div_ceil(50));
    assert!(all.len() > before.len(), "it went on");

    // And what came meanwhile is with the watch. A message whose function runs may come again.
    let live = until(30, || async {
        let live = messages(&browser.frames(None).await);
        let last: BTreeMap<String, Value> = live
            .into_iter()
            .map(|m| (m["id"].as_str().unwrap().to_owned(), m))
            .collect();
        let rest = &all[before.len()..];
        (rest.iter().all(|id| last.contains_key(id))).then_some(last)
    })
    .await
    .expect("what was said meanwhile");
    assert_eq!(live.len(), all.len() - before.len(), "nothing of before");

    // Which calls failed is said on both sides of every cut.
    let failed = |message: &Value| message["failed"] == json!([0]);
    let calls: Vec<&Value> = read.iter().filter(|m| m["calls"].is_array()).collect();
    assert_eq!(
        calls.len(),
        300 + (0..60).filter(|n| *n != 40).map(|n| n % 5).sum::<usize>()
    );
    assert_eq!(
        calls.iter().filter(|m| failed(m)).count(),
        75 + (0..60).filter(|n| *n != 40 && n % 5 > 0).count(),
        "each fourth call failed"
    );
}
