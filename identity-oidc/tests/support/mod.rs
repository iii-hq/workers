//! A stand-in for a provider: its description, its keys, and tokens signed
//! with them. It counts how often it was asked. Everybody who comes to sign in
//! is Ada, and is signed in at once.
#![allow(dead_code)]
pub mod engine;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signer, SigningKey};
use identity_oidc::proof;
use reqwest::Url;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const CLIENT: &str = "iii-team";
/// Another team's.
pub const OTHER_CLIENT: &str = "iii-other-team";
/// The team's server.
pub const SERVER: &str = "team.example.com";

/// A member's machine: its key, and the nonce of a sign-in on it.
pub fn machine() -> (SigningKey, String) {
    let key = key(7);
    let nonce = proof::nonce(&key.verifying_key());
    (key, nonce)
}

/// What the machine with `key` shows `server`.
pub fn shown_by(key: &SigningKey, first: &str, newest: &str, server: &str) -> String {
    let now = chrono::Utc::now();
    let ends = now + chrono::TimeDelta::hours(1);
    proof::show(key, first, newest, server, now, ends).0
}

/// What the member's machine shows `server`.
pub fn shown(first: &str, newest: &str, server: &str) -> String {
    shown_by(&machine().0, first, newest, server)
}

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

/// Every value of a query or a form.
pub fn fields(encoded: &str) -> HashMap<String, String> {
    let url = Url::parse(&format!("http://form/?{encoded}")).unwrap();
    url.query_pairs().into_owned().collect()
}

/// The sign-ins somebody began, and every token that was given.
#[derive(Default)]
pub struct SignIns {
    /// By their code: what the address to sign in at asked for.
    begun: Mutex<HashMap<String, HashMap<String, String>>>,
    pub given: Mutex<Vec<String>>,
    /// How long the tokens of a sign-in count, in seconds.
    pub lasts: AtomicU64,
}

impl SignIns {
    /// What the token endpoint answers. `None`: the request is refused.
    fn answer(&self, issuer: &str, asked: &HashMap<String, String>) -> Option<Value> {
        let field = |name: &str| asked.get(name).map(String::as_str);
        let client = field("client_id")?;
        let (nonce, lasts) = match field("grant_type")? {
            "authorization_code" => {
                let begun = self.begun.lock().unwrap().remove(field("code")?)?;
                let challenge = b64(Sha256::digest(field("code_verifier")?));
                if client != begun["client_id"]
                    || challenge != begun["code_challenge"]
                    || field("redirect_uri") != Some(begun["redirect_uri"].as_str())
                {
                    return None;
                }
                (json!(begun["nonce"]), self.lasts.load(Ordering::SeqCst))
            }
            // Many providers leave the nonce out of a renewed ID token.
            "refresh_token" => {
                let known = self.given.lock().unwrap();
                known.contains(asked.get("refresh_token")?).then_some(())?;
                (Value::Null, 300)
            }
            _ => return None,
        };
        let changes = json!({
            "iss": issuer, "aud": client, "nonce": nonce, "exp": now() + lasts,
            "preferred_username": "ada",
        });
        let id_token = signed(claims(issuer, changes));
        let mut given = self.given.lock().unwrap();
        let mut opaque = |kind: &str| {
            let token = format!(
                "{kind}-{}",
                b64(Sha256::digest(format!("{kind}{}", given.len())))
            );
            given.push(token.clone());
            token
        };
        let (access, refresh) = (opaque("access"), opaque("refresh"));
        given.push(id_token.clone());
        Some(json!({
            "access_token": access, "refresh_token": refresh, "id_token": id_token,
            "token_type": "Bearer", "expires_in": lasts,
        }))
    }
}

/// A request: its path, and what it sends.
async fn request(stream: &mut TcpStream) -> (String, String) {
    let mut bytes = Vec::new();
    let mut part = [0u8; 8192];
    loop {
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let head = head.to_ascii_lowercase();
            let length = head.split("content-length:").nth(1).map_or(0, |rest| {
                let length = rest.lines().next().unwrap_or_default().trim();
                length.parse().unwrap_or(0)
            });
            if body.len() >= length {
                let path = text.split(' ').nth(1).unwrap_or_default().to_owned();
                return (path, body.to_owned());
            }
        }
        match stream.read(&mut part).await {
            Ok(read) if read > 0 => bytes.extend_from_slice(&part[..read]),
            _ => return Default::default(),
        }
    }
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
    pub sign_ins: Arc<SignIns>,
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
            sign_ins: Arc::default(),
        };
        let sign_ins = provider.sign_ins.clone();
        let (slow, certs) = (provider.slow.clone(), provider.certs.clone());
        let (keys, asked, away, says) = (
            provider.keys.clone(),
            provider.asked.clone(),
            provider.away.clone(),
            provider.says.clone(),
        );
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (path, sent) = request(&mut stream).await;
                let slow = slow.load(Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(slow)).await;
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
                } else if path == "/realms/work/token" {
                    match sign_ins.answer(&issuer, &fields(&sent)) {
                        Some(answer) => ("200 OK", answer),
                        None => ("400 Bad Request", json!({ "error": "invalid_grant" })),
                    }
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

    pub fn claims(&self, changes: Value) -> Value {
        claims(&self.issuer, changes)
    }

    pub fn token(&self, changes: Value) -> String {
        signed(self.claims(changes))
    }

    /// Signs Ada in at `address`, and answers where her browser goes next.
    pub fn sign_in(&self, address: &str) -> Url {
        let address = Url::parse(address).unwrap();
        assert!(
            address
                .as_str()
                .starts_with(&format!("{}/auth?", self.issuer))
        );
        let asked = fields(address.query().unwrap());
        assert_eq!(asked["response_type"], "code");
        assert!([CLIENT, OTHER_CLIENT].contains(&asked["client_id"].as_str()));
        assert_eq!(asked["code_challenge_method"], "S256");
        let mut back = Url::parse(&asked["redirect_uri"]).unwrap();
        let mut begun = self.sign_ins.begun.lock().unwrap();
        // The nonce is for this machine's key, and the challenge for this time.
        let code = asked["code_challenge"].clone();
        back.query_pairs_mut()
            .append_pair("state", &asked["state"])
            .append_pair("code", &code);
        begun.insert(code, asked);
        back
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

/// The claims of a good token, with `changes` on top; `null` removes one.
fn claims(issuer: &str, changes: Value) -> Value {
    let mut claims = json!({
        "iss": issuer, "sub": "ada-1", "aud": CLIENT,
        "iat": now(), "exp": now() + 300,
        "name": "Ada", "groups": ["ops", "staff"],
        "nonce": machine().1,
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

fn signed(claims: Value) -> String {
    sign(json!({"alg":"EdDSA","kid":"k1","typ":"JWT"}), claims, 1)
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
