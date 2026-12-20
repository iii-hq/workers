use serde::Serialize;

use crate::config::McpConfig;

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
        description: "MCP 2025-06-18 Streamable HTTP server for the iii engine: iii_call / iii_observe gateway (poll, SSE or target observers), behind rbac-proxy.".to_string(),
        default_config: {
            // Omit tools so generated configs follow the default tool set across upgrades.
            let cfg = McpConfig::default();
            serde_json::json!({
                "allow_void": cfg.allow_void,
                "api_path": cfg.api_path,
                "allowed_origins": cfg.allowed_origins,
                "session_idle_ttl_secs": cfg.session_idle_ttl_secs,
                "max_sessions": cfg.max_sessions,
                "max_observers_per_session": cfg.max_observers_per_session,
                "max_buffered_observations": cfg.max_buffered_observations,
            })
        },
        supported_targets: vec![env!("TARGET").to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_roundtrip_has_required_fields() {
        let m: serde_json::Value = serde_json::to_value(build_manifest()).unwrap();
        assert_eq!(m["name"], env!("CARGO_PKG_NAME"));
        assert_eq!(m["version"], env!("CARGO_PKG_VERSION"));
        assert!(!m["description"].as_str().unwrap().is_empty());
        assert!(!m["supported_targets"].as_array().unwrap().is_empty());
    }

    #[test]
    fn default_config_is_exactly_the_live_settings() {
        let cfg = crate::config::McpConfig::default();
        assert_eq!(
            build_manifest().default_config,
            serde_json::json!({
                "api_path": cfg.api_path,
                "allow_void": true,
                "allowed_origins": [],
                "session_idle_ttl_secs": cfg.session_idle_ttl_secs,
                "max_sessions": 16,
                "max_observers_per_session": 100,
                "max_buffered_observations": 500,
            })
        );
    }
}
