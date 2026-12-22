//! `sandbox::network::set` and `sandbox::network::events` (sandbox contract 1.5).
//!
//! The VM or jail process of a sandbox with `network: true` creates its events file at boot; the
//! daemon writes the policy beside it and reads the events back (see `iii_network::observe`). Both
//! functions fail while that process does not record: the caller must not take an open network, or
//! a record with a hole, for a watched one.

use std::net::IpAddr;
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::sandbox_daemon::{
    errors::SandboxError,
    registry::{SandboxRegistry, SandboxState, net_events_path, net_policy_path},
};

// The types are copies of `iii-sandbox-contract`'s `network.rs`; `tests/wire_examples.rs`
// compares their schemas with the contract's.

/// What the network of a sandbox lets through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NetworkMode {
    /// Every connection goes through.
    #[default]
    Allow,
    /// Every connection is refused, except the ports of the host in `open_ports` and the
    /// `forwards`. No DNS query leaves the host: a query for an `A` record gets an address in
    /// 198.18.0.0/15, which no real host has, so the guest goes on to connect and the record names
    /// the host and the port it wanted; any other query gets an empty answer.
    Observe,
}

/// A TCP destination of the guest that goes to a port of the host instead, where a test answers
/// in place of the destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetworkForward {
    /// The host name the guest resolves, or an IPv4 address. Case and a trailing dot do not count.
    pub name: String,
    /// The port the guest connects to.
    pub port: u16,
    /// The port on the host's loopback that the connection goes to.
    pub to_port: u16,
}

/// The policy of a sandbox's network. It replaces the one before.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct NetworkPolicy {
    pub mode: NetworkMode,
    /// Ports of the host that stay open in `observe`, such as the port of the engine. `allow`
    /// ignores them: every port is open.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_ports: Vec<u16>,
    /// TCP destinations that go to a port of the host, in both modes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forwards: Vec<NetworkForward>,
}

// ---------------------------------------------------------------------------
// sandbox::network::set
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[schemars(example = "network_set_request_example")]
pub struct NetworkSetRequest {
    pub sandbox_id: String,
    pub policy: NetworkPolicy,
}

fn network_set_request_example() -> serde_json::Value {
    serde_json::json!({
        "sandbox_id": "<uuid>",
        "policy": {
            "mode": "observe",
            "open_ports": [49134],
            "forwards": [{ "name": "feed.mock", "port": 8080, "to_port": 49340 }]
        }
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NetworkSetResponse {
    pub sandbox_id: String,
    /// The policy now in force.
    pub policy: NetworkPolicy,
}

// ---------------------------------------------------------------------------
// sandbox::network::events
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NetworkEventsRequest {
    pub sandbox_id: String,
    /// The `next` of the previous reply: only the events after it come back. `0`, the default,
    /// gives them all.
    #[serde(default)]
    pub after: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NetworkEventsResponse {
    /// In the order the adapter saw them.
    pub events: Vec<NetworkEvent>,
    /// The number of the last event the adapter kept so far; pass it as `after` to read only what
    /// comes later. Kept events are numbered from 1.
    pub next: u64,
    /// Every event of the sandbox so far that the adapter did not keep, whatever `after` is: it
    /// keeps a bounded number per sandbox. A check that must see every event fails when this is
    /// not 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dropped: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// One thing the guest tried to reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum NetworkEvent {
    Dns(DnsQuery),
    Tcp(NetworkFlow),
    /// One event per destination and second at most: a UDP flow sends many datagrams.
    Udp(NetworkFlow),
}

/// A DNS query of the guest, and what it got.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DnsQuery {
    /// Milliseconds since the Unix epoch, on the host.
    pub at_ms: u64,
    pub name: String,
    /// `A`, `AAAA`, and so on.
    pub record_type: String,
    /// The addresses of the answer. In `observe`, one address in 198.18.0.0/15 for an `A` query,
    /// and none for any other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<IpAddr>,
    /// The mode when the query came.
    pub mode: NetworkMode,
}

/// A TCP connection, or a UDP flow, of the guest, and what the network did with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetworkFlow {
    /// Milliseconds since the Unix epoch, on the host.
    pub at_ms: u64,
    pub address: IpAddr,
    pub port: u16,
    /// The name the guest looked up to get `address`. Absent when the guest used the address
    /// without a lookup through the sandbox's DNS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub to: FlowPeer,
    pub action: FlowAction,
    /// The mode when the flow started.
    pub mode: NetworkMode,
}

/// Where a flow goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FlowPeer {
    /// The host that runs the sandbox, through the gateway address of its network.
    Host,
    /// Any other address.
    Outside,
}

/// What the network did with a flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FlowAction {
    Allowed,
    Refused,
    /// Sent to a port of the host by a [`NetworkForward`].
    Forwarded,
}

async fn live_sandbox(
    registry: &SandboxRegistry,
    sandbox_id: &str,
) -> Result<SandboxState, SandboxError> {
    let id = Uuid::parse_str(sandbox_id).map_err(|_| {
        SandboxError::InvalidRequest(format!("sandbox_id is not a valid UUID: {sandbox_id}"))
    })?;
    let state = registry.get(id).await?;
    if state.stopped {
        return Err(SandboxError::AlreadyStopped(id.to_string()));
    }
    Ok(state)
}

/// Fails with `effect` unless the sandbox's network stack records now, with
/// every lost event counted.
fn check_recording(events: &Path, effect: &str) -> Result<(), SandboxError> {
    if iii_network::observe::is_recording(events) {
        return Ok(());
    }
    Err(SandboxError::FsIo(format!(
        "the network observer of the sandbox is not recording to {}; {effect}",
        events.display()
    )))
}

pub async fn handle_set(
    req: NetworkSetRequest,
    registry: &SandboxRegistry,
) -> Result<NetworkSetResponse, SandboxError> {
    let state = live_sandbox(registry, &req.sandbox_id).await?;
    for forward in &req.policy.forwards {
        if forward.name.trim_end_matches('.').is_empty()
            || forward.port == 0
            || forward.to_port == 0
        {
            return Err(SandboxError::InvalidRequest(format!(
                "a forward needs a name and two non-zero ports: {forward:?}"
            )));
        }
    }
    if !state.network {
        return Err(SandboxError::InvalidRequest(format!(
            "sandbox {} has no network to set: create it with network: true",
            req.sandbox_id
        )));
    }
    set_while_recording(&net_events_path(&state.shell_sock), || {
        write_policy(&net_policy_path(&state.shell_sock), &req.policy)
    })?;
    Ok(NetworkSetResponse {
        sandbox_id: req.sandbox_id,
        policy: req.policy,
    })
}

/// Runs `write` between two checks: the stack can end its record at any time.
fn set_while_recording(
    events: &Path,
    write: impl FnOnce() -> Result<(), SandboxError>,
) -> Result<(), SandboxError> {
    check_recording(events, "the policy did not change")?;
    write()?;
    check_recording(events, "the new policy can be in force already")
}

/// Replaces the policy by rename, so the stack reads the old one or the new one, never a part.
fn write_policy(path: &Path, policy: &NetworkPolicy) -> Result<(), SandboxError> {
    let text = serde_json::to_vec(policy).map_err(|e| SandboxError::FsIo(e.to_string()))?;
    // One temporary file per call: two calls for one sandbox never share it.
    let tmp = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            SandboxError::FsIo(format!("cannot write {}: {e}", path.display()))
        })
}

pub async fn handle_events(
    req: NetworkEventsRequest,
    registry: &SandboxRegistry,
) -> Result<NetworkEventsResponse, SandboxError> {
    let state = live_sandbox(registry, &req.sandbox_id).await?;
    if !state.network {
        return Ok(NetworkEventsResponse {
            events: Vec::new(),
            next: 0,
            dropped: 0,
        });
    }
    let path = net_events_path(&state.shell_sock);
    let after = req.after;
    tokio::task::spawn_blocking(move || read_events(&path, after))
        .await
        .map_err(|e| SandboxError::FsIo(e.to_string()))?
}

/// Event `n` is line `n` of the file. A lost event has no number: the stack can keep an event
/// after it lost one, so a lost event in `next` would hide a kept one. A last line without its
/// newline is still being written and is left for later.
fn read_events(path: &Path, after: u64) -> Result<NetworkEventsResponse, SandboxError> {
    let lines = std::fs::read(path)
        .map_err(|e| SandboxError::FsIo(format!("cannot read {}: {e}", path.display())))?;
    page_of(path, &lines, after)
}

/// The reply for `lines`, what the events file had before this call. Then the check, then the
/// count: under the lock the count is saved, so it has each event lost before the last line.
fn page_of(path: &Path, lines: &[u8], after: u64) -> Result<NetworkEventsResponse, SandboxError> {
    check_recording(path, "its record can miss events")?;
    let dropped = iii_network::observe::read_dropped(path).map_err(|e| {
        SandboxError::FsIo(format!(
            "cannot read the count of dropped events beside {}: {e}",
            path.display()
        ))
    })?;
    let complete = lines
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(&lines[..0], |end| &lines[..=end]);
    let mut kept = 0u64;
    let mut events = Vec::new();
    for line in complete.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        kept += 1;
        if kept <= after {
            continue;
        }
        match serde_json::from_slice(line) {
            Ok(event) => events.push(event),
            Err(e) => tracing::warn!(event = kept, error = %e, "skipping a network event"),
        }
    }
    Ok(NetworkEventsResponse {
        events,
        next: kept,
        dropped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox_daemon::registry::sandbox_state_for_test;
    use iii_network::observe::Observer;
    use serde_json::json;
    use std::net::{Ipv4Addr, SocketAddr};

    const GATEWAY: Ipv4Addr = Ipv4Addr::new(100, 96, 0, 1);
    const UDP_LINE: &str = r#"{"kind":"udp","at_ms":1,"address":"8.8.8.8","port":53,"to":"outside","action":"refused","mode":"observe"}"#;

    struct Live {
        registry: SandboxRegistry,
        id: Uuid,
        dir: tempfile::TempDir,
        /// The observer in the stack of the VM.
        observer: Option<Observer>,
    }

    impl Live {
        async fn new(network: bool) -> Self {
            let mut live = Self::unwatched(network).await;
            live.observer = network.then(|| {
                Observer::new(
                    &net_events_path(&live.sock()),
                    &net_policy_path(&live.sock()),
                )
            });
            live
        }

        /// A sandbox whose observer did not start.
        async fn unwatched(network: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let id = Uuid::new_v4();
            let mut state = sandbox_state_for_test(id);
            state.shell_sock = dir.path().join("shell.sock");
            state.network = network;
            let registry = SandboxRegistry::new();
            registry.insert(state).await;
            Self {
                registry,
                id,
                dir,
                observer: None,
            }
        }

        fn sock(&self) -> std::path::PathBuf {
            self.dir.path().join("shell.sock")
        }

        fn observer(&self) -> &Observer {
            self.observer.as_ref().unwrap()
        }

        fn policy(&self) -> Option<NetworkPolicy> {
            let text = std::fs::read(net_policy_path(&self.sock())).unwrap();
            serde_json::from_slice(&text).unwrap()
        }

        async fn set(&self, policy: serde_json::Value) -> Result<NetworkSetResponse, SandboxError> {
            let req =
                serde_json::from_value(json!({"sandbox_id": self.id, "policy": policy})).unwrap();
            handle_set(req, &self.registry).await
        }

        async fn events(&self, after: u64) -> NetworkEventsResponse {
            self.try_events(after).await.unwrap()
        }

        async fn try_events(&self, after: u64) -> Result<NetworkEventsResponse, SandboxError> {
            let req = NetworkEventsRequest {
                sandbox_id: self.id.to_string(),
                after,
            };
            handle_events(req, &self.registry).await
        }
    }

    #[tokio::test]
    async fn set_writes_the_policy_the_stack_reads() {
        let live = Live::new(true).await;
        let observer = live.observer();
        assert_eq!(observer.policy(), None);

        let reply = live
            .set(json!({"mode": "observe", "open_ports": [49134], "forwards": [{"name": "feed.mock", "port": 8080, "to_port": 49340}]}))
            .await
            .unwrap();
        assert_eq!(reply.policy.mode, NetworkMode::Observe);
        let policy = observer.policy().unwrap();
        assert_eq!(policy.mode, iii_network::observe::Mode::Observe);
        assert_eq!(policy.open_ports, [49134]);
        assert_eq!(policy.forwards[0].to_port, 49340);
        assert!(
            !net_policy_path(&net_events_path(&live.sock()))
                .with_extension("json.tmp")
                .exists()
        );
    }

    #[tokio::test]
    async fn events_are_what_the_stack_recorded_numbered_from_one() {
        let live = Live::new(true).await;
        let observer = live.observer();
        live.set(json!({"mode": "observe", "open_ports": [49134]}))
            .await
            .unwrap();
        let outside: SocketAddr = "93.184.216.34:443".parse().unwrap();
        observer.record_dns(
            "pg.orders.internal",
            "A",
            &[],
            iii_network::observe::Mode::Observe,
        );
        assert!(observer.admit_tcp(SocketAddr::new(GATEWAY.into(), 49134), GATEWAY));
        assert!(!observer.admit_tcp(outside, GATEWAY));

        let all = live.events(0).await;
        assert_eq!((all.next, all.dropped, all.events.len()), (3, 0, 3));
        assert!(matches!(&all.events[0], NetworkEvent::Dns(q) if q.name == "pg.orders.internal"));
        let NetworkEvent::Tcp(flow) = &all.events[2] else {
            panic!("{:?}", all.events[2]);
        };
        assert_eq!(
            (flow.to, flow.action),
            (FlowPeer::Outside, FlowAction::Refused)
        );

        let newer = live.events(2).await;
        assert_eq!((newer.next, newer.events.len()), (3, 1));
        assert!(live.events(3).await.events.is_empty());
    }

    #[tokio::test]
    async fn a_half_written_line_waits_for_the_next_read() {
        let live = Live::new(true).await;
        let path = net_events_path(&live.sock());
        let line = UDP_LINE;
        std::fs::write(&path, format!("{line}\n{}", &line[..20])).unwrap();
        let read = live.events(0).await;
        assert_eq!((read.next, read.events.len()), (1, 1));
    }

    #[tokio::test]
    async fn events_past_the_cap_are_counted_as_dropped() {
        let live = Live::new(true).await;
        let path = net_events_path(&live.sock());
        let line = UDP_LINE;
        std::fs::write(&path, format!("{line}\n{line}\n")).unwrap();
        std::fs::write(
            iii_network::observe::dropped_path(&path),
            "00000000000000000005\n",
        )
        .unwrap();

        let all = live.events(0).await;
        assert_eq!((all.events.len(), all.next, all.dropped), (2, 2, 5));
        let newer = live.events(all.next).await;
        assert_eq!((newer.events.len(), newer.next, newer.dropped), (0, 2, 5));
    }

    /// Four steps, each a kept or a lost event, in every order, with a page
    /// read after any of them.
    #[tokio::test]
    async fn pages_give_each_kept_event_once_and_count_each_lost_one() {
        const STEPS: u16 = 4;
        for (kept, read) in (0..1u16 << STEPS).flat_map(|k| (0..1u16 << STEPS).map(move |r| (k, r)))
        {
            let live = Live::new(true).await;
            live.set(json!({"mode": "observe"})).await.unwrap();
            let (mut after, mut lost) = (0, 0);
            let (mut ports, mut seen) = (Vec::new(), Vec::new());
            for step in 0..STEPS {
                if kept & 1 << step != 0 {
                    live.observer()
                        .admit_tcp(SocketAddr::new(GATEWAY.into(), step + 1), GATEWAY);
                    ports.push(step + 1);
                } else {
                    live.observer().lose_event();
                    lost += 1;
                }
                if read & 1 << step != 0 || step + 1 == STEPS {
                    let page = live.events(after).await;
                    seen.extend(page.events.iter().map(|event| match event {
                        NetworkEvent::Tcp(flow) => flow.port,
                        other => panic!("{other:?}"),
                    }));
                    assert_eq!(page.dropped, lost, "kept {kept:04b}, read {read:04b}");
                    after = page.next;
                }
            }
            assert_eq!(seen, ports, "kept {kept:04b}, read {read:04b}");
        }
    }

    /// The stack loses an event and cannot save the count, keeps the next
    /// event, and saves the count while the daemon reads.
    #[test]
    fn a_page_tells_each_loss_before_its_last_event() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("net-events.jsonl");
        std::fs::write(&path, format!("{UDP_LINE}\n")).unwrap();
        let count = iii_network::observe::dropped_path(&path);
        std::fs::write(&count, "0\n").unwrap();
        let lines = std::fs::read(&path).unwrap();
        assert!(page_of(&path, &lines, 0).is_err());

        std::fs::write(&count, "1\n").unwrap();
        let stack = std::fs::File::open(&path).unwrap();
        stack.lock().unwrap();
        let page = page_of(&path, &lines, 0).unwrap();
        assert_eq!((page.events.len(), page.next, page.dropped), (1, 1, 1));
    }

    #[tokio::test]
    async fn events_fail_when_the_count_cannot_be_read() {
        let live = Live::new(true).await;
        live.set(json!({"mode": "observe"})).await.unwrap();
        let dropped = iii_network::observe::dropped_path(&net_events_path(&live.sock()));
        std::fs::remove_file(&dropped).unwrap();
        assert!(live.try_events(0).await.is_err());
        std::fs::write(&dropped, "x").unwrap();
        assert!(live.try_events(0).await.is_err());
    }

    /// Two calls at once each write a file of their own: the stack reads one
    /// whole policy, and no temporary file is left.
    #[test]
    fn concurrent_writes_leave_one_whole_policy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("net-policy.json");
        let writers: Vec<_> = (1..=16u16)
            .map(|port| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let policy = NetworkPolicy {
                        mode: NetworkMode::Observe,
                        open_ports: vec![port],
                        forwards: Vec::new(),
                    };
                    for _ in 0..50 {
                        write_policy(&path, &policy).unwrap();
                    }
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        let policy: NetworkPolicy = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(policy.open_ports.len(), 1);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn a_sandbox_without_network_has_none_to_set() {
        let live = Live::new(false).await;
        let err = live.set(json!({"mode": "observe"})).await.unwrap_err();
        assert!(matches!(err, SandboxError::InvalidRequest(ref m) if m.contains("network: true")));
        assert!(live.events(0).await.events.is_empty());
    }

    /// The observer fails after it made its events file: here the count of
    /// dropped events cannot be made. The stack tries again, so a later call
    /// works.
    #[tokio::test]
    async fn set_fails_until_the_observer_records() {
        let live = Live::unwatched(true).await;
        let events = net_events_path(&live.sock());
        let fault = iii_network::observe::dropped_path(&events);
        std::fs::create_dir(&fault).unwrap();
        let config = iii_network::NetworkConfig {
            events_file: Some(events.clone()),
            policy_file: Some(net_policy_path(&live.sock())),
            ..Default::default()
        };
        let mut network = iii_network::SmoltcpNetwork::new(config, 0);
        network.start(tokio::runtime::Handle::current());
        assert!(events.exists());

        let error = live.set(json!({"mode": "observe"})).await.unwrap_err();
        assert!(error.to_string().contains("not recording"), "{error}");
        assert!(live.try_events(0).await.is_err());
        assert_eq!(live.policy(), None);
        // Nothing is left but what the observer made.
        assert_eq!(std::fs::read_dir(live.dir.path()).unwrap().count(), 3);

        std::fs::remove_dir(&fault).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while let Err(error) = live.set(json!({"mode": "observe"})).await {
            assert!(std::time::Instant::now() < deadline, "{error}");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(live.policy().unwrap().mode, NetworkMode::Observe);
        assert!(live.events(0).await.events.is_empty());
    }

    #[tokio::test]
    async fn an_observer_that_ends_during_a_set_fails_it() {
        let live = Live::unwatched(true).await;
        let events = net_events_path(&live.sock());
        let mut observer = Some(Observer::new(&events, &net_policy_path(&live.sock())));
        set_while_recording(&events, || Ok(())).unwrap();
        let ended = set_while_recording(&events, || {
            observer = None;
            Ok(())
        });
        let error = ended.unwrap_err().to_string();
        assert!(error.contains("can be in force already"), "{error}");
        let not_written = set_while_recording(&events, || panic!("written")).unwrap_err();
        assert!(not_written.to_string().contains("did not change"));
    }

    /// The policy in force stays, and the events are not given as whole.
    #[tokio::test]
    async fn an_observer_that_ended_fails_both_functions() {
        let mut live = Live::new(true).await;
        live.set(json!({"mode": "observe"})).await.unwrap();
        let outside: SocketAddr = "93.184.216.34:443".parse().unwrap();
        assert!(!live.observer().admit_tcp(outside, GATEWAY));
        assert_eq!(live.events(0).await.events.len(), 1);

        live.observer = None;
        assert!(live.set(json!({"mode": "allow"})).await.is_err());
        assert_eq!(live.policy().unwrap().mode, NetworkMode::Observe);
        assert!(live.try_events(0).await.is_err());
    }

    #[tokio::test]
    async fn bad_requests_are_refused() {
        let live = Live::new(true).await;
        let zero = live
            .set(json!({"mode": "observe", "forwards": [{"name": "feed.mock", "port": 0, "to_port": 1}]}))
            .await;
        assert!(matches!(zero, Err(SandboxError::InvalidRequest(_))));
        let unknown = NetworkSetRequest {
            sandbox_id: Uuid::new_v4().to_string(),
            policy: NetworkPolicy::default(),
        };
        assert!(matches!(
            handle_set(unknown, &live.registry).await,
            Err(SandboxError::NotFound(_))
        ));
        assert!(serde_json::from_value::<NetworkPolicy>(json!({"mode": "deny"})).is_err());
    }
}
