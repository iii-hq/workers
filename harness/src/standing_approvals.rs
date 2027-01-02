//! What a person allowed for good in a chat: the approval gate's "approve
//! always" grants, the auto-mode entries they added, and the folders they let
//! the chat reach. They were given to the agent that has the chat, so they end
//! when it goes to another one. The chat's permission mode and its own folder
//! stay.
//!
//! `harness::switch` ends them before the chat moves. A failure leaves the
//! chat with the agent they were given to, so they never outlast it, whenever
//! the harness or the gate stops.

use iii_sdk::protocol::CallRequest;
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::functions::harnesses::registered;
use crate::functions::switch::is_gone;

pub(crate) const GET_SETTINGS_FN: &str = "approval::get-settings";
/// Ends the gate's part in one write and keeps the mode.
const CLEAR_GRANTS_FN: &str = "approval::clear-grants";
/// The state scope the gate keeps a chat's settings in, by session id. Read
/// only, and only while the gate is not there to ask.
pub(crate) const GATE_RECORDS: &str = "approval_settings";

/// Why the approvals of a chat cannot end now.
#[derive(Debug, PartialEq)]
pub(crate) enum Standing {
    /// There are some, and the gate is too old to end them.
    GateTooOld,
    /// The gate is not running, and its record of the chat holds some or
    /// cannot be read: they would count again once it is back.
    GateStopped,
    /// The gate did not say whether there are any.
    Unread(String),
}

impl std::fmt::Display for Standing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Standing::GateTooOld => write!(f, "approval-gate has no {CLEAR_GRANTS_FN}"),
            Standing::GateStopped => f.write_str("approval-gate is not running"),
            Standing::Unread(detail) => f.write_str(detail),
        }
    }
}

/// Whether the approvals of the chat can end, asked before anything is touched.
pub(crate) async fn check(deps: &Deps, session_id: &str) -> Result<(), Standing> {
    if in_gate(deps, session_id).await? {
        let functions = deps.functions().await;
        if !registered(&functions, CLEAR_GRANTS_FN) {
            return Err(Standing::GateTooOld);
        }
    }
    Ok(())
}

/// What [`end`] did.
#[derive(Debug, Default)]
pub(crate) struct Ended {
    /// There were some, and at least a part of them ended.
    pub any: bool,
    /// Why not all of them did.
    pub failed: Option<String>,
}

/// End them. Everything is read before anything ends, so an answer that is
/// missing at the start ends nothing. The gate is asked again: the person may
/// have allowed something since [`check`].
pub(crate) async fn end(deps: &Deps, session_id: &str) -> Ended {
    let mut ended = Ended::default();
    let read = async {
        let folders = folders(deps, session_id).await?;
        let in_gate = in_gate(deps, session_id)
            .await
            .map_err(|standing| standing.to_string())?;
        Ok::<_, String>((folders, in_gate))
    };
    let (some_folders, some_in_gate) = match read.await {
        Ok(read) => read,
        Err(error) => {
            ended.failed = Some(error);
            return ended;
        }
    };
    if some_in_gate {
        let cleared = match call(deps, CLEAR_GRANTS_FN, session_id).await {
            Ok(answer) => has_grants(&answer),
            Err(error) => Err(error),
        };
        // The answer may be all that was lost: what the gate holds now counts.
        if cleared != Ok(false) && !matches!(in_gate(deps, session_id).await, Ok(false)) {
            ended.failed = Some(match cleared {
                Err(error) => error,
                Ok(_) => format!("{CLEAR_GRANTS_FN} left some of them"),
            });
            return ended;
        }
        ended.any = true;
    }
    if some_folders {
        let timeout = deps.cfg().await.session_timeout_ms;
        let purged = crate::filesystem_grants::purge(&deps.iii, session_id, timeout).await;
        if let Err(error) = purged
            && folders(deps, session_id).await != Ok(false)
        {
            ended.failed = Some(error.to_string());
            return ended;
        }
        ended.any = true;
    }
    ended
}

/// Whether the person let the chat reach other folders than its own.
async fn folders(deps: &Deps, session_id: &str) -> Result<bool, String> {
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::filesystem_grants::roots(&deps.iii, session_id, timeout)
        .await
        .map(|roots| !roots.is_empty())
        .map_err(|error| error.to_string())
}

/// Whether the gate holds any for the chat. An engine without the gate holds
/// none; one whose gate is only stopped still has its record of the chat.
async fn in_gate(deps: &Deps, session_id: &str) -> Result<bool, Standing> {
    match call(deps, GET_SETTINGS_FN, session_id).await {
        Ok(answer) => has_grants(&answer).map_err(Standing::Unread),
        Err(error) if is_gone(&error) => {
            let timeout = deps.cfg().await.session_timeout_ms;
            let record =
                crate::state::state_get(&deps.iii, GATE_RECORDS, session_id, timeout).await;
            match record.map(|record| record_has_grants(&record)) {
                Ok(Ok(false)) => Ok(false),
                Ok(Ok(true)) => Err(Standing::GateStopped),
                Ok(Err(error)) => {
                    tracing::warn!(session_id, %error, "the stopped approval gate's record of the chat is unreadable");
                    Err(Standing::GateStopped)
                }
                Err(error) => {
                    tracing::warn!(session_id, %error, "the stopped approval gate's record of the chat was not read");
                    Err(Standing::GateStopped)
                }
            }
        }
        Err(error) => Err(Standing::Unread(error)),
    }
}

async fn call(deps: &Deps, function_id: &str, session_id: &str) -> Result<Value, String> {
    let request = CallRequest {
        function_id: function_id.to_string(),
        payload: json!({ "session_id": session_id }),
        action: None,
        timeout_ms: Some(deps.cfg().await.session_timeout_ms),
    };
    deps.iii
        .call(request)
        .await
        .map_err(|error| error.to_string())
}

/// Whether the gate's `settings` hold anything a person allowed. The entries
/// the deployment seeded are nobody's. An answer that cannot be read is an
/// error, never "none".
fn has_grants(answer: &Value) -> Result<bool, String> {
    let list = |key: &str| {
        answer["settings"][key]
            .as_array()
            .ok_or_else(|| format!("the approval gate answered without `{key}`"))
    };
    let trusted = list("always_allow")?;
    Ok(!list("approved_always")?.is_empty()
        || trusted.iter().any(|entry| entry["granted_by"] != "seed"))
}

/// [`has_grants`] of the gate's own record; none when it holds none. A list
/// that is absent is empty there, as the gate reads it.
fn record_has_grants(record: &Value) -> Result<bool, String> {
    if record.is_null() {
        return Ok(false);
    }
    let Some(record) = record.as_object() else {
        return Err("not a record of settings".into());
    };
    let list = |key: &str| record.get(key).cloned().unwrap_or_else(|| json!([]));
    has_grants(&json!({ "settings": {
        "always_allow": list("always_allow"),
        "approved_always": list("approved_always"),
    } }))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: an approval overlooked, and an unreadable answer taken for none.
    #[test]
    fn only_what_a_person_allowed_counts() {
        let settings = |always_allow: Value, approved_always: Value| {
            json!({"settings": {"mode": "auto", "always_allow": always_allow,
                "approved_always": approved_always}})
        };
        let by =
            |who: &str| json!([{"function_id": "shell::run", "granted_at": 1, "granted_by": who}]);
        for (answer, expected) in [
            (settings(json!([]), json!([])), Ok(false)),
            (settings(by("seed"), json!([])), Ok(false)),
            (settings(by("user_click"), json!([])), Ok(true)),
            (settings(by("some_new_way"), json!([])), Ok(true)),
            (settings(json!([]), by("user_click")), Ok(true)),
        ] {
            assert_eq!(has_grants(&answer), expected, "{answer}");
        }
        assert_eq!(record_has_grants(&json!(null)), Ok(false));
        assert_eq!(record_has_grants(&json!({"mode": "full"})), Ok(false));
        assert_eq!(
            record_has_grants(&json!({"approved_always": by("user_click")})),
            Ok(true)
        );
        for unreadable in [json!("{}"), json!([]), json!({"approved_always": null})] {
            assert!(record_has_grants(&unreadable).is_err(), "{unreadable}");
        }
        for unreadable in [
            json!(null),
            json!({}),
            json!({"settings": {"always_allow": []}}),
        ] {
            assert!(has_grants(&unreadable).is_err(), "{unreadable}");
        }
    }
}
