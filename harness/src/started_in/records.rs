//! The records of [`super`]: read, written once and kept in memory.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use iii_sdk::IIIClient;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Origin, SCOPE, SINCE_SCOPE, StartedIn};
use crate::clients::SessionClient;
use crate::error::HarnessError;
use crate::state::{cas_value, cas_value_told, state_get};
use crate::types::message::AgentMessage;

const SINCE_KEY: &str = "since";
/// The most records kept in memory.
const MAX_KEPT: usize = 4_096;
/// How long a call waits for the record, the first time it is read.
const HOOK_TIMEOUT_MS: u64 = 1_000;

/// A record, for the session made at `created_at`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Row {
    pub(super) created_at: i64,
    #[serde(flatten)]
    pub(super) started_in: StartedIn,
}

/// What there is on a session.
pub(super) enum Found {
    Known(StartedIn),
    /// No record of it, and nothing says that it never had one: what its row
    /// holds instead,
    /// null or the record of another session with its id.
    Missing(Value),
}

/// The records read or written so far. One never changes, so it is read once.
#[derive(Clone)]
pub struct Records(Arc<Inner>);

struct Inner {
    /// When this process began to keep records.
    began: i64,
    since: OnceLock<Since>,
    kept: Mutex<HashMap<String, Row>>,
}

/// When the harness began to keep records.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Since {
    at: i64,
    /// The store forgets, this time as well: an older chat may have had a
    /// record, so it counts as one that lost it.
    volatile: bool,
}

impl Default for Records {
    fn default() -> Self {
        Self(Arc::new(Inner {
            began: AgentMessage::now_ms(),
            since: OnceLock::new(),
            kept: Mutex::default(),
        }))
    }
}

impl Records {
    /// How `session_id` was started, for a call in it; `unknown` when that
    /// cannot be read in time.
    pub(crate) async fn of(&self, iii: &Arc<IIIClient>, session_id: &str) -> StartedIn {
        let read = self.read(iii, session_id, HOOK_TIMEOUT_MS);
        let limit = Duration::from_millis(HOOK_TIMEOUT_MS);
        match tokio::time::timeout(limit, read).await {
            Ok(Ok(started_in)) => started_in,
            Ok(Err(error)) => {
                tracing::warn!(session_id, %error, "could not read how a chat was started");
                StartedIn::unknown()
            }
            Err(_) => {
                tracing::warn!(session_id, "how a chat was started was not read in time");
                StartedIn::unknown()
            }
        }
    }

    /// How a session that has its turns was started. Nothing asks when it was
    /// made once it is in memory: the call that starts a turn did ([`super::record`]).
    pub(super) async fn read(
        &self,
        iii: &Arc<IIIClient>,
        session_id: &str,
        timeout_ms: u64,
    ) -> Result<StartedIn, HarnessError> {
        let kept = self.kept().get(session_id).cloned();
        if let Some(row) = kept {
            return Ok(row.started_in);
        }
        let session = SessionClient::new(iii.clone(), timeout_ms);
        let created_at = session.created_at(session_id).await?.ok_or_else(|| {
            HarnessError::State(format!("nobody says when session {session_id} was made"))
        })?;
        Ok(
            match self
                .find(iii, session_id, created_at, false, timeout_ms)
                .await?
            {
                Found::Known(started_in) => started_in,
                Found::Missing(_) => StartedIn::unknown(),
            },
        )
    }

    /// `new`: the call at hand made the session, whatever its time says.
    pub(super) async fn find(
        &self,
        iii: &IIIClient,
        session_id: &str,
        created_at: i64,
        new: bool,
        timeout_ms: u64,
    ) -> Result<Found, HarnessError> {
        let kept = self.kept().get(session_id).cloned();
        if let Some(row) = kept.filter(|row| row.created_at == created_at) {
            return Ok(Found::Known(row.started_in));
        }
        let stored = state_get(iii, SCOPE, session_id, timeout_ms).await?;
        if is_of(&stored, created_at) {
            return Ok(Found::Known(self.keep_stored(session_id, stored)));
        }
        if new {
            return Ok(Found::Missing(stored));
        }
        let since = self.since(iii, timeout_ms).await?;
        if created_at >= since.at || since.volatile {
            return Ok(Found::Missing(stored));
        }
        let started_in = StartedIn::of(Origin::Unrecorded);
        self.keep(
            session_id,
            Row {
                created_at,
                started_in: started_in.clone(),
            },
        );
        Ok(Found::Known(started_in))
    }

    /// Written once by the first that kept records. It is never later than this
    /// process began.
    pub(crate) async fn since(
        &self,
        iii: &IIIClient,
        timeout_ms: u64,
    ) -> Result<Since, HarnessError> {
        let Inner { began, since, .. } = &*self.0;
        if let Some(since) = since.get() {
            return Ok(*since);
        }
        let mut over = None;
        for _ in 0..4 {
            let (current, volatile) =
                cas_value_told(iii, SINCE_SCOPE, SINCE_KEY, over, json!(began), timeout_ms).await?;
            let at = match &current {
                None => *began,
                Some(at) => at
                    .as_i64()
                    .ok_or_else(|| HarnessError::State(format!("malformed {SINCE_SCOPE} row")))?,
            };
            if at <= *began {
                return Ok(*since.get_or_init(|| Since { at, volatile }));
            }
            over = current;
        }
        Err(HarnessError::State(format!("{SINCE_SCOPE} kept changing")))
    }

    /// Write `row` over `expected`. A record of the same session that came
    /// first stays, and that of a later session with this id is an error.
    pub(super) async fn write(
        &self,
        iii: &IIIClient,
        session_id: &str,
        row: Row,
        expected: Value,
        timeout_ms: u64,
    ) -> Result<(), HarnessError> {
        let mut expected = expected;
        for _ in 0..4 {
            if expected["created_at"].as_i64() > Some(row.created_at) {
                return Err(HarnessError::State(format!(
                    "session {session_id} was made again since"
                )));
            }
            let over = (!expected.is_null()).then_some(expected);
            let Some(current) =
                cas_value(iii, SCOPE, session_id, over, json!(row), timeout_ms).await?
            else {
                self.keep(session_id, row);
                return Ok(());
            };
            if is_of(&current, row.created_at) {
                self.keep_stored(session_id, current);
                return Ok(());
            }
            expected = current;
        }
        Err(HarnessError::State(format!(
            "how session {session_id} was started kept changing"
        )))
    }

    /// A stored record of the session at hand. One this version cannot read is
    /// one all the same.
    fn keep_stored(&self, session_id: &str, stored: Value) -> StartedIn {
        match serde_json::from_value::<Row>(stored) {
            Ok(row) => {
                let started_in = row.started_in.clone();
                self.keep(session_id, row);
                started_in
            }
            Err(error) => {
                tracing::warn!(session_id, %error, "malformed {SCOPE} row");
                self.kept().remove(session_id);
                StartedIn::unknown()
            }
        }
    }

    fn keep(&self, session_id: &str, row: Row) {
        let mut kept = self.kept();
        if kept.len() >= MAX_KEPT {
            kept.clear();
        }
        kept.insert(session_id.to_string(), row);
    }

    pub(super) fn kept(&self) -> MutexGuard<'_, HashMap<String, Row>> {
        self.0.kept.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Whether a stored row is the record of the session made at `created_at`.
fn is_of(stored: &Value, created_at: i64) -> bool {
    stored["created_at"].as_i64() == Some(created_at)
}
