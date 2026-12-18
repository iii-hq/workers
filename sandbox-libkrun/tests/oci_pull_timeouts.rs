// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! A registry that stops answering fails an image pull within the
//! `RegistryLimits` timeouts, with a `RegistryTimeout` that names the host and
//! the phase, and a blob that keeps sending bytes is never cut off.
//!
//! Every registry is an in-process mock on loopback (plain HTTP is allowed for
//! `localhost` and `127.0.0.1`). The registry client honours `HTTP(S)_PROXY`;
//! behind a proxy, set `NO_PROXY=127.0.0.1,127.0.0.2,localhost`.

use sandbox_libkrun::cli::worker_manager::oci::{
    self, RegistryLimits, RegistryPhase, RegistryTimeout,
};
use sha2::Digest;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Far above every limit the tests set: the old client, with no limits, hangs
/// on a silent registry until this ends the test.
const TEST_DEADLINE: Duration = Duration::from_secs(60);

fn limits(connect_ms: u64, read_ms: u64) -> RegistryLimits {
    RegistryLimits {
        connect: Duration::from_millis(connect_ms),
        read: Duration::from_millis(read_ms),
        attempts: 2,
        first_retry_delay: Duration::from_millis(10),
    }
}

/// Pull `image` into a fresh cache folder, bounded by [`TEST_DEADLINE`].
async fn pull(image: &str, limits: &RegistryLimits) -> anyhow::Result<std::path::PathBuf> {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("cache").join("rootfs");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let pulled = tokio::time::timeout(
        TEST_DEADLINE,
        oci::pull_and_extract_rootfs_with(image, &dest, limits),
    )
    .await
    .unwrap_or_else(|_| panic!("the pull of {image} was still running after {TEST_DEADLINE:?}"));
    pulled.map(|_| {
        let kept = tmp.keep();
        kept.join("cache").join("rootfs")
    })
}

fn timeout_of(err: &anyhow::Error) -> &RegistryTimeout {
    err.downcast_ref::<RegistryTimeout>()
        .unwrap_or_else(|| panic!("not a registry timeout: {err:#}"))
}

/// A server that accepts every connection and never sends a byte. Counts the
/// connections.
async fn silent_server(addr: &str) -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind(addr).await.unwrap();
    let local = listener.local_addr().unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&accepted);
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((sock, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            held.push(sock);
        }
    });
    (local, accepted)
}

/// A listener whose accept queue is full, so the kernel drops every new SYN
/// (Linux: a full accept queue drops the SYN, it does not refuse it).
#[cfg(target_os = "linux")]
struct SynBlackhole {
    addr: SocketAddr,
    _listener: TcpListener,
    _queued: Vec<std::net::TcpStream>,
}

#[cfg(target_os = "linux")]
fn syn_blackhole(addr: SocketAddr) -> std::io::Result<SynBlackhole> {
    let socket = if addr.is_ipv6() {
        tokio::net::TcpSocket::new_v6()?
    } else {
        tokio::net::TcpSocket::new_v4()?
    };
    socket.bind(addr)?;
    let listener = socket.listen(0)?;
    let addr = listener.local_addr()?;
    let mut queued = Vec::new();
    for _ in 0..16 {
        match std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(300)) {
            Ok(stream) => queued.push(stream),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                return Ok(SynBlackhole {
                    addr,
                    _listener: listener,
                    _queued: queued,
                });
            }
            Err(e) => return Err(e),
        }
    }
    panic!("the accept queue of {addr} never filled");
}

fn sha(b: &[u8]) -> String {
    format!("sha256:{}", hex::encode(sha2::Sha256::digest(b)))
}

/// How the mock registry sends the layer blob.
#[derive(Clone, Copy)]
enum LayerBody {
    Whole,
    /// The head and half the bytes, then silence on the open connection.
    StallAfterHalf,
    /// The bytes in `pieces` writes with `gap` between them.
    Trickle {
        pieces: usize,
        gap: Duration,
    },
}

/// How the mock registry answers the token step.
#[derive(Clone, Copy, PartialEq)]
enum Token {
    /// `/v2/` asks for no token.
    None,
    /// `/v2/` asks for a bearer token, and the token server grants it.
    Grant,
    /// `/v2/` asks for a bearer token, and the token server never answers.
    Stall,
}

struct Mock {
    image: Image,
    layer_body: LayerBody,
    token: Token,
    /// The token server's URL, on the registry's own address.
    realm: String,
    token_requests: AtomicUsize,
}

impl Mock {
    fn new(addr: SocketAddr, layer_body: LayerBody, token: Token) -> Arc<Self> {
        Arc::new(Self {
            image: image(),
            layer_body,
            token,
            realm: format!("http://{addr}/token"),
            token_requests: AtomicUsize::new(0),
        })
    }
}

struct Image {
    manifest: Vec<u8>,
    config: Vec<u8>,
    config_digest: String,
    layer: Vec<u8>,
    layer_digest: String,
}

/// A one-layer image whose layer holds `bin/` (and padding, so a trickle has
/// bytes to split).
fn image() -> Image {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    let mut enc = GzEncoder::new(Vec::new(), Compression::none());
    {
        let mut b = tar::Builder::new(&mut enc);
        let mut h = tar::Header::new_gnu();
        h.set_size(0);
        h.set_mode(0o755);
        h.set_entry_type(tar::EntryType::Directory);
        h.set_cksum();
        b.append_data(&mut h, "bin", std::io::empty()).unwrap();
        let pad = vec![7u8; 64 * 1024];
        let mut h = tar::Header::new_gnu();
        h.set_size(pad.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, "pad", pad.as_slice()).unwrap();
        b.finish().unwrap();
    }
    let layer = enc.finish().unwrap();
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "amd64",
    };
    let config = format!("{{\"architecture\":\"{arch}\",\"os\":\"linux\"}}").into_bytes();
    let config_digest = sha(&config);
    let layer_digest = sha(&layer);
    let manifest = format!(
        r#"{{"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json",
"config":{{"mediaType":"application/vnd.oci.image.config.v1+json","digest":"{config_digest}","size":{}}},
"layers":[{{"mediaType":"application/vnd.oci.image.layer.v1.tar+gzip","digest":"{layer_digest}","size":{}}}]}}"#,
        config.len(),
        layer.len()
    )
    .into_bytes();
    Image {
        manifest,
        config,
        config_digest,
        layer,
        layer_digest,
    }
}

/// Serve `mock` on `listener`, one request per connection.
fn serve(listener: TcpListener, mock: Arc<Mock>) {
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mock = Arc::clone(&mock);
            tokio::spawn(async move {
                let image = &mock.image;
                let mut buf = vec![0u8; 8192];
                let mut n = 0;
                loop {
                    let r = sock.read(&mut buf[n..]).await.unwrap_or(0);
                    if r == 0 {
                        return;
                    }
                    n += r;
                    if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let head = |ct: &str, len: usize| {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                    )
                };
                if path == "/v2/" && mock.token != Token::None {
                    let challenge = format!(
                        "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer realm=\"{}\",service=\"mock\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        mock.realm
                    );
                    let _ = sock.write_all(challenge.as_bytes()).await;
                    return;
                }
                if path.starts_with("/token") {
                    mock.token_requests.fetch_add(1, Ordering::SeqCst);
                    if mock.token == Token::Stall {
                        std::future::pending::<()>().await;
                    }
                }
                let (ct, body, is_layer) = if path == "/v2/" {
                    ("application/json", &b"{}"[..], false)
                } else if path.starts_with("/token") {
                    ("application/json", &br#"{"token":"t"}"#[..], false)
                } else if path.contains("/manifests/") {
                    (
                        "application/vnd.oci.image.manifest.v1+json",
                        &image.manifest[..],
                        false,
                    )
                } else if path.ends_with(&image.config_digest) {
                    ("application/octet-stream", &image.config[..], false)
                } else if path.ends_with(&image.layer_digest) {
                    ("application/octet-stream", &image.layer[..], true)
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                    return;
                };
                let _ = sock.write_all(head(ct, body.len()).as_bytes()).await;
                match (is_layer, mock.layer_body) {
                    (true, LayerBody::StallAfterHalf) => {
                        let _ = sock.write_all(&body[..body.len() / 2]).await;
                        let _ = sock.flush().await;
                        std::future::pending::<()>().await;
                    }
                    (true, LayerBody::Trickle { pieces, gap }) => {
                        for piece in body.chunks(body.len().div_ceil(pieces)) {
                            tokio::time::sleep(gap).await;
                            let _ = sock.write_all(piece).await;
                            let _ = sock.flush().await;
                        }
                    }
                    _ => {
                        let _ = sock.write_all(body).await;
                    }
                }
                let _ = sock.shutdown().await;
            });
        }
    });
}

async fn registry_with(layer_body: LayerBody, token: Token) -> (SocketAddr, Arc<Mock>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mock = Mock::new(addr, layer_body, token);
    serve(listener, Arc::clone(&mock));
    (addr, mock)
}

async fn registry(layer_body: LayerBody) -> SocketAddr {
    registry_with(layer_body, Token::None).await.0
}

/// F22: a connection that is open but never answers held a pull for minutes.
#[tokio::test(flavor = "multi_thread")]
async fn a_registry_that_accepts_and_never_answers_fails_in_the_read_phase() {
    let (addr, accepted) = silent_server("127.0.0.1:0").await;
    let limits = limits(2_000, 300);
    let started = Instant::now();

    let err = pull(&format!("{addr}/smoke/silent:1"), &limits)
        .await
        .expect_err("a silent registry must fail the pull");

    assert_eq!(
        timeout_of(&err),
        &RegistryTimeout {
            host: addr.to_string(),
            phase: RegistryPhase::Read,
            limit: limits.read,
        },
        "{err:#}"
    );
    let message = format!("{err:#}");
    assert!(
        message.contains(&format!(
            "registry {addr} did not answer: read timeout after 300ms"
        )),
        "{message}"
    );
    // Two attempts in all, the timed-out pre-fetch being the first; each
    // ends at its token step's version probe.
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        limits.attempts as usize,
        "one connection per attempt"
    );
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}

/// A layer whose bytes stop halfway fails on the read limit between chunks.
#[tokio::test(flavor = "multi_thread")]
async fn a_layer_that_stops_halfway_fails_in_the_read_phase() {
    let addr = registry(LayerBody::StallAfterHalf).await;
    let limits = limits(2_000, 400);

    let err = pull(&format!("{addr}/smoke/half:1"), &limits)
        .await
        .expect_err("a stalled layer must fail the pull");

    let timeout = timeout_of(&err);
    assert_eq!(timeout.phase, RegistryPhase::Read, "{err:#}");
    assert_eq!(timeout.host, addr.to_string(), "{err:#}");
}

/// The read limit is a limit on silence, not on a whole download: a layer
/// that takes longer than it, but keeps sending, is pulled.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_layer_that_keeps_sending_is_not_cut_off() {
    let gap = Duration::from_millis(100);
    let addr = registry(LayerBody::Trickle { pieces: 20, gap }).await;
    let limits = limits(2_000, 1_000);
    let started = Instant::now();

    let rootfs = pull(&format!("{addr}/smoke/slow:1"), &limits)
        .await
        .unwrap_or_else(|e| panic!("a layer that keeps sending must be pulled: {e:#}"));

    assert!(
        started.elapsed() > limits.read,
        "the layer was not slower than the read limit"
    );
    assert!(rootfs.join("bin").is_dir());
    assert!(rootfs.join("pad").is_file());
    let _ = std::fs::remove_dir_all(rootfs.parent().unwrap().parent().unwrap());
}

/// A token server that never answers fails the attempt on the read limit,
/// with the token server as the host; oci-client alone would drop that error
/// and go on without a token.
#[tokio::test(flavor = "multi_thread")]
async fn a_token_server_that_never_answers_fails_in_the_read_phase() {
    let (addr, mock) = registry_with(LayerBody::Whole, Token::Stall).await;
    // Room for the 401 of `/v2/` before the limit, so each attempt reaches
    // the token request.
    let limits = limits(2_000, 1_000);

    let err = pull(&format!("{addr}/smoke/token:1"), &limits)
        .await
        .expect_err("a silent token server must fail the pull");

    assert_eq!(
        timeout_of(&err),
        &RegistryTimeout {
            host: addr.to_string(),
            phase: RegistryPhase::Read,
            limit: limits.read,
        },
        "{err:#}"
    );
    assert_eq!(
        mock.token_requests.load(Ordering::SeqCst),
        limits.attempts as usize,
        "one token request per attempt"
    );
}

/// A pull that works asks for its token once: the pre-fetch's client serves
/// the first attempt.
#[tokio::test(flavor = "multi_thread")]
async fn a_pull_that_works_asks_for_one_token() {
    let (addr, mock) = registry_with(LayerBody::Whole, Token::Grant).await;

    let rootfs = pull(&format!("{addr}/smoke/once:1"), &limits(2_000, 2_000))
        .await
        .unwrap_or_else(|e| panic!("the pull must work: {e:#}"));

    assert!(rootfs.join("bin").is_dir());
    assert_eq!(mock.token_requests.load(Ordering::SeqCst), 1);
    let _ = std::fs::remove_dir_all(rootfs.parent().unwrap().parent().unwrap());
}

/// F22's other shape: TCP connects but the TLS handshake never ends.
/// `127.0.0.2` is not a plain-HTTP registry, so the client speaks TLS.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_tls_handshake_that_never_ends_fails_in_the_connect_phase() {
    let (addr, accepted) = silent_server("127.0.0.2:0").await;
    let limits = limits(300, 2_000);

    let err = pull(&format!("{addr}/smoke/tls:1"), &limits)
        .await
        .expect_err("a silent TLS server must fail the pull");

    assert_eq!(
        timeout_of(&err),
        &RegistryTimeout {
            host: addr.to_string(),
            phase: RegistryPhase::Connect,
            limit: limits.connect,
        },
        "{err:#}"
    );
    assert!(accepted.load(Ordering::SeqCst) >= 1);
}

/// A SYN that is never answered fails on the connect limit.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_syn_fails_in_the_connect_phase() {
    let hole = syn_blackhole("127.0.0.1:0".parse().unwrap()).unwrap();
    let limits = limits(300, 2_000);

    let err = pull(&format!("{}/smoke/syn:1", hole.addr), &limits)
        .await
        .expect_err("a dropped SYN must fail the pull");

    let timeout = timeout_of(&err);
    assert_eq!(timeout.phase, RegistryPhase::Connect, "{err:#}");
    assert_eq!(timeout.host, hole.addr.to_string(), "{err:#}");
}

/// Happy Eyeballs (RFC 6555) in the HTTP stack: `localhost` names `::1`
/// first and `::1` drops every SYN, so the client must reach the same port on
/// `127.0.0.1` long before the connect limit. Skipped where `localhost` does
/// not name `::1` first.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_family_that_drops_syn_falls_back_to_the_other_family() {
    use std::net::ToSocketAddrs;

    let mut found = None;
    for _ in 0..20 {
        let Ok(hole) = syn_blackhole("[::1]:0".parse().unwrap()) else {
            eprintln!("skipped: ::1 is not available here");
            return;
        };
        let v4 = SocketAddr::from(([127, 0, 0, 1], hole.addr.port()));
        if let Ok(listener) = TcpListener::bind(v4).await {
            found = Some((hole, listener));
            break;
        }
    }
    let (hole, listener) = found.expect("no port free on both ::1 and 127.0.0.1");
    let port = hole.addr.port();
    let resolved: Vec<SocketAddr> = ("localhost", port).to_socket_addrs().unwrap().collect();
    if resolved.first() != Some(&hole.addr) || !resolved.iter().any(SocketAddr::is_ipv4) {
        eprintln!("skipped: localhost resolves to {resolved:?}, not ::1 then 127.0.0.1");
        return;
    }
    let v4 = listener.local_addr().unwrap();
    serve(listener, Mock::new(v4, LayerBody::Whole, Token::None));
    let limits = RegistryLimits {
        connect: Duration::from_secs(30),
        read: Duration::from_secs(30),
        attempts: 1,
        first_retry_delay: Duration::from_millis(10),
    };
    let started = Instant::now();

    let rootfs = pull(&format!("localhost:{port}/smoke/family:1"), &limits)
        .await
        .unwrap_or_else(|e| panic!("the pull must fall back to 127.0.0.1: {e:#}"));

    assert!(rootfs.join("bin").is_dir());
    assert!(
        started.elapsed() < limits.connect,
        "the pull waited for the connect limit instead of racing the other family: {:?}",
        started.elapsed()
    );
    let _ = std::fs::remove_dir_all(rootfs.parent().unwrap().parent().unwrap());
}
