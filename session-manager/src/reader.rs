//! Who asks, as far as a draft goes: what a person has typed or attached and
//! not sent yet is theirs until they send it.
//!
//! The harness marks the calls it makes for an agent's chat
//! (`__harness_session`); an agent cannot write that mark. Calls without it,
//! from an app, the CLI or a worker, are answered whole: the console restores
//! the composer from the draft, and the workers that hand a message to a
//! coding agent or resolve its mentions read its files while it is sent.

use std::collections::HashSet;

use serde_json::Value;

use crate::error::SessionError;
use crate::functions::Deps;
use crate::types::SessionMeta;

/// What the harness writes in the metadata of a call it makes for an agent.
const SESSION_STAMP: &str = "__harness_session";

/// Workers that call what an agent names, in their own name. `queue` keeps the
/// answer, but not what the call does. `cron` is one as well: no schedule needs
/// a draft. Not among them: who runs only transforms or calls with the mark
/// (`workflow`), who calls for an app or another machine's workers as well
/// (`http`, `bridge`, `mesh`), and `harness`, whose calls for an agent carry
/// the mark.
const RELAYS: [&str; 7] = [
    "fp",
    "code-runner",
    "sandbox-code-runner",
    "mcp-server",
    "queue",
    "iii-queue",
    "cron",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// A person's app, the CLI or a worker.
    Anybody,
    Agent,
}

impl Reader {
    /// Of the call being served. One without a name counts as anybody's: a
    /// page that has just connected can ask before the engine knows its name,
    /// and a composer restored without its draft would lose it.
    pub fn calling() -> Self {
        iii_sdk::current_invocation().map_or(Self::Anybody, |call| {
            let worker = call.caller.and_then(|caller| caller.worker_name);
            Self::of(call.metadata.as_ref(), worker.as_deref())
        })
    }

    /// A name can say what it came through (`rbac-proxy:<session>:<name>`) or
    /// what runs in it (`sandbox-code-runner:run`): any part of it counts.
    fn of(metadata: Option<&Value>, worker: Option<&str>) -> Self {
        let marked = metadata.is_some_and(|metadata| !metadata[SESSION_STAMP].is_null());
        let relayed = worker
            .unwrap_or_default()
            .split(':')
            .any(|part| RELAYS.contains(&part));
        if marked || relayed {
            Self::Agent
        } else {
            Self::Anybody
        }
    }
}

impl Deps {
    /// A session's record as whoever asks may see it.
    pub fn told(&self, mut meta: SessionMeta) -> SessionMeta {
        if self.reader == Reader::Agent {
            meta.draft = None;
            meta.draft_attachments = None;
        }
        meta
    }

    /// The session's files whoever asks is told nothing of: the ones parked in
    /// the composer that no message holds.
    pub async fn withheld(&self, session_id: &str) -> Result<HashSet<String>, SessionError> {
        match self.reader {
            Reader::Anybody => Ok(HashSet::new()),
            Reader::Agent => self.service.unsent_attachments(session_id, None).await,
        }
    }

    /// Whether this file is one of them (`session_hint` as in
    /// `SessionService::find_attachment_meta`).
    pub async fn withholds(
        &self,
        attachment_id: &str,
        session_hint: Option<&str>,
    ) -> Result<bool, SessionError> {
        if self.reader == Reader::Anybody {
            return Ok(false);
        }
        let found = self
            .service
            .find_attachment_meta(attachment_id, session_hint)
            .await?;
        match found {
            Some(meta) => Ok(!self
                .service
                .unsent_attachments(&meta.session_id, Some(attachment_id))
                .await?
                .is_empty()),
            None => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_marked_call_is_an_agents_whoever_carries_it() {
        for stamp in [json!("s-1"), json!(true)] {
            let metadata = json!({ SESSION_STAMP: stamp });
            assert_eq!(Reader::of(Some(&metadata), None), Reader::Agent);
            assert_eq!(Reader::of(Some(&metadata), Some("harness")), Reader::Agent);
        }
    }

    #[test]
    fn a_relay_calls_for_an_agent() {
        for name in [
            "fp",
            "code-runner",
            "sandbox-code-runner:run",
            "rbac-proxy:laptop::mcp-server",
            "queue",
            "cron",
        ] {
            assert_eq!(Reader::of(None, Some(name)), Reader::Agent, "{name}");
        }
    }

    #[test]
    fn apps_workers_and_the_harness_itself_read_the_draft() {
        let other = json!({ "other": 1, SESSION_STAMP: null });
        for name in ["browser:4f2c", "harness", "harness-tui", "ade", "host:4711"] {
            assert_eq!(
                Reader::of(Some(&other), Some(name)),
                Reader::Anybody,
                "{name}"
            );
        }
        assert_eq!(Reader::of(None, None), Reader::Anybody);
    }
}
