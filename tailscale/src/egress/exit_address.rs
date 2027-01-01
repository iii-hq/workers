//! What proves that a route's traffic leaves where it should: the address the check page saw,
//! held against the route's `expect_addresses`, or, when that list is empty, against the public
//! endpoints the route's own node sees for its exit node. An empty list proves nothing on its
//! own. Pure: `tailscale::egress::verify` feeds it the check page's answer and the route
//! daemon's `status --json` and network map.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

/// What the address the check page saw was held against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ExpectedBy {
    /// The route's `expect_addresses`.
    List,
    /// The public endpoints of the route's exit node, as the route's own node sees them.
    Tailnet,
}

/// What the seen address is held against.
pub enum Expected {
    /// The route's `expect_addresses`, not empty.
    List(Vec<String>),
    /// The exit node's public endpoints from the route's daemon, or why they could not be read.
    Tailnet(Result<Vec<IpAddr>, String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub ok: bool,
    /// What the address was held against; none when nothing could prove it.
    pub expected_by: Option<ExpectedBy>,
    pub reason: Option<String>,
}

/// Whether `ip` is a global unicast address: not private, loopback, link-local, CGNAT
/// (100.64/10, Tailscale's own range), unique-local (fd00::/8 holds Tailscale's IPv6),
/// documentation, benchmarking, multicast or reserved. An IPv4-mapped IPv6 address counts as
/// its IPv4 address.
///
/// Transition addresses are refused too, because each carries an IPv4 address the check never
/// sees, which a relay then reaches: 6to4 (`2002::/16` embeds any IPv4 address, private ones
/// included) and its relays' anycast `192.88.99.0/24`, Teredo (`2001::/32`), and NAT64
/// (`64:ff9b::/96` and the local-use `64:ff9b:1::/48`, outside `2000::/3`), which a NAT64
/// gateway on this host's network would turn into any IPv4 address.
pub fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => public_v6(v6),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let not_global = a == 0
        || ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || (a == 100 && (b & 0xc0) == 64)
        || (a == 192 && b == 0 && c == 0)
        // 6to4 relay anycast.
        || (a == 192 && b == 88 && c == 99)
        || ip.is_documentation()
        || (a == 198 && (b & 0xfe) == 18)
        || ip.is_multicast()
        || a >= 240;
    !not_global
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // Global unicast is 2000::/3; within it, documentation (2001:db8::/32, 3fff::/20) and
    // benchmarking (2001:2::/48) are not.
    let global_unicast = (s[0] & 0xe000) == 0x2000;
    let documentation = (s[0] == 0x2001 && s[1] == 0x0db8) || (s[0] & 0xfff0) == 0x3ff0;
    let benchmarking = s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0;
    // Transition addresses that carry an IPv4 address inside: 6to4 and Teredo.
    let six_to_four = s[0] == 0x2002;
    let teredo = s[0] == 0x2001 && s[1] == 0;
    global_unicast && !documentation && !benchmarking && !six_to_four && !teredo
}

/// The public addresses of the exit node the route's node uses, without ports and without any
/// address that is not global.
///
/// - `status --json` names the exit node (the peer whose `ExitNode` is true) and, in `CurAddr`
///   and `Addrs`, where the daemon talks to it now. That is empty while it is reached through a
///   relay, and holds one address family at a time.
/// - `netmap` (`debug netmap`) lists the endpoints the exit node last reported to the tailnet,
///   under the same stable id. They can be older than the connection, so they count only for an
///   address family in which `status` shows no public address: where the two disagree, the
///   connection decides.
///
/// Empty when no peer is the exit node, or neither shows a public endpoint for it.
pub fn exit_endpoints(status: &Value, netmap: Option<&Value>) -> Vec<IpAddr> {
    let Some(peer) = status
        .get("Peer")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|peers| peers.values())
        .find(|peer| peer.get("ExitNode").and_then(Value::as_bool) == Some(true))
    else {
        return Vec::new();
    };
    let connected = public_addresses(
        peer.get("CurAddr")
            .into_iter()
            .chain(values(peer.get("Addrs"))),
    );
    let reported = public_addresses(
        peer.get("ID")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .and_then(|id| {
                values(netmap?.get("Peers"))
                    .find(|peer| peer.get("StableID").and_then(Value::as_str) == Some(id))
            })
            .into_iter()
            .flat_map(|peer| values(peer.get("Endpoints"))),
    );
    let mut endpoints = connected.clone();
    endpoints.extend(reported.into_iter().filter(|ip| {
        !connected
            .iter()
            .any(|known| known.is_ipv4() == ip.is_ipv4())
    }));
    endpoints
}

fn values(list: Option<&Value>) -> impl Iterator<Item = &Value> {
    list.and_then(Value::as_array).into_iter().flatten()
}

/// The global addresses among `ip:port` texts, each once.
fn public_addresses<'a>(texts: impl Iterator<Item = &'a Value>) -> Vec<IpAddr> {
    let mut found = Vec::new();
    for ip in texts.filter_map(Value::as_str).filter_map(address_of) {
        if is_public(ip) && !found.contains(&ip) {
            found.push(ip);
        }
    }
    found
}

/// The IP of `ip:port` (`[v6]:port` for IPv6), or of a bare address; an IPv4-mapped one as its
/// IPv4 address.
pub fn address_of(text: &str) -> Option<IpAddr> {
    let text = text.trim();
    text.parse::<SocketAddr>()
        .map(|addr| addr.ip())
        .or_else(|_| text.parse::<IpAddr>())
        .ok()
        .map(|ip| ip.to_canonical())
}

/// Whether the check page's answer `seen` proves the route leaves where it should.
pub fn judge(seen: IpAddr, expected: &Expected, exit_node: &str) -> Verdict {
    let seen = seen.to_canonical();
    match expected {
        Expected::List(list) => {
            let matches = list.iter().any(|address| address_of(address) == Some(seen));
            Verdict {
                ok: matches,
                expected_by: Some(ExpectedBy::List),
                reason: (!matches).then(|| {
                    format!(
                        "`{seen}` is not one of the addresses this route expects ({})",
                        list.join(", ")
                    )
                }),
            }
        }
        Expected::Tailnet(Err(error)) => Verdict {
            ok: false,
            expected_by: None,
            reason: Some(format!(
                "cannot prove the exit address: no expected addresses and the route's node did not say where `{exit_node}` is: {error}"
            )),
        },
        Expected::Tailnet(Ok(endpoints)) if endpoints.is_empty() => Verdict {
            ok: false,
            expected_by: None,
            reason: Some(format!(
                "cannot prove the exit address: no expected addresses and the tailnet shows no public endpoint for `{exit_node}`"
            )),
        },
        Expected::Tailnet(Ok(endpoints)) => {
            let matches = endpoints.contains(&seen);
            Verdict {
                ok: matches,
                expected_by: Some(ExpectedBy::Tailnet),
                reason: (!matches).then(|| {
                    let shown: Vec<String> = endpoints.iter().map(ToString::to_string).collect();
                    format!(
                        "`{seen}` is not a public endpoint the tailnet shows for `{exit_node}` ({})",
                        shown.join(", ")
                    )
                }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn only_global_addresses_are_public() {
        for public in ["1.2.3.4", "8.8.4.4", "2a00:1450::1", "::ffff:1.2.3.4"] {
            assert!(is_public(ip(public)), "{public}");
        }
        for not in [
            "0.0.0.0",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.20",
            "127.0.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "100.127.255.254",
            "192.0.0.1",
            "192.0.2.1",
            "198.51.100.7",
            "203.0.113.9",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fe80::1",
            "fd7a:115c:a1e0::9",
            "fc00::1",
            "ff02::1",
            "2001:db8::1",
            "3fff::1",
            "::ffff:192.168.1.1",
            "2002:c0a8:0101::1",
            "2002:0808:0808::1",
            "2001:0:4136:e378::1",
            "192.88.99.1",
            "64:ff9b::808:808",
            "64:ff9b:1::1",
        ] {
            assert!(!is_public(ip(not)), "{not}");
        }
        assert!(is_public(ip("100.128.0.1")), "just past CGNAT");
    }

    #[test]
    fn the_exit_nodes_public_endpoints_are_read_from_status() {
        let status = json!({"Peer": {
            "nodekey:a": {"HostName": "other", "ExitNode": false,
                "CurAddr": "5.6.7.8:41641", "Addrs": ["5.6.7.8:41641"]},
            "nodekey:b": {"HostName": "home", "ExitNode": true,
                "CurAddr": "1.2.3.4:41641",
                "Addrs": ["192.168.1.20:41641", "1.2.3.4:41641", "[2a00:1450::1]:41641",
                          "[fd7a:115c:a1e0::9]:41641", "100.64.0.9:41641", "not an address"]}
        }});
        assert_eq!(
            exit_endpoints(&status, None),
            vec![ip("1.2.3.4"), ip("2a00:1450::1")]
        );
    }

    #[test]
    fn no_exit_node_or_a_relayed_one_shows_no_endpoint() {
        assert!(
            exit_endpoints(
                &json!({"Peer": {"k": {"ExitNode": false, "CurAddr": "1.2.3.4:1"}}}),
                None
            )
            .is_empty()
        );
        // Reached through a relay: no current address, and only private candidates.
        let relayed = json!({"Peer": {"k": {"ExitNode": true, "CurAddr": "",
            "Addrs": ["10.0.0.5:41641"]}}});
        assert!(exit_endpoints(&relayed, None).is_empty());
        assert!(exit_endpoints(&json!({"BackendState": "Running"}), None).is_empty());
    }

    /// The exit node `nHome` connected at `current`, beside another peer.
    fn connected(current: &str) -> Value {
        json!({"Peer": {
            "a": {"ID": "nOther", "ExitNode": false, "CurAddr": "5.6.7.8:41641"},
            "b": {"ID": "nHome", "ExitNode": true, "CurAddr": current}
        }})
    }

    fn map(id: &str, endpoints: &[&str]) -> Value {
        json!({"Peers": [
            {"StableID": "nOther", "Endpoints": ["5.6.7.8:41641"]},
            {"StableID": id, "Endpoints": endpoints}
        ]})
    }

    #[test]
    fn a_relayed_exit_nodes_reported_endpoints_count() {
        let map = map("nHome", &["192.168.1.20:41641", "1.2.3.4:41641"]);
        assert_eq!(
            exit_endpoints(&connected(""), Some(&map)),
            vec![ip("1.2.3.4")]
        );
    }

    #[test]
    fn the_connection_decides_where_the_map_disagrees() {
        let stale = map("nHome", &["9.9.9.9:41641", "[2a00:1450::1]:41641"]);
        // The map's old IPv4 address proves nothing; its IPv6 one is all there is to go by.
        assert_eq!(
            exit_endpoints(&connected("1.2.3.4:41641"), Some(&stale)),
            vec![ip("1.2.3.4"), ip("2a00:1450::1")]
        );
        // Connected over IPv6 while the check page is asked over IPv4.
        assert_eq!(
            exit_endpoints(&connected("[2a00:1450::2]:41641"), Some(&stale)),
            vec![ip("2a00:1450::2"), ip("9.9.9.9")]
        );
        // A connection on the local network shows no public address, so the map counts.
        assert_eq!(
            exit_endpoints(&connected("192.168.1.20:41641"), Some(&stale)),
            vec![ip("9.9.9.9"), ip("2a00:1450::1")]
        );
    }

    #[test]
    fn only_the_exit_nodes_own_map_entry_counts() {
        let elsewhere = map("nThird", &["1.2.3.4:41641"]);
        assert!(exit_endpoints(&connected(""), Some(&elsewhere)).is_empty());
        // Without an id nothing ties the peer to an entry, not even one without an id.
        let nameless = json!({"Peer": {"b": {"ID": "", "ExitNode": true, "CurAddr": ""}}});
        assert!(exit_endpoints(&nameless, Some(&map("", &["1.2.3.4:41641"]))).is_empty());
        assert!(exit_endpoints(&connected(""), Some(&json!({"Peers": null}))).is_empty());
    }

    #[test]
    fn a_listed_address_passes_and_any_other_fails_naming_both() {
        let list = Expected::List(vec!["198.51.100.7".into(), "2001:db8::7".into()]);
        let pass = judge(ip("198.51.100.7"), &list, "home");
        assert_eq!(
            pass,
            Verdict {
                ok: true,
                expected_by: Some(ExpectedBy::List),
                reason: None
            }
        );
        assert!(
            judge(ip("2001:0db8:0:0::7"), &list, "home").ok,
            "the same address written otherwise"
        );
        let fail = judge(ip("198.51.100.8"), &list, "home");
        assert!(!fail.ok);
        assert_eq!(fail.expected_by, Some(ExpectedBy::List));
        assert_eq!(
            fail.reason.as_deref(),
            Some(
                "`198.51.100.8` is not one of the addresses this route expects (198.51.100.7, 2001:db8::7)"
            )
        );
    }

    #[test]
    fn without_a_list_the_exit_nodes_public_endpoint_must_match() {
        let tailnet = Expected::Tailnet(Ok(vec![ip("1.2.3.4")]));
        assert_eq!(
            judge(ip("1.2.3.4"), &tailnet, "home"),
            Verdict {
                ok: true,
                expected_by: Some(ExpectedBy::Tailnet),
                reason: None
            }
        );
        assert!(judge(ip("::ffff:1.2.3.4"), &tailnet, "home").ok);
        let fail = judge(ip("5.6.7.8"), &tailnet, "home");
        assert!(!fail.ok);
        assert_eq!(fail.expected_by, Some(ExpectedBy::Tailnet));
        assert_eq!(
            fail.reason.as_deref(),
            Some("`5.6.7.8` is not a public endpoint the tailnet shows for `home` (1.2.3.4)")
        );
    }

    #[test]
    fn nothing_to_hold_it_against_never_passes() {
        let none = judge(ip("1.2.3.4"), &Expected::Tailnet(Ok(vec![])), "home");
        assert_eq!(
            none,
            Verdict {
                ok: false,
                expected_by: None,
                reason: Some(
                    "cannot prove the exit address: no expected addresses and the tailnet shows no public endpoint for `home`"
                        .into()
                ),
            }
        );
        let unread = judge(
            ip("1.2.3.4"),
            &Expected::Tailnet(Err("the Tailscale CLI timed out".into())),
            "home",
        );
        assert!(!unread.ok && unread.expected_by.is_none());
        assert!(
            unread
                .reason
                .unwrap()
                .starts_with("cannot prove the exit address:")
        );
    }
}
