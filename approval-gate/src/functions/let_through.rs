//! `approval::let-through` — the person says once that a session's own limits
//! (the harness's `functions.ask`) do the asking in it, so that nobody is
//! asked about a call twice, and the card is the one that can keep an answer.
//! Unlike an `approve-always` grant it lifts nothing the deployment decided:
//! it answers only the hold of a call that nothing else decided on.

use super::Deps;
use crate::error::ApprovalError;
use crate::settings;
use crate::types::{ApprovalSettings, LetThroughRequest, SettingsResponse};

pub async fn handle(
    deps: &Deps,
    req: LetThroughRequest,
) -> Result<SettingsResponse, ApprovalError> {
    let cfg = deps.config().await;
    let limits_ask = req.limits;
    let settings =
        settings::materialize_and(deps.iii.as_ref(), &req.session_id, &cfg, |base, _| {
            ApprovalSettings { limits_ask, ..base }
        })
        .await?;
    Ok(SettingsResponse { settings })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::functions::{approve_always, clear_settings, evaluate, gate};
    use crate::testkit::{BootOpts, hook_input, with_stack};
    use crate::types::{
        ApproveAlwaysRequest, ClearSettingsRequest, EvaluateVerdict, HookInput, HookOutput,
    };

    fn says(limits: bool) -> LetThroughRequest {
        LetThroughRequest {
            session_id: "s_1".into(),
            limits,
        }
    }

    fn call(session: &str, call_id: &str, limited: bool) -> HookInput {
        let mut input = hook_input(session, call_id, "home::apply");
        if limited {
            input["limited"] = json!(true);
        }
        serde_json::from_value(input).unwrap()
    }

    /// Prevents: a person asked twice about one call, by the card that can't
    /// keep an answer first.
    #[tokio::test(flavor = "multi_thread")]
    async fn said_once_the_limits_ask_until_the_person_takes_it_back() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let deps = &stack.deps;
            let decided = async |session: &str, call_id: &str, limited: bool| {
                let input = call(session, call_id, limited);
                gate::handle(deps, input).await.unwrap()
            };
            assert_eq!(decided("s_1", "c_1", true).await, HookOutput::Hold);
            let answer = handle(deps, says(true)).await.unwrap();
            assert!(answer.settings.limits_ask);
            assert_eq!(decided("s_1", "c_2", true).await, HookOutput::Continue);
            // An older harness says nothing, and another client's message may
            // come before the limits do.
            assert_eq!(decided("s_1", "c_3", false).await, HookOutput::Hold);
            assert_eq!(decided("s_2", "c_4", true).await, HookOutput::Hold);

            // What the harness asks ahead of a call answers the same.
            let probe = async |limited: bool| {
                let request = json!({ "session_id": "s_1", "function_id": "home::apply",
                    "limited": limited });
                let request = serde_json::from_value(request).unwrap();
                evaluate::handle(deps, request).await.unwrap().verdict
            };
            assert_eq!(probe(true).await, EvaluateVerdict::Allow);
            assert_eq!(probe(false).await, EvaluateVerdict::NeedsApproval);

            // The grants beside it are the person's own and stay.
            let grant = ApproveAlwaysRequest {
                session_id: "s_1".into(),
                namespace: None,
                function_id: "shell::exec".into(),
            };
            approve_always::handle(deps, grant).await.unwrap();
            let answer = handle(deps, says(false)).await.unwrap();
            assert_eq!(answer.settings.approved_always.len(), 1);
            assert_eq!(decided("s_1", "c_5", true).await, HookOutput::Hold);

            handle(deps, says(true)).await.unwrap();
            let clear = ClearSettingsRequest {
                session_id: "s_1".into(),
            };
            clear_settings::handle(deps, clear).await.unwrap();
            assert_eq!(decided("s_1", "c_6", true).await, HookOutput::Hold);
        })
        .await;
    }
}
