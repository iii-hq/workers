//! What an agent's call does while the project's approval gate is away. It
//! waits briefly for the gate, and is then refused until the gate is back or
//! was removed from the project. In a project that never had a gate nothing
//! waits: calls go by the function policy alone.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde_json::Value;
use serde_yaml_ng::Value as Yaml;
use tokio::time::Instant;

use super::runner::PreCallOutcome;
use super::{APPROVAL_GATE_ID, HookRegistry};
use crate::call::old_gate_refusal;
use crate::clients::engine::{EngineClient, nonempty_env, resolve_namespace};
use crate::filesystem_scope::FILESYSTEM_ACCESS_WATCH_ID;
use crate::stack::boxed;
use crate::types::turn::TurnRecord;

/// How long calls wait for a gate that went away, all of them together: about
/// what a restart or an update of its worker takes.
const PATIENCE: Duration = Duration::from_secs(10);
const TICK: Duration = Duration::from_millis(250);
/// A read of the compose file that takes longer gives no answer.
const READ_TIMEOUT: Duration = Duration::from_secs(1);
const LIST_TIMEOUT_MS: u64 = 10_000;

/// The gate's worker, as a compose file names it and as it registers.
pub(crate) const GATE_WORKER: &str = "approval-gate";

/// Why a call did not run while the project's approval gate is away.
pub(crate) const GATE_AWAY: &str = "This call did not run: this project's approval gate checks \
     agents' calls before they run, and it is not running now. Until it is back every other call \
     is refused too, so do not look for another way; tell the person. They can start \
     approval-gate again or, to go on without approvals, remove it from the project \
     (`compose::remove`). If calls are still refused after that, or if the gate was started by \
     hand, restarting the harness ends this.";

/// What this process knows about the project's approval gate.
pub(crate) struct Gate(Mutex<Known>);

struct Known {
    /// The project's compose file; `None` when Compose did not start this
    /// harness.
    file: Option<PathBuf>,
    patience: Duration,
    /// It observed the pre-call hook.
    seen: bool,
    /// The compose file declared it when last read.
    declared: bool,
    /// Set while it is away: until then calls wait for it, after that they
    /// are refused at once.
    refuse_at: Option<Instant>,
}

impl Gate {
    pub(super) fn new() -> Self {
        // A unit test names its own file, whatever its shell has set.
        let file = if cfg!(test) {
            None
        } else {
            nonempty_env("III_COMPOSE_FILE")
        };
        Self(Mutex::new(Known {
            file: file.map(PathBuf::from),
            patience: PATIENCE,
            seen: false,
            declared: false,
            refuse_at: None,
        }))
    }

    #[cfg(test)]
    pub(crate) fn set(&self, file: Option<&std::path::Path>, patience: Duration) {
        let mut known = self.known();
        known.file = file.map(PathBuf::from);
        known.patience = patience;
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// It observes the hook.
    fn here(&self) {
        let mut known = self.known();
        known.seen = true;
        known.refuse_at = None;
    }

    /// It starts to observe the hook. What the file says now is what tells its
    /// removal later from a gate that no file ever declared.
    pub(super) async fn added(&self) {
        // First: a slow disk must not hide the gate.
        self.here();
        if let Some(declared) = self.declared().await {
            self.known().declared = declared;
        }
    }

    /// Whether the project's compose file declares it. `None`: there is no
    /// file, or it cannot be read now.
    ///
    /// The file and not `compose::status`: the daemon does not answer while it
    /// adds or updates a worker, and it writes the file before it stops a
    /// worker that was removed.
    async fn declared(&self) -> Option<bool> {
        let file = self.known().file.clone()?;
        let read = tokio::time::timeout(READ_TIMEOUT, tokio::fs::read_to_string(file));
        declares_gate(&read.await.ok()?.ok()?)
    }

    /// Whether the project has a gate: it was seen here, or the compose file
    /// declares it. One removed from the file is forgotten.
    async fn expected(&self) -> bool {
        let declared = self.declared().await;
        let mut known = self.known();
        match declared {
            Some(true) => known.declared = true,
            Some(false) if known.declared => {
                known.declared = false;
                known.seen = false;
                known.refuse_at = None;
            }
            _ => {}
        }
        known.seen || known.declared
    }

    /// Until when calls wait for it: the first one that misses it says so for
    /// all of them.
    fn deadline(&self) -> Instant {
        let mut known = self.known();
        let patience = known.patience;
        *known.refuse_at.get_or_insert_with(|| {
            tracing::warn!(
                "the project's approval gate is away: agents' calls wait briefly for it and are \
                 then refused until it is back"
            );
            Instant::now() + patience
        })
    }
}

/// `None` for a text that is no compose file, such as one being written.
fn declares_gate(compose: &str) -> Option<bool> {
    let compose: Yaml = serde_yaml_ng::from_str(compose).ok()?;
    let containers = compose.as_mapping()?.get("containers");
    let is_gate = |(key, container): (&Yaml, &Yaml)| {
        let worker = container.get("worker").and_then(Yaml::as_str);
        key.as_str() == Some(GATE_WORKER) || worker.is_some_and(names_gate)
    };
    let containers = containers.and_then(Yaml::as_mapping);
    Some(containers.is_some_and(|containers| containers.iter().any(is_gate)))
}

/// Whether a `package://` or `path://` reference names the gate's worker.
fn names_gate(worker: &str) -> bool {
    let name = worker.trim().trim_end_matches('/').rsplit('/').next();
    name.and_then(|name| name.split('@').next()) == Some(GATE_WORKER)
}

/// Whether the person answered on one of the gate's own cards: it judged the
/// call before `holder` held it. Its file access watch holds a call after a run
/// the gate let it have.
pub(super) fn held_by_gate(holder: &str) -> bool {
    [APPROVAL_GATE_ID, FILESYSTEM_ACCESS_WATCH_ID].contains(&holder)
}

impl HookRegistry {
    /// Whether the project has an approval gate, here or away.
    pub(super) async fn has_gate(&self) -> bool {
        // In this order: `expected` forgets a removed gate, not one still here.
        self.approval_gate_bound() || self.gate.expected().await
    }

    /// Waits for the project's approval gate while it is away. `true`: it
    /// observes the pre-call hook now. `false`: the project has none. `Err`:
    /// why the call does not run. A `turn_id` that is stopped ends the wait.
    pub(crate) async fn gate_settled(&self, turn_id: Option<&str>) -> Result<bool, String> {
        loop {
            if self.approval_gate_bound() {
                // A call may have noted it away just as it came back.
                self.gate.here();
                return Ok(true);
            }
            if !self.gate.expected().await {
                return Ok(false);
            }
            let left = self
                .gate
                .deadline()
                .saturating_duration_since(Instant::now());
            if left.is_zero() || turn_id.is_some_and(|id| self.cancels.is_fired(id)) {
                return Err(GATE_AWAY.to_string());
            }
            tokio::time::sleep(TICK.min(left)).await;
        }
    }

    /// [`Self::gate_settled`], for a gate that also has to show the person
    /// `namespace`. Nothing is awaited after the gate was last seen.
    async fn gate_judges(
        &self,
        turn_id: &str,
        function_id: &str,
        namespace: &str,
    ) -> Result<bool, String> {
        let implicit = resolve_namespace(function_id, None);
        loop {
            let gated = self.gate_settled(Some(turn_id)).await?;
            if !gated || namespace == implicit {
                return Ok(gated);
            }
            let engine = EngineClient::new(self.iii.clone(), LIST_TIMEOUT_MS);
            let shows = engine.approval_gate_calls_namespaces().await;
            if !self.approval_gate_bound() {
                continue;
            }
            let refused = old_gate_refusal(function_id, namespace, &implicit, Some(shows));
            return match refused {
                Some(data) => Err(data.details["error"]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()),
                None => Ok(true),
            };
        }
    }

    /// The `pre_call` hooks ([`Self::pre_call_chain`]), which judge the call
    /// only with the project's approval gate among them.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_pre_call(
        &self,
        deps: &crate::deps::Deps,
        record: &TurnRecord,
        step: u64,
        call_id: &str,
        function_id: &str,
        namespace: &str,
        arguments: &Value,
        description: Option<&str>,
        resume_after: Option<&str>,
    ) -> PreCallOutcome {
        let gated = if resume_after.is_some_and(held_by_gate) {
            false
        } else {
            match boxed(|| self.gate_judges(&record.turn_id, function_id, namespace)).await {
                Ok(gated) => gated,
                Err(reason) => return PreCallOutcome::Deny(reason),
            }
        };
        let outcome = self
            .pre_call_chain(
                deps,
                record,
                step,
                call_id,
                function_id,
                namespace,
                arguments,
                description,
                resume_after,
                gated,
            )
            .await;
        // It left meanwhile: whether it judged this call, nobody can tell.
        let left = gated && !self.approval_gate_bound();
        if left && matches!(outcome, PreCallOutcome::Continue { .. }) {
            return PreCallOutcome::Deny(GATE_AWAY.to_string());
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITH_GATE: &str = "containers:\n  approval-gate:\n    worker: package://approval-gate\n";
    const WITHOUT: &str = "containers:\n  ide:\n    worker: package://ide\n";

    #[test]
    fn a_compose_file_declares_the_gate_by_its_name_or_its_worker() {
        for (compose, declares) in [
            (WITH_GATE, Some(true)),
            ("containers:\n  approval-gate:\n", Some(true)),
            (
                "containers:\n  gate:\n    worker: package://api.workers.iii.dev/approval-gate\n",
                Some(true),
            ),
            (
                "containers:\n  gate:\n    worker: package://approval-gate@1.2\n",
                Some(true),
            ),
            (
                "containers:\n  gate:\n    worker: path://../approval-gate/\n",
                Some(true),
            ),
            // Another worker, whatever its settings and comments say.
            (
                "containers:\n  # approval-gate: later\n  ide:\n    worker: package://ide\n    \
                 env:\n      BESIDE: approval-gate\n",
                Some(false),
            ),
            (
                "containers:\n  notes:\n    worker: package://approval-gate-notes\n",
                Some(false),
            ),
            ("namespace: app\n", Some(false)),
            // Being written, or no compose file: it says nothing.
            ("", None),
            ("\n# later\n", None),
            ("containers: [\n", None),
        ] {
            assert_eq!(declares_gate(compose), declares, "{compose}");
        }
    }

    #[tokio::test]
    async fn a_gate_is_expected_when_seen_or_declared_and_forgotten_when_removed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("worker-compose.yaml");
        let says = |text: &str| std::fs::write(&file, text).unwrap();
        let project = || {
            let gate = Gate::new();
            gate.set(Some(&file), PATIENCE);
            gate
        };

        let gate = Gate::new();
        assert!(!gate.expected().await, "no compose file, never seen");
        gate.added().await;
        assert!(gate.expected().await, "no compose file, seen");

        says(WITHOUT);
        let gate = project();
        assert!(!gate.expected().await, "never seen, not declared");
        gate.added().await;
        assert!(gate.expected().await, "run by hand");

        // The harness started while the gate is down.
        says(WITH_GATE);
        let gate = project();
        assert!(gate.expected().await, "declared, never seen");
        for unclear in ["", "containers: ["] {
            says(unclear);
            assert!(gate.expected().await, "what was known stands: {unclear}");
        }
        says(WITHOUT);
        assert!(!gate.expected().await, "removed");
        std::fs::remove_file(&file).unwrap();
        assert!(!gate.expected().await, "removed, and the file is gone");

        // Declared while it was there, and removed before anybody asked.
        says(WITH_GATE);
        let gate = project();
        gate.added().await;
        says(WITHOUT);
        assert!(!gate.expected().await, "seen, then removed");
    }
}
