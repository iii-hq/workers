//! A stand-in for a provider: its description, its keys, and tokens signed
//! with them. It counts how often it was asked.
#![allow(dead_code)]
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signer, SigningKey};
use identity::engine::{Asked, Engine};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

pub const CLIENT: &str = "iii-listener";

pub fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

pub fn b64(bytes: impl AsRef<[u8]>) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

pub struct FakeProvider {
    pub issuer: String,
    /// `(kid, seed)` of the keys it lists.
    pub keys: Arc<Mutex<Vec<(String, u8)>>>,
    pub asked: Arc<AtomicUsize>,
    pub away: Arc<AtomicBool>,
    /// How long it takes to answer, in milliseconds.
    pub slow: Arc<AtomicU64>,
    /// Where its description says the keys are.
    pub certs: Arc<Mutex<String>>,
    /// The issuer its description names.
    pub says: Arc<Mutex<String>>,
}

impl FakeProvider {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}/realms/work", listener.local_addr().unwrap());
        let provider = Self {
            issuer: issuer.clone(),
            keys: Arc::new(Mutex::new(vec![("k1".into(), 1)])),
            asked: Arc::default(),
            away: Arc::default(),
            slow: Arc::default(),
            certs: Arc::new(Mutex::new(format!("{issuer}/certs"))),
            says: Arc::new(Mutex::new(issuer.clone())),
        };
        let (slow, certs) = (provider.slow.clone(), provider.certs.clone());
        let (keys, asked, away, says) = (
            provider.keys.clone(),
            provider.asked.clone(),
            provider.away.clone(),
            provider.says.clone(),
        );
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = vec![0u8; 8192];
                let read = stream.read(&mut request).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..read]).into_owned();
                let slow = slow.load(Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(slow)).await;
                let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
                let (status, body) = if away.load(Ordering::SeqCst) {
                    ("503 Service Unavailable", json!({}))
                } else if path == "/realms/work/.well-known/openid-configuration" {
                    asked.fetch_add(1, Ordering::SeqCst);
                    let says = says.lock().unwrap().clone();
                    let certs = certs.lock().unwrap().clone();
                    (
                        "200 OK",
                        json!({
                            "issuer": says,
                            "authorization_endpoint": format!("{issuer}/auth"),
                            "token_endpoint": format!("{issuer}/token"),
                            "jwks_uri": certs,
                            "response_types_supported": ["code"],
                            "subject_types_supported": ["public"],
                            "id_token_signing_alg_values_supported": ["EdDSA", "RS256"],
                        }),
                    )
                } else if path == "/realms/work/certs" {
                    let keys: Vec<Value> = keys
                        .lock()
                        .unwrap()
                        .iter()
                        .map(|(kid, seed)| {
                            json!({
                                "kty": "OKP", "crv": "Ed25519", "use": "sig", "alg": "EdDSA",
                                "kid": kid,
                                "x": b64(key(*seed).verifying_key().as_bytes()),
                            })
                        })
                        .collect();
                    ("200 OK", json!({ "keys": keys }))
                } else {
                    ("404 Not Found", json!({}))
                };
                let body = body.to_string();
                let _ = stream
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            }
        });
        provider
    }

    /// The claims of a good token, with `changes` on top; `null` removes one.
    pub fn claims(&self, changes: Value) -> Value {
        let mut claims = json!({
            "iss": self.issuer, "sub": "ada-1", "aud": CLIENT,
            "iat": now(), "exp": now() + 300,
            "name": "Ada", "groups": ["ops", "staff"],
        });
        let all = claims.as_object_mut().unwrap();
        for (name, value) in changes.as_object().unwrap() {
            if value.is_null() {
                all.remove(name);
            } else {
                all.insert(name.clone(), value.clone());
            }
        }
        claims
    }

    pub fn token(&self, changes: Value) -> String {
        sign(
            json!({"alg":"EdDSA","kid":"k1","typ":"JWT"}),
            self.claims(changes),
            1,
        )
    }

    pub fn settings(&self, changes: Value) -> Value {
        let mut settings = json!({
            "issuer": self.issuer, "client_id": CLIENT, "allowed_groups": ["ops"],
        });
        settings
            .as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        settings
    }
}

pub fn sign(header: Value, claims: Value, seed: u8) -> String {
    let signed = format!("{}.{}", b64(header.to_string()), b64(claims.to_string()));
    let signature = key(seed).sign(signed.as_bytes());
    format!("{signed}.{}", b64(signature.to_bytes()))
}

/// Signed with a secret everybody knows: the provider's public key.
pub fn sign_with_public_key(claims: Value) -> String {
    use hmac::Mac;
    let header = json!({"alg":"HS256","kid":"k1","typ":"JWT"});
    let signed = format!("{}.{}", b64(header.to_string()), b64(claims.to_string()));
    let secret = key(1).verifying_key();
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(signed.as_bytes());
    format!("{signed}.{}", b64(mac.finalize().into_bytes()))
}

pub fn with(token: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("authorization".to_owned(), format!("Bearer {token}"))])
}

/// An engine that knows the connections it is told of.
#[derive(Clone, Default)]
pub struct FakeEngine {
    pub open: Arc<Mutex<Vec<Uuid>>>,
    pub away: Arc<AtomicBool>,
}

impl Engine for FakeEngine {
    fn is_connected(&self, id: Uuid) -> Asked<'_, bool> {
        Box::pin(async move {
            match self.away.load(Ordering::SeqCst) {
                true => Err("away".to_owned()),
                false => Ok(self.open.lock().unwrap().contains(&id)),
            }
        })
    }

    fn listed(&self) -> Asked<'_, Vec<Uuid>> {
        Box::pin(async move { Ok(self.open.lock().unwrap().clone()) })
    }
}
