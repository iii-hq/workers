//! Registry-publish manifest emitted by `provider-claude-code --manifest`
//! (binary-worker.md § manifest; same shape as llm-router/src/manifest.rs).
use serde::Serialize;

const DESCRIPTION: &str = "Claude Code (Pro/Max subscription) for iii: the Messages API provider \
     behind llm-router, and the Chat harness `claude-code`, which runs the Claude Code CLI itself \
     in background sessions.";

#[derive(Serialize)]
pub struct ModuleManifest {
    pub name: String,
    pub version: String,
    pub description: String,
    pub default_config: serde_json::Value,
    pub supported_targets: Vec<String>,
}

/// Build the manifest for the currently-compiled binary. `default_config` is
/// empty: the provider's configuration lives in the router's `llm-router`
/// entry, and the harness runs with its defaults until a `harness` block says
/// otherwise.
pub fn build_manifest() -> ModuleManifest {
    ModuleManifest {
        name: env!("CARGO_PKG_NAME").to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        description: DESCRIPTION.to_string(),
        default_config: serde_json::json!({}),
        supported_targets: vec![env!("TARGET").to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_roundtrip_has_required_fields() {
        let m = build_manifest();
        let json = serde_json::to_string_pretty(&m).expect("serialize manifest");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(parsed["name"], "provider-claude-code");
        assert!(!parsed["version"].as_str().unwrap().is_empty());
        assert!(!parsed["description"].as_str().unwrap().is_empty());
        assert!(parsed["default_config"].is_object());
        assert!(!parsed["supported_targets"].as_array().unwrap().is_empty());
    }
}
