//! `SmoltcpNetwork` — orchestration type that ties [`NetworkConfig`] to the
//! smoltcp engine.
//!
//! The single type the runtime creates from config, wires into the VM builder,
//! and starts the networking stack.

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::thread::JoinHandle;

use msb_krun::backends::net::NetBackend;

use crate::backend::SmoltcpBackend;
use crate::config::NetworkConfig;
use crate::observe::Observer;
use crate::seal::SealedNetwork;
use crate::shared::{DEFAULT_QUEUE_CAPACITY, NetworkAccess, SharedState};
use crate::stack::{self, PollLoopConfig};

/// Maximum sandbox slot value. Limited by MAC encoding (16 bits = 65535).
const MAX_SLOT: u64 = u16::MAX as u64;

/// The networking engine. Created from [`NetworkConfig`] by the runtime.
///
/// Owns the smoltcp poll thread and provides:
/// - [`take_backend()`](Self::take_backend) — the `NetBackend` for `VmBuilder::net()`
/// - [`guest_mac()`](Self::guest_mac) — MAC for `VmBuilder::net().mac()`
pub struct SmoltcpNetwork {
    #[allow(dead_code)]
    config: NetworkConfig,
    shared: Arc<SharedState>,
    backend: Option<SmoltcpBackend>,
    poll_handle: Option<JoinHandle<()>>,
    guest_mac: [u8; 6],
    gateway_mac: [u8; 6],
    mtu: u16,
    guest_ipv4: Ipv4Addr,
    gateway_ipv4: Ipv4Addr,
}

impl SmoltcpNetwork {
    /// Create from user config + sandbox slot (for IP/MAC derivation).
    ///
    /// # Panics
    ///
    /// Panics if `slot` exceeds the address pool capacity (65535).
    pub fn new(config: NetworkConfig, slot: u64) -> Self {
        assert!(
            slot <= MAX_SLOT,
            "sandbox slot {slot} exceeds address pool capacity (max {MAX_SLOT})"
        );

        Self::build(config, slot, None)
    }

    /// Install immutable admission before handing a backend or TAP any frame queues.
    /// Unlike the legacy constructor, incompatible settings are errors, not hints.
    pub fn new_sealed(
        config: NetworkConfig,
        slot: u64,
        seal: Arc<SealedNetwork>,
    ) -> std::io::Result<Self> {
        if !config.enabled || config.policy_file.is_some() || config.events_file.is_some() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "sealed networking requires an enabled stack without mutable policy or event files",
            ));
        }
        if !seal.is_healthy() {
            return Err(std::io::Error::other("incomplete seal journal"));
        }
        if slot > MAX_SLOT {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "sandbox slot exceeds address pool capacity",
            ));
        }
        Ok(Self::build(config, slot, Some(seal)))
    }

    fn build(config: NetworkConfig, slot: u64, seal: Option<Arc<SealedNetwork>>) -> Self {
        let guest_mac = derive_guest_mac(slot);
        let gateway_mac = derive_gateway_mac(slot);
        let mtu = config.mtu;
        let guest_ipv4 = derive_guest_ipv4(slot);
        let gateway_ipv4 = gateway_from_guest_ipv4(guest_ipv4);

        // Best-effort: a sandbox whose beacon can't be created behaves like
        // one without networking as far as the idle reaper is concerned —
        // it is reaped on exec-idleness alone. Warn rather than fail the
        // boot; the beacon is a liveness hint, not a correctness dependency.
        let activity = config.activity_file.as_deref().and_then(|path| {
            crate::shared::ActivityStamp::create(path)
                .map_err(|e| {
                    tracing::warn!(
                        path = %path.display(),
                        error = %e,
                        "cannot create net-activity beacon; idle reaping will \
                         not see network activity for this VM"
                    );
                })
                .ok()
        });
        let access = match seal {
            Some(seal) => NetworkAccess::Sealed(seal),
            None => NetworkAccess::Legacy(
                config
                    .events_file
                    .as_deref()
                    .zip(config.policy_file.as_deref())
                    .map(|(events, policy)| Box::new(Observer::new(events, policy))),
            ),
        };
        let shared = Arc::new(SharedState::with_access(
            DEFAULT_QUEUE_CAPACITY,
            activity,
            access,
        ));
        let backend = SmoltcpBackend::new(shared.clone());

        Self {
            config,
            shared,
            backend: Some(backend),
            poll_handle: None,
            guest_mac,
            gateway_mac,
            mtu,
            guest_ipv4,
            gateway_ipv4,
        }
    }

    /// Start the smoltcp poll thread.
    ///
    /// Must be called before VM boot. The tokio handle is stored for Phase 7
    /// proxy task spawning.
    pub fn start(&mut self, tokio_handle: tokio::runtime::Handle) {
        let shared = self.shared.clone();
        let poll_config = PollLoopConfig {
            gateway_mac: self.gateway_mac,
            guest_mac: self.guest_mac,
            gateway_ipv4: self.gateway_ipv4,
            guest_ipv4: self.guest_ipv4,
            mtu: self.mtu as usize,
        };

        self.poll_handle = Some(
            std::thread::Builder::new()
                .name("smoltcp-poll".into())
                .spawn(move || {
                    stack::smoltcp_poll_loop(shared, poll_config, tokio_handle);
                })
                .expect("failed to spawn smoltcp poll thread"),
        );
    }

    /// Take the `NetBackend` for `VmBuilder::net()`. One-shot.
    pub fn take_backend(&mut self) -> Box<dyn NetBackend + Send> {
        Box::new(self.backend.take().expect("backend already taken"))
    }

    /// Serve a jail's TAP in place of the virtio backend: frames read from
    /// `tap` go to the stack, and the stack's frames are written to it. The
    /// backend is used up, as by [`Self::take_backend`]. Call after
    /// [`Self::start`].
    #[cfg(target_os = "linux")]
    pub fn attach_tap(&mut self, tap: std::os::fd::OwnedFd) -> std::io::Result<()> {
        self.backend
            .take()
            .ok_or_else(|| std::io::Error::other("backend already taken"))?;
        crate::tap::spawn(tap, self.shared.clone())
    }

    /// Create the VMM's connected fd and the trusted owner's relay. No path,
    /// listener, inherited host network backend or mutable configuration.
    /// The sealed VM's boot owner on Linux (KVM) and on macOS
    /// (Hypervisor.framework).
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn sealed_packet_pair(
        &mut self,
    ) -> std::io::Result<(
        std::os::fd::OwnedFd,
        impl Future<Output = std::io::Result<()>> + Send + use<>,
    )> {
        if !self.shared.seal().is_some_and(SealedNetwork::is_healthy) {
            return Err(std::io::Error::other(
                "private packet bridge requires a healthy sealed network",
            ));
        }
        self.backend
            .take()
            .ok_or_else(|| std::io::Error::other("backend already taken"))?;
        if self.poll_handle.is_some() {
            return Err(std::io::Error::other("sealed packet stack already started"));
        }
        let cfg = PollLoopConfig {
            gateway_mac: self.gateway_mac,
            guest_mac: self.guest_mac,
            guest_ipv4: self.guest_ipv4,
            gateway_ipv4: self.gateway_ipv4,
            mtu: self.mtu.into(),
        };
        let (fd, relay) = crate::packet_stream::PacketStream::pair(self.shared.clone(), self.mtu)?;
        Ok((fd, relay.serve(cfg)))
    }

    /// The MTU of the guest's interface.
    pub fn mtu(&self) -> u16 {
        self.mtu
    }

    /// Guest MAC address for `VmBuilder::net().mac()`.
    pub fn guest_mac(&self) -> [u8; 6] {
        self.guest_mac
    }

    /// Gateway IPv4 address.
    pub fn gateway_ipv4(&self) -> Ipv4Addr {
        self.gateway_ipv4
    }

    /// Guest IPv4 address.
    pub fn guest_ipv4(&self) -> Ipv4Addr {
        self.guest_ipv4
    }
}

/// Derive a guest MAC address from the sandbox slot.
///
/// Format: `02:6d:73:SS:SS:02` where SS:SS encodes the slot.
fn derive_guest_mac(slot: u64) -> [u8; 6] {
    let s = slot.to_be_bytes();
    [0x02, 0x6d, 0x73, s[6], s[7], 0x02]
}

/// Derive a gateway MAC address from the sandbox slot.
///
/// Format: `02:6d:73:SS:SS:01`.
fn derive_gateway_mac(slot: u64) -> [u8; 6] {
    let s = slot.to_be_bytes();
    [0x02, 0x6d, 0x73, s[6], s[7], 0x01]
}

/// Derive a guest IPv4 address from the sandbox slot.
///
/// Pool: `100.96.0.0/11`. Each slot gets a `/30` block (4 IPs).
/// Guest is at offset +2 in the block.
fn derive_guest_ipv4(slot: u64) -> Ipv4Addr {
    let base: u32 = u32::from(Ipv4Addr::new(100, 96, 0, 0));
    let offset = (slot as u32) * 4 + 2;
    Ipv4Addr::from(base + offset)
}

/// Gateway IPv4 from guest IPv4: guest - 1 (offset +1 in the /30 block).
fn gateway_from_guest_ipv4(guest: Ipv4Addr) -> Ipv4Addr {
    Ipv4Addr::from(u32::from(guest) - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_construction_installs_only_the_supplied_seal() {
        let (seal, _) = crate::shared::test_seal();
        let network =
            SmoltcpNetwork::new_sealed(NetworkConfig::default(), 0, seal.clone()).unwrap();
        assert!(std::ptr::eq(network.shared.seal().unwrap(), seal.as_ref()));
        assert!(network.shared.observer().is_none());
    }

    #[test]
    fn sealed_construction_requires_a_healthy_journal() {
        let (seal, journal) = crate::shared::test_seal();
        journal.record_refusal("echo.test", 0);
        assert!(SmoltcpNetwork::new_sealed(NetworkConfig::default(), 0, seal).is_err());
    }

    #[test]
    fn sealed_construction_rejects_disabled_or_mutable_configuration() {
        let (seal, _) = crate::shared::test_seal();
        for config in [
            NetworkConfig {
                enabled: false,
                ..Default::default()
            },
            NetworkConfig {
                events_file: Some("events".into()),
                ..Default::default()
            },
            NetworkConfig {
                policy_file: Some("policy".into()),
                ..Default::default()
            },
        ] {
            let result = SmoltcpNetwork::new_sealed(config, 0, seal.clone());
            assert!(matches!(result, Err(e) if e.kind() == std::io::ErrorKind::InvalidInput));
        }
    }

    /// A log that cannot be made must not open the network: the policy the
    /// daemon writes still binds.
    #[test]
    fn a_policy_binds_when_the_event_log_cannot_be_made() {
        let dir = crate::observe::tempdir::Dir::new();
        let events = dir.path.join("net-events.jsonl");
        let policy = dir.path.join("net-policy.json");
        std::fs::create_dir(crate::observe::dropped_path(&events)).unwrap();
        let network = SmoltcpNetwork::new(
            NetworkConfig {
                events_file: Some(events.clone()),
                policy_file: Some(policy.clone()),
                ..Default::default()
            },
            0,
        );
        assert!(events.exists());
        std::fs::write(&policy, r#"{"mode":"observe"}"#).unwrap();

        // As `poll_iteration` decides a SYN and `UdpRelay` a datagram.
        let outside = "93.184.216.34:443".parse().unwrap();
        let observer = network.shared.observer();
        let route = observer.and_then(|o| o.tcp_route(outside, network.gateway_ipv4));
        assert_eq!(
            route.map(|(route, _)| route),
            Some(crate::observe::TcpRoute::Refuse)
        );
        assert!(observer.is_some_and(|o| !o.admit_udp(outside, network.gateway_ipv4)));
    }

    #[test]
    fn derive_addresses_slot_0() {
        assert_eq!(derive_guest_mac(0), [0x02, 0x6d, 0x73, 0x00, 0x00, 0x02]);
        assert_eq!(derive_gateway_mac(0), [0x02, 0x6d, 0x73, 0x00, 0x00, 0x01]);
        assert_eq!(derive_guest_ipv4(0), Ipv4Addr::new(100, 96, 0, 2));
        assert_eq!(
            gateway_from_guest_ipv4(Ipv4Addr::new(100, 96, 0, 2)),
            Ipv4Addr::new(100, 96, 0, 1)
        );
    }

    #[test]
    fn derive_addresses_slot_1() {
        assert_eq!(derive_guest_ipv4(1), Ipv4Addr::new(100, 96, 0, 6));
        assert_eq!(
            gateway_from_guest_ipv4(Ipv4Addr::new(100, 96, 0, 6)),
            Ipv4Addr::new(100, 96, 0, 5)
        );
    }
}
