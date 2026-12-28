//! Sub-agent spawning (harness.md § Sub-agents). A child is an ordinary
//! harness run in a child session, seeded through the same CAS as
//! `harness::send`. A spawn returns the child's ids at once. An in-turn spawn,
//! or a direct one naming `parent_session_id`, first adds a harness-owned once
//! observer that notifies the parent (`child_report`), so the child's end
//! notifies the parent with its final reply, or only with a failure when the
//! parent created an observer of its own in that turn. The `ParentLink` serves event filters, console nesting
//! and the stop cascade.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::call::ResultData;
use crate::child_report::{AddedReport, Mode, Report};
use crate::clients::SessionClient;
use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::send::{self as send, MessageInput, TurnLineage, normalize_message};
use crate::functions::spawn::{SpawnRequest, SubagentDisplay};
use crate::ids;
use crate::policy;
use crate::prompt;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::model::{Model, ThinkingLevel};
use crate::types::turn::{
    ExposeMode, FunctionPolicy, ParentLink, TurnOptions, TurnRecord, TurnStatus, fs_scope_metadata,
};

/// The ids of a freshly-seeded child turn.
pub struct ChildIds {
    pub session_id: String,
    pub turn_id: String,
    /// The named session already existed — its transcript and parent linkage
    /// were retained (in-turn reuse is confined to a child the caller spawned).
    pub reused: bool,
    pub report: Report,
    /// See [`send::SendResponse::model_kept`].
    pub model_kept: Option<crate::hooks::ModelRef>,
}

/// Guarded spawn from a live turn (the dispatch path AND the approval-release
/// path): enforce depth/fan-out, subset the policy against the parent, seed
/// the child with full linkage, and return its ids immediately. Guard
/// violations return an `is_error` result (never a throw) so the model can
/// adapt. `released_by_gate`: approval-gate held the call and the person's
/// approval released it, which a sub-agent in another harness needs where
/// that gate runs ([`crate::delegation::admit`]).
pub async fn spawn_from_turn(
    deps: &Deps,
    parent: &TurnRecord,
    call_id: &str,
    arguments: &Value,
    released_by_gate: bool,
) -> Result<ChildIds, ResultData> {
    let cfg = deps.cfg().await;
    let req: SpawnRequest = serde_json::from_value(arguments.clone()).map_err(|e| {
        is_error(
            "harness/invalid_request",
            format!("invalid spawn arguments: {e}"),
        )
    })?;
    // A sub-agent in another harness (chat-harnesses H32): its own checks
    // come before anything is read for it.
    if let Some(harness) = crate::delegation::foreign_harness(&req) {
        crate::delegation::admit(deps, parent, &req, harness, released_by_gate)
            .map_err(|e| is_error(e.code(), e.to_string()))?;
    }
    // Depth budget.
    if parent.depth + 1 > cfg.max_depth {
        return Err(is_error(
            "harness/spawn_depth_exceeded",
            format!(
                "spawn depth {} exceeds max_depth {}",
                parent.depth + 1,
                cfg.max_depth
            ),
        ));
    }
    // Fan-out budget: only child SESSIONS created by this turn consume slots.
    // At capacity, resolve an explicit target before rejecting it: appending a
    // task to an eligible existing session creates no child and must remain
    // available even when every creation slot has been used.
    let created = parent.created_child_session_count() as u32;
    let reuses_existing = if created >= cfg.max_children {
        request_targets_reusable_session(deps, parent, &req)
            .await
            .map_err(|e| is_error(e.code(), e.to_string()))?
    } else {
        false
    };
    enforce_fanout(created, cfg.max_children, reuses_existing)?;
    let req = Box::pin(ask_hook(deps, Some((parent, call_id)), req))
        .await
        .map_err(|e| is_error(e.code(), e.to_string()))?;

    let parent_link = ParentLink {
        session_id: parent.session_id.clone(),
        turn_id: parent.turn_id.clone(),
        function_call_id: call_id.to_string(),
    };
    // A child another harness runs (chat-harnesses H32): same link, guards
    // and report, through that harness's turn path.
    if let Some(harness) = crate::delegation::foreign_harness(&req) {
        return crate::delegation::spawn(
            deps,
            &cfg,
            &req,
            harness,
            &parent_link,
            parent,
            reuses_existing,
        )
        .await
        .map_err(|e| is_error(e.code(), e.to_string()));
    }
    seed_child(
        deps,
        &cfg,
        &req,
        Some(&parent_link),
        Some(parent),
        reuses_existing,
    )
    .await
    .map_err(|e| is_error(e.code(), e.to_string()))
}

/// At-capacity preflight for an explicitly named session. A successful result
/// switches `seed_child` to reuse-only admission: it rechecks existence and
/// ownership, but can no longer create the target if it disappears meanwhile.
async fn request_targets_reusable_session(
    deps: &Deps,
    parent: &TurnRecord,
    req: &SpawnRequest,
) -> Result<bool, HarnessError> {
    let Some(target_session_id) = req.session_id.as_deref() else {
        return Ok(false);
    };
    let session = deps.session().await;
    let Some(metadata) = session.metadata_of(target_session_id).await? else {
        return Ok(false);
    };
    validate_turn_reuse(
        &parent.session_id,
        target_session_id,
        metadata.get("parent_session_id").and_then(Value::as_str),
    )?;
    Ok(true)
}

fn enforce_fanout(
    created: u32,
    max_children: u32,
    reuses_existing: bool,
) -> Result<(), ResultData> {
    if reuses_existing || created < max_children {
        return Ok(());
    }
    Err(is_error(
        "harness/spawn_fanout_exceeded",
        format!(
            "{created} child sessions created this turn at or above max_children \
             {max_children} — the cap is PER TURN. Consolidate the remaining work into the \
             children already running (one child can cover several parts), or start the \
             remainder from a later turn (e.g. the one your next notification starts); do not \
             retry this spawn in this turn."
        ),
    ))
}

/// The immediate function result for a successful fire-and-forget spawn.
pub fn spawned_result(child: &ChildIds) -> ResultData {
    let ids = json!({
        "child_session_id": child.session_id,
        "child_turn_id": child.turn_id,
    });
    let reuse_note = if child.reused {
        "\nreused: the named session already existed (inside your own tree) — its prior \
         transcript is retained and this task was appended to it."
    } else {
        ""
    };
    let kept = child.model_kept.as_ref().map(|kept| {
        format!(
            "\nmodel_kept: the session moved on meanwhile and runs on {}, not on the model this \
             spawn would have used.",
            json!(kept)
        )
    });
    let kept = kept.unwrap_or_default();
    let wait = match child.report {
        Report::On(Mode::All) => {
            "\nWhen it ends, its final reply notifies you as `[notification] child <name> finished: …` \
             (a failed or max_turns end as `[notification] child ended: …`). End your turn once \
             every child is spawned; do not poll, and do not state its result before that \
             notification. `harness::status` gives child health; its transcript is partial \
             while status is running."
        }
        Report::On(Mode::Failures) => {
            "\nThe observer you created carries its result; only a failed or max_turns end also \
             notifies you, as `[notification] child ended: …`. End your turn once every child is spawned. \
             `harness::status` gives child health; its transcript is partial while status is \
             running."
        }
        Report::Capacity => {
            "\nNo report will come: this session already holds 64 observers. To wait for its \
             result, observe the destination its task writes and read it once, or \
             unobserve one you no longer need. `harness::status` gives child health; its \
             transcript is partial while status is running."
        }
        Report::Off => {
            "\nTo wait for its result: observe the destination its task \
             writes (e.g. `harness::observe` on `state::on-changed`) BEFORE spawning — if you have not, \
             observe it now and read the destination once — then end your turn once every child is spawned. `harness::status` gives \
             child health; its transcript is partial while status is running."
        }
    };
    let mut details = json!({
        "child_session_id": child.session_id,
        "child_turn_id": child.turn_id,
        "reused": child.reused,
        "report": child.report.as_str(),
    });
    if let Some(kept) = &child.model_kept {
        details["model_kept"] = json!(kept);
    }
    ResultData {
        content: vec![ContentBlock::text(format!("{ids}{reuse_note}{kept}{wait}"))],
        is_error: false,
        details,
    }
}

/// Direct-call entry (a consumer starting a linked child). No parent linkage
/// or subsetting — the request's policy applies as-is, minus the leaf deny
/// set unless the spawn passed `options.orchestrator: true`. A named
/// `parent_session_id` gets the child's report. A child in another harness
/// starts only from a turn ([`crate::delegation`]).
pub async fn spawn_child(
    deps: &Deps,
    req: &SpawnRequest,
    parent: Option<&ParentLink>,
) -> Result<ChildIds, HarnessError> {
    if let Some(harness) = crate::delegation::foreign_harness(req) {
        return Err(crate::delegation::outside_turn(harness));
    }
    let cfg = deps.cfg().await;
    let req = Box::pin(ask_hook(deps, None, req.clone())).await?;
    seed_child(deps, &cfg, &req, parent, None, false).await
}

/// `req` as the `pre_subagent` hook lets it start, its additions in the task.
/// `parent`: the live turn and its call.
async fn ask_hook(
    deps: &Deps,
    parent: Option<(&TurnRecord, &str)>,
    mut req: SpawnRequest,
) -> Result<SpawnRequest, HarnessError> {
    if !deps.iii.is_observed(crate::hooks::ON_PRE_SUBAGENT_FN) {
        return Ok(req);
    }
    let mut task = normalize_message(req.task.clone())?;
    let harness = crate::delegation::foreign_harness(&req).map(str::to_string);
    let subagent = crate::hooks::SubagentInput {
        task: ContentBlock::join_text(task.content_mut()),
        harness: harness
            .clone()
            .unwrap_or_else(|| crate::functions::harnesses::III.into()),
        agent: req.agent.clone(),
        model: req.model.clone(),
        provider: req.provider.clone(),
        session_id: req.session_id.clone(),
        function_call_id: parent.map(|(_, call_id)| call_id.to_string()),
    };
    let asked = deps.hooks.run_pre_subagent(
        parent.map(|(record, _)| record),
        req.parent_session_id.as_deref(),
        &subagent,
    );
    let answer = unless_parent_stopped(
        deps,
        parent.map(|(record, _)| record),
        req.parent_session_id.as_deref(),
        asked,
    )
    .await?;
    let added = answer.map_err(|reason| {
        let message = format!("A hook refused to start this sub-agent: {reason}");
        HarnessError::rejected("subagent_refused", message, json!({}))
    })?;
    if let Some(added) = added {
        append_to_task(&mut req.task, &added);
        // What a hook adds is typed into that harness like the task itself.
        if let Some(harness) = harness {
            let task = normalize_message(req.task.clone())?;
            crate::delegation::typed_refusal(&task, &harness)?;
        }
    }
    Ok(req)
}

/// What `hook` answers for a spawn. It is refused if the person stops the
/// parent meanwhile: the live turn, or the session a direct spawn names.
async fn unless_parent_stopped<T>(
    deps: &Deps,
    parent: Option<&TurnRecord>,
    parent_session_id: Option<&str>,
    hook: impl std::future::Future<Output = T>,
) -> Result<T, HarnessError> {
    use crate::delegation::{parent_stopping, stopping};
    let Some(record) = parent else {
        let asked_at = deps.cancels.tick(None);
        let answer = hook.await;
        return match parent_session_id {
            Some(id) if deps.cancels.stopped_since(id, Some(asked_at)).is_some() => {
                Err(parent_stopping(json!({ "session_id": id })))
            }
            _ => Ok(answer),
        };
    };
    let answer = crate::turn_loop::unless_stopped(deps, &record.turn_id, hook).await;
    stopping(deps, record)?;
    answer.ok_or_else(|| parent_stopping(json!({ "turn_id": record.turn_id })))
}

fn append_to_task(task: &mut MessageInput, added: &str) {
    match task {
        MessageInput::Text(text) => {
            text.push_str("\n\n");
            text.push_str(added);
        }
        MessageInput::Message(message) => message.content_mut().push(ContentBlock::text(added)),
    }
}

/// Resolve a child's dispatch policy. An in-turn child starts from the
/// PARENT'S policy (`subset_policy` forbids escalation and honours an explicit
/// narrower request); a parentless (direct/CLI) spawn starts from explicit
/// options, else the read-only baseline. Then the capability wall: unless the
/// spawn opted into `orchestrator: true`, the child's deny globs gain
/// [`policy::CONTROL_PLANE_DENY`] — a leaf performs its assignment and updates
/// the shared medium; it cannot spawn, message sessions, or remove
/// observers, whatever its prompt says. Denies union through subsetting,
/// so a leaf's own children stay leaves. Any real whitelist then keeps the
/// contract-discovery pair ([`policy::CHILD_DISCOVERY_ALLOW`]) and the skills
/// fetch ([`policy::CHILD_SKILLS_ALLOW`]): the sub-agent contract makes a
/// `functions::info` round mandatory, so an allow-list of just the work
/// functions quietly starves an obedient child. Those grants are
/// dispatch-level only — callable by id, reported in `dispatch_only` and kept
/// out of the child's native toolset, which stays exactly its work functions.
fn child_functions(
    cfg: &WorkerConfig,
    parent_record: Option<&TurnRecord>,
    requested: Option<&FunctionPolicy>,
    orchestrator: bool,
) -> ChildFunctions {
    let mut functions = match parent_record {
        Some(p) => policy::subset_policy(p.options.functions.as_ref(), requested),
        None => requested.cloned().or_else(|| cfg.default_functions.clone()),
    };
    if !orchestrator && let Some(p) = functions.as_mut() {
        p.deny
            .extend(policy::CONTROL_PLANE_DENY.iter().map(|s| s.to_string()));
    }
    let mut dispatch_only = Vec::new();
    if let Some(p) = functions.as_mut() {
        // An EMPTY reach is deliberate dispatch-disabled — granting a
        // browse-only catalog to a child that can call nothing helps nobody.
        let reach = p.reach();
        if !reach.is_empty() {
            for id in policy::CHILD_DISCOVERY_ALLOW
                .iter()
                .chain(policy::CHILD_SKILLS_ALLOW.iter())
            {
                // Skip when already covered (one the parent asks for is
                // asked for here too), and skip a dead entry when a deny
                // glob claims it — deny wins at dispatch either way.
                if !policy::glob_covered(id, &reach) && !policy::glob_covered(id, &p.deny) {
                    p.allow.push(id.to_string());
                    dispatch_only.push(id.to_string());
                }
            }
        }
    }
    ChildFunctions {
        policy: functions,
        dispatch_only,
    }
}

/// A child's dispatch policy plus the ids [`child_functions`] injected into
/// it. The injected ids are grants, not tools: `TurnRecord::dispatch_only_functions`
/// keeps them out of the native toolset (INT-015/INT-020 pin that toolset to
/// the work functions alone).
struct ChildFunctions {
    policy: Option<FunctionPolicy>,
    dispatch_only: Vec<String>,
}

/// Most contracts a child is seeded with — the same bound as the listing in
/// the dispatch-policy aid (`turn_loop::policy_aid`).
pub(crate) const MAX_SEEDED_CONTRACTS: usize = 30;
/// Who preloaded a child's seeded contracts, in its block.
const CHILD_SEED_SCOPE: &str = "this sub-agent task";
/// Who preloaded a folder conversation's, in its block.
pub(crate) const FOLDER_SEED_SCOPE: &str = "this conversation's folder";
/// The share of its model's input window, in percent, a folder
/// conversation's preloaded contracts may take.
pub(crate) const FOLDER_PRELOAD_WINDOW_PERCENT: u64 = 10;
/// The smallest input window, in tokens, a folder conversation is preloaded
/// for.
pub(crate) const FOLDER_PRELOAD_MIN_WINDOW: u64 = 32_000;

/// A model's input window as context-manager counts it: the catalog's
/// `input_limit`, else `context_window - max_output_tokens`.
pub(crate) fn input_window(model: &Model) -> u64 {
    model
        .input_limit
        .unwrap_or_else(|| model.context_window.saturating_sub(model.max_output_tokens))
}

/// How many tokens a folder conversation's preloaded contracts may take
/// (chat-ux W3.1): 10 % of the model's [`input_window`]. Nothing below a
/// 32,000-token input window, and nothing for a model the router does not
/// list, for which context-manager assumes an 8,192-token window, so a
/// small local model keeps its room for the conversation. The default
/// eight contracts (about 20,000 characters, which [`estimated_tokens`]
/// counts as 6,700 tokens) fit whole from an input window of about 67,000
/// tokens: Kimi's 131k models (98,304 of input, 9,830 of room) and the
/// larger models whose output cap leaves that much. A 64k model with an
/// 8k output cap keeps the list's first contracts.
pub(crate) fn folder_preload_budget(model: Option<&Model>) -> u64 {
    let Some(model) = model else {
        return 0;
    };
    let window = input_window(model);
    if window < FOLDER_PRELOAD_MIN_WINDOW {
        return 0;
    }
    window.saturating_mul(FOLDER_PRELOAD_WINDOW_PERCENT) / 100
}

/// A block's size in tokens, counted at three characters a token, fewer
/// than the harness's usual four: contracts are code and JSON schemas,
/// which tokenize densely, and the cap must hold in real tokens.
fn estimated_tokens(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(3)
}

/// The ids a conversation in a folder is seeded with (chat-ux W3.1): the
/// configured `folder_preload` the profile does not already preload, so the
/// two together stay within [`MAX_SEEDED_CONTRACTS`]. `Native` exposure ships
/// each allowed schema as a tool and seeds nothing.
pub(crate) fn folder_contract_ids(
    folder_preload: &[String],
    policy: Option<&FunctionPolicy>,
    profile_preloaded: Option<&BTreeMap<String, Option<String>>>,
) -> Vec<String> {
    if policy.is_some_and(|p| p.expose != ExposeMode::AgentCall) {
        return Vec::new();
    }
    let room = MAX_SEEDED_CONTRACTS.saturating_sub(profile_preloaded.map_or(0, BTreeMap::len));
    let mut ids: Vec<String> = Vec::new();
    for id in folder_preload {
        if !ids.contains(id) && profile_preloaded.is_none_or(|p| !p.contains_key(id)) {
            ids.push(id.clone());
        }
    }
    ids.truncate(room);
    ids
}

/// Function ids whose contracts a child starts with instead of spending an
/// `engine::functions::info` round on them (MOT-4851): its whole allow-list
/// when that is a short, glob-free list of explicit ids, then every function
/// id its task names verbatim. Kept only when the child may dispatch it (deny
/// wins), it is not a discovery/skills grant, and its profile does not
/// already preload it. `Native` exposure already ships each allowed schema as
/// a tool, so it seeds nothing.
fn child_contract_ids(
    policy: Option<&FunctionPolicy>,
    dispatch_only: &[String],
    task: &str,
    profile_preloaded: Option<&BTreeMap<String, Option<String>>>,
) -> Vec<String> {
    let Some(p) = policy.filter(|p| p.expose == ExposeMode::AgentCall) else {
        return Vec::new();
    };
    let reach = p.reach();
    if reach.is_empty() {
        return Vec::new();
    }
    let compiled = policy::CompiledPolicy::from(Some(p));
    let work: Vec<&String> = reach
        .iter()
        .filter(|id| !dispatch_only.contains(id))
        .collect();
    let narrowed = work.len() <= MAX_SEEDED_CONTRACTS
        && work.iter().all(|id| !id.contains(['*', '?', '[', '{']));
    let from_allow = work.into_iter().filter(|_| narrowed).cloned();
    let mut ids: Vec<String> = Vec::new();
    for id in from_allow.chain(task_function_ids(task)) {
        let skip = ids.contains(&id)
            || !compiled.offers(&id)
            || policy::CHILD_DISCOVERY_ALLOW.contains(&id.as_str())
            || policy::CHILD_SKILLS_ALLOW.contains(&id.as_str())
            || profile_preloaded.is_some_and(|preloaded| preloaded.contains_key(&id));
        if !skip {
            ids.push(id);
        }
        if ids.len() == MAX_SEEDED_CONTRACTS {
            break;
        }
    }
    ids
}

/// Function ids named verbatim in a task: whitespace-separated tokens made of
/// `::`-joined id segments, once the punctuation prose and markdown wrap them
/// in (backticks, quotes, brackets, a trailing period) is trimmed. Tokens that
/// only look like ids (`std::collections`) fall out at the registry lookup.
fn task_function_ids(task: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for token in task.split_whitespace() {
        let id = token
            .trim_matches(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-')));
        let well_formed = id.contains("::")
            && id.split("::").all(|segment| {
                !segment.is_empty()
                    && segment
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            });
        if well_formed && !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_string());
        }
    }
    ids
}

/// Render a child's seeded `<preloaded_functions>` block and its digests.
/// Only ids the public registry lists, or the intercepted session controls,
/// are resolved — an internal-only id (a config-change handler, a console
/// watch), a Rust path, a harness-native id or a typo is dropped without a
/// lookup, never seeded as "pre-verified". An id listed in another namespace
/// too is dropped as well: the seeded block names no namespace, so it must be
/// the only copy, the one a bare call reaches. Best effort: nothing
/// resolvable seeds nothing.
pub(crate) async fn seed_contracts(
    deps: &Deps,
    ids: Vec<String>,
    policy: &crate::policy::CompiledPolicy,
    scope: &str,
) -> (Option<String>, BTreeMap<String, Option<String>>) {
    seed_contracts_within(deps, ids, policy, scope, None).await
}

/// [`seed_contracts`], kept within `max_tokens` when given: the contracts
/// are dropped from the end of `ids` until the block fits, and a block that
/// fits none is not seeded. Only the kept contracts' digests are returned.
pub(crate) async fn seed_contracts_within(
    deps: &Deps,
    ids: Vec<String>,
    policy: &crate::policy::CompiledPolicy,
    scope: &str,
    max_tokens: Option<u64>,
) -> (Option<String>, BTreeMap<String, Option<String>>) {
    if ids.is_empty() || max_tokens == Some(0) {
        return (None, BTreeMap::new());
    }
    let snapshot = deps.functions().await;
    let listed: Vec<String> = ids
        .into_iter()
        .filter(|id| {
            let implicit = crate::clients::engine::resolve_namespace(id, None);
            let holders: Vec<&str> = snapshot
                .functions
                .iter()
                .filter(|d| d.function_id == *id)
                .map(|d| d.namespace.as_str())
                .collect();
            policy.offers(id)
                && (crate::functions::observe::control_contract(id).is_some()
                    || holders == [implicit.as_str()])
        })
        .collect();
    if listed.is_empty() {
        return (None, BTreeMap::new());
    }
    let (mut contracts, _, digests) = crate::agents::preload_contracts(deps, &listed, policy).await;
    let render = |contracts: &[crate::agents::PreloadedContract]| {
        crate::agents::render_preloaded_functions(contracts, &[], &[], scope)
    };
    let mut block = render(&contracts);
    if let Some(max_tokens) = max_tokens {
        while !contracts.is_empty() && estimated_tokens(&block) > max_tokens {
            contracts.pop();
            block = render(&contracts);
        }
    }
    if contracts.is_empty() {
        return (None, BTreeMap::new());
    }
    let digests = digests
        .into_iter()
        .filter(|(id, digest)| {
            digest.is_some() && contracts.iter().any(|kept| kept.function_id == *id)
        })
        .collect();
    (Some(block), digests)
}

/// Which agent profile a child runs as: the one the spawn named, else the
/// parent turn's. A spawn that names no profile continues the parent's
/// identity — an agent running under a profile fans work out to itself, not
/// to a stranger wearing the built-in identity. Like the inherited model this
/// reaches only an IN-TURN spawn; a parentless one (console, workflow, CLI)
/// has nothing to inherit from. A spawn that brings its own `system_prompt`
/// inherits nothing: that prompt is the child's identity, and shedding the
/// profile is what keeps the two from colliding.
fn child_agent_id<'a>(
    requested: Option<&'a str>,
    parent_record: Option<&'a TurnRecord>,
    names_own_prompt: bool,
) -> Option<&'a str> {
    requested.or_else(|| {
        (!names_own_prompt)
            .then(|| parent_record.and_then(|p| p.options.agent.as_ref()))
            .flatten()
            .map(|identity| identity.id.as_str())
    })
}

/// The reasoning settings a child starts from: its own if the spawn named one,
/// else the parent turn's.
///
/// A child already inherits the parent's model; inheriting the effort that goes
/// with it is the same rule. The alternative is what the code did before: a
/// spend-and-latency control set on the root silently stopped at the first
/// spawn, while the tree does most of the work. `SpawnOptions` carries no
/// provider options of its own, so the parent's are the only ones a child can
/// have. An explicit child effort removes inherited native reasoning overrides
/// while keeping unrelated provider options. An explicit spawn level beats the
/// child's profile; otherwise the profile's effort beats the inherited parent
/// effort.
fn child_reasoning(
    requested: Option<ThinkingLevel>,
    parent_record: Option<&TurnRecord>,
    agent: Option<&crate::agents::ResolvedAgent>,
    provider: Option<&str>,
) -> (Option<ThinkingLevel>, Option<BTreeMap<String, Value>>) {
    let mut provider_options = parent_record.and_then(|p| p.options.provider_options.clone());
    if let (Some(_), Some(options)) = (requested, provider_options.as_mut()) {
        // Native provider knobs take precedence over thinking_level. Clear
        // them in every namespace, including providers registered under custom ids.
        for options in options.values_mut().filter_map(Value::as_object_mut) {
            options.remove("thinking");
            options.remove("reasoning_effort");
        }
    }
    let mut thinking_level =
        requested.or_else(|| parent_record.and_then(|p| p.options.thinking_level));
    if let Some(agent) = agent.filter(|_| requested.is_none()) {
        agent.apply_reasoning(provider, &mut thinking_level, &mut provider_options);
    }
    (thinking_level, provider_options)
}

/// Seed a child session + turn and enqueue its first step. When
/// `parent_record` is set the policy is subset against it, `max_turns` is
/// capped at the parent's remaining budget, and linkage metadata is recorded.
async fn seed_child(
    deps: &Deps,
    cfg: &WorkerConfig,
    req: &SpawnRequest,
    parent: Option<&ParentLink>,
    parent_record: Option<&TurnRecord>,
    reuse_only: bool,
) -> Result<ChildIds, HarnessError> {
    let session = deps.session().await;
    if let Some(id) = req.session_id.as_deref() {
        crate::functions::delete_session_tree::ensure_live(deps, id).await?;
    }
    if let Some(id) = parent
        .map(|p| p.session_id.as_str())
        .or(req.parent_session_id.as_deref())
    {
        crate::functions::delete_session_tree::ensure_live(deps, id).await?;
    }

    let names_own_prompt = req
        .options
        .as_ref()
        .is_some_and(|o| o.system_prompt.is_some());
    if req.agent.is_some() && names_own_prompt {
        return Err(HarnessError::InvalidRequest(
            "spawn `agent` supplies the child's system prompt; drop \
             `options.system_prompt` or drop `agent` (with `agent` set, \
             `system_prompt_strategy` is ignored: the profile's resolved \
             prompt is the child's whole identity)"
                .into(),
        ));
    }
    let agent_id = child_agent_id(req.agent.as_deref(), parent_record, names_own_prompt);
    let inherited = agent_id.is_some() && req.agent.is_none();
    let orchestrator = req
        .options
        .as_ref()
        .and_then(|o| o.orchestrator)
        .unwrap_or(false);

    let ChildFunctions {
        policy: mut functions,
        dispatch_only,
    } = child_functions(
        cfg,
        parent_record,
        req.options.as_ref().and_then(|o| o.functions.as_ref()),
        orchestrator,
    );

    // Resolve the agent profile (if any) before anything else fallible — an
    // unknown id must not leave a session behind. It clamps `functions` to the
    // profile's `functions_policy` AFTER the discovery grants were unioned in,
    // so those survive only where the profile allows them.
    let agent = match agent_id {
        Some(id) => Some(
            crate::agents::resolve(deps, cfg, id, &mut functions)
                .await
                .map_err(|error| {
                    if inherited {
                        // The caller never named this profile; say where it came from
                        // so the error is traceable to the parent's identity.
                        HarnessError::InvalidRequest(format!(
                            "sub-agent inherits the parent turn's agent profile `{id}`, which no \
                     longer resolves: {error}. Name `agent` explicitly, or give the child \
                     its own `options.system_prompt`."
                        ))
                    } else {
                        error
                    }
                })?,
        ),
        None => None,
    };
    let preload_policy = crate::policy::CompiledPolicy::from(functions.as_ref());
    let display = normalize_display(merged_display(req.display.as_ref(), agent.as_ref()).as_ref())?;

    let agent_route = agent
        .as_ref()
        .and_then(|profile| profile.model_and_provider());
    let model = agent_route
        .as_ref()
        .map(|(model, _)| model.clone())
        .or_else(|| req.model.clone())
        .or_else(|| parent_record.map(|p| p.options.model.clone()))
        .ok_or_else(|| {
            HarnessError::InvalidRequest(
                "spawn requires a model — only an IN-TURN spawn inherits its parent's; a \
                 parentless spawn (console, workflow, CLI) inherits nothing, so name `model` \
                 explicitly in that spawn payload"
                    .into(),
            )
        })?;
    let inherits_parent_model = req.model.is_none() && agent_route.is_none();
    let provider = agent_route
        .and_then(|(_, provider)| provider)
        .or_else(|| child_provider(req, parent_record, inherits_parent_model));
    // Children get the same single identity as every agent (the stored
    // `system-prompts/default` override when present, else the embedded
    // prompt); what makes a child a leaf is its POLICY (the control-plane
    // deny set), not a separate prompt. Spawn `options.system_prompt`
    // (+ override strategy) is the escape hatch for a child that genuinely
    // needs a different identity; an `agent` profile IS a different identity
    // — its resolved prompt replaces the default outright, so the default is
    // only fetched when no profile is set.
    let identity = if agent.is_some() {
        String::new()
    } else {
        prompt::effective_default(&deps.iii).await.identity
    };
    let identity = identity.as_str();

    let depth = parent_record.map(|p| p.depth + 1).unwrap_or(0);
    let requested_turns = req
        .options
        .as_ref()
        .and_then(|o| o.max_turns)
        .unwrap_or(cfg.default_max_turns);
    let max_turns = match parent_record {
        Some(p) => {
            let remaining = p.options.max_turns.saturating_sub(p.turn_count).max(1);
            requested_turns.min(remaining).max(1)
        }
        None => requested_turns,
    };

    // Resolve every locally fallible input before creating a session. An
    // invalid task or filesystem root must not leave behind an uncounted empty
    // session that a later call can reuse around the fan-out budget.
    let task = normalize_message(req.task.clone())?;
    let task_text = match &task {
        AgentMessage::User(user) => crate::types::attachment_names::words(&user.content),
        _ => String::new(),
    };
    let display = display.or_else(|| named_by_task(&task_text));
    let (seeded_contracts, seeded_digests) = seed_contracts(
        deps,
        child_contract_ids(
            functions.as_ref(),
            &dispatch_only,
            &task_text,
            agent.as_ref().map(|a| &a.contract_digests),
        ),
        &preload_policy,
        CHILD_SEED_SCOPE,
    )
    .await;
    let mut preloaded_contracts = agent.as_ref().map(|a| a.contract_digests.clone());
    if !seeded_digests.is_empty() {
        preloaded_contracts
            .get_or_insert_with(BTreeMap::new)
            .extend(seeded_digests);
    }
    let (entry_id, origin) = (Some(ids::spawn_entry_id()), Some(json!({ "spawn": true })));
    let (thinking_level, provider_options) = child_reasoning(
        req.options.as_ref().and_then(|o| o.thinking_level),
        parent_record,
        agent.as_ref(),
        provider.as_deref(),
    );
    let explicit_root = req
        .options
        .as_ref()
        .and_then(|o| o.filesystem_root.as_deref());
    // Under a `workspace` boundary the parent may write only its root and
    // grants, so an in-turn spawn cannot root its child anywhere else. A held
    // parent can't leave a reused child elsewhere either, nor root one when it
    // has no folder itself.
    let held = parent_record.is_some_and(|r| r.options.keeps_to_folder());
    let parent_root = parent_record.and_then(|r| r.options.filesystem_root());
    let confine_to = match parent {
        Some(p)
            if (held || explicit_root.is_some() && parent_root.is_some())
                && deps
                    .filesystem_boundary("shell::exec", parent_record.map(|r| &r.options))
                    .await
                    == crate::filesystem_scope::FilesystemBoundary::Workspace =>
        {
            let mut roots =
                crate::filesystem_grants::roots(&deps.iii, &p.session_id, cfg.session_timeout_ms)
                    .await?;
            roots.extend(parent_root.map(str::to_string));
            Some(roots)
        }
        _ => None,
    };
    let child_scope = child_filesystem_scope(explicit_root, parent_record, confine_to.as_deref())?;
    let mut options = TurnOptions {
        model,
        provider,
        system_prompt: match agent.as_ref() {
            Some(a) => Some(a.prompt.clone()),
            None => prompt::resolve_system_prompt(
                req.options.as_ref().and_then(|o| o.system_prompt.clone()),
                req.options
                    .as_ref()
                    .map(|o| o.system_prompt_strategy)
                    .unwrap_or_default(),
                identity,
            ),
        },
        system_prompt_ref: None,
        skills_prompt: None,
        skill_context: None,
        max_turns,
        max_output_tokens: req
            .options
            .as_ref()
            .and_then(|o| o.max_output_tokens)
            .or_else(|| parent_record.and_then(|p| p.options.max_output_tokens)),
        // Children cannot widen or replace their root turn's execution
        // budget; every generation charges the same durable ledger.
        max_total_tokens: parent_record.and_then(|p| p.options.max_total_tokens),
        max_cost_usd: parent_record.and_then(|p| p.options.max_cost_usd),
        budget_root_session_id: parent_record
            .and_then(|p| p.options.budget_root_session_id.clone()),
        budget_ledger: parent_record.and_then(|p| p.options.budget_ledger.clone()),
        thinking_level,
        provider_options,
        output: req
            .options
            .as_ref()
            .and_then(|o| o.output.clone())
            .unwrap_or_default(),
        functions,
        metadata: child_scope.clone(),
        // The child's own resolved identity: the profile the spawn named, or
        // the parent's when it named none.
        agent: agent.as_ref().map(|a| a.identity.clone()),
        preloaded_contracts,
        seeded_contracts,
        agent_extensions: Vec::new(),
        // A child writes its progress labels for the same user, in the
        // language the root session pinned. A parentless spawn has none to
        // copy; a reused child session keeps its own (`send::seed_new`).
        response_language: parent_record.and_then(|p| p.options.response_language.clone()),
        // Composer args are the person's picks for their own chat: never
        // inherited, so a child's runtime context has no Composer line.
        composer_args: None,
        max_validation_retries: req
            .options
            .as_ref()
            .and_then(|o| o.max_validation_retries)
            .unwrap_or(cfg.max_validation_retries),
        max_transient_resumes: cfg.max_transient_resumes,
    };
    // The child of a session held to its folder is held to its own.
    if let Some(parent) = parent_record {
        options.keep_to_folder_as(&parent.options);
    }
    // A child continuing the parent's profile takes the profiles the parent
    // added to it too (`harness::agent::extend`), resolved for the child like
    // its own profile: under its policy, after its own contracts.
    let parent_extensions = parent_record
        .filter(|_| inherited)
        .map(|p| p.options.agent_extensions.as_slice())
        .unwrap_or_default();
    for id in parent_extensions {
        let extension = crate::agents::resolve_extension(
            deps,
            cfg,
            id,
            &preload_policy,
            options.preloaded_contracts.as_ref(),
            agent.as_ref().is_none_or(|profile| profile.skills_index),
        )
        .await
        .map_err(|error| {
            HarnessError::InvalidRequest(format!(
                "sub-agent inherits the profile `{id}` its parent turn added, which no longer \
                 resolves: {error}. Name `agent` explicitly, or give the child its own \
                 `options.system_prompt`."
            ))
        })?;
        crate::agent_extend::apply(&mut options, &extension);
    }
    // Child session, with sub-agent linkage and optional display identity
    // merged into SessionMeta.metadata. The display name is also the title on
    // creation; `session::ensure` deliberately keeps an existing session's
    // title and metadata on reuse.
    // A live parent turn gives the full linkage (resolve + display). A direct
    // parentless spawn has no parent turn, but a caller-supplied
    // `parent_session_id` still writes a display-only link so the console
    // nests the child (no policy inheritance, no parent-call resolution).
    // `spawned_by` is always "agent": every spawn is a direct call — an
    // observer delivery never creates an agent.
    // A sub-agent belongs to its parent's project (chat-projects D8): the
    // parent's `project_id` (or `"none"`) is copied into the child's metadata.
    let parent_project = match parent
        .map(|p| p.session_id.as_str())
        .or(req.parent_session_id.as_deref())
    {
        Some(parent_id) => crate::functions::projects::session_project(&session, parent_id).await,
        None => None,
    };
    // The child's folder and model are mirrored into the session metadata
    // too: the turn record alone runs the child on them, but clients (the
    // ADE composer's project and model chips) read the session's
    // `fs_scope.root` and `model`. Without the model the chip read "Choose
    // model" through the child's whole first turn, until a reply named one.
    let linkage = send::session_metadata_with_mirror(
        session_metadata_with_scope(
            send::session_metadata_with_agent(
                child_session_metadata(
                    parent,
                    req.parent_session_id.as_deref(),
                    depth,
                    display.as_ref(),
                    crate::judge::current_provider().as_deref(),
                    parent_project.as_deref(),
                ),
                agent.as_ref(),
            ),
            child_scope.as_ref(),
        ),
        &child_model_mirror(&options.model, options.provider.as_deref()),
    );
    let topology = deps.topology.lock().await;
    if let Some(parent_id) = parent
        .map(|p| p.session_id.as_str())
        .or(req.parent_session_id.as_deref())
    {
        crate::functions::delete_session_tree::ensure_live(deps, parent_id).await?;
        if !session.exists(parent_id).await? {
            return Err(HarnessError::InvalidRequest(
                "spawn parent is absent".into(),
            ));
        }
    }
    if let Some(id) = req.session_id.as_deref() {
        crate::functions::delete_session_tree::ensure_live(deps, id).await?;
    }
    let title = display.as_ref().map(|value| value.name.as_str());
    let mut reused = false;
    let child_session_id = match &req.session_id {
        Some(id) if reuse_only => {
            let stored = session.stored(id).await?.ok_or_else(|| {
                HarnessError::InvalidRequest(format!(
                    "spawn session_id `{id}` no longer exists: the turn is already at its \
                     max_children creation cap, so this call may reuse an existing session but \
                     cannot recreate one — retry after the session exists again"
                ))
            })?;
            let metadata = stored.metadata;
            send::ensure_writable(&metadata, id)?;
            crate::functions::harnesses::refuse_iii_turn(id, stored.harness.as_deref())?;
            if let Some(p) = parent {
                validate_turn_reuse(
                    &p.session_id,
                    id,
                    metadata.get("parent_session_id").and_then(Value::as_str),
                )?;
            }
            reused = true;
            id.clone()
        }
        Some(id) => {
            let kind = parent_session_kind(&session, parent).await?;
            let ensured = session
                .ensure(
                    id,
                    crate::functions::harnesses::III,
                    title,
                    linkage.as_ref(),
                    kind.as_deref(),
                )
                .await?;
            if !ensured.created {
                // A reused session takes the child's task as a new message: it must be writable.
                send::ensure_writable(&ensured.metadata, id)?;
                crate::functions::harnesses::refuse_iii_turn(
                    id,
                    ensured.stored_harness.as_deref(),
                )?;
                // Reuse is legitimate for a parentless caller (a fork, or
                // delivering a reaction into an existing chat). From a live
                // turn it is almost always a cross-run id collision — models
                // re-invent the same "random" ids — so it is confined to a
                // child the caller spawned and reported back either way (`reused`).
                if let Some(p) = parent {
                    validate_turn_reuse(
                        &p.session_id,
                        id,
                        ensured
                            .metadata
                            .get("parent_session_id")
                            .and_then(Value::as_str),
                    )?;
                }
                reused = true;
                tracing::info!(
                    child_session_id = %id,
                    "harness::spawn reused an existing session — prior transcript and parent linkage retained"
                );
            }
            id.clone()
        }
        None => {
            let kind = parent_session_kind(&session, parent).await?;
            session
                .create(
                    crate::functions::harnesses::III,
                    title,
                    linkage.as_ref(),
                    kind.as_deref(),
                )
                .await?
        }
    };

    drop(topology);
    let previous_child = if reused {
        crate::state::get_turn(&deps.iii, &child_session_id, cfg.session_timeout_ms).await?
    } else {
        None
    };
    // It may run on another model than the child's last turn: its caller's,
    // when the spawn names none.
    let answer = if reused {
        let asked = Box::pin(send::ask_model_switch(
            deps,
            &child_session_id,
            previous_child.as_ref(),
            &options,
        ));
        let point = crate::hooks::HookPoint::PreModelSwitch;
        if deps.iii.is_observed(point.function_id()) {
            let parent_id = req.parent_session_id.as_deref();
            Box::pin(unless_parent_stopped(deps, parent_record, parent_id, asked)).await?
        } else {
            asked.await
        }
    } else {
        Ok(None)
    };
    let allowed = answer?;
    // A re-tasked child keeps its own working directory (it may have moved
    // into a worktree it created): `send` inherits it from the child's turn.
    if keeps_own_root(explicit_root, previous_child.as_ref()) {
        options.metadata = None;
        // Held like a new child of this parent, in the folder it has.
        if let Some(parent) = parent_record.filter(|_| held) {
            let own = previous_child
                .as_ref()
                .and_then(|child| child.options.filesystem_root());
            options.metadata = child_filesystem_scope(own, Some(parent), confine_to.as_deref())?;
            options.keep_to_folder_as(&parent.options);
        }
    }
    // A sub-agent of a live turn keeps the folders its parent was granted, or
    // it could not reach them under a `workspace` boundary.
    if let Some(from) = grants_source(parent, previous_child.as_ref()) {
        crate::filesystem_grants::copy(&deps.iii, from, &child_session_id, cfg.session_timeout_ms)
            .await?;
    }
    // A profile's skills are PRELOADED into its prompt (agents.rs), never a
    // filter: only an explicit `options.skills` narrows the child's index, and
    // a profile with `skills_index: false` drops it.
    let requested_skills = req
        .options
        .as_ref()
        .and_then(|options| options.skills.as_deref());
    crate::functions::send::validate_active_skill_request(
        previous_child
            .as_ref()
            .is_some_and(|record| !record.status.is_terminal()),
        requested_skills.is_some(),
    )?;
    crate::functions::send::prepare_skill_context(
        deps,
        &mut options,
        child_skill_previous(reused, previous_child.as_ref()),
        requested_skills,
        agent.as_ref().is_none_or(|profile| profile.skills_index),
    )
    .await?;

    let lineage = TurnLineage {
        depth,
        dispatch_only_functions: dispatch_only,
        parent: parent.cloned(),
        // Self-parent is dropped: a reaction delivered INTO session X (e.g. a
        // reporter posting into the chat) must not carry X as its display
        // parent, or its own turn-completed would match a
        // `parent_session_id: X` subscription and re-fire the reaction — an
        // infinite loop.
        display_parent_session_id: match parent {
            Some(_) => None,
            None => req
                .parent_session_id
                .clone()
                .filter(|p| p != &child_session_id),
        },
    };

    // The shared seeding tail: mid-stream parking, the CAS seed, and the merge
    // double-check — identical for a user message, an observer's notification, and a child's
    // opening task. Seeding by hand here is what let a spawn into an ALREADY
    // RUNNING session overwrite that session's turn record; the merge path
    // steers it instead.
    let added = match (parent, parent_record) {
        (Some(link), Some(record)) => {
            let _topology = deps.topology.lock().await;
            crate::functions::delete_session_tree::ensure_live(deps, &link.session_id).await?;
            Some(
                crate::child_report::add_report(
                    deps,
                    link,
                    Some(record),
                    &child_session_id,
                    title.unwrap_or(&child_session_id),
                )
                .await?,
            )
        }
        // A direct spawn reports to the parent it names, the same way, with no policy from it.
        (None, None) => match lineage.display_parent_session_id.clone() {
            Some(display) => {
                let _topology = deps.topology.lock().await;
                crate::functions::delete_session_tree::ensure_live(deps, &display).await?;
                if takes_notification(deps, cfg, &display).await? {
                    // No parent call id: the spawn's own entry id keeps the report id unique.
                    let link = ParentLink {
                        session_id: display,
                        turn_id: entry_id.clone().unwrap_or_default(),
                        function_call_id: child_session_id.clone(),
                    };
                    Some(
                        crate::child_report::add_report(
                            deps,
                            &link,
                            None,
                            &child_session_id,
                            title.unwrap_or(&child_session_id),
                        )
                        .await?,
                    )
                } else {
                    None
                }
            }
            None => None,
        },
        _ => None,
    };
    let mut report = added.as_ref().map_or(Report::Off, AddedReport::report);
    let delivered = send::deliver(
        deps,
        cfg,
        &child_session_id,
        options,
        send::Delivery {
            channel: send::DeliveryChannel::InvokedAgent,
            continuation_entry_id: None,
            message: &task,
            entry_id: entry_id.as_deref(),
            origin: origin.as_ref(),
            lineage: &lineage,
            caller_holds_session_lock: false,
            skills_explicit: requested_skills.is_some(),
            written_at: None,
            keyed: false,
            inherits_prompt: false,
            model_switch: deps.hooks.switch_check(&child_session_id, allowed.as_ref()),
            budget_ledger: None,
            voice: None,
        },
    )
    .await;
    let (outcome, _) = match delivered {
        Ok(delivered) => delivered,
        Err(e) => {
            if let Some(AddedReport::Created(b)) = &added {
                crate::child_report::roll_back_report(deps, b).await;
            }
            return Err(e);
        }
    };
    // A merge or queue joins the running turn, whose end reports to its own parent.
    if parent.is_none()
        && (outcome.merged || outcome.queued)
        && let Some(AddedReport::Created(b)) = &added
    {
        let same_parent = match crate::state::get_turn_unhydrated(
            &deps.iii,
            &child_session_id,
            cfg.session_timeout_ms,
        )
        .await
        {
            Ok(running) => {
                running
                    .as_ref()
                    .and_then(crate::child_report::report_parent)
                    == lineage.display_parent_session_id.as_deref()
            }
            // A report the running turn never sends parks the parent until it expires; `off` tells the caller to wait itself.
            Err(error) => {
                tracing::warn!(%child_session_id, %error, "could not read the running turn's parent; the spawn reports off");
                false
            }
        };
        if !same_parent {
            crate::child_report::roll_back_report(deps, b).await;
            report = Report::Off;
        }
    }

    // A reused session's project follows the root only once a turn really
    // runs there: after every fallible step above, and only for a freshly
    // seeded turn (a merge, queue or duplicate leaves the running turn in its
    // old root). Re-read under the topology lock, like `send`'s mirrors, so
    // a concurrent metadata write is not lost. The turn record already holds
    // the root; a failed display write is logged and the spawn stands.
    if reused && !outcome.merged && !outcome.queued && !outcome.deduplicated {
        let _topology = deps.topology.lock().await;
        let stored = match session.metadata_of(&child_session_id).await {
            Ok(stored) => stored,
            Err(error) => {
                tracing::warn!(
                    child_session_id = %child_session_id,
                    error = %error,
                    "could not read the reused session's metadata to store the spawn's filesystem root"
                );
                None
            }
        };
        if let Some(merged) =
            stored.and_then(|stored| rescoped_session_metadata(stored, child_scope.as_ref()))
            && let Err(error) = session.set_metadata(&child_session_id, merged).await
        {
            tracing::warn!(
                child_session_id = %child_session_id,
                error = %error,
                "could not store the spawn's filesystem root in the reused session's metadata"
            );
        }
    }

    Ok(ChildIds {
        session_id: outcome.session_id,
        turn_id: outcome.turn_id,
        reused,
        report,
        model_kept: outcome.model_kept,
    })
}

/// Whether a notification reaches `session_id`: a session another harness runs, or an
/// iii one with a turn to run it on (`send::inject`) that was not stopped (the
/// report gate drops a report to a stopped parent).
async fn takes_notification(
    deps: &Deps,
    cfg: &WorkerConfig,
    session_id: &str,
) -> Result<bool, HarnessError> {
    let Some(stored) = deps.session().await.stored(session_id).await? else {
        return Ok(false);
    };
    if stored
        .harness
        .as_deref()
        .is_some_and(|h| !h.is_empty() && h != crate::functions::harnesses::III)
    {
        return Ok(true);
    }
    Ok(
        crate::state::get_turn_unhydrated(&deps.iii, session_id, cfg.session_timeout_ms)
            .await?
            .is_some_and(|record| record.status != TurnStatus::Cancelled && !record.abort),
    )
}

fn child_skill_previous(reused: bool, previous_child: Option<&TurnRecord>) -> Option<&TurnOptions> {
    reused
        .then(|| previous_child.map(|record| &record.options))
        .flatten()
}

/// Display defaults from the agent profile: no explicit display → the
/// profile's name (cut to the 48-char cap by `normalize_display`), icon, and color; an explicit
/// display keeps its fields and borrows profile appearance where fields are
/// absent. Without a profile the request passes through untouched.
fn merged_display(
    display: Option<&SubagentDisplay>,
    agent: Option<&crate::agents::ResolvedAgent>,
) -> Option<SubagentDisplay> {
    let Some(agent) = agent else {
        return display.cloned();
    };
    match display {
        Some(d) => Some(SubagentDisplay {
            icon: d.icon.or(agent.icon),
            color: d.color.or(agent.color),
            ..d.clone()
        }),
        None => Some(SubagentDisplay {
            name: agent.name.clone(),
            icon: agent.icon,
            color: agent.color,
        }),
    }
}

/// The most characters of a sub-agent's display name.
pub(crate) const DISPLAY_NAME_CHARS: usize = 48;

pub(crate) fn normalize_display(
    display: Option<&SubagentDisplay>,
) -> Result<Option<SubagentDisplay>, HarnessError> {
    let Some(display) = display else {
        return Ok(None);
    };
    let name = display.name.trim();
    if name.is_empty() {
        return Err(HarnessError::InvalidRequest(
            "spawn display.name must not be empty".into(),
        ));
    }
    // Display-only, like the colour: a long name is cut, not refused. A
    // refused spawn cost live orchestrators a step per lead whose
    // `<KEY> · <title>` ran past the cap.
    let name: String = name.chars().take(DISPLAY_NAME_CHARS).collect();
    Ok(Some(SubagentDisplay {
        name: name.trim_end().to_string(),
        icon: display.icon,
        color: display.color,
    }))
}

/// The name of a child its caller did not name: the start of its task's first
/// line, so no sub-agent is listed without one. `None` for a task with no
/// words (a picture alone).
pub(crate) fn named_by_task(task: &str) -> Option<SubagentDisplay> {
    let markdown = |c: char| c.is_whitespace() || matches!(c, '#' | '*' | '-' | '>' | '`' | '_');
    let line = task
        .lines()
        .map(|line| line.trim_matches(markdown))
        .find(|line| !line.is_empty())?;
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = if line.chars().count() <= DISPLAY_NAME_CHARS {
        line
    } else {
        let cut: String = line.chars().take(DISPLAY_NAME_CHARS).collect();
        // At a word, unless that leaves too little of a long one.
        let name = match cut.rfind(' ').filter(|at| *at >= cut.len() / 2) {
            Some(at) => cut[..at].to_string(),
            None => cut.chars().take(DISPLAY_NAME_CHARS - 1).collect(),
        };
        format!("{name}…")
    };
    Some(SubagentDisplay {
        name,
        icon: None,
        color: None,
    })
}

/// The `model` key of a child's session metadata: the model the child runs
/// on, as the console's catalog key (`provider::model`).
fn child_model_mirror(model: &str, provider: Option<&str>) -> serde_json::Map<String, Value> {
    let mut mirror = serde_json::Map::new();
    if !model.is_empty() {
        mirror.insert(
            "model".into(),
            Value::String(send::session_model_key(model, provider)),
        );
    }
    mirror
}

/// Merge a `fs_scope` into session metadata: a child's (see the linkage in
/// `seed_child`) or a foreign session's. No scope leaves the metadata as it is.
pub(crate) fn session_metadata_with_scope(
    metadata: Option<Value>,
    scope: Option<&Value>,
) -> Option<Value> {
    let Some(scope) = scope.and_then(Value::as_object) else {
        return metadata;
    };
    let mut object = metadata
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    object.extend(scope.clone());
    Some(Value::Object(object))
}

/// A reused child session's metadata with its `fs_scope` moved to the root
/// this spawn runs it in, or `None` when it already matches (or the spawn has
/// no root): `session::ensure` never rewrites a reused session's metadata.
fn rescoped_session_metadata(
    stored: serde_json::Map<String, Value>,
    scope: Option<&Value>,
) -> Option<serde_json::Map<String, Value>> {
    let scope = scope?.as_object()?;
    if scope
        .iter()
        .all(|(key, value)| stored.get(key) == Some(value))
    {
        return None;
    }
    let mut merged = stored;
    merged.extend(scope.clone());
    Some(merged)
}

/// `judge_provider` is the spawning turn's (its baggage): a sub-agent keeps
/// its parent's judge from then on, like it keeps the parent's model.
pub(crate) fn child_session_metadata(
    parent: Option<&ParentLink>,
    display_parent_session_id: Option<&str>,
    depth: u32,
    display: Option<&SubagentDisplay>,
    judge_provider: Option<&str>,
    project_id: Option<&str>,
) -> Option<Value> {
    let mut metadata = serde_json::Map::new();
    if let Some(project_id) = project_id.filter(|id| !id.is_empty()) {
        metadata.insert(
            crate::projects::METADATA_KEY.into(),
            Value::String(project_id.into()),
        );
    }
    if let Some(provider) = judge_provider {
        metadata.insert("judge_provider".into(), Value::String(provider.into()));
    }
    if let Some(parent) = parent {
        metadata.insert(
            "parent_session_id".into(),
            Value::String(parent.session_id.clone()),
        );
        metadata.insert(
            "parent_turn_id".into(),
            Value::String(parent.turn_id.clone()),
        );
        metadata.insert(
            "function_call_id".into(),
            Value::String(parent.function_call_id.clone()),
        );
        metadata.insert("depth".into(), json!(depth));
        metadata.insert("spawned_by".into(), Value::String("agent".into()));
    } else if let Some(parent_session_id) = display_parent_session_id {
        metadata.insert(
            "parent_session_id".into(),
            Value::String(parent_session_id.to_string()),
        );
        metadata.insert("depth".into(), json!(depth));
        metadata.insert("spawned_by".into(), Value::String("agent".into()));
    }
    if let Some(display) = display {
        metadata.insert(
            "subagent_display".into(),
            serde_json::to_value(display).expect("sub-agent display always serializes"),
        );
    }
    (!metadata.is_empty()).then_some(Value::Object(metadata))
}

/// The kind to stamp on a child session: the live parent's, so a machine-made
/// run never spawns human-facing chats (an `e2e` suite's sub-agents stay
/// `e2e`). Costs one `session::get`, and only on the paths that create a
/// session; a parentless spawn takes session-manager's default.
pub(crate) async fn parent_session_kind(
    session: &SessionClient,
    parent: Option<&ParentLink>,
) -> Result<Option<String>, HarnessError> {
    match parent {
        Some(parent) => session.kind_of(&parent.session_id).await,
        None => Ok(None),
    }
}

/// The child's provider. An explicit request wins; otherwise the parent's
/// provider is inherited ONLY when the model is inherited too — model and
/// provider must stay a coherent pair. A spawn that names its own model (or
/// takes one from an agent profile) must not carry the parent's provider onto
/// a foreign model (a zai::glm parent spawning `model=claude-*` would pin the
/// claude model to Z.AI, which rejects it upstream as an unknown model);
/// leaving it unset lets the router route the model by catalog.
fn child_provider(
    req: &SpawnRequest,
    parent_record: Option<&TurnRecord>,
    inherits_parent_model: bool,
) -> Option<String> {
    req.provider.clone().or_else(|| {
        if inherits_parent_model {
            parent_record.and_then(|p| p.options.provider.clone())
        } else {
            None
        }
    })
}

/// A child inherits only the parent's filesystem scope, so the session's
/// picked directory stays reachable from sub-agent shell/coder calls. The rest
/// of the parent metadata belongs to the parent's turn and must not leak.
fn inherit_filesystem_scope(parent: Option<&TurnRecord>) -> Option<Value> {
    let root = parent.and_then(|p| p.options.filesystem_root())?;
    Some(fs_scope_metadata(root))
}

/// The child's `metadata.fs_scope`: an explicit spawn `filesystem_root`
/// wins; absent, the parent's scope is inherited unchanged. With
/// `confine_to` (the parent's root and grants under a `workspace` boundary)
/// the explicit root must resolve inside one of them, so a spawn cannot hand
/// its child a root the parent could not write. That holds at spawn time
/// only: the parent can later swap the root for a symlink inside its own
/// root (out of scope in the MOT-5167 spec; a per-call fix belongs in the
/// ide). Without `confine_to` the value is not validated against any jail:
/// the shell worker's roots and the approval gate on `harness::spawn` remain
/// the security boundary.
fn child_filesystem_scope(
    explicit_root: Option<&str>,
    parent: Option<&TurnRecord>,
    confine_to: Option<&[String]>,
) -> Result<Option<Value>, HarnessError> {
    let Some(root) = explicit_root else {
        return Ok(inherit_filesystem_scope(parent));
    };
    if !std::path::Path::new(root).is_absolute() {
        return Err(HarnessError::InvalidRequest(format!(
            "spawn filesystem_root must be an absolute path, got {root:?}"
        )));
    }
    if let Some(allowed) = confine_to
        && !is_within(root, allowed)
    {
        return Err(HarnessError::InvalidRequest(format!(
            "spawn filesystem_root {root:?} is outside this session's folder and grants \
             ({}); under the `workspace` filesystem boundary a child is rooted inside them — \
             pick a folder there, or omit filesystem_root (a new child inherits the \
             parent's root, a reused child keeps its own)",
            allowed.join(", ")
        )));
    }
    Ok(Some(fs_scope_metadata(root)))
}

/// Whether `path` leads into one of `folders`.
pub(crate) fn is_within(path: &str, folders: &[impl AsRef<str>]) -> bool {
    let resolve = |path: &str| {
        let path = std::path::Path::new(path);
        path.is_absolute().then(|| resolve_confined(path)).flatten()
    };
    resolve(path).is_some_and(|path| {
        folders
            .iter()
            .filter_map(|folder| resolve(folder.as_ref()))
            .any(|folder| path.starts_with(folder))
    })
}

/// Where `path` leads, symlinks resolved the way the shell worker resolves
/// them: its longest existing ancestor canonicalized, then the part that does
/// not exist yet as written. `None` when that part could lead elsewhere once
/// created — a `..`, or an entry that exists but does not resolve (a dangling
/// symlink).
pub(crate) fn resolve_confined(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let (mut cur, mut missing) = (path, Vec::new());
    loop {
        if let Ok(resolved) = std::fs::canonicalize(cur) {
            return Some(missing.iter().rev().fold(resolved, |p, n| p.join(n)));
        }
        match std::fs::symlink_metadata(cur) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return None,
        }
        // `file_name` is None for a trailing `..`.
        missing.push(cur.file_name()?);
        cur = cur.parent()?;
    }
}

/// The session a spawned child copies its filesystem grants from: the live
/// parent, unless the child already ran a turn (a re-tasked child keeps its
/// own). A session a failed spawn left without a turn copies on the retry;
/// the copy is an idempotent union.
fn grants_source<'a>(
    parent: Option<&'a ParentLink>,
    previous_child: Option<&TurnRecord>,
) -> Option<&'a str> {
    parent
        .filter(|_| previous_child.is_none())
        .map(|p| p.session_id.as_str())
}

/// Whether a spawn leaves the child's root to the child: it named none, and
/// the child already ran a scoped turn. The child's metadata holds only
/// `fs_scope`, so dropping it is what keeps the root.
fn keeps_own_root(explicit_root: Option<&str>, previous_child: Option<&TurnRecord>) -> bool {
    explicit_root.is_none()
        && previous_child.is_some_and(|child| child.options.filesystem_root().is_some())
}

/// Reuse guard for an in-turn spawn that named an EXISTING session. Reuse is
/// confined to a child the caller spawned (re-task/retry); the caller's own
/// session is refused, since a task merged there creates no child. Anything
/// else is a cross-owner collision: agent-invented ids repeat across runs
/// (the same prompt re-invents the same "random" suffix), and silent reuse appends the new task to the old
/// transcript and leaves the console nesting under the original parent.
/// Parentless (direct) spawns are not guarded — forks and reaction delivery
/// legitimately target foreign sessions, and there is no caller to check.
pub(crate) fn validate_turn_reuse(
    caller_session_id: &str,
    target_session_id: &str,
    existing_parent: Option<&str>,
) -> Result<(), HarnessError> {
    if target_session_id == caller_session_id {
        return Err(HarnessError::InvalidRequest(format!(
            "spawn `session_id` `{target_session_id}` is your own session: no child was \
             created. A spawn needs a NEW id for the child (a readable slug plus a random \
             suffix); or omit `session_id`."
        )));
    }
    if existing_parent == Some(caller_session_id) {
        return Ok(());
    }
    let owner = match existing_parent {
        Some(parent) => format!("belongs to parent `{parent}`"),
        None => "is a root session with no parent linkage".to_string(),
    };
    Err(HarnessError::InvalidRequest(format!(
        "spawn session_id `{target_session_id}` already exists and {owner}: an in-turn spawn \
         may reuse only a child it spawned itself. \
         Reuse keeps the existing transcript and parent, so a colliding id hijacks another \
         run's session — pick a fresh id, or omit session_id and the harness will generate one"
    )))
}

fn is_error(code: &str, message: String) -> ResultData {
    ResultData {
        content: vec![ContentBlock::text(message.clone())],
        is_error: true,
        details: json!({ "error": code, "message": message }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::spawn::{SubagentColor, SubagentIcon};
    use crate::types::output::OutputContract;

    fn parent_record(metadata: Option<Value>) -> TurnRecord {
        TurnRecord {
            turn_id: "t_parent".into(),
            session_id: "s_parent".into(),
            recall_context: None,
            recall_sent: false,
            status: TurnStatus::AwaitingFunctions,
            step: 1,
            turn_count: 1,
            depth: 0,
            message_preview: None,
            abort: false,
            exchange_finished: false,
            continues: false,
            owes_completion: false,
            reseed_queue_id: None,
            fired_observers: Vec::new(),
            watermark_entry_id: None,
            stream_request_id: None,
            options: TurnOptions {
                model: "m".into(),
                provider: None,
                system_prompt: None,
                skills_prompt: None,
                skill_context: None,
                max_turns: 16,
                max_output_tokens: None,
                max_total_tokens: None,
                max_cost_usd: None,
                budget_root_session_id: None,
                budget_ledger: None,
                thinking_level: None,
                provider_options: None,
                output: OutputContract::Text,
                functions: None,
                metadata,
                agent: None,
                max_validation_retries: 2,
                max_transient_resumes: 1,
                preloaded_contracts: None,
                seeded_contracts: None,
                agent_extensions: Vec::new(),
                system_prompt_ref: None,
                response_language: None,
                composer_args: None,
            },
            calls: Default::default(),
            parent: None,
            display_parent_session_id: None,
            functions_acknowledged: None,
            function_contract_ledger: Default::default(),
            failed_calls: Default::default(),
            skill_ack: None,
            skills_started: false,
            context_snapshot: None,
            pre_generate_hook_tokens: None,
            result: None,
            result_error: None,
            task_refused_step: None,
            resolved_step: None,
            stop_reason: None,
            failure: None,
            account: None,
            autocompact: None,
            compacting: None,
            compaction_stopped: false,
            stopped_at: None,
            written_at: None,
            opened_at: None,
            sends: Vec::new(),
            dispatch_only_functions: Vec::new(),
            native_names: Default::default(),
            validation_retries: 0,
            transient_resumes: 0,
            transient_resumes_total: 0,
            length_cuts: 0,
            native_json_refused: false,
            ask_step: None,
            ask_seen_step: None,
            kept_reply: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    fn under_profile(id: &str) -> TurnRecord {
        let mut record = parent_record(None);
        record.options.agent = Some(crate::types::turn::AgentIdentity {
            id: id.into(),
            name: Some("Linkly".into()),
            icon: None,
            color: None,
            functions_policy: None,
        });
        record
    }

    #[test]
    fn a_child_runs_as_the_named_profile_else_the_parents() {
        let parent = under_profile("linkly");
        assert_eq!(
            child_agent_id(None, Some(&parent), false),
            Some("linkly"),
            "an in-turn spawn naming no profile continues the parent's"
        );
        assert_eq!(
            child_agent_id(Some("reviewer"), Some(&parent), false),
            Some("reviewer"),
            "an explicit profile wins over the parent's"
        );
        assert_eq!(
            child_agent_id(None, Some(&parent), true),
            None,
            "a child with its own system prompt sheds the inherited profile"
        );
        assert_eq!(
            child_agent_id(None, Some(&parent_record(None)), false),
            None,
            "a parent running the built-in identity passes nothing down"
        );
        assert_eq!(
            child_agent_id(None, None, false),
            None,
            "a parentless spawn has nothing to inherit from"
        );
        assert_eq!(
            child_agent_id(Some("reviewer"), None, false),
            Some("reviewer"),
            "a parentless spawn still honours an explicit profile"
        );
    }

    #[test]
    fn a_child_starts_from_its_parents_reasoning_unless_the_spawn_names_its_own() {
        let mut parent = parent_record(None);
        parent.options.thinking_level = Some(ThinkingLevel::Low);
        parent.options.provider_options = Some(BTreeMap::from([(
            "deepseek".to_string(),
            json!({ "thinking": "disabled" }),
        )]));

        let (level, options) = child_reasoning(None, Some(&parent), None, None);
        assert_eq!(
            level,
            Some(ThinkingLevel::Low),
            "an in-turn spawn naming no effort continues the parent's"
        );
        assert_eq!(
            options, parent.options.provider_options,
            "and carries the parent's provider-native options with it"
        );

        assert_eq!(
            child_reasoning(Some(ThinkingLevel::Xhigh), Some(&parent), None, None).0,
            Some(ThinkingLevel::Xhigh),
            "an explicit spawn effort wins over the parent's"
        );
        assert_eq!(
            child_reasoning(None, Some(&parent_record(None)), None, None),
            (None, None),
            "a parent that set nothing passes nothing down"
        );
        assert_eq!(
            child_reasoning(None, None, None, None),
            (None, None),
            "a parentless spawn has nothing to inherit from"
        );
    }

    #[test]
    fn explicit_child_effort_removes_inherited_native_reasoning_overrides_only() {
        let mut parent = parent_record(None);
        parent.options.thinking_level = Some(ThinkingLevel::High);
        let inherited = json!({
            "deepseek": { "thinking": "disabled", "prompt_cache_key": "shared" },
            "openai-codex": { "reasoning_effort": "ultra", "prompt_cache_key": "shared" },
            "custom-provider": { "thinking": "enabled", "reasoning_effort": "high" },
            "other-provider": { "temperature": 0.2, "metadata": { "thinking": "keep" } },
            "opaque-provider": null
        });
        parent.options.provider_options = Some(serde_json::from_value(inherited.clone()).unwrap());

        let (level, options) = child_reasoning(None, Some(&parent), None, None);
        assert_eq!(level, Some(ThinkingLevel::High));
        assert_eq!(serde_json::to_value(options).unwrap(), inherited);

        for requested in [
            ThinkingLevel::Off,
            ThinkingLevel::Minimal,
            ThinkingLevel::Low,
            ThinkingLevel::Medium,
            ThinkingLevel::High,
            ThinkingLevel::Xhigh,
        ] {
            let (level, options) = child_reasoning(Some(requested), Some(&parent), None, None);
            assert_eq!(level, Some(requested));
            assert_eq!(
                serde_json::to_value(options).unwrap(),
                json!({
                    "deepseek": { "prompt_cache_key": "shared" },
                    "openai-codex": { "prompt_cache_key": "shared" },
                    "custom-provider": {},
                    "other-provider": { "temperature": 0.2, "metadata": { "thinking": "keep" } },
                    "opaque-provider": null
                }),
                "inherited native settings must not override {requested:?}"
            );
        }
        assert_eq!(
            serde_json::to_value(&parent.options.provider_options).unwrap(),
            inherited,
            "a child's override must not change the parent's options"
        );
    }

    #[test]
    fn an_explicit_spawn_level_beats_the_profile_and_the_profile_beats_the_parent() {
        let mut parent = parent_record(None);
        parent.options.thinking_level = Some(ThinkingLevel::High);
        parent.options.provider_options = Some(BTreeMap::from([(
            "openai-codex".to_string(),
            json!({ "reasoning_effort": "ultra" }),
        )]));
        let mut profile = resolved_agent("Coder", None);
        profile.reasoning_effort = Some("high".into());
        let codex = Some("openai-codex");

        let (level, options) = child_reasoning(
            Some(ThinkingLevel::Low),
            Some(&parent),
            Some(&profile),
            codex,
        );
        assert_eq!(level, Some(ThinkingLevel::Low), "the spawn's level wins");
        assert_eq!(
            options.unwrap()["openai-codex"],
            json!({}),
            "neither the parent's nor the profile's native effort rides along"
        );

        parent.options.thinking_level = Some(ThinkingLevel::Low);
        parent.options.provider_options = None;
        let (level, options) = child_reasoning(None, Some(&parent), Some(&profile), codex);
        assert_eq!(
            level,
            Some(ThinkingLevel::High),
            "the profile beats the parent"
        );
        assert_eq!(
            options.unwrap()["openai-codex"],
            json!({ "reasoning_effort": "high" })
        );

        profile.reasoning_effort = Some("ultra".into());
        let (level, options) = child_reasoning(None, Some(&parent), Some(&profile), codex);
        assert_eq!(level, None, "a native-only effort has no harness level");
        assert_eq!(
            options.unwrap()["openai-codex"],
            json!({ "reasoning_effort": "ultra" })
        );
    }

    fn spawn_request(model: Option<&str>, provider: Option<&str>) -> SpawnRequest {
        SpawnRequest {
            task: crate::functions::send::MessageInput::Text("t".into()),
            agent: None,
            display: None,
            model: model.map(str::to_string),
            provider: provider.map(str::to_string),
            session_id: None,
            parent_session_id: None,
            harness: None,
            options: None,
        }
    }

    fn display(name: &str) -> SubagentDisplay {
        SubagentDisplay {
            name: name.into(),
            icon: Some(SubagentIcon::Code),
            color: Some(SubagentColor::Blue),
        }
    }

    #[test]
    fn display_name_is_trimmed_and_bounded_by_characters() {
        let normalized = normalize_display(Some(&display("  Frontend  ")))
            .unwrap()
            .unwrap();
        assert_eq!(normalized.name, "Frontend");
        assert_eq!(normalized.icon, Some(SubagentIcon::Code));
        assert_eq!(normalized.color, Some(SubagentColor::Blue));

        assert!(normalize_display(Some(&display(" \n\t "))).is_err());
        let exact = normalize_display(Some(&display(&"é".repeat(48))))
            .unwrap()
            .unwrap();
        assert_eq!(exact.name, "é".repeat(48));
        // Display-only: a long name is cut to 48 characters, never refused.
        let long = normalize_display(Some(&display(&"é".repeat(49))))
            .unwrap()
            .unwrap();
        assert_eq!(long.name, "é".repeat(48));
        assert_eq!(long.icon, Some(SubagentIcon::Code));
        // A cut that ends on a space leaves no trailing whitespace.
        let spaced = format!("{} tail", "a".repeat(47));
        let cut = normalize_display(Some(&display(&spaced))).unwrap().unwrap();
        assert_eq!(cut.name, "a".repeat(47));
    }

    #[test]
    fn a_child_nobody_named_is_named_by_the_start_of_its_task() {
        let name = |task: &str| named_by_task(task).map(|d| d.name);
        assert_eq!(
            name("\n## Count the files\n\nThen answer."),
            Some("Count the files".into())
        );
        let long = "Review the acp-client worker for places where a sub-agent is lost";
        assert_eq!(
            name(long).as_deref(),
            Some("Review the acp-client worker for places where a…")
        );
        let unbroken = name(&"é".repeat(60)).unwrap();
        assert_eq!(unbroken.chars().count(), 48);
        assert_eq!(name(" \n---\n"), None);
    }

    #[test]
    fn display_metadata_is_merged_with_the_durable_parent_link() {
        let parent = ParentLink {
            session_id: "s_parent".into(),
            turn_id: "t_parent".into(),
            function_call_id: "call_spawn".into(),
        };
        assert_eq!(
            child_session_metadata(
                Some(&parent),
                None,
                1,
                Some(&display("Frontend")),
                None,
                None
            ),
            Some(json!({
                "parent_session_id": "s_parent",
                "parent_turn_id": "t_parent",
                "function_call_id": "call_spawn",
                "depth": 1,
                "spawned_by": "agent",
                "subagent_display": {
                    "name": "Frontend",
                    "icon": "code",
                    "color": "blue"
                }
            }))
        );
    }

    /// A sub-agent joins its parent's project, or stays out with it
    /// (chat-projects D8: the child metadata copies `project_id`).
    #[test]
    fn a_subagent_copies_its_parents_project() {
        let parent = ParentLink {
            session_id: "s_parent".into(),
            turn_id: "t_parent".into(),
            function_call_id: "call_spawn".into(),
        };
        let metadata =
            child_session_metadata(Some(&parent), None, 1, None, None, Some("prj_01ABC")).unwrap();
        assert_eq!(metadata["project_id"], "prj_01ABC");
        assert_eq!(metadata["parent_session_id"], "s_parent");
        let kept_out =
            child_session_metadata(Some(&parent), None, 1, None, None, Some("none")).unwrap();
        assert_eq!(kept_out["project_id"], "none");
        let no_project = child_session_metadata(Some(&parent), None, 1, None, None, None).unwrap();
        assert!(no_project.get("project_id").is_none());
    }

    #[test]
    fn parentless_display_still_creates_session_metadata() {
        assert_eq!(
            child_session_metadata(None, None, 0, Some(&display("Explorer")), None, None),
            Some(json!({
                "subagent_display": {
                    "name": "Explorer",
                    "icon": "code",
                    "color": "blue"
                }
            }))
        );
        assert_eq!(
            child_session_metadata(None, None, 0, None, None, None),
            None
        );
        assert_eq!(
            child_session_metadata(None, None, 0, None, Some("semif"), None),
            Some(json!({ "judge_provider": "semif" }))
        );
    }

    #[test]
    fn provider_is_inherited_only_together_with_the_model() {
        let mut parent = parent_record(None);
        parent.options.provider = Some("zai".into());

        // Explicit model, no provider: the parent's provider must NOT ride
        // along — the router resolves the model's own provider instead.
        assert_eq!(
            child_provider(
                &spawn_request(Some("claude-sonnet-4-6"), None),
                Some(&parent),
                false
            ),
            None
        );
        // Neither given: the parent's coherent model+provider pair applies.
        assert_eq!(
            child_provider(&spawn_request(None, None), Some(&parent), true),
            Some("zai".into())
        );
        // A model taken from an agent PROFILE is foreign too: the parent
        // pair must not split even though the request itself named no model.
        assert_eq!(
            child_provider(&spawn_request(None, None), Some(&parent), false),
            None
        );
        // An explicit provider always wins, with or without an explicit model.
        assert_eq!(
            child_provider(
                &spawn_request(Some("glm-5.2"), Some("openai")),
                Some(&parent),
                false
            ),
            Some("openai".into())
        );
        assert_eq!(
            child_provider(&spawn_request(None, Some("openai")), Some(&parent), true),
            Some("openai".into())
        );
        // Parentless spawns have nothing to inherit either way.
        assert_eq!(child_provider(&spawn_request(None, None), None, true), None);
    }

    #[test]
    fn fresh_children_ignore_prior_skill_context_while_reused_children_inherit_their_own() {
        let mut previous_child = parent_record(None);
        previous_child.options.skill_context = Some(crate::types::turn::SkillContext {
            filter: Some(vec!["child-only".into()]),
            baseline: Some("frozen child baseline".into()),
            baseline_ref: None,
        });

        assert!(child_skill_previous(false, Some(&previous_child)).is_none());
        let reused = child_skill_previous(true, Some(&previous_child)).unwrap();
        assert_eq!(
            reused.skill_context.as_ref().unwrap().filter,
            Some(vec!["child-only".into()])
        );
    }

    #[test]
    fn child_inherits_the_parent_filesystem_root() {
        let parent = parent_record(Some(json!({
            "fs_scope": { "root": "/work/project" },
            "message_id": "m_1",
            "session_id": "s_console",
        })));
        assert_eq!(
            inherit_filesystem_scope(Some(&parent)),
            Some(json!({ "fs_scope": { "root": "/work/project" } }))
        );
    }

    #[test]
    fn child_session_metadata_carries_the_child_project() {
        // The ADE reads a session's project from its own metadata, not from
        // the turn record: without this every sub-agent showed "Choose project".
        let scope = fs_scope_metadata("/work/project");
        let linkage = json!({ "parent_session_id": "s_parent", "depth": 1 });
        assert_eq!(
            session_metadata_with_scope(Some(linkage), Some(&scope)),
            Some(json!({
                "parent_session_id": "s_parent",
                "depth": 1,
                "fs_scope": { "root": "/work/project" },
            }))
        );
        assert_eq!(
            session_metadata_with_scope(None, Some(&scope)),
            Some(json!({ "fs_scope": { "root": "/work/project" } }))
        );
        assert_eq!(session_metadata_with_scope(None, None), None);
    }

    #[test]
    fn child_session_metadata_carries_the_child_model() {
        // The ADE reads a session's model from its own metadata (else the
        // last reply's): a child with no reply yet showed "Choose model".
        let linkage = json!({ "parent_session_id": "s_parent", "depth": 1 });
        let merged = send::session_metadata_with_mirror(
            Some(linkage),
            &child_model_mirror("claude-haiku-5-5", Some("anthropic")),
        );
        assert_eq!(
            merged,
            Some(json!({
                "parent_session_id": "s_parent",
                "depth": 1,
                "model": "anthropic::claude-haiku-5-5",
            }))
        );
        assert_eq!(
            child_model_mirror("claude-haiku-5-5", None)["model"],
            "claude-haiku-5-5"
        );
        assert!(child_model_mirror("", None).is_empty());
    }

    #[test]
    fn reused_child_session_follows_the_spawn_root() {
        let stored = |root: &str| {
            json!({ "parent_session_id": "s_parent", "fs_scope": { "root": root } })
                .as_object()
                .cloned()
                .unwrap()
        };
        let scope = fs_scope_metadata("/work/wt_2");
        assert_eq!(
            rescoped_session_metadata(stored("/work/wt_1"), Some(&scope)),
            Some(stored("/work/wt_2"))
        );
        assert_eq!(
            rescoped_session_metadata(stored("/work/wt_2"), Some(&scope)),
            None
        );
        assert_eq!(rescoped_session_metadata(stored("/work/wt_1"), None), None);
        let unscoped = json!({ "parent_session_id": "s_parent" })
            .as_object()
            .cloned()
            .unwrap();
        assert_eq!(
            rescoped_session_metadata(unscoped, Some(&scope)),
            Some(stored("/work/wt_2"))
        );
    }

    #[test]
    fn child_metadata_stays_none_without_a_parent_filesystem_root() {
        // Direct spawns have no parent record; parents without a picked
        // directory must not fabricate one. Other metadata keys are per-turn
        // tracing and never leak onto the child.
        assert_eq!(inherit_filesystem_scope(None), None);
        let unscoped = parent_record(Some(json!({ "message_id": "m_1" })));
        assert_eq!(inherit_filesystem_scope(Some(&unscoped)), None);
        let bare = parent_record(None);
        assert_eq!(inherit_filesystem_scope(Some(&bare)), None);
    }

    #[test]
    fn explicit_filesystem_root_overrides_the_parent_scope() {
        let parent = parent_record(Some(json!({
            "fs_scope": { "root": "/work/project" },
        })));
        assert_eq!(
            child_filesystem_scope(Some("/work/project/.wt/wt_1"), Some(&parent), None).unwrap(),
            Some(json!({ "fs_scope": { "root": "/work/project/.wt/wt_1" } }))
        );
        // Without a parent the explicit root still applies.
        assert_eq!(
            child_filesystem_scope(Some("/elsewhere"), None, None).unwrap(),
            Some(json!({ "fs_scope": { "root": "/elsewhere" } }))
        );
    }

    #[test]
    fn absent_filesystem_root_keeps_the_inheritance_behavior() {
        let parent = parent_record(Some(json!({
            "fs_scope": { "root": "/work/project" },
        })));
        assert_eq!(
            child_filesystem_scope(None, Some(&parent), None).unwrap(),
            inherit_filesystem_scope(Some(&parent)),
        );
        // Metadata stays None when neither side scopes, so the record's wire
        // shape is unchanged (skip_serializing_if keeps it absent).
        assert_eq!(child_filesystem_scope(None, None, None).unwrap(), None);
    }

    #[test]
    fn relative_filesystem_root_is_rejected() {
        let err = child_filesystem_scope(Some("relative/dir"), None, None).unwrap_err();
        assert_eq!(err.code(), "harness/invalid_request");
        assert!(err.to_string().contains("absolute path"));
    }

    #[test]
    fn a_confined_child_root_stays_inside_the_parent_root_or_grants() {
        let allowed = ["/work/project".to_string(), "/grant".to_string()];
        let scope = |root| child_filesystem_scope(Some(root), None, Some(&allowed));
        assert_eq!(
            scope("/work/project/.wt/wt_1").unwrap(),
            Some(json!({ "fs_scope": { "root": "/work/project/.wt/wt_1" } }))
        );
        assert!(scope("/grant/sub").is_ok());
        for escape in ["/home/u/workers", "/work/projectx", "/work/project/../x"] {
            let err = scope(escape).unwrap_err();
            assert_eq!(err.code(), "harness/invalid_request");
            assert!(err.to_string().contains("outside"), "{err}");
        }
        // A symlink inside the root is judged by where it leads.
        let dir = tempfile::tempdir().unwrap();
        let (root, out) = (dir.path().join("root"), dir.path().join("out"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::os::unix::fs::symlink(&out, root.join("link")).unwrap();
        let allowed = [root.to_string_lossy().into_owned()];
        let link = root.join("link").to_string_lossy().into_owned();
        assert!(child_filesystem_scope(Some(&link), None, Some(&allowed)).is_err());
    }

    #[test]
    fn a_missing_confined_root_is_judged_by_its_existing_ancestor() {
        let dir = tempfile::tempdir().unwrap();
        let (root, out) = (dir.path().join("root"), dir.path().join("out"));
        std::fs::create_dir_all(root.join("real")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::os::unix::fs::symlink(&out, root.join("link")).unwrap();
        std::os::unix::fs::symlink(out.join("future"), root.join("dangling")).unwrap();
        let allowed = [root.to_string_lossy().into_owned()];
        let scope = |p: std::path::PathBuf| {
            child_filesystem_scope(Some(&p.to_string_lossy()), None, Some(&allowed))
        };
        assert!(scope(root.join("real/future/wt")).is_ok());
        // Created later, each of these would lead outside the root.
        for escape in [
            root.join("link/future"),
            root.join("dangling"),
            root.join("dangling/wt"),
            root.join("real/future/../../../out"),
        ] {
            assert!(scope(escape.clone()).is_err(), "{escape:?}");
        }
    }

    /// A model-chosen root can hold ~2000 missing components under PATH_MAX:
    /// resolving it must not take a stack frame per component.
    #[test]
    fn a_deep_missing_root_resolves_in_constant_stack() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let deep = base.join("a/".repeat(1500));
        let resolved = std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(move || resolve_confined(&deep))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(resolved, Some(base.join("a/".repeat(1500))));
    }

    #[test]
    fn a_child_without_a_turn_copies_the_parent_grants() {
        let parent = ParentLink {
            session_id: "s_parent".into(),
            turn_id: "t_parent".into(),
            function_call_id: "call_spawn".into(),
        };
        // New child, or a reused one a failed spawn left without a turn.
        assert_eq!(grants_source(Some(&parent), None), Some("s_parent"));
        // A child that already ran keeps its own grants.
        let ran = parent_record(None);
        assert_eq!(grants_source(Some(&parent), Some(&ran)), None);
        assert_eq!(grants_source(None, None), None);
    }

    #[test]
    fn a_retasked_child_keeps_its_own_root_unless_the_spawn_names_one() {
        let moved = parent_record(Some(json!({ "fs_scope": { "root": "/repo.feat" } })));
        assert!(keeps_own_root(None, Some(&moved)));
        assert!(!keeps_own_root(Some("/elsewhere"), Some(&moved)));
        // A first spawn, or a child that never ran scoped, takes the parent's.
        assert!(!keeps_own_root(None, None));
        assert!(!keeps_own_root(None, Some(&parent_record(None))));
    }

    fn broad_policy() -> FunctionPolicy {
        FunctionPolicy {
            allow: vec!["*".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        }
    }

    fn narrowed_cfg() -> WorkerConfig {
        WorkerConfig {
            default_functions: Some(FunctionPolicy {
                allow: vec!["state::get".into()],
                deny: vec![],
                expose: Default::default(),
                ..Default::default()
            }),
            ..WorkerConfig::default()
        }
    }

    #[test]
    fn parentless_child_defaults() {
        // The parentless branches child_functions owns: an explicit request
        // applies as-is, and no request falls back to the configured default
        // (`*` as shipped).
        let cfg = WorkerConfig::default();
        let explicit = child_functions(&cfg, None, Some(&broad_policy()), false).policy;
        assert!(policy::CompiledPolicy::from(explicit.as_ref()).allows("state::set"));
        let defaulted = child_functions(&cfg, None, None, false).policy;
        assert!(policy::CompiledPolicy::from(defaulted.as_ref()).allows("state::set"));

        // A narrowed operator default is what a parentless child falls back to.
        let narrowed = child_functions(&narrowed_cfg(), None, None, false).policy;
        let compiled = policy::CompiledPolicy::from(narrowed.as_ref());
        assert!(compiled.allows("state::get"));
        assert!(!compiled.allows("state::set"));
    }

    #[test]
    fn spawned_children_are_leaves_by_default() {
        // The capability wall: a `*` parent's child loses the orchestration
        // surface unless the spawn says `orchestrator: true`.
        let cfg = WorkerConfig::default();
        let mut parent = parent_record(None);
        parent.options.functions = Some(broad_policy());
        let leaf = child_functions(&cfg, Some(&parent), None, false).policy;
        let compiled = policy::CompiledPolicy::from(leaf.as_ref());
        assert!(compiled.allows("state::set"), "data-plane must survive");
        for id in [
            "harness::spawn",
            "harness::send",
            "harness::unobserve",
            "engine::observers::list",
        ] {
            assert!(!compiled.allows(id), "{id} must be denied to a leaf child");
        }
        // A leaf keeps `harness::observe` so it can park on its own work
        // instead of polling for it; `functions::observe` refuses the
        // control-plane shapes of it. See MOT-4766.
        assert!(
            compiled.allows("harness::observe"),
            "a leaf must be able to observe its own work"
        );
    }

    #[test]
    fn an_orchestrator_child_keeps_the_control_plane_capped_by_the_parent() {
        let cfg = WorkerConfig::default();
        let mut parent = parent_record(None);
        parent.options.functions = Some(broad_policy());
        let orch = child_functions(&cfg, Some(&parent), None, true).policy;
        let compiled = policy::CompiledPolicy::from(orch.as_ref());
        assert!(compiled.allows("harness::spawn"));
        assert!(compiled.allows("harness::observe"));

        // A narrow parent grants nothing extra, orchestrator or not.
        parent.options.functions = Some(FunctionPolicy {
            allow: vec!["state::*".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        });
        let capped = child_functions(&cfg, Some(&parent), None, true).policy;
        assert!(!policy::CompiledPolicy::from(capped.as_ref()).allows("harness::spawn"));
    }

    #[test]
    fn a_leaf_parents_child_cannot_reclaim_the_control_plane() {
        // Denies union through subsetting: a leaf's denies ride into its own
        // child even when that child is spawned `orchestrator: true`.
        let cfg = WorkerConfig::default();
        let mut leaf_parent = parent_record(None);
        let mut leaf_policy = broad_policy();
        leaf_policy
            .deny
            .extend(policy::CONTROL_PLANE_DENY.iter().map(|s| s.to_string()));
        leaf_parent.options.functions = Some(leaf_policy);
        let child = child_functions(&cfg, Some(&leaf_parent), None, true).policy;
        assert!(!policy::CompiledPolicy::from(child.as_ref()).allows("harness::spawn"));
    }

    #[test]
    fn options_functions_still_narrow_a_leaf() {
        let cfg = WorkerConfig::default();
        let mut parent = parent_record(None);
        parent.options.functions = Some(broad_policy());
        let narrow = FunctionPolicy {
            allow: vec!["state::set".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        };
        let child = child_functions(&cfg, Some(&parent), Some(&narrow), false).policy;
        let compiled = policy::CompiledPolicy::from(child.as_ref());
        assert!(compiled.allows("state::set"));
        assert!(!compiled.allows("state::get"));
        assert!(!compiled.allows("harness::spawn"));
    }

    /// Prevents: the discovery-starved courier — an allow-list of just the
    /// work functions makes the sub-agent contract's mandatory
    /// `functions::list`/`::info` round impossible, so the obedient child
    /// reports FAILED while siblings that skip discovery succeed.
    #[test]
    fn a_narrowed_child_always_keeps_contract_discovery() {
        let cfg = WorkerConfig::default();
        let mut parent = parent_record(None);
        parent.options.functions = Some(broad_policy());
        let narrow = FunctionPolicy {
            allow: vec!["database::executeBatch".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        };
        let child = child_functions(&cfg, Some(&parent), Some(&narrow), false).policy;
        let compiled = policy::CompiledPolicy::from(child.as_ref());
        assert!(compiled.allows("database::executeBatch"));
        assert!(compiled.allows("engine::functions::list"));
        assert!(compiled.allows("engine::functions::info"));
        // ...and the skill fetch: without it `skills::effective_view` drops
        // the whole index and the child runs with zero skill tokens.
        assert!(compiled.allows("directory::skills::get"));
        // The union grants the metadata plane only — the leaf wall and the
        // whitelist still hold.
        assert!(!compiled.allows("harness::observe"));
        assert!(!compiled.allows("database::execute"));
    }

    /// Prevents: the narrowed child that knows its function ids but not their
    /// contracts, so it spends its first steps on `engine::functions::info`
    /// (MOT-4851).
    #[test]
    fn a_narrowed_child_seeds_its_work_functions_but_no_discovery_grants() {
        let cfg = WorkerConfig::default();
        let mut parent = parent_record(None);
        parent.options.functions = Some(broad_policy());
        let narrow = FunctionPolicy {
            allow: vec!["state::set".into(), "state::get".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        };
        let child = child_functions(&cfg, Some(&parent), Some(&narrow), false);

        let ids = child_contract_ids(child.policy.as_ref(), &child.dispatch_only, "", None);

        assert_eq!(ids, ["state::set", "state::get"]);
    }

    #[test]
    fn only_a_short_explicit_agent_call_allow_list_is_seeded_whole() {
        let policy = |allow: Vec<String>, expose: ExposeMode| FunctionPolicy {
            allow,
            deny: vec![],
            expose,
            ..Default::default()
        };
        let many: Vec<String> = (0..=MAX_SEEDED_CONTRACTS)
            .map(|i| format!("w::f{i}"))
            .collect();
        for p in [
            policy(vec!["state::*".into()], ExposeMode::AgentCall),
            policy(vec!["*".into()], ExposeMode::AgentCall),
            policy(many, ExposeMode::AgentCall),
            policy(vec![], ExposeMode::AgentCall),
            policy(vec!["state::set".into()], ExposeMode::Native),
        ] {
            assert!(
                child_contract_ids(Some(&p), &[], "", None).is_empty(),
                "{p:?} seeds nothing from its allow-list"
            );
        }
        assert!(child_contract_ids(None, &[], "use `state::set`", None).is_empty());
    }

    #[test]
    fn task_named_ids_are_seeded_when_dispatchable_and_not_already_preloaded() {
        let cfg = WorkerConfig::default();
        let mut parent = parent_record(None);
        parent.options.functions = Some(broad_policy());
        // A `*` child: the allow-list seeds nothing, the task's ids do.
        let child = child_functions(&cfg, Some(&parent), None, false);
        let task = "Read it with `coder::read-file`, then call state::set. Mind \
                    std::collections, engine::functions::info and harness::spawn (a leaf \
                    cannot). state::set again.";
        let profile = BTreeMap::from([("state::set".to_string(), Some("d".to_string()))]);

        let ids = child_contract_ids(child.policy.as_ref(), &child.dispatch_only, task, None);
        // Registry-unknown lookalikes stay until the registry lookup drops them.
        assert_eq!(ids, ["coder::read-file", "state::set", "std::collections"]);

        let ids = child_contract_ids(
            child.policy.as_ref(),
            &child.dispatch_only,
            task,
            Some(&profile),
        );
        assert_eq!(ids, ["coder::read-file", "std::collections"]);
    }

    #[test]
    fn allow_list_ids_come_first_and_the_seed_is_capped() {
        let allow: Vec<String> = (0..MAX_SEEDED_CONTRACTS - 1)
            .map(|i| format!("w::f{i}"))
            .collect();
        let policy = FunctionPolicy {
            allow: [allow.clone(), vec!["x::*".into()]].concat(),
            deny: vec![],
            expose: ExposeMode::AgentCall,
            ..Default::default()
        };
        // The glob disqualifies the allow-list; task ids fill up to the cap.
        let task = allow.join(" ");
        let ids = child_contract_ids(Some(&policy), &[], &format!("{task} x::a x::b"), None);
        assert_eq!(ids.len(), MAX_SEEDED_CONTRACTS);
        assert_eq!(ids.last().map(String::as_str), Some("x::a"));
    }

    #[test]
    fn task_function_ids_trims_prose_and_markdown() {
        assert_eq!(
            task_function_ids(
                "Use `coder::read-file`, (state::get) and \"mario-game::game::state\". \
                 Not coder::* nor ::bare nor a::b(c) nor plain words."
            ),
            ["coder::read-file", "state::get", "mario-game::game::state"]
        );
    }

    #[test]
    fn the_discovery_union_adds_nothing_redundant_dead_or_widening() {
        let cfg = WorkerConfig::default();
        let mut parent = parent_record(None);
        parent.options.functions = Some(broad_policy());

        // Already covered by a glob: no duplicate entries (the skill fetch is
        // not covered by `engine::*`, so it is the one entry added).
        let covered = FunctionPolicy {
            allow: vec!["engine::*".into(), "state::set".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        };
        let child = child_functions(&cfg, Some(&parent), Some(&covered), false)
            .policy
            .unwrap();
        assert_eq!(
            child.allow,
            vec!["engine::*", "state::set", "directory::skills::get"]
        );
        let fully_covered = FunctionPolicy {
            allow: vec!["engine::*".into(), "directory::*".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        };
        let child = child_functions(&cfg, Some(&parent), Some(&fully_covered), false)
            .policy
            .unwrap();
        assert_eq!(child.allow, vec!["engine::*", "directory::*"]);

        // Explicitly denied: deny wins, and no dead allow entry is written.
        let denied = FunctionPolicy {
            allow: vec!["database::executeBatch".into()],
            deny: vec!["engine::functions::*".into(), "directory::*".into()],
            expose: Default::default(),
            ..Default::default()
        };
        let child = child_functions(&cfg, Some(&parent), Some(&denied), false)
            .policy
            .unwrap();
        assert_eq!(child.allow, vec!["database::executeBatch"]);
        assert!(!policy::CompiledPolicy::from(Some(&child)).allows("engine::functions::info"));
        assert!(!policy::CompiledPolicy::from(Some(&child)).allows("directory::skills::get"));

        // An EMPTY allow is deliberate dispatch-disabled — it must stay that
        // way, not become a browse-only two-entry whitelist.
        let disabled = FunctionPolicy {
            allow: vec![],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        };
        let child = child_functions(&cfg, None, Some(&disabled), false)
            .policy
            .unwrap();
        assert!(child.allow.is_empty());
        assert!(!policy::CompiledPolicy::from(Some(&child)).allows("engine::functions::list"));
    }

    /// A sub-agent of a conversation with limits runs nothing its parent
    /// would be asked about, whatever the spawn requests.
    #[test]
    fn a_child_asks_about_what_its_parent_asks_about() {
        use policy::Verdict;
        let cfg = WorkerConfig::default();
        let mut parent = parent_record(None);
        let limits = serde_json::json!({ "allow": ["home::*"], "ask": ["*"],
            "ask_each": ["shell::exec"], "deny": ["approval::*"] });
        parent.options.functions = serde_json::from_value(limits).unwrap();
        for requested in [
            serde_json::Value::Null,
            serde_json::json!({ "allow": ["*"] }),
            serde_json::json!({ "allow": ["*"], "ask": [] }),
            serde_json::json!({ "allow": ["home::look", "shell::*", "approval::*",
                "slack::chat::post", "engine::functions::info"] }),
        ] {
            let request: Option<FunctionPolicy> =
                serde_json::from_value(requested.clone()).unwrap();
            let child = child_functions(&cfg, Some(&parent), request.as_ref(), true);
            // Asked of the parent, so no grant of the child's own either.
            assert!(child.dispatch_only.is_empty() || !requested["allow"][0].eq("*"));
            let child = child.policy.unwrap();
            assert!(child.asks(), "{requested}: {child:?}");
            let compiled = policy::CompiledPolicy::from(Some(&child));
            let verdict = |id: &str| compiled.verdict("default", id);
            assert_eq!(verdict("home::look"), Verdict::Run, "{requested}");
            let each = Verdict::Ask { each: true };
            assert_eq!(verdict("shell::exec"), each, "{requested}");
            for id in ["slack::chat::post", "engine::functions::info"] {
                assert_eq!(
                    verdict(id),
                    Verdict::Ask { each: false },
                    "{requested} {id}"
                );
            }
            assert_eq!(verdict("approval::set-mode"), Verdict::Refuse);
        }
    }

    #[test]
    fn injected_grants_are_dispatch_only_and_covered_ones_are_not() {
        let cfg = WorkerConfig::default();
        let mut parent = parent_record(None);
        parent.options.functions = Some(broad_policy());

        let narrow = FunctionPolicy {
            allow: vec!["db::x".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        };
        let child = child_functions(&cfg, Some(&parent), Some(&narrow), false);
        assert_eq!(
            child.dispatch_only,
            vec![
                "engine::functions::list",
                "engine::functions::info",
                "directory::skills::get"
            ]
        );

        // Covered by the requested allow: a real tool, not a grant.
        let covered = FunctionPolicy {
            allow: vec!["db::x".into(), "directory::*".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        };
        let child = child_functions(&cfg, Some(&parent), Some(&covered), false);
        assert_eq!(
            child.dispatch_only,
            vec!["engine::functions::list", "engine::functions::info"]
        );
    }

    /// The `seed_child` order: `child_functions` unions the discovery grants,
    /// THEN `agents::resolve` clamps to the profile's `functions_policy`, so a
    /// grant survives only where the profile allows it. Holds for a parentless
    /// spawn and for an in-turn child that inherits a clamped parent's profile.
    #[test]
    fn a_profile_policy_clamps_the_child_after_the_discovery_grants() {
        let cfg = WorkerConfig::default();
        let ceiling = |allow: &[&str]| FunctionPolicy {
            allow: allow.iter().map(|s| s.to_string()).collect(),
            deny: vec!["shell::*".into()],
            expose: Default::default(),
            ..Default::default()
        };
        let spawn = |parent: Option<&TurnRecord>,
                     requested: Option<&FunctionPolicy>,
                     profile: &FunctionPolicy| {
            let mut child = child_functions(&cfg, parent, requested, false);
            policy::clamp_to(&mut child.policy, profile);
            child
        };
        let narrow = FunctionPolicy {
            allow: vec!["state::get".into(), "state::set".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        };

        let child = spawn(None, Some(&narrow), &ceiling(&["state::get"]));
        assert_eq!(child.policy.as_ref().unwrap().allow, vec!["state::get"]);
        let compiled = policy::CompiledPolicy::from(child.policy.as_ref());
        for id in [
            "state::set",
            "engine::functions::list",
            "directory::skills::get",
            "shell::exec",
            "harness::spawn",
        ] {
            assert!(!compiled.allows(id), "{id} must be clamped away");
        }
        // The dropped grants stay in `dispatch_only`, which only filters the
        // native toolset: nothing is seeded or granted from them.
        assert!(
            child
                .dispatch_only
                .contains(&"engine::functions::list".to_string())
        );
        assert_eq!(
            child_contract_ids(child.policy.as_ref(), &child.dispatch_only, "", None),
            vec!["state::get"]
        );

        // A profile that allows discovery keeps that grant, and only that one.
        let child = spawn(
            None,
            Some(&narrow),
            &ceiling(&["state::get", "engine::functions::*"]),
        );
        let compiled = policy::CompiledPolicy::from(child.policy.as_ref());
        assert!(compiled.allows("engine::functions::list"));
        assert!(compiled.allows("engine::functions::info"));
        assert!(!compiled.allows("directory::skills::get"));

        // An in-turn child of a clamped parent inherits the profile and is
        // clamped again: the grants unioned onto the parent's list drop out.
        let mut parent = parent_record(None);
        parent.options.functions =
            spawn(None, Some(&broad_policy()), &ceiling(&["state::get"])).policy;
        let child = spawn(Some(&parent), None, &ceiling(&["state::get"]));
        assert_eq!(child.policy.as_ref().unwrap().allow, vec!["state::get"]);
        let compiled = policy::CompiledPolicy::from(child.policy.as_ref());
        assert!(compiled.allows("state::get"));
        assert!(!compiled.allows("state::set"));
        assert!(!compiled.allows("engine::functions::list"));
    }

    fn ids(reused: bool, report: Report) -> ChildIds {
        ChildIds {
            session_id: "s_child".into(),
            turn_id: "t_child".into(),
            reused,
            report,
            model_kept: None,
        }
    }

    #[test]
    fn a_spawn_says_which_model_the_session_kept() {
        let mut child = ids(true, Report::Off);
        child.model_kept = Some(crate::hooks::ModelRef {
            model: "m".into(),
            provider: Some("p".into()),
        });
        let result = spawned_result(&child);
        assert_eq!(
            result.details["model_kept"],
            json!({ "model": "m", "provider": "p" })
        );
        let text = ContentBlock::join_text(&result.content);
        assert!(
            text.contains(r#"runs on {"model":"m","provider":"p"}"#),
            "{text}"
        );
    }

    #[test]
    fn spawned_result_is_compact_for_fresh_and_reused_children() {
        const WAIT: &str = "\nWhen it ends, its final reply notifies you as `[notification] child <name> \
             finished: …` (a failed or max_turns end as `[notification] child ended: …`). End your \
             turn once every child is spawned; do not poll, and do not state its result before \
             that notification. `harness::status` gives child health; its transcript is partial \
             while status is running.";
        let fresh = spawned_result(&ids(false, Report::On(Mode::All)));
        assert_eq!(
            fresh.content,
            vec![ContentBlock::text(format!(
                r#"{{"child_session_id":"s_child","child_turn_id":"t_child"}}{WAIT}"#,
            ))]
        );
        assert_eq!(
            fresh.details,
            json!({
                "child_session_id": "s_child",
                "child_turn_id": "t_child",
                "reused": false,
                "report": "all",
            })
        );

        let reused = spawned_result(&ids(true, Report::On(Mode::All)));
        assert_eq!(
            reused.content,
            vec![ContentBlock::text(format!(
                "{{\"child_session_id\":\"s_child\",\"child_turn_id\":\"t_child\"}}\nreused: \
                 the named session already existed (inside your own tree) — its prior transcript is \
                 retained and this task was appended to it.{WAIT}",
            ))]
        );
        assert_eq!(
            reused.details,
            json!({
                "child_session_id": "s_child",
                "child_turn_id": "t_child",
                "reused": true,
                "report": "all",
            })
        );
    }

    #[test]
    fn spawned_result_tail_follows_the_report() {
        const IDS: &str = r#"{"child_session_id":"s_child","child_turn_id":"t_child"}"#;
        const FAILURES: &str = "\nThe observer you created carries its result; only a failed or \
             max_turns end also notifies you, as `[notification] child ended: …`. End your turn once \
             every child is spawned. `harness::status` gives child health; its transcript is \
             partial while status is running.";
        const CAPACITY: &str = "\nNo report will come: this session already holds 64 \
             observers. To wait for its result, observe the destination its task writes and \
             read it once, or unobserve one you no longer need. `harness::status` gives child \
             health; its transcript is partial while status is running.";
        const OFF: &str = "\nTo wait for its result: observe the destination its task \
             writes (e.g. `harness::observe` on `state::on-changed`) BEFORE spawning — if you have not, \
             observe it now and read the destination once — then end your turn once every child is spawned. `harness::status` \
             gives child health; its transcript is partial while status is running.";
        for (report, tail, key) in [
            (Report::On(Mode::Failures), FAILURES, "failures"),
            (Report::Capacity, CAPACITY, "capacity"),
            (Report::Off, OFF, "off"),
        ] {
            let result = spawned_result(&ids(false, report));
            assert_eq!(
                result.content,
                vec![ContentBlock::text(format!("{IDS}{tail}"))]
            );
            assert_eq!(result.details["report"], key);
        }
        assert_eq!(
            spawned_result(&ids(false, Report::On(Mode::All))).details["report"],
            "all"
        );
    }

    /// Prevents: the courier-k3m7 mis-nesting — an in-turn spawn naming an id
    /// that an EARLIER run created must fail loudly (naming the owner and the
    /// remedy), never silently hijack that run's session. Reuse of the
    /// caller's own child stays legal for retry/re-task flows; the caller's
    /// own session is refused, as merging there creates no child.
    #[test]
    fn turn_reuse_is_confined_to_the_callers_tree() {
        let err = validate_turn_reuse("s_parent", "s_parent", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("`s_parent` is your own session"), "{err}");
        assert!(err.contains("NEW id"), "{err}");
        assert!(validate_turn_reuse("s_parent", "courier-1", Some("s_parent")).is_ok());

        let err = validate_turn_reuse("s_parent", "courier-1", Some("console-old"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("courier-1"), "{err}");
        assert!(err.contains("console-old"), "{err}");
        assert!(err.contains("omit session_id"), "{err}");

        // An existing ROOT session (no linkage) is someone's chat, not a
        // spawn target — a grandchild (linked to a different parent) is
        // equally out of reach.
        let err = validate_turn_reuse("s_parent", "console-x", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("root session"), "{err}");
    }

    #[test]
    fn spawned_result_reports_reuse() {
        let fresh = spawned_result(&ids(false, Report::Off));
        assert_eq!(fresh.details["reused"], false);
        let text = serde_json::to_string(&fresh.content).unwrap();
        assert!(!text.contains("already existed"), "{text}");

        let reused = spawned_result(&ids(true, Report::Off));
        assert_eq!(reused.details["reused"], true);
        let text = serde_json::to_string(&reused.content).unwrap();
        assert!(text.contains("already existed"), "{text}");
        assert!(text.contains("transcript is retained"), "{text}");
    }

    #[test]
    fn existing_session_reuse_is_not_blocked_at_fanout_capacity() {
        assert!(enforce_fanout(8, 8, true).is_ok());

        let error = enforce_fanout(8, 8, false).unwrap_err();
        assert!(error.is_error);
        assert_eq!(error.details["error"], "harness/spawn_fanout_exceeded");
        assert!(
            error.details["message"]
                .as_str()
                .is_some_and(|message| message.contains("8 child sessions created this turn"))
        );
    }

    fn resolved_agent(name: &str, icon: Option<SubagentIcon>) -> crate::agents::ResolvedAgent {
        crate::agents::ResolvedAgent {
            identity: crate::types::turn::AgentIdentity {
                id: name.to_lowercase(),
                name: Some(name.to_string()),
                icon: None,
                color: None,
                functions_policy: None,
            },
            prompt: format!("You are {name}. Work."),
            skills: Vec::new(),
            functions: Vec::new(),
            model: None,
            reasoning_effort: None,
            skills_index: true,
            name: name.to_string(),
            contract_digests: Default::default(),
            contracts_unread: Vec::new(),
            icon,
            color: None,
        }
    }

    #[test]
    fn display_merges_profile_defaults_under_explicit_fields() {
        let mut coder = resolved_agent("Coder", Some(SubagentIcon::Code));
        coder.color = Some(SubagentColor::Purple);
        // No explicit display → full profile identity.
        let display = merged_display(None, Some(&coder)).unwrap();
        assert_eq!(display.name, "Coder");
        assert_eq!(display.icon, Some(SubagentIcon::Code));
        assert_eq!(display.color, Some(SubagentColor::Purple));
        // Explicit display keeps its fields, borrowing missing profile fields.
        let explicit = SubagentDisplay {
            name: "Fixer".into(),
            icon: None,
            color: Some(SubagentColor::Blue),
        };
        let display = merged_display(Some(&explicit), Some(&coder)).unwrap();
        assert_eq!(display.name, "Fixer");
        assert_eq!(display.icon, Some(SubagentIcon::Code));
        assert_eq!(display.color, Some(SubagentColor::Blue));
        let colorless = SubagentDisplay {
            color: None,
            ..explicit.clone()
        };
        assert_eq!(
            merged_display(Some(&colorless), Some(&coder))
                .unwrap()
                .color,
            Some(SubagentColor::Purple)
        );
        let iconed = SubagentDisplay {
            icon: Some(SubagentIcon::Search),
            ..explicit.clone()
        };
        assert_eq!(
            merged_display(Some(&iconed), Some(&coder)).unwrap().icon,
            Some(SubagentIcon::Search)
        );
        // No profile → request passes through untouched (including None).
        assert_eq!(merged_display(None, None), None);
        assert_eq!(merged_display(Some(&explicit), None), Some(explicit));
        // Long profile names are truncated to the display cap, not rejected.
        let long = resolved_agent(&"x".repeat(60), None);
        let display = normalize_display(merged_display(None, Some(&long)).as_ref())
            .unwrap()
            .unwrap();
        assert_eq!(display.name.chars().count(), 48);
    }

    #[tokio::test]
    async fn final_leaf_policy_filters_profile_and_seed_without_granting_controls() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        let cfg = WorkerConfig::default();
        let requested = FunctionPolicy {
            allow: vec!["harness::observe".into(), "harness::unobserve".into()],
            ..Default::default()
        };
        for orchestrator in [false, true] {
            let child = child_functions(&cfg, None, Some(&requested), orchestrator);
            let policy = crate::policy::CompiledPolicy::from(child.policy.as_ref());
            let ids = vec!["harness::observe".into(), "harness::unobserve".into()];
            let (profile, unavailable, _) =
                crate::agents::preload_contracts(&deps, &ids, &policy).await;
            assert_eq!(profile.len(), if orchestrator { 2 } else { 1 });
            assert_eq!(unavailable.is_empty(), orchestrator);
            let (seed, digests) = seed_contracts(&deps, ids, &policy, CHILD_SEED_SCOPE).await;
            let seed = seed.unwrap();
            assert!(seed.contains("### `harness::observe`"));
            assert_eq!(seed.contains("### `harness::unobserve`"), orchestrator);
            assert_eq!(digests.contains_key("harness::unobserve"), orchestrator);
            assert!(policy.allows("engine::functions::info"));
            assert!(
                child
                    .dispatch_only
                    .contains(&"engine::functions::info".into())
            );
        }
        let denied = crate::policy::CompiledPolicy::from(None);
        assert_eq!(
            seed_contracts(
                &deps,
                vec!["harness::observe".into()],
                &denied,
                CHILD_SEED_SCOPE
            )
            .await,
            (None, BTreeMap::new())
        );
        // A task-named id only the internal inventory knows is never seeded,
        // and costs no lookup (the disconnected engine would hang it).
        let internal = "harness::on-functions-change";
        crate::discovery::apply_with_internal(
            &deps.functions,
            vec![],
            Some(std::collections::BTreeSet::from([internal.to_string()])),
        )
        .await;
        let all = crate::policy::CompiledPolicy::from(Some(&FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        }));
        let seeded = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            seed_contracts(&deps, vec![internal.into()], &all, CHILD_SEED_SCOPE),
        )
        .await
        .expect("an internal-only id is dropped without a lookup");
        assert_eq!(seeded, (None, BTreeMap::new()));
    }

    fn d(ns: &str, id: &str) -> crate::clients::FunctionDescriptor {
        crate::clients::FunctionDescriptor {
            function_id: id.into(),
            namespace: ns.into(),
            description: Some("d".into()),
            parameters: Some(json!({ "type": "object" })),
        }
    }

    #[tokio::test]
    async fn seeding_skips_ids_held_in_several_namespaces() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        let own = crate::clients::engine::own_namespace();
        crate::discovery::apply(
            &deps.functions,
            vec![
                d(&own, "shell::exec"),
                d("zz-a", "shell::exec"),
                d(&own, "state::get"),
                d("zz-a", "fs::read"),
            ],
        )
        .await;
        let all = crate::policy::CompiledPolicy::from(Some(&FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        }));
        let ids = vec!["shell::exec".into(), "state::get".into(), "fs::read".into()];
        let (seed, digests) = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            seed_contracts(&deps, ids, &all, CHILD_SEED_SCOPE),
        )
        .await
        .expect("no engine lookup");
        let seed = seed.unwrap();
        assert!(seed.contains("### `state::get`"));
        assert!(!seed.contains("### `shell::exec`") && !seed.contains("### `fs::read`"));
        assert_eq!(digests.keys().collect::<Vec<_>>(), vec!["state::get"]);
    }

    fn folder_registry() -> Vec<crate::clients::FunctionDescriptor> {
        let own = crate::clients::engine::own_namespace();
        [
            "coder::read-file",
            "coder::update-file",
            "coder::create-file",
            "coder::search",
            "coder::tree",
            "coder::list-folder",
            "shell::exec",
            "web::fetch",
            "state::get",
        ]
        .into_iter()
        .map(|id| d(&own, id))
        .collect()
    }

    fn folder_options(functions: FunctionPolicy) -> crate::types::turn::TurnOptions {
        let mut options = crate::types::turn::tests::record().options;
        options.functions = Some(functions);
        options.metadata = Some(json!({ "fs_scope": { "root": "/home/demo/work/acme/api" } }));
        options.preloaded_contracts = None;
        options.seeded_contracts = None;
        options
    }

    fn allow_all() -> FunctionPolicy {
        FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        }
    }

    /// A catalog row with this window, output cap and input limit.
    fn window(context_window: u64, max_output_tokens: u64, input_limit: Option<u64>) -> Model {
        serde_json::from_value(json!({
            "id": "m", "provider": "p",
            "context_window": context_window,
            "max_output_tokens": max_output_tokens,
            "input_limit": input_limit,
        }))
        .unwrap()
    }

    /// A 200k window with a 64k output cap, as provider-antigravity
    /// declares its models. The default block fits whole.
    fn large_window() -> Model {
        window(200_000, 64_000, None)
    }

    /// chat-ux W3.1: a conversation in a folder starts with the coder, shell
    /// and web::fetch contracts, from the registry, without a lookup.
    #[tokio::test]
    async fn folder_session_seeds_coder_contracts() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        crate::discovery::apply(&deps.functions, folder_registry()).await;
        let cfg = WorkerConfig::default();
        let mut options = folder_options(allow_all());
        tokio::time::timeout(
            std::time::Duration::from_millis(200),
            crate::functions::send::seed_folder_contracts(
                &deps,
                &cfg,
                &mut options,
                Some(&large_window()),
            ),
        )
        .await
        .expect("no engine lookup");
        let block = options.seeded_contracts.expect("seeded");
        assert!(block.starts_with("<preloaded_functions>"));
        assert!(block.contains("preloaded for this conversation's folder"));
        for id in &cfg.folder_preload {
            assert!(block.contains(&format!("### `{id}`")), "{id} seeded");
        }
        assert!(!block.contains("### `state::get`"), "only the folder list");
        let digests = options.preloaded_contracts.expect("digests");
        assert_eq!(digests.len(), cfg.folder_preload.len());
    }

    /// A profile's preload and the folder list merge: no id twice, 30 at most.
    #[tokio::test]
    async fn profile_and_folder_preloads_merge() {
        let folder = WorkerConfig::default().folder_preload;
        let mut profile: BTreeMap<String, Option<String>> = (0..25)
            .map(|i| (format!("tool::t{i}"), Some(format!("sha{i}"))))
            .collect();
        profile.insert("coder::read-file".into(), Some("sha-read".into()));
        let ids = folder_contract_ids(&folder, Some(&allow_all()), Some(&profile));
        assert_eq!(
            ids,
            [
                "coder::update-file",
                "coder::create-file",
                "coder::search",
                "coder::tree"
            ],
            "26 preloaded leave room for 4, without the profile's own"
        );
        assert_eq!(folder_contract_ids(&folder, None, None), folder);

        let deps = crate::functions::observe::tests::disconnected_deps();
        crate::discovery::apply(&deps.functions, folder_registry()).await;
        let mut options = folder_options(allow_all());
        options.preloaded_contracts = Some(BTreeMap::from([(
            "coder::read-file".to_string(),
            Some("sha-read".to_string()),
        )]));
        crate::functions::send::seed_folder_contracts(
            &deps,
            &WorkerConfig::default(),
            &mut options,
            Some(&large_window()),
        )
        .await;
        let block = options.seeded_contracts.unwrap();
        assert!(
            !block.contains("### `coder::read-file`"),
            "the profile has it"
        );
        assert!(block.contains("### `coder::update-file`"));
        let digests = options.preloaded_contracts.unwrap();
        assert_eq!(digests["coder::read-file"].as_deref(), Some("sha-read"));
        assert_eq!(digests.len(), folder.len());
    }

    /// Only the listed functions the engine has and the policy allows are
    /// seeded; native exposure seeds nothing.
    #[tokio::test]
    async fn missing_functions_not_seeded() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        let registry: Vec<_> = folder_registry()
            .into_iter()
            .filter(|f| f.function_id != "web::fetch" && f.function_id != "coder::tree")
            .collect();
        crate::discovery::apply(&deps.functions, registry).await;
        let cfg = WorkerConfig::default();
        let mut options = folder_options(FunctionPolicy {
            allow: vec!["*".into()],
            deny: vec!["shell::*".into()],
            ..Default::default()
        });
        crate::functions::send::seed_folder_contracts(
            &deps,
            &cfg,
            &mut options,
            Some(&large_window()),
        )
        .await;
        let block = options.seeded_contracts.unwrap();
        for absent in ["web::fetch", "coder::tree", "shell::exec"] {
            assert!(!block.contains(&format!("### `{absent}`")), "{absent}");
        }
        assert!(block.contains("### `coder::search`"));
        assert_eq!(options.preloaded_contracts.unwrap().len(), 5);

        let mut native = folder_options(FunctionPolicy {
            expose: ExposeMode::Native,
            ..allow_all()
        });
        crate::functions::send::seed_folder_contracts(
            &deps,
            &cfg,
            &mut native,
            Some(&large_window()),
        )
        .await;
        assert_eq!(native.seeded_contracts, None);
        let mut none = folder_options(allow_all());
        crate::functions::send::seed_folder_contracts(
            &deps,
            &WorkerConfig {
                folder_preload: Vec::new(),
                ..WorkerConfig::default()
            },
            &mut none,
            Some(&large_window()),
        )
        .await;
        assert_eq!(none.seeded_contracts, None);
        assert_eq!(none.preloaded_contracts, None);
    }

    /// The folder preload's share: 10 % of the input window (`input_limit`,
    /// else the window less the output cap), none under 32,000 tokens.
    #[test]
    fn folder_preload_budget_follows_the_window() {
        let budget = |model: Model| folder_preload_budget(Some(&model));
        // A model the router does not list: context-manager assumes 8,192.
        assert_eq!(folder_preload_budget(None), 0);
        // llama.cpp without a declared window (4,096, half of it for output).
        assert_eq!(budget(window(4_096, 2_048, None)), 0);
        // llama.cpp at 32k, and the 32k fallback rows of OpenRouter and
        // GitHub Copilot: under 32,000 tokens of input.
        assert_eq!(budget(window(32_768, 8_192, None)), 0);
        assert_eq!(budget(window(32_768, 16_384, None)), 0);
        assert_eq!(budget(window(40_192, 8_192, None)), 3_200);
        // 64k models with an 8k output cap (Sarvam's 30b, llama.cpp at 64k).
        assert_eq!(budget(window(64_000, 8_192, None)), 5_580);
        assert_eq!(budget(window(65_536, 8_192, None)), 5_734);
        // Kimi's 131k models: 32k out leaves 98,304 of input.
        assert_eq!(budget(window(131_072, 32_768, None)), 9_830);
        assert_eq!(budget(window(128_000, 16_384, None)), 11_161);
        assert_eq!(budget(window(200_000, 128_000, None)), 7_200);
        assert_eq!(budget(large_window()), 13_600);
        assert_eq!(budget(window(1_000_000, 128_000, None)), 87_200);
        // The catalog's input limit wins over the window.
        assert_eq!(budget(window(400_000, 128_000, Some(272_000))), 27_200);
        assert_eq!(budget(window(400_000, 128_000, Some(20_000))), 0);
        // A malformed row (output cap over the window) preloads nothing.
        assert_eq!(budget(window(8_000, 16_000, None)), 0);
    }

    /// A small-window model, or one the router does not list, starts its
    /// folder conversation without preloaded contracts, as before 1.15.
    #[tokio::test]
    async fn small_or_unknown_window_seeds_nothing() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        crate::discovery::apply(&deps.functions, folder_registry()).await;
        let cfg = WorkerConfig::default();
        for model in [
            Some(window(32_768, 8_192, None)),
            Some(window(4_096, 2_048, None)),
            None,
        ] {
            let mut options = folder_options(allow_all());
            crate::functions::send::seed_folder_contracts(
                &deps,
                &cfg,
                &mut options,
                model.as_ref(),
            )
            .await;
            assert_eq!(options.seeded_contracts, None, "{model:?}");
            assert_eq!(options.preloaded_contracts, None, "{model:?}");
        }
    }

    /// A block over its share keeps the list's first contracts that fit, and
    /// only their digests; one that fits none is not seeded.
    #[tokio::test]
    async fn the_folder_block_is_cut_to_its_share() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        crate::discovery::apply(&deps.functions, folder_registry()).await;
        let ids = WorkerConfig::default().folder_preload;
        let policy = crate::policy::CompiledPolicy::from(Some(&allow_all()));
        let (whole, whole_digests) =
            seed_contracts(&deps, ids.clone(), &policy, FOLDER_SEED_SCOPE).await;
        let whole = whole.expect("seeded");
        assert_eq!(whole_digests.len(), ids.len());
        let tokens = estimated_tokens(&whole);

        // Room for all of it: the same block as without a bound.
        let (same, _) =
            seed_contracts_within(&deps, ids.clone(), &policy, FOLDER_SEED_SCOPE, Some(tokens))
                .await;
        assert_eq!(same.as_deref(), Some(whole.as_str()));

        // One token short: the last of the list goes first.
        let (cut, digests) = seed_contracts_within(
            &deps,
            ids.clone(),
            &policy,
            FOLDER_SEED_SCOPE,
            Some(tokens - 1),
        )
        .await;
        let cut = cut.expect("the others fit");
        assert!(estimated_tokens(&cut) < tokens);
        assert!(!cut.contains("### `web::fetch`"));
        assert!(cut.contains("### `shell::exec`"));
        assert!(cut.contains("### `coder::read-file`"));
        assert_eq!(digests.len(), ids.len() - 1);
        assert!(!digests.contains_key("web::fetch"));

        // Room for the heading alone: nothing.
        for max in [Some(10), Some(0)] {
            let (none, digests) =
                seed_contracts_within(&deps, ids.clone(), &policy, FOLDER_SEED_SCOPE, max).await;
            assert_eq!(none, None);
            assert!(digests.is_empty());
        }
    }

    /// The default folder list with contracts the size of the real ones:
    /// the block measured on an engine was 20,123 characters (chat-ux W3).
    fn measured_folder_registry() -> Vec<crate::clients::FunctionDescriptor> {
        folder_registry()
            .into_iter()
            .map(|mut descriptor| {
                descriptor.description = Some("x".repeat(2_400));
                descriptor
            })
            .collect()
    }

    /// What a 64k model with an 8k output cap keeps of the default list
    /// (by id), and what it leaves out.
    const KEPT_AT_64K: [&str; 6] = [
        "coder::create-file",
        "coder::list-folder",
        "coder::read-file",
        "coder::search",
        "coder::tree",
        "coder::update-file",
    ];
    const LEFT_OUT_AT_64K: [&str; 2] = ["shell::exec", "web::fetch"];

    /// The default block stays whole from Kimi's 131k models (98,304 tokens
    /// of input) up; a 64k model with an 8k output cap keeps the list's
    /// first contracts.
    #[tokio::test]
    async fn large_windows_keep_the_whole_block() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        crate::discovery::apply(&deps.functions, measured_folder_registry()).await;
        let cfg = WorkerConfig::default();
        let policy = crate::policy::CompiledPolicy::from(Some(&allow_all()));
        let (whole, _) = seed_contracts(
            &deps,
            cfg.folder_preload.clone(),
            &policy,
            FOLDER_SEED_SCOPE,
        )
        .await;
        let whole_chars = whole.as_deref().unwrap().chars().count();
        assert!((19_500..21_000).contains(&whole_chars), "{whole_chars}");
        for model in [
            // Kimi: 131k, 32k out.
            window(131_072, 32_768, None),
            window(128_000, 16_384, None),
            // Z.ai's GLM 5: 200k, 128k out leaves 72,000 of input.
            window(200_000, 128_000, None),
            large_window(),
            window(1_000_000, 128_000, None),
        ] {
            let mut options = folder_options(allow_all());
            crate::functions::send::seed_folder_contracts(&deps, &cfg, &mut options, Some(&model))
                .await;
            assert_eq!(options.seeded_contracts, whole, "{model:?}");
            assert_eq!(
                options.preloaded_contracts.map(|digests| digests.len()),
                Some(cfg.folder_preload.len())
            );
        }

        let mut options = folder_options(allow_all());
        crate::functions::send::seed_folder_contracts(
            &deps,
            &cfg,
            &mut options,
            Some(&window(64_000, 8_000, None)),
        )
        .await;
        let block = options.seeded_contracts.expect("some fit");
        assert!(estimated_tokens(&block) <= 5_600);
        let kept: Vec<&String> = options
            .preloaded_contracts
            .as_ref()
            .unwrap()
            .keys()
            .collect();
        assert_eq!(kept, KEPT_AT_64K);
        for left_out in LEFT_OUT_AT_64K {
            assert!(!block.contains(&format!("### `{left_out}`")), "{left_out}");
        }
    }
}
