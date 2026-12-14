//! `--manifest` output. Same contract as every binary worker.

use serde::Serialize;

use crate::config::PushClientConfig;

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
        description: crate::DESCRIPTION.to_string(),
        default_config: PushClientConfig::default().to_json(),
        supported_targets: vec![env!("TARGET").to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_has_required_fields() {
        let manifest = serde_json::to_value(build_manifest()).unwrap();
        assert_eq!(manifest["name"], "push-client");
        assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(
            manifest["default_config"]["allowed_relay_hosts"],
            serde_json::json!(["push.iii.dev"])
        );
        assert!(!manifest["supported_targets"].as_array().unwrap().is_empty());
    }
}
