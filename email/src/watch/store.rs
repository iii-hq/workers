//! Where watches are kept: a scope of their own in this worker's private
//! namespace of `state`, one key per watch, beside the listeners' marks
//! ([`crate::provider::imap::state_marks`]).

use iii_sdk::errors::Error;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::provider::imap::state_marks::{STATE_PREFIX, StateBus};

pub const WATCH_SCOPE: &str = "email_message_watches";
/// Writes one save makes before it gives up, while another process of this
/// worker keeps changing the record.
const ATTEMPTS: usize = 3;

pub struct Store {
    bus: Arc<dyn StateBus>,
    claimed: AtomicBool,
}

impl Store {
    pub fn new(bus: Arc<dyn StateBus>) -> Self {
        Self {
            bus,
            claimed: AtomicBool::new(false),
        }
    }

    /// Every record.
    pub async fn all(&self) -> Result<Vec<Value>, Error> {
        let records = self
            .ask("email::state::list", json!({ "scope": WATCH_SCOPE }))
            .await?;
        Ok(match records {
            Value::Array(records) => records,
            _ => Vec::new(),
        })
    }

    /// Writes `record` under `key` (`null` deletes it) over `before`, what
    /// this process last knew there. The process that runs the watch is
    /// right: a record another one changed meanwhile is overwritten.
    pub async fn put(&self, key: &str, before: &Value, record: &Value) -> Result<(), Error> {
        let mut expected = before.clone();
        for _ in 0..ATTEMPTS {
            let mut request = json!({
                "scope": WATCH_SCOPE, "key": key, "value": record, "durable": true,
            });
            // Left out, it expects nothing stored.
            if !expected.is_null() {
                request["expected"] = expected;
            }
            let answer = self.ask("email::state::compare-and-set", request).await?;
            let there = answer.get("current").cloned().unwrap_or_default();
            if answer["swapped"] == true || there == *record {
                return Ok(());
            }
            expected = there;
        }
        Err(Error::Handler("another process keeps changing it".into()))
    }

    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        if !self.claimed.load(Ordering::Relaxed) {
            let claim = json!({ "functions_prefix": STATE_PREFIX, "scopes": [WATCH_SCOPE] });
            self.bus.ask("state::claim-namespace", claim).await?;
            self.claimed.store(true, Ordering::Relaxed);
        }
        let answer = self.bus.ask(function_id, payload).await;
        if answer.is_err() {
            // `state` may have restarted without the claim, which is
            // idempotent.
            self.claimed.store(false, Ordering::Relaxed);
        }
        answer
    }
}
