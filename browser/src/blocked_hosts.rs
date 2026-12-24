//! `blocked_hosts` and `allowed_hosts`: addresses no tab may reach.
//!
//! Chromium refuses the names, addresses and ports itself, for pages, frames,
//! scripts and sockets alike (`--host-resolver-rules`). A tab with a proxy
//! leaves names to the proxy, so the same patterns and every bare IP address
//! skip the proxy and meet those rules.
//!
//! The rules see what a page asks for, not where a name leads: a name nobody
//! listed that points at a private address gets through, except to a port
//! blocked under every name (`*:3113`).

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

/// Chromium's `--host-resolver-rules`, or None while nothing is blocked. The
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
                .map(|pattern| format!("MAP {pattern} ~NOTFOUND")),
        )
        .collect();
    Some(rules.join(", "))
}

/// The bypass list of a tab with a proxy: the caller's, then the blocked
/// patterns and every bare IP address. Chromium lets the last match count, so
/// a caller cannot send a blocked address through the proxy. IPv6 patterns
/// are left out: that list takes no wildcards in them, and `::/0` (which
/// covers IPv4 addresses too) already holds them all.
pub fn proxy_bypass(cfg: &WorkerConfig, caller: Option<&str>) -> Option<String> {
    if cfg.blocked_hosts.is_empty() {
        return caller.map(str::to_string);
    }
    Some(
        caller
            .map(str::to_string)
            .into_iter()
            .chain(patterns(cfg).into_iter().filter(|p| !is_ipv6(p)))
            .chain(["::/0".to_string()])
            .collect::<Vec<_>>()
            .join(";"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
             MAP 127.0.0.1:1080 127.0.0.1:1080, MAP *:3113 ~NOTFOUND, \
             MAP *.inside.example ~NOTFOUND, MAP *.inside.example. ~NOTFOUND, \
             MAP 127.* ~NOTFOUND, MAP fd??:* ~NOTFOUND"
        );
    }

    #[test]
    fn a_callers_bypass_never_has_the_last_word() {
        assert_eq!(
            proxy_bypass(&cfg(), Some("<-loopback>")).unwrap(),
            "<-loopback>;*:3113;*.inside.example;*.inside.example.;127.*;::/0"
        );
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
        let bypass = proxy_bypass(&cfg, None).unwrap();
        assert!(
            !bypass.contains("fd??") && !bypass.contains("2002"),
            "{bypass}"
        );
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
