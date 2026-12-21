//! `harness::accounts::*` (harness-hub W1) against a real engine and a
//! stand-in tmux worker (iii 0.28 or later, as `isolated_engine_028` finds
//! it; skipped without one, but not in CI). The stand-in checks every call
//! it gets, and every answer it gives, against tmux's golden schemas, so the
//! facade is held to tmux's wire as it is.

#[path = "support/engine.rs"]
mod engine;

use engine::{Engine, isolated_engine_028, worker_options};

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use harness::accounts_facade::{self as facade, Hub, Timings};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{
    CallAction, CallRequest, Capture, Error, IIIClient, RegisterFunction, Source, register_worker,
};
use serde_json::{Value, json};
use tokio::sync::RwLock;

/// How long an ended sign-in is listed and answered for: a minute, in tmux
/// and in the harness ([`quick`]).
const LINGER: Duration = Duration::from_millis(900);
const LINK: &str = "https://claude.example/oauth?state=secret-link";
const TMUX: [&str; 14] = [
    "tmux::accounts::list",
    "tmux::accounts::add",
    "tmux::accounts::update",
    "tmux::accounts::remove",
    "tmux::accounts::global",
    "tmux::accounts::rules",
    "tmux::accounts::dismiss",
    "tmux::accounts::login_start",
    "tmux::accounts::login_code",
    "tmux::accounts::login_cancel",
    "tmux::usage::read",
    "tmux::sessions::list",
    "tmux::panes::account",
    "tmux::on-changed",
];

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn fixture(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/accounts")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// `value` is what tmux's golden schema says it takes or answers.
fn check(function_id: &str, side: &str, value: &Value) -> Result<(), String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tmux/tests/golden/schemas")
        .join(format!("{}.json", function_id.replace("::", ".")));
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let schema = jsonschema::JSONSchema::compile(&golden[side]).unwrap();
    schema.validate(value).map_err(|errors| {
        let errors: Vec<String> = errors.map(|error| error.to_string()).collect();
        format!("not {function_id}'s {side}: {errors:?}")
    })
}

struct World {
    claude: Value,
    codex: Value,
    sessions: Value,
    /// Session id to its metadata: session-manager's part.
    metadata: BTreeMap<String, Value>,
    calls: Vec<(String, Value)>,
    /// How many removals with the folder tmux still refuses: Claude Code
    /// is there.
    held: u32,
    /// A switch waits for a window on the new account's folder.
    busy: bool,
    /// How long a function takes before it answers.
    slow: BTreeMap<&'static str, Duration>,
    /// How many more calls of a function fail.
    failing: BTreeMap<&'static str, u32>,
    /// `add` answers what no reader understands, having made the account.
    garbled: bool,
    /// The sign-in cancelled next has just finished: its account has it,
    /// and so will the answer to its code.
    lands_as_cancelled: bool,
    landed: Option<Value>,
    link_ms: u64,
    /// When each sign-in was first seen over: tmux forgets it in a while.
    ended: BTreeMap<String, Instant>,
    broken: Vec<String>,
}

/// tmux and session-manager, in memory.
#[derive(Clone)]
struct Tmux {
    world: Arc<Mutex<World>>,
    iii: IIIClient,
}

fn coded(code: &str, message: &str) -> String {
    json!({ "code": code, "message": message }).to_string()
}

impl Tmux {
    /// tmux without `missing`, as a version before it was.
    async fn start(engine: &Engine, missing: &str) -> Self {
        let mut claude = fixture("tmux.accounts.list.json");
        claude["logins"] = json!([]);
        let world = World {
            claude,
            codex: fixture("tmux.usage.read.json")["codex"].clone(),
            sessions: json!([]),
            metadata: BTreeMap::from([("s_1".to_string(), json!({ "project_id": "none" }))]),
            calls: Vec::new(),
            held: 0,
            busy: false,
            slow: BTreeMap::new(),
            failing: BTreeMap::new(),
            garbled: false,
            lands_as_cancelled: false,
            landed: None,
            link_ms: 600_000,
            ended: BTreeMap::new(),
            broken: Vec::new(),
        };
        let tmux = Self {
            world: Arc::new(Mutex::new(world)),
            iii: register_worker(&engine.url, worker_options("tmux")),
        };
        for id in TMUX.into_iter().filter(|id| *id != missing) {
            if id == "tmux::on-changed" {
                tmux.iii.register_function(
                    id,
                    RegisterFunction::new(|event: Value| Ok::<Value, Error>(event)).private(),
                );
                continue;
            }
            let fake = tmux.clone();
            tmux.iii.register_function(
                id,
                RegisterFunction::new_async(move |payload: Value| {
                    let fake = fake.clone();
                    async move { fake.serve(id, payload).await }
                }),
            );
        }
        for id in ["session::get", "session::patch-meta"] {
            let fake = tmux.clone();
            tmux.iii.register_function(
                id,
                RegisterFunction::new_async(move |payload: Value| {
                    let answer = fake.session(id, &payload);
                    async move { Ok::<Value, Error>(answer) }
                }),
            );
        }
        // The state worker, with nothing stored.
        for (id, answer) in [
            ("state::set", json!({})),
            ("state::get", Value::Null),
            ("state::list_keys", json!({ "keys": [] })),
        ] {
            tmux.iii.register_function(
                id,
                RegisterFunction::new(move |_: Value| Ok::<Value, Error>(answer.clone())),
            );
        }
        tmux.iii
            .wait_until_registered(Duration::from_secs(10))
            .await
            .expect("the stand-in tmux registered");
        tmux
    }

    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(|p| p.into_inner())
    }

    async fn serve(&self, id: &str, mut payload: Value) -> Result<Value, Error> {
        // The engine's own note of who calls.
        payload.as_object_mut().unwrap().remove("_caller_worker_id");
        let checked = check(id, "request_schema", &payload);
        let slow = {
            let mut world = self.world();
            if checked.is_ok() {
                world.calls.push((id.to_string(), payload.clone()));
            }
            if id == "tmux::accounts::login_start" {
                // As tmux: the one it replaces leaves the list at once.
                world.drop_login(|login| login["account"] != payload["account"]);
            }
            world.slow.get(id).copied()
        };
        if let Some(slow) = slow {
            tokio::time::sleep(slow).await;
        }
        let answer = checked.and_then(|()| {
            let mut world = self.world();
            if let Some(left) = world.failing.get_mut(id).filter(|left| **left > 0) {
                *left -= 1;
                return Err("tmux is busy.".into());
            }
            world.answer(id, &payload)
        });
        if let Ok(answer) = &answer {
            check(id, "response_schema", answer).unwrap_or_else(|error| {
                self.world().broken.push(error);
            });
        } else if let Err(error) = &answer
            && error.starts_with("not tmux::")
        {
            self.world().broken.push(error.clone());
        }
        self.tell().await;
        if id == "tmux::accounts::add" && self.world().garbled {
            return Ok(json!({ "made": true }));
        }
        answer.map_err(Error::Handler)
    }

    /// The live feed, as tmux sends it: when observed, after a change.
    async fn tell(&self) {
        let overview = self.overview(now_ms());
        self.deliver(overview).await;
    }

    fn overview(&self, at_ms: u64) -> Value {
        let world = self.world();
        json!({
            "sessions": { "tmux": tmux_info(), "sessions": world.sessions,
                "generated_at_ms": at_ms },
            "usage": { "claude": world.claude, "codex": world.codex,
                "generated_at_ms": at_ms },
        })
    }

    async fn deliver(&self, overview: Value) {
        if !self.observed() {
            return;
        }
        let request = CallRequest {
            function_id: "tmux::on-changed".into(),
            payload: overview,
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        let _ = self.iii.call(request).await;
    }

    fn observed(&self) -> bool {
        self.iii.is_observed("tmux::on-changed")
    }

    fn session(&self, id: &str, payload: &Value) -> Value {
        let session_id = payload["session_id"].as_str().unwrap_or_default();
        let mut world = self.world();
        let Some(metadata) = world.metadata.get_mut(session_id) else {
            return Value::Null;
        };
        if id == "session::patch-meta" {
            for (key, value) in payload["set"].as_object().into_iter().flatten() {
                metadata[key] = value.clone();
            }
            for key in payload["unset"].as_array().into_iter().flatten() {
                metadata
                    .as_object_mut()
                    .unwrap()
                    .remove(key.as_str().unwrap());
            }
        }
        json!({ "meta": { "session_id": session_id, "title": "Acme", "metadata": metadata } })
    }

    fn calls(&self, id: &str) -> Vec<Value> {
        self.world()
            .calls
            .iter()
            .filter(|(called, _)| called == id)
            .map(|(_, payload)| payload.clone())
            .collect()
    }

    fn has(&self, account: &str) -> bool {
        self.world().index(account).is_some()
    }

    async fn wait(&self, what: &str, holds: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !holds(self) {
            assert!(Instant::now() < deadline, "never: {what}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

impl World {
    fn index(&self, account: &str) -> Option<usize> {
        let accounts = self.claude["accounts"].as_array().unwrap();
        accounts.iter().position(|found| found["id"] == account)
    }

    fn login(&mut self, login_id: &str) -> Option<&mut Value> {
        let logins = self.claude["logins"].as_array_mut().unwrap();
        logins
            .iter_mut()
            .find(|login| login["login_id"] == login_id)
    }

    /// `account` signed in: its folder holds Claude Code's new sign-in.
    fn signs_in(&mut self, account: &str) {
        let index = self.index(account).unwrap();
        let found = &mut self.claude["accounts"][index];
        found["signed_in"] = json!(true);
        found["email"] = json!("ana@team.example");
        found["plan"] = json!("team");
    }

    fn end(&mut self, login_id: &str, state: &str, error: Value) {
        let login = self.login(login_id).unwrap();
        login["state"] = json!(state);
        login["error"] = error;
    }

    fn forget_ended(&mut self) {
        let Self { claude, ended, .. } = self;
        let logins = claude["logins"].as_array_mut().unwrap();
        logins.retain(|login| {
            let over = !matches!(
                login["state"].as_str().unwrap(),
                "starting" | "waiting_code" | "checking"
            );
            let id = login["login_id"].as_str().unwrap().to_string();
            !over || ended.entry(id).or_insert_with(Instant::now).elapsed() < LINGER
        });
    }

    fn drop_login(&mut self, keep: impl Fn(&Value) -> bool) {
        let logins = self.claude["logins"].as_array_mut().unwrap();
        logins.retain(keep);
    }

    fn answer(&mut self, id: &str, payload: &Value) -> Result<Value, String> {
        let account = payload["account"].as_str().unwrap_or_default().to_string();
        let login_id = payload["login_id"].as_str().unwrap_or_default().to_string();
        match id {
            "tmux::accounts::list" => {
                let now = now_ms();
                for login in self.claude["logins"].as_array_mut().unwrap() {
                    if login["state"] == "waiting_code"
                        && login["expires_at_ms"].as_u64().unwrap() <= now
                    {
                        login["state"] = json!("expired");
                        login["error"] = json!({ "code": "expired",
                            "message": "The sign-in link expired." });
                    }
                }
                self.forget_ended();
                Ok(self.claude.clone())
            }
            "tmux::usage::read" => Ok(json!({ "claude": self.claude, "codex": self.codex,
                "generated_at_ms": now_ms() })),
            "tmux::sessions::list" => Ok(json!({ "tmux": tmux_info(), "sessions": self.sessions,
                "generated_at_ms": now_ms() })),
            "tmux::accounts::add" => {
                let name = payload["name"].as_str().unwrap();
                let accounts = self.claude["accounts"].as_array_mut().unwrap();
                if accounts.iter().any(|account| account["name"] == name) {
                    return Err(format!("There is already an account named \"{name}\"."));
                }
                let made = json!({ "id": name.to_lowercase().replace(' ', "-"), "name": name,
                    "color": payload["color"], "dir": "/home/ana/x", "dir_display": "~/x",
                    "is_default": false, "signed_in": false, "token_expired": false,
                    "shared": ["settings"], "panes": 0 });
                accounts.push(made.clone());
                Ok(json!({ "account": made }))
            }
            "tmux::accounts::update" => {
                let Some(index) = self.index(&account) else {
                    return Err(format!("There is no Claude Code account \"{account}\"."));
                };
                let found = &mut self.claude["accounts"][index];
                for field in ["name", "color", "shared"] {
                    if !payload[field].is_null() {
                        found[field] = payload[field].clone();
                    }
                }
                Ok(json!({ "account": found }))
            }
            "tmux::accounts::remove" => {
                if self.claude["global"] == account {
                    return Err(
                        "It is the global account: make another account global first.".into(),
                    );
                }
                if payload["delete_files"] == true && self.held > 0 {
                    self.held -= 1;
                    return Err("A sign-in runs there.".into());
                }
                let index = self.index(&account).unwrap();
                self.claude["accounts"]
                    .as_array_mut()
                    .unwrap()
                    .remove(index);
                Ok(json!({}))
            }
            "tmux::accounts::global" => {
                if account == "client" {
                    return Err(coded("not_signed_in", "Client is not signed in."));
                }
                let waiting = self.busy;
                if waiting {
                    self.claude["pending_global"] = json!({ "account": account, "by": "person",
                        "waiting_for": ["%7"], "waiting_for_sessions": [], "at_ms": now_ms() });
                } else {
                    self.claude["global"] = json!(account);
                    self.claude["pending_global"] = Value::Null;
                }
                Ok(json!({ "global": self.claude["global"],
                    "state": if waiting { "waiting" } else { "switched" }, "following": 2,
                    "restarted": [], "after_turn": [],
                    "waiting_for": if waiting { json!(["%7"]) } else { json!([]) },
                    "waiting_for_sessions": [] }))
            }
            "tmux::accounts::rules" => {
                for (field, value) in payload.as_object().unwrap() {
                    self.claude["rules"][field] = value.clone();
                }
                Ok(json!({ "rules": self.claude["rules"] }))
            }
            "tmux::accounts::dismiss" => Ok(json!({})),
            "tmux::accounts::login_start" => {
                let index = self.index(&account).unwrap();
                let nth = self.calls.len();
                let login = json!({ "login_id": format!("login-{nth}"), "account": account,
                    "state": "waiting_code", "url": LINK, "browser": payload["browser"],
                    "expires_at_ms": now_ms() + self.link_ms });
                self.claude["logins"]
                    .as_array_mut()
                    .unwrap()
                    .push(login.clone());
                let mut answer = login;
                answer.as_object_mut().unwrap().remove("state");
                if let Some(email) = self.claude["accounts"][index]["email"].as_str() {
                    answer["email"] = json!(email);
                }
                if payload["browser"] == "host" {
                    answer["browser_url"] = json!(format!("{LINK}&host"));
                }
                Ok(answer)
            }
            "tmux::accounts::login_code" => {
                if let Some(landed) = self.landed.take_if(|login| login["login_id"] == login_id) {
                    let index = self.index(landed["account"].as_str().unwrap()).unwrap();
                    let account = &self.claude["accounts"][index];
                    return Ok(json!({ "state": "done", "account": account }));
                }
                let code = payload["code"].as_str().unwrap();
                let gone = || coded("gone", "This sign-in is over: get a new link.");
                let account = self.login(&login_id).ok_or_else(gone)?["account"]
                    .as_str()
                    .unwrap()
                    .to_string();
                if !code.contains('#') {
                    return Err(coded("invalid_code", "That isn't a sign-in code."));
                }
                if !code.starts_with("demo-ok#") {
                    let error = json!({ "code": "rejected",
                        "message": "Anthropic did not accept the code." });
                    self.end(&login_id, "failed", error.clone());
                    return Err(error.to_string());
                }
                self.end(&login_id, "done", Value::Null);
                self.signs_in(&account);
                let index = self.index(&account).unwrap();
                Ok(json!({ "state": "done", "account": self.claude["accounts"][index] }))
            }
            "tmux::accounts::login_cancel" => {
                if std::mem::take(&mut self.lands_as_cancelled) {
                    let login = self.login(&login_id).unwrap().clone();
                    self.signs_in(login["account"].as_str().unwrap());
                    self.landed = Some(login);
                }
                self.drop_login(|login| login["login_id"] != login_id);
                Ok(json!({}))
            }
            "tmux::panes::account" => Ok(if account == "global" {
                json!({ "state": "following", "account": self.claude["global"] })
            } else {
                json!({ "state": "moved", "account": account })
            }),
            other => Err(format!("no stand-in for {other}")),
        }
    }
}

/// `tmux::sessions::list`'s `tmux`.
fn tmux_info() -> Value {
    json!({ "available": true, "server_running": true, "version": "3.4" })
}

/// The harness, a client of it, and tmux on one engine.
struct Stack {
    tmux: Tmux,
    harness: Arc<Deps>,
    client: IIIClient,
    events: Arc<Mutex<Vec<Value>>>,
    dir: tempfile::TempDir,
    _engine: Engine,
}

fn quick() -> Timings {
    Timings {
        coalesce: Duration::from_millis(150),
        ended_kept: LINGER,
        removal_retries: vec![Duration::from_millis(200), Duration::from_millis(300)],
        status_poll: Duration::from_millis(100),
        watch_poll: Duration::from_millis(100),
    }
}

async fn stack() -> Option<Stack> {
    stack_without("").await
}

async fn stack_without(missing: &str) -> Option<Stack> {
    let engine = isolated_engine_028().await?;
    let tmux = Tmux::start(&engine, missing).await;
    Some(with_harness(engine, tmux).await)
}

async fn with_harness(engine: Engine, tmux: Tmux) -> Stack {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let iii = Arc::new(register_worker(&engine.url, worker_options("harness")));
    let cfg = WorkerConfig {
        session_timeout_ms: 2_000,
        projects_file_path: path("projects.json"),
        folders_file_path: path("folders.json"),
        ..WorkerConfig::default()
    };
    let mut deps = Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(cfg))),
        harness::discovery::new_cell(),
        harness::skills::new_cell(),
        TurnEvents::register(&iii),
        harness::hooks::HookRegistry::register(&iii),
    );
    deps.accounts_facade = Hub::with_timings(quick());
    let deps = Arc::new(deps);
    harness::functions::register_all(&iii, &deps);
    iii.wait_until_registered(Duration::from_secs(10))
        .await
        .expect("the harness registered");
    let client = register_worker(&engine.url, worker_options("client"));
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = events.clone();
    client.register_function(
        "client::on-accounts",
        RegisterFunction::new(move |delivered: Value| {
            sink.lock().unwrap().push(delivered["output"].clone());
            Ok::<Value, Error>(json!({}))
        }),
    );
    client
        .wait_until_registered(Duration::from_secs(10))
        .await
        .expect("the client registered");
    let stack = Stack {
        tmux,
        harness: deps,
        client,
        events,
        dir,
        _engine: engine,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while let Err(error) = stack.call(facade::LIST_ID, json!({})).await {
        assert!(Instant::now() < deadline, "no facade: {error}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stack
}

impl Stack {
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Value> {
        let request = CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(20_000),
        };
        self.client.call(request).await.map_err(|error| {
            // As the clients read it: the first `{` to the last `}`.
            let text = error.to_string();
            let object = text.find('{').zip(text.rfind('}'));
            object
                .and_then(|(from, to)| serde_json::from_str(&text[from..=to]).ok())
                .unwrap_or(json!({ "unreadable": text }))
        })
    }

    async fn ok(&self, function_id: &str, payload: Value) -> Value {
        self.call(function_id, payload.clone())
            .await
            .unwrap_or_else(|error| panic!("{function_id} {payload}: {error}"))
    }

    async fn err(&self, function_id: &str, payload: Value) -> Value {
        match self.call(function_id, payload.clone()).await {
            Err(error) => error,
            Ok(answer) => panic!("{function_id} {payload} answered {answer}"),
        }
    }

    async fn family(&self) -> Value {
        let list = self
            .ok(facade::LIST_ID, json!({ "harness": "claude-code" }))
            .await;
        list["harnesses"][0].clone()
    }

    async fn start(&self, client_ref: &str) -> Value {
        let payload = json!({ "harness": "claude-code", "client_ref": client_ref });
        self.ok(facade::SIGN_IN_START_ID, payload).await
    }

    async fn status(&self, login: &Value) -> Result<Value, Value> {
        let payload = json!({ "harness": "claude-code", "login_id": login["login_id"] });
        self.call(facade::SIGN_IN_STATUS_ID, payload).await
    }

    async fn input(&self, login: &Value, value: &str) -> Result<Value, Value> {
        let payload = json!({ "harness": "claude-code", "login_id": login["login_id"],
            "value": value });
        self.call(facade::SIGN_IN_INPUT_ID, payload).await
    }

    async fn observe(&self) -> iii_sdk::ObserverHandle {
        let handle = self.client.observe(
            Source::function(facade::ON_CHANGED_ID).capture([Capture::Output]),
            "client::on-accounts",
        );
        self.tmux
            .wait("tmux's feed observed", |tmux| tmux.observed())
            .await;
        // The first overview is what the next one is compared with.
        self.tmux.tell().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        self.events.lock().unwrap().clear();
        handle
    }

    fn events(&self) -> Vec<Value> {
        self.events.lock().unwrap().clone()
    }

    async fn event(&self, what: &str, holds: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(event) = self.events().into_iter().find(&holds) {
                return event;
            }
            assert!(
                Instant::now() < deadline,
                "no event {what}: {:?}",
                self.events()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Nothing went against tmux's wire.
    fn finish(&self) {
        let broken = self.tmux.world().broken.clone();
        assert!(broken.is_empty(), "{broken:#?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_reads_the_families_and_their_usage() {
    let Some(stack) = stack().await else { return };
    let list = stack.ok(facade::LIST_ID, json!({})).await;
    assert_eq!(list["contract"], 1);
    let ids: Vec<&str> = list["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|family| family["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["claude-code", "codex"]);
    let claude = &list["harnesses"][0];
    assert_eq!(claude["runs"], json!(["iii", "tmux"]));
    assert_eq!(claude["accounts"].as_array().unwrap().len(), 3);
    // Nothing changed: the same revision. Something did, unobserved: another.
    let first = stack.family().await["revision"].clone();
    assert_eq!(first, claude["revision"]);
    stack.tmux.world().claude["accounts"][1]["name"] = json!("Home");
    assert_ne!(stack.family().await["revision"], first);

    let usage = stack
        .ok(facade::USAGE_READ_ID, json!({ "refresh": true }))
        .await;
    assert_eq!(usage["harnesses"].as_array().unwrap().len(), 2);
    assert_eq!(
        stack.tmux.calls("tmux::usage::read").last().unwrap(),
        &json!({ "refresh": true })
    );
    let one = json!({ "harness": "claude-code", "account": "personal" });
    let usage = stack.ok(facade::USAGE_READ_ID, one).await;
    let rows = usage["harnesses"][0]["accounts"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["usage"]["windows"][0]["used_percent"], 100.0);
    for (function_id, payload, code) in [
        (
            facade::LIST_ID,
            json!({ "harness": "nope" }),
            "unknown_harness",
        ),
        (
            facade::USAGE_READ_ID,
            json!({ "account": "nope" }),
            "unknown_account",
        ),
    ] {
        assert_eq!(stack.err(function_id, payload).await["code"], code);
    }

    // The gate clients probe (contract §1.6), and what agents see.
    let listed = |payload: Value| async {
        let list = stack.ok("engine::functions::list", payload).await;
        let ids: Vec<String> = list["functions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|function| function["function_id"].as_str())
            .filter(|id| id.starts_with("harness::accounts::") && *id != facade::ON_CHANGED_ID)
            .map(str::to_string)
            .collect();
        ids
    };
    let mut public = listed(json!({ "include_internal": false })).await;
    public.sort();
    assert_eq!(
        public,
        [facade::LIST_ID, facade::PINS_ID, facade::USAGE_READ_ID]
    );
    let all = listed(json!({ "include_internal": true })).await;
    assert!(all.contains(&facade::SET_DEFAULT_ID.to_string()), "{all:?}");
    stack.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_account_signs_in_with_its_code() {
    let Some(stack) = stack().await else { return };
    let _observing = stack.observe().await;
    let refused = stack
        .err(
            facade::SIGN_IN_START_ID,
            json!({ "harness": "claude-code", "name": "Team" }),
        )
        .await;
    assert_eq!(refused["code"], "invalid_input");
    assert!(stack.tmux.calls("tmux::accounts::add").is_empty());

    let payload = json!({ "harness": "claude-code", "client_ref": "phone-1",
        "make_default": true });
    // Two at once: one account, one sign-in.
    let (login, again) = tokio::join!(
        stack.ok(facade::SIGN_IN_START_ID, payload.clone()),
        stack.ok(facade::SIGN_IN_START_ID, payload)
    );
    assert_eq!(login["login_id"], again["login_id"]);
    assert_eq!(
        stack.tmux.calls("tmux::accounts::add"),
        [json!({ "name": "Account 4", "color": "orange" })]
    );
    assert_eq!(login["account"], "account-4");
    assert_eq!(login["new"], true);
    assert_eq!(login["state"], "waiting");
    assert_eq!(login["url"], LINK);
    assert_eq!(login.get("browser_url"), None);
    let family = stack.family().await;
    assert_eq!(family["accounts"][3]["state"], "signed_out");
    assert_eq!(family["sign_ins"][0]["login_id"], login["login_id"]);
    assert!(!family.to_string().contains("secret-link"));

    // Its first event goes out before the next change.
    stack.event("for the start", |_| true).await;
    stack.events.lock().unwrap().clear();

    // Not a code: the sign-in still waits.
    let error = stack.input(&login, "nonsense").await.unwrap_err();
    assert_eq!(error["code"], "invalid_code");
    assert_eq!(error["retry"], "input");
    let waiting = stack.status(&login).await.unwrap();
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(waiting["problem"]["retry"], "input");
    assert_eq!(waiting["url"], LINK);

    // A status that waits answers as soon as something changes.
    let payload = json!({ "harness": "claude-code", "login_id": login["login_id"],
        "version": waiting["version"], "wait_ms": 20_000 });
    let started = Instant::now();
    let (followed, done) = tokio::join!(
        stack.ok(facade::SIGN_IN_STATUS_ID, payload),
        stack.input(&login, "demo-ok#x")
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(followed["version"].as_u64() > waiting["version"].as_u64());
    let done = done.unwrap();
    assert_eq!(done["state"], "done");
    assert_eq!(done.get("url"), None);
    assert_eq!(
        done["result"],
        json!({ "account": "account-4", "created": true, "default": true, "name": "Account 4",
            "email": "ana@team.example", "plan": "team" })
    );
    assert_eq!(stack.family().await["default"], "account-4");
    // Signed in: it stays when the sign-in is forgotten.
    tokio::time::sleep(Duration::from_millis(1_800)).await;
    assert!(stack.tmux.has("account-4"));
    assert_eq!(stack.status(&login).await.unwrap_err()["code"], "gone");

    // The account signed in, the default changed and the sign-in ended: one
    // event, about the account.
    let told = stack.event("for the sign-in's end", |_| true).await;
    assert_eq!(told["change"], "accounts");
    assert_eq!(told["account"], "account-4");
    let told = Value::Array(stack.events()).to_string();
    for secret in ["secret-link", "url", "demo-ok", "code\":"] {
        assert!(!told.contains(secret), "{secret} in {told}");
    }
    stack.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_code_ends_the_sign_in_and_the_account_made_for_it() {
    let Some(stack) = stack().await else { return };
    let login = stack.start("phone-1").await;
    let error = stack.input(&login, "bad#x").await.unwrap_err();
    assert_eq!(error["code"], "rejected");
    assert_eq!(error["retry"], "new_link");
    let failed = stack.status(&login).await.unwrap();
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["problem"]["retry"], "new_link");
    assert_eq!(failed.get("url"), None);
    // The code is refused for good.
    assert_eq!(
        stack.input(&login, "demo-ok#x").await.unwrap_err()["code"],
        "rejected"
    );
    // Its account is still there to get a new link for.
    assert!(stack.tmux.has("account-4"));
    let retry = json!({ "harness": "claude-code", "account": "account-4" });
    let second = stack.ok(facade::SIGN_IN_START_ID, retry).await;
    assert_eq!(second["new"], true);
    tokio::time::sleep(Duration::from_millis(1_300)).await;
    assert!(
        stack.tmux.has("account-4"),
        "removed while its second sign-in runs"
    );
    stack.input(&second, "bad#x").await.unwrap_err();
    // Claude Code is still there at the first try.
    stack.tmux.world().held = 1;
    stack
        .tmux
        .wait("the account removed", |tmux| !tmux.has("account-4"))
        .await;
    let removals = stack.tmux.calls("tmux::accounts::remove");
    assert_eq!(removals.len(), 2);
    assert!(
        removals
            .iter()
            .all(|payload| *payload == json!({ "account": "account-4", "delete_files": true }))
    );
    stack.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_sign_in_takes_its_account_with_it() {
    let Some(stack) = stack().await else { return };
    let _observing = stack.observe().await;
    let login = stack.start("phone-1").await;
    let started = stack.event("for the start", |_| true).await;
    let payload = json!({ "harness": "claude-code", "login_id": login["login_id"] });
    let cancelled = stack.ok(facade::SIGN_IN_CANCEL_ID, payload.clone()).await;
    assert_eq!(cancelled, json!({ "state": "cancelled" }));
    // Again: how it ended.
    assert_eq!(
        stack.ok(facade::SIGN_IN_CANCEL_ID, payload.clone()).await,
        cancelled
    );
    assert_eq!(
        stack.input(&login, "demo-ok#x").await.unwrap_err()["code"],
        "gone"
    );
    stack
        .tmux
        .wait("the account removed", |tmux| !tmux.has("account-4"))
        .await;
    // The cancel and the account that goes may be one event.
    stack
        .event("for the cancel", |event| {
            event["revision"] != started["revision"]
        })
        .await;
    assert_eq!(stack.family().await["sign_ins"][0]["state"], "cancelled");

    // An account that was there stays.
    let again = json!({ "harness": "claude-code", "account": "client", "browser": "host" });
    let login = stack.ok(facade::SIGN_IN_START_ID, again).await;
    assert_eq!(login["new"], false);
    assert_eq!(login["browser_url"], format!("{LINK}&host"));
    let status = stack.status(&login).await.unwrap();
    assert_eq!(status.get("browser_url"), None, "only start's answer");
    let payload = json!({ "harness": "claude-code", "login_id": login["login_id"] });
    stack.ok(facade::SIGN_IN_CANCEL_ID, payload).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(stack.tmux.has("client"));

    for (function_id, payload, code) in [
        (
            facade::SIGN_IN_CANCEL_ID,
            json!({ "harness": "claude-code", "login_id": "nope" }),
            "gone",
        ),
        (
            facade::SIGN_IN_START_ID,
            json!({ "harness": "claude-code", "account": "nope" }),
            "unknown_account",
        ),
        (
            facade::SIGN_IN_START_ID,
            json!({ "harness": "claude-code", "account": "client", "shape": "device_code" }),
            "not_supported",
        ),
        (
            facade::SIGN_IN_START_ID,
            json!({ "harness": "claude-code", "client_ref": "phone-2", "name": "Studio" }),
            "failed",
        ),
    ] {
        assert_eq!(stack.err(function_id, payload).await["code"], code);
    }
    stack.finish();
}

// Prevents: accounts left behind by phones that went away mid sign-in.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_nobody_follows_ends_with_its_link() {
    let Some(stack) = stack().await else { return };
    stack.tmux.world().link_ms = 500;
    let login = stack.start("phone-1").await;
    stack
        .tmux
        .wait("the account removed", |tmux| !tmux.has("account-4"))
        .await;
    assert_eq!(stack.status(&login).await.unwrap_err()["code"], "gone");
    stack.finish();
}

// Prevents: a restarted harness that no longer knows a sign-in tmux runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_started_before_is_taken_up_from_tmux() {
    let Some(stack) = stack().await else { return };
    let payload = json!({ "account": "client", "browser": "none" });
    let login = stack.ok("tmux::accounts::login_start", payload).await;
    let status = stack.status(&login).await.unwrap();
    assert_eq!(status["state"], "waiting");
    assert_eq!(status["new"], false);
    assert_eq!(status["url"], LINK);
    let done = stack.input(&login, "demo-ok#x").await.unwrap();
    assert_eq!(done["result"]["account"], "client");
    assert_eq!(done["result"]["created"], false);
    assert_eq!(done["result"]["default"], false);
    stack.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_default_account_switches_waits_and_tells() {
    let Some(stack) = stack().await else { return };
    let _observing = stack.observe().await;
    let set = |account: &str| json!({ "harness": "claude-code", "account": account });
    let same = stack.ok(facade::SET_DEFAULT_ID, set("default")).await;
    assert_eq!(same["state"], "unchanged");
    assert!(stack.tmux.calls("tmux::accounts::global").is_empty());

    stack.tmux.world().busy = true;
    let waiting = stack.ok(facade::SET_DEFAULT_ID, set("personal")).await;
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(waiting["default"], "default");
    assert_eq!(waiting["waiting_for"], json!(["%7"]));
    let family = stack.family().await;
    assert_eq!(family["switch"]["pending"]["account"], "personal");
    stack
        .event("for the switch that waits", |event| {
            event["change"] == "default"
        })
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    stack.events.lock().unwrap().clear();
    // tmux finishes it once the window is idle.
    {
        let mut world = stack.tmux.world();
        world.busy = false;
        world.claude["global"] = json!("personal");
        world.claude["pending_global"] = Value::Null;
    }
    stack.tmux.tell().await;
    let told = stack
        .event("for the switch that ended", |event| {
            event["change"] == "default"
        })
        .await;
    assert_eq!(told["account"], "personal");
    let family = stack.family().await;
    assert_eq!(family["default"], "personal");
    assert_eq!(family["revision"], told["revision"]);

    // Back to the default one while another switch waits: called off.
    stack.tmux.world().claude["pending_global"] = json!({ "account": "default", "by": "person",
        "waiting_for": [], "at_ms": now_ms() });
    let kept = stack.ok(facade::SET_DEFAULT_ID, set("personal")).await;
    assert_eq!(kept["state"], "unchanged");
    assert_eq!(stack.tmux.calls("tmux::accounts::global").len(), 2);

    let error = stack.err(facade::SET_DEFAULT_ID, set("client")).await;
    assert_eq!(error["code"], "not_signed_in");
    let error = stack.err(facade::SET_DEFAULT_ID, set("nope")).await;
    assert_eq!(error["code"], "unknown_account");
    stack.finish();
}

// Prevents: tmux polling every second for nobody (P48), or a burst sent as
// many events.
#[tokio::test(flavor = "multi_thread")]
async fn tmux_is_followed_only_while_the_event_is() {
    let Some(stack) = stack().await else { return };
    stack.family().await;
    assert!(!stack.tmux.observed());
    let observing = stack.observe().await;
    let accounts = stack.tmux.world().claude["accounts"].clone();
    for (index, name) in ["One", "Two", "Three"].into_iter().enumerate() {
        stack.tmux.world().claude["accounts"][index]["name"] = json!(name);
        stack.tmux.tell().await;
    }
    stack
        .event("for the names", |event| event["change"] == "accounts")
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let events = stack.events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["harness"], "claude-code");
    assert_eq!(events[0].get("account"), None, "three accounts changed");

    observing.dispose().await.unwrap();
    stack
        .tmux
        .wait("tmux's feed left", |tmux| !tmux.observed())
        .await;
    // What changed meanwhile is no news to the next observer.
    stack.tmux.world().claude["accounts"] = accounts;
    let _observing = stack.observe().await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(stack.events().is_empty(), "{:?}", stack.events());
    stack.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn conversations_projects_and_windows_are_pinned_where_they_keep_it() {
    let Some(stack) = stack().await else { return };
    let folder = stack.dir.path().join("acme");
    std::fs::create_dir_all(folder.join("api")).unwrap();
    let project = stack
        .ok(
            "harness::projects::create",
            json!({ "name": "Acme", "color": "blue", "folders": [folder] }),
        )
        .await["project"]["id"]
        .clone();
    let _observing = stack.observe().await;
    let pin = |target: Value, account: Value| json!({ "harness": "claude-code", "target": target, "account": account });

    // The conversation follows its project's pin, until it has its own.
    stack.tmux.world().metadata.insert(
        "s_1".into(),
        json!({ "project_id": project, "agent_profile": "x" }),
    );
    let target = json!({ "project": project });
    let pinned = stack
        .ok(facade::PIN_ID, pin(target.clone(), json!("personal")))
        .await;
    assert_eq!(pinned["account"], "personal");
    assert_eq!(pinned["effective"]["source"], "project");
    let told = stack
        .event("for the project's pin", |event| event["change"] == "pins")
        .await;
    assert_eq!(told["account"], "personal");
    let session = json!({ "conversation": "s_1" });
    for (account, stored, effective, source) in [
        (json!("client"), json!("client"), "client", "conversation"),
        (json!("global"), json!("global"), "default", "default"),
        (Value::Null, Value::Null, "personal", "project"),
    ] {
        let answer = stack
            .ok(facade::PIN_ID, pin(session.clone(), account.clone()))
            .await;
        assert_eq!(answer["account"], account);
        assert_eq!(
            answer["effective"],
            json!({ "account": effective, "source": source, "project_id": project })
        );
        let world = stack.tmux.world();
        assert_eq!(world.metadata["s_1"]["claude_account"], stored);
        assert_eq!(world.metadata["s_1"]["agent_profile"], "x");
    }

    // Where a window opened in the project's folder goes.
    let resolve = |path: String| json!({ "harness": "claude-code", "folder": path });
    let inside = folder.join("api").to_string_lossy().into_owned();
    let answer = stack.ok(facade::RESOLVE_ID, resolve(inside.clone())).await;
    assert_eq!(
        answer,
        json!({ "account": "personal", "source": "project", "project_id": project })
    );
    let answer = stack.ok(facade::RESOLVE_ID, resolve("/".into())).await;
    assert_eq!(answer, json!({ "account": "global", "source": "default" }));

    stack.tmux.world().sessions = json!([session_with_pane("%5", "client")]);
    let window = json!({ "window": "%5" });
    let moved = stack
        .ok(facade::PIN_ID, pin(window.clone(), json!("client")))
        .await;
    assert_eq!(moved["state"], "moved");
    assert_eq!(moved["effective"]["source"], "window");
    let pins = stack.ok(facade::PINS_ID, json!({})).await;
    let pins = pins["pins"].as_array().unwrap();
    assert_eq!(pins.len(), 2);
    assert_eq!(pins[0]["target"]["name"], "Acme");
    assert_eq!(
        pins[1],
        json!({ "harness": "claude-code", "account": "client", "target": { "kind": "window",
            "id": "%5", "name": "api", "folder": "/srv/acme", "session": "acme" } })
    );
    let follows = stack
        .ok(facade::PIN_ID, pin(window.clone(), json!("global")))
        .await;
    assert_eq!(follows["effective"]["account"], "default");
    let calls = stack.tmux.calls("tmux::panes::account");
    assert_eq!(calls[1]["over_project"], true);

    let back = stack.ok(facade::PIN_ID, pin(target, Value::Null)).await;
    assert_eq!(back["effective"]["source"], "default");
    let answer = stack.ok(facade::RESOLVE_ID, resolve(inside)).await;
    assert_eq!(
        answer,
        json!({ "account": "global", "source": "default", "project_id": project })
    );
    for (payload, code) in [
        (
            pin(json!({ "window": "%9" }), Value::Null),
            "unknown_target",
        ),
        (
            pin(json!({ "project": "prj_x" }), Value::Null),
            "unknown_target",
        ),
        (
            pin(json!({ "conversation": "s_x" }), Value::Null),
            "unknown_target",
        ),
        (pin(session.clone(), json!("nope")), "unknown_account"),
        (pin(json!({}), Value::Null), "invalid_input"),
        (
            json!({ "harness": "claude-code", "target": session }),
            "invalid_input",
        ),
        (
            json!({ "harness": "codex", "target": session, "account": null }),
            "not_supported",
        ),
    ] {
        assert_eq!(stack.err(facade::PIN_ID, payload).await["code"], code);
    }
    stack.finish();
}

fn session_with_pane(pane: &str, account: &str) -> Value {
    json!({ "id": "$1", "name": "acme", "created_at_ms": 1, "activity_at_ms": 1, "attached": 0,
        "console_attached": 0, "windows": [{ "id": "@1", "index": 0, "name": "api",
            "active": true, "activity_at_ms": 1, "bell": false, "zoomed": false, "panes": [{
                "id": pane, "index": 0, "active": true, "pid": 10, "command": "claude",
                "cwd": "/srv/acme", "title": "api", "width": 80, "height": 24, "dead": false,
                "ports": [], "claude": { "account": account, "config_dir": "~/x",
                    "follow": "pinned", "skip_permissions": false, "movable": true } }] }] })
}

#[tokio::test(flavor = "multi_thread")]
async fn accounts_are_changed_and_removed_through_tmux() {
    let Some(stack) = stack().await else { return };
    let of = |fields: Value| {
        let mut payload = json!({ "harness": "claude-code", "account": "personal" });
        for (field, value) in fields.as_object().unwrap() {
            payload[field] = value.clone();
        }
        payload
    };
    let renamed = stack
        .ok(facade::UPDATE_ID, of(json!({ "name": "Home" })))
        .await;
    assert_eq!(renamed["name"], "Home");
    assert_eq!(renamed["builtin"], false);
    assert_eq!(
        stack.tmux.calls("tmux::accounts::update"),
        [json!({ "account": "personal", "name": "Home" })]
    );
    let removed = stack.ok(facade::REMOVE_ID, of(json!({}))).await;
    assert_eq!(removed["removed"], true);
    let again = stack.ok(facade::REMOVE_ID, of(json!({}))).await;
    assert_eq!(again["removed"], false);
    let default = json!({ "harness": "claude-code", "account": "default" });
    let error = stack.err(facade::REMOVE_ID, default).await;
    assert_eq!(error["code"], "failed");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("global account")
    );

    let rules = json!({ "harness": "claude-code", "mode": "switch", "at": "limit" });
    let rules = stack.ok(facade::RULES_ID, rules).await;
    assert_eq!(rules["mode"], "switch");
    assert_eq!(rules["order"], json!(["personal"]));
    let dismiss = json!({ "harness": "claude-code", "suggestion": "sg_1" });
    assert_eq!(stack.ok(facade::DISMISS_ID, dismiss).await, json!({}));
    stack.finish();
}

// Prevents: a client offered a sign-in this tmux can't do, or told to try it
// again.
#[tokio::test(flavor = "multi_thread")]
async fn a_tmux_too_old_to_sign_in_asks_for_an_update() {
    let Some(stack) = stack_without("tmux::accounts::login_start").await else {
        return;
    };
    let deps = &stack.harness;
    // A registry read before tmux joined proves nothing.
    let other = harness::clients::FunctionDescriptor {
        function_id: "state::get".into(),
        namespace: "default".into(),
        description: None,
        parameters: None,
    };
    harness::discovery::apply(&deps.functions, vec![other]).await;
    assert_eq!(stack.family().await["can"]["add"], true);
    harness::discovery::refresh(&deps.iii, &deps.functions, 5_000).await;
    let family = stack.family().await;
    assert_eq!(family["state"], "ready");
    assert_eq!(family["sign_in"], json!([]));
    assert_eq!(family["can"]["add"], false);
    let start = json!({ "harness": "claude-code", "account": "client" });
    let error = stack.err(facade::SIGN_IN_START_ID, start).await;
    assert_eq!(error["code"], "not_supported");
    assert_eq!(error.get("retry"), None);
    assert!(error["message"].as_str().unwrap().contains("update it"));
    stack.finish();
}

// Prevents: the accounts screen failing, or a project's pin unreadable,
// where there is no tmux.
#[tokio::test(flavor = "multi_thread")]
async fn without_tmux_the_family_says_so() {
    let Some(stack) = stack().await else { return };
    stack.tmux.iii.shutdown_async().await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while stack.family().await["state"] != "install" {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let list = stack.ok(facade::LIST_ID, json!({})).await;
    assert_eq!(list["harnesses"].as_array().unwrap().len(), 1);
    assert_eq!(list["harnesses"][0]["can"]["add"], false);
    let start = json!({ "harness": "claude-code", "client_ref": "phone-1" });
    let error = stack.err(facade::SIGN_IN_START_ID, start).await;
    assert_eq!(error["code"], "owner_unavailable");
    assert_eq!(error["retry"], true);
    assert_eq!(
        stack.ok(facade::PINS_ID, json!({})).await,
        json!({ "pins": [] })
    );
    assert_eq!(
        stack.ok(facade::USAGE_READ_ID, json!({})).await,
        json!({ "harnesses": [] })
    );
    let folder = json!({ "harness": "claude-code", "folder": "/srv/acme" });
    assert_eq!(
        stack.ok(facade::RESOLVE_ID, folder).await["account"],
        "global"
    );
    drop(stack.harness);
}

// Prevents: a sign-in under way told as over by an overview written before
// it started, or a lost one never told.
#[tokio::test(flavor = "multi_thread")]
async fn only_tmuxs_own_answer_ends_a_sign_in_it_no_longer_lists() {
    let Some(stack) = stack().await else { return };
    let before = stack.tmux.overview(now_ms() - 5_000);
    let _observing = stack.observe().await;
    let login = stack.start("phone-1").await;
    let state = || {
        let list = stack.family();
        async move { list.await["sign_ins"][0]["state"].clone() }
    };
    stack.event("for the start", |_| true).await;
    // Late, then not late but written just before tmux listed it.
    stack.tmux.deliver(before.clone()).await;
    let mut newest = before;
    for part in ["sessions", "usage"] {
        newest[part]["generated_at_ms"] = json!(now_ms() + 1);
    }
    stack.tmux.deliver(newest).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(state().await, "waiting");

    // Cancelled by someone who calls tmux itself.
    let payload = json!({ "login_id": login["login_id"] });
    stack.ok("tmux::accounts::login_cancel", payload).await;
    let told = stack
        .event("for its end", |event| event["state"] == "failed")
        .await;
    assert_eq!(told["login_id"], login["login_id"]);
    let ended = stack.status(&login).await.unwrap();
    assert_eq!(ended["problem"]["code"], "gone");
    stack.finish();
}

// Prevents: a sign-in finished in the computer's browser lost because the
// client that started it went away.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_finished_in_the_browser_is_completed_with_nobody_asking() {
    let Some(stack) = stack().await else { return };
    let payload = json!({ "harness": "claude-code", "account": "client", "browser": "host",
        "make_default": true });
    let login = stack.ok(facade::SIGN_IN_START_ID, payload).await;
    {
        let mut world = stack.tmux.world();
        world.end(login["login_id"].as_str().unwrap(), "done", Value::Null);
        world.signs_in("client");
    }
    stack
        .tmux
        .wait("the default account asked for", |tmux| {
            !tmux.calls("tmux::accounts::global").is_empty()
        })
        .await;
    let done = stack.status(&login).await.unwrap();
    assert_eq!(done["result"]["account"], "client");
    assert_eq!(stack.tmux.calls("tmux::accounts::global").len(), 1);
    stack.finish();
}

// Prevents: "cancelled" said of an account that is signed in, or a cancel
// told as a failure.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_says_how_the_sign_in_really_ended() {
    let Some(stack) = stack().await else { return };
    let cancel = |login: &Value| {
        let payload = json!({ "harness": "claude-code", "login_id": login["login_id"] });
        stack.ok(facade::SIGN_IN_CANCEL_ID, payload)
    };
    // It finished as the cancel reached tmux: signed in, and it stays, but
    // the person who gave it up gets no new default account.
    stack.tmux.world().lands_as_cancelled = true;
    let payload = json!({ "harness": "claude-code", "client_ref": "phone-1",
        "make_default": true });
    let login = stack.ok(facade::SIGN_IN_START_ID, payload).await;
    assert_eq!(cancel(&login).await, json!({ "state": "done" }));
    let done = stack.status(&login).await.unwrap();
    assert_eq!(done["result"]["email"], "ana@team.example");
    assert_eq!(done["result"]["default"], false);
    assert!(stack.tmux.calls("tmux::accounts::global").is_empty());

    // A code is being checked, on an account signed in before: only the
    // answer to the code tells the two apart.
    stack
        .tmux
        .world()
        .slow
        .insert("tmux::accounts::login_code", Duration::from_millis(500));
    for (nth, state) in ["cancelled", "done"].into_iter().enumerate() {
        stack.tmux.world().lands_as_cancelled = state == "done";
        let payload = json!({ "harness": "claude-code", "account": "personal" });
        let login = stack.ok(facade::SIGN_IN_START_ID, payload).await;
        let (typed, cancelled) = tokio::join!(stack.input(&login, "demo-ok#x"), async {
            stack
                .tmux
                .wait("the code passed on", |tmux| {
                    tmux.calls("tmux::accounts::login_code").len() > nth
                })
                .await;
            cancel(&login).await
        });
        match typed {
            Ok(done) => assert_eq!(done["state"], state),
            Err(error) => assert_eq!((error["code"].as_str(), state), (Some("gone"), "cancelled")),
        }
        assert_eq!(cancelled, json!({ "state": state }));
        assert_eq!(stack.status(&login).await.unwrap()["state"], state);
    }
    tokio::time::sleep(LINGER + Duration::from_millis(500)).await;
    assert!(stack.tmux.has("account-4") && stack.tmux.has("personal"));

    // Claude Code saves the sign-in after all, seconds later: the account
    // made for it goes as the cancel said.
    let login = stack.start("phone-2").await;
    stack.tmux.world().held = 1;
    assert_eq!(cancel(&login).await, json!({ "state": "cancelled" }));
    stack.tmux.world().signs_in("account-5");
    stack
        .tmux
        .wait("the account removed", |tmux| !tmux.has("account-5"))
        .await;
    stack.finish();
}

// Prevents: an account nobody asked for left behind by an answer lost on
// its way.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_made_without_a_readable_answer_goes_again() {
    let Some(stack) = stack().await else { return };
    stack.tmux.world().garbled = true;
    let payload = json!({ "harness": "claude-code", "client_ref": "phone-1", "name": "Team" });
    let error = stack.err(facade::SIGN_IN_START_ID, payload.clone()).await;
    assert_eq!(error["code"], "failed");
    assert_eq!(stack.tmux.calls("tmux::accounts::add").len(), 1);
    stack
        .tmux
        .wait("the account removed", |tmux| !tmux.has("team"))
        .await;
    assert!(stack.tmux.calls("tmux::accounts::login_start").is_empty());
    stack.finish();
}

// Prevents: "signed in" with no name and the wrong default account because
// tmux missed one question.
#[tokio::test(flavor = "multi_thread")]
async fn a_finished_sign_in_is_read_again_until_tmux_answers() {
    let Some(stack) = stack().await else { return };
    let whole = |default: bool| {
        json!({ "account": "account-4", "created": true, "default": default,
            "name": "Account 4", "email": "ana@team.example", "plan": "team" })
    };
    let login = stack.start("phone-1").await;
    stack.tmux.world().claude["global"] = json!("account-4");
    stack
        .tmux
        .world()
        .slow
        .insert("tmux::accounts::login_code", Duration::from_millis(100));
    let failing = |times: u32| {
        let mut world = stack.tmux.world();
        world.failing.insert("tmux::accounts::list", times);
    };
    // The watch may take some of the failures: fewer for the sign-in.
    failing(2);
    let done = stack.input(&login, "demo-ok#x").await.unwrap();
    assert_eq!(done["result"], whole(true));

    // Never read: as the code's own answer had it.
    stack.tmux.world().claude["global"] = json!("default");
    let login = stack.start("phone-2").await;
    failing(1_000);
    let done = stack.input(&login, "demo-ok#x").await.unwrap();
    assert_eq!(done["result"]["name"], "Account 5");
    assert_eq!(done["result"]["email"], "ana@team.example");
    failing(0);
    stack.finish();
}

// Prevents: the account removed while its new link is on the way.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_link_on_its_way_keeps_the_account() {
    let Some(stack) = stack().await else { return };
    let login = stack.start("phone-1").await;
    stack.input(&login, "bad#x").await.unwrap_err();
    stack
        .tmux
        .world()
        .slow
        .insert("tmux::accounts::login_start", LINGER * 2);
    let retry = json!({ "harness": "claude-code", "account": "account-4" });
    let second = stack.ok(facade::SIGN_IN_START_ID, retry).await;
    assert!(stack.tmux.calls("tmux::accounts::remove").is_empty());
    let done = stack.input(&second, "demo-ok#x").await.unwrap();
    assert_eq!(done["result"]["created"], true);

    // One that doesn't come lets it go.
    stack.tmux.world().slow.clear();
    let login = stack.start("phone-2").await;
    stack.input(&login, "bad#x").await.unwrap_err();
    {
        let mut world = stack.tmux.world();
        world
            .slow
            .insert("tmux::accounts::login_start", LINGER + LINGER / 2);
        world.failing.insert("tmux::accounts::login_start", 1);
    }
    let retry = json!({ "harness": "claude-code", "account": "account-5" });
    let error = stack.err(facade::SIGN_IN_START_ID, retry).await;
    assert_eq!(error["message"], "tmux is busy.");
    stack
        .tmux
        .wait("the account removed", |tmux| !tmux.has("account-5"))
        .await;
    stack.finish();
}

// Prevents: a replaced sign-in told as one that failed.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_sign_in_of_an_account_replaces_the_first() {
    let Some(stack) = stack().await else { return };
    let payload = json!({ "harness": "claude-code", "account": "client" });
    let first = stack.ok(facade::SIGN_IN_START_ID, payload.clone()).await;
    let slow = Duration::from_millis(400);
    stack
        .tmux
        .world()
        .slow
        .insert("tmux::accounts::login_start", slow);
    // Somebody follows the first one while tmux starts the second.
    let (second, meanwhile) = tokio::join!(stack.ok(facade::SIGN_IN_START_ID, payload), async {
        tokio::time::sleep(slow / 2).await;
        stack.status(&first).await.unwrap()["state"].clone()
    });
    assert_eq!(meanwhile, "waiting");
    let replaced = stack.status(&first).await.unwrap();
    assert_eq!(replaced["state"], "cancelled");
    assert_eq!(replaced.get("url"), None);
    assert_eq!(stack.status(&second).await.unwrap()["state"], "waiting");
    stack.finish();
}

// Prevents: a family that vanishes from the list, or "no such family", when
// tmux only failed to answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_family_tmux_fails_to_read_says_so_and_the_others_answer() {
    let Some(stack) = stack().await else { return };
    stack.tmux.world().failing.insert("tmux::usage::read", 2);
    let list = stack.ok(facade::LIST_ID, json!({})).await;
    assert_eq!(list["harnesses"][0]["state"], "ready");
    let codex = &list["harnesses"][1];
    assert_eq!(codex["id"], "codex");
    assert_eq!(codex["state"], "unavailable");
    assert_eq!(codex["error"]["message"], "tmux is busy.");
    let named = json!({ "harness": "codex" });
    let list = stack.ok(facade::LIST_ID, named.clone()).await;
    assert_eq!(list["harnesses"][0]["error"], codex["error"]);

    // No reading is no family.
    stack.tmux.world().codex = Value::Null;
    let list = stack.ok(facade::LIST_ID, json!({})).await;
    assert_eq!(list["harnesses"].as_array().unwrap().len(), 1);
    let error = stack.err(facade::LIST_ID, named).await;
    assert_eq!(error["code"], "unknown_harness");
    stack.finish();
}

// Prevents: an account's folder deleted under the Claude Code of a Chat
// turn, which tmux does not see.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_a_turn_runs_on_keeps_its_folder() {
    let Some(stack) = stack().await else { return };
    let turn = |status: &str| {
        // A sub-agent's: no conversation counts change for the other tests.
        serde_json::from_value(json!({
            "turn_id": "t_1", "session_id": "s_sub", "status": status, "step": 0,
            "turn_count": 0, "depth": 1, "account": { "id": "client", "source": "session" },
            "options": { "model": "m", "max_turns": 16 }, "created_at": 1, "updated_at": 1,
        }))
        .unwrap()
    };
    let write = async |status: &str| {
        harness::state::put_turn(&stack.harness.iii, &turn(status), 2_000)
            .await
            .unwrap();
    };
    let payload = |delete_files: bool| {
        json!({ "harness": "claude-code", "account": "client",
        "delete_files": delete_files })
    };
    write("awaiting_functions").await;
    let error = stack.err(facade::REMOVE_ID, payload(true)).await;
    assert_eq!(error["code"], "in_use");
    assert_eq!(error["retry"], true);
    assert!(stack.tmux.calls("tmux::accounts::remove").is_empty());
    write("completed").await;
    let removed = stack.ok(facade::REMOVE_ID, payload(true)).await;
    assert_eq!(removed["removed"], true);

    // Its folder kept, a turn may go on.
    write("running").await;
    stack.tmux.world().claude = fixture("tmux.accounts.list.json");
    let removed = stack.ok(facade::REMOVE_ID, payload(false)).await;
    assert_eq!(removed["removed"], true);
    write("completed").await;
    stack.finish();
}
