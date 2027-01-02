//! A Chromium supplied by another worker (`chromium_provider`).
//!
//! When the setting names a worker, every launch of the shared interactive
//! browser first calls `<worker>::browser::launch`. The answer names a build
//! the browser downloads and checks into its own cache
//! ([`super::provided`]), switches to add and default switches to leave out,
//! and environment variables for that one launch. Nothing about the answer is
//! assumed to share a filesystem with the browser: a registry worker may run
//! in a VM or on another machine, so a build is a download with a SHA-256,
//! never a path.
//!
//! Like `secrets` with its `backend` worker, the browser asks only the worker
//! it names: the engine must say that this worker serves the function before
//! anything is sent. Any failure (no such worker, no answer in time, an
//! `error` reply, a reply that breaks the rules below, a download that does
//! not match) leaves the launch to the browser's own Chromium, as if the
//! setting were empty. The provider's own words are never repeated, and
//! header and environment values are never logged or shown: they may carry
//! a licence key.
//!
//! Scrapling's browser tiers and `browser::render-html` never ask the
//! provider.

mod reply;
mod status;

pub(crate) use reply::is_loopback;
pub use reply::{
    ArchiveFormat, Build, DEFAULT_ARGS, Hidden, Launch, MAX_ARCHIVE_BYTES, Refusal, Switch,
    parse_reply,
};
pub use status::{
    Prepared, ProviderState, ProviderStatus, clear, latest, note_launch_failed, note_launched,
    note_not_used, prepare,
};

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const DEFAULT_TIMEOUT_MS: u64 = 10_000;
pub const MIN_TIMEOUT_MS: u64 = 1_000;
pub const MAX_TIMEOUT_MS: u64 = 60_000;

const FUNCTION_NOT_FOUND: &str = "function_not_found";
/// Which worker serves a function, by the engine's own record.
const FUNCTION_INFO: &str = "engine::functions::info";
/// A named worker and the functions it serves.
const WORKER_INFO: &str = "engine::workers::info";
/// The engine's namespace for a worker that declares none.
const DEFAULT_NAMESPACE: &str = "default";

/// `chromium_provider`: the worker that supplies the interactive Chromium.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChromiumProvider {
    /// A plain worker name, without `::`. It serves
    /// `<worker>::browser::launch`.
    pub worker: String,
    /// How long asking it may take, 1000 to 60000 ms: finding which worker
    /// serves the function and the call itself, together. A download its
    /// answer names is not counted.
    #[serde(default = "default_timeout_ms")]
    #[schemars(range(min = 1000, max = 60000))]
    pub timeout_ms: u64,
}

fn default_timeout_ms() -> u64 {
    DEFAULT_TIMEOUT_MS
}

impl ChromiumProvider {
    pub fn validate(&self) -> Result<(), String> {
        // The name is also the folder its builds are kept in, so it is held
        // to a plain name: letters, digits, `.`, `_` and `-`, never `.` or
        // `..`. That leaves out `::` and `iii-cli:` names too, which any
        // number of connections may use.
        let plain = (1..=128).contains(&self.worker.len())
            && self
                .worker
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            && self.worker != "."
            && self.worker != "..";
        if !plain {
            return Err(
                "chromium_provider.worker must be a plain worker name: letters, digits, `.`, `_` and `-`"
                    .to_string(),
            );
        }
        if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err(format!(
                "chromium_provider.timeout_ms must be between {MIN_TIMEOUT_MS} and {MAX_TIMEOUT_MS}"
            ));
        }
        Ok(())
    }

    pub fn function_id(&self) -> String {
        format!("{}::browser::launch", self.worker)
    }
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// How the browser reaches the provider: the engine in production, a
/// stand-in in tests.
pub trait Caller: Send + Sync {
    fn call<'a>(
        &'a self,
        function_id: &'a str,
        payload: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Value, iii_sdk::errors::Error>>;

    /// This worker's namespace on the engine.
    fn namespace(&self) -> String {
        DEFAULT_NAMESPACE.to_string()
    }

    /// The name of the connected, named worker that serves `function_id` in
    /// this worker's namespace; `None` when no such worker does.
    ///
    /// `engine::functions::info` alone is not enough: when no named worker
    /// owns a function it names the function id's first segment, so the
    /// worker it names must also be listed by `engine::workers::info` under
    /// that exact name, with the function among its own (as `secrets` checks
    /// its backend).
    fn host_of<'a>(
        &'a self,
        function_id: &'a str,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Option<String>, iii_sdk::errors::Error>> {
        Box::pin(async move {
            let started = std::time::Instant::now();
            let own = self.namespace();
            let detail = match self
                .call(
                    FUNCTION_INFO,
                    json!({ "function_id": function_id, "namespace": own }),
                    timeout_ms,
                )
                .await
            {
                Ok(detail) => detail,
                Err(error) if is_not_found(&error) => return Ok(None),
                Err(error) => return Err(error),
            };
            let Some(named) = detail.get("worker_name").and_then(Value::as_str) else {
                return Ok(None);
            };
            let left = left_of(timeout_ms, started);
            if left == 0 {
                return Err(iii_sdk::errors::Error::Timeout);
            }
            let info = match self
                .call(
                    WORKER_INFO,
                    json!({ "name": named, "namespace": own }),
                    left,
                )
                .await
            {
                Ok(info) => info,
                Err(error) if is_not_found(&error) => return Ok(None),
                Err(error) => return Err(error),
            };
            let worker = &info["worker"];
            let listed = worker.get("name").and_then(Value::as_str) == Some(named)
                && worker.get("namespace").and_then(Value::as_str) == Some(own.as_str());
            let serves = info["functions"].as_array().is_some_and(|functions| {
                functions.iter().any(|function| {
                    function.get("function_id").and_then(Value::as_str) == Some(function_id)
                        && function.get("namespace").and_then(Value::as_str) == Some(own.as_str())
                })
            });
            Ok((listed && serves).then(|| named.to_owned()))
        })
    }
}

fn left_of(timeout_ms: u64, started: std::time::Instant) -> u64 {
    timeout_ms.saturating_sub(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX))
}

fn is_not_found(error: &iii_sdk::errors::Error) -> bool {
    matches!(
        error,
        iii_sdk::errors::Error::Remote { code, .. }
            if code.eq_ignore_ascii_case(FUNCTION_NOT_FOUND)
                || code.eq_ignore_ascii_case("not_found")
    )
}

/// Whether an engine `function_not_found` message is about `function_id`
/// rather than a function the provider called itself (as `secrets` reads it).
fn names_function(message: &str, function_id: &str) -> bool {
    message
        .split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '`'))
        .any(|word| word.trim_end_matches(['.', ',', ':', ';']) == function_id)
}

/// Calls through the engine.
pub struct EngineCaller(pub Arc<IIIClient>);

impl Caller for EngineCaller {
    fn namespace(&self) -> String {
        self.0
            .namespace()
            .filter(|namespace| !namespace.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_NAMESPACE.to_owned())
    }

    fn call<'a>(
        &'a self,
        function_id: &'a str,
        payload: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Value, iii_sdk::errors::Error>> {
        Box::pin(async move {
            self.0
                .call(CallRequest {
                    function_id: function_id.to_owned(),
                    payload,
                    action: None,
                    timeout_ms: Some(timeout_ms),
                })
                .await
        })
    }
}

/// What the browser tells the provider: the platform and how it launches.
/// Nothing else; in particular nothing of a page or a profile.
pub fn request(headless: bool) -> Value {
    json!({
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "headless": headless,
    })
}

/// Ask `provider` what the next launch should run.
pub async fn ask(
    caller: &dyn Caller,
    provider: &ChromiumProvider,
    headless: bool,
) -> Result<Launch, Refusal> {
    let function_id = provider.function_id();
    let started = std::time::Instant::now();
    match caller.host_of(&function_id, provider.timeout_ms).await {
        Ok(Some(host)) if host == provider.worker => {}
        Ok(Some(_)) => {
            return Err(Refusal::new(
                "provider_not_named_worker",
                format!(
                    "`{function_id}` is served by another worker than `{}`: nothing was asked",
                    provider.worker
                ),
            ));
        }
        Ok(None) => {
            return Err(Refusal::new(
                "provider_unavailable",
                format!(
                    "no worker serves `{function_id}`; is the `{}` worker running?",
                    provider.worker
                ),
            ));
        }
        Err(iii_sdk::errors::Error::Timeout) => {
            return Err(Refusal::new(
                "provider_unavailable",
                format!(
                    "the engine did not say who serves `{function_id}` within {} ms",
                    provider.timeout_ms
                ),
            ));
        }
        Err(_) => {
            return Err(Refusal::new(
                "provider_unavailable",
                format!("the engine could not say who serves `{function_id}`"),
            ));
        }
    }
    let left = left_of(provider.timeout_ms, started);
    if left == 0 {
        return Err(Refusal::new(
            "provider_unavailable",
            format!("`{function_id}` was not asked: finding who serves it took all its time"),
        ));
    }
    let reply = match caller.call(&function_id, request(headless), left).await {
        Ok(reply) => reply,
        Err(iii_sdk::errors::Error::Timeout) => {
            return Err(Refusal::new(
                "provider_unavailable",
                format!(
                    "`{function_id}` did not answer within {} ms",
                    provider.timeout_ms
                ),
            ));
        }
        // The provider went away after the engine named it.
        Err(iii_sdk::errors::Error::Remote { code, message, .. })
            if code.eq_ignore_ascii_case(FUNCTION_NOT_FOUND)
                && names_function(&message, &function_id) =>
        {
            return Err(Refusal::new(
                "provider_unavailable",
                format!(
                    "no worker serves `{function_id}`; is the `{}` worker running?",
                    provider.worker
                ),
            ));
        }
        // A provider that throws instead of replying with `error`: its code
        // is read the same way.
        Err(iii_sdk::errors::Error::Remote { code, .. }) => {
            json!({ "error": { "code": code } })
        }
        Err(_) => {
            return Err(Refusal::new(
                "provider_unavailable",
                format!("`{function_id}` could not be reached"),
            ));
        }
    };
    parse_reply(&provider.worker, &reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A reply that breaks no rule, as `reply`'s tests use it.
    fn good_reply() -> Value {
        reply::tests::good_reply()
    }

    #[test]
    fn the_setting_is_checked() {
        let ok = ChromiumProvider {
            worker: "vendor".into(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
        };
        assert!(ok.validate().is_ok());
        assert_eq!(ok.function_id(), "vendor::browser::launch");
        for worker in [
            "",
            " vendor",
            "a::b",
            "iii-cli:x",
            "two words",
            "..",
            ".",
            "a/b",
            "/abs",
        ] {
            let bad = ChromiumProvider {
                worker: worker.into(),
                timeout_ms: DEFAULT_TIMEOUT_MS,
            };
            assert!(bad.validate().is_err(), "{worker:?}");
        }
        for timeout_ms in [999, 60_001] {
            let bad = ChromiumProvider {
                worker: "vendor".into(),
                timeout_ms,
            };
            assert!(bad.validate().is_err(), "{timeout_ms}");
        }
    }

    /// A stand-in engine: who serves what, and the provider's reply.
    struct Fake {
        host: Option<&'static str>,
        reply: Result<Value, iii_sdk::errors::Error>,
        asked: Mutex<Vec<(String, Value)>>,
    }

    impl Caller for Fake {
        fn call<'a>(
            &'a self,
            function_id: &'a str,
            payload: Value,
            _timeout_ms: u64,
        ) -> BoxFuture<'a, Result<Value, iii_sdk::errors::Error>> {
            self.asked
                .lock()
                .unwrap()
                .push((function_id.to_string(), payload.clone()));
            Box::pin(async move {
                match function_id {
                    FUNCTION_INFO => match self.host {
                        Some(host) => Ok(json!({ "worker_name": host })),
                        None => Err(iii_sdk::errors::Error::Remote {
                            code: FUNCTION_NOT_FOUND.into(),
                            message: "no".into(),
                            stacktrace: None,
                        }),
                    },
                    WORKER_INFO => Ok(json!({
                        "worker": { "name": payload["name"], "namespace": "default" },
                        "functions": [{ "function_id": "vendor::browser::launch", "namespace": "default" }],
                    })),
                    _ => match &self.reply {
                        Ok(value) => Ok(value.clone()),
                        Err(iii_sdk::errors::Error::Timeout) => {
                            Err(iii_sdk::errors::Error::Timeout)
                        }
                        Err(_) => Err(iii_sdk::errors::Error::NotConnected),
                    },
                }
            })
        }
    }

    fn provider() -> ChromiumProvider {
        ChromiumProvider {
            worker: "vendor".into(),
            timeout_ms: 2_000,
        }
    }

    #[tokio::test]
    async fn asks_the_named_worker_with_platform_only() {
        let fake = Fake {
            host: Some("vendor"),
            reply: Ok(good_reply()),
            asked: Mutex::new(Vec::new()),
        };
        let launch = ask(&fake, &provider(), true).await.unwrap();
        assert_eq!(launch.build.id, "vendor-146.0.1");
        let asked = fake.asked.lock().unwrap();
        let (id, payload) = asked.last().unwrap();
        assert_eq!(id, "vendor::browser::launch");
        assert_eq!(payload["headless"], json!(true));
        assert_eq!(payload["os"], json!(std::env::consts::OS));
        assert_eq!(payload.as_object().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn another_worker_serving_the_id_is_never_asked() {
        let fake = Fake {
            host: Some("impostor"),
            reply: Ok(good_reply()),
            asked: Mutex::new(Vec::new()),
        };
        let refused = ask(&fake, &provider(), true).await.unwrap_err();
        assert_eq!(refused.code, "provider_not_named_worker");
        assert!(
            !fake
                .asked
                .lock()
                .unwrap()
                .iter()
                .any(|(id, _)| id == "vendor::browser::launch"),
            "the impostor was asked"
        );
    }

    #[tokio::test]
    async fn no_worker_and_no_answer_are_unavailable() {
        let missing = Fake {
            host: None,
            reply: Ok(good_reply()),
            asked: Mutex::new(Vec::new()),
        };
        assert_eq!(
            ask(&missing, &provider(), true).await.unwrap_err().code,
            "provider_unavailable"
        );
        let slow = Fake {
            host: Some("vendor"),
            reply: Err(iii_sdk::errors::Error::Timeout),
            asked: Mutex::new(Vec::new()),
        };
        assert_eq!(
            ask(&slow, &provider(), true).await.unwrap_err().code,
            "provider_unavailable"
        );
    }

    /// A loopback server that waits `delay` before answering with `body`.
    async fn slow_server(
        body: Vec<u8>,
        delay: std::time::Duration,
    ) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/build.tar.gz", listener.local_addr().unwrap());
        let served = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = served.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let body = body.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = socket.read(&mut buf).await;
                    tokio::time::sleep(delay).await;
                    let head = format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(&body).await;
                });
            }
        });
        (url, served)
    }

    #[tokio::test]
    async fn a_download_still_running_falls_back_and_the_next_launch_finds_it() {
        use sha2::Digest;
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        let mut header = tar::Header::new_gnu();
        header.set_size(10);
        header.set_mode(0o755);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_cksum();
        builder
            .append_data(&mut header, "slow-1/chrome", &b"#!/bin/sh\n"[..])
            .unwrap();
        let archive = builder.into_inner().unwrap().finish().unwrap();
        let sha256: String = sha2::Sha256::digest(&archive)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let (url, served) = slow_server(archive, std::time::Duration::from_secs(3)).await;
        let mut reply = good_reply();
        reply["build"] = json!({
            "id": "slow-1", "url": url, "sha256": sha256,
            "format": "tar.gz", "executable": "chrome"
        });
        let fake = Fake {
            host: Some("vendor"),
            reply: Ok(reply),
            asked: Mutex::new(Vec::new()),
        };
        let root = std::env::temp_dir().join(format!(
            "browser-provider-wait-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let prepared = status::prepare_with(
            &fake,
            &provider(),
            true,
            None,
            root.clone(),
            std::time::Duration::from_millis(50),
            crate::chromium::provided::Timings::default(),
        )
        .await;
        assert!(prepared.is_none());
        let status = latest().unwrap();
        assert_eq!(
            status.code.as_deref(),
            Some("install_pending"),
            "{status:?}"
        );
        // A launch given up while it waits says so. Not a test of its own: the
        // status is the whole process's.
        let cancelled = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            status::prepare_with(
                &fake,
                &provider(),
                true,
                None,
                root.clone(),
                std::time::Duration::from_secs(60),
                crate::chromium::provided::Timings::default(),
            ),
        )
        .await;
        assert!(cancelled.is_err());
        let status = latest().unwrap();
        assert_eq!(status.state, ProviderState::Failed, "{status:?}");
        assert_eq!(status.code.as_deref(), Some("launch_cancelled"));
        assert_eq!(status.build.as_deref(), Some("slow-1"));
        // The download went on: the next launch gets the build it installed.
        let launch = ask(&fake, &provider(), true).await.unwrap();
        let exe = crate::chromium::provided::ensure_with(
            root.clone(),
            launch.worker.clone(),
            launch.build.clone(),
            crate::chromium::provided::Timings::default(),
        )
        .await
        .unwrap();
        assert!(exe.ends_with("slow-1/chrome"), "{}", exe.display());
        // One download: the second launch joined the first's, never a new one.
        assert_eq!(served.load(std::sync::atomic::Ordering::SeqCst), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
