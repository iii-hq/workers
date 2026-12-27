//! `harness::activities::start`: new root work sent from iii cloud
//! (ARCHITECTURE §3.1, §7.11). The control plane has opened the order,
//! checked it against `start_input` and run admission; this turns it into a
//! `harness::send` without a `session_id`.
//!
//! The session is the person's: it is created in the project with the
//! machine's default model and the machine's default agent (the functions a
//! conversation opened on the machine gets, under its approvals and limits),
//! under no parent activity, and the order id is the send's idempotency key,
//! so a repeat returns the same session. The project's folders pick where the
//! session works and go no further: not into the record, its attributes or its
//! events.

use std::collections::BTreeSet;

use iii_activity::{Origin, StartRequest, StartResponse, validate_start_input};
use iii_sdk::CallRequest;
use serde_json::{Value, json};

use super::context::KIND;
use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::functions::send::{MessageInput, SendOptions, SendRequest, SessionInit};
use crate::types::model::ThinkingLevel;
use crate::types::turn::{ExposeMode, FunctionPolicy};

/// Never in the default agent's reach, as in a conversation opened in the
/// Console (its structural floor, `FALLBACK_FUNCTION_POLICY`): answering its
/// own approvals, registering configuration, the Console's workspace control.
const FLOOR: [&str; 4] = [
    "approval::*",
    "configuration::register",
    "configuration::ensure",
    "shell::workspace::*",
];

/// The machine's default agent: every function but the floor and those the
/// approval gate's rules deny, as the Console derives a conversation's
/// policy. Every call still passes the gate, so the machine's approvals ask.
fn default_agent_functions(rules: &[Value]) -> FunctionPolicy {
    let mut deny: BTreeSet<String> = FLOOR.iter().map(|id| (*id).to_owned()).collect();
    for rule in rules {
        let denied = match rule {
            Value::String(text) => text.strip_prefix('!'),
            Value::Object(rule) if rule.get("action").and_then(Value::as_str) == Some("deny") => {
                rule.get("function").and_then(Value::as_str)
            }
            _ => None,
        };
        deny.extend(denied.map(str::to_owned));
    }
    FunctionPolicy {
        allow: vec!["*".into()],
        deny: deny.into_iter().collect(),
        expose: ExposeMode::AgentCall,
        ..FunctionPolicy::default()
    }
}

/// The approval gate's rules on this machine; none when no gate runs.
async fn gate_rules(deps: &Deps) -> Vec<Value> {
    let id = deps
        .iii
        .call(CallRequest {
            function_id: "approval-gate::configuration-id".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .ok()
        .and_then(|answer| answer["id"].as_str().map(str::to_owned));
    let Some(id) = id else {
        return Vec::new();
    };
    crate::configuration::read_value(&deps.iii, &id)
        .await
        .ok()
        .flatten()
        .and_then(|value| value.get("rules").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

/// What a `start` may carry for an `agent.session`: a message and,
/// optionally, a title and (from the person on this machine only) the agent
/// profile that answers. Nothing else (no attachments, model or harness).
pub fn start_input() -> Value {
    json!({
        "type": "object",
        "properties": {
            "message": { "type": "string", "minLength": 1 },
            "title": { "type": "string", "maxLength": 200 },
            "agent": { "type": "string", "minLength": 1, "maxLength": 200 },
        },
        "required": ["message"],
        "additionalProperties": false,
    })
}

/// A refusal the control plane reads as `invalid_input`, with the reason.
fn invalid(reason: impl std::fmt::Display) -> iii_sdk::Error {
    iii_sdk::Error::Handler(format!("invalid_input: {reason}"))
}

/// A refusal the control plane reads as `no_default_model`: nothing in the
/// order is wrong, the machine has no model to run it on.
fn no_default_model() -> iii_sdk::Error {
    iii_sdk::Error::Handler(
        "no_default_model: this machine has no default model: pick one in the chat settings, \
         then send the order again"
            .into(),
    )
}

/// The send an order stands for. Pure: everything it needs is in the request,
/// the machine's configuration and the default agent's functions.
fn send_of(
    request: &StartRequest,
    cfg: &WorkerConfig,
    functions: FunctionPolicy,
) -> Result<SendRequest, iii_sdk::Error> {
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
    // Choosing the agent is the person's, on this machine; work sent from iii
    // cloud starts with the machine's default agent.
    let agent = match request.input.get("agent").and_then(Value::as_str) {
        None => None,
        Some(_) if request.by.origin != Origin::Local => return Err(invalid("agent")),
        Some(id) if id.trim().is_empty() => return Err(invalid("`agent` is empty")),
        Some(id) => Some(id.to_owned()),
    };
    let session_id = match request.external_id.as_deref() {
        Some(id) if id.trim().is_empty() => return Err(invalid("`external_id` is empty")),
        other => other.map(str::to_owned),
    };
    let Some(default) = cfg.default_model.as_ref() else {
        return Err(no_default_model());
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
    // Without a project (a conversation about the whole machine) the session
    // has no project and no folder of its own.
    if let Some(project) = &request.project {
        metadata.insert(
            crate::projects::METADATA_KEY.into(),
            Value::String(project.id.clone()),
        );
    }
    // The project's first folder is where the session works.
    let fs_scope = request
        .project
        .as_ref()
        .and_then(|project| project.folders.first())
        .map(|folder| crate::types::turn::fs_scope_metadata(folder));
    Ok(SendRequest {
        session_id,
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
            agent,
            functions: Some(functions),
            metadata: fs_scope,
            ..SendOptions::default()
        }),
        harness: None,
    })
}

/// The context an order's session is created under: no parent, only the
/// origin the control plane put in the baggage.
fn root_context(current: &iii_activity::ExecutionContext) -> iii_activity::ExecutionContext {
    iii_activity::ExecutionContext {
        started_from: current.started_from.clone(),
        started_from_ref: current.started_from_ref.clone(),
        ..Default::default()
    }
}

pub async fn start(deps: &Deps, request: StartRequest) -> Result<StartResponse, iii_sdk::Error> {
    let cfg = deps.cfg().await;
    let functions = default_agent_functions(&gate_rules(deps).await);
    let send = send_of(&request, &cfg, functions)?;
    // The caller is the control plane: whatever it carries is not this
    // session's parent. An order starts a root session, and the control plane
    // says where the work came from (`console`, `chat`, `cloud`).
    let root = root_context(&iii_activity::ExecutionContext::current());
    // Boxed: a send's future is deep, and the context keeps it twice.
    let by_person = crate::functions::send::relayed_from_the_person(&request.by);
    let send = Box::pin(crate::functions::send::handle_words(deps, send, by_person));
    let sent = iii_activity::with_context(&root, send).await?;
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
            project: Some(StartProject {
                id: "prj_1".into(),
                folders: folders.iter().map(|f| (*f).to_owned()).collect(),
            }),
            external_id: None,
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

    fn send(request: &StartRequest, cfg: &WorkerConfig) -> Result<SendRequest, iii_sdk::Error> {
        send_of(request, cfg, default_agent_functions(&[]))
    }

    fn reason(error: iii_sdk::Error) -> String {
        match error {
            iii_sdk::Error::Handler(text) => text,
            other => other.to_string(),
        }
    }

    #[test]
    fn an_order_is_a_new_session_in_the_project_folder_on_the_default_model() {
        let send = send(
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
        let a = send(&order(json!({ "message": "x" }), &[]), &cfg(Some("m"))).unwrap();
        let b = send(&order(json!({ "message": "x" }), &[]), &cfg(Some("m"))).unwrap();
        assert_eq!(a.idempotency_key, b.idempotency_key);
        assert_eq!(a.provider, None);
        assert!(a.options.unwrap().metadata.is_none());
    }

    #[test]
    fn no_default_model_is_refused_with_its_own_code() {
        let said = reason(send(&order(json!({ "message": "x" }), &[]), &cfg(None)).unwrap_err());
        assert!(
            said.starts_with("no_default_model: this machine has no default model"),
            "{said}"
        );
    }

    #[test]
    fn an_order_runs_as_the_default_agent_of_the_machine() {
        let rules = [
            json!({ "function": "shell::fs::rm", "action": "deny" }),
            json!("!net::*"),
            json!({ "function": "shell::exec", "action": "allow", "modes": ["auto"] }),
            json!({ "function": "fs::*", "action": "ask" }),
        ];
        let sent = send_of(
            &order(json!({ "message": "x" }), &[]),
            &cfg(Some("m")),
            default_agent_functions(&rules),
        )
        .unwrap();
        assert_eq!(
            sent.options.unwrap().functions,
            Some(FunctionPolicy {
                allow: vec!["*".into()],
                deny: [
                    "approval::*",
                    "configuration::ensure",
                    "configuration::register",
                    "net::*",
                    "shell::fs::rm",
                    "shell::workspace::*",
                ]
                .map(str::to_owned)
                .to_vec(),
                expose: ExposeMode::AgentCall,
                ..FunctionPolicy::default()
            })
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
            let said = reason(send(&order(input.clone(), &[]), &cfg).unwrap_err());
            assert!(said.starts_with("invalid_input: "), "{input}: {said}");
        }
        let mut other = order(json!({ "message": "x" }), &[]);
        other.kind = "shell.job".into();
        assert!(reason(send(&other, &cfg).unwrap_err()).starts_with("invalid_input: "));
    }

    #[test]
    fn the_agent_is_the_persons_choice_on_this_machine_and_never_iii_clouds() {
        let cfg = cfg(Some("a::b"));
        let local = order(json!({ "message": "x", "agent": "reviewer" }), &[]);
        let sent = send(&local, &cfg).unwrap();
        assert_eq!(sent.options.unwrap().agent.as_deref(), Some("reviewer"));
        let mut cloud = local.clone();
        cloud.by.origin = Origin::Cloud;
        assert_eq!(
            reason(send(&cloud, &cfg).unwrap_err()),
            "invalid_input: agent"
        );
        // Without an agent, an order from iii cloud is accepted as before.
        let mut plain = order(json!({ "message": "x" }), &[]);
        plain.by.origin = Origin::Cloud;
        assert!(send(&plain, &cfg).unwrap().options.unwrap().agent.is_none());
        let blank = order(json!({ "message": "x", "agent": "  " }), &[]);
        assert!(reason(send(&blank, &cfg).unwrap_err()).starts_with("invalid_input: "));
    }

    #[test]
    fn an_external_id_becomes_the_session_id() {
        let cfg = cfg(Some("a::b"));
        let mut named = order(json!({ "message": "x" }), &[]);
        named.external_id = Some("chat-01J".into());
        assert_eq!(
            send(&named, &cfg).unwrap().session_id.as_deref(),
            Some("chat-01J")
        );
        named.external_id = Some(" ".into());
        assert!(reason(send(&named, &cfg).unwrap_err()).starts_with("invalid_input: "));
    }

    #[test]
    fn an_order_without_a_project_has_no_project_and_no_folder() {
        let mut none = order(json!({ "message": "x" }), &[]);
        none.project = None;
        let sent = send(&none, &cfg(Some("m"))).unwrap();
        assert_eq!(sent.session.unwrap().metadata.unwrap(), json!({}));
        assert!(sent.options.unwrap().metadata.is_none());
    }

    #[test]
    fn a_start_keeps_the_send_out_of_its_inline_state() {
        fn future_size<F: Future>(_: impl FnOnce(&'static Deps, StartRequest) -> F) -> usize {
            std::mem::size_of::<F>()
        }
        let bytes = future_size(super::start);
        assert!(
            bytes <= 8 * 1024,
            "start future is {bytes} bytes; keep the send boxed"
        );
    }

    #[tokio::test]
    async fn the_origin_the_control_plane_set_goes_to_the_session_it_creates() {
        let order_context = iii_activity::ExecutionContext {
            activity_id: Some("default:control-plane:work:1".into()),
            project_id: Some("prj_1".into()),
            started_from: Some("chat".into()),
            started_from_ref: Some("ref".into()),
            ..Default::default()
        };
        let root = root_context(&order_context);
        // What `send` stores for the new session, called under that root.
        let stored = iii_activity::with_context(&root, async {
            super::super::context::with_creation_context(
                None,
                &iii_activity::ExecutionContext::current(),
            )
        })
        .await
        .unwrap();
        let creator = super::super::context::stored(stored.as_object().unwrap());
        assert_eq!(creator.started_from.as_deref(), Some("chat"));
        assert_eq!(creator.started_from_ref.as_deref(), Some("ref"));
        assert_eq!(creator.activity_id, None, "the control plane is no parent");
        assert_eq!(creator.project_id, None);
    }

    #[test]
    fn the_kind_declares_its_start_input() {
        let kind = super::super::record::kind_manifest();
        assert_eq!(kind.start_input, Some(start_input()));
        assert_eq!(start_input()["additionalProperties"], false);
    }
}
