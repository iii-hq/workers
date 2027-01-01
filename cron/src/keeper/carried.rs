//! A run whose model could not work, and whose chat the harness carries on.
//!
//! The run is in progress all the while, so the fires that pass are skipped or
//! wait behind it, and nothing is sent twice. What it waits for is known only
//! while this process follows it, and is not stored: after a restart the
//! schedule asks the harness as before any run.
//!
//! **A pause or a deletion ends it.** The harness is told, also when the run
//! meets what it waits for only afterwards.

use iii_sdk::errors::Error;

use super::*;
use crate::log::Reason;

const RETRY_FN: &str = "harness::retry";
const DONT_WAIT_FN: &str = "harness::usage-limits::dont-wait";
/// The harness looks an account up before it answers.
const PATIENCE: Duration = Duration::from_secs(30);

impl Keeper {
    /// Remembers how the run in progress stands, and tells who shows it.
    pub(super) fn note_carried(&self, entry: &Arc<Entry>, now: Option<(String, Carried)>) {
        let waits = now.is_some();
        let changed = {
            let mut known = lock(&entry.carried);
            let changed = known.as_deref() != now.as_ref();
            if changed {
                *known = now.map(Arc::new);
            }
            changed
        };
        if !changed {
            return;
        }
        if waits && entry.no_further.load(Ordering::SeqCst) {
            self.end_the_wait(entry);
        }
        if !entry.is_deleted() {
            self.changed("waits", entry);
        }
    }

    /// The schedule is paused or gone: the run in progress is not tried again.
    pub(super) fn carry_no_further(&self, entry: &Arc<Entry>) {
        entry.no_further.store(true, Ordering::SeqCst);
        entry.stop_late.notify_waiters();
        self.end_the_wait(entry);
    }

    /// Best effort, and only a wait that a run asked for: one that a person
    /// wants goes on.
    fn end_the_wait(&self, entry: &Arc<Entry>) {
        let known = lock(&entry.carried).clone();
        if known
            .as_ref()
            .is_some_and(|run| run.1.reason == Reason::Answer)
        {
            return;
        }
        let session_id = known.map(|run| run.1.session_id.clone()).or_else(|| {
            // This worker started anew while the run waited.
            let log = entry.log();
            let cut_off = |run: &&Run| run.status == RunStatus::Interrupted;
            log.latest.as_ref().filter(cut_off)?.session_id.clone()
        });
        let Some(session_id) = session_id else {
            return;
        };
        let (bus, entry) = (self.bus.clone(), entry.clone());
        let request = json!({ "session_id": session_id, "by": "send" });
        tokio::spawn(async move {
            for wait in [0, 5, 60] {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                // A run somebody wants may wait in the same chat by now.
                if !entry.no_further.load(Ordering::SeqCst) {
                    return;
                }
                let call = Outgoing::new(DONT_WAIT_FN, request.clone(), PATIENCE);
                match bus.call(call).await {
                    Ok(_) => return,
                    // An older harness carries nothing on for a run. One that
                    // is starting says the same.
                    Err(Error::Remote { code, .. }) if code == "function_not_found" => {}
                    Err(error) => tracing::warn!(%error, "a run was not kept from going on"),
                }
            }
        });
    }

    /// What somebody gets who asks for a run while one is in progress. One that
    /// waits for its model is tried again now, without a second prompt, but not
    /// for an agent: what it may run is the harness's to say, for each run.
    pub(super) async fn try_again(&self, entry: &Entry, cause: &Cause) -> Outcomes<Started> {
        let definition = entry.definition();
        let name = &definition.name;
        let running = || format!("'{name}' is already running");
        let by_a_person = matches!(cause, Cause::ByHand(None));
        let waits = lock(&entry.carried)
            .clone()
            .filter(|run| by_a_person && run.1.reason != Reason::Answer);
        let run = waits.as_deref().and_then(|(id, _)| {
            let log = entry.log();
            log.active.iter().find(|run| run.id == *id).cloned()
        });
        let (Some(waits), Some(run)) = (waits, run) else {
            return refuse(codes::ALREADY_RUNNING, running());
        };
        let request = json!({ "session_id": waits.1.session_id });
        match self
            .bus
            .call(Outgoing::new(RETRY_FN, request, PATIENCE))
            .await
        {
            Ok(_) => {
                if !entry.is_deleted() {
                    entry.no_further.store(false, Ordering::SeqCst);
                }
                Ok(Started { run, definition })
            }
            Err(error) => refuse(
                codes::ALREADY_RUNNING,
                format!("{}, and could not be tried again now: {error}", running()),
            ),
        }
    }
}
