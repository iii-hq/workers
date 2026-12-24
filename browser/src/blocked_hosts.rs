//! `blocked_hosts` and `allowed_hosts`: addresses neither a tab nor the
//! worker's own requests may reach.
//!
//! Chromium refuses the names, addresses and ports itself, for pages, frames,
//! scripts and sockets alike (`--host-resolver-rules`). A tab with a proxy
//! leaves names to the proxy, so what the same patterns cover skips the proxy
//! and meets those rules.
//!
//! The rules see what a page asks for, not where a name leads: a name nobody
//! listed that points at a private address gets through, except to a port
//! blocked under every name (`*:3113`).
//!
//! The requests the worker makes itself (`browser::fetch`, `browser::map`,
//! ...) and the Chromiums it reads pages with ask [`HostRules`] before every
//! connection (`ssrf::check_target`). The worker looks those names up itself,
//! so there the address a name leads to is held to the list too.

use std::net::IpAddr;
use std::sync::Arc;

use crate::config::{WorkerConfig, normalize_proxy};

/// An IPv6 pattern, not `host:port`: more than one colon, or a range such as
/// `fd??:*`, whose one colon has at most four hex digits before it.
fn is_ipv6(pattern: &str) -> bool {
    match pattern.split_once(':') {
        Some((group, "*")) => {
            matches!(group.len(), 1..=4) && group.chars().all(|c| c.is_ascii_hexdigit() || c == '?')
        }
        Some((_, rest)) => rest.contains(':'),
        None => false,
    }
}

/// Refuse a pattern that reads as more than one rule, or that looks like it
/// blocks something it does not.
pub fn check_patterns(cfg: &WorkerConfig) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':');
    for (index, pattern) in cfg.blocked_hosts.iter().enumerate() {
        let refused = |why: &str| Err(format!("blocked_hosts[{index}] {why}"));
        if pattern.contains(['[', ']']) {
            return refused("has brackets, which match nothing: write ::1, not [::1]");
        }
        if pattern.is_empty() || !pattern.chars().all(|c| plain(c) || matches!(c, '*' | '?')) {
            return refused("is not a host, host:port or address, with * and ? as wildcards");
        }
        if !is_ipv6(pattern)
            && let Some((_, port)) = pattern.split_once(':')
            && !port.parse::<u16>().is_ok_and(|port| port > 0)
        {
            return refused("needs one port after the colon, without wildcards");
        }
    }
    for (index, host) in cfg.allowed_hosts.iter().enumerate() {
        if host.is_empty() || !host.chars().all(|c| plain(c) || matches!(c, '[' | ']')) {
            return Err(format!(
                "allowed_hosts[{index}] is not a host or host:port, without wildcards"
            ));
        }
    }
    Ok(())
}

/// The blocked patterns, each name also with the dot that may end it: a page
/// that asks for `a.example.` gets the same host as for `a.example`.
fn patterns(cfg: &WorkerConfig) -> Vec<String> {
    let mut all = Vec::new();
    for pattern in &cfg.blocked_hosts {
        all.push(pattern.clone());
        if is_ipv6(pattern) {
            continue;
        }
        let (host, port) = match pattern.split_once(':') {
            Some((host, port)) => (host, format!(":{port}")),
            None => (pattern.as_str(), String::new()),
        };
        if !host.ends_with(['.', '*']) {
            all.push(format!("{host}.{port}"));
        }
    }
    all
}

/// Chromium's `--host-resolver-rules`, or None while nothing is blocked. Only
/// `^NOTFOUND` ends a lookup; anything else is a name that DNS is asked for. The
/// first rule that matches counts: what stays reachable stands first, the
/// proxies tabs may use among it, since Chromium looks those up here too.
pub fn resolver_rules(cfg: &WorkerConfig) -> Option<String> {
    if cfg.blocked_hosts.is_empty() {
        return None;
    }
    let proxies = cfg
        .allowed_proxies
        .iter()
        .filter_map(|proxy| normalize_proxy(proxy).ok())
        .filter_map(|proxy| proxy.split_once("://").map(|(_, host)| host.to_string()));
    let rules: Vec<String> = cfg
        .allowed_hosts
        .iter()
        .cloned()
        .chain(proxies)
        .map(|host| format!("MAP {host} {host}"))
        .chain(
            patterns(cfg)
                .iter()
                .map(|pattern| format!("MAP {pattern} ^NOTFOUND")),
        )
        .collect();
    Some(rules.join(", "))
}

/// A blocked pattern as a bypass list has it. IPv6 hosts have their brackets
/// there, and the last colon would start a port, so in a range `?`, which is
/// any character or none, stands for each colon. That can only take in more,
/// and the resolver rules still tell what is blocked.
fn bypass_rule(pattern: &str) -> String {
    if !is_ipv6(pattern) {
        pattern.to_string()
    } else if pattern.contains(['*', '?']) {
        format!("[{}]", pattern.replace(':', "?"))
    } else {
        format!("[{pattern}]")
    }
}

/// Why a tab cannot have a proxy in a browser launched with these settings.
/// An exception is a host some pattern covers, so it would skip the proxy with
/// the pattern, and the rules then let it out directly: the site would see
/// this machine's own address. A bypass list has no way to name exceptions.
pub fn check_tab_proxy(launched: &WorkerConfig) -> Result<(), String> {
    if launched.blocked_hosts.is_empty() || launched.allowed_hosts.is_empty() {
        return Ok(());
    }
    Err(
        "a tab cannot have a proxy while allowed_hosts names exceptions to blocked_hosts: they \
         would go past the proxy and show this machine's own address"
            .to_string(),
    )
}

/// The bypass list of a tab with a proxy, in a browser launched with these
/// settings: the caller's, then the blocked patterns, whose hosts so meet the
/// resolver rules. Chromium lets the last match count, so a caller cannot send
/// a blocked address through the proxy.
pub fn proxy_bypass(cfg: &WorkerConfig, caller: Option<&str>) -> Option<String> {
    if cfg.blocked_hosts.is_empty() {
        return caller.map(str::to_string);
    }
    Some(
        caller
            .map(str::to_string)
            .into_iter()
            .chain(patterns(cfg).iter().map(|pattern| bypass_rule(pattern)))
            .collect::<Vec<_>>()
            .join(";"),
    )
}

/// The two lists as the worker's own requests ask them: the same patterns,
/// matched the way Chromium matches them. Empty lists refuse nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostRules {
    allowed: Arc<[String]>,
    blocked: Arc<[String]>,
}

impl HostRules {
    pub fn new(cfg: &WorkerConfig) -> Self {
        let lower = |list: Vec<String>| list.iter().map(|p| p.to_ascii_lowercase()).collect();
        Self {
            allowed: lower(cfg.allowed_hosts.clone()),
            blocked: lower(patterns(cfg)),
        }
    }

    /// Whether nothing is blocked.
    pub fn is_empty(&self) -> bool {
        self.blocked.is_empty()
    }

    /// Whether an exception names this host, which then stays reachable
    /// wherever it leads.
    pub fn allows(&self, host: &str, port: u16) -> bool {
        listed(&self.allowed, host, port)
    }

    /// Whether the lists refuse this host. IPv6 without brackets.
    pub fn blocks(&self, host: &str, port: u16) -> bool {
        listed(&self.blocked, host, port) && !self.allows(host, port)
    }

    /// [`Self::blocks`] for the address a name was looked up to.
    pub fn blocks_address(&self, address: IpAddr, port: u16) -> bool {
        // Not `Ipv6Addr`'s own text: that has ::ffff:127.0.0.1 where a URL,
        // and so a pattern, has ::ffff:7f00:1.
        let host = match address {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => url::Host::<&str>::Ipv6(v6).to_string(),
        };
        self.blocks(host.trim_matches(['[', ']']), port)
    }
}

/// Whether a pattern matches the host or its `host:port`, as Chromium's rules
/// see them.
fn listed(patterns: &[String], host: &str, port: u16) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let host = host.to_ascii_lowercase();
    let with_port = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    patterns
        .iter()
        .any(|pattern| matches(pattern, &host) || matches(pattern, &with_port))
}

/// Chromium's `base::MatchPattern`: `*` is any run of characters, `?` one
/// character or none.
fn matches(pattern: &str, text: &str) -> bool {
    let text = text.as_bytes();
    // reached[i]: the pattern read so far matches the first i bytes.
    let mut reached = vec![false; text.len() + 1];
    reached[0] = true;
    for wanted in pattern.bytes() {
        match wanted {
            b'*' => {
                for i in 1..=text.len() {
                    reached[i] |= reached[i - 1];
                }
            }
            b'?' => {
                for i in (1..=text.len()).rev() {
                    reached[i] |= reached[i - 1];
                }
            }
            _ => {
                for i in (1..=text.len()).rev() {
                    reached[i] = reached[i - 1] && text[i - 1] == wanted;
                }
                reached[0] = false;
            }
        }
    }
    reached[text.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_matches_as_in_chromium() {
        for (pattern, text, wanted) in [
            ("*", "", true),
            ("*.inside.example", "a.b.inside.example", true),
            ("*.inside.example", "inside.example", false),
            ("*.inside.example", "a.inside.example.org", false),
            ("10.*", "10.1.2.3", true),
            ("10.*", "110.1.2.3", false),
            ("172.2?.*", "172.20.0.1", true),
            // `?` may be no character at all.
            ("172.2?.*", "172.2.0.1", true),
            ("172.2?.*", "172.200.0.1", false),
            ("*:3113", "a.example:3113", true),
            ("*:3113", "a.example:13113", false),
            ("a*b*c", "a-b-b-c", true),
            ("a*b*c", "a-c-b", false),
        ] {
            assert_eq!(matches(pattern, text), wanted, "{pattern} on {text}");
        }
    }

    #[test]
    fn the_workers_own_requests_meet_the_same_lists() {
        let rules = HostRules::new(&cfg());
        for (host, port) in [
            ("a.inside.example", 443),
            ("A.Inside.Example", 443),
            ("a.inside.example.", 443),
            ("auth.inside.example", 80),
            ("127.0.0.1", 80),
            ("fd12::1", 80),
            ("anything.example", 3113),
            ("2001:db8::1", 3113),
        ] {
            assert!(rules.blocks(host, port), "{host}:{port}");
        }
        for (host, port) in [
            ("inside.example", 443),
            ("auth.inside.example", 443),
            ("anything.example", 443),
            ("2001:db8::1", 443),
        ] {
            assert!(!rules.blocks(host, port), "{host}:{port}");
        }
        assert!(rules.allows("auth.inside.example", 443));
        assert!(!rules.allows("anything.example", 443));

        let none = HostRules::new(&WorkerConfig::default());
        assert!(!none.blocks("127.0.0.1", 3113));
    }

    #[test]
    fn a_looked_up_address_is_written_as_in_a_url() {
        let rules = HostRules::new(&WorkerConfig {
            blocked_hosts: vec!["203.0.113.7".into(), "::ffff:cb00:7108".into()],
            ..WorkerConfig::default()
        });
        let blocks = |address: &str| rules.blocks_address(address.parse().unwrap(), 80);
        assert!(blocks("203.0.113.7"));
        assert!(blocks("::ffff:203.0.113.8"));
        assert!(!blocks("203.0.113.8"));
    }

    fn cfg() -> WorkerConfig {
        let list = |items: &[&str]| items.iter().map(|i| i.to_string()).collect();
        WorkerConfig {
            blocked_hosts: list(&["*:3113", "*.inside.example", "127.*", "fd??:*"]),
            allowed_hosts: list(&["auth.inside.example:443"]),
            allowed_proxies: list(&["socks5://127.0.0.1"]),
            ..WorkerConfig::default()
        }
    }

    #[test]
    fn nothing_blocked_changes_nothing() {
        let cfg = WorkerConfig::default();
        assert_eq!(resolver_rules(&cfg), None);
        assert_eq!(proxy_bypass(&cfg, None), None);
        assert_eq!(proxy_bypass(&cfg, Some("a.test")), Some("a.test".into()));
    }

    #[test]
    fn what_stays_reachable_stands_before_what_is_blocked() {
        assert_eq!(
            resolver_rules(&cfg()).unwrap(),
            "MAP auth.inside.example:443 auth.inside.example:443, \
             MAP 127.0.0.1:1080 127.0.0.1:1080, MAP *:3113 ^NOTFOUND, \
             MAP *.inside.example ^NOTFOUND, MAP *.inside.example. ^NOTFOUND, \
             MAP 127.* ^NOTFOUND, MAP fd??:* ^NOTFOUND"
        );
    }

    #[test]
    fn a_callers_bypass_never_has_the_last_word() {
        assert_eq!(
            proxy_bypass(&cfg(), Some("<-loopback>")).unwrap(),
            "<-loopback>;*:3113;*.inside.example;*.inside.example.;127.*;[fd???*]"
        );
    }

    #[test]
    fn a_tab_has_no_proxy_beside_exceptions() {
        let mut cfg = cfg();
        assert!(check_tab_proxy(&cfg).unwrap_err().contains("allowed_hosts"));
        cfg.allowed_hosts.clear();
        assert_eq!(check_tab_proxy(&cfg), Ok(()));
        let unset = WorkerConfig {
            allowed_hosts: vec!["auth.inside.example".into()],
            ..WorkerConfig::default()
        };
        assert_eq!(check_tab_proxy(&unset), Ok(()));
    }

    #[test]
    fn a_name_with_a_port_is_also_blocked_with_the_dot() {
        let cfg = WorkerConfig {
            blocked_hosts: vec!["a.example:80".into(), "b.example.".into()],
            ..WorkerConfig::default()
        };
        assert_eq!(
            patterns(&cfg),
            ["a.example:80", "a.example.:80", "b.example."]
        );
    }

    /// Every shape a list for a machine's own network needs, as the worker
    /// reads its settings.
    #[test]
    fn a_whole_list_loads_and_its_ranges_get_no_dot() {
        let list = serde_json::json!([
            "*:3113",
            "localhost",
            "*.internal",
            "a.example:80",
            "0.*",
            "10.*",
            "127.*",
            "169.254.*",
            "192.168.*",
            "172.2?.*",
            "100.64.*",
            "203.0.113.7",
            "::",
            "::1",
            "::ffff:*",
            "::?*",
            "64:ff9b:*",
            "2002:*",
            "fc??:*",
            "fd??:*",
            "fe8?:*",
            "fe9?:*",
            "fea?:*",
            "feb?:*"
        ]);
        let cfg = WorkerConfig::from_json(&serde_json::json!({ "blocked_hosts": list })).unwrap();
        let added: Vec<String> = patterns(&cfg)
            .into_iter()
            .filter(|p| !cfg.blocked_hosts.contains(p))
            .collect();
        assert_eq!(
            added,
            ["localhost.", "*.internal.", "a.example.:80", "203.0.113.7."]
        );
        // Every IPv6 pattern is in the bypass list too, as Chromium reads it there.
        let bypass = proxy_bypass(&cfg, None).unwrap();
        for rule in [
            "[::]",
            "[::1]",
            "[??ffff?*]",
            "[???*]",
            "[64?ff9b?*]",
            "[feb??*]",
        ] {
            assert!(bypass.split(';').any(|own| own == rule), "{rule}: {bypass}");
        }
    }

    #[test]
    fn a_pattern_that_would_not_hold_is_refused() {
        let blocked = |pattern: &str| {
            check_patterns(&WorkerConfig {
                blocked_hosts: vec![pattern.to_string()],
                ..WorkerConfig::default()
            })
        };
        for good in [
            "*.inside.example",
            "10.*",
            "*:3113",
            "::1",
            "::ffff:*",
            "fd??:*",
        ] {
            assert_eq!(blocked(good), Ok(()), "{good}");
        }
        for bad in ["", "a, MAP * b", "a b", "a;b", "a\n", "[::1]", "[::1]:80"] {
            assert!(blocked(bad).is_err(), "{bad:?}");
        }
        for wildcard in ["*:31??", "a.example:*", "a.example:", "a.example:0"] {
            assert!(blocked(wildcard).unwrap_err().contains("one port"));
        }
        assert!(blocked("[::1]").unwrap_err().contains("write ::1"));
        let allowed = check_patterns(&WorkerConfig {
            allowed_hosts: vec!["*.inside.example".into()],
            ..WorkerConfig::default()
        });
        assert!(allowed.is_err());
    }
}
