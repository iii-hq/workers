//! `post_install`: every target once per installation, to prepare the machine
//! or a test run. No conversation is needed. Which ones ran is in [`SCOPE`],
//! one row per target.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use iii_sdk::Observer;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Notify;

use super::folder_opened::ONLY;
use super::{HookBinding, HookPoint, HookRegistry, PostInstallInput};
use crate::deps::Deps;
use crate::types::message::AgentMessage;

pub const SCOPE: &str = "harness_installed";

/// A target that finished; its function id is the row's key.
#[derive(Debug, Serialize, Deserialize)]
struct Installed {
    ran_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<String>,
}

/// The observers nobody asked yet, by id. Each is asked once, so one that
/// fails waits until it is observed again.
#[derive(Clone, Default)]
pub(super) struct Waiting {
    observers: Arc<Mutex<HashSet<String>>>,
    added: Arc<Notify>,
}

impl Waiting {
    /// Queue `obs` once it is active: a call through it fails before that.
    pub(super) fn add(&self, obs: Observer) {
        for arg in ["sessions", "functions"] {
            if obs.args_value()[arg].is_array() {
                tracing::warn!(observer = %obs.id(), arg, "on-post-install has no session and no call; the arg is ignored");
            }
        }
        let waiting = self.clone();
        tokio::spawn(async move {
            if obs.accepted().await.is_ok() {
                let mut observers = waiting.observers.lock().unwrap_or_else(|p| p.into_inner());
                observers.insert(obs.id().to_string());
                waiting.added.notify_one();
            }
        });
    }
}

impl HookRegistry {
    /// Takes the first observer that waits, in chain order.
    fn next_install(&self) -> Option<HookBinding> {
        let waiting = &self.installs.observers;
        let mut waiting = waiting.lock().unwrap_or_else(|p| p.into_inner());
        self.bindings(HookPoint::PostInstall)
            .into_iter()
            .find(|binding| waiting.remove(&binding.observer_id))
    }
}

/// Ask the observers that are there, then each one that is added later, for
/// the life of the worker. This one task makes every call, so no two run at
/// once.
pub async fn run(deps: Arc<Deps>) {
    loop {
        while let Some(binding) = deps.hooks.next_install() {
            set_up(&deps, &binding).await;
        }
        deps.hooks.installs.added.notified().await;
    }
}

/// Call the target of `binding` unless it already ran here, and note it once
/// it finished.
async fn set_up(deps: &Deps, binding: &HookBinding) {
    let point = HookPoint::PostInstall;
    let target = binding.target.as_str();
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let stored = crate::state::state_get(&deps.iii, SCOPE, target, timeout_ms).await;
    let noted: Option<Installed> = match stored {
        // Unknown whether it ran: a second install is worse than a late one.
        Ok(row) => match serde_json::from_value(row) {
            Ok(noted) => noted,
            // It ran with some version; the observer asks for this one.
            Err(_) if binding.version.is_some() => Some(Installed {
                ran_at: 0,
                version: None,
            }),
            Err(error) => {
                tracing::warn!(target, scope = SCOPE, %error, "the note of whether this hook set the installation up is damaged; it runs again once its observer names a `version`");
                return;
            }
        },
        Err(error) => {
            tracing::warn!(target, %error, "could not read whether this hook set the installation up; it does not run now");
            return;
        }
    };
    let first = noted.is_none();
    if noted.is_some_and(|noted| binding.version.is_none() || noted.version == binding.version) {
        return;
    }
    let mut input = json!(PostInstallInput {
        point: point.input_name().into(),
        own_namespace: Some(crate::clients::engine::own_namespace()),
        version: binding.version.clone(),
        first,
    });
    input[ONLY] = json!(binding.observer_id);
    let outcome = deps.hooks.call_point(point, input).await;
    if !outcome.is_some_and(|outcome| outcome.finished) {
        return;
    }
    let note = json!(Installed {
        ran_at: AgentMessage::now_ms(),
        version: binding.version.clone(),
    });
    if let Err(error) = crate::state::state_set(&deps.iii, SCOPE, target, note, timeout_ms).await {
        tracing::warn!(target, %error, "could not note that a hook set the installation up; it runs again");
    }
}
