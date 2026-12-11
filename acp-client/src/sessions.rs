//! `acp-<agent>::harness::sessions`: the sessions an agent lists over ACP
//! `session/list`, for the ADE's import dialog. Each call starts the agent
//! the way the probe does, in the asked folder or an empty temporary one,
//! and stops it; it opens no session, takes no lock and writes nothing to
//! state.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;

use crate::builtin::{iii_cli_env, missing_adapter};
use crate::cache::{AgentCache, field};
use crate::manager::Manager;
use crate::probe::{Failure, MAX_DETAIL_CHARS, call, initialize_params, refuse, with_stderr};
use crate::process::{self, AgentProcess, SpawnError, SpawnSpec};
use crate::rpc::Inbound;
use crate::runtime::{cannot_resume, is_folder, is_session_id};

pub const LIST_BUDGET: Duration = Duration::from_secs(60);
/// A listed title is cut to this many characters.
pub const MAX_TITLE_CHARS: usize = 300;
/// At most this many rows in an answer.
pub const MAX_ROWS: usize = 500;
/// At most this many `session/list` requests in one call.
pub const MAX_PAGES: usize = 20;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SessionsRequest {
    /// An absolute folder that exists: only the sessions started in it. It
    /// is resolved to its real path first; the agent starts there and is
    /// asked for it, and rows from other folders are dropped too.
    pub cwd: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct ListedSession {
    pub agent_session_id: String,
    pub cwd: String,
    pub title: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SessionsResponse {
    Ok {
        sessions: Vec<ListedSession>,
        truncated: bool,
    },
    Unsupported {
        message: String,
    },
    SignIn {
        message: String,
    },
    Failed {
        message: String,
    },
}

fn failed(message: impl Into<String>) -> SessionsResponse {
    SessionsResponse::Failed {
        message: message.into(),
    }
}

impl Manager {
    /// Lists the agent's sessions; see the module.
    pub async fn sessions(
        &self,
        key: &str,
        req: SessionsRequest,
    ) -> Result<SessionsResponse, String> {
        let entry = self
            .entry(key)
            .await
            .ok_or_else(|| format!("acp-client has no agent {key}"))?;
        let asked: Option<PathBuf> = match &req.cwd {
            Some(cwd) => {
                let no_folder = || {
                    failed(format!(
                        "{cwd} is not the absolute path of a folder on this machine."
                    ))
                };
                if !is_folder(cwd) {
                    return Ok(no_folder());
                }
                match std::fs::canonicalize(cwd) {
                    Ok(real) => Some(real),
                    Err(_) => return Ok(no_folder()),
                }
            }
            None => None,
        };
        if let Some(missing) = missing_adapter(self.options.builtins, &entry) {
            return Ok(failed(missing));
        }
        let deadline = Instant::now() + self.options.probe.list;
        // Lives to the end of the call, after the stop.
        let tmp;
        let cwd = match &asked {
            Some(asked) => asked.as_path(),
            None => match tempfile::tempdir() {
                Ok(dir) => {
                    tmp = dir;
                    tmp.path()
                }
                Err(e) => return Ok(failed(format!("could not make a temporary folder: {e}"))),
            },
        };
        let (engine_url, agent_path) = (self.iii_url(), self.agent_path_for(&entry));
        let spec = SpawnSpec {
            command: &entry.command,
            args: &entry.args,
            env: &entry.env,
            engine_url: engine_url.as_deref(),
            iii_env: iii_cli_env(self.options.builtins, &entry),
            session: None,
            path: agent_path.as_deref(),
            cwd,
        };
        let (mut agent, mut inbound) = match process::spawn(&spec) {
            Ok(started) => started,
            Err(SpawnError::NotFound(_)) => {
                return Ok(failed(format!(
                    "`{}` was not found on the worker's PATH.",
                    entry.command
                )));
            }
            Err(SpawnError::Failed(e)) => return Ok(failed(e)),
        };
        let mut cache = self.cache(key).await.unwrap_or_else(|| AgentCache::new(""));
        let outcome = talk(
            &agent,
            &mut inbound,
            &entry.name,
            asked.as_deref(),
            deadline,
            &mut cache,
        )
        .await;
        let stop_grace = self.options.probe.stop_grace;
        let answer = match outcome {
            Ok(answer) => answer,
            Err(Failure::SignIn) => SessionsResponse::SignIn {
                message: cache.sign_in_detail(&entry.command, &entry.args),
            },
            Err(Failure::Other(e)) => {
                let detail = with_stderr(&mut agent, e, stop_grace).await;
                failed(detail.chars().take(MAX_DETAIL_CHARS).collect::<String>())
            }
        };
        agent.stop(stop_grace).await;
        Ok(answer)
    }
}

/// `probe::call` with the time left, refusing what the agent asks
/// meanwhile, as the probe's close does.
async fn ask(
    agent: &AgentProcess,
    inbound: &mut UnboundedReceiver<Inbound>,
    method: &str,
    params: Value,
    deadline: Instant,
) -> Result<Value, Failure> {
    let call = call(
        agent,
        method,
        params,
        deadline.saturating_duration_since(Instant::now()),
    );
    tokio::pin!(call);
    loop {
        tokio::select! {
            answer = &mut call => break answer,
            Some(message) = inbound.recv() => refuse(agent, message),
        }
    }
}

async fn talk(
    agent: &AgentProcess,
    inbound: &mut UnboundedReceiver<Inbound>,
    name: &str,
    cwd: Option<&Path>,
    deadline: Instant,
    cache: &mut AgentCache,
) -> Result<SessionsResponse, Failure> {
    let init = ask(agent, inbound, "initialize", initialize_params(), deadline).await?;
    cache.absorb_initialize(&init);
    if !cache.caps.list {
        return Ok(SessionsResponse::Unsupported {
            message: format!("{name} cannot list its sessions."),
        });
    }
    if !cache.caps.resume && !cache.caps.load_session {
        return Ok(SessionsResponse::Unsupported {
            message: cannot_resume(name),
        });
    }
    let mut sessions: Vec<ListedSession> = Vec::new();
    let (mut ids, mut sent) = (HashSet::new(), HashSet::new());
    let (mut cursor, mut pages, mut dropped) = (None::<String>, 0, 0);
    let truncated = loop {
        let mut params = json!({});
        if let Some(cwd) = cwd {
            params["cwd"] = json!(cwd);
        }
        if let Some(cursor) = &cursor {
            params["cursor"] = json!(cursor);
        }
        pages += 1;
        let result = match ask(agent, inbound, "session/list", params, deadline).await {
            Ok(result) => result,
            Err(Failure::Other(_)) if pages > 1 && Instant::now() >= deadline => break true,
            Err(e) => return Err(e),
        };
        let rows = result["sessions"].as_array().map_or(&[][..], Vec::as_slice);
        for row in rows {
            if sessions.len() > MAX_ROWS {
                break;
            }
            match kept(row, cwd) {
                Some(listed) if ids.insert(listed.agent_session_id.clone()) => {
                    sessions.push(listed)
                }
                _ => dropped += 1,
            }
        }
        if sessions.len() > MAX_ROWS {
            sessions.truncate(MAX_ROWS);
            break true;
        }
        let next = field(&result, "nextCursor", "next_cursor")
            .and_then(Value::as_str)
            .filter(|next| !next.is_empty());
        let Some(next) = next else { break false };
        if sessions.len() == MAX_ROWS || pages == MAX_PAGES || !sent.insert(next.to_string()) {
            break true;
        }
        cursor = Some(next.to_string());
    };
    let kept = sessions.len();
    tracing::debug!(agent = %name, kept, dropped, pages, truncated, "session/list rows");
    Ok(SessionsResponse::Ok {
        sessions,
        truncated,
    })
}

/// The row as listed, when it passes adopt's id and folder rules and, with
/// an asked folder, ran in that same folder by its real path.
fn kept(row: &Value, cwd: Option<&Path>) -> Option<ListedSession> {
    let id = field(row, "sessionId", "session_id")?.as_str()?;
    if !is_session_id(id) {
        return None;
    }
    let row_cwd = row.get("cwd")?.as_str()?;
    if !is_folder(row_cwd) {
        return None;
    }
    if let Some(asked) = cwd
        && std::fs::canonicalize(row_cwd).ok().as_deref() != Some(asked)
    {
        return None;
    }
    let text = |camel, snake| field(row, camel, snake).and_then(Value::as_str);
    Some(ListedSession {
        agent_session_id: id.to_string(),
        cwd: row_cwd.to_string(),
        title: text("title", "title").map(|t| t.chars().take(MAX_TITLE_CHARS).collect()),
        updated_at: text("updatedAt", "updated_at").map(str::to_string),
    })
}
