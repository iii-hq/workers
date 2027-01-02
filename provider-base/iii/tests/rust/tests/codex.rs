//! OpenAI's Codex in Rust and in iii side by side: each on an engine of its own, with the same calls, the same sign-in in a
//! made-up vault and the same made-up backend, and the same asked of both: what the backend gets, what the caller hears, and
//! what the router is told.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use iii_sdk::protocol::ChannelItem;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction, errors::Error, register_worker};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[path = "../../../../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;
use engine_fixture::*;

/// As base64 for a URL has it.
fn base64url(all: &[u8]) -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bits = all
        .iter()
        .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1));
    let bits: Vec<u8> = bits.collect();
    let letter = |six: &[u8]| (0..6).fold(0, |n, i| n * 2 + *six.get(i).unwrap_or(&0) as usize);
    bits.chunks(6)
        .map(|six| LETTERS[letter(six)] as char)
        .collect()
}
/// The sign-in of a person, as the vault has it. `n` tells the tokens of one person apart.
fn vault(email: &str, n: u32) -> String {
    let says = json!({"exp": 4_000_000_000u64, "email": email, "n": n, "https://api.openai.com/auth": {"chatgpt_account_id": "acc-1", "chatgpt_plan_type": "pro"}});
    let token = format!("h.{}.s", base64url(says.to_string().as_bytes()));
    let credential = json!({"access_token": token, "refresh_token": "r", "id_token": null, "account_id": "acc-1", "expires_at": 4_000_000_000u64});
    json!({"version": 1, "session": {"revision": format!("r{n}"), "credential": credential, "needs_login": false, "signed_in_ms": 5}, "migration_complete": true}).to_string()
}

// ── the backend

#[derive(Clone)]
struct Reply {
    status: u16,
    body: Vec<u8>,
    /// The line breaks before all of it is there.
    cut: bool,
    /// Who is signed in from then on.
    then: Option<String>,
}
fn reply(status: u16, body: impl ToString) -> Reply {
    Reply {
        status,
        body: body.to_string().into_bytes(),
        cut: false,
        then: None,
    }
}
fn stream_of(events: &[Value]) -> Reply {
    reply(
        200,
        events
            .iter()
            .map(|e| {
                format!(
                    "event: {}\ndata: {e}\n\n",
                    e["type"].as_str().unwrap_or("x")
                )
            })
            .collect::<String>(),
    )
}
#[derive(Default)]
struct World {
    replies: Mutex<VecDeque<Reply>>,
    asked: Mutex<Vec<Value>>,
    told: Mutex<Vec<Value>>,
    vault: Mutex<String>,
}
async fn serve(mut tcp: TcpStream, world: Arc<World>) {
    let (mut all, mut chunk) = (vec![], vec![0u8; 65536]);
    loop {
        let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") else {
            match tcp.read(&mut chunk).await {
                Ok(n) if n > 0 => all.extend_from_slice(&chunk[..n]),
                _ => return,
            }
            continue;
        };
        let head = String::from_utf8_lossy(&all[..end]).to_string();
        let mut headers: Vec<(String, String)> = head
            .lines()
            .skip(1)
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.to_ascii_lowercase(), v.trim().to_string()))
            .collect();
        let size: usize = headers
            .iter()
            .find(|(n, _)| n == "content-length")
            .map_or(0, |(_, v)| v.parse().unwrap());
        while all.len() < end + 4 + size {
            match tcp.read(&mut chunk).await {
                Ok(n) if n > 0 => all.extend_from_slice(&chunk[..n]),
                _ => return,
            }
        }
        let body: Vec<u8> = all.drain(..end + 4 + size).skip(end + 4).collect();
        headers.retain(|(n, _)| {
            ![
                "host",
                "content-length",
                "connection",
                "accept-encoding",
                "user-agent",
                // Only ours are in the trace.
                "traceparent",
            ]
            .contains(&&n[..])
                && (size > 0 || !["content-type", "accept"].contains(&&n[..]))
        });
        headers.sort();
        let body: Value =
            serde_json::from_slice(&body).unwrap_or(json!(String::from_utf8_lossy(&body)));
        world
            .asked
            .lock()
            .unwrap()
            .push(json!({"line": head.lines().next(), "headers": headers, "body": body}));
        let r = world
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(reply(404, "nothing here"));
        if let Some(v) = r.then {
            *world.vault.lock().unwrap() = v
        }
        let size = r.body.len() + if r.cut { 9 } else { 0 };
        let head = format!(
            "HTTP/1.1 {} {}\r\ncontent-length: {size}\r\n\r\n",
            r.status,
            match r.status {
                413 => "Payload Too Large",
                500 => "Internal Server Error",
                _ => "X",
            }
        );
        if tcp
            .write_all(&[head.as_bytes(), &r.body].concat())
            .await
            .is_err()
            || r.cut
        {
            return;
        }
    }
}

// ── one side

struct Side {
    iii: IIIClient,
    world: Arc<World>,
}
impl Side {
    async fn new(engine: &str) -> Side {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/backend-api/codex/responses",
            listener.local_addr().unwrap()
        );
        let world = Arc::new(World::default());
        *world.vault.lock().unwrap() = vault("ana@studio.example", 1);
        let w = world.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(serve(tcp, w.clone()));
            }
        });
        let iii = register_worker(engine, test_init_options());
        let answers = |name: &str, f: Arc<dyn Fn(Value) -> Value + Send + Sync>| {
            iii.register_function(
                name,
                RegisterFunction::new_async(move |v: Value| {
                    let a = f(v);
                    async move { Ok::<Value, Error>(a) }
                }),
            );
        };
        answers("state::get", Arc::new(|_| json!("token-1")));
        answers("state::set", Arc::new(|_| Value::Null));
        answers("router::ready", Arc::new(|_| Value::Null));
        answers("router::models::get", Arc::new(|_| json!({"model": null})));
        answers(
            "router::provider::resolve",
            Arc::new(move |_| json!({"configured": true, "source": "none", "api_url": url})),
        );
        let w = world.clone();
        answers(
            "secrets::resolve",
            Arc::new(move |_| json!({"value": *w.vault.lock().unwrap()})),
        );
        let w = world.clone();
        answers(
            "secrets::compare-and-set",
            Arc::new(move |v| {
                let mut kept = w.vault.lock().unwrap();
                let swapped = v["expected"] == json!(*kept);
                if swapped {
                    *kept = v["value"].as_str().unwrap().into()
                }
                json!({"swapped": swapped})
            }),
        );
        for name in ["router::provider::register", "router::models::reconcile"] {
            let w = world.clone();
            answers(
                name,
                Arc::new(move |mut v| {
                    v.as_object_mut().unwrap().remove("_caller_worker_id");
                    let count = v["models"].as_array().map_or(0, |m| m.len());
                    w.told
                        .lock()
                        .unwrap()
                        .push(json!({"function": name, "payload": v}));
                    json!({"ok": true, "registration_token": "token-1", "count": count})
                }),
            );
        }
        Side { iii, world }
    }
    async fn call(&self, name: &str, payload: Value) -> Value {
        let request = CallRequest {
            function_id: format!("provider::openai-codex::{name}"),
            payload,
            action: None,
            timeout_ms: Some(20_000),
        };
        match self.iii.call(request).await {
            Ok(v) => json!({"ok": v}),
            Err(Error::Remote { code, message, .. }) => {
                json!({"code": code, "message": message.replace("handler error: ", "")})
            }
            Err(e) => json!({"code": "?", "message": e.to_string()}),
        }
    }
    async fn stream(&self, mut payload: Value) -> Value {
        let pipe = self.iii.pipe().await.unwrap();
        payload["writer_ref"] = serde_json::to_value(&pipe.output).unwrap();
        let frames = tokio::spawn(async move {
            let (mut items, mut all) = (pipe.input.frames(), vec![]);
            while let Some(Ok(item)) = items.next().await {
                if let ChannelItem::Text(t) = item {
                    let mut f: Value = serde_json::from_str(&t).unwrap();
                    for part in ["partial", "message", "error"] {
                        if let Some(m) = f.get_mut(part) {
                            m.as_object_mut().unwrap().remove("timestamp");
                        }
                    }
                    all.push(f);
                }
            }
            all.retain(|f| f["type"] != "ping");
            all
        });
        let answer = self.call("stream", payload).await;
        // What the Rust worker can not read leaves the line open.
        if answer.get("ok").is_none() {
            frames.abort();
            return json!({"answer": answer});
        }
        let frames = tokio::time::timeout(Duration::from_secs(5), frames)
            .await
            .expect("the frames end")
            .unwrap();
        json!({"answer": answer, "frames": frames})
    }
}

/// What is meant to be another here than there, in one way.
fn in_one_way(v: &mut Value) {
    match v {
        Value::Object(o) => {
            // Ours says for which worker it asks.
            o.remove("for_worker");
            // That arguments can be left out is said, as it is to OpenAI.
            if o.get("type") == Some(&json!("function")) {
                o.remove("strict");
            }
            // A usage is told when it comes, and not only at the end.
            if let Some(Value::Array(f)) = o.get_mut("frames") {
                f.retain(|f| f["type"] != "usage");
            }
            // What has just begun is not in what there is so far. A call is, from its start on.
            if let Some(Value::Array(c)) = o.get_mut("partial").and_then(|p| p.get_mut("content")) {
                c.retain(|b| {
                    b["type"] != "function_call"
                        && (b["text"] != "" || b.get("signature").is_some())
                });
            }
            // A call ends when all of it is there, and not with the whole answer.
            if let Some(Value::Object(m)) = o.get_mut("partial") {
                m.remove("stop_reason");
                m.remove("usage");
            }
            // What the caller should know is told with a failure too.
            if let Some(Value::Object(m)) = o.get_mut("error") {
                m.remove("warnings");
            }
            if let Some(Value::Array(w)) = o.get_mut("warnings") {
                for w in w {
                    *w = json!(
                        w.as_str()
                            .unwrap()
                            .replace("reasoning effort", "reasoning_effort")
                    );
                }
            }
            // It is JSON, in another order.
            if let Some(s) = o.get("signature").and_then(|s| s.as_str()) {
                let parsed = serde_json::from_str(s).unwrap();
                o.insert("signature".into(), parsed);
            }
            // How the look at the list went is told only here.
            o.remove("discovery");
            if let Some(Value::String(m)) = o.get_mut("error_message") {
                *m = m
                    .replace("openai http", "openai-codex http")
                    .replace(" <unknown status code>", "");
                if m.starts_with("stream read failed") {
                    *m = "stream read failed".into()
                }
            }
            o.values_mut().for_each(in_one_way);
        }
        Value::Array(l) => l.iter_mut().for_each(in_one_way),
        _ => {}
    }
}
fn differ(at: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for n in x
                .keys()
                .chain(y.keys())
                .collect::<std::collections::BTreeSet<_>>()
            {
                differ(
                    &format!("{at}.{n}"),
                    x.get(n).unwrap_or(&Value::Null),
                    y.get(n).unwrap_or(&Value::Null),
                    out,
                );
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .for_each(|(i, (x, y))| differ(&format!("{at}[{i}]"), x, y, out)),
        _ if a == b => {}
        _ => {
            let short = |v: &Value| v.to_string().chars().take(300).collect::<String>();
            out.push(format!(
                "{at}\n    rust {}\n    ours {}",
                short(a),
                short(b)
            ));
        }
    }
}

struct Both {
    _engines: (Engine, Engine),
    rust: Side,
    ours: Side,
    compared: usize,
    wrong: Vec<String>,
}
impl Both {
    async fn start() -> Option<Both> {
        // Nobody else's sign-in is looked at, and both keep their files there.
        let home = std::env::temp_dir().join(format!("codex-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&home).unwrap();
        // SAFETY: each of these tests is the only one in its process.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("III_COMPOSE_DIR", &home);
            for name in ["CODEX_HOME", "XDG_DATA_HOME", "III_CODEX_ACCOUNTS_DIR"] {
                std::env::remove_var(name);
            }
        }
        let engines = (spawn_bare_engine().await?, spawn_bare_engine().await?);
        let (rust, ours) = (
            Side::new(&engines.0.url).await,
            Side::new(&engines.1.url).await,
        );
        let mut both = Both {
            _engines: engines,
            rust,
            ours,
            compared: 0,
            wrong: vec![],
        };
        both.set(&[models()]);
        real_openai_codex::register::register_provider_and_accounts(register_worker(
            &both._engines.0.url,
            test_init_options(),
        ))
        .await
        .unwrap();
        provider_shim::register::start_all(
            &register_worker(&both._engines.1.url, test_init_options()),
            "provider-openai-codex",
        );
        for _ in 0..200 {
            if [&both.rust, &both.ours]
                .iter()
                .all(|s| s.world.told.lock().unwrap().len() > 1)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        both.compare("joining", Value::Null, Value::Null);
        Some(both)
    }
    fn set(&self, replies: &[Reply]) {
        for s in [&self.rust, &self.ours] {
            *s.world.replies.lock().unwrap() = replies.iter().cloned().collect();
            s.world.asked.lock().unwrap().clear();
            s.world.told.lock().unwrap().clear();
        }
    }
    fn compare(&mut self, what: &str, a: Value, b: Value) {
        let seen = |s: &Side, answer: Value| {
            let mut all = json!({"answer": answer, "asked": *s.world.asked.lock().unwrap(), "told": *s.world.told.lock().unwrap(), "left": s.world.replies.lock().unwrap().len()});
            in_one_way(&mut all);
            all
        };
        self.compared += 1;
        differ(
            what,
            &seen(&self.rust, a),
            &seen(&self.ours, b),
            &mut self.wrong,
        );
    }
    async fn ask(&mut self, what: &str, name: &str, payload: Value, replies: &[Reply]) -> Value {
        self.set(replies);
        let (a, b) = tokio::join!(
            self.rust.call(name, payload.clone()),
            self.ours.call(name, payload)
        );
        self.compare(what, a, b.clone());
        b
    }
    async fn stream(&mut self, what: &str, payload: Value, replies: &[Reply]) -> Value {
        self.set(replies);
        let (a, b) = tokio::join!(self.rust.stream(payload.clone()), self.ours.stream(payload));
        self.compare(what, a, b.clone());
        b
    }
    fn end(self) {
        println!("{} calls compared", self.compared);
        assert!(
            self.wrong.is_empty(),
            "{} differ\n{}",
            self.wrong.len(),
            self.wrong.join("\n")
        );
    }
}

fn models() -> Reply {
    let rows = json!([
        {"slug": "gpt-6-sol", "display_name": "GPT-6 Sol", "visibility": "list", "priority": 2, "context_window": 272000, "max_context_window": 872000, "supported_reasoning_levels": [{"effort": "none"}, {"effort": "low", "description": "Less"}, {"effort": "xhigh"}, {"effort": "ultra"}], "input_modalities": ["text", "image"], "service_tiers": [{"id": "priority", "name": "Fast", "description": "2x"}]},
        {"slug": "gpt-5.5", "display_name": "GPT-5.5", "visibility": "list", "priority": 1, "max_output_tokens": 1000},
        {"slug": "gpt-5.5", "display_name": "Again", "visibility": "list", "priority": 3},
        {"slug": "hidden", "display_name": "Hidden", "visibility": "hide"}
    ]);
    reply(200, json!({"models": rows}))
}
fn said(text: &str) -> Value {
    json!({"role": "user", "content": [{"type": "text", "text": text}], "timestamp": 1})
}
fn by_model(content: Value) -> Value {
    json!({"role": "assistant", "content": content, "stop_reason": "end", "model": "codex/gpt-6-sol", "provider": "openai-codex", "timestamp": 2})
}
fn calls(id: &str) -> Value {
    json!({"type": "function_call", "id": id, "function_id": "shell::exec", "arguments": {"cmd": "ls"}})
}
fn gave(id: &str, content: Value, details: Value) -> Value {
    json!({"role": "function_result", "function_call_id": id, "function_id": "shell::exec", "content": content, "details": details, "is_error": false, "timestamp": 3})
}
fn sealed(blob: &str) -> Value {
    json!({"type": "thinking", "text": "", "signature": json!({"type": "reasoning", "model": "gpt-6-sol", "id": "r1", "summary": [{"type": "summary_text", "text": "s"}], "encrypted_content": blob}).to_string()})
}
fn completed() -> Value {
    json!({"type": "response.completed", "response": {"usage": {"input_tokens": 20, "input_tokens_details": {"cached_tokens": 8, "cache_write_tokens": 2}, "output_tokens": 5, "output_tokens_details": {"reasoning_tokens": 3}}}})
}
fn hi() -> Reply {
    stream_of(&[
        json!({"type": "response.output_text.delta", "delta": "Hi"}),
        completed(),
    ])
}
fn known(id: &str) -> Value {
    json!({"id": id, "provider": "openai-codex", "context_window": 1000, "max_output_tokens": 1000, "supports_thinking": true, "reasoning_efforts": [{"effort": "low"}, {"effort": "high"}], "speeds": [{"speed": "fast"}]})
}

#[tokio::test(flavor = "multi_thread")]
async fn asks_the_same() {
    let Some(mut both) = Both::start().await else {
        return;
    };
    let picture = json!({"type": "image", "mime": "image/png", "data": "iVBORw0KGgo="});
    let text = |t: &str| json!({"type": "text", "text": t});
    let tool =
        json!({"name": "shell::exec", "description": "Runs it", "parameters": {"type": "object"}});
    for (what, messages) in [
        ("a word", json!([said("hi")])),
        (
            "a picture",
            json!([{"role": "user", "content": [text("see"), picture], "timestamp": 1}, {"role": "user", "content": [picture], "timestamp": 1}, {"role": "user", "content": [], "timestamp": 1}]),
        ),
        (
            "calls",
            json!([
                said("go"),
                by_model(json!([
                    sealed("one"),
                    text("I look."),
                    sealed("two"),
                    calls("a"),
                    calls("b")
                ])),
                said("and?"),
                gave("a", json!([text("x"), picture]), json!({})),
                gave(
                    "b",
                    json!([text("no")]),
                    json!({"status": "denied", "why": "x"})
                ),
                by_model(json!([text("a"), text("b")]))
            ]),
        ),
        (
            "no result",
            json!([by_model(json!([calls("a")])), said("go")]),
        ),
        (
            "only thoughts",
            json!([
                said("go"),
                by_model(json!([sealed("one")])),
                by_model(
                    json!([{"type": "thinking", "text": "hm", "signature": "of another"}, text("x")])
                ),
                said("on")
            ]),
        ),
        (
            "text between",
            json!([
                said("go"),
                by_model(json!([
                    sealed("one"),
                    calls("a"),
                    sealed("two"),
                    text("y"),
                    sealed("three"),
                    text(" ")
                ])),
                gave("a", json!([picture]), json!({}))
            ]),
        ),
    ] {
        for model in ["codex/gpt-6-sol", "codex/gpt-5.3-codex-spark", "gpt-5.5"] {
            both.stream(&format!("{what} to {model}"), json!({"model": model, "messages": messages, "system_prompt": "Be nice.", "tools": [tool], "session_id": "s-1", "max_output_tokens": 77}), &[hi()]).await;
        }
    }
    for (what, more) in [
        ("nothing", json!({})),
        ("no session but a key", json!({"resolution_key": "k-1"})),
        (
            "blank session",
            json!({"session_id": " ", "resolution_key": "k-2"}),
        ),
        (
            "an own cache key",
            json!({"session_id": "s", "provider_options": {"prompt_cache_key": "mine"}}),
        ),
        (
            "a shared start",
            json!({"session_id": "s", "cache_intent": {"surface_digest": "d", "retention": "short"}}),
        ),
        (
            "an own effort",
            json!({"thinking_level": "high", "provider_options": {"reasoning_effort": " low "}, "model_meta": known("codex/gpt-6-sol")}),
        ),
        (
            "an effort that is not there",
            json!({"provider_options": {"reasoning_effort": "odd"}, "model_meta": known("codex/gpt-6-sol")}),
        ),
        (
            "no effort",
            json!({"provider_options": {"reasoning_effort": 3}}),
        ),
        (
            "fast",
            json!({"provider_options": {"speed": "fast"}, "model_meta": known("codex/gpt-6-sol")}),
        ),
        (
            "fast where it is not",
            json!({"provider_options": {"speed": "fast"}}),
        ),
        ("here only", json!({"local_only": true})),
        (
            "another account",
            json!({"provider_options": {"account": "gone"}}),
        ),
        (
            "the global account",
            json!({"provider_options": {"account": "global"}}),
        ),
        (
            "a sound",
            json!({"messages": [{"role": "user", "content": [{"type": "audio", "mime": "audio/wav", "data": "AA=="}], "timestamp": 1}]}),
        ),
    ] {
        let mut call = json!({"model": "codex/gpt-6-sol", "messages": [said("hi")]});
        call.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        both.stream(what, call, &[hi()]).await;
    }
    for model in [
        "gpt-6-sol",
        "gpt-6.2-sol",
        "gpt-6.3-astra",
        "gpt-5.5",
        "gpt-5.1",
        "gpt-5",
        "gpt-5-pro",
        "o1",
        "o3",
        "gpt-5-chat-latest",
        "codex-mini",
    ] {
        for level in ["off", "minimal", "low", "medium", "high", "xhigh"] {
            both.stream(&format!("{model} at {level}"), json!({"model": format!("codex/{model}"), "messages": [said("hi")], "thinking_level": level}), &[hi()]).await;
        }
    }
    both.end()
}

#[tokio::test(flavor = "multi_thread")]
async fn hears_the_same() {
    let Some(mut both) = Both::start().await else {
        return;
    };
    let call = json!({"model": "codex/gpt-6-sol", "messages": [said("hi")]});
    let delta = |kind: &str, d: &str| json!({"type": format!("response.{kind}.delta"), "delta": d});
    let done = |item: Value| json!({"type": "response.output_item.done", "item": item});
    let begins = |id: &str| json!({"type": "response.output_item.added", "item": {"type": "function_call", "call_id": id, "name": "shell__exec"}});
    let thought = json!({"type": "reasoning", "id": "r", "encrypted_content": "blob", "summary": [{"type": "summary_text", "text": "one"}, {"type": "summary_text", "text": "two"}]});
    let all_at_once = done(
        json!({"type": "function_call", "call_id": "b", "name": "shell__exec", "arguments": "{\"cmd\":\"pwd\"}"}),
    );
    for (what, events) in [
        (
            "thoughts, texts and calls",
            vec![
                delta("reasoning_summary_text", "on"),
                done(thought.clone()),
                delta("output_text", "Hel"),
                delta("output_text", "lo"),
                done(
                    json!({"type": "message", "content": [{"type": "output_text", "text": "Hello"}]}),
                ),
                delta("output_text", "More"),
                begins("a"),
                delta("function_call_arguments", "{\"cmd\":"),
                delta("function_call_arguments", "\"ls\"}"),
                done(
                    json!({"type": "function_call", "call_id": "a", "arguments": "{\"cmd\":\"ls\"}"}),
                ),
                begins("b"),
                all_at_once,
                completed(),
            ],
        ),
        (
            "sealed without a summary",
            vec![
                done(json!({"type": "reasoning", "encrypted_content": "blob", "summary": []})),
                delta("output_text", "x"),
                completed(),
            ],
        ),
        (
            "nothing but sealed",
            vec![
                done(json!({"type": "reasoning", "encrypted_content": "blob"})),
                completed(),
            ],
        ),
        (
            "a thought that is not sealed",
            vec![
                delta("reasoning_text", "hm"),
                done(json!({"type": "reasoning"})),
                delta("output_text", "x"),
                completed(),
            ],
        ),
        (
            "a call without an end",
            vec![
                begins("a"),
                delta("function_call_arguments", "{\"cmd\":\"l"),
            ],
        ),
        ("nothing", vec![]),
        (
            "no usage",
            vec![
                delta("output_text", "x"),
                json!({"type": "response.completed", "response": {}}),
            ],
        ),
        (
            "it fails",
            vec![
                delta("output_text", "x"),
                json!({"type": "response.failed", "response": {"error": {"code": "server_error", "message": "broke"}}}),
            ],
        ),
        (
            "it fails at the top",
            vec![
                json!({"type": "error", "code": "context_length_exceeded", "message": "too much"}),
            ],
        ),
        (
            "an error without a name",
            vec![json!({"error": {"message": "bare", "code": "insufficient_quota"}})],
        ),
        (
            "what is not known",
            vec![
                json!({"type": "response.created"}),
                json!({"type": "codex.rate_limits", "x": 1}),
                delta("output_text", "x"),
                completed(),
            ],
        ),
    ] {
        both.stream(what, call.clone(), &[stream_of(&events)]).await;
        let mut cut = stream_of(&events);
        cut.cut = true;
        if !events.iter().any(|e| {
            ["response.completed", "error", "response.failed"]
                .contains(&e["type"].as_str().unwrap_or("error"))
        }) {
            both.stream(&format!("{what}, broken off"), call.clone(), &[cut])
                .await;
        }
    }
    for (status, body) in [
        (
            400,
            r#"{"error":{"type":"invalid_request_error","message":"bad"}}"#,
        ),
        (
            400,
            r#"{"error":{"code":"context_length_exceeded","message":"long"}}"#,
        ),
        (400, r#"{"detail":"The model is not supported"}"#),
        (403, "<html>no</html>"),
        (413, ""),
        (429, r#"{"detail":"slow down"}"#),
        (429, r#"{"error":{"code":"insufficient_quota"}}"#),
        (500, ""),
        (503, r#"{"error":{"type":"server_error","message":"busy"}}"#),
    ] {
        both.stream(
            &format!("{status} {body}"),
            call.clone(),
            &[reply(status, body), hi()],
        )
        .await;
    }
    // An answer without its last event is called cut off here, and whole there.
    both.set(&[stream_of(&[delta("output_text", "x")])]);
    let all = both.ours.stream(call.clone()).await;
    assert_eq!(
        all["frames"][3]["error"]["error_kind"], "transient",
        "{all}"
    );
    let mut fast = call.clone();
    fast["provider_options"] = json!({"speed": "fast"});
    fast["model_meta"] = known("codex/gpt-6-sol");
    both.stream(
        "fast is refused",
        fast.clone(),
        &[
            reply(400, r#"{"detail":"Unsupported service_tier: priority"}"#),
            hi(),
        ],
    )
    .await;
    both.stream(
        "fast is refused, and then all of it",
        fast,
        &[
            reply(400, r#"{"detail":"Unsupported service_tier: priority"}"#),
            reply(400, "no"),
        ],
    )
    .await;
    // Somebody else renewed it meanwhile.
    let refused = |who: &str, n: u32| Reply {
        then: Some(vault(who, n)),
        ..reply(401, r#"{"detail":"Unauthorized"}"#)
    };
    both.stream(
        "another token",
        call.clone(),
        &[refused("ana@studio.example", 2), hi()],
    )
    .await;
    both.stream(
        "another token, which is refused too",
        call.clone(),
        &[refused("ana@studio.example", 3), reply(401, "no")],
    )
    .await;
    both.stream(
        "another person",
        call.clone(),
        &[refused("bia@studio.example", 4), hi()],
    )
    .await;
    both.end()
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_draws_and_signs_out_the_same() {
    let Some(mut both) = Both::start().await else {
        return;
    };
    both.ask("the list", "refresh_models", json!({}), &[models()])
        .await;
    both.ask("who it is", "auth::status", json!({}), &[]).await;
    let drawn = json!({"type": "image_generation_call", "result": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "revised_prompt": "A lighthouse."});
    let order = json!({"model": "gpt-image-2.5-flare", "prompt": "a lighthouse", "size": "auto", "output_format": "png", "file_name": "my light"});
    for (what, more, r) in [
        (
            "a picture",
            json!({}),
            stream_of(&[
                json!({"type": "response.output_item.done", "item": drawn}),
                completed(),
            ]),
        ),
        (
            "a picture at the end",
            json!({"inline": "full", "host_model": "codex/gpt-6-sol"}),
            stream_of(&[json!({"type": "response.completed", "response": {"output": [drawn]}})]),
        ),
        (
            "words",
            json!({}),
            stream_of(&[
                json!({"type": "response.output_text.delta", "delta": "I can not."}),
                completed(),
            ]),
        ),
        (
            "a failure",
            json!({}),
            stream_of(&[
                json!({"type": "response.failed", "response": {"error": {"message": "broke"}}}),
            ]),
        ),
        ("no such model", json!({"model": "x"}), hi()),
        (
            "a picture that draws",
            json!({"host_model": "gpt-image-2.5-flare"}),
            hi(),
        ),
        (
            "too clear",
            json!({"output_format": "jpeg", "background": "transparent"}),
            hi(),
        ),
        ("refused", json!({}), reply(400, "no")),
    ] {
        let mut o = order.clone();
        o.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        both.set(&[r]);
        let (mut a, mut b) = tokio::join!(
            both.rust.call("image::generate", o.clone()),
            both.ours.call("image::generate", o)
        );
        for v in [&mut a, &mut b] {
            // Each file has a name of its own.
            if let Some(path) = v["ok"]["details"]["path"].as_str().map(|p| p.to_string()) {
                assert!(
                    std::fs::metadata(&path).unwrap().len() > 60
                        && path.contains("/data/provider-openai-codex/images/my-light-"),
                    "{path}"
                );
                *v = serde_json::from_str(&v.to_string().replace(&path, "PATH")).unwrap();
            }
            if let Some(m) = v.get_mut("message") {
                *m = json!(
                    m.as_str()
                        .unwrap()
                        .replace("400 Bad Request [Permanent]", "400")
                        .replace("400 X [Permanent]", "400")
                )
            }
        }
        both.compare(what, a, b);
    }
    both.ask("only judges", "auth::token", json!({}), &[]).await;
    assert_eq!(
        both.ours
            .call("renew", json!({"account": "default", "refused": "x"}))
            .await["code"],
        "provider/forbidden"
    );
    both.ask("signing out", "auth::logout", json!({}), &[])
        .await;
    both.ask("nobody", "auth::status", json!({}), &[]).await;
    both.stream(
        "nobody asks",
        json!({"model": "codex/gpt-6-sol", "messages": [said("hi")]}),
        &[hi()],
    )
    .await;
    both.end()
}
