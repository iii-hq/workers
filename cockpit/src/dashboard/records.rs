//! This worker's private records in the State worker.
//!
//! `state::claim-namespace` reserves scopes for the worker named `cockpit`: they
//! leave the public `state::*` functions and `state::on-changed`, and State
//! serves them through `cockpit::state::get` and `compare-and-set`. The last is
//! the only way to write, so two writers never overwrite each other, and with
//! `durable` it answers once the scope is on disk.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::dashboard::bus::{Bus, Outgoing};
use crate::identity;

/// A scope and a key.
pub type Key<'a> = (&'a str, &'a str);

/// The scope and the key of the board.
pub const BOARD: Key<'static> = ("cockpit_board", "board");
/// Where a board goes that cannot be read.
const UNREADABLE: Key<'static> = ("cockpit_board", "unreadable");
/// The Dashboard's chat: which conversation it is, who runs it and what it may
/// do. Apart from the board, which it does not wait for.
pub const CHAT: Key<'static> = ("cockpit_chat", "chat");
/// What the person chose for the widgets beside a conversation.
pub const CONTEXT: Key<'static> = ("cockpit_context", "choices");
/// The app's side bar: its items, what was taken off, and its last changes.
pub const SIDEBAR: Key<'static> = ("cockpit_sidebar", "list");
/// Where one goes that cannot be read.
pub const SIDEBAR_UNREADABLE: Key<'static> = ("cockpit_sidebar", "unreadable");
/// The revision of it that observers heard of last.
pub const SIDEBAR_TOLD: Key<'static> = ("cockpit_sidebar", "told");
/// That what was kept under the name of before is here.
pub const MOVED: Key<'static> = ("cockpit_board", "moved");
/// What each change was, in as many places as changes are kept. Apart from
/// the board, and in several scopes, because State's `kv` adapter writes a
/// whole scope at a time.
const CHANGES: &str = "cockpit_changes";
pub const CHANGE_SCOPES: u64 = 16;
/// How many changes are kept: a repeated one is answered as the first time,
/// and any of them can be undone.
pub const KEPT: u64 = 200;
/// One place more than changes are kept: the next one goes where none of those
/// is that the stored board names, and nothing is lost when the board that
/// names the next one is not written.
pub const PLACES: u64 = KEPT + 1;

/// The namespace is named after this worker: State gives it to no other, nor to
/// this one while the engine calls it something else. What was claimed is served
/// to both.
const PREFIX: &str = identity::NAME;
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// State did not do what it was asked, or did not say so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable {
    pub why: String,
    /// Whether a write may have been made all the same.
    pub perhaps_done: bool,
}

impl Unavailable {
    pub fn nothing_done(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            perhaps_done: false,
        }
    }
}

/// Only a State, or an engine, that is not there is known to have done
/// nothing.
fn absent(error: &Error) -> bool {
    matches!(error, Error::NotConnected)
        || matches!(error, Error::Remote { code, .. } if code == "function_not_found")
}

/// State does not know the scope for one of ours.
pub fn unclaimed(error: &Error) -> bool {
    matches!(error, Error::Remote { code, message, .. }
        if code == "function_not_found" || message.contains("INVALID_SCOPE"))
}

impl From<Error> for Unavailable {
    fn from(error: Error) -> Self {
        Self {
            perhaps_done: !absent(&error),
            why: match error {
                Error::NotConnected => "the engine is away".to_string(),
                error if absent(&error) => "the state worker is not running".to_string(),
                error => error.to_string(),
            },
        }
    }
}

fn misnamed(name: &str) -> Unavailable {
    let why = format!(
        "State keeps the Dashboard for a worker called `{PREFIX}`, and this one is called `{name}`: \
         name its container `{PREFIX}` in worker-compose.yaml"
    );
    if !MISNAMED.swap(true, Ordering::Relaxed) {
        tracing::error!("{why}");
    }
    Unavailable::nothing_done(why)
}

/// What a compare-and-set did.
#[derive(Debug, Clone, PartialEq)]
pub struct Swap {
    pub swapped: bool,
    /// What is stored, on the disk too, when it did not swap: `null` when
    /// nothing is.
    pub current: Value,
}

impl Swap {
    /// Whether `value` is what is stored now, by this write or by an earlier
    /// try of it.
    pub fn stored(&self, value: &Value) -> bool {
        self.swapped || self.current == *value
    }
}

/// Every scope of ours: State serves what is claimed and nothing else.
fn scopes() -> Vec<String> {
    let changes = (0..CHANGE_SCOPES).map(scope);
    let own = [BOARD.0, CHAT.0, CONTEXT.0, SIDEBAR.0].map(str::to_string);
    own.into_iter().chain(changes).collect()
}

/// Where the `n`th change is kept: over the one [`PLACES`] before it. Written
/// in State: neither this nor the constants may change.
pub fn place(n: u64) -> (String, String) {
    let slot = n % PLACES;
    (scope(slot % CHANGE_SCOPES), format!("{slot:03}"))
}

fn scope(nth: u64) -> String {
    format!("{CHANGES}_{nth:02}")
}

/// State said that nothing it has is on a disk, and that was logged.
static FORGETS: AtomicBool = AtomicBool::new(false);
/// That State refuses this worker for its name was logged.
static MISNAMED: AtomicBool = AtomicBool::new(false);

pub struct Records {
    bus: Arc<dyn Bus>,
}

impl Records {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self { bus }
    }

    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        self.bus
            .call(Outgoing::new(function_id, payload, TIMEOUT))
            .await
    }

    /// Calls one of the namespace's functions, which are there once the scopes
    /// are claimed: a State that starts with nothing has to be told again, and
    /// one that knows an older version of this worker has the scopes of that.
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Unavailable> {
        match self.call(function_id, payload.clone()).await {
            Err(error) if unclaimed(&error) => {}
            answer => return Ok(answer?),
        }
        let claim = json!({ "functions_prefix": PREFIX, "scopes": scopes() });
        // Nothing of ours is written by claiming.
        let claimed = self.call("state::claim-namespace", claim).await;
        claimed.map_err(|error| match identity::name() {
            other if other != PREFIX && error.to_string().contains("FORBIDDEN") => misnamed(&other),
            _ => Unavailable {
                perhaps_done: false,
                ..error.into()
            },
        })?;
        Ok(self.call(function_id, payload).await?)
    }

    pub async fn get(&self, (scope, key): Key<'_>) -> Result<Value, Unavailable> {
        self.ask("cockpit::state::get", json!({ "scope": scope, "key": key }))
            .await
    }

    /// Writes `value` if `expected` is what is stored; `null` expects nothing.
    /// Answers once it is on disk, also when it did not swap: repeating a write
    /// whose answer was lost makes it durable.
    pub async fn swap(
        &self,
        at: Key<'_>,
        expected: &Value,
        value: &Value,
    ) -> Result<Swap, Unavailable> {
        self.write(at, expected, value, true).await
    }

    /// Without `durable` it is on disk with the next that is, of the same scope.
    pub async fn write(
        &self,
        (scope, key): Key<'_>,
        expected: &Value,
        value: &Value,
        durable: bool,
    ) -> Result<Swap, Unavailable> {
        let mut request = json!({ "scope": scope, "key": key, "value": value, "durable": durable });
        if !expected.is_null() {
            request["expected"] = expected.clone();
        }
        let answer = self.ask("cockpit::state::compare-and-set", request).await?;
        // The Dashboard works all the same: that is how somebody set State up.
        let kept = answer["durable"] == true && answer["volatile"] != true;
        if durable && !kept && !FORGETS.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                "State keeps everything in memory: the Dashboard is lost when both stop"
            );
        }
        Ok(Swap {
            swapped: answer["swapped"] == true,
            current: answer["current"].clone(),
        })
    }

    /// The board and what goes with it, `null` when there is none.
    pub async fn board(&self) -> Result<Value, Unavailable> {
        self.get(BOARD).await
    }

    pub async fn swap_board(&self, expected: &Value, value: &Value) -> Result<Swap, Unavailable> {
        self.swap(BOARD, expected, value).await
    }

    /// The record of the Dashboard's chat, `null` when there is none.
    pub async fn chat(&self) -> Result<Value, Unavailable> {
        self.get(CHAT).await
    }

    pub async fn swap_chat(&self, expected: &Value, value: &Value) -> Result<Swap, Unavailable> {
        self.swap(CHAT, expected, value).await
    }

    /// What is kept in the place of the `n`th change: it, an older one, or
    /// `null`.
    pub async fn change(&self, n: u64) -> Result<Value, Unavailable> {
        let (scope, key) = place(n);
        self.get((&scope, &key)).await
    }

    /// Keeps the `n`th change where `there` is. `false`: somebody else wrote
    /// there first. Nothing speaks of it until the board does, so a write that
    /// was perhaps made is one that was not.
    pub async fn put_change(
        &self,
        n: u64,
        there: &Value,
        value: &Value,
    ) -> Result<bool, Unavailable> {
        let (scope, key) = place(n);
        let swap = self.swap((&scope, &key), there, value).await?;
        Ok(swap.stored(value))
    }

    /// Whatever is where changes are kept.
    pub async fn changes(&self) -> Result<Vec<Value>, Unavailable> {
        let mut changes = Vec::new();
        for n in 0..PLACES {
            changes.push(self.change(n).await?);
        }
        Ok(changes)
    }

    /// Keeps a board that cannot be read, the last there was.
    pub async fn set_aside(&self, board: &Value) -> Result<(), Unavailable> {
        let there = self.get(UNREADABLE).await?;
        let swap = self.swap(UNREADABLE, &there, board).await?;
        match swap.stored(board) {
            true => Ok(()),
            false => Err(Unavailable::nothing_done("another worker is mending it")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes are found where they were written, by every later version.
    #[test]
    fn a_change_stays_in_its_place() {
        let at = |n| {
            let (scope, key) = place(n);
            format!("{scope}/{key}")
        };
        assert_eq!(at(0), "cockpit_changes_00/000");
        assert_eq!(at(17), "cockpit_changes_01/017");
        assert_eq!(at(200), "cockpit_changes_08/200");
        assert_eq!(at(201), at(0));
    }
}
