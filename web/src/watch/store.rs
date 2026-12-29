//! Where watches are kept: in this worker's own namespace of the `state`
//! worker.
//!
//! `state::claim-namespace` reserves the scopes for the worker named `web`, and
//! `state` serves them through `web::state::get`, `list` and
//! `compare-and-set`, where writing `null` removes a key (before 0.24.0 the
//! `null` stays, and counts as nothing). Without the claim nothing is read or
//! written.
//!
//! `list` answers with a whole scope in one message, which is too small for
//! many long pages. So the ids have a scope of their own: `list` reads those,
//! and `get` one watch at a time.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::types::Watch;

/// The namespace is named after this worker: `state` gives it to no other.
const PREFIX: &str = "web";
const WATCHES: &str = "web_page_watches";
/// The `watch_id` of every stored watch, under itself.
const IDS: &str = "web_page_watch_ids";
/// Writes one save makes before it gives up, while somebody else keeps
/// changing the record.
const ATTEMPTS: usize = 3;

/// How the store reaches `state`: the engine, or a stand-in in tests.
pub trait State: Send + Sync + 'static {
    fn ask(
        &self,
        function_id: &str,
        payload: Value,
    ) -> impl Future<Output = Result<Value, Error>> + Send;
}

pub struct Store<S> {
    state: S,
    claimed: AtomicBool,
}

impl<S: State> Store<S> {
    pub fn new(state: S) -> Self {
        Self {
            state,
            claimed: AtomicBool::new(false),
        }
    }

    /// Every stored watch.
    pub async fn load(&self) -> Result<Vec<Watch>, String> {
        let listed = self
            .ask("web::state::list", json!({ "scope": IDS }))
            .await?;
        let ids: Vec<String> = match listed {
            Value::Array(ids) => ids
                .iter()
                .filter_map(|id| id.as_str().map(str::to_string))
                .collect(),
            other => return Err(format!("web::state::list answered {other}")),
        };
        let mut watches = Vec::new();
        for id in ids {
            let key = json!({ "scope": WATCHES, "key": id });
            let record = self.ask("web::state::get", key).await?;
            if record.is_null() {
                // This worker stopped between the two writes of a watch.
                self.put(IDS, &id, &Value::Null).await?;
                continue;
            }
            match serde_json::from_value(record) {
                Ok(watch) => watches.push(watch),
                Err(error) => {
                    tracing::warn!(key = %id, %error, "stored page watch not readable");
                }
            }
        }
        Ok(watches)
    }

    pub async fn save(&self, watch: &Watch) -> Result<(), String> {
        let id = &watch.spec.watch_id;
        let record = serde_json::to_value(watch).map_err(|e| e.to_string())?;
        // The id first: one without a watch is removed when they are read, a
        // watch without its id would not be found. And with every save: `state`
        // may have lost it since, and does not say so.
        self.put(IDS, id, &json!(id)).await?;
        self.put(WATCHES, id, &record).await
    }

    pub async fn forget(&self, watch_id: &str) -> Result<(), String> {
        self.put(WATCHES, watch_id, &Value::Null).await?;
        self.put(IDS, watch_id, &Value::Null).await
    }

    /// Writes `record` over whatever is there; `null` removes it. The worker
    /// that runs the watch is right.
    async fn put(&self, scope: &str, key: &str, record: &Value) -> Result<(), String> {
        let mut expected = Value::Null;
        for _ in 0..ATTEMPTS {
            let mut request = json!({
                "scope": scope,
                "key": key,
                "value": record,
                // An id is on the disk before its watch is written, from 0.22.23
                // on: an older `state` ignores this.
                "durable": scope == IDS,
            });
            // Left out, it expects nothing stored.
            if !expected.is_null() {
                request["expected"] = expected;
            }
            let answer = self.ask("web::state::compare-and-set", request).await?;
            expected = answer.get("current").cloned().unwrap_or_default();
            if answer["swapped"] == true || expected == *record {
                return Ok(());
            }
        }
        Err("somebody else keeps changing the record".into())
    }

    /// Calls one of the namespace's functions, claiming it first when that was
    /// not done yet or `state` started again without the claim.
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, String> {
        if self.claimed.load(Ordering::Relaxed) {
            match self.state.ask(function_id, payload.clone()).await {
                Err(error) if unclaimed(&error) => {}
                answer => return answer.map_err(|e| e.to_string()),
            }
        }
        self.claim().await?;
        let answer = self.state.ask(function_id, payload).await;
        answer.map_err(|e| e.to_string())
    }

    /// Harmless when the scopes are this worker's already.
    async fn claim(&self) -> Result<(), String> {
        self.claimed.store(false, Ordering::Relaxed);
        let claim = json!({ "functions_prefix": PREFIX, "scopes": [WATCHES, IDS] });
        let claimed = self.state.ask("state::claim-namespace", claim).await;
        claimed.map_err(|error| match absent(&error) {
            true => "it is not running, or older than 0.21.5".to_string(),
            false => format!("it gave this worker no namespace of its own: {error}"),
        })?;
        self.claimed.store(true, Ordering::Relaxed);
        Ok(())
    }
}

/// The function is not there.
fn absent(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. } if code == "function_not_found")
}

/// `state` does not know the scope for one of this worker's.
fn unclaimed(error: &Error) -> bool {
    absent(error)
        || matches!(error, Error::Remote { message, .. } if message.contains("INVALID_SCOPE"))
}
