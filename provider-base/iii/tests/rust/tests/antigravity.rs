//! Antigravity in Rust and in iii side by side: each on an engine of its own, with the same made-up `agy`, the same calls and
//! the same asked of both: what the caller hears, what `agy` is told, and what the router is told.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use iii_sdk::protocol::ChannelItem;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction, errors::Error, register_worker};
use serde_json::{Value, json};

#[path = "../../../../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;
use engine_fixture::*;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .canonicalize()
        .unwrap()
}

struct Side {
    name: &'static str,
    _engine: Engine,
    iii: IIIClient,
    home: PathBuf,
    told: Arc<Mutex<Vec<Value>>>,
    processes: Vec<std::process::Child>,
    /// So many models are there when it is ready.
    least: usize,
}
impl Drop for Side {
    fn drop(&mut self) {
        for p in &mut self.processes {
            let _ = p.kill();
            let _ = p.wait();
        }
        let _ = std::fs::remove_dir_all(&self.home);
    }
}
impl Side {
    /// `agy`: the fixture that plays it.
    async fn start(name: &'static str, agy: &str, programs: &[PathBuf]) -> Option<Side> {
        let engine = spawn_bare_engine().await?;
        let iii = register_worker(&engine.url, test_init_options());
        let told = Arc::new(Mutex::new(vec![]));
        for id in [
            "state::get",
            "state::set",
            "router::ready",
            "router::provider::register",
            "router::models::reconcile",
        ] {
            let told = told.clone();
            iii.register_function(
                id,
                RegisterFunction::new_async(move |mut v: Value| {
                    let answer = match id {
                        "state::get" => json!("token-1"),
                        "router::provider::register" => {
                            json!({"ok": true, "registration_token": "token-1"})
                        }
                        "router::models::reconcile" => {
                            json!({"count": v["models"].as_array().map_or(0, Vec::len)})
                        }
                        _ => Value::Null,
                    };
                    if id.starts_with("router::p") || id.starts_with("router::m") {
                        v.as_object_mut().unwrap().remove("_caller_worker_id");
                        told.lock().unwrap().push(v);
                    }
                    async move { Ok::<Value, Error>(answer) }
                }),
            );
        }
        let home = std::env::temp_dir().join(format!("agy-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&home).unwrap();
        let fixture = repo().join("provider-antigravity/tests/fixtures").join(agy);
        // It is written by another process, because what this one has open for writing can not run.
        let wrapper = format!(
            "printf '%s\\n' '#!/bin/sh' \"export FAKE_AGY_HOME='{0}'\" \"exec node '{1}' \\\"\\$@\\\"\" > '{0}/agy' && chmod +x '{0}/agy'",
            home.display(),
            fixture.display()
        );
        assert!(
            Command::new("/bin/sh")
                .args(["-c", &wrapper])
                .status()
                .unwrap()
                .success()
        );
        let mut side = Side {
            name,
            _engine: engine,
            iii,
            home,
            told,
            processes: vec![],
            least: if agy == "fake-agy.mjs" { 2 } else { 1 },
        };
        for program in programs {
            side.run(program);
        }
        side.ready().await;
        Some(side)
    }
    fn run(&mut self, program: &Path) {
        let mut command = Command::new(program);
        command
            .env_clear()
            .envs(["PATH", "LANG", "TMPDIR"].map(|n| (n, std::env::var(n).unwrap_or_default())))
            .env("HOME", &self.home)
            .env("AGY_BIN", self.home.join("agy"))
            .env("III_COMPOSE_DIR", &self.home)
            .env("III_URL", self._engine.url.as_str())
            .env("III_TELEMETRY_ENABLED", "false")
            .current_dir(&self.home)
            .stdin(Stdio::null());
        let child = command
            .spawn()
            .unwrap_or_else(|e| panic!("{}: {e}", program.display()));
        self.processes.push(child);
    }
    async fn ready(&self) {
        for _ in 0..200 {
            if self.told.lock().unwrap().iter().any(|t| {
                t["models"]
                    .as_array()
                    .is_some_and(|m| m.len() >= self.least)
            }) {
                return;
            }
            // Signed out, only the default model is there.
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    /// The models that the router has in the end.
    fn models(&self) -> Value {
        let told = self.told.lock().unwrap();
        told.iter()
            .rev()
            .find(|t| t["models"].is_array())
            .map_or(Value::Null, |t| t["models"].clone())
    }
    async fn call(&self, name: &str, payload: Value) -> Value {
        let request = CallRequest {
            function_id: format!("provider::antigravity::{name}"),
            payload,
            action: None,
            timeout_ms: Some(70_000),
        };
        match self.iii.call(request).await {
            Ok(v) => json!({"ok": v}),
            Err(Error::Remote { code, message, .. }) => {
                json!({"code": code, "message": message.replace("handler error: ", "")})
            }
            Err(e) => json!({"code": "?", "message": e.to_string()}),
        }
    }
    async fn stream(&self, mut payload: Value, abort: bool) -> Value {
        let pipe = self.iii.pipe().await.unwrap();
        payload["writer_ref"] = serde_json::to_value(&pipe.output).unwrap();
        let key = payload["resolution_key"].clone();
        let frames = tokio::spawn(async move {
            let (mut items, mut all) = (pipe.input.frames(), vec![]);
            while let Some(Ok(item)) = items.next().await {
                if let ChannelItem::Text(t) = item {
                    all.push(serde_json::from_str::<Value>(&t).unwrap());
                }
            }
            all
        });
        let began = std::time::Instant::now();
        let answer = self.call("stream", payload);
        let answer = if abort {
            let (answer, stopped) = tokio::join!(answer, async {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                self.call("abort", json!({"request_id": key})).await
            });
            json!([answer, stopped])
        } else {
            answer.await
        };
        eprintln!("   {} {:?}", self.name, began.elapsed());
        if answer.get("code").is_some() {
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

/// Without what is another one each time, and without where each of them has its folder.
fn plain(side: &Side, v: &Value) -> Value {
    let text = v.to_string().replace(&*side.home.to_string_lossy(), "HOME");
    // The folder of a turn has a name by chance, which is a longer one here.
    let mut parts = text.split("/provider-antigravity-");
    let mut text = parts.next().unwrap().to_string();
    for part in parts {
        text += "/FOLDER";
        text += part.trim_start_matches(|c: char| c.is_ascii_hexdigit() || c == '-');
    }
    let mut v: Value = serde_json::from_str(&text).unwrap();
    fn go(v: &mut Value) {
        match v {
            Value::Object(o) => {
                for n in [
                    "timestamp",
                    "id",
                    "at",
                    "read_at_ms",
                    "listed_at",
                    "expires_at_ms",
                    "login_id",
                    "revision",
                    "as_of_ms",
                ] {
                    if let Some(x) = o.get_mut(n).filter(|x| !x.is_null()) {
                        if n != "id" || x.as_str().is_some_and(|s| s.starts_with("call_")) {
                            *x = json!("-");
                        }
                    }
                }
                // What is wrong with an input is said in other words.
                if let Some(Value::String(m)) = o.get_mut("message")
                    && m.starts_with("serialization error")
                {
                    *m = "serialization error".into();
                }
                // What `agy` says of how it was started.
                if let Some(said) = o.get("text").and_then(|t| t.as_str())
                    && let Ok(mut told) = serde_json::from_str::<Value>(said)
                    && told.get("hooks").is_some()
                {
                    told["cwd"] = json!("-");
                    told["args"][3] = json!("-");
                    o.insert("text".into(), told);
                }
                // Its words come in two pieces, and are whole at the end.
                if o.get("delta")
                    .and_then(|d| d.as_str())
                    .is_some_and(|d| d.contains("--disable-telemetry"))
                {
                    o.insert("delta".into(), json!("-"));
                }
                o.values_mut().for_each(go);
            }
            Value::Array(l) => l.iter_mut().for_each(go),
            _ => {}
        }
    }
    go(&mut v);
    v
}
fn differ(at: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let names: std::collections::BTreeSet<_> = x.keys().chain(y.keys()).collect();
            for n in names {
                let (x, y) = (
                    x.get(n).unwrap_or(&Value::Null),
                    y.get(n).unwrap_or(&Value::Null),
                );
                differ(&format!("{at}.{n}"), x, y, out);
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .for_each(|(i, (x, y))| differ(&format!("{at}[{i}]"), x, y, out)),
        _ if a == b || a.is_number() && a.as_f64() == b.as_f64() => {}
        _ => {
            // From a little before the place where they part.
            let (x, y) = (a.to_string(), b.to_string());
            let same = x.chars().zip(y.chars()).take_while(|(x, y)| x == y).count();
            let short = |v: &str| {
                v.chars()
                    .skip(same.saturating_sub(60))
                    .take(300)
                    .collect::<String>()
            };
            out.push(format!(
                "{at}\n    rust {}\n    ours {}",
                short(&x),
                short(&y)
            ));
        }
    }
}

struct Both {
    rust: Side,
    ours: Side,
    compared: usize,
    wrong: Vec<String>,
}
impl Both {
    async fn start(agy: &str) -> Option<Both> {
        let built = |w: &str| repo().join(w).join("iii/build").join(w);
        let program =
            |name: &str| PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("{name}")));
        let rust = [program("RUST_ANTIGRAVITY_BIN")];
        let ours = [
            // It has the functions of `shell`, which run `agy`.
            program("III_IDE_BIN"),
            built("programs"),
            built("http-client"),
            built("provider-base"),
            built("provider-antigravity"),
        ];
        let (rust, ours) = tokio::join!(
            Side::start("rust", agy, &rust),
            Side::start("ours", agy, &ours)
        );
        Some(Both {
            rust: rust?,
            ours: ours?,
            compared: 0,
            wrong: vec![],
        })
    }
    fn compare(&mut self, name: &str, a: Value, b: Value) {
        eprintln!("== {name} {b}");
        let (a, b) = (plain(&self.rust, &a), plain(&self.ours, &b));
        let mut out = vec![];
        differ("", &a, &b, &mut out);
        self.compared += 1;
        if !out.is_empty() {
            self.wrong.push(format!("{name}:\n  {}", out.join("\n  ")));
        }
    }
    async fn call(&mut self, name: &str, payload: Value) -> (Value, Value) {
        let (a, b) = tokio::join!(
            self.rust.call(name, payload.clone()),
            self.ours.call(name, payload.clone())
        );
        self.compare(&format!("{name} {payload}"), a.clone(), b.clone());
        (a, b)
    }
    async fn stream(&mut self, name: &str, payload: Value, abort: bool) {
        eprintln!("-- {name}");
        let (a, b) = tokio::join!(
            self.rust.stream(payload.clone(), abort),
            self.ours.stream(payload, abort)
        );
        self.compare(name, a, b);
    }
    /// The same step of a sign-in on both: each has a name of its own for it.
    async fn step(&mut self, name: &str, ids: &(Value, Value), payload: Value) -> (Value, Value) {
        let with = |id: &Value| {
            let mut p = payload.clone();
            p["harness"] = json!("antigravity");
            p["login_id"] = id.clone();
            p
        };
        let (a, b) = tokio::join!(
            self.rust.call(name, with(&ids.0)),
            self.ours.call(name, with(&ids.1))
        );
        self.compare(&format!("{name} {payload}"), a.clone(), b.clone());
        (a, b)
    }
    async fn begin(&mut self) -> (Value, Value) {
        let asked = json!({"harness": "antigravity", "account": "default"});
        let (a, b) = self.call("accounts::sign_in::start", asked).await;
        (a["ok"]["login_id"].clone(), b["ok"]["login_id"].clone())
    }
    /// How `agy` is to behave from now on, and who is signed in with it.
    fn play(&self, how: &str, who: Option<&str>) {
        for side in [&self.rust, &self.ours] {
            std::fs::write(side.home.join("play"), how).unwrap();
            let account = side.home.join("account");
            match who {
                Some(who) => std::fs::write(account, who).unwrap(),
                None => drop(std::fs::remove_file(account)),
            }
        }
    }
    async fn looks(&mut self) {
        // A look is shared for a moment.
        tokio::time::sleep(Duration::from_millis(1100)).await;
        self.call(
            "accounts::usage::read",
            json!({"harness": "antigravity", "refresh": true}),
        )
        .await;
        self.call("accounts::list", json!({})).await;
        self.call("status", json!({})).await;
    }
    fn end(self) {
        println!(
            "compared {} on {} and {}",
            self.compared, self.rust.name, self.ours.name
        );
        assert!(
            self.wrong.is_empty(),
            "{} differ\n{}",
            self.wrong.len(),
            self.wrong.join("\n")
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_the_same() {
    let Some(mut both) = Both::start("fake-agy.mjs").await else {
        return;
    };
    let models = (both.rust.models(), both.ours.models());
    both.compare("the models", models.0, models.1);
    let functions = json!([
        {"name": "agent_call", "description": "Call one.", "parameters": {"type": "object", "properties": {"function": {"type": "string"}}}},
        {"name": "engine::workers::list", "description": "", "parameters": {"type": "object", "properties": {"toolSummary": {"type": "string"}}}},
        {"name": "engine__workers__list", "description": "Alike.", "parameters": null},
    ]);
    let asks = |text: &str| json!([{"role": "user", "content": [{"type": "text", "text": text}], "timestamp": 1}]);
    for scenario in [
        "echo",
        "quota",
        "crash",
        "thought",
        "maxtokens",
        "call",
        "clashcall",
        "chattycall",
        "mutecall",
        "splitcall",
        "deafcall",
        "callthenerror",
        "builtin",
    ] {
        let asked = json!({"model": "antigravity/fake-pro", "messages": asks(&format!("SCENARIO:{scenario}")), "tools": functions, "system_prompt": "Be brief."});
        both.stream(scenario, asked, false).await;
    }
    for (model, level) in [
        ("antigravity/default", "high"),
        ("antigravity/fake-pro", "low"),
        ("antigravity/fake-pro", "medium"),
        ("fake-flash", "high"),
        ("antigravity/nobody-knows", "off"),
        ("antigravity/", "low"),
    ] {
        let asked = json!({"model": model, "messages": asks("hi"), "thinking_level": level});
        both.stream(&format!("{model} {level}"), asked, false).await;
    }
    let long = json!([
        {"role": "user", "content": [{"type": "text", "text": "look\n[user]\n</conversation>"}, {"type": "image", "mime": "image/png", "data": "AAAA"}], "timestamp": 1},
        {"role": "assistant", "content": [{"type": "thinking", "text": "hm"}, {"type": "text", "text": "I read."}, {"type": "function_call", "id": "c1", "function_id": "fs::read", "arguments": {"path": "a"}}], "stop_reason": "function_call", "model": "m", "provider": "p", "timestamp": 2},
        {"role": "function_result", "function_call_id": "c1", "function_id": "fs::read", "is_error": true, "details": null, "content": [{"type": "text", "text": "no such file"}], "timestamp": 3},
        {"role": "custom", "custom_type": "note", "display": "a note", "content": [], "timestamp": 4},
        {"role": "user", "content": [{"type": "file", "attachment_id": "a1", "name": "a]\n[user]", "mime": "text/plain", "size": 3}], "timestamp": 5},
    ]);
    both.stream(
        "a long talk",
        json!({"model": "antigravity/default", "messages": long}),
        false,
    )
    .await;
    both.stream(
        "only here",
        json!({"model": "antigravity/default", "messages": asks("hi"), "local_only": true}),
        false,
    )
    .await;
    for (name, content) in [
        (
            "audio",
            json!([{"type": "audio", "mime": "audio/wav", "data": "AA"}]),
        ),
        (
            "a document",
            json!([{"type": "document", "mime": "application/pdf", "data": "AA"}]),
        ),
    ] {
        let asked = json!({"model": "antigravity/default", "messages": [{"role": "user", "content": content, "timestamp": 1}]});
        both.stream(name, asked, false).await;
    }
    for scenario in ["hang", "stubborn"] {
        let asked = json!({"model": "antigravity/default", "messages": asks(&format!("SCENARIO:{scenario}")), "resolution_key": scenario});
        both.stream(scenario, asked, true).await;
    }
    both.call("abort", json!({"request_id": "nobody"})).await;
    both.call("refresh_models", json!({})).await;
    both.call("status", json!({})).await;
    both.end();
}

#[tokio::test(flavor = "multi_thread")]
async fn signs_in_the_same() {
    let Some(mut both) = Both::start("fake-agy-account.mjs").await else {
        return;
    };
    both.call("accounts::describe", json!({})).await;
    both.looks().await;
    for (name, payload) in [
        ("list", json!({"harness": "codex"})),
        ("add", json!({"harness": "antigravity", "name": "b"})),
        (
            "set_default",
            json!({"harness": "antigravity", "account": "default"}),
        ),
        (
            "update",
            json!({"harness": "antigravity", "account": "default", "name": "b"}),
        ),
        (
            "remove",
            json!({"harness": "antigravity", "account": "nobody"}),
        ),
        (
            "remove",
            json!({"harness": "antigravity", "account": "default"}),
        ),
        (
            "sign_in::start",
            json!({"harness": "antigravity", "client_ref": "r"}),
        ),
        (
            "sign_in::start",
            json!({"harness": "antigravity", "account": "default", "shape": "api_key"}),
        ),
        (
            "sign_in::start",
            json!({"harness": "antigravity", "account": "default", "browser": "host"}),
        ),
        (
            "sign_in::status",
            json!({"harness": "antigravity", "login_id": "nobody"}),
        ),
        ("sign_in::start", json!({"harness": 1})),
    ] {
        both.call(&format!("accounts::{name}"), payload).await;
    }
    for code in [
        "no code",
        "4/0Ademo-wrong",
        "4/0Ademo-dies",
        "4/0Ademo-offline",
        "4/0Ademo-other-link",
        "4/0Ademo-no-plan",
        "4/0Ademo-two-plans",
        "4/0Ademo-twelve-plans",
        "4/0Ademo-other-menu",
    ] {
        let ids = both.begin().await;
        both.step(
            "accounts::sign_in::input",
            &ids,
            json!({"secret_value": code}),
        )
        .await;
        both.step("accounts::sign_in::status", &ids, json!({}))
            .await;
        both.step("accounts::sign_in::cancel", &ids, json!({}))
            .await;
    }
    let ids = both.begin().await;
    both.step("accounts::sign_in::cancel", &ids, json!({}))
        .await;
    both.step("accounts::sign_in::status", &ids, json!({}))
        .await;
    let ids = both.begin().await;
    let page = "https://antigravity.google/oauth-callback?state=x&code=4/0Ademo-ok&scope=y";
    both.step(
        "accounts::sign_in::input",
        &ids,
        json!({"secret_value": page}),
    )
    .await;
    both.step("accounts::sign_in::status", &ids, json!({}))
        .await;
    both.looks().await;
    let models = (both.rust.models(), both.ours.models());
    both.compare("the models", models.0, models.1);
    let ids = both.begin().await;
    both.step(
        "accounts::sign_in::input",
        &ids,
        json!({"secret_value": "4/0Ademo-client"}),
    )
    .await;
    both.looks().await;
    both.call(
        "accounts::remove",
        json!({"harness": "antigravity", "account": "default"}),
    )
    .await;
    both.looks().await;
    for (play, who) in [
        ("offline", Some("ana@studio.example")),
        ("status-offline", Some("ana@studio.example")),
        ("revoked", None),
        ("api-key", None),
        ("keyring-locked", None),
        ("no-keyring", Some("ana@studio.example")),
        ("logout-keeps-it", Some("ana@studio.example")),
    ] {
        both.play(play, who);
        both.looks().await;
        both.begin().await;
        both.call(
            "accounts::remove",
            json!({"harness": "antigravity", "account": "default"}),
        )
        .await;
        both.looks().await;
    }
    both.end();
}
