//! A sub-agent another harness runs (chat-harnesses H32): `harness::spawn`
//! with a `harness` other than `iii` starts the child as a conversation of
//! that harness, through the foreign-turn path `harness::send` takes
//! (`ext_turn`). It is a sub-agent like an iii child: the dispatcher's parent
//! link (never the model's arguments), the depth and fan-out guards, the
//! report that wakes the parent with the child's final reply, the stop
//! cascade and the tree delete. Its agent works with its own permissions,
//! so only a harness that declares `permissions` (its agent's questions
//! reach the person as cards) and `delegation` (its worker runs a sub-agent
//! with no more permission than the person's own) runs one, and an agent
//! still never drives it
//! (H18): no send, no answer, no turn control. Its only follow-up is another
//! spawn into the same child.

use serde_json::{Value, json};

use crate::child_report::Armed;
use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::{self, TurnOpts};
use crate::functions::harnesses::{self, ForeignTarget, HarnessModelsRequest, III, Route};
use crate::functions::send;
use crate::functions::spawn::SpawnRequest;
use crate::prompt::SystemPromptStrategy;
use crate::subagent::{self, ChildIds};
use crate::types::turn::{ParentLink, TurnRecord, fs_scope_metadata};

/// The harness a spawn names, when it is not `iii`.
pub(crate) fn foreign_harness(req: &SpawnRequest) -> Option<&str> {
    req.harness
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty() && *h != III)
}

/// What only an iii sub-agent takes, as the spawn spells it. A child in
/// another harness runs that harness's own agent, with its own prompt, tools
/// and limits: these would be silently ignored there, so they are refused.
pub(crate) fn iii_only_options(req: &SpawnRequest) -> Vec<&'static str> {
    let mut named = Vec::new();
    if req.agent.is_some() {
        named.push("agent");
    }
    let Some(o) = req.options.as_ref() else {
        return named;
    };
    let fields = [
        ("options.system_prompt", o.system_prompt.is_some()),
        (
            "options.system_prompt_strategy",
            o.system_prompt_strategy != SystemPromptStrategy::default(),
        ),
        ("options.max_turns", o.max_turns.is_some()),
        ("options.max_output_tokens", o.max_output_tokens.is_some()),
        ("options.output", o.output.is_some()),
        (
            "options.max_validation_retries",
            o.max_validation_retries.is_some(),
        ),
        ("options.functions", o.functions.is_some()),
        ("options.skills", o.skills.is_some()),
        ("options.orchestrator", o.orchestrator == Some(true)),
        ("options.max_children", o.max_children.is_some()),
    ];
    named.extend(fields.iter().filter(|(_, set)| *set).map(|(name, _)| *name));
    named
}

/// A direct `harness::spawn` naming another harness: there is no turn whose
/// session the child would report to, and no dispatcher to vouch for one.
pub(crate) fn outside_turn(harness: &str) -> HarnessError {
    HarnessError::rejected(
        "delegation_outside_turn",
        format!(
            "A sub-agent in {harness} starts only from an agent's turn, which it reports to. \
             To open a {harness} conversation, use harness::send."
        ),
        json!({ "harness": harness }),
    )
}

/// Start (or re-task) `req`'s child in `harness` for the turn `parent`,
/// spawning through `link`. The guards of [`subagent::spawn_from_turn`]
/// already ran; `reuse_only` is its at-capacity admission.
pub(crate) async fn spawn(
    deps: &Deps,
    cfg: &WorkerConfig,
    req: &SpawnRequest,
    harness: &str,
    link: &ParentLink,
    parent: &TurnRecord,
    reuse_only: bool,
) -> Result<ChildIds, HarnessError> {
    // Everything locally fallible first: a refused spawn leaves no session.
    let refused = iii_only_options(req);
    if !refused.is_empty() {
        return Err(HarnessError::rejected(
            "iii_only_options",
            format!(
                "A sub-agent in {harness} runs that harness's own agent; it takes only task, \
                 display, model, provider, session_id, options.thinking_level and \
                 options.filesystem_root. Drop {}: they configure an iii sub-agent.",
                refused.join(", ")
            ),
            json!({ "harness": harness, "options": refused }),
        ));
    }
    let task = send::normalize_message(req.task.clone())?;
    let display = subagent::normalize_display(req.display.as_ref())?;
    let options = req.options.clone().unwrap_or_default();
    let cwd = child_root(cfg, parent, options.filesystem_root.as_deref())?;
    let (route, _) =
        harnesses::resolve_route(deps, Some(harness), req.session_id.as_deref()).await?;
    let Route::Foreign(target) = route else {
        return Err(HarnessError::Internal(format!(
            "{harness} resolved to the iii harness"
        )));
    };
    // Both, from the harness's own description: `permissions` (its agent's
    // questions reach the person) and `delegation` (its worker clamps a
    // sub-agent's permissions). A worker that predates H32 declares
    // `permissions` but would run the child with the person's own flags.
    if !(target.permissions && target.delegation) {
        return Err(HarnessError::rejected(
            "unsupported_by_harness",
            format!(
                "{} cannot run a sub-agent here: its worker does not run one with the person \
                 answering its permission questions. Update the {} worker, or use another \
                 harness.",
                target.name, target.worker
            ),
            json!({ "harness": target.harness, "what": "delegation" }),
        ));
    }
    if options.thinking_level.is_some() && !target.effort {
        return Err(HarnessError::rejected(
            "unsupported_by_harness",
            format!(
                "{} has no effort control: drop options.thinking_level.",
                target.name
            ),
            json!({ "harness": target.harness, "what": "thinking_level" }),
        ));
    }
    let (model, provider) = child_model(deps, &target, req).await?;

    let session = deps.session().await;
    let project = crate::functions::projects::session_project(&session, &link.session_id).await;
    let metadata = subagent::session_metadata_with_scope(
        subagent::child_session_metadata(
            Some(link),
            None,
            parent.depth + 1,
            display.as_ref(),
            None,
            project.as_deref(),
        ),
        Some(&fs_scope_metadata(&cwd)),
    );
    let title = display.as_ref().map(|d| d.name.as_str());
    let topology = deps.topology.lock().await;
    crate::functions::delete_session_tree::ensure_live(deps, &link.session_id).await?;
    if !session.exists(&link.session_id).await? {
        return Err(HarnessError::InvalidRequest(
            "spawn parent is absent".into(),
        ));
    }
    let (child, reused) = match req.session_id.as_deref() {
        Some(id) => {
            crate::functions::delete_session_tree::ensure_live(deps, id).await?;
            let existing = if reuse_only {
                let stored = session.stored(id).await?.ok_or_else(|| {
                    HarnessError::InvalidRequest(format!(
                        "spawn session_id `{id}` no longer exists: the turn is already at its \
                         max_children creation cap, so this call may reuse an existing session \
                         but cannot recreate one"
                    ))
                })?;
                Some((stored.metadata, stored.harness))
            } else {
                let kind = subagent::parent_session_kind(&session, Some(link)).await?;
                let ensured = session
                    .ensure(
                        id,
                        &target.harness,
                        title,
                        metadata.as_ref(),
                        kind.as_deref(),
                    )
                    .await?;
                (!ensured.created).then_some((ensured.metadata, ensured.stored_harness))
            };
            // Re-tasking: only a child of this caller, in this harness, that
            // a person can still write to. `ext_turn::delegate` checks the
            // rest under the child's lock.
            if let Some((stored, stored_harness)) = &existing {
                harnesses::check_session_harness(
                    Some(&target.harness),
                    id,
                    stored_harness
                        .as_deref()
                        .filter(|h| !h.is_empty())
                        .unwrap_or(III),
                )?;
                send::ensure_writable(stored, id)?;
                subagent::validate_turn_reuse(
                    &link.session_id,
                    id,
                    stored.get("parent_session_id").and_then(Value::as_str),
                )?;
            }
            (id.to_string(), existing.is_some())
        }
        None => {
            let kind = subagent::parent_session_kind(&session, Some(link)).await?;
            let id = session
                .create(&target.harness, title, metadata.as_ref(), kind.as_deref())
                .await?;
            (id, false)
        }
    };
    drop(topology);

    // Armed before the turn starts, so no end can miss it.
    let armed = {
        let _topology = deps.topology.lock().await;
        crate::functions::delete_session_tree::ensure_live(deps, &link.session_id).await?;
        crate::child_report::arm(deps, link, Some(parent), &child, title.unwrap_or(&child)).await?
    };
    let opts = TurnOpts {
        model,
        provider,
        thinking_level: options.thinking_level,
        cwd: Some(cwd),
        parent_session_id: Some(link.session_id.clone()),
    };
    let started = ext_turn::delegate(deps, &target, &child, task, opts, reused).await;
    let turn_id = match started {
        Ok(turn_id) => turn_id,
        Err(error) => {
            if let Armed::Created(b) = &armed {
                crate::child_report::disarm(deps, b).await;
            }
            return Err(error);
        }
    };
    tracing::info!(
        parent = %link.session_id, child = %child, harness = %target.harness, reused,
        "an agent started a sub-agent in another harness"
    );
    Ok(ChildIds {
        session_id: child,
        turn_id,
        reused,
        report: armed.report(),
    })
}

/// The folder a foreign child works in: the caller's root, or a folder
/// inside it that the spawn names (narrow, never widen). A caller without a
/// root has the default one, as a new chat does.
fn child_root(
    cfg: &WorkerConfig,
    parent: &TurnRecord,
    requested: Option<&str>,
) -> Result<String, HarnessError> {
    let caller = parent
        .options
        .filesystem_root()
        .map(str::to_string)
        .or_else(|| cfg.resolved_default_filesystem_root())
        .ok_or_else(|| {
            HarnessError::InvalidRequest(
                "a sub-agent in another harness works in your session's folder, and this \
                 session has none"
                    .into(),
            )
        })?;
    let Some(requested) = requested else {
        return Ok(caller);
    };
    if !std::path::Path::new(requested).is_absolute() {
        return Err(HarnessError::InvalidRequest(format!(
            "spawn filesystem_root must be an absolute path, got {requested:?}"
        )));
    }
    let resolve = |path: &str| subagent::resolve_confined(std::path::Path::new(path));
    let inside = resolve(requested)
        .zip(resolve(&caller))
        .is_some_and(|(child, root)| child.starts_with(root));
    if !inside {
        return Err(HarnessError::rejected(
            "outside_caller_root",
            format!(
                "spawn filesystem_root {requested:?} is outside your folder {caller:?}: a \
                 sub-agent in another harness works in your folder or one inside it. Omit \
                 filesystem_root to use yours."
            ),
            json!({ "filesystem_root": requested, "root": caller }),
        ));
    }
    Ok(requested.to_string())
}

/// The model a foreign child runs on: a row of the harness's
/// `harness::harnesses::models`, and its provider. None named: the
/// harness's own default.
async fn child_model(
    deps: &Deps,
    target: &ForeignTarget,
    req: &SpawnRequest,
) -> Result<(Option<String>, Option<String>), HarnessError> {
    let provider = req
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    let Some(model) = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
    else {
        if provider.is_some() {
            return Err(HarnessError::InvalidRequest(
                "spawn provider needs a model: name both, or neither for the harness's default"
                    .into(),
            ));
        }
        return Ok((None, None));
    };
    let list = harnesses::models(
        deps,
        HarnessModelsRequest {
            harness: Some(target.harness.clone()),
        },
    )
    .await?;
    let row = list
        .models
        .iter()
        .find(|row| row.id == model && provider.is_none_or(|p| p == row.provider));
    match row {
        Some(row) => Ok((Some(row.id.clone()), Some(row.provider.clone()))),
        None => {
            let ids: Vec<&str> = list.models.iter().map(|row| row.id.as_str()).collect();
            Err(HarnessError::rejected(
                "unknown_model",
                format!(
                    "{} has no model {model:?}{}. Pick one from harness::harnesses::models \
                     {{\"harness\":\"{}\"}}: {}.",
                    target.name,
                    provider
                        .map(|p| format!(" from provider {p:?}"))
                        .unwrap_or_default(),
                    target.harness,
                    if ids.is_empty() {
                        "it lists none, so omit model".to_string()
                    } else {
                        ids.join(", ")
                    }
                ),
                json!({ "harness": target.harness, "model": model, "models": ids }),
            ))
        }
    }
}

#[cfg(test)]
#[path = "delegation_tests.rs"]
mod tests;
