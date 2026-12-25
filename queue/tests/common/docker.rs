#![allow(dead_code)]
//! Docker-backed Redis/RabbitMQ containers for the redis/rabbitmq adapter
//! e2e tests.
//!
//! Skips (returns `None`) whenever `docker info` fails — no Docker daemon
//! reachable — so CI (which runs without Docker) and casual local runs stay
//! green. Each container is started with an ephemeral host port (`-p 0:<port>`,
//! so parallel test runs never collide on a fixed port) and torn down via
//! `Drop` (`docker stop`, which also removes it since it's started with
//! `--rm`).

use std::process::Command;

pub struct RedisContainer {
    container_id: String,
    pub host_port: u16,
}

impl RedisContainer {
    pub fn redis_url(&self) -> String {
        format!("redis://127.0.0.1:{}", self.host_port)
    }
}

impl Drop for RedisContainer {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["stop", "-t", "1", &self.container_id])
            .output();
    }
}

fn docker_available() -> bool {
    Command::new("docker")
        .arg("info")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/// Starts a `redis:7-alpine` container on an ephemeral host port. Returns
/// `None` (the caller should skip the test) when Docker isn't reachable or
/// the container fails to start/become ready.
pub fn start_redis() -> Option<RedisContainer> {
    if !docker_available() {
        eprintln!("[skip] docker not reachable — skipping redis adapter e2e test");
        return None;
    }

    let run_output = Command::new("docker")
        .args(["run", "-d", "--rm", "-p", "0:6379", "redis:7-alpine"])
        .output()
        .ok()?;

    if !run_output.status.success() {
        eprintln!(
            "[skip] `docker run` failed: {}",
            String::from_utf8_lossy(&run_output.stderr)
        );
        return None;
    }

    let container_id = String::from_utf8_lossy(&run_output.stdout)
        .trim()
        .to_string();
    if container_id.is_empty() {
        return None;
    }

    let host_port = resolve_mapped_port(&container_id, "6379/tcp")?;

    let container = RedisContainer {
        container_id,
        host_port,
    };

    if !wait_until_tcp_ready(container.host_port) {
        eprintln!("[skip] redis container did not become ready in time");
        return None;
    }

    Some(container)
}

/// `docker port <id> <port_spec>` prints e.g. `0.0.0.0:54321` (and often a
/// second `[::]:54321` line for the IPv6 binding) — take the first line's
/// port.
fn resolve_mapped_port(container_id: &str, port_spec: &str) -> Option<u16> {
    let port_output = Command::new("docker")
        .args(["port", container_id, port_spec])
        .output()
        .ok()?;
    if !port_output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&port_output.stdout);
    let first_line = stdout.lines().next()?;
    let port_str = first_line.rsplit(':').next()?;
    port_str.trim().parse::<u16>().ok()
}

fn wait_until_tcp_ready(host_port: u16) -> bool {
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    let addr = format!("127.0.0.1:{}", host_port);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if TcpStream::connect(&addr).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// Docker-backed RabbitMQ container for the rabbitmq adapter e2e tests.
///
/// RabbitMQ boots noticeably slower than Redis (~10-20s): the TCP port opens
/// well before the AMQP protocol handshake is actually served, so readiness
/// is checked with a real `lapin::Connection::connect` retry loop instead of
/// a bare TCP connect (see `wait_until_tcp_ready`, used for Redis).
#[cfg(feature = "rabbitmq")]
pub struct RabbitMqContainer {
    container_id: String,
    pub host_port: u16,
}

#[cfg(feature = "rabbitmq")]
impl RabbitMqContainer {
    pub fn amqp_url(&self) -> String {
        format!("amqp://127.0.0.1:{}/%2f", self.host_port)
    }

    /// Closes every client connection from the broker side, as a broker
    /// restart does, while the broker itself keeps running on the same port.
    pub fn close_all_connections(&self) {
        let output = Command::new("docker")
            .args([
                "exec",
                &self.container_id,
                "rabbitmqctl",
                "close_all_connections",
                "e2e: broker dropped connections",
            ])
            .output()
            .expect("run rabbitmqctl in the broker container");
        assert!(
            output.status.success(),
            "rabbitmqctl close_all_connections failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Stops the broker for a time: it answers nothing, and no connection ends.
    pub fn pause(&self, on: bool) {
        let to = if on { "pause" } else { "unpause" };
        let output = Command::new("docker")
            .args([to, &self.container_id])
            .output()
            .expect("run docker pause for the broker container");
        assert!(output.status.success(), "docker {to} failed");
    }

    /// Caps the default vhost at `max` client connections; the broker
    /// refuses any connection past it.
    pub fn limit_connections(&self, max: u32) {
        let output = Command::new("docker")
            .args([
                "exec",
                &self.container_id,
                "rabbitmqctl",
                "set_vhost_limits",
                "-p",
                "/",
                &format!("{{\"max-connections\": {max}}}"),
            ])
            .output()
            .expect("run rabbitmqctl in the broker container");
        assert!(
            output.status.success(),
            "rabbitmqctl set_vhost_limits failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Queues declared from now on without a type are quorum queues.
    pub fn quorum_by_default(&self) {
        self.rabbitmqctl(&[
            "update_vhost_metadata",
            "/",
            "--default-queue-type",
            "quorum",
        ]);
    }

    /// How often a message may be returned to a quorum queue, by policy.
    pub fn limit_deliveries(&self, limit: i32) {
        let limit = format!("{{\"delivery-limit\": {limit}}}");
        self.rabbitmqctl(&["set_policy", "limit", ".*", &limit, "--apply-to", "queues"]);
    }

    /// Full DLQs that refuse one more, and few returns until the broker deletes
    /// a message. It takes the place of [`Self::limit_deliveries`] for them.
    pub fn fill_dead_letters(&self, length: u32, returns: u32) {
        let full = format!(
            "{{\"delivery-limit\": {returns}, \"max-length\": {length}, \"overflow\": \"reject-publish\"}}"
        );
        self.rabbitmqctl(&[
            "set_policy",
            "full",
            "dlq",
            &full,
            "--apply-to",
            "queues",
            "--priority",
            "1",
        ]);
    }

    /// The address for a user of its own, who may make and read what `ours`
    /// matches, and write to what `writes` does.
    pub fn user_url(&self, name: &str, ours: &str, writes: &str) -> String {
        self.rabbitmqctl(&["add_user", name, name]);
        self.rabbitmqctl(&["set_permissions", "-p", "/", name, ours, writes, ours]);
        format!("amqp://{name}:{name}@127.0.0.1:{}/%2f", self.host_port)
    }

    /// The memory alarm: while it is on the broker takes no message from
    /// whoever publishes, and confirms none.
    pub fn alarm(&self, on: bool) {
        self.rabbitmqctl(&["set_vm_memory_high_watermark", if on { "0" } else { "0.6" }]);
    }

    /// A vhost of its own where queues are quorum queues unless they say
    /// otherwise.
    pub fn quorum_url(&self) -> String {
        self.rabbitmqctl(&["add_vhost", "quorum", "--default-queue-type", "quorum"]);
        self.rabbitmqctl(&["set_permissions", "-p", "quorum", "guest", ".*", ".*", ".*"]);
        format!("amqp://127.0.0.1:{}/quorum", self.host_port)
    }

    fn rabbitmqctl(&self, args: &[&str]) {
        let output = Command::new("docker")
            .args(["exec", &self.container_id, "rabbitmqctl"])
            .args(args)
            .output()
            .expect("run rabbitmqctl in the broker container");
        assert!(
            output.status.success(),
            "rabbitmqctl {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[cfg(feature = "rabbitmq")]
impl Drop for RabbitMqContainer {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["stop", "-t", "1", &self.container_id])
            .output();
    }
}

/// Starts a `rabbitmq:3-alpine` container on an ephemeral host port. Returns
/// `None` (the caller should skip the test) when Docker isn't reachable or
/// the container fails to start/become ready within the deadline.
#[cfg(feature = "rabbitmq")]
pub async fn start_rabbitmq() -> Option<RabbitMqContainer> {
    start_rabbitmq_version("3").await
}

/// The same for one version of RabbitMQ, such as `4.2`.
#[cfg(feature = "rabbitmq")]
pub async fn start_rabbitmq_version(version: &str) -> Option<RabbitMqContainer> {
    if !docker_available() {
        eprintln!("[skip] docker not reachable — skipping rabbitmq adapter e2e test");
        return None;
    }

    let run_output = Command::new("docker")
        .args(["run", "-d", "--rm", "-p", "0:5672"])
        .arg(format!("rabbitmq:{version}-alpine"))
        .output()
        .ok()?;

    if !run_output.status.success() {
        eprintln!(
            "[skip] `docker run` failed: {}",
            String::from_utf8_lossy(&run_output.stderr)
        );
        return None;
    }

    let container_id = String::from_utf8_lossy(&run_output.stdout)
        .trim()
        .to_string();
    if container_id.is_empty() {
        return None;
    }

    let host_port = resolve_mapped_port(&container_id, "5672/tcp")?;
    let container = RabbitMqContainer {
        container_id,
        host_port,
    };

    if !wait_until_amqp_ready(&container).await {
        eprintln!("[skip] rabbitmq container did not become ready in time");
        return None;
    }

    Some(container)
}

#[cfg(feature = "rabbitmq")]
async fn wait_until_amqp_ready(container: &RabbitMqContainer) -> bool {
    use tokio::time::{Duration, Instant, sleep, timeout};

    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        let url = container.amqp_url();
        let connect = lapin::Connection::connect(&url, lapin::ConnectionProperties::default());
        // A try once never ended: the broker got no header from lapin.
        match timeout(Duration::from_secs(10), connect).await {
            Ok(Ok(connection)) => {
                let _ = connection.close(200, "readiness check").await;
                return true;
            }
            _ => sleep(Duration::from_millis(300)).await,
        }
    }
    false
}

/// RabbitMQ with a TLS-only listener (`amqps`) behind a throwaway CA.
/// `ca_dir` holds just `ca.pem`; point `SSL_CERT_DIR` at it so the client's
/// native-roots lookup trusts the broker, exactly like a deployed worker.
#[cfg(feature = "rabbitmq")]
pub struct RabbitMqTlsContainer {
    container_id: String,
    work_dir: std::path::PathBuf,
    pub host_port: u16,
}

#[cfg(feature = "rabbitmq")]
impl RabbitMqTlsContainer {
    pub fn amqps_url(&self) -> String {
        format!("amqps://localhost:{}/%2f", self.host_port)
    }

    pub fn ca_dir(&self) -> std::path::PathBuf {
        self.work_dir.join("trust")
    }
}

#[cfg(feature = "rabbitmq")]
impl Drop for RabbitMqTlsContainer {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["stop", "-t", "1", &self.container_id])
            .output();
        let _ = std::fs::remove_dir_all(&self.work_dir);
    }
}

#[cfg(feature = "rabbitmq")]
fn openssl(dir: &std::path::Path, args: &[&str]) -> bool {
    Command::new("openssl")
        .current_dir(dir)
        .args(args)
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/// Starts `rabbitmq:3-alpine` with only a TLS listener (5671). Returns `None`
/// (skip) when Docker or `openssl` is unavailable or the broker never comes up.
#[cfg(feature = "rabbitmq")]
pub async fn start_rabbitmq_tls() -> Option<RabbitMqTlsContainer> {
    use std::os::unix::fs::PermissionsExt;

    if !docker_available() {
        eprintln!("[skip] docker not reachable — skipping rabbitmq amqps e2e test");
        return None;
    }

    let work_dir = std::env::temp_dir().join(format!("iii-queue-amqps-{}", uuid::Uuid::new_v4()));
    let certs = work_dir.join("certs");
    std::fs::create_dir_all(work_dir.join("trust")).ok()?;
    std::fs::create_dir_all(&certs).ok()?;
    std::fs::write(
        certs.join("server.ext"),
        "subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n",
    )
    .ok()?;
    std::fs::write(
        certs.join("tls.conf"),
        "listeners.tcp = none\n\
         listeners.ssl.default = 5671\n\
         ssl_options.cacertfile = /certs/ca.pem\n\
         ssl_options.certfile = /certs/server.pem\n\
         ssl_options.keyfile = /certs/server.key\n\
         ssl_options.verify = verify_none\n\
         ssl_options.fail_if_no_peer_cert = false\n",
    )
    .ok()?;
    let generated = openssl(
        &certs,
        &[
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            "ca.key",
            "-out",
            "ca.pem",
            "-days",
            "1",
            "-subj",
            "/CN=iii-queue-test-ca",
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-addext",
            "keyUsage=critical,keyCertSign",
        ],
    ) && openssl(
        &certs,
        &[
            "req",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            "server.key",
            "-out",
            "server.csr",
            "-subj",
            "/CN=localhost",
        ],
    ) && openssl(
        &certs,
        &[
            "x509",
            "-req",
            "-in",
            "server.csr",
            "-CA",
            "ca.pem",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-out",
            "server.pem",
            "-days",
            "1",
            "-extfile",
            "server.ext",
        ],
    );
    if !generated {
        eprintln!("[skip] openssl could not generate the test CA");
        return None;
    }
    // The broker runs as a different uid inside the container.
    for name in ["server.key", "server.pem", "ca.pem", "tls.conf"] {
        std::fs::set_permissions(certs.join(name), std::fs::Permissions::from_mode(0o644)).ok()?;
    }
    std::fs::copy(certs.join("ca.pem"), work_dir.join("trust/ca.pem")).ok()?;

    let run_output = Command::new("docker")
        .args(["run", "-d", "--rm", "-p", "0:5671", "-v"])
        .arg(format!("{}:/certs:ro", certs.display()))
        .args(["-v"])
        .arg(format!(
            "{}:/etc/rabbitmq/conf.d/20-tls.conf:ro",
            certs.join("tls.conf").display()
        ))
        .arg("rabbitmq:3-alpine")
        .output()
        .ok()?;
    if !run_output.status.success() {
        eprintln!(
            "[skip] `docker run` failed: {}",
            String::from_utf8_lossy(&run_output.stderr)
        );
        return None;
    }
    let container_id = String::from_utf8_lossy(&run_output.stdout)
        .trim()
        .to_string();
    if container_id.is_empty() {
        return None;
    }
    let host_port = resolve_mapped_port(&container_id, "5671/tcp");
    let container = RabbitMqTlsContainer {
        container_id,
        work_dir,
        host_port: host_port?,
    };

    // Listeners come up before this line is logged.
    for _ in 0..120 {
        let logs = Command::new("docker")
            .args(["logs", &container.container_id])
            .output()
            .ok()?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&logs.stdout),
            String::from_utf8_lossy(&logs.stderr)
        );
        if text.contains("Server startup complete") {
            return Some(container);
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    eprintln!("[skip] rabbitmq TLS container did not become ready in time");
    None
}
