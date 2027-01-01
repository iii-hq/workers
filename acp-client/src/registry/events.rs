//! Observers can miss calls or receive them out of order. The worker keeps
//! the current step in memory and the installed versions in state.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::install::Progress;
use super::record::Versions;
use crate::functions::REGISTRY_ON_CHANGED;
use crate::host::Host;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Change {
    Waiting,
    Seen,
    Updated,
    UpdateFailed,
    Back,
    Removed,
    Updates,
    Candidate,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Changed {
    Step {
        event_id: String,
        #[serde(flatten)]
        progress: Progress,
    },
    Stored {
        event_id: String,
        id: String,
        change: Change,
    },
}

impl Changed {
    pub(super) fn step(run: Uuid, progress: Progress) -> Self {
        // One of each step per run, however many bytes arrived meanwhile.
        let event_id = format!("{}:{run}:{:?}", progress.id, progress.step);
        Self::Step { event_id, progress }
    }

    pub(super) fn stored(
        id: &str,
        change: Change,
        before: Option<&Versions>,
        mut after: Option<&mut Versions>,
    ) -> Self {
        // Include the preceding revision so going back, forward and back
        // again gives the last change an id of its own, even across boots.
        if let Some(versions) = after.as_deref_mut() {
            versions.revision.clear();
        }
        let bytes = serde_json::to_vec(&(id, change, before, after.as_deref()))
            .expect("installed versions serialize");
        let event_id = format!("{:x}", Sha256::digest(bytes));
        if let Some(versions) = after {
            versions.revision = event_id.clone();
        }
        Self::Stored {
            event_id,
            id: id.into(),
            change,
        }
    }

    pub(super) async fn emit(&self, host: &dyn Host) {
        host.emit(REGISTRY_ON_CHANGED, json!(self)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::install::Step;

    #[test]
    fn the_same_step_keeps_its_id_and_all_the_status_fields() {
        let fields = json!({
            "id":"one", "name":"One", "version":"1.0.0", "fingerprint":"page",
            "step":"downloading", "bytes":0, "size":100, "problem":null,
            "stopped":false, "npm":false
        });
        let mut progress: Progress = serde_json::from_value(fields.clone()).unwrap();
        let run = Uuid::new_v4();
        let first = json!(Changed::step(run, progress.clone()));
        let mut expected = fields;
        expected["kind"] = json!("step");
        expected["event_id"] = json!(format!("one:{run}:Downloading"));
        assert_eq!(first, expected);
        let delivered: Changed = serde_json::from_value(first.clone()).unwrap();
        assert_eq!(json!(delivered), first);
        progress.bytes = 50;
        assert_eq!(
            json!(Changed::step(run, progress.clone()))["event_id"],
            first["event_id"]
        );
        assert_ne!(
            json!(Changed::step(Uuid::new_v4(), progress.clone()))["event_id"],
            first["event_id"]
        );
        progress.step = Step::Checking;
        assert_ne!(
            json!(Changed::step(run, progress))["event_id"],
            first["event_id"]
        );
    }

    #[test]
    fn a_saved_change_keeps_its_id_when_told_again() {
        let before = Versions::default();
        let mut after = before.clone();
        after.updates.enabled = true;
        for change in [
            Change::Updates,
            Change::Candidate,
            Change::Waiting,
            Change::Seen,
            Change::Updated,
            Change::UpdateFailed,
            Change::Back,
        ] {
            let mut event = || {
                json!(Changed::stored(
                    "one",
                    change,
                    Some(&before),
                    Some(&mut after)
                ))
            };
            let first = event();
            assert_eq!(event(), first);
            let expected =
                json!({"kind":"stored", "change":change, "id":"one", "event_id":after.revision});
            assert_eq!(first, expected);
            let delivered: Changed = serde_json::from_value(first).unwrap();
            assert_eq!(json!(delivered), expected);
        }
        let removed = || json!(Changed::stored("one", Change::Removed, Some(&after), None));
        assert_eq!(removed(), removed());
        assert_ne!(removed()["event_id"], after.revision);
    }
}
