//! Connection tracker: manages smoltcp TCP sockets for the poll loop.
//!
//! Creates sockets on SYN detection, tracks connection lifecycle, relays data
//! between smoltcp sockets and proxy task channels, and cleans up closed
//! connections.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use bytes::Bytes;

use crate::observe::TcpRoute;
use smoltcp::iface::{SocketHandle, SocketSet};
use smoltcp::socket::tcp;
use smoltcp::wire::{IpEndpoint, IpListenEndpoint};
use tokio::sync::mpsc;

const TCP_RX_BUF_SIZE: usize = 65536;
const TCP_TX_BUF_SIZE: usize = 65536;
const DEFAULT_MAX_CONNECTIONS: usize = 256;
const CHANNEL_CAPACITY: usize = 32;
const RELAY_BUF_SIZE: usize = 16384;
/// How long a closing connection may sit with proxy bytes left to flush and
/// none accepted by the guest before it is reset. Wall time, not poll
/// iterations: the loop also wakes for other connections' traffic.
const DEFERRED_CLOSE_STALL: Duration = Duration::from_secs(30);
/// A socket still handshaking after this long is reaped: a SYN smoltcp
/// rejected (bad checksum) or a handshake the guest reset leaves it parked
/// in Listen, holding a connection slot forever.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Tracks TCP connections between guest and proxy tasks.
///
/// Each guest TCP connection maps to a smoltcp socket and a pair of channels
/// connecting it to a tokio proxy task. The tracker handles:
///
/// - **Socket creation** — on SYN detection, before smoltcp processes the frame.
/// - **Data relay** — shuttles bytes between smoltcp sockets and channels.
/// - **Lifecycle detection** — identifies newly-established connections for
///   proxy spawning.
/// - **Cleanup** — removes closed sockets from the socket set.
pub struct ConnectionTracker {
    connections: HashMap<SocketHandle, Connection>,
    connection_keys: HashSet<(SocketAddr, SocketAddr)>,
    max_connections: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TcpTarget {
    Legacy(Option<u16>),
    /// Exact host socket, not subject to the legacy gateway rewrite.
    Pinned(SocketAddr),
}

impl TcpTarget {
    pub(crate) fn from_legacy(route: TcpRoute) -> Option<Self> {
        (route != TcpRoute::Refuse).then(|| Self::Legacy(route.forward()))
    }
}

struct Connection {
    src: SocketAddr,
    dst: SocketAddr,
    /// `None` once the guest's FIN has been drained — dropping the sender is
    /// how EOF propagates to the proxy task (its `recv()` yields `None`).
    to_proxy: Option<mpsc::Sender<Bytes>>,
    from_proxy: mpsc::Receiver<Bytes>,
    proxy_channels: Option<ProxyChannels>,
    proxy_spawned: bool,
    /// Saved at SYN admission; the smoltcp listener still uses `dst`.
    target: TcpTarget,
    /// Set once the proxy has nothing more to send: it relayed server EOF
    /// (an empty chunk) or exited (`from_proxy` disconnected).
    proxy_gone: bool,
    write_buf: Option<(Bytes, usize)>,
    /// When the deferred close last stopped making progress.
    close_stalled_since: Option<Instant>,
    created_at: Instant,
}

struct ProxyChannels {
    from_smoltcp: mpsc::Receiver<Bytes>,
    to_smoltcp: mpsc::Sender<Bytes>,
}

/// Information for spawning a proxy task for a newly established connection.
///
/// Returned by [`ConnectionTracker::take_new_connections()`]. The poll loop
/// passes this to the proxy task spawner.
pub struct NewConnection {
    pub dst: SocketAddr,
    /// Dial this port on the host's loopback instead of `dst`.
    pub forward: Option<u16>,
    pub from_smoltcp: mpsc::Receiver<Bytes>,
    pub to_smoltcp: mpsc::Sender<Bytes>,
}

impl ConnectionTracker {
    pub fn new(max_connections: Option<usize>) -> Self {
        Self {
            connections: HashMap::new(),
            connection_keys: HashSet::new(),
            max_connections: max_connections.unwrap_or(DEFAULT_MAX_CONNECTIONS),
        }
    }

    /// O(1) duplicate-SYN detection via HashSet lookup.
    pub fn has_socket_for(&self, src: &SocketAddr, dst: &SocketAddr) -> bool {
        self.connection_keys.contains(&(*src, *dst))
    }

    /// Create a smoltcp TCP socket for an incoming SYN and register it.
    ///
    /// The socket is put into LISTEN state on the destination IP + port so
    /// smoltcp will complete the three-way handshake when it processes the
    /// SYN frame. At the `max_connections` limit a finished connection makes
    /// room; returns `false` when none is finished.
    pub fn create_tcp_socket(
        &mut self,
        src: SocketAddr,
        dst: SocketAddr,
        sockets: &mut SocketSet<'_>,
    ) -> bool {
        self.create_tcp_socket_to(src, dst, None, sockets)
    }

    /// [`Self::create_tcp_socket`] for a connection that goes to `forward`, a
    /// port on the host's loopback, when it is `Some`.
    pub fn create_tcp_socket_to(
        &mut self,
        src: SocketAddr,
        dst: SocketAddr,
        forward: Option<u16>,
        sockets: &mut SocketSet<'_>,
    ) -> bool {
        self.create_admitted_socket(src, dst, TcpTarget::Legacy(forward), sockets)
    }

    pub(crate) fn create_admitted_socket(
        &mut self,
        src: SocketAddr,
        dst: SocketAddr,
        target: TcpTarget,
        sockets: &mut SocketSet<'_>,
    ) -> bool {
        let listen_addr: smoltcp::wire::IpAddress = match dst.ip() {
            std::net::IpAddr::V4(v4) => v4.into(),
            std::net::IpAddr::V6(_) => return false,
        };
        if self.connections.len() >= self.max_connections && !self.evict_finished(sockets) {
            tracing::debug!(%src, %dst, "SYN: connection limit reached; refused");
            return false;
        }

        let rx_buf = tcp::SocketBuffer::new(vec![0u8; TCP_RX_BUF_SIZE]);
        let tx_buf = tcp::SocketBuffer::new(vec![0u8; TCP_TX_BUF_SIZE]);
        let mut socket = tcp::Socket::new(rx_buf, tx_buf);

        // Nagle off. smoltcp enables it by default, and its own docs name the
        // failure we hit: "increased latency ... particularly when the remote
        // peer has ACK delay enabled". The peer here is the guest's Linux
        // stack, whose delayed-ACK floor is TCP_DELACK_MIN = 40ms, so a small
        // write held for an outstanding ACK stalls for exactly that. Measured
        // before this change: a request/response protocol over this proxy sat
        // at ~0.1ms while calls were sequential, then jumped to a flat ~41ms
        // the moment two were in flight — identical at 2 and at 200
        // concurrent, i.e. a fixed timer rather than a per-message cost, and
        // absent when the same protocol ran over host loopback.
        //
        // This socket relays application data that is already framed by the
        // layer above; coalescing small writes is not ours to do, and the
        // "tinygram prevention" Nagle buys is worthless on a local
        // host<->guest link.
        socket.set_nagle_enabled(false);
        // ...and do not delay our own ACKs. Nagle-off fixes the leg where WE
        // held a write for the guest's delayed ACK; this fixes the mirror,
        // where the guest's own Nagle holds ITS write awaiting an ACK we sit
        // on for smoltcp's 10ms default. Same failure shape, smaller
        // constant. A relay carrying already-framed request/response traffic
        // gains nothing from coalescing ACKs.
        socket.set_ack_delay(None);

        let listen_endpoint = IpListenEndpoint {
            addr: Some(listen_addr),
            port: dst.port(),
        };
        if socket.listen(listen_endpoint).is_err() {
            return false;
        }

        let handle = sockets.add(socket);

        let (to_proxy_tx, to_proxy_rx) = mpsc::channel(CHANNEL_CAPACITY);
        let (from_proxy_tx, from_proxy_rx) = mpsc::channel(CHANNEL_CAPACITY);

        self.connection_keys.insert((src, dst));
        self.connections.insert(
            handle,
            Connection {
                src,
                dst,
                to_proxy: Some(to_proxy_tx),
                from_proxy: from_proxy_rx,
                proxy_channels: Some(ProxyChannels {
                    from_smoltcp: to_proxy_rx,
                    to_smoltcp: from_proxy_tx,
                }),
                proxy_spawned: false,
                target,
                proxy_gone: false,
                write_buf: None,
                close_stalled_since: None,
                created_at: Instant::now(),
            },
        );

        true
    }

    /// Relay data between smoltcp sockets and proxy task channels.
    ///
    /// For each connection with a spawned proxy:
    /// - Reads data from the smoltcp socket and sends it to the proxy channel.
    /// - Receives data from the proxy channel and writes it to the smoltcp socket.
    pub fn relay_data(&mut self, sockets: &mut SocketSet<'_>) {
        let mut relay_buf = [0u8; RELAY_BUF_SIZE];

        for (&handle, conn) in &mut self.connections {
            if !conn.proxy_spawned {
                continue;
            }

            let socket = sockets.get_mut::<tcp::Socket>(handle);

            // Proxy done: it died (host connect/IO failure), or the guest FIN
            // was propagated and the server sent EOF. Flush remaining
            // proxy→guest bytes, then close; abort if the guest never drains us.
            let proxy_dead = conn
                .to_proxy
                .as_ref()
                .map_or(conn.proxy_gone, |tx| tx.is_closed());
            if proxy_dead {
                let queued = socket.send_queue();
                write_proxy_data(socket, conn);
                if conn.write_buf.is_none() {
                    if !matches!(
                        socket.state(),
                        tcp::State::Closed | tcp::State::TimeWait | tcp::State::FinWait2
                    ) {
                        tracing::debug!(src = %conn.src, dst = %conn.dst, state = ?socket.state(), "proxy gone; closing socket");
                    }
                    socket.close();
                } else if socket.send_queue() > queued {
                    // The guest is draining, however slowly.
                    conn.close_stalled_since = None;
                } else if conn
                    .close_stalled_since
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    >= DEFERRED_CLOSE_STALL
                {
                    socket.abort();
                }
                continue;
            }

            if let Some(to_proxy) = &conn.to_proxy {
                while socket.can_recv() {
                    // Reserve channel capacity BEFORE consuming: recv_slice
                    // dequeues bytes already ACKed to the guest, so dropping
                    // them on a full channel puts a permanent hole in the
                    // stream. On Full, leave them buffered — the shrinking
                    // TCP window backpressures the guest instead.
                    let Ok(permit) = to_proxy.try_reserve() else {
                        break;
                    };
                    match socket.recv_slice(&mut relay_buf) {
                        Ok(n) if n > 0 => permit.send(Bytes::copy_from_slice(&relay_buf[..n])),
                        _ => break,
                    }
                }

                // Guest FIN fully drained (`may_recv` stays true while data
                // remains buffered): propagate EOF by dropping the sender —
                // the proxy's `recv()` yields `None` after the queued data
                // and it half-closes the host side.
                if !socket.may_recv() {
                    conn.to_proxy = None;
                }
            }

            write_proxy_data(socket, conn);
            // Server EOF: FIN the guest once flushed; smoltcp still receives in
            // FinWait1/2, so the upload goes on.
            if conn.proxy_gone && conn.write_buf.is_none() {
                socket.close();
            }
        }
    }

    /// Remove the sockets for `dst` still in `Listen` whose route is not
    /// `route`. smoltcp hands a SYN to any listener on the endpoint, and a
    /// handshake the guest resets goes back to `Listen`: such a socket would
    /// take a new SYN under its own route, past a policy that now refuses or
    /// reroutes the destination.
    pub fn drop_listeners(
        &mut self,
        dst: SocketAddr,
        route: TcpRoute,
        sockets: &mut SocketSet<'_>,
    ) {
        self.drop_off_target_listeners(dst, TcpTarget::from_legacy(route), sockets);
    }

    pub(crate) fn drop_off_target_listeners(
        &mut self,
        dst: SocketAddr,
        target: Option<TcpTarget>,
        sockets: &mut SocketSet<'_>,
    ) {
        let keys = &mut self.connection_keys;
        self.connections.retain(|&handle, conn| {
            let same_route = Some(conn.target) == target;
            if conn.dst != dst
                || same_route
                || sockets.get::<tcp::Socket>(handle).state() != tcp::State::Listen
            {
                return true;
            }
            tracing::debug!(src = %conn.src, dst = %conn.dst, ?target, "listener off the route removed");
            keys.remove(&(conn.src, conn.dst));
            sockets.remove(handle);
            false
        });
    }

    /// At the limit, remove one finished connection (one whose proxy has
    /// ended first, as a Closed one can still relay an upload; then Closed
    /// first, then the first opened): a TIME-WAIT socket held a slot for
    /// 10 s, so more than `max_connections` short connections in 10 s got a
    /// RST for each new SYN.
    fn evict_finished(&mut self, sockets: &mut SocketSet<'_>) -> bool {
        let victim = self
            .connections
            .iter()
            .filter(|&(&handle, conn)| is_finished(sockets.get::<tcp::Socket>(handle), conn))
            .min_by_key(|&(&handle, conn)| {
                let closed = sockets.get::<tcp::Socket>(handle).state() == tcp::State::Closed;
                let proxy_live = conn.proxy_spawned && !conn.from_proxy.is_closed();
                (proxy_live, !closed, conn.created_at)
            })
            .map(|(&handle, _)| handle);
        let Some(handle) = victim else {
            return false;
        };
        if let Some(conn) = self.connections.remove(&handle) {
            tracing::debug!(src = %conn.src, dst = %conn.dst, "connection limit: finished connection removed");
            self.connection_keys.remove(&(conn.src, conn.dst));
        }
        sockets.remove(handle);
        true
    }

    /// Remove the finished connection of `src -> dst` before a new SYN on
    /// that pair is admitted. The guest reuses a source port once its own
    /// side is closed; the old socket dropped that SYN in TIME-WAIT and,
    /// once Closed until the next cleanup, answered it with a RST
    /// (ECONNREFUSED). The socket can be tracked under another key: smoltcp
    /// hands a SYN to any listener on its endpoint.
    pub(crate) fn retire_finished(
        &mut self,
        src: SocketAddr,
        dst: SocketAddr,
        sockets: &mut SocketSet<'_>,
    ) {
        let tuple = endpoint(src).zip(endpoint(dst));
        let keys = &mut self.connection_keys;
        self.connections.retain(|&handle, conn| {
            let socket = sockets.get::<tcp::Socket>(handle);
            let same = (conn.src, conn.dst) == (src, dst)
                || (tuple.is_some()
                    && socket.remote_endpoint().zip(socket.local_endpoint()) == tuple);
            if !same || !is_finished(socket, conn) {
                return true;
            }
            tracing::debug!(%src, %dst, key_src = %conn.src, state = ?socket.state(), "SYN on a finished pair; old socket removed");
            keys.remove(&(conn.src, conn.dst));
            sockets.remove(handle);
            false
        });
    }

    /// Collect legacy connections for the public direct/forward proxy interface.
    /// Pinned connections are dispatched by the poll loop, never as a direct substitute.
    pub fn take_new_connections(&mut self, sockets: &mut SocketSet<'_>) -> Vec<NewConnection> {
        let mut new = Vec::new();
        self.dispatch_new_connections(sockets, |dst, target, from_smoltcp, to_smoltcp| {
            if let TcpTarget::Legacy(forward) = target {
                new.push(NewConnection {
                    dst,
                    forward,
                    from_smoltcp,
                    to_smoltcp,
                });
            }
        });
        new
    }

    pub(crate) fn dispatch_new_connections(
        &mut self,
        sockets: &mut SocketSet<'_>,
        mut dispatch: impl FnMut(SocketAddr, TcpTarget, mpsc::Receiver<Bytes>, mpsc::Sender<Bytes>),
    ) -> usize {
        let mut count = 0;

        for (&handle, conn) in &mut self.connections {
            if conn.proxy_spawned {
                continue;
            }

            let socket = sockets.get::<tcp::Socket>(handle);
            // CloseWait too: a guest that sends ACK+data+FIN within one poll
            // batch is first observed here already past Established. Its
            // request bytes are still retrievable (`can_recv` is buffer-only)
            // and `may_send` holds in CloseWait, so the response path works.
            if matches!(
                socket.state(),
                tcp::State::Established | tcp::State::CloseWait
            ) {
                tracing::debug!(src = %conn.src, dst = %conn.dst, state = ?socket.state(), "connection ready; spawning proxy");
                conn.proxy_spawned = true;

                if let Some(channels) = conn.proxy_channels.take() {
                    count += 1;
                    dispatch(
                        conn.dst,
                        conn.target,
                        channels.from_smoltcp,
                        channels.to_smoltcp,
                    );
                }
            }
        }

        count
    }

    /// Log one line per tracked connection (state, relay eligibility,
    /// buffered bytes). Debug-level; the poll loop calls this on its
    /// cleanup cadence (~1s) so a wedged connection narrates itself.
    pub fn debug_snapshot(&self, sockets: &mut SocketSet<'_>) {
        for (&handle, conn) in &self.connections {
            let socket = sockets.get::<tcp::Socket>(handle);
            tracing::debug!(
                src = %conn.src,
                dst = %conn.dst,
                state = ?socket.state(),
                spawned = conn.proxy_spawned,
                gone = conn.proxy_gone,
                eof_sent = conn.to_proxy.is_none(),
                rx_buffered = socket.recv_queue(),
                tx_buffered = socket.send_queue(),
                "conn snapshot"
            );
        }
    }

    /// Remove closed connections and their sockets.
    ///
    /// Removes sockets in the `Closed` state, and sockets whose handshake
    /// never completed within [`HANDSHAKE_TIMEOUT`]. Sockets in `TimeWait`
    /// are left for smoltcp to handle naturally (2*MSL timer).
    pub fn cleanup_closed(&mut self, sockets: &mut SocketSet<'_>) {
        let keys = &mut self.connection_keys;
        self.connections.retain(|&handle, conn| {
            let socket = sockets.get::<tcp::Socket>(handle);
            let handshake_expired =
                matches!(socket.state(), tcp::State::Listen | tcp::State::SynReceived)
                    && conn.created_at.elapsed() >= HANDSHAKE_TIMEOUT;
            if handshake_expired || matches!(socket.state(), tcp::State::Closed) {
                tracing::debug!(src = %conn.src, dst = %conn.dst, "connection reaped");
                keys.remove(&(conn.src, conn.dst));
                sockets.remove(handle);
                false
            } else {
                true
            }
        });
    }
}

/// Closed (as `cleanup_closed` reaps it), or TIME-WAIT with no proxy task
/// left: until it ends, an upload can still be on its way to the server.
/// Removing a Closed socket drops `from_proxy`, which stops its proxy.
fn is_finished(socket: &tcp::Socket<'_>, conn: &Connection) -> bool {
    match socket.state() {
        tcp::State::Closed => true,
        tcp::State::TimeWait => !conn.proxy_spawned || conn.from_proxy.is_closed(),
        _ => false,
    }
}

fn endpoint(addr: SocketAddr) -> Option<IpEndpoint> {
    match addr.ip() {
        std::net::IpAddr::V4(v4) => Some(IpEndpoint::new(v4.into(), addr.port())),
        std::net::IpAddr::V6(_) => None,
    }
}

fn write_proxy_data(socket: &mut tcp::Socket<'_>, conn: &mut Connection) {
    if let Some((data, offset)) = &mut conn.write_buf {
        if socket.can_send() {
            match socket.send_slice(&data[*offset..]) {
                Ok(written) => {
                    *offset += written;
                    if *offset >= data.len() {
                        conn.write_buf = None;
                    }
                }
                Err(_) => return,
            }
        } else {
            return;
        }
    }

    while conn.write_buf.is_none() {
        match conn.from_proxy.try_recv() {
            Ok(data) if data.is_empty() => {
                conn.proxy_gone = true;
                break;
            }
            Ok(data) => {
                if socket.can_send() {
                    match socket.send_slice(&data) {
                        Ok(written) if written < data.len() => {
                            conn.write_buf = Some((data, written));
                        }
                        Err(_) => {
                            conn.write_buf = Some((data, 0));
                        }
                        _ => {}
                    }
                } else {
                    conn.write_buf = Some((data, 0));
                }
            }
            Err(mpsc::error::TryRecvError::Disconnected) => {
                conn.proxy_gone = true;
                break;
            }
            Err(mpsc::error::TryRecvError::Empty) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddr};

    fn addr(port: u16) -> SocketAddr {
        SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::new(10, 0, 2, 100)), port)
    }

    fn dst_addr(port: u16) -> SocketAddr {
        SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), port)
    }

    #[test]
    fn new_tracker_default_max() {
        let tracker = ConnectionTracker::new(None);
        assert_eq!(tracker.max_connections, DEFAULT_MAX_CONNECTIONS);
        assert!(!tracker.has_socket_for(&addr(1234), &dst_addr(80)));
    }

    #[test]
    fn new_tracker_custom_max() {
        let tracker = ConnectionTracker::new(Some(10));
        assert_eq!(tracker.max_connections, 10);
    }

    #[test]
    fn has_socket_for_empty_tracker() {
        let tracker = ConnectionTracker::new(None);
        assert!(!tracker.has_socket_for(&addr(5000), &dst_addr(443)));
    }

    #[test]
    fn create_tcp_socket_registers_connection() {
        let mut tracker = ConnectionTracker::new(None);
        let mut sockets = SocketSet::new(vec![]);
        let src = addr(5000);
        let dst = dst_addr(80);

        let ok = tracker.create_tcp_socket(src, dst, &mut sockets);
        assert!(ok);
        assert!(tracker.has_socket_for(&src, &dst));
        assert_eq!(tracker.connections.len(), 1);
        assert_eq!(tracker.connection_keys.len(), 1);
    }

    /// Nagle must be OFF on every proxied socket. With it on (smoltcp's
    /// default) a request/response protocol over this proxy stalls a flat
    /// ~41ms as soon as two calls overlap — Nagle holding a small write for
    /// an outstanding ACK, against the guest Linux stack's 40ms delayed-ACK
    /// floor. The stall is invisible to a sequential benchmark, which is why
    /// it survived: it only appears under concurrency.
    #[test]
    fn create_tcp_socket_disables_nagle() {
        let mut tracker = ConnectionTracker::new(None);
        let mut sockets = SocketSet::new(vec![]);
        let src = addr(5000);
        let dst = dst_addr(80);

        assert!(tracker.create_tcp_socket(src, dst, &mut sockets));

        let handle = *tracker.connections.keys().next().expect("one socket");
        let socket = sockets.get::<tcp::Socket>(handle);
        assert!(
            !socket.nagle_enabled(),
            "Nagle must be disabled on proxied sockets — it costs ~41ms per \
             overlapping call against the guest's delayed ACK"
        );
        assert_eq!(
            socket.ack_delay(),
            None,
            "delaying our own ACKs stalls the mirror direction: the guest's \
             Nagle holds its write awaiting an ACK we sit on"
        );
    }

    #[test]
    fn create_tcp_socket_rejects_ipv6() {
        let mut tracker = ConnectionTracker::new(None);
        let mut sockets = SocketSet::new(vec![]);
        let src = addr(5000);
        let dst_v6 = SocketAddr::new(std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST), 80);

        let ok = tracker.create_tcp_socket(src, dst_v6, &mut sockets);
        assert!(!ok);
        assert!(!tracker.has_socket_for(&src, &dst_v6));
    }

    #[test]
    fn listeners_off_the_route_of_a_new_syn_are_removed() {
        let mut tracker = ConnectionTracker::new(None);
        let mut sockets = SocketSet::new(vec![]);
        // No SYN reaches these sockets here, so they stay in Listen, as a
        // socket does after the guest resets its handshake.
        assert!(tracker.create_tcp_socket_to(addr(1000), dst_addr(80), Some(49341), &mut sockets));
        assert!(tracker.create_tcp_socket(addr(1001), dst_addr(80), &mut sockets));
        assert!(tracker.create_tcp_socket(addr(1002), dst_addr(443), &mut sockets));

        // The policy no longer forwards port 80: the forward's listener goes.
        tracker.drop_listeners(dst_addr(80), TcpRoute::Direct, &mut sockets);
        assert!(!tracker.has_socket_for(&addr(1000), &dst_addr(80)));
        assert!(tracker.has_socket_for(&addr(1001), &dst_addr(80)));

        // Now it refuses port 80: no listener for it is left.
        tracker.drop_listeners(dst_addr(80), TcpRoute::Refuse, &mut sockets);
        assert!(!tracker.has_socket_for(&addr(1001), &dst_addr(80)));
        assert!(tracker.has_socket_for(&addr(1002), &dst_addr(443)));
        assert_eq!(tracker.connections.len(), 1);
        assert_eq!(sockets.iter().count(), 1);
    }

    fn abort(tracker: &mut ConnectionTracker, sockets: &mut SocketSet<'_>, src: SocketAddr) {
        for (&handle, conn) in &tracker.connections {
            if conn.src == src {
                sockets.get_mut::<tcp::Socket>(handle).abort();
            }
        }
    }

    /// As if the proxy task of `src` were running: it holds the channels.
    fn start_proxy(tracker: &mut ConnectionTracker, src: SocketAddr) {
        for conn in tracker.connections.values_mut() {
            if conn.src == src {
                conn.proxy_spawned = true;
            }
        }
    }

    #[test]
    fn a_new_syn_retires_only_a_finished_socket_of_its_tuple() {
        let mut tracker = ConnectionTracker::new(None);
        let mut sockets = SocketSet::new(vec![]);
        assert!(tracker.create_tcp_socket(addr(1000), dst_addr(80), &mut sockets));
        assert!(tracker.create_tcp_socket(addr(1001), dst_addr(80), &mut sockets));

        // Still handshaking: a retransmitted SYN must keep it.
        tracker.retire_finished(addr(1000), dst_addr(80), &mut sockets);
        assert!(tracker.has_socket_for(&addr(1000), &dst_addr(80)));

        start_proxy(&mut tracker, addr(1000));
        abort(&mut tracker, &mut sockets, addr(1000));
        tracker.retire_finished(addr(1000), dst_addr(80), &mut sockets);
        assert!(!tracker.has_socket_for(&addr(1000), &dst_addr(80)));
        assert!(tracker.has_socket_for(&addr(1001), &dst_addr(80)));
        assert_eq!(tracker.connections.len(), 1);
        assert_eq!(sockets.iter().count(), 1);
    }

    /// A guest reset of a keep-alive connection leaves its proxy waiting on
    /// the server; the guest can reuse the port at once (no TIME-WAIT).
    #[test]
    fn closed_with_a_live_proxy_is_retired() {
        let mut tracker = ConnectionTracker::new(None);
        let mut sockets = SocketSet::new(vec![]);
        assert!(tracker.create_tcp_socket(addr(1000), dst_addr(80), &mut sockets));
        start_proxy(&mut tracker, addr(1000));
        let proxy_end = tracker
            .connections
            .values_mut()
            .find_map(|conn| conn.proxy_channels.take())
            .unwrap();
        abort(&mut tracker, &mut sockets, addr(1000));

        tracker.retire_finished(addr(1000), dst_addr(80), &mut sockets);
        assert!(!tracker.has_socket_for(&addr(1000), &dst_addr(80)));
        assert_eq!(sockets.iter().count(), 0);
        // The proxy's `guest.closed()` wakes: the task ends.
        assert!(proxy_end.to_smoltcp.is_closed());
    }

    /// A Closed socket can still relay an upload (LastAck close): at the
    /// limit, one whose proxy has ended goes first, even if opened later.
    #[test]
    fn at_the_limit_a_closed_socket_with_a_live_proxy_goes_last() {
        let mut tracker = ConnectionTracker::new(Some(2));
        let mut sockets = SocketSet::new(vec![]);
        assert!(tracker.create_tcp_socket(addr(1000), dst_addr(80), &mut sockets));
        assert!(tracker.create_tcp_socket(addr(1001), dst_addr(80), &mut sockets));
        start_proxy(&mut tracker, addr(1000));
        abort(&mut tracker, &mut sockets, addr(1000));
        abort(&mut tracker, &mut sockets, addr(1001));

        assert!(tracker.create_tcp_socket(addr(1002), dst_addr(80), &mut sockets));
        assert!(tracker.has_socket_for(&addr(1000), &dst_addr(80)));
        assert!(!tracker.has_socket_for(&addr(1001), &dst_addr(80)));
    }

    #[test]
    fn at_the_limit_a_finished_socket_makes_room() {
        let mut tracker = ConnectionTracker::new(Some(2));
        let mut sockets = SocketSet::new(vec![]);
        assert!(tracker.create_tcp_socket(addr(1000), dst_addr(80), &mut sockets));
        assert!(tracker.create_tcp_socket(addr(1001), dst_addr(80), &mut sockets));
        start_proxy(&mut tracker, addr(1000));
        abort(&mut tracker, &mut sockets, addr(1000));
        // Closed with a live proxy: finished, like `cleanup_closed` sees it.
        assert!(tracker.create_tcp_socket(addr(1002), dst_addr(80), &mut sockets));
        assert!(!tracker.has_socket_for(&addr(1000), &dst_addr(80)));
        assert!(tracker.has_socket_for(&addr(1001), &dst_addr(80)));
        assert!(tracker.has_socket_for(&addr(1002), &dst_addr(80)));
        assert_eq!(sockets.iter().count(), 2);
        // No finished socket left: the limit refuses.
        assert!(!tracker.create_tcp_socket(addr(1003), dst_addr(80), &mut sockets));
        // Closed with no proxy ever (reset before dispatch): finished.
        abort(&mut tracker, &mut sockets, addr(1001));
        assert!(tracker.create_tcp_socket(addr(1003), dst_addr(80), &mut sockets));
        assert!(!tracker.has_socket_for(&addr(1001), &dst_addr(80)));
    }

    #[test]
    fn create_tcp_socket_respects_max_connections() {
        let mut tracker = ConnectionTracker::new(Some(2));
        let mut sockets = SocketSet::new(vec![]);

        assert!(tracker.create_tcp_socket(addr(1000), dst_addr(80), &mut sockets));
        assert!(tracker.create_tcp_socket(addr(1001), dst_addr(80), &mut sockets));
        // Third should be rejected
        assert!(!tracker.create_tcp_socket(addr(1002), dst_addr(80), &mut sockets));
        assert_eq!(tracker.connections.len(), 2);
    }

    #[test]
    fn take_new_connections_returns_empty_when_no_established() {
        let mut tracker = ConnectionTracker::new(None);
        let mut sockets = SocketSet::new(vec![]);
        tracker.create_tcp_socket(addr(5000), dst_addr(80), &mut sockets);

        // Socket is in Listen state, not Established
        let new = tracker.take_new_connections(&mut sockets);
        assert!(new.is_empty());
    }

    #[test]
    fn cleanup_closed_removes_closed_sockets() {
        let mut tracker = ConnectionTracker::new(None);
        let mut sockets = SocketSet::new(vec![]);
        let src = addr(5000);
        let dst = dst_addr(80);
        tracker.create_tcp_socket(src, dst, &mut sockets);

        // The socket is in Listen state (not Closed), so cleanup should keep it
        tracker.cleanup_closed(&mut sockets);
        assert_eq!(tracker.connections.len(), 1);
        assert!(tracker.has_socket_for(&src, &dst));
    }

    /// A socket left in Listen (its SYN was rejected, e.g. on checksum) must
    /// be reaped once the handshake window passes, or 256 such SYNs lock the
    /// VM out of TCP.
    #[test]
    fn cleanup_reaps_socket_stuck_in_handshake() {
        let mut tracker = ConnectionTracker::new(Some(1));
        let mut sockets = SocketSet::new(vec![]);
        let (src, dst) = (addr(5000), dst_addr(80));
        assert!(tracker.create_tcp_socket(src, dst, &mut sockets));

        for conn in tracker.connections.values_mut() {
            conn.created_at -= HANDSHAKE_TIMEOUT;
        }
        tracker.cleanup_closed(&mut sockets);

        assert!(!tracker.has_socket_for(&src, &dst));
        assert_eq!(sockets.iter().count(), 0, "socket must leave the set");
        assert!(
            tracker.create_tcp_socket(addr(5001), dst, &mut sockets),
            "the slot must be free again"
        );
    }

    /// A closing connection whose guest never takes the proxy's tail is reset
    /// once it has stalled for DEFERRED_CLOSE_STALL, not held forever.
    #[test]
    fn deferred_close_resets_after_stall() {
        let mut tracker = ConnectionTracker::new(None);
        let mut sockets = SocketSet::new(vec![]);
        assert!(tracker.create_tcp_socket(addr(5000), dst_addr(80), &mut sockets));
        let (&handle, conn) = tracker.connections.iter_mut().next().unwrap();
        // A proxy that queued a reply and exited; the socket cannot send.
        conn.proxy_spawned = true;
        let channels = conn.proxy_channels.take().unwrap();
        channels
            .to_smoltcp
            .try_send(Bytes::from_static(b"tail"))
            .unwrap();
        drop(channels);

        tracker.relay_data(&mut sockets);
        assert_eq!(
            sockets.get::<tcp::Socket>(handle).state(),
            tcp::State::Listen
        );

        for conn in tracker.connections.values_mut() {
            *conn.close_stalled_since.as_mut().unwrap() -= DEFERRED_CLOSE_STALL;
        }
        tracker.relay_data(&mut sockets);
        assert_eq!(
            sockets.get::<tcp::Socket>(handle).state(),
            tcp::State::Closed
        );
    }

    #[test]
    fn multiple_connections_tracked_independently() {
        let mut tracker = ConnectionTracker::new(None);
        let mut sockets = SocketSet::new(vec![]);

        let src1 = addr(5000);
        let dst1 = dst_addr(80);
        let src2 = addr(5001);
        let dst2 = dst_addr(443);

        assert!(tracker.create_tcp_socket(src1, dst1, &mut sockets));
        assert!(tracker.create_tcp_socket(src2, dst2, &mut sockets));

        assert!(tracker.has_socket_for(&src1, &dst1));
        assert!(tracker.has_socket_for(&src2, &dst2));
        assert!(!tracker.has_socket_for(&src1, &dst2));
        assert_eq!(tracker.connections.len(), 2);
    }
}
