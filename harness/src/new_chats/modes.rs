//! The modes of the default: what an agent asks before it acts. An agent keeps
//! its mode by chat and takes it only from its own `options::set`, never from a
//! turn, so the harness sets it before the first one.
use std::time::Duration;

use futures_util::future::BoxFuture;
use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::setting::Selection;
use crate::deps::Deps;
use crate::functions::harnesses::OPTIONS_SET_SUFFIX;
use crate::functions::model_options::{ModelOptionPick, PickValue};

/// How long an agent's worker may take to store one pick.
const SET_TIMEOUT_MS: u64 = 5_000;

/// Takes the `modes` out of the default's options, by their ids. Where these
/// are not known (`None`), all are taken as modes: an agent refuses a turn that
/// brings one, and its `options::set` says which it does not take.
///
/// Where nobody writes (`person` false), what is `person_only` is dropped: a
/// schedule or an agent that starts a chat would else choose what is asked
/// before the agent acts, or have it go on for days with nobody watching.
pub(super) fn take_modes(
    selection: &mut Selection,
    modes: Option<&[String]>,
    person_only: &[String],
    person: bool,
) -> Vec<ModelOptionPick> {
    let mut all = std::mem::take(&mut selection.options);
    all.retain(|pick| person || !person_only.contains(&pick.id));
    let Some(modes) = modes else {
        return all;
    };
    let (modes, options) = all.into_iter().partition(|pick| modes.contains(&pick.id));
    selection.options = options;
    modes
}

/// A mode of the default an agent did not take: the chat runs in the agent's
/// own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RefusedOption {
    pub id: String,
    pub value: PickValue,
    /// What the agent's worker said.
    pub message: String,
}

/// Sets the default's modes for a chat, before its first turn. One that is
/// refused stops nothing.
pub(crate) fn set_modes<'a>(
    deps: &'a Deps,
    namespace: &'a str,
    session_id: &'a str,
    model: Option<&'a str>,
    modes: Vec<ModelOptionPick>,
) -> BoxFuture<'a, Vec<RefusedOption>> {
    Box::pin(async move {
        let mut refused = Vec::new();
        for ModelOptionPick { id, value } in modes {
            let call = deps.iii.call(CallRequest {
                function_id: format!("{namespace}{OPTIONS_SET_SUFFIX}"),
                payload: json!({ "session_id": session_id, "id": id, "value": value, "model": model }),
                action: None,
                timeout_ms: Some(SET_TIMEOUT_MS),
            });
            let limit = Duration::from_millis(SET_TIMEOUT_MS + 500);
            let message = match tokio::time::timeout(limit, call).await {
                Ok(Ok(_)) => continue,
                Ok(Err(error)) => error.to_string(),
                Err(_) => format!("it did not answer within {} s", SET_TIMEOUT_MS / 1000),
            };
            tracing::warn!(session_id, %id, %message, "a mode of the default model was not set");
            refused.push(RefusedOption { id, value, message });
        }
        refused
    })
}
