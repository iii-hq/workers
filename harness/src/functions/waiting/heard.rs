//! The workers that run a chat's commands say when one ends. The harness hears them and
//! rings `harness::on-waiting-changed`, so no client reads the list on a timer.
//!
//! A worker is observed once somebody has read a list with its commands in it. A shell's
//! event names the job and not the chat, so the jobs each list named are remembered: in
//! memory only, because a client reads its list again when the harness comes back.
//!
//! A command can turn into a server later, once it listens on a port, and a server can
//! outlive its command. To say so the shell looks at the whole machine every few seconds, so
//! it is observed only while a client shows a list with one of those. Nobody says when a
//! client no longer does, so every [`SERVERS_LEASE`] it is asked: the chat is rung, and one
//! that still shows its list reads it again.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use iii_sdk::{Capture, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::observers::Kept;

pub const ON_WORK_CHANGED_ID: &str = "harness::waiting::on-work-changed";
/// A command listens on a port now, or no longer.
const SERVERS_CHANGED: &str = "shell::servers::on-changed";
/// How long a list that was read counts as shown, for the shell to look for its servers.
const SERVERS_LEASE: Duration = Duration::from_secs(10 * 60);

pub const ON_WORK_CHANGED_DESC: &str = "Internal: an observer of shell::on-job-finished, \
     shell::servers::on-changed, session::on-status-changed and each harness's \
     background::on-changed; rings harness::on-waiting-changed for the chats whose \
     harness::waiting::list named the command.";

/// Runs until it is dropped.
struct Lease(tokio::task::JoinHandle<()>);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Default)]
struct Known {
    /// The events observed, each with the namespace of its worker.
    observed: BTreeSet<(Option<String>, String)>,
    /// The chats whose list had commands in it, each with its shell jobs by their ids.
    chats: BTreeMap<String, BTreeSet<String>>,
    /// The chats whose list is being read, and how often.
    reading: BTreeMap<String, usize>,
    /// The chats whose list changes with the servers there are, and who hears of those.
    with_servers: BTreeMap<String, Lease>,
    /// Instead of [`SERVERS_LEASE`].
    lease: Option<Duration>,
    servers: Option<Kept>,
}

#[derive(Clone, Default)]
pub struct Ears(Arc<Mutex<Known>>);

impl Ears {
    fn known(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// For a test, which can't wait that long.
    #[doc(hidden)]
    pub fn look_for_servers_for(&self, lease: Duration) {
        self.known().lease = Some(lease);
    }

    /// `session_id`'s list is read from now on. What ends before [`Reading::found`] rings
    /// for it, whether its list still names it or not.
    pub(super) fn reading(&self, session_id: &str) -> Reading {
        *self
            .known()
            .reading
            .entry(session_id.to_string())
            .or_default() += 1;
        Reading {
            ears: self.clone(),
            session_id: session_id.to_string(),
        }
    }

    /// The chats to ring when the job `id` ends. One with no other is forgotten: whoever
    /// shows its list reads it again.
    fn ended(&self, id: &str) -> BTreeSet<String> {
        let mut known = self.known();
        let mut chats: BTreeSet<String> = known.reading.keys().cloned().collect();
        known.chats.retain(|chat, jobs| {
            if jobs.remove(id) {
                chats.insert(chat.clone());
                return !jobs.is_empty();
            }
            true
        });
        chats
    }

    /// Nothing of the run `id` of a shell job runs any more, also not what its command had
    /// left: its end was told before that ([`crate::background`] hears of this one).
    fn run_ended(&self, id: &str, started_at_ms: u64) -> BTreeSet<String> {
        self.ended(super::commands::job_id(id, started_at_ms as i64))
    }

    /// Another harness's command changed there. As in [`Self::ended`].
    fn changed(&self, session_id: &str) {
        let mut known = self.known();
        if known.chats.get(session_id).is_some_and(BTreeSet::is_empty) {
            known.chats.remove(session_id);
        }
    }

    /// Every chat somebody may be looking at.
    fn all(&self) -> BTreeSet<String> {
        let known = self.known();
        let read = known.chats.keys().chain(known.reading.keys());
        read.cloned().collect()
    }
}

/// One reading of a chat's list.
pub(super) struct Reading {
    ears: Ears,
    session_id: String,
}

impl Reading {
    /// The list names these shell jobs, or other commands when there are none.
    pub(super) fn found(&self, jobs: BTreeSet<String>, any_commands: bool) {
        let mut known = self.ears.known();
        // Another reading can have seen one that began since this one looked.
        let alone = known.reading.get(&self.session_id) == Some(&1);
        let chat = known.chats.entry(self.session_id.clone()).or_default();
        if alone {
            *chat = jobs;
        } else {
            chat.extend(jobs);
        }
        if chat.is_empty() && !any_commands {
            known.chats.remove(&self.session_id);
        }
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        let mut known = self.ears.known();
        if let Some(count) = known.reading.get_mut(&self.session_id) {
            *count -= 1;
            if *count == 0 {
                known.reading.remove(&self.session_id);
            }
        }
    }
}

/// Observe `function_id` of the worker in `namespace` from now on. `filters` as in
/// [`Source::filters`].
pub(super) fn listen(
    deps: &Deps,
    namespace: Option<String>,
    function_id: String,
    filters: Option<serde_json::Value>,
) {
    let source = (namespace.clone(), function_id.clone());
    if deps.ears.known().observed.insert(source) {
        let _kept = observe(deps, namespace, function_id, filters);
    }
}

/// Whether `session_id`'s list changes when a server comes or goes. The shell is observed
/// for that as long as any does, and a client shows it.
pub(super) fn hear_servers(deps: &Deps, session_id: &str, changes: bool) {
    let mut known = deps.ears.known();
    if changes && deps.iii.is_observed(crate::events::ON_WAITING_CHANGED_FN) {
        let (deps, chat) = (deps.clone(), session_id.to_string());
        let lease = known.lease.unwrap_or(SERVERS_LEASE);
        let ends = tokio::spawn(async move {
            tokio::time::sleep(lease).await;
            // Not dropped here: that would end this task before it rings.
            let ended = {
                let mut known = deps.ears.known();
                let ended = known.with_servers.remove(&chat);
                follow_servers(&deps, &mut known);
                ended
            };
            ring(&deps, BTreeSet::from([chat])).await;
            drop(ended);
        });
        known
            .with_servers
            .insert(session_id.to_string(), Lease(ends));
    } else {
        known.with_servers.remove(session_id);
    }
    follow_servers(deps, &mut known);
}

fn follow_servers(deps: &Deps, known: &mut Known) {
    match (known.with_servers.is_empty(), known.servers.take()) {
        (false, None) => known.servers = Some(observe(deps, None, SERVERS_CHANGED.into(), None)),
        (true, Some(kept)) => {
            tokio::spawn(async move {
                if let Err(error) = kept.dispose().await {
                    tracing::warn!(%error, "the shell still looks for servers");
                }
            });
        }
        (_, kept) => known.servers = kept,
    }
}

fn observe(
    deps: &Deps,
    namespace: Option<String>,
    function_id: String,
    filters: Option<serde_json::Value>,
) -> Kept {
    let deps = deps.clone();
    crate::observers::keep(move || {
        let mut source = Source::function(function_id.clone()).capture([Capture::Input]);
        if let Some(namespace) = &namespace {
            source = source.namespace(namespace.clone());
        }
        if let Some(filters) = &filters {
            source = source.filters(filters.clone());
        }
        let handle = deps.iii.observe(source, ON_WORK_CHANGED_ID);
        // What ended before the engine took the observer was not heard.
        let (deps, active) = (deps.clone(), handle.clone());
        tokio::spawn(async move {
            match active.ready().await {
                Ok(()) => ring(&deps, deps.ears.all()).await,
                Err(error) => {
                    tracing::warn!(observer = %active.id(), %error, "the end of a chat's commands is not heard");
                }
            }
        });
        handle
    })
}

/// Only of the sub-agents a harness's agent runs itself. A turn of iii's rings by itself.
pub(super) fn own_subagents() -> serde_json::Value {
    json!({ "input.session_metadata.read_only": { "$eq": true } })
}

/// Only what adds or ends a command: its output would ring four times a second.
pub(super) fn background_changes() -> serde_json::Value {
    json!({ "input.change": { "$in": ["added", "state"] } })
}

/// The event as iii delivers it to an observer.
// No `deny_unknown_fields`: it carries more than this.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct WorkChanged {
    pub input: Work,
}

/// `shell::on-job-finished` names a job, a harness's `background::on-changed` a chat,
/// `shell::servers::on-changed` the servers there are, `session::on-status-changed` a
/// sub-agent and, in its metadata, the chat it is of.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct Work {
    #[serde(default)]
    pub job_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    /// The sub-agent's chat, when a sub-agent of `session_id` runs the command.
    #[serde(default)]
    pub transcript_session_id: Option<String>,
    #[serde(default)]
    pub servers: Option<serde_json::Value>,
    #[serde(default)]
    pub session_metadata: Option<SessionMetadata>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SessionMetadata {
    #[serde(default)]
    pub parent_session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkChangedResponse {
    pub ok: bool,
}

pub async fn on_work_changed(
    deps: &Deps,
    req: WorkChanged,
) -> Result<WorkChangedResponse, HarnessError> {
    if !deps.iii.is_observed(crate::events::ON_WAITING_CHANGED_FN) {
        // Nobody looks, so the shell need not either. The next list says so again.
        let mut known = deps.ears.known();
        known.with_servers.clear();
        follow_servers(deps, &mut known);
    }
    let Work {
        job_id,
        session_id,
        transcript_session_id,
        servers,
        session_metadata,
    } = req.input;
    let mut chats: BTreeSet<String> = match (job_id, session_metadata) {
        (Some(job_id), _) => deps.ears.ended(&job_id),
        (None, Some(of)) => of.parent_session_id.into_iter().collect(),
        (None, None) => session_id
            .into_iter()
            .chain(transcript_session_id)
            .inspect(|chat| deps.ears.changed(chat))
            .collect(),
    };
    if servers.is_some() {
        chats.extend(deps.ears.known().with_servers.keys().cloned());
    }
    ring(deps, chats).await;
    Ok(WorkChangedResponse { ok: true })
}

/// The run `id` of a shell job ended, with all it had left running.
pub(crate) async fn run_ended(deps: &Deps, id: &str, started_at_ms: u64) {
    ring(deps, deps.ears.run_ended(id, started_at_ms)).await;
}

async fn ring(deps: &Deps, chats: BTreeSet<String>) {
    let chats = chats.iter().map(String::as_str);
    deps.events.emit_waiting_changed(chats).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    // Prevents: a client that shows a command for good, because the command ended while
    // the list was read, or because two clients read it.
    #[test]
    fn the_chats_that_name_a_job_hear_of_its_end_once() {
        let ears = Ears::default();
        let first = ears.reading("s");
        assert_eq!(ears.ended("build"), set(&["s"]), "while it is read");
        let second = ears.reading("s");
        second.found(set(&["build", "tests"]), true);
        // It looked before `tests` began.
        first.found(set(&["build"]), true);
        drop((first, second));
        ears.reading("other").found(set(&["build"]), true);

        assert_eq!(ears.ended("tests"), set(&["s"]));
        assert_eq!(ears.ended("build"), set(&["other", "s"]));
        assert!(ears.ended("build").is_empty());
        // Nothing runs there any more, and nobody has to read them again to be forgotten.
        assert!(ears.all().is_empty());

        ears.reading("s").found(BTreeSet::new(), true);
        assert_eq!(ears.all(), set(&["s"]));
        ears.changed("s");
        assert!(ears.all().is_empty());
    }
}
