//! What a route's daemon reports, and which exit node the route should use.
//! Pure: the supervisor feeds it `tailscale status --json` and the clock.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::config::{OnDown, RouteConfig};

/// A peer of the route's node, as `status --json` reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Peer {
    pub host_name: String,
    pub dns_name: String,
    pub addresses: Vec<String>,
    pub online: bool,
    /// It offers itself as an exit node, and its key has not expired.
    pub exit_option: bool,
    /// The route's node uses it as its exit node now.
    pub in_use: bool,
}

impl Peer {
    /// Whether `wanted` (host name, MagicDNS name or Tailscale IP) names this peer.
    pub fn is(&self, wanted: &str) -> bool {
        let wanted = wanted.trim().trim_end_matches('.').to_ascii_lowercase();
        let dns = self.dns_name.trim_end_matches('.').to_ascii_lowercase();
        self.host_name.eq_ignore_ascii_case(&wanted)
            || dns == wanted
            || dns.split('.').next() == Some(wanted.as_str())
            || self.addresses.iter().any(|a| a == &wanted)
    }
}

/// The one peer `name` names. A name more than one peer answers to (two machines with one host
/// name, a node shared in from elsewhere) names none: the route must not go out through a
/// machine nobody meant.
pub fn find_peer<'a>(status: &'a Status, name: &str) -> Option<&'a Peer> {
    let mut matches = status.peers.iter().filter(|p| p.is(name));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// Whether the route's node uses the peer `name` names as its exit node now.
pub fn uses(status: &Status, name: &str) -> bool {
    status.peers.iter().any(|p| p.in_use && p.is(name))
}

fn ambiguous(status: &Status, name: &str) -> bool {
    status.peers.iter().filter(|p| p.is(name)).count() > 1
}

/// The parts of `status --json` a route needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    /// `Running`, `NeedsLogin`, `Starting`, `Stopped`, …
    pub backend_state: String,
    /// The daemon's version, as `1.98.4-t…`.
    pub version: String,
    /// The node's own host name; empty when the daemon does not say.
    pub hostname: String,
    /// The tailnet requires its nodes to send logs (network flow logs).
    pub needs_logs: bool,
    pub peers: Vec<Peer>,
}

/// What the control server gives the node of a tailnet with network flow logs on.
const FLOW_LOGS: &str = "https://tailscale.com/cap/data-plane-audit-logs";

pub fn parse_status(value: &Value) -> Status {
    let text = |v: &Value, field: &str| {
        v.get(field)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let flag = |v: &Value, field: &str| v.get(field).and_then(Value::as_bool).unwrap_or(false);
    let peers = value
        .get("Peer")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|map| map.values())
        .map(|p| Peer {
            host_name: text(p, "HostName"),
            dns_name: text(p, "DNSName"),
            addresses: p
                .get("TailscaleIPs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect(),
            online: flag(p, "Online"),
            exit_option: flag(p, "ExitNodeOption") && !flag(p, "Expired"),
            in_use: flag(p, "ExitNode"),
        })
        .collect();
    Status {
        backend_state: text(value, "BackendState"),
        version: text(value, "Version"),
        needs_logs: value
            .pointer("/Self/CapMap")
            .is_some_and(|given| given.get(FLOW_LOGS).is_some()),
        hostname: value
            .get("Self")
            .map(|node| text(node, "HostName"))
            .unwrap_or_default(),
        peers,
    }
}

/// Which exit node the route should use, and why the route is not up when it is not.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    /// The configured name of the exit node the route should use.
    pub node: String,
    /// The route is up: its daemon runs, that node is in use and online.
    pub up: bool,
    pub reason: Option<String>,
    /// That node is in use and online, and only failed probes keep the route down.
    pub gave_up: bool,
}

/// When each configured exit node was last seen come online (to hold a switch back).
pub type OnlineSince = HashMap<String, Instant>;

/// Nodes a probe found passing no traffic, and since when; one counts as down for
/// `switch_back_minutes` after that, or until a probe through it passes.
pub type Failed = HashMap<String, Instant>;

/// Why a route is down whose exit node failed its probes.
pub fn no_traffic(node: &str) -> String {
    format!("exit node `{node}` looks online but passes no traffic (the probe failed)")
}

pub fn choose(
    route: &RouteConfig,
    status: &Status,
    current: Option<&str>,
    online_since: &mut OnlineSince,
    now: Instant,
    by_hand: Option<&str>,
    failed: &Failed,
) -> Choice {
    if status.backend_state != "Running" {
        // Nobody sees the exit nodes meanwhile: how long they have been online starts over.
        online_since.clear();
        return Choice {
            node: current.unwrap_or(&route.exit_nodes[0]).to_string(),
            up: false,
            gave_up: false,
            reason: Some(match status.backend_state.as_str() {
                "NeedsLogin" => "the route's node is not signed in yet".to_string(),
                "" => "the route's daemon does not answer".to_string(),
                other => format!("the route's node is {other}"),
            }),
        };
    }
    // This release's proxy looks peers up in a list that misses those that joined since the last
    // whole network map, and dials from the host for them, while `status` shows them in use.
    if status.version.starts_with("1.100.") {
        return Choice {
            node: current.unwrap_or(&route.exit_nodes[0]).to_string(),
            up: false,
            gave_up: false,
            reason: Some(
                "tailscaled 1.100 can send a route's traffic out directly: update it".to_string(),
            ),
        };
    }
    let find = |name: &str| find_peer(status, name);
    for name in &route.exit_nodes {
        match find(name) {
            Some(peer) if peer.online && peer.exit_option => {
                online_since.entry(name.clone()).or_insert(now);
            }
            _ => {
                online_since.remove(name);
            }
        }
    }
    let hold = Duration::from_secs(route.switch_back_minutes * 60);
    // Under any of its names: a route may list one exit node twice.
    let same = |a: &str, b: &str| {
        a == b || matches!((find(a), find(b)), (Some(a), Some(b)) if std::ptr::eq(a, b))
    };
    let dead = |name: &str| {
        failed
            .iter()
            .any(|(other, at)| now.duration_since(*at) < hold && same(other, name))
    };
    let usable =
        |name: &String| find(name).is_some_and(|p| p.online && p.exit_option) && !dead(name);

    let node = match (by_hand, route.on_down) {
        (Some(node), _) => node.to_string(),
        (None, OnDown::FailClosed) => route.exit_nodes[0].clone(),
        (None, OnDown::FailOver) => {
            let current_index = current.and_then(|c| route.exit_nodes.iter().position(|n| n == c));
            match current_index {
                // In use and usable: stay, unless an earlier one has been back long enough.
                Some(index) if usable(&route.exit_nodes[index]) => route.exit_nodes[..index]
                    .iter()
                    .find(|n| {
                        usable(n)
                            && online_since
                                .get(*n)
                                .is_some_and(|since| now.duration_since(*since) >= hold)
                    })
                    .unwrap_or(&route.exit_nodes[index])
                    .clone(),
                // Nothing in use, or it is down: the first usable one, else keep (fail closed).
                _ => route
                    .exit_nodes
                    .iter()
                    .find(|n| usable(n))
                    .or(current_index.map(|i| &route.exit_nodes[i]))
                    .unwrap_or(&route.exit_nodes[0])
                    .clone(),
            }
        }
    };
    let reason = match find(&node) {
        None if ambiguous(status, &node) => Some(format!(
            "exit node `{node}` names more than one peer; name it by its MagicDNS name or address"
        )),
        None => Some(format!(
            "exit node `{node}` is not a peer of the route's node"
        )),
        Some(peer) if !peer.exit_option => Some(format!(
            "`{node}` does not offer itself as an exit node, or its key has expired"
        )),
        Some(peer) if !peer.online => Some(format!("exit node `{node}` is offline")),
        Some(_) if dead(&node) => Some(no_traffic(&node)),
        Some(peer) if !peer.in_use => Some(format!("exit node `{node}` is not in use yet")),
        Some(_) => None,
    };
    Choice {
        up: reason.is_none(),
        gave_up: dead(&node)
            && find(&node).is_some_and(|peer| peer.online && peer.exit_option && peer.in_use),
        node,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn status(peers: &[(&str, bool, bool)]) -> Status {
        Status {
            backend_state: "Running".into(),
            version: String::new(),
            hostname: String::new(),
            needs_logs: false,
            peers: peers
                .iter()
                .map(|(name, online, in_use)| Peer {
                    host_name: name.to_string(),
                    dns_name: format!("{name}.example.ts.net."),
                    addresses: vec![],
                    online: *online,
                    exit_option: true,
                    in_use: *in_use,
                })
                .collect(),
        }
    }

    fn route(nodes: &[&str], on_down: OnDown) -> RouteConfig {
        RouteConfig {
            exit_nodes: nodes.iter().map(|n| n.to_string()).collect(),
            on_down,
            socks5_port: 1055,
            ..RouteConfig::default()
        }
    }

    #[test]
    fn status_json_is_read() {
        let parsed = parse_status(&json!({
            "BackendState": "Running",
            "Peer": {"nodekey:1": {"HostName": "home", "DNSName": "home.example.ts.net.",
                "TailscaleIPs": ["100.64.0.5"], "Online": true, "ExitNodeOption": true, "ExitNode": true}}
        }));
        assert_eq!(parsed.backend_state, "Running");
        let peer = &parsed.peers[0];
        assert!(peer.is("home") && peer.is("home.example.ts.net") && peer.is("100.64.0.5"));
        assert!(peer.in_use && peer.exit_option);
    }

    #[test]
    fn a_tailscaled_that_may_dial_directly_is_not_used() {
        let choice = |version: &str| {
            let running = Status {
                version: version.into(),
                ..status(&[("home", true, true)])
            };
            choose(
                &route(&["home"], OnDown::FailClosed),
                &running,
                Some("home"),
                &mut OnlineSince::new(),
                Instant::now(),
                None,
                &Failed::new(),
            )
        };
        let refused = choice("1.100.0-t0123456789-g0123456789");
        assert!(!refused.up && refused.reason.unwrap().contains("update"));
        for version in ["1.98.10-t0123456789", "1.102.0", "1.10.0", ""] {
            assert!(choice(version).up, "{version}");
        }
    }

    #[test]
    fn an_exit_node_that_is_cleared_changed_or_gone_is_not_in_use() {
        assert!(uses(
            &status(&[("hub", true, false), ("home", true, true)]),
            "home"
        ));
        for peers in [
            &[("home", true, false)][..],
            &[("home", true, false), ("hub", true, true)],
            &[("hub", true, false)],
            &[],
        ] {
            assert!(!uses(&status(peers), "home"), "{peers:?}");
        }
    }

    #[test]
    fn an_exit_node_whose_key_expired_is_not_used() {
        let expired = parse_status(&json!({
            "BackendState": "Running",
            "Peer": {"nodekey:1": {"HostName": "home", "Online": true, "ExitNodeOption": true,
                "ExitNode": true, "Expired": true}}
        }));
        let choice = choose(
            &route(&["home"], OnDown::FailClosed),
            &expired,
            Some("home"),
            &mut OnlineSince::new(),
            Instant::now(),
            None,
            &Failed::new(),
        );
        assert!(!choice.up);
        assert!(choice.reason.unwrap().contains("key has expired"));
    }

    #[test]
    fn a_name_two_peers_answer_to_names_none() {
        let r = route(&["home"], OnDown::FailClosed);
        let mut twice = status(&[("home", true, true)]);
        // Another machine whose OS host name is also `home`, under another MagicDNS name.
        twice.peers.push(Peer {
            dns_name: "home-1.example.ts.net.".into(),
            ..twice.peers[0].clone()
        });
        assert!(find_peer(&twice, "home").is_none());
        assert!(find_peer(&twice, "home-1.example.ts.net").is_some());
        let choice = choose(
            &r,
            &twice,
            Some("home"),
            &mut OnlineSince::new(),
            Instant::now(),
            None,
            &Failed::new(),
        );
        assert!(!choice.up);
        assert!(choice.reason.unwrap().contains("more than one peer"));
    }

    #[test]
    fn fail_closed_never_leaves_the_first_node() {
        let r = route(&["home", "hub"], OnDown::FailClosed);
        let mut since = OnlineSince::new();
        let down = status(&[("home", false, true), ("hub", true, false)]);
        let choice = choose(
            &r,
            &down,
            Some("home"),
            &mut since,
            Instant::now(),
            None,
            &Failed::new(),
        );
        assert_eq!(choice.node, "home");
        assert!(!choice.up);
        assert_eq!(
            choice.reason.as_deref(),
            Some("exit node `home` is offline")
        );
    }

    #[test]
    fn fail_over_moves_on_and_comes_back_after_the_hold() {
        let r = route(&["home", "hub"], OnDown::FailOver);
        let mut since = OnlineSince::new();
        let t0 = Instant::now();
        let home_down = status(&[("home", false, true), ("hub", true, false)]);
        let choice = choose(
            &r,
            &home_down,
            Some("home"),
            &mut since,
            t0,
            None,
            &Failed::new(),
        );
        assert_eq!(choice.node, "hub");

        // home is back, but not for long enough yet.
        let home_back = status(&[("home", true, false), ("hub", true, true)]);
        let choice = choose(
            &r,
            &home_back,
            Some("hub"),
            &mut since,
            t0 + Duration::from_secs(60),
            None,
            &Failed::new(),
        );
        assert_eq!(choice.node, "hub");
        assert!(choice.up);

        let later = t0 + Duration::from_secs(60 + 10 * 60);
        let choice = choose(
            &r,
            &home_back,
            Some("hub"),
            &mut since,
            later,
            None,
            &Failed::new(),
        );
        assert_eq!(choice.node, "home");
        assert!(!choice.up, "not in use until the switch is applied");
    }

    #[test]
    fn a_time_without_status_starts_the_hold_again() {
        let r = route(&["home", "hub"], OnDown::FailOver);
        let mut since = OnlineSince::new();
        let t0 = Instant::now();
        let on_hub = status(&[("home", true, false), ("hub", true, true)]);
        let mut pass = |status: &Status, at: u64| {
            let now = t0 + Duration::from_secs(at * 60);
            choose(
                &r,
                status,
                Some("hub"),
                &mut since,
                now,
                None,
                &Failed::new(),
            )
            .node
        };
        assert_eq!(pass(&on_hub, 0), "hub");
        // The daemon does not answer for a while; home may have been away.
        let silent = Status {
            backend_state: String::new(),
            ..on_hub.clone()
        };
        pass(&silent, 5);
        assert_eq!(pass(&on_hub, 11), "hub", "not on what was seen before");
        assert_eq!(pass(&on_hub, 21), "home");
    }

    #[test]
    fn with_every_node_down_fail_over_holds_its_node() {
        let r = route(&["home", "hub"], OnDown::FailOver);
        let mut since = OnlineSince::new();
        let all_down = status(&[("home", false, false), ("hub", false, true)]);
        let choice = choose(
            &r,
            &all_down,
            Some("hub"),
            &mut since,
            Instant::now(),
            None,
            &Failed::new(),
        );
        assert_eq!(choice.node, "hub");
        assert!(!choice.up);
    }

    #[test]
    fn a_probe_failure_takes_a_node_out_until_the_hold_passes() {
        let r = route(&["home", "hub"], OnDown::FailOver);
        let mut since = OnlineSince::new();
        let t0 = Instant::now();
        let both = status(&[("home", true, true), ("hub", true, false)]);
        let mut failed = Failed::new();
        failed.insert("home".into(), t0);
        let choice = choose(&r, &both, Some("home"), &mut since, t0, None, &failed);
        assert_eq!(choice.node, "hub");
        let later = t0 + Duration::from_secs(10 * 60 + 1);
        let choice = choose(&r, &both, Some("hub"), &mut since, later, None, &failed);
        assert_eq!(choice.node, "home", "back once the hold has passed");

        // Its other name is the same exit node.
        let twice = route(&["home", "home.example.ts.net", "hub"], OnDown::FailOver);
        let choice = choose(&twice, &both, Some("home"), &mut since, t0, None, &failed);
        assert_eq!(choice.node, "hub");

        let closed = route(&["home"], OnDown::FailClosed);
        let choice = choose(&closed, &both, Some("home"), &mut since, t0, None, &failed);
        assert!(!choice.up);
        assert!(choice.reason.unwrap().contains("passes no traffic"));
    }

    #[test]
    fn a_node_chosen_by_hand_wins_until_released() {
        let r = route(&["home", "hub"], OnDown::FailOver);
        let mut since = OnlineSince::new();
        let both = status(&[("home", true, true), ("hub", true, false)]);
        let choice = choose(
            &r,
            &both,
            Some("home"),
            &mut since,
            Instant::now(),
            Some("hub"),
            &Failed::new(),
        );
        assert_eq!(choice.node, "hub");
        assert!(!choice.up, "not in use until applied");
    }

    #[test]
    fn a_node_that_is_not_signed_in_is_down() {
        let r = route(&["home"], OnDown::FailClosed);
        let mut since = OnlineSince::new();
        let st = Status {
            backend_state: "NeedsLogin".into(),
            ..Status::default()
        };
        let choice = choose(
            &r,
            &st,
            None,
            &mut since,
            Instant::now(),
            None,
            &Failed::new(),
        );
        assert!(!choice.up);
        assert!(choice.reason.unwrap().contains("not signed in"));
    }
}
