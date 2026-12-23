//! Endpoint, gateway tools, Origin allow-list and session limits. Reject
//! unknown keys so an unsupported restriction cannot silently do nothing.

use anyhow::Result;
use serde::{Deserialize, Deserializer, de};

use crate::gateway::TOOL_NAMES;

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct McpConfig {
    /// Exact gateway tool names. Omitted means all, an empty list means none.
    #[serde(default = "default_tools", deserialize_with = "parse_tools")]
    pub tools: Vec<String>,
    /// Permit the top-level `void` argument of `iii_call`.
    #[serde(default = "default_allow_void")]
    pub allow_void: bool,
    /// HTTP path of the endpoint (POST, GET for the session's stream, DELETE
    /// to end a session). Several mcp-server workers share one http worker on
    /// different paths.
    #[serde(default = "default_api_path")]
    pub api_path: String,
    /// Functions the http worker runs before each route of the endpoint
    /// (`POST`, `GET` and `DELETE <api_path>`), in order, as a route's
    /// `middleware_function_ids`: e.g. an auth function of the app that
    /// checks the keys it gives its MCP clients and answers 401 to the rest.
    /// It sees only this endpoint's requests, unlike the http worker's global
    /// middleware. Empty: none.
    #[serde(default)]
    pub middleware_function_ids: Vec<String>,
    /// Browser origins allowed besides loopback (exact `scheme://host[:port]`).
    #[serde(default)]
    pub allowed_origins: Vec<String>,
    /// An MCP session idle this long is ended and its observers disposed.
    #[serde(default = "default_session_idle_ttl_secs")]
    pub session_idle_ttl_secs: u64,
    /// Live MCP sessions; `initialize` is refused (503) beyond it.
    #[serde(default = "default_max_sessions")]
    pub max_sessions: usize,
    /// Observers one session may have.
    #[serde(default = "default_max_observers_per_session")]
    pub max_observers_per_session: usize,
    /// Observations held per session; the oldest are dropped beyond it.
    #[serde(default = "default_max_buffered_observations")]
    pub max_buffered_observations: usize,
    /// Register the functions and serve nothing: no `api_path` route, no
    /// reload watch, every MCP request answered 503 with no downstream
    /// call. For interface collection (`config.collect.yaml`), which boots
    /// the worker against a bare engine; it needs neither rbac-proxy nor a
    /// loopback http bind, since nothing reaches the engine through it.
    #[serde(default)]
    pub interface_only: bool,
}

impl McpConfig {
    pub fn allows_tool(&self, name: &str) -> bool {
        self.tools.iter().any(|tool| tool == name)
    }

    pub fn session_limits(&self) -> crate::sessions::SessionLimits {
        crate::sessions::SessionLimits {
            max_sessions: self.max_sessions,
            max_observers: self.max_observers_per_session,
            max_buffered: self.max_buffered_observations,
            idle_ttl: std::time::Duration::from_secs(self.session_idle_ttl_secs),
        }
    }
}

fn default_tools() -> Vec<String> {
    TOOL_NAMES.into_iter().map(String::from).collect()
}

fn parse_tools<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let tools = Vec::<String>::deserialize(d)?;
    for (index, name) in tools.iter().enumerate() {
        if !TOOL_NAMES.contains(&name.as_str()) {
            return Err(de::Error::custom(format!("unknown gateway tool: {name}")));
        }
        if tools[..index].contains(name) {
            return Err(de::Error::custom(format!("duplicate gateway tool: {name}")));
        }
    }
    Ok(tools)
}

fn default_allow_void() -> bool {
    true
}

fn default_api_path() -> String {
    "/mcp".to_string()
}

fn default_session_idle_ttl_secs() -> u64 {
    1800
}

fn default_max_sessions() -> usize {
    16
}

fn default_max_observers_per_session() -> usize {
    100
}

fn default_max_buffered_observations() -> usize {
    500
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            tools: default_tools(),
            allow_void: default_allow_void(),
            api_path: default_api_path(),
            middleware_function_ids: Vec::new(),
            allowed_origins: Vec::new(),
            session_idle_ttl_secs: default_session_idle_ttl_secs(),
            max_sessions: default_max_sessions(),
            max_observers_per_session: default_max_observers_per_session(),
            max_buffered_observations: default_max_buffered_observations(),
            interface_only: false,
        }
    }
}

pub const DEFAULT_ENGINE_URL: &str = "ws://127.0.0.1:49134";

/// Where to connect: `--url`, then `III_MCP_ENGINE_URL`, then `III_URL`.
/// Compose injects `III_URL` (the engine itself) into every worker, so the
/// proxy is named by the variable compose never sets.
pub fn engine_url(
    flag: Option<String>,
    mcp_env: Option<String>,
    iii_env: Option<String>,
) -> String {
    [flag, mcp_env, iii_env]
        .into_iter()
        .flatten()
        .map(|s| s.trim().to_string())
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_ENGINE_URL.to_string())
}

/// The config at `path`: the defaults when there is no file, an error when the
/// file does not parse. A file that names `middleware_function_ids` wrongly must
/// stop the worker, never serve the endpoint unchecked on the defaults.
pub fn load_config(path: &str) -> Result<McpConfig> {
    match std::fs::read_to_string(path) {
        Ok(contents) => Ok(serde_yaml_ng::from_str(&contents)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(McpConfig::default()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_only_is_off_unless_set() {
        assert!(!McpConfig::default().interface_only);
        let c: McpConfig = serde_yaml_ng::from_str("api_path: /mcp").unwrap();
        assert!(!c.interface_only);
        let c: McpConfig = serde_yaml_ng::from_str("interface_only: true").unwrap();
        assert!(c.interface_only);
    }

    #[test]
    fn the_endpoints_middleware_is_read_in_order() {
        let c: McpConfig =
            serde_yaml_ng::from_str("middleware_function_ids: [app::mcp-auth, app::log]").unwrap();
        assert_eq!(c.middleware_function_ids, ["app::mcp-auth", "app::log"]);
    }

    #[test]
    fn a_missing_file_is_the_defaults_and_a_malformed_one_an_error() {
        let dir = std::env::temp_dir().join(format!("mcp-server-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("none.yaml");
        assert_eq!(
            load_config(missing.to_str().unwrap()).unwrap().api_path,
            "/mcp"
        );
        let scalar = dir.join("scalar.yaml");
        std::fs::write(&scalar, "middleware_function_ids: app::mcp-auth\n").unwrap();
        assert!(load_config(scalar.to_str().unwrap()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_collection_config_boots_interface_only() {
        // Release interface collection boots the worker with this file
        // against a bare engine (no rbac-proxy, no http worker).
        let c: McpConfig = serde_yaml_ng::from_str(include_str!("../config.collect.yaml")).unwrap();
        assert!(c.interface_only);
    }

    #[test]
    fn defaults_from_empty_yaml() {
        let cfg: McpConfig = serde_yaml_ng::from_str("{}").unwrap();
        assert_eq!(cfg.tools, TOOL_NAMES);
        assert!(cfg.allow_void);
        assert_eq!(cfg.api_path, "/mcp");
        assert!(cfg.middleware_function_ids.is_empty());
        assert!(cfg.allowed_origins.is_empty());
        assert_eq!(
            (
                cfg.session_idle_ttl_secs,
                cfg.max_sessions,
                cfg.max_observers_per_session,
                cfg.max_buffered_observations
            ),
            (1800, 16, 100, 500)
        );
        let d = McpConfig::default();
        assert_eq!(d.max_buffered_observations, 500);
        assert_eq!((d.max_sessions, d.max_observers_per_session), (16, 100));
    }

    #[test]
    fn the_shipped_config_yaml_is_the_defaults() {
        let cfg: McpConfig = serde_yaml_ng::from_str(include_str!("../config.yaml")).unwrap();
        let d = McpConfig::default();
        assert_eq!(
            (
                cfg.api_path,
                cfg.middleware_function_ids,
                cfg.session_idle_ttl_secs,
                cfg.max_sessions,
                cfg.max_observers_per_session,
                cfg.max_buffered_observations
            ),
            (
                d.api_path,
                d.middleware_function_ids,
                d.session_idle_ttl_secs,
                d.max_sessions,
                d.max_observers_per_session,
                d.max_buffered_observations
            )
        );
        assert_eq!(cfg.tools, d.tools);
        assert_eq!(cfg.allow_void, d.allow_void);
        assert!(!include_str!("../config.yaml").contains("event"));
    }

    #[test]
    fn settings_parse_into_session_limits() {
        let cfg: McpConfig = serde_yaml_ng::from_str(
            "api_path: /x\nallowed_origins: [\"https://console.example.com\"]\nsession_idle_ttl_secs: 60\nmax_sessions: 4\nmax_observers_per_session: 8\nmax_buffered_observations: 10\n",
        )
        .unwrap();
        assert_eq!(cfg.api_path, "/x");
        assert_eq!(
            cfg.allowed_origins,
            vec!["https://console.example.com".to_string()]
        );
        let l = cfg.session_limits();
        assert_eq!(
            (
                l.max_sessions,
                l.max_observers,
                l.max_buffered,
                l.idle_ttl.as_secs()
            ),
            (4, 8, 10, 60)
        );
    }

    #[test]
    fn invalid_or_obsolete_restrictions_cannot_fall_back_to_defaults() {
        for yaml in [
            "tools: functions",
            "tools: null",
            "tools: [iii_call, iii_call]",
            "tools: [iii_call, iii_typo]",
            "tools: ['*']",
            "hidden_prefixes: ['engine::']",
            "require_expose: true",
            "allow_void: 'false'",
            "allow_viod: false",
        ] {
            assert!(
                serde_yaml_ng::from_str::<McpConfig>(yaml).is_err(),
                "{yaml}"
            );
        }
    }

    #[test]
    fn engine_url_prefers_flag_then_mcp_env_then_iii_url() {
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            engine_url(some("ws://flag"), some("ws://mcp"), some("ws://iii")),
            "ws://flag"
        );
        // Compose injects III_URL (the engine); III_MCP_ENGINE_URL names the proxy.
        assert_eq!(
            engine_url(None, some("ws://mcp"), some("ws://iii")),
            "ws://mcp"
        );
        assert_eq!(engine_url(None, None, some("ws://iii")), "ws://iii");
        assert_eq!(engine_url(None, None, None), DEFAULT_ENGINE_URL);
        // Blank values count as unset.
        assert_eq!(
            engine_url(some(" "), some(""), some("ws://iii")),
            "ws://iii"
        );
    }
}
