//! Record of what the guest tries to reach, and the policy for it.
//!
//! With an [`Observer`], the stack appends one JSON line per DNS query, TCP
//! connection and UDP flow of the guest to an events file, and reads a policy
//! file before each one. The two files are the only channel to the process
//! that tests the guest: it writes the policy, and it reads the events.
//!
//! The policy file is plain text, one directive per line:
//!
//! ```text
//! observe
//! host-port 49134
//! forward feed.mock 8080 49340
//! ```
//!
//! `allow` (the default, and the behaviour with no file) lets everything
//! through and records it. `observe` refuses every connection, records it, and
//! answers every DNS query with an address that no real host has. A
//! `host-port` line keeps one port of the host open in `observe` mode, such as
//! the port of the engine. A `forward` line sends the TCP connections to one
//! name (or address) and port to a port of the host, where the tester answers
//! in place of that destination.

use std::collections::HashMap;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// The range that names get in [`Mode::Observe`]: 198.18.0.0/15, reserved for
/// benchmarks (RFC 2544), so no real host has an address in it.
const SYNTHETIC_BASE: u32 = 0xC612_0000;
const SYNTHETIC_SIZE: u32 = 1 << 17;

/// A UDP flow sends many datagrams. One event per destination in this window.
const UDP_EVENT_WINDOW_MS: u64 = 1000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Allow,
    Observe,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Allow => "allow",
            Mode::Observe => "observe",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Policy {
    pub mode: Mode,
    /// Ports of the host that stay open in [`Mode::Observe`].
    pub host_ports: Vec<u16>,
    /// (name or address, port, port of the host): in [`Mode::Observe`], a TCP
    /// connection to the first two goes to that port of the host.
    pub forwards: Vec<(String, u16, u16)>,
}

impl Policy {
    pub const ALLOW: Policy = Policy {
        mode: Mode::Allow,
        host_ports: Vec::new(),
        forwards: Vec::new(),
    };

    pub fn parse(text: &str) -> Self {
        let mut policy = Self::ALLOW;
        for line in text.lines() {
            let mut words = line.split_whitespace();
            match (words.next(), words.next()) {
                (Some("observe"), _) => policy.mode = Mode::Observe,
                (Some("allow"), _) => policy.mode = Mode::Allow,
                (Some("host-port"), Some(port)) => {
                    if let Ok(port) = port.parse() {
                        policy.host_ports.push(port);
                    }
                }
                (Some("forward"), Some(name)) => {
                    let port = words.next().and_then(|w| w.parse().ok());
                    let host_port = words.next().and_then(|w| w.parse().ok());
                    if let (Some(port), Some(host_port)) = (port, host_port) {
                        let name = name.trim_end_matches('.').to_ascii_lowercase();
                        policy.forwards.push((name, port, host_port));
                    }
                }
                _ => {}
            }
        }
        policy
    }

    /// Whether the stack accepts a new flow to `dst`.
    pub fn admits(&self, dst: SocketAddr, gateway: Ipv4Addr) -> bool {
        match self.mode {
            Mode::Allow => true,
            Mode::Observe => is_host(dst, gateway) && self.host_ports.contains(&dst.port()),
        }
    }
}

fn is_host(dst: SocketAddr, gateway: Ipv4Addr) -> bool {
    dst.ip() == IpAddr::V4(gateway)
}

#[derive(Default)]
struct Names {
    /// The name the guest asked for, per address it got.
    by_addr: HashMap<Ipv4Addr, String>,
    synthetic: HashMap<String, Ipv4Addr>,
    udp_seen: HashMap<SocketAddr, u64>,
}

pub struct Observer {
    events: Mutex<std::fs::File>,
    policy_file: Option<PathBuf>,
    names: Mutex<Names>,
}

impl Observer {
    pub fn create(events_file: &Path, policy_file: Option<&Path>) -> std::io::Result<Self> {
        let events = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(events_file)?;
        Ok(Self {
            events: Mutex::new(events),
            policy_file: policy_file.map(Path::to_path_buf),
            names: Mutex::default(),
        })
    }

    /// The policy now. The file is read each time, so the tester can change
    /// it while the guest runs.
    pub fn policy(&self) -> Policy {
        self.policy_file
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map_or(Policy::ALLOW, |text| Policy::parse(&text))
    }

    /// The address a name gets in [`Mode::Observe`]. A name keeps its address,
    /// so a later connection to the address gives back the name.
    pub fn synthetic_addr(&self, name: &str) -> Ipv4Addr {
        let mut names = self.names.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(addr) = names.synthetic.get(name) {
            return *addr;
        }
        let index = (names.synthetic.len() as u32 % (SYNTHETIC_SIZE - 2)) + 1;
        let addr = Ipv4Addr::from(SYNTHETIC_BASE + index);
        names.synthetic.insert(name.to_string(), addr);
        names.by_addr.insert(addr, name.to_string());
        addr
    }

    pub fn record_dns(&self, name: &str, record_type: &str, answers: &[Ipv4Addr], mode: Mode) {
        {
            let mut names = self.names.lock().unwrap_or_else(|e| e.into_inner());
            for addr in answers {
                names.by_addr.insert(*addr, name.to_string());
            }
        }
        let answers: Vec<String> = answers.iter().map(|a| format!("\"{a}\"")).collect();
        self.write(&format!(
            "\"kind\":\"dns\",\"name\":{},\"type\":{},\"answers\":[{}],\"mode\":\"{}\"",
            json_string(name),
            json_string(record_type),
            answers.join(","),
            mode.as_str(),
        ));
    }

    /// Decide a new TCP connection of the guest, and record it.
    pub fn admit_tcp(&self, dst: SocketAddr, gateway: Ipv4Addr) -> bool {
        self.admit("tcp", dst, gateway)
    }

    /// Decide a UDP datagram of the guest, and record its flow.
    pub fn admit_udp(&self, dst: SocketAddr, gateway: Ipv4Addr) -> bool {
        let policy = self.policy();
        let admitted = policy.admits(dst, gateway);
        let now = now_ms();
        let first_in_window = {
            let mut names = self.names.lock().unwrap_or_else(|e| e.into_inner());
            let last = names.udp_seen.insert(dst, now);
            last.is_none_or(|last| now.saturating_sub(last) >= UDP_EVENT_WINDOW_MS)
        };
        if first_in_window {
            let action = if admitted { "allowed" } else { "refused" };
            self.record_flow("udp", dst, gateway, action, policy.mode);
        }
        admitted
    }

    fn admit(&self, kind: &str, dst: SocketAddr, gateway: Ipv4Addr) -> bool {
        let policy = self.policy();
        let forwarded = kind == "tcp" && self.forward_in(&policy, dst).is_some();
        let admitted = forwarded || policy.admits(dst, gateway);
        let action = match (forwarded, admitted) {
            (true, _) => "forwarded",
            (false, true) => "allowed",
            (false, false) => "refused",
        };
        self.record_flow(kind, dst, gateway, action, policy.mode);
        admitted
    }

    /// The port of the host that a TCP connection to `dst` goes to, when a
    /// `forward` line of the policy names `dst`.
    pub fn forward_of(&self, dst: SocketAddr) -> Option<u16> {
        self.forward_in(&self.policy(), dst)
    }

    fn forward_in(&self, policy: &Policy, dst: SocketAddr) -> Option<u16> {
        if policy.mode != Mode::Observe || policy.forwards.is_empty() {
            return None;
        }
        let name = self.name_of(dst);
        let addr = dst.ip().to_string();
        policy
            .forwards
            .iter()
            .find(|(target, port, _)| {
                *port == dst.port() && (name.as_deref() == Some(target.as_str()) || *target == addr)
            })
            .map(|(_, _, host_port)| *host_port)
    }

    /// The name that the guest asked for, when `dst` is an address it got for it.
    fn name_of(&self, dst: SocketAddr) -> Option<String> {
        match dst.ip() {
            IpAddr::V4(addr) => {
                let names = self.names.lock().unwrap_or_else(|e| e.into_inner());
                names.by_addr.get(&addr).cloned()
            }
            IpAddr::V6(_) => None,
        }
    }

    fn record_flow(
        &self,
        kind: &str,
        dst: SocketAddr,
        gateway: Ipv4Addr,
        action: &str,
        mode: Mode,
    ) {
        let name = self.name_of(dst);
        self.write(&format!(
            "\"kind\":\"{kind}\",\"addr\":\"{}\",\"port\":{},\"name\":{},\"to\":\"{}\",\"action\":\"{}\",\"mode\":\"{}\"",
            dst.ip(),
            dst.port(),
            name.as_deref().map_or("null".to_string(), json_string),
            if is_host(dst, gateway) { "host" } else { "outside" },
            action,
            mode.as_str(),
        ));
    }

    fn write(&self, fields: &str) {
        let line = format!("{{\"ts_ms\":{},{fields}}}\n", now_ms());
        let mut events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = events.write_all(line.as_bytes()) {
            tracing::warn!(error = %e, "cannot write a network event");
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GATEWAY: Ipv4Addr = Ipv4Addr::new(100, 96, 0, 1);

    fn observer(policy: &str) -> (Observer, PathBuf, tempdir::Dir) {
        let dir = tempdir::Dir::new();
        let events = dir.path.join("net-events.jsonl");
        let policy_file = dir.path.join("net-policy");
        std::fs::write(&policy_file, policy).unwrap();
        let observer = Observer::create(&events, Some(&policy_file)).unwrap();
        (observer, events, dir)
    }

    /// A folder that is removed when the test ends.
    mod tempdir {
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicU32, Ordering};

        static NEXT: AtomicU32 = AtomicU32::new(0);

        pub struct Dir {
            pub path: PathBuf,
        }

        impl Dir {
            pub fn new() -> Self {
                let path = std::env::temp_dir().join(format!(
                    "iii-net-observe-test-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                std::fs::create_dir_all(&path).unwrap();
                Self { path }
            }
        }

        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.path);
            }
        }
    }

    #[test]
    fn no_policy_file_allows_everything() {
        let dir = tempdir::Dir::new();
        let observer = Observer::create(&dir.path.join("events"), None).unwrap();
        assert_eq!(observer.policy(), Policy::ALLOW);
        assert!(observer.admit_tcp("93.184.216.34:443".parse().unwrap(), GATEWAY));
    }

    #[test]
    fn policy_file_gives_the_mode_and_the_open_host_ports() {
        let policy = Policy::parse("observe\nhost-port 49134\nhost-port x\n# a note\n");
        assert_eq!(policy.mode, Mode::Observe);
        assert_eq!(policy.host_ports, vec![49134]);
    }

    #[test]
    fn observe_refuses_outside_and_keeps_the_open_host_port() {
        let (observer, events, _dir) = observer("observe\nhost-port 49134\n");
        let engine = SocketAddr::new(GATEWAY.into(), 49134);
        let other_host_port = SocketAddr::new(GATEWAY.into(), 5432);
        let outside: SocketAddr = "93.184.216.34:443".parse().unwrap();

        assert!(observer.admit_tcp(engine, GATEWAY));
        assert!(!observer.admit_tcp(other_host_port, GATEWAY));
        assert!(!observer.admit_tcp(outside, GATEWAY));

        let lines: Vec<String> = std::fs::read_to_string(events)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("\"to\":\"host\",\"action\":\"allowed\""));
        assert!(lines[1].contains("\"port\":5432") && lines[1].contains("\"action\":\"refused\""));
        assert!(lines[2].contains("\"to\":\"outside\",\"action\":\"refused\""));
    }

    #[test]
    fn a_forward_line_sends_one_name_and_port_to_a_host_port() {
        let policy =
            "observe\nforward Feed.Mock. 8080 49340\nforward 10.1.2.3 5432 49341\nforward x\n";
        assert_eq!(
            Policy::parse(policy).forwards,
            vec![
                ("feed.mock".to_string(), 8080, 49340),
                ("10.1.2.3".to_string(), 5432, 49341)
            ]
        );
        let (observer, events, _dir) = observer(policy);
        let feed = observer.synthetic_addr("feed.mock");
        let other = observer.synthetic_addr("other.example");

        // The name and the port of the line: admitted, and it goes to the host port.
        assert!(observer.admit_tcp(SocketAddr::new(feed.into(), 8080), GATEWAY));
        assert_eq!(
            observer.forward_of(SocketAddr::new(feed.into(), 8080)),
            Some(49340)
        );
        // An address with no name, as the line has it.
        assert_eq!(
            observer.forward_of("10.1.2.3:5432".parse().unwrap()),
            Some(49341)
        );
        // Another port of the name, another name, and UDP: refused, as before.
        assert!(!observer.admit_tcp(SocketAddr::new(feed.into(), 443), GATEWAY));
        assert!(!observer.admit_tcp(SocketAddr::new(other.into(), 8080), GATEWAY));
        assert!(!observer.admit_udp(SocketAddr::new(feed.into(), 8080), GATEWAY));

        let text = std::fs::read_to_string(events).unwrap();
        let first = text.lines().next().unwrap();
        assert!(
            first.contains("\"name\":\"feed.mock\"") && first.contains("\"action\":\"forwarded\""),
            "{first}"
        );
        assert_eq!(text.matches("\"action\":\"refused\"").count(), 3, "{text}");
    }

    #[test]
    fn a_forward_line_does_nothing_in_allow_mode() {
        let (observer, _events, _dir) = observer("allow\nforward feed.mock 8080 49340\n");
        let feed = observer.synthetic_addr("feed.mock");
        assert_eq!(
            observer.forward_of(SocketAddr::new(feed.into(), 8080)),
            None
        );
    }

    #[test]
    fn a_name_keeps_its_synthetic_address_and_the_connection_gets_the_name() {
        let (observer, events, _dir) = observer("observe\n");
        let first = observer.synthetic_addr("api.shipfast.example");
        let second = observer.synthetic_addr("pg.orders.internal");
        assert_ne!(first, second);
        assert_eq!(observer.synthetic_addr("api.shipfast.example"), first);
        assert_eq!(first.octets()[0], 198);

        observer.admit_tcp(SocketAddr::new(first.into(), 443), GATEWAY);
        let text = std::fs::read_to_string(events).unwrap();
        assert!(text.contains("\"name\":\"api.shipfast.example\""), "{text}");
    }

    #[test]
    fn a_resolved_address_gets_the_name_in_allow_mode() {
        let (observer, events, _dir) = observer("allow\n");
        let addr = Ipv4Addr::new(93, 184, 216, 34);
        observer.record_dns("example.com", "A", &[addr], Mode::Allow);
        observer.admit_tcp(SocketAddr::new(addr.into(), 443), GATEWAY);
        let text = std::fs::read_to_string(events).unwrap();
        assert!(
            text.contains("\"kind\":\"dns\",\"name\":\"example.com\""),
            "{text}"
        );
        assert!(
            text.contains("\"name\":\"example.com\",\"to\":\"outside\",\"action\":\"allowed\""),
            "{text}"
        );
    }

    #[test]
    fn udp_gives_one_event_per_destination_in_the_window() {
        let (observer, events, _dir) = observer("observe\n");
        let dst: SocketAddr = "8.8.8.8:443".parse().unwrap();
        assert!(!observer.admit_udp(dst, GATEWAY));
        assert!(!observer.admit_udp(dst, GATEWAY));
        assert_eq!(std::fs::read_to_string(events).unwrap().lines().count(), 1);
    }

    #[test]
    fn json_string_escapes_quotes_and_control_characters() {
        assert_eq!(json_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\u000a\"");
    }
}
