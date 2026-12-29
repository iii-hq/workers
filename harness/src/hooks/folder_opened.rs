//! `post_folder_opened`: every observer once per folder, the first time an iii
//! conversation works there. Which ones ran is in [`SCOPE`], one row per folder.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::runner::{HookChainOutcome, HookInvoker, HookOutcome, call_target, sessions_match};
use super::{HookBinding, HookPoint, HookRegistry, OpenedFolder};
use crate::locks::SessionLocks;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnRecord;

pub const SCOPE: &str = "harness_folder_opened";
/// The id of the one observer a call of the hook is for; the chain takes it out
/// of the input. They are called one by one, so what one finished is noted before
/// the next can fail, run out of time or be cut off by a stop.
pub(super) const ONLY: &str = "only_observer";

/// By session: the turn and the folder.
pub(super) type Seen = Arc<Mutex<HashMap<String, (String, String)>>>;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Opened {
    folder: String,
    /// When each target last finished for this folder, by its function id.
    #[serde(default)]
    ran: BTreeMap<String, i64>,
}

impl HookRegistry {
    /// `post_folder_opened`, for the folder the turn works in: the messages for
    /// the model. A second conversation that opens the folder meanwhile waits,
    /// so it does not work in a folder that is half set up.
    pub(crate) async fn run_post_folder_opened(
        &self,
        record: &TurnRecord,
        step: u64,
        locks: &SessionLocks,
        timeout_ms: u64,
    ) -> Vec<Value> {
        let point = HookPoint::PostFolderOpened;
        let Some(folder) = record.options.filesystem_root() else {
            return Vec::new();
        };
        if !self.judges(point, &record.session_id) {
            return Vec::new();
        }
        let now = (record.turn_id.clone(), folder.to_string());
        let before = {
            let mut seen = self.folders_seen.lock().unwrap_or_else(|p| p.into_inner());
            seen.insert(record.session_id.clone(), now.clone())
        };
        if before == Some(now) {
            return Vec::new();
        }
        let _open = locks.guard(&format!("folder:{folder}")).await;
        let key = format!("{:x}", Sha256::digest(folder.as_bytes()));
        let stored = crate::state::state_get(&self.iii, SCOPE, &key, timeout_ms).await;
        let mut opened: Opened = match stored {
            Ok(Value::Null) => Opened::default(),
            // Unknown whether they ran: a second install is worse than a late one.
            Ok(row) => match serde_json::from_value(row) {
                Ok(opened) => opened,
                Err(error) => {
                    tracing::warn!(folder, scope = SCOPE, %key, %error, "the note of which hooks ran for this folder is damaged; none runs there again");
                    return Vec::new();
                }
            },
            Err(error) => {
                tracing::warn!(folder, %error, "could not read which hooks ran for this folder; none runs now");
                return Vec::new();
            }
        };
        let mut said = Vec::new();
        for binding in self.bindings(point) {
            if opened.ran.contains_key(&binding.target)
                || !sessions_match(&binding, &record.session_id)
            {
                continue;
            }
            let mut input = self.envelope(point, record, step);
            input["folder"] = json!(OpenedFolder {
                path: folder.to_string()
            });
            input[ONLY] = json!(binding.observer_id);
            let Some(outcome) = self.call_point(point, input).await else {
                continue;
            };
            if !outcome.finished {
                continue;
            }
            said.extend(outcome.append_messages);
            opened.folder = folder.to_string();
            opened.ran.insert(binding.target, AgentMessage::now_ms());
            let set =
                crate::state::state_set(&self.iii, SCOPE, &key, json!(opened), timeout_ms).await;
            if let Err(error) = set {
                tracing::warn!(folder, %error, "could not note that a hook set this folder up; it runs again");
            }
        }
        said
    }
}

/// The binding of the one observer the call is for ([`ONLY`]). One that failed
/// is not `finished`, so it is not noted and is asked again. For `post_install`
/// too.
pub(super) async fn chain(
    point: HookPoint,
    invoker: &dyn HookInvoker,
    bindings: &[HookBinding],
    mut input: Value,
) -> HookChainOutcome {
    let only = input.as_object_mut().and_then(|input| input.remove(ONLY));
    let mut outcome = HookChainOutcome::default();
    let binding = bindings.iter().find(|binding| {
        only.as_ref()
            .is_some_and(|only| *only == binding.observer_id)
    });
    let Some(binding) = binding else {
        return outcome;
    };
    let (point, target) = (point.input_name(), binding.target.as_str());
    match call_target(invoker, binding, input).await {
        Ok(HookOutcome::Continue(mutations)) => {
            outcome.append_messages = mutations.append_messages;
            outcome.finished = true;
        }
        Ok(_) => {
            tracing::warn!(
                point,
                target,
                "the hook can stop nothing here; it runs again"
            );
        }
        Err(error) => {
            tracing::warn!(point, target, %error, "the hook failed; it runs again");
        }
    }
    outcome
}
