//! The worker's configuration (the `configuration` worker's `push-client`
//! entry). Every field hot-reloads.
//!
//! `allowed_relay_hosts` is the only place a relay can come from: the app
//! names a relay URL when it registers a device, and this list decides
//! whether this engine will post there. Plain `http` is accepted only to a
//! loopback host (a development relay on this machine).

use reqwest::Url;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DEFAULT_RELAY_HOST: &str = "push.iii.dev";
pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 10_000;
const MIN_REQUEST_TIMEOUT_MS: u64 = 1_000;
const MAX_REQUEST_TIMEOUT_MS: u64 = 60_000;
const MAX_HOSTS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PushClientConfig {
    /// The relays this engine may post to, lowercase: `host` (port 443 only)
    /// or `host:port` (that port only). A loopback host (`127.0.0.1`,
    /// `[::1]`, `localhost`) must name its port. A device whose `relay_url`
    /// names another host is refused at registration, and its queued
    /// deliveries are dropped once its host leaves this list.
    #[serde(default = "default_hosts")]
    #[schemars(length(max = 32))]
    pub allowed_relay_hosts: Vec<String>,
    /// Upper bound for one request to the relay, connection included
    /// (1,000-60,000).
    #[serde(default = "default_request_timeout_ms")]
    pub request_timeout_ms: u64,
}

fn default_hosts() -> Vec<String> {
    vec![DEFAULT_RELAY_HOST.to_string()]
}

fn default_request_timeout_ms() -> u64 {
    DEFAULT_REQUEST_TIMEOUT_MS
}

impl Default for PushClientConfig {
    fn default() -> Self {
        Self {
            allowed_relay_hosts: default_hosts(),
            request_timeout_ms: DEFAULT_REQUEST_TIMEOUT_MS,
        }
    }
}

impl PushClientConfig {
    pub fn json_schema() -> Value {
        serde_json::to_value(schemars::schema_for!(PushClientConfig))
            .expect("PushClientConfig schema serializes")
    }

    /// Parse and check the stored value (or a `--config` seed).
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let config: Self = serde_json::from_value(value.clone())
            .map_err(|e| format!("invalid push-client config: {e}"))?;
        config.validate()?;
        Ok(config)
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("PushClientConfig serializes")
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(MIN_REQUEST_TIMEOUT_MS..=MAX_REQUEST_TIMEOUT_MS).contains(&self.request_timeout_ms) {
            return Err(format!(
                "request_timeout_ms must be {MIN_REQUEST_TIMEOUT_MS}-{MAX_REQUEST_TIMEOUT_MS}, got {}",
                self.request_timeout_ms
            ));
        }
        if self.allowed_relay_hosts.len() > MAX_HOSTS {
            return Err(format!(
                "allowed_relay_hosts takes at most {MAX_HOSTS} hosts"
            ));
        }
        for entry in &self.allowed_relay_hosts {
            HostRule::parse(entry)?;
        }
        Ok(())
    }

    /// Whether `url` names an allowed relay (see [`relay_base`]).
    pub fn allows(&self, url: &Url) -> bool {
        let Some(host) = url.host_str() else {
            return false;
        };
        let port = url.port_or_known_default();
        self.allowed_relay_hosts
            .iter()
            .filter_map(|entry| HostRule::parse(entry).ok())
            .any(|rule| rule.matches(host, port))
    }
}

/// One `allowed_relay_hosts` entry: a host and the one port it allows.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HostRule {
    host: String,
    port: u16,
}

impl HostRule {
    /// `host` or `host:port`: a lowercase DNS name or IPv4 address, or a
    /// bracketed IPv6 address, as `Url::host_str` writes them.
    fn parse(entry: &str) -> Result<Self, String> {
        let bad = || format!("allowed_relay_hosts: `{entry}` is not a lowercase host or host:port");
        let (host, port) = if let Some(rest) = entry.strip_prefix('[') {
            let (inner, tail) = rest.split_once(']').ok_or_else(bad)?;
            if inner.is_empty() || !inner.bytes().all(|b| b.is_ascii_hexdigit() || b == b':') {
                return Err(bad());
            }
            let port = match tail {
                "" => None,
                tail => Some(tail.strip_prefix(':').ok_or_else(bad)?),
            };
            (format!("[{}]", inner.to_ascii_lowercase()), port)
        } else {
            let (host, port) = match entry.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (entry, None),
            };
            let name_ok = !host.is_empty()
                && host.len() <= 253
                && host.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-'
                })
                && !host.starts_with(['.', '-']);
            if !name_ok {
                return Err(bad());
            }
            (host.to_string(), port)
        };
        let port = match port {
            // A bare loopback host would allow every local service.
            None if is_loopback(&host) => {
                return Err(format!(
                    "allowed_relay_hosts: the loopback entry `{entry}` must name its port"
                ));
            }
            None => 443,
            Some(port) => match port.parse::<u16>() {
                Ok(port) if port > 0 => port,
                _ => return Err(bad()),
            },
        };
        Ok(Self { host, port })
    }

    fn matches(&self, host: &str, port: Option<u16>) -> bool {
        self.host == host && Some(self.port) == port
    }
}

/// A loopback host: plain `http` is accepted only to one of these.
fn is_loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "[::1]" | "localhost")
}

/// The relay's base URL as stored: `https` (or `http` to a loopback host),
/// no credentials, query or fragment, no trailing slash, and a host the
/// configuration allows. `POST <base>/v1/send` is where deliveries go.
pub fn relay_base(config: &PushClientConfig, relay_url: &str) -> Result<Url, String> {
    let url = Url::parse(relay_url.trim()).map_err(|_| "relay_url is not a URL".to_string())?;
    let host = url.host_str().unwrap_or_default().to_string();
    match url.scheme() {
        "https" => {}
        "http" if is_loopback(&host) => {}
        _ => return Err("relay_url must be https (http only to a loopback host)".into()),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("relay_url must not carry credentials".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("relay_url must not carry a query or a fragment".into());
    }
    if !config.allows(&url) {
        return Err(format!(
            "relay_url's host {host} is not in this engine's allowed_relay_hosts"
        ));
    }
    let mut base = url;
    let path = base.path().trim_end_matches('/').to_string();
    base.set_path(&path);
    Ok(base)
}

/// `<base>/v1/send`.
pub fn send_url(base: &Url) -> Url {
    let mut url = base.clone();
    let path = format!("{}/v1/send", url.path().trim_end_matches('/'));
    url.set_path(&path);
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(hosts: &[&str]) -> PushClientConfig {
        PushClientConfig {
            allowed_relay_hosts: hosts.iter().map(|h| h.to_string()).collect(),
            ..PushClientConfig::default()
        }
    }

    #[test]
    fn defaults_allow_only_the_public_relay() {
        let config = PushClientConfig::default();
        assert_eq!(config.allowed_relay_hosts, vec!["push.iii.dev"]);
        assert!(relay_base(&config, "https://push.iii.dev").is_ok());
        assert!(relay_base(&config, "https://push.iii.dev/").is_ok());
        assert!(relay_base(&config, "https://evil.example").is_err());
        assert!(relay_base(&config, "https://push.iii.dev.evil.example").is_err());
        assert!(relay_base(&config, "https://evil.example/push.iii.dev").is_err());
    }

    // Prevents: an app (or anyone who can call register) pointing this
    // engine's sender secrets at a host of its choosing (§10.8).
    #[test]
    fn only_allowed_hosts_and_safe_urls_pass() {
        let c = config(&["push.iii.dev", "127.0.0.1:49666", "relay.example:8443"]);
        assert!(relay_base(&c, "http://127.0.0.1:49666").is_ok());
        assert!(
            relay_base(&c, "http://127.0.0.1:49667").is_err(),
            "another port"
        );
        assert!(relay_base(&c, "https://relay.example:8443/base/").is_ok());
        assert!(
            relay_base(&c, "https://relay.example/").is_err(),
            "port 443 is not 8443"
        );
        assert!(
            relay_base(&c, "https://push.iii.dev:443").is_ok(),
            "a bare host is port 443"
        );
        assert!(
            relay_base(&c, "https://push.iii.dev:444").is_err(),
            "a bare host allows no other port"
        );
        for bad in [
            "http://push.iii.dev",
            "ftp://push.iii.dev",
            "https://user:pw@push.iii.dev",
            "https://push.iii.dev/?x=1",
            "https://push.iii.dev/#x",
            "push.iii.dev",
            "",
        ] {
            assert!(relay_base(&c, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_send_url_keeps_a_base_path() {
        let c = config(&["relay.example"]);
        let base = relay_base(&c, "https://relay.example/base/").unwrap();
        assert_eq!(base.as_str(), "https://relay.example/base");
        assert_eq!(
            send_url(&base).as_str(),
            "https://relay.example/base/v1/send"
        );
        let base = relay_base(&c, "https://relay.example").unwrap();
        assert_eq!(send_url(&base).as_str(), "https://relay.example/v1/send");
    }

    #[test]
    fn host_entries_are_checked() {
        for good in [
            "push.iii.dev",
            "127.0.0.1:49666",
            "[::1]:8080",
            "localhost:8080",
            "a-b.example:443",
        ] {
            assert!(config(&[good]).validate().is_ok(), "{good}");
        }
        // Prevents: a bare loopback entry allowing every local service
        // (review item 15).
        for bad in [
            "localhost",
            "127.0.0.1",
            "[::1]",
            "",
            " push.iii.dev",
            "https://push.iii.dev",
            "push.iii.dev/x",
            "PUSH.iii.dev",
            "a b",
            "h:99999",
        ] {
            assert!(config(&[bad]).validate().is_err(), "{bad}");
        }
        let c = PushClientConfig {
            request_timeout_ms: 10,
            ..PushClientConfig::default()
        };
        assert!(c.validate().is_err());
    }

    #[test]
    fn the_default_value_round_trips() {
        let value = PushClientConfig::default().to_json();
        assert_eq!(
            PushClientConfig::from_json(&value).unwrap(),
            PushClientConfig::default()
        );
        assert!(PushClientConfig::from_json(&serde_json::json!({"x": 1})).is_err());
        assert_eq!(
            PushClientConfig::from_json(&serde_json::json!({})).unwrap(),
            PushClientConfig::default()
        );
    }
}
