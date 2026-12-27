//! The speech providers of the worker registry, for the ones that are not on
//! this engine yet. The registry's tags say who they are, so that a provider
//! published tomorrow shows up by itself.

use std::time::{Duration, Instant};

use serde::Deserialize;
use tokio::sync::Mutex;

use crate::problem::SPEECH_PROVIDERS;

const REGISTRY: &str = "https://api.workers.iii.dev";
const FRESH: Duration = Duration::from_secs(600);
/// How long to wait before asking a registry that did not answer again.
const RETRY: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(4);
const MOST_BYTES: usize = 1024 * 1024;

/// A worker that brings a speech provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreWorker {
    pub worker: String,
    /// The provider it registers, by the convention `provider-<id>`.
    pub provider: String,
    pub listens: bool,
    pub reads: bool,
    pub brings: Vec<String>,
    pub author: Option<String>,
    pub verified: bool,
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    workers: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    name: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    dependencies: Vec<Dependency>,
    #[serde(default)]
    author: Option<Author>,
    #[serde(default)]
    total_downloads: u64,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
}

#[derive(Deserialize)]
struct Author {
    #[serde(default)]
    handle: String,
    #[serde(default)]
    verified: bool,
}

struct Seen {
    until: Instant,
    workers: Vec<StoreWorker>,
}

pub struct Store {
    url: String,
    seen: Mutex<Option<Seen>>,
}

impl Default for Store {
    fn default() -> Self {
        Self::at(REGISTRY)
    }
}

impl Store {
    pub fn at(url: &str) -> Self {
        Self {
            url: url.to_string(),
            seen: Mutex::new(None),
        }
    }

    /// The speech providers one can add. Without the network, those read last,
    /// or the ones this worker knows by itself.
    pub async fn speech_providers(&self) -> Vec<StoreWorker> {
        let mut seen = self.seen.lock().await;
        if let Some(seen) = seen.as_ref().filter(|seen| Instant::now() < seen.until) {
            return seen.workers.clone();
        }
        let (workers, last) = match self.read().await {
            Ok(workers) => (workers, FRESH),
            Err(error) => {
                tracing::debug!(%error, "the worker registry did not answer");
                let last = seen.take().map(|seen| seen.workers);
                (last.unwrap_or_else(known), RETRY)
            }
        };
        *seen = Some(Seen {
            until: Instant::now() + last,
            workers: workers.clone(),
        });
        workers
    }

    async fn read(&self) -> Result<Vec<StoreWorker>, String> {
        let client = reqwest::Client::builder()
            .user_agent(concat!("iii-voice/", env!("CARGO_PKG_VERSION")))
            .timeout(TIMEOUT)
            .build()
            .map_err(|e| e.to_string())?;
        let answer = client
            .get(format!("{}/w?tag=speech", self.url))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| e.to_string())?;
        let body = answer.bytes().await.map_err(|e| e.to_string())?;
        if body.len() > MOST_BYTES {
            return Err("the answer is too long".into());
        }
        let page: Page = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        Ok(providers(page.workers))
    }
}

/// A name that goes on the screen and into an install.
fn plain(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
}

fn providers(mut rows: Vec<Row>) -> Vec<StoreWorker> {
    let verified = |row: &Row| row.author.as_ref().is_some_and(|author| author.verified);
    rows.sort_by(|a, b| {
        (verified(b), b.total_downloads, &a.name).cmp(&(verified(a), a.total_downloads, &b.name))
    });
    rows.into_iter()
        .filter_map(|row| {
            let tagged = |tag: &str| row.tags.iter().any(|t| t == tag);
            let (listens, reads) = (tagged("stt"), tagged("tts"));
            if !plain(&row.name) || !tagged("provider") || !(listens || reads) {
                return None;
            }
            let verified = verified(&row);
            let provider = row.name.strip_prefix("provider-").unwrap_or(&row.name);
            Some(StoreWorker {
                provider: provider.to_string(),
                listens,
                reads,
                brings: row
                    .dependencies
                    .into_iter()
                    .map(|dependency| dependency.name)
                    .filter(|name| plain(name))
                    .collect(),
                author: row.author.map(|a| a.handle).filter(|handle| plain(handle)),
                verified,
                worker: row.name,
            })
        })
        .collect()
}

fn known() -> Vec<StoreWorker> {
    SPEECH_PROVIDERS
        .iter()
        .map(|known| StoreWorker {
            worker: known.worker.to_string(),
            provider: known.id.to_string(),
            listens: true,
            reads: true,
            brings: vec!["llm-router".into(), "state".into()],
            author: Some("iii".into()),
            verified: true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Answers each request in turn, then is gone.
    async fn registry(answers: Vec<(u16, String)>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            for (status, body) in answers {
                let (mut tcp, _) = listener.accept().await.unwrap();
                let mut asked = [0; 4096];
                let read = tcp.read(&mut asked).await.unwrap();
                let asked = String::from_utf8_lossy(&asked[..read]).to_string();
                assert!(asked.starts_with("GET /w?tag=speech "), "{asked}");
                let head = format!(
                    "HTTP/1.1 {status} X\r\nconnection: close\r\ncontent-length: {}\r\n\r\n",
                    body.len()
                );
                tcp.write_all(head.as_bytes()).await.unwrap();
                tcp.write_all(body.as_bytes()).await.unwrap();
            }
        });
        url
    }

    fn rows() -> String {
        serde_json::json!({ "workers": [
            { "name": "voice", "tags": ["speech", "stt", "tts"], "total_downloads": 900 },
            { "name": "provider-mira", "tags": ["provider", "speech", "tts"], "total_downloads": 50,
              "dependencies": [{ "name": "llm-router", "version": "latest" }],
              "author": { "handle": "mira", "verified": false } },
            { "name": "provider-elevenlabs", "tags": ["provider", "speech", "stt", "tts"], "total_downloads": 3,
              "dependencies": [{ "name": "llm-router" }, { "name": "state" }],
              "author": { "handle": "iii", "name": "iii", "verified": true } },
            { "name": "provider-chat", "tags": ["provider", "speech"] },
            { "name": "Bad Name; rm", "tags": ["provider", "speech", "tts"] }
        ] })
        .to_string()
    }

    #[tokio::test]
    async fn a_provider_is_known_by_its_tags_the_verified_ones_first() {
        let store = Store::at(&registry(vec![(200, rows())]).await);
        let found = store.speech_providers().await;
        let names: Vec<_> = found.iter().map(|w| w.worker.as_str()).collect();
        assert_eq!(names, ["provider-elevenlabs", "provider-mira"]);
        assert_eq!(found[0].brings, ["llm-router", "state"]);
        assert!(found[0].verified && found[0].listens && found[0].reads);
        assert_eq!(
            (found[1].provider.as_str(), found[1].listens),
            ("mira", false)
        );
        assert_eq!(found[1].author.as_deref(), Some("mira"));
        // Read once: the server above answers no second request.
        assert_eq!(store.speech_providers().await, found);
    }

    #[tokio::test]
    async fn without_the_registry_the_last_answer_or_the_known_ones_stand() {
        let offline = Store::at("http://127.0.0.1:9");
        let names: Vec<_> = offline.speech_providers().await;
        assert_eq!(names, known());

        let store = Store::at(&registry(vec![(200, rows()), (503, String::new())]).await);
        let found = store.speech_providers().await;
        store.seen.lock().await.as_mut().unwrap().until = Instant::now();
        assert_eq!(store.speech_providers().await, found);
    }
}
