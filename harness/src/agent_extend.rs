//! `harness::agent::extend`: a session that runs as an agent profile adds
//! another directory profile's resolved prompt to its own frozen system
//! prompt, mid-session and durably.
//!
//! The turn loop answers the call with the turn record in hand, next to
//! `harness::ask`, so only the turn's own session is ever extended; the
//! registered handler only answers direct calls, always with an error. The
//! profile is resolved by `agents::resolve_extension` (the session-start
//! code, under the session's own policy). This module holds the request and
//! response shapes, the decision and the change to the record's options; the
//! turn loop does the I/O.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agents::ResolvedAgent;
use crate::call::ResultData;
use crate::error::HarnessError;
use crate::types::content::ContentBlock;
use crate::types::turn::TurnOptions;

pub const EXTEND_ID: &str = "harness::agent::extend";

pub const TOOL_DESC: &str = "Add another agent profile's prompt to this session's system prompt for the rest of the session: the profile's text, with the function contracts it preloads, is in your system prompt from your next reply. Only for a session that runs as an agent profile; at most 4 profiles per session, and a profile already added changes nothing. Call it only when your instructions name the profile to add.";

/// Profiles one session may add.
pub const MAX_EXTENSIONS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExtendRequest {
    /// The directory agent profile id whose prompt joins this session's.
    pub profile: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExtendResponse {
    /// false only when the session had already added this profile: nothing
    /// changed.
    pub extended: bool,
    pub profile: String,
    /// How many function contracts the added text rendered.
    pub functions: usize,
    /// The profile's function ids named in the text as not available in this
    /// session (unknown to the engine, or denied by the session's policy).
    pub unavailable: Vec<String>,
    /// The profile's function ids whose contracts could not be read (the
    /// lookup failed, which says nothing about the functions): fetch one with
    /// `engine::functions::info` before its first call.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contracts_unread: Vec<String>,
    pub note: String,
}

/// Why a direct call fails: only the turn loop knows whose prompt it is.
pub const DIRECT_CALL_MESSAGE: &str = "harness::agent::extend only works inside an agent turn, for \
     the session the turn runs in: call it from a model turn, not directly";

/// The registered handler, reached only by a direct call.
pub async fn direct_handle(_req: ExtendRequest) -> Result<ExtendResponse, HarnessError> {
    Err(HarnessError::InvalidRequest(DIRECT_CALL_MESSAGE.into()))
}

/// What the turn loop does with one call before any directory read.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    /// An error result the model reads; the turn goes on.
    Refuse(String),
    /// The session already took this profile: answer, change nothing.
    Answer(ExtendResponse),
    /// Resolve this profile, then [`apply`] it.
    Resolve(String),
}

/// Decide one call against the session's options as they stand.
pub fn decide(options: &TurnOptions, args: &Value) -> Decision {
    let request: ExtendRequest = match serde_json::from_value(args.clone()) {
        Ok(request) => request,
        Err(error) => return Decision::Refuse(format!("invalid arguments: {error}")),
    };
    let Some(agent) = options.agent.as_ref() else {
        return Decision::Refuse(
            "harness::agent::extend works only in a session that runs as an agent profile; \
             this one runs as none"
                .into(),
        );
    };
    let profile = request.profile.trim();
    if profile.is_empty() {
        return Decision::Refuse("`profile` must name a directory agent profile id".into());
    }
    if profile == agent.id {
        return Decision::Refuse(format!(
            "`{profile}` is this session's own profile: its text is already the system prompt"
        ));
    }
    if options.agent_extensions.iter().any(|id| id == profile) {
        return Decision::Answer(ExtendResponse {
            extended: false,
            profile: profile.to_string(),
            functions: 0,
            unavailable: Vec::new(),
            contracts_unread: Vec::new(),
            note: format!("The `{profile}` profile's text is already in your system prompt."),
        });
    }
    if options.agent_extensions.len() >= MAX_EXTENSIONS {
        return Decision::Refuse(format!(
            "this session already added {MAX_EXTENSIONS} profiles ({}), the most one session may add",
            options.agent_extensions.join(", ")
        ));
    }
    Decision::Resolve(profile.to_string())
}

/// Add a resolved profile to the frozen identity: its text after a blank
/// line, its contract digests into `preloaded_contracts` (so the stale
/// notice and `contract_in_context` cover them), its id onto
/// `agent_extensions`. Also how a spawned child that inherits the profile
/// takes its parent's extensions.
pub fn apply(options: &mut TurnOptions, extension: &ResolvedAgent) -> ExtendResponse {
    // A profile that renders no text leaves the prompt, and its cache prefix,
    // alone; its id is still recorded so a repeat answers `extended: false`.
    if !extension.prompt.trim().is_empty() {
        let prompt = options.system_prompt.as_deref().unwrap_or_default();
        options.system_prompt = Some(crate::agents::append_block(prompt, &extension.prompt));
    }
    options
        .preloaded_contracts
        .get_or_insert_with(Default::default)
        .extend(extension.contract_digests.clone());
    let profile = extension.identity.id.clone();
    options.agent_extensions.push(profile.clone());
    let digests = &extension.contract_digests;
    ExtendResponse {
        extended: true,
        note: format!(
            "The `{profile}` profile's text is in your system prompt from your next reply."
        ),
        profile,
        functions: digests.values().filter(|digest| digest.is_some()).count(),
        unavailable: extension
            .functions
            .iter()
            .filter(|id| {
                digests.get(*id).is_some_and(Option::is_none)
                    && !extension.contracts_unread.contains(id)
            })
            .cloned()
            .collect(),
        contracts_unread: extension.contracts_unread.clone(),
    }
}

/// The function result the model reads.
pub fn result(response: &ExtendResponse) -> ResultData {
    let details = serde_json::to_value(response).unwrap_or(Value::Null);
    ResultData {
        content: vec![ContentBlock::text(details.to_string())],
        is_error: false,
        details,
    }
}

/// The error result of a refused call; the turn goes on.
pub fn refused(reason: &str) -> ResultData {
    ResultData {
        content: vec![ContentBlock::text(reason)],
        is_error: true,
        details: Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::turn::AgentIdentity;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn as_profile(id: &str) -> TurnOptions {
        let mut options = crate::types::turn::tests::record().options;
        options.agent = Some(AgentIdentity {
            id: id.into(),
            name: None,
            icon: None,
            color: None,
            functions_policy: None,
        });
        options.system_prompt = Some("Core.\n".into());
        options
    }

    fn extension(id: &str, digests: &[(&str, Option<&str>)]) -> ResolvedAgent {
        ResolvedAgent {
            iiis_words: false,
            identity: AgentIdentity {
                id: id.into(),
                name: None,
                icon: None,
                color: None,
                functions_policy: None,
            },
            prompt: "# Run protocol\n\n<preloaded_functions>…</preloaded_functions>".into(),
            skills: Vec::new(),
            skills_index: true,
            functions: digests.iter().map(|(id, _)| id.to_string()).collect(),
            model: None,
            reasoning_effort: None,
            name: id.into(),
            icon: None,
            color: None,
            contract_digests: digests
                .iter()
                .map(|(id, digest)| (id.to_string(), digest.map(str::to_string)))
                .collect(),
            contracts_unread: Vec::new(),
        }
    }

    fn refusal(decision: Decision) -> String {
        match decision {
            Decision::Refuse(reason) => reason,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_session_without_a_profile_is_refused() {
        let options = crate::types::turn::tests::record().options;
        let reason = refusal(decide(&options, &json!({ "profile": "workflow-run" })));
        assert!(reason.contains("runs as an agent profile"), "{reason}");
    }

    #[test]
    fn the_own_profile_an_empty_id_and_bad_arguments_are_refused() {
        let options = as_profile("workflow");
        let own = refusal(decide(&options, &json!({ "profile": " workflow " })));
        assert!(own.contains("this session's own profile"), "{own}");
        let empty = refusal(decide(&options, &json!({ "profile": "  " })));
        assert!(empty.contains("must name"), "{empty}");
        let bad = refusal(decide(&options, &json!({ "name": "workflow-run" })));
        assert!(bad.starts_with("invalid arguments:"), "{bad}");
        assert_eq!(
            decide(&options, &json!({ "profile": " workflow-run " })),
            Decision::Resolve("workflow-run".into())
        );
    }

    #[test]
    fn a_profile_already_added_changes_nothing() {
        let mut options = as_profile("workflow");
        options.agent_extensions = vec!["workflow-run".into()];
        match decide(&options, &json!({ "profile": "workflow-run" })) {
            Decision::Answer(response) => {
                assert!(!response.extended);
                assert_eq!(response.profile, "workflow-run");
                assert_eq!(
                    response.note,
                    "The `workflow-run` profile's text is already in your system prompt."
                );
            }
            other => panic!("expected an answer, got {other:?}"),
        }
    }

    /// Four profiles is the cap; one already added still answers past it.
    #[test]
    fn a_fifth_profile_is_refused() {
        let mut options = as_profile("workflow");
        options.agent_extensions = (1..=MAX_EXTENSIONS).map(|i| format!("p{i}")).collect();
        let reason = refusal(decide(&options, &json!({ "profile": "p5" })));
        assert!(reason.contains("already added 4 profiles"), "{reason}");
        assert!(matches!(
            decide(&options, &json!({ "profile": "p2" })),
            Decision::Answer(_)
        ));
        options.agent_extensions.pop();
        assert!(matches!(
            decide(&options, &json!({ "profile": "p5" })),
            Decision::Resolve(_)
        ));
    }

    #[test]
    fn apply_appends_after_a_blank_line_and_merges_the_digests() {
        let mut options = as_profile("workflow");
        options.preloaded_contracts = Some(BTreeMap::from([(
            "shell::exec".to_string(),
            Some("sha256:a".to_string()),
        )]));
        let response = apply(
            &mut options,
            &extension(
                "workflow-run",
                &[("workflow::start", Some("sha256:b")), ("gone::fn", None)],
            ),
        );
        assert_eq!(
            options.system_prompt.as_deref(),
            Some("Core.\n\n# Run protocol\n\n<preloaded_functions>…</preloaded_functions>")
        );
        assert_eq!(
            options.preloaded_contracts,
            Some(BTreeMap::from([
                ("gone::fn".to_string(), None),
                ("shell::exec".to_string(), Some("sha256:a".to_string())),
                ("workflow::start".to_string(), Some("sha256:b".to_string())),
            ]))
        );
        assert_eq!(options.agent_extensions, ["workflow-run"]);
        assert_eq!(
            response,
            ExtendResponse {
                extended: true,
                profile: "workflow-run".into(),
                functions: 1,
                unavailable: vec!["gone::fn".into()],
                contracts_unread: Vec::new(),
                note: "The `workflow-run` profile's text is in your system prompt from your next reply."
                    .into(),
            }
        );
        // The added contracts count as in context for argument diagnosis.
        let mut record = crate::types::turn::tests::record();
        record.options = options;
        let implicit = crate::clients::engine::resolve_namespace("workflow::start", None);
        assert!(crate::reconcile::contract_in_context(
            &record,
            &implicit,
            "workflow::start"
        ));
    }

    /// A failed contract lookup says nothing about the function: it is
    /// reported apart, never as unavailable, and its digest stays unread.
    #[test]
    fn a_contract_whose_lookup_failed_is_not_reported_unavailable() {
        let mut options = as_profile("workflow");
        let mut run = extension("workflow-run", &[("gone::fn", None), ("slow::fn", None)]);
        run.contracts_unread = vec!["slow::fn".into()];
        let response = apply(&mut options, &run);
        assert_eq!(response.unavailable, ["gone::fn"]);
        assert_eq!(response.contracts_unread, ["slow::fn"]);
        assert_eq!(options.preloaded_contracts.unwrap()["slow::fn"], None);
        let details = result(&response).details;
        assert_eq!(details["contracts_unread"], json!(["slow::fn"]));
    }

    #[test]
    fn a_profile_with_no_text_leaves_the_prompt_alone() {
        let mut options = as_profile("workflow");
        let mut empty = extension("empty", &[]);
        empty.prompt = " \n".into();
        assert!(apply(&mut options, &empty).extended);
        assert_eq!(options.system_prompt.as_deref(), Some("Core.\n"));
        assert_eq!(options.agent_extensions, ["empty"]);
        assert!(matches!(
            decide(&options, &json!({ "profile": "empty" })),
            Decision::Answer(_)
        ));
    }

    #[tokio::test]
    async fn a_direct_call_is_refused() {
        let err = direct_handle(ExtendRequest {
            profile: "workflow-run".into(),
        })
        .await
        .unwrap_err();
        assert_eq!(err.code(), "harness/invalid_request");
        assert!(
            err.to_string().contains("only works inside an agent turn"),
            "{err}"
        );
    }
}
