//! A relay on this computer that another worker opened for one clone: it has
//! the login, and git has a secret that opens the relay and nothing else.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use hmac::{Hmac, Mac};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::guard::Through;

/// The header with the secret, and the paths. The `github` worker has the
/// same: its `tests/fixtures/relay.json` is read by the tests of both.
const HEADER: &str = "x-iii-relay";
const REPOSITORY: &str = "/repository";
const PROOF: &str = "/proof/";
const CLOSE: &str = "github::relay::close";
/// For the relay to prove itself, and to close.
const SOON: Duration = Duration::from_secs(3);

/// How other workers are called. A test answers in their place.
#[async_trait]
pub trait Calls: Send + Sync {
    async fn call(&self, function: &str, payload: Value, limit: Duration) -> Result<Value, Error>;
}

#[async_trait]
impl Calls for IIIClient {
    async fn call(&self, function: &str, payload: Value, limit: Duration) -> Result<Value, Error> {
        let request = CallRequest {
            function_id: function.to_string(),
            payload,
            action: None,
            timeout_ms: Some(limit.as_millis() as u64),
        };
        IIIClient::call(self, request).await
    }
}

/// Whoever has it may use the relay. Only its hash is sent to the other
/// worker, as what a call says can be kept in a trace. Not `Debug`.
pub struct Secret(String);

impl Secret {
    pub fn new() -> Option<Self> {
        random().map(Self)
    }

    fn hash(&self) -> [u8; 32] {
        Sha256::digest(&self.0).into()
    }

    pub fn sha256(&self) -> String {
        hex(&self.hash())
    }

    /// How git gets to the relay at `port`.
    pub fn way_to(&self, port: u16) -> Option<Through> {
        let address = format!("http://{}{REPOSITORY}", host(port));
        Through::relay(&address, &format!("{HEADER}: {}", self.0))
    }

    /// Whether the relay for this secret is what answers at `port` of this
    /// computer. The other worker can run on another one, where the port is
    /// somebody else's, and nobody gets the secret to find that out.
    pub async fn is_known_at(&self, port: u16) -> bool {
        let Some(number) = random() else {
            return false;
        };
        let answer = tokio::time::timeout(SOON, ask(port, &number)).await;
        let Ok(Ok(answer)) = answer else {
            return false;
        };
        answer.starts_with(b"HTTP/1.1 200 ") && self.proves(&host(port), &number, &answer)
    }

    /// Whether `answer` ends with the proof.
    fn proves(&self, host: &str, number: &str, answer: &[u8]) -> bool {
        let start = answer.len().saturating_sub(64);
        let Some(proof) = unhex(&answer[start..]) else {
            return false;
        };
        let mac = Hmac::<Sha256>::new_from_slice(&self.hash());
        mac.is_ok_and(|mut mac| {
            mac.update(format!("iii relay\n{host}\n{number}").as_bytes());
            mac.verify_slice(&proof).is_ok()
        })
    }
}

fn host(port: u16) -> String {
    format!("127.0.0.1:{port}")
}

/// By hand, as the way there may lead over no proxy.
async fn ask(port: u16, number: &str) -> std::io::Result<Vec<u8>> {
    const MOST: u64 = 4096;
    let host = host(port);
    let mut stream = TcpStream::connect(&host).await?;
    let ask = format!("GET {PROOF}{number} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(ask.as_bytes()).await?;
    let mut answer = Vec::new();
    stream.take(MOST).read_to_end(&mut answer).await?;
    Ok(answer)
}

/// 32 random bytes, in hexadecimal digits.
fn random() -> Option<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).ok()?;
    Some(hex(&bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &[u8]) -> Option<Vec<u8>> {
    let digits = std::str::from_utf8(text).ok()?;
    let digits = digits.is_ascii().then_some(digits)?;
    let bytes = (0..digits.len()).step_by(2);
    bytes
        .map(|at| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok())
        .collect()
}

/// An open relay, with what git and a person need of it.
pub struct Relay {
    pub through: Through,
    /// The address the repository has now, when it is another.
    pub renamed_to: Option<String>,
    /// Whose login it is, for what a person is told.
    pub login: String,
    pub open: Open,
}

/// That a relay is open. It closes when this goes, however that comes about.
pub struct Open {
    id: String,
    /// `None` once it is closed.
    calls: Option<Arc<dyn Calls>>,
}

impl Open {
    pub fn new(id: String, calls: Arc<dyn Calls>) -> Self {
        let calls = Some(calls);
        Self { id, calls }
    }

    /// Waits until nothing listens there any more.
    pub async fn close(mut self) {
        if let Some(calls) = self.calls.take() {
            close(calls, std::mem::take(&mut self.id)).await;
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // Without a runtime this worker is gone, and the silence closes it.
        if let Some(calls) = self.calls.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(close(calls, std::mem::take(&mut self.id)));
        }
    }
}

async fn close(calls: Arc<dyn Calls>, id: String) {
    if calls.call(CLOSE, json!({ "id": id }), SOON).await.is_err() {
        // It closes by itself after two minutes without a word.
        tracing::warn!("a relay of the github worker could not be closed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Value {
        let list = include_str!("../../../github/tests/fixtures/relay.json");
        serde_json::from_str(list).unwrap()
    }

    #[test]
    fn the_github_worker_reads_the_same_list() {
        let list = list();
        let text = |key: &str| list[key].as_str().unwrap().to_string();
        assert_eq!(
            (text("header"), text("repository")),
            (HEADER.into(), REPOSITORY.into())
        );
        assert_eq!(text("proof_path"), PROOF);
        assert_eq!(list["close"]["function"], CLOSE);
        let secret = Secret(text("secret"));
        assert_eq!(secret.sha256(), list["open"]["request"]["secret_sha256"]);
        let (host, number, proof) = (text("host"), text("number"), text("proof"));
        let said = format!("HTTP/1.1 200 OK\r\n\r\n{proof}");
        assert!(secret.proves(&host, &number, said.as_bytes()));
        assert!(!secret.proves("127.0.0.1:1", &number, said.as_bytes()));
        assert!(!secret.proves(&host, &"7".repeat(64), said.as_bytes()));
        assert!(!Secret("other".into()).proves(&host, &number, said.as_bytes()));
        for no in [
            "",
            &proof[1..],
            &format!("{}é", &proof[2..]),
            &"g".repeat(64),
        ] {
            assert!(!secret.proves(&host, &number, no.as_bytes()), "{no}");
        }
    }

    #[test]
    fn every_secret_is_another_one() {
        let (a, b) = (Secret::new().unwrap(), Secret::new().unwrap());
        assert!(a.0 != b.0 && a.0.len() == 64 && a.sha256() != b.sha256());
        assert_ne!(a.0, a.sha256());
    }
}
