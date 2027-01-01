//! What this worker keeps, in scopes of the state worker that are its own.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};
use crate::refusal::{Refusal, UNAVAILABLE, UNKNOWN};

const PREFIX: &str = "notifications";
const SCOPE: &str = "notifications";
const TIMEOUT: Duration = Duration::from_secs(5);

/// One of the documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doc {
    /// What is open, and what is over.
    Open,
    Settings,
    Ways,
}

impl Doc {
    fn key(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Settings => "settings",
            Self::Ways => "ways",
        }
    }
}

pub struct Store {
    bus: Arc<dyn Bus>,
}

/// What became of a call that failed: nothing at all, or nobody can say.
fn failed(error: &Error) -> Refusal {
    tracing::warn!(%error, "the state worker did not answer");
    if matches!(error, Error::NotConnected | Error::Remote { .. }) {
        return Refusal::new(
            UNAVAILABLE,
            "the state worker is away, so nothing was done; try again in a moment",
        );
    }
    Refusal::new(
        UNKNOWN,
        "the state worker did not answer, so it may have been done all the same; only with the \
         same id is it safe to try again",
    )
}

/// Of a call that changes nothing.
fn unread(error: &Error) -> Refusal {
    Refusal {
        code: UNAVAILABLE,
        ..failed(error)
    }
}

impl Store {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self { bus }
    }

    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        let call = Outgoing::new(function_id, payload, TIMEOUT);
        self.bus.call(call).await
    }

    /// Calls one of the functions of our own scope, which are there once it is
    /// claimed: a State that starts with nothing has to be told again.
    async fn ask(&self, function: &str, payload: Value) -> Result<Value, Refusal> {
        let function_id = format!("{PREFIX}::state::{function}");
        match self.call(&function_id, payload.clone()).await {
            Err(Error::Remote { code, message, .. })
                if code == "function_not_found" || message.contains("INVALID_SCOPE") => {}
            answer => return answer.map_err(|error| failed(&error)),
        }
        let claim = json!({ "functions_prefix": PREFIX, "scopes": [SCOPE] });
        let claimed = self.call("state::claim-namespace", claim).await;
        // Nothing of ours is written by claiming.
        claimed.map_err(|error| unread(&error))?;
        let answer = self.call(&function_id, payload).await;
        answer.map_err(|error| failed(&error))
    }

    /// `null` when there is none.
    pub async fn get(&self, doc: Doc) -> Result<Value, Refusal> {
        self.ask("get", json!({ "scope": SCOPE, "key": doc.key() }))
            .await
            .map_err(|refusal| Refusal {
                code: UNAVAILABLE,
                ..refusal
            })
    }

    /// Writes `value` if `expected` is what is stored; `null` expects nothing.
    /// It is on disk when this answers. `Err` with what is stored instead. When
    /// the answer is lost it asks once more: the same write is done once.
    pub async fn swap(
        &self,
        doc: Doc,
        expected: &Value,
        value: &Value,
    ) -> Result<Result<(), Value>, Refusal> {
        let mut request =
            json!({ "scope": SCOPE, "key": doc.key(), "value": value, "durable": true });
        if !expected.is_null() {
            request["expected"] = expected.clone();
        }
        let answer = match self.ask("compare-and-set", request.clone()).await {
            Err(refusal) if refusal.code == UNKNOWN => self
                .ask("compare-and-set", request)
                .await
                .map_err(|again| Refusal {
                code: UNKNOWN,
                ..if again.code == UNKNOWN {
                    again
                } else {
                    refusal
                }
            })?,
            answer => answer?,
        };
        // An earlier try of the same write, whose answer was lost, counts too.
        if answer["swapped"] == true || answer["current"] == *value {
            return Ok(Ok(()));
        }
        Ok(Err(answer["current"].clone()))
    }
}
