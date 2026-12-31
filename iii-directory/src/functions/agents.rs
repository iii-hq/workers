//! Filesystem-backed agent profiles (`directory::agents::*`).
//!
//! An agent profile is a reusable identity selected for a session: a system prompt
//! (the file body), a display name, a description, an emoji logo, a skill
//! filter, and a preloaded-function list (engine function ids whose contracts
//! the harness pre-loads into the session prompt) — one direct `<agents_folder>/<id>.md` file with required
//! YAML frontmatter (see `docs/architecture/agent-profile-storage.md`).
//!
//! Profiles compose: `extends: <id>` makes a profile's resolved system
//! prompt its parent's resolved prompt followed by its own body (a blank
//! body contributes nothing), with `model` / `reasoning_effort` falling back
//! up the chain when omitted and `skills` / `functions` inheriting
//! ADDITIVELY (the union of the chain's lists, root first); display fields
//! never inherit. The chain is resolved here, on
//! every read, so the harness always receives a finished prompt. The base
//! of most chains is a bundled profile embedded in this binary — `default`
//! (the minimal directory-first identity, shown as "Default") or `iii` (the
//! harness default identity, hidden from the gallery); `iii-minimal` is a
//! hidden bundled alias that `extends: default`, kept so older chains and
//! sessions keep resolving. All are always listed, `builtin: true` until a
//! local file with the same id shadows one. Seven filesystem-backed verbs:
//!
//!   * `directory::agents::list`   — metadata-only listing, chain-resolved.
//!   * `directory::agents::get`    — one agent profile's resolved system
//!     prompt + metadata, plus `unknown_skills` (ids that resolve to nothing
//!     — warnings, never load failures) and `inheritance_error` (a chain that
//!     does not resolve — the profile still serves from its own file so it
//!     can be fixed; the harness refuses to run it).
//!   * `directory::agents::create` / `update` / `delete` — full-file
//!     writes, atomic, fanning out `directory::agents::on-change`.
//!   * `directory::agents::functions::add` / `functions::remove` — targeted
//!     edits of the profile's OWN `functions:` list that leave every other
//!     byte of the file alone (no raw round-trip needed), fanning out
//!     `on-change` as an `update`.
//!
//! Not to be confused with the read-only `agents_skills_folder` config
//! root (`~/.agents/skills`) — that is an external tool's *skills*
//! convention; agent profiles live in the dedicated `agents_folder`.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::{SharedConfig, SkillsConfig};
use crate::events;
use crate::frontmatter_list::{ListEdit, edit_string_list};
use crate::fs_source::{self, FsAgent, FsSkill};
use crate::functions::error::{
    NextAction, conflict_message, invalid_input_message, not_found_message,
};
use crate::functions::prompts::validate_name;
use crate::functions::skills::{
    RegisteredWorkersCache, SKILL_BODY_MAX_BYTES, find_fs_skill_in, resolve_visible_skills,
};
use crate::kits::lock::sha256_hex;
use crate::kits::origin::{AgentSource, OriginIndex, SourceKind};
use crate::sources::{lock_agent_writes, mark_self_write, write_file_atomic};

/// Recovery pointer attached to a `directory::agents::get` / write miss.
const AGENT_NOT_FOUND_NEXT: &[NextAction] = &[NextAction::new(
    "directory::agents::list",
    "browse agent profile ids",
)];

/// Attached when the list cannot be changed without the rest of the file.
const AGENT_EDIT_WHOLE_NEXT: &[NextAction] = &[NextAction::new(
    "directory::agents::update",
    "send the whole file, as directory::agents::get gives it with raw: true, with the list changed",
)];

/// Recovery pointer attached to a `directory::agents::functions::*` miss.
const AGENT_FUNCTIONS_NEXT: &[NextAction] = &[
    NextAction::new(
        "directory::agents::get",
        "read the profile's current preloaded functions",
    ),
    NextAction::new("directory::agents::list", "browse agent profile ids"),
];

/// Recovery pointer attached to an update of a profile that changed since
/// the caller read it.
const AGENT_CHANGED_NEXT: &[NextAction] = &[NextAction::new(
    "directory::agents::get",
    "read it again (raw: true) and put your change in what is there now",
)];

const AGENT_CREATE_CONFLICT_NEXT: &[NextAction] = &[
    NextAction::new(
        "directory::agents::update",
        "edit the existing agent profile",
    ),
    NextAction::new("directory::agents::list", "browse agent profile ids"),
];

// ---------- wire shapes ----------

#[derive(Debug, Default, Deserialize, JsonSchema)]
struct ListAgentsInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AgentEntry {
    /// Flat agent profile id (the file stem) — what `harness::send { options:
    /// { agent } }` will take.
    pub id: String,
    /// Display name from frontmatter (`name:`).
    pub name: String,
    pub description: String,
    /// Emoji logo, `null` when the agent profile has none.
    pub logo: Option<String>,
    /// Number of preloaded skills (bodies the harness pre-loads into the
    /// session prompt), resolved through `extends`; `null` = none.
    pub skill_count: Option<usize>,
    /// Number of preloaded functions (contracts the harness pre-loads into the
    /// session prompt), resolved through `extends`; `0` = none.
    pub function_count: usize,
    /// Model id for sessions using this profile, resolved through
    /// `extends`; `null` = the send decides.
    pub model: Option<String>,
    /// Provider-native reasoning effort paired with `model`, resolved
    /// through `extends`; `null` = the model/provider default.
    pub reasoning_effort: Option<String>,
    /// Harness subagent icon token for spawn display identities;
    /// `null` = caller picks.
    pub icon: Option<String>,
    /// Harness subagent color token for display identities; `null` =
    /// neutral.
    pub color: Option<String>,
    /// Parent profile id (`extends:`), as declared; `null` = none.
    pub extends: Option<String>,
    /// Hidden from the chat's new-session gallery (still selectable by id).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Example request for the chat's empty composer, from this profile's
    /// OWN frontmatter (never inherited through `extends`); omitted when
    /// absent or blank. Presentation only — never part of the prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composer_placeholder: Option<String>,
    /// Bundled with the worker, no file behind it: editing it creates the
    /// local file (which then shadows this entry); there is nothing to
    /// delete.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub builtin: bool,
    /// Set when the `extends` chain does not resolve (unknown parent, loop,
    /// too deep): the row carries the profile's own fields only, and the
    /// harness refuses to run it until the chain is fixed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inheritance_error: Option<String>,
    /// Where the file came from: an installed kit (`kits.lock`), a worker's
    /// skills bundle (its completion marker), the project itself (`local`),
    /// the user-global root (`global`) or the worker binary (`builtin`).
    /// `modified` says whether a kit's or worker's file was edited here.
    pub source: AgentSource,
    /// File mtime as RFC 3339; empty for a bundled profile.
    pub modified_at: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListAgentsOutput {
    pub agents: Vec<AgentEntry>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AgentGetInput {
    pub id: String,
    /// When true, also return the exact on-disk file (frontmatter included) as
    /// `raw`, ready for directory::agents::update.
    #[serde(default)]
    pub raw: Option<bool>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AgentGetOutput {
    pub id: String,
    pub name: String,
    pub description: String,
    pub logo: Option<String>,
    /// The RESOLVED identity: every ancestor's body root-first, then this
    /// file's body, frontmatter stripped, joined by a blank line; blank
    /// bodies are skipped, so a profile with no prompt of its own serves
    /// its parent chain unchanged and a prompt-less profile without
    /// `extends` serves `""`. A profile that has a body and no `extends`
    /// serves that body verbatim.
    pub system_prompt: String,
    /// Preloaded skills, resolved through `extends` (the union of the
    /// chain's lists, root first): skill ids whose bodies the harness
    /// pre-loads into the system prompt of every session running as this
    /// profile. Empty = none. Never a filter on the skills index.
    pub skills: Vec<String>,
    /// `skills` entries that resolve to no currently visible skill.
    /// Warnings — the agent profile still loads and the harness renders
    /// them as unavailable.
    pub unknown_skills: Vec<String>,
    /// Preloaded functions, resolved through `extends` (the nearest profile with
    /// a non-empty list): engine function ids whose contracts the harness
    /// pre-loads into the system prompt of every session running as this
    /// profile, so the model calls them without discovery or a contract
    /// lookup. Empty = none.
    pub functions: Vec<String>,
    /// `functions` entries the engine does not currently know (not registered
    /// right now, or a typo). Warnings — the profile still loads and the
    /// harness skips them; an empty list also results when the engine could
    /// not be asked.
    pub unknown_functions: Vec<String>,
    /// ENFORCED function policy (`functions_policy:`), resolved through
    /// `extends` per field (`allow` nearest-wins, `deny` the chain's union):
    /// the harness narrows every session running as this
    /// profile to it — allow intersected with the send's, deny added (deny
    /// wins). A missing `allow` keeps the send's allow-list. Omitted when no
    /// profile in the chain sets it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub functions_policy: Option<fs_source::AgentFunctionsPolicy>,
    /// Model id for sessions using this profile, resolved through `extends`;
    /// `null` = the send decides. Served verbatim — resolution against the
    /// live model catalog happens where it is used.
    pub model: Option<String>,
    /// Provider-native reasoning effort paired with `model`, resolved
    /// through `extends`; `null` = the model/provider default. Served
    /// verbatim and validated at use time.
    pub reasoning_effort: Option<String>,
    /// `false` = sessions running as this profile start without the
    /// names-only skills index (`<available_skills>`), resolved through
    /// `extends`; omitted when no profile in the chain sets it (on).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills_index: Option<bool>,
    /// Harness subagent icon token (closed set, validated at write
    /// time); `null` = caller picks.
    pub icon: Option<String>,
    /// Harness subagent color token (closed set, validated at write
    /// time); `null` = neutral.
    pub color: Option<String>,
    /// Parent profile id (`extends:`), as declared; `null` = none.
    pub extends: Option<String>,
    /// Hidden from the chat's new-session gallery (still selectable by id).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Example request for the chat's empty composer (see `list`): this
    /// profile's own value, never inherited; omitted when absent or blank.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composer_placeholder: Option<String>,
    /// The profile's own composer run settings (`options:`), never inherited
    /// through `extends`; omitted when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<fs_source::AgentOption>,
    /// Bundled with the worker, no file behind it (see `list`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub builtin: bool,
    /// Set when the `extends` chain does not resolve (unknown parent, loop,
    /// deeper than 8): `system_prompt` and the inherited fields then come
    /// from this file alone, `raw` still round-trips so the chain can be
    /// fixed, and the harness refuses to run the profile meanwhile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inheritance_error: Option<String>,
    /// FULL on-disk file content (this profile's own file, ancestors
    /// excluded). Present only when the request set `raw: true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
    /// SHA-256 (lowercase hex) of the text `raw` returns. Pass it to
    /// `directory::agents::update` as `expected_sha256` to write only over
    /// what you read.
    pub sha256: String,
    /// Where the file came from (see `list`).
    pub source: AgentSource,
    /// File mtime as RFC 3339; empty for a bundled profile.
    pub modified_at: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AgentCreateInput {
    /// New profile id, used as the file stem; lowercase ASCII, digits, `-` and
    /// `_` only, and not already taken.
    pub id: String,
    /// Full file content, frontmatter included; `name` is required, the body is
    /// the system prompt and may be empty.
    pub content: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AgentUpdateInput {
    /// Existing agent profile id, as returned by `directory::agents::list`.
    pub id: String,
    /// FULL new file content, frontmatter block included — the string
    /// `directory::agents::get { raw: true }` returns, edited.
    pub content: String,
    /// The `sha256` that `directory::agents::get` (or your last write)
    /// returned. When the profile is another by now, nothing is written and
    /// the call fails with `D417`, which carries the current sum. Omitted:
    /// whatever is there is replaced.
    #[serde(default)]
    pub expected_sha256: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AgentWriteOutput {
    pub id: String,
    /// Display name parsed from the (new) frontmatter.
    pub name: String,
    pub description: String,
    pub logo: Option<String>,
    /// Bytes written.
    pub bytes: usize,
    /// SHA-256 (lowercase hex) of the content written: the
    /// `expected_sha256` of a next update.
    pub sha256: String,
    /// File mtime after the write, RFC 3339.
    pub modified_at: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AgentFunctionsInput {
    /// Existing agent profile id, as returned by `directory::agents::list`.
    pub id: String,
    /// Engine function ids (e.g. `coder::tree`), verbatim, one per entry.
    pub functions: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AgentFunctionsOutput {
    pub id: String,
    /// The profile's OWN `functions:` list after the write (not resolved
    /// through `extends`), in file order.
    pub functions: Vec<String>,
    /// Ids this call actually added (already-present ids are not repeated).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    /// Ids this call actually removed (absent ids are ignored).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    /// True when the request changed nothing; the file was not rewritten.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchanged: bool,
    /// Bytes on disk after the call.
    pub bytes: usize,
    /// SHA-256 (lowercase hex) of the file after the call.
    pub sha256: String,
    /// File mtime after the call, RFC 3339.
    pub modified_at: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AgentDeleteInput {
    /// Existing agent profile id, as returned by `directory::agents::list`.
    pub id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AgentDeleteOutput {
    pub id: String,
}

// ---------- registration ----------

pub fn register(
    iii: &Arc<IIIClient>,
    cfg: &SharedConfig,
    sources: &super::ChangeSources,
    cache: &Arc<RegisteredWorkersCache>,
) {
    register_list(iii, cfg);
    register_get(iii, cfg, cache);
    register_create(iii, cfg, sources.agents);
    register_update(iii, cfg, sources.agents);
    register_delete(iii, cfg, sources.agents);
    register_functions_add(iii, cfg, sources.agents);
    register_functions_remove(iii, cfg, sources.agents);
}

fn register_list(iii: &Arc<IIIClient>, cfg: &SharedConfig) {
    let cfg_inner = cfg.clone();
    iii.register_function(
        "directory::agents::list",
        RegisterFunction::new_async(move |_input: ListAgentsInput| {
            let cfg = cfg_inner.load_full();
            async move { Ok::<_, Error>(list_agents(&cfg)) }
        })
        .description(
            "List agent profiles (id, name, description, logo, icon, color, model, \
             reasoning_effort, skill_count, function_count, extends, hidden, composer_placeholder, \
             source, modified_at) from the agents folder plus the bundled ones (`builtin: true`). \
             `source` says where each file came from: kit, worker, local, global or builtin. \
             Inherited fields resolve through `extends` (composer_placeholder never inherits); skill_count null means no preloaded skills, \
             function_count counts the preloaded functions (contracts injected into new sessions).",
        ),
    );
}

fn register_get(iii: &Arc<IIIClient>, cfg: &SharedConfig, cache: &Arc<RegisteredWorkersCache>) {
    let cfg_inner = cfg.clone();
    let iii_inner = iii.clone();
    let cache_inner = cache.clone();
    iii.register_function(
        "directory::agents::get",
        RegisterFunction::new_async(move |req: AgentGetInput| {
            let cfg = cfg_inner.load_full();
            let iii = iii_inner.clone();
            let cache = cache_inner.clone();
            async move {
                let visible = resolve_visible_skills(&cfg, &cache, &iii, false).await;
                let mut out = get_agent(&cfg, req, &visible).map_err(Error::Handler)?;
                out.unknown_functions = probe_unknown_functions(&iii, &out.functions).await;
                Ok::<_, Error>(out)
            }
        })
        .description(
            "Fetch one agent profile by id: the system prompt resolved through its \
             `extends` chain, display fields, preloaded `skills` (skill ids whose bodies \
             the harness pre-loads into the session prompt) plus `unknown_skills`, preloaded `functions` (engine \
             function ids the harness pre-loads into the session prompt) plus \
             `unknown_functions`, `functions_policy` (the enforced allow/deny ceiling the \
             harness narrows sessions to), model, reasoning_effort, `skills_index` (false = sessions \
             start without the skills index), the profile's own `options` (composer run \
             settings: key, label, choices; never inherited, omitted when none), and `inheritance_error` when \
             the chain does not resolve. Pass raw: true for the exact on-disk file to \
             edit with directory::agents::update, and pass its `sha256` back there as \
             expected_sha256.",
        ),
    );
}

fn register_create(iii: &Arc<IIIClient>, cfg: &SharedConfig, source: events::ChangeSource) {
    let cfg_inner = cfg.clone();
    let iii_inner = iii.clone();
    iii.register_function(
        "directory::agents::create",
        RegisterFunction::new_async(move |req: AgentCreateInput| {
            let cfg = cfg_inner.load_full();
            let iii = iii_inner.clone();
            async move {
                let out = create_agent(&cfg, &req).map_err(Error::Handler)?;
                events::emit(&iii, source, json!({ "op": "create", "name": out.id }))
                    .await;
                Ok::<_, Error>(out)
            }
        })
        .description(
            "Create a new agent profile at <agents_folder>/<id>.md from full-file \
             markdown (frontmatter with a non-empty `name`, emoji-only `logo`, optional \
             `skills:` preloads, `skills_index: false` to start sessions without the skills \
             index, `functions:` list of engine function ids to pre-load into sessions, and \
             `functions_policy: {allow, deny}` to limit what sessions may call; the body is the system prompt and may be empty). Rejects ids \
             or paths that already exist; a bundled id is shadowed.",
        )
        .metadata(json!({"tool": {"label": "Create agent profile"}})),
    );
}

fn register_update(iii: &Arc<IIIClient>, cfg: &SharedConfig, source: events::ChangeSource) {
    let cfg_inner = cfg.clone();
    let iii_inner = iii.clone();
    iii.register_function(
        "directory::agents::update",
        RegisterFunction::new_async(move |req: AgentUpdateInput| {
            let cfg = cfg_inner.load_full();
            let iii = iii_inner.clone();
            async move {
                let out = update_agent(&cfg, &req).map_err(Error::Handler)?;
                events::emit(&iii, source, json!({ "op": "update", "name": out.id }))
                    .await;
                Ok::<_, Error>(out)
            }
        })
        .description(
            "Overwrite one existing agent profile with full-file markdown \
             (frontmatter with a non-empty `name`, emoji-only `logo`, optional `skills:` \
             and `functions:` lists, `functions_policy` and `skills_index`; the body is the system prompt and may be empty). \
             With expected_sha256 (the `sha256` of the get you edited) nothing is written when \
             the profile changed since (D417). \
             Updating a bundled profile creates a local file that shadows it. To change \
             only the preloaded functions, prefer directory::agents::functions::add / remove.",
        )
        .metadata(json!({"tool": {"label": "Update agent profile"}})),
    );
}

fn register_delete(iii: &Arc<IIIClient>, cfg: &SharedConfig, source: events::ChangeSource) {
    let cfg_inner = cfg.clone();
    let iii_inner = iii.clone();
    iii.register_function(
        "directory::agents::delete",
        RegisterFunction::new_async(move |req: AgentDeleteInput| {
            let cfg = cfg_inner.load_full();
            let iii = iii_inner.clone();
            async move {
                let out = delete_agent(&cfg, &req).map_err(Error::Handler)?;
                events::emit(&iii, source, json!({ "op": "delete", "name": out.id })).await;
                Ok::<_, Error>(out)
            }
        })
        .description(
            "Delete one existing agent profile's markdown file by id. Deleting the \
             local shadow of a bundled profile falls back to the bundled copy; \
             profiles that extend it stop resolving until fixed.",
        )
        .metadata(json!({"tool": {"label": "Delete agent profile"}})),
    );
}

fn register_functions_add(iii: &Arc<IIIClient>, cfg: &SharedConfig, source: events::ChangeSource) {
    let cfg_inner = cfg.clone();
    let iii_inner = iii.clone();
    iii.register_function(
        "directory::agents::functions::add",
        RegisterFunction::new_async(move |req: AgentFunctionsInput| {
            let cfg = cfg_inner.load_full();
            let iii = iii_inner.clone();
            async move {
                let out = add_agent_functions(&cfg, &req).map_err(Error::Handler)?;
                if !out.unchanged {
                    events::emit(&iii, source, json!({ "op": "update", "name": out.id })).await;
                }
                Ok::<_, Error>(out)
            }
        })
        .description(
            "Add preloaded functions to one existing agent profile: appends the given engine \
             function ids (e.g. `coder::tree`) to the profile's own `functions:` list — \
             the contracts the harness pre-loads into the system prompt of every new \
             session running as this profile. Ids already present are kept once; the \
             rest of the file is untouched. Editing a bundled profile creates the local \
             file that shadows it.",
        )
        .metadata(json!({"tool": {"label": "Add agent profile functions"}})),
    );
}

fn register_functions_remove(
    iii: &Arc<IIIClient>,
    cfg: &SharedConfig,
    source: events::ChangeSource,
) {
    let cfg_inner = cfg.clone();
    let iii_inner = iii.clone();
    iii.register_function(
        "directory::agents::functions::remove",
        RegisterFunction::new_async(move |req: AgentFunctionsInput| {
            let cfg = cfg_inner.load_full();
            let iii = iii_inner.clone();
            async move {
                let out = remove_agent_functions(&cfg, &req).map_err(Error::Handler)?;
                if !out.unchanged {
                    events::emit(&iii, source, json!({ "op": "update", "name": out.id })).await;
                }
                Ok::<_, Error>(out)
            }
        })
        .description(
            "Remove preloaded functions from one existing agent profile: drops the given \
             engine function ids from the profile's own `functions:` list (ids not \
             present are ignored); the rest of the file is untouched. Only the \
             profile's OWN list is edited; ids inherited through `extends` stay (the \
             resolved list is the union of the chain) and are removed on the parent.",
        )
        .metadata(json!({"tool": {"label": "Remove agent profile functions"}})),
    );
}

/// `directory::agents::get` reports the `functions` entries the engine does
/// not know right now, the way `unknown_skills` reports filter entries that
/// match no skill. Best effort: a registry call that fails marks nothing
/// unknown — the field is a warning, and a transient engine hiccup must not
/// read as "every function is missing".
async fn probe_unknown_functions(iii: &IIIClient, functions: &[String]) -> Vec<String> {
    /// The engine's `function_ids` batch cap.
    const INFO_BATCH_MAX: usize = 32;
    const INFO_TIMEOUT_MS: u64 = 5_000;
    let mut unknown = Vec::new();
    for chunk in functions.chunks(INFO_BATCH_MAX) {
        let response = iii
            .call(iii_sdk::CallRequest {
                function_id: "engine::functions::info".into(),
                payload: json!({ "function_ids": chunk }),
                action: None,
                timeout_ms: Some(INFO_TIMEOUT_MS),
            })
            .await;
        let Ok(response) = response else {
            tracing::warn!("engine::functions::info failed; unknown_functions left empty");
            return Vec::new();
        };
        unknown.extend(unknown_ids_in_info_batch(&response, chunk));
    }
    unknown
}

/// The ids of one `engine::functions::info { function_ids }` batch the engine
/// answered with a not-found marker (`{ function_id, error: "not_found" }`)
/// or did not answer at all, in request order.
fn unknown_ids_in_info_batch(response: &serde_json::Value, requested: &[String]) -> Vec<String> {
    let Some(items) = response.get("functions").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let known: std::collections::HashSet<&str> = items
        .iter()
        .filter(|item| item.get("error").is_none())
        .filter_map(|item| item.get("function_id").and_then(|v| v.as_str()))
        .collect();
    requested
        .iter()
        .filter(|id| !known.contains(id.as_str()))
        .cloned()
        .collect()
}

// ---------- core helpers (engine-free, reusable in tests) ----------

/// Max `extends` hops. Enough for any sane hierarchy; small enough that a
/// runaway chain is an error instead of a slow read.
const MAX_EXTENDS_DEPTH: usize = 8;

/// Filesystem-only scan (both roots). The write verbs resolve FILES through
/// this; everything served goes through [`catalog`].
fn scan_profiles(cfg: &SkillsConfig) -> Vec<FsAgent> {
    fs_source::scan_agents_merged(&cfg.resolved_agents_roots()).0
}

/// The merged view every read serves: the scanned roots plus each bundled
/// profile no root shadows (`builtin: true`), sorted by id — the contract
/// the bundled system prompts already follow.
fn catalog(cfg: &SkillsConfig) -> Vec<FsAgent> {
    let mut agents = scan_profiles(cfg);
    for bundled in crate::bundled::bundled_agents() {
        if !agents.iter().any(|a| a.name == bundled.name) {
            agents.push(bundled);
        }
    }
    agents.sort_by(|a, b| a.name.cmp(&b.name));
    agents
}

// Unlike the skills roots (`.agents/skills` is owned by external agent
// tooling and stays read-only), `~/.iii/agents` is iii's own directory:
// update and delete resolve to whichever root holds the profile and write it
// IN PLACE. Only create is anchored — it always writes `agents_folder`, and
// never materializes the global root. A bundled profile has no file until an
// update copy-on-writes the local shadow into `agents_folder`.

/// D415: `child`'s `extends` chain does not resolve. Carried by `list`/`get`
/// as `inheritance_error`; the harness refuses to run the profile on it.
fn inheritance_error(child: &str, problem: &str) -> String {
    invalid_input_message(
        "D415",
        &format!("agent profile {child:?} {problem}"),
        AGENT_NOT_FOUND_NEXT,
    )
}

/// The `extends` chain for `child`, nearest first: `[child, parent, …]`.
/// A chain that does not resolve — unknown parent, loop, more than
/// [`MAX_EXTENDS_DEPTH`] hops — yields `([child], Some(D415))`: the profile
/// still serves from its own file (the editor must be able to open it to
/// fix the chain), the error rides along, and the harness refuses to run it.
fn resolve_chain<'a>(
    catalog: &'a [FsAgent],
    child: &'a FsAgent,
) -> (Vec<&'a FsAgent>, Option<String>) {
    let mut chain = vec![child];
    while let Some(parent_id) = chain.last().and_then(|a| a.extends.as_deref()) {
        let trail = chain
            .iter()
            .map(|a| a.name.as_str())
            .chain([parent_id])
            .collect::<Vec<_>>()
            .join(" → ");
        let problem = if chain.iter().any(|a| a.name == parent_id) {
            format!("has an extends loop: {trail}.")
        } else if chain.len() > MAX_EXTENDS_DEPTH {
            format!("extends chain is deeper than {MAX_EXTENDS_DEPTH} levels: {trail}.")
        } else if let Some(parent) = catalog.iter().find(|a| a.name == parent_id) {
            chain.push(parent);
            continue;
        } else {
            format!("extends unknown agent profile {parent_id:?}.")
        };
        return (vec![child], Some(inheritance_error(&child.name, &problem)));
    }
    (chain, None)
}

/// What a profile inherits through its `extends` chain. `model`,
/// `reasoning_effort` and `skills_index` are single values: the nearest chain
/// member that sets one wins. `functions_policy` resolves per field: `allow`
/// from the nearest member that sets it, `deny` the chain's union (root first),
/// so a deny-only child keeps its parent's allow-list and cannot drop a parent's
/// deny. `skills` and `functions` are lists and inherit ADDITIVELY: the
/// resolved list is the union of every list along the chain, root first and
/// first occurrence kept, so a child extends what its parents allow / preload
/// instead of replacing it — an empty list means "adds nothing here", never
/// "no skills" / "no functions". A chain where every list is empty resolves
/// to empty.
struct Inherited {
    skills: Vec<String>,
    functions: Vec<String>,
    model: Option<String>,
    reasoning_effort: Option<String>,
    skills_index: Option<bool>,
    functions_policy: Option<fs_source::AgentFunctionsPolicy>,
}

fn inherit(chain: &[&FsAgent]) -> Inherited {
    let policies: Vec<_> = chain
        .iter()
        .filter_map(|a| a.functions_policy.as_ref())
        .collect();
    Inherited {
        skills: union_root_first(chain.iter().rev().map(|a| a.skills.as_slice())),
        functions: union_root_first(chain.iter().rev().map(|a| a.functions.as_slice())),
        model: chain.iter().find_map(|a| a.model.clone()),
        reasoning_effort: chain.iter().find_map(|a| a.reasoning_effort.clone()),
        skills_index: chain.iter().find_map(|a| a.skills_index),
        functions_policy: (!policies.is_empty()).then(|| fs_source::AgentFunctionsPolicy {
            allow: policies.iter().find_map(|p| p.allow.clone()),
            deny: union_root_first(policies.iter().rev().map(|p| p.deny.as_slice())),
        }),
    }
}

/// Concatenate the chain's lists in the order given (callers pass root first)
/// and drop later repeats — the order the harness renders preloaded
/// contracts in: the base profile's routine functions, then each
/// specialization's additions.
fn union_root_first<'a>(lists: impl Iterator<Item = &'a [String]>) -> Vec<String> {
    let mut seen: std::collections::HashSet<&'a str> = std::collections::HashSet::new();
    lists
        .flatten()
        .filter(|id| seen.insert(id.as_str()))
        .cloned()
        .collect()
}

fn bundled_raw(agent: &FsAgent) -> Result<&'static str, String> {
    crate::bundled::bundled_agent_raw(&agent.name).ok_or_else(|| {
        format!(
            "bundled agent profile {:?} has no embedded copy",
            agent.name
        )
    })
}

/// A profile's OWN body: the embedded copy for a bundled row, the file
/// otherwise.
fn read_agent_body(agent: &FsAgent) -> Result<String, String> {
    if agent.builtin {
        return bundled_raw(agent).map(|raw| fs_source::split_frontmatter(raw).1.to_string());
    }
    // `read_raw` and not `read_body`: same size cap, but it tolerates an
    // empty-after-frontmatter file — a profile may carry no prompt of its
    // own. The shared `read_body` keeps its non-empty contract for skills
    // and system prompts.
    fs_source::read_raw(&agent.abs_path).map(|raw| fs_source::split_frontmatter(&raw).1.to_string())
}

fn read_agent_raw(agent: &FsAgent) -> Result<String, String> {
    if agent.builtin {
        return bundled_raw(agent).map(str::to_string);
    }
    fs_source::read_raw(&agent.abs_path)
}

/// The resolved system prompt, root first: each ancestor's body with its
/// trailing newlines trimmed, a blank line, then the next body — the
/// profile's own body last and verbatim, so a profile without `extends`
/// serves byte-identical to a plain read. A blank body contributes
/// nothing: a leaf without a prompt of its own resolves to its parent
/// chain unchanged, and a profile with neither resolves to the empty
/// string — the harness then seeds no identity text of its own (just the
/// mode paragraph, when the send sets one, plus its runtime context).
fn compose_prompt(chain: &[&FsAgent]) -> Result<String, String> {
    let mut prompt: Option<String> = None;
    for agent in chain.iter().rev() {
        let body = read_agent_body(agent)?;
        if body.trim().is_empty() {
            continue;
        }
        prompt = Some(match prompt {
            None => body,
            Some(parent) => format!("{}\n\n{body}", parent.trim_end_matches('\n')),
        });
    }
    Ok(prompt.unwrap_or_default())
}

/// Origin index for `source`: the project's `kits.lock` plus worker markers.
pub(crate) fn origin_index(cfg: &SkillsConfig) -> OriginIndex {
    OriginIndex::load(
        crate::kits::lock::KitsLock::read_lenient(&crate::kits::paths::kits_lock()),
        &cfg.resolved_skills_folder(),
    )
}

fn agent_source(cfg: &SkillsConfig, index: &OriginIndex, agent: &FsAgent) -> AgentSource {
    if agent.builtin {
        return AgentSource::simple(SourceKind::Builtin);
    }
    if !agent.abs_path.starts_with(cfg.resolved_agents_folder()) {
        return AgentSource::simple(SourceKind::Global);
    }
    index.classify_project_agent(&agent.name, &agent.abs_path)
}

pub fn list_agents(cfg: &SkillsConfig) -> ListAgentsOutput {
    let catalog = catalog(cfg);
    let origins = origin_index(cfg);
    let agents = catalog
        .iter()
        .map(|a| {
            let (chain, inheritance_error) = resolve_chain(&catalog, a);
            let inherited = inherit(&chain);
            AgentEntry {
                modified_at: fs_modified_at(&a.abs_path),
                skill_count: (!inherited.skills.is_empty()).then_some(inherited.skills.len()),
                function_count: inherited.functions.len(),
                model: inherited.model,
                reasoning_effort: inherited.reasoning_effort,
                icon: a.icon.clone(),
                color: a.color.clone(),
                id: a.name.clone(),
                name: a.display_name.clone(),
                description: a.description.clone(),
                logo: a.logo.clone(),
                extends: a.extends.clone(),
                hidden: a.hidden,
                composer_placeholder: a.composer_placeholder.clone(),
                builtin: a.builtin,
                inheritance_error,
                source: agent_source(cfg, &origins, a),
            }
        })
        .collect();
    ListAgentsOutput { agents }
}

/// `visible_skills` is the same set `directory::skills::list` serves
/// (`resolve_visible_skills`); the registered handler supplies it, tests
/// hand-build one.
pub fn get_agent(
    cfg: &SkillsConfig,
    req: AgentGetInput,
    visible_skills: &[FsSkill],
) -> Result<AgentGetOutput, String> {
    validate_name(&req.id)?;
    let catalog = catalog(cfg);
    let Some(agent) = catalog.iter().find(|a| a.name == req.id) else {
        return Err(agent_not_found(&catalog, &req.id));
    };
    let (chain, inheritance_error) = resolve_chain(&catalog, agent);
    let inherited = inherit(&chain);
    let system_prompt = compose_prompt(&chain)?;
    let text = read_agent_raw(agent)?;
    let sha256 = sha256_hex(text.as_bytes());
    let raw = req.raw.unwrap_or(false).then_some(text);
    // `find_fs_skill_in` resolves the `<ns>` ↔ `<ns>/index` overview
    // alias, so both id forms an author might write count as known.
    let unknown_skills = inherited
        .skills
        .iter()
        .filter(|id| find_fs_skill_in(visible_skills, id).is_none())
        .cloned()
        .collect();
    Ok(AgentGetOutput {
        modified_at: fs_modified_at(&agent.abs_path),
        id: agent.name.clone(),
        name: agent.display_name.clone(),
        description: agent.description.clone(),
        logo: agent.logo.clone(),
        system_prompt,
        skills: inherited.skills,
        unknown_skills,
        functions: inherited.functions,
        // Filled by the registered handler, which can ask the engine; the
        // engine-free core serves an empty list.
        unknown_functions: Vec::new(),
        functions_policy: inherited.functions_policy,
        model: inherited.model,
        reasoning_effort: inherited.reasoning_effort,
        skills_index: inherited.skills_index,
        icon: agent.icon.clone(),
        color: agent.color.clone(),
        extends: agent.extends.clone(),
        hidden: agent.hidden,
        composer_placeholder: agent.composer_placeholder.clone(),
        options: agent.options.clone(),
        builtin: agent.builtin,
        inheritance_error,
        raw,
        sha256,
        source: agent_source(cfg, &origin_index(cfg), agent),
    })
}

pub fn create_agent(
    cfg: &SkillsConfig,
    req: &AgentCreateInput,
) -> Result<AgentWriteOutput, String> {
    validate_name(&req.id)?;
    let _writes = lock_agent_writes();
    let catalog = catalog(cfg);
    // Only a FILE collides: creating a bundled id writes the local shadow,
    // exactly like creating a bundled system prompt.
    if let Some(existing) = catalog.iter().find(|a| a.name == req.id && !a.builtin) {
        // Name the root for global collisions: "already exists" alone sends
        // the caller hunting agents_folder for a file that is not there.
        let origin = if existing.abs_path.starts_with(cfg.resolved_agents_folder()) {
            String::new()
        } else {
            format!(
                " as a user-global profile ({})",
                existing.abs_path.display()
            )
        };
        return Err(invalid_input_message(
            "D414",
            &format!("agent profile {:?} already exists{origin}.", req.id),
            AGENT_CREATE_CONFLICT_NEXT,
        ));
    }
    let dest = cfg.resolved_agents_folder().join(format!("{}.md", req.id));
    if dest.exists() {
        return Err(skipped_file_conflict(&dest));
    }
    let agent = validate_agent_content(&req.id, &req.content, &dest)?;
    write_file_atomic(&dest, req.content.as_bytes())?;
    Ok(write_output(&agent, &req.content))
}

pub fn update_agent(
    cfg: &SkillsConfig,
    req: &AgentUpdateInput,
) -> Result<AgentWriteOutput, String> {
    validate_name(&req.id)?;
    let _writes = lock_agent_writes();
    let catalog = catalog(cfg);
    let Some(existing) = catalog.iter().find(|a| a.name == req.id) else {
        return Err(agent_not_found(&catalog, &req.id));
    };
    if let Some(expected) = req.expected_sha256.as_deref() {
        let current = sha256_hex(read_agent_raw(existing)?.as_bytes());
        if !current.eq_ignore_ascii_case(expected.trim()) {
            return Err(conflict_message(
                "D417",
                &format!(
                    "agent profile {:?} changed since you read it: its sha256 is now {current}. \
                     Nothing was written.",
                    req.id
                ),
                AGENT_CHANGED_NEXT,
            ));
        }
    }
    let dest = if existing.builtin {
        // A bundled profile has no file until first edited: updating it
        // copy-on-writes the local file, which shadows the bundled copy from
        // then on (deleting that file falls back to it again).
        let dest = cfg.resolved_agents_folder().join(format!("{}.md", req.id));
        if dest.exists() {
            return Err(skipped_file_conflict(&dest));
        }
        dest
    } else {
        existing.abs_path.clone()
    };
    let agent = validate_agent_content(&req.id, &req.content, &dest)?;
    write_file_atomic(&dest, req.content.as_bytes())?;
    Ok(write_output(&agent, &req.content))
}

pub fn delete_agent(
    cfg: &SkillsConfig,
    req: &AgentDeleteInput,
) -> Result<AgentDeleteOutput, String> {
    validate_name(&req.id)?;
    let _writes = lock_agent_writes();
    let catalog = catalog(cfg);
    let Some(agent) = catalog.iter().find(|a| a.name == req.id) else {
        return Err(agent_not_found(&catalog, &req.id));
    };
    if agent.builtin {
        return Err(invalid_input_message(
            "D414",
            &format!(
                "agent profile {:?} is bundled with the worker and has no local file to \
                 delete.",
                req.id
            ),
            AGENT_CREATE_CONFLICT_NEXT,
        ));
    }
    // Suppress the watcher's `{ op: "external" }` for our own delete —
    // the precise `{ op: "delete" }` fan-out already covers it.
    mark_self_write(&agent.abs_path);
    std::fs::remove_file(&agent.abs_path)
        .map_err(|e| format!("delete {}: {e}", agent.abs_path.display()))?;
    Ok(AgentDeleteOutput { id: req.id.clone() })
}

/// Which way `edit_agent_functions` moves the profile's own `functions:` list.
#[derive(Debug, Clone, Copy)]
enum FunctionsEdit {
    Add,
    Remove,
}

pub fn add_agent_functions(
    cfg: &SkillsConfig,
    req: &AgentFunctionsInput,
) -> Result<AgentFunctionsOutput, String> {
    edit_agent_functions(cfg, req, FunctionsEdit::Add)
}

pub fn remove_agent_functions(
    cfg: &SkillsConfig,
    req: &AgentFunctionsInput,
) -> Result<AgentFunctionsOutput, String> {
    edit_agent_functions(cfg, req, FunctionsEdit::Remove)
}

/// Shared body of `functions::add` / `::remove`: resolve the profile's file
/// (copy-on-write for a bundled one, exactly like `update`), compute the
/// next OWN list, rewrite only that frontmatter field, re-validate against
/// the scanner rules, and write atomically. A request that changes nothing
/// writes nothing (and never materializes a bundled profile's shadow).
fn edit_agent_functions(
    cfg: &SkillsConfig,
    req: &AgentFunctionsInput,
    edit: FunctionsEdit,
) -> Result<AgentFunctionsOutput, String> {
    validate_name(&req.id)?;
    for function_id in &req.functions {
        fs_source::validate_function_id(function_id, "functions")
            .map_err(|e| invalid_input_message("D416", &e, AGENT_FUNCTIONS_NEXT))?;
    }
    let requested = fs_source::normalize_function_ids(req.functions.clone());
    if requested.is_empty() {
        return Err(invalid_input_message(
            "D416",
            "`functions` must name at least one engine function id (e.g. `coder::tree`).",
            AGENT_FUNCTIONS_NEXT,
        ));
    }
    let _writes = lock_agent_writes();
    let catalog = catalog(cfg);
    let Some(existing) = catalog.iter().find(|a| a.name == req.id) else {
        return Err(agent_not_found(&catalog, &req.id));
    };
    // The profile's OWN list: an inherited list is the parent's to edit.
    let current = existing.functions.clone();
    let (next, added, removed) = match edit {
        FunctionsEdit::Add => {
            let added: Vec<String> = requested
                .into_iter()
                .filter(|id| !current.contains(id))
                .collect();
            let mut next = current.clone();
            next.extend(added.iter().cloned());
            (next, added, Vec::new())
        }
        FunctionsEdit::Remove => {
            let removed: Vec<String> = requested
                .into_iter()
                .filter(|id| current.contains(id))
                .collect();
            let next = current
                .iter()
                .filter(|id| !removed.contains(id))
                .cloned()
                .collect();
            (next, Vec::new(), removed)
        }
    };
    let raw = read_agent_raw(existing)?;
    if next == current {
        return Ok(AgentFunctionsOutput {
            id: existing.name.clone(),
            functions: current,
            added,
            removed,
            unchanged: true,
            bytes: raw.len(),
            sha256: sha256_hex(raw.as_bytes()),
            modified_at: fs_modified_at(&existing.abs_path),
        });
    }
    let dest = if existing.builtin {
        let dest = cfg.resolved_agents_folder().join(format!("{}.md", req.id));
        if dest.exists() {
            return Err(skipped_file_conflict(&dest));
        }
        dest
    } else {
        existing.abs_path.clone()
    };
    let change = match edit {
        FunctionsEdit::Add => ListEdit::Add(&added),
        FunctionsEdit::Remove => ListEdit::Remove(&removed),
    };
    let content = edit_string_list(&raw, "functions", change)
        .map_err(|why| not_editable_alone(&req.id, &why))?;
    let agent = validate_agent_content(&req.id, &content, &dest)?;
    if agent.functions != next {
        return Err(not_editable_alone(
            &req.id,
            "the list would not be as asked",
        ));
    }
    write_file_atomic(&dest, content.as_bytes())?;
    Ok(AgentFunctionsOutput {
        id: agent.name.clone(),
        functions: agent.functions,
        added,
        removed,
        unchanged: false,
        bytes: content.len(),
        sha256: sha256_hex(content.as_bytes()),
        modified_at: fs_modified_at(&agent.abs_path),
    })
}

/// `functions::add` / `::remove` change one list of the file or nothing.
fn not_editable_alone(id: &str, why: &str) -> String {
    invalid_input_message(
        "D416",
        &format!(
            "the `functions` of agent profile {id:?} cannot be changed alone: {why}. \
             Nothing was written; edit the file whole."
        ),
        AGENT_EDIT_WHOLE_NEXT,
    )
}

// ---------- validation ----------

/// Write-time content check, byte-identical to what the scanner
/// enforces: size cap on the raw file and required valid frontmatter
/// ([`fs_source::parse_agent_frontmatter`]). The body — the system
/// prompt — may be empty. Returns the row the next scan will serve for
/// `dest` (the write receipt reads from it). A merged text of a kit's plan
/// passes it too (`kits::apply`).
pub(crate) fn validate_agent_content(
    id: &str,
    content: &str,
    dest: &std::path::Path,
) -> Result<FsAgent, String> {
    if content.len() > SKILL_BODY_MAX_BYTES {
        return Err(format!(
            "content too large ({} bytes; max {SKILL_BODY_MAX_BYTES})",
            content.len()
        ));
    }
    let fm = fs_source::parse_agent_frontmatter(content)?;
    Ok(fs_source::agent_from_frontmatter(
        id.to_string(),
        fm,
        dest.to_path_buf(),
        false,
    ))
}

fn skipped_file_conflict(dest: &std::path::Path) -> String {
    invalid_input_message(
        "D414",
        &format!(
            "a file already exists at {} (currently skipped by the scanner); edit or \
             remove it on disk.",
            dest.display()
        ),
        AGENT_CREATE_CONFLICT_NEXT,
    )
}

fn agent_not_found(agents: &[FsAgent], missed: &str) -> String {
    let names: Vec<String> = agents.iter().map(|a| a.name.clone()).collect();
    let missed_lc = missed.to_lowercase();
    let mut scored: Vec<(usize, &String)> = names
        .iter()
        .map(|n| {
            (
                crate::functions::skills::levenshtein(&missed_lc, &n.to_lowercase()),
                n,
            )
        })
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    let candidates: Vec<String> = scored.into_iter().take(3).map(|(_, n)| n.clone()).collect();
    not_found_message(
        "D410",
        "agent profile",
        missed,
        &candidates,
        AGENT_NOT_FOUND_NEXT,
    )
}

fn write_output(agent: &FsAgent, content: &str) -> AgentWriteOutput {
    AgentWriteOutput {
        modified_at: fs_modified_at(&agent.abs_path),
        id: agent.name.clone(),
        name: agent.display_name.clone(),
        description: agent.description.clone(),
        logo: agent.logo.clone(),
        bytes: content.len(),
        sha256: sha256_hex(content.as_bytes()),
    }
}

fn fs_modified_at(path: &std::path::Path) -> String {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    const CAPTAIN: &str = "---\nname: Release Captain\ndescription: Cuts releases.\nlogo: \"🚢\"\nskills:\n  - iii-sandbox\n  - agent-memory/observe\nmodel: codex/gpt-5.4-mini\nreasoning_effort: high\nicon: search\ncolor: purple\n---\nYou are the release captain.\n";

    fn write_fixture(dir: &Path, rel: &str, contents: &str) {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, contents).unwrap();
    }

    fn cfg_for(dir: &Path) -> SkillsConfig {
        SkillsConfig {
            skills_folder: dir.join("skills").to_string_lossy().into_owned(),
            local_skills_folder: dir.join("local-empty").to_string_lossy().into_owned(),
            agents_folder: dir.join("agents").to_string_lossy().into_owned(),
            // Pinned inside the tempdir: the default resolves to the
            // developer's REAL ~/.iii/agents, which would leak
            // machine-dependent profiles into these tests.
            global_agents_folder: dir
                .join("global-agents-empty")
                .to_string_lossy()
                .into_owned(),
            ..SkillsConfig::default()
        }
    }

    fn skill(id: &str) -> FsSkill {
        FsSkill {
            id: id.into(),
            abs_path: PathBuf::from(format!("/x/{id}.md")),
        }
    }

    #[test]
    fn list_and_get_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(tmp.path(), "agents/release-captain.md", CAPTAIN);
        let cfg = cfg_for(tmp.path());

        let listed = list_agents(&cfg);
        // The bundled `iii` base is always listed alongside the files.
        let rows: Vec<&AgentEntry> = listed.agents.iter().filter(|r| !r.builtin).collect();
        assert_eq!(rows.len(), 1);
        let row = rows[0];
        assert_eq!(row.id, "release-captain");
        assert!(row.extends.is_none());
        assert!(row.inheritance_error.is_none());
        assert_eq!(row.name, "Release Captain");
        assert_eq!(row.logo.as_deref(), Some("🚢"));
        assert_eq!(row.skill_count, Some(2));
        assert_eq!(row.model.as_deref(), Some("codex/gpt-5.4-mini"));
        assert_eq!(row.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(row.icon.as_deref(), Some("search"));
        assert_eq!(row.color.as_deref(), Some("purple"));

        // `iii-sandbox` is known via the `<ns>/index` alias; the other id
        // matches nothing.
        let visible = vec![skill("iii-sandbox/index")];
        let got = get_agent(
            &cfg,
            AgentGetInput {
                id: "release-captain".into(),
                raw: Some(true),
            },
            &visible,
        )
        .unwrap();
        assert_eq!(got.system_prompt.trim(), "You are the release captain.");
        assert_eq!(got.unknown_skills, vec!["agent-memory/observe".to_string()]);
        assert_eq!(got.model.as_deref(), Some("codex/gpt-5.4-mini"));
        assert_eq!(got.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(got.icon.as_deref(), Some("search"));
        assert_eq!(got.color.as_deref(), Some("purple"));
        assert_eq!(got.raw.as_deref(), Some(CAPTAIN));
        assert!(got.extends.is_none());
        assert!(!got.builtin);
        assert!(got.inheritance_error.is_none());
    }

    #[test]
    fn hidden_frontmatter_round_trips_and_defaults_false() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = cfg_for(dir.path());
        std::fs::create_dir_all(dir.path().join("agents")).unwrap();
        std::fs::write(
            dir.path().join("agents/ghost.md"),
            "---\nname: Ghost\nhidden: true\n---\nBoo.\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("agents/seen.md"),
            "---\nname: Seen\n---\nHi.\n",
        )
        .unwrap();
        let out = list_agents(&cfg);
        let by_id = |id: &str| out.agents.iter().find(|a| a.id == id).unwrap();
        assert!(by_id("ghost").hidden);
        assert!(!by_id("seen").hidden);
        assert!(
            serde_json::to_string(by_id("ghost"))
                .unwrap()
                .contains("\"hidden\":true")
        );
        assert!(
            !serde_json::to_string(by_id("seen"))
                .unwrap()
                .contains("hidden")
        );
    }

    /// `composer_placeholder` survives create → get → an update of another
    /// field → list; blank and missing values are both "absent" and stay off
    /// the wire, so older profiles serialize exactly as before.
    #[test]
    fn composer_placeholder_round_trips_and_blank_is_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        let content = "---\nname: Helper\ncomposer_placeholder: \"Example:  add a\\n  task list\"\n---\nHelp.\n";
        create_agent(
            &cfg,
            &AgentCreateInput {
                id: "helper".into(),
                content: content.into(),
            },
        )
        .unwrap();
        let got = get_agent(
            &cfg,
            AgentGetInput {
                id: "helper".into(),
                raw: Some(true),
            },
            &[],
        )
        .unwrap();
        // Whitespace runs (newlines included) collapse to one space.
        assert_eq!(
            got.composer_placeholder.as_deref(),
            Some("Example: add a task list")
        );
        assert!(
            !got.system_prompt.contains("Example"),
            "never part of the prompt"
        );

        // Editing another field through the raw round trip keeps it.
        let edited = got.raw.unwrap().replace("name: Helper", "name: Helper Two");
        update_agent(
            &cfg,
            &AgentUpdateInput {
                id: "helper".into(),
                content: edited,
                expected_sha256: None,
            },
        )
        .unwrap();
        let listed = list_agents(&cfg);
        let row = listed.agents.iter().find(|a| a.id == "helper").unwrap();
        assert_eq!(row.name, "Helper Two");
        assert_eq!(
            row.composer_placeholder.as_deref(),
            Some("Example: add a task list")
        );

        write_fixture(
            tmp.path(),
            "agents/blank.md",
            "---\nname: Blank\ncomposer_placeholder: \"   \"\n---\nHi.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/plain.md",
            "---\nname: Plain\n---\nHi.\n",
        );
        let listed = list_agents(&cfg);
        for id in ["blank", "plain"] {
            let row = listed.agents.iter().find(|a| a.id == id).unwrap();
            assert!(row.composer_placeholder.is_none(), "{id}");
            assert!(
                !serde_json::to_string(row)
                    .unwrap()
                    .contains("composer_placeholder"),
                "{id}"
            );
        }
    }

    /// Over the limit is a write-time error (and the same gate skips such a
    /// file at scan time), counted in characters, not bytes.
    #[test]
    fn composer_placeholder_length_is_capped_in_characters() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        let at_limit = "é".repeat(fs_source::AGENT_COMPOSER_PLACEHOLDER_MAX_CHARS);
        let ok = format!("---\nname: Ok\ncomposer_placeholder: \"{at_limit}\"\n---\n");
        create_agent(
            &cfg,
            &AgentCreateInput {
                id: "ok".into(),
                content: ok,
            },
        )
        .unwrap();
        let too_long = format!("---\nname: Long\ncomposer_placeholder: \"{at_limit}x\"\n---\n");
        let err = create_agent(
            &cfg,
            &AgentCreateInput {
                id: "long".into(),
                content: too_long,
            },
        )
        .unwrap_err();
        assert!(err.contains("composer_placeholder"), "got: {err}");
        assert!(!tmp.path().join("agents/long.md").exists());
    }

    /// `skills_index` is a single value: the nearest chain member that sets it
    /// wins, `true` in a child turns the index back on, and `get` omits it when
    /// no profile in the chain sets it. Preloaded skills are unaffected.
    #[test]
    fn skills_index_inherits_nearest_and_is_omitted_when_unset() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        write_fixture(
            tmp.path(),
            "agents/base.md",
            "---\nname: Base\nskills_index: false\nskills:\n  - a\n---\nBase.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/child.md",
            "---\nname: Child\nextends: base\n---\nChild.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/back.md",
            "---\nname: Back\nextends: child\nskills_index: true\n---\nBack.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/plain.md",
            "---\nname: Plain\n---\nPlain.\n",
        );
        let get = |id: &str| {
            get_agent(
                &cfg,
                AgentGetInput {
                    id: id.into(),
                    raw: None,
                },
                &[],
            )
            .unwrap()
        };
        let base = get("base");
        assert_eq!(base.skills_index, Some(false));
        assert_eq!(base.skills, vec!["a".to_string()], "preloads still serve");
        assert_eq!(get("child").skills_index, Some(false));
        assert_eq!(get("back").skills_index, Some(true));
        let plain = get("plain");
        assert_eq!(plain.skills_index, None);
        assert!(
            !serde_json::to_string(&plain)
                .unwrap()
                .contains("skills_index")
        );
    }

    /// Like `hidden`, a non-boolean value makes the profile invalid: a scan
    /// skips it and a write is refused.
    #[test]
    fn a_non_boolean_skills_index_makes_the_profile_invalid() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        write_fixture(
            tmp.path(),
            "agents/bad.md",
            "---\nname: Bad\nskills_index: no\n---\nBad.\n",
        );
        assert!(list_agents(&cfg).agents.iter().all(|a| a.id != "bad"));
        let err = create_agent(
            &cfg,
            &AgentCreateInput {
                id: "worse".into(),
                content: "---\nname: Worse\nskills_index: \"false\"\n---\nWorse.\n".into(),
            },
        )
        .unwrap_err();
        assert!(err.contains("skills_index"), "got: {err}");
    }

    /// `functions_policy` resolves per field: `get` serves it, a child without
    /// the key inherits the parent's, a deny-only child keeps the parent's
    /// allow-list and adds its deny, a child's own `allow` replaces the
    /// parent's but never drops a parent deny, and the field is omitted when
    /// no profile in the chain sets it.
    #[test]
    fn functions_policy_inherits_allow_nearest_and_deny_unioned() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        write_fixture(
            tmp.path(),
            "agents/base.md",
            "---\nname: Base\nfunctions_policy:\n  allow: [state::get]\n  deny: [shell::*]\n---\nBase.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/child.md",
            "---\nname: Child\nextends: base\n---\nChild.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/narrower.md",
            "---\nname: Narrower\nextends: child\nfunctions_policy:\n  deny: [fp::*, shell::*]\n---\nNarrower.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/open.md",
            "---\nname: Open\nextends: base\nfunctions_policy:\n  allow: [\"*\"]\n---\nOpen.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/plain.md",
            "---\nname: Plain\n---\nPlain.\n",
        );
        let get = |id: &str| {
            get_agent(
                &cfg,
                AgentGetInput {
                    id: id.into(),
                    raw: None,
                },
                &[],
            )
            .unwrap()
        };
        let policy = |allow: &[&str], deny: &[&str]| {
            Some(fs_source::AgentFunctionsPolicy {
                allow: Some(allow.iter().map(|s| s.to_string()).collect()),
                deny: deny.iter().map(|s| s.to_string()).collect(),
            })
        };
        assert_eq!(
            get("base").functions_policy,
            policy(&["state::get"], &["shell::*"])
        );
        assert_eq!(
            get("child").functions_policy,
            policy(&["state::get"], &["shell::*"])
        );
        assert_eq!(
            get("narrower").functions_policy,
            policy(&["state::get"], &["shell::*", "fp::*"])
        );
        assert_eq!(get("open").functions_policy, policy(&["*"], &["shell::*"]));
        let plain = serde_json::to_value(get("plain")).unwrap();
        assert!(plain.get("functions_policy").is_none());
        assert_eq!(
            serde_json::to_value(get("narrower")).unwrap()["functions_policy"],
            json!({ "allow": ["state::get"], "deny": ["shell::*", "fp::*"] })
        );
    }

    /// Profile-local: a child that sets no example does not inherit its
    /// parent's, so the UI falls back to its generic hint.
    #[test]
    fn composer_placeholder_is_not_inherited() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        write_fixture(
            tmp.path(),
            "agents/parent.md",
            "---\nname: Parent\ncomposer_placeholder: Parent example\n---\nParent.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/child.md",
            "---\nname: Child\nextends: parent\n---\nChild.\n",
        );
        let got = get_agent(
            &cfg,
            AgentGetInput {
                id: "child".into(),
                raw: None,
            },
            &[],
        )
        .unwrap();
        assert!(got.inheritance_error.is_none());
        assert!(got.composer_placeholder.is_none());
        let listed = list_agents(&cfg);
        let child = listed.agents.iter().find(|a| a.id == "child").unwrap();
        assert!(child.composer_placeholder.is_none());
        // Also for the bundled base: children of `default` get no example.
        write_fixture(
            tmp.path(),
            "agents/kid.md",
            "---\nname: Kid\nextends: default\n---\n",
        );
        let kid = get_agent(
            &cfg,
            AgentGetInput {
                id: "kid".into(),
                raw: None,
            },
            &[],
        )
        .unwrap();
        assert!(kid.composer_placeholder.is_none());
    }

    /// Renaming `iii-minimal` to `default` must not break anything that
    /// still says `iii-minimal`: a child extending it resolves to exactly
    /// the identity it resolved to before, the alias itself serves that
    /// identity by id, and it stays out of the gallery.
    #[test]
    fn iii_minimal_alias_keeps_existing_chains_resolving() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        write_fixture(
            tmp.path(),
            "agents/legacy-child.md",
            "---\nname: Legacy\nextends: iii-minimal\n---\nLegacy body.\n",
        );
        let base = get_agent(
            &cfg,
            AgentGetInput {
                id: "default".into(),
                raw: None,
            },
            &[],
        )
        .unwrap();
        let alias = get_agent(
            &cfg,
            AgentGetInput {
                id: "iii-minimal".into(),
                raw: None,
            },
            &[],
        )
        .unwrap();
        let child = get_agent(
            &cfg,
            AgentGetInput {
                id: "legacy-child".into(),
                raw: None,
            },
            &[],
        )
        .unwrap();
        assert!(alias.inheritance_error.is_none());
        assert!(child.inheritance_error.is_none());
        assert!(alias.hidden);
        assert_eq!(alias.system_prompt, base.system_prompt);
        let expected = format!(
            "{}\n\nLegacy body.\n",
            base.system_prompt.trim_end_matches('\n')
        );
        assert_eq!(child.system_prompt, expected);
        assert!(
            !child.hidden,
            "hidden is display metadata and never inherits"
        );

        let listed = list_agents(&cfg);
        let visible: Vec<&str> = listed
            .agents
            .iter()
            .filter(|a| !a.hidden)
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(visible, vec!["default", "legacy-child"]);
    }

    #[test]
    fn get_reports_absent_lists() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "agents/frontend-design.md",
            "---\nname: Frontend\ndescription: UI work.\n---\nYou do frontend.\n",
        );
        let cfg = cfg_for(tmp.path());
        // Absent skills on a minimal agent.
        let plain = get_agent(
            &cfg,
            AgentGetInput {
                id: "frontend-design".into(),
                raw: None,
            },
            &[],
        )
        .unwrap();
        assert!(plain.skills.is_empty());
        assert!(plain.unknown_skills.is_empty());
    }

    #[test]
    fn get_miss_names_the_family_and_its_list() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(tmp.path(), "agents/real.md", CAPTAIN);
        let cfg = cfg_for(tmp.path());
        let err = get_agent(
            &cfg,
            AgentGetInput {
                id: "reel".into(),
                raw: None,
            },
            &[],
        )
        .unwrap_err();
        assert!(
            err.starts_with("D410 not_found: agent profile"),
            "got: {err}"
        );
        assert!(err.contains("real"), "candidate missing: {err}");
        assert!(err.contains("directory::agents::list"), "got: {err}");
    }

    #[test]
    fn list_does_not_fall_back_to_profiles_under_skills() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(tmp.path(), "skills/ns/agents/legacy.md", CAPTAIN);
        write_fixture(tmp.path(), "agents/current.md", CAPTAIN);
        let cfg = cfg_for(tmp.path());

        let ids = list_agents(&cfg)
            .agents
            .into_iter()
            .map(|agent| agent.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, vec!["current", "default", "iii", "iii-minimal"]);
    }

    #[test]
    fn create_update_delete_lifecycle() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());

        let out = create_agent(
            &cfg,
            &AgentCreateInput {
                id: "captain".into(),
                content: CAPTAIN.into(),
            },
        )
        .unwrap();
        assert_eq!(out.name, "Release Captain");
        let dest = tmp.path().join("agents/captain.md");
        assert!(dest.is_file());

        // Duplicate create conflicts.
        let err = create_agent(
            &cfg,
            &AgentCreateInput {
                id: "captain".into(),
                content: CAPTAIN.into(),
            },
        )
        .unwrap_err();
        assert!(err.starts_with("D414 invalid_input:"), "got: {err}");
        assert!(err.contains("directory::agents::update"), "got: {err}");

        let updated = update_agent(
            &cfg,
            &AgentUpdateInput {
                id: "captain".into(),
                content: "---\nname: Captain v2\ndescription: New.\n---\nNew prompt.\n".into(),
                expected_sha256: None,
            },
        )
        .unwrap();
        assert_eq!(updated.name, "Captain v2");
        assert!(
            std::fs::read_to_string(&dest)
                .unwrap()
                .contains("New prompt.")
        );

        delete_agent(
            &cfg,
            &AgentDeleteInput {
                id: "captain".into(),
            },
        )
        .unwrap();
        assert!(!dest.exists());

        let err = update_agent(
            &cfg,
            &AgentUpdateInput {
                id: "captain".into(),
                content: CAPTAIN.into(),
                expected_sha256: None,
            },
        )
        .unwrap_err();
        assert!(
            err.starts_with("D410 not_found: agent profile"),
            "got: {err}"
        );
    }

    fn save(
        cfg: &SkillsConfig,
        id: &str,
        content: &str,
        expected: Option<&str>,
    ) -> Result<AgentWriteOutput, String> {
        update_agent(
            cfg,
            &AgentUpdateInput {
                id: id.into(),
                content: content.into(),
                expected_sha256: expected.map(str::to_string),
            },
        )
    }

    /// `expected_sha256` is the `sha256` of a read or of a write; any other
    /// version there now refuses the update and is named by its sum.
    #[test]
    fn update_with_an_expected_sum_writes_only_over_what_was_read() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        let file = tmp.path().join("agents/captain.md");
        let created = create_agent(
            &cfg,
            &AgentCreateInput {
                id: "captain".into(),
                content: CAPTAIN.into(),
            },
        )
        .unwrap();
        assert_eq!(created.sha256, sha256_hex(CAPTAIN.as_bytes()));
        // With or without `raw`, and for a file of another tool's line ends.
        assert_eq!(get(&cfg, "captain", false).unwrap().sha256, created.sha256);
        let theirs = "---\r\nname: Captain\r\n---\r\nTheirs.\r\n";
        std::fs::write(&file, theirs).unwrap();
        let read = get(&cfg, "captain", true).unwrap();
        assert_eq!(read.sha256, sha256_hex(theirs.as_bytes()));

        let mine = "---\nname: Captain\n---\nMine.\n";
        for stale in [created.sha256.as_str(), "", "not a sum"] {
            let err = save(&cfg, "captain", mine, Some(stale)).unwrap_err();
            assert!(
                err.starts_with("D417 conflict: agent profile \"captain\""),
                "{err}"
            );
            assert!(err.contains(&read.sha256), "{err}");
            assert!(err.contains("Next: call directory::agents::get"), "{err}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
        }
        let out = save(&cfg, "captain", mine, Some(&read.sha256.to_uppercase())).unwrap();
        assert_eq!(out.sha256, sha256_hex(mine.as_bytes()));
        // A write's own sum is the next one's; no sum replaces what is there.
        let out = save(&cfg, "captain", CAPTAIN, Some(&out.sha256)).unwrap();
        save(&cfg, "captain", mine, None).unwrap();
        assert!(save(&cfg, "captain", CAPTAIN, Some(&out.sha256)).is_err());

        let out = add_agent_functions(&cfg, &functions_req("captain", &["coder::tree"])).unwrap();
        let on_disk = std::fs::read(&file).unwrap();
        assert_eq!(out.sha256, sha256_hex(&on_disk));
        let same = add_agent_functions(&cfg, &functions_req("captain", &["coder::tree"])).unwrap();
        assert!(same.unchanged);
        assert_eq!(same.sha256, out.sha256);

        // The content is checked as ever, and a profile that is gone is gone.
        let err = save(&cfg, "captain", "no frontmatter\n", Some(&out.sha256)).unwrap_err();
        assert!(err.contains("missing YAML frontmatter"), "{err}");
        std::fs::remove_file(&file).unwrap();
        let err = save(&cfg, "captain", mine, Some(&out.sha256)).unwrap_err();
        assert!(err.starts_with("D410"), "{err}");
    }

    /// A bundled profile's sum is its own text's: the first edit goes through,
    /// a second one made on the same text does not.
    #[test]
    fn update_with_an_expected_sum_covers_a_bundled_profiles_first_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        let read = get(&cfg, "iii", true).unwrap();
        assert!(read.builtin);
        assert_eq!(read.sha256, sha256_hex(read.raw.unwrap().as_bytes()));
        let mine = "---\nname: iii\n---\nMine.\n";
        save(&cfg, "iii", mine, Some(&read.sha256)).unwrap();
        let err = save(&cfg, "iii", CAPTAIN, Some(&read.sha256)).unwrap_err();
        assert!(err.starts_with("D417 conflict:"), "{err}");
        assert_eq!(get(&cfg, "iii", true).unwrap().raw.as_deref(), Some(mine));
    }

    /// Many savers of the same version at once: one passes, and the file is
    /// that one's.
    #[test]
    fn of_two_updates_at_once_only_one_passes() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        write_fixture(tmp.path(), "agents/captain.md", CAPTAIN);
        for _ in 0..20 {
            let sum = get(&cfg, "captain", false).unwrap().sha256;
            let start = std::sync::Barrier::new(8);
            let passed: Vec<String> = std::thread::scope(|s| {
                let savers: Vec<_> = (0..8)
                    .map(|n| {
                        let (cfg, sum, start) = (&cfg, &sum, &start);
                        s.spawn(move || {
                            let text = format!("---\nname: Captain {n}\n---\n{sum}\n");
                            start.wait();
                            save(cfg, "captain", &text, Some(sum))
                                .ok()
                                .map(|o| o.sha256)
                        })
                    })
                    .collect();
                savers
                    .into_iter()
                    .filter_map(|t| t.join().unwrap())
                    .collect()
            });
            assert_eq!(passed, vec![get(&cfg, "captain", false).unwrap().sha256]);
        }
    }

    #[test]
    fn write_rejects_what_the_scanner_would_skip() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        for (content, needle) in [
            ("no frontmatter\n", "missing YAML frontmatter"),
            ("---\ndescription: x\n---\nbody\n", "non-empty `name`"),
            ("---\nname: X\nlogo: ./x.png\n---\nbody\n", "emoji only"),
            (
                "---\nname: X\nicon: rocket\n---\nbody\n",
                "`icon` must be one of",
            ),
            (
                "---\nname: X\ncolor: ultraviolet\n---\nbody\n",
                "`color` must be one of",
            ),
            ("---\nname: X\noptions: nope\n---\nbody\n", "options"),
            (
                "---\nname: X\noptions:\n  - key: Bad\n    label: B\n    choices:\n      - { value: x, label: X }\n---\nbody\n",
                "`options`: key",
            ),
        ] {
            let err = create_agent(
                &cfg,
                &AgentCreateInput {
                    id: "bad".into(),
                    content: content.into(),
                },
            )
            .unwrap_err();
            assert!(err.contains(needle), "content {content:?} → {err}");
        }
    }

    /// A profile may carry no prompt of its own: the write is accepted, the
    /// row lists, `get` opens it (so it stays editable), and a child with an
    /// empty body resolves to its parent chain alone.
    #[test]
    fn an_empty_body_is_a_valid_agent_profile() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());

        create_agent(
            &cfg,
            &AgentCreateInput {
                id: "hollow".into(),
                content: "---\nname: Hollow\ndescription: No prompt.\n---\n".into(),
            },
        )
        .unwrap();

        let got = get_agent(
            &cfg,
            AgentGetInput {
                id: "hollow".into(),
                raw: Some(true),
            },
            &[],
        )
        .unwrap();
        assert_eq!(got.system_prompt, "");
        assert!(got.raw.unwrap().starts_with("---\n"));
        assert!(list_agents(&cfg).agents.iter().any(|a| a.id == "hollow"));

        // An empty body contributes nothing to the resolved identity.
        write_fixture(
            tmp.path(),
            "agents/base.md",
            "---\nname: Base\n---\nBase body.\n",
        );
        update_agent(
            &cfg,
            &AgentUpdateInput {
                id: "hollow".into(),
                content: "---\nname: Hollow\nextends: base\n---\n".into(),
                expected_sha256: None,
            },
        )
        .unwrap();
        let got = get_agent(
            &cfg,
            AgentGetInput {
                id: "hollow".into(),
                raw: None,
            },
            &[],
        )
        .unwrap();
        assert_eq!(got.system_prompt, "Base body.\n");
    }

    #[test]
    fn create_refuses_on_disk_but_skipped_file() {
        let tmp = tempfile::tempdir().unwrap();
        // On disk but frontmatter-less → invisible to the scan, still a
        // create conflict (create never clobbers).
        write_fixture(tmp.path(), "agents/ghost.md", "no frontmatter\n");
        let cfg = cfg_for(tmp.path());
        let err = create_agent(
            &cfg,
            &AgentCreateInput {
                id: "ghost".into(),
                content: CAPTAIN.into(),
            },
        )
        .unwrap_err();
        assert!(err.contains("already exists at"), "got: {err}");
    }

    /// A profile that only exists under the user-global root is listed and
    /// gettable; the same id under the project root shadows it.
    #[test]
    fn global_profiles_list_and_project_shadows() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        write_fixture(tmp.path(), "global-agents-empty/captain.md", CAPTAIN);
        write_fixture(
            tmp.path(),
            "global-agents-empty/scout.md",
            "---\nname: Scout\ndescription: Scouts.\n---\nYou scout.\n",
        );
        // Project copy of `captain` wins over the global one.
        write_fixture(
            tmp.path(),
            "agents/captain.md",
            "---\nname: Local Captain\ndescription: Local.\n---\nYou are local.\n",
        );

        let out = list_agents(&cfg);
        let names: Vec<(&str, &str)> = out
            .agents
            .iter()
            .map(|a| (a.id.as_str(), a.name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("captain", "Local Captain"),
                ("default", "Default"),
                ("iii", "iii"),
                ("iii-minimal", "iii-minimal"),
                ("scout", "Scout")
            ]
        );

        let got = get_agent(
            &cfg,
            AgentGetInput {
                id: "scout".into(),
                raw: None,
            },
            &[],
        )
        .unwrap();
        assert_eq!(got.system_prompt.trim(), "You scout.");
    }

    /// Global profiles are EDITABLE in place (`~/.iii/agents` is iii's own
    /// directory): update rewrites the global file, create on the same id
    /// still reports the collision naming the global file (create only ever
    /// writes `agents_folder`), and delete removes the global file.
    #[test]
    fn global_profiles_are_editable_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        let global_file = tmp.path().join("global-agents-empty/captain.md");
        write_fixture(tmp.path(), "global-agents-empty/captain.md", CAPTAIN);

        let updated = CAPTAIN.replace("Release Captain", "Fleet Captain");
        let out = update_agent(
            &cfg,
            &AgentUpdateInput {
                id: "captain".into(),
                content: updated.clone(),
                expected_sha256: None,
            },
        )
        .unwrap();
        assert_eq!(out.name, "Fleet Captain");
        assert_eq!(std::fs::read_to_string(&global_file).unwrap(), updated);
        // The project root stays untouched — the write landed in place.
        assert!(!tmp.path().join("agents/captain.md").exists());

        let err = create_agent(
            &cfg,
            &AgentCreateInput {
                id: "captain".into(),
                content: CAPTAIN.into(),
            },
        )
        .unwrap_err();
        assert!(err.starts_with("D414 invalid_input:"), "got: {err}");
        assert!(err.contains("user-global"), "got: {err}");

        delete_agent(
            &cfg,
            &AgentDeleteInput {
                id: "captain".into(),
            },
        )
        .unwrap();
        assert!(!global_file.exists());
    }

    const III_DOCTRINE_OPENER: &str = "You are an iii agent worker.";

    fn get(cfg: &SkillsConfig, id: &str, raw: bool) -> Result<AgentGetOutput, String> {
        get_agent(
            cfg,
            AgentGetInput {
                id: id.into(),
                raw: Some(raw),
            },
            &[],
        )
    }

    const WITH_OPTIONS: &str = "---\nname: Flow\noptions:\n  - key: finish\n    label: Finish\n    default_help: Asks at the end\n    choices:\n      - { value: pr, label: Open a PR, help: \"Push and open a pull request\" }\n      - { value: keep, label: Keep the branch }\n---\nFlow.\n";

    #[test]
    fn options_round_trip_through_create_and_get() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        create_agent(
            &cfg,
            &AgentCreateInput {
                id: "flow".into(),
                content: WITH_OPTIONS.into(),
            },
        )
        .unwrap();
        let got = get(&cfg, "flow", true).unwrap();
        assert_eq!(got.options.len(), 1);
        assert_eq!(got.options[0].key, "finish");
        let values: Vec<&str> = got.options[0]
            .choices
            .iter()
            .map(|c| c.value.as_str())
            .collect();
        assert_eq!(values, ["pr", "keep"]);
        let json = serde_json::to_value(&got).unwrap();
        assert_eq!(json["options"][0]["default_help"], "Asks at the end");
        assert_eq!(
            json["options"][0]["choices"][0]["help"],
            "Push and open a pull request"
        );
        assert_eq!(
            json["options"][0]["choices"][1],
            serde_json::json!({ "value": "keep", "label": "Keep the branch" })
        );
        // a raw edit of another field keeps the block
        let edited = got.raw.unwrap().replace("name: Flow", "name: Flow Two");
        update_agent(
            &cfg,
            &AgentUpdateInput {
                id: "flow".into(),
                content: edited,
                expected_sha256: None,
            },
        )
        .unwrap();
        assert_eq!(get(&cfg, "flow", false).unwrap().options.len(), 1);
        // list is unchanged, and a profile without options serves no key
        let listed = list_agents(&cfg);
        let row = listed.agents.iter().find(|a| a.id == "flow").unwrap();
        assert!(serde_json::to_value(row).unwrap().get("options").is_none());
        write_fixture(
            tmp.path(),
            "agents/plain.md",
            "---\nname: Plain\n---\nHi.\n",
        );
        assert!(
            serde_json::to_value(get(&cfg, "plain", false).unwrap())
                .unwrap()
                .get("options")
                .is_none()
        );
    }

    #[test]
    fn options_are_not_inherited() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        write_fixture(
            tmp.path(),
            "agents/parent.md",
            &WITH_OPTIONS.replace("name: Flow", "name: Parent"),
        );
        write_fixture(
            tmp.path(),
            "agents/child.md",
            "---\nname: Child\nextends: parent\n---\nChild.\n",
        );
        let child = get(&cfg, "child", false).unwrap();
        assert!(child.inheritance_error.is_none());
        assert!(child.options.is_empty());
        assert_eq!(get(&cfg, "parent", false).unwrap().options.len(), 1);
    }

    #[test]
    fn an_invalid_options_block_hides_the_profile() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        write_fixture(
            tmp.path(),
            "agents/bad.md",
            "---\nname: Bad\noptions:\n  - key: Bad\n    label: B\n    choices:\n      - { value: x, label: X }\n---\nBad.\n",
        );
        assert!(list_agents(&cfg).agents.iter().all(|a| a.id != "bad"));
        assert!(get(&cfg, "bad", false).is_err());
    }

    #[test]
    fn extends_composes_parent_first_and_inherits_omitted_fields() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "agents/base.md",
            "---\nname: Base\nskills:\n  - a\n  - b\nmodel: m1\nreasoning_effort: high\nicon: code\ncolor: blue\n---\nBase body.\n\n",
        );
        write_fixture(
            tmp.path(),
            "agents/child.md",
            "---\nname: Child\ndescription: Adds.\nextends: base\n---\nChild body.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/narrow.md",
            "---\nname: Narrow\nextends: child\nskills:\n  - c\nmodel: m2\n---\nNarrow body.\n",
        );
        let cfg = cfg_for(tmp.path());

        let child = get(&cfg, "child", true).unwrap();
        // Parent trailing newlines trimmed, one blank line, own body verbatim.
        assert_eq!(child.system_prompt, "Base body.\n\nChild body.\n");
        assert_eq!(child.extends.as_deref(), Some("base"));
        assert_eq!(child.skills, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(child.model.as_deref(), Some("m1"));
        assert_eq!(child.reasoning_effort.as_deref(), Some("high"));
        // Display fields never inherit.
        assert_eq!(child.name, "Child");
        assert_eq!(child.description, "Adds.");
        assert!(child.icon.is_none() && child.color.is_none());
        assert!(child.inheritance_error.is_none());
        assert!(
            child.raw.unwrap().starts_with("---\nname: Child"),
            "raw is the profile's own file"
        );

        let narrow = get(&cfg, "narrow", false).unwrap();
        assert_eq!(
            narrow.system_prompt,
            "Base body.\n\nChild body.\n\nNarrow body.\n"
        );
        assert_eq!(
            narrow.skills,
            vec!["a".to_string(), "b".to_string(), "c".to_string()],
            "lists inherit additively: the base filter, then the child's additions"
        );
        assert_eq!(narrow.model.as_deref(), Some("m2"));
        assert_eq!(
            narrow.reasoning_effort.as_deref(),
            Some("high"),
            "effort inherits independently of model"
        );

        let rows = list_agents(&cfg).agents;
        let row = rows.iter().find(|r| r.id == "child").unwrap();
        assert_eq!(row.model.as_deref(), Some("m1"));
        assert_eq!(row.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(row.skill_count, Some(2));
        assert_eq!(row.extends.as_deref(), Some("base"));
        assert!(row.inheritance_error.is_none());
    }

    #[test]
    fn extends_bundled_iii_without_shadow() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "agents/lead.md",
            "---\nname: Lead\nextends: iii\n---\nYou lead.\n",
        );
        let cfg = cfg_for(tmp.path());
        let lead = get(&cfg, "lead", false).unwrap();
        assert!(lead.system_prompt.starts_with(III_DOCTRINE_OPENER));
        assert!(lead.system_prompt.ends_with("\n\nYou lead.\n"));
        assert!(!lead.builtin);
        assert!(lead.inheritance_error.is_none());
    }

    #[test]
    fn broken_chain_is_soft_on_read_and_writes_do_not_gate_it() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "agents/orphan.md",
            "---\nname: Orphan\nmodel: own\nextends: nope\n---\nOwn body.\n",
        );
        let cfg = cfg_for(tmp.path());

        let got = get(&cfg, "orphan", true).unwrap();
        let err = got
            .inheritance_error
            .clone()
            .expect("broken chain reported");
        assert!(
            err.starts_with(
                "D415 invalid_input: agent profile \"orphan\" extends unknown agent profile \"nope\"."
            ),
            "got: {err}"
        );
        assert!(err.contains("directory::agents::list"), "got: {err}");
        assert_eq!(got.system_prompt, "Own body.\n");
        assert_eq!(got.model.as_deref(), Some("own"));
        assert!(got.raw.is_some(), "the editor can still open it");
        let row = list_agents(&cfg)
            .agents
            .into_iter()
            .find(|r| r.id == "orphan")
            .unwrap();
        assert_eq!(row.inheritance_error.as_deref(), Some(err.as_str()));

        // Writes do not gate the chain: the file lands, the next read reports it.
        let content = std::fs::read_to_string(tmp.path().join("agents/orphan.md")).unwrap();
        create_agent(
            &cfg,
            &AgentCreateInput {
                id: "orphan2".into(),
                content,
            },
        )
        .unwrap();
        assert!(
            get(&cfg, "orphan2", false)
                .unwrap()
                .inheritance_error
                .is_some()
        );
    }

    #[test]
    fn extends_loops_and_self_are_detected() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "agents/a.md",
            "---\nname: A\nextends: b\n---\nA.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/b.md",
            "---\nname: B\nextends: a\n---\nB.\n",
        );
        let cfg = cfg_for(tmp.path());

        let a = get(&cfg, "a", false).unwrap();
        let err = a.inheritance_error.as_deref().unwrap();
        assert!(
            err.contains("has an extends loop: a → b → a."),
            "got: {err}"
        );
        assert_eq!(a.system_prompt, "A.\n");
        let b = get(&cfg, "b", false).unwrap();
        assert!(
            b.inheritance_error
                .as_deref()
                .unwrap()
                .contains("b → a → b"),
            "{:?}",
            b.inheritance_error
        );

        // Self-extends, including a local `iii` "extending" the bundled `iii`
        // it shadows (the shadowed copy is not in the catalog to extend).
        write_fixture(
            tmp.path(),
            "agents/c.md",
            "---\nname: C\nextends: c\n---\nC.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/iii.md",
            "---\nname: iii\nextends: iii\n---\nMine.\n",
        );
        for (id, trail) in [("c", "c → c"), ("iii", "iii → iii")] {
            let got = get(&cfg, id, false).unwrap();
            let err = got.inheritance_error.as_deref().unwrap();
            assert!(
                err.contains(&format!("has an extends loop: {trail}.")),
                "got: {err}"
            );
        }
    }

    #[test]
    fn extends_depth_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        // p0 ← p1 ← … ← p9: p8 is eight hops from the root, p9 nine.
        write_fixture(tmp.path(), "agents/p0.md", "---\nname: P0\n---\nP0.\n");
        for i in 1..=9 {
            write_fixture(
                tmp.path(),
                &format!("agents/p{i}.md"),
                &format!("---\nname: P{i}\nextends: p{}\n---\nP{i}.\n", i - 1),
            );
        }
        let eight = get(&cfg, "p8", false).unwrap();
        assert!(
            eight.inheritance_error.is_none(),
            "{:?}",
            eight.inheritance_error
        );
        assert!(eight.system_prompt.starts_with("P0.\n\nP1.\n"));
        assert!(eight.system_prompt.ends_with("P7.\n\nP8.\n"));
        let nine = get(&cfg, "p9", false).unwrap();
        assert!(
            nine.inheritance_error
                .as_deref()
                .unwrap()
                .contains("deeper than 8 levels"),
            "{:?}",
            nine.inheritance_error
        );
        assert_eq!(nine.system_prompt, "P9.\n");
    }

    #[test]
    fn bundled_iii_lists_gets_copy_on_writes_and_falls_back() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());

        let rows = list_agents(&cfg).agents;
        let row = rows
            .iter()
            .find(|r| r.id == "iii")
            .expect("bundled base listed");
        assert!(row.builtin);
        assert_eq!(row.modified_at, "");
        assert!(row.inheritance_error.is_none());

        let got = get(&cfg, "iii", true).unwrap();
        assert!(got.builtin);
        assert!(got.system_prompt.starts_with(III_DOCTRINE_OPENER));
        assert_eq!(got.raw.as_deref(), crate::bundled::bundled_agent_raw("iii"));
        assert_eq!(got.modified_at, "");

        // Nothing on disk to delete yet.
        let err = delete_agent(&cfg, &AgentDeleteInput { id: "iii".into() }).unwrap_err();
        assert!(
            err.starts_with("D414 invalid_input:") && err.contains("bundled"),
            "got: {err}"
        );

        // Update copy-on-writes the local shadow …
        let local = tmp.path().join("agents/iii.md");
        let out = update_agent(
            &cfg,
            &AgentUpdateInput {
                id: "iii".into(),
                content: "---\nname: iii\ndescription: Mine.\n---\nMy own base.\n".into(),
                expected_sha256: None,
            },
        )
        .unwrap();
        assert_eq!(out.description, "Mine.");
        assert!(local.is_file());
        let got = get(&cfg, "iii", false).unwrap();
        assert!(!got.builtin);
        assert_eq!(got.system_prompt, "My own base.\n");
        assert!(
            !list_agents(&cfg)
                .agents
                .iter()
                .find(|r| r.id == "iii")
                .unwrap()
                .builtin
        );

        // … and deleting the shadow falls back to the bundled copy.
        delete_agent(&cfg, &AgentDeleteInput { id: "iii".into() }).unwrap();
        assert!(!local.exists());
        assert!(get(&cfg, "iii", false).unwrap().builtin);
    }

    #[test]
    fn unknown_skills_checks_the_inherited_filter() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "agents/base.md",
            "---\nname: Base\nskills:\n  - known/index\n  - ghost\n---\nBase.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/kid.md",
            "---\nname: Kid\nextends: base\n---\nKid.\n",
        );
        let cfg = cfg_for(tmp.path());
        let kid = get_agent(
            &cfg,
            AgentGetInput {
                id: "kid".into(),
                raw: None,
            },
            &[skill("known/index")],
        )
        .unwrap();
        assert_eq!(
            kid.skills,
            vec!["known/index".to_string(), "ghost".to_string()]
        );
        assert_eq!(kid.unknown_skills, vec!["ghost".to_string()]);
    }

    // ── preloaded functions ─────────────────────────────────────────────

    fn functions_req(id: &str, functions: &[&str]) -> AgentFunctionsInput {
        AgentFunctionsInput {
            id: id.into(),
            functions: functions.iter().map(|f| f.to_string()).collect(),
        }
    }

    #[test]
    fn functions_add_and_remove_edit_only_the_list() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        let original = "---\nname: Engineer\n# hand-written comment\nskills: [iii-sandbox]\ncolor: blue\n---\nYou write code.\n";
        write_fixture(tmp.path(), "agents/engineer.md", original);
        let file = tmp.path().join("agents/engineer.md");

        // Nothing declared yet.
        let got = get(&cfg, "engineer", false).unwrap();
        assert!(got.functions.is_empty());
        assert_eq!(
            list_agents(&cfg)
                .agents
                .iter()
                .find(|r| r.id == "engineer")
                .unwrap()
                .function_count,
            0
        );

        // Add: appended in request order, duplicates within the request
        // collapse, everything else in the file is byte-identical.
        let out = add_agent_functions(
            &cfg,
            &functions_req(
                "engineer",
                &["coder::tree", " coder::search ", "coder::tree"],
            ),
        )
        .unwrap();
        assert_eq!(out.functions, vec!["coder::tree", "coder::search"]);
        assert_eq!(out.added, vec!["coder::tree", "coder::search"]);
        assert!(out.removed.is_empty());
        assert!(!out.unchanged);
        let on_disk = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            on_disk,
            "---\nname: Engineer\n# hand-written comment\nskills: [iii-sandbox]\ncolor: blue\nfunctions:\n  - coder::tree\n  - coder::search\n---\nYou write code.\n"
        );
        assert_eq!(out.bytes, on_disk.len());

        // Re-adding a present id changes nothing and writes nothing.
        let before = std::fs::metadata(&file).unwrap().modified().unwrap();
        let out = add_agent_functions(&cfg, &functions_req("engineer", &["coder::tree"])).unwrap();
        assert!(out.unchanged);
        assert!(out.added.is_empty());
        assert_eq!(out.functions, vec!["coder::tree", "coder::search"]);
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            before
        );

        // Adding one more keeps the existing order and appends.
        let out =
            add_agent_functions(&cfg, &functions_req("engineer", &["coder::read-file"])).unwrap();
        assert_eq!(
            out.functions,
            vec!["coder::tree", "coder::search", "coder::read-file"]
        );
        assert_eq!(out.added, vec!["coder::read-file"]);

        // `get` and `list` serve the new list.
        let got = get(&cfg, "engineer", false).unwrap();
        assert_eq!(
            got.functions,
            vec!["coder::tree", "coder::search", "coder::read-file"]
        );
        assert!(
            got.unknown_functions.is_empty(),
            "engine-free core never marks unknown"
        );
        assert_eq!(
            list_agents(&cfg)
                .agents
                .iter()
                .find(|r| r.id == "engineer")
                .unwrap()
                .function_count,
            3
        );

        // Remove: absent ids are ignored, present ones go, order is kept.
        let out = remove_agent_functions(
            &cfg,
            &functions_req("engineer", &["coder::search", "never::there"]),
        )
        .unwrap();
        assert_eq!(out.functions, vec!["coder::tree", "coder::read-file"]);
        assert_eq!(out.removed, vec!["coder::search"]);
        assert!(out.added.is_empty());
        assert!(!out.unchanged);
        let out =
            remove_agent_functions(&cfg, &functions_req("engineer", &["never::there"])).unwrap();
        assert!(out.unchanged);

        // Removing the last ids drops the field entirely — the file is back
        // to its original bytes.
        remove_agent_functions(
            &cfg,
            &functions_req("engineer", &["coder::tree", "coder::read-file"]),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    }

    /// One edit of the `functions` of a profile whose frontmatter is `fm`:
    /// `+a::b` adds, `-a::b` removes. The frontmatter that is there then, or
    /// the refusal (and then the file is as it was).
    fn edited(fm: &str, edit: &str) -> Result<String, String> {
        let eol = if fm.contains("\r\n") { "\r\n" } else { "\n" };
        let (head, tail) = (
            format!("---{eol}"),
            format!("---{eol}Body.{eol}- not::mine{eol}"),
        );
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("agents/x.md");
        let text = format!("{head}{fm}{tail}");
        write_fixture(tmp.path(), "agents/x.md", &text);
        let (cfg, req) = (cfg_for(tmp.path()), functions_req("x", &[&edit[1..]]));
        let done = match &edit[..1] {
            "+" => add_agent_functions(&cfg, &req),
            _ => remove_agent_functions(&cfg, &req),
        };
        let now = std::fs::read_to_string(&file).unwrap();
        match done {
            Ok(out) => {
                assert_eq!(out.sha256, sha256_hex(now.as_bytes()));
                let inside = now.strip_prefix(&head).and_then(|n| n.strip_suffix(&tail));
                Ok(inside.expect("only the frontmatter changes").to_string())
            }
            Err(why) => {
                assert_eq!(now, text, "a refused edit writes nothing");
                Err(why)
            }
        }
    }

    /// Every form YAML has for a list, each edited right, with everything
    /// else (comments, quotes, order, line ends) byte for byte as it was.
    #[test]
    fn functions_edits_know_the_forms_of_a_list() {
        let cases = [
            // At the margin, after another list at the margin.
            (
                "name: X\nskills:\n- s\nfunctions:\n- a::b\n",
                "-a::b",
                "name: X\nskills:\n- s\n",
            ),
            (
                "name: X\nskills:\nfunctions:\n- a::b\n",
                "-a::b",
                "name: X\nskills:\n",
            ),
            (
                "name: X\nskills:\n- s\nfunctions:\n- a::b\n- c::d\ncolor: blue\n",
                "-a::b",
                "name: X\nskills:\n- s\nfunctions:\n- c::d\ncolor: blue\n",
            ),
            (
                "functions:\n- a::b\nskills:\n- s\nname: X\n",
                "+c::d",
                "functions:\n- a::b\n- c::d\nskills:\n- s\nname: X\n",
            ),
            // Comments at the margin, inside a list.
            (
                "name: X\nfunctions:\n- a::b\n# why\n- c::d\n",
                "+e::f",
                "name: X\nfunctions:\n- a::b\n# why\n- c::d\n- e::f\n",
            ),
            (
                "name: X\nfunctions:\n- a::b\n# why\n- c::d\n",
                "-c::d",
                "name: X\nfunctions:\n- a::b\n# why\n",
            ),
            (
                "name: X\nfunctions:\n  - a::b\n# why\n  - c::d\ncolor: blue\n",
                "-a::b",
                "name: X\nfunctions:\n# why\n  - c::d\ncolor: blue\n",
            ),
            // Comments beside, between and after the items; blank lines.
            (
                "functions: # known\n  - a::b # reads\n\n  # writes\n  - c::d # all\n\n# The look\nname: X\n",
                "+e::f",
                "functions: # known\n  - a::b # reads\n\n  # writes\n  - c::d # all\n  - e::f\n\n# The look\nname: X\n",
            ),
            (
                "functions: # known\n  - a::b # reads\n\n  # writes\n  - c::d # all\n\n# The look\nname: X\n",
                "-a::b",
                "functions: # known\n\n  # writes\n  - c::d # all\n\n# The look\nname: X\n",
            ),
            (
                "color: blue\nfunctions:\n  # reads\n  - a::b\n\n# The look\nname: X\n",
                "-a::b",
                "color: blue\n  # reads\n\n# The look\nname: X\n",
            ),
            // Other indents, items over two lines, the same id twice.
            (
                "name: X\nfunctions:\n    -   a::b\n    -   c::d\n",
                "+e::f",
                "name: X\nfunctions:\n    -   a::b\n    -   c::d\n    - e::f\n",
            ),
            (
                "name: X\nfunctions:\n- >-\n  a::b\n-\n  c::d\n",
                "-a::b",
                "name: X\nfunctions:\n-\n  c::d\n",
            ),
            (
                "name: X\nfunctions:\n  - a::b\n  - c::d\n  - a::b\n",
                "-a::b",
                "name: X\nfunctions:\n  - c::d\n",
            ),
            // Quotes.
            (
                "name: X\nfunctions:\n- \"a::b\"\n- 'c::d'\n",
                "-a::b",
                "name: X\nfunctions:\n- 'c::d'\n",
            ),
            (
                "name: X\nfunctions: [\"a::b\", 'c,d]#e' ] # known\n",
                "+e::f",
                "name: X\nfunctions: [\"a::b\", 'c,d]#e', e::f ] # known\n",
            ),
            // Flow lists stay flow lists.
            (
                "functions: [a::b, c::d]\nname: X\n",
                "-a::b",
                "functions: [c::d]\nname: X\n",
            ),
            (
                "name: X\nfunctions: [ a::b, c::d ]\nskills: [s]\n",
                "-c::d",
                "name: X\nfunctions: [ a::b ]\nskills: [s]\n",
            ),
            (
                "name: X\nfunctions: [a::b, c::d, a::b]\n",
                "-a::b",
                "name: X\nfunctions: [c::d]\n",
            ),
            (
                "name: X\nfunctions: [a::b,]\n",
                "+c::d",
                "name: X\nfunctions: [a::b, c::d,]\n",
            ),
            (
                "name: X\nskills: [s]\nfunctions: [a::b]\n",
                "-a::b",
                "name: X\nskills: [s]\n",
            ),
            (
                "name: X\nfunctions: [\n  a::b, # reads\n  # writes\n  c::d\n]\n",
                "+e::f",
                "name: X\nfunctions: [\n  a::b, # reads\n  # writes\n  c::d, e::f\n]\n",
            ),
            (
                "name: X\nfunctions: [\n  a::b, # reads\n  # writes\n  c::d\n]\n",
                "-a::b",
                "name: X\nfunctions: [\n  # writes\n  c::d\n]\n",
            ),
            (
                "name: X\nfunctions: [\n  # reads\n  a::b\n]\n",
                "-a::b",
                "name: X\nfunctions: [\n  # reads\n]\n",
            ),
            (
                "name: X\nfunctions:\n  [a::b,\n   c::d]\ncolor: blue\n",
                "-c::d",
                "name: X\nfunctions:\n  [a::b]\ncolor: blue\n",
            ),
            // Nothing in the list yet, or no list.
            (
                "name: X\nfunctions: []\n",
                "+a::b",
                "name: X\nfunctions: [a::b]\n",
            ),
            (
                "name: X\nfunctions:\ncolor: blue\n",
                "+a::b",
                "name: X\nfunctions:\n  - a::b\ncolor: blue\n",
            ),
            (
                "functions: # none yet\n# The look\nname: X\n",
                "+a::b",
                "functions: # none yet\n  - a::b\n# The look\nname: X\n",
            ),
            (
                "name: X\nskills:\n- s\n",
                "+a::b",
                "name: X\nskills:\n- s\nfunctions:\n  - a::b\n",
            ),
            (
                "name: X\ndescription: |\n  Two\n  lines\n",
                "+a::b",
                "name: X\ndescription: |\n  Two\n  lines\nfunctions:\n  - a::b\n",
            ),
            (
                "name: X\nfunctions::x: 1\n",
                "+a::b",
                "name: X\nfunctions::x: 1\nfunctions:\n  - a::b\n",
            ),
            // Text that looks like the field, inside another one.
            (
                "name: X\ndescription: |\n  functions:\n  - no::no\nfunctions:\n- a::b\n- c::d\n",
                "-c::d",
                "name: X\ndescription: |\n  functions:\n  - no::no\nfunctions:\n- a::b\n",
            ),
            // An anchor nobody uses.
            (
                "name: X\nfunctions: &known\n- a::b\n",
                "+c::d",
                "name: X\nfunctions: &known\n- a::b\n- c::d\n",
            ),
            (
                "name: X\nfunctions: &known [a::b]\n",
                "+c::d",
                "name: X\nfunctions: &known [a::b, c::d]\n",
            ),
        ];
        let mut wrong = Vec::new();
        for (before, edit, after) in cases {
            let crlf = |t: &str| t.replace('\n', "\r\n");
            for (before, after) in [
                (before.to_string(), after.to_string()),
                (crlf(before), crlf(after)),
            ] {
                match edited(&before, edit) {
                    Ok(now) if now == after => {}
                    other => wrong.push(format!(
                        "{edit} in {before:?}\n  got  {other:?}\n  want {after:?}"
                    )),
                }
            }
        }
        assert!(
            wrong.is_empty(),
            "{} wrong:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    /// What cannot be changed alone is refused, and the file stays as it was.
    #[test]
    fn functions_edits_refuse_what_would_change_something_else() {
        let cases = [
            // The list is another field's too.
            ("name: X\nfunctions: &f\n- a::b\nskills: *f\n", "+c::d"),
            ("name: X\nfunctions: &f [a::b, c::d]\nskills: *f\n", "-a::b"),
            ("name: X\nskills: &f [a::b]\nfunctions: *f\n", "+c::d"),
            ("name: X\nskills: &f [a::b]\nfunctions: *f\n", "-a::b"),
            (
                "name: X\nfunctions: [&i a::b, c::d]\nskills: [*i]\n",
                "-a::b",
            ),
            // Fields written in another way.
            ("name: X\n\"functions\": [a::b]\n", "+c::d"),
            ("{name: X, functions: [a::b]}\n", "+c::d"),
            ("{name: X}\n", "+c::d"),
            (" name: X\n functions:\n - a::b\n", "-a::b"),
            // The comment would become a line of the description.
            (
                "name: X\ndescription: |\n  Text\nfunctions:\n  # why\n  - a::b\n",
                "-a::b",
            ),
        ];
        for (before, edit) in cases {
            match edited(before, edit) {
                Err(why) => {
                    assert!(why.starts_with("D416 invalid_input:"), "{before:?}: {why}");
                    assert!(why.contains("Nothing was written"), "{before:?}: {why}");
                    assert!(
                        why.contains("directory::agents::update"),
                        "{before:?}: {why}"
                    );
                }
                Ok(now) => panic!("{edit} in {before:?} gave {now:?}"),
            }
        }
    }

    #[test]
    fn functions_edits_leave_a_file_without_a_last_line_end_so() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("agents/x.md");
        for (before, after) in [
            (
                "---\nname: X\nfunctions:\n- a::b\n---",
                "---\nname: X\nfunctions:\n- a::b\n- c::d\n---",
            ),
            (
                "---\nname: X\n---\nBody.",
                "---\nname: X\nfunctions:\n  - c::d\n---\nBody.",
            ),
        ] {
            write_fixture(tmp.path(), "agents/x.md", before);
            add_agent_functions(&cfg_for(tmp.path()), &functions_req("x", &["c::d"])).unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), after);
        }
    }

    #[test]
    fn functions_edits_reject_bad_input_and_unknown_profiles() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        write_fixture(tmp.path(), "agents/real.md", CAPTAIN);

        let err = add_agent_functions(&cfg, &functions_req("real", &[])).unwrap_err();
        assert!(err.starts_with("D416 invalid_input:"), "got: {err}");
        let err = add_agent_functions(&cfg, &functions_req("real", &["  "])).unwrap_err();
        assert!(err.starts_with("D416 invalid_input:"), "got: {err}");
        let err = add_agent_functions(&cfg, &functions_req("real", &["coder tree"])).unwrap_err();
        assert!(err.contains("whitespace"), "got: {err}");
        let err =
            remove_agent_functions(&cfg, &functions_req("reel", &["coder::tree"])).unwrap_err();
        assert!(
            err.starts_with("D410 not_found: agent profile"),
            "got: {err}"
        );
        // Nothing was written by the rejected calls.
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("agents/real.md")).unwrap(),
            CAPTAIN
        );
    }

    #[test]
    fn functions_inherit_additively_and_edits_stay_on_the_child() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        write_fixture(
            tmp.path(),
            "agents/base.md",
            "---\nname: Base\nfunctions:\n  - coder::tree\n  - coder::search\n---\nBase.\n",
        );
        write_fixture(
            tmp.path(),
            "agents/kid.md",
            "---\nname: Kid\nextends: base\n---\nKid.\n",
        );

        // Omitted on the child → the parent's list, and the count follows.
        let kid = get(&cfg, "kid", false).unwrap();
        assert_eq!(kid.functions, vec!["coder::tree", "coder::search"]);
        let rows = list_agents(&cfg).agents;
        assert_eq!(
            rows.iter().find(|r| r.id == "kid").unwrap().function_count,
            2
        );

        // Adding on the child edits the CHILD's own list, never the parent's
        // file; the resolved list is the union, parent first.
        let out = add_agent_functions(&cfg, &functions_req("kid", &["fp::pipe"])).unwrap();
        assert_eq!(
            out.functions,
            vec!["fp::pipe"],
            "the write output is the profile's OWN list"
        );
        assert_eq!(
            get(&cfg, "kid", false).unwrap().functions,
            vec!["coder::tree", "coder::search", "fp::pipe"],
            "resolved = parent's list, then the child's additions"
        );
        assert_eq!(
            list_agents(&cfg)
                .agents
                .iter()
                .find(|r| r.id == "kid")
                .unwrap()
                .function_count,
            3
        );
        // A repeat of a parent's id on the child is not rendered twice, and a
        // grandchild that declares nothing inherits the whole union.
        add_agent_functions(&cfg, &functions_req("kid", &["coder::tree"])).unwrap();
        write_fixture(
            tmp.path(),
            "agents/grandkid.md",
            "---\nname: Grandkid\nextends: kid\n---\nGrandkid.\n",
        );
        assert_eq!(
            get(&cfg, "grandkid", false).unwrap().functions,
            vec!["coder::tree", "coder::search", "fp::pipe"]
        );
        remove_agent_functions(&cfg, &functions_req("kid", &["coder::tree"])).unwrap();
        assert_eq!(
            get(&cfg, "base", false).unwrap().functions,
            vec!["coder::tree", "coder::search"]
        );
        // Emptying the child's own list falls back to the parent again.
        remove_agent_functions(&cfg, &functions_req("kid", &["fp::pipe"])).unwrap();
        assert_eq!(
            get(&cfg, "kid", false).unwrap().functions,
            vec!["coder::tree", "coder::search"]
        );
    }

    #[test]
    fn functions_add_on_bundled_profile_copy_on_writes_the_shadow() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = cfg_for(tmp.path());
        let local = tmp.path().join("agents/iii.md");

        // Removing from a bundled profile that declares nothing changes
        // nothing — and materializes nothing.
        let out = remove_agent_functions(&cfg, &functions_req("iii", &["coder::tree"])).unwrap();
        assert!(out.unchanged);
        assert!(!local.exists());

        let out = add_agent_functions(&cfg, &functions_req("iii", &["coder::tree"])).unwrap();
        assert_eq!(out.functions, vec!["coder::tree"]);
        assert!(local.is_file(), "the shadow file now exists");
        let got = get(&cfg, "iii", true).unwrap();
        assert!(!got.builtin);
        assert_eq!(got.functions, vec!["coder::tree"]);
        // The shadow is the bundled file plus the list — the doctrine body
        // travelled with it.
        assert!(got.system_prompt.starts_with(III_DOCTRINE_OPENER));
        assert!(got.raw.unwrap().contains("functions:\n  - coder::tree\n"));
    }

    #[test]
    fn unknown_ids_are_the_not_found_markers_and_the_unanswered() {
        let requested = vec![
            "coder::tree".to_string(),
            "nope::missing".to_string(),
            "silent::one".to_string(),
        ];
        let response = serde_json::json!({ "functions": [
            { "function_id": "coder::tree", "description": "Tree.", "request_schema": { "type": "object" } },
            { "function_id": "nope::missing", "error": "not_found" },
        ]});
        assert_eq!(
            unknown_ids_in_info_batch(&response, &requested),
            vec!["nope::missing".to_string(), "silent::one".to_string()]
        );
        // A malformed response marks nothing (warning semantics).
        assert!(unknown_ids_in_info_batch(&serde_json::json!({}), &requested).is_empty());
    }
}
