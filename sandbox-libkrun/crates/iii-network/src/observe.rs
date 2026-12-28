//! The network policy of a sandbox, and the record of what its guest tries to
//! reach: the stack side of `sandbox::network::set` and
//! `sandbox::network::events` (sandbox contract 1.5).
//!
//! The daemon and the VM process share three files beside the sandbox's shell
//! socket. The daemon writes the policy file, one JSON object, by rename; the
//! stack reads it before each DNS query, new TCP connection and UDP flow. The
//! stack makes it at boot with `null`, no policy: it lets everything through and
//! records nothing. With a policy, the stack appends one JSON line per event to
//! the events file, up to [`MAX_EVENTS`] lines. An event it does not keep, past
//! that or for a fault, is only counted, in the dropped file.
//!
//! The stack holds a lock on the events file while its record is whole. The
//! daemon takes no policy and gives no events without that lock
//! ([`is_recording`]). The policy itself binds with or without a record, and a
//! policy file that is not there refuses.

use std::collections::HashMap;
use std::fs::{File, TryLockError};
use std::io::{ErrorKind, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Events the events file keeps per sandbox (about 200 bytes each).
pub const MAX_EVENTS: u64 = 50_000;

/// The range that names get in [`Mode::Observe`]: 198.18.0.0/15, reserved for
/// benchmarks (RFC 2544), so no real host has an address in it.
const SYNTHETIC_BASE: u32 = 0xC612_0000;
const SYNTHETIC_SIZE: u32 = 1 << 17;

/// Addresses whose name the stack remembers. Past it the table starts again,
/// and a flow to a forgotten address has no `name`.
const MAX_NAMES: usize = 65_536;

/// A UDP flow sends many datagrams. One event per destination in this window.
const UDP_EVENT_WINDOW_MS: u64 = 1000;
const MAX_UDP_SEEN: usize = 4096;

/// The policy file before the first `sandbox::network::set`.
const NO_POLICY: &str = "null";

/// Width of the count in the dropped file, so a reader never sees half of it.
const DROPPED_WIDTH: usize = 20;

/// The file beside `events_file` that counts the events the stack did not keep.
pub fn dropped_path(events_file: &Path) -> PathBuf {
    events_file.with_extension("dropped")
}

/// The count in the dropped file, which is there while the stack records.
pub fn read_dropped(events_file: &Path) -> std::io::Result<u64> {
    std::fs::read_to_string(dropped_path(events_file))?
        .trim()
        .parse()
        .map_err(|e| std::io::Error::new(ErrorKind::InvalidData, e))
}

/// Whether a stack records into `events_file` now, with every lost event
/// counted. The lock ends with the process that holds it.
pub fn is_recording(events_file: &Path) -> bool {
    File::open(events_file)
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Allow,
    Observe,
}

/// A TCP destination that goes to a port on the host's loopback.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Forward {
    /// A host name the guest resolves, or an IPv4 address.
    pub name: String,
    pub port: u16,
    pub to_port: u16,
}

/// The policy file: the contract's `NetworkPolicy`.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Policy {
    pub mode: Mode,
    /// Ports of the host that stay open in [`Mode::Observe`].
    #[serde(default)]
    pub open_ports: Vec<u16>,
    #[serde(default)]
    pub forwards: Vec<Forward>,
}

impl Policy {
    /// What a policy file that does not parse gives: refuse and record.
    const REFUSE: Policy = Policy {
        mode: Mode::Observe,
        open_ports: Vec::new(),
        forwards: Vec::new(),
    };

    /// Whether the stack accepts a new flow to `dst`, forwards aside.
    pub fn admits(&self, dst: SocketAddr, gateway: Ipv4Addr) -> bool {
        match self.mode {
            Mode::Allow => true,
            Mode::Observe => is_host(dst, gateway) && self.open_ports.contains(&dst.port()),
        }
    }
}

/// A name as the stack compares it: lower case, no trailing dot.
pub fn normalize_name(name: &str) -> String {
    name.trim_end_matches('.').to_ascii_lowercase()
}

fn is_host(dst: SocketAddr, gateway: Ipv4Addr) -> bool {
    dst.ip() == IpAddr::V4(gateway)
}

/// One line of the events file: the contract's `NetworkEvent`.
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Event<'a> {
    Dns {
        at_ms: u64,
        name: &'a str,
        record_type: &'a str,
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        answers: &'a [IpAddr],
        mode: Mode,
    },
    Tcp(Flow),
    Udp(Flow),
}

#[derive(Serialize)]
struct Flow {
    at_ms: u64,
    address: IpAddr,
    port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    to: &'static str,
    action: &'static str,
    mode: Mode,
}

/// What the stack does with a new TCP connection. The proxy dials what the
/// SYN was admitted for, so a later policy never reroutes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TcpRoute {
    Refuse,
    /// To the destination; the gateway address is the host's loopback.
    Direct,
    /// To this port on the host's loopback.
    Forward(u16),
}

impl TcpRoute {
    /// The host port dialed in place of the destination, for a forward.
    pub fn forward(self) -> Option<u16> {
        match self {
            TcpRoute::Forward(port) => Some(port),
            TcpRoute::Direct | TcpRoute::Refuse => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Tcp,
    Udp,
}

#[derive(Default)]
struct Names {
    /// The name the guest asked for, per address it got.
    by_addr: HashMap<IpAddr, String>,
    synthetic: HashMap<String, Ipv4Addr>,
    next_synthetic: u32,
    udp_seen: HashMap<SocketAddr, u64>,
    /// When the full table was last swept: at most once per window.
    udp_swept_at: u64,
}

struct EventLog {
    file: File,
    written: u64,
    dropped: u64,
    dropped_file: File,
    /// `file` is locked: the dropped file holds `dropped`.
    locked: bool,
}

pub struct Observer {
    /// `None` until the files open. The daemon takes no policy before that,
    /// so no event is missed.
    log: Mutex<Option<EventLog>>,
    events_file: PathBuf,
    policy_file: PathBuf,
    /// The policy file was there once. It is not made again: it was removed.
    policy_made: OnceLock<()>,
    names: Mutex<Names>,
}

impl Observer {
    /// An observer that enforces the policy even when it cannot record yet:
    /// see [`Self::keep_recording`].
    pub fn new(events_file: &Path, policy_file: &Path) -> Self {
        let observer = Self {
            log: Mutex::default(),
            events_file: events_file.to_path_buf(),
            policy_file: policy_file.to_path_buf(),
            policy_made: OnceLock::new(),
            names: Mutex::default(),
        };
        match observer.open_files() {
            Ok(log) => *observer.log() = Some(log),
            Err(e) => tracing::warn!(path = %events_file.display(), error = %e,
                "cannot record network events; the sandbox takes no network policy until it can"),
        }
        observer
    }

    /// The policy file first: the daemon takes no policy before the log is
    /// open, so this never replaces one.
    fn open_files(&self) -> std::io::Result<EventLog> {
        if self.policy_made.get().is_none() {
            make_policy_file(&self.policy_file)?;
            let _ = self.policy_made.set(());
        }
        EventLog::open(&self.events_file)
    }

    /// Tries again what failed: to open the files, or to save the count of
    /// dropped events. The poll loop calls it each second.
    pub fn keep_recording(&self) {
        let mut log = self.log();
        let result = match log.as_mut() {
            None => self.open_files().map(|opened| *log = Some(opened)),
            Some(log) if !log.locked => log.save_dropped(),
            Some(_) => Ok(()),
        };
        if let Err(e) = result {
            tracing::debug!(error = %e, "still cannot record network events");
        }
    }

    /// The policy now, or `None` before the first `sandbox::network::set`.
    /// The file is read each time: the daemon replaces it while the guest runs.
    pub fn policy(&self) -> Option<Policy> {
        let bytes = match std::fs::read(&self.policy_file) {
            Ok(bytes) => bytes,
            Err(e) => {
                tracing::warn!(error = %e, "cannot read the network policy; refusing");
                return Some(Policy::REFUSE);
            }
        };
        serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            tracing::warn!(error = %e, "the network policy does not parse; refusing");
            Some(Policy::REFUSE)
        })
    }

    /// The address a name gets in [`Mode::Observe`]. A name keeps its address,
    /// so a later connection to the address gives back the name.
    pub fn synthetic_addr(&self, name: &str) -> Ipv4Addr {
        let mut names = self.names.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(addr) = names.synthetic.get(name) {
            return *addr;
        }
        let index = names.next_synthetic % (SYNTHETIC_SIZE - 2) + 1;
        names.next_synthetic = names.next_synthetic.wrapping_add(1);
        let addr = Ipv4Addr::from(SYNTHETIC_BASE + index);
        // The range is used up: the address goes to the new name.
        if let Some(old) = names.by_addr.get(&IpAddr::V4(addr)).cloned() {
            names.synthetic.remove(&old);
        }
        names.synthetic.insert(name.to_string(), addr);
        remember(&mut names, IpAddr::V4(addr), name);
        addr
    }

    pub fn record_dns(&self, name: &str, record_type: &str, answers: &[IpAddr], mode: Mode) {
        {
            let mut names = self.names.lock().unwrap_or_else(|e| e.into_inner());
            for addr in answers {
                remember(&mut names, *addr, name);
            }
        }
        self.write(&Event::Dns {
            at_ms: now_ms(),
            name,
            record_type,
            answers,
            mode,
        });
    }

    /// The route the policy gives a new TCP connection to `dst`, and its mode;
    /// `None` before the first policy. Records nothing.
    pub fn tcp_route(&self, dst: SocketAddr, gateway: Ipv4Addr) -> Option<(TcpRoute, Mode)> {
        let policy = self.policy()?;
        let route = match self.forward_in(&policy, dst) {
            Some(port) => TcpRoute::Forward(port),
            None if policy.admits(dst, gateway) => TcpRoute::Direct,
            None => TcpRoute::Refuse,
        };
        Some((route, policy.mode))
    }

    /// Record a new TCP connection of the guest with the route it got.
    pub fn record_tcp(&self, dst: SocketAddr, gateway: Ipv4Addr, route: TcpRoute, mode: Mode) {
        let action = match route {
            TcpRoute::Forward(_) => "forwarded",
            TcpRoute::Direct => "allowed",
            TcpRoute::Refuse => "refused",
        };
        self.record_flow(Kind::Tcp, dst, gateway, action, mode);
    }

    /// Decide a new TCP connection of the guest, and record it.
    pub fn route_tcp(&self, dst: SocketAddr, gateway: Ipv4Addr) -> TcpRoute {
        let Some((route, mode)) = self.tcp_route(dst, gateway) else {
            return TcpRoute::Direct;
        };
        self.record_tcp(dst, gateway, route, mode);
        route
    }

    /// [`Self::route_tcp`], as admitted or not.
    pub fn admit_tcp(&self, dst: SocketAddr, gateway: Ipv4Addr) -> bool {
        self.route_tcp(dst, gateway) != TcpRoute::Refuse
    }

    /// Decide a UDP datagram of the guest, and record its flow.
    pub fn admit_udp(&self, dst: SocketAddr, gateway: Ipv4Addr) -> bool {
        let Some(policy) = self.policy() else {
            return true;
        };
        let admitted = policy.admits(dst, gateway);
        let now = now_ms();
        // The window runs from the last recorded event, so a steady flow gets
        // one event per window, and a refusal after a new policy shows.
        let first_in_window = {
            let mut names = self.names.lock().unwrap_or_else(|e| e.into_inner());
            let due = names
                .udp_seen
                .get(&dst)
                .is_none_or(|last| now.saturating_sub(*last) >= UDP_EVENT_WINDOW_MS);
            if due {
                if names.udp_seen.len() >= MAX_UDP_SEEN
                    && now.saturating_sub(names.udp_swept_at) >= UDP_EVENT_WINDOW_MS
                {
                    names
                        .udp_seen
                        .retain(|_, last| now.saturating_sub(*last) < UDP_EVENT_WINDOW_MS);
                    names.udp_swept_at = now;
                }
                // Full of flows in their window: this one is recorded but not
                // remembered. No flow loses its first event, and none in the
                // table gets a second.
                if names.udp_seen.len() < MAX_UDP_SEEN || names.udp_seen.contains_key(&dst) {
                    names.udp_seen.insert(dst, now);
                }
            }
            due
        };
        if first_in_window {
            let action = if admitted { "allowed" } else { "refused" };
            self.record_flow(Kind::Udp, dst, gateway, action, policy.mode);
        }
        admitted
    }

    /// The port of the host that a TCP connection to `dst` goes to, when a
    /// forward of the policy names `dst`. The stack uses [`Self::route_tcp`].
    #[cfg(test)]
    fn forward_of(&self, dst: SocketAddr) -> Option<u16> {
        self.forward_in(&self.policy()?, dst)
    }

    fn forward_in(&self, policy: &Policy, dst: SocketAddr) -> Option<u16> {
        if policy.forwards.is_empty() {
            return None;
        }
        let name = self.name_of(dst);
        let addr = dst.ip().to_string();
        policy
            .forwards
            .iter()
            .find(|f| {
                let target = normalize_name(&f.name);
                f.port == dst.port() && (name.as_deref() == Some(target.as_str()) || target == addr)
            })
            .map(|f| f.to_port)
    }

    /// The name that the guest asked for, when `dst` is an address it got for it.
    fn name_of(&self, dst: SocketAddr) -> Option<String> {
        let names = self.names.lock().unwrap_or_else(|e| e.into_inner());
        names.by_addr.get(&dst.ip()).cloned()
    }

    fn record_flow(
        &self,
        kind: Kind,
        dst: SocketAddr,
        gateway: Ipv4Addr,
        action: &'static str,
        mode: Mode,
    ) {
        let flow = Flow {
            at_ms: now_ms(),
            address: dst.ip(),
            port: dst.port(),
            name: self.name_of(dst),
            to: if is_host(dst, gateway) {
                "host"
            } else {
                "outside"
            },
            action,
            mode,
        };
        self.write(&match kind {
            Kind::Tcp => Event::Tcp(flow),
            Kind::Udp => Event::Udp(flow),
        });
    }

    /// Counts an event that the stack could not record, once a policy is set.
    pub fn lose_event(&self) {
        if self.policy().is_some()
            && let Some(log) = self.log().as_mut()
        {
            log.drop_one();
        }
    }

    fn log(&self) -> MutexGuard<'_, Option<EventLog>> {
        self.log.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self, event: &Event<'_>) {
        let mut log = self.log();
        let Some(log) = log.as_mut() else {
            tracing::warn!("a network event is lost: the events file is not open");
            return;
        };
        if log.written >= MAX_EVENTS {
            log.drop_one();
            return;
        }
        let mut line = match serde_json::to_vec(event) {
            Ok(line) => line,
            Err(e) => {
                tracing::warn!(error = %e, "cannot encode a network event");
                log.drop_one();
                return;
            }
        };
        line.push(b'\n');
        // One write per line: with O_APPEND a reader sees whole lines, and at
        // most a part of the last one.
        match log.file.write_all(&line) {
            Ok(()) => log.written += 1,
            Err(e) => {
                tracing::warn!(error = %e, "cannot write a network event");
                log.drop_one();
            }
        }
    }
}

fn make_policy_file(policy_file: &Path) -> std::io::Result<()> {
    if !policy_file.try_exists()? {
        let tmp = policy_file.with_extension("json.tmp");
        std::fs::write(&tmp, NO_POLICY)?;
        std::fs::rename(&tmp, policy_file)?;
    }
    Ok(())
}

impl EventLog {
    fn open(events_file: &Path) -> std::io::Result<Self> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(events_file)?;
        // A file the daemon left from an earlier boot keeps its numbers.
        let written = std::fs::read(events_file)?
            .iter()
            .filter(|b| **b == b'\n')
            .count() as u64;
        let dropped = match read_dropped(events_file) {
            Ok(count) => count,
            // No count yet, or a try before this one could not write it.
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => 0,
            Err(e) => return Err(e),
        };
        let dropped_file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dropped_path(events_file))?;
        let mut log = Self {
            file,
            written,
            dropped,
            dropped_file,
            locked: false,
        };
        log.save_dropped()?;
        Ok(log)
    }

    /// Counts an event the log does not keep.
    fn drop_one(&mut self) {
        self.dropped += 1;
        if let Err(e) = self.save_dropped() {
            tracing::warn!(error = %e, "cannot count a dropped network event");
        }
    }

    /// Writes the count, and holds the lock only while the count is saved.
    /// The count is overwritten in place at a fixed width: a reader never
    /// sees an empty or a short file.
    fn save_dropped(&mut self) -> std::io::Result<()> {
        let count = dropped_count(self.dropped);
        if let Err(e) = self.dropped_file.write_all_at(&count, 0) {
            self.locked = false;
            self.file.unlock()?;
            return Err(e);
        }
        if !self.locked {
            self.file.try_lock()?;
            self.locked = true;
        }
        Ok(())
    }
}

fn dropped_count(count: u64) -> Vec<u8> {
    format!("{count:0DROPPED_WIDTH$}\n").into_bytes()
}

fn remember(names: &mut Names, addr: IpAddr, name: &str) {
    if names.by_addr.len() >= MAX_NAMES && !names.by_addr.contains_key(&addr) {
        names.by_addr.clear();
        names.synthetic.clear();
    }
    names.by_addr.insert(addr, name.to_string());
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A folder that is removed when the test ends.
#[cfg(test)]
pub(crate) mod tempdir {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const GATEWAY: Ipv4Addr = Ipv4Addr::new(100, 96, 0, 1);

    struct Sandbox {
        observer: Observer,
        events: PathBuf,
        policy: PathBuf,
        _dir: tempdir::Dir,
    }

    impl Sandbox {
        fn new() -> Self {
            let dir = tempdir::Dir::new();
            let events = dir.path.join("net-events.jsonl");
            let policy = dir.path.join("net-policy.json");
            let observer = Observer::new(&events, &policy);
            Self {
                observer,
                events,
                policy,
                _dir: dir,
            }
        }

        fn with_policy(policy: Value) -> Self {
            let sandbox = Self::new();
            sandbox.set(policy);
            sandbox
        }

        /// The process of the observer ends, and a new one starts.
        fn boot_again(&mut self) {
            self.observer.log.lock().unwrap().take();
            self.observer = Observer::new(&self.events, &self.policy);
        }

        fn log<T>(&self, f: impl FnOnce(&mut EventLog) -> T) -> T {
            f(self.observer.log.lock().unwrap().as_mut().unwrap())
        }

        fn set(&self, policy: Value) {
            std::fs::write(&self.policy, policy.to_string()).unwrap();
        }

        fn events(&self) -> Vec<Value> {
            std::fs::read_to_string(&self.events)
                .unwrap_or_default()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }
    }

    fn without(mut event: Value, key: &str) -> Value {
        event.as_object_mut().unwrap().remove(key);
        event
    }

    #[test]
    fn no_policy_allows_everything_and_records_nothing() {
        let sandbox = Sandbox::new();
        assert_eq!(sandbox.observer.policy(), None);
        let outside: SocketAddr = "93.184.216.34:443".parse().unwrap();
        assert!(sandbox.observer.admit_tcp(outside, GATEWAY));
        assert!(sandbox.observer.admit_udp(outside, GATEWAY));
        assert!(sandbox.events().is_empty());
    }

    #[test]
    fn the_policy_is_the_contract_object() {
        let sandbox = Sandbox::with_policy(json!({
            "mode": "observe",
            "open_ports": [49134],
            "forwards": [{"name": "feed.mock", "port": 8080, "to_port": 49340}]
        }));
        let policy = sandbox.observer.policy().unwrap();
        assert_eq!(policy.mode, Mode::Observe);
        assert_eq!(policy.open_ports, [49134]);
        assert_eq!(policy.forwards[0].to_port, 49340);
        sandbox.set(json!({"mode": "allow"}));
        assert_eq!(sandbox.observer.policy().unwrap().mode, Mode::Allow);
    }

    #[test]
    fn a_policy_that_does_not_parse_refuses() {
        let sandbox = Sandbox::new();
        std::fs::write(&sandbox.policy, "observe\nhost-port 49134\n").unwrap();
        let engine = SocketAddr::new(GATEWAY.into(), 49134);
        assert!(!sandbox.observer.admit_tcp(engine, GATEWAY));
        assert_eq!(sandbox.events()[0]["action"], "refused");
    }

    #[test]
    fn observe_refuses_outside_and_keeps_the_open_host_port() {
        let sandbox = Sandbox::with_policy(json!({"mode": "observe", "open_ports": [49134]}));
        let engine = SocketAddr::new(GATEWAY.into(), 49134);
        let other_host_port = SocketAddr::new(GATEWAY.into(), 5432);
        let outside: SocketAddr = "93.184.216.34:443".parse().unwrap();

        assert!(sandbox.observer.admit_tcp(engine, GATEWAY));
        assert!(!sandbox.observer.admit_tcp(other_host_port, GATEWAY));
        assert!(!sandbox.observer.admit_tcp(outside, GATEWAY));

        let events: Vec<Value> = sandbox
            .events()
            .into_iter()
            .map(|e| without(e, "at_ms"))
            .collect();
        assert_eq!(
            events,
            [
                json!({"kind": "tcp", "address": "100.96.0.1", "port": 49134, "to": "host", "action": "allowed", "mode": "observe"}),
                json!({"kind": "tcp", "address": "100.96.0.1", "port": 5432, "to": "host", "action": "refused", "mode": "observe"}),
                json!({"kind": "tcp", "address": "93.184.216.34", "port": 443, "to": "outside", "action": "refused", "mode": "observe"}),
            ]
        );
    }

    #[test]
    fn a_forward_sends_one_name_and_port_to_a_host_port() {
        let sandbox = Sandbox::with_policy(json!({
            "mode": "observe",
            "forwards": [
                {"name": "Feed.Mock.", "port": 8080, "to_port": 49340},
                {"name": "10.1.2.3", "port": 5432, "to_port": 49341}
            ]
        }));
        let observer = &sandbox.observer;
        let feed = observer.synthetic_addr("feed.mock");
        let other = observer.synthetic_addr("other.example");

        // The name and the port of the forward: admitted, and it goes to the host port.
        assert!(observer.admit_tcp(SocketAddr::new(feed.into(), 8080), GATEWAY));
        assert_eq!(
            observer.forward_of(SocketAddr::new(feed.into(), 8080)),
            Some(49340)
        );
        // An address with no name, as the forward has it.
        assert_eq!(
            observer.forward_of("10.1.2.3:5432".parse().unwrap()),
            Some(49341)
        );
        // Another port of the name, another name, and UDP: refused.
        assert!(!observer.admit_tcp(SocketAddr::new(feed.into(), 443), GATEWAY));
        assert!(!observer.admit_tcp(SocketAddr::new(other.into(), 8080), GATEWAY));
        assert!(!observer.admit_udp(SocketAddr::new(feed.into(), 8080), GATEWAY));

        let events = sandbox.events();
        assert_eq!(events[0]["name"], "feed.mock");
        assert_eq!(events[0]["action"], "forwarded");
        let refused = events.iter().filter(|e| e["action"] == "refused").count();
        assert_eq!(refused, 3);
        assert_eq!(events[3]["kind"], "udp");
    }

    #[test]
    fn a_forward_works_in_allow_mode() {
        let sandbox = Sandbox::with_policy(json!({
            "mode": "allow",
            "forwards": [{"name": "feed.mock", "port": 8080, "to_port": 49340}]
        }));
        let addr = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
        sandbox
            .observer
            .record_dns("feed.mock", "A", &[addr], Mode::Allow);
        let dst = SocketAddr::new(addr, 8080);
        assert!(sandbox.observer.admit_tcp(dst, GATEWAY));
        assert_eq!(sandbox.observer.forward_of(dst), Some(49340));
        assert_eq!(sandbox.events()[1]["action"], "forwarded");
    }

    #[test]
    fn a_name_keeps_its_synthetic_address_and_the_connection_gets_the_name() {
        let sandbox = Sandbox::with_policy(json!({"mode": "observe"}));
        let observer = &sandbox.observer;
        let first = observer.synthetic_addr("api.shipfast.example");
        let second = observer.synthetic_addr("pg.orders.internal");
        assert_ne!(first, second);
        assert_eq!(observer.synthetic_addr("api.shipfast.example"), first);
        assert_eq!(first.octets()[0], 198);

        observer.admit_tcp(SocketAddr::new(first.into(), 443), GATEWAY);
        assert_eq!(sandbox.events()[0]["name"], "api.shipfast.example");
    }

    #[test]
    fn a_dns_event_is_the_contract_object() {
        let sandbox = Sandbox::with_policy(json!({"mode": "allow"}));
        let answers = [
            IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
            "2606:2800:220:1::".parse().unwrap(),
        ];
        sandbox
            .observer
            .record_dns("example.com", "A", &answers, Mode::Allow);
        sandbox
            .observer
            .record_dns("nothing.example", "AAAA", &[], Mode::Observe);
        let events: Vec<Value> = sandbox
            .events()
            .into_iter()
            .map(|e| without(e, "at_ms"))
            .collect();
        assert_eq!(
            events,
            [
                json!({"kind": "dns", "name": "example.com", "record_type": "A", "answers": ["93.184.216.34", "2606:2800:220:1::"], "mode": "allow"}),
                json!({"kind": "dns", "name": "nothing.example", "record_type": "AAAA", "mode": "observe"}),
            ]
        );
    }

    #[test]
    fn udp_gives_one_event_per_destination_in_the_window() {
        let sandbox = Sandbox::with_policy(json!({"mode": "observe"}));
        let dst: SocketAddr = "8.8.8.8:443".parse().unwrap();
        assert!(!sandbox.observer.admit_udp(dst, GATEWAY));
        assert!(!sandbox.observer.admit_udp(dst, GATEWAY));
        assert_eq!(sandbox.events().len(), 1);
    }

    /// A datagram every 100ms does not push the window: the flow gets an event
    /// again once a window has passed since the last one.
    #[test]
    fn a_steady_udp_flow_gets_an_event_per_window() {
        let sandbox = Sandbox::with_policy(json!({"mode": "allow"}));
        let dst: SocketAddr = "8.8.8.8:443".parse().unwrap();
        sandbox.observer.admit_udp(dst, GATEWAY);
        {
            let mut names = sandbox.observer.names.lock().unwrap();
            let last = names.udp_seen.get_mut(&dst).unwrap();
            *last -= UDP_EVENT_WINDOW_MS - 100;
        }
        // 100ms before the window ends: no event, and the window stays.
        assert!(sandbox.observer.admit_udp(dst, GATEWAY));
        assert_eq!(sandbox.events().len(), 1);
        *sandbox
            .observer
            .names
            .lock()
            .unwrap()
            .udp_seen
            .get_mut(&dst)
            .unwrap() -= 100;
        sandbox.set(json!({"mode": "observe"}));
        assert!(!sandbox.observer.admit_udp(dst, GATEWAY));
        let events = sandbox.events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1]["action"], "refused");
    }

    #[test]
    fn the_udp_table_stays_bounded_when_every_flow_is_in_the_window() {
        let sandbox = Sandbox::with_policy(json!({"mode": "allow"}));
        for i in 0..(MAX_UDP_SEEN as u32 + 10) {
            let dst = SocketAddr::new(IpAddr::V4(Ipv4Addr::from(0x0A00_0000 + i)), 53_000);
            assert!(sandbox.observer.admit_udp(dst, GATEWAY));
        }
        assert_eq!(
            sandbox.observer.names.lock().unwrap().udp_seen.len(),
            MAX_UDP_SEEN
        );
        // Each destination got its first event; one in the table still gets
        // no second event in its window.
        assert_eq!(sandbox.events().len(), MAX_UDP_SEEN + 10);
        let first = SocketAddr::new(IpAddr::V4(Ipv4Addr::from(0x0A00_0000)), 53_000);
        assert!(sandbox.observer.admit_udp(first, GATEWAY));
        assert_eq!(sandbox.events().len(), MAX_UDP_SEEN + 10);
    }

    #[test]
    fn the_route_is_what_the_policy_says_at_the_syn() {
        let sandbox = Sandbox::new();
        let dst: SocketAddr = "10.1.2.3:5432".parse().unwrap();
        assert_eq!(sandbox.observer.route_tcp(dst, GATEWAY), TcpRoute::Direct);
        sandbox.set(json!({"mode": "observe", "forwards": [{"name": "10.1.2.3", "port": 5432, "to_port": 49341}]}));
        assert_eq!(
            sandbox.observer.route_tcp(dst, GATEWAY),
            TcpRoute::Forward(49341)
        );
        sandbox.set(json!({"mode": "observe"}));
        assert_eq!(sandbox.observer.route_tcp(dst, GATEWAY), TcpRoute::Refuse);
    }

    #[test]
    fn past_the_cap_events_are_counted_not_kept() {
        let sandbox = Sandbox::with_policy(json!({"mode": "observe"}));
        sandbox.log(|log| log.written = MAX_EVENTS - 1);
        let dst: SocketAddr = "93.184.216.34:443".parse().unwrap();
        for _ in 0..3 {
            sandbox.observer.admit_tcp(dst, GATEWAY);
        }
        assert_eq!(sandbox.events().len(), 1);
        assert_eq!(read_dropped(&sandbox.events).unwrap(), 2);
        let text = std::fs::read_to_string(dropped_path(&sandbox.events)).unwrap();
        assert_eq!(text.len(), DROPPED_WIDTH + 1);
    }

    #[test]
    fn the_dropped_file_is_made_at_boot() {
        let mut sandbox = Sandbox::new();
        let text = std::fs::read_to_string(dropped_path(&sandbox.events)).unwrap();
        assert_eq!(text, format!("{:0w$}\n", 0, w = DROPPED_WIDTH));
        sandbox.log(EventLog::drop_one);
        sandbox.boot_again();
        assert_eq!(sandbox.log(|log| log.dropped), 1);
        assert_eq!(read_dropped(&sandbox.events).unwrap(), 1);
    }

    #[test]
    fn a_log_that_cannot_open_is_tried_again() {
        let mut sandbox = Sandbox::new();
        let dropped = dropped_path(&sandbox.events);
        std::fs::remove_file(&dropped).unwrap();
        std::fs::create_dir(&dropped).unwrap();
        sandbox.boot_again();
        assert!(!is_recording(&sandbox.events));
        sandbox.observer.keep_recording();
        assert!(!is_recording(&sandbox.events));

        std::fs::remove_dir(&dropped).unwrap();
        sandbox.observer.keep_recording();
        assert!(is_recording(&sandbox.events));
    }

    /// The count of dropped events cannot be saved, so the file still says 0.
    #[test]
    fn a_lost_count_ends_the_recording_until_it_is_saved() {
        let sandbox = Sandbox::with_policy(json!({"mode": "observe"}));
        let dropped = dropped_path(&sandbox.events);
        let dst: SocketAddr = "93.184.216.34:443".parse().unwrap();
        assert!(is_recording(&sandbox.events));

        sandbox.log(|log| {
            log.written = MAX_EVENTS;
            log.dropped_file = File::open(&dropped).unwrap();
        });
        assert!(!sandbox.observer.admit_tcp(dst, GATEWAY));
        assert_eq!(read_dropped(&sandbox.events).unwrap(), 0);
        assert!(!is_recording(&sandbox.events));
        assert!(!sandbox.observer.admit_tcp(dst, GATEWAY));

        sandbox.log(|log| {
            log.dropped_file = std::fs::OpenOptions::new()
                .write(true)
                .open(&dropped)
                .unwrap();
        });
        sandbox.observer.keep_recording();
        assert!(is_recording(&sandbox.events));
        assert_eq!(read_dropped(&sandbox.events).unwrap(), 2);
    }

    /// Before the stack reads the policy a first time, too.
    #[test]
    fn a_policy_file_that_goes_away_refuses() {
        let sandbox = Sandbox::with_policy(json!({"mode": "allow"}));
        let dst: SocketAddr = "93.184.216.34:443".parse().unwrap();
        std::fs::remove_file(&sandbox.policy).unwrap();
        assert!(!sandbox.observer.admit_tcp(dst, GATEWAY));
    }

    /// The try that opens the log does not bring "no policy" back.
    #[test]
    fn a_policy_file_that_goes_away_refuses_when_the_log_is_not_open() {
        let dir = tempdir::Dir::new();
        let events = dir.path.join("net-events.jsonl");
        let policy = dir.path.join("net-policy.json");
        let dst: SocketAddr = "93.184.216.34:443".parse().unwrap();
        std::fs::create_dir(dropped_path(&events)).unwrap();
        let observer = Observer::new(&events, &policy);
        assert!(observer.admit_tcp(dst, GATEWAY));

        std::fs::remove_file(&policy).unwrap();
        assert!(!observer.admit_tcp(dst, GATEWAY));
        assert!(!observer.admit_udp(dst, GATEWAY));
        std::fs::remove_dir(dropped_path(&events)).unwrap();
        observer.keep_recording();
        assert!(is_recording(&events));
        assert!(!observer.admit_tcp(dst, GATEWAY));
    }

    #[test]
    fn a_policy_file_that_cannot_be_made_refuses_until_it_is() {
        let dir = tempdir::Dir::new();
        let policy = dir.path.join("net-policy.json");
        let fault = policy.with_extension("json.tmp");
        let dst: SocketAddr = "93.184.216.34:443".parse().unwrap();
        std::fs::create_dir(&fault).unwrap();
        let observer = Observer::new(&dir.path.join("net-events.jsonl"), &policy);
        assert!(!observer.admit_tcp(dst, GATEWAY));
        assert!(!observer.admit_udp(dst, GATEWAY));

        std::fs::remove_dir(&fault).unwrap();
        observer.keep_recording();
        assert!(observer.admit_tcp(dst, GATEWAY));
    }

    #[test]
    fn a_new_observer_goes_on_from_the_lines_in_the_file() {
        let mut sandbox = Sandbox::with_policy(json!({"mode": "observe"}));
        let dst: SocketAddr = "93.184.216.34:443".parse().unwrap();
        sandbox.observer.admit_tcp(dst, GATEWAY);
        sandbox.observer.admit_tcp(dst, GATEWAY);
        sandbox.boot_again();
        assert_eq!(sandbox.log(|log| log.written), 2);
    }

    #[test]
    fn the_names_table_stays_bounded() {
        let sandbox = Sandbox::with_policy(json!({"mode": "allow"}));
        for i in 0..(MAX_NAMES as u32 + 10) {
            let addr = IpAddr::V4(Ipv4Addr::from(0x0A00_0000 + i));
            remember(
                &mut sandbox.observer.names.lock().unwrap(),
                addr,
                "n.example",
            );
        }
        assert!(sandbox.observer.names.lock().unwrap().by_addr.len() <= MAX_NAMES);
    }
}
