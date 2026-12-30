//! The shared context every function handler holds: configuration, the store,
//! the platform (vault and events), the HTTP client and the in-memory
//! credential.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::{CallAction, CallRequest, IIIClient};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// What one request to the cloud is given before it fails.
pub const REQUEST_TIMEOUT_SECS: u64 = 60;

use crate::config::Config;
use crate::configuration::ConfigCell;
use crate::error::{CloudError, Res};
use crate::store::Store;
use crate::types::*;

pub type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The vault consumer name and the secret that holds a browser session token.
pub const SESSION_SECRET: &str = "IIICLOUD_SESSION";
pub const ON_CHANGE_FN: &str = "iii-cloud::on-change";

/// What the worker needs from the engine: the vault and the event call.
pub trait Platform: Send + Sync {
    /// `secrets::resolve`; `None` when the secret is not stored.
    fn secret_resolve<'a>(&'a self, name: &'a str) -> Fut<'a, Res<Option<String>>>;
    /// `secrets::compare-and-set` with `consumers: ["iii-cloud"]`; true when swapped.
    fn secret_cas<'a>(
        &'a self,
        name: &'a str,
        expected: Option<&'a str>,
        value: &'a str,
    ) -> Fut<'a, Res<bool>>;
    /// Fire-and-forget `iii-cloud::on-change`.
    fn emit(&self, event: ChangeEvent);
    /// Fire-and-forget call of an `on-*` function (`on-log`, `on-stream`), only when someone observes it.
    fn push(&self, function: &'static str, payload: Value);
    /// Whether somebody hears what is pushed of this follow.
    fn is_heard(&self, _function: &str, _follow: &str) -> bool {
        true
    }
    /// Call another function on the engine (the session and harness reads of a hand-off).
    fn call<'a>(&'a self, function: &'a str, payload: Value) -> Fut<'a, Res<Value>>;
}

pub struct IiiPlatform {
    pub iii: Arc<IIIClient>,
}

fn vault_error(e: iii_sdk::errors::Error) -> CloudError {
    match e {
        iii_sdk::errors::Error::Remote { code, .. } => CloudError::new(
            "VAULT_UNAVAILABLE",
            format!("the vault refused the call ({code})"),
        ),
        _ => CloudError::new("VAULT_UNAVAILABLE", "the vault did not answer"),
    }
}

impl Platform for IiiPlatform {
    fn secret_resolve<'a>(&'a self, name: &'a str) -> Fut<'a, Res<Option<String>>> {
        Box::pin(async move {
            let request = CallRequest {
                timeout_ms: Some(10_000),
                ..CallRequest::new(
                    "secrets::resolve",
                    json!({ "ref": format!("secret://{name}") }),
                )
            };
            match self.iii.call(request).await {
                Ok(v) => Ok(v.get("value").and_then(Value::as_str).map(str::to_owned)),
                Err(iii_sdk::errors::Error::Remote { code, .. }) if code == "SECRET_NOT_FOUND" => {
                    Ok(None)
                }
                Err(e) => Err(vault_error(e)),
            }
        })
    }

    fn secret_cas<'a>(
        &'a self,
        name: &'a str,
        expected: Option<&'a str>,
        value: &'a str,
    ) -> Fut<'a, Res<bool>> {
        Box::pin(async move {
            let request = CallRequest {
                timeout_ms: Some(10_000),
                ..CallRequest::new(
                    "secrets::compare-and-set",
                    json!({
                        "name": name,
                        "expected": expected,
                        "value": value,
                        "consumers": [crate::WORKER_NAME],
                    }),
                )
            };
            let out = self.iii.call(request).await.map_err(vault_error)?;
            Ok(out.get("swapped").and_then(Value::as_bool).unwrap_or(false))
        })
    }

    fn call<'a>(&'a self, function: &'a str, payload: Value) -> Fut<'a, Res<Value>> {
        Box::pin(async move {
            let request = CallRequest {
                timeout_ms: Some(10_000),
                ..CallRequest::new(function, payload)
            };
            self.iii.call(request).await.map_err(|e| match e {
                iii_sdk::errors::Error::Remote { code, .. } => {
                    CloudError::new("ENGINE_CALL_FAILED", format!("{function} failed ({code})"))
                }
                _ => CloudError::new("ENGINE_CALL_FAILED", format!("{function} did not answer")),
            })
        })
    }

    fn emit(&self, event: ChangeEvent) {
        self.push(
            ON_CHANGE_FN,
            serde_json::to_value(&event).unwrap_or(Value::Null),
        );
    }

    fn is_heard(&self, function: &str, follow: &str) -> bool {
        let heard = |o: &iii_sdk::Observer| {
            let of = crate::observed::follow_of(o.filters());
            of.is_none_or(|of| of == follow)
        };
        self.iii.observers(function).iter().any(heard)
    }

    fn push(&self, function: &'static str, payload: Value) {
        if !self.iii.is_observed(function) {
            return;
        }
        let iii = self.iii.clone();
        tokio::spawn(async move {
            let request = CallRequest {
                action: Some(CallAction::Void),
                ..CallRequest::new(function, payload)
            };
            if let Err(e) = iii.call(request).await {
                tracing::warn!(error = %e, function, "event call failed");
            }
        });
    }
}

/// A cloud credential, held in memory only. Never printed.
#[derive(Clone)]
pub struct Credential {
    pub method: Method,
    pub token: String,
}

/// The run a workspace has going: what it is of, how to stop it, how to wait for its end.
pub struct ActiveRun {
    pub id: String,
    pub env_id: String,
    /// The check's reuse key (HEAD, compose file, engine, environment, settings,
    /// values, Postgres image). A call attaches only to a run with the same
    /// environment and a key that is there and equal.
    pub key: Option<String>,
    /// The checks that attached to this run: the run publishes to them too.
    pub followers: Arc<Mutex<Vec<String>>>,
    pub cancel: watch::Sender<bool>,
    /// Turns true once the run's teardown is over.
    pub done: watch::Receiver<bool>,
}

pub struct Ctx {
    pub cfg: ConfigCell,
    pub store: Arc<Store>,
    pub plat: Arc<dyn Platform>,
    pub http: reqwest::Client,
    pub cred: Mutex<Option<Credential>>,
    /// Tests shrink the device poll's seconds to this.
    pub tick: Option<Duration>,
    /// Ids of the runs and deploys a task follows now.
    pub busy: Mutex<HashSet<String>>,
    /// The local run of each workspace (its path): one at a time per workspace.
    pub runs: Mutex<HashMap<String, ActiveRun>>,
    /// Ports the runs picked, held from the pick to the run's teardown.
    pub ports: Mutex<HashSet<u16>>,
    pub poller: Mutex<Option<JoinHandle<()>>>,
    /// Values the person provided in this process: redacted even when no `.env` holds them.
    pub known_secrets: Mutex<Vec<String>>,
    /// Where iii cloud's functions are called: off when waits are shrunk (the tests,
    /// whose fake iii cloud is HTTP only); a test of the functions names an engine.
    pub functions_at: Mutex<crate::cloud::FunctionsAt>,
    /// The socket to those functions, for the credential in use.
    pub link: Mutex<Option<crate::cloud::Link>>,
    /// The open follows (`logs::follow`, `stream::follow`) by id: abort one to close it.
    pub follows: Mutex<HashMap<String, JoinHandle<()>>>,
    /// The observers of the lines whose handler somebody else may observe, each with the follow it hears (None: all).
    pub overheard: Mutex<HashMap<String, Option<String>>>,
    /// The alerts now (`alerts.rs`), and what the person dismissed.
    pub alerts: Mutex<crate::alerts::AlertBook>,
    /// Logs being read (`said.rs`): two at a time in the whole worker.
    pub readings: tokio::sync::Semaphore,
    /// Searches of iii cloud's log for a word: two at a time in the whole worker, whatever calls for them.
    pub searches: tokio::sync::Semaphore,
    /// The crashes found in them.
    pub crashes: Mutex<crate::crashes::Book>,
    /// The vigil: one environment events stream per watched environment, by environment id.
    pub vigil: Mutex<HashMap<String, JoinHandle<()>>>,
    /// One start of a hand-off at a time: a second one waits for the first, and finds its hand-off.
    pub starting: tokio::sync::Mutex<()>,
    /// What a screen has to send back before an agent may act on production (`screen.rs`).
    pub confirms: crate::screen::Confirms,
    /// What every screen was last told of who may act on production (`production.rs`).
    pub told: Mutex<Vec<crate::production::InProduction>>,
    /// What a widget's form was last offered as environments (`options.rs`).
    pub environments: Mutex<crate::options::Kept>,
    /// How far iii cloud's clock is ahead of this computer's (ms), by its last answer.
    pub cloud_ahead: std::sync::atomic::AtomicI64,
}

impl Ctx {
    pub fn new(cfg: ConfigCell, store: Arc<Store>, plat: Arc<dyn Platform>) -> Arc<Self> {
        Self::with_tick(cfg, store, plat, None)
    }

    /// Like `new`, with every wait of whole seconds (device poll, deploy
    /// follow, push wait) shrunk to `tick`: for tests.
    pub fn with_tick(
        cfg: ConfigCell,
        store: Arc<Store>,
        plat: Arc<dyn Platform>,
        tick: Option<Duration>,
    ) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            plat,
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
                .user_agent(concat!("iii-cloud-worker/", env!("CARGO_PKG_VERSION")))
                .build()
                .expect("http client builds"),
            cred: Mutex::new(None),
            tick,
            busy: Mutex::new(HashSet::new()),
            runs: Mutex::new(HashMap::new()),
            ports: Mutex::new(HashSet::new()),
            poller: Mutex::new(None),
            known_secrets: Mutex::new(Vec::new()),
            functions_at: Mutex::new(if tick.is_some() {
                crate::cloud::FunctionsAt::Off
            } else {
                crate::cloud::FunctionsAt::Cloud
            }),
            link: Mutex::new(None),
            alerts: Mutex::new(crate::alerts::AlertBook::new(
                store.read(|s| s.dismissed_alerts.clone()),
            )),
            store,
            readings: tokio::sync::Semaphore::new(2),
            searches: tokio::sync::Semaphore::new(2),
            crashes: Mutex::default(),
            follows: Mutex::new(HashMap::new()),
            overheard: Mutex::new(HashMap::new()),
            vigil: Mutex::new(HashMap::new()),
            starting: Default::default(),
            confirms: Default::default(),
            told: Default::default(),
            environments: Default::default(),
            cloud_ahead: Default::default(),
        })
    }

    /// The time it is for iii cloud. This computer's clock may be off, and what iii cloud tells is in its own.
    pub fn cloud_time(&self) -> chrono::DateTime<chrono::Utc> {
        let ahead = self.cloud_ahead.load(std::sync::atomic::Ordering::Relaxed);
        chrono::Utc::now() + chrono::Duration::milliseconds(ahead)
    }

    /// The live configuration. A changed `cloud_url` signs out first: the
    /// token belongs to one cloud.
    pub async fn config(&self) -> Arc<Config> {
        let cfg = self.cfg.read().await.clone();
        let stale = self.store.read(|s| {
            s.connection
                .as_ref()
                .is_some_and(|c| c.status != ConnStatus::SignedOut && c.cloud_url != cfg.cloud_url)
        });
        if stale {
            *self.cred.lock().unwrap() = None;
            self.unlink();
            if let Some(handle) = self.poller.lock().unwrap().take() {
                handle.abort();
            }
            for (_, handle) in self.vigil.lock().unwrap().drain() {
                handle.abort();
            }
            self.set_connection(Connection::signed_out(&cfg.cloud_url));
        }
        cfg
    }

    /// The current connection, after the `cloud_url` check.
    pub async fn conn(&self) -> Connection {
        let cfg = self.config().await;
        self.connection(&cfg)
    }

    pub fn connection(&self, cfg: &Config) -> Connection {
        self.store
            .read(|s| s.connection.clone())
            .unwrap_or_else(|| Connection::signed_out(&cfg.cloud_url))
    }

    /// Forgets what each `.env` that is a pipe gave, also what of it was kept to be hidden.
    pub fn forget_pipes(&self) {
        let gave: HashSet<String> = crate::pipe::forget()
            .iter()
            .flat_map(|text| crate::local::parse_env(&String::from_utf8_lossy(text)))
            .map(|(_, value)| value)
            .collect();
        if !gave.is_empty() {
            let mut known = self.known_secrets.lock().unwrap();
            known.retain(|value| !gave.contains(value));
        }
    }

    /// Store the connection and emit `connection`; terminal unless waiting.
    pub fn set_connection(&self, connection: Connection) {
        // Nobody's, or about to be somebody's else.
        if matches!(
            connection.status,
            ConnStatus::SignedOut | ConnStatus::Waiting
        ) {
            self.forget_pipes();
        }
        let terminal = connection.status != ConnStatus::Waiting;
        let summary = match connection.status {
            ConnStatus::Connected => "signed in to iii cloud".to_string(),
            ConnStatus::Waiting => "waiting for the sign-in approval".to_string(),
            ConnStatus::Expired => "the iii cloud credential expired".to_string(),
            ConnStatus::SignedOut => "signed out of iii cloud".to_string(),
            ConnStatus::Error => "iii cloud sign-in failed".to_string(),
        };
        let changed_check = self.store.update(|s| {
            s.connection = Some(connection.clone());
            // The last refresh's error was about the connection it ran under.
            s.refresh_error = None;
            if terminal {
                s.pending_device = None;
            }
            let mut changed_check = false;
            let shown = s.check.is_some();
            // A check made while signed out says so; signed in again, it no longer does.
            if connection.status == ConnStatus::Connected {
                for (i, c) in s.check.iter_mut().chain(s.checks.iter_mut()).enumerate() {
                    let before = c.problems.len();
                    c.problems.retain(|p| p.code != "SIGN_IN_REQUIRED");
                    let dropped = (before - c.problems.len()) as u32;
                    c.here.problems = c.here.problems.saturating_sub(dropped);
                    // Index 0 is `check`, the one the page shows.
                    changed_check |= shown && i == 0 && dropped > 0;
                }
            }
            changed_check.then(|| s.check.clone()).flatten()
        });
        if let Some(check) = changed_check {
            self.emit(
                EventKind::Check,
                &check.id,
                true,
                "the signed-out problem is gone".to_string(),
                &check,
            );
        }
        self.emit(
            EventKind::Connection,
            "current",
            terminal,
            summary,
            &connection,
        );
    }

    pub fn emit<T: Serialize>(
        &self,
        kind: EventKind,
        id: &str,
        terminal: bool,
        summary: String,
        record: &T,
    ) {
        self.plat.emit(ChangeEvent {
            kind,
            id: id.to_string(),
            terminal,
            summary,
            record: serde_json::to_value(record).unwrap_or(Value::Null),
            rev: next_rev(),
        });
    }

    /// `n` seconds; a test tick stands for one second.
    pub fn secs(&self, n: u64) -> Duration {
        self.tick
            .map(|t| t * n as u32)
            .unwrap_or(Duration::from_secs(n))
    }
}

fn next_rev() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64);
    let prev = LAST
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |last| {
            Some(now.max(last + 1))
        })
        .unwrap_or(0);
    now.max(prev + 1)
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vault_that_fails_has_its_own_code() {
        let e = vault_error(iii_sdk::errors::Error::Timeout);
        assert_eq!(e.code, "VAULT_UNAVAILABLE");
    }
}
