//! The stored default identity. A `default` entry in the directory's
//! system-prompt store (`<skills_folder>/system-prompts/default.md`, served
//! by `directory::system-prompts::get`) overrides the embedded identity
//! prompt for every NEW prompt composition; editing or deleting that file
//! hot-applies on the next send. Any store failure — directory not
//! installed, not running, entry absent, empty body — falls back to the
//! embedded prompt: the override can never block a send.
//!
//! The lookup must also stay ERROR-SPAN-CLEAN on the fallback paths: this
//! resolution runs on every send, so an expected miss must never stamp an
//! error span into the turn's trace (the integration floor rejects turns
//! with error spans, and production traces would carry one per send).
//! Hence the ladder below: presence, OK-shaped existence check, and only then
//! the direct get. Presence comes from the harness's own copy of the registry:
//! every send waits for this, and on a busy engine the list takes a second.

use iii_sdk::IIIClient;
use iii_sdk::protocol::CallRequest;
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::discovery::FunctionsSnapshot;
use crate::trace_tags::run_hidden;

/// The reserved store entry name that overrides the embedded default.
pub const STORED_DEFAULT_PROMPT_NAME: &str = "default";
const GET_ID: &str = "directory::system-prompts::get";
const LIST_ID: &str = "directory::system-prompts::list";
const FUNCTIONS_LIST_ID: &str = "engine::functions::list";
const HIDDEN_FAMILY: &str = "harness prompt";
const TIMEOUT_MS: u64 = 5_000;

/// The resolved default identity plus WHERE it came from — the source is
/// carried from the lookup itself so callers never have to infer it by
/// comparing bodies (a stored entry whose body happens to equal the
/// embedded prompt is still a stored entry).
pub struct EffectiveDefault {
    pub identity: String,
    /// The identity is the stored `system-prompts/default` entry, not the
    /// embedded prompt.
    pub stored: bool,
}

/// The effective default identity: the stored `default` prompt body when
/// present and non-empty, else the embedded [`super::DEFAULT`].
pub async fn effective_default(deps: &Deps) -> EffectiveDefault {
    let registry = deps.functions().await;
    choose_identity(stored_default_body(&deps.iii, &registry).await)
}

/// The stored `default` body, resolved through a span-clean ladder:
///
/// 1. Presence — a direct get of an absent directory worker would
///    `function_not_found` and error-stamp every send of a directory-less
///    deployment. The registry snapshot that lists it is enough. One that does
///    not may be behind a worker that has just started, so
///    `engine::functions::list` has the last word; it is fail-open and answers
///    OK (possibly empty).
/// 2. Existence — `directory::system-prompts::list` answers OK whether or
///    not a `default` entry exists; the get's miss is a handler ERROR and
///    would error-stamp every send of every no-override deployment.
/// 3. Only then fetch the body.
async fn stored_default_body(iii: &IIIClient, registry: &FunctionsSnapshot) -> Option<String> {
    let present = is_listed(registry)
        || call(iii, FUNCTIONS_LIST_ID, json!({ "prefix": GET_ID }))
            .await?
            .get("functions")
            .and_then(Value::as_array)
            .is_some_and(|functions| !functions.is_empty());
    if !present {
        return None;
    }
    let prompts = call(iii, LIST_ID, json!({})).await?;
    let has_default = prompts
        .get("prompts")
        .and_then(Value::as_array)
        .is_some_and(|prompts| {
            prompts
                .iter()
                .any(|p| p.get("name").and_then(Value::as_str) == Some(STORED_DEFAULT_PROMPT_NAME))
        });
    if !has_default {
        return None;
    }
    call(iii, GET_ID, json!({ "name": STORED_DEFAULT_PROMPT_NAME }))
        .await?
        .get("body")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Whether the snapshot knows the directory's stored prompts, internal
/// functions included.
fn is_listed(registry: &FunctionsSnapshot) -> bool {
    registry.internal_ids.contains(GET_ID)
        || registry.functions.iter().any(|f| f.function_id == GET_ID)
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Option<Value> {
    run_hidden(
        HIDDEN_FAMILY,
        iii.call(CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(TIMEOUT_MS),
        }),
    )
    .await
    .ok()
}

/// Pure selection: a non-blank stored body wins; anything else is embedded.
pub fn choose_identity(stored_body: Option<String>) -> EffectiveDefault {
    match stored_body {
        Some(body) if !body.trim().is_empty() => EffectiveDefault {
            identity: body,
            stored: true,
        },
        _ => EffectiveDefault {
            identity: super::DEFAULT.to_string(),
            stored: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: every send asking the engine for its function list, only to see
    // whether the directory is there.
    #[test]
    fn the_registry_snapshot_says_that_the_directory_is_there() {
        let mut registry = crate::discovery::snapshot_of(Vec::new());
        assert!(!is_listed(&registry));
        registry.internal_ids = [GET_ID.to_string()].into();
        assert!(is_listed(&registry));

        let public = crate::clients::FunctionDescriptor {
            function_id: GET_ID.into(),
            namespace: "default".into(),
            description: None,
            parameters: None,
        };
        assert!(is_listed(&crate::discovery::snapshot_of(vec![public])));
    }

    #[test]
    fn non_blank_stored_body_overrides_the_embedded_default() {
        let chosen = choose_identity(Some("You are CUSTOM.".into()));
        assert_eq!(chosen.identity, "You are CUSTOM.");
        assert!(chosen.stored);
    }

    /// The source flag comes from the lookup, never from comparing bodies:
    /// a stored entry that duplicates the embedded text is still stored.
    #[test]
    fn stored_body_equal_to_the_embedded_prompt_still_reports_stored() {
        let chosen = choose_identity(Some(crate::prompt::DEFAULT.to_string()));
        assert_eq!(chosen.identity, crate::prompt::DEFAULT);
        assert!(chosen.stored);
    }

    #[test]
    fn absent_or_blank_stored_body_falls_back_to_embedded() {
        for stored in [None, Some(String::new()), Some(" \n\t ".into())] {
            let chosen = choose_identity(stored);
            assert_eq!(chosen.identity, crate::prompt::DEFAULT);
            assert!(!chosen.stored);
        }
    }
}
