//! Operator-facing runtime configuration — hot-reloadable via the
//! `configuration` worker (see [`crate::configuration`]).
//!
//! The Slack **API surface** needs only `bot_token`. The **bridge** (inbound
//! events → `harness::send`, streamed replies) additionally needs
//! `signing_secret` + `public_base_url`; when either is missing the worker runs
//! API-surface-only and registers no HTTP routes.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Environment variable names consulted when the corresponding config field is
/// blank or omitted. Explicit non-empty values in configuration always win.
pub const BOT_TOKEN_ENV: &str = "SLACK_BOT_TOKEN";
pub const USER_TOKEN_ENV: &str = "SLACK_USER_TOKEN";
pub const APP_TOKEN_ENV: &str = "SLACK_APP_TOKEN";
pub const SIGNING_SECRET_ENV: &str = "SLACK_SIGNING_SECRET";

/// Paths of the bridge ingress routes (`http::on-request` observers, with a
/// leading `/`), and the suffixes appended to `public_base_url` to build the
/// URLs Slack posts to.
pub const EVENTS_API_PATH: &str = "slack/events";
pub const INTERACTIONS_API_PATH: &str = "slack/interactions";

/// Provider + model id pair forwarded to `harness::send`. Provider-agnostic:
/// validated against `router::models::list`, never a baked-in default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelRef {
    pub provider: String,
    pub id: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    /// Required. Slack bot token (`xoxb-`). Falls back to the worker process's
    /// `SLACK_BOT_TOKEN` env var when blank; also supports `"${SLACK_BOT_TOKEN}"`.
    #[serde(default)]
    pub bot_token: String,

    /// Optional Slack user token (`xoxp-`). Required only by `slack::search::messages`.
    /// Falls back to `SLACK_USER_TOKEN` when unset/blank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_token: Option<String>,

    /// Optional Slack app-level token (`xapp-`). When set, the inbound bridge runs
    /// in **Socket Mode** (the worker dials out to Slack over a WebSocket; no
    /// public URL, signing secret, or Event Subscriptions URL needed). Takes
    /// precedence over the HTTP/events ingress. Falls back to `SLACK_APP_TOKEN`
    /// when unset/blank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_token: Option<String>,

    /// Slack signing secret. Required to enable the inbound bridge (HMAC verify).
    /// Falls back to `SLACK_SIGNING_SECRET` when unset/blank.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_secret: Option<String>,

    /// Public root of the iii engine (e.g. `https://engine.example`). Slack posts
    /// events to `{public_base_url}/slack/events`. Required to enable the bridge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_base_url: Option<String>,

    /// Optional default channel id used as a fallback target for proactive sends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_channel: Option<String>,

    /// Optional allowlist of channel ids the bridge responds in (empty = all).
    #[serde(default)]
    pub allowed_channels: Vec<String>,

    /// Optional allowlist of team ids the bridge accepts (empty = all).
    #[serde(default)]
    pub allowed_teams: Vec<String>,

    /// Bridge: fire a harness turn in channels only on an explicit @bot mention.
    /// DMs always run a turn. Default true.
    #[serde(default = "default_true")]
    pub require_mention: bool,

    /// Bridge: on the first mention in a thread, pull prior replies into the
    /// session for context. Default true.
    #[serde(default = "default_true")]
    pub backfill_thread: bool,

    /// Bridge: cap on backfilled/pending context messages (budget guard).
    #[serde(default = "default_backfill_max")]
    pub backfill_max_messages: u32,

    /// Bridge: model for harness sends. OPTIONAL and provider-agnostic — if unset
    /// the first model from `router::models::list` is used; if set it is validated
    /// against that list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<ModelRef>,

    /// Bridge: optional system prompt appended to every harness send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,

    /// Bridge: globs passed to `harness::send` `options.functions.allow`.
    #[serde(default = "default_functions_allow")]
    pub functions_allow: Vec<String>,

    /// Timeout for Slack Web API and engine RPCs (ms).
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_true() -> bool {
    true
}
fn default_backfill_max() -> u32 {
    50
}
fn default_timeout_ms() -> u64 {
    10_000
}
fn default_functions_allow() -> Vec<String> {
    vec!["slack::*".to_string()]
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            bot_token: String::new(),
            user_token: None,
            app_token: None,
            signing_secret: None,
            public_base_url: None,
            default_channel: None,
            allowed_channels: Vec::new(),
            allowed_teams: Vec::new(),
            require_mention: true,
            backfill_thread: true,
            backfill_max_messages: default_backfill_max(),
            default_model: None,
            system_prompt: None,
            functions_allow: default_functions_allow(),
            timeout_ms: default_timeout_ms(),
        }
    }
}

impl WorkerConfig {
    pub fn from_yaml(yaml: &str) -> Result<Self, String> {
        let expanded = expand_env(yaml);
        serde_yaml_ng::from_str(&expanded).map_err(|e| format!("yaml parse: {e}"))
    }

    pub fn from_file(path: &str) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
        Self::from_yaml(&raw)
    }

    /// Parse a value already env-expanded by the configuration worker.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        serde_json::from_value(value.clone()).map_err(|e| format!("json parse: {e}"))
    }

    /// Expand `${NAME}` / `${NAME:default}` / `${NAME:-default}` templates in
    /// string fields against the worker's own process environment.
    pub fn expand_process_env(self) -> Self {
        self.expand_process_env_with(|name| std::env::var(name).ok())
    }

    pub(crate) fn expand_process_env_with<F>(mut self, lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        self.bot_token = expand_env_with(&self.bot_token, &lookup);
        self.user_token = self.user_token.map(|v| expand_env_with(&v, &lookup));
        self.app_token = self.app_token.map(|v| expand_env_with(&v, &lookup));
        self.signing_secret = self.signing_secret.map(|v| expand_env_with(&v, &lookup));
        self.public_base_url = self.public_base_url.map(|v| expand_env_with(&v, &lookup));
        self.default_channel = self.default_channel.map(|v| expand_env_with(&v, &lookup));
        self.allowed_channels = self
            .allowed_channels
            .into_iter()
            .map(|v| expand_env_with(&v, &lookup))
            .collect();
        self.allowed_teams = self
            .allowed_teams
            .into_iter()
            .map(|v| expand_env_with(&v, &lookup))
            .collect();
        self.default_model = self.default_model.map(|m| ModelRef {
            provider: expand_env_with(&m.provider, &lookup),
            id: expand_env_with(&m.id, &lookup),
        });
        self.system_prompt = self.system_prompt.map(|v| expand_env_with(&v, &lookup));
        self.functions_allow = self
            .functions_allow
            .into_iter()
            .map(|v| expand_env_with(&v, &lookup))
            .collect();
        self
    }

    /// Fill blank/omitted credential fields from the worker's own environment
    /// (`SLACK_BOT_TOKEN`, `SLACK_USER_TOKEN`, `SLACK_APP_TOKEN`, `SLACK_SIGNING_SECRET`).
    ///
    /// Explicit non-empty values from configuration always take precedence so
    /// console edits and hot-reloads continue to override the process environment.
    pub fn with_env_fallback(self) -> Self {
        self.with_env_lookup(|name| std::env::var(name).ok())
    }

    pub(crate) fn with_env_lookup<F>(mut self, lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let non_empty_env = |name: &str| {
            lookup(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        if self.bot_token.trim().is_empty()
            && let Some(token) = non_empty_env(BOT_TOKEN_ENV)
        {
            self.bot_token = token;
        }
        if !self
            .user_token
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty())
        {
            self.user_token = non_empty_env(USER_TOKEN_ENV);
        }
        if !self
            .app_token
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty())
        {
            self.app_token = non_empty_env(APP_TOKEN_ENV);
        }
        if !self
            .signing_secret
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty())
        {
            self.signing_secret = non_empty_env(SIGNING_SECRET_ENV);
        }
        self
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("WorkerConfig serializes")
    }

    pub fn json_schema() -> Value {
        let root = schemars::schema_for!(WorkerConfig);
        let mut schema =
            serde_json::to_value(&root.schema).expect("WorkerConfig JSON Schema serializes");
        if let Some(obj) = schema.as_object_mut() {
            if !root.definitions.is_empty() {
                obj.insert(
                    "definitions".into(),
                    serde_json::to_value(&root.definitions).expect("definitions serialize"),
                );
            }
            obj.insert("example".into(), WorkerConfig::default().to_json());
        }
        schema
    }

    /// Returns an error when `bot_token` is empty — used at boot and on hot-reload.
    pub fn validate(&self) -> Result<(), String> {
        if self.bot_token.trim().is_empty() {
            return Err(format!(
                "bot_token must be a non-empty string (set `bot_token` in configuration or export {BOT_TOKEN_ENV})"
            ));
        }
        Ok(())
    }

    /// Socket Mode is active when an app-level token (`xapp-`) is configured.
    /// It dials out to Slack, so no public URL or signing secret is needed.
    pub fn socket_enabled(&self) -> bool {
        self.app_token
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty())
    }

    /// The HTTP/events inbound bridge is enabled when a signing secret and a
    /// public engine URL are configured. Socket Mode takes precedence.
    pub fn http_bridge_enabled(&self) -> bool {
        !self.socket_enabled()
            && self
                .signing_secret
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            && self.public_base_url().is_some()
    }

    /// Any inbound bridge (socket or http) is active.
    pub fn bridge_enabled(&self) -> bool {
        self.socket_enabled() || self.http_bridge_enabled()
    }

    /// Normalized public engine root (no trailing slash), if set.
    pub fn public_base_url(&self) -> Option<String> {
        let raw = self
            .public_base_url
            .as_deref()?
            .trim()
            .trim_end_matches('/');
        (!raw.is_empty()).then(|| raw.to_string())
    }

    pub fn events_url(&self) -> Option<String> {
        self.public_base_url()
            .map(|b| format!("{b}/{EVENTS_API_PATH}"))
    }
}

/// Expand `${NAME}`, `${NAME:default}`, and `${NAME:-default}` against the
/// process env (empty when unset and no default is given).
fn expand_env(input: &str) -> String {
    expand_env_with(input, |name| std::env::var(name).ok())
}

fn expand_env_with<F>(input: &str, lookup: F) -> String
where
    F: Fn(&str) -> Option<String>,
{
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        rest = &rest[start + 2..];
        if let Some(end) = rest.find('}') {
            let expr = &rest[..end];
            let (name, default_val) = match expr.split_once(':') {
                Some((n, after_colon)) => {
                    if let Some(d) = after_colon.strip_prefix('-') {
                        (n, Some((d, true)))
                    } else {
                        (n, Some((after_colon, false)))
                    }
                }
                None => (expr, None),
            };
            match (lookup(name), default_val) {
                (Some(val), Some((def, true))) if val.is_empty() => out.push_str(def),
                (Some(val), _) => out.push_str(&val),
                (None, Some((def, _))) => out.push_str(def),
                (None, None) => {}
            }
            rest = &rest[end + 1..];
        } else {
            out.push_str("${");
            break;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_from_empty_json() {
        let cfg = WorkerConfig::from_json(&json!({})).unwrap();
        assert_eq!(cfg.timeout_ms, 10_000);
        assert!(cfg.require_mention);
        assert!(cfg.backfill_thread);
        assert_eq!(cfg.backfill_max_messages, 50);
        assert!(!cfg.bridge_enabled());
    }

    #[test]
    fn validate_rejects_empty_token() {
        assert!(WorkerConfig::default().validate().is_err());
    }

    #[test]
    fn validate_accepts_nonempty_token() {
        let cfg = WorkerConfig {
            bot_token: "xoxb-test".into(),
            ..WorkerConfig::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn bridge_enabled_requires_secret_and_url() {
        let cfg = WorkerConfig {
            bot_token: "xoxb".into(),
            signing_secret: Some("s".into()),
            public_base_url: Some("https://engine.example/".into()),
            ..WorkerConfig::default()
        };
        assert!(cfg.bridge_enabled());
        assert_eq!(
            cfg.events_url().as_deref(),
            Some("https://engine.example/slack/events")
        );

        let no_url = WorkerConfig {
            public_base_url: None,
            ..cfg.clone()
        };
        assert!(!no_url.bridge_enabled());
    }

    #[test]
    fn socket_mode_enabled_by_app_token() {
        let cfg = WorkerConfig {
            bot_token: "xoxb".into(),
            app_token: Some("xapp-1".into()),
            ..WorkerConfig::default()
        };
        assert!(cfg.socket_enabled());
        assert!(cfg.bridge_enabled());
        // An empty/whitespace app_token does not enable socket mode.
        let blank = WorkerConfig {
            app_token: Some("  ".into()),
            ..cfg.clone()
        };
        assert!(!blank.socket_enabled());
    }

    #[test]
    fn socket_takes_precedence_over_http() {
        // Both transports configured: socket wins, http bridge is suppressed.
        let cfg = WorkerConfig {
            bot_token: "xoxb".into(),
            app_token: Some("xapp-1".into()),
            signing_secret: Some("s".into()),
            public_base_url: Some("https://engine.example".into()),
            ..WorkerConfig::default()
        };
        assert!(cfg.socket_enabled());
        assert!(!cfg.http_bridge_enabled());
        assert!(cfg.bridge_enabled());
    }

    #[test]
    fn no_bridge_without_any_transport() {
        let cfg = WorkerConfig {
            bot_token: "xoxb".into(),
            ..WorkerConfig::default()
        };
        assert!(!cfg.socket_enabled());
        assert!(!cfg.http_bridge_enabled());
        assert!(!cfg.bridge_enabled());
    }

    #[test]
    fn rejects_unknown_fields() {
        assert!(WorkerConfig::from_yaml("bogus_field: 1\n").is_err());
    }

    #[test]
    fn shipped_collect_config_boots_for_interface_collection() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/config.collect.yaml");
        let cfg = WorkerConfig::from_file(path).expect("config.collect.yaml parses");
        cfg.validate()
            .expect("config.collect.yaml must boot for CI interface collection");
    }

    #[test]
    fn env_fallback_populates_blank_tokens_and_preserves_explicit_values() {
        let env = |name: &str| match name {
            BOT_TOKEN_ENV => Some("xoxb-from-env".into()),
            USER_TOKEN_ENV => Some("xoxp-from-env".into()),
            APP_TOKEN_ENV => Some("xapp-from-env".into()),
            SIGNING_SECRET_ENV => Some("sec-from-env".into()),
            _ => None,
        };

        let defaulted = WorkerConfig::default().with_env_lookup(env);
        assert_eq!(defaulted.bot_token, "xoxb-from-env");
        assert_eq!(defaulted.user_token.as_deref(), Some("xoxp-from-env"));
        assert_eq!(defaulted.app_token.as_deref(), Some("xapp-from-env"));
        assert_eq!(defaulted.signing_secret.as_deref(), Some("sec-from-env"));
        assert!(defaulted.validate().is_ok());

        // Explicit non-empty configuration overrides the process environment.
        let explicit = WorkerConfig {
            bot_token: "xoxb-explicit".into(),
            user_token: Some("  ".into()),
            app_token: Some("xapp-explicit".into()),
            signing_secret: Some("sec-explicit".into()),
            ..WorkerConfig::default()
        }
        .with_env_lookup(env);
        assert_eq!(explicit.bot_token, "xoxb-explicit");
        assert_eq!(explicit.user_token.as_deref(), Some("xoxp-from-env"));
        assert_eq!(explicit.app_token.as_deref(), Some("xapp-explicit"));
        assert_eq!(explicit.signing_secret.as_deref(), Some("sec-explicit"));
    }

    #[test]
    fn expand_process_env_resolves_worker_templates_and_defaults() {
        let env = |name: &str| match name {
            "SLACK_BOT_TOKEN" => Some("xoxb-worker".into()),
            "EMPTY_VAR" => Some(String::new()),
            "TEAM_ID" => Some("T123".into()),
            "MODEL_PROVIDER" => Some("anthropic".into()),
            _ => None,
        };

        let cfg = WorkerConfig {
            bot_token: "${SLACK_BOT_TOKEN}".into(),
            signing_secret: Some("${SLACK_SIGNING_SECRET:-fallback-secret}".into()),
            user_token: Some("${EMPTY_VAR:-xoxp-default}".into()),
            public_base_url: Some("${SLACK_PUBLIC_URL:https://slack.example/a:-b}".into()),
            allowed_channels: vec!["${CHANNEL:C123}".into(), "C999".into()],
            allowed_teams: vec!["${TEAM_ID}".into()],
            default_model: Some(ModelRef {
                provider: "${MODEL_PROVIDER}".into(),
                id: "${MODEL_ID:-claude-sonnet}".into(),
            }),
            system_prompt: Some("Hello ${PROMPT_TAG:world}".into()),
            functions_allow: vec!["${FN_GLOB:slack::*}".into()],
            ..WorkerConfig::default()
        }
        .expand_process_env_with(env)
        .with_env_lookup(env);

        assert_eq!(cfg.bot_token, "xoxb-worker");
        assert_eq!(cfg.signing_secret.as_deref(), Some("fallback-secret"));
        assert_eq!(cfg.user_token.as_deref(), Some("xoxp-default"));
        assert_eq!(
            cfg.public_base_url.as_deref(),
            Some("https://slack.example/a:-b")
        );
        assert_eq!(cfg.allowed_channels, vec!["C123", "C999"]);
        assert_eq!(cfg.allowed_teams, vec!["T123"]);
        assert_eq!(
            cfg.default_model,
            Some(ModelRef {
                provider: "anthropic".into(),
                id: "claude-sonnet".into(),
            })
        );
        assert_eq!(cfg.system_prompt.as_deref(), Some("Hello world"));
        assert_eq!(cfg.functions_allow, vec!["slack::*"]);
    }
}
