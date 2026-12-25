//! Shared test support: keys made for each run (nothing secret is committed),
//! JWT checks independent of the worker's signer, a fake APNs (HTTP/2 over TLS
//! with a certificate made for the run) and a fake engine.
#![allow(dead_code)]

pub mod fake_engine;

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use aws_lc_rs::encoding::AsDer;
use aws_lc_rs::signature::{self, KeyPair as _, UnparsedPublicKey};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::service::service_fn;
use hyper::{Request, Response, Version};
use hyper_util::rt::{TokioExecutor, TokioIo};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose, SanType,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

pub const TEAM_ID: &str = "TEAM123456";
pub const KEY_ID: &str = "KEY1234567";
pub const APNS_KEY_REF: &str = "secret://APNS_KEY_P8";
pub const FCM_ACCOUNT_REF: &str = "secret://FCM_SERVICE_ACCOUNT";
pub const CLIENT_EMAIL: &str = "push@iii-push-test.iam.gserviceaccount.com";
pub const PRIVATE_KEY_ID: &str = "test-key-1";

/// An APNs auth key as Apple ships it: a PKCS#8 EC P-256 PEM (`.p8`).
pub struct ApnsKey {
    pub pem: String,
    /// The uncompressed public point, to check signatures.
    pub public: Vec<u8>,
}

pub fn apns_key() -> &'static ApnsKey {
    static KEY: OnceLock<ApnsKey> = OnceLock::new();
    KEY.get_or_init(new_apns_key)
}

/// A fresh key, for rotation tests.
pub fn new_apns_key() -> ApnsKey {
    let pair = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    ApnsKey {
        pem: pair.serialize_pem(),
        public: pair.public_key_raw().to_vec(),
    }
}

/// A Google service account JSON key with an RSA-2048 key made for the run.
pub struct ServiceAccountKey {
    pub json: String,
    /// The RSAPublicKey DER, to check signatures.
    pub public: Vec<u8>,
    pub private_pem: String,
}

pub fn service_account() -> &'static ServiceAccountKey {
    static KEY: OnceLock<ServiceAccountKey> = OnceLock::new();
    KEY.get_or_init(|| {
        let pair = aws_lc_rs::rsa::KeyPair::generate(aws_lc_rs::rsa::KeySize::Rsa2048).unwrap();
        let der = AsDer::<aws_lc_rs::encoding::Pkcs8V1Der>::as_der(&pair).unwrap();
        let private_pem = pem("PRIVATE KEY", der.as_ref());
        let json = serde_json::to_string(&json!({
            "type": "service_account",
            "project_id": "iii-push-test",
            "private_key_id": PRIVATE_KEY_ID,
            "private_key": private_pem,
            "client_email": CLIENT_EMAIL,
            "client_id": "1",
            "token_uri": "https://oauth2.googleapis.com/token"
        }))
        .unwrap();
        ServiceAccountKey {
            json,
            public: pair.public_key().as_ref().to_vec(),
            private_pem,
        }
    })
}

fn pem(label: &str, der: &[u8]) -> String {
    let body = STANDARD.encode(der);
    let lines: Vec<&str> = body
        .as_bytes()
        .chunks(64)
        .map(|chunk| std::str::from_utf8(chunk).unwrap())
        .collect();
    format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        lines.join("\n")
    )
}

/// A JWT's header, claims, and whether its signature checks with `public`.
pub struct Jwt {
    pub header: Value,
    pub claims: Value,
    signing_input: Vec<u8>,
    signature: Vec<u8>,
}

impl Jwt {
    pub fn parse(token: &str) -> Self {
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3, "a JWT has three parts");
        let decode = |part: &str| URL_SAFE_NO_PAD.decode(part).unwrap();
        Self {
            header: serde_json::from_slice(&decode(parts[0])).unwrap(),
            claims: serde_json::from_slice(&decode(parts[1])).unwrap(),
            signing_input: format!("{}.{}", parts[0], parts[1]).into_bytes(),
            signature: decode(parts[2]),
        }
    }

    pub fn es256_verifies(&self, public: &[u8]) -> bool {
        UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, public)
            .verify(&self.signing_input, &self.signature)
            .is_ok()
    }

    pub fn rs256_verifies(&self, public: &[u8]) -> bool {
        UnparsedPublicKey::new(&signature::RSA_PKCS1_2048_8192_SHA256, public)
            .verify(&self.signing_input, &self.signature)
            .is_ok()
    }
}

/// A request the fake APNs received.
#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub version: Version,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    /// The provider token in `authorization: bearer <jwt>`.
    pub fn jwt(&self) -> Jwt {
        let value = self.header("authorization").expect("authorization header");
        Jwt::parse(value.strip_prefix("bearer ").expect("bearer scheme"))
    }
}

pub struct Reply {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

impl Reply {
    pub fn ok(apns_id: &str) -> Self {
        Self {
            status: 200,
            headers: vec![("apns-id", apns_id.to_owned())],
            body: String::new(),
        }
    }

    pub fn error(status: u16, reason: &str) -> Self {
        Self {
            status,
            headers: vec![],
            body: json!({ "reason": reason }).to_string(),
        }
    }

    pub fn with_header(mut self, name: &'static str, value: &str) -> Self {
        self.headers.push((name, value.to_owned()));
        self
    }
}

type Responder = Box<dyn FnMut(&Seen) -> Reply + Send>;

/// A fake APNs: HTTP/2 only, over TLS with a certificate for 127.0.0.1
/// signed by a CA made for the run.
pub struct FakeApns {
    pub url: String,
    pub ca: CertificateDer<'static>,
    seen: Arc<Mutex<Vec<Seen>>>,
    responder: Arc<Mutex<Responder>>,
    connections: Arc<AtomicUsize>,
    /// Bumped to make every open connection send GOAWAY and close.
    goaway: tokio::sync::watch::Sender<u64>,
    /// The open connections' tasks, to drop them without a word.
    open: Arc<Mutex<Vec<tokio::task::AbortHandle>>>,
    task: JoinHandle<()>,
}

impl Drop for FakeApns {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeApns {
    pub async fn start() -> Self {
        let (ca, chain, key) = certificates();
        let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .unwrap();
        config.alpn_protocols = vec![b"h2".to_vec()];
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let responder: Arc<Mutex<Responder>> =
            Arc::new(Mutex::new(Box::new(|_: &Seen| Reply::ok("apns-id-0"))));
        let connections = Arc::new(AtomicUsize::new(0));
        let (goaway, goaway_rx) = tokio::sync::watch::channel(0u64);
        let open = Arc::new(Mutex::new(Vec::new()));
        let task = tokio::spawn({
            let (seen, responder, connections, open) = (
                seen.clone(),
                responder.clone(),
                connections.clone(),
                open.clone(),
            );
            async move {
                loop {
                    let Ok((tcp, _)) = listener.accept().await else {
                        return;
                    };
                    let (acceptor, seen, responder) =
                        (acceptor.clone(), seen.clone(), responder.clone());
                    let mut goaway = goaway_rx.clone();
                    connections.fetch_add(1, Ordering::SeqCst);
                    let connection = tokio::spawn(async move {
                        let Ok(tls) = acceptor.accept(tcp).await else {
                            return;
                        };
                        let service = service_fn(move |request: Request<Incoming>| {
                            let (seen, responder) = (seen.clone(), responder.clone());
                            async move {
                                let (parts, body) = request.into_parts();
                                let body = body
                                    .collect()
                                    .await
                                    .map(|b| b.to_bytes().to_vec())
                                    .unwrap_or_default();
                                let request = Seen {
                                    method: parts.method.to_string(),
                                    path: parts.uri.path().to_owned(),
                                    version: parts.version,
                                    headers: parts
                                        .headers
                                        .iter()
                                        .map(|(k, v)| {
                                            (
                                                k.to_string(),
                                                v.to_str().unwrap_or_default().to_owned(),
                                            )
                                        })
                                        .collect(),
                                    body,
                                };
                                let reply = (responder.lock().unwrap())(&request);
                                seen.lock().unwrap().push(request);
                                let mut response = Response::builder().status(reply.status);
                                for (name, value) in reply.headers {
                                    response = response.header(name, value);
                                }
                                Ok::<_, Infallible>(
                                    response.body(Full::new(Bytes::from(reply.body))).unwrap(),
                                )
                            }
                        });
                        let connection =
                            hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                                .serve_connection(TokioIo::new(tls), service);
                        tokio::pin!(connection);
                        tokio::select! {
                            _ = connection.as_mut() => {}
                            _ = goaway.changed() => {
                                connection.as_mut().graceful_shutdown();
                                let _ = connection.await;
                            }
                        }
                    });
                    open.lock().unwrap().push(connection.abort_handle());
                }
            }
        });
        Self {
            url,
            ca,
            seen,
            responder,
            connections,
            goaway,
            open,
            task,
        }
    }

    /// Every open connection sends GOAWAY and closes, as APNs does before
    /// it restarts.
    pub fn goaway(&self) {
        self.goaway.send_modify(|n| *n += 1);
    }

    /// Every open connection drops without a word, as a lost network does.
    pub fn drop_connections(&self) {
        for connection in self.open.lock().unwrap().drain(..) {
            connection.abort();
        }
    }

    pub fn respond(&self, responder: impl FnMut(&Seen) -> Reply + Send + 'static) {
        *self.responder.lock().unwrap() = Box::new(responder);
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

/// A CA, and a leaf for 127.0.0.1 and localhost it signed.
fn certificates() -> (
    CertificateDer<'static>,
    Vec<CertificateDer<'static>>,
    PrivateKeyDer<'static>,
) {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::default();
    ca.distinguished_name = DistinguishedName::new();
    ca.distinguished_name
        .push(DnType::CommonName, "push test CA");
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let ca_cert = ca.self_signed(&ca_key).unwrap();

    let leaf_key = KeyPair::generate().unwrap();
    let mut leaf = CertificateParams::default();
    leaf.subject_alt_names = vec![
        SanType::IpAddress(std::net::IpAddr::from([127, 0, 0, 1])),
        SanType::DnsName("localhost".try_into().unwrap()),
    ];
    leaf.distinguished_name = DistinguishedName::new();
    leaf.distinguished_name
        .push(DnType::CommonName, "127.0.0.1");
    leaf.is_ca = IsCa::ExplicitNoCa;
    leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let leaf_cert = leaf
        .signed_by(&leaf_key, &Issuer::new(ca, &ca_key))
        .unwrap();
    (
        ca_cert.der().clone(),
        vec![leaf_cert.der().clone()],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der())),
    )
}
