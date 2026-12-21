//! Operator-facing runtime configuration — fully hot-reloadable via the
//! `configuration` worker (see [`crate::configuration`]).
//!
//! Telegram update ingress is selected by an `updates` block: a `name`
//! discriminator plus a nested, adapter-specific `config` object (the same
//! shape session-manager uses for its storage `adapter`):
//!
//! ```yaml
//! updates:
//!   name: polling
//!   config:
//!     timeout_seconds: 50
//! ```
//!
//! or
//!
//! ```yaml
//! updates:
//!   name: webhook
//!   config:
//!     base_url: https://your-engine.example   # iii engine root; the bot
//!                                              # appends /telegram-bot/webhook
//!     secret: optional-secret
//! ```

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// How much of the agent transcript is mirrored to Telegram.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Verbosity {
    #[default]
    None,
    Minimal,
    High,
    Debug,
}

/// Whether mid-turn messages merge into the running turn or queue locally.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SteeringMode {
    #[default]
    Steering,
    Fifo,
}

/// Whether `system_prompt` replaces the harness's built-in prompt or is
/// appended to it. `override` (default) keeps the previous behaviour;
/// `enrich` layers `system_prompt` on top of the built-in prompt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SystemPromptMode {
    Override,
    #[default]
    Enrich,
}

/// Whether the built-in Telegram channel-context prompt is layered onto every
/// send. `auto` (default) tells the agent it is running in Telegram (how its
/// output is delivered, how to reach the user later, formatting limits); `off`
/// omits it for operators who want full control of the prompt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ChannelContext {
    #[default]
    Auto,
    Off,
}

/// Model reasoning depth forwarded to `harness::send` `options.thinking_level`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingLevel {
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
}

/// Streaming transport for assistant output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StreamTransport {
    #[default]
    Auto,
    Draft,
    Edit,
}

#[derive(Serialize, Debug, Clone, PartialEq, JsonSchema)]
pub struct StreamingConfig {
    #[serde(default)]
    pub transport: StreamTransport,
    #[serde(default = "default_draft_id_seed")]
    pub draft_id_seed: i32,
    #[serde(default = "default_draft_throttle_ms")]
    pub draft_throttle_ms: u64,
    /// Settle window (ms) a new-message creation waits before claiming its
    /// ordering slot, so near-simultaneous sibling entries register first
    /// and post in append order.
    #[serde(default = "default_create_settle_ms")]
    pub create_settle_ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct StreamingConfigRaw {
    #[serde(default)]
    transport: StreamTransport,
    #[serde(default = "default_draft_id_seed")]
    draft_id_seed: i32,
    #[serde(default = "default_draft_throttle_ms")]
    draft_throttle_ms: u64,
    #[serde(default = "default_create_settle_ms")]
    create_settle_ms: u64,
    #[serde(default, deserialize_with = "deserialize_ignored")]
    use_rich: IgnoredField,
}

impl<'de> Deserialize<'de> for StreamingConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = StreamingConfigRaw::deserialize(deserializer)?;
        Ok(Self {
            transport: raw.transport,
            draft_id_seed: raw.draft_id_seed,
            draft_throttle_ms: raw.draft_throttle_ms,
            create_settle_ms: raw.create_settle_ms,
        })
    }
}

impl Default for StreamingConfig {
    fn default() -> Self {
        Self {
            transport: StreamTransport::default(),
            draft_id_seed: default_draft_id_seed(),
            draft_throttle_ms: default_draft_throttle_ms(),
            create_settle_ms: default_create_settle_ms(),
        }
    }
}

/// Provider + model id pair used in harness sends and session metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelRef {
    /// Provider id (e.g. `anthropic`).
    pub provider: String,
    /// Model id (e.g. `claude-sonnet-4`).
    pub id: String,
}

/// Update ingress selection. Adjacently tagged (`name` + `config`) so the
/// wire shape mirrors session-manager and `schemars` emits a `oneOf` the
/// console renders as a variant picker.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(tag = "name", content = "config", rename_all = "snake_case")]
pub enum UpdatesAdapter {
    /// Long-poll `getUpdates` in a background task (default; no public URL needed).
    Polling(PollingConfig),
    /// Telegram POSTs updates to the worker's `http::on-request` route.
    Webhook(WebhookConfig),
}

impl Default for UpdatesAdapter {
    fn default() -> Self {
        UpdatesAdapter::Polling(PollingConfig::default())
    }
}

/// Settings for the `polling` adapter.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PollingConfig {
    /// `getUpdates` long-poll timeout in seconds (Telegram max: 50).
    #[serde(default = "default_poll_timeout_seconds")]
    pub timeout_seconds: u64,
}

impl Default for PollingConfig {
    fn default() -> Self {
        Self {
            timeout_seconds: default_poll_timeout_seconds(),
        }
    }
}

/// HTTP path of the webhook ingress route (an `http::on-request` observer),
/// and the suffix appended to the operator-supplied iii root to build the
/// Telegram webhook URL. Single source of truth for both the route
/// (see [`crate::functions::observe_webhook_route`]) and URL derivation
/// (see [`WebhookConfig::endpoint_url`]).
pub const WEBHOOK_API_PATH: &str = "telegram-bot/webhook";

/// Settings for the `webhook` adapter.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookConfig {
    /// Public iii engine root (e.g. `https://your-engine.example`). The bot
    /// appends its own webhook path (`/telegram-bot/webhook`) when registering
    /// with Telegram — operators do not repeat the path. The legacy `url` key
    /// (a full endpoint) is still accepted via alias for backward compatibility.
    #[serde(alias = "url")]
    pub base_url: String,

    /// Optional `X-Telegram-Bot-Api-Secret-Token` header value for validation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

impl WebhookConfig {
    /// The full endpoint Telegram should POST updates to:
    /// `{base_url}/telegram-bot/webhook`. Returns `None` when `base_url` is
    /// empty/whitespace (no ingress to register). If `base_url` already ends
    /// with the webhook path (a legacy full-URL config), it is used as-is so
    /// existing deployments keep working without double-appending the path.
    pub fn endpoint_url(&self) -> Option<String> {
        let base = self.base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return None;
        }
        if base.ends_with(WEBHOOK_API_PATH) {
            Some(base.to_string())
        } else {
            Some(format!("{base}/{WEBHOOK_API_PATH}"))
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    /// Required. Telegram Bot API token. Env-expandable: `"${TELEGRAM_BOT_TOKEN}"`.
    #[serde(default)]
    pub bot_token: String,

    /// Update ingress adapter (`polling` or `webhook`) plus its settings.
    #[serde(default)]
    pub updates: UpdatesAdapter,

    /// When set, `/start` skips the model picker and uses this model for new chats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<ModelRef>,

    /// How much transcript detail is sent to Telegram.
    #[serde(default)]
    pub verbosity: Verbosity,

    /// Default model reasoning depth for harness sends (omit = provider default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_thinking_level: Option<ThinkingLevel>,

    /// Assistant output streaming settings.
    #[serde(default)]
    pub streaming: StreamingConfig,

    /// `steering` folds mid-turn messages into the running turn; `fifo` queues locally.
    #[serde(default)]
    pub steering_mode: SteeringMode,

    /// Globs passed to `harness::send` `options.functions.allow`.
    #[serde(default)]
    pub functions_allow: Vec<String>,

    /// Optional system prompt for every harness send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,

    /// How `system_prompt` combines with the harness's built-in prompt:
    /// `override` replaces it, `enrich` appends to it.
    #[serde(default)]
    pub system_prompt_mode: SystemPromptMode,

    /// Whether to layer the built-in Telegram channel-context prompt onto every
    /// send. `auto` (default) injects it; `off` omits it.
    #[serde(default)]
    pub channel_context: ChannelContext,

    /// Chat or user ids (numbers) besides the paired chat that may talk to the
    /// agent through the bot; `*` lets everybody. Empty (the default) means only
    /// the paired chat: what any other chat writes to the bot is reported to the
    /// control plane as a message for the person, and no turn starts. It applies
    /// only once a chat is linked; before that the bot answers everybody, as it
    /// always did.
    #[serde(default, deserialize_with = "deserialize_ids")]
    #[schemars(with = "Vec<String>")]
    pub bridge_users: Vec<String>,

    /// Root of the Bot API: `https://api.telegram.org` (default). Nothing else
    /// is accepted, so the bot token cannot be sent to another host. A loopback
    /// `http://` root (a local stand-in for tests and demos) is accepted only
    /// when the worker's process sets `TELEGRAM_ALLOW_LOOPBACK_API=1`.
    #[serde(default = "default_api_base_url")]
    pub api_base_url: String,

    /// Timeout for harness, approval, state, and configuration RPCs (ms).
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

/// Signature of the adapter-defining config fields (see [`WorkerConfig::boot_signature`]).
#[derive(Clone, Debug, PartialEq)]
pub struct BootSignature {
    pub updates: UpdatesAdapter,
}

impl WorkerConfig {
    pub fn from_yaml(yaml: &str) -> Result<Self, String> {
        let expanded = expand_env(yaml);
        let raw: WorkerConfigRaw =
            serde_yaml_ng::from_str(&expanded).map_err(|e| format!("yaml parse: {e}"))?;
        Ok(raw.into())
    }

    pub fn from_file(path: &str) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
        Self::from_yaml(&raw)
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        let raw: WorkerConfigRaw =
            serde_json::from_value(value.clone()).map_err(|e| format!("json parse: {e}"))?;
        Ok(raw.into())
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

    /// The updates-adapter-defining fields. The reload path compares this to
    /// decide whether ingress must be restarted (adapter swap) or only the
    /// shared config snapshot changes (list limits, token, etc.).
    pub fn boot_signature(&self) -> BootSignature {
        BootSignature {
            updates: self.updates.clone(),
        }
    }

    pub fn resolve_updates(&self) -> UpdatesAdapter {
        self.updates.clone()
    }

    /// Returns an error when `bot_token` is empty — used at boot and on hot-reload.
    pub fn validate(&self) -> Result<(), String> {
        if self.bot_token.trim().is_empty() {
            return Err("bot_token must be a non-empty string".into());
        }
        api_base(&self.api_base_url).map_err(|e| format!("api_base_url: {e}"))?;
        Ok(())
    }
}

/// Wire shape accepting deprecated timeout and display fields for migration.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct WorkerConfigRaw {
    #[serde(default)]
    bot_token: String,
    #[serde(default)]
    updates: UpdatesAdapter,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_model: Option<ModelRef>,
    #[serde(default)]
    verbosity: Verbosity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_thinking_level: Option<ThinkingLevel>,
    #[serde(default)]
    streaming: StreamingConfig,
    #[serde(default)]
    steering_mode: SteeringMode,
    #[serde(default)]
    functions_allow: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    system_prompt: Option<String>,
    #[serde(default)]
    system_prompt_mode: SystemPromptMode,
    #[serde(default)]
    channel_context: ChannelContext,
    #[serde(default, deserialize_with = "deserialize_ids")]
    bridge_users: Vec<String>,
    #[serde(default = "default_api_base_url")]
    api_base_url: String,
    #[serde(default, deserialize_with = "deserialize_optional_u64")]
    timeout_ms: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_optional_u64")]
    harness_send_timeout_ms: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_optional_u64")]
    approval_timeout_ms: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_optional_u64")]
    state_timeout_ms: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_ignored")]
    thinking_display: IgnoredField,
    #[serde(default, deserialize_with = "deserialize_ignored")]
    use_rich: IgnoredField,
    #[serde(default, deserialize_with = "deserialize_ignored")]
    edit_throttle_ms: IgnoredField,
}

#[derive(Default)]
struct IgnoredField;

fn deserialize_ignored<'de, D>(deserializer: D) -> Result<IgnoredField, D::Error>
where
    D: Deserializer<'de>,
{
    let _ = Value::deserialize(deserializer)?;
    Ok(IgnoredField)
}

fn deserialize_optional_u64<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<u64>::deserialize(deserializer)
}

impl From<WorkerConfigRaw> for WorkerConfig {
    fn from(raw: WorkerConfigRaw) -> Self {
        let timeout_ms = raw
            .timeout_ms
            .or(raw.harness_send_timeout_ms)
            .or(raw.approval_timeout_ms)
            .or(raw.state_timeout_ms)
            .unwrap_or_else(default_timeout_ms);
        Self {
            bot_token: raw.bot_token,
            updates: raw.updates,
            default_model: raw.default_model,
            verbosity: raw.verbosity,
            default_thinking_level: raw.default_thinking_level,
            streaming: raw.streaming,
            steering_mode: raw.steering_mode,
            functions_allow: raw.functions_allow,
            system_prompt: raw.system_prompt,
            system_prompt_mode: raw.system_prompt_mode,
            channel_context: raw.channel_context,
            bridge_users: raw.bridge_users,
            api_base_url: raw.api_base_url,
            timeout_ms,
        }
    }
}

pub const DEFAULT_API_BASE_URL: &str = "https://api.telegram.org";

fn default_api_base_url() -> String {
    DEFAULT_API_BASE_URL.to_string()
}

/// Ids as text: a YAML or JSON list may write them as numbers.
fn deserialize_ids<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Number(i64),
        Text(String),
    }
    Ok(Vec::<Id>::deserialize(deserializer)?
        .into_iter()
        .map(|id| match id {
            Id::Number(n) => n.to_string(),
            Id::Text(t) => t.trim().to_string(),
        })
        .collect())
}

/// Set by the process, never by configuration: `http://` on a loopback host is an
/// accepted API root only then (`TELEGRAM_ALLOW_LOOPBACK_API=1` at boot, or
/// [`allow_loopback_api_base`] in tests against a local stand-in).
static ALLOW_LOOPBACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The environment variable that lets a loopback API root be used, read at boot.
pub const ALLOW_LOOPBACK_ENV: &str = "TELEGRAM_ALLOW_LOOPBACK_API";

/// Accept `http://` on a loopback host as an API root, for tests and demos
/// against a local stand-in. Whoever can write the configuration cannot turn
/// this on.
pub fn allow_loopback_api_base(on: bool) {
    ALLOW_LOOPBACK.store(on, std::sync::atomic::Ordering::SeqCst);
}

/// Check a Bot API root and return it without a trailing slash. Only
/// [`DEFAULT_API_BASE_URL`] is accepted, and `http://` on a loopback host (any
/// port, a local stand-in) only when the process allows it: the bot token is in
/// every URL, so whoever can write the configuration must not be able to send it
/// to another host.
pub fn api_base(raw: &str) -> Result<String, String> {
    api_base_with(
        raw,
        ALLOW_LOOPBACK.load(std::sync::atomic::Ordering::SeqCst),
    )
}

/// [`api_base`] with the loopback switch given explicitly.
pub fn api_base_with(raw: &str, allow_loopback: bool) -> Result<String, String> {
    let refused = || format!("must be {DEFAULT_API_BASE_URL}; the bot token is sent there");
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
    if canonical == DEFAULT_API_BASE_URL {
        return Ok(canonical.to_string());
    }
    match (url.scheme(), url.host_str()) {
        ("http", Some(host)) if allow_loopback && is_loopback(host) => Ok(canonical.to_string()),
        _ => Err(refused()),
    }
}

/// `localhost`, `127.0.0.0/8` or `[::1]`, as a URL prints its host.
fn is_loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn default_poll_timeout_seconds() -> u64 {
    50
}

fn default_timeout_ms() -> u64 {
    10_000
}

fn default_draft_id_seed() -> i32 {
    1
}

fn default_draft_throttle_ms() -> u64 {
    300
}

fn default_create_settle_ms() -> u64 {
    50
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            bot_token: String::new(),
            updates: UpdatesAdapter::default(),
            default_model: None,
            verbosity: Verbosity::default(),
            default_thinking_level: None,
            streaming: StreamingConfig::default(),
            steering_mode: SteeringMode::default(),
            functions_allow: Vec::new(),
            system_prompt: None,
            system_prompt_mode: SystemPromptMode::default(),
            channel_context: ChannelContext::default(),
            bridge_users: Vec::new(),
            api_base_url: default_api_base_url(),
            timeout_ms: default_timeout_ms(),
        }
    }
}

fn expand_env(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        rest = &rest[start + 2..];
        if let Some(end) = rest.find('}') {
            let name = &rest[..end];
            let val = std::env::var(name).unwrap_or_default();
            out.push_str(&val);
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
        assert_eq!(cfg.verbosity, Verbosity::None);
        assert_eq!(cfg.steering_mode, SteeringMode::Steering);
        assert_eq!(cfg.timeout_ms, 10_000);
        assert!(matches!(cfg.updates, UpdatesAdapter::Polling(_)));
        assert_eq!(cfg.system_prompt_mode, SystemPromptMode::Enrich);
        assert_eq!(cfg.channel_context, ChannelContext::Auto);
    }

    #[test]
    fn parses_channel_context_off() {
        let cfg = WorkerConfig::from_json(&json!({ "channel_context": "off" })).unwrap();
        assert_eq!(cfg.channel_context, ChannelContext::Off);
    }

    #[test]
    fn parses_system_prompt_mode_enrich() {
        let cfg = WorkerConfig::from_json(&json!({ "system_prompt_mode": "enrich" })).unwrap();
        assert_eq!(cfg.system_prompt_mode, SystemPromptMode::Enrich);
    }

    #[test]
    fn parses_polling_adapter() {
        let yaml = "updates:\n  name: polling\n  config:\n    timeout_seconds: 30";
        let cfg = WorkerConfig::from_yaml(yaml).unwrap();
        let UpdatesAdapter::Polling(p) = cfg.updates else {
            panic!("expected polling");
        };
        assert_eq!(p.timeout_seconds, 30);
    }

    #[test]
    fn parses_webhook_adapter() {
        let yaml = "updates:\n  name: webhook\n  config:\n    base_url: https://engine.example\n    secret: s";
        let cfg = WorkerConfig::from_yaml(yaml).unwrap();
        let UpdatesAdapter::Webhook(w) = cfg.updates else {
            panic!("expected webhook");
        };
        assert_eq!(w.base_url, "https://engine.example");
        assert_eq!(w.secret.as_deref(), Some("s"));
    }

    #[test]
    fn webhook_legacy_url_alias_still_parses() {
        let yaml = "updates:\n  name: webhook\n  config:\n    url: https://engine.example/telegram-bot/webhook";
        let cfg = WorkerConfig::from_yaml(yaml).unwrap();
        let UpdatesAdapter::Webhook(w) = cfg.updates else {
            panic!("expected webhook");
        };
        assert_eq!(w.base_url, "https://engine.example/telegram-bot/webhook");
    }

    #[test]
    fn endpoint_url_appends_path_to_root_and_preserves_full_url() {
        let root = WebhookConfig {
            base_url: "https://engine.example/".into(),
            secret: None,
        };
        assert_eq!(
            root.endpoint_url().as_deref(),
            Some("https://engine.example/telegram-bot/webhook")
        );

        let full = WebhookConfig {
            base_url: "https://engine.example/telegram-bot/webhook".into(),
            secret: None,
        };
        assert_eq!(
            full.endpoint_url().as_deref(),
            Some("https://engine.example/telegram-bot/webhook")
        );

        let empty = WebhookConfig {
            base_url: "  ".into(),
            secret: None,
        };
        assert_eq!(empty.endpoint_url(), None);
    }

    #[test]
    fn boot_signature_detects_adapter_swap() {
        let polling = WorkerConfig {
            bot_token: "t".into(),
            updates: UpdatesAdapter::Polling(PollingConfig::default()),
            ..WorkerConfig::default()
        };
        let webhook = WorkerConfig {
            updates: UpdatesAdapter::Webhook(WebhookConfig {
                base_url: "https://x".into(),
                secret: None,
            }),
            ..polling.clone()
        };
        assert_ne!(polling.boot_signature(), webhook.boot_signature());
        assert_eq!(polling.boot_signature(), polling.boot_signature());
    }

    #[test]
    fn validate_rejects_empty_token() {
        assert!(WorkerConfig::default().validate().is_err());
    }

    #[test]
    fn validate_accepts_nonempty_token() {
        let cfg = WorkerConfig {
            bot_token: "123:ABC".into(),
            ..WorkerConfig::default()
        };
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn parses_streaming_config() {
        let yaml = r#"
default_thinking_level: medium
streaming:
  transport: draft
"#;
        let cfg = WorkerConfig::from_yaml(yaml).unwrap();
        assert_eq!(cfg.default_thinking_level, Some(ThinkingLevel::Medium));
        assert_eq!(cfg.streaming.transport, StreamTransport::Draft);
    }

    #[test]
    fn timeout_ms_accepts_deprecated_field_names() {
        let from_harness =
            WorkerConfig::from_json(&json!({ "harness_send_timeout_ms": 8000 })).unwrap();
        assert_eq!(from_harness.timeout_ms, 8000);

        let from_approval =
            WorkerConfig::from_json(&json!({ "approval_timeout_ms": 7000 })).unwrap();
        assert_eq!(from_approval.timeout_ms, 7000);

        let from_state = WorkerConfig::from_json(&json!({ "state_timeout_ms": 6000 })).unwrap();
        assert_eq!(from_state.timeout_ms, 6000);

        let explicit = WorkerConfig::from_json(&json!({ "timeout_ms": 5000 })).unwrap();
        assert_eq!(explicit.timeout_ms, 5000);
    }

    #[test]
    fn ignores_removed_display_fields() {
        let cfg = WorkerConfig::from_json(&json!({
            "thinking_display": "separate",
            "use_rich": true,
            "edit_throttle_ms": 500,
            "streaming": { "use_rich": true }
        }))
        .unwrap();
        assert_eq!(cfg.timeout_ms, 10_000);
    }

    #[test]
    fn shipped_collect_config_boots_for_interface_collection() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/config.collect.yaml");
        let cfg = WorkerConfig::from_file(path).expect("config.collect.yaml parses");
        cfg.validate()
            .expect("config.collect.yaml must boot for CI interface collection");
    }
}
