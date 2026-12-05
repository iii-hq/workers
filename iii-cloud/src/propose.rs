//! `iii-cloud::propose`: the agent prepares a rollback, a cancel or a retry and the person confirms it on the
//! card in the chat, which opens the page's dialog. Reads only (GET): the write is the page's own.

use std::sync::Arc;

use serde_json::Value;

use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::types::*;

pub(crate) fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

fn brief(d: &Value) -> Res<ProposalDeployment> {
    let (Some(id), Some(number), Some(sha), Some(status)) = (
        text(d, "id"),
        d.get("number").and_then(Value::as_u64),
        d.pointer("/commit/sha").and_then(Value::as_str),
        text(d, "status"),
    ) else {
        return Err(CloudError::new(
            "CLOUD_ERROR",
            "iii cloud answered a deployment this worker can't read.",
        ));
    };
    Ok(ProposalDeployment {
        id,
        number,
        sha: sha.to_owned(),
        message: d
            .pointer("/commit/message")
            .and_then(Value::as_str)
            .map(str::to_owned),
        status,
        finished_at: text(d, "finished_at"),
    })
}

fn refuse(code: &str, message: String) -> CloudError {
    CloudError::new(code, message)
}

pub async fn propose(ctx: &Arc<Ctx>, request: ProposeRequest) -> Res<Proposal> {
    let project = ctx
        .store
        .read(|s| s.project.clone())
        .ok_or_else(CloudError::no_project)?;
    let env = project
        .environments
        .iter()
        .find(|e| e.id == request.environment_id)
        .ok_or_else(|| CloudError::invalid("no such environment in this project"))?;
    let team = project
        .team
        .as_ref()
        .map(|t| t.id.clone())
        .or_else(|| {
            ctx.store.read(|s| {
                s.connection
                    .as_ref()
                    .and_then(|c| c.api_key.as_ref())
                    .map(|k| k.team_id.clone())
            })
        })
        .ok_or_else(CloudError::no_project)?;
    // The id goes into a path: a UUID, never a path segment of its own.
    if !request
        .deployment_id
        .chars()
        .all(|c| c.is_ascii_hexdigit() || c == '-')
    {
        return Err(CloudError::invalid("deployment_id is not a deployment id"));
    }
    let base = format!("/teams/{team}/environments/{}", env.id);
    let raw = ctx
        .call(&Req::get(format!(
            "{base}/deployments/{}",
            request.deployment_id
        )))
        .await?;
    let deployment = brief(&raw)?;
    if text(&raw, "environment_id").is_some_and(|e| e != env.id) {
        return Err(CloudError::invalid(
            "that deployment belongs to another environment",
        ));
    }
    let (n, name) = (deployment.number, &env.name);
    let list = ctx.call(&Req::get(format!("{base}/deployments"))).await?;
    let serving = match list.get("deployments").and_then(Value::as_array) {
        Some(all) => all
            .iter()
            .find(|d| d.get("current").and_then(Value::as_bool) == Some(true))
            .map(brief)
            .transpose()?,
        None => None,
    };

    let preview = match request.action {
        ProposeAction::Rollback => {
            if serving.as_ref().is_some_and(|s| s.id == deployment.id) {
                return Err(refuse(
                    "ALREADY_LIVE",
                    format!(
                        "#{n} is already what {name} serves, so there is nothing to roll back."
                    ),
                ));
            }
            // A rollback brings back a deployment that served: ready (current) or replaced by a later one.
            if !matches!(deployment.status.as_str(), "ready" | "replaced") {
                return Err(refuse(
                    "NOT_A_ROLLBACK_TARGET",
                    format!(
                        "#{n} never went live on {name} (it is {}), so it can't be rolled back to.",
                        deployment.status
                    ),
                ));
            }
            let p = ctx
                .call(&Req::get(format!(
                    "{base}/deployments/{}/rollback",
                    deployment.id
                )))
                .await?;
            Some(serde_json::from_value::<ProposalPreview>(p).map_err(|_| {
                CloudError::new(
                    "CLOUD_ERROR",
                    "iii cloud answered a rollback preview this worker can't read.",
                )
            })?)
        }
        ProposeAction::Cancel => {
            if !matches!(
                deployment.status.as_str(),
                "queued" | "in_progress" | "needs_action"
            ) {
                return Err(refuse(
                    "NOT_RUNNING",
                    format!(
                        "#{n} is not running or waiting on {name} (it is {}), so there is nothing to cancel.",
                        deployment.status
                    ),
                ));
            }
            None
        }
        ProposeAction::Retry => {
            if !matches!(deployment.status.as_str(), "failed" | "canceled") {
                return Err(refuse(
                    "NOT_RETRYABLE",
                    format!(
                        "#{n} did not fail or get canceled on {name} (it is {}), so there is nothing to retry.",
                        deployment.status
                    ),
                ));
            }
            None
        }
    };
    Ok(Proposal {
        action: request.action,
        environment_id: env.id.clone(),
        environment: env.name.clone(),
        project: project
            .cloud_project
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| project.repository.clone()),
        deployment,
        serving,
        preview,
    })
}
