//! `harness::accounts::*` (harness-hub W1) against a real engine and a
//! stand-in tmux worker (iii 0.28 or later, as `isolated_engine_028` finds
//! it; skipped without one, but not in CI). The stand-in checks every call
//! it gets, and every answer it gives, against tmux's golden schemas, so the
//! facade is held to tmux's wire as it is.

// The shared crate's demo owner, as it is.
#[path = "../../crates/harness-accounts/examples/demo-owner/acme.rs"]
mod acme;
#[path = "support/engine.rs"]
mod engine;
#[path = "accounts_engine/owners.rs"]
mod owners;
#[path = "accounts_engine/switch_now.rs"]
mod switch_now;

use engine::{Engine, isolated_engine_028, worker_options};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use harness::accounts_facade::conversations::Removal;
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
/// How long after a cancel Claude Code may still save a sign-in it checks.
const CHECKED: Duration = Duration::from_millis(1_000);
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

/// tmux's golden schema of `function_id`, when it has one.
fn golden(function_id: &str) -> Option<Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tmux/tests/golden/schemas")
        .join(format!("{}.json", function_id.replace("::", ".")));
    let text = std::fs::read_to_string(path).ok()?;
    Some(serde_json::from_str(&text).unwrap())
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
    /// The sessions outside tmux a switch that waits names
    /// (`waiting_for_sessions`).
    waiting_sessions: Value,
    /// The windows a switch that waits names (`waiting_for`).
    waiting_panes: Value,
    /// The harness that runs a session, as session-manager stores it.
    harness_of: BTreeMap<String, String>,
    /// How long a function takes before it answers.
    slow: BTreeMap<&'static str, Duration>,
    /// How long after what it did, and the feed's word of it.
    late: BTreeMap<&'static str, Duration>,
    /// Functions that answer once they are out of here.
    holds: BTreeSet<&'static str>,
    /// How many more calls of a function fail.
    failing: BTreeMap<&'static str, u32>,
    /// Functions that do as told and answer what no reader understands.
    garbled: BTreeSet<&'static str>,
    /// A switch is refused with an answer that doesn't say so.
    deaf: bool,
    /// As tmux's daemon: a pending switch shows what holds it now in the
    /// list, and goes through there once nothing does.
    finishes: bool,
    /// The sign-in cancelled next has just finished: its account has it,
    /// and so will the answer to its code.
    lands_as_cancelled: bool,
    landed: Option<Value>,
    /// A code being checked is not answered with the cancel.
    outlives: bool,
    /// The next code accepted signs somebody in on an account tmux can't
    /// tell (`failed` with `unreadable`).
    unplaced: bool,
    /// What tmux answers, one after the other, to removals that ask it to
    /// keep an account that may hold a sign-in.
    keeps: Vec<&'static str>,
    /// The project a window's folder is in, and its account.
    project: Option<(&'static str, &'static str)>,
    /// What an older tmux doesn't take (`<function>.<field>`), and behaves
    /// as without.
    older: BTreeSet<String>,
    /// The next sign-in cancelled had signed somebody in on an account tmux
    /// can't tell: it stays listed, `failed` with `unreadable`.
    unplaced_as_cancelled: bool,
    /// tmux's accounts can't be read once a code is taken.
    blind_after_code: bool,
    /// The next code accepted is another account's.
    lands_on: Option<&'static str>,
    /// The state worker's store, by scope and key.
    state: BTreeMap<(String, String), Value>,
    /// Its writes and deletions answer an error, having done it.
    state_fails: bool,
    /// They answer one, and nothing is done.
    state_refuses: bool,
    link_ms: u64,
    /// The time of the last overview.
    told_ms: u64,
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
    /// tmux without `missing`, as a version before it was, a list of: a
    /// function; a field of one (`<function>.<field>`), not in its schema
    /// and not taken; or `<function>.?`, registered with a schema that names
    /// no field, as the engine may tell nothing of what it takes.
    async fn start(engine: &Engine, missing: &str) -> Self {
        let missing: Vec<&str> = missing.split(',').filter(|it| !it.is_empty()).collect();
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
            waiting_sessions: json!([]),
            waiting_panes: json!(["%7"]),
            harness_of: BTreeMap::new(),
            slow: BTreeMap::new(),
            late: BTreeMap::new(),
            holds: BTreeSet::new(),
            failing: BTreeMap::new(),
            garbled: BTreeSet::new(),
            deaf: false,
            finishes: false,
            lands_as_cancelled: false,
            landed: None,
            outlives: false,
            unplaced: false,
            keeps: Vec::new(),
            project: None,
            older: BTreeSet::new(),
            unplaced_as_cancelled: false,
            blind_after_code: false,
            lands_on: None,
            state: BTreeMap::new(),
            state_fails: false,
            state_refuses: false,
            link_ms: 600_000,
            told_ms: 0,
            ended: BTreeMap::new(),
            broken: Vec::new(),
        };
        let mut world = world;
        world.older = missing
            .iter()
            .filter(|it| it.contains('.') && !it.ends_with(".?"))
            .map(|it| it.to_string())
            .collect();
        let tmux = Self {
            world: Arc::new(Mutex::new(world)),
            iii: register_worker(&engine.url, worker_options("tmux")),
        };
        for id in TMUX.into_iter().filter(|id| !missing.contains(id)) {
            if id == "tmux::on-changed" {
                tmux.iii.register_function(
                    id,
                    RegisterFunction::new(|event: Value| Ok::<Value, Error>(event)).private(),
                );
                continue;
            }
            let fake = tmux.clone();
            let mut registration = RegisterFunction::new_async(move |payload: Value| {
                let fake = fake.clone();
                async move { fake.serve(id, payload).await }
            });
            // What it takes, as the engine describes it to the harness.
            if let Some(mut schema) = golden(id).map(|golden| golden["request_schema"].clone()) {
                for missing in &missing {
                    let field = missing
                        .strip_prefix(id)
                        .and_then(|rest| rest.strip_prefix('.'));
                    match field {
                        Some("?") => schema = json!({ "type": "object" }),
                        Some(field) => {
                            let properties = schema.get_mut("properties");
                            if let Some(properties) = properties.and_then(Value::as_object_mut) {
                                properties.remove(field);
                            }
                        }
                        None => {}
                    }
                }
                registration = registration.request_format(schema);
            }
            tmux.iii.register_function(id, registration);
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
        for id in [
            "state::set",
            "state::delete",
            "state::get",
            "state::list_keys",
            "harness::state::get",
            "harness::state::list",
        ] {
            let fake = tmux.clone();
            tmux.iii.register_function(
                id,
                RegisterFunction::new(move |payload: Value| fake.store(id, &payload)),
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
        self.held(id, &payload).await;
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
        let (late, garbled) = {
            let world = self.world();
            (world.late.get(id).copied(), world.garbled.contains(id))
        };
        if let Some(late) = late {
            tokio::time::sleep(late).await;
        }
        if garbled {
            return Ok(json!({ "made": true }));
        }
        answer.map_err(Error::Handler)
    }

    /// Wait while `id` is held. A code being checked is `checking` in the
    /// list meanwhile, and its answer comes at once when its sign-in is
    /// cancelled, as tmux's does.
    async fn held(&self, id: &str, payload: &Value) {
        let login_id = payload["login_id"].as_str().unwrap_or_default();
        let checks = id == "tmux::accounts::login_code";
        while self.world().holds.contains(id) {
            if checks {
                let mut world = self.world();
                let outlives = world.outlives;
                match world.login(login_id) {
                    Some(login) if login["state"] == "waiting_code" => {
                        login["state"] = json!("checking");
                    }
                    Some(_) => {}
                    None if outlives => {}
                    None => return,
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn hold(&self, id: &'static str) {
        self.world().holds.insert(id);
    }

    fn release(&self, id: &'static str) {
        self.world().holds.remove(id);
    }

    /// The state worker.
    fn store(&self, id: &str, payload: &Value) -> Result<Value, Error> {
        let text = |field: &str| payload[field].as_str().unwrap_or_default().to_string();
        let (scope, key) = (text("scope"), text("key"));
        let mut world = self.world();
        let writes = matches!(id, "state::set" | "state::delete");
        if writes && world.state_refuses {
            return Err(Error::Handler("the state is read-only".into()));
        }
        let in_scope = world.state.iter().filter(|((of, _), _)| *of == scope);
        Ok(match id {
            "state::set" | "state::delete" => {
                if id == "state::set" {
                    let value = payload["value"].clone();
                    world.state.insert((scope, key), value);
                } else {
                    world.state.remove(&(scope, key));
                }
                if world.state_fails {
                    return Err(Error::Handler("the disk is full".into()));
                }
                json!({})
            }
            "state::list_keys" => {
                let keys: Vec<&String> = in_scope.map(|((_, key), _)| key).collect();
                json!({ "keys": keys })
            }
            "harness::state::list" => {
                let values: Vec<&Value> = in_scope.map(|(_, value)| value).collect();
                json!(values)
            }
            _ => world
                .state
                .get(&(scope, key))
                .cloned()
                .unwrap_or(Value::Null),
        })
    }

    /// The live feed, as tmux sends it: when observed, after a change.
    async fn tell(&self) {
        let at_ms = {
            let mut world = self.world();
            // Two of one moment have no order, and iii may change it.
            world.told_ms = now_ms().max(world.told_ms + 1);
            world.told_ms
        };
        self.deliver(self.overview(at_ms)).await;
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
        let metadata = metadata.clone();
        let mut meta = json!({ "session_id": session_id, "title": "Acme", "metadata": metadata });
        if let Some(harness) = world.harness_of.get(session_id) {
            meta["harness"] = json!(harness);
        }
        json!({ "meta": meta })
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

    /// How often `account` was asked to be removed.
    fn removals_of(&self, account: &str) -> usize {
        let removals = self.calls("tmux::accounts::remove");
        let of = removals.iter().filter(|call| call["account"] == account);
        of.count()
    }

    fn looks(&self) -> usize {
        self.calls("tmux::accounts::list").len()
    }

    /// Wait until its accounts are listed `more` times from now on.
    async fn looked_at(&self, more: usize) {
        let before = self.looks();
        self.wait("looked at", |tmux| tmux.looks() >= before + more)
            .await;
    }

    async fn wait(&self, what: &str, holds: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !holds(self) {
            assert!(Instant::now() < deadline, "never: {what}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// `family`'s account `id`, as `list` or `usage::read` shows it.
fn row<'a>(family: &'a Value, id: &str) -> &'a Value {
    let mut accounts = family["accounts"].as_array().unwrap().iter();
    let found = accounts.find(|account| account["id"] == id);
    found.unwrap_or_else(|| panic!("no account {id} in {family}"))
}

/// Told after `other`.
fn newer(event: &Value, other: &Value) -> bool {
    event["revision"].as_u64() > other["revision"].as_u64()
}

impl World {
    fn index(&self, account: &str) -> Option<usize> {
        let accounts = self.claude["accounts"].as_array().unwrap();
        accounts.iter().position(|found| found["id"] == account)
    }

    fn account(&mut self, id: &str) -> &mut Value {
        let index = self.index(id).unwrap();
        &mut self.claude["accounts"][index]
    }

    /// A change of its own, that no test makes otherwise ([`is_use`]).
    fn use_some(&mut self) {
        let used = &mut self.account("default")["usage"]["five_hour"]["used_percent"];
        *used = json!(used.as_f64().unwrap() + 0.5);
    }

    fn login(&mut self, login_id: &str) -> Option<&mut Value> {
        let logins = self.claude["logins"].as_array_mut().unwrap();
        logins
            .iter_mut()
            .find(|login| login["login_id"] == login_id)
    }

    /// `account` signed in: its folder holds Claude Code's new sign-in.
    fn signs_in(&mut self, account: &str) {
        let found = self.account(account);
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
                if self.finishes && !self.claude["pending_global"].is_null() {
                    if self.busy {
                        self.claude["pending_global"]["waiting_for"] = self.waiting_panes.clone();
                        self.claude["pending_global"]["waiting_for_sessions"] =
                            self.waiting_sessions.clone();
                    } else {
                        self.claude["global"] = self.claude["pending_global"]["account"].clone();
                        self.claude["pending_global"] = Value::Null;
                    }
                }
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
                        "It is the default account: make another account the default first.".into(),
                    );
                }
                if payload["only_if_signed_out"] == true && !self.keeps.is_empty() {
                    let code = self.keeps.remove(0);
                    return Err(coded(code, "It may hold a sign-in, so it was not removed."));
                }
                if payload["delete_files"] == true && self.held > 0 {
                    self.held -= 1;
                    return Err("A sign-in runs there.".into());
                }
                let Some(index) = self.index(&account) else {
                    return Err(format!("There is no Claude Code account \"{account}\"."));
                };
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
                let (sessions, panes) = if waiting {
                    (self.waiting_sessions.clone(), self.waiting_panes.clone())
                } else {
                    (json!([]), json!([]))
                };
                if self.deaf {
                } else if waiting {
                    self.claude["pending_global"] = json!({ "account": account, "by": "person",
                        "waiting_for": panes, "waiting_for_sessions": sessions, "at_ms": now_ms() });
                } else {
                    self.claude["global"] = json!(account);
                    self.claude["pending_global"] = Value::Null;
                }
                Ok(json!({ "global": self.claude["global"],
                    "state": if waiting { "waiting" } else { "switched" }, "following": 2,
                    "restarted": [], "after_turn": [],
                    "waiting_for": panes, "waiting_for_sessions": sessions }))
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
                if self
                    .older
                    .contains("tmux::accounts::login_code.secret_code")
                    && payload.get("code").is_none()
                {
                    // As its SDK says it of a payload it can't read.
                    return Err("Serialization error: missing field `code`".into());
                }
                let code = match (payload["secret_code"].as_str(), payload["code"].as_str()) {
                    (Some(code), None) | (None, Some(code)) => code,
                    _ => return Err(coded("invalid_code", "One of secret_code and code.")),
                };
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
                if std::mem::take(&mut self.unplaced) {
                    let error = json!({ "code": "failed",
                        "message": "Signed in on ~/.claude, but the worker could not take that sign-in in yet." });
                    self.end(&login_id, "failed", error.clone());
                    self.login(&login_id).unwrap()["unreadable"] = json!(true);
                    if std::mem::take(&mut self.blind_after_code) {
                        self.failing.insert("tmux::accounts::list", u32::MAX);
                    }
                    return Err(error.to_string());
                }
                self.end(&login_id, "done", Value::Null);
                if std::mem::take(&mut self.blind_after_code) {
                    self.failing.insert("tmux::accounts::list", u32::MAX);
                }
                let account = self.lands_on.take().unwrap_or(&account).to_string();
                self.login(&login_id).unwrap()["landed_on"] = json!(account);
                self.signs_in(&account);
                let index = self.index(&account).unwrap();
                Ok(json!({ "state": "done", "account": self.claude["accounts"][index] }))
            }
            "tmux::accounts::login_cancel" => {
                if std::mem::take(&mut self.unplaced_as_cancelled) {
                    let error = json!({ "code": "failed",
                        "message": "Signed in on ~/.claude, but the worker could not take that sign-in in yet." });
                    self.end(&login_id, "failed", error);
                    self.login(&login_id).unwrap()["unreadable"] = json!(true);
                    return Ok(json!({}));
                }
                if std::mem::take(&mut self.lands_as_cancelled) {
                    let login = self.login(&login_id).unwrap().clone();
                    self.signs_in(login["account"].as_str().unwrap());
                    self.landed = Some(login);
                }
                self.drop_login(|login| login["login_id"] != login_id);
                Ok(json!({}))
            }
            "tmux::panes::account" => Ok(if account == "global" {
                match self.project {
                    Some((project, pinned)) if payload["over_project"] == false => {
                        json!({ "state": "moved", "account": pinned, "pinned_by": "project",
                            "project_id": project })
                    }
                    _ => json!({ "state": "following", "account": self.claude["global"] }),
                }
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

/// Whether `event` tells [`World::use_some`], and nothing else.
fn is_use(event: &Value) -> bool {
    event["change"] == "usage" && event["account"] == "default"
}

/// The harness, a client of it, and tmux on one engine.
struct Stack {
    tmux: Tmux,
    harness: Arc<Deps>,
    client: IIIClient,
    events: Arc<Mutex<Vec<Value>>>,
    dir: tempfile::TempDir,
    engine: Engine,
}

fn quick() -> Timings {
    Timings {
        coalesce: Duration::from_millis(150),
        ended_kept: LINGER,
        removal_retries: vec![Duration::from_millis(200), Duration::from_millis(300)],
        status_poll: Duration::from_millis(100),
        watch_poll: Duration::from_millis(100),
        code_answer: Duration::from_millis(500),
        check_grace: CHECKED,
        stop_grace: Duration::from_millis(400),
        describe_again: Duration::from_millis(300),
        now_again: vec![Duration::from_millis(100), Duration::from_millis(200)],
        now_within: Duration::from_secs(80),
    }
}

async fn stack() -> Option<Stack> {
    stack_with("", quick()).await
}

/// On a tmux without the function `missing`, with other clocks.
async fn stack_with(missing: &str, timings: Timings) -> Option<Stack> {
    let engine = isolated_engine_028().await?;
    let tmux = Tmux::start(&engine, missing).await;
    Some(with_harness(engine, tmux, timings).await)
}

async fn with_harness(engine: Engine, tmux: Tmux, timings: Timings) -> Stack {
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
    deps.accounts_facade = Hub::with_timings(timings);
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
        engine,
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

    /// The engine let go of the function of a worker that left: registered by
    /// another one before that, it goes with the first.
    async fn once_nobody_s(&self, function_id: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let nobody_s = format!("Function {function_id} not found in namespace");
        loop {
            let request = CallRequest {
                function_id: function_id.into(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(1_000),
            };
            match self.client.call(request).await {
                Err(error) if error.to_string().contains(&nobody_s) => return,
                other => assert!(Instant::now() < deadline, "{function_id}: {other:?}"),
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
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
            "secret_value": value });
        self.call(facade::SIGN_IN_INPUT_ID, payload).await
    }

    async fn cancel(&self, login: &Value) -> Value {
        let payload = json!({ "harness": "claude-code", "login_id": login["login_id"] });
        self.ok(facade::SIGN_IN_CANCEL_ID, payload).await["state"].clone()
    }

    /// A sign-in told as over, and how.
    async fn ended(&self, login: &Value) -> Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let sign_in = self.status(login).await.unwrap();
            if !matches!(sign_in["state"].as_str(), Some("waiting" | "checking")) {
                return sign_in;
            }
            assert!(
                Instant::now() < deadline,
                "never over: {}",
                sign_in["state"]
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// `value` typed, and `then` done once tmux checks it.
    async fn while_checked<T>(
        &self,
        login: &Value,
        value: &str,
        then: impl Future<Output = T>,
    ) -> (Result<Value, Value>, T) {
        let before = self.tmux.calls("tmux::accounts::login_code").len();
        self.tmux.hold("tmux::accounts::login_code");
        let both = tokio::join!(self.input(login, value), async {
            self.tmux
                .wait("the code passed on", |tmux| {
                    tmux.calls("tmux::accounts::login_code").len() > before
                })
                .await;
            self.tmux
                .wait("the code checked", |tmux| {
                    let mut world = tmux.world();
                    let login = world.login(login["login_id"].as_str().unwrap());
                    login.is_none_or(|login| login["state"] != "waiting_code")
                })
                .await;
            then.await
        });
        self.tmux.release("tmux::accounts::login_code");
        both
    }

    /// Observe the facade's event; what happens from here on is told.
    async fn observe(&self) -> iii_sdk::ObserverHandle {
        let handle = self.follow().await;
        self.events.lock().unwrap().clear();
        handle
    }

    /// [`observe`](Self::observe), and whatever was told on the way.
    async fn follow(&self) -> iii_sdk::ObserverHandle {
        let handle = self.client.observe(
            Source::function(facade::ON_CHANGED_ID).capture([Capture::Output]),
            "client::on-accounts",
        );
        self.tmux
            .wait("tmux's feed observed", |tmux| tmux.observed())
            .await;
        // The first overview is what the next one is compared with. It was
        // taken in once a change after it is told; iii may deliver that one
        // first.
        self.tmux.tell().await;
        let deadline = Instant::now() + Duration::from_secs(10);
        let of_tmux = |event: &Value| event["harness"] == "claude-code";
        while !self.events().iter().any(of_tmux) {
            assert!(Instant::now() < deadline, "tmux's feed isn't followed");
            self.tmux.world().use_some();
            self.tmux.tell().await;
            let soon = Instant::now() + Duration::from_millis(500);
            while !self.events().iter().any(of_tmux) && Instant::now() < soon {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        self.events.lock().unwrap().retain(|event| !is_use(event));
        handle
    }

    /// As long as the account of a sign-in that fails now takes to go: every
    /// removal that was to come before this has come by then.
    async fn outlast_a_removal(&self) {
        let control = format!("control-{}", self.tmux.world().calls.len());
        let login = self.start(&control).await;
        self.input(&login, "bad#x").await.unwrap_err();
        let account = login["account"].as_str().unwrap();
        self.tmux
            .wait("the control's account removed", |tmux| !tmux.has(account))
            .await;
    }

    /// Wait until the sign-in is told no more.
    async fn forgotten(&self, login: &Value) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while let Ok(told) = self.status(login).await {
            assert!(Instant::now() < deadline, "still told: {told}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(self.status(login).await.unwrap_err()["code"], "gone");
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
    stack.tmux.world().account("personal")["name"] = json!("Home");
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
        // Codex is listed for its usage: nobody here keeps accounts of it.
        (
            facade::SET_DEFAULT_ID,
            json!({ "harness": "codex", "account": "default" }),
            "not_supported",
        ),
        (
            facade::SET_DEFAULT_ID,
            json!({ "harness": "nope", "account": "default" }),
            "unknown_harness",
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
    assert_eq!(row(&family, "account-4")["state"], "signed_out");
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
    stack.event("for the refused code", |_| true).await;
    stack.events.lock().unwrap().clear();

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

    // The account signed in, the default changed and the sign-in ended: one
    // event, about the account.
    let told = stack.event("for the sign-in's end", |_| true).await;
    assert_eq!(told["change"], "accounts");
    assert_eq!(told["account"], "account-4");
    let told = Value::Array(stack.events()).to_string();
    for secret in ["secret-link", "url", "demo-ok", "code\":"] {
        assert!(!told.contains(secret), "{secret} in {told}");
    }
    // Signed in: it stays when the sign-in is forgotten.
    stack.outlast_a_removal().await;
    stack.forgotten(&login).await;
    assert!(stack.tmux.has("account-4"));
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
    stack.outlast_a_removal().await;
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
    let mut removals = stack.tmux.calls("tmux::accounts::remove");
    removals.retain(|payload| payload["account"] == "account-4");
    let removal =
        json!({ "account": "account-4", "delete_files": true, "only_if_signed_out": true });
    assert_eq!(removals, [removal.clone(), removal]);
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
    // One that goes, cancelled after it.
    let other = stack.start("phone-9").await;
    stack.cancel(&other).await;
    let account = other["account"].as_str().unwrap();
    stack
        .tmux
        .wait("the other account removed", |tmux| !tmux.has(account))
        .await;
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

// Prevents: a second account made by a call sent again after its answer was
// lost, however far the first one's sign-in got meanwhile; and a ref used
// twice taken for the other sign-in.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_ref_answers_its_sign_in_for_as_long_as_it_is_told() {
    let Some(stack) = stack().await else { return };
    let start = json!({ "harness": "claude-code", "client_ref": "phone-1" });
    let login = stack.start("phone-1").await;
    stack.input(&login, "demo-ok#x").await.unwrap();
    let again = stack.start("phone-1").await;
    assert_eq!(again["login_id"], login["login_id"]);
    assert_eq!(again["state"], "done");
    let mut named = start.clone();
    named["account"] = login["account"].clone();
    let again = stack.ok(facade::SIGN_IN_START_ID, named).await;
    assert_eq!(again["login_id"], login["login_id"]);
    let mut other = start.clone();
    other["account"] = json!("personal");
    let error = stack.err(facade::SIGN_IN_START_ID, other).await;
    assert_eq!(error["code"], "invalid_input");
    assert_eq!(stack.tmux.calls("tmux::accounts::add").len(), 1);
    assert_eq!(stack.tmux.calls("tmux::accounts::login_start").len(), 1);
    // Told no more: the ref is free.
    stack.forgotten(&login).await;
    assert_eq!(stack.start("phone-1").await["state"], "waiting");
    assert_eq!(stack.tmux.calls("tmux::accounts::add").len(), 2);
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

// Prevents: a restarted harness that no longer knows a sign-in tmux runs, or
// never tells the end of one finished in the computer's browser.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_started_before_is_taken_up_from_tmux() {
    let Some(stack) = stack().await else { return };
    let start = async |browser: &str| {
        let payload = json!({ "account": "client", "browser": browser });
        stack.ok("tmux::accounts::login_start", payload).await
    };
    let login = start("none").await;
    let status = stack.status(&login).await.unwrap();
    assert_eq!(status["state"], "waiting");
    assert_eq!(status["new"], false);
    assert_eq!(status["url"], LINK);
    let done = stack.input(&login, "demo-ok#x").await.unwrap();
    assert_eq!(done["result"]["account"], "client");
    assert_eq!(done["result"]["created"], false);
    assert_eq!(done["result"]["default"], false);

    let login = start("host").await;
    stack.family().await;
    // Seen, then followed with nobody asking, and not without a pause.
    let started = Instant::now();
    stack.tmux.looked_at(4).await;
    assert!(started.elapsed() >= quick().watch_poll * 3);
    let login_id = login["login_id"].as_str().unwrap();
    stack.tmux.world().end(login_id, "done", Value::Null);
    // Seen to be over, and its account read, still with nobody asking.
    stack.tmux.looked_at(2).await;
    assert_eq!(stack.ended(&login).await["state"], "done");
    // As the facade completed it: tmux is not asked.
    let before = stack.tmux.looks();
    assert_eq!(stack.status(&login).await.unwrap()["state"], "done");
    assert_eq!(stack.tmux.looks(), before);

    // First seen when it is over, on another account than the one it began on.
    let payload = json!({ "account": "default", "browser": "host" });
    let login = stack.ok("tmux::accounts::login_start", payload).await;
    {
        let mut world = stack.tmux.world();
        // Right after it began.
        let at_ms = login["expires_at_ms"].as_u64().unwrap() - world.link_ms + 1;
        world.claude["global"] = json!("personal");
        world.claude["last_switch"] = json!({ "from": "default", "to": "personal",
            "reason": "login", "auto": false, "following": 0, "restarted": [],
            "after_turn": [], "at_ms": at_ms });
        let history = world.claude["global_history"].as_array_mut().unwrap();
        history.push(json!({ "account": "personal", "at_ms": at_ms }));
        world.end(login["login_id"].as_str().unwrap(), "done", Value::Null);
    }
    let done = stack.ended(&login).await;
    assert_eq!(done["result"]["account"], "personal");
    stack.finish();
}

// Prevents: what a start asked for lost, or tmux asked without a pause,
// because tmux's feed showed the sign-in before tmux answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_the_feed_shows_first_is_still_the_one_started() {
    let Some(stack) = stack().await else { return };
    let _observing = stack.observe().await;
    let late = Duration::from_millis(400);
    stack
        .tmux
        .world()
        .late
        .insert("tmux::accounts::login_start", late);
    let payload = json!({ "harness": "claude-code", "client_ref": "phone-1",
        "make_default": true });
    let login = stack.ok(facade::SIGN_IN_START_ID, payload.clone()).await;
    let again = stack.ok(facade::SIGN_IN_START_ID, payload).await;
    assert_eq!(again["login_id"], login["login_id"]);
    let started = Instant::now();
    stack.tmux.looked_at(4).await;
    assert!(started.elapsed() >= quick().watch_poll * 3);
    let done = stack.input(&login, "demo-ok#x").await.unwrap();
    assert_eq!(done["result"]["default"], true);
    stack.finish();
}

// Prevents: the default account left as it was because another client asked
// about the sign-in, or it was done, before tmux answered its start.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_asked_about_while_it_starts_is_still_the_one_started() {
    let Some(stack) = stack().await else { return };
    let login_start = "tmux::accounts::login_start";
    let late = Duration::from_millis(800);
    stack.tmux.world().late.insert(login_start, late);
    let payload = json!({ "harness": "claude-code", "account": "personal",
        "client_ref": "phone-1", "make_default": true });
    let (login, ()) = tokio::join!(stack.ok(facade::SIGN_IN_START_ID, payload), async {
        let logins = |tmux: &Tmux| tmux.world().claude["logins"].as_array().unwrap().clone();
        stack
            .tmux
            .wait("listed", |tmux| !logins(tmux).is_empty())
            .await;
        let listed = logins(&stack.tmux).remove(0);
        let early = stack.status(&listed).await.unwrap();
        assert_eq!(
            (&early["state"], &early["version"]),
            (&json!("waiting"), &json!(0))
        );
        let summary = &stack.family().await["sign_ins"][0];
        assert_eq!(summary["login_id"], listed["login_id"]);
        // Finished in the browser already.
        let login_id = listed["login_id"].as_str().unwrap();
        stack.tmux.world().end(login_id, "done", Value::Null);
        assert_eq!(stack.status(&listed).await.unwrap()["state"], "checking");
    });
    assert_eq!(login["version"], 1);
    let done = stack.ended(&login).await;
    assert_eq!(done["result"]["default"], true);
    assert_eq!(stack.family().await["default"], "personal");

    // What is asked of one that starts waits for it.
    let payload = json!({ "harness": "claude-code", "account": "client" });
    let (login, cancelled) = tokio::join!(stack.ok(facade::SIGN_IN_START_ID, payload), async {
        let listed = |tmux: &Tmux| {
            let world = tmux.world();
            let logins = world.claude["logins"].as_array().unwrap();
            logins
                .iter()
                .find(|login| login["account"] == "client")
                .cloned()
        };
        stack
            .tmux
            .wait("listed", |tmux| listed(tmux).is_some())
            .await;
        let before = stack.tmux.looks();
        let cancelled = stack.cancel(&listed(&stack.tmux).unwrap()).await;
        // For its start's answer, not by asking tmux over and over.
        let looks = stack.tmux.looks() - before;
        assert!(looks < 8, "{looks} looks");
        cancelled
    });
    assert_eq!(cancelled, "cancelled");
    assert_eq!(stack.status(&login).await.unwrap()["state"], "cancelled");
    stack.finish();
}

// Prevents: a sign-in on ~/.claude as another account told as the first
// one's, and that one made the default again (G6).
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_lands_on_another_account_says_which() {
    let Some(stack) = stack().await else { return };
    let payload = json!({ "harness": "claude-code", "account": "default", "browser": "host",
        "make_default": true });
    let becomes_default = |login: &Value, from: &str, to: &str| {
        let mut world = stack.tmux.world();
        // Right after it began: in the same millisecond it is not the sign-in's.
        let at_ms = login["expires_at_ms"].as_u64().unwrap() - world.link_ms + 1;
        world.account(from)["signed_in"] = json!(false);
        world.claude["global"] = json!(to);
        world.claude["last_switch"] = json!({ "from": from, "to": to, "reason": "login",
            "auto": false, "following": 0, "restarted": [], "after_turn": [],
            "at_ms": at_ms });
    };
    // Finished in the browser: tmux's accounts tell.
    let login = stack.ok(facade::SIGN_IN_START_ID, payload.clone()).await;
    becomes_default(&login, "default", "personal");
    {
        let mut world = stack.tmux.world();
        world.end(login["login_id"].as_str().unwrap(), "done", Value::Null);
    }
    let done = stack.ended(&login).await;
    assert_eq!(done["result"]["account"], "personal");
    assert_eq!(done["result"]["default"], true);

    // With a code: its answer tells, however early the list says `done`.
    let mut payload = payload;
    payload["account"] = json!("personal");
    let login = stack.ok(facade::SIGN_IN_START_ID, payload).await;
    let (typed, meanwhile) = stack
        .while_checked(&login, "demo-ok#x", async {
            {
                let mut world = stack.tmux.world();
                world.end(login["login_id"].as_str().unwrap(), "done", Value::Null);
                world.lands_on = Some("client");
            }
            stack.tmux.looked_at(3).await;
            let meanwhile = stack.status(&login).await.unwrap()["state"].clone();
            becomes_default(&login, "personal", "client");
            stack.tmux.release("tmux::accounts::login_code");
            meanwhile
        })
        .await;
    assert_eq!(meanwhile, "checking");
    let done = typed.unwrap();
    assert_eq!(done["result"]["account"], "client");
    assert_eq!(done["result"]["default"], true);
    assert!(stack.tmux.calls("tmux::accounts::global").is_empty());
    stack.finish();
}

// Prevents: a sign-in told as its account's own when another client made that
// account the default before tmux placed it, and it landed on another one on
// ~/.claude.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_is_where_tmux_placed_it() {
    let switch = |from: &str, to: &str, reason: &str, at_ms: u64| {
        json!({ "from": from, "to": to, "reason": reason, "auto": false, "following": 0,
            "restarted": [], "after_turn": [], "at_ms": at_ms })
    };
    let start = "tmux::accounts::login_start";
    // `told`: tmux names where it landed (W2 on), whatever was switched since.
    for (hidden, told) in [(false, false), (true, false), (true, true)] {
        let Some(stack) = stack().await else { return };
        let switched = |from: &str, to: &str, reason: &str| {
            let mut world = stack.tmux.world();
            let at_ms = now_ms() + world.calls.len() as u64;
            world.claude["global"] = json!(to);
            world.claude["last_switch"] = switch(from, to, reason, at_ms);
            let history = world.claude["global_history"].as_array_mut().unwrap();
            history.push(json!({ "account": to, "at_ms": at_ms }));
        };
        stack.tmux.hold(start);
        let payload = json!({ "harness": "claude-code", "account": "personal",
            "browser": "host" });
        let (login, ()) = tokio::join!(stack.ok(facade::SIGN_IN_START_ID, payload), async {
            stack
                .tmux
                .wait("asked", |tmux| !tmux.calls(start).is_empty())
                .await;
            switched("default", "personal", "manual");
            stack.tmux.release(start);
        });
        switched("personal", "client", "login");
        if hidden {
            switched("client", "default", "manual");
        }
        {
            let mut world = stack.tmux.world();
            let login_id = login["login_id"].as_str().unwrap();
            world.end(login_id, "done", Value::Null);
            if told {
                world.login(login_id).unwrap()["landed_on"] = json!("client");
            }
        }
        let done = stack.ended(&login).await;
        assert_eq!(done["state"], "done");
        if hidden && !told {
            assert_eq!(done["result"], Value::Null);
            assert_eq!(done["problem"]["code"], "unreadable");
        } else {
            assert_eq!(done["result"]["account"], "client", "{done}");
        }
        stack.finish();
    }
}

// Prevents: the code in the clear in iii's traces where tmux takes it as
// `secret_code`, or a code an older tmux can't read.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_goes_masked_where_tmux_takes_it() {
    let older = "tmux::accounts::login_code.secret_code";
    let blank = "tmux::accounts::login_code.?";
    for (missing, sent) in [
        ("", vec!["secret_code"]),
        (older, vec!["code"]),
        // The engine tells nothing of what it takes: masked, and in the
        // clear only for a tmux that turns that down.
        (blank, vec!["secret_code"]),
        (&format!("{blank},{older}"), vec!["secret_code", "code"]),
    ] {
        let Some(stack) = stack_with(missing, quick()).await else {
            return;
        };
        let login = stack.start("phone-1").await;
        let done = stack.input(&login, "demo-ok#x").await.unwrap();
        assert_eq!(done["state"], "done", "{done}");
        let calls = stack.tmux.calls("tmux::accounts::login_code");
        let fields: Vec<&str> = calls
            .iter()
            .map(|call| {
                let mut code = ["secret_code", "code"].into_iter();
                code.find(|field| call.get(*field).is_some()).unwrap()
            })
            .collect();
        assert_eq!(fields, sent, "{missing}");
        stack.finish();
    }
}

// Prevents: a sign-in tmux can't place told as failed, and its account
// removed, or told as the account it was started for.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_tmux_cannot_place_is_done_with_nobodys_account() {
    let Some(stack) = stack().await else { return };
    let start = json!({ "harness": "claude-code", "account": "default" });
    // Its code's answer.
    let login = stack.ok(facade::SIGN_IN_START_ID, start.clone()).await;
    stack.tmux.world().unplaced = true;
    let done = stack.input(&login, "demo-ok#x").await.unwrap();
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done.get("result"), None);
    assert_eq!(done["problem"]["code"], "unreadable");
    // tmux's list, for one finished in the browser.
    let login = stack.ok(facade::SIGN_IN_START_ID, start).await;
    {
        let mut world = stack.tmux.world();
        let login_id = login["login_id"].as_str().unwrap();
        let error = json!({ "code": "failed", "message": "Signed in on ~/.claude." });
        world.end(login_id, "failed", error);
        world.login(login_id).unwrap()["unreadable"] = json!(true);
    }
    let done = stack.ended(&login).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["problem"]["code"], "unreadable");
    assert!(stack.tmux.calls("tmux::accounts::global").is_empty());
    // One started by a client that calls tmux itself, seen only once over.
    let login = stack
        .ok(
            "tmux::accounts::login_start",
            json!({ "account": "default", "browser": "none" }),
        )
        .await;
    {
        let mut world = stack.tmux.world();
        let login_id = login["login_id"].as_str().unwrap();
        let error = json!({ "code": "failed", "message": "Signed in on ~/.claude." });
        world.end(login_id, "failed", error);
        world.login(login_id).unwrap()["unreadable"] = json!(true);
    }
    let done = stack.ended(&login).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["problem"]["code"], "unreadable");
    // Its code's answer, and tmux's list unread right after: still being
    // checked, until a look at tmux tells.
    let login = stack.start("phone-3").await;
    {
        let mut world = stack.tmux.world();
        world.unplaced = true;
        world.blind_after_code = true;
    }
    let checking = stack.input(&login, "demo-ok#x").await.unwrap();
    assert_eq!(checking["state"], "checking", "{checking}");
    stack.tmux.world().failing.clear();
    let done = stack.ended(&login).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["problem"]["code"], "unreadable");
    // An account made for a sign-in tmux can't place is never removed.
    let login = stack.start("phone-2").await;
    let made = login["account"].as_str().unwrap().to_string();
    stack.tmux.world().unplaced = true;
    stack.input(&login, "demo-ok#x").await.unwrap();
    stack.outlast_a_removal().await;
    assert!(stack.tmux.has(&made));
    assert_eq!(stack.tmux.removals_of(&made), 0);
    stack.finish();
}

// Prevents: an account made for a sign-in removed by tmux while it may hold
// one, or tried again once tmux said it does.
#[tokio::test(flavor = "multi_thread")]
async fn tmux_keeps_an_account_that_may_hold_a_sign_in() {
    for (keeps, removed) in [
        (vec!["unreadable", "signing_in"], true),
        (vec!["signed_in"], false),
    ] {
        let Some(stack) = stack().await else { return };
        stack.tmux.world().keeps = keeps.clone();
        let login = stack.start("phone-1").await;
        let made = login["account"].as_str().unwrap().to_string();
        stack.input(&login, "bad#x").await.unwrap_err();
        let tries = keeps.len() + usize::from(removed);
        stack
            .tmux
            .wait("the removals", |tmux| tmux.removals_of(&made) >= tries)
            .await;
        // Longer than any wait between two tries (a removal gives the
        // account's id back: a control sign-in would take it).
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(stack.tmux.removals_of(&made), tries, "{keeps:?}");
        assert_eq!(stack.tmux.has(&made), !removed, "{keeps:?}");
        stack.finish();
    }
}

// Prevents: an account made for a sign-in removed by a tmux that can't keep
// one holding a sign-in: one that lands between the look and the removal
// would go with it.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_tmux_never_removes_an_account_by_itself() {
    let older = "tmux::accounts::remove.only_if_signed_out";
    let Some(stack) = stack_with(older, quick()).await else {
        return;
    };
    let login = stack.start("phone-1").await;
    let made = login["account"].as_str().unwrap().to_string();
    stack.input(&login, "bad#x").await.unwrap_err();
    // Past the removal and every try after it.
    tokio::time::sleep(LINGER + Duration::from_millis(1_500)).await;
    assert_eq!(stack.tmux.removals_of(&made), 0);
    assert!(stack.tmux.has(&made));
    // The person's own removal still goes.
    let payload = json!({ "harness": "claude-code", "account": made, "delete_files": true });
    assert_eq!(stack.ok(facade::REMOVE_ID, payload).await["removed"], true);
    stack.finish();
}

// Prevents: a window given back to its project moved to the default account
// instead, by a tmux that doesn't read `over_project`.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_tmux_gives_no_window_back_to_its_project() {
    let older = "tmux::panes::account.over_project";
    let Some(stack) = stack_with(older, quick()).await else {
        return;
    };
    stack.tmux.world().sessions = json!([session_with_pane("%5", "client")]);
    let pin = |account: Value| {
        json!({ "harness": "claude-code", "target": { "window": "%5" },
        "account": account })
    };
    let error = stack.err(facade::PIN_ID, pin(Value::Null)).await;
    assert_eq!(error["code"], "not_supported", "{error}");
    assert_eq!(
        error["message"],
        "This tmux gives the window to the default account; update tmux to give it back to its \
         project."
    );
    assert!(stack.tmux.calls("tmux::panes::account").is_empty());
    // What it does take still goes.
    for account in [json!("global"), json!("personal")] {
        stack.ok(facade::PIN_ID, pin(account)).await;
    }
    assert_eq!(stack.tmux.calls("tmux::panes::account").len(), 2);
    stack.finish();
}

// Prevents: a sign-in tmux can't place told as the account it was started
// for, or cancelled and its account removed, when a cancel finds it so.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_finds_a_sign_in_tmux_cannot_place() {
    // Only what is asked here looks at tmux.
    let slow = Timings {
        watch_poll: Duration::from_secs(60),
        ..quick()
    };
    let Some(stack) = stack_with("", slow).await else {
        return;
    };
    // One made for it, and one whose account looks signed in anew.
    let made = stack.start("phone-1").await;
    let again = json!({ "harness": "claude-code", "account": "personal", "make_default": true });
    let again = stack.ok(facade::SIGN_IN_START_ID, again).await;
    for login in [made, again] {
        {
            let mut world = stack.tmux.world();
            world.unplaced_as_cancelled = true;
            let account = login["account"].as_str().unwrap();
            world.account(account)["email"] = json!("ana@client.example");
        }
        assert_eq!(stack.cancel(&login).await, "done", "{login}");
        let done = stack.status(&login).await.unwrap();
        assert_eq!(done["state"], "done", "{done}");
        assert_eq!(done.get("result"), None, "{done}");
        assert_eq!(done["problem"]["code"], "unreadable");
    }
    tokio::time::sleep(LINGER + Duration::from_millis(600)).await;
    assert_eq!(stack.tmux.removals_of("account-4"), 0);
    assert!(stack.tmux.has("account-4"));
    assert!(stack.tmux.calls("tmux::accounts::global").is_empty());
    stack.finish();
}

// Prevents: a sign-in that landed on another account told as the default
// one because the account it started on was, when tmux can't be read after.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_read_no_more_is_the_default_as_tmux_said_last() {
    let Some(stack) = stack().await else { return };
    let payload = json!({ "harness": "claude-code", "account": "default", "browser": "host" });
    let login = stack.ok(facade::SIGN_IN_START_ID, payload).await;
    {
        let mut world = stack.tmux.world();
        world.lands_on = Some("client");
        world.blind_after_code = true;
    }
    let done = stack.input(&login, "demo-ok#x").await.unwrap();
    stack.tmux.world().failing.clear();
    let done = match done["state"].as_str() {
        Some("done") => done,
        _ => stack.ended(&login).await,
    };
    assert_eq!(done["result"]["account"], "client", "{done}");
    assert_eq!(done["result"]["default"], false, "{done}");
    stack.finish();
}

// Prevents: the default account's sign-in told as nobody's because tmux
// touched up the last switch since it began.
#[tokio::test(flavor = "multi_thread")]
async fn a_switch_touched_up_is_still_the_one_before() {
    let Some(stack) = stack().await else { return };
    {
        let mut world = stack.tmux.world();
        world.claude["last_switch"] = json!({ "from": "personal", "to": "default",
            "reason": null, "auto": true, "following": 0, "restarted": [], "after_turn": [],
            "at_ms": 1, "back_at_ms": now_ms() + 60_000 });
    }
    let payload = json!({ "harness": "claude-code", "account": "default", "browser": "host" });
    let login = stack.ok(facade::SIGN_IN_START_ID, payload).await;
    {
        // The default account chosen again: tmux won't switch back.
        let mut world = stack.tmux.world();
        let last = world.claude["last_switch"].as_object_mut().unwrap();
        last.remove("back_at_ms");
        world.end(login["login_id"].as_str().unwrap(), "done", Value::Null);
    }
    let done = stack.ended(&login).await;
    assert_eq!(done["result"]["account"], "default", "{done}");
    assert_eq!(done.get("problem"), None);
    stack.finish();
}

// Prevents: the default account's sign-in told as its own, and that account
// made the default again, once another change hid where it landed; or a
// newer choice of the default account undone by it.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_nobody_can_place_changes_no_default() {
    let switch = |from: &str, to: &str, reason: &str, at_ms: u64| {
        json!({ "from": from, "to": to, "reason": reason, "auto": false, "following": 0,
            "restarted": [], "after_turn": [], "at_ms": at_ms })
    };
    let signed_in = async |stack: &Stack, switches: &[(&str, &str, &str)]| {
        let payload = json!({ "harness": "claude-code", "account": "default",
            "browser": "host", "make_default": true });
        let login = stack.ok(facade::SIGN_IN_START_ID, payload).await;
        {
            let mut world = stack.tmux.world();
            for (nth, (from, to, reason)) in switches.iter().enumerate() {
                let at_ms = now_ms() + nth as u64;
                world.claude["global"] = json!(to);
                world.claude["last_switch"] = switch(from, to, reason, at_ms);
                let history = world.claude["global_history"].as_array_mut().unwrap();
                history.push(json!({ "account": to, "at_ms": at_ms }));
            }
            world.end(login["login_id"].as_str().unwrap(), "done", Value::Null);
        }
        stack.ended(&login).await
    };
    let by_login = ("default", "personal", "login");
    let unknown = [
        vec![by_login, ("personal", "client", "manual")],
        // Back, and away again: the last one is not from the sign-in's.
        vec![
            by_login,
            ("personal", "default", "manual"),
            ("default", "client", "manual"),
        ],
    ];
    for switches in unknown {
        let Some(stack) = stack().await else { return };
        let done = signed_in(&stack, &switches).await;
        assert_eq!(done["state"], "done");
        assert_eq!(done["result"], Value::Null);
        assert_eq!(done["problem"]["code"], "unreadable");
        assert_eq!(done["problem"]["retry"], "none");
        assert!(stack.tmux.calls("tmux::accounts::global").is_empty());
        stack.finish();
    }
    let Some(stack) = stack().await else { return };
    let done = signed_in(&stack, &[("default", "client", "manual")]).await;
    assert_eq!(done["result"]["account"], "default");
    assert_eq!(done["result"]["default"], false);
    assert!(stack.tmux.calls("tmux::accounts::global").is_empty());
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
    let waits = stack
        .event("for the switch that waits", |event| {
            event["change"] == "default"
        })
        .await;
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
            event["change"] == "default" && newer(event, &waits)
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

    // An answer that names no default account: tmux is asked what it is.
    stack.tmux.world().garbled.insert("tmux::accounts::global");
    let switched = stack.ok(facade::SET_DEFAULT_ID, set("default")).await;
    assert_eq!(switched["state"], "switched");
    assert_eq!(switched["default"], "default");
    stack.tmux.world().deaf = true;
    let error = stack.err(facade::SET_DEFAULT_ID, set("personal")).await;
    assert_eq!(error["code"], "failed");
    stack.tmux.world().garbled.clear();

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
    for (account, name) in [("default", "One"), ("personal", "Two"), ("client", "Three")] {
        stack.tmux.world().account(account)["name"] = json!(name);
        stack.tmux.tell().await;
    }
    let names = stack
        .event("for the names", |event| event["change"] == "accounts")
        .await;
    // What changes next is told next: no other event was on its way.
    stack.tmux.world().use_some();
    stack.tmux.tell().await;
    stack
        .event("for the usage", |event| {
            is_use(event) && newer(event, &names)
        })
        .await;
    let mut events = stack.events();
    assert!(is_use(&events.pop().unwrap()), "{events:?}");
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
    stack.events.lock().unwrap().clear();
    let _observing = stack.follow().await;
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
    // `pins` shows its name as well.
    let renamed = json!({ "id": project, "name": "Acme API" });
    stack.ok("harness::projects::update", renamed).await;
    stack
        .event("for the project's name", |event| {
            event["change"] == "pins" && newer(event, &told)
        })
        .await;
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
    assert_eq!(pins[0]["target"]["name"], "Acme API");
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
    // Given back to its folder's project (P141), which `pins` lists, not
    // the window.
    stack.tmux.world().project = Some(("prj_acme", "client"));
    let back = stack
        .ok(facade::PIN_ID, pin(window.clone(), Value::Null))
        .await;
    assert_eq!(
        stack.tmux.calls("tmux::panes::account")[2]["over_project"],
        false
    );
    assert_eq!(
        back["effective"],
        json!({ "account": "client", "source": "project", "project_id": "prj_acme" })
    );
    stack.tmux.world().sessions = json!([session_with_pane("%5", "client")]);
    stack.tmux.world().sessions[0]["windows"][0]["panes"][0]["claude"]["pinned_by"] =
        json!("project");
    let pins = stack.ok(facade::PINS_ID, json!({})).await;
    assert_eq!(pins["pins"].as_array().unwrap().len(), 1, "{pins}");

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
            .contains("default account")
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
    let Some(stack) = stack_with("tmux::accounts::login_start", quick()).await else {
        return;
    };
    let deps = &stack.harness;
    // Also while the registry was last read before tmux joined.
    let other = harness::clients::FunctionDescriptor {
        function_id: "state::get".into(),
        namespace: "default".into(),
        description: None,
        parameters: None,
    };
    harness::discovery::apply(&deps.functions, vec![other]).await;
    for refreshed in [false, true] {
        if refreshed {
            harness::discovery::refresh(&deps.iii, &deps.functions, 5_000).await;
        }
        let family = stack.family().await;
        assert_eq!(family["state"], "ready");
        assert_eq!(family["runs"], json!(["iii", "tmux"]));
        assert_eq!(family["sign_in"], json!([]));
        assert_eq!(family["can"]["add"], false);
        assert_eq!(
            family["can"]["pin"],
            json!(["conversation", "project", "window"])
        );
    }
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
    let started = stack.event("for the start", |_| true).await;
    // Late, then not late but written just before tmux listed it.
    stack.tmux.deliver(before.clone()).await;
    let mut newest = before;
    for part in ["sessions", "usage"] {
        newest[part]["generated_at_ms"] = json!(now_ms() + 1);
    }
    stack.tmux.deliver(newest).await;
    // It was taken in, without the account too, and tmux asked what became of
    // the sign-in.
    stack
        .event("for the account", |event| {
            event["change"] == "accounts" && newer(event, &started)
        })
        .await;
    stack.tmux.looked_at(1).await;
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
    let done = stack.ended(&login).await;
    assert_eq!(done["result"]["account"], "client");
    assert_eq!(stack.tmux.calls("tmux::accounts::global").len(), 1);
    stack.finish();
}

// Prevents: "cancelled" said of an account that is signed in, a cancel told
// as a failure, or a sign-in given up made the default account.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_says_how_the_sign_in_really_ended() {
    // Only what is asked here looks at tmux.
    let slow = Timings {
        watch_poll: Duration::from_secs(60),
        ..quick()
    };
    let Some(stack) = stack_with("", slow).await else {
        return;
    };
    let new = |client_ref: &str| json!({ "harness": "claude-code", "client_ref": client_ref, "make_default": true });
    // It finished as the cancel reached tmux, or just before.
    stack.tmux.world().lands_as_cancelled = true;
    let login = stack.ok(facade::SIGN_IN_START_ID, new("phone-1")).await;
    assert_eq!(stack.cancel(&login).await, "done");
    let done = stack.status(&login).await.unwrap();
    assert_eq!(done["result"]["email"], "ana@team.example");
    assert_eq!(done["result"]["default"], false);
    let login = stack.ok(facade::SIGN_IN_START_ID, new("phone-2")).await;
    {
        let mut world = stack.tmux.world();
        world.end(login["login_id"].as_str().unwrap(), "done", Value::Null);
        world.signs_in("account-5");
    }
    assert_eq!(stack.cancel(&login).await, "done");
    assert_eq!(stack.ended(&login).await["result"]["default"], false);
    assert!(stack.tmux.calls("tmux::accounts::global").is_empty());
    stack.outlast_a_removal().await;
    assert!(stack.tmux.has("account-4") && stack.tmux.has("account-5"));
    stack.finish();
}

// Prevents: a sign-in deleted with the account made for it, because Claude
// Code saved it after the person's cancel.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_that_holds_a_sign_in_only_goes_by_hand() {
    let Some(stack) = stack().await else { return };

    // Cancelled during a check: nothing goes while Claude Code may save it.
    for (client_ref, account, saved) in [
        ("phone-1", "account-4", true),
        ("phone-2", "account-5", false),
    ] {
        let login = stack.start(client_ref).await;
        let asked = Instant::now();
        let (typed, cancelled) = stack
            .while_checked(&login, "demo-ok#x", stack.cancel(&login))
            .await;
        assert_eq!(typed.unwrap_err()["code"], "gone");
        assert_eq!(cancelled, "checking");
        if saved {
            stack.tmux.world().signs_in(account);
            let done = stack.ended(&login).await;
            assert_eq!(done["state"], "done");
            assert_eq!(done["result"]["account"], account);
            assert_eq!(done["result"]["created"], true);
            assert_eq!(done["result"]["default"], false);
        } else {
            assert_eq!(stack.ended(&login).await["state"], "cancelled");
            stack
                .tmux
                .wait("the account removed", |tmux| !tmux.has("account-5"))
                .await;
            assert!(asked.elapsed() >= CHECKED, "removed during the check");
        }
    }
    assert_eq!(stack.tmux.removals_of("account-4"), 0);
    assert_eq!(stack.tmux.removals_of("account-5"), 1);

    // Finished in the browser as it was cancelled: saved while Claude Code
    // is being stopped.
    let login = stack.start("phone-3").await;
    let account = login["account"].as_str().unwrap().to_string();
    assert_eq!(stack.cancel(&login).await, "cancelled");
    stack.tmux.world().signs_in(&account);

    // Replaced during its check, and saved after the next one's cancel.
    let login = stack.start("phone-7").await;
    let replaced = login["account"].as_str().unwrap().to_string();
    let again = json!({ "harness": "claude-code", "account": replaced });
    let (_, next) = stack
        .while_checked(
            &login,
            "demo-ok#x",
            stack.ok(facade::SIGN_IN_START_ID, again),
        )
        .await;
    assert_eq!(stack.cancel(&next).await, "cancelled");
    // An account with no check under way goes first, once its Claude Code had
    // the time to stop.
    let plain = stack.start("phone-10").await;
    let cancelled = Instant::now();
    assert_eq!(stack.cancel(&plain).await, "cancelled");
    let account_of = |login: &Value| login["account"].as_str().unwrap().to_string();
    let gone = account_of(&plain);
    stack
        .tmux
        .wait("the plain one removed", |tmux| !tmux.has(&gone))
        .await;
    assert!(cancelled.elapsed() >= quick().stop_grace);
    stack.tmux.world().signs_in(&replaced);

    // Saved by a sign-in that failed for tmux.
    let failed = stack.start("phone-4").await;
    assert!(stack.input(&failed, "nope#x").await.is_err());
    let other = failed["account"].as_str().unwrap().to_string();
    stack.tmux.world().signs_in(&other);
    // Others had their names before.
    let kept = [account, replaced, other];
    let removals = || kept.each_ref().map(|kept| stack.tmux.removals_of(kept));
    let before = removals();
    stack.outlast_a_removal().await;
    for kept in &kept {
        assert!(stack.tmux.has(kept), "{kept} was removed");
    }
    assert_eq!(removals(), before);

    // tmux doesn't answer, or can't read a sign-in: one may be there.
    for unread in ["phone-5", "phone-6"] {
        let login = stack.start(unread).await;
        let account = account_of(&login);
        // Another one had its name before.
        let removals = stack.tmux.removals_of(&account);
        assert_eq!(stack.cancel(&login).await, "cancelled");
        {
            let mut world = stack.tmux.world();
            if unread == "phone-5" {
                world.failing.insert("tmux::accounts::list", u32::MAX);
            } else {
                world.account("personal")["usage"]["error"] = json!("unreadable");
            }
        }
        // Each try looks first; after the last one it stays.
        stack
            .tmux
            .looked_at(1 + quick().removal_retries.len())
            .await;
        {
            let mut world = stack.tmux.world();
            world.failing.clear();
            world.account("personal")["usage"]["error"] = Value::Null;
        }
        stack.outlast_a_removal().await;
        assert!(stack.tmux.has(&account));
        assert_eq!(stack.tmux.removals_of(&account), removals);
    }

    // Removed by hand or elsewhere, and added again before its minute is
    // over: that one is somebody else's.
    for (client_ref, by_hand) in [("phone-8", true), ("phone-9", false)] {
        let login = stack.start(client_ref).await;
        assert!(stack.input(&login, "nope#x").await.is_err());
        let account = login["account"].as_str().unwrap().to_string();
        let payload = json!({ "harness": "claude-code", "account": account, "delete_files": true });
        if by_hand {
            stack.ok(facade::REMOVE_ID, payload).await;
        } else {
            let payload = json!({ "account": account, "delete_files": true });
            stack.ok("tmux::accounts::remove", payload).await;
            // Whoever asks next sees it gone.
            let status = json!({ "harness": "claude-code", "account": "client" });
            let other = stack.ok(facade::SIGN_IN_START_ID, status).await;
            stack.cancel(&other).await;
        }
        let name = account.replace("account-", "Account ");
        stack
            .ok(
                "tmux::accounts::add",
                json!({ "name": name, "color": "blue" }),
            )
            .await;
        stack.outlast_a_removal().await;
        assert!(stack.tmux.has(&account), "removed again, by hand {by_hand}");
        let payload = json!({ "account": account, "delete_files": true });
        stack.ok("tmux::accounts::remove", payload).await;
    }
    stack.finish();
}

// Prevents: "cancelled" said of a sign-in Claude Code is still checking, and
// may save: on an account there before, only time tells.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_during_a_check_claims_nothing_it_cannot_know() {
    let Some(stack) = stack().await else { return };
    let starts = std::cell::Cell::new(0);
    let start = || {
        starts.set(starts.get() + 1);
        let again = json!({ "harness": "claude-code", "account": "personal", "make_default": true,
            "client_ref": format!("phone-{}", starts.get()) });
        stack.ok(facade::SIGN_IN_START_ID, again)
    };

    // The code's answer comes with the cancel, and says it all.
    let login = start().await;
    let (typed, cancelled) = stack
        .while_checked(&login, "demo-ok#x", async {
            stack.tmux.world().lands_as_cancelled = true;
            stack.cancel(&login).await
        })
        .await;
    assert_eq!(typed.unwrap()["state"], "done");
    assert_eq!(cancelled, "done");

    // tmux answers the code `gone` with the cancel, while Claude Code goes
    // on: nothing comes of it, or another person is signed in there.
    for landed in [false, true] {
        let login = start().await;
        let (typed, cancelled) = stack
            .while_checked(&login, "demo-ok#x", stack.cancel(&login))
            .await;
        assert_eq!(typed.unwrap_err()["code"], "gone");
        assert_eq!(cancelled, "checking");
        // Asked again, or with another code.
        assert_eq!(stack.cancel(&login).await, "checking");
        assert_eq!(stack.status(&login).await.unwrap()["state"], "checking");
        assert_eq!(
            stack.input(&login, "demo-ok#x").await.unwrap_err()["code"],
            "gone"
        );
        if landed {
            let mut world = stack.tmux.world();
            world.account("personal")["email"] = json!("ana@other.example");
        }
        let ended = stack.ended(&login).await;
        if landed {
            assert_eq!(ended["state"], "done");
            assert_eq!(ended["result"]["email"], "ana@other.example");
            assert_eq!(ended["result"]["default"], false);
        } else {
            assert_eq!(ended["state"], "cancelled");
        }
    }

    // The same person again, and tmux takes the code long after the cancel:
    // its answer tells what the account can't.
    stack.tmux.world().signs_in("personal");
    let login = start().await;
    let (typed, cancelled) = stack
        .while_checked(&login, "demo-ok#x", async {
            {
                let mut world = stack.tmux.world();
                (world.lands_as_cancelled, world.outlives) = (true, true);
            }
            let cancelled = stack.cancel(&login).await;
            stack.tmux.release("tmux::accounts::login_code");
            cancelled
        })
        .await;
    assert_eq!(cancelled, "checking");
    assert_eq!(typed.unwrap()["state"], "done");
    stack.tmux.world().outlives = false;

    // Given up is over for who starts again.
    let login = start().await;
    let (_, cancelled) = stack
        .while_checked(&login, "demo-ok#x", stack.cancel(&login))
        .await;
    assert_eq!(cancelled, "checking");
    let next = start().await;
    assert_ne!(next["login_id"], login["login_id"]);
    assert_eq!(stack.status(&login).await.unwrap()["state"], "cancelled");
    assert!(stack.tmux.calls("tmux::accounts::global").is_empty());
    assert!(stack.tmux.has("personal"));
    stack.finish();
}

// Prevents: another client's account deleted for having the name a new one
// was to get, when tmux's answer is lost on its way.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_made_without_a_readable_answer_stays() {
    let Some(stack) = stack().await else { return };
    stack.tmux.world().garbled.insert("tmux::accounts::add");
    let payload = json!({ "harness": "claude-code", "client_ref": "phone-1", "name": "Team" });
    let error = stack.err(facade::SIGN_IN_START_ID, payload).await;
    assert_eq!(error["code"], "failed");
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("may be in the list"), "{message}");
    assert_eq!(stack.tmux.calls("tmux::accounts::add").len(), 1);
    assert!(stack.tmux.calls("tmux::accounts::login_start").is_empty());
    stack.tmux.world().garbled.clear();
    stack.outlast_a_removal().await;
    assert!(stack.tmux.has("team"));
    assert_eq!(stack.tmux.removals_of("team"), 0);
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
    assert_eq!(done["result"]["default"], false);
    // Nor whether it is the default: as tmux said last.
    failing(0);
    let again = json!({ "harness": "claude-code", "account": "default", "make_default": true });
    let login = stack.ok(facade::SIGN_IN_START_ID, again).await;
    failing(1_000);
    let done = stack.input(&login, "demo-ok#x").await.unwrap();
    assert_eq!(done["result"]["account"], "default");
    assert_eq!(done["result"]["default"], true);
    // It was, so there is nothing to ask tmux for.
    assert!(stack.tmux.calls("tmux::accounts::global").is_empty());
    failing(0);
    stack.finish();
}

// Prevents: a person who asked for the new account to be the default one
// taking it for that, when it isn't.
#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_that_did_not_become_the_default_says_so() {
    let Some(stack) = stack().await else { return };
    let global = "tmux::accounts::global";
    let start = async |client_ref: &str| {
        let payload = json!({ "harness": "claude-code", "client_ref": client_ref,
            "make_default": true });
        stack.ok(facade::SIGN_IN_START_ID, payload).await
    };
    let done = async |login: &Value| {
        let done = stack.input(login, "demo-ok#x").await.unwrap();
        assert_eq!(done["state"], "done");
        assert_eq!(done["result"]["default"], false);
        // `status` tells the same.
        assert_eq!(
            stack.status(login).await.unwrap()["problem"],
            done["problem"]
        );
        done["problem"].clone()
    };
    // tmux refuses, in its words, or does nothing.
    stack.tmux.world().failing.insert(global, 1);
    let problem = done(&start("phone-1").await).await;
    assert_eq!(
        problem,
        json!({ "code": "default_unchanged", "retry": "none",
            "message": "Signed in, but it isn't the default account: tmux is busy." })
    );
    stack.tmux.world().deaf = true;
    let problem = done(&start("phone-2").await).await;
    assert_eq!(problem["code"], "default_unchanged");
    stack.tmux.world().deaf = false;
    // One that waits isn't over: `switch` shows it, and the event its end.
    stack.tmux.world().busy = true;
    let login = start("phone-3").await;
    assert_eq!(done(&login).await, Value::Null);
    let family = stack.family().await;
    assert_eq!(family["switch"]["pending"]["account"], login["account"]);
    // Not asked for, or no more: nothing is said of it.
    stack.tmux.world().busy = false;
    let login = stack.start("phone-4").await;
    assert_eq!(done(&login).await, Value::Null);

    // Somebody chose another one while the default account signed in again.
    let again = json!({ "harness": "claude-code", "account": "default", "make_default": true });
    let login = stack.ok(facade::SIGN_IN_START_ID, again).await;
    {
        let mut world = stack.tmux.world();
        world.claude["global"] = json!("personal");
        world.claude["pending_global"] = Value::Null;
        world.claude["last_switch"] = json!({ "from": "default", "to": "personal",
            "reason": "manual", "auto": false, "following": 0, "restarted": [],
            "after_turn": [], "at_ms": now_ms() });
    }
    let asked = stack.tmux.calls(global).len();
    assert_eq!(done(&login).await["code"], "default_unchanged");
    assert_eq!(stack.tmux.calls(global).len(), asked, "a newer choice");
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
    let login_start = "tmux::accounts::login_start";
    stack.tmux.hold(login_start);
    // Somebody follows the first one while tmux starts the second.
    let (second, meanwhile) = tokio::join!(stack.ok(facade::SIGN_IN_START_ID, payload), async {
        stack
            .tmux
            .wait("the second one asked for", |tmux| {
                tmux.calls(login_start).len() == 2
            })
            .await;
        let state = stack.status(&first).await.unwrap()["state"].clone();
        stack.tmux.release(login_start);
        state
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
    let iii = |session: &str, status: &str| {
        json!({ "turn_id": "t_1", "session_id": session, "status": status, "step": 0,
            "turn_count": 0, "depth": 1, "account": { "id": "client", "source": "session" },
            "options": { "model": "m", "max_turns": 16 }, "created_at": 1, "updated_at": 1 })
    };
    let write = async |status: &str| {
        let turn = serde_json::from_value(iii("s_1", status)).unwrap();
        harness::state::put_turn(&stack.harness.iii, &turn, 2_000).await
    };
    let store = |scope: &str, session: &str, record: Value| {
        let key = (scope.to_string(), session.to_string());
        stack.tmux.world().state.insert(key, record);
    };
    let payload = |delete_files: bool| json!({ "harness": "claude-code", "account": "client", "delete_files": delete_files });
    let refused = async || {
        let error = stack.err(facade::REMOVE_ID, payload(true)).await;
        assert_eq!(error["code"], "in_use");
        assert_eq!(error["retry"], true);
        error["message"].as_str().unwrap().to_string()
    };
    // From before this harness started: one of iii's, one of the Claude Code
    // harness's.
    store("harness_turn", "s_1", iii("s_1", "awaiting_functions"));
    let foreign = json!({ "session_id": "s_2", "turn_id": "t_1", "harness": "claude-code",
        "namespace": "claude-code", "name": "Claude Code", "worker": "provider-claude-code",
        "status": "running", "started_at": 1,
        "account": { "id": "client", "source": "session" } });
    store("harness_ext_turn", "s_2", foreign);
    assert!(refused().await.starts_with("2 conversations"));
    let family = stack.family().await;
    assert_eq!(row(&family, "client")["used_by"]["conversations"], 1);
    write("completed").await.unwrap();
    assert!(refused().await.starts_with("A conversation"));

    // A write that failed, and landed: what is stored counts.
    stack
        .tmux
        .world()
        .state
        .remove(&("harness_ext_turn".to_string(), "s_2".to_string()));
    stack.tmux.world().state_fails = true;
    write("running").await.unwrap_err();
    stack.tmux.world().state_fails = false;
    refused().await;
    assert!(stack.tmux.calls("tmux::accounts::remove").is_empty());

    // Its folder kept, the turn may go on.
    let removed = stack.ok(facade::REMOVE_ID, payload(false)).await;
    assert_eq!(removed["removed"], true);
    assert_eq!(
        stack.tmux.calls("tmux::accounts::remove"),
        [json!({ "account": "client", "delete_files": false })]
    );
    stack.finish();
}

// Prevents: a conversation out of its account's count, for good, because
// the state worker refused to delete its record.
#[tokio::test(flavor = "multi_thread")]
async fn a_deletion_that_failed_counts_as_what_is_stored() {
    let Some(stack) = stack().await else { return };
    let iii = &stack.harness.iii;
    let turn = json!({ "turn_id": "t_1", "session_id": "s_1", "status": "completed", "step": 0,
        "turn_count": 0, "depth": 0, "account": { "id": "client", "source": "session" },
        "options": { "model": "m", "max_turns": 16 }, "created_at": 1, "updated_at": 1 });
    let turn = serde_json::from_value(turn).unwrap();
    harness::state::put_turn(iii, &turn, 2_000).await.unwrap();
    let counted = async || {
        let family = stack.family().await;
        row(&family, "client")["used_by"]["conversations"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(counted().await, 1);

    let deleted = async || harness::state::delete_turn(iii, "s_1", 2_000).await;
    stack.tmux.world().state_refuses = true;
    deleted().await.unwrap_err();
    assert_eq!(counted().await, 1, "refused: still there");
    stack.tmux.world().state_refuses = false;
    stack.tmux.world().state_fails = true;
    deleted().await.unwrap_err();
    assert_eq!(counted().await, 0, "it landed all the same");
    stack.finish();
}

// Prevents: a turn on an account whose folder tmux is still deleting, when
// tmux's answer was lost or takes longer than any fixed time.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_is_held_until_tmux_is_through_with_its_folder() {
    let remove = "tmux::accounts::remove";
    let Some(stack) = stack_with(remove, quick()).await else {
        return;
    };
    let register = |iii: &IIIClient| {
        let fake = stack.tmux.clone();
        iii.register_function(
            remove,
            RegisterFunction::new_async(move |payload: Value| {
                let fake = fake.clone();
                async move { fake.serve(remove, payload).await }
            }),
        );
    };
    let asked = || stack.tmux.calls(remove).len();
    let held = || {
        let now = facade::conversations::giving(&stack.harness.iii);
        now.removal("client")
    };
    let before = facade::conversations::giving(&stack.harness.iii);
    let leaving = register_worker(&stack.engine.url, worker_options("tmux-leaving"));
    register(&leaving);
    leaving
        .wait_until_registered(Duration::from_secs(10))
        .await
        .unwrap();
    stack.tmux.hold(remove);
    let payload = json!({ "harness": "claude-code", "account": "client", "delete_files": true });
    let (error, ()) = tokio::join!(stack.err(facade::REMOVE_ID, payload), async {
        stack
            .tmux
            .wait("asked", |tmux| !tmux.calls(remove).is_empty())
            .await;
        assert_eq!(held(), Some(Removal::Seen));
        leaving.shutdown();
    });
    assert_eq!(error["code"], "owner_unavailable", "{error}");
    assert_eq!(held(), Some(Removal::Unanswered));
    stack.once_nobody_s(remove).await;
    // No tmux to say it is over: asked a second time, it wasn't let go at the
    // first.
    let nobody = Arc::new(Mutex::new(0));
    let away = register_worker(&stack.engine.url, worker_options("tmux-away"));
    let count = nobody.clone();
    away.register_function(
        remove,
        RegisterFunction::new(move |_: Value| {
            *count.lock().unwrap() += 1;
            Err::<Value, Error>(Error::Remote {
                code: "function_not_found".into(),
                message: "Function not found".into(),
                stacktrace: None,
            })
        }),
    );
    stack
        .tmux
        .wait("asked twice", |_| *nobody.lock().unwrap() > 1)
        .await;
    assert_eq!(held(), Some(Removal::Unanswered));
    away.shutdown_async().await;
    stack.once_nobody_s(remove).await;
    // Then one that is still at it: asked, it hasn't answered, and nothing
    // else lets the account go.
    register(&stack.tmux.iii);
    stack.tmux.wait("asked again", |_| asked() > 1).await;
    tokio::time::sleep(quick().watch_poll * 5).await;
    assert_eq!((held(), asked()), (Some(Removal::Unanswered), 2));
    stack.tmux.release(remove);
    stack.tmux.wait("let go", |_| held().is_none()).await;
    let given = before.removal("client");
    assert_eq!(given, Some(Removal::Seen), "given it before that");
    // Of no account: nothing else was asked to go.
    let nothing = json!({ "account": "", "delete_files": false });
    assert_eq!(stack.tmux.calls(remove)[1..], [nothing]);
    stack.finish();
}

// Prevents: a harness that left its engine asking for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_harness_that_leaves_asks_tmux_no_more() {
    let Some(stack) = stack().await else { return };
    let remove = "tmux::accounts::remove";
    let held = || facade::conversations::giving(&stack.harness.iii).removal("client");
    stack.tmux.hold(remove);
    let request = CallRequest {
        function_id: facade::REMOVE_ID.into(),
        payload: json!({ "harness": "claude-code", "account": "client", "delete_files": true }),
        // Whatever comes of it: the harness will be gone.
        action: Some(CallAction::Void),
        timeout_ms: None,
    };
    stack.client.call(request).await.unwrap();
    let asked = |tmux: &Tmux| !tmux.calls(remove).is_empty();
    stack.tmux.wait("asked", asked).await;
    assert!(held().is_some());
    stack.harness.iii.shutdown_async().await;
    stack.tmux.wait("let go", |_| held().is_none()).await;
    stack.tmux.release(remove);
}

// Prevents: a folder deleted under a turn whose record this harness can't
// read, or kept because of one on another account.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_cannot_be_read_keeps_its_account_s_folder() {
    for scope in ["harness_turn", "harness_ext_turn"] {
        let Some(stack) = stack().await else { return };
        let newer = json!({ "session_id": "s_1", "shape": 2, "account": { "id": "client" } });
        let key = (scope.to_string(), "s_1".to_string());
        stack.tmux.world().state.insert(key, newer);
        let remove = |account: &str| {
            let payload = json!({ "harness": "claude-code", "account": account,
                "delete_files": true });
            stack.call(facade::REMOVE_ID, payload)
        };
        let error = remove("client").await.unwrap_err();
        assert_eq!(error["code"], "failed", "{scope}");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains("another version"), "{message}");
        assert!(stack.tmux.calls("tmux::accounts::remove").is_empty());
        assert_eq!(remove("personal").await.unwrap()["removed"], true);
        stack.finish();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_no_turn_runs_on_goes_with_its_folder() {
    let Some(stack) = stack().await else { return };
    let payload = json!({ "harness": "claude-code", "account": "client", "delete_files": true });
    let removed = stack.ok(facade::REMOVE_ID, payload).await;
    assert_eq!(removed["removed"], true);
    assert_eq!(
        stack.tmux.calls("tmux::accounts::remove"),
        [json!({ "account": "client", "delete_files": true })]
    );
    stack.finish();
}

// Prevents: a harness left out of `runs` until the registry changes, for one
// describe it did not answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_harness_that_missed_its_describe_is_asked_again() {
    // Asked again at once: only that everybody answered keeps it from that.
    let at_once = Timings {
        describe_again: Duration::ZERO,
        ..quick()
    };
    let Some(stack) = stack_with("", at_once).await else {
        return;
    };
    let calls = Arc::new(Mutex::new(0));
    let counted = calls.clone();
    stack.tmux.iii.register_function(
        "acme::harness::describe",
        RegisterFunction::new(move |_: Value| {
            let mut calls = counted.lock().unwrap();
            *calls += 1;
            if *calls == 1 {
                return Err(Error::Handler("starting".into()));
            }
            Ok(json!({ "id": "acme", "name": "Acme", "state": "ready",
                "capabilities": { "accounts": true } }))
        }),
    );
    let deps = &stack.harness;
    let deadline = Instant::now() + Duration::from_secs(10);
    while *calls.lock().unwrap() == 0 {
        assert!(Instant::now() < deadline, "never described");
        harness::discovery::refresh(&deps.iii, &deps.functions, 5_000).await;
        stack.family().await;
    }
    while stack.family().await["runs"] != json!(["iii", "acme", "tmux"]) {
        assert!(
            Instant::now() < deadline,
            "{}",
            stack.family().await["runs"]
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Whole now: kept.
    let described = *calls.lock().unwrap();
    for _ in 0..3 {
        stack.family().await;
    }
    assert_eq!(*calls.lock().unwrap(), described);
    stack.finish();
}
