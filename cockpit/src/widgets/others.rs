//! The workers this one asks: the harness, for what a conversation may do and
//! for each call a widget makes; `session-manager`, for the conversation; and
//! the engine, for what a function is.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::dashboard::bus::EngineBus;
use crate::dashboard::caller::Callers;
use crate::dashboard::model::Who;
use crate::widgets::error::{Refusal, Res, codes, refuse};
use crate::widgets::shelf::Saw;

/// A question about what is there.
const ASK_MS: u64 = 10_000;
/// A function a widget calls: a button may start something slow.
pub const CALL_MS: u64 = 120_000;
/// What a function is hardly changes.
const KNOWN: Duration = Duration::from_secs(60);
/// In front of a widget's id, in the `page` of a view of the Dashboard.
const OURS: &str = "widgets/";
/// Conversations one above the other: each was started by the next.
const ABOVE: usize = 16;

/// What the rules of a conversation say of a call, or of observing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Judged {
    pub decision: Decision,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

/// A call as the harness makes it for the conversation.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Made {
    pub session_id: String,
    pub by: String,
    pub function_id: String,
    pub arguments: Value,
    /// The person is there to ask.
    pub may_ask: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub yes: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// It ran, and `value` is what it answered.
    Done,
    /// It ran, and failed.
    Failed,
    /// It didn't run.
    Refused,
    /// It didn't run: the person has to allow it first.
    Asks,
}

/// What came of a call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Called {
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// `refused` and `failed`: why, for a program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// `refused` and `failed`: why, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// `asks`: the question, which the app reads with `harness::outside::asked`
    /// and answers with `harness::outside::answer`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_id: Option<String>,
    /// `asks`: until when it can be answered, in epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_ms: Option<i64>,
    /// `refused` with `too_soon`: in how many ms it may be asked again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_ms: Option<u64>,
}

impl Called {
    pub fn done(value: Value) -> Self {
        Self {
            outcome: Outcome::Done,
            value: Some(value),
            code: None,
            message: None,
            ..Self::refused("", "")
        }
    }

    pub fn refused(code: &str, message: impl Into<String>) -> Self {
        Self {
            outcome: Outcome::Refused,
            value: None,
            code: Some(code.to_string()),
            message: Some(message.into()),
            ask_id: None,
            expires_ms: None,
            retry_ms: None,
        }
    }
}

/// A function of the engine, as its worker describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Function {
    pub title: Option<String>,
    /// Its worker says that it changes nothing.
    pub read_only: bool,
    /// And that each call spends the quota of a service outside.
    pub spends_quota: bool,
    /// Its worker says that observing it does nothing but hear of its calls.
    pub tells_only: bool,
    /// What its worker says makes more of either.
    pub more_with: Vec<String>,
}

/// The harness of this engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harness {
    /// It lets no agent have a queue, or another worker, call
    /// `cockpit::widgets::*` for it. `harness::outside::judge` came with that.
    KeepsAgentsOut,
    Older,
    /// None is connected now.
    Away,
}

/// A conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Talk {
    /// Its agent is at work.
    pub busy: bool,
    /// The one that was put away: it, or one it was started from.
    pub archived: Option<String>,
    /// The ones it was started from. It is deleted with each of them.
    pub above: Vec<String>,
}

/// A view of the Dashboard that a widget fills.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub view: String,
    pub widget_id: String,
    pub saw: Saw,
}

#[async_trait]
pub trait Others: Send + Sync {
    async fn harness(&self) -> Res<Harness>;
    /// Whether one of the person's apps makes the call being served, by the name of
    /// its connection, as the Dashboard tells them.
    async fn an_app_asks(&self) -> bool;
    /// `None`: there is no such conversation.
    async fn talk(&self, session_id: &str) -> Res<Option<Talk>>;
    /// What its rules say of `function_id`, called with nothing or observed.
    async fn judge(&self, session_id: &str, function_id: &str, observe: bool) -> Res<Judged>;
    async fn call(&self, made: &Made) -> Res<Called>;
    /// The ones of `ids` that are on the engine now.
    async fn functions(&self, ids: &[String]) -> Res<HashMap<String, Function>>;
    /// Says something to the agent of a conversation that is at work.
    async fn tell(&self, session_id: &str, text: &str, key: &str) -> Res<()>;
    /// What the person keeps on the Dashboard. Refused while State can't say.
    async fn kept(&self) -> Res<Vec<Kept>>;
    /// Takes a view whose widget is gone off the Dashboard.
    async fn take_off(&self, view: &str) -> Res<()>;
}

pub struct Engine {
    iii: Arc<IIIClient>,
    callers: Callers,
    known: Mutex<HashMap<String, (Instant, Function)>>,
}

impl Engine {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self {
            callers: Callers::new(Arc::new(EngineBus::new(iii.clone()))),
            iii,
            known: Mutex::default(),
        }
    }

    async fn ask(&self, function_id: &str, payload: Value, timeout_ms: u64) -> Res<Value> {
        let call = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        };
        let answer = self.iii.call(call).await;
        answer.map_err(|error| understand(function_id, &error))
    }

    async fn read<T: serde::de::DeserializeOwned>(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Res<T> {
        let answer = self.ask(function_id, payload, timeout_ms).await?;
        serde_json::from_value(answer).map_err(|error| {
            let why = format!("what {function_id} answered can't be read: {error}");
            refuse(codes::OFFLINE, why)
        })
    }
}

/// What a worker refused with, or why it didn't answer.
fn understand(function_id: &str, error: &Error) -> Refusal {
    let worker = match function_id.split("::").next().unwrap_or_default() {
        "session" => "session-manager",
        worker => worker,
    };
    let why: String = match error {
        Error::Remote { code, .. } if code == "function_not_found" => {
            let why =
                format!("this needs the {worker} worker, and this engine doesn't have it now");
            return refuse(codes::OFFLINE, why);
        }
        Error::Remote { message, .. } => message.clone(),
        other => other.to_string(),
    };
    let why: String = why
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect();
    refuse(codes::OFFLINE, format!("{worker}: {why}"))
}

fn text(value: &Value) -> Option<String> {
    let text = value.as_str().map(str::trim)?;
    (!text.is_empty()).then(|| text.chars().take(120).collect())
}

#[async_trait]
impl Others for Engine {
    async fn harness(&self) -> Res<Harness> {
        let ids = ["harness::outside::judge", "harness::send"];
        let ask = json!({ "function_ids": ids });
        let answer = self.ask("engine::functions::info", ask, ASK_MS).await?;
        let rows = answer["functions"].as_array();
        let there = |id: &str| {
            rows.into_iter()
                .flatten()
                .any(|row| row["function_id"] == id && row.get("error").is_none())
        };
        Ok(match ids.map(there) {
            [true, _] => Harness::KeepsAgentsOut,
            [false, true] => Harness::Older,
            [false, false] => Harness::Away,
        })
    }

    async fn an_app_asks(&self) -> bool {
        let caller = self.callers.now(None).await;
        caller.is_ok_and(|caller| caller.who == Who::Person)
    }

    async fn talk(&self, session_id: &str) -> Res<Option<Talk>> {
        let mut talk: Option<Talk> = None;
        let mut next = Some(session_id.to_string());
        for _ in 0..ABOVE {
            let Some(id) = next.take() else { break };
            let ask = json!({ "session_id": id });
            let answer = self.ask("session::get", ask, ASK_MS).await?;
            if answer.is_null() {
                // One above that is gone puts nothing away.
                break;
            }
            let meta = &answer["meta"];
            if !meta.is_object() {
                // Not a word on whether it is there: widgets are deleted by this answer.
                let why = "session-manager: what session::get answered can't be read";
                return Err(refuse(codes::OFFLINE, why.to_string()));
            }
            let more = &meta["metadata"];
            let archived = more["archived_at"].is_number().then(|| id.clone());
            match &mut talk {
                None => {
                    talk = Some(Talk {
                        busy: meta["status"] == "working",
                        archived,
                        above: Vec::new(),
                    });
                }
                Some(talk) => {
                    talk.archived = talk.archived.take().or(archived);
                    talk.above.push(id);
                }
            }
            next = text(&more["parent_session_id"]).or_else(|| text(&more["side_chat_of"]));
        }
        Ok(talk)
    }

    async fn judge(&self, session_id: &str, function_id: &str, observe: bool) -> Res<Judged> {
        let mut ask = json!({
            "session_id": session_id,
            "function_id": function_id,
            "observe": observe,
        });
        if !observe {
            ask["arguments"] = json!({});
        }
        self.read("harness::outside::judge", ask, ASK_MS).await
    }

    async fn call(&self, made: &Made) -> Res<Called> {
        const CALL: &str = "harness::outside::call";
        let request = CallRequest {
            function_id: CALL.to_string(),
            payload: serde_json::to_value(made).expect("strings and JSON serialize"),
            action: None,
            timeout_ms: Some(CALL_MS),
        };
        match self.iii.call(request).await {
            Ok(answer) => serde_json::from_value(answer).map_err(|error| {
                refuse(
                    codes::OFFLINE,
                    format!("what {CALL} answered can't be read: {error}"),
                )
            }),
            // The harness refused the call, or it was never sent.
            Err(error @ (Error::Remote { .. } | Error::NotConnected)) => {
                Err(understand(CALL, &error))
            }
            // It was sent, and nobody knows what came of it.
            Err(error) => Ok(Called {
                outcome: Outcome::Failed,
                ..Called::refused("no_answer", format!("It may have run: {error}."))
            }),
        }
    }

    async fn functions(&self, ids: &[String]) -> Res<HashMap<String, Function>> {
        let mut found = HashMap::new();
        let mut unknown = Vec::new();
        {
            let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
            known.retain(|_, (at, _)| at.elapsed() < KNOWN);
            for id in ids {
                match known.get(id) {
                    Some((_, function)) => {
                        found.insert(id.clone(), function.clone());
                    }
                    None => unknown.push(id),
                }
            }
        }
        if unknown.is_empty() {
            return Ok(found);
        }
        let ask = json!({ "function_ids": unknown });
        let answer = self.ask("engine::functions::info", ask, ASK_MS).await?;
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        for row in answer["functions"].as_array().into_iter().flatten() {
            let Some(id) = row["function_id"].as_str() else {
                continue;
            };
            if row.get("error").is_some() {
                continue;
            }
            let function = Function {
                title: text(&row["metadata"]["title"]),
                read_only: iii_read_functions::says_it_reads(&row["metadata"]),
                tells_only: iii_read_functions::says_it_tells(&row["metadata"]),
                more_with: iii_read_functions::says_more_with(&row["metadata"]),
                spends_quota: iii_read_functions::says_it_spends(&row["metadata"]),
            };
            // One that says neither may be about to: an agent that was refused for it
            // registers its function again.
            if function.read_only || function.tells_only {
                known.insert(id.to_string(), (Instant::now(), function.clone()));
            }
            found.insert(id.to_string(), function);
        }
        Ok(found)
    }

    async fn tell(&self, session_id: &str, text: &str, key: &str) -> Res<()> {
        let ask = json!({
            "session_id": session_id,
            "message": text,
            "idempotency_key": key,
            "options": { "require_existing_session": true },
        });
        self.ask("harness::send", ask, ASK_MS).await.map(|_| ())
    }

    async fn kept(&self) -> Res<Vec<Kept>> {
        let home = self
            .ask("cockpit::dashboard::get", json!({}), ASK_MS)
            .await?;
        let views = home["views"].as_array().ok_or_else(|| {
            let why = "home: what cockpit::dashboard::get answered can't be read";
            refuse(codes::OFFLINE, why)
        })?;
        let kept = |view: &Value| {
            Some(Kept {
                view: view["id"].as_str()?.to_string(),
                widget_id: view["page"].as_str()?.strip_prefix(OURS)?.to_string(),
                // Without it the person saw nothing, and nothing runs.
                saw: serde_json::from_value(view["saw"].clone()).unwrap_or_default(),
            })
        };
        Ok(views.iter().filter_map(kept).collect())
    }

    async fn take_off(&self, view: &str) -> Res<()> {
        let ask = json!({
            "ops": [{ "op": "remove_view", "view": view }],
            "note": "Its conversation was deleted",
        });
        self.ask("cockpit::dashboard::apply", ask, ASK_MS)
            .await
            .map(|_| ())
    }
}
