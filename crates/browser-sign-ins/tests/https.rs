//! The program's way to iii over `https`: which certificates it takes, and that
//! nothing leaves it before it has seen a good one. The servers are the test's
//! own, and so is the authority, which the program is told of by
//! `SSL_CERT_FILE`: the one of this computer is not read then, and never
//! written to.
//!
//! One test, since it sets the environment. The part with an engine returns
//! early without `iii` on the `PATH`, unless `BROWSER_TEST_REQUIRE_ENGINE` is
//! set.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_browser_sign_ins::{Address, Console, Destination, PutError, Receiver};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, date_time_ymd};
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;

#[allow(dead_code)] // The other test needs the rest.
#[path = "console/iii.rs"]
mod iii;
#[allow(dead_code)]
#[path = "console/receiver.rs"]
mod receiver;
use iii::{Paths, engine};
use receiver::{StandIn, offer, package};

/// The first byte of a TLS connection.
const TLS: u8 = 0x16;
/// The name the program is sent to, which is this computer.
const HOST: &str = "localhost";

#[test]
fn only_a_good_certificate_gets_anything() {
    let home = tempfile::tempdir().unwrap();
    let authority = Authority::new(&home.path().join("authority.pem"));
    // SAFETY: this binary has no other test, and no thread was started yet that
    // reads the environment.
    unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("SSL_CERT_FILE", home.path().join("authority.pem"));
        std::env::remove_var("SSL_CERT_DIR");
        std::env::remove_var("III_TOKEN");
    }
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            tokio::join!(
                gets_nothing("self-signed", self_signed()),
                gets_nothing("expired", authority.expired()),
                gets_nothing("for another host", authority.signs("iii.example.com")),
                a_redirect_is_not_followed(authority.signs(HOST)),
            );
            a_package_arrives(&authority, home.path()).await;
        });
}

/// A server's certificate with its key.
struct Certificate(TlsAcceptor);

impl Certificate {
    fn new(certificate: &rcgen::Certificate, key: &KeyPair) -> Self {
        let key = PrivateKeyDer::Pkcs8(key.serialize_der().into());
        // rustls wants a provider with post-quantum keys named instead. `ring`,
        // the one in this lock file, has none, and a test's server needs none.
        #[allow(deprecated)]
        let config = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.der().clone()], key)
            .unwrap();
        Self(TlsAcceptor::from(Arc::new(config)))
    }
}

fn of(host: &str) -> CertificateParams {
    CertificateParams::new(vec![host.to_string()]).unwrap()
}

/// Right in everything, but signed by nobody else.
fn self_signed() -> Certificate {
    let key = KeyPair::generate().unwrap();
    Certificate::new(&of(HOST).self_signed(&key).unwrap(), &key)
}

struct Authority(Issuer<'static, KeyPair>);

impl Authority {
    /// Its own certificate goes into `file`.
    fn new(file: &Path) -> Self {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        std::fs::write(file, params.self_signed(&key).unwrap().pem()).unwrap();
        Self(Issuer::new(params, key))
    }

    fn sign(&self, params: &CertificateParams) -> Certificate {
        let key = KeyPair::generate().unwrap();
        Certificate::new(&params.signed_by(&key, &self.0).unwrap(), &key)
    }

    fn signs(&self, host: &str) -> Certificate {
        self.sign(&of(host))
    }

    fn expired(&self) -> Certificate {
        let mut params = of(HOST);
        params.not_before = date_time_ymd(2020, 1, 1);
        params.not_after = date_time_ymd(2021, 1, 1);
        self.sign(&params)
    }
}

/// What a server saw of one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    first_byte: u8,
    /// The other side took the certificate. Before that it sends nothing that a
    /// server could read.
    taken: bool,
}

const REFUSED: Seen = Seen {
    first_byte: TLS,
    taken: false,
};

/// `https` in front of a port of this computer.
struct Door {
    address: Address,
    certificate: Mutex<TlsAcceptor>,
    seen: Mutex<Vec<Seen>>,
}

impl Door {
    async fn before(port: u16, certificate: Certificate) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let own = listener.local_addr().unwrap().port();
        let door = Arc::new(Self {
            address: Address::parse(&format!("https://{HOST}:{own}")).unwrap(),
            certificate: Mutex::new(certificate.0),
            seen: Mutex::default(),
        });
        let all = Arc::clone(&door);
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let door = Arc::clone(&all);
                tokio::spawn(async move { door.carry(client, port).await });
            }
        });
        door
    }

    async fn carry(&self, client: TcpStream, port: u16) {
        let mut first = [0];
        if !matches!(client.peek(&mut first).await, Ok(1)) {
            return;
        }
        let acceptor = self.certificate.lock().unwrap().clone();
        let client = acceptor.accept(client).await;
        self.seen.lock().unwrap().push(Seen {
            first_byte: first[0],
            taken: client.is_ok(),
        });
        let Ok(mut client) = client else {
            return;
        };
        let mut behind = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let _ = copy_bidirectional(&mut client, &mut behind).await;
    }

    fn now_shows(&self, certificate: Certificate) {
        *self.certificate.lock().unwrap() = certificate.0;
    }

    fn seen(&self) -> Vec<Seen> {
        std::mem::take(&mut *self.seen.lock().unwrap())
    }
}

/// A listener that nobody may come to.
async fn nobody() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

async fn stayed_alone(listener: &TcpListener) -> bool {
    timeout(Duration::from_millis(200), listener.accept())
        .await
        .is_err()
}

async fn gets_nothing(which: &str, certificate: Certificate) {
    let (behind, port) = nobody().await;
    let door = Door::before(port, certificate).await;
    let console = Console::new().unwrap();
    let said = console
        .knows(&door.address, Receiver::Browser, [7; 16])
        .await;
    assert_eq!(said, Err(PutError::NoSafeConnection), "{which}");
    let seen = door.seen();
    assert!(!seen.is_empty(), "{which}: nobody came");
    assert!(
        seen.iter().all(|seen| *seen == REFUSED),
        "{which}: {seen:?}"
    );
    assert!(stayed_alone(&behind).await, "{which}");
}

async fn a_redirect_is_not_followed(certificate: Certificate) {
    let (elsewhere, to) = nobody().await;
    let (server, port) = nobody().await;
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = server.accept().await {
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                head.push(stream.read_u8().await.unwrap());
            }
            let answer = format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{to}/ws\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(answer.as_bytes()).await.unwrap();
        }
    });
    let door = Door::before(port, certificate).await;
    let console = Console::new().unwrap();
    let said = console
        .knows(&door.address, Receiver::Browser, [7; 16])
        .await;
    assert_eq!(said, Err(PutError::NoSafeConnection));
    let seen = door.seen();
    assert!(seen.iter().any(|seen| seen.taken), "{seen:?}");
    assert!(seen.iter().all(|seen| seen.first_byte == TLS), "{seen:?}");
    assert!(stayed_alone(&elsewhere).await, "it followed the redirect");
}

async fn a_package_arrives(authority: &Authority, dir: &Path) {
    let Some((_engine, engine)) = engine(dir).await else {
        return;
    };
    let paths = Paths::before(engine, Some("project-a")).await;
    let door = Door::before(paths.port, authority.signs(HOST)).await;
    let offer = offer(&door.address);
    let id = offer.code().id();
    let sealed = package(&offer);
    let worker = StandIn::new(engine, Some("project-a"), offer);
    let registered = worker.iii.wait_until_registered(Duration::from_secs(10));
    registered.await.unwrap();

    let console = Console::new().unwrap();
    let said = console.knows(&door.address, Receiver::Browser, id).await;
    assert_eq!(said, Ok(()));
    assert!(door.seen().iter().all(|seen| seen.taken));
    assert_eq!(worker.calls(), ["knows"]);

    // Between the question and the package the connection breaks off, and who
    // answers then has another certificate.
    door.now_shows(self_signed());
    paths.cut();
    sleep(Duration::from_millis(100)).await;
    let put = console.put(&door.address, Receiver::Browser, sealed.clone());
    assert_eq!(put.await, Err(PutError::NoSafeConnection));
    let seen = door.seen();
    assert!(!seen.is_empty() && seen.iter().all(|seen| *seen == REFUSED));
    assert!(worker.calls().is_empty());

    door.now_shows(authority.signs(HOST));
    let put = console.put(&door.address, Receiver::Browser, sealed).await;
    assert_eq!(put, Ok(()));
    assert_eq!(*worker.values.lock().unwrap(), ["made-up-value"]);
    // The question again, the package, and the stream it came in.
    assert_eq!(worker.calls(), ["knows", "receive"]);
    let seen = door.seen();
    assert!(
        seen.iter().filter(|seen| seen.taken).count() >= 2,
        "{seen:?}"
    );
    console.close().await;
    worker.iii.shutdown_async().await;
}
