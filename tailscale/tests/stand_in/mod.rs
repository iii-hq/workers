//! A stand-in for what the admin API functions talk to: the admin API itself
//! (a `wiremock` server on loopback) and the engine functions they call
//! (`auth::get_token`, `secrets::*`, `state::*`), kept in memory.
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tailscale::api::{Api, EngineCall};
use tailscale::config::{ApiConfig, WorkerConfig};
use wiremock::MockServer;

#[derive(Default)]
pub struct Engine {
    /// What `auth::get_token` answers; `None` means no worker serves it.
    pub token_hook: Option<Value>,
    /// Vault secrets: name -> (value, consumers).
    pub secrets: HashMap<String, (String, Vec<String>)>,
    /// No `secrets` worker is connected.
    pub no_secrets_worker: bool,
    /// What `secrets::status` answers.
    pub secrets_status: Value,
    /// The manager token without which a secret takes no consumer but its creator.
    pub manager_token: Option<String>,
    /// How `secrets::compare-and-set` fails, when it does.
    pub store_error: Option<String>,
    /// The error that takes the place of `secrets::compare-and-set`'s answer, once it is done.
    pub answer_lost: Option<String>,
    /// The consumers of a secret that takes the name between the check and the store.
    pub name_race: Option<Vec<String>>,
    /// `state`: (scope, key) -> value.
    pub state: HashMap<(String, String), Value>,
    /// Scopes claimed by a worker (`state::claim-namespace`).
    pub claimed: Vec<String>,
    /// A `state` worker that does not say whether a claim is saved.
    pub old_state: bool,
    /// A `state` worker that keeps everything in memory, a claim too.
    pub state_in_memory: bool,
    /// How each `tailscale::state::compare-and-set` ends, in order; `Persisted` once empty.
    pub flushes: VecDeque<Flush>,
    /// Every call made, in order: (function id, payload).
    pub calls: Vec<(String, Value)>,
}

/// What becomes of a compare-and-set on the claimed scope.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Flush {
    #[default]
    Persisted,
    /// Swapped in memory, then the flush fails: an error, with the new value in memory.
    Fails,
    /// A `state` worker from before `durable`: swapped, and no word on persistence.
    Unacknowledged,
    /// A `state` worker that keeps everything in memory.
    Volatile,
    /// Someone else wrote the record first.
    Conflict,
}

pub type Shared = Arc<Mutex<Engine>>;

pub fn engine(shared: Shared) -> EngineCall {
    Arc::new(move |function_id: String, payload: Value| {
        let shared = shared.clone();
        Box::pin(async move { answer(&shared, &function_id, payload) })
    })
}

fn answer(shared: &Shared, function_id: &str, payload: Value) -> Result<Value, String> {
    let mut engine = shared.lock().unwrap();
    engine
        .calls
        .push((function_id.to_string(), payload.clone()));
    let text = |field: &str| payload[field].as_str().unwrap_or_default().to_string();
    match function_id {
        id if id.starts_with("secrets::") && engine.no_secrets_worker => {
            Err(format!("remote error (function_not_found): {id}"))
        }
        "engine::functions::list" => {
            let mut functions = vec!["state::get"];
            functions.extend(engine.token_hook.is_some().then_some("auth::get_token"));
            let own = tailscale::api::own_namespace();
            let here = functions.into_iter().map(|id| (id, own.as_str()));
            // Another namespace has one, and no call of this worker reaches it there.
            let functions: Vec<Value> = here
                .chain([("auth::get_token", "elsewhere")])
                .filter(|(id, _)| id.starts_with(&text("prefix")))
                .map(|(id, namespace)| json!({ "function_id": id, "namespace": namespace }))
                .collect();
            Ok(json!({ "functions": functions }))
        }
        "auth::get_token" => engine
            .token_hook
            .clone()
            .ok_or_else(|| "remote error (function_not_found): auth::get_token".to_string()),
        "secrets::resolve" => {
            let reference = text("ref");
            let name = reference.trim_start_matches("secret://");
            match engine.secrets.get(name) {
                Some((value, consumers)) if consumers.iter().any(|c| c == "tailscale") => {
                    Ok(json!({ "name": name, "value": value }))
                }
                Some(_) => Err("remote error (SECRET_FORBIDDEN): not a consumer".to_string()),
                None => Err("remote error (SECRET_NOT_FOUND): no such secret".to_string()),
            }
        }
        "secrets::get" => match engine.secrets.get(&text("name")) {
            Some((_, consumers)) => {
                Ok(json!({ "ref": format!("secret://{}", text("name")), "consumers": consumers }))
            }
            None => Ok(Value::Null),
        },
        "secrets::status" => Ok(engine.secrets_status.clone()),
        "secrets::compare-and-set" => {
            if let Some(error) = &engine.store_error {
                return Err(error.clone());
            }
            let name = text("name");
            if let Some(consumers) = engine.name_race.take() {
                engine
                    .secrets
                    .insert(name.clone(), ("theirs".into(), consumers));
            }
            if let Some((_, consumers)) = engine.secrets.get(&name) {
                // Like the real worker: who may write comes before what is there.
                if let Some(error) = &engine.answer_lost {
                    return Err(error.clone());
                }
                if !consumers.iter().any(|c| c == "tailscale") {
                    return Err("remote error (SECRET_FORBIDDEN): not a consumer".to_string());
                }
                return Ok(json!({ "swapped": false }));
            }
            let consumers: Vec<String> =
                serde_json::from_value(payload["consumers"].clone()).unwrap_or_default();
            if !consumers.iter().any(|c| c == "tailscale") {
                return Err(
                    "remote error (INVALID_REQUEST): consumers must include the caller".to_string(),
                );
            }
            if consumers.len() > 1
                && let Some(token) = &engine.manager_token
                && payload["manager_token"].as_str() != Some(token)
            {
                return Err("remote error (SECRET_FORBIDDEN): no manager token".to_string());
            }
            engine.secrets.insert(name, (text("value"), consumers));
            if let Some(error) = &engine.answer_lost {
                return Err(error.clone());
            }
            Ok(json!({ "swapped": true }))
        }
        "state::claim-namespace" => {
            let mut claimed = false;
            for scope in payload["scopes"].as_array().into_iter().flatten() {
                let scope = scope.as_str().unwrap().to_string();
                if !engine.claimed.contains(&scope) {
                    engine.claimed.push(scope);
                    claimed = true;
                }
            }
            let mut answer = json!({ "claimed": claimed });
            if !engine.old_state {
                answer["durable"] = json!(!engine.state_in_memory);
            }
            Ok(answer)
        }
        "tailscale::state::get" => {
            let key = (text("scope"), text("key"));
            if !engine.claimed.contains(&key.0) {
                return Err("remote error (FORBIDDEN): scope not claimed".to_string());
            }
            Ok(engine.state.get(&key).cloned().unwrap_or(Value::Null))
        }
        "tailscale::state::compare-and-set" => {
            let key = (text("scope"), text("key"));
            if !engine.claimed.contains(&key.0) {
                return Err("remote error (FORBIDDEN): scope not claimed".to_string());
            }
            let durable = payload["durable"] == true;
            // Only durable writes take a planned ending: the claim's own cleanup is not one.
            let flush = if durable {
                engine.flushes.pop_front().unwrap_or_default()
            } else {
                Flush::Persisted
            };
            let current = engine.state.get(&key).cloned();
            let matches = match payload.get("expected") {
                None => current.is_none(),
                Some(expected) => current.as_ref() == Some(expected),
            };
            if !matches || flush == Flush::Conflict {
                return Ok(json!({ "swapped": false, "current": current, "durable": durable }));
            }
            if payload["value"].is_null() {
                engine.state.remove(&key);
            } else {
                engine.state.insert(key, payload["value"].clone());
            }
            match flush {
                Flush::Fails => Err(
                    "remote error (FLUSH_ERROR): private state could not be persisted".to_string(),
                ),
                Flush::Unacknowledged => Ok(json!({ "swapped": true })),
                Flush::Volatile => {
                    Ok(json!({ "swapped": true, "durable": durable, "volatile": true }))
                }
                _ => Ok(json!({ "swapped": true, "durable": durable })),
            }
        }
        other => Err(format!("remote error (function_not_found): {other}")),
    }
}

pub struct World {
    pub server: MockServer,
    pub engine: Shared,
    pub api: Api,
}

/// A stand-in API and engine. `token_hook` is what `auth::get_token` answers.
pub async fn world(token_hook: Option<Value>, configure: impl FnOnce(&mut ApiConfig)) -> World {
    world_with(token_hook, |config| configure(&mut config.api)).await
}

/// [`world`], with the whole worker configuration to set.
pub async fn world_with(
    token_hook: Option<Value>,
    configure: impl FnOnce(&mut WorkerConfig),
) -> World {
    allow_loopback();
    let server = MockServer::start().await;
    let engine: Shared = Arc::new(Mutex::new(Engine {
        token_hook,
        ..Engine::default()
    }));
    let mut config = WorkerConfig::default();
    config.api.base_url = server.uri();
    configure(&mut config);
    config.validate().expect("test configuration is valid");
    let api = Api::new(config.into_shared(), self::engine(engine.clone()));
    World {
        server,
        engine,
        api,
    }
}

/// The stand-in API listens on loopback, which the worker accepts only with this opt-in.
pub fn allow_loopback() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: set once, before any test thread reads it, to the same value every time.
    ONCE.call_once(|| unsafe { std::env::set_var(tailscale::config::LOOPBACK_ENV, "1") });
}

/// A token from `auth::get_token`, as a credential vault would answer.
pub fn hook_token() -> Option<Value> {
    Some(json!({ "access_token": "hook-token", "expires_at": 4_102_444_800u64 }))
}
