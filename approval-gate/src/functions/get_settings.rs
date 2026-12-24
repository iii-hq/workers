//! `approval::get-settings` — read the session's **effective** settings.
//! Never writes (lazy seeding happens on mutation, not on read).

use super::Deps;
use crate::deciders;
use crate::error::ApprovalError;
use crate::settings;
use crate::types::{GetSettingsRequest, GetSettingsResponse, validate_id};

pub async fn handle(
    deps: &Deps,
    req: GetSettingsRequest,
) -> Result<GetSettingsResponse, ApprovalError> {
    validate_id("session_id", &req.session_id)?;
    let cfg = deps.config().await;
    let stored = settings::read_strict(deps.iii.as_ref(), &req.session_id).await?;
    let (settings, source) = settings::effective(stored, &cfg);
    // A caller the engine has not named yet is told nothing: its next call
    // has a name.
    let caller = deciders::caller_name();
    let not_a_decider = caller.and_then(|name| deciders::admits(&cfg.deciders, Some(&name)).err());
    Ok(GetSettingsResponse {
        settings,
        source,
        not_a_decider,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::set_mode;
    use crate::settings::SETTINGS_SCOPE;
    use crate::testkit::{BootOpts, state_get, with_stack};
    use crate::types::{PermissionMode, SetModeRequest, SettingsSource};

    #[tokio::test(flavor = "multi_thread")]
    async fn reports_source_defaults_then_stored_and_never_writes_on_read() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let req = GetSettingsRequest {
                session_id: "s_1".into(),
            };

            let before = handle(&stack.deps, req.clone()).await.unwrap();
            assert_eq!(before.source, SettingsSource::Defaults);
            assert_eq!(before.settings.mode, PermissionMode::Manual);
            assert!(state_get(&stack.iii, SETTINGS_SCOPE, "s_1").await.is_null());

            set_mode::handle(
                &stack.deps,
                SetModeRequest {
                    session_id: "s_1".into(),
                    mode: PermissionMode::Full,
                },
            )
            .await
            .unwrap();

            let after = handle(&stack.deps, req).await.unwrap();
            assert_eq!(after.source, SettingsSource::Stored);
            assert_eq!(after.settings.mode, PermissionMode::Full);
        })
        .await;
    }
    /// A caller learns before it tries whether it may change the settings.
    #[tokio::test(flavor = "multi_thread")]
    async fn tells_a_caller_that_may_not_decide_why() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let read = serde_json::json!({ "session_id": "s_1" });
            let other = iii_sdk::register_worker(&stack.url, crate::testkit::named("some-worker"));
            // A first call, so the engine knows the connection's name.
            crate::testkit::call(&other, "approval::list-pending", serde_json::json!({}))
                .await
                .unwrap();
            let answer = crate::testkit::call(&other, "approval::get-settings", read.clone())
                .await
                .unwrap();
            let why = answer["not_a_decider"].as_str().unwrap();
            assert!(
                why.contains("`some-worker` is not in the gate's `deciders`"),
                "{why}"
            );
            assert_eq!(answer["settings"]["mode"], "manual");
            other.shutdown();

            // The test client is in the stack's `deciders`.
            let answer = crate::testkit::call(&stack.iii, "approval::get-settings", read)
                .await
                .unwrap();
            assert!(answer.get("not_a_decider").is_none(), "{answer}");
        })
        .await;
    }
}
