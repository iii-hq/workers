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
    /// Slack bot token (`xoxb-`). Required unless `user_token` is set; the bridge
    /// needs it. Falls back to the worker process's `SLACK_BOT_TOKEN` env var when
    /// blank; also supports `"${SLACK_BOT_TOKEN}"`, or `secret://NAME` to read it
    /// from the secrets worker on each use.
    #[serde(default)]
    pub bot_token: String,

    /// Slack user token (`xoxp-`). Required unless `bot_token` is set. Used by
    /// `slack::search::messages`, by any function called with `use_user_token: true`,
    /// and by every function when there is no `bot_token`. Falls back to
    /// `SLACK_USER_TOKEN` when unset/blank. Accepts `secret://NAME`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_token: Option<String>,

    /// Optional Slack app-level token (`xapp-`). When set, the inbound bridge runs
    /// in **Socket Mode** (the worker dials out to Slack over a WebSocket; no
    /// public URL, signing secret, or Event Subscriptions URL needed). Takes
    /// precedence over the HTTP/events ingress. Falls back to `SLACK_APP_TOKEN`
    /// when unset/blank. Accepts `secret://NAME`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_token: Option<String>,

    /// Slack signing secret. Required to enable the inbound bridge (HMAC verify).
    /// Falls back to `SLACK_SIGNING_SECRET` when unset/blank. Accepts `secret://NAME`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_secret: Option<String>,

    /// Root of the Slack Web API: `https://slack.com/api` (default) or GovSlack's
    /// `https://slack-gov.com/api`. Nothing else is accepted, so a token (possibly
    /// from the secrets worker) cannot be sent to another host. A loopback
    /// `http://` root (a local stand-in for tests) is accepted only when the
    /// worker's process sets `SLACK_ALLOW_LOOPBACK_API=1`.
    #[serde(default = "default_api_base_url")]
    pub api_base_url: String,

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

    /// Bridge: answer only full members of the bot's own workspace, and only in
    /// conversations no other organization is in. Guests and outside people are
    /// told so, and their approval clicks do nothing. Read from Slack on every
    /// message (scopes `users:read` and `channels:read`, `groups:read`, `im:read`,
    /// `mpim:read`); what cannot be read is refused. Default false.
    #[serde(default)]
    pub internal_only: bool,

    /// Bridge: fire a harness turn in channels only on an explicit @bot mention.
    /// DMs always run a turn. Default true.
    #[serde(default = "default_true")]
    pub require_mention: bool,

    /// Bridge: on the first mention in a thread, pull prior replies into the
    /// session for context. Default true.
    #[serde(default = "default_true")]
    pub backfill_thread: bool,

    /// Slack user ids (`U…`) besides the person who may talk to the agent through
    /// the bot (a DM to it, a mention of it); `*` lets everybody. Empty (the
    /// default) means only the person: what anybody else writes to the bot is
    /// reported to the control plane as a message for the person, and no turn
    /// starts. It applies only once the worker knows the person (the owner of
    /// `user_token`, or whoever the channel is linked to); before that the bridge
    /// answers everybody, as it always did.
    #[serde(default)]
    pub bridge_users: Vec<String>,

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

    /// Largest file `slack::files::download` returns, in bytes (default 10 MiB,
    /// at most 32 MiB: the content travels base64-encoded, a third larger, in one
    /// engine message, which the SDK caps at 64 MiB). A call's `max_bytes` may
    /// lower it, never raise it.
    #[serde(default = "default_max_download_bytes")]
    pub max_download_bytes: u64,

    /// More Slack workspaces, by name (`^[a-z0-9][a-z0-9_-]{0,63}$`). Each has
    /// its own `bot_token` and/or `user_token` and optionally `api_base_url`.
    /// Functions pick one with their `workspace` argument. The top-level tokens
    /// remain the default workspace.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub workspaces: crate::workspaces::Workspaces,

    /// Names the entry of `workspaces` that is the default workspace (used when
    /// a call names none, and by the bridge) instead of the top-level tokens,
    /// which must then be empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_workspace: Option<String>,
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
/// The largest `max_download_bytes`: 32 MiB, base64 (4/3 larger) inside the
/// SDK's 64 MiB message limit with room for the rest of the response.
pub const MAX_DOWNLOAD_BYTES_CAP: u64 = 32 * 1024 * 1024;

fn default_max_download_bytes() -> u64 {
    10 * 1024 * 1024
}
pub const DEFAULT_API_BASE_URL: &str = "https://slack.com/api";

fn default_api_base_url() -> String {
    DEFAULT_API_BASE_URL.to_string()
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
            api_base_url: default_api_base_url(),
            public_base_url: None,
            default_channel: None,
            allowed_channels: Vec::new(),
            allowed_teams: Vec::new(),
            bridge_users: Vec::new(),
            internal_only: false,
            require_mention: true,
            backfill_thread: true,
            backfill_max_messages: default_backfill_max(),
            default_model: None,
            system_prompt: None,
            functions_allow: default_functions_allow(),
            timeout_ms: default_timeout_ms(),
            max_download_bytes: default_max_download_bytes(),
            workspaces: Default::default(),
            default_workspace: None,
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
        self.api_base_url = expand_env_with(&self.api_base_url, &lookup);
        self.default_workspace = self.default_workspace.map(|v| expand_env_with(&v, &lookup));
        for entry in self.workspaces.values_mut() {
            entry.bot_token = entry.bot_token.take().map(|v| expand_env_with(&v, &lookup));
            entry.user_token = entry
                .user_token
                .take()
                .map(|v| expand_env_with(&v, &lookup));
            entry.api_base_url = entry
                .api_base_url
                .take()
                .map(|v| expand_env_with(&v, &lookup));
        }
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
    /// With `default_workspace` set, the top level holds no tokens, so
    /// `SLACK_BOT_TOKEN` and `SLACK_USER_TOKEN` are not used for it.
    pub fn with_env_fallback(self) -> Self {
        self.with_env_lookup(|name| std::env::var(name).ok())
    }

    pub(crate) fn with_env_lookup<F>(mut self, lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        // A blank `default_workspace` (a cleared field, an unset template) is unset.
        self.default_workspace = self
            .default_workspace
            .take()
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty());
        let non_empty_env = |name: &str| {
            lookup(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let top_level_tokens = self.default_workspace.is_none();
        if top_level_tokens
            && self.bot_token.trim().is_empty()
            && let Some(token) = non_empty_env(BOT_TOKEN_ENV)
        {
            self.bot_token = token;
        }
        if top_level_tokens
            && !self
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
        // A blank API root (a cleared field, an unset template) is the default one.
        if self.api_base_url.trim().is_empty() {
            self.api_base_url = DEFAULT_API_BASE_URL.to_string();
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

    /// Returns an error when neither `bot_token` nor `user_token` is set, or
    /// `api_base_url` is not an accepted API root — used at boot and on
    /// hot-reload. A `secret://` reference counts as set; whether it resolves is
    /// checked when it is used.
    pub fn validate(&self) -> Result<(), String> {
        api_base(&self.api_base_url).map_err(|e| format!("api_base_url: {e}"))?;
        if self.max_download_bytes > MAX_DOWNLOAD_BYTES_CAP {
            return Err(format!(
                "max_download_bytes must be at most {MAX_DOWNLOAD_BYTES_CAP} (32 MiB): a download is returned base64-encoded in one engine message, which the SDK caps at 64 MiB"
            ));
        }
        self.validate_workspaces()
    }

    /// The default workspace has a bot token (literal or reference).
    pub fn has_bot(&self) -> bool {
        self.default_ws().has_bot()
    }

    /// The default workspace has a user token (literal or reference).
    pub fn has_user(&self) -> bool {
        self.default_ws().has_user()
    }

    /// Why a configured bridge transport stays off, if it does: the bridge
    /// posts, streams and approves as the default workspace's bot, so it needs
    /// that bot token.
    pub fn bridge_blocked(&self) -> Option<&'static str> {
        (!self.has_bot() && self.bridge_transport_configured()).then_some(
            "the bridge needs a bot_token in the default workspace; it stays off while only a user_token is set",
        )
    }

    fn bridge_transport_configured(&self) -> bool {
        self.app_token
            .as_deref()
            .is_some_and(|t| !t.trim().is_empty())
            || (self
                .signing_secret
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
                && self.public_base_url().is_some())
    }

    /// Socket Mode is active when an app-level token (`xapp-`) and a bot token
    /// are configured. It dials out to Slack, so no public URL or signing secret
    /// is needed.
    pub fn socket_enabled(&self) -> bool {
        self.has_bot()
            && self
                .app_token
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty())
    }

    /// The HTTP/events inbound bridge is enabled when a bot token, a signing
    /// secret and a public engine URL are configured. Socket Mode takes precedence.
    pub fn http_bridge_enabled(&self) -> bool {
        self.has_bot()
            && !self.socket_enabled()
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

/// The Slack Web API roots a token may be sent to: Slack's and GovSlack's.
pub const SLACK_API_ROOTS: [&str; 2] = ["https://slack.com/api", "https://slack-gov.com/api"];

/// Set by the process, never by configuration: `http://` on a loopback host is an
/// accepted API root only then (`SLACK_ALLOW_LOOPBACK_API=1` at boot, or
/// [`allow_loopback_api_base`] in tests against a local stand-in).
static ALLOW_LOOPBACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The environment variable that lets a loopback API root be used, read at boot.
pub const ALLOW_LOOPBACK_ENV: &str = "SLACK_ALLOW_LOOPBACK_API";

/// Accept `http://` on a loopback host as an API root, for tests against a local
/// stand-in. Whoever can write the configuration cannot turn this on.
pub fn allow_loopback_api_base(on: bool) {
    ALLOW_LOOPBACK.store(on, std::sync::atomic::Ordering::SeqCst);
}

/// Check a Slack Web API root and return it without a trailing slash. Only
/// [`SLACK_API_ROOTS`] is accepted, and `http://` on a loopback host (any port, a
/// local stand-in) only when the process allows it: tokens may come from the
/// secrets worker, so whoever can write the configuration must not be able to
/// send a resolved token to another host, a local service included.
pub fn api_base(raw: &str) -> Result<String, String> {
    api_base_with(
        raw,
        ALLOW_LOOPBACK.load(std::sync::atomic::Ordering::SeqCst),
    )
}

/// [`api_base`] with the loopback switch given explicitly.
pub fn api_base_with(raw: &str, allow_loopback: bool) -> Result<String, String> {
    let refused = || {
        format!(
            "must be {} or {}; tokens (possibly from the secrets worker) are sent there",
            SLACK_API_ROOTS[0], SLACK_API_ROOTS[1]
        )
    };
    let trimmed = raw.trim().trim_end_matches('/');
    let url = reqwest::Url::parse(trimmed).map_err(|_| refused())?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(refused());
    }
    let canonical = url.as_str().trim_end_matches('/');
    if let Some(root) = SLACK_API_ROOTS.iter().find(|root| **root == canonical) {
        return Ok(root.to_string());
    }
    match (url.scheme(), url.host_str()) {
        ("http", Some(host)) if allow_loopback && is_loopback(host) => Ok(canonical.to_string()),
        _ => Err(refused()),
    }
}

/// `localhost`, `127.0.0.0/8` or `[::1]`, as a URL prints its host.
pub fn is_loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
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
        let blank = WorkerConfig {
            bot_token: "  ".into(),
            user_token: Some(" ".into()),
            ..WorkerConfig::default()
        };
        assert!(blank.validate().is_err());
    }

    #[test]
    fn a_user_token_alone_is_enough_but_keeps_the_bridge_off() {
        let cfg = WorkerConfig {
            user_token: Some("secret://SLACK_USER_TOKEN".into()),
            app_token: Some("xapp-1".into()),
            signing_secret: Some("s".into()),
            public_base_url: Some("https://engine.example".into()),
            ..WorkerConfig::default()
        };
        assert!(cfg.validate().is_ok());
        assert!(!cfg.has_bot());
        assert!(!cfg.socket_enabled());
        assert!(!cfg.http_bridge_enabled());
        assert!(!cfg.bridge_enabled());
        assert!(cfg.bridge_blocked().is_some());

        let no_transport = WorkerConfig {
            user_token: Some("xoxp".into()),
            ..WorkerConfig::default()
        };
        assert!(no_transport.bridge_blocked().is_none());
        let with_bot = WorkerConfig {
            bot_token: "xoxb".into(),
            ..cfg.clone()
        };
        assert!(with_bot.bridge_blocked().is_none());
        assert!(with_bot.bridge_enabled());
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
    fn api_base_accepts_only_slack_roots_and_loopback_http() {
        assert_eq!(
            WorkerConfig::default().default_ws().api_base().as_deref(),
            Ok("https://slack.com/api")
        );
        for (ok, canonical) in [
            ("https://slack-gov.com/api/", "https://slack-gov.com/api"),
            ("HTTPS://Slack.com:443/api", "https://slack.com/api"),
        ] {
            assert_eq!(api_base_with(ok, false).as_deref(), Ok(canonical), "{ok}");
        }
        // Loopback only when the process allows it, never by configuration alone.
        for (ok, canonical) in [
            ("http://127.0.0.1:8080/api", "http://127.0.0.1:8080/api"),
            ("http://localhost:9/api", "http://localhost:9/api"),
            ("http://[::1]:9/api", "http://[::1]:9/api"),
        ] {
            assert!(api_base_with(ok, false).is_err(), "{ok}");
            assert_eq!(api_base_with(ok, true).as_deref(), Ok(canonical), "{ok}");
        }
        for bad in [
            "http://slack.com/api",
            "https://evil.example/api",
            "https://slack.com.evil.example/api",
            "https://slack.com/other",
            "https://slack.com:8443/api",
            "https://127.0.0.1/api",
            "http://10.0.0.1/api",
            "ftp://slack.com/api",
            "https://user:pw@slack.com/api",
            "https://slack.com/api?x=1",
            "slack.com/api",
            "",
        ] {
            assert!(api_base_with(bad, true).is_err(), "{bad}");
        }
        let cfg = WorkerConfig {
            bot_token: "xoxb".into(),
            api_base_url: "http://slack.com/api".into(),
            ..WorkerConfig::default()
        };
        assert!(cfg.validate().unwrap_err().starts_with("api_base_url:"));
    }

    #[test]
    fn a_secret_reference_counts_as_a_set_token() {
        let cfg = WorkerConfig {
            bot_token: "secret://SLACK_BOT_TOKEN".into(),
            ..WorkerConfig::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn max_download_bytes_is_capped_at_32_mib() {
        let at_cap = WorkerConfig {
            bot_token: "xoxb".into(),
            max_download_bytes: MAX_DOWNLOAD_BYTES_CAP,
            ..WorkerConfig::default()
        };
        assert!(at_cap.validate().is_ok());
        let above = WorkerConfig {
            max_download_bytes: MAX_DOWNLOAD_BYTES_CAP + 1,
            ..at_cap
        };
        assert!(
            above
                .validate()
                .unwrap_err()
                .starts_with("max_download_bytes must be at most")
        );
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

#[cfg(test)]
mod api_base_env_tests {
    use super::*;

    #[test]
    fn a_blank_api_base_url_is_the_default() {
        let cfg = WorkerConfig {
            bot_token: "xoxb-1".into(),
            api_base_url: " ".into(),
            ..WorkerConfig::default()
        }
        .with_env_lookup(|_| None);
        assert_eq!(cfg.api_base_url, DEFAULT_API_BASE_URL);
        cfg.validate().unwrap();
    }

    #[test]
    fn api_base_url_templates_expand_against_the_worker_env() {
        let env = |name: &str| match name {
            "SLACK_API" => Some("https://slack-gov.com/api".into()),
            _ => None,
        };
        let cfg = WorkerConfig {
            bot_token: "xoxb-1".into(),
            api_base_url: "${SLACK_API}".into(),
            ..WorkerConfig::default()
        }
        .expand_process_env_with(env);
        assert_eq!(cfg.api_base_url, "https://slack-gov.com/api");
        cfg.validate().unwrap();
    }
}

#[cfg(test)]
mod workspace_env_tests {
    use super::*;
    use crate::workspaces::WorkspaceConfig;

    fn env(name: &str) -> Option<String> {
        match name {
            BOT_TOKEN_ENV => Some("xoxb-from-env".into()),
            USER_TOKEN_ENV => Some("xoxp-from-env".into()),
            "ACME_USER" => Some("xoxp-acme".into()),
            _ => None,
        }
    }

    fn named() -> WorkerConfig {
        WorkerConfig {
            default_workspace: Some("acme".into()),
            workspaces: [(
                "acme".to_string(),
                WorkspaceConfig {
                    bot_token: None,
                    user_token: Some("${ACME_USER}".into()),
                    api_base_url: None,
                },
            )]
            .into(),
            ..WorkerConfig::default()
        }
    }

    #[test]
    fn an_exported_token_does_not_fill_the_top_level_of_a_named_default() {
        let cfg = named().expand_process_env_with(env).with_env_lookup(env);
        assert_eq!(cfg.bot_token, "");
        assert_eq!(cfg.user_token, None);
        cfg.validate().unwrap();
    }

    #[test]
    fn a_default_workspace_template_expands_against_the_worker_env() {
        let env = |name: &str| match name {
            "SLACK_DEFAULT_WORKSPACE" => Some("acme".into()),
            "ACME_USER" => Some("xoxp-acme".into()),
            _ => None,
        };
        let cfg = WorkerConfig {
            default_workspace: Some("${SLACK_DEFAULT_WORKSPACE}".into()),
            ..named()
        }
        .expand_process_env_with(env)
        .with_env_lookup(env);
        assert_eq!(cfg.default_workspace.as_deref(), Some("acme"));
        cfg.validate().unwrap();
    }

    #[test]
    fn a_blank_default_workspace_is_unset() {
        let cfg = WorkerConfig {
            default_workspace: Some("  ".into()),
            ..WorkerConfig::default()
        }
        .with_env_lookup(env);
        assert_eq!(cfg.default_workspace, None);
        // So the env fallback fills the top level, and it validates.
        assert_eq!(cfg.bot_token, "xoxb-from-env");
        cfg.validate().unwrap();
    }

    #[test]
    fn templates_in_a_workspace_entry_expand_against_the_worker_env() {
        let cfg = named().expand_process_env_with(env);
        assert_eq!(
            cfg.workspaces["acme"].user_token.as_deref(),
            Some("xoxp-acme")
        );
    }
}
