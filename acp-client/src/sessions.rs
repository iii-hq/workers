//! `acp-<agent>::harness::sessions`: the sessions an agent lists over ACP
//! `session/list`, for the ADE's import dialog. Each call starts the agent
//! the way the probe does, in the asked folder or an empty temporary one,
//! and stops it; it opens no session, takes no lock and writes nothing to
//! state but a change in whether the agent takes ACP v2.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;

use crate::builtin::{iii_cli_env, missing_adapter};
use crate::cache::{AgentCache, field};
use crate::manager::Manager;
use crate::probe::{
    Failure, MAX_DETAIL_CHARS, TEMP_PREFIX, call, no_answer, refuse, temp_folder, with_stderr,
};
use crate::process::{self, AgentProcess, SpawnError, SpawnSpec};
use crate::rpc::Inbound;
use crate::runtime::{cannot_resume, is_folder, is_session_id};
use crate::wire::{self, Wire};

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
        // A `String`: it is sent to the agent as JSON.
        let asked: Option<String> = match &req.cwd {
            Some(cwd) => {
                let no_folder = || {
                    failed(format!(
                        "{cwd} is not the absolute path of a folder on this machine."
                    ))
                };
                if !is_folder(cwd) {
                    return Ok(no_folder());
                }
                match std::fs::canonicalize(cwd).map(|real| real.into_os_string().into_string()) {
                    Ok(Ok(real)) => Some(real),
                    _ => return Ok(no_folder()),
                }
            }
            None => None,
        };
        // The probe still needs it, and nobody could go on in what is listed.
        if let Some(missing) = missing_adapter(self.options.builtins, &entry) {
            return Ok(failed(missing));
        }
        // As for a turn: cleared where this computer's Codex can't do it.
        let mut direct = self.app_server_of(&entry);
        let deadline = Instant::now() + self.options.probe.list;
        // Lives to the end of the call, after the stop.
        let tmp;
        let cwd = match &asked {
            Some(asked) => Path::new(asked),
            None => match temp_folder() {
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
            also: &[],
        };
        let mut cache = self.cache(key).await.unwrap_or_else(|| AgentCache::new(""));
        let stop_grace = self.options.probe.stop_grace;
        let mut offer = wire::offer(entry.protocol, cache.v2_refused);
        let (mut agent, outcome) = loop {
            let (agent, mut inbound) = match process::spawn_direct(&spec, direct) {
                Ok(started) => started,
                Err(_) if direct.take().is_some() => continue,
                Err(SpawnError::NotFound(_)) => {
                    return Ok(failed(format!(
                        "`{}` was not found on the worker's PATH.",
                        entry.command
                    )));
                }
                Err(SpawnError::Failed(e)) => return Ok(failed(e)),
            };
            let outcome = talk(
                &agent,
                &mut inbound,
                &entry.name,
                asked.as_deref(),
                deadline,
                &mut cache,
                direct.map_or(offer, |_| Wire::V2),
            )
            .await;
            if direct.is_some() {
                if outcome.is_err() && agent.rpc.wire() != Wire::V2 {
                    agent.stop(stop_grace).await;
                    direct = None;
                    continue;
                }
                break (agent, outcome);
            }
            if outcome.is_err() && agent.rpc.refused_v2() {
                self.record_v2(key, &entry.fingerprint(), true).await;
                agent.stop(stop_grace).await;
                offer = Wire::V1;
                continue;
            }
            if agent.rpc.wire() == Wire::V2 {
                self.record_v2(key, &entry.fingerprint(), false).await;
            }
            break (agent, outcome);
        };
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

/// `probe::call` until the deadline, refusing what the agent asks
/// meanwhile, as the probe's close does.
async fn ask(
    agent: &AgentProcess,
    inbound: &mut UnboundedReceiver<Inbound>,
    method: &str,
    params: Value,
    deadline: Instant,
) -> Result<Value, Failure> {
    // The deadline below ends it, so a timeout names the budget.
    let call = call(agent, method, params, Duration::MAX);
    let late = tokio::time::sleep_until(deadline);
    tokio::pin!(call, late);
    loop {
        tokio::select! {
            answer = &mut call => break answer,
            () = &mut late => {
                let budget = LIST_BUDGET.as_secs();
                break Err(no_answer(agent, format!("{method} got no answer within the {budget} s the list may take")));
            }
            Some(message) = inbound.recv() => refuse(agent, message),
        }
    }
}

async fn talk(
    agent: &AgentProcess,
    inbound: &mut UnboundedReceiver<Inbound>,
    name: &str,
    cwd: Option<&str>,
    deadline: Instant,
    cache: &mut AgentCache,
    offer: Wire,
) -> Result<SessionsResponse, Failure> {
    let params = wire::initialize_params(offer);
    let init = ask(agent, inbound, "initialize", params, deadline).await?;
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
    let temp_root = std::fs::canonicalize(std::env::temp_dir()).ok();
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
        let Some(rows) = result["sessions"].as_array() else {
            return Err(Failure::Other(
                "session/list answered without a sessions list".into(),
            ));
        };
        for row in rows {
            if sessions.len() > MAX_ROWS {
                break;
            }
            match kept(row, cwd, temp_root.as_deref()) {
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
        let next = match field(&result, "nextCursor", "next_cursor") {
            None => break false,
            Some(Value::String(next)) if next.is_empty() => break false,
            Some(Value::String(next)) => next,
            // A cursor it cannot follow: more pages may be there.
            Some(_) => break true,
        };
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

/// The row as listed, when it passes adopt's id and folder rules, is not in
/// a temporary folder of acp-client's own (`temp_root` is the real temporary
/// folder) and, with an asked folder, ran in that same folder by its real path.
fn kept(row: &Value, cwd: Option<&str>, temp_root: Option<&Path>) -> Option<ListedSession> {
    let id = field(row, "sessionId", "session_id")?.as_str()?;
    if !is_session_id(id) {
        return None;
    }
    let row_cwd = row.get("cwd")?.as_str()?;
    if !is_folder(row_cwd) {
        return None;
    }
    let real = std::fs::canonicalize(row_cwd).ok()?;
    let name = real.file_name().and_then(|name| name.to_str());
    if real.parent() == temp_root && name.is_some_and(|name| name.starts_with(TEMP_PREFIX)) {
        return None;
    }
    if cwd.is_some_and(|asked| real != Path::new(asked)) {
        return None;
    }
    Some(ListedSession {
        agent_session_id: id.to_string(),
        cwd: row_cwd.to_string(),
        title: row["title"]
            .as_str()
            .map(|t| t.chars().take(MAX_TITLE_CHARS).collect()),
        updated_at: field(row, "updatedAt", "updated_at")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}
