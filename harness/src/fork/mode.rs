//! The permission mode a copy starts in: approval-gate keeps one for each chat,
//! and a chat it knows nothing of has the configured default.

use iii_sdk::CallRequest;
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::observe::is_function_absent;
use crate::stack::boxed;

const GET_SETTINGS: &str = "approval::get-settings";
const SET_MODE: &str = "approval::set-mode";

/// From the one that asks most.
const MODES: [&str; 3] = ["manual", "auto", "full"];

/// How freely `mode` lets calls run.
fn rank(mode: &str) -> Option<usize> {
    MODES.iter().position(|known| *known == mode)
}

/// What to set on a copy that is in `now`, so that it has the stricter mode of its
/// own and `source`'s. `None`, for a mode that couldn't be read, is the strictest
/// for the source, and leaves nothing to rely on for the copy.
fn to_set(source: Option<usize>, now: Option<usize>) -> Option<&'static str> {
    let source = source.unwrap_or(0);
    now.is_none_or(|now| now > source).then(|| MODES[source])
}

/// Give `copy` the stricter of `from`'s permission mode and its own, which nobody
/// has set yet: the default.
pub(super) async fn keep(deps: &Deps, from: &str, copy: &str) -> Result<(), HarnessError> {
    let gated = boxed(|| deps.hooks.gate_settled(None))
        .await
        .map_err(HarnessError::Dependency)?;
    if !gated && deps.function_known_absent(GET_SETTINGS).await {
        return Ok(());
    }
    let timeout = deps.cfg().await.dispatch_timeout_ms;
    let call = |function: &str, payload: Value| {
        deps.iii.call(CallRequest {
            function_id: function.to_string(),
            payload,
            action: None,
            timeout_ms: Some(timeout),
        })
    };
    let mut modes = [None, None];
    for (mode, session_id) in modes.iter_mut().zip([from, copy]) {
        match call(GET_SETTINGS, json!({ "session_id": session_id })).await {
            Ok(held) => *mode = held["settings"]["mode"].as_str().and_then(rank),
            // The project has no gate, so there is no mode.
            Err(error) if !gated && is_function_absent(&error.to_string()) => return Ok(()),
            Err(error) => tracing::warn!(session_id, %error, "no permission mode was read"),
        }
    }
    let Some(mode) = to_set(modes[0], modes[1]) else {
        return Ok(());
    };
    call(SET_MODE, json!({ "session_id": copy, "mode": mode }))
        .await
        .map(|_| ())
        .map_err(|error| HarnessError::Dependency(format!("{SET_MODE}: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_has_the_stricter_of_two_modes() {
        let set = |source: &str, now: &str| to_set(rank(source), rank(now));
        // The source is stricter.
        assert_eq!(set("manual", "full"), Some("manual"));
        assert_eq!(set("auto", "full"), Some("auto"));
        // The default is, or both are the same.
        for (source, now) in [("full", "manual"), ("auto", "manual"), ("full", "auto")] {
            assert_eq!(set(source, now), None, "{source} {now}");
            assert_eq!(set(now, now), None, "{now}");
        }
        // One of them can't be read, or is none that is known here.
        assert_eq!(set("", "full"), Some("manual"));
        assert_eq!(set("something", "auto"), Some("manual"));
        assert_eq!(set("", "manual"), None);
        assert_eq!(set("auto", ""), Some("auto"));
    }
}
