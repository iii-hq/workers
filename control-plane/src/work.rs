//! "New work" on the machine (company view §1.5): the person starts an agent
//! session through the provider contract's `start`, or delegates a ticket
//! through the gateway. Also the one path every start of the control plane
//! takes (`chat::open`, and the chat from iii cloud): it finds the provider,
//! puts the origin in the baggage and returns the activity it made.

use std::sync::Arc;

use iii_activity::{
    Authority, ExecutionContext, Origin, StartProject, StartRequest, StartResponse, activity_id,
    with_context,
};
use iii_sdk::{CallRequest, Error};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ctx::Ctx;
use crate::functions::remote;
use crate::types::{ExecuteRequest, PreviewRequest};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WorkStartRequest {
    pub project_id: String,
    /// Only `agent.session` is offered; another startable kind works the same way.
    pub kind: String,
    /// The kind's `start_input`: for an agent session `{message, title?, agent?}`.
    #[serde(default)]
    pub input: Value,
    /// The ticket's activity: the work becomes the `delegate` of that ticket.
    #[serde(default)]
    pub ticket_id: Option<String>,
    /// Makes a schedule of this work instead of starting it now. Not with a
    /// ticket.
    #[serde(default)]
    pub when: Option<When>,
}

/// When a scheduled work runs, as the cron worker reads it.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct When {
    /// Six fields: `0 0 9 * * *` is every day at 09:00.
    pub expression: String,
    /// An IANA timezone.
    pub timezone: String,
}

/// Without a ticket `{activity_id, session_id}`; with one `{command_id, status}`;
/// with `when`, `{activity_id}` of the schedule.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WorkStartResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// One start through the provider contract.
#[derive(Debug, Clone)]
pub struct Launch {
    pub kind: String,
    pub project_id: Option<String>,
    /// The id the activity will have at the provider (the harness's session id).
    pub external_id: Option<String>,
    pub input: Value,
    pub order_id: String,
    pub by: Authority,
    pub started_from: String,
    pub started_from_ref: Option<String>,
}

/// What a start made.
#[derive(Debug, Clone)]
pub struct Launched {
    pub activity_id: String,
    pub external_id: String,
}

/// Why a start did not happen, as a code the caller can pass on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    /// No connected provider starts this kind.
    Unavailable,
    /// The provider said no: `(code, its words)`.
    Refused(String, String),
    /// It failed; its words are for the person on this machine only.
    Failed(String),
}

impl LaunchError {
    pub fn into_error(self) -> Error {
        match self {
            LaunchError::Unavailable => remote(
                "provider_unavailable",
                "Nothing on this machine starts that kind of work right now.",
            ),
            LaunchError::Refused(code, message) => remote(&code, message),
            LaunchError::Failed(why) => remote(
                "start_failed",
                if why.is_empty() {
                    "The work could not be started.".to_owned()
                } else {
                    format!("The work could not be started: {why}")
                },
            ),
        }
    }
}

/// A ULID: time-ordered, so ids made one after another sort in that order.
pub fn ulid() -> String {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let time = iii_activity::now_ms().max(0) as u128;
    let random = u128::from_be_bytes(*uuid::Uuid::new_v4().as_bytes()) & ((1u128 << 80) - 1);
    let value = (time << 80) | random;
    (0..26)
        .rev()
        .map(|i| ALPHABET[((value >> (i * 5)) & 31) as usize] as char)
        .collect()
}

/// The provider's refusal (`<code>: <why>`), or why the call failed.
fn refusal(error: Error) -> LaunchError {
    let message = match error {
        Error::Remote { message, .. } => message,
        other => other.to_string(),
    };
    match crate::federation::remote::provider_refusal(&message) {
        Some((code, why)) => LaunchError::Refused(code.to_owned(), why.to_owned()),
        None => LaunchError::Failed(message),
    }
}

/// Starts `launch` at the provider of its kind, with the origin in the
/// baggage. The activity id is known from the provider's answer.
pub async fn launch(ctx: &Ctx, launch: Launch) -> Result<Launched, LaunchError> {
    let Some(provider) = crate::federation::startable(&ctx.store).remove(&launch.kind) else {
        return Err(LaunchError::Unavailable);
    };
    let project = match &launch.project_id {
        Some(id) => Some(StartProject {
            id: id.clone(),
            folders: crate::federation::folders_of(ctx, id).await,
        }),
        None => None,
    };
    let request = StartRequest {
        kind: launch.kind.clone(),
        project,
        external_id: launch.external_id.clone(),
        input: launch.input,
        order_id: launch.order_id,
        by: launch.by,
    };
    let context = ExecutionContext {
        project_id: launch.project_id.clone(),
        ..ExecutionContext::default()
    }
    .started_from(&launch.started_from, launch.started_from_ref.as_deref());
    let started = with_context(
        &context,
        ctx.iii.call(CallRequest {
            function_id: provider.start,
            payload: json!(request),
            action: None,
            timeout_ms: Some(30_000),
        }),
    )
    .await;
    let answer = match started {
        Ok(answer) => answer,
        Err(error) => return Err(refusal(error)),
    };
    let response: StartResponse = serde_json::from_value(answer)
        .map_err(|_| LaunchError::Failed("the provider's answer has no external_id".into()))?;
    Ok(Launched {
        activity_id: activity_id(
            &provider.namespace,
            &provider.provider,
            &launch.kind,
            &response.external_id,
        ),
        external_id: response.external_id,
    })
}

fn person_only(ctx: &Ctx) -> Result<(), Error> {
    if crate::authority::current_in(ctx).origin == Origin::Local {
        Ok(())
    } else {
        Err(remote(
            "forbidden",
            "Only a person starts new work here; an agent asks the person.",
        ))
    }
}

/// `control-plane::work::start`.
pub async fn start(ctx: &Arc<Ctx>, request: WorkStartRequest) -> Result<WorkStartResponse, Error> {
    person_only(ctx)?;
    if request.when.is_some() {
        return Err(remote(
            "not_available",
            "Scheduling a work is not available on this machine yet.",
        ));
    }
    if let Some(ticket) = request.ticket_id {
        return delegate(ctx, &ticket, &request.input).await;
    }
    // The person's conversation starts work as the person; the work says it
    // came from that conversation.
    let by = crate::authority::current_in(ctx);
    let (started_from, started_from_ref) = match &by.actor.session_id {
        Some(session) => ("chat", Some(session.clone())),
        None => ("console", None),
    };
    let person = Authority {
        origin: Origin::Local,
        actor: by.actor,
        via: None,
    };
    let launched = launch(
        ctx,
        Launch {
            kind: request.kind,
            project_id: Some(request.project_id),
            external_id: None,
            input: request.input,
            order_id: ulid(),
            by: person,
            started_from: started_from.into(),
            started_from_ref,
        },
    )
    .await
    .map_err(LaunchError::into_error)?;
    crate::started::record(&ctx.store, &launched.activity_id);
    Ok(WorkStartResponse {
        activity_id: Some(launched.activity_id),
        session_id: Some(launched.external_id),
        command_id: None,
        status: None,
    })
}

/// A ticket's `delegate` (§1.6), through the gateway as the person: previewed,
/// executed and audited like any command.
async fn delegate(ctx: &Arc<Ctx>, ticket: &str, input: &Value) -> Result<WorkStartResponse, Error> {
    let mut args = serde_json::Map::new();
    if let Some(agent) = input["agent"].as_str().filter(|a| !a.is_empty()) {
        args.insert("agent".into(), json!(agent));
    }
    if let Some(message) = input["message"].as_str().filter(|m| !m.trim().is_empty()) {
        args.insert("message".into(), json!(message));
    }
    let preview = crate::commands::preview(
        ctx,
        &PreviewRequest {
            action: "delegate".into(),
            target: json!({ "activity_id": ticket }),
            include_shared: None,
            args: Some(Value::Object(args)),
        },
    )?;
    if preview["counts"]["will_apply"].as_u64() != Some(1) {
        let why = preview["skipped"][0]["why"].as_str().unwrap_or("not_found");
        return Err(remote(
            why,
            "This ticket cannot be delegated now: it is closed or its provider does not delegate.",
        ));
    }
    let done = crate::commands::execute(
        ctx,
        ExecuteRequest {
            preview_id: preview["preview_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            idempotency_key: format!("work:{}", uuid::Uuid::new_v4().simple()),
        },
    )
    .await?;
    let status = done["status"].as_str().unwrap_or_default();
    if !matches!(status, "accepted" | "completed") {
        let result = &done["results"][0];
        return Err(remote(
            result["reason"].as_str().unwrap_or("failed"),
            result["message"]
                .as_str()
                .unwrap_or("The ticket's provider did not start the work."),
        ));
    }
    Ok(WorkStartResponse {
        activity_id: None,
        session_id: None,
        command_id: done["command_id"].as_str().map(str::to_owned),
        status: Some("accepted".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ulid_is_26_characters_and_sorts_by_time() {
        let first = ulid();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second = ulid();
        assert_eq!(first.len(), 26);
        assert!(first < second);
        assert!(first.chars().all(|c| c.is_ascii_alphanumeric()));
    }
}
