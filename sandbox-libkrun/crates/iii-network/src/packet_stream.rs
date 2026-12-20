//! Private endpoint for msb_krun 0.1.42 `net.unixstream(OwnedFd)`. The wire
//! payload is Ethernet, not a virtio header. Only this connected fd crosses
//! into the VMM; host sockets, admission decisions and the journal do not.
//! On macOS the pair gets close-on-exec after `socketpair` (no `SOCK_CLOEXEC`
//! there): the boot owner that makes it spawns only the VMM, with
//! `POSIX_SPAWN_CLOEXEC_DEFAULT`, so no other program gets either end.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, Interest, unix::AsyncFd};
use tokio::net::UnixStream as AsyncStream;
use tokio::time::timeout;

use crate::SharedState;

const ETH_HEADER: usize = 14;
const MAX_MTU: usize = 1500;
const FRAME_TIME: Duration = Duration::from_secs(5);
const FULL_QUEUE_RETRY: Duration = Duration::from_millis(1);

struct Wake(Arc<SharedState>);
impl AsRawFd for Wake {
    fn as_raw_fd(&self) -> RawFd {
        self.0.rx_wake.as_raw_fd()
    }
}

/// One owned relay future; dropping it closes its endpoint and both I/O
/// directions. The caller must supervise it alongside the VM. EOF (including
/// between frames) and a partial frame timeout are terminal; a full queue
/// only delays the next read.
#[must_use]
pub struct PacketStream {
    stream: AsyncStream,
    wake: AsyncFd<Wake>,
    max: usize,
}

impl PacketStream {
    pub(crate) fn pair(shared: Arc<SharedState>, mtu: u16) -> io::Result<(OwnedFd, Self)> {
        let mtu = usize::from(mtu);
        if !(68..=MAX_MTU).contains(&mtu) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsupported sealed network MTU",
            ));
        }
        let (parent, child) = UnixStream::pair()?;
        #[cfg(target_os = "macos")]
        widen_buffers(&parent);
        // Only the owner is async. The pinned VMM expects a blocking descriptor.
        parent.set_nonblocking(true)?;
        Ok((
            child.into(),
            Self {
                stream: AsyncStream::from_std(parent)?,
                // SAFETY: Wake owns an Arc; its WakePipe owns the same immutable
                // read descriptor throughout registration, including cancellation.
                wake: unsafe { AsyncFd::register_with_interest(Wake(shared), Interest::READABLE) }?,
                max: mtu + ETH_HEADER,
            },
        ))
    }

    /// Drive the existing stack on the per-boot owner's runtime. Unlike the
    /// legacy VMM poll thread, both the driver and relay end on cancellation.
    pub(crate) async fn serve(self, cfg: crate::PollLoopConfig) -> io::Result<()> {
        let shared = self.wake.get_ref().0.clone();
        let handle = tokio::runtime::Handle::current();
        let mut device = crate::SmoltcpDevice::new(shared.clone(), cfg.mtu);
        let iface = crate::create_interface(&mut device, &cfg);
        let mut sockets = smoltcp::iface::SocketSet::new(vec![]);
        let dns_interceptor = crate::DnsInterceptor::new(&mut sockets, shared.clone(), &handle);
        let mut state = crate::PollLoopState {
            device,
            iface,
            sockets,
            conn_tracker: crate::ConnectionTracker::new(None),
            dns_interceptor,
            udp_relay: crate::UdpRelay::new(
                shared.clone(),
                cfg.gateway_mac,
                cfg.guest_mac,
                cfg.gateway_ipv4,
                cfg.mtu,
                handle.clone(),
            ),
            last_cleanup: std::time::Instant::now(),
        };
        let drive = async {
            // Use the same policy/route/relay iteration as TAP and virtio. One
            // bounded tick services timers and coalesces wakeups on the private
            // runtime; no uninterruptible or detached polling thread.
            let mut tick = tokio::time::interval(Duration::from_millis(5));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                shared.tx_wake.drain();
                shared.proxy_wake.drain();
                crate::poll_iteration(&mut state, &shared, &cfg, &handle);
            }
        };
        tokio::select! { r=self.run()=>r, r=drive=>r }
    }

    async fn run(mut self) -> io::Result<()> {
        let (mut rx, mut tx) = self.stream.split();
        let shared = &self.wake.get_ref().0;
        let max = self.max;
        let receive = async {
            let mut header = [0u8; 4];
            loop {
                // An idle NIC is healthy. Start the single deadline on its first byte.
                rx.read_exact(&mut header[..1]).await?;
                let mut frame = timeout(FRAME_TIME, async {
                    rx.read_exact(&mut header[1..]).await?;
                    let len = u32::from_be_bytes(header) as usize;
                    validate_len(len, max)?;
                    let mut frame = vec![0; len];
                    rx.read_exact(&mut frame).await?;
                    Ok::<_, io::Error>(frame)
                })
                .await??;
                shared.add_tx_bytes(frame.len());
                // A full queue waits for the stack (backpressure to the
                // guest), as `tap.rs` and the virtio backend do. The driver
                // in `serve` drains it on its next tick.
                while let Err(back) = shared.tx_ring.push(frame) {
                    frame = back;
                    shared.tx_wake.wake();
                    tokio::time::sleep(FULL_QUEUE_RETRY).await;
                }
                shared.tx_wake.wake();
            }
        };
        let send = async {
            loop {
                while let Some(frame) = shared.rx_ring.pop() {
                    validate_len(frame.len(), max)?;
                    timeout(FRAME_TIME, async {
                        tx.write_all(&(frame.len() as u32).to_be_bytes()).await?;
                        tx.write_all(&frame).await
                    })
                    .await??;
                }
                let mut ready = self.wake.readable().await?;
                shared.rx_wake.drain();
                ready.clear_ready(); // always re-check the queue after draining
            }
        };
        tokio::select! { result = receive => result, result = send => result }
    }
}

/// macOS gives a unix stream 8 KiB buffers (Linux about 208 KiB): about five
/// frames. Ask for 1 MiB each way on the owner's end, below the default
/// `kern.ipc.maxsockbuf`, so a short stall of the VMM does not reach the
/// frame deadline sooner than on Linux. Best effort, as msb_krun's own end.
#[cfg(target_os = "macos")]
fn widen_buffers(stream: &UnixStream) {
    let size: libc::c_int = 1 << 20;
    for option in [libc::SO_SNDBUF, libc::SO_RCVBUF] {
        // SAFETY: a valid socket for the call; the value is one c_int and its
        // size.
        let rc = unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                option,
                (&raw const size).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if rc != 0 {
            tracing::debug!(
                option,
                error = %io::Error::last_os_error(),
                "sealed packet stream: buffer size not raised"
            );
        }
    }
}

fn validate_len(n: usize, max: usize) -> io::Result<()> {
    if (ETH_HEADER..=max).contains(&n) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid sealed Ethernet frame length",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (Arc<SharedState>, AsyncStream, PacketStream) {
        let shared = Arc::new(SharedState::new(2));
        let (peer, relay) = PacketStream::pair(shared.clone(), 1500).unwrap();
        let stream = UnixStream::from(peer);
        assert!(stream.peer_addr().unwrap().is_unnamed());
        stream.set_nonblocking(true).unwrap();
        (shared, AsyncStream::from_std(stream).unwrap(), relay)
    }

    #[tokio::test]
    async fn both_directions_and_clean_eof() {
        let (shared, mut peer, relay) = pair();
        let task = tokio::spawn(relay.run());
        let frame = vec![0x5a; 1514];
        shared.rx_ring.push(frame.clone()).unwrap();
        shared.rx_wake.wake();
        let mut data = vec![0; 4 + frame.len()];
        timeout(FRAME_TIME, peer.read_exact(&mut data))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(data[..4], 1514u32.to_be_bytes());
        assert_eq!(data[4..], frame);
        peer.write_all(&data[..2]).await.unwrap();
        peer.write_all(&data[2..]).await.unwrap();
        drop(peer);
        assert_eq!(
            timeout(FRAME_TIME, task)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(shared.tx_ring.pop(), Some(frame));
    }

    /// More frames than `tx_ring` holds, before the stack drains it: the
    /// relay waits for space, as `tap.rs` and the virtio backend do.
    #[tokio::test]
    async fn full_queue_waits_instead_of_ending_the_relay() {
        let (shared, mut peer, relay) = pair();
        let task = tokio::spawn(relay.run());
        let frames: Vec<Vec<u8>> = (0u8..5).map(|i| vec![i; 60]).collect();
        for frame in &frames {
            peer.write_all(&(frame.len() as u32).to_be_bytes())
                .await
                .unwrap();
            peer.write_all(frame).await.unwrap();
        }
        // The third frame is counted before its push: the relay holds it.
        timeout(FRAME_TIME, async {
            while shared.tx_bytes() < 3 * 60 && !task.is_finished() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!task.is_finished(), "relay ended on a full queue");
        assert_eq!(shared.tx_ring.len(), 2);
        let mut got = Vec::new();
        timeout(FRAME_TIME, async {
            while got.len() < frames.len() {
                match shared.tx_ring.pop() {
                    Some(frame) => got.push(frame),
                    None => tokio::time::sleep(Duration::from_millis(1)).await,
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(got, frames);
        drop(peer);
        assert_eq!(
            timeout(FRAME_TIME, task)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    /// A guest burst past the queue size, through the whole sealed service
    /// (stack driver included), keeps the relay alive.
    #[tokio::test]
    async fn sealed_service_survives_a_burst_past_the_queue() {
        use crate::{NetworkConfig, SmoltcpNetwork};
        let (seal, _journal) = crate::shared::test_seal();
        let mut network = SmoltcpNetwork::new_sealed(NetworkConfig::default(), 0, seal).unwrap();
        let (fd, service) = network.sealed_packet_pair().unwrap();
        let stream = UnixStream::from(fd);
        stream.set_nonblocking(true).unwrap();
        let mut peer = AsyncStream::from_std(stream).unwrap();
        let task = tokio::spawn(service);
        // Frames of an unknown EtherType: the stack drops them, no reply.
        let mut frame = vec![0xff; 6];
        frame.extend(network.guest_mac());
        frame.extend([0x88, 0xb5]);
        frame.resize(60, 0);
        let mut burst = Vec::new();
        for _ in 0..4 * crate::shared::DEFAULT_QUEUE_CAPACITY {
            burst.extend((frame.len() as u32).to_be_bytes());
            burst.extend(&frame);
        }
        if let Err(e) = timeout(FRAME_TIME, peer.write_all(&burst)).await.unwrap() {
            panic!("relay ended on a guest burst ({e}): {:?}", task.await);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!task.is_finished(), "relay ended on a guest burst");
        drop(peer);
        assert_eq!(
            timeout(FRAME_TIME, task)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[tokio::test]
    async fn rejects_untrusted_length_before_reading_body() {
        for n in [0u32, 13, 1515, u32::MAX] {
            let (_, mut peer, relay) = pair();
            peer.write_all(&n.to_be_bytes()).await.unwrap();
            assert_eq!(
                timeout(FRAME_TIME, relay.run())
                    .await
                    .unwrap()
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidData
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn partial_header_has_one_deadline() {
        let (_, mut peer, relay) = pair();
        peer.write_all(&[0]).await.unwrap();
        assert_eq!(
            relay.run().await.unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
    }

    #[tokio::test]
    async fn sealed_pair_services_guest_arp_without_any_host_listener() {
        use crate::{NetworkConfig, SmoltcpNetwork};
        let (seal, _journal) = crate::shared::test_seal();
        let mut network = SmoltcpNetwork::new_sealed(NetworkConfig::default(), 0, seal).unwrap();
        let (fd, service) = network.sealed_packet_pair().unwrap();
        assert!(network.sealed_packet_pair().is_err());
        let mut ordinary = SmoltcpNetwork::new(NetworkConfig::default(), 0);
        assert!(ordinary.sealed_packet_pair().is_err());
        let stream = UnixStream::from(fd);
        stream.set_nonblocking(true).unwrap();
        let mut peer = AsyncStream::from_std(stream).unwrap();
        let task = tokio::spawn(service);
        let mac = network.guest_mac();
        let mut arp = vec![0xff; 6];
        arp.extend(mac);
        arp.extend([8, 6, 0, 1, 8, 0, 6, 4, 0, 1]);
        arp.extend(mac);
        arp.extend(network.guest_ipv4().octets());
        arp.extend([0; 6]);
        arp.extend(network.gateway_ipv4().octets());
        peer.write_all(&(arp.len() as u32).to_be_bytes())
            .await
            .unwrap();
        peer.write_all(&arp).await.unwrap();
        let reply = timeout(FRAME_TIME, async {
            let len = peer.read_u32().await.unwrap() as usize;
            validate_len(len, 1514).unwrap();
            let mut b = vec![0; len];
            peer.read_exact(&mut b).await.unwrap();
            b
        })
        .await
        .unwrap();
        assert_eq!(&reply[..6], &mac);
        assert_eq!(&reply[20..22], &[0, 2]);
        assert_eq!(&reply[28..32], &network.gateway_ipv4().octets());
        drop(peer);
        assert!(timeout(FRAME_TIME, task).await.unwrap().unwrap().is_err());
    }

    #[tokio::test]
    async fn dropping_owner_closes_an_idle_peer() {
        let (_, mut peer, relay) = pair();
        drop(relay);
        assert_eq!(peer.read(&mut [0]).await.unwrap(), 0);
    }
}
