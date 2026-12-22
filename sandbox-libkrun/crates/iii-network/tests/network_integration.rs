//! Integration tests for iii-network.
//!
//! These tests verify that the network subsystem components work together
//! correctly: SharedState queues, SmoltcpBackend frame bridging, SmoltcpDevice
//! frame staging, ConnectionTracker lifecycle management, and the poll loop
//! iteration logic.

use std::net::Ipv4Addr;
use std::sync::Arc;

use iii_network::{
    ConnectionTracker, DnsInterceptor, FrameAction, NewConnection, PollLoopConfig, PollLoopState,
    SharedState, SmoltcpBackend, SmoltcpDevice, UdpRelay, classify_frame, create_interface,
    poll_iteration,
};
use msb_krun::backends::net::NetBackend;
use smoltcp::iface::{PollResult, SocketSet};
use smoltcp::phy::{ChecksumCapabilities, Device};
use smoltcp::socket::tcp;
use smoltcp::time::Instant;
use smoltcp::wire::{
    ArpOperation, ArpPacket, ArpRepr, EthernetAddress, EthernetFrame, EthernetProtocol,
    EthernetRepr, IpProtocol, Ipv4Packet, Ipv4Repr, TcpControl, TcpPacket, TcpRepr, TcpSeqNumber,
    UdpPacket, UdpRepr,
};

/// Test 3: Network connectivity — frame flow from backend through shared state to device.
///
/// Verifies the TX path: SmoltcpBackend::write_frame -> SharedState::tx_ring -> SmoltcpDevice::stage_next_frame.
#[test]
fn backend_write_frame_flows_to_device_stage() {
    let shared = Arc::new(SharedState::new(64));

    // Backend writes a frame (stripping the virtio-net header)
    let mut backend = SmoltcpBackend::new(shared.clone());
    let hdr_len = 12; // VIRTIO_NET_HDR_LEN
    let mut frame_with_header = vec![0u8; hdr_len + 6];
    frame_with_header[hdr_len..].copy_from_slice(&[0x01, 0x02, 0x03, 0x04, 0x05, 0x06]);
    backend
        .write_frame(hdr_len, &mut frame_with_header)
        .unwrap();

    // Device reads the frame from tx_ring
    let mut device = SmoltcpDevice::new(shared, 1500);
    let staged = device.stage_next_frame();
    assert!(staged.is_some());
    assert_eq!(staged.unwrap(), &[0x01, 0x02, 0x03, 0x04, 0x05, 0x06]);
}

/// Test 3 (continued): RX path — device transmit token pushes frames to rx_ring,
/// backend reads them with prepended virtio-net header.
#[test]
fn device_transmit_flows_to_backend_read() {
    let shared = Arc::new(SharedState::new(64));

    // Device transmit: push a frame to rx_ring
    let mut device = SmoltcpDevice::new(shared.clone(), 1500);
    let tx_token = device.transmit(Instant::from_millis(0)).unwrap();
    smoltcp::phy::TxToken::consume(tx_token, 4, |buf| {
        buf.copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
    });

    // Backend reads the frame with prepended virtio-net header
    let mut backend = SmoltcpBackend::new(shared);
    let mut buf = vec![0xFFu8; 64];
    let len = backend.read_frame(&mut buf).unwrap();
    assert_eq!(len, 12 + 4); // header + payload
    assert!(buf[..12].iter().all(|&b| b == 0)); // zeroed header
    assert_eq!(&buf[12..16], &[0xDE, 0xAD, 0xBE, 0xEF]);
}

/// Test 3 (continued): Shared state metrics track bytes accurately across
/// backend write and device transmit operations.
#[test]
fn shared_state_metrics_track_bidirectional_bytes() {
    let shared = Arc::new(SharedState::new(64));

    // TX path: backend writes 10 bytes of payload
    let mut backend = SmoltcpBackend::new(shared.clone());
    let hdr_len = 12;
    let mut buf = vec![0u8; hdr_len + 10];
    backend.write_frame(hdr_len, &mut buf).unwrap();

    assert_eq!(shared.tx_bytes(), 10);
    assert_eq!(shared.rx_bytes(), 0);

    // RX path: device transmit pushes 8 bytes
    let mut device = SmoltcpDevice::new(shared.clone(), 1500);
    let tx_token = device.transmit(Instant::from_millis(0)).unwrap();
    smoltcp::phy::TxToken::consume(tx_token, 8, |buf| {
        buf.fill(0);
    });

    assert_eq!(shared.tx_bytes(), 10);
    assert_eq!(shared.rx_bytes(), 8);
}

/// Test 4: Connection tracker lifecycle — create, check, and cleanup.
#[test]
fn connection_tracker_lifecycle() {
    let mut tracker = ConnectionTracker::new(Some(16));
    let mut sockets = SocketSet::new(vec![]);

    let src = "10.0.2.100:5000".parse().unwrap();
    let dst = "93.184.216.34:80".parse().unwrap();

    // Create a connection
    assert!(!tracker.has_socket_for(&src, &dst));
    assert!(tracker.create_tcp_socket(src, dst, &mut sockets));
    assert!(tracker.has_socket_for(&src, &dst));

    // Socket is in Listen state, no new connections yet
    let new = tracker.take_new_connections(&mut sockets);
    assert!(new.is_empty());

    // Cleanup should not remove non-Closed sockets
    tracker.cleanup_closed(&mut sockets);
    assert!(tracker.has_socket_for(&src, &dst));
}

/// Test 5: Multiple concurrent connections tracked independently.
#[test]
fn multiple_connections_independent_lifecycle() {
    let mut tracker = ConnectionTracker::new(None);
    let mut sockets = SocketSet::new(vec![]);

    let pairs: Vec<(std::net::SocketAddr, std::net::SocketAddr)> = (0..5)
        .map(|i| {
            let src: std::net::SocketAddr = format!("10.0.2.100:{}", 5000 + i).parse().unwrap();
            let dst: std::net::SocketAddr = format!("93.184.216.34:{}", 80 + i).parse().unwrap();
            (src, dst)
        })
        .collect();

    for (src, dst) in &pairs {
        assert!(tracker.create_tcp_socket(*src, *dst, &mut sockets));
    }

    for (src, dst) in &pairs {
        assert!(tracker.has_socket_for(src, dst));
    }

    // Cross-pairs should not exist
    assert!(!tracker.has_socket_for(&pairs[0].0, &pairs[1].1));
}

// ---------------------------------------------------------------------------
// poll_iteration integration tests
// ---------------------------------------------------------------------------

fn test_config() -> PollLoopConfig {
    PollLoopConfig {
        gateway_mac: [0x02, 0x00, 0x00, 0x00, 0x00, 0x01],
        guest_mac: [0x02, 0x00, 0x00, 0x00, 0x00, 0x02],
        gateway_ipv4: Ipv4Addr::new(10, 0, 2, 1),
        guest_ipv4: Ipv4Addr::new(10, 0, 2, 2),
        mtu: 1500,
    }
}

fn build_state(
    shared: &Arc<SharedState>,
    config: &PollLoopConfig,
    handle: &tokio::runtime::Handle,
) -> PollLoopState {
    let mut device = SmoltcpDevice::new(shared.clone(), config.mtu);
    let iface = create_interface(&mut device, config);
    let mut sockets = SocketSet::new(vec![]);
    let dns = DnsInterceptor::new(&mut sockets, shared.clone(), handle);
    let udp = UdpRelay::new(
        shared.clone(),
        config.gateway_mac,
        config.guest_mac,
        config.gateway_ipv4,
        config.mtu,
        handle.clone(),
    );
    PollLoopState {
        device,
        iface,
        sockets,
        conn_tracker: ConnectionTracker::new(None),
        dns_interceptor: dns,
        udp_relay: udp,
        last_cleanup: std::time::Instant::now(),
    }
}

fn build_tcp_syn_frame(src_ip: [u8; 4], dst_ip: [u8; 4], src_port: u16, dst_port: u16) -> Vec<u8> {
    let mut frame = vec![0u8; 14 + 20 + 20];
    frame[12] = 0x08;
    frame[13] = 0x00;

    let ip = &mut frame[14..34];
    ip[0] = 0x45;
    ip[2..4].copy_from_slice(&40u16.to_be_bytes());
    ip[6] = 0x40;
    ip[8] = 64;
    ip[9] = 6;
    ip[12..16].copy_from_slice(&src_ip);
    ip[16..20].copy_from_slice(&dst_ip);

    let tcp = &mut frame[34..54];
    tcp[0..2].copy_from_slice(&src_port.to_be_bytes());
    tcp[2..4].copy_from_slice(&dst_port.to_be_bytes());
    tcp[12] = 0x50;
    tcp[13] = 0x02;
    frame
}

fn build_udp_frame(src_ip: [u8; 4], dst_ip: [u8; 4], src_port: u16, dst_port: u16) -> Vec<u8> {
    let mut frame = vec![0u8; 14 + 20 + 8];
    frame[12] = 0x08;
    frame[13] = 0x00;

    let ip = &mut frame[14..34];
    ip[0] = 0x45;
    ip[2..4].copy_from_slice(&28u16.to_be_bytes());
    ip[8] = 64;
    ip[9] = 17;
    ip[12..16].copy_from_slice(&src_ip);
    ip[16..20].copy_from_slice(&dst_ip);

    let udp = &mut frame[34..42];
    udp[0..2].copy_from_slice(&src_port.to_be_bytes());
    udp[2..4].copy_from_slice(&dst_port.to_be_bytes());
    udp[4..6].copy_from_slice(&8u16.to_be_bytes());
    frame
}

/// poll_iteration with an empty tx_ring produces no side effects.
#[tokio::test]
async fn poll_iteration_empty_queue() {
    let shared = Arc::new(SharedState::new(64));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);

    let result = poll_iteration(&mut state, &shared, &config, &handle);
    assert!(!result.frames_emitted);
    assert_eq!(result.new_connections, 0);
}

/// TCP SYN injected into SharedState is picked up by poll_iteration and
/// creates a tracked connection in the connection tracker.
#[tokio::test]
async fn poll_iteration_syn_creates_tracked_connection() {
    let shared = Arc::new(SharedState::new(64));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);

    let syn = build_tcp_syn_frame([10, 0, 2, 2], [93, 184, 216, 34], 40000, 443);
    shared.tx_ring.push(syn).unwrap();

    let src: std::net::SocketAddr = "10.0.2.2:40000".parse().unwrap();
    let dst: std::net::SocketAddr = "93.184.216.34:443".parse().unwrap();

    let _result = poll_iteration(&mut state, &shared, &config, &handle);
    assert!(
        state.conn_tracker.has_socket_for(&src, &dst),
        "SYN should register a connection"
    );
}

/// DNS frame (UDP to port 53) does not create a TCP connection.
#[tokio::test]
async fn poll_iteration_dns_no_tcp_connection() {
    let shared = Arc::new(SharedState::new(64));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);

    let dns = build_udp_frame([10, 0, 2, 2], [10, 0, 2, 1], 12345, 53);
    shared.tx_ring.push(dns).unwrap();

    let result = poll_iteration(&mut state, &shared, &config, &handle);
    assert_eq!(result.new_connections, 0);
}

fn guest_udp_frame(
    config: &PollLoopConfig,
    dst: Ipv4Addr,
    src_port: u16,
    dst_port: u16,
    payload: &[u8],
) -> Vec<u8> {
    let udp = UdpRepr { src_port, dst_port };
    let ip = Ipv4Repr {
        src_addr: config.guest_ipv4,
        dst_addr: dst,
        next_header: IpProtocol::Udp,
        payload_len: udp.header_len() + payload.len(),
        hop_limit: 64,
    };
    let eth = EthernetRepr {
        src_addr: EthernetAddress(config.guest_mac),
        dst_addr: EthernetAddress(config.gateway_mac),
        ethertype: EthernetProtocol::Ipv4,
    };
    let mut frame = vec![0u8; 14 + ip.buffer_len() + ip.payload_len];
    let caps = ChecksumCapabilities::default();
    eth.emit(&mut EthernetFrame::new_unchecked(&mut frame));
    ip.emit(&mut Ipv4Packet::new_unchecked(&mut frame[14..]), &caps);
    udp.emit(
        &mut UdpPacket::new_unchecked(&mut frame[14 + ip.buffer_len()..]),
        &config.guest_ipv4.into(),
        &dst.into(),
        payload.len(),
        |buf| buf.copy_from_slice(payload),
        &caps,
    );
    frame
}

/// A DNS query sent to an explicit server (here 8.8.8.8) is intercepted, so
/// its reply must come from that server's address: connected resolvers
/// (glibc, Go) drop a reply from any other source, such as the gateway.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dns_reply_comes_from_the_queried_server() {
    let shared = Arc::new(SharedState::new(64));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);
    let server_ip = Ipv4Addr::new(8, 8, 8, 8);

    // `localhost.` is answered inside hickory, so no network is needed.
    let query: &[u8] = b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\
        \x09localhost\x00\x00\x01\x00\x01";
    let frame = guest_udp_frame(&config, server_ip, 33333, 53, query);
    let guest = TestGuest::new(&config, server_ip, 33333, 53);
    shared.tx_ring.push(guest.arp_announce()).unwrap();
    shared.tx_ring.push(frame).unwrap();

    for _ in 0..1000 {
        poll_iteration(&mut state, &shared, &config, &handle);
        while let Some(out) = shared.rx_ring.pop() {
            let eth = EthernetFrame::new_checked(&out[..]).unwrap();
            if eth.ethertype() != EthernetProtocol::Ipv4 {
                continue;
            }
            let ip = Ipv4Packet::new_checked(eth.payload()).unwrap();
            let udp = UdpPacket::new_checked(ip.payload()).unwrap();
            assert_eq!(udp.src_port(), 53);
            assert_eq!(&udp.payload()[..2], b"\x12\x34", "reply to our query");
            assert_eq!(
                ip.src_addr(),
                server_ip,
                "reply must come from the queried server"
            );
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("no DNS reply reached the guest");
}

/// A burst fills the resolver's queue: each query of it is recorded or
/// counted as dropped, also one that is no DNS message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_dns_query_of_a_burst_is_recorded_or_counted() {
    use iii_network::observe::{Observer, read_dropped};
    const SENT: u64 = 1000;

    let dir = std::env::temp_dir().join(format!("iii-net-dns-burst-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let events = dir.join("net-events.jsonl");
    let policy = dir.join("net-policy.json");
    let observer = Observer::new(&events, &policy);
    std::fs::write(&policy, r#"{"mode":"observe"}"#).unwrap();
    let shared = Arc::new(SharedState::with_observer(2048, None, Some(observer)));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);

    let query: &[u8] = b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\
        \x09localhost\x00\x00\x01\x00\x01";
    for i in 0..SENT {
        let payload = if i == 0 { b"not dns" } else { query };
        let frame = guest_udp_frame(&config, Ipv4Addr::new(8, 8, 8, 8), 33333, 53, payload);
        shared.tx_ring.push(frame).unwrap();
    }

    let mut told = (0, 0);
    for _ in 0..1000 {
        poll_iteration(&mut state, &shared, &config, &handle);
        while shared.rx_ring.pop().is_some() {}
        let recorded = std::fs::read_to_string(&events).unwrap().lines().count() as u64;
        told = (recorded, read_dropped(&events).unwrap());
        if told.0 + told.1 >= SENT {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(told.0 > 0 && told.1 > 0, "{told:?}");
    assert_eq!(told.0 + told.1, SENT, "{told:?}");
}

/// Multiple SYN frames in a single iteration create independent connections.
#[tokio::test]
async fn poll_iteration_multiple_syns() {
    let shared = Arc::new(SharedState::new(64));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);

    for port in 50000..50003u16 {
        let syn = build_tcp_syn_frame([10, 0, 2, 2], [1, 1, 1, 1], port, 80);
        shared.tx_ring.push(syn).unwrap();
    }

    let _result = poll_iteration(&mut state, &shared, &config, &handle);

    for port in 50000..50003u16 {
        let src: std::net::SocketAddr = format!("10.0.2.2:{}", port).parse().unwrap();
        let dst: std::net::SocketAddr = "1.1.1.1:80".parse().unwrap();
        assert!(
            state.conn_tracker.has_socket_for(&src, &dst),
            "connection for port {} should exist",
            port
        );
    }
}

// ---------------------------------------------------------------------------
// MOT-3966: wake-pipe reliability soak
// ---------------------------------------------------------------------------

/// The rx_wake pipe must never accumulate bytes across a long-lived VM's
/// traffic: the msb_krun NetWorker epolls it EDGE_TRIGGERED and never reads
/// it, so an ever-filling pipe eventually swallows every wake (16 KiB budget
/// on macOS) and host→guest delivery dies permanently.
#[test]
fn soak_wake_pipe_survives_100k_frames() {
    let shared = Arc::new(SharedState::new(64));
    let mut backend = SmoltcpBackend::new(shared.clone());
    let mut buf = vec![0u8; 256];
    let mut delivered = 0u32;

    for i in 0..100_000u32 {
        shared.rx_ring.push(i.to_be_bytes().to_vec()).unwrap();
        shared.rx_wake.wake();
        // Mimic msb_krun's process_rx: loop read_frame until NothingRead.
        while backend.read_frame(&mut buf).is_ok() {
            delivered += 1;
        }
    }

    assert_eq!(delivered, 100_000);

    // The pipe must end drained, not accumulating toward saturation.
    let mut b = [0u8; 512];
    // SAFETY: valid nonblocking pipe read end, local buffer.
    let n = unsafe { libc::read(shared.rx_wake.as_raw_fd(), b.as_mut_ptr().cast(), b.len()) };
    assert!(n < 0, "wake pipe accumulated {n} bytes over the soak");
}

/// Cleanup runs when last_cleanup is old enough.
#[tokio::test]
async fn poll_iteration_cleanup_runs_after_interval() {
    let shared = Arc::new(SharedState::new(64));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);

    state.last_cleanup = std::time::Instant::now() - std::time::Duration::from_secs(2);
    let old_cleanup = state.last_cleanup;

    let _result = poll_iteration(&mut state, &shared, &config, &handle);

    assert!(
        state.last_cleanup > old_cleanup,
        "last_cleanup should be updated after >= 1s elapsed"
    );
}

// ---------------------------------------------------------------------------
// MOT-3966: data-pump correctness tests with a seq-aware in-test TCP guest
// ---------------------------------------------------------------------------

/// Minimal TCP client living "inside the guest": builds checksummed
/// Ethernet/IPv4/TCP frames, answers ARP, tracks seq/ack/window, and
/// collects payload bytes the gateway sends back.
struct TestGuest {
    guest_mac: EthernetAddress,
    gateway_mac: EthernetAddress,
    guest_ip: Ipv4Addr,
    gateway_ip: Ipv4Addr,
    dst_ip: Ipv4Addr,
    src_port: u16,
    dst_port: u16,
    /// Next sequence number we send.
    seq: u32,
    /// Next byte we expect from the peer (valid once established).
    ack: u32,
    /// Peer's advertised receive window.
    peer_window: u16,
    /// Highest ack number the peer has sent (bytes of ours it has).
    peer_acked: u32,
    established: bool,
    peer_fin: bool,
    received: Vec<u8>,
    /// ACKs without SYN seen before the handshake (a challenge ACK).
    challenge_acks: u32,
    /// Answer such an ACK with a RST, like a Linux socket in SYN-SENT.
    rst_challenge_acks: bool,
}

impl TestGuest {
    fn new(config: &PollLoopConfig, dst_ip: Ipv4Addr, src_port: u16, dst_port: u16) -> Self {
        Self {
            guest_mac: EthernetAddress(config.guest_mac),
            gateway_mac: EthernetAddress(config.gateway_mac),
            guest_ip: config.guest_ipv4,
            gateway_ip: config.gateway_ipv4,
            dst_ip,
            src_port,
            dst_port,
            seq: 1000,
            ack: 0,
            peer_window: 0,
            peer_acked: 1000,
            established: false,
            peer_fin: false,
            received: Vec::new(),
            challenge_acks: 0,
            rst_challenge_acks: false,
        }
    }

    /// Bytes in flight (sent but not yet acked by the peer).
    fn in_flight(&self) -> u32 {
        self.seq.wrapping_sub(self.peer_acked)
    }

    /// Gratuitous ARP request so smoltcp learns our MAC before replying —
    /// avoids the SYN-ACK being parked on neighbor resolution.
    fn arp_announce(&self) -> Vec<u8> {
        let arp = ArpRepr::EthernetIpv4 {
            operation: ArpOperation::Request,
            source_hardware_addr: self.guest_mac,
            source_protocol_addr: self.guest_ip,
            target_hardware_addr: EthernetAddress::BROADCAST,
            target_protocol_addr: self.gateway_ip,
        };
        let eth = EthernetRepr {
            src_addr: self.guest_mac,
            dst_addr: EthernetAddress::BROADCAST,
            ethertype: EthernetProtocol::Arp,
        };
        let mut buf = vec![0u8; 14 + arp.buffer_len()];
        eth.emit(&mut EthernetFrame::new_unchecked(&mut buf));
        arp.emit(&mut ArpPacket::new_unchecked(&mut buf[14..]));
        buf
    }

    fn tcp_frame(&mut self, control: TcpControl, payload: &[u8]) -> Vec<u8> {
        let tcp = TcpRepr {
            src_port: self.src_port,
            dst_port: self.dst_port,
            control,
            seq_number: TcpSeqNumber(self.seq as i32),
            ack_number: self.established.then_some(TcpSeqNumber(self.ack as i32)),
            window_len: 65535,
            window_scale: None,
            max_seg_size: (control == TcpControl::Syn).then_some(1460),
            sack_permitted: false,
            sack_ranges: [None, None, None],
            timestamp: None,
            payload,
        };
        let ip = Ipv4Repr {
            src_addr: self.guest_ip,
            dst_addr: self.dst_ip,
            next_header: IpProtocol::Tcp,
            payload_len: tcp.buffer_len(),
            hop_limit: 64,
        };
        let eth = EthernetRepr {
            src_addr: self.guest_mac,
            dst_addr: self.gateway_mac,
            ethertype: EthernetProtocol::Ipv4,
        };

        let mut buf = vec![0u8; 14 + ip.buffer_len() + tcp.buffer_len()];
        let caps = ChecksumCapabilities::default();
        eth.emit(&mut EthernetFrame::new_unchecked(&mut buf));
        ip.emit(&mut Ipv4Packet::new_unchecked(&mut buf[14..]), &caps);
        tcp.emit(
            &mut TcpPacket::new_unchecked(&mut buf[14 + ip.buffer_len()..]),
            &self.guest_ip.into(),
            &self.dst_ip.into(),
            &caps,
        );

        self.seq = self
            .seq
            .wrapping_add(payload.len() as u32)
            .wrapping_add(matches!(control, TcpControl::Syn | TcpControl::Fin) as u32);
        buf
    }

    fn syn(&mut self) -> Vec<u8> {
        self.tcp_frame(TcpControl::Syn, &[])
    }

    /// Retransmit the initial SYN with the same ISN, like a kernel SYN
    /// retry. Only valid before any data has been sent.
    fn retransmit_syn(&mut self) -> Vec<u8> {
        let after = self.seq;
        self.seq = after.wrapping_sub(1);
        let frame = self.tcp_frame(TcpControl::Syn, &[]);
        debug_assert_eq!(self.seq, after);
        frame
    }

    fn data(&mut self, payload: &[u8]) -> Vec<u8> {
        self.tcp_frame(TcpControl::Psh, payload)
    }

    fn fin(&mut self) -> Vec<u8> {
        self.tcp_frame(TcpControl::Fin, &[])
    }

    fn pure_ack(&mut self) -> Vec<u8> {
        self.tcp_frame(TcpControl::None, &[])
    }

    /// Consume every frame the gateway emitted; update seq/ack/window state,
    /// collect payloads, and queue ARP replies / pure ACKs back into tx_ring.
    fn drain_egress(&mut self, shared: &SharedState) {
        let mut ack_due = false;

        while let Some(frame) = shared.rx_ring.pop() {
            let Ok(eth) = EthernetFrame::new_checked(&frame[..]) else {
                continue;
            };
            match eth.ethertype() {
                EthernetProtocol::Arp => {
                    let Ok(arp) = ArpPacket::new_checked(eth.payload()) else {
                        continue;
                    };
                    if arp.operation() == ArpOperation::Request {
                        let reply = ArpRepr::EthernetIpv4 {
                            operation: ArpOperation::Reply,
                            source_hardware_addr: self.guest_mac,
                            source_protocol_addr: self.guest_ip,
                            target_hardware_addr: self.gateway_mac,
                            target_protocol_addr: self.gateway_ip,
                        };
                        let eth_out = EthernetRepr {
                            src_addr: self.guest_mac,
                            dst_addr: self.gateway_mac,
                            ethertype: EthernetProtocol::Arp,
                        };
                        let mut buf = vec![0u8; 14 + reply.buffer_len()];
                        eth_out.emit(&mut EthernetFrame::new_unchecked(&mut buf));
                        reply.emit(&mut ArpPacket::new_unchecked(&mut buf[14..]));
                        shared.tx_ring.push(buf).unwrap();
                    }
                }
                EthernetProtocol::Ipv4 => {
                    let Ok(ip) = Ipv4Packet::new_checked(eth.payload()) else {
                        continue;
                    };
                    if ip.next_header() != IpProtocol::Tcp {
                        continue;
                    }
                    let (src_addr, dst_addr) = (ip.src_addr(), ip.dst_addr());
                    let Ok(tcp_pkt) = TcpPacket::new_checked(ip.payload()) else {
                        continue;
                    };
                    let Ok(tcp) = TcpRepr::parse(
                        &tcp_pkt,
                        &src_addr.into(),
                        &dst_addr.into(),
                        &ChecksumCapabilities::default(),
                    ) else {
                        continue;
                    };
                    if tcp.dst_port != self.src_port {
                        continue;
                    }

                    assert!(
                        tcp.control != TcpControl::Rst,
                        "gateway sent an unexpected RST"
                    );

                    if !self.established && tcp.control != TcpControl::Syn {
                        // SYN-SENT gets an ACK that does not ack its SYN: Linux
                        // answers <SEQ=SEG.ACK><CTL=RST> (RFC 9293 3.10.7.3).
                        self.challenge_acks += 1;
                        if let (true, Some(ack)) = (self.rst_challenge_acks, tcp.ack_number) {
                            let seq = std::mem::replace(&mut self.seq, ack.0 as u32);
                            let rst = self.tcp_frame(TcpControl::Rst, &[]);
                            self.seq = seq;
                            shared.tx_ring.push(rst).unwrap();
                        }
                        continue;
                    }
                    if let Some(ack) = tcp.ack_number {
                        self.peer_acked = ack.0 as u32;
                    }
                    self.peer_window = tcp.window_len;

                    if tcp.control == TcpControl::Syn {
                        // SYN-ACK: complete the handshake.
                        self.ack = (tcp.seq_number.0 as u32).wrapping_add(1);
                        self.established = true;
                        ack_due = true;
                    } else {
                        if !tcp.payload.is_empty() {
                            self.received.extend_from_slice(tcp.payload);
                            self.ack = self.ack.wrapping_add(tcp.payload.len() as u32);
                            ack_due = true;
                        }
                        if tcp.control == TcpControl::Fin {
                            self.peer_fin = true;
                            self.ack = self.ack.wrapping_add(1);
                            ack_due = true;
                        }
                    }
                }
                _ => {}
            }
        }

        if ack_due {
            let ack = self.pure_ack();
            shared.tx_ring.push(ack).unwrap();
        }
    }
}

/// Monotonic smoltcp clock for the proxy-less poll helper.
fn test_now() -> Instant {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    Instant::from_millis(
        EPOCH
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_millis() as i64,
    )
}

/// One poll-loop pass that does everything `poll_iteration` does for TCP
/// EXCEPT spawning real proxy tasks — new connections are returned to the
/// caller, which acts as the proxy (deterministic backpressure control).
fn poll_no_proxy(state: &mut PollLoopState) -> Vec<NewConnection> {
    let now = test_now();

    while let Some(frame) = state.device.stage_next_frame() {
        if let FrameAction::TcpSyn { src, dst } = classify_frame(frame)
            && !state.conn_tracker.has_socket_for(&src, &dst)
        {
            state
                .conn_tracker
                .create_tcp_socket(src, dst, &mut state.sockets);
        }
        state
            .iface
            .poll_ingress_single(now, &mut state.device, &mut state.sockets);
    }

    while !matches!(
        state
            .iface
            .poll_egress(now, &mut state.device, &mut state.sockets),
        PollResult::None
    ) {}

    state.conn_tracker.relay_data(&mut state.sockets);
    let new = state.conn_tracker.take_new_connections(&mut state.sockets);

    while !matches!(
        state
            .iface
            .poll_egress(now, &mut state.device, &mut state.sockets),
        PollResult::None
    ) {}

    new
}

/// S1 (MOT-3966): a full `to_proxy` channel must NOT lose bytes. Pre-fix,
/// `relay_data` dequeued from the socket (already ACKed to the guest) and
/// dropped the chunk when `try_send` failed — a permanent hole in the
/// stream. Post-fix the bytes stay in the socket buffer and the window
/// closes; everything is delivered once the channel drains.
#[tokio::test]
async fn relay_backpressure_loses_no_bytes() {
    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);

    let dst_ip = Ipv4Addr::new(93, 184, 216, 34);
    let mut guest = TestGuest::new(&config, dst_ip, 41000, 9999);

    // ARP + handshake.
    shared.tx_ring.push(guest.arp_announce()).unwrap();
    poll_no_proxy(&mut state);
    let syn = guest.syn();
    shared.tx_ring.push(syn).unwrap();
    let mut conn = None;
    for _ in 0..20 {
        let mut new = poll_no_proxy(&mut state);
        guest.drain_egress(&shared);
        if let Some(c) = new.pop() {
            conn = Some(c);
        }
        if guest.established && conn.is_some() {
            break;
        }
    }
    let NewConnection {
        mut from_smoltcp,
        to_smoltcp: _to_smoltcp,
        ..
    } = conn.expect("connection should be established and handed to the proxy");

    // Phase 1: pump data WITHOUT consuming the channel until the advertised
    // window stays closed (socket buffer full ⇒ channel full: 32 slots).
    let total: usize = 900 * 1024;
    let pattern = |i: usize| (i % 251) as u8;
    let mut sent = 0usize;
    let mut zero_window_polls = 0u32;
    let mut safety = 0u32;

    while sent < total && zero_window_polls < 5 {
        safety += 1;
        assert!(safety < 20_000, "phase 1 did not converge");

        let window = guest.peer_window as usize;
        let in_flight = guest.in_flight() as usize;
        let budget = window.saturating_sub(in_flight);
        if budget == 0 {
            poll_no_proxy(&mut state);
            guest.drain_egress(&shared);
            if guest.peer_window == 0 && guest.in_flight() == 0 {
                zero_window_polls += 1;
            }
            continue;
        }
        zero_window_polls = 0;

        let len = budget.min(1460).min(total - sent);
        let payload: Vec<u8> = (sent..sent + len).map(pattern).collect();
        let frame = guest.data(&payload);
        shared.tx_ring.push(frame).unwrap();
        sent += len;

        poll_no_proxy(&mut state);
        guest.drain_egress(&shared);
    }

    assert!(
        zero_window_polls >= 5 || sent == total,
        "expected either sustained zero-window backpressure or full send"
    );

    // Phase 2: act as the proxy — drain the channel while pumping the rest.
    let mut delivered: Vec<u8> = Vec::with_capacity(total);
    let mut idle = 0u32;
    while delivered.len() < sent || sent < total {
        while let Ok(chunk) = from_smoltcp.try_recv() {
            delivered.extend_from_slice(&chunk);
        }

        if sent < total {
            let window = guest.peer_window as usize;
            let in_flight = guest.in_flight() as usize;
            let budget = window.saturating_sub(in_flight);
            if budget > 0 {
                let len = budget.min(1460).min(total - sent);
                let payload: Vec<u8> = (sent..sent + len).map(pattern).collect();
                let frame = guest.data(&payload);
                shared.tx_ring.push(frame).unwrap();
                sent += len;
                idle = 0;
            }
        }

        poll_no_proxy(&mut state);
        guest.drain_egress(&shared);

        idle += 1;
        assert!(
            idle < 50_000,
            "phase 2 stalled: {}/{} bytes",
            delivered.len(),
            sent
        );
    }

    assert_eq!(sent, total);
    assert_eq!(
        delivered.len(),
        total,
        "bytes were lost in the relay under backpressure"
    );
    for (i, &b) in delivered.iter().enumerate() {
        assert_eq!(b, pattern(i), "stream corrupted at offset {i}");
    }
}

/// A proxy that exits with more response queued than the guest window holds
/// must not reset the guest just because the poll loop spun many times while
/// the guest was not reading: the tail must still arrive, then a clean FIN.
#[tokio::test]
async fn proxy_exit_flushes_tail_across_many_idle_polls() {
    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);
    let mut guest = TestGuest::new(&config, Ipv4Addr::new(93, 184, 216, 34), 46000, 9999);

    shared.tx_ring.push(guest.arp_announce()).unwrap();
    poll_no_proxy(&mut state);
    let syn = guest.syn();
    shared.tx_ring.push(syn).unwrap();
    let mut conn = None;
    for _ in 0..20 {
        if let Some(c) = poll_no_proxy(&mut state).pop() {
            conn = Some(c);
        }
        guest.drain_egress(&shared);
        if guest.established && conn.is_some() {
            break;
        }
    }
    let conn = conn.expect("connection should be established and handed to the proxy");

    // Queue more than the guest's 64 KiB window, then exit like a proxy
    // whose server closed: both channel ends drop.
    let pattern = |i: usize| (i % 251) as u8;
    let total = 8 * 16384;
    for c in 0..8 {
        let chunk: Vec<u8> = (c * 16384..(c + 1) * 16384).map(pattern).collect();
        conn.to_smoltcp.try_send(chunk.into()).unwrap();
    }
    drop(conn);

    // The guest stalls (reads nothing) across many loop wakeups.
    for _ in 0..200 {
        poll_no_proxy(&mut state);
    }

    for _ in 0..2000 {
        if guest.peer_fin {
            break;
        }
        guest.drain_egress(&shared);
        poll_no_proxy(&mut state);
    }
    assert!(guest.peer_fin, "the gateway never finished the close");
    assert_eq!(guest.received.len(), total, "response tail was cut short");
    for (i, &b) in guest.received.iter().enumerate() {
        assert_eq!(b, pattern(i), "stream corrupted at offset {i}");
    }
}

/// Poll + let proxy tasks run, until `done` or the deadline expires.
async fn pump_until(
    state: &mut PollLoopState,
    shared: &Arc<SharedState>,
    config: &PollLoopConfig,
    handle: &tokio::runtime::Handle,
    guest: &mut TestGuest,
    mut done: impl FnMut(&TestGuest, &PollLoopState) -> bool,
    what: &str,
) {
    for _ in 0..2000 {
        poll_iteration(state, shared, config, handle);
        guest.drain_egress(shared);
        if done(guest, state) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    panic!("timed out waiting for: {what}");
}

/// S2+S3 (MOT-3966): a guest that sends ACK+request+FIN inside ONE poll
/// batch is first observed past Established (CloseWait). The proxy must
/// still spawn, deliver the request, propagate the FIN to the server (EOF),
/// relay the response back, and the tracker entry must be reaped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fast_closing_connection_still_proxied_and_reaped() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut sock, _) = listener.accept().unwrap();
        let mut req = Vec::new();
        // Returns only on EOF — requires the guest FIN to be propagated.
        sock.read_to_end(&mut req).unwrap();
        sock.write_all(b"pong").unwrap();
        req
    });

    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);

    // dst = gateway ⇒ the proxy rewrites to 127.0.0.1:port.
    let mut guest = TestGuest::new(&config, config.gateway_ipv4, 42000, port);

    shared.tx_ring.push(guest.arp_announce()).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);

    // SYN → SYN-ACK.
    let syn = guest.syn();
    shared.tx_ring.push(syn).unwrap();
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest,
        |g, _| g.established,
        "handshake",
    )
    .await;

    // Drop the handshake ACK, request, and FIN into ONE batch: the tracker
    // first sees this socket in CloseWait.
    let ack = guest.pure_ack();
    let data = guest.data(b"ping");
    let fin = guest.fin();
    shared.tx_ring.push(ack).unwrap();
    shared.tx_ring.push(data).unwrap();
    shared.tx_ring.push(fin).unwrap();

    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest,
        |g, _| g.received == b"pong" && g.peer_fin,
        "response + FIN from the gateway",
    )
    .await;

    let req = server.join().unwrap();
    assert_eq!(req, b"ping", "server must receive the request bytes");

    // The connection must be fully reaped (socket Closed, key released).
    let src: std::net::SocketAddr = format!("{}:42000", config.guest_ipv4).parse().unwrap();
    let dst: std::net::SocketAddr = format!("{}:{}", config.gateway_ipv4, port).parse().unwrap();
    state.last_cleanup = std::time::Instant::now() - std::time::Duration::from_secs(2);
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest,
        |_, s| !s.conn_tracker.has_socket_for(&src, &dst),
        "connection reaped after close",
    )
    .await;
}

/// S3 (MOT-3966): guest half-close on a long-lived connection reaches the
/// server as EOF while the response path stays open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn guest_fin_propagates_as_server_eof() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (eof_tx, eof_rx) = std::sync::mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4];
        sock.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ping");
        // Next read must observe EOF once the guest FINs.
        let n = sock.read(&mut [0u8; 16]).unwrap();
        assert_eq!(n, 0, "expected EOF from the propagated guest FIN");
        eof_tx.send(()).unwrap();
        sock.write_all(b"pong").unwrap();
    });

    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);
    let mut guest = TestGuest::new(&config, config.gateway_ipv4, 43000, port);

    shared.tx_ring.push(guest.arp_announce()).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);

    let syn = guest.syn();
    shared.tx_ring.push(syn).unwrap();
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest,
        |g, _| g.established,
        "handshake",
    )
    .await;

    let data = guest.data(b"ping");
    shared.tx_ring.push(data).unwrap();

    // Let the request flow, then half-close from the guest.
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest,
        |g, _| g.in_flight() == 0,
        "request acked",
    )
    .await;
    let fin = guest.fin();
    shared.tx_ring.push(fin).unwrap();

    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest,
        |g, _| g.received == b"pong",
        "response after half-close",
    )
    .await;

    eof_rx
        .recv_timeout(std::time::Duration::from_secs(1))
        .expect("server never observed EOF — guest FIN was not propagated");
    server.join().unwrap();
}

/// MOT-3966 first-boot wedge repro: the engine's listener isn't up yet when
/// the guest first dials, so the proxy dial is REFUSED and the stack closes
/// the guest connection. The guest then reconnects from the SAME source port
/// (Linux reuses the ephemeral port for the same destination once the prior
/// socket is closed). The stale tracker entry pins the (src,dst) key, the
/// retry SYN is swallowed by the lingering smoltcp socket, and — the field
/// wedge — once the connection finally establishes, its bytes must still
/// reach the (now-listening) server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refused_dial_then_same_port_reconnect_delivers_data() {
    // Reserve a port with no listener: bind, capture, drop. The first dial
    // gets ECONNREFUSED, exactly like the engine's listener racing VM spawn.
    let placeholder = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = placeholder.local_addr().unwrap().port();
    drop(placeholder);

    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);

    const SRC_PORT: u16 = 44100;

    // --- Attempt A: establishes guest-side, proxy dial refused, stack
    // closes toward the guest, guest completes the close handshake. ---
    let mut guest_a = TestGuest::new(&config, config.gateway_ipv4, SRC_PORT, port);
    shared.tx_ring.push(guest_a.arp_announce()).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);

    let syn = guest_a.syn();
    shared.tx_ring.push(syn).unwrap();
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_a,
        |g, _| g.established,
        "attempt A handshake",
    )
    .await;

    // Guest ships its request immediately (the WS upgrade in the field).
    let ack = guest_a.pure_ack();
    let data = guest_a.data(b"attempt-a upgrade");
    shared.tx_ring.push(ack).unwrap();
    shared.tx_ring.push(data).unwrap();

    // Refused dial → proxy dies → relay closes → guest sees FIN.
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_a,
        |g, _| g.peer_fin,
        "FIN from refused dial",
    )
    .await;
    // Guest closes too (its FIN), mirroring the app closing on EOF.
    let fin = guest_a.fin();
    shared.tx_ring.push(fin).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);
    guest_a.drain_egress(&shared);

    // --- Engine "comes up": bind the real listener now. ---
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let server = std::thread::spawn(move || {
        use std::io::Read;
        let (mut sock, _) = listener.accept().unwrap();
        let mut req = Vec::new();
        sock.read_to_end(&mut req).unwrap();
        req
    });

    // --- Attempt B: same (src,dst) tuple, like Linux port reuse. ---
    let mut guest_b = TestGuest::new(&config, config.gateway_ipv4, SRC_PORT, port);
    // Fresh kernel connection: a new (random) ISN, unrelated to attempt A's.
    guest_b.seq = 900_000;
    guest_b.peer_acked = 900_000;
    let syn = guest_b.syn();
    shared.tx_ring.push(syn).unwrap();

    // Drive with SYN retransmits like a real kernel. The new SYN retires
    // attempt A's socket once it is finished, so a retry at most is needed;
    // the deadline only bounds a regression.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut next_retransmit = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while !guest_b.established {
        assert!(
            std::time::Instant::now() < deadline,
            "attempt B never established: retry SYN swallowed forever"
        );
        // Force cleanup cadence like the real loop.
        state.last_cleanup = std::time::Instant::now() - std::time::Duration::from_secs(2);
        poll_iteration(&mut state, &shared, &config, &handle);
        guest_b.drain_egress(&shared);
        if std::time::Instant::now() >= next_retransmit && !guest_b.established {
            let rt = guest_b.retransmit_syn();
            shared.tx_ring.push(rt).unwrap();
            next_retransmit = std::time::Instant::now() + std::time::Duration::from_secs(1);
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    // The wedge: these bytes must reach the server.
    let ack = guest_b.pure_ack();
    let data = guest_b.data(b"attempt-b upgrade");
    shared.tx_ring.push(ack).unwrap();
    shared.tx_ring.push(data).unwrap();
    let fin_deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut sent_fin = false;
    loop {
        assert!(
            std::time::Instant::now() < fin_deadline,
            "attempt B data was never delivered/acked (the MOT-3966 wedge)"
        );
        poll_iteration(&mut state, &shared, &config, &handle);
        guest_b.drain_egress(&shared);
        if guest_b.in_flight() == 0 && !sent_fin {
            // Data acked — close so the server's read_to_end returns.
            let fin = guest_b.fin();
            shared.tx_ring.push(fin).unwrap();
            sent_fin = true;
        }
        if sent_fin && guest_b.peer_fin {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    let req = server.join().unwrap();
    assert_eq!(
        req, b"attempt-b upgrade",
        "server must receive attempt B's bytes"
    );
}

/// The states of the stack's TCP sockets.
fn tcp_states(state: &PollLoopState) -> Vec<tcp::State> {
    state
        .sockets
        .iter()
        .filter_map(|(_, socket)| match socket {
            smoltcp::socket::Socket::Tcp(tcp) => Some(tcp.state()),
            _ => None,
        })
        .collect()
}

/// A local listener that answers each connection with `reply` (then EOF),
/// reads until the guest's EOF, and sends what it read on the channel.
fn reply_server(reply: &'static [u8]) -> (u16, std::sync::mpsc::Receiver<Vec<u8>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                use std::io::{Read, Write};
                if !reply.is_empty() {
                    let _ = stream.write_all(reply);
                    let _ = stream.shutdown(std::net::Shutdown::Write);
                }
                let mut got = Vec::new();
                let _ = stream.read_to_end(&mut got);
                let _ = tx.send(got);
            });
        }
    });
    (port, rx)
}

/// Send the SYN of `guest` and retry it every 20 ms, like a kernel SYN
/// retry, until the handshake is done; panic after `limit`.
async fn connect_with_retries(
    state: &mut PollLoopState,
    shared: &Arc<SharedState>,
    config: &PollLoopConfig,
    handle: &tokio::runtime::Handle,
    guest: &mut TestGuest,
    limit: std::time::Duration,
    what: &str,
) {
    let deadline = std::time::Instant::now() + limit;
    let syn = guest.syn();
    shared.tx_ring.push(syn).unwrap();
    loop {
        for _ in 0..10 {
            poll_iteration(state, shared, config, handle);
            // Panics on a RST.
            guest.drain_egress(shared);
            if guest.established {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        assert!(std::time::Instant::now() < deadline, "{what}: no SYN-ACK");
        let syn = guest.retransmit_syn();
        shared.tx_ring.push(syn).unwrap();
    }
}

/// A new kernel connection on the same tuple as `old`: a new ISN.
fn same_port_again(config: &PollLoopConfig, old: &TestGuest) -> TestGuest {
    let mut guest = TestGuest::new(config, old.dst_ip, old.src_port, old.dst_port);
    guest.seq = old.seq.wrapping_add(700_000);
    guest.peer_acked = guest.seq;
    guest
}

/// Soak case 92: a guest reuses a source port as soon as its own side of
/// the old connection is closed. Here the guest reset the old connection and
/// its proxy ended, so its socket is Closed but still tracked until the next
/// cleanup (at most 1 s later). The SYN of the new connection on that pair
/// must get a SYN-ACK, not a RST: the guest's connect failed with
/// ECONNREFUSED on an allowed destination.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_port_syn_while_old_socket_closed_is_not_reset() {
    let (port, uploads) = reply_server(b"hi");
    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);
    let mut guest_a = TestGuest::new(&config, config.gateway_ipv4, 46100, port);
    let src = std::net::SocketAddr::from((config.guest_ipv4, 46100));
    let dst = std::net::SocketAddr::from((config.gateway_ipv4, port));

    shared.tx_ring.push(guest_a.arp_announce()).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);
    let syn = guest_a.syn();
    shared.tx_ring.push(syn).unwrap();
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_a,
        |g, _| g.received == b"hi",
        "attempt A reply (its proxy runs)",
    )
    .await;

    // No cleanup from here on: the closed socket stays tracked.
    let rst = guest_a.tcp_frame(TcpControl::Rst, &[]);
    shared.tx_ring.push(rst).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while uploads.try_recv().is_err() {
        assert!(
            std::time::Instant::now() < deadline,
            "the server never saw attempt A end"
        );
        state.last_cleanup = std::time::Instant::now();
        poll_iteration(&mut state, &shared, &config, &handle);
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    // The proxy task ends once the server closed.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    state.last_cleanup = std::time::Instant::now();
    poll_iteration(&mut state, &shared, &config, &handle);
    while shared.rx_ring.pop().is_some() {}
    assert_eq!(tcp_states(&state), vec![tcp::State::Closed]);
    assert!(state.conn_tracker.has_socket_for(&src, &dst));

    let mut guest_b = same_port_again(&config, &guest_a);
    let syn = guest_b.syn();
    shared.tx_ring.push(syn).unwrap();
    for _ in 0..5 {
        state.last_cleanup = std::time::Instant::now();
        poll_iteration(&mut state, &shared, &config, &handle);
        // Panics on a RST.
        guest_b.drain_egress(&shared);
        if guest_b.established {
            break;
        }
    }
    assert!(guest_b.established, "the SYN of attempt B got no SYN-ACK");
}

/// Attempt A closed by the server first: the guest's side is closed, the
/// stack holds TIME-WAIT. Returns attempt A once its socket is in TIME-WAIT
/// and its proxy has ended (the server saw the guest's EOF).
async fn server_closed_first(
    state: &mut PollLoopState,
    shared: &Arc<SharedState>,
    config: &PollLoopConfig,
    handle: &tokio::runtime::Handle,
    mut guest: TestGuest,
    uploads: &std::sync::mpsc::Receiver<Vec<u8>>,
) -> TestGuest {
    let syn = guest.syn();
    shared.tx_ring.push(syn).unwrap();
    pump_until(
        state,
        shared,
        config,
        handle,
        &mut guest,
        |g, _| g.peer_fin && g.received == b"bye",
        "attempt A reply and server FIN",
    )
    .await;
    let fin = guest.fin();
    shared.tx_ring.push(fin).unwrap();
    pump_until(
        state,
        shared,
        config,
        handle,
        &mut guest,
        |_, s| tcp_states(s).contains(&tcp::State::TimeWait),
        "attempt A in TIME-WAIT",
    )
    .await;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while uploads.try_recv().is_err() {
        assert!(
            std::time::Instant::now() < deadline,
            "the server never saw attempt A end"
        );
        poll_iteration(state, shared, config, handle);
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    // The proxy task ends right after its half-close.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    poll_iteration(state, shared, config, handle);
    guest.drain_egress(shared);
    guest
}

/// The same port reuse while the old socket is in TIME-WAIT (10 s in
/// smoltcp): the new SYN must open a new connection at once (a retry at
/// most, while the old proxy task ends), not wait for TIME-WAIT to end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_port_syn_during_time_wait_opens_a_new_connection() {
    let (port, uploads) = reply_server(b"bye");
    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);
    let guest_a = TestGuest::new(&config, config.gateway_ipv4, 46200, port);
    shared.tx_ring.push(guest_a.arp_announce()).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);
    let guest_a =
        server_closed_first(&mut state, &shared, &config, &handle, guest_a, &uploads).await;

    let mut guest_b = same_port_again(&config, &guest_a);
    connect_with_retries(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_b,
        std::time::Duration::from_secs(2),
        "attempt B during TIME-WAIT",
    )
    .await;
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_b,
        |g, _| g.peer_fin && g.received == b"bye",
        "attempt B reply from the server",
    )
    .await;
}

/// A TIME-WAIT socket whose proxy still relays the guest's last bytes is not
/// retired: when the server half-closed first, the guest's upload and FIN
/// can reach the stack in the same batch as the SYN of a new connection on
/// that port. The upload must still reach the server, and the new
/// connection opens once the old proxy has ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_port_syn_keeps_time_wait_until_its_upload_is_relayed() {
    let (port, uploads) = reply_server(b"bye");
    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);
    let mut guest_a = TestGuest::new(&config, config.gateway_ipv4, 46250, port);
    shared.tx_ring.push(guest_a.arp_announce()).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);
    let syn = guest_a.syn();
    shared.tx_ring.push(syn).unwrap();
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_a,
        |g, _| g.peer_fin && g.received == b"bye",
        "attempt A reply and server FIN",
    )
    .await;

    // One batch: A's upload and FIN (TIME-WAIT), then B's SYN on that port.
    let data = guest_a.data(b"upload-a");
    let fin = guest_a.fin();
    let mut guest_b = same_port_again(&config, &guest_a);
    let syn = guest_b.syn();
    for frame in [data, fin, syn] {
        shared.tx_ring.push(frame).unwrap();
    }
    poll_iteration(&mut state, &shared, &config, &handle);
    // B's next SYNs are retries of that one (same ISN).
    guest_b.seq = guest_b.seq.wrapping_sub(1);
    connect_with_retries(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_b,
        std::time::Duration::from_secs(2),
        "attempt B after A's upload",
    )
    .await;

    let got = uploads
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the server saw attempt A end");
    assert_eq!(got, b"upload-a", "attempt A's upload was cut short");
}

/// A server that answers a request `slow` only after `hold` (with `old`),
/// and any other request at once (with `new`). It sends each request it
/// reads on the channel.
fn slow_then_fast_server(hold: std::time::Duration) -> (u16, std::sync::mpsc::Receiver<Vec<u8>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                use std::io::{Read, Write};
                let mut buf = [0u8; 64];
                let n = stream.read(&mut buf).unwrap_or(0);
                let _ = tx.send(buf[..n].to_vec());
                if &buf[..n] == b"slow" {
                    std::thread::sleep(hold);
                    let _ = stream.write_all(b"old");
                } else {
                    let _ = stream.write_all(b"new");
                }
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let _ = stream.read_to_end(&mut Vec::new());
            });
        }
    });
    (port, rx)
}

/// The guest resets a connection whose server has not answered yet (a
/// client timeout or a cancel): the socket is Closed, but its proxy still
/// waits on the server. The guest has no TIME-WAIT after a RST, so it can
/// reuse the port at once. That SYN must get a SYN-ACK, not a RST from the
/// Closed socket (ECONNREFUSED on an allowed destination), and the new
/// connection must get only its own reply.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_port_syn_after_a_guest_reset_with_a_live_proxy_is_not_reset() {
    let (port, requests) = slow_then_fast_server(std::time::Duration::from_secs(3));
    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);
    let mut guest_a = TestGuest::new(&config, config.gateway_ipv4, 46300, port);
    let src = std::net::SocketAddr::from((config.guest_ipv4, 46300));
    let dst = std::net::SocketAddr::from((config.gateway_ipv4, port));

    shared.tx_ring.push(guest_a.arp_announce()).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);
    let syn = guest_a.syn();
    shared.tx_ring.push(syn).unwrap();
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_a,
        |g, _| g.established,
        "attempt A handshake",
    )
    .await;
    let data = guest_a.data(b"slow");
    shared.tx_ring.push(data).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while requests.try_recv().is_err() {
        assert!(
            std::time::Instant::now() < deadline,
            "the server never got attempt A's request"
        );
        poll_iteration(&mut state, &shared, &config, &handle);
        guest_a.drain_egress(&shared);
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }

    // No cleanup from here on: the Closed socket stays tracked.
    let rst = guest_a.tcp_frame(TcpControl::Rst, &[]);
    shared.tx_ring.push(rst).unwrap();
    state.last_cleanup = std::time::Instant::now();
    poll_iteration(&mut state, &shared, &config, &handle);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    state.last_cleanup = std::time::Instant::now();
    poll_iteration(&mut state, &shared, &config, &handle);
    while shared.rx_ring.pop().is_some() {}
    assert_eq!(tcp_states(&state), vec![tcp::State::Closed]);
    assert!(state.conn_tracker.has_socket_for(&src, &dst));

    let mut guest_b = same_port_again(&config, &guest_a);
    let syn = guest_b.syn();
    shared.tx_ring.push(syn).unwrap();
    for _ in 0..5 {
        state.last_cleanup = std::time::Instant::now();
        poll_iteration(&mut state, &shared, &config, &handle);
        // Panics on a RST.
        guest_b.drain_egress(&shared);
        if guest_b.established {
            break;
        }
    }
    assert!(guest_b.established, "the SYN of attempt B got no SYN-ACK");

    let data = guest_b.data(b"get");
    let fin = guest_b.fin();
    for frame in [data, fin] {
        shared.tx_ring.push(frame).unwrap();
    }
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_b,
        |g, _| g.peer_fin,
        "attempt B reply from the server",
    )
    .await;
    assert_eq!(
        guest_b.received, b"new",
        "attempt B got another flow's data"
    );
}

/// smoltcp drops a pure SYN on a TIME-WAIT socket with no reply (it checks
/// for an ACK before the window, so no challenge ACK): a guest whose SYN
/// reaches such a socket waits for its own SYN retry.
#[tokio::test]
async fn pure_syn_on_a_time_wait_socket_gets_no_reply() {
    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);
    let dst_ip = Ipv4Addr::new(93, 184, 216, 34);
    let mut guest_a = TestGuest::new(&config, dst_ip, 41500, 9999);
    shared.tx_ring.push(guest_a.arp_announce()).unwrap();
    poll_no_proxy(&mut state);
    let syn = guest_a.syn();
    shared.tx_ring.push(syn).unwrap();
    let mut conn = None;
    for _ in 0..20 {
        conn = conn.or(poll_no_proxy(&mut state).pop());
        guest_a.drain_egress(&shared);
        if guest_a.established && conn.is_some() {
            break;
        }
    }
    let proxy = conn.expect("attempt A handed to the proxy");
    // Server reply, then EOF: the stack closes first.
    proxy
        .to_smoltcp
        .try_send(bytes::Bytes::from_static(b"bye"))
        .unwrap();
    proxy.to_smoltcp.try_send(bytes::Bytes::new()).unwrap();
    for _ in 0..50 {
        poll_no_proxy(&mut state);
        guest_a.drain_egress(&shared);
        if guest_a.peer_fin {
            break;
        }
    }
    assert!(guest_a.peer_fin, "no FIN from the stack");
    let fin = guest_a.fin();
    shared.tx_ring.push(fin).unwrap();
    for _ in 0..5 {
        poll_no_proxy(&mut state);
        guest_a.drain_egress(&shared);
    }
    assert_eq!(tcp_states(&state), vec![tcp::State::TimeWait]);
    while shared.rx_ring.pop().is_some() {}

    // This helper has no retire step: the SYN reaches the TIME-WAIT socket.
    let mut guest_b = same_port_again(&config, &guest_a);
    let syn = guest_b.syn();
    shared.tx_ring.push(syn).unwrap();
    poll_no_proxy(&mut state);
    assert!(
        shared.rx_ring.pop().is_none(),
        "the stack answered a SYN in TIME-WAIT"
    );
    assert_eq!(tcp_states(&state), vec![tcp::State::TimeWait]);
}

/// The SYN of a new connection reaches the TIME-WAIT socket of the old one
/// while its proxy still relays (same batch as the old upload and FIN), so
/// it is not retired. smoltcp drops a pure SYN in a synchronized state; if
/// it sent a challenge ACK instead, a Linux guest would answer with a RST
/// (modeled here). Linux retries the SYN after 1 s, with the cleanup not yet
/// run: the retry must connect.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_port_syn_in_time_wait_then_a_linux_retry_after_one_second_connects() {
    let (port, uploads) = reply_server(b"bye");
    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);
    let mut guest_a = TestGuest::new(&config, config.gateway_ipv4, 46350, port);
    shared.tx_ring.push(guest_a.arp_announce()).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);
    let syn = guest_a.syn();
    shared.tx_ring.push(syn).unwrap();
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_a,
        |g, _| g.peer_fin && g.received == b"bye",
        "attempt A reply and server FIN",
    )
    .await;

    let data = guest_a.data(b"upload-a");
    let fin = guest_a.fin();
    let mut guest_b = same_port_again(&config, &guest_a);
    guest_b.rst_challenge_acks = true;
    let syn = guest_b.syn();
    for frame in [data, fin, syn] {
        shared.tx_ring.push(frame).unwrap();
    }
    state.last_cleanup = std::time::Instant::now();
    poll_iteration(&mut state, &shared, &config, &handle);
    assert!(
        tcp_states(&state).contains(&tcp::State::TimeWait),
        "attempt A not in TIME-WAIT when B's SYN came"
    );
    // The ACK of A's FIN is A's (B would take it for a challenge ACK).
    guest_a.drain_egress(&shared);
    // The poll loop wakes at least each 100 ms; the cleanup has not run yet.
    let retry_at = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while std::time::Instant::now() < retry_at {
        state.last_cleanup = std::time::Instant::now();
        poll_iteration(&mut state, &shared, &config, &handle);
        // Panics on a RST.
        guest_b.drain_egress(&shared);
        assert!(!guest_b.established, "SYN-ACK before the retry");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    // On a slow runner A's proxy may outlive that second: wait for it.
    let got = uploads
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the server saw attempt A end");
    assert_eq!(got, b"upload-a", "attempt A's upload was cut short");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    let syn = guest_b.retransmit_syn();
    shared.tx_ring.push(syn).unwrap();
    for _ in 0..5 {
        state.last_cleanup = std::time::Instant::now();
        poll_iteration(&mut state, &shared, &config, &handle);
        // Panics on a RST.
        guest_b.drain_egress(&shared);
        if guest_b.established {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    assert!(
        guest_b.established,
        "the 1 s retry of attempt B got no SYN-ACK"
    );
}

/// The socket that served a pair can be tracked under another key: a
/// listener left by a guest-reset handshake takes the next SYN on its
/// endpoint. The new SYN on that pair must still retire it once finished.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_port_syn_retires_a_socket_tracked_under_another_key() {
    let (port, uploads) = reply_server(b"bye");
    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);

    // X resets its handshake: its listener goes back to Listen, still
    // tracked under X's key.
    let mut guest_x = TestGuest::new(&config, config.gateway_ipv4, 46270, port);
    shared.tx_ring.push(guest_x.arp_announce()).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);
    let syn = guest_x.syn();
    shared.tx_ring.push(syn).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);
    while shared.rx_ring.pop().is_some() {}
    let rst = guest_x.tcp_frame(TcpControl::Rst, &[]);
    shared.tx_ring.push(rst).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);
    assert_eq!(tcp_states(&state), vec![tcp::State::Listen]);

    // Y's SYN goes to X's listener (the first on the endpoint); Y's own
    // listener stays in Listen.
    let guest_y = TestGuest::new(&config, config.gateway_ipv4, 46271, port);
    let guest_y =
        server_closed_first(&mut state, &shared, &config, &handle, guest_y, &uploads).await;
    let y = std::net::SocketAddr::from((config.guest_ipv4, 46271));
    let dst = std::net::SocketAddr::from((config.gateway_ipv4, port));
    assert!(state.conn_tracker.has_socket_for(&y, &dst));
    let mut states = tcp_states(&state);
    states.sort_by_key(|s| format!("{s:?}"));
    assert_eq!(states, vec![tcp::State::Listen, tcp::State::TimeWait]);

    let mut guest_z = same_port_again(&config, &guest_y);
    connect_with_retries(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_z,
        std::time::Duration::from_secs(2),
        "a new connection on Y's port",
    )
    .await;
}

/// TIME-WAIT sockets do not hold the connection limit: at the limit, a new
/// SYN takes the place of a finished connection instead of getting a RST (a
/// guest that opened more than 256 short connections in 10 s had every
/// further connect fail with ECONNREFUSED).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn time_wait_sockets_do_not_hold_the_connection_limit() {
    let (port, uploads) = reply_server(b"bye");
    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);
    state.conn_tracker = ConnectionTracker::new(Some(1));
    let guest_a = TestGuest::new(&config, config.gateway_ipv4, 46300, port);
    shared.tx_ring.push(guest_a.arp_announce()).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);
    server_closed_first(&mut state, &shared, &config, &handle, guest_a, &uploads).await;

    // Another source port, while the one slot is in TIME-WAIT.
    let mut guest_b = TestGuest::new(&config, config.gateway_ipv4, 46301, port);
    connect_with_retries(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_b,
        std::time::Duration::from_secs(2),
        "attempt B at the limit",
    )
    .await;
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest_b,
        |g, _| g.peer_fin && g.received == b"bye",
        "attempt B reply from the server",
    )
    .await;
}

/// A server that half-closes first (reply, then EOF) must still receive
/// what the guest sends afterwards: the guest gets the reply and a FIN, and
/// its later bytes and FIN still reach the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn server_half_close_keeps_guest_upload_flowing() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut sock, _) = listener.accept().unwrap();
        sock.write_all(b"bye").unwrap();
        sock.shutdown(std::net::Shutdown::Write).unwrap();
        let mut req = Vec::new();
        sock.read_to_end(&mut req).unwrap();
        req
    });

    let shared = Arc::new(SharedState::new(2048));
    let config = test_config();
    let handle = tokio::runtime::Handle::current();
    let mut state = build_state(&shared, &config, &handle);
    let mut guest = TestGuest::new(&config, config.gateway_ipv4, 45000, port);

    shared.tx_ring.push(guest.arp_announce()).unwrap();
    poll_iteration(&mut state, &shared, &config, &handle);
    let syn = guest.syn();
    shared.tx_ring.push(syn).unwrap();
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest,
        |g, _| g.established,
        "handshake",
    )
    .await;

    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest,
        |g, _| g.received == b"bye" && g.peer_fin,
        "server reply + FIN",
    )
    .await;

    let data = guest.data(b"after-eof");
    shared.tx_ring.push(data).unwrap();
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest,
        |g, _| g.in_flight() == 0,
        "post-EOF upload acked",
    )
    .await;
    let fin = guest.fin();
    shared.tx_ring.push(fin).unwrap();
    pump_until(
        &mut state,
        &shared,
        &config,
        &handle,
        &mut guest,
        |_, _| server.is_finished(),
        "server sees guest EOF",
    )
    .await;

    assert_eq!(
        server.join().unwrap(),
        b"after-eof",
        "bytes sent after server EOF must reach the server"
    );
}

// Network-layer acceptance only: drive the same poll loop as an ordinary guest,
// with a prepared policy and a local journal, not a managed worker or real VM.
mod sealed_network {
    use super::*;
    use hickory_proto::op::{Message, Query, ResponseCode};
    use hickory_proto::rr::{Name, RData, RecordType};
    use hickory_proto::serialize::binary::{BinDecodable, BinEncodable};
    use iii_network::seal::{SealBreach, SealJournal, SealPolicy, SealRun, SealedNetwork};
    use serde_json::{from_value, json, to_value};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, UdpSocket};
    use tokio::time::timeout;

    const SERVICE: &str = "service.localhost";
    /// Declared too, but the host's resolver has no address for it.
    const MISSING: &str = "missing.localhost";
    /// TEST-NET-3, never dialled: a name never pins host loopback, which only
    /// the gateway grant reaches.
    const SERVICE_PIN: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 9);
    const DEADLINE: Duration = Duration::from_secs(5);

    fn prepared(grants: &[(&str, u16)]) -> (Arc<SharedState>, SealRun, Arc<SealJournal>) {
        let run: SealRun = from_value(json!({
            "vm_id": "echo-fixture", "instance": 3, "seal_id": "00000000000040008000000000000001"
        }))
        .unwrap();
        let journal = Arc::new(SealJournal::new(run.clone(), 8).unwrap());
        let destinations: Vec<_> = grants
            .iter()
            .map(|(host, port)| from_value(json!({ "host": host, "port": port })).unwrap())
            .collect();
        let policy = SealPolicy::compile(&destinations, |name| {
            Ok(match name {
                SERVICE => vec![SERVICE_PIN.into()],
                MISSING => vec![],
                other => panic!("{other} is not declared"),
            })
        })
        .unwrap();
        let seal = SealedNetwork::new(policy, journal.clone());
        let shared = Arc::new(SharedState::with_seal(2048, Arc::new(seal)));
        (shared, run, journal)
    }

    async fn assert_refusal(
        notices: &mut tokio::sync::broadcast::Receiver<SealBreach>,
        journal: &SealJournal,
        run: &SealRun,
        host: &str,
        port: u16,
    ) {
        let notice = timeout(DEADLINE, notices.recv())
            .await
            .expect("refusal notice")
            .unwrap();
        let notice = to_value(notice).unwrap();
        let at_ms = notice["event"]["at_ms"].as_u64().expect("event timestamp");
        let event = json!({ "sequence": 1, "at_ms": at_ms, "host": host, "port": port });
        assert_eq!(notice, json!({ "run": run, "event": event }));
        assert_eq!(
            to_value(journal.snapshot(run, 0).unwrap()).unwrap(),
            json!({ "run": run, "events": [event], "next": 1, "dropped": 0 })
        );
    }

    #[tokio::test]
    async fn tcp_gateway_echo_and_unlisted_port_notice() {
        let echo = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = echo.local_addr().unwrap().port();
        let unlisted = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        unlisted.set_nonblocking(true).unwrap();
        let refused_port = unlisted.local_addr().unwrap().port();
        let config = test_config();
        let host = config.gateway_ipv4.to_string();
        let (shared, run, journal) = prepared(&[(&host, port)]);
        let mut notices = journal.subscribe();
        let handle = tokio::runtime::Handle::current();
        let mut state = build_state(&shared, &config, &handle);
        let mut guest = TestGuest::new(&config, config.gateway_ipv4, 42000, port);

        let server = async {
            let (mut stream, _) = echo.accept().await.unwrap();
            let mut buf = [0; 4];
            stream.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"echo");
            stream.write_all(&buf).await.unwrap();
        };
        let client = async {
            shared.tx_ring.push(guest.arp_announce()).unwrap();
            shared.tx_ring.push(guest.syn()).unwrap();
            pump_until(
                &mut state,
                &shared,
                &config,
                &handle,
                &mut guest,
                |g, _| g.established,
                "handshake",
            )
            .await;
            shared.tx_ring.push(guest.data(b"echo")).unwrap();
            pump_until(
                &mut state,
                &shared,
                &config,
                &handle,
                &mut guest,
                |g, _| g.received == b"echo",
                "echo bytes",
            )
            .await;
        };
        timeout(DEADLINE, async { tokio::join!(server, client) })
            .await
            .expect("TCP echo round trip");

        let mut refused = TestGuest::new(&config, config.gateway_ipv4, 42001, refused_port);
        shared.tx_ring.push(refused.syn()).unwrap();
        let result = poll_iteration(&mut state, &shared, &config, &handle);
        assert_eq!(result.new_connections, 0, "no TCP proxy started");
        assert!(!state.conn_tracker.has_socket_for(
            &(config.guest_ipv4, 42001).into(),
            &(config.gateway_ipv4, refused_port).into()
        ));
        assert_refusal(&mut notices, &journal, &run, &host, refused_port).await;
        assert_eq!(
            unlisted.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    // Send one ordinary datagram and wait for its addressed reply. In particular,
    // a dropped DNS request must not be mistaken for a negative DNS answer.
    async fn udp_exchange(
        state: &mut PollLoopState,
        shared: &Arc<SharedState>,
        config: &PollLoopConfig,
        dst: Ipv4Addr,
        port: u16,
        payload: &[u8],
    ) -> Vec<u8> {
        const SOURCE: u16 = 33333;
        let handle = tokio::runtime::Handle::current();
        shared
            .tx_ring
            .push(guest_udp_frame(config, dst, SOURCE, port, payload))
            .unwrap();
        timeout(DEADLINE, async {
            loop {
                poll_iteration(state, shared, config, &handle);
                while let Some(frame) = shared.rx_ring.pop() {
                    let eth = EthernetFrame::new_checked(&frame[..]).unwrap();
                    if eth.ethertype() != EthernetProtocol::Ipv4 {
                        continue;
                    }
                    let ip = Ipv4Packet::new_checked(eth.payload()).unwrap();
                    assert_eq!(ip.next_header(), IpProtocol::Udp);
                    let udp = UdpPacket::new_checked(ip.payload()).unwrap();
                    assert_eq!((ip.src_addr(), udp.src_port()), (dst, port));
                    assert_eq!((ip.dst_addr(), udp.dst_port()), (config.guest_ipv4, SOURCE));
                    return udp.payload().to_vec();
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("addressed guest UDP reply")
    }

    #[tokio::test]
    async fn udp_uses_only_the_prepared_dns_answer_and_port() {
        let echo = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = echo.local_addr().unwrap().port();
        let unlisted = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let refused_port = unlisted.local_addr().unwrap().port();
        let config = test_config();
        let gateway = config.gateway_ipv4.to_string();
        let (shared, run, journal) =
            prepared(&[(&gateway, port), (MISSING, port), (SERVICE, port)]);
        let mut notices = journal.subscribe();
        let handle = tokio::runtime::Handle::current();
        let mut state = build_state(&shared, &config, &handle);
        let guest = TestGuest::new(&config, config.gateway_ipv4, 33333, 53);
        shared.tx_ring.push(guest.arp_announce()).unwrap();

        // Ordinary resolution of localhost returns loopback. A matching negative
        // reply demonstrates that the sealed guest did not get that legacy answer.
        let mut service_ip = None;
        for (id, name) in [
            (1, "localhost."),
            (3, "missing.localhost."),
            (2, "service.localhost."),
        ] {
            let mut query = Message::query();
            query.metadata.id = id;
            query.add_query(Query::query(Name::from_ascii(name).unwrap(), RecordType::A));
            let raw = udp_exchange(
                &mut state,
                &shared,
                &config,
                config.gateway_ipv4,
                53,
                &query.to_bytes().unwrap(),
            )
            .await;
            let answer = Message::from_bytes(&raw).unwrap();
            assert_eq!(answer.id, id);
            assert_eq!(answer.queries, query.queries);
            if id != 2 {
                assert_eq!(answer.response_code, ResponseCode::NXDomain, "{name}");
                assert!(answer.answers.is_empty(), "{name} must not resolve");
            } else {
                assert_eq!(answer.response_code, ResponseCode::NoError);
                assert_eq!(answer.answers.len(), 1);
                let RData::A(addr) = &answer.answers[0].data else {
                    panic!("expected an A record")
                };
                service_ip = Some(addr.0);
            }
        }
        let dst = service_ip.unwrap();
        assert_ne!(dst, SERVICE_PIN, "the guest sees an alias, not the pin");
        // Host loopback only through the gateway grant.
        let server = async {
            let mut buf = [0; 32];
            let (n, peer) = echo.recv_from(&mut buf).await.unwrap();
            assert_eq!(&buf[..n], b"datagram");
            echo.send_to(&buf[..n], peer).await.unwrap();
        };
        let client = udp_exchange(
            &mut state,
            &shared,
            &config,
            config.gateway_ipv4,
            port,
            b"datagram",
        );
        let ((), reply) = timeout(DEADLINE, async { tokio::join!(server, client) })
            .await
            .expect("UDP echo round trip");
        assert_eq!(reply, b"datagram");

        shared
            .tx_ring
            .push(guest_udp_frame(
                &config,
                dst,
                33333,
                refused_port,
                b"datagram",
            ))
            .unwrap();
        poll_iteration(&mut state, &shared, &config, &handle);
        assert_refusal(&mut notices, &journal, &run, SERVICE, refused_port).await;
        // The refusal is the positive signal; also watch the actual listener so
        // a wrongly spawned asynchronous relay has a chance to deliver.
        let mut buf = [0; 32];
        assert!(
            timeout(Duration::from_millis(250), unlisted.recv_from(&mut buf))
                .await
                .is_err(),
            "a datagram reached the unlisted listener"
        );
    }
}
