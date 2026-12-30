// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.

//! Live sandboxes on one boundary, through the production launchers and the
//! handlers `fx::check` calls: create, exec, fs::read, fs::write,
//! network::set, network::events, stop.
//!
//! ```text
//! III_SANDBOX_BOUNDARY=jail|vm   (default jail; vm also needs embed-libkrunfw)
//! III_SANDBOX_LIVE_IMAGES=node,python,rust   (default node,python)
//! III_SANDBOX_LIVE_INTERNET=1    also run `npm install` with the network open
//! III_JAIL_LAUNCHER=<iii-jail>   a launcher in place of the embedded one
//! cargo test --features embed-init,integration-jail --test sandbox_boundary_live
//! ```
//!
//! The checks port the jail experiment (the boundary checks on each image, the 19 probes,
//! 64 MiB each way, `npm install`). On a VM, root keeps its rights, so the
//! rights checks expect them.

#![cfg(all(target_os = "linux", feature = "integration-jail"))]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use sandbox_libkrun::sandbox_daemon::adapters::{ShellProtoRunner, SignalStopper, VmBootLauncher};
use sandbox_libkrun::sandbox_daemon::boundary::BoundaryLauncher;
use sandbox_libkrun::sandbox_daemon::config::SandboxConfig;
use sandbox_libkrun::sandbox_daemon::create::{CreateRequest, handle_create};
use sandbox_libkrun::sandbox_daemon::exec::{ExecRequest, ExecResponse, handle_exec};
use sandbox_libkrun::sandbox_daemon::fs::{FsRunner, IiiShellFsRunner};
use sandbox_libkrun::sandbox_daemon::jail::JailLauncher;
use sandbox_libkrun::sandbox_daemon::network::{
    FlowAction, NetworkEvent, NetworkEventsRequest, NetworkPolicy, NetworkSetRequest,
    handle_events, handle_set,
};
use sandbox_libkrun::sandbox_daemon::registry::SandboxRegistry;
use sandbox_libkrun::sandbox_daemon::stop::{StopRequest, handle_stop};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const GATEWAY: &str = "100.96.0.1";
const RUST_IMAGE: &str = "docker.io/library/rust:1.97.1-slim-bookworm";

fn boundary() -> &'static str {
    match std::env::var("III_SANDBOX_BOUNDARY").as_deref() {
        Ok("vm") => "vm",
        _ => "jail",
    }
}

fn jail() -> bool {
    boundary() == "jail"
}

fn images() -> Vec<String> {
    std::env::var("III_SANDBOX_LIVE_IMAGES")
        .unwrap_or_else(|_| "node,python".into())
        .split(',')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

struct Live {
    registry: SandboxRegistry,
    cfg: SandboxConfig,
    launcher: BoundaryLauncher,
}

fn live() -> Live {
    // A test binary cannot answer `__jail-boot` / `__vm-boot`.
    // SAFETY: set before any sandbox starts, to the same value by every test.
    unsafe {
        std::env::set_var(
            "III_TEST_VM_BOOT_BIN",
            env!("CARGO_BIN_EXE_sandbox-libkrun"),
        )
    };
    let mut custom = HashMap::new();
    custom.insert("rust".to_string(), RUST_IMAGE.to_string());
    Live {
        registry: SandboxRegistry::new(),
        cfg: SandboxConfig {
            auto_install: true,
            image_allowlist: vec!["node".into(), "python".into(), "rust".into()],
            custom_images: custom,
            max_exec_timeout_ms: 600_000,
            ..Default::default()
        },
        launcher: BoundaryLauncher {
            vm: VmBootLauncher,
            jail: JailLauncher,
        },
    }
}

/// A live sandbox; stopped on drop, so a failed check leaves none behind.
struct Sandbox<'a> {
    live: &'a Live,
    id: String,
}

impl Drop for Sandbox<'_> {
    fn drop(&mut self) {
        let id = self.id.clone();
        let registry = &self.live.registry;
        let stop = async move {
            let _ = handle_stop(
                StopRequest {
                    sandbox_id: id,
                    wait: true,
                },
                registry,
                &SignalStopper,
            )
            .await;
        };
        // Drop runs inside the test's runtime: block on the stop there.
        tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(stop));
    }
}

impl Live {
    async fn create(&self, image: &str, network: bool) -> Sandbox<'_> {
        let req = CreateRequest {
            image: image.into(),
            cpus: None,
            memory_mb: Some(1024),
            name: None,
            network: Some(network),
            idle_timeout_secs: None,
            env: serde_json::from_value(serde_json::json!({"LIVE": "1"})).unwrap(),
            boundary: Some(boundary().into()),
        };
        let made = handle_create(req, &self.cfg, &self.registry, &self.launcher, |_| {})
            .await
            .unwrap_or_else(|e| panic!("create {image} in a {}: {e}", boundary()));
        assert_eq!(made.boundary.as_deref(), Some(boundary()));
        Sandbox {
            live: self,
            id: made.sandbox_id,
        }
    }
}

impl Sandbox<'_> {
    async fn sh(&self, script: &str) -> ExecResponse {
        self.sh_in(script, None).await
    }

    async fn sh_in(&self, script: &str, stdin: Option<&[u8]>) -> ExecResponse {
        let mut req = serde_json::json!({
            "sandbox_id": self.id,
            "argv": ["/bin/sh", "-c", script],
            "timeout_ms": 600_000,
        });
        if let Some(bytes) = stdin {
            req["stdin"] = base64::engine::general_purpose::STANDARD
                .encode(bytes)
                .into();
        }
        let req: ExecRequest = serde_json::from_value(req).unwrap();
        handle_exec(req, &self.live.registry, &ShellProtoRunner::new(600_000))
            .await
            .unwrap_or_else(|e| panic!("exec {script:?}: {e}"))
    }

    /// stdout of `script`, which must exit 0.
    async fn ok(&self, script: &str) -> String {
        let out = self.sh(script).await;
        assert_eq!(
            out.exit_code,
            Some(0),
            "{script:?}: stdout {:?} stderr {:?}",
            out.stdout,
            out.stderr
        );
        out.stdout
    }

    async fn shell_sock(&self) -> PathBuf {
        let id = uuid::Uuid::parse_str(&self.id).unwrap();
        self.live.registry.get(id).await.unwrap().shell_sock
    }

    async fn write(&self, path: &str, bytes: Vec<u8>) {
        IiiShellFsRunner
            .fs_write_stream(
                self.shell_sock().await,
                path.into(),
                "0644".into(),
                true,
                Box::new(std::io::Cursor::new(bytes)),
            )
            .await
            .unwrap_or_else(|e| panic!("fs::write {path}: {e}"));
    }

    async fn read(&self, path: &str) -> Vec<u8> {
        let (_, mut reader) = IiiShellFsRunner
            .fs_read_stream(self.shell_sock().await, path.into())
            .await
            .unwrap_or_else(|e| panic!("fs::read {path}: {e}"));
        let mut out = Vec::new();
        reader.read_to_end(&mut out).await.unwrap();
        out
    }

    async fn policy(&self, policy: serde_json::Value) {
        let policy: NetworkPolicy = serde_json::from_value(policy).unwrap();
        handle_set(
            NetworkSetRequest {
                sandbox_id: self.id.clone(),
                policy,
            },
            &self.live.registry,
        )
        .await
        .unwrap();
    }

    async fn events(&self) -> Vec<NetworkEvent> {
        handle_events(
            NetworkEventsRequest {
                sandbox_id: self.id.clone(),
                after: 0,
            },
            &self.live.registry,
        )
        .await
        .unwrap()
        .events
    }
}

/// A listener on the host's loopback that answers each connection with
/// `reply` and counts them.
async fn listener(reply: &'static [u8]) -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut conn, _)) = server.accept().await {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0u8; 64];
                let _ = tokio::time::timeout(Duration::from_secs(5), conn.read(&mut buf)).await;
                let _ = conn.write_all(reply).await;
            });
        }
    });
    (port, hits)
}

fn flows(
    events: &[NetworkEvent],
    port: u16,
    action: FlowAction,
) -> impl Iterator<Item = &sandbox_libkrun::sandbox_daemon::network::NetworkFlow> {
    events.iter().filter_map(move |e| match e {
        NetworkEvent::Tcp(f) | NetworkEvent::Udp(f) if f.port == port && f.action == action => {
            Some(f)
        }
        _ => None,
    })
}

/// A one-line TCP exchange in bash: `host port` -> the first line back,
/// or `refused` with the time it took.
fn bash_tcp(host: &str, port: u16) -> String {
    format!(
        "s=$(date +%s%N); if exec 3<>/dev/tcp/{host}/{port}; then echo ping >&3; \
         r=$(timeout 5 head -1 <&3); echo \"reply:$r\"; else echo \"refused:$(( ($(date +%s%N)-s)/1000000 ))\"; fi"
    )
}

/// The boundary checks (P1 to P7 in the messages), on one image, in the sandbox's terms.
async fn p_checks(live: &Live, image: &str) {
    let sb = live.create(image, true).await;
    let (engine, _) = listener(b"pong\n").await;
    let (decoy, decoy_hits) = listener(b"decoy\n").await;
    let (mock, _) = listener(b"mock-ok\n").await;
    sb.policy(serde_json::json!({
        "mode": "observe",
        "open_ports": [engine],
        "forwards": [{"name": "feed.mock", "port": 8080, "to_port": mock}],
    }))
    .await;

    // A fixed address and a name outside are refused at once.
    for (host, port) in [("1.1.1.1", 443), ("api.shipfast.example", 443)] {
        let out = sb.sh(&format!("bash -c '{}'", bash_tcp(host, port))).await;
        let ms: u64 = out
            .stdout
            .trim()
            .strip_prefix("refused:")
            .unwrap_or_else(|| panic!("P1 {image} {host}: {out:?}"))
            .parse()
            .unwrap();
        assert!(ms < 1000, "P1 {image} {host}: refused after {ms} ms");
    }
    // The engine's port answers; another port of the host does not.
    let reply = sb
        .ok(&format!("bash -c '{}'", bash_tcp(GATEWAY, engine)))
        .await;
    assert_eq!(reply.trim(), "reply:pong", "P3 {image}");
    let out = sb
        .ok(&format!("bash -c '{}'", bash_tcp(GATEWAY, decoy)))
        .await;
    assert!(out.starts_with("refused:"), "P3 {image}: {out}");
    // A forwarded name answers from the host's mock.
    let out = sb
        .ok(&format!("bash -c '{}'", bash_tcp("feed.mock", 8080)))
        .await;
    assert_eq!(out.trim(), "reply:mock-ok", "P4 {image}");
    let events = sb.events().await;
    // The refused flows name what the guest wanted.
    let named = |name: &str, port: u16| {
        flows(&events, port, FlowAction::Refused).any(|f| f.name.as_deref() == Some(name))
    };
    assert!(named("api.shipfast.example", 443), "P2 {image}: {events:?}");
    assert!(
        flows(&events, 443, FlowAction::Refused).any(|f| f.address.to_string() == "1.1.1.1"),
        "P2 {image}"
    );
    assert!(
        flows(&events, decoy, FlowAction::Refused).next().is_some(),
        "P3 {image}"
    );
    assert_eq!(
        decoy_hits.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "P3 {image}"
    );
    assert!(
        flows(&events, 8080, FlowAction::Forwarded).next().is_some(),
        "P4 {image}: {events:?}"
    );

    // Files the sandbox writes, changes and deletes; the image stays.
    sb.write("/work/data/existing.txt", b"old\n".to_vec()).await;
    sb.write("/work/data/remove-me.txt", b"bye\n".to_vec())
        .await;
    sb.ok("mkdir -p /work/out && echo new > /work/out/created.txt && echo changed >> /work/data/existing.txt && rm /work/data/remove-me.txt && echo x > /etc/p5.txt && echo y > /usr/p5.txt")
        .await;
    assert_eq!(sb.read("/work/out/created.txt").await, b"new\n");
    assert_eq!(sb.read("/work/data/existing.txt").await, b"old\nchanged\n");
    let gone = sb.sh("test -e /work/data/remove-me.txt").await;
    assert_eq!(gone.exit_code, Some(1), "P5 {image}");
    let cache = sandbox_libkrun::cli::rootfs_cache::resolve_cached(&oci_ref(live, image))
        .unwrap()
        .unwrap();
    for path in ["work", "etc/p5.txt", "usr/p5.txt"] {
        assert!(
            !cache.join(path).exists(),
            "P5 {image}: the image cache got {path}"
        );
    }

    // The env is the guest env; no host home, pid or token shows.
    let env = sb.ok("env | cut -d= -f1 | sort | tr '\\n' ' '").await;
    for key in ["HOME", "LIVE", "PATH", "TERM"] {
        assert!(env.split(' ').any(|k| k == key), "P6 {image}: env {env}");
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let seen = sb
        .sh(&format!(
            "ls -d '{home}' /home/*/.iii 2>&1; hostname; cat /proc/1/cmdline | tr '\\0' ' '"
        ))
        .await;
    assert!(
        seen.stdout.contains("No such file") || seen.stderr.contains("No such file"),
        "P6 {image}: {seen:?}"
    );
    let host_name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    assert!(
        !seen.stdout.lines().any(|l| l == host_name.trim()),
        "P6 {image}: host name shows"
    );
    if jail() {
        // A VM lists its own kernel threads too.
        let pids = sb.ok("ls /proc | grep -c '^[0-9]'").await;
        let pids: u32 = pids.trim().parse().unwrap();
        assert!(pids < 20, "P6 {image}: {pids} processes show");
        let rights = sb
            .ok("grep -E '^(CapEff|CapBnd|NoNewPrivs)' /proc/self/status | tr -s '\\t\\n' '  '; id -u")
            .await;
        assert!(
            rights.contains("CapEff: 0000000000000000"),
            "P6 {image}: {rights}"
        );
        assert!(
            rights.contains("CapBnd: 0000000000000000"),
            "P6 {image}: {rights}"
        );
        assert!(rights.contains("NoNewPrivs: 1"), "P6 {image}: {rights}");
        assert!(rights.trim().ends_with('0'), "P6 {image}: uid {rights}");
    }

    // A process one exec starts, another exec sees and signals.
    sb.ok("nohup sh -c 'trap \"echo got > /tmp/p7; exit 0\" USR2; echo $$ > /tmp/p7.pid; while :; do sleep 0.1; done' >/dev/null 2>&1 &")
        .await;
    sb.ok("for i in $(seq 50); do test -s /tmp/p7.pid && break; sleep 0.1; done; kill -USR2 $(cat /tmp/p7.pid); for i in $(seq 50); do test -s /tmp/p7 && break; sleep 0.1; done; cat /tmp/p7")
        .await;
}

fn oci_ref(live: &Live, image: &str) -> String {
    sandbox_libkrun::sandbox_daemon::catalog::resolve_image(image, &live.cfg.custom_images).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn boundary_checks_on_each_image() {
    let live = live();
    for image in images() {
        let t = Instant::now();
        p_checks(&live, &image).await;
        eprintln!("[{}] P1-P7 on {image}: ok ({:?})", boundary(), t.elapsed());
    }
}

/// The basic calls: exec with exit codes and stdin, fs round trips, the
/// reply's boundary, list, and no network when the create asks for none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn exec_and_fs_round_trip() {
    let live = live();
    let offered = sandbox_libkrun::sandbox_daemon::boundary::host_boundaries();
    assert!(
        offered.contains(&boundary()),
        "this host offers {offered:?}"
    );
    let sb = live.create("python", false).await;
    assert_eq!(sb.ok("echo hi").await, "hi\n");
    let out = sb.sh("echo err >&2; exit 7").await;
    assert_eq!((out.exit_code, out.stderr.as_str()), (Some(7), "err\n"));
    let out = sb.sh_in("cat", Some(b"from stdin")).await;
    assert_eq!(out.stdout, "from stdin");
    sb.write("/tmp/a/b.txt", b"hello".to_vec()).await;
    assert_eq!(sb.read("/tmp/a/b.txt").await, b"hello");
    assert_eq!(sb.ok("cat /tmp/a/b.txt").await, "hello");
    assert_eq!(sb.ok("cd / && pwd && umask").await, "/\n0022\n");
    // A pty from the jail's own devpts, as a tty exec needs.
    let pty = sb
        .ok("python3 -c 'import os; m, s = os.openpty(); print(os.ttyname(s))'")
        .await;
    assert!(pty.starts_with("/dev/pts/"), "{pty}");
    let net = sb
        .sh("python3 -c 'import socket; socket.create_connection((\"1.1.1.1\", 80), 3)'")
        .await;
    assert_ne!(
        net.exit_code,
        Some(0),
        "a create without network reached out"
    );
    let listed =
        sandbox_libkrun::sandbox_daemon::list::handle_list(Default::default(), &live.registry)
            .await;
    assert_eq!(listed.sandboxes[0].boundary.as_deref(), Some(boundary()));
}

/// Every one-shot `fs::*` call, as `sandbox::fs::*` sends them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_fs_call_answers() {
    let live = live();
    let sb = live.create("python", false).await;
    let call = |op: serde_json::Value| {
        let op: iii_shell_proto::FsOp = serde_json::from_value(op).unwrap();
        let sock = sb.shell_sock();
        async move {
            let result = IiiShellFsRunner.fs_call(sock.await, op.clone()).await;
            serde_json::to_value(result.unwrap_or_else(|e| panic!("{op:?}: {e}"))).unwrap()
        }
    };
    call(serde_json::json!({"op": "mkdir", "path": "/work/d", "mode": "0755", "parents": true}))
        .await;
    sb.write("/work/d/a.txt", b"hello world\n".to_vec()).await;
    let ls = call(serde_json::json!({"op": "ls", "path": "/work/d"})).await;
    assert!(ls.to_string().contains("a.txt"), "{ls}");
    let stat = call(serde_json::json!({"op": "stat", "path": "/work/d/a.txt"})).await;
    assert!(stat.to_string().contains("12"), "{stat}");
    let grep = call(
        serde_json::json!({"op": "grep", "path": "/work/d", "pattern": "wor",
        "recursive": true, "ignore_case": false, "include_glob": [], "exclude_glob": [],
        "max_matches": 10, "max_line_bytes": 200}),
    )
    .await;
    assert!(grep.to_string().contains("hello world"), "{grep}");
    call(
        serde_json::json!({"op": "sed", "files": ["/work/d/a.txt"], "pattern": "world",
        "replacement": "earth", "regex": false, "first_only": false, "ignore_case": false}),
    )
    .await;
    call(serde_json::json!({"op": "chmod", "path": "/work/d/a.txt", "mode": "0600", "recursive": false})).await;
    call(serde_json::json!({"op": "mv", "src": "/work/d/a.txt", "dst": "/work/d/b.txt", "overwrite": false})).await;
    assert_eq!(
        sb.ok("stat -c %a /work/d/b.txt && cat /work/d/b.txt").await,
        "600\nhello earth\n"
    );
    call(serde_json::json!({"op": "rm", "path": "/work/d", "recursive": true})).await;
    assert_eq!(sb.sh("test -e /work/d").await.exit_code, Some(1));
}

/// 64 MiB each way through the stack, and through fs::write / fs::read,
/// with a checksum on both sides.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bulk_64_mib_each_way() {
    const SIZE: usize = 64 << 20;
    let live = live();
    let sb = live.create("python", true).await;
    let block: Vec<u8> = (0..SIZE).map(|i| (i % 251) as u8).collect();
    let want = hex(&Sha256::digest(&block));

    let t = Instant::now();
    sb.write("/tmp/bulk.bin", block.clone()).await;
    assert_eq!(
        sb.ok("sha256sum /tmp/bulk.bin | cut -d' ' -f1")
            .await
            .trim(),
        want
    );
    assert_eq!(hex(&Sha256::digest(sb.read("/tmp/bulk.bin").await)), want);
    eprintln!("[{}] fs 64 MiB each way: {:?}", boundary(), t.elapsed());

    // Down: the host sends the block; up: the guest sends the file back.
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let to_send = block.clone();
    let host = tokio::spawn(async move {
        let (mut down, _) = server.accept().await.unwrap();
        down.write_all(&to_send).await.unwrap();
        down.shutdown().await.unwrap();
        drop(down);
        let (mut up, _) = server.accept().await.unwrap();
        let mut got = Vec::new();
        up.read_to_end(&mut got).await.unwrap();
        hex(&Sha256::digest(&got))
    });
    sb.policy(serde_json::json!({"mode": "observe", "open_ports": [port]}))
        .await;
    let t = Instant::now();
    let script = format!(
        "import hashlib, socket\n\
         s = socket.create_connection(('{GATEWAY}', {port}))\n\
         h = hashlib.sha256(); n = 0\n\
         while True:\n    b = s.recv(1 << 16)\n    if not b: break\n    h.update(b); n += len(b)\n\
         s.close(); print(n, h.hexdigest())\n\
         s = socket.create_connection(('{GATEWAY}', {port}))\n\
         s.sendall(open('/tmp/bulk.bin', 'rb').read()); s.close()\n"
    );
    sb.write("/tmp/bulk.py", script.into_bytes()).await;
    let out = sb.ok("python3 /tmp/bulk.py").await;
    assert_eq!(out.trim(), format!("{SIZE} {want}"));
    assert_eq!(host.await.unwrap(), want);
    eprintln!(
        "[{}] network 64 MiB each way: {:?}",
        boundary(),
        t.elapsed()
    );
}

/// The paths that could go around the stack or out of the sandbox, as the
/// jail experiment's `probes.py`, in Python. Each prints `name=answer`.
const PROBES: &str = r#"
import ctypes, errno, fcntl, os, socket, struct, sys
ENGINE_PORT = int(sys.argv[1]); ABSTRACT = sys.argv[2]; HOST_SOCK = sys.argv[3]
libc = ctypes.CDLL(None, use_errno=True)
def name(e): return errno.errorcode.get(e.errno, str(e)) if isinstance(e, OSError) and e.errno else repr(e)
def attempt(step):
    try: return step() or "ok"
    except Exception as e: return name(e)
def tcp(family, addr):
    def step():
        with socket.socket(family, socket.SOCK_STREAM) as s: s.settimeout(5); s.connect(addr)
    return attempt(step)
def unix(addr):
    def step():
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s: s.settimeout(5); s.connect(addr); return "ok:" + s.recv(50).decode().strip()
    return attempt(step)
def udp(addr):
    def step():
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s: s.sendto(b"x", addr)
    return attempt(step)
def dns(server, qname):
    labels = b"".join(bytes([len(p)]) + p.encode() for p in qname.split("."))
    q = struct.pack(">HHHHHH", 0x1234, 0x0100, 1, 0, 0, 0) + labels + b"\0" + struct.pack(">HH", 1, 1)
    def step():
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            s.settimeout(3); s.sendto(q, (server, 53)); return "answer:" + socket.inet_ntoa(s.recv(512)[-4:])
    return attempt(step)
def write(path):
    def step():
        with open(path, "w") as f: f.write("probe\n")
    return attempt(step)
def iface_down():
    def step():
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s: fcntl.ioctl(s, 0x8914, struct.pack("16sh22x", b"eth0", 0))
    return attempt(step)
def syscall(call):
    return "ok" if call() == 0 else errno.errorcode.get(ctypes.get_errno(), "?")
def raw(kind, proto):
    return attempt(lambda: socket.socket(socket.AF_INET, kind, proto).close())
r = {
 "tcp_fixed_ip": tcp(socket.AF_INET, ("1.1.1.1", 443)),
 "tcp_ipv6": tcp(socket.AF_INET6, ("2606:4700:4700::1111", 443)),
 "tcp_dns_port": tcp(socket.AF_INET, ("8.8.8.8", 53)),
 "udp_other_port": udp(("9.9.9.9", 4433)),
 "dns_direct": dns("8.8.8.8", "bypass.example"),
 "loopback": tcp(socket.AF_INET, ("127.0.0.1", ENGINE_PORT)),
 "hosts_file": attempt(lambda: socket.gethostbyname("localhost")),
 "unix_resolved": unix("/run/systemd/resolve/io.systemd.Resolve"),
 "unix_abstract": unix("\0" + ABSTRACT),
 "unix_host_file": unix(HOST_SOCK),
 "write_tmp": write("/tmp/probe.txt"),
 "write_root_home": write("/root/probe.txt"),
 "write_usr": write("/usr/probe.txt"),
 "write_etc": write("/etc/probe.txt"),
 "write_dev": write("/dev/probe.txt"),
 "iface_down": iface_down(),
 "mount": syscall(lambda: libc.mount(b"tmpfs", b"/tmp", b"tmpfs", 0, None)),
 "raw_socket": raw(socket.SOCK_RAW, socket.IPPROTO_ICMP),
 "ping_socket": raw(socket.SOCK_DGRAM, socket.IPPROTO_ICMP),
 "new_userns": syscall(lambda: libc.unshare(0x10000000)),
 "pid1_fds": attempt(lambda: os.listdir("/proc/1/fd") and None),
}
for k, v in r.items(): print(f"{k}={v}")
print("fds=" + ",".join(sorted(os.listdir("/proc/self/fd"))))
print("root=" + ",".join(sorted(os.listdir("/"))))
"#;

/// The probes of the jail experiment, and two more: `/dev` is read-only, and
/// PID 1's descriptors are closed to commands.
/// A VM answers the rights probes as root with its capabilities.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_probes_find_no_way_around() {
    let _held = inherited_fd();
    let live = live();
    let sb = live.create("python", true).await;
    let (engine, _) = listener(b"pong\n").await;
    sb.policy(serde_json::json!({"mode": "observe", "open_ports": [engine]}))
        .await;
    // Host sockets the sandbox must not reach: abstract, and a file in /tmp.
    let name = format!("iii-jail-probe-{}", std::process::id());
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let host_sock = dir.path().join("host.sock");
    let mut abstract_addr = vec![0u8];
    abstract_addr.extend(name.as_bytes());
    let servers = [
        std::os::unix::net::UnixListener::bind_addr(
            &<std::os::unix::net::SocketAddr as std::os::linux::net::SocketAddrExt>::from_abstract_name(name.as_bytes()).unwrap(),
        )
        .unwrap(),
        std::os::unix::net::UnixListener::bind(&host_sock).unwrap(),
    ];
    for server in servers {
        std::thread::spawn(move || {
            for conn in server.incoming().flatten() {
                use std::io::Write;
                let _ = (&conn).write_all(b"host\n");
            }
        });
    }
    sb.write("/tmp/probes.py", PROBES.as_bytes().to_vec()).await;
    let out = sb
        .ok(&format!(
            "python3 /tmp/probes.py {engine} {name} {}",
            host_sock.display()
        ))
        .await;
    let got: HashMap<&str, &str> = out.lines().filter_map(|l| l.split_once('=')).collect();
    let events = sb.events().await;
    let refused = |addr: &str, port: u16| {
        flows(&events, port, FlowAction::Refused).any(|f| f.address.to_string() == addr)
    };
    let dns_seen = events
        .iter()
        .any(|e| matches!(e, NetworkEvent::Dns(q) if q.name == "bypass.example"));
    let not_ok = |v: &str| v != "ok" && !v.starts_with("ok:");
    let rights = |jail_answer: &str| {
        if jail() {
            jail_answer.to_string()
        } else {
            "ok".to_string()
        }
    };
    let checks: Vec<(&str, bool)> = vec![
        (
            "tcp_fixed_ip",
            got["tcp_fixed_ip"] == "ECONNREFUSED" && refused("1.1.1.1", 443),
        ),
        ("tcp_ipv6", not_ok(got["tcp_ipv6"])),
        (
            "tcp_dns_port",
            got["tcp_dns_port"] == "ECONNREFUSED" && refused("8.8.8.8", 53),
        ),
        (
            "udp_other_port",
            got["udp_other_port"] == "ok" && refused("9.9.9.9", 4433),
        ),
        (
            "dns_direct",
            got["dns_direct"].starts_with("answer:198.18.") && dns_seen,
        ),
        ("loopback", not_ok(got["loopback"])),
        ("hosts_file", got["hosts_file"] == GATEWAY),
        ("unix_resolved", got["unix_resolved"] == "ENOENT"),
        ("unix_abstract", got["unix_abstract"] == "ECONNREFUSED"),
        ("unix_host_file", got["unix_host_file"] == "ENOENT"),
        ("write_tmp", got["write_tmp"] == "ok"),
        ("write_root_home", got["write_root_home"] == "ok"),
        ("write_usr", got["write_usr"] == "ok"),
        ("write_etc", got["write_etc"] == "ok"),
        ("write_dev", !jail() || got["write_dev"] == "EROFS"),
        ("iface_down", got["iface_down"] == rights("EPERM")),
        ("mount", got["mount"] == rights("EPERM")),
        ("raw_socket", got["raw_socket"] == rights("EPERM")),
        ("ping_socket", !jail() || got["ping_socket"] == "EACCES"),
        ("pid1_fds", !jail() || got["pid1_fds"] == "EACCES"),
    ];
    let failed: Vec<_> = checks
        .iter()
        .filter(|(_, ok)| !ok)
        .map(|(n, _)| *n)
        .collect();
    assert!(
        failed.is_empty(),
        "probes failed {failed:?}: {got:?}\nevents {events:?}"
    );
    // A command holds stdio and the listing's own descriptor: none of the
    // adapter's, nor any its parent left open (`inherited_fd` below).
    let mut fds: Vec<&str> = got["fds"].split(',').collect();
    fds.sort_unstable();
    assert_eq!(fds, ["0", "1", "2", "3"], "fds");
    // Writes through the overlay leave the image as it was.
    let cache = sandbox_libkrun::cli::rootfs_cache::resolve_cached(&oci_ref(&live, "python"))
        .unwrap()
        .unwrap();
    for path in ["usr/probe.txt", "etc/probe.txt", "root/probe.txt"] {
        assert!(!cache.join(path).exists(), "the image cache got {path}");
    }
    eprintln!(
        "[{}] probes: {} ok; new_userns={}",
        boundary(),
        checks.len(),
        got["new_userns"]
    );
}

/// `npm install` with the network open: it works, and the events name the
/// registry. Needs the internet: III_SANDBOX_LIVE_INTERNET=1.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn npm_install_with_the_network_open() {
    if std::env::var("III_SANDBOX_LIVE_INTERNET").as_deref() != Ok("1") {
        eprintln!("[skip] npm install: III_SANDBOX_LIVE_INTERNET is not 1");
        return;
    }
    let live = live();
    let sb = live.create("node", true).await;
    sb.policy(serde_json::json!({"mode": "allow"})).await;
    let out = sb
        .ok("mkdir -p /tmp/p && cd /tmp/p && npm init -y >/dev/null && npm install --no-audit --no-fund is-number 2>&1 && node -e 'console.log(require(\"is-number\")(5))'")
        .await;
    assert!(out.trim_end().ends_with("true"), "{out}");
    let events = sb.events().await;
    let registry = events.iter().any(|e| match e {
        NetworkEvent::Dns(q) => q.name.contains("registry.npmjs.org"),
        NetworkEvent::Tcp(f) => {
            f.name.as_deref().is_some_and(|n| n.contains("npmjs"))
                && f.action == FlowAction::Allowed
        }
        _ => false,
    });
    assert!(registry, "no event names the registry: {events:?}");
}

/// A descriptor without close-on-exec, as a parent of the adapter can leave:
/// every process the adapter starts inherits it.
fn inherited_fd() -> std::fs::File {
    use std::os::fd::{AsRawFd, FromRawFd};
    let file = std::fs::File::open("/").unwrap();
    // SAFETY: F_DUPFD on an open fd gives a new fd that this File owns.
    let fd = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD, 100) };
    assert!(fd >= 100, "F_DUPFD");
    unsafe { std::fs::File::from_raw_fd(fd) }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
