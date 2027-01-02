//! The probe: start the agent once in an empty folder, learn what it
//! advertises, and stop it. It deletes its session when the agent can;
//! otherwise it leaves one empty session in the agent's history, which is
//! why it is not on a timer for an agent that is ready:
//! the recheck probes again only an agent whose last probe did not end
//! ready (a `failed` built-in only after its file changed), so a probe that
//! ends ready leaves at most one empty session.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{Instant, timeout, timeout_at};

use crate::cache::{AgentCache, ProbeStatus};
use crate::config::AgentEntry;
use crate::elicitation;
use crate::model_lists::open_models;
use crate::process::{self, AgentProcess, SpawnError, SpawnSpec};
use crate::route::Route;
use crate::rpc::Inbound;
use crate::wire::{self, Wire};

pub(crate) const MAX_DETAIL_CHARS: usize = 200;
/// The name prefix of the empty temporary folders the probe and a list
/// without `cwd` start the agent in; the list skips the sessions there.
pub const TEMP_PREFIX: &str = "iii-acp-client-";

pub struct ProbeTimings {
    pub initialize: Duration,
    pub session_new: Duration,
    /// How long to wait for the `usage_update` that tells the context window
    /// and the `available_commands_update` that lists the slash commands.
    /// On v2 it waits only for the commands.
    pub usage_wait: Duration,
    pub close: Duration,
    pub stop_grace: Duration,
    /// How long to wait for the answer to `auth/status`.
    pub auth_status: Duration,
    /// The whole of an `acp-<agent>::harness::sessions` call, from the
    /// agent's start to its last page.
    pub list: Duration,
    /// The whole of the process adopt starts for a session's earlier
    /// messages: start, `initialize` and `session/load`.
    pub history: Duration,
    /// The whole of adopt's writes of those messages, from its check that
    /// the chat is empty to its last notice.
    pub history_write: Duration,
}

impl Default for ProbeTimings {
    fn default() -> Self {
        ProbeTimings {
            initialize: Duration::from_secs(30),
            session_new: Duration::from_secs(30),
            usage_wait: Duration::from_secs(2),
            close: Duration::from_secs(5),
            stop_grace: process::STOP_GRACE,
            auth_status: Duration::from_secs(10),
            list: crate::sessions::LIST_BUDGET,
            history: crate::history::LOAD_BUDGET,
            history_write: crate::history::WRITE_BUDGET,
        }
    }
}

/// The v1 `initialize` params, which an agent that does not want v2 gets.
pub fn initialize_params() -> Value {
    wire::initialize_params(Wire::V1)
}

pub(crate) enum Failure {
    SignIn,
    Other(String),
}

/// `env` is the entry's own, with what is added for this start alone.
/// `engine_url` is set as the agent's `III_URL` with `iii_env`, and
/// `agent_path` as its `PATH` (under the entry's own `env`), as for a turn.
#[allow(clippy::too_many_arguments)]
pub async fn probe(
    entry: &AgentEntry,
    env: &BTreeMap<String, String>,
    route: Route,
    engine_url: Option<&str>,
    iii_env: &[(&str, &str)],
    agent_path: Option<&str>,
    timings: &ProbeTimings,
) -> AgentCache {
    let mut cache = AgentCache::new(&entry.fingerprint());
    let (status, detail) = match temp_folder() {
        Ok(tmp) => {
            run(
                entry,
                env,
                route,
                engine_url,
                iii_env,
                agent_path,
                timings,
                tmp.path(),
                &mut cache,
            )
            .await
        }
        Err(e) => (
            ProbeStatus::Failed,
            Some(format!("could not make a temporary folder: {e}")),
        ),
    };
    cache.status = status;
    cache.detail = detail.map(|d| match status {
        ProbeStatus::Failed => d.chars().take(MAX_DETAIL_CHARS).collect(),
        _ => d,
    });
    cache.probed_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    cache
}

#[allow(clippy::too_many_arguments)]
async fn run(
    entry: &AgentEntry,
    env: &BTreeMap<String, String>,
    mut route: Route,
    engine_url: Option<&str>,
    iii_env: &[(&str, &str)],
    agent_path: Option<&str>,
    timings: &ProbeTimings,
    cwd: &Path,
    cache: &mut AgentCache,
) -> (ProbeStatus, Option<String>) {
    let spec = SpawnSpec {
        command: &entry.command,
        args: &entry.args,
        env,
        engine_url,
        iii_env,
        session: None,
        path: agent_path,
        cwd,
        also: &[],
    };
    // Nothing to start: failed, so a recheck waits for its file to change.
    let install = |missing: &str| (ProbeStatus::Failed, Some(missing.to_string()));
    if let Some(missing) = route.blocked() {
        return install(missing);
    }
    // The probe always offers what the entry wants: it is how a refusal clears.
    let mut offer = wire::offer(entry.protocol, false);
    loop {
        let (mut agent, mut inbound) = match route.spawn(&spec) {
            Ok(started) => started,
            Err(_) if route.direct.is_some() => match route.fall_back() {
                Ok(()) => continue,
                Err(missing) => return install(missing),
            },
            Err(SpawnError::NotFound(_)) => {
                let detail = format!("`{}` was not found on the worker's PATH", entry.command);
                return (ProbeStatus::Install, Some(detail));
            }
            Err(SpawnError::Failed(e)) => return (ProbeStatus::Failed, Some(e)),
        };
        let offered = route.offer(offer);
        let outcome = talk(entry, &agent, &mut inbound, timings, &spec, cache, offered).await;
        if outcome.is_err() && route.is_no_app_server(&agent) {
            agent.stop(timings.stop_grace).await;
            match route.fall_back() {
                Ok(()) => continue,
                Err(missing) => return install(missing),
            }
        }
        if outcome.is_err() && agent.rpc.refused_v2() {
            cache.v2_refused = true;
            agent.stop(timings.stop_grace).await;
            offer = Wire::V1;
            continue;
        }
        cache.direct = route.direct.is_some();
        if cache.direct {
            // A bridge that lists none should not keep the adapter's.
            cache.available_commands.get_or_insert_default();
        }
        if route.is_pi() && outcome.is_ok() {
            crate::pi::learn(cache);
        }
        let result = match outcome {
            Ok(()) => (ProbeStatus::Ready, None),
            Err(Failure::SignIn) => (
                ProbeStatus::SignIn,
                Some(cache.sign_in_detail(&entry.command, &entry.args)),
            ),
            Err(Failure::Other(error)) => (
                ProbeStatus::Failed,
                Some(with_stderr(&mut agent, error, timings.stop_grace).await),
            ),
        };
        agent.stop(timings.stop_grace).await;
        return result;
    }
}

/// An empty temporary folder named with `TEMP_PREFIX`.
pub(crate) fn temp_folder() -> std::io::Result<tempfile::TempDir> {
    tempfile::Builder::new().prefix(TEMP_PREFIX).tempdir()
}

/// `error` with the agent's last stderr line after it; an agent that closed
/// its output first gets `grace` to exit and write it.
pub(crate) async fn with_stderr(
    agent: &mut AgentProcess,
    error: String,
    grace: Duration,
) -> String {
    if agent.rpc.is_closed() {
        // It most likely exited: let its last stderr lines arrive.
        let _ = timeout(grace, agent.wait()).await;
    }
    let tail = agent.stderr_tail(1);
    match tail.trim() {
        "" => error,
        last => format!("{error}: {last}"),
    }
}

/// The ACP exchange; the caller owns starting and stopping the process.
async fn talk(
    entry: &AgentEntry,
    agent: &AgentProcess,
    inbound: &mut UnboundedReceiver<Inbound>,
    timings: &ProbeTimings,
    spec: &SpawnSpec<'_>,
    cache: &mut AgentCache,
    offer: Wire,
) -> Result<(), Failure> {
    let key = &entry.key;
    let cwd = spec.cwd;
    let params = wire::initialize_params(offer);
    let init = call(agent, "initialize", params, timings.initialize).await?;
    cache.absorb_initialize(&init);
    let asked = cache.caps.auth_status;
    if asked {
        // Not through `call`: its `-32000` is sign-in, which this method must
        // not answer. Only a clear signed-out answer stops the probe.
        let asked = timeout(
            timings.auth_status,
            agent.rpc.request("auth/status", json!({})),
        );
        let reason = match asked.await {
            Ok(Ok(answer)) if answer["state"] == "unauthenticated" => return Err(Failure::SignIn),
            Ok(Ok(answer)) => format!("it answered state {}", answer["state"]),
            Ok(Err(e)) => format!("it failed: {e}"),
            Err(_) => format!("it got no answer in {}s", timings.auth_status.as_secs_f32()),
        };
        tracing::debug!(agent = %key, %reason, "the probe goes on after auth/status");
    }
    let folder = agent.check_folder(cache.agent_info.as_ref());
    folder.map_err(Failure::Other)?;
    let params = json!({"cwd": cwd, "mcpServers": []});
    let session = match call(agent, "session/new", params, timings.session_new).await {
        Ok(session) => session,
        Err(failure) => {
            // The agent may have said it is signed out before it refused.
            let mut sign_in = false;
            while let Ok(message) = inbound.try_recv() {
                sign_in = signed_out(agent, message, asked).unwrap_or(sign_in);
            }
            return Err(if sign_in { Failure::SignIn } else { failure });
        }
    };
    cache.absorb_session(&session);
    let Some(session_id) = session.get("sessionId").and_then(Value::as_str) else {
        return Err(Failure::Other(
            "session/new answered without a sessionId".into(),
        ));
    };

    // Sign-in found from here on is reported after the session is closed.
    let mut sign_in = false;
    let deadline = Instant::now() + timings.usage_wait;
    // Codex on v2 tells no window before a turn; a sign-in change comes before its answer.
    while (agent.rpc.wire() == Wire::V1 && cache.context_size.is_none())
        || cache.available_commands.is_none()
    {
        let Ok(Some(message)) = timeout_at(deadline, inbound.recv()).await else {
            break;
        };
        match message {
            Inbound::Notification { method, params } if method == "session/update" => {
                cache.absorb_update(&params["update"]);
            }
            other => sign_in = signed_out(agent, other, asked).unwrap_or(sign_in),
        }
    }

    // What it says of these changes is not read: the answers have it all.
    let goose_profile = crate::habits::Habits::of(entry).is_goose()
        && spec.env.contains_key(crate::gateway::WORD)
        && spec.env.get("GOOSE_PATH_ROOT") != entry.env.get("GOOSE_PATH_ROOT");
    let separate = spec.env.get(crate::gateway::WORD) != entry.env.get(crate::gateway::WORD)
        && spec.env.contains_key(crate::gateway::WORD)
        && ["copilot", "omp"]
            .iter()
            .any(|name| crate::gateway::profile::program(entry, name));
    open_models(
        agent,
        cache,
        session_id,
        timings.close,
        goose_profile || separate,
    )
    .await;

    // The cache is complete by now: a failed close or delete does not unmake that.
    let close = async {
        let params = json!({"sessionId": session_id});
        let closed = match cache.caps.close {
            true => Some(call(agent, "session/close", params.clone(), timings.close).await),
            false => None,
        };
        // Only the probe's own session, so it stays out of the agent's history.
        if cache.caps.delete
            && let Err(failure) = call(agent, "session/delete", params, timings.close).await
        {
            let error = match failure {
                Failure::SignIn => "session/delete asked for sign-in".to_string(),
                Failure::Other(error) => error,
            };
            tracing::debug!(agent = %key, %error, "the probe could not delete its session");
        }
        closed
    };
    tokio::pin!(close);
    // A request after the window, or during the close, is answered too.
    let closed = loop {
        tokio::select! {
            closed = &mut close => break closed,
            Some(message) = inbound.recv() => {
                sign_in = signed_out(agent, message, asked).unwrap_or(sign_in);
            }
        }
    };
    while let Ok(message) = inbound.try_recv() {
        sign_in = signed_out(agent, message, asked).unwrap_or(sign_in);
    }
    if let Some(Err(failure)) = closed {
        let error = match failure {
            Failure::SignIn => "session/close asked for sign-in".to_string(),
            Failure::Other(error) => error,
        };
        tracing::warn!(agent = %key, %error, "the probe could not close its session");
    }
    match sign_in {
        true => Err(Failure::SignIn),
        false => Ok(()),
    }
}

/// Whether, after `auth/status`, a notification tells the agent is signed
/// out (Codex answers `unknown` and says it there), or signed in again; the
/// latest that tells wins. `None` for anything else, which is `refuse`d.
fn signed_out(agent: &AgentProcess, message: Inbound, asked: bool) -> Option<bool> {
    if let Inbound::Notification { method, params } = &message
        && asked
        && method == "auth/status_update"
    {
        match params["state"].as_str() {
            Some("unauthenticated") => return Some(true),
            Some("authenticated" | "not_required") => return Some(false),
            _ => {}
        }
    }
    refuse(agent, message);
    None
}

/// A permission request or a question: nobody can answer it in the probe.
pub(crate) fn refuse(agent: &AgentProcess, message: Inbound) {
    if let Inbound::Request { id, method, .. } = message {
        let _ = agent.rpc.respond(id, Ok(elicitation::unshown(&method)));
    }
}

pub(crate) async fn call(
    agent: &AgentProcess,
    method: &str,
    params: Value,
    limit: Duration,
) -> Result<Value, Failure> {
    match timeout(limit, agent.rpc.request(method, params)).await {
        Ok(Ok(result)) => Ok(result),
        Ok(Err(e)) if e.is_auth_required() => Err(Failure::SignIn),
        Ok(Err(e)) => Err(Failure::Other(format!("{method} failed: {e}"))),
        Err(_) => Err(no_answer(
            agent,
            format!("{method} got no answer in {}s", limit.as_secs_f32()),
        )),
    }
}

/// A timeout's `error`, saying when the agent wrote output that is not ACP.
pub(crate) fn no_answer(agent: &AgentProcess, mut error: String) -> Failure {
    if agent.rpc.dropped_frames() > 0 {
        error.push_str("; the agent wrote output that is not ACP");
    }
    Failure::Other(error)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// The probe's folder is empty, but the temporary folder may lie in a project.
    #[tokio::test]
    async fn a_probe_below_a_project_with_codex_settings_opens_no_session_on_an_old_adapter() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for folder in ["home", "tmp", ".git", ".codex"] {
            std::fs::create_dir(at(folder)).unwrap();
        }
        std::fs::write(at(".git/HEAD"), "").unwrap();
        // Answers `initialize` and nothing else: `session/new` would time out.
        let agent = r#"read -r line; id=${line#*'"id":'}; id=${id%%[!0-9]*}
            info='{"name":"codex-acp","version":"2.13.0"}'
            echo '{"jsonrpc":"2.0","id":'$id',"result":{"protocolVersion":1,"agentInfo":'$info'}}'
            cat > /dev/null"#;
        let entry = AgentEntry {
            key: "codex".into(),
            name: "Codex".into(),
            command: "sh".into(),
            args: vec!["-c".into(), agent.into()],
            env: [("HOME".into(), at("home").display().to_string())].into(),
            mode: None,
            cwd: None,
            disabled: false,
            builtin: false,
            protocol: 1,
        };
        let path = std::env::var("PATH").ok();
        let (timings, mut cache) = (ProbeTimings::default(), AgentCache::new(""));
        let (path, cwd) = (path.as_deref(), at("tmp"));
        let route = Route {
            direct: None,
            missing: None,
            asks: false,
        };
        let (status, detail) = run(
            &entry,
            &entry.env,
            route,
            None,
            &[],
            path,
            &timings,
            &cwd,
            &mut cache,
        )
        .await;
        assert_eq!(status, ProbeStatus::Failed);
        let detail = detail.unwrap();
        assert!(detail.contains("2.18.0"), "{detail}");
    }
}
