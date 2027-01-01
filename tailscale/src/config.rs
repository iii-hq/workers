use std::sync::Arc;

use arc_swap::ArcSwap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use url::Url;

pub type SharedConfig = Arc<ArcSwap<WorkerConfig>>;

/// The `console_url` default released before MOT-5356, seeded as `initial_value` on first boot.
const SEEDED_CONSOLE_URL: &str = "http://127.0.0.1:3113";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WorkerConfig {
    /// Tailscale CLI executable name or absolute path.
    pub tailscale_binary: String,
    /// Local iii Console URL. Empty asks this project's ADE (`ade::status`) at share time.
    /// Only loopback HTTP(S) targets are accepted.
    pub console_url: String,
    /// HTTPS port used when a share request does not provide one.
    pub default_https_port: u16,
    /// Permit public Tailscale Funnel shares. False keeps this worker tailnet-only.
    pub allow_funnel: bool,
    /// Maximum time for one Tailscale CLI invocation.
    pub command_timeout_ms: u64,
    /// The tailnet admin API (devices, keys, DNS, users, tailnet settings and
    /// the access policy).
    pub api: ApiConfig,
    /// What the worker may change on this node, whoever calls: the serve ports and node-wide
    /// actions named here, nothing else. Unset, nothing is guarded.
    ///
    /// A map of `ports`, a list of HTTPS port numbers, and `allow`, a list of `reset`, `funnel`,
    /// `exit-node`, `shields`, `prefs`, `logout`, `login`, `down`, `account-switch`, `update`,
    /// `this-device`, `cert`, `file-send`, `file-receive`, `drive`, `bugreport`. Any other value
    /// is stored too, and then the worker refuses every change to this node.
    #[serde(deserialize_with = "crate::guard::read_guard")]
    // Open on purpose: the engine refuses what the schema does not accept and keeps the value
    // from before, which may be no guard at all. A mistake has to reach `read_guard`.
    #[schemars(with = "serde_json::Value")]
    pub node_guard: Option<crate::guard::NodeGuard>,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            tailscale_binary: "tailscale".to_string(),
            console_url: String::new(),
            default_https_port: 443,
            allow_funnel: false,
            command_timeout_ms: 20_000,
            api: ApiConfig::default(),
            node_guard: None,
        }
    }
}

/// How the worker reaches the tailnet admin API. Credentials are never stored
/// here as values: the worker asks `auth::get_token` first, and falls back to
/// an OAuth client or API access token given as `secret://NAME` / `env://NAME`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ApiConfig {
    /// Admin API origin: `https://api.tailscale.com`. Nothing else, since the worker's token
    /// and OAuth client secret go there; a loopback stand-in also needs
    /// `III_TAILSCALE_API_LOOPBACK=1` in the worker's environment.
    pub base_url: String,
    /// Tailnet to manage; `-` is the tailnet of the credential.
    pub tailnet: String,
    /// Provider key asked of `auth::get_token` for an access token. Empty skips the hook.
    pub auth_provider: String,
    /// OAuth client id, used with `oauth_client_secret` when `auth::get_token` has no token.
    pub oauth_client_id: String,
    /// OAuth client secret as `secret://NAME` or `env://NAME`; never the value.
    pub oauth_client_secret: String,
    /// Space-separated scopes to request for the OAuth client; empty takes all it was granted.
    pub oauth_scopes: String,
    /// API access token as `secret://NAME` or `env://NAME`, when no OAuth client is set.
    pub api_key: String,
    /// Maximum time for one admin API request.
    pub timeout_ms: u64,
    /// Access-policy tests every policy this worker saves must also pass, in the
    /// policy file's `tests` shape (`{"src": …, "accept": […], "deny": […]}`).
    /// Each needs a `src` and something in `accept` or `deny`. Use them to keep yourself
    /// from being locked out.
    pub policy_required_tests: Vec<serde_json::Value>,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.tailscale.com".to_string(),
            tailnet: "-".to_string(),
            auth_provider: "tailscale".to_string(),
            oauth_client_id: String::new(),
            oauth_client_secret: String::new(),
            oauth_scopes: String::new(),
            api_key: String::new(),
            timeout_ms: 20_000,
            policy_required_tests: Vec::new(),
        }
    }
}

impl ApiConfig {
    pub fn validate(&self) -> Result<(), String> {
        validate_api_base_url(&self.base_url)?;
        // The tailnet is a path segment of every request: `-`, or a name that is one segment as given.
        let tailnet_ok = self.tailnet == "-"
            || crate::api::segment("api.tailnet", &self.tailnet).is_ok_and(|s| s == self.tailnet);
        if !tailnet_ok {
            return Err("api.tailnet must be `-` or a tailnet name: letters, digits and `-_.@:`, not `.` or `..`".to_string());
        }
        if self.timeout_ms == 0 {
            return Err("api.timeout_ms must be greater than zero".to_string());
        }
        for (field, value) in [
            ("api.oauth_client_secret", &self.oauth_client_secret),
            ("api.api_key", &self.api_key),
        ] {
            if !value.is_empty() && crate::api::secrets::reference(value).is_none() {
                return Err(format!(
                    "{field} must be a reference (secret://NAME or env://NAME), never the value"
                ));
            }
        }
        if !self.oauth_client_secret.is_empty() && self.oauth_client_id.trim().is_empty() {
            return Err("api.oauth_client_secret needs api.oauth_client_id".to_string());
        }
        for (nth, test) in self.policy_required_tests.iter().enumerate() {
            let entry = format!("api.policy_required_tests[{nth}]");
            let src = test.get("src").and_then(serde_json::Value::as_str);
            if src.is_none_or(|src| src.trim().is_empty()) {
                return Err(format!("{entry} needs a `src`"));
            }
            // With none of them the test passes on every policy and guards nothing. `allow` is
            // Tailscale's old name for `accept`, which it still takes.
            let names_some = |field: &str| {
                test.get(field)
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|list| !list.is_empty())
            };
            if !["accept", "allow", "deny"].into_iter().any(names_some) {
                return Err(format!(
                    "{entry} checks nothing: give it an `accept` or a `deny` list with at least one destination"
                ));
            }
        }
        Ok(())
    }
}

/// The admin API's own origin, or loopback (a local stand-in): the worker sends its token
/// and OAuth client secret there, so whoever can change the settings must not be able to
/// point them at another host.
pub const API_HOST: &str = "api.tailscale.com";

/// Set to `1` in the worker's environment to let `api.base_url` name a loopback
/// stand-in. Not a setting: whoever can change the settings must not be able to
/// point the credentials at a listener of their own on this host.
pub const LOOPBACK_ENV: &str = "III_TAILSCALE_API_LOOPBACK";

pub fn validate_api_base_url(raw: &str) -> Result<(), String> {
    if raw != raw.trim() {
        return Err("api.base_url must not have spaces around it".to_string());
    }
    let url = Url::parse(raw).map_err(|error| format!("api.base_url is not a URL: {error}"))?;
    let loopback = matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
        && std::env::var(LOOPBACK_ENV).is_ok_and(|value| value == "1");
    match (url.scheme(), url.host_str()) {
        ("https", Some(API_HOST)) if url.port().is_none() => {}
        ("http" | "https", _) if loopback => {}
        _ => {
            return Err(format!(
                "api.base_url must be https://{API_HOST} (a loopback stand-in needs {LOOPBACK_ENV}=1 in the worker's environment)"
            ));
        }
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("api.base_url must not contain credentials".to_string());
    }
    if url.query().is_some() || url.fragment().is_some() || !matches!(url.path(), "" | "/") {
        return Err(
            "api.base_url must be an origin, without a path, query or fragment".to_string(),
        );
    }
    Ok(())
}

impl WorkerConfig {
    pub fn from_json(value: &serde_json::Value) -> Result<Self, String> {
        let inner = value.get("tailscale").unwrap_or(value);
        let mut config: Self = serde_json::from_value(inner.clone())
            .map_err(|error| format!("invalid tailscale config: {error}"))?;
        // MOT-5356: `ensure` never replaces a stored value, so existing installs still hold the
        // old seeded default. Read it as unset so share asks ade::status: on a single-project
        // machine that resolves to the same 3113; it only stops pointing at another project's ADE.
        let stored = config.console_url.strip_suffix('/');
        if stored.unwrap_or(&config.console_url) == SEEDED_CONSOLE_URL {
            config.console_url.clear();
        }
        config.validate()?;
        Ok(config)
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("WorkerConfig serializes")
    }

    pub fn json_schema() -> serde_json::Value {
        serde_json::to_value(schemars::schema_for!(WorkerConfig))
            .expect("WorkerConfig schema serializes")
    }

    pub fn into_shared(self) -> SharedConfig {
        Arc::new(ArcSwap::from_pointee(self))
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.tailscale_binary.trim().is_empty() {
            return Err("tailscale_binary must not be empty".to_string());
        }
        if self.default_https_port == 0 {
            return Err("default_https_port must be between 1 and 65535".to_string());
        }
        if self.command_timeout_ms == 0 {
            return Err("command_timeout_ms must be greater than zero".to_string());
        }
        if !self.console_url.is_empty() {
            validate_console_url(&self.console_url)?;
        }
        self.api.validate()
    }
}

/// Validates a loopback Console root and returns its canonical form (`http://127.0.0.1:3114/`).
pub fn validate_console_url(raw: &str) -> Result<String, String> {
    let url =
        Url::parse(raw).map_err(|error| format!("console_url is not a valid URL: {error}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("console_url must use http or https".to_string());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "console_url must include a host".to_string())?;
    if !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return Err("console_url must target localhost or a loopback address".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("console_url must not contain credentials".to_string());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("console_url must not contain a query or fragment".to_string());
    }
    if !matches!(url.path(), "" | "/") {
        return Err("console_url must point at the Console root path".to_string());
    }
    // Spelled out with the port: `Url` drops a default one (:80/:443), and
    // `tailscale serve` refuses a localhost target without a port.
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "console_url must include a port".to_string())?;
    Ok(format!("{}://{host}:{port}/", url.scheme()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loopback_api_needs_the_environment_opt_in() {
        // The unit-test process never sets III_TAILSCALE_API_LOOPBACK.
        if std::env::var(LOOPBACK_ENV).is_err() {
            assert!(validate_api_base_url("http://127.0.0.1:8080").is_err());
            assert!(validate_api_base_url("http://localhost:8080").is_err());
        }
        assert!(validate_api_base_url("https://api.tailscale.com").is_ok());
    }

    #[test]
    fn a_required_policy_test_names_its_source_and_checks_something() {
        let with = |test: serde_json::Value| {
            let fine = serde_json::json!({"src": "a@example.com", "deny": ["tag:tv:22"]});
            let tests = serde_json::json!([fine, test]);
            WorkerConfig::from_json(&serde_json::json!({"api": {"policy_required_tests": tests}}))
        };
        for (test, why) in [
            (serde_json::json!({"accept": ["tag:server:22"]}), "`src`"),
            (
                serde_json::json!({"src": " ", "accept": ["tag:server:22"]}),
                "`src`",
            ),
            (
                serde_json::json!({"src": "a@example.com"}),
                "checks nothing",
            ),
            (
                serde_json::json!({"src": "a@example.com", "accept": [], "deny": []}),
                "checks nothing",
            ),
            (
                serde_json::json!({"src": "a@example.com", "acept": ["tag:server:22"]}),
                "checks nothing",
            ),
        ] {
            let error = with(test).unwrap_err();
            assert!(error.contains("api.policy_required_tests[1]"), "{error}");
            assert!(error.contains(why), "{error}");
        }
        for field in ["accept", "allow", "deny"] {
            let test = serde_json::json!({"src": "a@example.com", field: ["tag:server:22"]});
            assert!(with(test).is_ok(), "{field}");
        }
    }

    #[test]
    fn defaults_are_safe_and_valid() {
        let config = WorkerConfig::default();
        assert!(!config.allow_funnel);
        assert!(config.console_url.is_empty());
        config.validate().unwrap();
    }

    #[test]
    fn canonical_console_url_keeps_a_default_port() {
        assert_eq!(
            validate_console_url("http://127.0.0.1:80").unwrap(),
            "http://127.0.0.1:80/"
        );
        assert_eq!(
            validate_console_url("https://localhost").unwrap(),
            "https://localhost:443/"
        );
    }

    #[test]
    fn rejects_non_loopback_targets_and_credentials() {
        assert!(validate_console_url("https://example.com").is_err());
        assert!(validate_console_url("http://user:pass@127.0.0.1:3113").is_err());
        assert!(validate_console_url("file:///tmp/console").is_err());
        assert!(validate_console_url("http://[::1]:3113").is_ok());
    }

    #[test]
    fn console_url_is_canonical() {
        for raw in [
            "http://127.0.0.1:3114",
            "http://127.1:3114",
            "http://0x7f.0.0.1:3114",
        ] {
            assert_eq!(
                validate_console_url(raw).unwrap(),
                "http://127.0.0.1:3114/",
                "{raw}"
            );
        }
    }

    #[test]
    fn old_seeded_console_url_reads_as_unset() {
        for seeded in ["http://127.0.0.1:3113", "http://127.0.0.1:3113/"] {
            let config = WorkerConfig::from_json(&serde_json::json!({"console_url": seeded}));
            assert!(config.unwrap().console_url.is_empty(), "{seeded}");
        }
        let explicit = serde_json::json!({"console_url": "http://127.0.0.1:3114"});
        let config = WorkerConfig::from_json(&explicit).unwrap();
        assert_eq!(config.console_url, "http://127.0.0.1:3114");
    }

    #[test]
    fn wrapped_configuration_round_trips() {
        let value = serde_json::json!({"tailscale": {"allow_funnel": true}});
        let config = WorkerConfig::from_json(&value).unwrap();
        assert!(config.allow_funnel);
        assert_eq!(config.default_https_port, 443);
    }
}
