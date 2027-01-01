//! Function registrations for `iii-directory` (formerly `skills` / `engine-catalog`).
//!
//! Public functions sit under a single `directory::*` namespace with five
//! surfaces:
//!
//!   * `directory::search_functions` — compact installed and installable
//!     function candidates.
//!   * `directory::skills::*` — filesystem-backed reads, writes, and downloads.
//!   * `directory::system-prompts::*` — filesystem-backed identity prompts.
//!   * `directory::agents::*` — filesystem-backed reusable agent profiles.
//!   * `directory::registry::*` — workers registry listing and metadata.
//!   * `directory::download-kit` / `directory::kits::*` — kit install,
//!     update and removal through reviewed plans (see [`crate::kits`]).
//!   * `directory::mine::list` — what in this iii is the person's own;
//!     `::save` puts it into an encrypted file, `::look` says what such a
//!     file would change here, `::take` writes what was ticked, and `::back`
//!     takes that back.
//!
//! Engine introspection is native, with one narrow wrapper retained for
//! restricted callers: `directory::engine::functions::info`.

pub mod agents;
mod catalog_refresh;
mod catalog_rounds;
pub mod download;
pub mod embed_provider;
pub mod engine_fn;
pub mod error;
pub mod kits;
pub mod mine;
mod mine_file;
mod mine_look;
mod mine_take;
pub mod prompts;
pub mod registry;
pub mod search;
pub mod search_index;
#[doc(hidden)]
pub mod search_judge;
#[cfg(test)]
mod search_relevance;
#[doc(hidden)]
pub mod search_semantic;
pub mod skills;
pub mod update;

use std::sync::Arc;

use iii_sdk::IIIClient;

use crate::config::{SharedConfig, SkillsConfig};
pub use crate::events::ChangeSources;
use crate::fs_source::{self, SourceKind};

pub fn register_all(iii: &Arc<IIIClient>, cfg: &SharedConfig, sources: &ChangeSources) {
    let cache = std::sync::Arc::new(skills::RegisteredWorkersCache::new(
        cfg.load().registry_cache_ttl_ms,
    ));
    skills::register_with_cache(iii, cfg, &cache);
    prompts::register(iii, cfg);
    download::register(iii, cfg, sources);
    update::register(iii, cfg, sources, &cache);
    agents::register(iii, cfg, sources, &cache);
    kits::register(iii, cfg, sources, &cache);
    registry::register(iii, cfg);
    engine_fn::register(iii);
    mine::register(iii, cfg);
}

pub fn register_all_with_cache(
    iii: &Arc<IIIClient>,
    cfg: &SharedConfig,
    sources: &ChangeSources,
    cache: &std::sync::Arc<skills::RegisteredWorkersCache>,
    registry_cache: registry::RegistryCache,
) {
    skills::register_with_cache(iii, cfg, cache);
    prompts::register(iii, cfg);
    download::register(iii, cfg, sources);
    update::register(iii, cfg, sources, cache);
    agents::register(iii, cfg, sources, cache);
    kits::register(iii, cfg, sources, cache);
    registry::register_with_cache(iii, cfg, registry_cache);
    engine_fn::register(iii);
    mine::register(iii, cfg);
}

/// One-shot diagnostic of the configured `skills_folder`. Called from
/// `main` after `load_config` so misconfigured layouts surface in the
/// boot log instead of failing silently at first read.
pub fn log_fs_health(cfg: &SkillsConfig) {
    let folder = cfg.resolved_skills_folder();
    let (skills, skill_skipped) = fs_source::scan_skills(&folder);
    let (system_prompts, system_prompt_skipped) = fs_source::scan_system_prompts(&folder);
    let agents_folder = cfg.resolved_agents_folder();
    let (agent_profiles, agent_skipped) =
        fs_source::scan_agents_merged(&cfg.resolved_agents_roots());
    let mut agents_skills = Vec::new();
    let mut agents_skipped = Vec::new();
    for root in cfg.resolved_agents_skills_roots() {
        let (skills, skipped) = fs_source::scan_agents_skills(&root);
        agents_skills.extend(skills);
        agents_skipped.extend(skipped);
    }

    for s in &skills {
        tracing::info!(
            id = %s.id,
            path = %s.abs_path.display(),
            "loaded fs-backed skill"
        );
    }
    for s in &agents_skills {
        tracing::info!(
            id = %s.id,
            path = %s.abs_path.display(),
            "loaded system-installed agents skill"
        );
    }
    for p in &system_prompts {
        tracing::info!(
            name = %p.name,
            path = %p.abs_path.display(),
            "loaded fs-backed system prompt"
        );
    }
    for a in &agent_profiles {
        tracing::info!(
            id = %a.name,
            path = %a.abs_path.display(),
            "loaded fs-backed agent profile"
        );
    }

    let total_skipped = skill_skipped.len()
        + system_prompt_skipped.len()
        + agent_skipped.len()
        + agents_skipped.len();
    for s in skill_skipped
        .iter()
        .chain(system_prompt_skipped.iter())
        .chain(agent_skipped.iter())
        .chain(agents_skipped.iter())
    {
        let kind = match s.kind {
            SourceKind::Skill => "skill",
            SourceKind::SystemPrompt => "system prompt",
            SourceKind::Agent => "agent profile",
        };
        tracing::warn!(
            kind,
            path = %s.path.display(),
            reason = %s.reason,
            "skipped fs entry"
        );
    }

    tracing::info!(
        skills = skills.len(),
        agents_skills = agents_skills.len(),
        system_prompts = system_prompts.len(),
        agent_profiles = agent_profiles.len(),
        skipped = total_skipped,
        skills_folder = %folder.display(),
        agents_folder = %agents_folder.display(),
        "fs source scan complete"
    );
}
