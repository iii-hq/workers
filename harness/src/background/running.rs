//! Foreground calls live only for the duration of their dispatch.

use super::*;

pub const RUNNING_ID: &str = "iii::background::running";
pub const RUNNING_DESC: &str = "Internal: the newest lines of a running shell::exec. Pass next as \
    after on the next read. While a hook may still change a command's result, its row waits for the end.";
const SHELL_RUNNING: &str = "shell::background::running";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RunningRequest {
    pub session_id: String,
    pub call_id: String,
    #[serde(default)]
    pub after: Option<u64>,
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct RunningAnswer {
    /// Absent when the row should wait.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<Lines>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct Lines {
    pub next: u64,
    /// Empty when nothing new was written.
    pub text: String,
    pub started_at_ms: u64,
    pub now_ms: u64,
}

type Key = (String, String);

#[derive(Clone)]
pub(super) struct Run {
    namespace: String,
    generation: (u64, u64),
    confirmed: Arc<std::sync::OnceLock<bool>>,
    closed: Arc<std::sync::atomic::AtomicBool>,
    id: String,
}

pub(crate) struct Dispatch {
    background: Background,
    key: Key,
    run: Run,
    check: tokio::task::JoinHandle<()>,
}

impl Drop for Dispatch {
    fn drop(&mut self) {
        self.background.world().running.remove(&self.key);
        self.check.abort();
    }
}

impl Dispatch {
    pub(crate) fn stamp(&self) -> (&str, &str) {
        (&self.key.1, &self.run.id)
    }
}

fn generation(deps: &Deps, session: &str, namespace: &str) -> Option<(u64, u64)> {
    Some((
        deps.hooks.output_generation(session, namespace)?,
        deps.private_forms.output_generation()?,
    ))
}

pub(crate) fn start(
    deps: &Deps,
    session: &str,
    call: &str,
    function: &str,
    namespace: Option<&str>,
    arguments: &Value,
    turn: Option<&crate::types::turn::TurnRecord>,
) -> Option<Dispatch> {
    if function != "shell::exec"
        || arguments.get("secret_env").is_some()
        || turn.is_some_and(crate::side_chat::consult::consults)
        || call.is_empty()
        || session.is_empty()
        || arguments["target"]["kind"] == "sandbox"
    {
        return None;
    }
    let namespace = resolve_namespace(function, namespace);
    let hooks = deps.hooks.output_generation(session, &namespace)?;
    let forms = deps.private_forms.output_generation()?;
    let generation = (hooks, forms);
    let key = (session.to_string(), call.to_string());
    let mut world = deps.background.world();
    let std::collections::hash_map::Entry::Vacant(slot) = world.running.entry(key.clone()) else {
        return None;
    };
    let run = Run {
        generation,
        confirmed: Default::default(),
        closed: Default::default(),
        namespace,
        id: uuid::Uuid::new_v4().to_string(),
    };
    slot.insert(run.clone());
    // Stamp the command now so the first bytes are kept. Only the page
    // waits for confirmation, and a late answer belongs to this run alone.
    let confirmed = run.confirmed.clone();
    let worker = deps.clone();
    let check = tokio::spawn(async move {
        let clear = crate::private_form::command_output(&worker).await == Some(forms);
        let _ = confirmed.set(clear);
    });
    Some(Dispatch {
        check,
        background: deps.background.clone(),
        key,
        run,
    })
}

pub async fn page(deps: &Deps, req: RunningRequest) -> RunningAnswer {
    let direct = iii_sdk::current_invocation().is_some_and(|ctx| {
        ctx.activation.is_none()
            && ctx.observe_depth == 0
            && !ctx
                .metadata
                .as_ref()
                .is_some_and(|m| m.get(crate::clients::engine::SESSION_STAMP).is_some())
            && ctx.caller.is_some_and(|caller| {
                caller.function_id.is_none()
                    && caller
                        .worker_name
                        .is_some_and(|name| name.starts_with("browser:"))
            })
    });
    if !direct {
        return RunningAnswer::default();
    }
    running(deps, req).await
}

async fn running(deps: &Deps, req: RunningRequest) -> RunningAnswer {
    let key = (req.session_id, req.call_id);
    let Some(run) = deps.background.world().running.get(&key).cloned() else {
        return RunningAnswer::default();
    };
    if run.confirmed.get() != Some(&true) {
        return RunningAnswer::default();
    }
    let allowed = || {
        use std::sync::atomic::Ordering;
        if generation(deps, &key.0, &run.namespace) != Some(run.generation) {
            run.closed.store(true, Ordering::Release);
        }
        !run.closed.load(Ordering::Acquire)
    };
    if !allowed() {
        return RunningAnswer::default();
    }
    let answer = call_shell(
        deps,
        SHELL_RUNNING,
        &run.namespace,
        json!({
            "session_id": key.0, "call_id": key.1, "run": run.id, "after": req.after,
        }),
    )
    .await;
    if !allowed()
        || deps
            .background
            .world()
            .running
            .get(&key)
            .is_none_or(|r| r.id != run.id)
    {
        return RunningAnswer::default();
    }
    answer
        .ok()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
