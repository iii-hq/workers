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

use std::net::{IpAddr, Ipv6Addr};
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

/// An IPv6 address as a URL has it, without the brackets. The address's own
/// text differs: that has ::ffff:127.0.0.1 where a URL has ::ffff:7f00:1.
fn url_text(address: Ipv6Addr) -> String {
    let host = url::Host::<&str>::Ipv6(address).to_string();
    host.trim_matches(['[', ']']).to_string()
}

/// A host, `host:port`, IPv6 address or `[address]:port` as a URL has it, which
/// is what Chromium holds a rule against: 127.1 and 0x7f.1 are 127.0.0.1 there,
/// 2001:0db8::1 is 2001:db8::1. None for what no URL can have.
fn as_in_a_url(entry: &str) -> Option<String> {
    let ipv6 = |address: &str| address.parse().ok().map(url_text);
    let port = |port: &str| port.parse::<u16>().ok().filter(|port| *port > 0);
    if let Some(entry) = entry.strip_prefix('[') {
        let (address, own) = entry.split_once("]:")?;
        return Some(format!("[{}]:{}", ipv6(address)?, port(own)?));
    }
    if is_ipv6(entry) {
        return ipv6(entry);
    }
    let (host, own) = match entry.split_once(':') {
        Some((host, own)) => (host, format!(":{}", port(own)?)),
        None => (entry, String::new()),
    };
    match url::Host::parse(host).ok()? {
        url::Host::Domain(name) => Some(format!("{name}{own}")),
        url::Host::Ipv4(address) => Some(format!("{address}{own}")),
        url::Host::Ipv6(_) => None,
    }
}

fn plain(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':')
}

/// One entry of `blocked_hosts` as Chromium's rules need it, or why it would
/// not block what it says.
fn blocked(entry: &str) -> Result<String, &'static str> {
    if entry.contains(['[', ']']) {
        return Err("has brackets: write an IPv6 address as ::1, without a port");
    }
    if entry.is_empty() || !entry.chars().all(|c| plain(c) || matches!(c, '*' | '?')) {
        return Err("is not a host, host:port or address, with * and ? as wildcards");
    }
    if entry.starts_with('.') {
        return Err("starts with a dot and matches nothing: write *.a.example, not .a.example");
    }
    if is_ipv6(entry) {
        if !entry.contains(['*', '?']) {
            return as_in_a_url(entry).ok_or("is not an IPv6 address");
        }
        let written = |group: &str| {
            group
                .chars()
                .all(|c| c.is_ascii_hexdigit() || matches!(c, '*' | '?'))
                && !(group.starts_with('0')
                    && group[1..].starts_with(|c: char| c != '*' && c != '?'))
        };
        if !entry.split(':').all(written) {
            return Err(
                "is not written as in a URL, where IPv6 has no dots and no leading zeros: \
                 ::ffff:7f00:*, not ::ffff:127.0.*",
            );
        }
        return Ok(entry.to_ascii_lowercase());
    }
    let (host, port) = match entry.split_once(':') {
        Some((host, port)) => match port.parse::<u16>() {
            Ok(port) if port > 0 => (host, format!(":{port}")),
            _ => return Err("needs one port after the colon, without wildcards"),
        },
        None => (entry, String::new()),
    };
    if host.contains(['*', '?']) {
        return Ok(format!("{}{port}", host.to_ascii_lowercase()));
    }
    as_in_a_url(entry).ok_or("is no address and no name that a URL can have")
}

/// One entry of `allowed_hosts` as Chromium's rules need it, or why it would
/// open nothing.
fn allowed(entry: &str) -> Result<String, &'static str> {
    const SHAPE: &str = "is not a host or host:port, without wildcards";
    if !entry.chars().all(|c| plain(c) || matches!(c, '[' | ']')) {
        return Err(SHAPE);
    }
    if entry.starts_with('[') && !entry.contains("]:") {
        return Err("has brackets without a port: write ::1, or [::1]:443");
    }
    as_in_a_url(entry).ok_or(SHAPE)
}

/// Refuse an entry that reads as more than one rule, or that looks like it
/// blocks or opens something it does not.
pub fn check_patterns(cfg: &WorkerConfig) -> Result<(), String> {
    for (index, entry) in cfg.blocked_hosts.iter().enumerate() {
        blocked(entry).map_err(|why| format!("blocked_hosts[{index}] {why}"))?;
    }
    for (index, entry) in cfg.allowed_hosts.iter().enumerate() {
        allowed(entry).map_err(|why| format!("allowed_hosts[{index}] {why}"))?;
    }
    Ok(())
}

/// The exceptions. [`check_patterns`] has refused what is left out here.
fn exceptions(cfg: &WorkerConfig) -> impl Iterator<Item = String> + '_ {
    cfg.allowed_hosts
        .iter()
        .filter_map(|entry| allowed(entry).ok())
}

/// The blocked patterns, each name also with the dot that may end it: a page
/// that asks for `a.example.` gets the same host as for `a.example`.
fn patterns(cfg: &WorkerConfig) -> Vec<String> {
    let mut all = Vec::new();
    for pattern in cfg.blocked_hosts.iter().filter_map(|e| blocked(e).ok()) {
        all.push(pattern.clone());
        if is_ipv6(&pattern) {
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

/// The rule that leaves a host where it is. Chromium reads the target as host
/// and port, so an IPv6 address has brackets there, and none in the pattern.
fn keep(host: &str) -> String {
    if !host.starts_with('[') && is_ipv6(host) {
        format!("MAP {host} [{host}]")
    } else {
        format!("MAP {host} {host}")
    }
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
        .filter_map(|proxy| as_in_a_url(proxy.split_once("://")?.1));
    let rules: Vec<String> = exceptions(cfg)
        .chain(proxies)
        .map(|host| keep(&host))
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
        Self {
            allowed: exceptions(cfg).collect(),
            blocked: patterns(cfg).into(),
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

    /// [`Self::blocks`] for the address a name was looked up to. An IPv4
    /// address in IPv6 form leads to the same place as without.
    pub fn blocks_address(&self, address: IpAddr, port: u16) -> bool {
        match address {
            IpAddr::V4(v4) => self.blocks(&v4.to_string(), port),
            IpAddr::V6(v6) => {
                self.blocks(&url_text(v6), port)
                    || v6
                        .to_ipv4_mapped()
                        .is_some_and(|v4| self.blocks(&v4.to_string(), port))
            }
        }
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

        let rules = HostRules::new(&WorkerConfig {
            blocked_hosts: vec!["*".into()],
            allowed_hosts: vec!["::1".into(), "[2001:db8::1]:443".into()],
            ..WorkerConfig::default()
        });
        assert!(!rules.blocks("::1", 80) && !rules.blocks("2001:db8::1", 443));
        assert!(rules.blocks("2001:db8::1", 80));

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
        assert!(blocks("::ffff:203.0.113.7"));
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

    /// Without wildcards an entry names one host, however it is written, so it
    /// becomes what a URL has.
    #[test]
    fn an_address_is_blocked_however_it_is_written() {
        for (written, wanted) in [
            ("::ffff:127.0.0.1", "::ffff:7f00:1"),
            ("0:0:0:0:0:0:0:1", "::1"),
            ("2001:0DB8::1", "2001:db8::1"),
            ("127.1", "127.0.0.1"),
            ("0x7f.1", "127.0.0.1"),
            ("017700000001", "127.0.0.1"),
            ("2130706433", "127.0.0.1"),
            ("127.0.0.1.", "127.0.0.1"),
            ("127.1:0080", "127.0.0.1:80"),
            ("A.Example", "a.example"),
            // A range stays as it is, but for case and the port's zeros.
            ("FD??:*", "fd??:*"),
            ("*:0080", "*:80"),
            ("0.*", "0.*"),
        ] {
            assert_eq!(super::blocked(written).as_deref(), Ok(wanted), "{written}");
            let cfg = WorkerConfig {
                blocked_hosts: vec![written.into()],
                ..WorkerConfig::default()
            };
            assert_eq!(check_patterns(&cfg), Ok(()));
            let rule = format!("MAP {wanted} ^NOTFOUND");
            let rules = resolver_rules(&cfg).unwrap();
            assert!(
                rules.split(", ").any(|own| own == rule),
                "{written}: {rules}"
            );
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
        assert!(blocked("[::1]").unwrap_err().contains("as ::1"));
        assert!(
            blocked(".inside.example")
                .unwrap_err()
                .contains("write *.a.example")
        );
        // No URL has such a host, or has it written so.
        for never in [
            "256.1.1.1",
            "1.2.3.4.5",
            "a:b:c",
            "::ffff:127.*",
            "2001:0db8:*",
            "xy::*",
        ] {
            assert!(blocked(never).is_err(), "{never}");
        }
        let allowed = |host: &str| {
            check_patterns(&WorkerConfig {
                allowed_hosts: vec![host.to_string()],
                ..WorkerConfig::default()
            })
        };
        assert!(allowed("[::1]").unwrap_err().contains("write ::1"));
        for bad in ["*.inside.example", "", "a.example:", "a.example:70000"] {
            assert!(allowed(bad).is_err(), "{bad:?}");
        }
    }

    /// Exceptions and proxies stay reachable in IPv6 too: the target of a rule
    /// has brackets, the pattern only with a port.
    #[test]
    fn an_ipv6_address_stays_reachable() {
        let rules = |host: &str, proxy: &str| {
            let cfg = WorkerConfig {
                blocked_hosts: vec!["*".into()],
                allowed_hosts: vec![host.into()],
                allowed_proxies: vec![proxy.into()],
                ..WorkerConfig::default()
            };
            assert_eq!(check_patterns(&cfg), Ok(()));
            resolver_rules(&cfg).unwrap()
        };
        assert_eq!(
            rules("0:0:0:0:0:0:0:1", "socks5://[::1]"),
            "MAP ::1 [::1], MAP [::1]:1080 [::1]:1080, MAP * ^NOTFOUND"
        );
        assert_eq!(
            rules("[::0001]:0443", "socks5://[::ffff:127.0.0.1]:81"),
            "MAP [::1]:443 [::1]:443, MAP [::ffff:7f00:1]:81 [::ffff:7f00:1]:81, \
             MAP * ^NOTFOUND"
        );
    }
}
