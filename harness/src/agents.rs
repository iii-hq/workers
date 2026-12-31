//! Agent-profile resolution (`directory::agents::*`): `options.agent` on
//! `harness::send` and `agent` on `harness::spawn` name a filesystem-backed
//! profile served by the iii-directory worker. The profile is fetched ONCE
//! here and frozen onto the turn (identity, prompt, skills, preloaded functions,
//! model, display) — later directory edits never reach a live session,
//! matching the skills baseline freeze. The directory serves the prompt
//! already resolved (`extends` chains composed root-first), and under a
//! profile that prompt IS the session identity: nothing built-in sits
//! underneath it.
//!
//! A profile's `functions` — its PRELOADED functions — are engine function ids
//! whose contracts the session should not have to discover: this module
//! renders each one's current description and compacted request schema into
//! a `<preloaded_functions>` block appended to the frozen prompt, so the model
//! calls them on the first step instead of spending a search and a contract
//! lookup per session (see [`render_preloaded_functions`]). A profile's
//! `skills` are PRELOADED the same way: each id's body is fetched once from
//! `directory::skills::get` and frozen into a `<preloaded_skills>` block of
//! `<skill id="…">` sections (see [`render_preloaded_skills`]) — the skill is
//! already in context, never something the model has to look up. Both lists
//! arrive from the directory already unioned root-first through `extends`.

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;
use serde_json::{Value, json};

use iii_sdk::protocol::CallRequest;

use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::spawn::{SubagentColor, SubagentIcon};
use crate::types::model::ThinkingLevel;
use crate::types::turn::{AgentIdentity, FunctionPolicy};

const AGENTS_GET_ID: &str = "directory::agents::get";
const FUNCTIONS_INFO_ID: &str = "engine::functions::info";
const SKILLS_GET_ID: &str = crate::skills::SKILLS_GET_ID;
/// The engine's `function_ids` batch cap (`engine::functions::info`).
pub(crate) const INFO_BATCH_MAX: usize = 32;

/// The wire subset of `directory::agents::get` the harness consumes; unknown
/// fields are ignored so directory additions never break resolution.
#[derive(Debug, Deserialize)]
struct AgentGetWire {
    name: String,
    system_prompt: String,
    #[serde(default)]
    skills: Vec<String>,
    /// Preloaded function ids, already resolved through `extends` by the
    /// directory; older directories omit the field.
    #[serde(default)]
    functions: Vec<String>,
    /// The profile's ENFORCED function policy, resolved through `extends`
    /// (nearest wins) by the directory; older directories omit the field.
    #[serde(default)]
    functions_policy: Option<FunctionsPolicyWire>,
    /// `skills` entries the directory already knows it cannot serve — they
    /// render as unavailable without a `directory::skills::get` round-trip
    /// (which would fail, and paint an error span on the session's send).
    #[serde(default)]
    unknown_skills: Vec<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    color: Option<String>,
    /// `false`: sessions running as this profile start without the skills
    /// index. Resolved through `extends` by the directory; older
    /// directories omit the field (index on).
    #[serde(default)]
    skills_index: Option<bool>,
    /// Set by the directory when the profile's `extends` chain does not
    /// resolve; the served prompt is then the file's own body only.
    #[serde(default)]
    inheritance_error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FunctionsPolicyWire {
    /// Absent = the send's allow-list stays (a deny-only policy).
    #[serde(default)]
    allow: Option<Vec<String>>,
    #[serde(default)]
    deny: Vec<String>,
}

/// A profile resolved and normalized for turn seeding.
#[derive(Debug, Clone)]
pub struct ResolvedAgent {
    /// Frozen onto `TurnOptions.agent`.
    pub identity: AgentIdentity,
    /// The profile's resolved system prompt, verbatim — the whole identity
    /// of a session running as this agent (nothing built-in underneath).
    pub prompt: String,
    /// The profile's preloaded skill ids, in declaration order (the
    /// directory's root-first union through `extends`) — the bodies rendered
    /// into `prompt` by [`resolve`] (ids the directory could not serve are
    /// still listed here; the prompt names them as unavailable). Empty = the
    /// profile declares none. Never a filter: the session's skill index
    /// stays whole (unless `skills_index` is false), only an explicit
    /// `options.skills` narrows it.
    pub skills: Vec<String>,
    /// `false` = sessions started as this profile (root sends and spawns)
    /// are seeded with no skill context, so no `<available_skills>` index;
    /// preloaded `skills` still render. Defaults to true.
    pub skills_index: bool,
    /// The profile's preloaded function ids, in declaration order — the
    /// contracts rendered into `prompt` by [`resolve`] (ids the engine did
    /// not know at resolution are still listed here; the prompt names them
    /// as unavailable, or as contracts not read when their lookup failed).
    /// Empty = the profile declares none.
    pub functions: Vec<String>,
    /// Authoritative model for sessions running as this agent when present.
    pub model: Option<String>,
    /// Provider-native reasoning effort paired with the profile model.
    pub reasoning_effort: Option<String>,
    /// Display name for spawn identity defaults.
    pub name: String,
    /// Harness display icon; `None` when the profile has none (the token set
    /// is shared, so a directory-validated icon always parses).
    pub icon: Option<SubagentIcon>,
    /// Harness display color; `None` when the profile uses the neutral
    /// default.
    pub color: Option<SubagentColor>,
    /// Content digest of each preloaded contract as rendered into `prompt`
    /// (declared id → `Some(digest)`, or `None` when unavailable or not
    /// read), frozen onto `TurnOptions.preloaded_contracts` for the per-step
    /// stale check.
    pub contract_digests: BTreeMap<String, Option<String>>,
    /// Preloaded ids whose contract lookup failed at resolution: the prompt
    /// lists them apart from the unavailable ones (their digest is `None`).
    pub contracts_unread: Vec<String>,
}

/// Fetch and normalize one agent profile, and clamp `functions` — the
/// session's dispatch policy — to the profile's `functions_policy`. An unknown
/// id, a profile whose `extends` chain does not resolve, or a policy that does
/// not compile maps to `InvalidRequest` (the directory's D41x messages already
/// carry the did-you-mean and next-action hints); any other failure is
/// `Dependency`. A skill or MCP server that is `off` is left out of the
/// preloaded blocks, which name it as switched off.
pub async fn resolve(
    deps: &Deps,
    cfg: &WorkerConfig,
    id: &str,
    functions: &mut Option<FunctionPolicy>,
    off: &crate::tool_switches::ToolsOff,
) -> Result<ResolvedAgent, HarnessError> {
    let (mut agent, unknown_skills) = fetch(deps, cfg, id).await?;
    clamp_to_profile(&agent.identity, functions)?;
    let policy = crate::tool_switches::policy_with(deps, functions.as_ref(), Some(off)).await;
    attach_preloaded_functions(deps, &mut agent, &policy).await;
    attach_preloaded_skills(deps, &mut agent, &policy, &unknown_skills).await;
    Ok(agent)
}

/// Another profile resolved for a session that already runs as one
/// (`harness::agent::extend`): its body and preloaded blocks, rendered like
/// [`resolve`] but under the session's own `policy`, which the profile's
/// `functions_policy` never clamps, and without the ids the session already
/// preloads (`preloaded`), so no contract is rendered twice. `skills_index`
/// is the session's, not the profile's. The profile's model, effort and
/// options are the caller's to ignore.
pub(crate) async fn resolve_extension(
    deps: &Deps,
    cfg: &WorkerConfig,
    id: &str,
    policy: &crate::policy::CompiledPolicy,
    preloaded: Option<&BTreeMap<String, Option<String>>>,
    skills_index: bool,
) -> Result<ResolvedAgent, HarnessError> {
    let (mut agent, unknown_skills) = fetch(deps, cfg, id).await?;
    agent
        .functions
        .retain(|function| preloaded.is_none_or(|ids| !ids.contains_key(function)));
    agent.skills_index = skills_index;
    attach_preloaded_functions(deps, &mut agent, policy).await;
    attach_preloaded_skills(deps, &mut agent, policy, &unknown_skills).await;
    Ok(agent)
}

/// One `directory::agents::get`, checked and normalized, with the skill ids
/// the directory already knows it cannot serve.
async fn fetch(
    deps: &Deps,
    cfg: &WorkerConfig,
    id: &str,
) -> Result<(ResolvedAgent, Vec<String>), HarnessError> {
    let value = deps
        .iii
        .call(CallRequest {
            function_id: AGENTS_GET_ID.into(),
            payload: json!({ "id": id }),
            action: None,
            timeout_ms: Some(cfg.dispatch_timeout_ms),
        })
        .await
        .map_err(|e| classify_fetch_error(&e.to_string()))?;
    let wire: AgentGetWire = serde_json::from_value(value).map_err(|e| {
        HarnessError::Dependency(format!("{AGENTS_GET_ID}: malformed response: {e}"))
    })?;
    check_resolvable(&wire)?;
    let unknown_skills = wire.unknown_skills.clone();
    Ok((normalize(id, wire), unknown_skills))
}

/// One preloaded skill as rendered into the prompt: the directory's current
/// body for the id (`directory::skills::get` serves it with the frontmatter
/// already stripped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreloadedSkill {
    pub id: String,
    pub body: String,
}

/// Freeze the profile's preloaded skills onto the prompt: one
/// `directory::skills::get` per id, rendered as `<skill id="…">` sections of
/// a `<preloaded_skills>` block after the identity (and after the preloaded
/// functions). Ids the directory cannot serve — the ones it already reported
/// in `unknown_skills` (skipped without a call), a hidden or renamed id, or
/// a failed call — are named in the block as unavailable so the model never
/// hunts for them, and one that is switched off is named as that. Best
/// effort and resolved ONCE, like the rest of the identity: a skill edited
/// mid-session reaches the next session, not this one.
// ponytail: one sequential bus call per id — a profile preloads a handful; batch in the directory if that stops being true
async fn attach_preloaded_skills(
    deps: &Deps,
    agent: &mut ResolvedAgent,
    policy: &crate::policy::CompiledPolicy,
    unknown_skills: &[String],
) {
    if agent.skills.is_empty() {
        return;
    }
    let cfg = deps.cfg().await;
    let mut loaded = Vec::with_capacity(agent.skills.len());
    let mut unavailable = Vec::new();
    let mut switched_off = Vec::new();
    for id in &agent.skills {
        let off = policy.switched_off();
        if off.is_some_and(|off| off.skill_is_off(id)) {
            switched_off.push(id.clone());
            continue;
        }
        if unknown_skills.contains(id) {
            unavailable.push(id.clone());
            continue;
        }
        let response = deps
            .iii
            .call(CallRequest {
                function_id: SKILLS_GET_ID.into(),
                payload: json!({ "id": id }),
                action: None,
                timeout_ms: Some(cfg.dispatch_timeout_ms),
            })
            .await;
        match response {
            Ok(mut value) => match skill_in_get_response(id, &value) {
                Some(_)
                    if off.is_some_and(|off| off.strip(SKILLS_GET_ID, &mut value).is_some()) =>
                {
                    switched_off.push(id.clone())
                }
                Some(skill) => loaded.push(skill),
                None => unavailable.push(id.clone()),
            },
            Err(error) => {
                tracing::warn!(
                    agent = %agent.identity.id,
                    skill_id = %id,
                    %error,
                    "preloaded skill could not be fetched; it renders as unavailable"
                );
                unavailable.push(id.clone());
            }
        }
    }
    if !unavailable.is_empty() {
        tracing::warn!(
            agent = %agent.identity.id,
            unavailable = ?unavailable,
            "agent profile names preloaded skills the directory does not serve"
        );
    }
    agent.prompt = append_block(
        &agent.prompt,
        &render_preloaded_skills(&loaded, &unavailable, &switched_off, agent.skills_index),
    );
}

/// The skill one `directory::skills::get { id }` response carries for the
/// DECLARED id, or `None` when the directory answered with something else —
/// its miss recovery serves a worker or engine overview under a different
/// id, and an overview is not the skill the profile asked to preload. The
/// served id may be the declared one canonicalized: the `iii://` prefix and
/// `.md` suffix dropped, and a folder's `index` served under the folder's id
/// (`harness/iii-node/index` → `harness/iii-node`), as the skills index lists
/// it. The block keeps the profile's spelling.
fn skill_in_get_response(id: &str, response: &Value) -> Option<PreloadedSkill> {
    let served = response.get("id").and_then(Value::as_str)?;
    let canonical = id.trim_start_matches("iii://").trim_end_matches(".md");
    let folder = canonical.strip_suffix("/index");
    if served != id && served != canonical && Some(served) != folder {
        tracing::warn!(
            skill_id = %id,
            served = %served,
            "directory::skills::get answered with a different skill; treating the declared id as unavailable"
        );
        return None;
    }
    let body = response.get("body").and_then(Value::as_str)?.trim();
    (!body.is_empty()).then(|| PreloadedSkill {
        id: id.to_string(),
        body: body.to_string(),
    })
}

/// The `<preloaded_skills>` block: an instruction line, then one
/// `<skill id="…">` section per loaded skill in the profile's declaration
/// order, then the ids the directory could not serve, then what is said of
/// the ones that are switched off. The `<skill id>` shape is the one the
/// skills index already describes as "already loaded", so the two blocks
/// agree on what the model must not fetch again.
/// `index` is false for a profile with `skills_index: false`: the session has
/// no skills index, so the block does not point at one.
pub(crate) fn render_preloaded_skills(
    skills: &[PreloadedSkill],
    unavailable: &[String],
    switched_off: &[String],
    index: bool,
) -> String {
    let mut body = String::from(
        "<preloaded_skills>\nThese skills are preloaded for this agent profile: every `<skill id=\"...\">` \
         block below is already in context — follow it directly and do not call \
         `directory::skills::get` for these ids.",
    );
    if index {
        body.push_str(
            " Every other skill still goes through the skills index and `directory::skills::get`.",
        );
    }
    for skill in skills {
        body.push_str("\n\n<skill id=\"");
        body.push_str(&skill.id);
        body.push_str("\">\n");
        body.push_str(&skill.body);
        body.push_str("\n</skill>");
    }
    if !unavailable.is_empty() {
        body.push_str(
            "\n\nDeclared by the profile but NOT available right now — do not look for them: ",
        );
        body.push_str(
            &unavailable
                .iter()
                .map(|id| format!("`{id}`"))
                .collect::<Vec<_>>()
                .join(", "),
        );
        body.push_str(
            ". If the task needs one of them, say so rather than improvising a substitute.",
        );
    }
    if !switched_off.is_empty() {
        let ids: Vec<_> = switched_off.iter().map(|id| format!("`{id}`")).collect();
        let (them, are) = match ids.len() {
            1 => ("it", "it is"),
            _ => ("them", "one is"),
        };
        body.push_str("\n\nDeclared by the profile, but not loaded: ");
        body.push_str(&ids.join(", "));
        // The prompt stays as it is when the person switches one on.
        body.push_str(&format!(
            ". A person had switched {them} off when this conversation began, and only a person \
             can switch {them} on. Go on without {them}. If the task needs {them}, call \
             `directory::skills::get`, which says whether {are} still off.",
        ));
    }
    body.push_str("\n</preloaded_skills>");
    body
}

/// One preloaded function as rendered into the prompt: the current description
/// and request schema (compacted the way `engine::functions::info` results
/// are compacted for the model — see `call::compact_schema`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreloadedContract {
    pub function_id: String,
    pub description: Option<String>,
    pub request_schema: Option<Value>,
}

impl PreloadedContract {
    fn new(function_id: &str, description: Option<&str>, request_schema: Option<Value>) -> Self {
        let mut request_schema = request_schema.filter(|schema| !schema.is_null());
        if let Some(schema) = request_schema.as_mut() {
            crate::call::compact_schema(schema);
        }
        Self {
            function_id: function_id.to_string(),
            description: description
                .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|text| !text.is_empty()),
            request_schema,
        }
    }
}

/// Content identity of one preloaded contract as the model sees it:
/// whitespace-collapsed description + compacted request schema. Both sides of
/// the stale check hash a contract built ONCE by [`PreloadedContract::new`]:
/// `compact_schema` is not idempotent, so re-compacting either side could read
/// an unchanged contract as changed.
pub(crate) fn digest_of(contract: &PreloadedContract) -> String {
    crate::skills::fingerprint(&format!(
        "{}\n{}",
        contract.description.as_deref().unwrap_or_default(),
        contract
            .request_schema
            .as_ref()
            .map(Value::to_string)
            .unwrap_or_default()
    ))
}

/// [`digest_of`] for a raw descriptor, compacted once — what the freeze records.
#[cfg(test)]
pub(crate) fn contract_digest(
    function_id: &str,
    description: Option<&str>,
    request_schema: Option<Value>,
) -> String {
    digest_of(&PreloadedContract::new(
        function_id,
        description,
        request_schema,
    ))
}

/// Resolve the session's effective contract without any RPC. Only the explicit
/// intercepted controls can exist outside the authoritative registry snapshot;
/// their canonical schema wins over a same-id native descriptor. An id the
/// public inventory hides but the registry knows (`snapshot.internal_ids`,
/// e.g. `engine::functions::info`) is present without a schema. The catalog
/// never grants permission. A contract without a schema remains unjudged.
/// The listed copy is the one a bare call reaches (its implicit namespace).
pub(crate) fn effective_contract(
    id: &str,
    policy: &crate::policy::CompiledPolicy,
    snapshot: &crate::discovery::FunctionsSnapshot,
) -> Option<PreloadedContract> {
    if !policy.offers(id) {
        return None;
    }
    if let Some((description, schema)) = crate::functions::observe::control_contract(id) {
        return Some(PreloadedContract::new(id, Some(description), Some(schema)));
    }
    let implicit = crate::clients::engine::resolve_namespace(id, None);
    if let Some(descriptor) = snapshot
        .functions
        .iter()
        .find(|d| d.function_id == id && d.namespace == implicit)
    {
        return Some(PreloadedContract::new(
            id,
            descriptor.description.as_deref(),
            descriptor.parameters.clone(),
        ));
    }
    // internal_ids holds bare ids from every namespace: a copy listed only
    // elsewhere leaves the implicit one unvouched, so the caller asks info.
    if snapshot.functions.iter().any(|d| d.function_id == id) {
        return None;
    }
    // ponytail: an internal-only id is presence without a schema, so a frozen
    // internal contract that later changes is never reported `changed` (and
    // internal churn never moves the generation). Hydrate the frozen internal
    // ids in discovery::reload if a profile ever depends on one drifting.
    snapshot
        .internal_ids
        .contains(id)
        .then(|| PreloadedContract::new(id, None, None))
}

/// Freeze the profile's preloaded functions onto the prompt. Contracts come
/// from the cached registry snapshot (already hydrated with schemas, no
/// round-trip) and, for ids the snapshot cannot vouch for — not listed, or
/// listed without a schema — from one `engine::functions::info` batch per
/// 32 ids. Ids the engine does not know are named in the block as
/// unavailable so the model never dials them blind. Best effort: a profile
/// whose registry lookups all fail still runs, with its declared ids listed
/// as contracts not read. Resolved ONCE, like the rest of the identity — a worker
/// that re-registers with a new contract mid-session is what the
/// registry-changed notice covers.
async fn attach_preloaded_functions(
    deps: &Deps,
    agent: &mut ResolvedAgent,
    policy: &crate::policy::CompiledPolicy,
) {
    if agent.functions.is_empty() {
        return;
    }
    let (ordered, unavailable, digests, failed) =
        lookup_contracts(deps, &agent.functions, policy).await;
    agent.contract_digests = digests;
    // A failed lookup says nothing about the function: it is not unavailable.
    let (unread, unavailable): (Vec<String>, Vec<String>) =
        unavailable.into_iter().partition(|id| failed.contains(id));
    let (denied, unknown): (Vec<&String>, Vec<&String>) =
        unavailable.iter().partition(|id| !policy.offers(id));
    if !unknown.is_empty() {
        tracing::warn!(
            agent = %agent.identity.id,
            unavailable = ?unknown,
            "agent profile names preloaded functions the engine does not know"
        );
    }
    if !denied.is_empty() {
        tracing::debug!(
            agent = %agent.identity.id,
            denied = ?denied,
            "agent profile preloads functions this session's policy denies"
        );
    }
    agent.prompt = append_block(
        &agent.prompt,
        &render_preloaded_functions(&ordered, &unavailable, &unread, "this agent profile"),
    );
    agent.contracts_unread = unread;
}

/// The current contracts of `ids`, in order: from the cached registry
/// snapshot, then one `engine::functions::info` batch per 32 ids per implicit
/// namespace that the snapshot cannot vouch for. Returns the contracts found, the ids with none
/// (unknown, denied, or their lookup failed), and every id's digest (`None` for those).
pub(crate) async fn preload_contracts(
    deps: &Deps,
    ids: &[String],
    policy: &crate::policy::CompiledPolicy,
) -> (
    Vec<PreloadedContract>,
    Vec<String>,
    BTreeMap<String, Option<String>>,
) {
    let (ordered, unavailable, digests, _) = lookup_contracts(deps, ids, policy).await;
    (ordered, unavailable, digests)
}

/// [`preload_contracts`], plus the ids whose `engine::functions::info` batch
/// failed: those are in the second list too, though the engine never said
/// they are unknown, so the caller words them apart (contracts not read).
pub(crate) async fn lookup_contracts(
    deps: &Deps,
    ids: &[String],
    policy: &crate::policy::CompiledPolicy,
) -> (
    Vec<PreloadedContract>,
    Vec<String>,
    BTreeMap<String, Option<String>>,
    Vec<String>,
) {
    let snapshot = deps.functions().await;
    let mut contracts: HashMap<String, PreloadedContract> = HashMap::new();
    let mut pending: Vec<String> = Vec::new();
    for id in ids {
        if !policy.offers(id) {
            continue;
        }
        match effective_contract(id, policy, &snapshot) {
            Some(contract) if contract.request_schema.is_some() => {
                contracts.insert(id.clone(), contract);
            }
            _ => pending.push(id.clone()),
        }
    }
    let cfg = deps.cfg().await;
    let mut failed = Vec::new();
    for (namespace, chunk) in info_batches(&pending) {
        let response = deps
            .iii
            .call(CallRequest {
                function_id: FUNCTIONS_INFO_ID.into(),
                payload: json!({ "function_ids": chunk, "namespace": namespace }),
                action: None,
                timeout_ms: Some(cfg.dispatch_timeout_ms),
            })
            .await;
        match response {
            Ok(response) => {
                for contract in contracts_in_info_batch(&response) {
                    if chunk.contains(&contract.function_id) && policy.offers(&contract.function_id)
                    {
                        contracts.insert(contract.function_id.clone(), contract);
                    }
                }
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    "preloaded function contracts could not be fetched; nothing is concluded about those ids"
                );
                failed.extend(chunk.iter().cloned());
            }
        }
    }
    let mut ordered = Vec::with_capacity(ids.len());
    let mut unavailable = Vec::new();
    let mut digests = BTreeMap::new();
    for id in ids {
        match contracts.remove(id) {
            Some(contract) => {
                digests.insert(id.clone(), Some(digest_of(&contract)));
                ordered.push(contract);
            }
            None => {
                digests.insert(id.clone(), None);
                unavailable.push(id.clone());
            }
        }
    }
    (ordered, unavailable, digests, failed)
}

/// `ids` grouped by the namespace a bare call reaches (request order kept
/// inside a group), each group cut into `engine::functions::info` batches of
/// at most [`INFO_BATCH_MAX`].
pub(crate) fn info_batches(ids: &[String]) -> Vec<(String, Vec<String>)> {
    info_batches_by(ids, |id| {
        crate::clients::engine::resolve_namespace(id, None)
    })
}

/// [`info_batches`] with the id-to-namespace rule given, so a test can make
/// the namespaces differ whatever the environment.
fn info_batches_by(ids: &[String], resolve: impl Fn(&str) -> String) -> Vec<(String, Vec<String>)> {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for id in ids {
        groups.entry(resolve(id)).or_default().push(id.clone());
    }
    groups
        .into_iter()
        .flat_map(|(namespace, group)| {
            group
                .chunks(INFO_BATCH_MAX)
                .map(|chunk| (namespace.clone(), chunk.to_vec()))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The contracts one `engine::functions::info { function_ids }` batch
/// returned — not-found markers (`{ function_id, error }`) are skipped, so
/// an id absent from the result is exactly an id the engine does not know.
fn contracts_in_info_batch(response: &Value) -> Vec<PreloadedContract> {
    response
        .get("functions")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|item| item.get("error").is_none())
                .filter_map(|item| {
                    let id = item.get("function_id").and_then(Value::as_str)?;
                    Some(PreloadedContract::new(
                        id,
                        item.get("description").and_then(Value::as_str),
                        item.get("request_schema")
                            .or_else(|| item.get("request_format"))
                            .or_else(|| item.get("parameters"))
                            .cloned(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The prompt followed by a blank line and the block; a profile with no
/// prompt of its own serves the block alone.
pub(crate) fn append_block(prompt: &str, block: &str) -> String {
    let head = prompt.trim_end_matches('\n');
    if head.is_empty() {
        block.to_string()
    } else {
        format!("{head}\n\n{block}")
    }
}

/// The `<preloaded_functions>` block: an instruction paragraph, then one
/// section per contract — id, one-line description, compact JSON request
/// schema — in the profile's declaration order, then the ids the engine does
/// not know or the policy denies, then the ids whose contract lookup failed
/// (`unread`). Read against the doctrine's Step 1 / Step 2: a contract in this
/// block is "pre-verified", so the model skips discovery and
/// `engine::functions::info` for it and calls it on the first step. `scope`
/// names who preloaded them ("this agent profile", "this sub-agent task").
pub(crate) fn render_preloaded_functions(
    contracts: &[PreloadedContract],
    unavailable: &[String],
    unread: &[String],
    scope: &str,
) -> String {
    let ticked = |ids: &[String]| {
        ids.iter()
            .map(|id| format!("`{id}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut body = format!(
        "<preloaded_functions>\nThese functions are preloaded for {scope}: the contracts below are \
         pre-verified and already in context. Call each one directly through `{tool}` with a \
         `payload` object matching its request schema — skip `directory::search_functions` and \
         `engine::functions::info` for these ids (fetch a contract again only after an \
         `invalid_arguments` error or a registry-change notice). Every other function still goes \
         through normal discovery.",
        tool = crate::policy::AGENT_CALL_NAME,
    );
    for contract in contracts {
        body.push_str("\n\n### `");
        body.push_str(&contract.function_id);
        body.push('`');
        if let Some(description) = &contract.description {
            body.push('\n');
            body.push_str(description);
        }
        body.push_str("\nrequest_schema: ");
        match &contract.request_schema {
            Some(schema) => body.push_str(&schema.to_string()),
            None => body.push_str("(none published — call with an empty object `{}` unless the description says otherwise)"),
        }
    }
    if !unavailable.is_empty() {
        body.push_str(
            "\n\nDeclared by the profile but NOT available in this session — do not call: ",
        );
        body.push_str(&ticked(unavailable));
        body.push_str(
            ". If the task needs one of them, say so rather than improvising a substitute.",
        );
    }
    if !unread.is_empty() {
        body.push_str(
            "\n\nDeclared by the profile, but their contracts could not be read when this session \
             started (the lookup failed, which says nothing about the functions): ",
        );
        body.push_str(&ticked(unread));
        body.push_str(
            ". Before the first call of one, fetch its contract with `engine::functions::info`; \
             call it without one only when your instructions give its exact payload.",
        );
    }
    body.push_str("\n</preloaded_functions>");
    body
}

/// A profile whose `extends` chain is broken is served with its own body
/// only, plus the directory's D415 explanation. Running it would silently
/// drop the identity it was written to build on, so it is refused as the
/// caller's error — the message names the fix.
fn check_resolvable(wire: &AgentGetWire) -> Result<(), HarnessError> {
    match wire
        .inheritance_error
        .as_deref()
        .map(str::trim)
        .filter(|message| !message.is_empty())
    {
        Some(message) => Err(HarnessError::InvalidRequest(format!(
            "agent profile resolution failed: {message}"
        ))),
        None => Ok(()),
    }
}

/// Narrow `functions` to the profile's enforced policy. A policy the harness
/// cannot compile refuses the profile, instead of running it deny-all in
/// silence.
fn clamp_to_profile(
    identity: &AgentIdentity,
    functions: &mut Option<FunctionPolicy>,
) -> Result<(), HarnessError> {
    let Some(ceiling) = identity.functions_policy.as_ref() else {
        return Ok(());
    };
    if !crate::policy::compiles(ceiling) {
        return Err(HarnessError::InvalidRequest(format!(
            "agent profile `{}` has a `functions_policy` with a glob the harness cannot \
             compile (allow {:?}, deny {:?}); fix the profile's frontmatter",
            identity.id, ceiling.allow, ceiling.deny
        )));
    }
    crate::policy::clamp_to(functions, ceiling);
    Ok(())
}

/// D41x is the directory's agent-profile error family (D410 not found, D414
/// write conflicts) — the caller named a bad profile, not a broken
/// dependency.
fn classify_fetch_error(message: &str) -> HarnessError {
    if message.contains("D41") {
        HarnessError::InvalidRequest(format!("agent profile resolution failed: {message}"))
    } else {
        HarnessError::Dependency(format!("{AGENTS_GET_ID}: {message}"))
    }
}

fn normalize(id: &str, wire: AgentGetWire) -> ResolvedAgent {
    let name = if wire.name.trim().is_empty() {
        id.to_string()
    } else {
        wire.name.trim().to_string()
    };
    let icon = wire
        .icon
        .and_then(|token| serde_json::from_value::<SubagentIcon>(Value::String(token)).ok());
    let color = wire
        .color
        .and_then(|token| serde_json::from_value::<SubagentColor>(Value::String(token)).ok());
    ResolvedAgent {
        identity: AgentIdentity {
            id: id.to_string(),
            name: Some(name.clone()),
            icon: icon.and_then(|value| {
                serde_json::to_value(value)
                    .ok()?
                    .as_str()
                    .map(str::to_string)
            }),
            color: color.and_then(|value| {
                serde_json::to_value(value)
                    .ok()?
                    .as_str()
                    .map(str::to_string)
            }),
            functions_policy: wire.functions_policy.map(|p| FunctionPolicy {
                allow: p.allow.unwrap_or_else(|| vec!["*".into()]),
                deny: p.deny,
                expose: Default::default(),
                ..Default::default()
            }),
        },
        prompt: wire.system_prompt,
        skills: wire
            .skills
            .into_iter()
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty())
            .collect(),
        functions: wire
            .functions
            .into_iter()
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty())
            .collect(),
        model: wire.model,
        reasoning_effort: wire.reasoning_effort,
        skills_index: wire.skills_index.unwrap_or(true),
        name,
        icon,
        color,
        contract_digests: BTreeMap::new(),
        contracts_unread: Vec::new(),
    }
}

impl ResolvedAgent {
    /// Split the Console catalog key (`provider::model`) when present. Plain
    /// router model ids remain valid and leave provider routing automatic.
    pub fn model_and_provider(&self) -> Option<(String, Option<String>)> {
        let model = self.model.as_deref()?.trim();
        let split = model
            .split_once("::")
            .filter(|(provider, id)| !provider.is_empty() && !id.is_empty());
        Some(match split {
            Some((provider, id)) => (id.to_string(), Some(provider.to_string())),
            None => (model.to_string(), None),
        })
    }

    /// Apply the profile's effort as both the compatibility enum (when it is
    /// one of the Harness levels) and the exact provider-native option. The
    /// latter preserves catalog additions such as `ultra` without a Harness
    /// enum release. Callers skip it when the call named its own level.
    pub fn apply_reasoning(
        &self,
        provider: Option<&str>,
        thinking_level: &mut Option<ThinkingLevel>,
        provider_options: &mut Option<BTreeMap<String, Value>>,
    ) {
        let Some(effort) = self
            .reasoning_effort
            .as_deref()
            .map(str::trim)
            .filter(|effort| !effort.is_empty() && *effort != "default")
        else {
            return;
        };
        *thinking_level = serde_json::from_value(Value::String(effort.to_lowercase())).ok();
        let Some(provider) = provider else {
            return;
        };
        let options = provider_options.get_or_insert_with(BTreeMap::new);
        let provider_value = options
            .entry(provider.to_string())
            .or_insert_with(|| json!({}));
        if !provider_value.is_object() {
            *provider_value = json!({});
        }
        provider_value
            .as_object_mut()
            .expect("provider options normalized to an object")
            .insert("reasoning_effort".into(), Value::String(effort.to_string()));
    }

    /// Frozen session-manager metadata consumed by Console and other clients.
    pub fn session_metadata(&self) -> Value {
        let mut value =
            serde_json::to_value(&self.identity).expect("agent identity always serializes");
        let object = value
            .as_object_mut()
            .expect("agent identity serializes as an object");
        if let Some(model) = &self.model {
            object.insert("model".into(), Value::String(model.clone()));
        }
        if let Some(reasoning_effort) = &self.reasoning_effort {
            object.insert(
                "reasoning_effort".into(),
                Value::String(reasoning_effort.clone()),
            );
        }
        for (key, ids) in [("skills", &self.skills), ("functions", &self.functions)] {
            if !ids.is_empty() {
                object.insert(
                    key.into(),
                    Value::Array(ids.iter().map(|id| Value::String(id.clone())).collect()),
                );
            }
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(json: serde_json::Value) -> AgentGetWire {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn not_found_maps_to_invalid_request_and_keeps_the_directory_hint() {
        let err = classify_fetch_error(
            "handler error: D410 not_found: agent profile \"nope\" does not exist. Did you mean: coder. \
             Next: call directory::agents::list to browse agent profile ids.",
        );
        assert_eq!(err.code(), "harness/invalid_request");
        assert!(err.to_string().contains("directory::agents::list"));

        let err = classify_fetch_error(
            "handler error: D415 invalid_input: agent profile \"lead\" extends unknown agent \
             profile \"nope\". Next: call directory::agents::list to browse agent profile ids.",
        );
        assert_eq!(err.code(), "harness/invalid_request");

        let err = classify_fetch_error("dispatch timed out");
        assert_eq!(err.code(), "harness/dependency");
        assert!(err.to_string().contains(AGENTS_GET_ID));
    }

    /// The directory serves a broken chain fail-soft (own body + D415) so its
    /// editor can open the profile; the harness must not run that half
    /// identity.
    #[test]
    fn broken_inheritance_chain_is_refused_as_invalid_request() {
        let broken = wire(serde_json::json!({
            "name": "Lead",
            "system_prompt": "Own body only.",
            "inheritance_error": "D415 invalid_input: agent profile \"lead\" extends unknown agent profile \"nope\".",
        }));
        let err = check_resolvable(&broken).unwrap_err();
        assert_eq!(err.code(), "harness/invalid_request");
        assert!(err.to_string().contains("extends unknown agent profile"));

        let fine = wire(serde_json::json!({ "name": "Lead", "system_prompt": "Body." }));
        assert!(check_resolvable(&fine).is_ok());
        let blank = wire(serde_json::json!({
            "name": "Lead",
            "system_prompt": "Body.",
            "inheritance_error": "  ",
        }));
        assert!(check_resolvable(&blank).is_ok());
    }

    /// The profile's `functions_policy` narrows the session's policy; a
    /// deny-only one keeps the send's allow; an older directory (no field)
    /// changes nothing; a glob the harness cannot compile refuses the profile.
    #[test]
    fn functions_policy_clamps_the_session_and_a_bad_glob_refuses_the_profile() {
        let identity = |policy: serde_json::Value| {
            let mut body = serde_json::json!({ "name": "Ro", "system_prompt": "Body." });
            if !policy.is_null() {
                body["functions_policy"] = policy;
            }
            normalize("ro-check", wire(body)).identity
        };
        let wide = || {
            Some(FunctionPolicy {
                allow: vec!["*".into()],
                ..Default::default()
            })
        };

        let mut functions = wide();
        clamp_to_profile(
            &identity(serde_json::json!({ "allow": ["state::get"], "deny": ["shell::*"] })),
            &mut functions,
        )
        .unwrap();
        let clamped = functions.unwrap();
        assert_eq!(clamped.allow, vec!["state::get"]);
        assert_eq!(clamped.deny, vec!["shell::*"]);

        let deny_only = identity(serde_json::json!({ "deny": ["shell::*"] }));
        assert_eq!(
            deny_only.functions_policy.as_ref().unwrap().allow,
            vec!["*"]
        );
        let mut functions = wide();
        clamp_to_profile(&deny_only, &mut functions).unwrap();
        assert_eq!(functions.unwrap().allow, vec!["*"]);

        let mut functions = wide();
        clamp_to_profile(&identity(serde_json::Value::Null), &mut functions).unwrap();
        assert_eq!(functions, wide());

        let err = clamp_to_profile(
            &identity(serde_json::json!({ "allow": ["peer::laptop::shell::exec"] })),
            &mut wide(),
        )
        .unwrap_err();
        assert_eq!(err.code(), "harness/invalid_request");
        assert!(err.to_string().contains("ro-check"), "{err}");
    }

    #[test]
    fn skills_index_defaults_on_and_follows_the_directory() {
        let base = serde_json::json!({ "name": "Lead", "system_prompt": "Body." });
        assert!(
            normalize("lead", wire(base.clone())).skills_index,
            "an older directory omits the key: the index stays on"
        );
        let mut off = base.clone();
        off["skills_index"] = serde_json::json!(false);
        assert!(!normalize("lead", wire(off)).skills_index);
        let mut on = base;
        on["skills_index"] = serde_json::json!(true);
        assert!(normalize("lead", wire(on)).skills_index);
    }

    #[test]
    fn normalize_keeps_the_resolved_prompt_verbatim_and_optionalizes_fields() {
        let agent = normalize(
            "tech-leader",
            wire(serde_json::json!({
                "name": "Tech Leader",
                "system_prompt": "Delegate everything.",
                "skills": [],
                "model": "openai-codex::codex/gpt-5.4",
                "reasoning_effort": "ultra",
                "icon": "agent",
                "color": "purple",
            })),
        );
        assert_eq!(
            agent.prompt, "Delegate everything.",
            "the directory's resolved prompt is the identity — no prefix"
        );
        assert!(
            agent.skills.is_empty(),
            "no skills declared, none preloaded"
        );
        assert_eq!(agent.identity.id, "tech-leader");
        assert_eq!(agent.identity.name.as_deref(), Some("Tech Leader"));
        assert_eq!(agent.identity.icon.as_deref(), Some("agent"));
        assert_eq!(agent.identity.color.as_deref(), Some("purple"));
        assert_eq!(agent.icon, Some(SubagentIcon::Agent));
        assert_eq!(agent.color, Some(SubagentColor::Purple));
        assert_eq!(
            agent.model_and_provider(),
            Some(("codex/gpt-5.4".into(), Some("openai-codex".into())))
        );
        assert_eq!(agent.reasoning_effort.as_deref(), Some("ultra"));
        assert_eq!(
            agent.session_metadata(),
            serde_json::json!({
                "id": "tech-leader",
                "name": "Tech Leader",
                "icon": "agent",
                "color": "purple",
                "model": "openai-codex::codex/gpt-5.4",
                "reasoning_effort": "ultra",
            })
        );

        let mut thinking = Some(ThinkingLevel::Low);
        let mut provider_options = None;
        agent.apply_reasoning(Some("openai-codex"), &mut thinking, &mut provider_options);
        assert_eq!(thinking, None, "native-only effort has no enum fallback");
        assert_eq!(
            provider_options.unwrap()["openai-codex"],
            serde_json::json!({ "reasoning_effort": "ultra" })
        );
    }

    #[test]
    fn normalize_survives_blank_name_and_unknown_icon() {
        let agent = normalize(
            "coder",
            wire(serde_json::json!({
                "name": "  ",
                "system_prompt": "Write code.",
                "skills": ["review"],
                "icon": "magnifier",
                "color": "ultraviolet",
            })),
        );
        assert_eq!(
            agent.name, "coder",
            "blank display name falls back to the id"
        );
        assert_eq!(agent.prompt, "Write code.");
        assert_eq!(agent.identity.name.as_deref(), Some("coder"));
        assert_eq!(agent.skills, vec!["review"]);
        assert_eq!(agent.icon, None, "unknown token degrades, never errors");
        assert_eq!(
            agent.color,
            Some(SubagentColor::Neutral),
            "unknown color degrades to neutral, never errors"
        );
    }

    #[test]
    fn normalize_carries_preloaded_function_ids_into_metadata() {
        let agent = normalize(
            "engineer",
            wire(serde_json::json!({
                "name": "Engineer",
                "system_prompt": "Write code.",
                "functions": ["coder::tree", " coder::search ", ""],
                "skills": [" review ", "", "deploy"],
            })),
        );
        assert_eq!(agent.functions, vec!["coder::tree", "coder::search"]);
        assert_eq!(agent.skills, vec!["review", "deploy"]);
        assert_eq!(
            agent.session_metadata()["functions"],
            serde_json::json!(["coder::tree", "coder::search"])
        );
        assert_eq!(
            agent.session_metadata()["skills"],
            serde_json::json!(["review", "deploy"])
        );
        // Absent on the wire (older directory) → empty, and no metadata key.
        let plain = normalize(
            "plain",
            wire(serde_json::json!({ "name": "Plain", "system_prompt": "Hi." })),
        );
        assert!(plain.functions.is_empty());
        assert!(plain.session_metadata().get("functions").is_none());
        assert!(plain.session_metadata().get("skills").is_none());
    }

    #[test]
    fn skill_get_response_yields_the_declared_skill_only() {
        let served = serde_json::json!({
            "id": "harness/alpha",
            "title": "Alpha",
            "body": "\n# Alpha\n\nGreet first.\n\n",
            "path": "/skills/harness/alpha.md"
        });
        let skill = skill_in_get_response("harness/alpha", &served).unwrap();
        assert_eq!(skill.id, "harness/alpha");
        assert_eq!(
            skill.body, "# Alpha\n\nGreet first.",
            "trimmed, frontmatter-free body"
        );
        // The declared spelling is kept even when the directory canonicalizes it.
        let canonical = skill_in_get_response("iii://harness/alpha.md", &served).unwrap();
        assert_eq!(canonical.id, "iii://harness/alpha.md");
        // A miss-recovery answer (another id's body) is not the declared skill.
        let overview = serde_json::json!({ "id": "iii/index", "body": "Engine overview." });
        assert!(skill_in_get_response("harness/gone", &overview).is_none());
        // A blank body preloads nothing.
        let blank = serde_json::json!({ "id": "harness/empty", "body": "  \n" });
        assert!(skill_in_get_response("harness/empty", &blank).is_none());
        assert!(skill_in_get_response("harness/alpha", &serde_json::json!({})).is_none());
    }

    /// The directory serves a folder's `index.md` under the folder's id, so a
    /// profile declaring `<folder>/index` gets `<folder>` back. That is the
    /// declared skill, not a miss recovery (MOT-5344).
    #[test]
    fn skill_get_response_accepts_the_folder_id_for_an_index_skill() {
        let served = serde_json::json!({ "id": "harness/iii-node", "body": "# iii-node" });
        let skill = skill_in_get_response("harness/iii-node/index", &served).unwrap();
        assert_eq!(skill.id, "harness/iii-node/index");
        assert!(skill_in_get_response("iii://harness/iii-node/index.md", &served).is_some());
        // Only that one alias: another folder, or the parent, is still a miss.
        assert!(skill_in_get_response("harness/other/index", &served).is_none());
        let parent = serde_json::json!({ "id": "harness", "body": "# harness" });
        assert!(skill_in_get_response("harness/iii-node/index", &parent).is_none());
    }

    #[test]
    fn preloaded_skills_block_lists_bodies_in_order_and_names_the_unavailable() {
        let skills = vec![
            PreloadedSkill {
                id: "harness/alpha".into(),
                body: "# Alpha\n\nGreet first.".into(),
            },
            PreloadedSkill {
                id: "harness/beta".into(),
                body: "Checksum last.".into(),
            },
        ];
        let block = render_preloaded_skills(&skills, &["harness/missing".to_string()], &[], true);
        assert!(block.starts_with("<preloaded_skills>\n"));
        assert!(block.ends_with("\n</preloaded_skills>"));
        assert!(block.contains("already in context"));
        assert!(block.contains("do not call `directory::skills::get` for these ids"));
        let alpha = block
            .find("<skill id=\"harness/alpha\">")
            .expect("first skill");
        let beta = block
            .find("<skill id=\"harness/beta\">")
            .expect("second skill");
        assert!(alpha < beta, "declaration order is kept");
        assert!(block.contains(
            "<skill id=\"harness/alpha\">\n# Alpha\n\nGreet first.\n</skill>\n\n<skill id=\"harness/beta\">\nChecksum last.\n</skill>"
        ));
        assert!(
            block.contains("NOT available right now — do not look for them: `harness/missing`.")
        );

        // Nothing unavailable → no such paragraph; the block still explains itself.
        let clean = render_preloaded_skills(&skills, &[], &[], true);
        assert!(!clean.contains("NOT available"));
        assert_eq!(clean.matches("</skill>").count(), 2);
        assert!(clean.contains("Every other skill still goes through the skills index"));

        // A profile with `skills_index: false` has no index to point at.
        let alone = render_preloaded_skills(&skills, &[], &[], false);
        assert!(!alone.contains("skills index"), "got: {alone}");
        assert!(alone.contains("do not call `directory::skills::get` for these ids"));
        assert_eq!(alone.matches("</skill>").count(), 2);
    }

    /// Prevents: a profile that brings the text of a skill its project has
    /// switched off, or one that leaves the agent looking for it.
    #[tokio::test]
    async fn a_profile_names_a_skill_that_is_off_in_place_of_its_text() {
        // Nothing answers here: a skill that is off is not even asked for.
        let deps = crate::functions::observe::tests::disconnected_deps();
        let off = serde_json::from_value(json!({
            "skills": [{ "name": "review", "by": "project" }]
        }))
        .unwrap();
        let policy = crate::tool_switches::policy_with(&deps, None, Some(&off)).await;
        let wire = json!({ "id": "reviewer", "name": "Reviewer", "description": "",
            "system_prompt": "You review.", "skills": ["kits/Review"] });
        let mut agent = normalize("reviewer", serde_json::from_value(wire).unwrap());
        attach_preloaded_skills(&deps, &mut agent, &policy, &["kits/Review".to_string()]).await;
        assert!(
            agent.prompt.contains(
                "Declared by the profile, but not loaded: `kits/Review`. A person had switched \
                 it off when this conversation began"
            ),
            "{}",
            agent.prompt
        );
        assert!(!agent.prompt.contains("NOT available"), "{}", agent.prompt);
    }

    #[test]
    fn info_batch_yields_contracts_and_skips_not_found_markers() {
        let response = serde_json::json!({ "functions": [
            {
                "function_id": "coder::tree",
                "description": "Show a  directory\n tree.",
                "request_schema": {
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "title": "TreeRequest",
                    "type": "object",
                    "properties": { "path": { "type": "string", "default": "." } }
                },
                "response_schema": { "type": "object" },
                "worker_name": "coder"
            },
            { "function_id": "nope::missing", "error": "not_found" },
            { "function_id": "bare", "description": "No schema." }
        ]});
        let contracts = contracts_in_info_batch(&response);
        assert_eq!(contracts.len(), 2, "the marker is not a contract");
        assert_eq!(contracts[0].function_id, "coder::tree");
        assert_eq!(
            contracts[0].description.as_deref(),
            Some("Show a directory tree."),
            "whitespace collapsed"
        );
        let schema = contracts[0].request_schema.as_ref().unwrap();
        assert!(schema.get("$schema").is_none(), "boilerplate stripped");
        assert!(schema.get("title").is_none());
        assert_eq!(schema["properties"]["path"]["type"], "string");
        assert_eq!(
            schema["properties"]["path"]["default"], ".",
            "real defaults survive"
        );
        assert_eq!(contracts[1].function_id, "bare");
        assert!(contracts[1].request_schema.is_none());
        assert!(contracts_in_info_batch(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn preloaded_functions_block_lists_contracts_in_order_and_names_the_unavailable() {
        let contracts = vec![
            PreloadedContract::new(
                "coder::tree",
                Some("Show a directory tree."),
                Some(
                    serde_json::json!({ "type": "object", "properties": { "path": { "type": "string" } } }),
                ),
            ),
            PreloadedContract::new("bare", None, None),
        ];
        let block = render_preloaded_functions(
            &contracts,
            &["gone::away".to_string()],
            &["slow::a".to_string(), "slow::b".to_string()],
            "this agent profile",
        );
        assert!(block.starts_with(
            "<preloaded_functions>\nThese functions are preloaded for this agent profile: "
        ));
        assert!(block.ends_with("\n</preloaded_functions>"));
        assert!(block.contains("pre-verified"));
        assert!(block.contains("through `agent_call`"));
        let tree = block.find("### `coder::tree`").expect("first contract");
        let bare = block.find("### `bare`").expect("second contract");
        assert!(tree < bare, "declaration order is kept");
        assert!(block.contains(
            "### `coder::tree`\nShow a directory tree.\nrequest_schema: {\"properties\":{\"path\":{\"type\":\"string\"}},\"type\":\"object\"}"
        ));
        assert!(block.contains("### `bare`\nrequest_schema: (none published"));
        assert!(block.contains("NOT available in this session — do not call: `gone::away`."));
        // Ids whose lookup failed get their own sentence, after the unavailable.
        let unread = block
            .find(
                "\n\nDeclared by the profile, but their contracts could not be read when this \
                 session started (the lookup failed, which says nothing about the functions): \
                 `slow::a`, `slow::b`. Before the first call of one, fetch its contract with \
                 `engine::functions::info`; call it without one only when your instructions give \
                 its exact payload.\n</preloaded_functions>",
            )
            .expect("the unread sentence ends the block");
        assert!(block.find("NOT available").unwrap() < unread);

        // Nothing unavailable or unread → no such paragraph.
        let clean = render_preloaded_functions(&contracts, &[], &[], "this sub-agent task");
        assert!(!clean.contains("NOT available"));
        assert!(!clean.contains("could not be read"));
        assert!(clean.contains("preloaded for this sub-agent task: the contracts below"));

        // The block follows the identity after one blank line, or stands
        // alone for a prompt-less profile.
        assert_eq!(append_block("You lead.\n\n", "<b/>"), "You lead.\n\n<b/>");
        assert_eq!(append_block("", "<b/>"), "<b/>");

        // The frozen digest is the rendered contract's identity: the same
        // inputs through the live-descriptor path give the same digest, a
        // schema edit a different one.
        let same = contract_digest(
            "coder::tree",
            Some("Show a directory tree."),
            Some(
                serde_json::json!({ "type": "object", "properties": { "path": { "type": "string" } } }),
            ),
        );
        assert_eq!(same, digest_of(&contracts[0]));
        assert!(same.starts_with("sha256:"));
        assert_ne!(
            same,
            contract_digest(
                "coder::tree",
                Some("Show a directory tree."),
                Some(serde_json::json!({ "type": "object" })),
            )
        );
    }

    #[tokio::test]
    async fn effective_preload_matrix_uses_virtual_contracts_and_final_policy_without_rpc() {
        use crate::{
            policy::CompiledPolicy,
            types::turn::{ExposeMode, FunctionPolicy},
        };
        let deps = crate::functions::observe::tests::disconnected_deps();
        let ids: Vec<String> = ["harness::observe", "harness::unobserve"]
            .into_iter()
            .map(str::to_string)
            .collect();
        for expose in [ExposeMode::Native, ExposeMode::AgentCall] {
            for policy in [
                None,
                Some(FunctionPolicy {
                    allow: vec!["*".into()],
                    deny: vec![],
                    expose,
                    ..Default::default()
                }),
                Some(FunctionPolicy {
                    allow: vec!["*".into()],
                    deny: vec!["harness::observe".into()],
                    expose,
                    ..Default::default()
                }),
                Some(FunctionPolicy {
                    allow: vec![],
                    deny: vec![],
                    expose,
                    ..Default::default()
                }),
            ] {
                let policy = CompiledPolicy::from(policy.as_ref());
                for native in [false, true] {
                    crate::discovery::apply(
                        &deps.functions,
                        if native {
                            ids.iter()
                                .map(|id| crate::clients::FunctionDescriptor {
                                    function_id: id.clone(),
                                    namespace: "default".into(),
                                    description: Some("native".into()),
                                    parameters: Some(
                                        json!({"type":"object", "required":["function_id"]}),
                                    ),
                                })
                                .collect()
                        } else {
                            vec![]
                        },
                    )
                    .await;
                    let (contracts, unavailable, digests) = tokio::time::timeout(
                        std::time::Duration::from_millis(100),
                        preload_contracts(&deps, &ids, &policy),
                    )
                    .await
                    .expect("virtual/denied contracts must not call the engine");
                    for id in &ids {
                        let actual = contracts.iter().find(|c| &c.function_id == id);
                        assert_eq!(actual.is_some(), policy.allows(id), "{id}");
                        assert_eq!(unavailable.contains(id), !policy.allows(id));
                        assert_eq!(digests[id].is_some(), policy.allows(id));
                        if let Some(actual) = actual {
                            let (description, schema) =
                                crate::functions::observe::control_contract(id).unwrap();
                            assert_eq!(
                                *actual,
                                PreloadedContract::new(id, Some(description), Some(schema))
                            );
                            assert_eq!(digests[id].as_ref().unwrap(), &digest_of(actual));
                        }
                    }
                    let empty = crate::discovery::snapshot_of(vec![]);
                    assert!(
                        super::effective_contract("engine::anything", &policy, &empty).is_none()
                    );
                    assert!(
                        super::effective_contract("engine::functions::info", &policy, &empty)
                            .is_none()
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn profile_freezes_only_effectively_authorized_controls() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        let mut agent = normalize(
            "fixture",
            wire(json!({
                "name":"Fixture", "system_prompt":"Identity.",
                "functions":["harness::observe", "harness::unobserve"]
            })),
        );
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["*".into()],
                deny: vec!["harness::unobserve".into()],
                ..Default::default()
            }));
        attach_preloaded_functions(&deps, &mut agent, &policy).await;
        assert!(
            agent
                .prompt
                .starts_with("Identity.\n\n<preloaded_functions>")
        );
        assert!(agent.prompt.contains("### `harness::observe`"));
        assert!(!agent.prompt.contains("### `harness::unobserve`"));
        assert!(
            agent
                .prompt
                .contains("NOT available in this session — do not call: `harness::unobserve`")
        );
        assert_eq!(agent.contract_digests["harness::unobserve"], None);
    }

    fn d(ns: &str, id: &str) -> crate::clients::FunctionDescriptor {
        crate::clients::FunctionDescriptor {
            function_id: id.into(),
            namespace: ns.into(),
            description: Some("d".into()),
            parameters: Some(json!({ "type": "object" })),
        }
    }

    #[test]
    fn the_effective_contract_is_the_copy_a_bare_call_reaches() {
        use crate::{policy::CompiledPolicy, types::turn::FunctionPolicy};
        let own = crate::clients::engine::own_namespace();
        let all = CompiledPolicy::from(Some(&FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        }));
        let mut here = d(&own, "shell::exec");
        here.description = Some("here".into());
        let snapshot = crate::discovery::snapshot_of(vec![d("zz-a", "shell::exec"), here]);
        assert_eq!(
            effective_contract("shell::exec", &all, &snapshot)
                .unwrap()
                .description
                .as_deref(),
            Some("here")
        );
        let mut elsewhere = crate::discovery::snapshot_of(vec![d("zz-a", "shell::exec")]);
        // As in production: internal_ids holds bare ids from every namespace.
        elsewhere.internal_ids.insert("shell::exec".into());
        assert!(effective_contract("shell::exec", &all, &elsewhere).is_none());
    }

    #[test]
    fn info_batches_group_ids_by_resolved_namespace() {
        let mut ids: Vec<String> = (0..40).map(|i| format!("a::f{i}")).collect();
        ids.push("b::g".into());
        // Each id's namespace is the text before `::`, whatever the environment.
        let batches = info_batches_by(&ids, |id| id.split("::").next().unwrap().to_string());
        assert_eq!(
            batches,
            vec![
                ("a".to_string(), ids[..32].to_vec()),
                ("a".to_string(), ids[32..40].to_vec()),
                ("b".to_string(), vec!["b::g".to_string()]),
            ]
        );
    }
}
