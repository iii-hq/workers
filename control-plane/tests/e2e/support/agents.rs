//! Driving the harness and reading the control plane for what it started.

use iii_sdk::IIIClient;
use serde_json::{Value, json};

use super::client::{call, ok, until};
use super::router::{MODEL, PROVIDER};

/// The activity id of something a worker published (the stack runs in the
/// `default` namespace).
pub fn activity_id(provider: &str, kind: &str, external_id: &str) -> String {
    iii_activity::activity_id("default", provider, kind, external_id)
}

pub fn session_activity(session_id: &str) -> String {
    activity_id("harness", "agent.session", session_id)
}

pub fn job_activity(job_id: &str) -> String {
    activity_id("shell", "shell.job", job_id)
}

/// `harness::send` of a message the scripted router recognises by `tag`.
/// `allow` is the dispatch policy of the session; `project` joins it to a
/// project (the harness stamps `project_id` in the session's metadata).
pub async fn send(
    iii: &IIIClient,
    session_id: &str,
    tag: &str,
    project: Option<&str>,
    allow: &[&str],
) -> Value {
    let mut payload = json!({
        "session_id": session_id,
        "message": format!("E2E-TAG:{tag} do what the script says"),
        "model": MODEL,
        "provider": PROVIDER,
        "idempotency_key": format!("e2e-{session_id}"),
        "options": { "functions": { "allow": allow, "deny": [], "expose": "native" } },
    });
    if let Some(project) = project {
        payload["session"] = json!({ "metadata": { "project_id": project } });
    }
    // `workflow::start` and friends answer "not ready" for a moment after boot.
    let mut last = None;
    for _ in 0..40 {
        match call(iii, "harness::send", payload.clone()).await {
            Ok(reply) => return reply,
            Err(error) => last = Some(error),
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    panic!("harness::send failed: {:?}", last.unwrap());
}

/// Waits until the turn of `session_id` is no longer running.
pub async fn wait_turn_done(iii: &IIIClient, session_id: &str, seconds: u64) -> Value {
    let status = until(seconds, || async {
        let status = call(iii, "harness::status", json!({ "session_id": session_id }))
            .await
            .ok()?;
        let state = status["status"].as_str().unwrap_or_default();
        (!matches!(state, "running" | "queued" | "pending" | "")).then_some(status)
    })
    .await;
    status.unwrap_or_else(|| panic!("the turn of {session_id} did not finish"))
}

/// `activities::get`, `None` while the control plane has no such activity.
pub async fn get(iii: &IIIClient, activity_id: &str) -> Option<Value> {
    call(
        iii,
        "control-plane::activities::get",
        json!({ "activity_id": activity_id }),
    )
    .await
    .ok()
}

pub async fn wait_activity(iii: &IIIClient, activity_id: &str, seconds: u64) -> Value {
    if let Some(found) = until(seconds, || get(iii, activity_id)).await {
        return found;
    }
    let providers = call(iii, "control-plane::providers::list", json!({})).await;
    let jobs = call(iii, "shell::list", json!({})).await;
    let all = call(
        iii,
        "control-plane::activities::list",
        json!({ "filter": { "state": "all" }, "limit": 50 }),
    )
    .await;
    panic!(
        "the control plane never showed {activity_id}\nproviders: {providers:?}\nshell::list: {jobs:?}\nactivities: {all:?}"
    );
}

/// The ids of the chain `explain` returns, nearest first.
pub async fn chain(iii: &IIIClient, activity_id: &str) -> Vec<(String, String)> {
    let explain = ok(
        iii,
        "control-plane::activities::explain",
        json!({ "activity_id": activity_id }),
    )
    .await;
    explain["chain"]
        .as_array()
        .unwrap_or_else(|| panic!("explain has no chain: {explain}"))
        .iter()
        .map(|link| {
            (
                link["activity_id"].as_str().unwrap_or_default().to_owned(),
                link["kind"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// A background `sleep` through `shell::exec_bg`, as a scripted agent calls it.
pub fn sleep_call(job_id: &str) -> Value {
    json!({ "job_id": job_id, "command": "sleep", "args": ["600"] })
}

/// The processes a stack's jobs started: pid and start ticks from the
/// control plane's own record of the job.
pub async fn process_of(iii: &IIIClient, job: &str) -> Option<(u32, u64)> {
    let got = get(iii, &job_activity(job)).await?;
    let process = &got["activity"]["process"];
    Some((
        process["pid"].as_u64()? as u32,
        super::stack::start_ticks(process["pid"].as_u64()? as u32)?,
    ))
}
