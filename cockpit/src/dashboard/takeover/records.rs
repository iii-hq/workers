//! The move of the records of `home`, the name this worker had, into scopes of
//! its own. Each step leaves what the step after it needs, so a move that was
//! cut anywhere is made again from the start and ends the same.

use std::sync::Arc;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::dashboard::bus::{Bus, Outgoing};
use crate::dashboard::records::{
    BOARD, CHANGE_SCOPES, CHAT, CONTEXT, Key, MOVED, PLACES, Records, TIMEOUT, Unavailable, place,
    unclaimed,
};
use crate::dashboard::served;

/// The first is what an older `home` cannot do without.
const KEPT: [Key<'static>; 3] = [BOARD, CHAT, CONTEXT];
/// How often a record is fenced again after somebody else wrote it.
const TRIES: usize = 20;

/// What there is to take over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// Nothing any more: it was done, now or by an earlier run.
    Moved,
    /// A move that was cut: an older `home` can't go on with what it has.
    Begun,
    /// What an older `home` kept.
    Something,
    /// No `home` ever ran here.
    Nothing,
}

pub struct Inheritance {
    own: Records,
    bus: Arc<dyn Bus>,
}

impl Inheritance {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            own: Records::new(bus.clone()),
            bus,
        }
    }

    pub async fn found(&self) -> Result<Found, Unavailable> {
        if !self.own.get(MOVED).await?.is_null() {
            return Ok(Found::Moved);
        }
        let mut found = Found::Nothing;
        for at in KEPT {
            let there = self.old(at).await?;
            if fenced(&there) {
                return Ok(Found::Begun);
            }
            if !there.is_null() {
                found = Found::Something;
            }
        }
        Ok(found)
    }

    /// Fences what `home` kept, copies it, and writes that it did.
    pub async fn take(&self) -> Result<(), Unavailable> {
        let mut records = Vec::new();
        for at in KEPT {
            records.push((at, self.fence(at).await?));
        }
        for (at, record) in records.into_iter().filter(|(_, record)| !record.is_null()) {
            self.own.swap(at, &Value::Null, &record).await?;
        }
        self.copy_changes().await?;
        self.done().await
    }

    /// Writes that there is nothing left to move.
    pub async fn done(&self) -> Result<(), Unavailable> {
        let moved = json!({ "v": 1, "from": "home" });
        self.own.swap(MOVED, &Value::Null, &moved).await?;
        Ok(())
    }

    /// Keeps an older `home` that came after the move from a Dashboard of its
    /// own.
    pub async fn fence_all(&self) -> Result<(), Unavailable> {
        for at in KEPT {
            self.fence(at).await?;
        }
        Ok(())
    }

    /// Puts a record of a newer version in the place of one of `home`, which
    /// refuses to read or write over it, and answers the one that was there:
    /// `null` when there was none, or when `home` has no place to keep one.
    async fn fence(&self, at: Key<'_>) -> Result<Value, Unavailable> {
        for _ in 0..TRIES {
            let there = self.old(at).await?;
            let fence = match fenced(&there) {
                // Written again: it may not be on the disk.
                true => there.clone(),
                false => json!({ "v": 2, "moved_to": "cockpit", "was": there }),
            };
            let mut ask = key(at);
            ask["value"] = fence.clone();
            ask["durable"] = json!(true);
            if !there.is_null() {
                ask["expected"] = there;
            }
            let Some(swap) = self.ask("home::state::compare-and-set", ask).await? else {
                return Ok(Value::Null);
            };
            if swap["swapped"] == true || swap["current"] == fence {
                return Ok(fence["was"].clone());
            }
        }
        let busy = "another worker writes what `home` kept all the time";
        Err(Unavailable::nothing_done(busy))
    }

    /// State writes a whole scope at a time, so the last of each puts the
    /// others on the disk.
    async fn copy_changes(&self) -> Result<(), Unavailable> {
        for nth in 0..CHANGE_SCOPES {
            let mut changes = Vec::new();
            for n in (nth..PLACES).step_by(CHANGE_SCOPES as usize) {
                let (scope, key) = place(n);
                let change = self.old((&scope, &key)).await?;
                if !change.is_null() {
                    changes.push((scope, key, with_codes_of_now(change)));
                }
            }
            let last = changes.len();
            for (nth, (scope, key, change)) in (1..).zip(changes) {
                let at = (scope.as_str(), key.as_str());
                let durable = nth == last;
                self.own.write(at, &Value::Null, &change, durable).await?;
            }
        }
        Ok(())
    }

    /// What `home` keeps in the place of one of our records.
    async fn old(&self, at: Key<'_>) -> Result<Value, Unavailable> {
        let record = self.ask("home::state::get", key(at)).await?;
        Ok(record.unwrap_or_default())
    }

    /// `None`: State keeps no such scope for `home`.
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Option<Value>, Unavailable> {
        let call = |function_id, payload| {
            let ask = Outgoing::new(function_id, payload, TIMEOUT);
            self.bus.call(ask)
        };
        match call(function_id, payload.clone()).await {
            Err(error) if unclaimed(&error) => {}
            answer => return Ok(Some(answer?)),
        }
        // It looks the same while State starts: it gives one worker after the
        // other its scopes back, `cockpit` perhaps before `home`. Its public
        // functions come after all of them and refuse the scope of a worker.
        let scope = json!({ "scope": payload["scope"], "key": payload["key"] });
        match call("state::get", scope).await {
            Ok(Value::Null) => Ok(None),
            // State lost its list of whose the scopes are, and not the records.
            Ok(_) => Err(Unavailable::nothing_done(
                "State has what `home` kept, and not that it is of `home`",
            )),
            Err(error) if reserved(&error) => Ok(Some(call(function_id, payload).await?)),
            Err(error) => Err(error.into()),
        }
    }
}

/// Where `home` had what is ours at `scope` and `key`.
fn key((scope, key): Key<'_>) -> Value {
    json!({ "scope": scope.replacen("cockpit_", "home_", 1), "key": key })
}

/// State keeps the scope for some worker.
fn reserved(error: &Error) -> bool {
    matches!(error, Error::Remote { message, .. } if message.contains("RESERVED_SCOPE"))
}

fn fenced(record: &Value) -> bool {
    record["moved_to"] == "cockpit"
}

/// A change says which of its ops were not done, with the codes of `home`.
fn with_codes_of_now(mut change: Value) -> Value {
    let skipped = change.get_mut("skipped").and_then(Value::as_array_mut);
    for op in skipped.into_iter().flatten() {
        if let Some(Value::String(code)) = op.get_mut("code") {
            *code = served::code_of_now(code);
        }
    }
    let beside = change.get_mut("beside").and_then(Value::as_array_mut);
    for change in beside.into_iter().flatten() {
        *change = with_codes_of_now(change.take());
    }
    change
}
