//! Local seed/fallback configuration for the `ade` worker.
//!
//! The YAML config file exposes three operator-facing knobs:
//!
//! - `http_host` — HTTP bind address. Defaults to `127.0.0.1` (local access
//!   only); set `0.0.0.0` to expose all IPv4 interfaces. Boot-time only.
//! - `http_port` — first-registration seed/fallback for the TCP port serving
//!   `/`, `/assets/*`, and `/ws`. Defaults to `3113`; after registration the
//!   central `console.http_port` value is authoritative and hot-reloads.
//! - `http_port_up_to` — when `http_port` is in use, the ADE tries each next
//!   port in order up to this one. Defaults to `3999`.
//! - `injectable_ui` — kill switch for runtime-injected worker UI
//!   (the `ade::ui::asset` and `ade::ui::on-assets-changed`
//!   functions, the `/ui` + `/vendor` routes, and the SPA loader). Defaults
//!   to `true`.
//! - `allowed_origins` — origins (`https://console.example`) the console
//!   answers under when it is served under a name, typically behind a TLS
//!   proxy or a Tailscale Serve link. A page reached by IP address or
//!   `localhost` needs no entry. The stored value applies live.
//! - `data_dir` — first-registration seed/fallback for the directory holding
//!   ephemeral per-instance state (the workspace tabs/panes layout). Defaults
//!   to `data/ade`, resolved against `III_COMPOSE_DIR` like every other
//!   worker's data directory; after registration the central
//!   `console.data_dir` value is authoritative and hot-reloads.
//!
//! The iii engine WebSocket URL is set via the CLI (`--url`); see
//! [`DEFAULT_ENGINE_URL`] for the default.

use anyhow::Result;
use serde::Deserialize;

/// Default iii engine WebSocket URL (CLI `--url` default).
pub const DEFAULT_ENGINE_URL: &str = "ws://127.0.0.1:49134";

/// The engine URL without its `user:secret@`, query and fragment. The engine
/// WebSocket URL is operator-controlled and can carry credentials in each of
/// them; the redactor keeps them out of `tracing` output, `ade::status` and
/// the `/runtime` answer the browser shows. An address that does not parse,
/// names no host (`user:secret@host` without a scheme) or has an `@` after
/// its host (a raw `/`, `?` or `#` in the credentials) is not repeated.
pub fn redact_url(s: &str) -> String {
    // Read from the address as typed: parsing drops a path segment that a `..`
    // follows.
    let at_after_host = s
        .split_once(':')
        .and_then(|(_, rest)| {
            rest.trim_start_matches(['/', '\\'])
                .split_once(['/', '\\', '?', '#'])
        })
        .is_some_and(|(_, after)| after.contains('@'));
    let Some(mut u) = url::Url::parse(s)
        .ok()
        .filter(|u| u.has_host() && !at_after_host)
    else {
        return "unparseable url".to_string();
    };
    if u.username().is_empty()
        && u.password().is_none()
        && u.query().is_none()
        && u.fragment().is_none()
    {
        // Nothing to hide: keep the address exactly as given.
        return s.to_string();
    }
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.set_query(None);
    u.set_fragment(None);
    u.to_string()
}

#[derive(Deserialize, Debug, Clone)]
pub struct ConsoleConfig {
    /// Interface the HTTP listener binds. Defaults to `127.0.0.1`, limiting
    /// the ADE worker and its engine WebSocket proxy to local access. Set
    /// `0.0.0.0` to expose all IPv4 interfaces.
    #[serde(default = "default_http_host")]
    pub http_host: String,
    #[serde(default = "default_http_port")]
    pub http_port: u16,
    /// Highest port tried when `http_port` is already in use: the ADE binds
    /// the first free port in `http_port..=http_port_up_to`. Defaults to 3999.
    #[serde(default = "default_http_port_up_to")]
    pub http_port_up_to: u16,
    #[serde(default = "default_injectable_ui")]
    pub injectable_ui: bool,
    /// Directory for ephemeral per-instance state (`workspace.json`).
    /// Relative paths resolve against the Compose project directory.
    #[serde(default = "default_data_dir")]
    pub data_dir: String,
    /// Origins the ADE answers under when it is served under a host name (the
    /// `Host` check on every route and the socket `Origin` check). Each is
    /// checked by [`normalize_origin`] at boot. The stored list, when set,
    /// wins and applies live.
    #[serde(default)]
    pub allowed_origins: Vec<String>,
}

/// `origin` as browsers serialize it (`https://console.example`, default
/// port dropped), or why it is not an `http`/`https` origin.
pub fn normalize_origin(origin: &str) -> Result<String, String> {
    let invalid = |why: &str| {
        format!(
            "allowed_origins entry {origin:?} {why}: use an origin such as \"https://console.example\""
        )
    };
    let url = url::Url::parse(origin.trim()).map_err(|_| invalid("is not a URL"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid("is not http or https"));
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid("has more than a scheme, host and port"));
    }
    Ok(url.origin().ascii_serialization())
}

fn default_http_host() -> String {
    "127.0.0.1".to_string()
}

fn default_http_port() -> u16 {
    3113
}

fn default_http_port_up_to() -> u16 {
    crate::server::DEFAULT_HTTP_PORT_UP_TO
}

fn default_injectable_ui() -> bool {
    true
}

fn default_data_dir() -> String {
    crate::workspace_store::default_data_dir()
}

impl Default for ConsoleConfig {
    fn default() -> Self {
        Self {
            http_host: default_http_host(),
            http_port: default_http_port(),
            http_port_up_to: default_http_port_up_to(),
            injectable_ui: default_injectable_ui(),
            data_dir: default_data_dir(),
            allowed_origins: Vec::new(),
        }
    }
}

pub fn load_config(path: &str) -> Result<ConsoleConfig> {
    let contents = std::fs::read_to_string(path)?;
    let cfg: ConsoleConfig = serde_yaml_ng::from_str(&contents)?;
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_url_keeps_only_the_plain_address() {
        assert_eq!(redact_url("ws://127.0.0.1:49134"), "ws://127.0.0.1:49134");
        for full in [
            "wss://user:secret@iii.example.com:1234/path",
            "wss://iii.example.com:1234/path?token=abc",
            "wss://iii.example.com:1234/path#token=abc",
            "wss://user:secret@iii.example.com:1234/path?token=abc#token=abc",
        ] {
            assert_eq!(redact_url(full), "wss://iii.example.com:1234/path");
        }
        // A '#', '/' or '?' in the credentials, also when a `..` follows them,
        // and an address typed without its scheme.
        for unreadable in [
            "ws://user:pa#ss@host:1/?token=abc",
            "ws://user:12/ss@host:1/",
            "ws://user:12/ss@host/../ws",
            "ws://us#er@host:1/",
            "ws://us?er@host:1/",
            "user:secret@host:49134",
            "not a url",
        ] {
            assert_eq!(redact_url(unreadable), "unparseable url");
        }
    }

    #[test]
    fn defaults_from_empty_yaml() {
        let cfg: ConsoleConfig = serde_yaml_ng::from_str("{}").unwrap();
        assert_eq!(cfg.http_host, "127.0.0.1");
        assert_eq!(cfg.http_port, 3113);
        assert_eq!(cfg.http_port_up_to, 3999);
        assert!(cfg.injectable_ui);
        assert_eq!(cfg.data_dir, "data/ade");
    }

    #[test]
    fn custom_yaml_overrides_data_dir() {
        let cfg: ConsoleConfig = serde_yaml_ng::from_str("data_dir: /var/lib/iii/ade\n").unwrap();
        assert_eq!(cfg.data_dir, "/var/lib/iii/ade");
    }

    #[test]
    fn custom_yaml_allows_explicit_wildcard_host() {
        let cfg: ConsoleConfig = serde_yaml_ng::from_str("http_host: 0.0.0.0\n").unwrap();
        assert_eq!(cfg.http_host, "0.0.0.0");
    }

    #[test]
    fn shipped_configs_restrict_the_listener_to_loopback() {
        let seed: ConsoleConfig = serde_yaml_ng::from_str(include_str!("../config.yaml")).unwrap();
        let worker: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(include_str!("../iii.worker.yaml")).unwrap();
        let packaged: ConsoleConfig = serde_yaml_ng::from_value(worker["config"].clone()).unwrap();

        for cfg in [seed, packaged] {
            let host: std::net::IpAddr = cfg.http_host.parse().unwrap();
            assert!(
                host.is_loopback(),
                "shipped config exposes the ADE worker on {host}"
            );
        }
    }

    #[test]
    fn injectable_ui_kill_switch() {
        let cfg: ConsoleConfig = serde_yaml_ng::from_str("injectable_ui: false\n").unwrap();
        assert!(!cfg.injectable_ui);
    }

    #[test]
    fn custom_yaml_overrides_http_port() {
        let cfg: ConsoleConfig = serde_yaml_ng::from_str("http_port: 9090\n").unwrap();
        assert_eq!(cfg.http_port, 9090);
    }

    #[test]
    fn impl_default_matches_yaml_defaults() {
        let from_empty: ConsoleConfig = serde_yaml_ng::from_str("{}").unwrap();
        let from_default = ConsoleConfig::default();
        assert_eq!(from_empty.http_host, from_default.http_host);
        assert_eq!(from_empty.http_port, from_default.http_port);
        assert_eq!(from_empty.data_dir, from_default.data_dir);
    }

    #[test]
    fn allowed_origins_are_normalized_or_refused() {
        assert_eq!(
            normalize_origin("HTTPS://Console.Example:443/").unwrap(),
            "https://console.example"
        );
        assert_eq!(
            normalize_origin("http://lan.example:8080").unwrap(),
            "http://lan.example:8080"
        );
        for bad in [
            "console.example",
            "ws://console.example",
            "https://console.example/app",
            "https://user@console.example",
            "null",
            "*",
            "",
        ] {
            assert!(normalize_origin(bad).is_err(), "{bad:?}");
        }
        let cfg: ConsoleConfig =
            serde_yaml_ng::from_str("allowed_origins: [https://console.example]\n").unwrap();
        assert_eq!(cfg.allowed_origins, ["https://console.example"]);
        assert!(ConsoleConfig::default().allowed_origins.is_empty());
    }

    #[test]
    fn missing_file_errors() {
        let err = load_config("/no/such/path/for/console.yaml");
        assert!(err.is_err());
    }
}
