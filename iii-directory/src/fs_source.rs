//! Filesystem-backed sources for skills, system prompts, and agent profiles.
//!
//! Skills and system prompts are anchored at `skills_folder`; agent profiles
//! use the separate `agents_folder` from [`crate::config::SkillsConfig`].
//! Layout:
//!
//! ```text
//! <skills_folder>/
//!   <ns>/                       # one folder per download namespace
//!     index.md                  # → iii://<ns>/index
//!     SKILLS.md                 # → iii://<ns>/index   (alias of index.md)
//!     anything.md               # → iii://<ns>/anything
//!     deep/path.md              # → iii://<ns>/deep/path
//!     system-prompts/           # ← system prompts (YAML frontmatter required)
//!       reviewer.md
//! <agents_folder>/
//!   release-captain.md          # ← reusable agent profile
//! ```
//!
//! Files matched as skills become entries whose body is re-read from
//! disk on every resolve. The file system is the single source of
//! truth — nothing is ever cached or mirrored to iii-state.
//!
//! Public surface:
//!
//! - [`split_frontmatter`]            — minimal `---\n...\n---\n` parser.
//! - [`scan_skills`]                  — id-keyed listing of skill markdown files.
//! - [`scan_agents_skills`]           — shallow `<skill>/SKILL.md` listing of the read-only
//!   agents root (the `~/.agents/skills` convention).
//! - [`scan_system_prompts`]          — name-keyed listing of `*/system-prompts/*.md`.
//! - [`scan_agents`]                  — direct `<id>.md` listing of agent profiles.
//! - [`scan_agents_merged`]           — the same across roots (project `agents_folder`
//!   shadowing the read-only user-global `~/.iii/agents`), per id.
//! - [`read_body`]                    — cap-checked body read with frontmatter stripped.
//! - [`read_skill_with_frontmatter`]  — same caps as `read_body` plus a
//!   parsed `SkillFrontmatter` (title + type) so the skills reader can
//!   prefer the frontmatter title over a body H1 in one read.

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use crate::functions::prompts::validate_name;
use crate::functions::skills::{SKILL_BODY_MAX_BYTES, validate_id};

/// One filesystem-backed skill entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsSkill {
    pub id: String,
    pub abs_path: PathBuf,
}

/// One filesystem-backed system prompt. `description` is parsed from
/// frontmatter at scan time so list callers do not re-read every file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsPrompt {
    pub name: String,
    pub description: String,
    pub abs_path: PathBuf,
}

/// Diagnostic record for one file that failed to load. Surfaced via
/// boot-time logging so misconfigured layouts are easy to spot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkipReason {
    pub kind: SourceKind,
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Skill,
    SystemPrompt,
    Agent,
}

#[derive(Debug, Default, Deserialize)]
pub struct PromptFrontmatter {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

/// Parse the REQUIRED prompt frontmatter block out of raw file content.
/// Shared by [`scan_system_prompts`] (scan-time) and system-prompt updates
/// (write-time) so the two validations can't drift: a write that this
/// function rejects is exactly a file the next scan would skip.
pub fn parse_prompt_frontmatter(content: &str) -> Result<PromptFrontmatter, String> {
    let (fm_text, _) = split_frontmatter(content);
    let Some(fm_text) = fm_text else {
        return Err("missing YAML frontmatter (expected --- ... --- block at file start)".into());
    };
    serde_yaml_ng::from_str(fm_text).map_err(|e| format!("invalid frontmatter YAML: {e}"))
}

#[derive(Debug, Default, Clone, Deserialize)]
pub struct SkillFrontmatter {
    /// Optional human-readable title. When non-empty (after trim) the
    /// reader returns this verbatim instead of the first body `# H1`.
    #[serde(default)]
    pub title: Option<String>,
    /// Optional skill name — the key the `~/.agents/skills` convention
    /// (and most repo-bundled SKILL.md files) use instead of `title`.
    /// Used as a title fallback (title → name → body H1).
    #[serde(default)]
    pub name: Option<String>,
    /// Free-form classifier (e.g. `index`, `how-to`, `reference`).
    /// Renamed from the YAML key `type` to avoid the Rust reserved word.
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    /// Canonical bus function id this skill documents (e.g.
    /// `sandbox::create`). When present, surfaced verbatim by
    /// `directory::skills::list` / `::get` so a calling agent can tell
    /// the SKILL id (`sandbox/skills/sandbox/create`, the on-disk path)
    /// apart from the FUNCTION id (`sandbox::create`, what
    /// `agent_call` actually expects). Missing for index-type and
    /// reference-type skills that aren't 1:1 with a single function.
    #[serde(default)]
    pub function_id: Option<String>,
    /// Optional short description. When present and non-empty, preferred
    /// over the body first-paragraph as the teaser text in `list` rows.
    #[serde(default)]
    pub description: Option<String>,
    /// Whether model-facing indexes should omit this skill from invocation candidates.
    #[serde(default, rename = "disable-model-invocation")]
    pub disable_model_invocation: bool,
}

// ───────────────────────── pure helpers ──────────────────────────────

/// Recognize a YAML frontmatter block at the start of `content`. The
/// fence is `---` on its own line. Returns `(Some(yaml), body)` on
/// success and `(None, content)` if no frontmatter is present (or the
/// opening fence has no matching closer). The body is whatever follows
/// the closing fence's newline, byte-for-byte (no trim).
pub fn split_frontmatter(content: &str) -> (Option<&str>, &str) {
    let after_open = content
        .strip_prefix("---\n")
        .or_else(|| content.strip_prefix("---\r\n"));
    let Some(rest) = after_open else {
        return (None, content);
    };
    if let Some(idx) = rest.find("\n---\n") {
        return (Some(&rest[..idx]), &rest[idx + "\n---\n".len()..]);
    }
    if let Some(idx) = rest.find("\n---\r\n") {
        return (Some(&rest[..idx]), &rest[idx + "\n---\r\n".len()..]);
    }
    if let Some(stripped) = rest.strip_suffix("\n---") {
        return (Some(stripped), "");
    }
    if let Some(stripped) = rest.strip_suffix("\n---\r") {
        return (Some(stripped), "");
    }
    (None, content)
}

pub const SYSTEM_PROMPTS_SEGMENT: &str = "system-prompts";
pub const PROMPTS_SEGMENT: &str = "prompts";

/// Reserved path component used to classify agent entries in downloaded
/// bundles. Canonical profiles are scanned directly from `agents_folder`.
/// Unrelated to `agents_skills_folder` (`~/.agents/skills`), which is an
/// external-tool *skills* convention.
pub const AGENTS_SEGMENT: &str = "agents";

/// Classify one path (relative to a scan root) by its segments — the
/// single discriminator the scanner, the download classifier, and the
/// fs watcher all share. NOT an exhaustive match: a kind missing an arm
/// here silently falls through to `Skill`, so every new family must add
/// one. Precedence when a path carries several marker segments:
/// `system-prompts` > `prompts` > `agents`. Command-prompt paths are
/// intentionally ignored, including when they also contain `agents`.
pub fn classify_rel_path(rel: &Path) -> Option<SourceKind> {
    let has = |seg: &str| rel.components().any(|c| c.as_os_str() == seg);
    if has(SYSTEM_PROMPTS_SEGMENT) {
        Some(SourceKind::SystemPrompt)
    } else if has(PROMPTS_SEGMENT) {
        None
    } else if has(AGENTS_SEGMENT) {
        Some(SourceKind::Agent)
    } else {
        Some(SourceKind::Skill)
    }
}

/// Walk `base_dir` with the `**/*.md` glob and return every `.md` file
/// it finds. The function does not validate ids or read bodies — it's
/// just a directory traversal helper.
fn walk_markdown(base_dir: &Path) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    if !base_dir.exists() {
        return Ok(Vec::new());
    }
    let pattern = base_dir
        .join("**/*.md")
        .to_str()
        .ok_or_else(|| format!("non-UTF-8 path: {}", base_dir.display()))?
        .to_string();
    let entries = glob::glob(&pattern).map_err(|e| format!("invalid glob {pattern:?}: {e}"))?;
    let mut out = Vec::new();
    for entry in entries {
        let path = match entry {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %e, "glob entry error; skipping");
                continue;
            }
        };
        if !path.is_file() {
            continue;
        }
        let rel = match path.strip_prefix(base_dir) {
            Ok(r) => r.to_path_buf(),
            Err(_) => continue,
        };
        out.push((path, rel));
    }
    Ok(out)
}

/// Convert a `<skills_folder>`-relative path to a skill id.
///
/// Both `SKILLS.md` and `SKILL.md` (case-sensitive exact match on the
/// final path component) are treated as aliases for `index.md`, so
/// `<ns>/SKILLS.md` and `<ns>/SKILL.md` both produce the id
/// `<ns>/index`. The alias runs on the final path component only —
/// directories named `SKILLS` or `SKILL` are *not* renamed.
fn rel_to_id(rel: &Path) -> Result<String, String> {
    let rel_str = rel
        .to_str()
        .ok_or_else(|| format!("non-UTF-8 path: {}", rel.display()))?;
    let aliased = if let Some(parent) = rel.parent() {
        let is_index_alias = rel
            .file_name()
            .and_then(|s| s.to_str())
            .map(|n| n == "SKILLS.md" || n == "SKILL.md")
            .unwrap_or(false);
        if is_index_alias {
            let parent_str = parent.to_str().unwrap_or("");
            if parent_str.is_empty() {
                "index.md".to_string()
            } else {
                format!("{}/index.md", parent_str.replace('\\', "/"))
            }
        } else {
            rel_str.to_string()
        }
    } else {
        rel_str.to_string()
    };
    let stripped = aliased.strip_suffix(".md").unwrap_or(&aliased).to_string();
    Ok(stripped.replace('\\', "/"))
}

/// Scan every `*.md` under `skills_folder` (recursive) excluding files
/// with a `prompts/` segment in their relative path. Returns the
/// validated, deduped, lex-sorted list plus a parallel diagnostic list
/// of files that were rejected.
///
/// Rejection reasons:
///
/// - The derived id fails [`validate_id`] (uppercase, spaces, etc.).
/// - Two distinct files produce the same id (intra-fs duplicate).
pub fn scan_skills(skills_folder: &Path) -> (Vec<FsSkill>, Vec<SkipReason>) {
    let mut skills: Vec<FsSkill> = Vec::new();
    let mut skipped: Vec<SkipReason> = Vec::new();

    let entries = match walk_markdown(skills_folder) {
        Ok(v) => v,
        Err(e) => {
            skipped.push(SkipReason {
                kind: SourceKind::Skill,
                path: skills_folder.to_path_buf(),
                reason: e,
            });
            return (skills, skipped);
        }
    };

    for (abs, rel) in entries {
        if classify_rel_path(&rel) != Some(SourceKind::Skill) {
            continue;
        }
        let id = match rel_to_id(&rel) {
            Ok(s) => s,
            Err(e) => {
                skipped.push(SkipReason {
                    kind: SourceKind::Skill,
                    path: abs,
                    reason: e,
                });
                continue;
            }
        };
        if let Err(e) = validate_id(&id) {
            skipped.push(SkipReason {
                kind: SourceKind::Skill,
                path: abs,
                reason: format!("invalid id {id:?}: {e}"),
            });
            continue;
        }
        if let Some(existing) = skills.iter().find(|s| s.id == id) {
            if existing.abs_path != abs {
                skipped.push(SkipReason {
                    kind: SourceKind::Skill,
                    path: abs,
                    reason: format!(
                        "duplicate id {id:?} also produced by {}",
                        existing.abs_path.display()
                    ),
                });
            }
            continue;
        }
        skills.push(FsSkill { id, abs_path: abs });
    }

    skills.sort_by(|a, b| a.id.cmp(&b.id));
    (skills, skipped)
}

/// Scan system-prompt files (`system-prompts` path segment) under
/// `skills_folder`. Each match must have YAML frontmatter declaring at
/// least `description`; `name` is optional and overrides the
/// file-basename-derived default.
///
/// Rejection reasons mirror [`scan_skills`]: missing frontmatter,
/// invalid YAML, missing `description`, invalid prompt name, or a name
/// collision with another prompt.
pub fn scan_system_prompts(skills_folder: &Path) -> (Vec<FsPrompt>, Vec<SkipReason>) {
    let mut prompts: Vec<FsPrompt> = Vec::new();
    let mut skipped: Vec<SkipReason> = Vec::new();

    let entries = match walk_markdown(skills_folder) {
        Ok(v) => v,
        Err(e) => {
            skipped.push(SkipReason {
                kind: SourceKind::SystemPrompt,
                path: skills_folder.to_path_buf(),
                reason: e,
            });
            return (prompts, skipped);
        }
    };

    for (abs, rel) in entries {
        if classify_rel_path(&rel) != Some(SourceKind::SystemPrompt) {
            continue;
        }
        let content = match std::fs::read_to_string(&abs) {
            Ok(c) => c,
            Err(e) => {
                skipped.push(SkipReason {
                    kind: SourceKind::SystemPrompt,
                    path: abs,
                    reason: format!("read: {e}"),
                });
                continue;
            }
        };
        let fm = match parse_prompt_frontmatter(&content) {
            Ok(f) => f,
            Err(reason) => {
                skipped.push(SkipReason {
                    kind: SourceKind::SystemPrompt,
                    path: abs,
                    reason,
                });
                continue;
            }
        };

        // Prompt names are flat — fall back to the file stem when
        // frontmatter doesn't declare one.
        let derived = abs
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let name = fm
            .name
            .as_deref()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(derived);

        if let Err(e) = validate_name(&name) {
            skipped.push(SkipReason {
                kind: SourceKind::SystemPrompt,
                path: abs,
                reason: format!("invalid prompt name {name:?}: {e}"),
            });
            continue;
        }

        let description = match fm.description {
            Some(d) if !d.trim().is_empty() => d.trim().to_string(),
            _ => {
                skipped.push(SkipReason {
                    kind: SourceKind::SystemPrompt,
                    path: abs,
                    reason: "frontmatter missing non-empty `description`".into(),
                });
                continue;
            }
        };

        if let Some(existing) = prompts.iter().find(|p| p.name == name) {
            if existing.abs_path != abs {
                skipped.push(SkipReason {
                    kind: SourceKind::SystemPrompt,
                    path: abs,
                    reason: format!(
                        "duplicate name {name:?} also produced by {}",
                        existing.abs_path.display()
                    ),
                });
            }
            continue;
        }

        prompts.push(FsPrompt {
            name,
            description,
            abs_path: abs,
        });
    }

    prompts.sort_by(|a, b| a.name.cmp(&b.name));
    (prompts, skipped)
}

// ───────────────────────── agents family ─────────────────────────────

/// One filesystem-backed agent profile entry. Everything a `list` row
/// needs is parsed at scan time; only the body (the system prompt) is
/// re-read on `get`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsAgent {
    /// Flat id: the file stem, validated like a prompt name.
    pub name: String,
    /// Frontmatter `name` — the display name ("Release Captain").
    pub display_name: String,
    pub description: String,
    /// Emoji logo, verbatim from frontmatter. v1 is emoji-only.
    pub logo: Option<String>,
    /// Preloaded skill ids: skills whose bodies the harness pre-loads into the
    /// system prompt of every session running as this profile. Empty = none.
    /// Never a filter on the skills index.
    pub skills: Vec<String>,
    /// `skills_index: false`: sessions running as this profile start without
    /// the names-only `<available_skills>` index in their prompt (not the
    /// `directory::skills::index` function). Inherits nearest-wins through
    /// `extends`; preloaded `skills` still render. `None` = the default (on).
    pub skills_index: Option<bool>,
    /// Preloaded function ids: engine functions whose contracts the harness pre-loads into the
    /// system prompt of every session running as this profile — verbatim
    /// engine function ids such as `coder::tree`. Empty = none.
    pub functions: Vec<String>,
    /// `functions_policy:` — the ENFORCED function ceiling of sessions running
    /// as this profile (see [`AgentFunctionsPolicy`]). Unlike `functions` it
    /// limits what the session may dispatch. `None` = no ceiling.
    pub functions_policy: Option<AgentFunctionsPolicy>,
    /// Model id for sessions running as this agent (a router
    /// model id, e.g. `codex/gpt-5.4-mini`). `None` = the send decides.
    /// Stored verbatim — whether the id resolves is checked where it is
    /// used (the harness / the UI's model catalog), not at scan time,
    /// so an agent never fails to load over a retired model.
    pub model: Option<String>,
    /// Provider-native reasoning effort paired with `model` (for example
    /// `high` or `ultra`). Stored verbatim for the same reason as the model:
    /// the live model catalog is authoritative at use time.
    pub reasoning_effort: Option<String>,
    /// Harness subagent icon token (one of [`AGENT_ICON_TOKENS`]) for
    /// spawn display identities. `None` = caller picks.
    pub icon: Option<String>,
    /// Harness subagent color token (one of [`AGENT_COLOR_TOKENS`]) for
    /// display identities. `None` = neutral.
    pub color: Option<String>,
    /// Parent profile id (`extends:`), verbatim. Resolved where the profile
    /// is served (`directory::agents::*`), never at scan time: an unknown
    /// parent is a per-profile warning there, not a load failure here.
    pub extends: Option<String>,
    /// `hidden: true` keeps the profile out of the chat's new-session
    /// gallery; it stays listed here and runnable by id / `extends`.
    pub hidden: bool,
    /// Example request the chat shows in an EMPTY composer while this
    /// profile is selected (`composer_placeholder:`). Presentation only:
    /// never sent, never appended to the prompt, and PROFILE-LOCAL — it is
    /// not inherited through `extends`, so a child without its own example
    /// falls back to the UI's generic hint instead of a parent's. Plain
    /// text, whitespace collapsed, `None` when absent or blank.
    pub composer_placeholder: Option<String>,
    /// Composer run settings (`options:`), validated by
    /// [`validate_agent_options`]. PROFILE-LOCAL like `composer_placeholder`:
    /// never inherited through `extends`. Empty = none.
    pub options: Vec<AgentOption>,
    /// Empty for a profile bundled with the worker (`builtin`): the body
    /// lives in the binary, and there is no file to stat, edit in place, or
    /// delete.
    pub abs_path: PathBuf,
    /// Bundled with the worker — no file behind it until an update
    /// copy-on-writes the local shadow.
    pub builtin: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct AgentFrontmatter {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub logo: Option<String>,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub functions: Vec<String>,
    /// Present-but-null is an error, not "no policy": a mis-indented block
    /// must not parse as an unrestricted profile.
    #[serde(default, deserialize_with = "present")]
    pub functions_policy: Option<AgentFunctionsPolicy>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    /// Parent profile id: the resolved profile is the parent's resolved
    /// prompt followed by this file's body, and `skills` / `model` /
    /// `reasoning_effort` / `skills_index` / `functions_policy` fall back to
    /// the parent when omitted here.
    #[serde(default)]
    pub extends: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    /// `false` starts sessions without the skills index (see
    /// [`FsAgent::skills_index`]).
    #[serde(default)]
    pub skills_index: Option<bool>,
    /// Optional example request for the chat's empty composer (see
    /// [`FsAgent::composer_placeholder`]).
    #[serde(default)]
    pub composer_placeholder: Option<String>,
    /// Composer run settings (see [`FsAgent::options`]).
    #[serde(default)]
    pub options: Vec<AgentOption>,
}

/// A profile's enforced function policy (`functions_policy:`): the harness
/// narrows every session running as the profile to it — the send's
/// `options.functions` allow-list is intersected with `allow`, and `deny` is
/// added to the send's deny (deny wins). Same glob syntax as
/// `options.functions`. A missing `allow` keeps the send's allow-list (a
/// deny-only policy). Unknown keys are refused, so a typo such as `alow:`
/// makes the profile invalid instead of unrestricted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentFunctionsPolicy {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub allow: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deny: Vec<String>,
}

/// For an `Option` field: absent is `None` (via `#[serde(default)]`), any
/// present value — `null` included — must deserialize as `T`.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// The harness `SubagentIcon` closed token set — `harness::spawn`
/// rejects anything else, so writes validate against this list rather
/// than letting a typo fail every future spawn.
pub const AGENT_ICON_TOKENS: &[&str] = &[
    "agent", "code", "search", "terminal", "database", "test", "review", "docs", "design",
];

/// The harness `SubagentColor` closed token set. Keeping the directory
/// validator in lock-step means saved profiles always render in the console.
pub const AGENT_COLOR_TOKENS: &[&str] = &[
    "neutral", "blue", "purple", "teal", "green", "amber", "rose",
];

/// Max byte length for an emoji logo (a couple of emoji with modifiers).
pub const AGENT_LOGO_MAX_BYTES: usize = 16;

/// Max length, in characters after whitespace is collapsed, of a
/// `composer_placeholder`: one short example sentence that still reads in a
/// narrow pane or on a phone.
pub const AGENT_COMPOSER_PLACEHOLDER_MAX_CHARS: usize = 200;

/// One composer run setting a profile declares (`options:`). PROFILE-LOCAL like
/// `composer_placeholder`: never inherited through `extends`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct AgentOption {
    pub key: String,
    pub label: String,
    /// What the agent does when the person leaves this option at Default; shown on the Default row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_help: Option<String>,
    pub choices: Vec<AgentOptionChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct AgentOptionChoice {
    /// `""` is a real value (`budget_tokens=` = no limit). YAML `value:`, `~`, `null` and an omitted key read as `""`.
    #[serde(default, deserialize_with = "null_as_empty")]
    pub value: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
}

fn null_as_empty<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

/// Max options per profile, and max choices per option.
pub const AGENT_OPTIONS_MAX: usize = 8;
pub const AGENT_OPTION_LABEL_MAX_CHARS: usize = 40;
pub const AGENT_OPTION_HELP_MAX_CHARS: usize = 200;

/// The `options:` shape contract: keys `[a-z][a-z0-9_]{0,31}` and unique,
/// labels 1-40 chars, 1-8 choices, values `[A-Za-z0-9_.,:/@+-]{0,64}` and
/// unique per option (`""` allowed), help and default_help at most 200 chars. Values are
/// checked verbatim, never trimmed.
fn validate_agent_options(options: &[AgentOption]) -> Result<(), String> {
    if options.len() > AGENT_OPTIONS_MAX {
        return Err(format!("`options`: at most 8 (got {})", options.len()));
    }
    let label_ok = |label: &str| {
        !label.trim().is_empty() && label.chars().count() <= AGENT_OPTION_LABEL_MAX_CHARS
    };
    let mut keys = std::collections::HashSet::new();
    for AgentOption {
        key,
        label,
        default_help,
        choices,
    } in options
    {
        let key_ok = key.len() <= 32
            && key.starts_with(|c: char| c.is_ascii_lowercase())
            && key
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !key_ok {
            return Err(format!(
                "`options`: key {key:?} must match [a-z][a-z0-9_]{{0,31}}"
            ));
        }
        if !keys.insert(key.as_str()) {
            return Err(format!("`options`: duplicate key {key:?}"));
        }
        if !label_ok(label) {
            return Err(format!("`options` {key}: label must be 1-40 characters"));
        }
        if default_help
            .as_deref()
            .is_some_and(|h| h.chars().count() > AGENT_OPTION_HELP_MAX_CHARS)
        {
            return Err(format!("`options` {key}: default_help over 200 characters"));
        }
        if choices.is_empty() || choices.len() > AGENT_OPTIONS_MAX {
            return Err(format!(
                "`options` {key}: 1-8 choices (got {})",
                choices.len()
            ));
        }
        let mut values = std::collections::HashSet::new();
        for AgentOptionChoice { value, label, help } in choices {
            let value_ok = value.len() <= 64
                && value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.,:/@+-".contains(c));
            if !value_ok {
                return Err(format!(
                    "`options` {key}: value {value:?} must match [A-Za-z0-9_.,:/@+-]{{0,64}}"
                ));
            }
            if !values.insert(value.as_str()) {
                return Err(format!("`options` {key}: duplicate value {value:?}"));
            }
            if !label_ok(label) {
                return Err(format!(
                    "`options` {key}={value}: label must be 1-40 characters"
                ));
            }
            if help
                .as_deref()
                .is_some_and(|h| h.chars().count() > AGENT_OPTION_HELP_MAX_CHARS)
            {
                return Err(format!("`options` {key}={value}: help over 200 characters"));
            }
        }
    }
    Ok(())
}

/// Collapse every whitespace run (newlines included) to one space and trim;
/// blank means absent. The one normalization the scanner, the write paths,
/// and the length check share.
pub fn normalize_composer_placeholder(value: Option<&str>) -> Option<String> {
    let collapsed = value?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!collapsed.is_empty()).then_some(collapsed)
}

/// Parse and validate the REQUIRED agent frontmatter block. Shared by
/// [`scan_agents`] (scan-time) and `directory::agents::create` /
/// `::update` (write-time) so the two can't drift: a write this rejects
/// is exactly a file the next scan would skip.
///
/// Hard rules: frontmatter present and valid YAML, non-empty `name`,
/// valid emoji `logo` when present, a valid `options` block when present
/// (see [`validate_agent_options`]). `description` missing is an empty
/// string; `skills` entries are NOT shape-checked here —
/// an id that matches nothing surfaces as `unknown_*` on `get`, a
/// warning rather than a load failure.
pub fn parse_agent_frontmatter(content: &str) -> Result<AgentFrontmatter, String> {
    let (fm_text, _) = split_frontmatter(content);
    let Some(fm_text) = fm_text else {
        return Err("missing YAML frontmatter (expected --- ... --- block at file start)".into());
    };
    let fm: AgentFrontmatter =
        serde_yaml_ng::from_str(fm_text).map_err(|e| format!("invalid frontmatter YAML: {e}"))?;
    if fm.name.as_deref().map(str::trim).unwrap_or("").is_empty() {
        return Err("frontmatter missing non-empty `name`".into());
    }
    if let Some(logo) = fm.logo.as_deref() {
        validate_agent_logo(logo)?;
    }
    if let Some(icon) = fm.icon.as_deref().map(str::trim).filter(|i| !i.is_empty())
        && !AGENT_ICON_TOKENS.contains(&icon)
    {
        return Err(format!(
            "`icon` must be one of {} (got {icon:?})",
            AGENT_ICON_TOKENS.join(", ")
        ));
    }
    if let Some(color) = fm
        .color
        .as_deref()
        .map(str::trim)
        .filter(|color| !color.is_empty())
        && !AGENT_COLOR_TOKENS.contains(&color)
    {
        return Err(format!(
            "`color` must be one of {} (got {color:?})",
            AGENT_COLOR_TOKENS.join(", ")
        ));
    }
    for function_id in &fm.functions {
        validate_function_id(function_id, "functions")?;
    }
    if let Some(policy) = &fm.functions_policy {
        if policy.allow.is_none() && policy.deny.is_empty() {
            return Err("`functions_policy` must set `allow`, `deny` or both".into());
        }
        for function_id in policy.allow.iter().flatten().chain(&policy.deny) {
            validate_function_id(function_id, "functions_policy")?;
        }
    }
    if let Some(placeholder) = normalize_composer_placeholder(fm.composer_placeholder.as_deref()) {
        let chars = placeholder.chars().count();
        if chars > AGENT_COMPOSER_PLACEHOLDER_MAX_CHARS {
            return Err(format!(
                "`composer_placeholder` too long ({chars} characters; max \
                 {AGENT_COMPOSER_PLACEHOLDER_MAX_CHARS}) — one short example request"
            ));
        }
    }
    validate_agent_options(&fm.options)?;
    Ok(fm)
}

/// v1 logos are emoji only: short, no path characters, no whitespace.
pub fn validate_agent_logo(logo: &str) -> Result<(), String> {
    let logo = logo.trim();
    if logo.is_empty() {
        return Err("`logo` must be non-empty when present (emoji only)".into());
    }
    if logo.len() > AGENT_LOGO_MAX_BYTES {
        return Err(format!(
            "`logo` too long ({} bytes; max {AGENT_LOGO_MAX_BYTES}) — emoji only",
            logo.len()
        ));
    }
    if logo
        .chars()
        .any(|c| c == '/' || c == '\\' || c.is_whitespace())
    {
        return Err("`logo` may not contain path separators or whitespace — emoji only".into());
    }
    Ok(())
}

/// Function ids are stored verbatim (`worker::name`, or a bare id for the
/// few workers that register without a prefix). The only hard rule is the
/// one that makes an id unusable on the bus: non-empty and no whitespace.
/// Whether the id is REGISTERED is checked where it is used (`get` reports
/// `unknown_functions`, the harness skips ids the engine does not know) —
/// a profile never fails to load over a worker that is not running.
pub fn validate_function_id(function_id: &str, key: &str) -> Result<(), String> {
    let trimmed = function_id.trim();
    if trimmed.is_empty() {
        return Err(format!("`{key}` entries must be non-empty function ids"));
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(format!(
            "`{key}` entry {function_id:?} may not contain whitespace — one engine \
             function id per entry (e.g. `coder::tree`)"
        ));
    }
    Ok(())
}

/// Trim and dedupe a `functions` list, first occurrence wins — the order the
/// author wrote is the order the harness renders the contracts in.
pub(crate) fn normalize_function_ids(ids: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    ids.into_iter()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty() && seen.insert(id.clone()))
        .collect()
}

/// One YAML scalar for a list item: bare when YAML cannot misread it (ids
/// like `coder::tree` qualify — a `:` not followed by a space is plain
/// text), double-quoted JSON otherwise (valid YAML, round-trips exactly).
fn yaml_list_scalar(value: &str) -> String {
    let bare = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':'))
        && !value.starts_with(['-', '.', ':', '/'])
        && !value.ends_with(':');
    if bare {
        value.to_string()
    } else {
        serde_json::to_string(value).expect("a string always serializes")
    }
}

/// Rewrite ONE top-level string-list field of a frontmatter block, leaving
/// every other byte of the file — other keys, comments, the body — exactly
/// as it was. The field is written in block style (`key:` + `  - item`
/// lines), replacing the existing field in place whatever style it used,
/// appended to the block when absent, and removed entirely when `values`
/// is empty. Requires a frontmatter block (every agent profile has one).
/// This is what `directory::agents::functions::add` / `::remove` write
/// with, so a targeted edit never disturbs the rest of the author's file.
pub fn set_frontmatter_string_list(
    content: &str,
    key: &str,
    values: &[String],
) -> Result<String, String> {
    let (fm_text, body) = split_frontmatter(content);
    let Some(fm_text) = fm_text else {
        return Err("missing YAML frontmatter (expected --- ... --- block at file start)".into());
    };
    let eol = if content.starts_with("---\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines: Vec<String> = fm_text
        .split('\n')
        .map(|line| line.trim_end_matches('\r').to_string())
        .collect();
    // `key:` / `key :` at column 0 — never `key_other:`.
    let is_header = |line: &str| {
        line.strip_prefix(key)
            .is_some_and(|rest| rest.trim_start().starts_with(':'))
    };
    // The header plus its indented or blank continuation lines (block list
    // items, wrapped flow lists); trailing blank lines stay with the block.
    let range = lines.iter().position(|line| is_header(line)).map(|start| {
        let mut end = start + 1;
        while end < lines.len()
            && (lines[end].trim().is_empty() || lines[end].starts_with([' ', '\t']))
        {
            end += 1;
        }
        while end > start + 1 && lines[end - 1].trim().is_empty() {
            end -= 1;
        }
        (start, end)
    });
    let mut replacement: Vec<String> = Vec::new();
    if !values.is_empty() {
        replacement.push(format!("{key}:"));
        replacement.extend(
            values
                .iter()
                .map(|value| format!("  - {}", yaml_list_scalar(value))),
        );
    }
    match range {
        Some((start, end)) => {
            lines.splice(start..end, replacement);
        }
        None => lines.extend(replacement),
    }
    Ok(format!("---{eol}{}{eol}---{eol}{body}", lines.join(eol)))
}

/// Normalize parsed frontmatter into an [`FsAgent`] row — the one place the
/// trim / empty-means-absent rules live, shared by the scanner, the
/// profiles bundled with the worker, and the write paths (so a write
/// reports exactly what the next scan will serve).
pub(crate) fn agent_from_frontmatter(
    name: String,
    fm: AgentFrontmatter,
    abs_path: PathBuf,
    builtin: bool,
) -> FsAgent {
    fn trimmed(value: Option<String>) -> Option<String> {
        value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    }
    FsAgent {
        name,
        display_name: fm.name.as_deref().unwrap_or("").trim().to_string(),
        description: fm
            .description
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string(),
        logo: fm.logo.map(|l| l.trim().to_string()),
        skills: fm.skills,
        skills_index: fm.skills_index,
        functions: normalize_function_ids(fm.functions),
        functions_policy: fm.functions_policy.map(|p| AgentFunctionsPolicy {
            allow: p.allow.map(normalize_function_ids),
            deny: normalize_function_ids(p.deny),
        }),
        model: trimmed(fm.model),
        reasoning_effort: trimmed(fm.reasoning_effort),
        icon: trimmed(fm.icon),
        color: trimmed(fm.color),
        extends: trimmed(fm.extends),
        hidden: fm.hidden,
        composer_placeholder: normalize_composer_placeholder(fm.composer_placeholder.as_deref()),
        options: fm.options,
        abs_path,
        builtin,
    }
}

/// Scan direct `*.md` agent profiles under `root`. Nested Markdown is
/// ignored; profile ids come from the file stem and are validated by
/// [`validate_name`].
pub fn scan_agents(root: &Path) -> (Vec<FsAgent>, Vec<SkipReason>) {
    let mut agents: Vec<FsAgent> = Vec::new();
    let mut skipped: Vec<SkipReason> = Vec::new();

    let entries = match walk_markdown(root) {
        Ok(v) => v,
        Err(e) => {
            skipped.push(SkipReason {
                kind: SourceKind::Agent,
                path: root.to_path_buf(),
                reason: e,
            });
            return (agents, skipped);
        }
    };

    for (abs, rel) in entries {
        if rel.components().count() != 1 {
            continue;
        }
        let mut skip = |reason: String| {
            skipped.push(SkipReason {
                kind: SourceKind::Agent,
                path: abs.clone(),
                reason,
            });
        };
        let content = match std::fs::read_to_string(&abs) {
            Ok(c) => c,
            Err(e) => {
                skip(format!("read: {e}"));
                continue;
            }
        };
        let fm = match parse_agent_frontmatter(&content) {
            Ok(f) => f,
            Err(reason) => {
                skip(reason);
                continue;
            }
        };
        let name = abs
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if let Err(e) = validate_name(&name) {
            skip(format!("invalid agent profile id {name:?}: {e}"));
            continue;
        }
        agents.push(agent_from_frontmatter(name, fm, abs, false));
    }

    agents.sort_by(|a, b| a.name.cmp(&b.name));
    (agents, skipped)
}

/// Merged agent-profile scan across roots in precedence order: an id served
/// by an earlier root shadows the same id in the later ones (project
/// `agents_folder` > user-global `~/.iii/agents`). A missing root scans as
/// empty ([`walk_markdown`] contract), so the global root is purely
/// opt-in-by-existence.
pub fn scan_agents_merged(roots: &[PathBuf]) -> (Vec<FsAgent>, Vec<SkipReason>) {
    let mut merged: Vec<FsAgent> = Vec::new();
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut all_skipped: Vec<SkipReason> = Vec::new();
    for root in roots {
        let (agents, skipped) = scan_agents(root);
        for agent in agents {
            if taken.insert(agent.name.clone()) {
                merged.push(agent);
            }
        }
        all_skipped.extend(skipped);
    }
    merged.sort_by(|a, b| a.name.cmp(&b.name));
    (merged, all_skipped)
}

/// Read a fs entry's body fresh from disk, strip any leading
/// frontmatter, and enforce the same 256 KiB cap as the registry
/// previously did. The cap is checked against the raw file size so a
/// file with large frontmatter can't pass one path and fail the other.
/// Empty-after-strip bodies are an error so the resolver returns a
/// clear "not found" rather than serving an empty resource.
pub fn read_body(abs_path: &Path) -> Result<String, String> {
    let (_, body) = read_skill_with_frontmatter(abs_path)?;
    Ok(body)
}

/// Read a file's FULL raw content (frontmatter block included) with the
/// same size cap as [`read_skill_with_frontmatter`]. Serves the `raw: true`
/// read path so editors can round-trip the exact on-disk file; unlike the
/// body readers it accepts an empty-after-frontmatter body (the raw form
/// is for editing, not serving).
pub fn read_raw(abs_path: &Path) -> Result<String, String> {
    let raw = std::fs::read_to_string(abs_path)
        .map_err(|e| format!("read {}: {e}", abs_path.display()))?;
    if raw.len() > SKILL_BODY_MAX_BYTES {
        return Err(format!(
            "file {} is too large ({} bytes; max {SKILL_BODY_MAX_BYTES})",
            abs_path.display(),
            raw.len()
        ));
    }
    Ok(raw)
}

/// Like [`read_body`] but also returns the parsed [`SkillFrontmatter`].
/// Files without a frontmatter block (or with malformed YAML) still
/// succeed and yield `SkillFrontmatter::default()` so the read path
/// keeps working for plain markdown — only the size cap and the
/// empty-body rule are hard errors. Callers use the returned title /
/// type to fill in the corresponding `directory::skills::*` response
/// fields without re-reading the file.
pub fn read_skill_with_frontmatter(abs_path: &Path) -> Result<(SkillFrontmatter, String), String> {
    let raw = std::fs::read_to_string(abs_path)
        .map_err(|e| format!("read {}: {e}", abs_path.display()))?;
    if raw.len() > SKILL_BODY_MAX_BYTES {
        return Err(format!(
            "file {} is too large ({} bytes; max {SKILL_BODY_MAX_BYTES})",
            abs_path.display(),
            raw.len()
        ));
    }
    let (fm_text, body) = split_frontmatter(&raw);
    let trimmed = body.trim_matches('\n');
    if trimmed.is_empty() {
        return Err(format!("file {} has empty body", abs_path.display()));
    }
    let fm = fm_text
        .and_then(|t| serde_yaml_ng::from_str::<SkillFrontmatter>(t).ok())
        .unwrap_or_default();
    Ok((fm, body.to_string()))
}

/// Top-level namespace directories under `root`. Returns a sorted,
/// deduped list of directory names.
pub(crate) fn top_level_namespaces(root: &Path) -> Vec<String> {
    let mut ns = Vec::new();
    let entries = match std::fs::read_dir(root) {
        Ok(e) => e,
        Err(_) => return ns,
    };
    for entry in entries.flatten() {
        if entry.path().is_dir()
            && let Some(name) = entry.file_name().to_str()
        {
            ns.push(name.to_string());
        }
    }
    ns.sort();
    ns.dedup();
    ns
}

/// Merged scan of skills from a global root and a local root.
///
/// **Whole-namespace local override**: for any top-level namespace
/// directory present under `local_root` (mere existence of the
/// directory is enough), that namespace's skills come ONLY from
/// `local_root`; all other namespaces come from `global_root`.
/// Downloads always write the global root.
///
/// ```text
///   global_root/
///     worker-a/   ← global (no local override)
///     worker-b/   ← shadowed by local
///   local_root/
///     worker-b/   ← takes over entirely
///     worker-c/   ← local-only namespace
/// ```
pub fn scan_skills_merged(
    global_root: &Path,
    local_root: &Path,
) -> (Vec<FsSkill>, Vec<SkipReason>) {
    scan_skills_merged_with_kits(global_root, local_root, &[])
}

/// [`scan_skills_merged`] aware of installed kits. A kit's skills live
/// under the TWO-segment namespace `<handle>/<kit>` (`kit_namespaces`, from
/// `kits.lock`), so its local override is `<local_root>/<handle>/<kit>/` and
/// shadows that kit only — never the handle's other kits. A kit's install
/// directory that happens to sit inside `local_root` (the default
/// `local_skills_folder` is `skills/iii`, so a kit by handle `iii` installs
/// there) is the kit itself, not a local override.
pub fn scan_skills_merged_with_kits(
    global_root: &Path,
    local_root: &Path,
    kit_namespaces: &[String],
) -> (Vec<FsSkill>, Vec<SkipReason>) {
    let kit_dirs: Vec<PathBuf> = kit_namespaces
        .iter()
        .map(|ns| global_root.join(ns))
        .collect();
    let in_kit_dir = |path: &Path| kit_dirs.iter().any(|d| path.starts_with(d));
    let handles: Vec<&str> = kit_namespaces
        .iter()
        .filter_map(|ns| ns.split('/').next())
        .collect();

    // Whole namespaces (worker-style) and kit namespaces overridden locally.
    let mut local_ns: Vec<String> = Vec::new();
    let mut local_kit_ns: Vec<String> = Vec::new();
    for top in top_level_namespaces(local_root) {
        let dir = local_root.join(&top);
        if handles.contains(&top.as_str()) {
            for ns in kit_namespaces {
                if ns.split('/').next() == Some(top.as_str()) {
                    let override_dir = local_root.join(ns);
                    if override_dir.is_dir() && !in_kit_dir(&override_dir) {
                        local_kit_ns.push(ns.clone());
                    }
                }
            }
            continue;
        }
        if in_kit_dir(&dir) || kit_dirs.iter().any(|d| d.starts_with(&dir)) {
            continue;
        }
        local_ns.push(top);
    }
    let shadowed = |id: &str| -> bool {
        let mut segs = id.split('/');
        let top = segs.next().unwrap_or("");
        if local_ns.iter().any(|ns| ns == top) {
            return true;
        }
        match segs.next() {
            Some(second) if id.matches('/').count() >= 2 => {
                let two = format!("{top}/{second}");
                local_kit_ns.contains(&two)
            }
            _ => false,
        }
    };

    // Scan global, filtering out namespaces that are shadowed locally.
    let (global_skills, mut global_skipped) = scan_skills(global_root);
    let global_filtered: Vec<FsSkill> = global_skills
        .into_iter()
        .filter(|s| !shadowed(&s.id))
        .collect();

    // Also filter global skipped diagnostics for shadowed namespaces.
    global_skipped.retain(|s| {
        let rel = s
            .path
            .strip_prefix(global_root)
            .ok()
            .and_then(|p| p.components().next())
            .and_then(|c| c.as_os_str().to_str())
            .unwrap_or("");
        !local_ns.contains(&rel.to_string())
    });

    // Scan local; a kit's own install directory is not an override.
    let (local_skills, mut local_skipped) = scan_skills(local_root);
    let local_skills: Vec<FsSkill> = local_skills
        .into_iter()
        .filter(|s| !in_kit_dir(&s.abs_path))
        .collect();
    local_skipped.retain(|s| !in_kit_dir(&s.path));

    // Merge: local skills first (they won any shadowed namespace),
    // then global-only namespaces. Re-sort by id for deterministic order.
    // Namespace shadowing never covers ROOT-LEVEL files (`index.md` in both
    // roots is the same id `index`), so dedupe by id too — the stable sort
    // keeps the local row first, and the local row wins.
    let mut merged = local_skills;
    merged.extend(global_filtered);
    merged.sort_by(|a, b| a.id.cmp(&b.id));
    merged.dedup_by(|later, earlier| later.id == earlier.id);

    let mut all_skipped = global_skipped;
    all_skipped.extend(local_skipped);

    (merged, all_skipped)
}

/// Shallow scan of a read-only agents skills root (the `~/.agents/skills`
/// convention: one directory per installed skill, each containing a
/// `SKILL.md` plus arbitrary support payload such as `reference/` and
/// `scripts/`).
///
/// Deliberately NOT a `**/*.md` glob: only `<dir>/SKILL.md` is picked up
/// (id `<dir>/index`, per the [`rel_to_id`] alias), so a skill's support
/// docs never flood `directory::skills::list`. A missing or unreadable
/// root is silently empty.
///
/// A folder with a kit's marker is left out: kits copy skills to
/// `~/.agents/skills` for the other coding agents on the machine
/// (`kit_agents_skills_folder`), and a project already sees its own kits'
/// skills under `skills/<handle>/<kit>/`. Listing the copy would show each
/// of them twice, and show it to projects that never installed the kit.
pub fn scan_agents_skills(agents_root: &Path) -> (Vec<FsSkill>, Vec<SkipReason>) {
    let mut skills: Vec<FsSkill> = Vec::new();
    let mut skipped: Vec<SkipReason> = Vec::new();

    let entries = match std::fs::read_dir(agents_root) {
        Ok(e) => e,
        Err(_) => return (skills, skipped),
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let abs = dir.join("SKILL.md");
        if !abs.is_file() || dir.join(crate::kits::claude::MARKER_FILE).is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            skipped.push(SkipReason {
                kind: SourceKind::Skill,
                path: abs,
                reason: "non-UTF-8 directory name".into(),
            });
            continue;
        };
        let id = format!("{name}/index");
        if let Err(e) = validate_id(&id) {
            skipped.push(SkipReason {
                kind: SourceKind::Skill,
                path: abs,
                reason: format!("invalid id {id:?}: {e}"),
            });
            continue;
        }
        skills.push(FsSkill { id, abs_path: abs });
    }

    skills.sort_by(|a, b| a.id.cmp(&b.id));
    (skills, skipped)
}

/// Namespaces the agents root ACTUALLY serves: the top segment of every
/// [`scan_agents_skills`] entry, i.e. only directories carrying a valid
/// `SKILL.md`. Deliberately narrower than [`top_level_namespaces`] — a
/// stray skill-less directory under `~/.agents/skills` must neither
/// exempt a namespace from `filter_unregistered` nor reserve it against
/// `directory::skills::create`.
pub fn agents_namespaces(agents_root: &Path) -> Vec<String> {
    let (skills, _skipped) = scan_agents_skills(agents_root);
    let mut ns: Vec<String> = skills
        .into_iter()
        .filter_map(|s| s.id.split('/').next().map(str::to_string))
        .collect();
    ns.dedup(); // scan output is id-sorted, so dups are adjacent
    ns
}

/// Append non-shadowed agents-root skills to an already-resolved visible
/// set. Same whole-namespace override semantics as [`scan_skills_merged`],
/// one tier lower, applied cumulatively across `agents_roots` in precedence
/// order: a top-level namespace directory present under `local_root` or
/// `global_root` shadows that namespace in every agents root, and a
/// namespace SERVED by an earlier agents root shadows it in the later ones
/// (local > global > project agents > user-global agents).
pub fn merge_agents_roots(
    visible: Vec<FsSkill>,
    global_root: &Path,
    local_root: &Path,
    agents_roots: &[PathBuf],
) -> (Vec<FsSkill>, Vec<SkipReason>) {
    let mut shadow_ns = top_level_namespaces(local_root);
    shadow_ns.extend(top_level_namespaces(global_root));
    shadow_ns.sort();
    shadow_ns.dedup();

    let mut merged = visible;
    let mut all_skipped: Vec<SkipReason> = Vec::new();
    for agents_root in agents_roots {
        let (agents_skills, mut skipped) = scan_agents_skills(agents_root);
        let mut served: Vec<String> = Vec::new();
        merged.extend(agents_skills.into_iter().filter(|s| {
            let top_seg = s.id.split('/').next().unwrap_or("");
            if shadow_ns.contains(&top_seg.to_string()) {
                return false;
            }
            served.push(top_seg.to_string());
            true
        }));
        skipped.retain(|s| {
            let top_seg = s
                .path
                .strip_prefix(agents_root)
                .ok()
                .and_then(|p| p.components().next())
                .and_then(|c| c.as_os_str().to_str())
                .unwrap_or("");
            !shadow_ns.contains(&top_seg.to_string())
        });
        all_skipped.extend(skipped);
        // Namespaces this root serves shadow the remaining (lower-precedence)
        // agents roots, mirroring the managed-root tiers above.
        shadow_ns.extend(served);
        shadow_ns.sort();
        shadow_ns.dedup();
    }
    merged.sort_by(|a, b| a.id.cmp(&b.id));
    (merged, all_skipped)
}

/// Merged scan of system prompts from a global root and a local root.
///
/// Same whole-namespace override semantics as [`scan_skills_merged`].
pub fn scan_system_prompts_merged(
    global_root: &Path,
    local_root: &Path,
) -> (Vec<FsPrompt>, Vec<SkipReason>) {
    let local_ns = top_level_namespaces(local_root);

    let (global_prompts, mut global_skipped) = scan_system_prompts(global_root);
    let global_filtered: Vec<FsPrompt> = global_prompts
        .into_iter()
        .filter(|p| {
            // System-prompt paths are under <ns>/system-prompts/<name>.md; the namespace
            // is inferred from the abs_path relative to global_root.
            let top_seg = p
                .abs_path
                .strip_prefix(global_root)
                .ok()
                .and_then(|r| r.components().next())
                .and_then(|c| c.as_os_str().to_str())
                .unwrap_or("");
            !local_ns.contains(&top_seg.to_string())
        })
        .collect();

    global_skipped.retain(|s| {
        let rel = s
            .path
            .strip_prefix(global_root)
            .ok()
            .and_then(|p| p.components().next())
            .and_then(|c| c.as_os_str().to_str())
            .unwrap_or("");
        !local_ns.contains(&rel.to_string())
    });

    let (local_prompts, local_skipped) = scan_system_prompts(local_root);

    let mut merged = local_prompts;
    merged.extend(global_filtered);
    merged.sort_by(|a, b| a.name.cmp(&b.name));

    let mut all_skipped = global_skipped;
    all_skipped.extend(local_skipped);

    (merged, all_skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_fixture(dir: &Path, rel: &str, contents: &str) {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, contents).unwrap();
    }

    // ── set_frontmatter_string_list ──────────────────────────────────

    #[test]
    fn string_list_rewrite_inserts_replaces_and_removes_in_place() {
        let original = "---\nname: X\n# keep me\nskills: [a, b]\ncolor: blue\n---\nBody.\n";
        // Absent → appended to the block, block style, body untouched.
        let added = set_frontmatter_string_list(
            original,
            "functions",
            &["coder::tree".to_string(), "needs#quote".to_string()],
        )
        .unwrap();
        assert_eq!(
            added,
            "---\nname: X\n# keep me\nskills: [a, b]\ncolor: blue\nfunctions:\n  - coder::tree\n  - \"needs#quote\"\n---\nBody.\n"
        );
        let fm = parse_agent_frontmatter(&added).unwrap();
        assert_eq!(fm.skills, vec!["a", "b"]);
        assert_eq!(fm.functions, vec!["coder::tree", "needs#quote"]);

        // Present (block style) → replaced in place, neighbours untouched.
        let replaced =
            set_frontmatter_string_list(&added, "functions", &["fp::pipe".to_string()]).unwrap();
        assert_eq!(
            replaced,
            "---\nname: X\n# keep me\nskills: [a, b]\ncolor: blue\nfunctions:\n  - fp::pipe\n---\nBody.\n"
        );
        // Present (flow style, mid-block) → replaced in place too.
        let flow = set_frontmatter_string_list(&replaced, "skills", &["c".to_string()]).unwrap();
        assert_eq!(
            flow,
            "---\nname: X\n# keep me\nskills:\n  - c\ncolor: blue\nfunctions:\n  - fp::pipe\n---\nBody.\n"
        );
        // Empty → the field disappears.
        let removed = set_frontmatter_string_list(&flow, "functions", &[]).unwrap();
        assert_eq!(
            removed,
            "---\nname: X\n# keep me\nskills:\n  - c\ncolor: blue\n---\nBody.\n"
        );
        // A key that merely shares a prefix is not the field.
        let prefixed = "---\nname: X\nfunctions_extra: [z]\n---\n";
        let out =
            set_frontmatter_string_list(prefixed, "functions", &["a::b".to_string()]).unwrap();
        assert_eq!(
            out,
            "---\nname: X\nfunctions_extra: [z]\nfunctions:\n  - a::b\n---\n"
        );
        assert!(set_frontmatter_string_list("no frontmatter\n", "functions", &[]).is_err());
    }

    #[test]
    fn agent_functions_are_validated_trimmed_and_deduped() {
        let fm = parse_agent_frontmatter(
            "---\nname: X\nfunctions:\n  - coder::tree\n  - \" coder::search \"\n  - coder::tree\n---\n",
        )
        .unwrap();
        let agent = agent_from_frontmatter("x".into(), fm, PathBuf::from("/x.md"), false);
        assert_eq!(agent.functions, vec!["coder::tree", "coder::search"]);

        let err = parse_agent_frontmatter("---\nname: X\nfunctions: [\"coder tree\"]\n---\n")
            .unwrap_err();
        assert!(err.contains("whitespace"), "got: {err}");
        let err = parse_agent_frontmatter("---\nname: X\nfunctions: [\"\"]\n---\n").unwrap_err();
        assert!(err.contains("non-empty"), "got: {err}");
        // Absent stays an empty list — never a load failure.
        let fm = parse_agent_frontmatter("---\nname: X\n---\n").unwrap();
        assert!(fm.functions.is_empty());
    }

    /// The enforced policy fails closed: every shape that would otherwise
    /// read as "no policy" or "unrestricted" makes the profile invalid.
    #[test]
    fn agent_functions_policy_is_strict_trimmed_and_deduped() {
        let fm = parse_agent_frontmatter(
            "---\nname: X\nfunctions_policy:\n  allow: [state::get, \" state::get \", \"coder::*\"]\n  deny: [shell::exec]\n---\n",
        )
        .unwrap();
        let agent = agent_from_frontmatter("x".into(), fm, PathBuf::from("/x.md"), false);
        assert_eq!(
            agent.functions_policy,
            Some(AgentFunctionsPolicy {
                allow: Some(vec!["state::get".into(), "coder::*".into()]),
                deny: vec!["shell::exec".into()],
            })
        );
        // Deny-only keeps `allow` absent (the send's allow-list stays).
        let fm =
            parse_agent_frontmatter("---\nname: X\nfunctions_policy:\n  deny: [shell::*]\n---\n")
                .unwrap();
        assert_eq!(fm.functions_policy.unwrap().allow, None);
        // An explicit empty allow is kept: the profile may call nothing.
        let fm =
            parse_agent_frontmatter("---\nname: X\nfunctions_policy:\n  allow: []\n---\n").unwrap();
        assert_eq!(fm.functions_policy.unwrap().allow, Some(Vec::new()));
        // A bare `allow:` is that same empty list, never "no allow".
        let fm =
            parse_agent_frontmatter("---\nname: X\nfunctions_policy:\n  allow:\n---\n").unwrap();
        assert_eq!(fm.functions_policy.unwrap().allow, Some(Vec::new()));
        assert!(
            parse_agent_frontmatter("---\nname: X\n---\n")
                .unwrap()
                .functions_policy
                .is_none()
        );

        for (bad, needle) in [
            ("functions_policy:\n  alow: [a::b]", "alow"),
            ("functions_policy:", "functions_policy"),
            ("functions_policy: {}", "must set"),
            ("functions_policy:\n  allow: [\"a b\"]", "whitespace"),
            ("functions_policy:\n  deny: [\"\"]", "non-empty"),
            ("functions_policy:\n  allow: [*]", "invalid frontmatter"),
        ] {
            let err =
                parse_agent_frontmatter(&format!("---\nname: X\n{bad}\n---\n")).expect_err(bad);
            assert!(err.contains(needle), "{bad}: {err}");
        }
    }

    // ── split_frontmatter ────────────────────────────────────────────

    #[test]
    fn split_no_frontmatter() {
        let (fm, body) = split_frontmatter("# Title\nbody\n");
        assert!(fm.is_none());
        assert_eq!(body, "# Title\nbody\n");
    }

    #[test]
    fn split_frontmatter_with_body() {
        let (fm, body) = split_frontmatter("---\nname: open-pr\n---\nThe body.\n");
        assert_eq!(fm, Some("name: open-pr"));
        assert_eq!(body, "The body.\n");
    }

    #[test]
    fn split_frontmatter_only_no_body() {
        let (fm, body) = split_frontmatter("---\nname: x\ndescription: y\n---\n");
        assert_eq!(fm, Some("name: x\ndescription: y"));
        assert_eq!(body, "");
    }

    #[test]
    fn split_frontmatter_eof_fence_no_trailing_newline() {
        let (fm, body) = split_frontmatter("---\nfoo: bar\n---");
        assert_eq!(fm, Some("foo: bar"));
        assert_eq!(body, "");
    }

    #[test]
    fn split_frontmatter_unclosed_falls_back() {
        let content = "---\nname: x\nbody without closing fence\n";
        let (fm, body) = split_frontmatter(content);
        assert!(fm.is_none());
        assert_eq!(body, content);
    }

    #[test]
    fn split_frontmatter_must_start_at_byte_zero() {
        let content = "# header\n---\nname: x\n---\nbody\n";
        let (fm, body) = split_frontmatter(content);
        assert!(fm.is_none());
        assert_eq!(body, content);
    }

    #[test]
    fn split_frontmatter_handles_crlf() {
        let (fm, body) = split_frontmatter("---\r\nname: x\r\n---\r\nbody\r\n");
        assert_eq!(fm, Some("name: x\r"));
        assert_eq!(body, "body\r\n");
    }

    // ── scan_skills ──────────────────────────────────────────────────

    #[test]
    fn scan_skills_basic_nested() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(tmp.path(), "ns/a.md", "# A\n");
        write_fixture(tmp.path(), "ns/sub/b.md", "# B\n");
        write_fixture(tmp.path(), "ns/sub/deep/c.md", "# C\n");

        let (skills, skipped) = scan_skills(tmp.path());
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");
        let ids: Vec<_> = skills.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["ns/a", "ns/sub/b", "ns/sub/deep/c"]);
    }

    #[test]
    fn scan_skills_excludes_prompts_segment() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(tmp.path(), "ns/skill.md", "# Skill\n");
        write_fixture(
            tmp.path(),
            "ns/prompts/p.md",
            "---\ndescription: x\n---\nb\n",
        );

        let (skills, skipped) = scan_skills(tmp.path());
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");
        let ids: Vec<_> = skills.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["ns/skill"]);
    }

    #[test]
    fn scan_skills_rejects_invalid_id_segments() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(tmp.path(), "ns/Bad-Case.md", "# bad\n");
        write_fixture(tmp.path(), "ns/with space.md", "# space\n");
        write_fixture(tmp.path(), "ns/ok.md", "# ok\n");

        let (skills, skipped) = scan_skills(tmp.path());
        let ids: Vec<_> = skills.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["ns/ok"]);
        assert_eq!(skipped.len(), 2);
        for s in &skipped {
            assert_eq!(s.kind, SourceKind::Skill);
            assert!(s.reason.contains("invalid id"));
        }
    }

    #[test]
    fn scan_skills_handles_missing_dir() {
        let (skills, skipped) = scan_skills(Path::new("/no/such/dir/at/all/here"));
        assert!(skills.is_empty());
        assert!(skipped.is_empty());
    }

    #[test]
    fn scan_skills_treats_skills_md_as_index_alias() {
        let tmp = tempfile::tempdir().unwrap();
        let ns = tmp.path().join("resend");
        std::fs::create_dir_all(&ns).unwrap();
        std::fs::write(ns.join("SKILLS.md"), "# resend\n").unwrap();

        let (skills, skipped) = scan_skills(tmp.path());
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].id, "resend/index");
    }

    #[test]
    fn scan_skills_treats_nested_skills_md_as_index_alias() {
        let tmp = tempfile::tempdir().unwrap();
        let nested = tmp.path().join("resend/emails");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("SKILLS.md"), "# emails\n").unwrap();

        let (skills, skipped) = scan_skills(tmp.path());
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].id, "resend/emails/index");
    }

    #[test]
    fn scan_skills_treats_skill_md_as_index_alias() {
        let tmp = tempfile::tempdir().unwrap();
        let ns = tmp.path().join("my-worker");
        std::fs::create_dir_all(&ns).unwrap();
        std::fs::write(ns.join("SKILL.md"), "# my-worker\n").unwrap();

        let (skills, skipped) = scan_skills(tmp.path());
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].id, "my-worker/index");
    }

    #[test]
    fn scan_skills_collision_index_and_skill_md() {
        // When both index.md and SKILL.md exist in the same namespace,
        // they both map to <ns>/index. Deterministic lex sort means
        // SKILL.md < index.md alphabetically, so SKILL.md wins first-seen
        // and index.md is reported as duplicate.
        let tmp = tempfile::tempdir().unwrap();
        let ns = tmp.path().join("resend");
        std::fs::create_dir_all(&ns).unwrap();
        std::fs::write(ns.join("SKILL.md"), "# from SKILL\n").unwrap();
        std::fs::write(ns.join("index.md"), "# from index\n").unwrap();

        let (skills, skipped) = scan_skills(tmp.path());
        assert_eq!(skills.len(), 1, "should keep exactly one entry");
        assert_eq!(skills[0].id, "resend/index");
        assert_eq!(
            skipped.len(),
            1,
            "second entry should be reported as duplicate"
        );
        assert!(
            skipped[0].reason.contains("duplicate id \"resend/index\""),
            "expected duplicate-id skip, got: {}",
            skipped[0].reason
        );
    }

    #[test]
    fn scan_skills_collision_all_three_aliases() {
        // SKILL.md, SKILLS.md, and index.md all map to <ns>/index.
        // Lex order: SKILL.md < SKILLS.md < index.md — first wins.
        let tmp = tempfile::tempdir().unwrap();
        let ns = tmp.path().join("triple");
        std::fs::create_dir_all(&ns).unwrap();
        std::fs::write(ns.join("SKILL.md"), "# from SKILL\n").unwrap();
        std::fs::write(ns.join("SKILLS.md"), "# from SKILLS\n").unwrap();
        std::fs::write(ns.join("index.md"), "# from index\n").unwrap();

        let (skills, skipped) = scan_skills(tmp.path());
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].id, "triple/index");
        assert_eq!(skipped.len(), 2, "two duplicates should be skipped");
    }

    #[test]
    fn scan_skills_skips_one_when_both_index_and_skills_present() {
        let tmp = tempfile::tempdir().unwrap();
        let ns = tmp.path().join("resend");
        std::fs::create_dir_all(&ns).unwrap();
        std::fs::write(ns.join("index.md"), "# from index\n").unwrap();
        std::fs::write(ns.join("SKILLS.md"), "# from SKILLS\n").unwrap();

        let (skills, skipped) = scan_skills(tmp.path());
        assert_eq!(skills.len(), 1, "should keep exactly one entry");
        assert_eq!(skills[0].id, "resend/index");
        assert_eq!(
            skipped.len(),
            1,
            "second entry should be reported as duplicate"
        );
        assert!(
            skipped[0].reason.contains("duplicate id \"resend/index\""),
            "expected duplicate-id skip, got: {}",
            skipped[0].reason
        );
    }

    // ── scan_system_prompts ─────────────────────────────────────────────────

    #[test]
    fn scan_system_prompts_reads_frontmatter() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "ns/system-prompts/open-pr.md",
            "---\nname: open-pr\ndescription: Open a PR.\n---\nBody here.\n",
        );

        let (prompts, skipped) = scan_system_prompts(tmp.path());
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].name, "open-pr");
        assert_eq!(prompts[0].description, "Open a PR.");
    }

    #[test]
    fn scan_system_prompts_falls_back_to_filename_for_name() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "ns/system-prompts/foo.md",
            "---\ndescription: Just a description.\n---\nBody.\n",
        );

        let (prompts, _skipped) = scan_system_prompts(tmp.path());
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].name, "foo");
    }

    #[test]
    fn scan_system_prompts_rejects_missing_frontmatter() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "ns/system-prompts/no-fm.md",
            "# heading\nbody\n",
        );

        let (prompts, skipped) = scan_system_prompts(tmp.path());
        assert!(prompts.is_empty());
        assert_eq!(skipped.len(), 1);
        assert!(
            skipped[0].reason.contains("missing YAML frontmatter"),
            "got: {:?}",
            skipped[0].reason
        );
    }

    #[test]
    fn scan_system_prompts_rejects_missing_description() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "ns/system-prompts/no-desc.md",
            "---\nname: foo\n---\nBody.\n",
        );
        let (prompts, skipped) = scan_system_prompts(tmp.path());
        assert!(prompts.is_empty());
        assert_eq!(skipped.len(), 1);
        assert!(
            skipped[0].reason.contains("description"),
            "got: {:?}",
            skipped[0].reason
        );
    }

    #[test]
    fn scan_system_prompts_rejects_invalid_name() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "ns/system-prompts/bad.md",
            "---\nname: Has Spaces\ndescription: x\n---\nBody.\n",
        );
        let (prompts, skipped) = scan_system_prompts(tmp.path());
        assert!(prompts.is_empty());
        assert_eq!(skipped.len(), 1);
        assert!(
            skipped[0].reason.contains("invalid prompt name"),
            "got: {:?}",
            skipped[0].reason
        );
    }

    #[test]
    fn scan_system_prompts_collision_skips_second() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "ns-a/system-prompts/shared.md",
            "---\nname: shared\ndescription: from a\n---\nBody A.\n",
        );
        write_fixture(
            tmp.path(),
            "ns-b/system-prompts/shared.md",
            "---\nname: shared\ndescription: from b\n---\nBody B.\n",
        );
        let (prompts, skipped) = scan_system_prompts(tmp.path());
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].name, "shared");
        assert_eq!(skipped.len(), 1);
        assert!(skipped[0].reason.contains("duplicate name"));
    }

    // ── read_body ────────────────────────────────────────────────────

    #[test]
    fn read_body_strips_frontmatter() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("foo.md");
        std::fs::write(
            &path,
            "---\nname: foo\ndescription: test\n---\n# Title\n\nBody here.\n",
        )
        .unwrap();
        let body = read_body(&path).unwrap();
        assert_eq!(body, "# Title\n\nBody here.\n");
    }

    #[test]
    fn read_body_no_frontmatter() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("foo.md");
        std::fs::write(&path, "# Title\n\nBody.\n").unwrap();
        let body = read_body(&path).unwrap();
        assert_eq!(body, "# Title\n\nBody.\n");
    }

    #[test]
    fn read_body_rejects_empty_after_frontmatter_strip() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("foo.md");
        std::fs::write(&path, "---\nname: x\ndescription: y\n---\n").unwrap();
        let err = read_body(&path).unwrap_err();
        assert!(err.contains("empty body"), "got: {err}");
    }

    #[test]
    fn read_body_enforces_size_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("big.md");
        let body = "x".repeat(SKILL_BODY_MAX_BYTES + 1);
        std::fs::write(&path, &body).unwrap();
        let err = read_body(&path).unwrap_err();
        assert!(err.contains("too large"), "got: {err}");
    }

    #[test]
    fn read_body_missing_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("nope.md");
        let err = read_body(&path).unwrap_err();
        assert!(err.contains("read"));
    }

    // ── read_skill_with_frontmatter ──────────────────────────────────

    #[test]
    fn read_with_frontmatter_extracts_title_and_type() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("foo.md");
        std::fs::write(
            &path,
            "---\ntitle: Real title\ntype: how-to\n---\n# Body H1\n\nThe body.\n",
        )
        .unwrap();
        let (fm, body) = read_skill_with_frontmatter(&path).unwrap();
        assert_eq!(fm.title.as_deref(), Some("Real title"));
        assert_eq!(fm.kind.as_deref(), Some("how-to"));
        assert_eq!(body, "# Body H1\n\nThe body.\n");
    }

    #[test]
    fn read_with_frontmatter_defaults_when_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("plain.md");
        std::fs::write(&path, "# Plain\n\nbody\n").unwrap();
        let (fm, body) = read_skill_with_frontmatter(&path).unwrap();
        assert!(fm.title.is_none());
        assert!(fm.kind.is_none());
        assert_eq!(body, "# Plain\n\nbody\n");
    }

    #[test]
    fn read_with_frontmatter_tolerates_unrelated_yaml_keys() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("rich.md");
        std::fs::write(
            &path,
            "---\ntitle: Hi\ntype: index\nfunctions: [a::b]\nfunction_id: c::d\n---\nbody\n",
        )
        .unwrap();
        let (fm, _) = read_skill_with_frontmatter(&path).unwrap();
        assert_eq!(fm.title.as_deref(), Some("Hi"));
        assert_eq!(fm.kind.as_deref(), Some("index"));
    }

    #[test]
    fn read_with_frontmatter_falls_back_on_invalid_yaml() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("bad.md");
        std::fs::write(&path, "---\nnot: [valid yaml\n---\n# heading\nbody\n").unwrap();
        let (fm, body) = read_skill_with_frontmatter(&path).unwrap();
        assert!(fm.title.is_none());
        assert!(fm.kind.is_none());
        assert!(body.contains("# heading"));
    }

    #[test]
    fn read_with_frontmatter_extracts_name() {
        // The ~/.agents/skills convention: name + description, no title.
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("SKILL.md");
        std::fs::write(
            &path,
            "---\nname: impeccable\ndescription: Use when designing UI.\nversion: 4.0.4\n---\nBody without an H1.\n",
        )
        .unwrap();
        let (fm, _body) = read_skill_with_frontmatter(&path).unwrap();
        assert_eq!(fm.name.as_deref(), Some("impeccable"));
        assert!(fm.title.is_none());
        assert_eq!(fm.description.as_deref(), Some("Use when designing UI."));
    }

    #[test]
    fn read_with_frontmatter_extracts_description() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("desc.md");
        std::fs::write(
            &path,
            "---\ntitle: My skill\ndescription: A short teaser.\n---\n# Heading\n\nBody.\n",
        )
        .unwrap();
        let (fm, _body) = read_skill_with_frontmatter(&path).unwrap();
        assert_eq!(fm.description.as_deref(), Some("A short teaser."));
    }

    #[test]
    fn read_with_frontmatter_description_defaults_to_none() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("no-desc.md");
        std::fs::write(&path, "---\ntitle: Hi\n---\n# Heading\n\nBody.\n").unwrap();
        let (fm, _body) = read_skill_with_frontmatter(&path).unwrap();
        assert!(fm.description.is_none());
    }

    #[test]
    fn read_with_frontmatter_enforces_size_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("big.md");
        let body = "x".repeat(SKILL_BODY_MAX_BYTES + 1);
        std::fs::write(&path, &body).unwrap();
        let err = read_skill_with_frontmatter(&path).unwrap_err();
        assert!(err.contains("too large"), "got: {err}");
    }

    #[test]
    fn read_with_frontmatter_rejects_empty_body() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("only-fm.md");
        std::fs::write(&path, "---\ntitle: x\n---\n").unwrap();
        let err = read_skill_with_frontmatter(&path).unwrap_err();
        assert!(err.contains("empty body"), "got: {err}");
    }

    // ── scan_skills_merged_with_kits ────────────────────────────────

    #[test]
    fn kit_namespaces_override_per_kit_not_per_handle() {
        let global = tempfile::tempdir().unwrap();
        let local = tempfile::tempdir().unwrap();
        write_fixture(global.path(), "acme/team/flow.md", "# global team\n");
        write_fixture(global.path(), "acme/other/x.md", "# other kit\n");
        write_fixture(local.path(), "acme/team/flow.md", "# local team\n");
        let kits = vec!["acme/team".to_string(), "acme/other".to_string()];

        let (skills, _) = scan_skills_merged_with_kits(global.path(), local.path(), &kits);
        let ids: Vec<&str> = skills.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["acme/other/x", "acme/team/flow"]);
        let team = skills.iter().find(|s| s.id == "acme/team/flow").unwrap();
        assert!(
            team.abs_path.starts_with(local.path()),
            "local override wins"
        );
        // Without the kit list the old whole-namespace rule would hide acme/other.
        let (plain, _) = scan_skills_merged(global.path(), local.path());
        assert!(plain.iter().all(|s| s.id != "acme/other/x"));
    }

    #[test]
    fn kit_installed_inside_the_local_root_is_not_an_override() {
        // Default layout: local_skills_folder = skills/iii, and a kit by handle
        // `iii` installs to skills/iii/<kit>/.
        let root = tempfile::tempdir().unwrap();
        let global = root.path().join("skills");
        let local = global.join("iii");
        write_fixture(&global, "iii/SKILL.md", "# engine\n");
        write_fixture(&global, "iii/kanban-team/tickets/flow.md", "# kit\n");
        write_fixture(&global, "kanban-team/x.md", "# a worker namespace\n");
        let kits = vec!["iii/kanban-team".to_string()];

        let (skills, _) = scan_skills_merged_with_kits(&global, &local, &kits);
        let ids: Vec<&str> = skills.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.contains(&"iii/kanban-team/tickets/flow"), "{ids:?}");
        assert!(!ids.contains(&"kanban-team/tickets/flow"), "{ids:?}");
        // The kit dir does not shadow a same-named single-segment namespace.
        assert!(ids.contains(&"kanban-team/x"), "{ids:?}");
    }

    // ── scan_skills_merged ──────────────────────────────────────────

    #[test]
    fn merged_local_namespace_shadows_global() {
        let global = tempfile::tempdir().unwrap();
        let local = tempfile::tempdir().unwrap();

        // Global has worker-a and worker-b.
        write_fixture(global.path(), "worker-a/index.md", "# Global A\n");
        write_fixture(global.path(), "worker-b/index.md", "# Global B\n");

        // Local has worker-b (shadows global) and worker-c (local-only).
        write_fixture(local.path(), "worker-b/index.md", "# Local B\n");
        write_fixture(local.path(), "worker-c/index.md", "# Local C\n");

        let (skills, skipped) = scan_skills_merged(global.path(), local.path());
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");

        let ids: Vec<&str> = skills.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["worker-a/index", "worker-b/index", "worker-c/index"]
        );

        // worker-b must come from local, not global.
        let worker_b = skills.iter().find(|s| s.id == "worker-b/index").unwrap();
        assert!(
            worker_b.abs_path.starts_with(local.path()),
            "worker-b should come from local root, got: {}",
            worker_b.abs_path.display()
        );
    }

    #[test]
    fn merged_root_level_index_in_both_roots_is_one_skill_local_wins() {
        let tmp = tempfile::tempdir().unwrap();
        let global = tmp.path().join("global");
        let local = tmp.path().join("local");
        write_fixture(&global, "index.md", "# iii\n");
        write_fixture(&local, "index.md", "# harness\n");
        let (merged, _) = scan_skills_merged(&global, &local);
        let index: Vec<&FsSkill> = merged.iter().filter(|s| s.id == "index").collect();
        assert_eq!(index.len(), 1, "one id, one row: {merged:?}");
        assert!(index[0].abs_path.starts_with(&local), "the local root wins");
    }

    #[test]
    fn merged_global_only_namespace_still_listed() {
        let global = tempfile::tempdir().unwrap();
        let local = tempfile::tempdir().unwrap();

        write_fixture(global.path(), "only-global/readme.md", "# Global\n");

        let (skills, _skipped) = scan_skills_merged(global.path(), local.path());
        let ids: Vec<&str> = skills.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["only-global/readme"]);
    }

    #[test]
    fn merged_empty_local_dir_shadows_global_namespace() {
        // Mere existence of the directory in local is enough to shadow.
        let global = tempfile::tempdir().unwrap();
        let local = tempfile::tempdir().unwrap();

        write_fixture(global.path(), "worker-x/index.md", "# Global X\n");
        // Create local worker-x directory with no .md files.
        std::fs::create_dir_all(local.path().join("worker-x")).unwrap();

        let (skills, _skipped) = scan_skills_merged(global.path(), local.path());
        assert!(
            skills.is_empty(),
            "empty local dir should shadow global; got: {:?}",
            skills.iter().map(|s| &s.id).collect::<Vec<_>>()
        );
    }

    // ── scan_agents_skills / merge_agents_root ───────────────────────

    #[test]
    fn scan_agents_skills_shallow_only_skill_md() {
        let agents = tempfile::tempdir().unwrap();
        write_fixture(agents.path(), "impeccable/SKILL.md", "# Impeccable\n");
        write_fixture(agents.path(), "impeccable/reference/polish.md", "# Ref\n");
        write_fixture(agents.path(), "impeccable/scripts/x.md", "# Script doc\n");
        // A dir without SKILL.md and a stray top-level file are ignored.
        write_fixture(agents.path(), "no-entry/reference/a.md", "# A\n");
        write_fixture(agents.path(), "stray.md", "# Stray\n");

        let (skills, skipped) = scan_agents_skills(agents.path());
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");
        let ids: Vec<&str> = skills.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["impeccable/index"]);
        assert!(skills[0].abs_path.ends_with("impeccable/SKILL.md"));
    }

    /// The copies a kit installed for the other coding agents are not listed
    /// a second time: the project sees that skill through the kit.
    #[test]
    fn scan_agents_skills_leaves_out_what_a_kit_installed() {
        let agents = tempfile::tempdir().unwrap();
        for name in ["mine", "iii-backend"] {
            std::fs::create_dir_all(agents.path().join(name)).unwrap();
            std::fs::write(agents.path().join(name).join("SKILL.md"), "# skill\n").unwrap();
        }
        std::fs::write(
            agents.path().join("iii-backend/.iii-kit.json"),
            r#"{"kit":"iii/base","owners":["/p/kits.lock"]}"#,
        )
        .unwrap();
        let (skills, skipped) = scan_agents_skills(agents.path());
        let ids: Vec<&str> = skills.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["mine/index"]);
        assert!(skipped.is_empty());
        assert_eq!(agents_namespaces(agents.path()), vec!["mine"]);
    }

    /// Prevents: a skill listed twice because the person linked or copied it
    /// for two agents, and one kept for Claude Code that nobody else has.
    #[test]
    fn a_skill_kept_for_two_agents_is_served_once() {
        let agents = tempfile::tempdir().unwrap();
        let claude = tempfile::tempdir().unwrap();
        write_fixture(
            agents.path(),
            "both/SKILL.md",
            "---\nname: both\n---\nFor all.",
        );
        write_fixture(agents.path(), "copied/SKILL.md", "First.");
        write_fixture(claude.path(), "copied/SKILL.md", "Second.");
        write_fixture(claude.path(), "alone/SKILL.md", "Claude Code's.");
        write_fixture(claude.path(), "from-a-kit/SKILL.md", "A kit's.");
        write_fixture(claude.path(), "from-a-kit/.iii-kit.json", "{}");
        #[cfg(unix)]
        std::os::unix::fs::symlink(agents.path().join("both"), claude.path().join("both")).unwrap();
        let roots = [agents.path().to_path_buf(), claude.path().to_path_buf()];
        let nothing = Path::new("/no/such/dir");
        let (skills, skipped) = merge_agents_roots(Vec::new(), nothing, nothing, &roots);
        assert!(skipped.is_empty(), "{skipped:?}");
        let served: Vec<_> = skills.iter().map(|s| s.abs_path.as_path()).collect();
        let expected = [
            claude.path().join("alone/SKILL.md"),
            agents.path().join("both/SKILL.md"),
            agents.path().join("copied/SKILL.md"),
        ];
        assert_eq!(served, expected);
    }

    #[test]
    fn scan_agents_skills_missing_dir_is_empty() {
        let (skills, skipped) = scan_agents_skills(Path::new("/no/such/agents/dir"));
        assert!(skills.is_empty());
        assert!(skipped.is_empty());
    }

    #[test]
    fn scan_agents_skills_skips_invalid_dir_name() {
        let agents = tempfile::tempdir().unwrap();
        write_fixture(agents.path(), "My-Skill/SKILL.md", "# Bad case\n");
        write_fixture(agents.path(), "good-skill/SKILL.md", "# Good\n");

        let (skills, skipped) = scan_agents_skills(agents.path());
        let ids: Vec<&str> = skills.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["good-skill/index"]);
        assert_eq!(skipped.len(), 1);
        assert!(skipped[0].reason.contains("invalid id"));
    }

    #[test]
    fn merge_agents_root_global_or_local_dir_shadows() {
        let global = tempfile::tempdir().unwrap();
        let local = tempfile::tempdir().unwrap();
        let agents = tempfile::tempdir().unwrap();

        write_fixture(agents.path(), "impeccable/SKILL.md", "# Agents\n");
        write_fixture(agents.path(), "solo/SKILL.md", "# Solo\n");
        // Mere existence of the namespace dir in global shadows agents...
        std::fs::create_dir_all(global.path().join("impeccable")).unwrap();
        // ...and a local dir shadows too.
        write_fixture(agents.path(), "localized/SKILL.md", "# Agents L\n");
        std::fs::create_dir_all(local.path().join("localized")).unwrap();

        let (visible, _) = scan_skills_merged(global.path(), local.path());
        let (merged, skipped) = merge_agents_roots(
            visible,
            global.path(),
            local.path(),
            &[agents.path().to_path_buf()],
        );
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");
        let ids: Vec<&str> = merged.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["solo/index"]);
    }

    /// Two agents roots, precedence order: a namespace served by the first
    /// (project) root shadows the same namespace in the second (user-global)
    /// root; namespaces unique to the global root stay visible.
    #[test]
    fn merge_agents_roots_earlier_root_shadows_later() {
        let global = tempfile::tempdir().unwrap();
        let local = tempfile::tempdir().unwrap();
        let project_agents = tempfile::tempdir().unwrap();
        let home_agents = tempfile::tempdir().unwrap();

        write_fixture(project_agents.path(), "shared/SKILL.md", "# Project\n");
        write_fixture(home_agents.path(), "shared/SKILL.md", "# Home\n");
        write_fixture(home_agents.path(), "home-only/SKILL.md", "# Home only\n");

        let (visible, _) = scan_skills_merged(global.path(), local.path());
        let (merged, skipped) = merge_agents_roots(
            visible,
            global.path(),
            local.path(),
            &[
                project_agents.path().to_path_buf(),
                home_agents.path().to_path_buf(),
            ],
        );
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");
        let by_id: Vec<(&str, &std::path::Path)> = merged
            .iter()
            .map(|s| (s.id.as_str(), s.abs_path.as_path()))
            .collect();
        assert_eq!(
            by_id.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec!["home-only/index", "shared/index"]
        );
        // `shared` resolves to the PROJECT copy, not the home one.
        let shared = by_id.iter().find(|(id, _)| *id == "shared/index").unwrap();
        assert!(shared.1.starts_with(project_agents.path()));
    }

    #[test]
    fn agents_namespaces_requires_skill_md() {
        // A stray skill-less directory must not count as an agents
        // namespace: it would wrongly exempt same-named stale skills from
        // filter_unregistered and reserve the namespace against create.
        let agents = tempfile::tempdir().unwrap();
        write_fixture(agents.path(), "real-skill/SKILL.md", "# Real\n");
        std::fs::create_dir_all(agents.path().join("stray-dir")).unwrap();

        assert_eq!(
            agents_namespaces(agents.path()),
            vec!["real-skill".to_string()]
        );
        assert!(agents_namespaces(Path::new("/no/such/agents/dir")).is_empty());
    }

    #[test]
    fn merge_agents_root_appends_and_sorts() {
        let global = tempfile::tempdir().unwrap();
        let local = tempfile::tempdir().unwrap();
        let agents = tempfile::tempdir().unwrap();

        write_fixture(global.path(), "worker-z/index.md", "# Z\n");
        write_fixture(agents.path(), "aaa-skill/SKILL.md", "# A\n");

        let (visible, _) = scan_skills_merged(global.path(), local.path());
        let (merged, _) = merge_agents_roots(
            visible,
            global.path(),
            local.path(),
            &[agents.path().to_path_buf()],
        );
        let ids: Vec<&str> = merged.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["aaa-skill/index", "worker-z/index"]);
    }

    // ── third kind: classification + kind-scoped scans ───────────────

    #[test]
    fn classify_rel_path_ignores_command_prompt_paths() {
        use std::path::Path;
        assert_eq!(
            classify_rel_path(Path::new("ns/a.md")),
            Some(SourceKind::Skill)
        );
        assert_eq!(classify_rel_path(Path::new("ns/prompts/a.md")), None);
        assert_eq!(
            classify_rel_path(Path::new("system-prompts/a.md")),
            Some(SourceKind::SystemPrompt)
        );
        assert_eq!(
            classify_rel_path(Path::new("ns/system-prompts/a.md")),
            Some(SourceKind::SystemPrompt)
        );
        // Both segments, either order: system-prompts wins, exactly one kind.
        assert_eq!(
            classify_rel_path(Path::new("system-prompts/prompts/a.md")),
            Some(SourceKind::SystemPrompt)
        );
        assert_eq!(
            classify_rel_path(Path::new("ns/prompts/system-prompts/a.md")),
            Some(SourceKind::SystemPrompt)
        );
        // Component-boundary near-misses: a segment name that merely
        // starts with (or extends) "prompts"/"system-prompts" is a
        // distinct path component and must NOT match — classification is
        // by exact component equality, not substring.
        assert_eq!(
            classify_rel_path(Path::new("promptsx/foo.md")),
            Some(SourceKind::Skill)
        );
        assert_eq!(
            classify_rel_path(Path::new("ns/prompts-extra/a.md")),
            Some(SourceKind::Skill)
        );
        assert_eq!(
            classify_rel_path(Path::new("system-promptsx/a.md")),
            Some(SourceKind::Skill)
        );
    }

    #[test]
    fn scan_system_prompts_and_skills_scan_excludes_ignored_paths() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "ns/prompts/cmd.md",
            "---\ndescription: c\n---\nB\n",
        );
        write_fixture(
            tmp.path(),
            "system-prompts/sys.md",
            "---\ndescription: s\n---\nB\n",
        );
        let (sys, skipped) = scan_system_prompts(tmp.path());
        assert!(skipped.is_empty(), "{skipped:?}");
        let names: Vec<&str> = sys.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["sys"]);
        // Neither prompt-ish file leaks into the skills scan.
        let (skills, _) = scan_skills(tmp.path());
        assert!(skills.is_empty(), "{skills:?}");
    }

    #[test]
    fn system_prompt_wins_when_a_path_has_both_segments() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "ns/prompts/hello.md",
            "---\ndescription: c\n---\nC\n",
        );
        write_fixture(
            tmp.path(),
            "system-prompts/hello.md",
            "---\ndescription: s\n---\nS\n",
        );
        let (sys, skipped) = scan_system_prompts(tmp.path());
        assert!(skipped.is_empty(), "{skipped:?}");
        assert_eq!(sys.len(), 1);
        assert_eq!(sys[0].description, "s");
    }

    // ── fourth kind: agents ──────────────────────────────────────────

    #[test]
    fn classify_rel_path_agents_kind_and_precedence() {
        assert_eq!(
            classify_rel_path(Path::new("agents/captain.md")),
            Some(SourceKind::Agent)
        );
        assert_eq!(
            classify_rel_path(Path::new("ns/agents/captain.md")),
            Some(SourceKind::Agent)
        );
        // Prompt-ish segments win over agents regardless of order.
        assert_eq!(classify_rel_path(Path::new("ns/agents/prompts/a.md")), None);
        assert_eq!(
            classify_rel_path(Path::new("system-prompts/agents/a.md")),
            Some(SourceKind::SystemPrompt)
        );
        // Component-boundary near-misses stay skills.
        assert_eq!(
            classify_rel_path(Path::new("agentsx/a.md")),
            Some(SourceKind::Skill)
        );
        assert_eq!(
            classify_rel_path(Path::new("ns/agents-extra/a.md")),
            Some(SourceKind::Skill)
        );
    }

    #[test]
    fn scan_agents_parses_full_frontmatter() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "captain.md",
            "---\nname: Release Captain\ndescription: Cuts releases.\nlogo: \"🚢\"\nskills:\n  - iii-sandbox\nmodel: codex/gpt-5.4-mini\nextends: base \n---\nYou are the captain.\n",
        );
        let (agents, skipped) = scan_agents(tmp.path());
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");
        assert_eq!(agents.len(), 1);
        let a = &agents[0];
        assert_eq!(a.name, "captain");
        assert_eq!(a.display_name, "Release Captain");
        assert_eq!(a.description, "Cuts releases.");
        assert_eq!(a.logo.as_deref(), Some("🚢"));
        assert_eq!(a.skills, vec!["iii-sandbox".to_string()]);
        assert_eq!(a.model.as_deref(), Some("codex/gpt-5.4-mini"));
        assert_eq!(a.extends.as_deref(), Some("base"), "trimmed, verbatim");
        assert!(!a.builtin);
    }

    #[test]
    fn scan_agents_empty_description_and_absent_optionals_ok() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "min.md",
            "---\nname: Min\nextends: \"\"\n---\nBody.\n",
        );
        let (agents, skipped) = scan_agents(tmp.path());
        assert!(skipped.is_empty(), "unexpected skips: {skipped:?}");
        let a = &agents[0];
        assert_eq!(a.description, "");
        assert!(a.logo.is_none());
        assert!(a.skills.is_empty());
        assert!(a.model.is_none());
        assert!(a.extends.is_none(), "an empty extends means no parent");
    }

    #[test]
    fn scan_agents_skips_invalid_files() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(tmp.path(), "no-fm.md", "no frontmatter\n");
        write_fixture(tmp.path(), "no-name.md", "---\ndescription: x\n---\nB\n");
        write_fixture(
            tmp.path(),
            "bad-logo.md",
            "---\nname: X\nlogo: ./logo.png\n---\nB\n",
        );
        write_fixture(tmp.path(), "Bad-Stem.md", "---\nname: X\n---\nB\n");
        write_fixture(tmp.path(), "good.md", "---\nname: Good\n---\nB\n");
        let (agents, skipped) = scan_agents(tmp.path());
        let ids: Vec<&str> = agents.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(ids, vec!["good"]);
        assert_eq!(skipped.len(), 4, "{skipped:?}");
        for s in &skipped {
            assert_eq!(s.kind, SourceKind::Agent);
        }
        let reasons = skipped
            .iter()
            .map(|s| s.reason.as_str())
            .collect::<Vec<_>>();
        assert!(
            reasons
                .iter()
                .any(|r| r.contains("missing YAML frontmatter"))
        );
        assert!(reasons.iter().any(|r| r.contains("non-empty `name`")));
        assert!(reasons.iter().any(|r| r.contains("emoji only")));
        assert!(
            reasons
                .iter()
                .any(|r| r.contains("invalid agent profile id"))
        );
    }

    #[test]
    fn scan_agents_ignores_nested_markdown() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(tmp.path(), "shared.md", "---\nname: Top\n---\nA\n");
        write_fixture(
            tmp.path(),
            "nested/ignored.md",
            "---\nname: Nested\n---\nB\n",
        );
        let (agents, skipped) = scan_agents(tmp.path());
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].name, "shared");
        assert!(skipped.is_empty(), "{skipped:?}");
    }

    #[test]
    fn scan_skills_excludes_agents_segment() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(tmp.path(), "ns/skill.md", "# Skill\n");
        write_fixture(tmp.path(), "ns/agents/a.md", "---\nname: A\n---\nB\n");
        let (skills, skipped) = scan_skills(tmp.path());
        assert!(skipped.is_empty(), "{skipped:?}");
        let ids: Vec<_> = skills.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["ns/skill"]);
    }

    #[test]
    fn validate_agent_logo_rules() {
        assert!(validate_agent_logo("🚢").is_ok());
        assert!(validate_agent_logo("⚡🔥").is_ok());
        assert!(validate_agent_logo("").is_err());
        assert!(validate_agent_logo("./x.png").is_err());
        assert!(validate_agent_logo("a b").is_err());
        assert!(validate_agent_logo("🚢🚢🚢🚢🚢").is_err(), "over byte cap");
    }

    #[test]
    fn scan_system_prompts_merged_shadows_per_top_level_namespace() {
        let tmp = tempfile::tempdir().unwrap();
        let global = tmp.path().join("global");
        let local = tmp.path().join("local");
        write_fixture(
            &global,
            "system-prompts/a.md",
            "---\ndescription: g\n---\nG\n",
        );
        write_fixture(
            &local,
            "system-prompts/b.md",
            "---\ndescription: l\n---\nL\n",
        );
        // A local top-level `system-prompts/` dir shadows the global one
        // wholesale — same semantics every namespace already has.
        let (merged, _) = scan_system_prompts_merged(&global, &local);
        let names: Vec<&str> = merged.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["b"]);
    }

    const OPTIONS_BLOCK: &str = "options:\n  - key: approve\n    label: Approvals\n    default_help: Asks only what matters\n    choices:\n      - { value: \"on\", label: Ask at each step, help: \"Design, Plan and Finish cards\" }\n  - key: design\n    label: Design\n    choices:\n      - { value: on, label: Always }\n      - { value: off, label: Skip }\n      - { value: ~, label: Unset }\n  - key: budget_tokens\n    label: Budget\n    choices:\n      - { value: \"\", label: No limit }\n";

    fn choice(value: &str, label: &str, help: Option<&str>) -> AgentOptionChoice {
        AgentOptionChoice {
            value: value.into(),
            label: label.into(),
            help: help.map(Into::into),
        }
    }

    #[test]
    fn scan_agents_reads_options_as_declared() {
        let tmp = tempfile::tempdir().unwrap();
        write_fixture(
            tmp.path(),
            "flow.md",
            &format!("---\nname: Flow\n{OPTIONS_BLOCK}---\nBody.\n"),
        );
        write_fixture(tmp.path(), "plain.md", "---\nname: Plain\n---\nBody.\n");
        let (agents, skipped) = scan_agents(tmp.path());
        assert!(skipped.is_empty(), "{skipped:?}");
        let flow = agents.iter().find(|a| a.name == "flow").unwrap();
        assert_eq!(
            flow.options,
            vec![
                AgentOption {
                    key: "approve".into(),
                    label: "Approvals".into(),
                    default_help: Some("Asks only what matters".into()),
                    choices: vec![choice(
                        "on",
                        "Ask at each step",
                        Some("Design, Plan and Finish cards")
                    )]
                },
                // unquoted on/off stay the strings "on"/"off", never booleans; `~` reads as ""
                AgentOption {
                    key: "design".into(),
                    label: "Design".into(),
                    default_help: None,
                    choices: vec![
                        choice("on", "Always", None),
                        choice("off", "Skip", None),
                        choice("", "Unset", None)
                    ]
                },
                AgentOption {
                    key: "budget_tokens".into(),
                    label: "Budget".into(),
                    default_help: None,
                    choices: vec![choice("", "No limit", None)]
                },
            ]
        );
        // an option without it serializes no `default_help` key
        assert!(
            serde_json::to_value(&flow.options[1])
                .unwrap()
                .get("default_help")
                .is_none()
        );
        assert!(
            agents
                .iter()
                .find(|a| a.name == "plain")
                .unwrap()
                .options
                .is_empty()
        );
    }

    #[test]
    fn agent_options_accept_the_limits() {
        let mut block = String::from("options:\n");
        // option 0 sits on every limit: a 32-char key, a 40-char label counted in chars, 8 choices
        block += &format!(
            "  - key: {}\n    label: \"{}\"\n    default_help: {}\n    choices:\n",
            "a".repeat(32),
            "é".repeat(40),
            "d".repeat(200)
        );
        block += "      - { value: \"\", label: None }\n";
        block += &format!("      - {{ value: {}, label: Long }}\n", "x".repeat(64));
        block += "      - { value: \"Az09_.,:/@+-\", label: Charset }\n";
        block += &format!(
            "      - {{ value: h, label: Help, help: {} }}\n",
            "h".repeat(200)
        );
        for i in 4..8 {
            block += &format!("      - {{ value: v{i}, label: \"{}\" }}\n", "L".repeat(40));
        }
        for i in 1..8 {
            block += &format!(
                "  - key: k{i}\n    label: K\n    choices:\n      - {{ value: x, label: L }}\n"
            );
        }
        let fm = parse_agent_frontmatter(&format!("---\nname: X\n{block}---\n")).unwrap();
        assert_eq!(fm.options.len(), 8);
        assert_eq!(fm.options[0].choices.len(), 8);
    }

    #[test]
    fn agent_options_reject_each_invalid_shape() {
        let one = |key: &str, label: &str, choices: &str| {
            format!("options:\n  - key: {key}\n    label: {label}\n    choices:\n{choices}")
        };
        let c = |value: &str| format!("      - {{ value: {value}, label: L }}\n");
        let nine_options = format!(
            "options:\n{}",
            (0..9)
                .map(|i| format!(
                    "  - key: k{i}\n    label: K\n    choices:\n      - {{ value: x, label: L }}\n"
                ))
                .collect::<String>()
        );
        let cases: Vec<(String, &str)> = vec![
            ("options: nope\n".into(), "options"),
            (nine_options, "at most 8"),
            (one("Approve", "A", &c("x")), "must match [a-z]"),
            (one("5", "A", &c("x")), "must match [a-z]"),               // a YAML number reads as "5"
            (one(&"a".repeat(33), "A", &c("x")), "must match [a-z]"),
            ("options:\n  - key: a\n    label: A\n    choices:\n      - { value: x, label: L }\n  - key: a\n    label: B\n    choices:\n      - { value: x, label: L }\n".into(), "duplicate key"),
            (one("a", "\"\"", &c("x")), "label must be 1-40"),
            (one("a", &"L".repeat(41), &c("x")), "label must be 1-40"),
            ("options:\n  - key: a\n    label: A\n    choices: []\n".into(), "1-8 choices"),
            (one("a", "A", &(0..9).map(|i| c(&format!("v{i}"))).collect::<String>()), "1-8 choices"),
            (one("a", "A", &c("\"a b\"")), "must match [A-Za-z0-9"),
            (one("a", "A", &c("\"x\\ny\"")), "must match [A-Za-z0-9"),
            (one("a", "A", &c(&"x".repeat(65))), "must match [A-Za-z0-9"),
            // a bare `value:` reads as "", so it collides with `value: ""`
            (one("a", "A", &format!("{}      - value:\n        label: Bare\n", c("\"\""))), "duplicate value"),
            // `null` reads as "" too (a plain String would read the text "null", which passes the charset)
            (one("a", "A", &format!("{}      - {{ value: null, label: N }}\n", c("\"\""))), "duplicate value"),
            (one("a", "A", "      - { value: x, label: \"\" }\n"), "label must be 1-40"),
            (one("a", "A", &format!("      - {{ value: x, label: L, help: {} }}\n", "h".repeat(201))), "help over 200"),
            (format!("options:\n  - key: a\n    label: A\n    default_help: {}\n    choices:\n{}", "d".repeat(201), c("x")), "default_help over 200"),
            ("options:\n  - key: a\n    label: A\n".into(), "options[0]"),                         // missing choices
            (one("a", "A", "      - { value: [x], label: L }\n"), "options[0].choices[0].value"), // not a string
        ];
        for (block, needle) in cases {
            let err =
                parse_agent_frontmatter(&format!("---\nname: X\n{block}---\nbody\n")).unwrap_err();
            assert!(
                err.contains("options") && err.contains(needle),
                "{block:?} -> {err}"
            );
        }
    }

    #[test]
    fn shipped_kit_agent_profiles_parse() {
        let kits = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kits");
        let files: Vec<PathBuf> = glob::glob(&format!("{}/*/agents/*.md", kits.display()))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            files
                .iter()
                .any(|p| p.ends_with("workflow/agents/workflow.md")),
            "no kit profiles under {}",
            kits.display()
        );
        for path in &files {
            let raw = std::fs::read_to_string(path).unwrap();
            if let Err(e) = parse_agent_frontmatter(&raw) {
                panic!("{}: {e}", path.display());
            }
        }
    }
}
