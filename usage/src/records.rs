//! This worker's private records in the State worker.
//!
//! `state::claim-namespace` reserves the scopes for the worker named `usage`:
//! they leave the public `state::*` functions, which agents may call, and State
//! serves them through `usage::state::get` and `compare-and-set`.

use std::sync::Arc;

use iii_sdk::errors::Error;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::days::label;
use crate::engine::Engine;
use crate::ledger::{Day, Open};

const PREFIX: &str = "usage";
/// The open day. Written every few minutes, so apart from the closed ones:
/// State writes a whole scope at a time.
const NOW: (&str, &str) = ("usage_now", "open");
/// The closed days, by their label.
const DAYS: &str = "usage_days";

pub struct Records(pub Arc<dyn Engine>);

impl Records {
    /// The open day, and how it is stored: `null` when there is none.
    pub async fn open(&self) -> Result<(Option<Open>, Value), Error> {
        let stored = self.get(NOW.0, NOW.1).await?;
        Ok((read(stored.clone())?, stored))
    }

    /// Writes the open day over `stored`.
    pub async fn set_open(&self, stored: &Value, open: &Open) -> Result<(), Error> {
        match self.swap(NOW.0, NOW.1, stored, json!(open)).await? {
            true => Ok(()),
            false => Err(failed("another worker wrote the open day meanwhile")),
        }
    }

    pub async fn closed(&self, day: i64) -> Result<Option<Day>, Error> {
        read(self.get(DAYS, &label(day)).await?)
    }

    /// `None` takes the day away.
    pub async fn set_closed(&self, day: i64, row: Option<&Day>) -> Result<(), Error> {
        let (key, row) = (label(day), json!(row));
        let stored = self.get(DAYS, &key).await?;
        // Also when it is stored already: State has it in memory before it is on
        // disk, and a write that failed in between is only made good by another.
        match self.swap(DAYS, &key, &stored, row).await? {
            true => Ok(()),
            false => Err(failed("another worker wrote a day meanwhile")),
        }
    }

    async fn get(&self, scope: &str, key: &str) -> Result<Value, Error> {
        let at = json!({ "scope": scope, "key": key });
        self.ask("usage::state::get", at).await
    }

    /// Writes `value` if `expected` is what is stored, and answers once it is on
    /// disk.
    async fn swap(
        &self,
        scope: &str,
        key: &str,
        expected: &Value,
        value: Value,
    ) -> Result<bool, Error> {
        let mut request = json!({ "scope": scope, "key": key, "value": value, "durable": true });
        if !expected.is_null() {
            request["expected"] = expected.clone();
        }
        let answer = self.ask("usage::state::compare-and-set", request).await?;
        Ok(answer["swapped"] == true)
    }

    /// The namespace's functions are there once the scopes are claimed: a State
    /// that starts with nothing has to be told again.
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        match self.0.call(function_id, payload.clone()).await {
            Err(error) if unclaimed(&error) => {}
            answer => return answer,
        }
        let claim = json!({ "functions_prefix": PREFIX, "scopes": [NOW.0, DAYS] });
        self.0.call("state::claim-namespace", claim).await?;
        self.0.call(function_id, payload).await
    }
}

fn unclaimed(error: &Error) -> bool {
    matches!(error, Error::Remote { code, message, .. }
        if code == "function_not_found" || message.contains("INVALID_SCOPE"))
}

pub fn read<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    let read = serde_json::from_value(value);
    read.map_err(|why| failed(format!("something else than expected: {why}")))
}

pub fn failed(message: impl Into<String>) -> Error {
    Error::Remote {
        code: "USAGE_FAILED".into(),
        message: message.into(),
        stacktrace: None,
    }
}
