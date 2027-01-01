//! `approval::clear-grants` — end what a person allowed for good in the
//! session: its "approve always" grants and the auto-mode trust they added.
//! The mode stays, and so do the entries the deployment seeded. The harness
//! calls it when a session goes to another agent.

use super::Deps;
use crate::error::ApprovalError;
use crate::settings::{self, without_user_grants};
use crate::types::{ClearGrantsRequest, SettingsResponse, validate_id};

pub async fn handle(
    deps: &Deps,
    req: ClearGrantsRequest,
) -> Result<SettingsResponse, ApprovalError> {
    validate_id("session_id", &req.session_id)?;
    deps.moves.end(&req.session_id);
    let cfg = deps.config().await;
    let stored = settings::read_strict(deps.iii.as_ref(), &req.session_id).await?;
    // Nothing to end: no record is made, so the session goes on following the
    // configuration.
    if stored
        .as_ref()
        .is_none_or(|stored| without_user_grants(stored) == *stored)
    {
        let (settings, _) = settings::effective(stored, &cfg);
        return Ok(SettingsResponse { settings });
    }
    let settings =
        settings::materialize_and(deps.iii.as_ref(), &req.session_id, &cfg, |base, _now| {
            without_user_grants(&base)
        })
        .await?;
    Ok(SettingsResponse { settings })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::config::WorkerConfig;
    use crate::functions::{add_always_allow, approve_always, gate, set_mode};
    use crate::settings::SETTINGS_SCOPE;
    use crate::testkit::{BootOpts, hook_input, state_get, with_stack};
    use crate::types::{
        AlwaysAllowMutationRequest, ApproveAlwaysRequest, GrantedBy, HookOutput, PermissionMode,
        SetModeRequest,
    };

    fn req() -> ClearGrantsRequest {
        ClearGrantsRequest {
            session_id: "s_1".into(),
        }
    }

    // Prevents: an approval that outlives what it was given to, and a mode or a
    // seeded entry lost with it.
    #[tokio::test(flavor = "multi_thread")]
    async fn ends_both_kinds_of_grants_and_keeps_the_mode_and_the_seed() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            *stack.config.write().await = Arc::new(WorkerConfig {
                default_mode: PermissionMode::Full,
                rules: vec![
                    json!({"function": "state::get", "action": "allow", "modes": ["auto"]}),
                ],
                ..WorkerConfig::default()
            });
            let mode = SetModeRequest {
                session_id: "s_1".into(),
                mode: PermissionMode::Auto,
            };
            set_mode::handle(&stack.deps, mode).await.unwrap();
            let trusted = AlwaysAllowMutationRequest {
                session_id: "s_1".into(),
                namespace: None,
                function_id: "shell::run".into(),
            };
            add_always_allow::handle(&stack.deps, trusted)
                .await
                .unwrap();
            let approved = ApproveAlwaysRequest {
                session_id: "s_1".into(),
                namespace: Some("laptop".into()),
                function_id: "shell::exec".into(),
            };
            let before = approve_always::handle(&stack.deps, approved)
                .await
                .unwrap()
                .settings;
            assert_eq!(
                (before.always_allow.len(), before.approved_always.len()),
                (2, 1)
            );

            let after = handle(&stack.deps, req()).await.unwrap().settings;
            assert_eq!(after.mode, PermissionMode::Auto);
            assert_eq!(after.mode_set_at, before.mode_set_at);
            assert!(after.approved_always.is_empty());
            let left: Vec<_> = after
                .always_allow
                .iter()
                .map(|entry| (entry.function_id.as_str(), entry.granted_by))
                .collect();
            assert_eq!(left, [("state::get", GrantedBy::Seed)]);
            let stored = state_get(&stack.iii, SETTINGS_SCOPE, "s_1").await;
            assert_eq!(stored, serde_json::to_value(&after).unwrap());

            let call = serde_json::from_value(hook_input("s_1", "c_1", "shell::run")).unwrap();
            let out = gate::handle(&stack.deps, call).await.unwrap();
            assert_eq!(out, HookOutput::Hold);
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_session_without_grants_is_not_written() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            handle(&stack.deps, req()).await.unwrap();
            assert!(state_get(&stack.iii, SETTINGS_SCOPE, "s_1").await.is_null());
            let empty = ClearGrantsRequest {
                session_id: String::new(),
            };
            let err = handle(&stack.deps, empty).await.unwrap_err();
            assert!(matches!(err, ApprovalError::InvalidPayload(_)));
        })
        .await;
    }
}
