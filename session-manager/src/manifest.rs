//! `--manifest` subcommand output for the registry publish pipeline.

use serde::Serialize;

use crate::config::WorkerConfig;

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
            "Durable, reactive, branching store of typed conversation entries with seven observable session event functions."
                .to_string(),
        default_config: WorkerConfig::default().to_json(),
        supported_targets: vec![env!("TARGET").to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_roundtrip_has_required_fields() {
        let m = build_manifest();
        let json = serde_json::to_string_pretty(&m).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["name"], env!("CARGO_PKG_NAME"));
        assert_eq!(parsed["version"], env!("CARGO_PKG_VERSION"));
        assert!(
            parsed["description"]
                .as_str()
                .is_some_and(|d| !d.is_empty())
        );
        assert!(parsed["default_config"].is_object());
        assert!(!parsed["supported_targets"].as_array().unwrap().is_empty());
    }

    #[test]
    fn default_config_mirrors_worker_config_default() {
        let m = build_manifest();
        let cfg = WorkerConfig::default();
        assert_eq!(m.default_config["adapter"]["name"], serde_json::json!("fs"));
        assert_eq!(
            m.default_config["adapter"]["config"]["data_dir"],
            serde_json::json!(crate::config::default_data_dir())
        );
        assert_eq!(
            m.default_config["default_list_limit"],
            serde_json::json!(cfg.default_list_limit)
        );
        assert_eq!(
            m.default_config["max_list_limit"],
            serde_json::json!(cfg.max_list_limit)
        );
        // The manifest's hand-written default must stay byte-for-byte the
        // serialized default config (catches adapter-shape drift).
        assert_eq!(m.default_config, cfg.to_json());
    }
}
