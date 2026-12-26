//! `approval::let-through` — the functions that need no yes in one session:
//! what the person said once, as a list, before its first call. Unlike an
//! `approve-always` grant it lifts nothing the deployment decided: it
//! answers only the hold of a call that nothing else decided on.

use serde_json::Value;

use super::Deps;
use crate::config::WorkerConfig;
use crate::error::ApprovalError;
use crate::ladder::{self, Asker, CallView, Outcome};
use crate::permissions::split_namespace_pattern;
use crate::policy::{ContractCall, PolicyCall, PolicyClient};
use crate::settings;
use crate::types::{
    AlwaysAllowEntry, ApprovalSettings, GrantedBy, LetThroughRequest, LetThroughResponse,
};

const IDS_MAX: usize = 500;

pub async fn handle(
    deps: &Deps,
    req: LetThroughRequest,
) -> Result<LetThroughResponse, ApprovalError> {
    let refused = |message: String| Err(ApprovalError::InvalidPayload(message));
    if req.function_ids.len() > IDS_MAX {
        return refused(format!("function_ids holds at most {IDS_MAX} ids"));
    }
    let mut ids: Vec<(Option<&str>, &str)> = Vec::new();
    for listed in &req.function_ids {
        let (namespace, id) = split_namespace_pattern(listed);
        super::validate_namespace(namespace)?;
        if id.trim().is_empty() || listed.contains('*') {
            return refused(format!(
                "function_ids takes exact function ids, not `{listed}`"
            ));
        }
        if !ids.contains(&(namespace, id)) {
            ids.push((namespace, id));
        }
    }
    let cfg = deps.config().await;
    let settings =
        settings::materialize_and(deps.iii.as_ref(), &req.session_id, &cfg, |base, now| {
            let entry = |(namespace, id): &(Option<&str>, &str)| AlwaysAllowEntry {
                namespace: namespace.map(str::to_string),
                function_id: id.to_string(),
                granted_at: now,
                granted_by: GrantedBy::UserClick,
            };
            ApprovalSettings {
                let_through: ids.iter().map(entry).collect(),
                ..base
            }
        })
        .await?;
    let mut stopped = Vec::new();
    for listed in &req.function_ids {
        if !stopped.contains(listed) && !runs(&cfg, &settings, &req.session_id, listed).await {
            stopped.push(listed.clone());
        }
    }
    Ok(LetThroughResponse { settings, stopped })
}

/// Whether the ladder allows a call of `listed` whose arguments nobody knows
/// yet. A policy function is not asked: it judges each call when it comes.
async fn runs(
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    session_id: &str,
    listed: &str,
) -> bool {
    let (namespace, function_id) = split_namespace_pattern(listed);
    let call = CallView {
        session_id,
        function_id,
        namespace,
        implicit_namespace: None,
        arguments: &Value::Null,
    };
    ladder::decide(cfg, settings, &call, &NotNow, Asker::Probe).await == Outcome::Allow
}

/// The policy function, not asked.
struct NotNow;

impl PolicyClient for NotNow {
    fn ask(&self, _: &str, _: Value, _: u64) -> PolicyCall {
        Box::pin(async { Err("not asked".to_string()) })
    }

    fn request_format(&self, _: &str, _: Option<&str>, _: u64) -> ContractCall {
        Box::pin(async { Ok(None) })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::functions::{approve_always, clear_settings, gate, get_settings};
    use crate::testkit::{BootOpts, hook_input, with_stack};
    use crate::types::{
        ApproveAlwaysRequest, ClearSettingsRequest, GetSettingsRequest, HookInput, HookOutput,
    };

    fn list(ids: &[&str]) -> LetThroughRequest {
        LetThroughRequest {
            session_id: "s_1".into(),
            function_ids: ids.iter().map(|id| id.to_string()).collect(),
        }
    }

    fn call(session: &str, call_id: &str, function_id: &str) -> HookInput {
        serde_json::from_value(hook_input(session, call_id, function_id)).unwrap()
    }

    /// The person says it once, before the first call: no question for those,
    /// the usual one for the rest and for every other session.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_list_said_once_lets_those_calls_through_until_another_replaces_it() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let deps = &stack.deps;
            let decided = async |session: &str, call_id: &str, id: &str| {
                gate::handle(deps, call(session, call_id, id))
                    .await
                    .unwrap()
            };
            let answer = handle(deps, list(&["home::look", "home::show", "home::look"]))
                .await
                .unwrap();
            assert_eq!(answer.settings.let_through.len(), 2);
            assert!(answer.stopped.is_empty(), "{:?}", answer.stopped);
            assert_eq!(
                decided("s_1", "c_1", "home::look").await,
                HookOutput::Continue
            );
            assert_eq!(decided("s_1", "c_2", "home::apply").await, HookOutput::Hold);
            assert_eq!(decided("s_2", "c_3", "home::look").await, HookOutput::Hold);

            // The grants beside it are the person's own and stay.
            let grant = ApproveAlwaysRequest {
                session_id: "s_1".into(),
                namespace: None,
                function_id: "shell::exec".into(),
            };
            approve_always::handle(deps, grant).await.unwrap();
            let answer = handle(deps, list(&["home::show"])).await.unwrap();
            assert_eq!(answer.settings.approved_always.len(), 1);
            assert_eq!(decided("s_1", "c_4", "home::look").await, HookOutput::Hold);

            handle(deps, list(&[])).await.unwrap();
            let read = GetSettingsRequest {
                session_id: "s_1".into(),
            };
            let read = get_settings::handle(deps, read).await.unwrap();
            assert!(read.settings.let_through.is_empty());
            assert_eq!(decided("s_1", "c_5", "home::show").await, HookOutput::Hold);

            handle(deps, list(&["home::look"])).await.unwrap();
            let clear = ClearSettingsRequest {
                session_id: "s_1".into(),
            };
            clear_settings::handle(deps, clear).await.unwrap();
            assert_eq!(decided("s_1", "c_6", "home::look").await, HookOutput::Hold);
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_exact_ids_and_not_too_many() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let many: Vec<String> = (0..=IDS_MAX).map(|n| format!("a::f{n}")).collect();
            let many: Vec<&str> = many.iter().map(String::as_str).collect();
            for ids in [
                &["*"][..],
                &["home::*"],
                &["laptop/*"],
                &[""],
                &[" "],
                &many,
            ] {
                let refused = handle(&stack.deps, list(ids)).await.unwrap_err();
                assert!(matches!(refused, ApprovalError::InvalidPayload(_)));
            }
            assert!(handle(&stack.deps, list(&many[1..])).await.is_ok());
        })
        .await;
    }

    #[tokio::test]
    async fn what_still_stops_is_named() {
        let entry = |id: &str| AlwaysAllowEntry {
            namespace: None,
            function_id: id.into(),
            granted_at: 0,
            granted_by: GrantedBy::UserClick,
        };
        let ids = [
            "home::look",
            "cron::runs::list",
            "slack::chat::post",
            "approval::resolve",
        ];
        let settings = ApprovalSettings {
            let_through: ids.iter().map(|id| entry(id)).collect(),
            ..Default::default()
        };
        let mut cfg = WorkerConfig {
            never: vec!["slack::*".into()],
            rules: vec![json!({ "function": "cron::*", "action": "deny" })],
            ..WorkerConfig::default()
        };
        let mut stopped = Vec::new();
        for id in ids {
            if !runs(&cfg, &settings, "s_1", id).await {
                stopped.push(id);
            }
        }
        assert_eq!(stopped, ids[1..]);
        // A policy function decides each call itself, so it may still ask.
        cfg.policy = Some(crate::config::PolicyConfig {
            function_id: "p::check".into(),
            timeout_ms: 1_000,
        });
        assert!(!runs(&cfg, &settings, "s_1", "home::look").await);
    }
}
