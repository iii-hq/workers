//! MySQL pool wrapping `mysql_async::Pool`.

use crate::config::{PoolConfig, TlsConfig};
use crate::connector::Connector;
use crate::error::DbError;
use mysql_async::{Pool as MyPool, PoolConstraints, PoolOpts};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Clone)]
pub struct MysqlPool {
    inner: Arc<MyPool>,
    /// `tls.mode: prefer` only: the plaintext twin, used once the server
    /// turned out not to offer TLS. Pools are lazy, so the unused one costs
    /// nothing.
    fallback: Option<Arc<MyPool>>,
    use_fallback: Arc<AtomicBool>,
    db_name: Arc<str>,
    acquire_timeout: Duration,
    /// Configured ceiling. `mysql_async` exposes no live counters, so this is
    /// the only pool figure `database::health` can report for mysql.
    max_size: u32,
    /// Keeps the entry's SSH tunnel (if any) alive as long as the pool.
    connector: Arc<Connector>,
    id: super::PoolId,
}

pub type MysqlConn = mysql_async::Conn;

impl MysqlPool {
    /// `mysql_async` does not expose live pool counters, so only the
    /// configured ceiling is known. The rest stay `None` rather than being
    /// reported as zero.
    pub fn stats(&self) -> crate::pool::PoolStats {
        crate::pool::PoolStats {
            max: self.max_size,
            size: None,
            idle: None,
            waiting: None,
        }
    }

    /// A pool over a url with literal credentials (tests, tools).
    pub fn new(url: &str, pool_cfg: &PoolConfig, tls_cfg: &TlsConfig) -> Result<Self, DbError> {
        let mut db = crate::config::DatabaseConfig::from_url(url);
        db.pool = pool_cfg.clone();
        db.tls = tls_cfg.clone();
        db.validate("(unset)")
            .map_err(|message| DbError::ConfigError { message })?;
        let connector = Connector::literal("(unset)", &db)?;
        Self::from_connector(Arc::new(connector), pool_cfg)
    }

    /// A pool over a resolved connector. Connections open lazily.
    pub fn from_connector(
        connector: Arc<Connector>,
        pool_cfg: &PoolConfig,
    ) -> Result<Self, DbError> {
        let constraints =
            PoolConstraints::new(0, pool_cfg.max as usize).ok_or_else(|| DbError::ConfigError {
                message: "mysql pool constraints invalid".into(),
            })?;
        let opts = PoolOpts::default()
            .with_constraints(constraints)
            // Undoes what a call left in the session: a read leaves it
            // read-only, with its own row limit (`driver::mysql::read`).
            .with_reset_connection(true)
            .with_inactive_connection_ttl(Duration::from_millis(pool_cfg.idle_timeout_ms));
        let (tls, plain) = connector.mysql().ok_or_else(|| DbError::ConfigError {
            message: "internal: mysql pool built from a non-mysql connector".into(),
        })?;
        let make = |builder: &mysql_async::OptsBuilder| {
            Arc::new(MyPool::new(builder.clone().pool_opts(opts.clone())))
        };
        let (inner, fallback) = match (tls, plain) {
            (Some(tls), plain) => (make(tls), plain.map(make)),
            (None, Some(plain)) => (make(plain), None),
            (None, None) => {
                return Err(DbError::ConfigError {
                    message: "internal: mysql connector without options".into(),
                });
            }
        };
        Ok(Self {
            inner,
            fallback,
            use_fallback: Arc::new(AtomicBool::new(false)),
            db_name: Arc::from("(unset)"),
            acquire_timeout: Duration::from_millis(pool_cfg.acquire_timeout_ms),
            max_size: pool_cfg.max,
            connector,
            id: super::PoolId::next(),
        })
    }

    pub(crate) fn id(&self) -> super::PoolId {
        self.id
    }

    pub fn connector(&self) -> &Arc<Connector> {
        &self.connector
    }

    pub fn with_db_name(mut self, name: &str) -> Self {
        self.db_name = Arc::from(name);
        self
    }

    async fn get_conn(&self) -> Result<MysqlConn, mysql_async::Error> {
        if let Some(fallback) = &self.fallback {
            if self.use_fallback.load(Ordering::Relaxed) {
                return fallback.get_conn().await;
            }
            return match self.inner.get_conn().await {
                Err(mysql_async::Error::Driver(
                    mysql_async::DriverError::NoClientSslFlagFromServer,
                )) => {
                    // `prefer`: the server offers no TLS at all — the one
                    // case that falls back. A failed certificate check never
                    // lands here.
                    self.use_fallback.store(true, Ordering::Relaxed);
                    fallback.get_conn().await
                }
                other => other,
            };
        }
        self.inner.get_conn().await
    }

    pub async fn acquire(&self) -> Result<MysqlConn, DbError> {
        let db_name = self.db_name.to_string();
        let waited_ms = self.acquire_timeout.as_millis() as u64;
        let fut = self.get_conn();
        match tokio::time::timeout(self.acquire_timeout, fut).await {
            Ok(Ok(conn)) => Ok(conn),
            Ok(Err(e)) => {
                let class = crate::pool::tunnel_class(&self.connector)
                    .unwrap_or_else(|| classify_mysql_error(&e));
                // `mysql_async::Error::Display` can echo the server address,
                // username, and other connection details. Log the full error
                // operator-side via tracing; surface a generic message plus
                // a coarse class hint in the RPC reply so untrusted callers
                // can self-triage without seeing infra details.
                tracing::warn!(
                    driver = "mysql",
                    db = %db_name,
                    class,
                    error = ?e,
                    "pool acquire failed"
                );
                Err(DbError::DriverError {
                    driver: "mysql".into(),
                    code: None,
                    message: format!("pool connection failed ({class})"),
                    failed_index: None,
                })
            }
            Err(_) => Err(DbError::PoolTimeout {
                db: db_name,
                waited_ms,
            }),
        }
    }
}

/// Classify a `mysql_async::Error` into a coarse hint word for the RPC
/// reply. Same closed set as the postgres classifier — `tls`, `auth`,
/// `network`, `server-policy`, or `unknown` — and the same redaction
/// contract (no host/userinfo/db ever appears in the returned word).
///
/// `mysql_async::Error` is a public exhaustive enum, so this is a
/// straight `match` — no `Debug`-string sniffing required.
fn classify_mysql_error(err: &mysql_async::Error) -> &'static str {
    use mysql_async::{DriverError, Error, IoError};
    match err {
        // TLS handshake / cert chain failure (gated on the `rustls-tls`
        // feature that we already enable in Cargo.toml).
        Error::Io(IoError::Tls(_)) => "tls",
        // TCP refuse, DNS, route, peer reset, etc.
        Error::Io(IoError::Io(_)) => "network",
        // Server-side rejections by error code. The codes here cover the
        // standard auth surface (access denied, host blocked, bad SSL).
        // Everything else from the server (max_connections, replication
        // lag, etc.) lands under server-policy.
        Error::Server(s) if matches!(s.code, 1045 | 1129 | 1130 | 1156 | 1251 | 1698) => "auth",
        Error::Server(_) => "server-policy",
        Error::Driver(DriverError::ConnectionClosed) => "network",
        // `require`/`verify-*` against a server that offers no TLS.
        Error::Driver(DriverError::NoClientSslFlagFromServer) => "tls",
        // `Url(_)` shouldn't happen here — pool construction already
        // parsed the URL via `Opts::from_url`. Classify defensively.
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{TlsConfig, TlsMode};

    fn url() -> Option<String> {
        std::env::var("TEST_MYSQL_URL").ok()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn mysql_pool_acquires() {
        let Some(u) = url() else { return };
        // Local docker mysql in tests is plaintext; explicitly disable TLS.
        let tls = TlsConfig {
            mode: TlsMode::Disable,
            ..Default::default()
        };
        let pool = MysqlPool::new(&u, &PoolConfig::default(), &tls).unwrap();
        let mut conn = pool.acquire().await.unwrap();
        use mysql_async::prelude::Queryable;
        let v: Option<i64> = conn.query_first("SELECT 1").await.unwrap();
        assert_eq!(v, Some(1));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn mysql_acquire_failure_message_is_redacted() {
        // Hits a port that nothing listens on so mysql_async surfaces a
        // connect error — the non-Timeout path that previously echoed the
        // underlying error verbatim. Asserts the RPC body uses the generic
        // message, carries the `(network)` class hint, and does not leak
        // userinfo/host fragments.
        let cfg = PoolConfig {
            max: 1,
            idle_timeout_ms: 1_000,
            acquire_timeout_ms: 500,
            ..Default::default()
        };
        let tls = TlsConfig {
            mode: TlsMode::Disable,
            ..Default::default()
        };
        let url = "mysql://leaky_user:leaky_pass@127.0.0.1:1/some_db";
        let pool = MysqlPool::new(url, &cfg, &tls).unwrap();
        let err = pool.acquire().await.unwrap_err();
        let body = serde_json::to_string(&err).unwrap();
        assert!(
            body.contains("pool connection failed"),
            "expected generic message; got: {body}"
        );
        assert!(
            body.contains("(network)"),
            "expected (network) class hint for TCP-refused port 1; got: {body}"
        );
        for forbidden in ["leaky_user", "leaky_pass", "some_db"] {
            assert!(
                !body.contains(forbidden),
                "leaked `{forbidden}` in RPC body: {body}"
            );
        }
    }

    /// A self-signed certificate for `localhost` alone and its key, made by the
    /// openssl CLI (`None` without it). It is no CA, or nobody takes it from a
    /// server.
    fn certificate_for_localhost() -> Option<(String, rustls::ServerConfig)> {
        let dir = tempfile::tempdir().ok()?;
        let at = |name: &str| dir.path().join(name);
        std::fs::write(
            at("c.cnf"),
            "[req]\ndistinguished_name=dn\nx509_extensions=ext\nprompt=no\n[dn]\nCN=localhost\n\
             [ext]\nbasicConstraints=critical,CA:FALSE\nsubjectAltName=DNS:localhost\n",
        )
        .ok()?;
        let made = std::process::Command::new("openssl")
            .args([
                "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
            ])
            .arg("-config")
            .arg(at("c.cnf"))
            .arg("-keyout")
            .arg(at("k.pem"))
            .arg("-out")
            .arg(at("c.pem"))
            .output()
            .ok()?;
        assert!(made.status.success(), "{made:?}");
        let [cert, key] = ["c.pem", "k.pem"].map(|name| std::fs::read(at(name)).unwrap());
        let chain = rustls_pemfile::certs(&mut cert.as_slice())
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let key = rustls_pemfile::private_key(&mut key.as_slice())
            .unwrap()
            .unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .unwrap();
        Some((String::from_utf8(cert).unwrap(), config))
    }

    /// As much of a MySQL server as the driver needs to ask for TLS. Answers
    /// whether the driver took its certificate, then hangs up.
    fn greets_then_speaks_tls(
        listener: std::net::TcpListener,
        config: Arc<rustls::ServerConfig>,
    ) -> std::thread::JoinHandle<bool> {
        use std::io::{Read, Write};
        // LONG_PASSWORD, PROTOCOL_41, SSL, SECURE_CONNECTION, PLUGIN_AUTH.
        const CAPABILITIES: u32 = 0x1 | 0x200 | 0x800 | 0x8000 | 0x8_0000;
        let capabilities = CAPABILITIES.to_le_bytes();
        let mut greeting = b"\x0a8.4.0\0\x01\0\0\0saltsalt\0".to_vec();
        greeting.extend(&capabilities[..2]);
        greeting.extend([45, 2, 0]);
        greeting.extend(&capabilities[2..]);
        greeting.push(21);
        greeting.extend([0; 10]);
        greeting.extend(b"saltsaltsalt\0mysql_native_password\0");
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(&[greeting.len() as u8, 0, 0, 0]).unwrap();
            stream.write_all(&greeting).unwrap();
            // Its header and the 32 bytes that ask for TLS.
            stream.read_exact(&mut [0; 36]).unwrap();
            let mut tls = rustls::ServerConnection::new(config).unwrap();
            while tls.is_handshaking() {
                if tls.complete_io(&mut stream).is_err() {
                    return false;
                }
            }
            true
        })
    }

    /// What the README, the schema and the Settings say of the modes. Once the
    /// driver leaves the name out when it is asked to, this fails, and they
    /// have to change with it.
    #[tokio::test(flavor = "multi_thread")]
    async fn mysql_checks_the_host_name_in_every_mode() {
        let Some((cert, config)) = certificate_for_localhost() else {
            return;
        };
        let config = Arc::new(config);
        for mode in [
            TlsMode::Prefer,
            TlsMode::Require,
            TlsMode::VerifyCa,
            TlsMode::VerifyFull,
        ] {
            for (host, named) in [("localhost", true), ("127.0.0.1", false)] {
                let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                let port = listener.local_addr().unwrap().port();
                let server = greets_then_speaks_tls(listener, config.clone());
                let tls = TlsConfig {
                    mode,
                    ca_cert: Some(cert.clone()),
                    ..Default::default()
                };
                let url = format!("mysql://u:p@{host}:{port}/shop");
                let pool = MysqlPool::new(&url, &PoolConfig::default(), &tls).unwrap();
                assert!(pool.acquire().await.is_err(), "the server hung up");
                assert_eq!(server.join().unwrap(), named, "{mode:?} at {host}");
            }
        }
    }

    /// Unit-check the variants of `classify_mysql_error` we can construct
    /// without a live server. `mysql_async::Error` is public so each branch
    /// is exercised directly; covers the contract that auth maps to "auth"
    /// and other server errors map to "server-policy".
    #[test]
    fn classify_mysql_error_branches() {
        use mysql_async::{Error, ServerError};
        // 1045 = ER_ACCESS_DENIED_ERROR — the canonical "wrong password".
        let auth = Error::Server(ServerError {
            code: 1045,
            message: "Access denied".into(),
            state: "28000".into(),
        });
        assert_eq!(classify_mysql_error(&auth), "auth");
        // 1040 = ER_CON_COUNT_ERROR ("too many connections") — server-policy.
        let policy = Error::Server(ServerError {
            code: 1040,
            message: "Too many connections".into(),
            state: "08004".into(),
        });
        assert_eq!(classify_mysql_error(&policy), "server-policy");
    }
}
