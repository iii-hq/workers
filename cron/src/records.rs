//! This worker's private records in the State worker.
//!
//! `state::claim-namespace` reserves two scopes for the worker named `cron`:
//! they leave the public `state::*` functions and `state::on-changed`, and
//! State serves them through `cron::state::get`, `list` and
//! `compare-and-set`. The last is the only way to write, so two writers never
//! overwrite each other, and with `durable` it answers once the scope is on
//! disk. Writing `null` deletes: State removes the key, and an older one keeps
//! it with a `null`. Nothing here tells the two apart, and nothing else does.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};

/// The schedules, by id. Written when a person (or an agent) changes one.
pub const SCHEDULES: &str = "cron_schedules";
/// What each schedule did, by the schedule's id. Apart from the schedules
/// because State's `kv` adapter writes a whole scope at a time: a run never
/// rewrites a schedule.
pub const RUNS: &str = "cron_runs";

/// The namespace is named after this worker: State gives it to no other.
const PREFIX: &str = "cron";
const TIMEOUT: Duration = Duration::from_secs(10);

/// State did not do what it was asked. The write may have been made all the
/// same: whoever asked reads the record again, or repeats the write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable(pub String);

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<Error> for Unavailable {
    fn from(error: Error) -> Self {
        Self(error.to_string())
    }
}

/// What a compare-and-set did.
#[derive(Debug, Clone, PartialEq)]
pub struct Swap {
    pub swapped: bool,
    /// What is stored, when it did not swap: `null` when nothing is.
    pub current: Value,
    /// Whether the write outlives State: asked for, done, and not into a
    /// store that keeps everything in memory.
    pub durable: bool,
}

impl Swap {
    /// Whether `value` is what is stored now, by this write or by an earlier
    /// try of it.
    pub fn stored(&self, value: &Value) -> bool {
        self.swapped || self.current == *value
    }
}

#[derive(Clone)]
pub struct Records {
    bus: Arc<dyn Bus>,
}

impl Records {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self { bus }
    }

    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Unavailable> {
        Ok(self
            .bus
            .call(Outgoing::new(function_id, payload, TIMEOUT))
            .await?)
    }

    /// Reserves the two scopes. Harmless when they already are.
    pub async fn claim(&self) -> Result<(), Unavailable> {
        let request = json!({ "functions_prefix": PREFIX, "scopes": [SCHEDULES, RUNS] });
        self.ask("state::claim-namespace", request).await?;
        Ok(())
    }

    /// Every record of `scope`.
    pub async fn list(&self, scope: &str) -> Result<Vec<Value>, Unavailable> {
        let listed = self
            .ask("cron::state::list", json!({ "scope": scope }))
            .await?;
        match listed {
            Value::Array(values) => Ok(values.into_iter().filter(|v| !v.is_null()).collect()),
            Value::Null => Ok(Vec::new()),
            other => Err(Unavailable(format!("cron::state::list answered {other}"))),
        }
    }

    /// The record of `key`, `null` when there is none.
    pub async fn get(&self, scope: &str, key: &str) -> Result<Value, Unavailable> {
        self.ask("cron::state::get", json!({ "scope": scope, "key": key }))
            .await
    }

    /// Writes `value` if `expected` is what is stored; `null` expects
    /// nothing. With `durable`, answers once it is on disk, also when it did
    /// not swap: repeating a write whose answer was lost makes it durable.
    pub async fn swap(
        &self,
        scope: &str,
        key: &str,
        expected: &Value,
        value: &Value,
        durable: bool,
    ) -> Result<Swap, Unavailable> {
        let mut request = json!({ "scope": scope, "key": key, "value": value, "durable": durable });
        if !expected.is_null() {
            request["expected"] = expected.clone();
        }
        let answer = self.ask("cron::state::compare-and-set", request).await?;
        let flag = |name: &str| answer[name] == Value::Bool(true);
        Ok(Swap {
            swapped: flag("swapped"),
            current: answer["current"].clone(),
            durable: flag("durable") && !flag("volatile"),
        })
    }
}
