//! The conversations of this engine: `session-manager` keeps them, and
//! `harness` runs their turns and tells them of what they observe.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::agent::{Account, Agents, Conversation, Harness, New, Seen};
use crate::error::{Refusal, Res, codes, not_found, refuse};
use crate::events::ON_NOTES;
use crate::folder::model::Agent;
use crate::folder::watched::Talk;

/// A question about what is there.
const ASK_MS: u64 = 10_000;
/// Something that starts a turn, or waits for an observer to be ready.
const DO_MS: u64 = 30_000;
/// The names of the harnesses hardly change.
const NAMES_KEPT: Duration = Duration::from_secs(60);
/// Conversations read at once: more than anybody scrolls through.
const MOST_TALKS: usize = 200;
/// Conversations one above the other: each was started by the next.
const MOST_ABOVE: usize = 16;

pub struct Harnesses {
    iii: Arc<IIIClient>,
    names: Mutex<Option<(Instant, Vec<Value>)>>,
}

impl Harnesses {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self {
            iii,
            names: Mutex::default(),
        }
    }

    async fn call(&self, function_id: &str, payload: Value, timeout_ms: u64) -> Res<Value> {
        let call = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        };
        let answer = self.iii.call(call).await;
        answer.map_err(|error| understand(function_id, &error))
    }

    /// What `session-manager` has of a conversation. `None`: there is none.
    async fn meta(&self, session_id: &str) -> Res<Option<Value>> {
        let ask = json!({ "session_id": session_id });
        let answer = self.call("session::get", ask, ASK_MS).await?;
        let meta = answer.get("meta").filter(|meta| meta.is_object());
        Ok(meta.cloned())
    }

    async fn known(&self) -> Res<Vec<Value>> {
        {
            let names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((_, known)) = names.as_ref().filter(|(at, _)| at.elapsed() < NAMES_KEPT) {
                return Ok(known.clone());
            }
        }
        let answer = self
            .call("harness::harnesses::list", json!({}), ASK_MS)
            .await?;
        let known = rows(&answer, "harnesses");
        let mut names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        *names = Some((Instant::now(), known.clone()));
        Ok(known)
    }

    /// The model a new conversation starts on.
    async fn model(&self, new: &New) -> Res<(Option<String>, Option<String>)> {
        let ask = json!({ "harness": new.harness });
        let answer = self.call("harness::harnesses::models", ask, ASK_MS).await?;
        choose(&answer, new.model.as_deref())
    }
}

fn rows(answer: &Value, name: &str) -> Vec<Value> {
    answer[name].as_array().cloned().unwrap_or_default()
}

fn text(value: &Value, name: &str) -> Option<String> {
    let text = value[name].as_str().map(str::trim)?;
    (!text.is_empty()).then(|| text.to_string())
}

/// The harness of a conversation, as `session-manager` reads it.
fn harness_of(meta: &Value) -> String {
    text(meta, "harness")
        .or_else(|| text(&meta["metadata"], "agent"))
        .unwrap_or_else(|| "iii".to_string())
}

/// The model somebody named, or the one the harness starts on, with its group.
fn choose(answer: &Value, named: Option<&str>) -> Res<(Option<String>, Option<String>)> {
    let models = rows(answer, "models");
    let pick = |model: &Value| (text(model, "id"), text(model, "provider"));
    if let Some(named) = named {
        // As the iii app writes one: `provider::model`.
        let (group, id) = named
            .split_once("::")
            .map_or((None, named), |(group, id)| (Some(group), id));
        let found = models.iter().find(|model| {
            model["id"] == id && group.is_none_or(|group| model["provider"] == group)
        });
        return found.map(pick).ok_or_else(|| {
            let named: String = named.chars().take(80).collect();
            not_found(format!("this harness has no model {named:?}"))
        });
    }
    let groups = rows(answer, "providers");
    let ready = |group: &&Value| group["available"] != false && group["configured"] != false;
    let begins = groups.iter().filter(ready).find_map(|group| {
        let id = text(group, "default_model")?;
        Some((Some(id), text(group, "id")))
    });
    let first = || {
        let of_ready = models.iter().find(|model| {
            groups.is_empty()
                || groups
                    .iter()
                    .filter(ready)
                    .any(|group| group["id"] == model["provider"])
        });
        of_ready.map(pick)
    };
    // A harness that lists none picks its own.
    Ok(begins.or_else(first).unwrap_or_default())
}

/// What a worker refused with, or why it didn't answer.
fn understand(function_id: &str, error: &Error) -> Refusal {
    let worker = function_id.split("::").next().unwrap_or_default();
    let worker = if worker == "session" {
        "session-manager"
    } else {
        worker
    };
    match error {
        Error::Remote { code, .. } if code == "function_not_found" => refuse(
            codes::OFFLINE,
            format!("conversations need the {worker} worker, and this engine doesn't have it now"),
        ),
        Error::Remote { message, .. } => {
            let message = message.strip_prefix("handler error: ").unwrap_or(message);
            // It is here, and something it needs isn't.
            let lacks = message.strip_prefix("harness/dependency: ");
            let code = lacks.map_or(codes::FORBIDDEN, |_| codes::OFFLINE);
            let message = lacks.unwrap_or(message);
            let message: String = message
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(300)
                .collect();
            refuse(code, format!("{worker} refused: {message}"))
        }
        other => {
            let why: String = other.to_string().chars().take(200).collect();
            refuse(codes::OFFLINE, format!("{worker} didn't answer: {why}"))
        }
    }
}

/// Which functions a new conversation may call: what the iii app gives the
/// ones it starts.
fn policy() -> Value {
    json!({
        "allow": ["*"],
        "deny": ["approval::*", "configuration::register", "configuration::ensure", "shell::workspace::*"],
        "expose": "agent_trigger",
    })
}

fn beginning(
    new: &New,
    account_of: Option<&str>,
    model: (Option<String>, Option<String>),
    text: &str,
) -> Value {
    let scope = json!({ "root": new.folder });
    let mut metadata = json!({ "surface": "canvas", "fs_scope": scope });
    let (id, group) = model;
    if let Some(id) = &id {
        metadata["model"] = match &group {
            Some(group) => json!(format!("{group}::{id}")),
            None => json!(id),
        };
    }
    match (&new.account, account_of) {
        (Some(account), Some("claude-code")) => metadata["claude_account"] = json!(account),
        (Some(account), Some(family)) => metadata["accounts"] = json!({ family: account }),
        _ => {}
    }
    let mut ask = json!({
        "harness": new.harness,
        "message": text,
        "session": { "title": new.title, "kind": "user", "metadata": metadata },
        "options": { "functions": policy(), "metadata": { "fs_scope": scope } },
    });
    if let Some(id) = id {
        ask["model"] = json!(id);
    }
    if let Some(group) = group {
        ask["provider"] = json!(group);
    }
    ask
}

fn harness(row: &Value, families: &[Value]) -> Option<Harness> {
    let id = text(row, "id")?;
    let name = text(row, "name").unwrap_or_else(|| id.clone());
    let trouble = match row["state"].as_str() {
        Some("ready") => None,
        state => Some(text(row, "detail").unwrap_or_else(|| match state {
            Some("sign_in") => format!("Sign in to {name} first."),
            Some("install") => format!("{name} isn't installed on this computer."),
            _ => format!("{name} isn't ready yet."),
        })),
    };
    let family = text(row, "account_family");
    let family = family.and_then(|id| families.iter().find(|family| family["id"] == *id));
    let accounts = family.map(|family| {
        let signed_in = |account: &&Value| {
            !matches!(
                account["state"].as_str(),
                Some("signed_out" | "needs_sign_in")
            )
        };
        let all = rows(family, "accounts");
        let accounts = all.iter().filter(signed_in).filter_map(|account| {
            let id = text(account, "id")?;
            Some(Account {
                name: text(account, "name").unwrap_or_else(|| id.clone()),
                default: family["default"] == *id,
                id,
            })
        });
        accounts.collect()
    });
    Some(Harness {
        id,
        name,
        trouble,
        accounts: accounts.unwrap_or_default(),
    })
}

#[async_trait::async_trait]
impl Agents for Harnesses {
    async fn listen(&self, canvas_id: &str, session_id: &str) -> Res<Agent> {
        let meta = self.meta(session_id).await?;
        let meta = meta.ok_or_else(|| not_found("there is no such conversation, or not any more: canvas::agents lists the open ones"))?;
        // Asked again, the harness answers with the observer there is.
        let observe = json!({
            "session_id": session_id,
            "function_id": ON_NOTES,
            "filters": { "input.canvas_id": { "$eq": canvas_id } },
            "label": "canvas notes",
            "action": "Notes came on the canvas",
            "once": false,
        });
        let made = self.call("harness::observe", observe, DO_MS).await?;
        let harness = harness_of(&meta);
        let known = self.known().await.unwrap_or_default();
        let row = known.iter().find(|row| row["id"] == *harness);
        Ok(Agent {
            session_id: session_id.to_string(),
            harness_name: row.and_then(|row| text(row, "name")),
            harness: Some(harness),
            title: text(&meta, "title"),
            observer_id: text(&made, "observer_id"),
        })
    }

    async fn leave(&self, agent: &Agent) {
        let Some(id) = &agent.observer_id else { return };
        let ask = json!({ "session_id": agent.session_id, "id": id });
        if let Err(refusal) = self.call("harness::unobserve", ask, ASK_MS).await {
            tracing::warn!(session = %agent.session_id, "its observer may still be there: {refusal}");
        }
    }

    async fn held_to(&self, session_id: &str) -> Res<Vec<PathBuf>> {
        let (mut folders, mut known) = (Vec::new(), Vec::new());
        let mut next = Some(session_id.to_string());
        while let Some(id) = next.take().filter(|id| !known.contains(id)) {
            if known.len() == MOST_ABOVE {
                return Err(refuse(
                    codes::FORBIDDEN,
                    "too many conversations are above this one to know its folder: send the bytes",
                ));
            }
            let Some(meta) = self.meta(&id).await? else {
                if known.is_empty() {
                    break;
                }
                return Err(refuse(
                    codes::FORBIDDEN,
                    "the conversation this one was started from is gone, and with it what its folder was: send the bytes",
                ));
            };
            let meta = &meta["metadata"];
            folders.extend(text(&meta["fs_scope"], "root").map(PathBuf::from));
            next = text(meta, "parent_session_id");
            known.push(id);
        }
        Ok(folders)
    }

    async fn harnesses(&self) -> Res<Vec<Harness>> {
        let known = self.known().await?;
        // Without them a harness still begins, on its own account.
        let accounts = self
            .call("harness::accounts::list", json!({}), ASK_MS)
            .await;
        let families = accounts
            .map(|answer| rows(&answer, "harnesses"))
            .unwrap_or_default();
        Ok(known
            .iter()
            .filter_map(|row| harness(row, &families))
            .collect())
    }

    async fn conversations(&self) -> Res<Vec<Conversation>> {
        let ask = json!({
            "roots": true,
            "side_chats": false,
            "archived": "exclude",
            "kinds": ["user"],
            "limit": MOST_TALKS,
        });
        let answer = self.call("session::list", ask, ASK_MS).await?;
        let talks = rows(&answer, "sessions").into_iter().filter_map(|meta| {
            Some(Conversation {
                session_id: text(&meta, "session_id")?,
                title: text(&meta, "title").unwrap_or_else(|| "Untitled".to_string()),
                harness: harness_of(&meta),
                busy: meta["status"] == "working",
                updated_at: meta["updated_at"].as_i64().unwrap_or_default(),
            })
        });
        Ok(talks.collect())
    }

    async fn look(&self, session_id: &str) -> Res<Seen> {
        let Some(meta) = self.meta(session_id).await? else {
            return Ok(Seen {
                talk: Talk::Gone,
                title: None,
            });
        };
        Ok(Seen {
            talk: match meta["status"].as_str() {
                Some("working") => Talk::Busy,
                Some("idle" | "done" | "error") => Talk::Idle,
                _ => Talk::Unknown,
            },
            title: text(&meta, "title"),
        })
    }

    async fn say(&self, session_id: &str, text: &str, key: &str) -> Res<()> {
        let ask = json!({
            "session_id": session_id,
            "message": text,
            "idempotency_key": key,
            "options": { "require_existing_session": true },
        });
        self.call("harness::send", ask, DO_MS).await.map(|_| ())
    }

    async fn note(&self, session_id: &str, line: &str, key: &str) -> Res<()> {
        let ask = json!({
            "session_id": session_id,
            "custom": { "custom_type": "notice", "data": { "reason": "canvas", "message": line } },
            "entry_id": key,
        });
        self.call("session::append", ask, ASK_MS).await.map(|_| ())
    }

    async fn begin(&self, new: &New, text: &str, key: &str) -> Res<String> {
        let known = self.known().await?;
        let row = known.iter().find(|row| row["id"] == *new.harness);
        let row = row.ok_or_else(|| {
            let id: String = new.harness.chars().take(80).collect();
            not_found(format!(
                "there is no harness {id:?}: canvas::agents has them all"
            ))
        })?;
        if let Some(trouble) = harness(row, &[]).and_then(|harness| harness.trouble) {
            return Err(refuse(codes::OFFLINE, trouble));
        }
        let model = self.model(new).await?;
        let family = row["account_family"].as_str();
        let mut ask = beginning(new, family, model, text);
        ask["idempotency_key"] = json!(key);
        let answer = self.call("harness::send", ask, DO_MS).await?;
        answer["session_id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| {
                refuse(
                    codes::OFFLINE,
                    "the harness didn't say which conversation it started",
                )
            })
    }
}

#[cfg(test)]
#[path = "harness_tests.rs"]
mod tests;
