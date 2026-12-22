//! This worker's private records in the State worker.
//!
//! `state::claim-namespace` reserves scopes for the worker named `cron`: they
//! leave the public `state::*` functions and `state::on-changed`, and
//! State serves them through `cron::state::get`, `list` and
//! `compare-and-set`. The last is the only way to write, so two writers never
//! overwrite each other, and with `durable` it answers once the scope is on
//! disk. Writing `null` deletes: State removes the key, and an older one keeps
//! it with a `null`. Nothing here tells the two apart, and nothing else does.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use crate::bus::{Bus, Outgoing};

/// The schedules, by id. Written when a person (or an agent) changes one.
pub const SCHEDULES: &str = "cron_schedules";
/// Among them, the record that says which store this is. It is made once and
/// never changes, so a store without it, or with another one, does not have
/// what was written to this one.
const STORE: &str = "store";
/// What each schedule did, by the schedule's id, in [`runs_of`] its scope.
/// Apart from the schedules, and in many scopes, because State's `kv` adapter
/// writes a whole scope at a time: a run rewrites no schedule, and the runs of
/// few others.
const RUNS: &str = "cron_runs";
const RUN_SCOPES: u32 = 64;

/// The scope that has the runs of the schedule `id`. Where they are is written
/// in State: neither this nor [`RUN_SCOPES`] may change.
pub fn runs_of(id: &str) -> String {
    // FNV-1a.
    let hash = id.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    runs_scope(hash % RUN_SCOPES)
}

fn runs_scope(nth: u32) -> String {
    format!("{RUNS}_{nth:02}")
}

/// The namespace is named after this worker: State gives it to no other.
const PREFIX: &str = "cron";
const TIMEOUT: Duration = Duration::from_secs(10);

/// State did not do what it was asked, or did not say so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable {
    why: String,
    /// Whether a write may have been made all the same: whoever asked reads
    /// the record again, or repeats the write.
    pub perhaps_done: bool,
}

impl Unavailable {
    /// Nothing was written.
    pub fn nothing_done(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            perhaps_done: false,
        }
    }
}

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

impl From<Error> for Unavailable {
    fn from(error: Error) -> Self {
        // Only a State that is not there is known to have done nothing.
        let absent = matches!(&error, Error::Remote { code, .. } if code == "function_not_found");
        Self {
            why: error.to_string(),
            perhaps_done: !absent,
        }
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

    /// Reserves every scope. Harmless when they already are.
    pub async fn claim_scopes(&self) -> Result<(), Unavailable> {
        let runs = (0..RUN_SCOPES).map(runs_scope);
        let scopes: Vec<_> = runs.chain([SCHEDULES.to_string()]).collect();
        let request = json!({ "functions_prefix": PREFIX, "scopes": scopes });
        self.ask("state::claim-namespace", request).await?;
        Ok(())
    }

    /// Every record of `scope`.
    pub async fn list_scope(&self, scope: &str) -> Result<Vec<Value>, Unavailable> {
        let listed = self
            .ask("cron::state::list", json!({ "scope": scope }))
            .await?;
        match listed {
            Value::Array(values) => Ok(values.into_iter().filter(|v| !v.is_null()).collect()),
            Value::Null => Ok(Vec::new()),
            other => {
                let why = format!("cron::state::list answered {other}");
                Err(Unavailable::nothing_done(why))
            }
        }
    }

    /// Every schedule, and the store they are in: `None` when it was not
    /// named yet.
    pub async fn schedules(&self) -> Result<(Vec<Value>, Option<String>), Unavailable> {
        let mut schedules = self.list_scope(SCHEDULES).await?;
        let mut store = None;
        schedules.retain(|record| {
            let name = record[STORE].as_str().filter(|_| record["id"].is_null());
            store = name.map(str::to_string).or(store.take());
            name.is_none()
        });
        Ok((schedules, store))
    }

    /// The name of the store there is.
    pub async fn store_name(&self) -> Result<Option<String>, Unavailable> {
        let record = self.get_record(SCHEDULES, STORE).await?;
        Ok(record[STORE].as_str().map(str::to_string))
    }

    /// Names a store that has no name. Answers the one it has.
    pub async fn name_store(&self, name: String) -> Result<String, Unavailable> {
        let value = json!({ STORE: name });
        let swap = self
            .swap_record(SCHEDULES, STORE, &Value::Null, &value, true)
            .await?;
        Ok(swap.current[STORE].as_str().map_or(name, str::to_string))
    }

    /// What every schedule did.
    pub async fn list_runs(&self) -> Result<Vec<Value>, Unavailable> {
        let mut scopes = JoinSet::new();
        for nth in 0..RUN_SCOPES {
            let records = self.clone();
            scopes.spawn(async move { records.list_scope(&runs_scope(nth)).await });
        }
        let mut runs = Vec::new();
        while let Some(scope) = scopes.join_next().await {
            let scope = scope.map_err(|error| Unavailable::nothing_done(error.to_string()))?;
            runs.extend(scope?);
        }
        Ok(runs)
    }

    /// The record of `key`, `null` when there is none.
    pub async fn get_record(&self, scope: &str, key: &str) -> Result<Value, Unavailable> {
        self.ask("cron::state::get", json!({ "scope": scope, "key": key }))
            .await
    }

    /// Writes `value` if `expected` is what is stored; `null` expects
    /// nothing. With `durable`, answers once it is on disk, also when it did
    /// not swap: repeating a write whose answer was lost makes it durable.
    pub async fn swap_record(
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs are found where they were written: the scope of an id is for good.
    #[test]
    fn the_runs_of_a_schedule_stay_in_their_scope() {
        let scopes = [
            "41fa4e2fed7499bd8868437aef4d36dd",
            "ea71de13b870ee47d62f84c9181a86fa",
            "",
        ]
        .map(runs_of);
        assert_eq!(scopes, ["cron_runs_07", "cron_runs_36", "cron_runs_05"]);
    }
}
