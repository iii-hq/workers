//! `harness::activities::start`: new root work sent from iii cloud
//! (ARCHITECTURE §3.1, §7.11). The control plane has opened the order,
//! checked it against `start_input` and run admission; this turns it into a
//! `harness::send` without a `session_id`.
//!
//! The session is the person's: it is created in the project with the
//! machine's default model, under no parent activity, and the order id is the
//! send's idempotency key, so a repeat returns the same session. The project's
//! folders pick where the session works and go no further: not into the
//! record, its attributes or its events.

use iii_activity::{StartRequest, StartResponse, validate_start_input};
use serde_json::{Value, json};

use super::context::KIND;
use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::functions::send::{MessageInput, SendOptions, SendRequest, SessionInit};
use crate::types::model::ThinkingLevel;

/// What iii cloud may send for an `agent.session`: a message and, optionally,
/// a title. Nothing else (no attachments, model or harness).
pub fn start_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "message": { "type": "string", "minLength": 1 },
            "title": { "type": "string", "maxLength": 200 },
        },
        "required": ["message"],
        "additionalProperties": false,
    })
}

/// A refusal the control plane reads as `invalid_input`, with the reason.
fn invalid(reason: impl std::fmt::Display) -> iii_sdk::Error {
    iii_sdk::Error::Handler(format!("invalid_input: {reason}"))
}

/// The send an order stands for. Pure: everything it needs is in the request
/// and the machine's configuration.
fn send_of(request: &StartRequest, cfg: &WorkerConfig) -> Result<SendRequest, iii_sdk::Error> {
    if request.kind != KIND {
        return Err(invalid(format!(
            "this provider cannot start `{}`",
            request.kind
        )));
    }
    validate_start_input(&start_input(), &request.input).map_err(invalid)?;
    let message = request.input["message"].as_str().unwrap_or_default();
    if message.trim().is_empty() {
        return Err(invalid("`message` is empty"));
    }
    let Some(default) = cfg.default_model.as_ref() else {
        return Err(invalid(
            "this machine has no default model: pick one in the chat settings, then send the order again",
        ));
    };
    // The catalogue key is `<provider>::<model>`; a bare id leaves the
    // provider to the router.
    let (provider, model) = match default.model.split_once("::") {
        Some((provider, model)) => (Some(provider.to_owned()), model.to_owned()),
        None => (None, default.model.clone()),
    };
    let thinking_level = default
        .thinking_level
        .as_deref()
        .and_then(|level| serde_json::from_value::<ThinkingLevel>(json!(level)).ok());
    let mut metadata = serde_json::Map::new();
    metadata.insert(
        crate::projects::METADATA_KEY.into(),
        Value::String(request.project.id.clone()),
    );
    // The project's first folder is where the session works.
    let fs_scope = request
        .project
        .folders
        .first()
        .map(|folder| crate::types::turn::fs_scope_metadata(folder));
    Ok(SendRequest {
        session_id: None,
        message: MessageInput::Text(message.to_owned()),
        model: Some(model),
        provider,
        idempotency_key: Some(format!("cp-start:{}", request.order_id)),
        session: Some(SessionInit {
            title: request.input["title"]
                .as_str()
                .filter(|title| !title.trim().is_empty())
                .map(str::to_owned),
            metadata: Some(Value::Object(metadata)),
            kind: None,
        }),
        options: Some(SendOptions {
            thinking_level,
            metadata: fs_scope,
            ..SendOptions::default()
        }),
        harness: None,
    })
}

pub async fn start(deps: &Deps, request: StartRequest) -> Result<StartResponse, iii_sdk::Error> {
    let cfg = deps.cfg().await;
    let send = send_of(&request, &cfg)?;
    // The caller is the control plane: whatever it carries is not this
    // session's parent. An order starts a root session.
    let sent = iii_activity::with_context(
        &iii_activity::ExecutionContext::default(),
        crate::functions::send::handle(deps, send),
    )
    .await?;
    Ok(StartResponse {
        external_id: sent.session_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DefaultModel;
    use iii_activity::{Authority, StartProject};

    fn order(input: Value, folders: &[&str]) -> StartRequest {
        StartRequest {
            kind: KIND.into(),
            project: StartProject {
                id: "prj_1".into(),
                folders: folders.iter().map(|f| (*f).to_owned()).collect(),
            },
            input,
            order_id: "ord_9".into(),
            by: Authority::local_user(),
        }
    }

    fn cfg(model: Option<&str>) -> WorkerConfig {
        WorkerConfig {
            default_model: model.map(|model| DefaultModel {
                model: model.into(),
                thinking_level: Some("low".into()),
            }),
            ..WorkerConfig::default()
        }
    }

    fn reason(error: iii_sdk::Error) -> String {
        match error {
            iii_sdk::Error::Handler(text) => text,
            other => other.to_string(),
        }
    }

    #[test]
    fn an_order_is_a_new_session_in_the_project_folder_on_the_default_model() {
        let send = send_of(
            &order(
                json!({ "message": "Fix the build", "title": "Build" }),
                &["/w/app", "/w/lib"],
            ),
            &cfg(Some("anthropic::claude-haiku-5-5")),
        )
        .unwrap();
        assert_eq!(send.session_id, None);
        assert!(matches!(&send.message, MessageInput::Text(text) if text == "Fix the build"));
        assert_eq!(send.model.as_deref(), Some("claude-haiku-5-5"));
        assert_eq!(send.provider.as_deref(), Some("anthropic"));
        assert_eq!(send.idempotency_key.as_deref(), Some("cp-start:ord_9"));
        assert!(send.harness.is_none());
        let session = send.session.unwrap();
        assert_eq!(session.title.as_deref(), Some("Build"));
        assert_eq!(session.metadata.unwrap()["project_id"], "prj_1");
        let options = send.options.unwrap();
        assert_eq!(options.metadata.unwrap()["fs_scope"]["root"], "/w/app");
        assert_eq!(options.thinking_level, Some(ThinkingLevel::Low));
    }

    #[test]
    fn a_repeat_of_an_order_has_the_same_idempotency_key() {
        let a = send_of(&order(json!({ "message": "x" }), &[]), &cfg(Some("m"))).unwrap();
        let b = send_of(&order(json!({ "message": "x" }), &[]), &cfg(Some("m"))).unwrap();
        assert_eq!(a.idempotency_key, b.idempotency_key);
        assert_eq!(a.provider, None);
        assert!(a.options.unwrap().metadata.is_none());
    }

    #[test]
    fn no_default_model_is_refused_with_the_reason() {
        let said = reason(send_of(&order(json!({ "message": "x" }), &[]), &cfg(None)).unwrap_err());
        assert!(
            said.starts_with("invalid_input: this machine has no default model"),
            "{said}"
        );
    }

    #[test]
    fn input_outside_start_input_is_refused() {
        let cfg = cfg(Some("a::b"));
        for input in [
            json!({ "message": "x", "model": "a::b" }),
            json!({ "message": "x", "harness": "claude-code" }),
            json!({ "message": "x", "attachments": [] }),
            json!({ "title": "no message" }),
            json!({ "message": "   " }),
            json!({ "message": 3 }),
        ] {
            let said = reason(send_of(&order(input.clone(), &[]), &cfg).unwrap_err());
            assert!(said.starts_with("invalid_input: "), "{input}: {said}");
        }
        let mut other = order(json!({ "message": "x" }), &[]);
        other.kind = "shell.job".into();
        assert!(reason(send_of(&other, &cfg).unwrap_err()).starts_with("invalid_input: "));
    }

    #[test]
    fn the_kind_declares_its_start_input() {
        let kind = super::super::record::kind_manifest();
        assert_eq!(kind.start_input, Some(start_input()));
        assert_eq!(start_input()["additionalProperties"], false);
    }
}
