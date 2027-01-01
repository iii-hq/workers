//! Settings for egress routes: named ways out to the internet through a
//! chosen exit node, each served by a userspace `tailscaled` of its own.

use std::collections::BTreeMap;
use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct EgressConfig {
    /// Routes by name (lowercase letters, digits and `-`, starting with a letter). Empty runs
    /// nothing.
    pub routes: BTreeMap<String, RouteConfig>,
    /// `tailscaled` executable name or absolute path. Version 1.100 is refused: it can send a
    /// route's traffic out directly.
    pub tailscaled_binary: String,
    /// Where each route keeps its node state, relative to the project folder. Empty:
    /// `data/tailscale-egress`.
    pub state_dir: String,
    /// Seconds between reading each route's daemon, an hour at most.
    pub check_seconds: u64,
    /// A page that answers with the caller's public address, fetched by `egress::verify`.
    pub check_url: String,
}

impl Default for EgressConfig {
    fn default() -> Self {
        Self {
            routes: BTreeMap::new(),
            tailscaled_binary: "tailscaled".to_string(),
            state_dir: String::new(),
            check_seconds: 5,
            check_url: "https://api.ipify.org".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OnDown {
    /// Keep the first exit node; while it is down, traffic through the route fails.
    #[default]
    FailClosed,
    /// Move to the next exit node in the list that is online, and back once an earlier one has
    /// been online for `switch_back_minutes`.
    FailOver,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct RouteConfig {
    /// Exit nodes in order of preference, by host name, MagicDNS name or Tailscale IP.
    pub exit_nodes: Vec<String>,
    /// What to do while the exit node in use is down.
    pub on_down: OnDown,
    /// With `fail-over`: how long an earlier exit node must be back before the route returns to
    /// it, and how long one that failed its probes is passed over. A year at most.
    pub switch_back_minutes: u64,
    /// Loopback port of the route's SOCKS5 proxy. Each route needs its own.
    pub socks5_port: u16,
    /// Loopback port of the route's HTTP proxy (CONNECT and plain HTTP); 0: none.
    pub http_port: u16,
    /// UDP port the route's `tailscaled` takes for WireGuard, on every interface, as any
    /// Tailscale node does; 0: one the system picks. A fixed one lets a firewall, or a check of
    /// the machine's listening ports, tell it from anything else.
    pub wireguard_port: u16,
    /// Seconds between probes that fetch `check_url` through the route, to catch an exit node
    /// that looks online but passes no traffic; 0: off. With probes on, the route is up only
    /// after a probe through its exit node has passed.
    pub probe_seconds: u64,
    /// Probes that must fail in a row before the exit node in use counts as down.
    pub probe_failures: u32,
    /// Auth key for the route's node, as `secret://NAME`: used when the node has to sign in, at
    /// first and again once Tailscale expires its own key.
    pub auth_key: String,
    /// Instead of `auth_key`: a tag, such as `tag:egress`. Whenever the node has to sign in, the
    /// worker makes a key for it through the admin API, for one device and with this tag alone.
    /// The worker's OAuth client must carry exactly this tag, or a tag that owns it.
    pub tag: String,
    /// Host name of the route's node on the tailnet. Empty: `iii-egress-<route>`.
    pub hostname: String,
    /// Keep the route's node from ever connecting past its exit node, whatever state it is in:
    /// the kernel lets it open TCP connections to Tailscale's control server and relays only.
    /// Needs Linux 6.7 or newer with Landlock; elsewhere the route stays down. Its callers may
    /// ask for TCP only, and it has no HTTP proxy. Its settings can still change: `locked` keeps
    /// those.
    pub confined: bool,
    /// Destination ports the route's callers may ask for, over TCP only. Empty: any.
    pub ports: Vec<u16>,
    /// Addresses `egress::verify` must see. Empty: the check page must see one of the exit
    /// node's public endpoints, as the route's own node reports them.
    pub expect_addresses: Vec<String>,
    /// Keep the route as it is until the worker restarts, whoever changes the settings meanwhile:
    /// for a site that must never see another address. `tailscale_binary` and everything else
    /// under `egress` but the other routes stay too, and `api` if the route has a `tag`. Taking the
    /// lock off counts from the next start. It does not keep the node behind its exit node:
    /// `confined` does.
    pub locked: bool,
    /// Whatever else the settings name here. It keeps the route down ([`Self::unknown`]): a
    /// misspelled `confined`, `ports` or `locked` would leave it open without a word.
    #[serde(flatten)]
    #[schemars(skip)]
    pub others: BTreeMap<String, serde_json::Value>,
}

impl Default for RouteConfig {
    fn default() -> Self {
        Self {
            exit_nodes: Vec::new(),
            on_down: OnDown::FailClosed,
            switch_back_minutes: 10,
            socks5_port: 0,
            http_port: 0,
            wireguard_port: 0,
            probe_seconds: 0,
            probe_failures: 2,
            auth_key: String::new(),
            tag: String::new(),
            hostname: String::new(),
            confined: false,
            ports: Vec::new(),
            expect_addresses: Vec::new(),
            locked: false,
            others: BTreeMap::new(),
        }
    }
}

/// Lowercase letters, digits and `-`, starting with a letter, 32 at most.
pub fn valid_route_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// `tag:` and a name of letters, digits and `-`, starting with a letter.
fn valid_tag(tag: &str) -> bool {
    tag.strip_prefix("tag:").is_some_and(|name| {
        name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

impl RouteConfig {
    /// The name of a setting a route does not have. One that is off (0, `false`, empty) asks for
    /// nothing, and an earlier build of this worker stored some that way.
    pub fn unknown(&self) -> Option<&str> {
        use serde_json::Value;
        let off = |value: &Value| match value {
            Value::Null => true,
            Value::Bool(on) => !on,
            Value::Number(number) => number.as_f64() == Some(0.0),
            Value::String(text) => text.is_empty(),
            Value::Array(list) => list.is_empty(),
            Value::Object(map) => map.is_empty(),
        };
        let mut others = self.others.iter();
        others
            .find(|(_, value)| !off(value))
            .map(|(name, _)| name.as_str())
    }

    /// The host name of the node of the route `name` on the tailnet.
    pub fn node_hostname(&self, name: &str) -> String {
        if self.hostname.is_empty() {
            format!("iii-egress-{name}")
        } else {
            self.hostname.clone()
        }
    }
}

/// An hour: a route is read far more often to be of use.
const MAX_CHECK_SECONDS: u64 = 60 * 60;

/// A year.
const MAX_SWITCH_BACK_MINUTES: u64 = 366 * 24 * 60;

impl EgressConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.tailscaled_binary.trim().is_empty() {
            return Err("egress.tailscaled_binary must not be empty".to_string());
        }
        if !(1..=MAX_CHECK_SECONDS).contains(&self.check_seconds) {
            return Err(format!(
                "egress.check_seconds must be 1 to {MAX_CHECK_SECONDS}"
            ));
        }
        if !self.check_url.is_empty() {
            let url = url::Url::parse(&self.check_url)
                .map_err(|error| format!("egress.check_url is not a URL: {error}"))?;
            let loopback = matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
                && std::env::var(crate::config::LOOPBACK_ENV).is_ok_and(|v| v == "1");
            if url.scheme() != "https" && !loopback {
                return Err("egress.check_url must be https".to_string());
            }
        }
        let mut ports = std::collections::HashSet::new();
        let mut wireguard = std::collections::HashSet::new();
        for (name, route) in &self.routes {
            let at = format!("egress.routes.{name}");
            if !valid_route_name(name) {
                return Err(format!(
                    "{at}: a route name is lowercase letters, digits and `-`, starting with a letter, 32 at most"
                ));
            }
            if route.exit_nodes.is_empty() || route.exit_nodes.iter().any(|n| n.trim().is_empty()) {
                return Err(format!("{at}.exit_nodes must name at least one exit node"));
            }
            // Every observer gets the first with the route's state, the tailnet sees the second.
            let mut names = route.exit_nodes.iter().chain([&route.hostname]);
            if names.any(|name| name.contains("tskey-")) {
                return Err(format!(
                    "{at}: exit_nodes and hostname take names, never a key"
                ));
            }
            if route.socks5_port == 0 {
                return Err(format!("{at}.socks5_port must be set"));
            }
            if !ports.insert(route.socks5_port) {
                return Err(format!("{at}.socks5_port is used by another route"));
            }
            if route.wireguard_port != 0 && !wireguard.insert(route.wireguard_port) {
                return Err(format!("{at}.wireguard_port is used by another route"));
            }
            if route.http_port != 0 && !ports.insert(route.http_port) {
                return Err(format!("{at}.http_port is used by another port of a route"));
            }
            // What an HTTP proxy is asked for is not read, so nothing could be refused there.
            if route.http_port != 0 && (route.confined || !route.ports.is_empty()) {
                return Err(format!(
                    "{at}.http_port must be 0 on a route that is confined or names its ports"
                ));
            }
            if route.ports.contains(&0) {
                return Err(format!("{at}.ports must be 1 to 65535"));
            }
            if !route.ports.is_empty()
                && let Some(port) = self.check_port()
                && !route.ports.contains(&port)
            {
                return Err(format!(
                    "{at}.ports must hold {port}, the port of egress.check_url"
                ));
            }
            if route.switch_back_minutes > MAX_SWITCH_BACK_MINUTES {
                return Err(format!(
                    "{at}.switch_back_minutes must be {MAX_SWITCH_BACK_MINUTES} at most"
                ));
            }
            if route.probe_failures == 0 {
                return Err(format!("{at}.probe_failures must be at least 1"));
            }
            if route.probe_seconds > 0 && self.check_url.is_empty() {
                return Err(format!("{at}.probe_seconds needs egress.check_url"));
            }
            if !route.auth_key.is_empty()
                && (crate::api::secrets::reference(&route.auth_key).is_none()
                    || route.auth_key.contains("tskey-"))
            {
                return Err(format!(
                    "{at}.auth_key must be a reference (secret://NAME or env://NAME), never the key"
                ));
            }
            if !route.tag.is_empty() {
                // Not repeated: a key pasted here would be.
                if !valid_tag(&route.tag) {
                    return Err(format!("{at}.tag must be one tag, such as tag:egress"));
                }
                if !route.auth_key.is_empty() {
                    return Err(format!("{at} takes auth_key or tag, not both"));
                }
            }
            if !route.hostname.is_empty() && !valid_hostname(&route.hostname) {
                return Err(format!("{at}.hostname must be a DNS label"));
            }
            // An exit node two machines answer to is none: the other route would go down or move.
            let hostname = route.node_hostname(name);
            let named = |node: &String| {
                let node = node.trim().trim_end_matches('.');
                node.eq_ignore_ascii_case(&hostname)
            };
            if let Some((other, _)) = self
                .routes
                .iter()
                .find(|(other, route)| *other != name && route.exit_nodes.iter().any(named))
            {
                return Err(format!(
                    "{at}.hostname is `{hostname}`, an exit node of route `{other}`"
                ));
            }
        }
        Ok(())
    }

    /// The port of the check page, when there is one.
    pub fn check_port(&self) -> Option<u16> {
        url::Url::parse(&self.check_url)
            .ok()?
            .port_or_known_default()
    }

    /// The folder that holds each route's own.
    pub fn state_root(&self) -> PathBuf {
        let configured = self.state_dir.trim();
        iii_worker_paths::resolve_path(if configured.is_empty() {
            "data/tailscale-egress"
        } else {
            configured
        })
    }
}

fn valid_hostname(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_too_long_to_reckon_with_are_refused() {
        let config = |check_seconds, switch_back_minutes| {
            let mut config = EgressConfig {
                check_seconds,
                ..EgressConfig::default()
            };
            let mut home = route(1055);
            home.switch_back_minutes = switch_back_minutes;
            config.routes.insert("home".into(), home);
            config.validate()
        };
        config(MAX_CHECK_SECONDS, MAX_SWITCH_BACK_MINUTES).unwrap();
        for check_seconds in [0, MAX_CHECK_SECONDS + 1, 1 << 61] {
            assert!(
                config(check_seconds, 10)
                    .unwrap_err()
                    .contains("check_seconds")
            );
        }
        for minutes in [MAX_SWITCH_BACK_MINUTES + 1, 307_445_734_561_825_861] {
            let error = config(5, minutes).unwrap_err();
            assert!(error.contains("home.switch_back_minutes"), "{error}");
        }
    }

    #[test]
    fn a_route_cannot_take_the_name_of_anothers_exit_node() {
        let config = |hostname: &str, exit_node: &str| {
            let mut config = EgressConfig::default();
            let mut home = route(1055);
            home.exit_nodes = vec![exit_node.into()];
            let mut office = route(1057);
            office.exit_nodes = vec!["elsewhere".into()];
            office.hostname = hostname.into();
            config.routes.insert("home".into(), home);
            config.routes.insert("office".into(), office);
            config
        };
        for (hostname, exit_node) in [("home-router", "Home-Router."), ("", "iii-egress-office")] {
            let error = config(hostname, exit_node).validate().unwrap_err();
            assert!(error.contains("an exit node of route `home`"), "{error}");
        }
        config("office-egress", "home-router").validate().unwrap();
    }

    #[test]
    fn two_routes_cannot_share_a_wireguard_port() {
        let route = |socks5_port| RouteConfig {
            exit_nodes: vec!["home".into()],
            socks5_port,
            wireguard_port: 41642,
            ..RouteConfig::default()
        };
        let mut config = EgressConfig::default();
        config.routes.insert("a".into(), route(1055));
        config.routes.insert("b".into(), route(1057));
        assert!(config.validate().unwrap_err().contains("wireguard_port"));
    }

    fn route(port: u16) -> RouteConfig {
        RouteConfig {
            exit_nodes: vec!["home".into()],
            socks5_port: port,
            ..RouteConfig::default()
        }
    }

    #[test]
    fn routes_are_checked() {
        let mut config = EgressConfig::default();
        config.routes.insert("home".into(), route(1055));
        config.validate().unwrap();

        config.routes.insert("Bad Name".into(), route(1056));
        assert!(config.validate().is_err());
        config.routes.remove("Bad Name");

        config.routes.insert("other".into(), route(1055));
        assert!(
            config
                .validate()
                .unwrap_err()
                .contains("used by another route")
        );
        config.routes.remove("other");

        config.routes.get_mut("home").unwrap().auth_key = "tskey-auth-x".into();
        assert!(config.validate().unwrap_err().contains("never the key"));
        config.routes.get_mut("home").unwrap().auth_key = "secret://HOME_EGRESS_KEY".into();
        config.validate().unwrap();
        let mut pasted = config.clone();
        let route = pasted.routes.get_mut("home").unwrap();
        route.exit_nodes.push("tskey-auth-SECRET".into());
        let error = pasted.validate().unwrap_err();
        assert!(
            error.contains("never a key") && !error.contains("SECRET"),
            "{error}"
        );

        config.routes.get_mut("home").unwrap().exit_nodes.clear();
        assert!(config.validate().is_err());
    }

    #[test]
    fn a_route_has_one_tag_or_a_key() {
        let mut config = EgressConfig::default();
        config.routes.insert("home".into(), route(1055));
        let mut with = |tag: &str, auth_key: &str| {
            let route = config.routes.get_mut("home").unwrap();
            route.tag = tag.into();
            route.auth_key = auth_key.into();
            config.validate()
        };
        with("tag:home-egress", "").unwrap();
        for bad in [
            "egress",
            "tag:",
            "tag:a b",
            "tag:a,tag:b",
            "tag:-x",
            "tag:1",
        ] {
            assert!(with(bad, "").unwrap_err().contains(".tag must be"), "{bad}");
        }
        let error = with("tskey-auth-SECRET", "").unwrap_err();
        assert!(!error.contains("SECRET"), "{error}");
        let error = with("tag:egress", "secret://HOME_KEY").unwrap_err();
        assert!(error.contains("not both"), "{error}");
    }

    #[test]
    fn a_setting_a_route_does_not_have_counts_only_when_it_asks_for_something() {
        use serde_json::json;
        let unknown = |value: serde_json::Value| {
            let route: RouteConfig = serde_json::from_value(json!({ "loked": value })).unwrap();
            route.unknown().map(str::to_string)
        };
        for off in [
            json!(null),
            json!(false),
            json!(0),
            json!(""),
            json!([]),
            json!({}),
        ] {
            assert_eq!(unknown(off.clone()), None, "{off}");
        }
        for on in [json!(true), json!(443), json!("yes"), json!([443])] {
            assert_eq!(unknown(on.clone()).as_deref(), Some("loked"), "{on}");
        }
    }

    #[test]
    fn on_down_is_kebab_case() {
        let route: RouteConfig =
            serde_json::from_value(serde_json::json!({"on_down": "fail-over"})).unwrap();
        assert_eq!(route.on_down, OnDown::FailOver);
    }
}
