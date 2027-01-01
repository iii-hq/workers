//! `approval::set-mode` — set the session's permission mode. First
//! mutation materializes the settings record from the current
//! configuration defaults (lazy seeding).

use super::Deps;
use crate::error::ApprovalError;
use crate::settings;
use crate::types::{ApprovalSettings, SetModeRequest, SettingsResponse};

pub async fn handle(deps: &Deps, req: SetModeRequest) -> Result<SettingsResponse, ApprovalError> {
    let settings = settings::change(deps, &req.session_id, |base, now| ApprovalSettings {
        mode: req.mode,
        mode_set_at: now,
        ..base
    })
    .await?;
    Ok(SettingsResponse { settings })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::{approve_always, get_settings};
    use crate::testkit::{BootOpts, with_stack};
    use crate::types::{ApproveAlwaysRequest, GetSettingsRequest, PermissionMode};

    #[tokio::test(flavor = "multi_thread")]
    async fn sets_mode_and_stamps_mode_set_at() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let res = handle(
                &stack.deps,
                SetModeRequest {
                    session_id: "s_1".into(),
                    mode: PermissionMode::Auto,
                },
            )
            .await
            .unwrap();
            assert_eq!(res.settings.mode, PermissionMode::Auto);
            assert!(res.settings.mode_set_at > 0);
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn changes_at_the_same_time_keep_each_other() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            for round in 0..20 {
                let session_id = format!("s_{round}");
                let (mode, grant) = tokio::join!(
                    handle(
                        &stack.deps,
                        SetModeRequest {
                            session_id: session_id.clone(),
                            mode: PermissionMode::Full,
                        },
                    ),
                    approve_always::handle(
                        &stack.deps,
                        ApproveAlwaysRequest {
                            session_id: session_id.clone(),
                            namespace: None,
                            function_id: "shell::run".into(),
                        },
                    ),
                );
                mode.unwrap();
                grant.unwrap();
                let held = get_settings::handle(&stack.deps, GetSettingsRequest { session_id })
                    .await
                    .unwrap();
                assert_eq!(held.settings.mode, PermissionMode::Full);
                assert_eq!(held.settings.approved_always.len(), 1);
            }
        })
        .await;
    }
}
