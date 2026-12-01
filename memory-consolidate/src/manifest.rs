//! `--manifest` subcommand output for the registry publish pipeline.

use serde::Serialize;

#[derive(Serialize)]
pub struct ModuleManifest {
    pub name: String,
    pub version: String,
    pub description: String,
    pub default_config: serde_json::Value,
    pub supported_targets: Vec<String>,
}

pub fn build_manifest() -> ModuleManifest {
    ModuleManifest {
        name: env!("CARGO_PKG_NAME").to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        description:
            "Scheduled hygiene for the memory worker: deterministic dedup of near-duplicate memories and an opt-in verify tier that checks notes against their source transcript; every write goes through memory's supersede and correct seams, pinned untouchable."
                .to_string(),
        // Mirrors config::WorkerConfig::default() field-for-field.
        default_config: serde_json::json!({
            "enabled": true,
            "interval_hours": 24,
            "dry_run": false,
            "banks": [],
            "max_supersedes_per_run": 200,
            "max_llm_calls_per_run": 200,
            "alias_merge_enabled": true,
            "llm_assist_enabled": false,
            "llm_model": "",
            "promote_corroboration_threshold": 4,
            "semantic_enabled": true,
            "semantic_batch": 8,
            "semantic_candidates": 4,
            "semantic_max_per_run": 48,
            "promote_decisions_enabled": false,
            "verify_enabled": false,
            "verify_max_per_run": 20,
        }),
        supported_targets: vec![env!("TARGET").to_string()],
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_config_mirrors_the_worker_default() {
        assert_eq!(
            super::build_manifest().default_config,
            serde_json::to_value(crate::config::WorkerConfig::default()).unwrap()
        );
    }
}
