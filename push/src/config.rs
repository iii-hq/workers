//! The worker's configuration (the `configuration` worker's `push` entry).
//! Every field hot-reloads.
//!
//! Credentials are references only (`secret://NAME` or `env://NAME`): a
//! literal key in this entry would land in the project's committable
//! `./config`, so it is refused. The base URL overrides exist for fake servers
//! in tests; plain `http` is accepted only for a loopback host.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::secrets::parse_reference;
pub use crate::types::Mode;

pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 10_000;
const MIN_REQUEST_TIMEOUT_MS: u64 = 1_000;
const MAX_REQUEST_TIMEOUT_MS: u64 = 120_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PushConfig {
    /// `live` sends to Apple and Google. `mock` sends nothing: every send is
    /// recorded for `push::mock::sent` and answers what `push::mock::script`
    /// queued (else `sent`).
    #[serde(default)]
    pub mode: Mode,
    /// APNs with token-based authentication. Absent: `push::apns::send`
    /// answers `NOT_CONFIGURED` in live mode.
    #[serde(default)]
    pub apns: Option<ApnsConfig>,
    /// FCM HTTP v1 with a service account. Absent: `push::fcm::send` answers
    /// `NOT_CONFIGURED` in live mode.
    #[serde(default)]
    pub fcm: Option<FcmConfig>,
    /// Upper bound for one request to a provider or to Google's token
    /// endpoint, connection included (1,000–120,000).
    #[serde(default = "default_request_timeout_ms")]
    pub request_timeout_ms: u64,
}

fn default_request_timeout_ms() -> u64 {
    DEFAULT_REQUEST_TIMEOUT_MS
}

impl Default for PushConfig {
    fn default() -> Self {
        Self {
            mode: Mode::Live,
            apns: None,
            fcm: None,
            request_timeout_ms: DEFAULT_REQUEST_TIMEOUT_MS,
        }
    }
}

/// A credential reference, as the configuration worker checks it before the
/// value reaches this worker (which checks it again). Repeated literally in
/// the `schemars` attributes below, which take no constants.
#[cfg(test)]
const REFERENCE_PATTERN: &str = r"^(secret|env)://[A-Za-z_][A-Za-z0-9_.-]{0,127}$";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApnsConfig {
    /// The Apple Developer Team ID (the provider token's `iss`).
    #[schemars(regex(pattern = r"^[A-Za-z0-9]{1,32}$"))]
    pub team_id: String,
    /// The Key ID of the APNs auth key (the provider token's `kid`).
    #[schemars(regex(pattern = r"^[A-Za-z0-9]{1,32}$"))]
    pub key_id: String,
    /// The `.p8` auth key's contents: `secret://NAME` or `env://NAME`.
    #[schemars(regex(pattern = r"^(secret|env)://[A-Za-z_][A-Za-z0-9_.-]{0,127}$"))]
    pub key: String,
    /// Tests only: a loopback origin in place of `https://api.push.apple.com`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^https?://(127\.0\.0\.1|\[::1\]|localhost)(:[0-9]{1,5})?/?$"))]
    pub base_url_production: Option<String>,
    /// Tests only: a loopback origin in place of
    /// `https://api.sandbox.push.apple.com`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^https?://(127\.0\.0\.1|\[::1\]|localhost)(:[0-9]{1,5})?/?$"))]
    pub base_url_sandbox: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FcmConfig {
    /// The Firebase project id. Default: the service account's `project_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^[A-Za-z0-9.:-]{1,100}$"))]
    pub project_id: Option<String>,
    /// The service account's JSON key: `secret://NAME` or `env://NAME`. The
    /// account needs the role Firebase Cloud Messaging API Admin.
    #[schemars(regex(pattern = r"^(secret|env)://[A-Za-z_][A-Za-z0-9_.-]{0,127}$"))]
    pub service_account: String,
    /// Tests only: a loopback origin in place of `https://fcm.googleapis.com`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^https?://(127\.0\.0\.1|\[::1\]|localhost)(:[0-9]{1,5})?/?$"))]
    pub base_url: Option<String>,
    /// Tests only: a loopback URL in place of Google's token endpoint
    /// (`https://oauth2.googleapis.com/token`, also the assertion's `aud`).
    /// The service account's own `token_uri` is never used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(
        pattern = r"^https?://(127\.0\.0\.1|\[::1\]|localhost)(:[0-9]{1,5})?(/[^#]*)?$"
    ))]
    pub oauth_url: Option<String>,
}

impl PushConfig {
    pub fn json_schema() -> Value {
        serde_json::to_value(schemars::schema_for!(PushConfig))
            .expect("PushConfig schema serializes")
    }

    /// Parse and check the stored value (or a `--config` seed).
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let config: Self = serde_json::from_value(value.clone())
            .map_err(|e| format!("invalid push config: {e}"))?;
        config.validate()?;
        Ok(config)
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("PushConfig serializes")
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(MIN_REQUEST_TIMEOUT_MS..=MAX_REQUEST_TIMEOUT_MS).contains(&self.request_timeout_ms) {
            return Err(format!(
                "request_timeout_ms must be {MIN_REQUEST_TIMEOUT_MS}-{MAX_REQUEST_TIMEOUT_MS}, got {}",
                self.request_timeout_ms
            ));
        }
        if let Some(apns) = &self.apns {
            identifier("apns.team_id", &apns.team_id)?;
            identifier("apns.key_id", &apns.key_id)?;
            parse_reference(&apns.key).map_err(|e| format!("apns.key {e}"))?;
            if let Some(url) = &apns.base_url_production {
                base_url("apns.base_url_production", url)?;
            }
            if let Some(url) = &apns.base_url_sandbox {
                base_url("apns.base_url_sandbox", url)?;
            }
        }
        if let Some(fcm) = &self.fcm {
            if let Some(project) = &fcm.project_id {
                project_id(project).map_err(|e| format!("fcm.project_id {e}"))?;
            }
            parse_reference(&fcm.service_account)
                .map_err(|e| format!("fcm.service_account {e}"))?;
            if let Some(url) = &fcm.base_url {
                base_url("fcm.base_url", url)?;
            }
            if let Some(url) = &fcm.oauth_url {
                override_url("fcm.oauth_url", url)?;
            }
        }
        Ok(())
    }
}

/// A Team ID or Key ID: ASCII letters and digits (Apple's are 10 characters).
fn identifier(field: &str, value: &str) -> Result<(), String> {
    if !value.is_empty() && value.len() <= 32 && value.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Ok(())
    } else {
        Err(format!("{field} must be 1-32 ASCII letters and digits"))
    }
}

/// A Google Cloud project id, including the older domain-scoped form
/// (`example.com:project`). It goes into the request path, so nothing else.
pub fn project_id(value: &str) -> Result<(), String> {
    if !value.is_empty()
        && value.len() <= 100
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b':'))
    {
        Ok(())
    } else {
        Err("must be letters, digits, '-', '.' or ':'".into())
    }
}

/// An origin (scheme, loopback host, port), with no path, query or fragment.
fn base_url(field: &str, value: &str) -> Result<(), String> {
    let url = override_url(field, value)?;
    if url.path() != "/" || url.query().is_some() {
        return Err(format!(
            "{field} must be an origin like http://127.0.0.1:port, without a path"
        ));
    }
    Ok(())
}

/// The hosts an override may point at: a fake server on this machine. The
/// provider's credentials go to whatever URL is configured, so production
/// always uses Apple's and Google's own hosts.
const LOOPBACK_HOSTS: [&str; 3] = ["127.0.0.1", "[::1]", "localhost"];

/// An `http` or `https` URL to a loopback host (a fake server in a test).
fn override_url(field: &str, value: &str) -> Result<reqwest::Url, String> {
    let refuse = || {
        format!(
            "{field} may only point at 127.0.0.1, [::1] or localhost (a test server); \
             leave it out to use the provider's own host"
        )
    };
    let url = reqwest::Url::parse(value).map_err(|_| refuse())?;
    let host = url.host_str().unwrap_or_default();
    let loopback = LOOPBACK_HOSTS
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed));
    if !loopback
        || !matches!(url.scheme(), "http" | "https")
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(refuse());
    }
    Ok(url)
}

/// `value` without a trailing `/`.
pub fn trim_origin(value: &str) -> String {
    value.trim_end_matches('/').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn live() -> Value {
        json!({
            "mode": "live",
            "apns": {"team_id": "ABCDE12345", "key_id": "KEY1234567", "key": "secret://APNS_KEY_P8"},
            "fcm": {"project_id": "iii-push", "service_account": "env://FCM_SERVICE_ACCOUNT"}
        })
    }

    #[test]
    fn defaults_are_live_unconfigured() {
        let config = PushConfig::from_json(&json!({})).unwrap();
        assert_eq!(config, PushConfig::default());
        assert_eq!(config.mode, Mode::Live);
        assert!(config.apns.is_none() && config.fcm.is_none());
        assert_eq!(config.request_timeout_ms, 10_000);
    }

    #[test]
    fn a_full_live_config_parses_and_round_trips() {
        let config = PushConfig::from_json(&live()).unwrap();
        assert_eq!(config.apns.as_ref().unwrap().team_id, "ABCDE12345");
        assert_eq!(PushConfig::from_json(&config.to_json()).unwrap(), config);
    }

    #[test]
    fn literal_credentials_are_refused() {
        let mut value = live();
        value["apns"]["key"] = json!("-----BEGIN PRIVATE KEY-----\nMIGT...");
        let error = PushConfig::from_json(&value).unwrap_err();
        assert!(error.contains("apns.key"), "{error}");
        assert!(!error.contains("MIGT"), "the value is not echoed: {error}");
        let mut value = live();
        value["fcm"]["service_account"] = json!("{\"type\":\"service_account\"}");
        assert!(
            PushConfig::from_json(&value)
                .unwrap_err()
                .contains("fcm.service_account")
        );
    }

    #[test]
    fn unknown_keys_and_bad_values_are_refused() {
        for (path, bad) in [
            ("/apns/team_id", json!("ABC 123")),
            ("/apns/key_id", json!("")),
            ("/fcm/project_id", json!("a/b")),
        ] {
            let mut value = live();
            *value.pointer_mut(path).unwrap() = bad;
            assert!(PushConfig::from_json(&value).is_err(), "{path}");
        }
        let mut value = live();
        value["request_timeout_ms"] = json!(10);
        assert!(
            PushConfig::from_json(&value)
                .unwrap_err()
                .contains("request_timeout_ms")
        );
        let mut value = live();
        value["apns"]["team-id"] = json!("x");
        assert!(PushConfig::from_json(&value).is_err());
    }

    #[test]
    fn overrides_only_point_at_loopback() {
        for good in [
            "https://127.0.0.1:49667/",
            "http://127.0.0.1:49668",
            "http://localhost:8080",
            "https://LOCALHOST",
            "http://[::1]:9",
        ] {
            let mut value = live();
            value["apns"]["base_url_production"] = json!(good);
            value["apns"]["base_url_sandbox"] = json!(good);
            value["fcm"]["base_url"] = json!(good);
            PushConfig::from_json(&value).unwrap_or_else(|e| panic!("{good}: {e}"));
        }
        for bad in [
            "https://api.push.apple.com",
            "https://fcm.googleapis.com",
            "https://attacker.example",
            "http://127.0.0.2:9",
            "http://127.0.0.1.attacker.example",
            "https://127.0.0.1:9/3/device",
            "http://127.0.0.1:9?x=1",
            "ftp://127.0.0.1",
            "https://user@127.0.0.1",
            "not a url",
        ] {
            for path in [
                "/apns/base_url_production",
                "/apns/base_url_sandbox",
                "/fcm/base_url",
            ] {
                let mut value = live();
                let section = if path.starts_with("/apns") {
                    "apns"
                } else {
                    "fcm"
                };
                value[section][path.rsplit('/').next().unwrap()] = json!(bad);
                let error = PushConfig::from_json(&value).unwrap_err();
                assert!(
                    error.contains(path.rsplit('/').next().unwrap()),
                    "{bad}: {error}"
                );
            }
        }
        let mut value = live();
        value["fcm"]["oauth_url"] = json!("http://127.0.0.1:49668/token");
        PushConfig::from_json(&value).unwrap();
        value["fcm"]["oauth_url"] = json!("https://oauth2.googleapis.com/token");
        assert!(
            PushConfig::from_json(&value).is_err(),
            "even Google's own host"
        );
    }

    #[test]
    fn mock_mode_needs_no_credentials() {
        let config = PushConfig::from_json(&json!({"mode": "mock"})).unwrap();
        assert_eq!(config.mode, Mode::Mock);
    }

    #[test]
    fn schema_is_closed_and_lists_the_sections() {
        let schema = PushConfig::json_schema();
        assert_eq!(schema["additionalProperties"], false);
        for key in ["mode", "apns", "fcm", "request_timeout_ms"] {
            assert!(schema["properties"].get(key).is_some(), "{key}");
        }
        // The configuration worker refuses a literal credential at write time.
        let definitions = &schema["definitions"];
        assert_eq!(
            definitions["ApnsConfig"]["properties"]["key"]["pattern"],
            REFERENCE_PATTERN
        );
        assert_eq!(
            definitions["FcmConfig"]["properties"]["service_account"]["pattern"],
            REFERENCE_PATTERN
        );
        assert!(definitions["ApnsConfig"]["properties"]["team_id"]["pattern"].is_string());
        for (definition, field) in [
            ("ApnsConfig", "base_url_production"),
            ("ApnsConfig", "base_url_sandbox"),
            ("FcmConfig", "base_url"),
            ("FcmConfig", "oauth_url"),
        ] {
            let pattern = definitions[definition]["properties"][field]["pattern"]
                .as_str()
                .unwrap_or_else(|| panic!("{field} has a pattern"));
            assert!(pattern.contains("127"), "{field}: {pattern}");
        }
    }
}
