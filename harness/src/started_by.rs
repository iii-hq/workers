//! Who started a conversation, when it was no person: `metadata.started_by`
//! of a session a `harness::send` creates.
//!
//! `{ kind, worker, name?, id? }`. `worker` is the calling connection's name
//! as the engine stamps it, never what the request says. `kind` is `schedule`
//! or `workflow` for a call of the cron or the workflow worker, proven by the
//! connection that registered its functions, and `worker` for any other: a
//! worker picks its own name, so the name alone proves neither. `name` and
//! `id` are the worker's own words for what made it send (a schedule's name
//! and id), from the request's `session.metadata.started_by`.
//!
//! Only a direct call of `harness::send` writes it. An agent's send, an
//! observer's delivery and what a person writes leave none, and one they pass
//! is dropped. It is a label for people to read and grants nothing: any client
//! can change a session's metadata later.

use iii_sdk::InvocationCtx;
use serde_json::{Map, Value, json};

use crate::ask_store::{RelayCaller, is_registrant};
use crate::deps::Deps;
use crate::functions::SEND_ID;
use crate::functions::send::SessionInit;

/// The session metadata key.
pub const METADATA_KEY: &str = "started_by";
const MAX_NAME_CHARS: usize = 120;
const MAX_ID_CHARS: usize = 128;

/// The workers whose chats have a kind of their own, each with a function
/// only it registers.
const KINDS: [(&str, &str, &str); 2] = [
    ("cron", "schedule", "cron::schedules::create"),
    ("workflow", "workflow", "workflow::start"),
];

/// The iii apps, by how the names of their connections begin.
const APPS: [&str; 3] = ["ide-android-", "ide-apple-", "iii-desktop-"];

/// Callers that say nothing of who started a conversation. A name with a
/// colon is one no worker chose: a browser's (`browser:<id>`), the CLI's
/// (`iii-cli:call`, a person's or an agent's shell, nobody can tell) and that
/// of any client that gave none (`<hostname>:<pid>`, which is not to be kept).
/// The apps and the others pass on what a person writes or says, or what an
/// agent asked for: its guest code, its tools, a task it hands on, a call that
/// was queued or came from another engine.
fn is_nobodys_name(worker: &str) -> bool {
    worker.contains(':')
        || APPS.iter().any(|app| worker.starts_with(app))
        || matches!(
            worker,
            "acp-client"
                | "bridge"
                | "code-runner"
                | "harness"
                | "harness-tui"
                | "mcp-server"
                | "mesh"
                | "provider-claude-code"
                | "queue"
                | "sandbox-code-runner"
                | "slack"
                | "telegram-bot"
                | "voice"
                | "whatsapp"
        )
}

/// The worker that made this `harness::send`, `None` when it was a person, an
/// agent or an observer, or when the call is not a send.
fn sending_worker(ctx: &InvocationCtx) -> Option<&str> {
    if ctx.function_id != SEND_ID || ctx.activation.is_some() {
        return None;
    }
    let by_agent = ctx.metadata.as_ref().is_some_and(|metadata| {
        metadata
            .get(crate::clients::engine::SESSION_STAMP)
            .is_some()
    });
    let worker = ctx.caller.as_ref()?.worker_name.as_deref()?.trim();
    (!by_agent && !worker.is_empty() && !is_nobodys_name(worker)).then_some(worker)
}

/// Who a session made by the current call was started by: `{ kind, worker }`.
/// A lookup that fails proves nothing, and the send goes on.
pub(crate) async fn current(deps: &Deps) -> Option<Value> {
    let ctx = iii_sdk::current_invocation()?;
    let worker = sending_worker(&ctx)?;
    let mut kind = "worker";
    if let Some((_, own, registers)) = KINDS.iter().find(|(name, ..)| *name == worker) {
        match is_registrant(deps, &RelayCaller::of(&ctx), registers).await {
            Ok(true) => kind = own,
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, worker, "could not tell who starts a chat"),
        }
    }
    Some(json!({ "kind": kind, "worker": worker }))
}

/// One line of at most `max` characters, `None` when nothing is left.
fn line(value: Option<&Value>, max: usize) -> Option<String> {
    let words: Vec<&str> = value?.as_str()?.split_whitespace().collect();
    let line: String = words.join(" ").chars().take(max).collect();
    (!line.is_empty()).then_some(line)
}

/// `init` with `metadata.started_by` as `starter` may set it, with the `name`
/// and `id` it sent, or no such key at all.
pub(crate) fn stamp(init: Option<SessionInit>, starter: Option<Value>) -> Option<SessionInit> {
    let mut init = match (init, &starter) {
        (Some(init), _) => init,
        (None, Some(_)) => SessionInit::default(),
        (None, None) => return None,
    };
    let mut metadata = match init.metadata.take() {
        Some(Value::Object(metadata)) => metadata,
        None => Map::new(),
        // Refused, or not, where the session is made.
        other => {
            init.metadata = other;
            return Some(init);
        }
    };
    let sent = metadata.remove(METADATA_KEY);
    if let Some(mut started_by) = starter {
        for (key, max) in [("name", MAX_NAME_CHARS), ("id", MAX_ID_CHARS)] {
            if let Some(text) = line(sent.as_ref().and_then(|sent| sent.get(key)), max) {
                started_by[key] = text.into();
            }
        }
        metadata.insert(METADATA_KEY.into(), started_by);
    }
    init.metadata = (!metadata.is_empty()).then_some(Value::Object(metadata));
    Some(init)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(worker: &str) -> InvocationCtx {
        InvocationCtx {
            function_id: SEND_ID.into(),
            invocation_id: "inv".into(),
            caller: Some(iii_sdk::protocol::Caller {
                worker_name: Some(worker.into()),
                ..Default::default()
            }),
            activation: None,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        }
    }

    fn stamped(metadata: Value, starter: Option<Value>) -> Value {
        let init = SessionInit {
            metadata: Some(metadata),
            ..SessionInit::default()
        };
        let init = stamp(Some(init), starter).unwrap();
        init.metadata.unwrap_or(Value::Null)
    }

    // Prevents: an agent, or what a person wrote in a chat app, leaving a
    // conversation that says a worker started it.
    #[test]
    fn a_person_an_agent_and_an_observer_are_no_worker() {
        for worker in ["reports", "cron", "workflow", "ide", "github"] {
            assert_eq!(sending_worker(&ctx(worker)), Some(worker));
        }
        for client in [
            "browser:854e5a72",
            "iii-cli:call",
            "<hostname>:<pid>",
            "ide-android-4f2a9c1e7b30-0a1b2c3d",
            "ide-apple-4F2A9C1E7B30-0a1b2c3d",
            "iii-desktop-0a1b2c3d",
            "acp-client",
            "bridge",
            "code-runner",
            "harness",
            "harness-tui",
            "mcp-server",
            "mesh",
            "provider-claude-code",
            "queue",
            "sandbox-code-runner",
            "slack",
            "telegram-bot",
            "voice",
            "whatsapp",
            " ",
        ] {
            assert_eq!(sending_worker(&ctx(client)), None, "{client}");
        }
        let agent = InvocationCtx {
            metadata: Some(crate::clients::engine::session_stamp("s_1")),
            ..ctx("harness")
        };
        let observer = InvocationCtx {
            activation: Some(iii_sdk::protocol::Activation {
                observer_id: "obs".into(),
                activation_id: None,
            }),
            ..ctx("reports")
        };
        let another_function = InvocationCtx {
            function_id: "harness::turn".into(),
            ..ctx("queue")
        };
        let nobody = InvocationCtx {
            caller: None,
            ..ctx("")
        };
        for ctx in [agent, observer, another_function, nobody] {
            assert_eq!(sending_worker(&ctx), None);
        }
    }

    // Prevents: a worker passing itself off as another one, or as a schedule.
    #[test]
    fn only_name_and_id_are_the_requests_word() {
        let sent = json!({ "keep": 1, "started_by": {
            "kind": "schedule", "worker": "cron", "name": " Weekly\nnumbers ", "id": "a1", "more": 1
        } });
        let starter = json!({ "kind": "worker", "worker": "reports" });
        assert_eq!(
            stamped(sent.clone(), Some(starter.clone())),
            json!({ "keep": 1, "started_by": {
                "kind": "worker", "worker": "reports", "name": "Weekly numbers", "id": "a1"
            } })
        );
        assert_eq!(stamped(sent, None), json!({ "keep": 1 }));
        let long = json!({ "started_by": { "name": "x".repeat(500) } });
        assert_eq!(
            stamped(long, Some(starter.clone()))["started_by"]["name"],
            "x".repeat(MAX_NAME_CHARS)
        );
        assert_eq!(stamped(json!("text"), Some(starter.clone())), json!("text"));
        let bare = stamp(None, Some(starter.clone())).unwrap();
        assert_eq!(bare.metadata, Some(json!({ "started_by": starter })));
        assert!(stamp(None, None).is_none());
    }
}
