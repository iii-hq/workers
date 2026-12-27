//! A sub-agent another harness runs (chat-harnesses H32): `harness::spawn`
//! with a `harness` other than `iii` starts the child as a conversation of
//! that harness, through the foreign-turn path `harness::send` takes
//! (`ext_turn`). It is a sub-agent like an iii child: the dispatcher's parent
//! link (never the model's arguments), the depth and fan-out guards, the
//! report that notifies the parent with the child's final reply, the stop
//! cascade and the tree delete. Its agent works with its own permissions,
//! so only a harness that declares `delegation` runs one (its worker runs a
//! sub-agent with no more permission than the person's own, and its agent's
//! questions reach the person as cards), and an agent still never drives it
//! (H18): no send, no answer, no turn control. Its only follow-up is another
//! spawn into the same child.

use serde_json::{Value, json};

use crate::child_report::AddedReport;
use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::{self, TurnOpts};
use crate::functions::harnesses::{
    self, ForeignTarget, HarnessModelsRequest, HarnessState, HarnessesListRequest,
    HarnessesListResponse, III, Route,
};
use crate::functions::send;
use crate::functions::spawn::SpawnRequest;
use crate::prompt::SystemPromptStrategy;
use crate::subagent::{self, ChildIds};
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::{
    FS_SCOPE_KEY, FS_SCOPE_ROOT_KEY, ParentLink, TurnRecord, fs_scope_metadata,
};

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

/// What a spawn into `harness` must pass before anything is read or written
/// for it, on both of its paths (the turn's own call, a hook's hold
/// releasing it):
///
/// - where approval-gate runs (its `approval::gate` observes the pre-call
///   hook), the person approved it (`released_by_gate`): its agent runs
///   with the person's own permissions there, so the gate asks the person
///   for each one, whatever the caller's policy allows. A spawn the gate
///   did not hold and release is refused, so a gate that fails to hold it
///   (one older than this harness) starts nothing. Where no approval gate
///   runs, it goes by the engine's trust, as every other agent call does;
/// - the parent session is not held to its folder: neither that nor its
///   functions would hold a sub-agent there;
/// - the parent turn is not stopping, so no child starts after the stop
///   cascade went by;
/// - a `session_id` the agent names is one the harness could have made;
/// - the task reaches the agent as a message: a terminal agent reads a
///   leading `!`, `/`, `&` or `#` as a command, and a control character as
///   a key; an ACP agent gets its slash commands as plain prompts, so a
///   leading `/` cannot be told from one there either.
pub(crate) fn admit(
    deps: &Deps,
    parent: &TurnRecord,
    req: &SpawnRequest,
    harness: &str,
    released_by_gate: bool,
) -> Result<(), HarnessError> {
    if !released_by_gate && deps.hooks.approval_gate_bound() {
        return Err(HarnessError::rejected(
            "delegation_needs_approval",
            format!(
                "A sub-agent in {harness} runs with the person's own permissions there, and \
                 this engine's approval gate asks the person for each one, but this spawn \
                 reached the harness without their approval: the approval gate is older than \
                 this harness, or its hook does not cover this call. Tell the person; do not \
                 retry it."
            ),
            json!({ "harness": harness }),
        ));
    }
    // That harness runs its own tools under the person's permissions: neither
    // the folder nor the functions this session is held to reach it.
    if parent.options.keeps_to_folder() {
        return Err(HarnessError::rejected(
            "session_held",
            format!(
                "This chat is held to its folder and to what it was opened with, and a sub-agent \
                 in {harness} would be held to neither. Drop `harness` to start an iii sub-agent, \
                 or open a new chat to change things."
            ),
            json!({ "harness": harness }),
        ));
    }
    stopping(deps, parent)?;
    if let Some(id) = req.session_id.as_deref() {
        check_session_id(id)?;
    }
    let task = send::normalize_message(req.task.clone())?;
    typed_refusal(&task, harness)
}

/// A turn the person stopped starts no sub-agent: the stop's cascade may
/// already have gone past its children.
fn stopping(deps: &Deps, parent: &TurnRecord) -> Result<(), HarnessError> {
    if parent.abort || deps.cancels.is_fired(&parent.turn_id) {
        return Err(HarnessError::rejected(
            "parent_stopping",
            "Your turn is stopping: no sub-agent starts now.",
            json!({ "turn_id": parent.turn_id }),
        ));
    }
    Ok(())
}

/// The longest `session_id` an agent may name for a sub-agent in another
/// harness. The harness's own ids (`s_` and 32 hex digits) are far shorter.
const SESSION_ID_MAX: usize = 128;

/// A `session_id` an agent names: letters, digits, `_` and `-`, as the ids
/// the harness makes. It keys state records and the other worker's files,
/// so nothing else reaches them.
fn check_session_id(id: &str) -> Result<(), HarnessError> {
    let fits = !id.is_empty()
        && id.len() <= SESSION_ID_MAX
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
    if fits {
        return Ok(());
    }
    Err(HarnessError::rejected(
        "invalid_session_id",
        format!(
            "spawn session_id {id:?} is not a session id: use letters, digits, _ and - \
             (at most {SESSION_ID_MAX}), or the session_id an earlier spawn answered."
        ),
        json!({ "session_id": id }),
    ))
}

/// The characters a terminal agent reads, at the start of what is typed,
/// as a command instead of a message: Claude Code's `!` (a shell command,
/// run with no permission question), `/` (a command or skill), `&` (a
/// background or cloud task) and `#` (a memory entry, before 2.0.70).
pub(crate) const COMMAND_PREFIXES: [char; 4] = ['!', '/', '&', '#'];

/// The text a terminal agent's worker types for `message`: a string
/// `content`, or its text blocks one per line.
fn typed_text(message: &crate::types::message::AgentMessage) -> String {
    let value = serde_json::to_value(message).unwrap_or_default();
    match &value["content"] {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Why `task` cannot be typed for a sub-agent in `harness`, if it cannot.
fn typed_refusal(
    task: &crate::types::message::AgentMessage,
    harness: &str,
) -> Result<(), HarnessError> {
    let text = typed_text(task);
    if let Some(prefix) = text
        .trim_start()
        .chars()
        .next()
        .filter(|c| COMMAND_PREFIXES.contains(c))
    {
        return Err(HarnessError::rejected(
            "task_command_prefix",
            format!(
                "A task for a sub-agent in {harness} cannot start with {prefix:?}: an agent \
                 there may read a leading ! / & or # as a command, not as your message. Start \
                 the task with a word."
            ),
            json!({ "harness": harness, "prefix": prefix.to_string() }),
        ));
    }
    if let Some(control) = text
        .chars()
        .find(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
    {
        return Err(HarnessError::rejected(
            "task_control_character",
            format!(
                "A task for a sub-agent in {harness} cannot hold the control character U+{:04X}: \
                 a terminal would read it as a key. Send plain text.",
                control as u32
            ),
            json!({ "harness": harness, "character": format!("U+{:04X}", control as u32) }),
        ));
    }
    Ok(())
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
/// and [`admit`] already ran; `reuse_only` is its at-capacity admission.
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
    let display = display.or_else(|| match &task {
        AgentMessage::User(user) => {
            subagent::named_by_task(&ContentBlock::join_text(&user.content))
        }
        _ => None,
    });
    let options = req.options.clone().unwrap_or_default();
    let mut cwd = child_root(cfg, parent, options.filesystem_root.as_deref())?;
    let mut target = foreign_target(deps, harness, req).await?;
    // The harness's own description: its worker clamps a sub-agent's
    // permissions, and its agent's questions reach the person. A worker that
    // predates H32 would run the child with the person's own flags.
    if !target.delegation {
        // Read again: an ACP agent declares it only once it was checked,
        // which changes nothing in the registry the routes are kept for.
        let list = harnesses::list(deps, HarnessesListRequest::default()).await?;
        target = foreign_target(deps, harness, req).await?;
        if !target.delegation {
            return Err(HarnessError::rejected(
                "unsupported_by_harness",
                no_delegation(&target, &list),
                json!({ "harness": target.harness, "what": "delegation" }),
            ));
        }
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
    // The parent's limits are its sub-agent's, and only a harness that holds
    // a conversation to them runs one.
    let functions = parent.options.functions.as_ref();
    let limits = functions
        .filter(|policy| policy.asks())
        .and_then(|policy| crate::policy::subset_policy(Some(policy), None));
    if limits.is_some() && !target.limits {
        return Err(HarnessError::rejected(
            "limits_not_held",
            format!(
                "This conversation asks the person before some calls, and {} would not hold a \
                 sub-agent to that. Drop `harness` to start an iii sub-agent.",
                target.name
            ),
            json!({ "harness": target.harness }),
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
                // Its agent keeps the folder it started in.
                if let Some(root) = options.filesystem_root.as_deref() {
                    return Err(HarnessError::rejected(
                        "iii_only_options",
                        format!(
                            "A sub-agent in {harness} keeps the folder it started in: drop \
                             options.filesystem_root ({root:?}) to give session {id} another \
                             task, or omit session_id to start a sub-agent in that folder."
                        ),
                        json!({ "harness": harness, "options": ["options.filesystem_root"] }),
                    ));
                }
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
                // Not the caller's own: an ACP agent would move there.
                let root = stored
                    .get(FS_SCOPE_KEY)
                    .and_then(|scope| scope.get(FS_SCOPE_ROOT_KEY))
                    .and_then(Value::as_str);
                if let Some(root) = root {
                    cwd = root.to_string();
                }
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

    // Added before the turn starts, so no end can miss it.
    let added = {
        let _topology = deps.topology.lock().await;
        crate::functions::delete_session_tree::ensure_live(deps, &link.session_id).await?;
        crate::child_report::add_report(deps, link, Some(parent), &child, title.unwrap_or(&child))
            .await?
    };
    let opts = TurnOpts {
        model,
        provider,
        thinking_level: options.thinking_level,
        cwd: Some(cwd),
        parent_session_id: Some(link.session_id.clone()),
        instructions: None,
        limits,
        person: false,
        already_runs: false,
    };
    // A stop that came while the child was being set up.
    let started = match stopping(deps, parent) {
        Ok(()) => ext_turn::delegate(deps, &target, &child, task, opts, reused).await,
        Err(error) => Err(error),
    };
    let turn_id = match started {
        Ok(turn_id) => turn_id,
        Err(error) => {
            if let AddedReport::Created(b) = &added {
                crate::child_report::roll_back_report(deps, b).await;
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
        report: added.report(),
    })
}

async fn foreign_target(
    deps: &Deps,
    harness: &str,
    req: &SpawnRequest,
) -> Result<ForeignTarget, HarnessError> {
    let session_id = req.session_id.as_deref();
    match harnesses::resolve_route(deps, Some(harness), session_id).await? {
        (Route::Foreign(target), _) => Ok(target),
        (Route::Iii, _) => Err(HarnessError::Internal(format!(
            "{harness} resolved to the iii harness"
        ))),
    }
}

/// Why `target` runs no sub-agent, and what does.
fn no_delegation(target: &ForeignTarget, list: &HarnessesListResponse) -> String {
    let able: Vec<String> = (list.harnesses.iter())
        .filter(|h| h.capabilities.delegation && h.state == HarnessState::Ready)
        .map(|h| format!("{} (`{}`)", h.name, h.id))
        .collect();
    let able = match able.is_empty() {
        true => "Drop".to_string(),
        false => format!("These can: {}. Or drop", able.join(", ")),
    };
    format!(
        "{} cannot run a sub-agent: its worker {} does not declare that a sub-agent there asks \
         the person before it does more than it may do alone. {able} `harness` to start an iii \
         sub-agent.",
        target.name, target.worker
    )
}

/// The folder a foreign child works in: the caller's root, or a folder
/// inside it that the spawn names (narrow, never widen). A caller without a
/// root has the default one, as a new chat does. Answered with its links
/// resolved, the path checked is the path used: the other worker starts its
/// agent there, and refuses it once a link appears on the way.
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
    let resolve = |path: &str| subagent::resolve_confined(std::path::Path::new(path));
    let text = |path: std::path::PathBuf| path.to_string_lossy().into_owned();
    let Some(requested) = requested else {
        return Ok(resolve(&caller).map(text).unwrap_or(caller));
    };
    if !std::path::Path::new(requested).is_absolute() {
        return Err(HarnessError::InvalidRequest(format!(
            "spawn filesystem_root must be an absolute path, got {requested:?}"
        )));
    }
    let inside = resolve(requested)
        .zip(resolve(&caller))
        .filter(|(child, root)| child.starts_with(root));
    let Some((child, _)) = inside else {
        return Err(HarnessError::rejected(
            "outside_caller_root",
            format!(
                "spawn filesystem_root {requested:?} is outside your folder {caller:?}: a \
                 sub-agent in another harness works in your folder or one inside it. Omit \
                 filesystem_root to use yours."
            ),
            json!({ "filesystem_root": requested, "root": caller }),
        ));
    };
    Ok(text(child))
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
