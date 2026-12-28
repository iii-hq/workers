//! Who started a conversation, when it was no person: `metadata.started_by`
//! of a session a `harness::send` creates.
//!
//! For a chat whose agent sent, `{ kind: "session", session_id, name? }`, when
//! [`crate::calling_chat`] knows it; `name` is its title at that time.
//!
//! For a worker, `{ kind, worker, name?, id? }`, when it asks for it: its
//! request carries `session.metadata.started_by`, with its own words for what
//! made it send (`name` and `id`, a schedule's say) or empty. One that doesn't
//! is not named, since only the worker knows whether it sends by itself or
//! passes on what a person wrote. Who it is comes from the engine, never from
//! the request: `worker` is the calling connection's name, and `kind` is
//! `schedule` or `workflow` when that connection registered the cron or the
//! workflow worker's functions, whatever it is called, and `worker` for any
//! other: a worker's name is its own choice or its container's, and proves
//! neither.
//!
//! The message carries the same as its `sender` (there a chat's `name` is
//! `title`), also in a chat that was there.
//!
//! An agent's send that nobody can place and an observer's delivery leave none,
//! and one they pass is dropped. It is a label for people to read and grants
//! nothing: any client can change a session's metadata later.

use iii_sdk::InvocationCtx;
use serde_json::{Map, Value, json};

use crate::ask_store::{RelayCaller, registered_by};
use crate::calling_chat::Sender;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::SEND_ID;
use crate::functions::send::SessionInit;

/// The session metadata key.
pub const METADATA_KEY: &str = "started_by";
const MAX_NAME_CHARS: usize = 120;
const MAX_ID_CHARS: usize = 128;

/// The chats that have a kind of their own, by a function only the worker that
/// starts them registers.
const KINDS: [(&str, &str); 2] = [
    ("schedule", "cron::schedules::create"),
    ("workflow", "workflow::start"),
];

/// The kind of its own the worker that registered `functions` has.
pub(crate) fn kind_of(functions: &[String]) -> Option<&'static str> {
    KINDS
        .iter()
        .find(|(_, registers)| functions.iter().any(|f| f == registers))
        .map(|&(kind, _)| kind)
}

/// The worker that made this `harness::send`, `None` when it was an agent or an
/// observer, or when the call is not a send. A name with a colon is one no
/// worker chose: a browser's (`browser:<id>`), the CLI's (`iii-cli:call`) and
/// that of any client that gave none (`<hostname>:<pid>`, not to be kept).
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
    (!by_agent && !worker.is_empty() && !worker.contains(':')).then_some(worker)
}

/// Refuses a `started_by` that is there and no object: dropped without a word,
/// it would leave a worker's message looking like a person's.
pub(crate) fn check(init: Option<&SessionInit>) -> Result<(), HarnessError> {
    let metadata = init.and_then(|init| init.metadata.as_ref());
    match metadata.and_then(|metadata| metadata.get(METADATA_KEY)) {
        None | Some(Value::Null | Value::Object(_)) => Ok(()),
        Some(_) => Err(HarnessError::InvalidRequest(
            "session.metadata.started_by is an object, { name?, id? }: what in the worker that \
             sends did it, or {}. Leave it out to pass on what a person wrote."
                .into(),
        )),
    }
}

/// Whether the request asks to be named: it carries a `started_by` object.
fn asks(init: Option<&SessionInit>) -> bool {
    init.and_then(|init| init.metadata.as_ref())
        .and_then(|metadata| metadata.get(METADATA_KEY))
        .is_some_and(Value::is_object)
}

/// Who a session made by the current call was started by, `{ kind, worker }`,
/// when `init` asks for it. A lookup that fails proves nothing, and the send
/// goes on.
pub(crate) async fn current(deps: &Deps, init: Option<&SessionInit>) -> Option<Value> {
    if !asks(init) {
        return None;
    }
    let ctx = iii_sdk::current_invocation()?;
    let worker = sending_worker(&ctx)?;
    let functions = registered_by(deps, &RelayCaller::of(&ctx)).await;
    let functions = functions.unwrap_or_else(|error| {
        tracing::warn!(%error, worker, "could not tell who starts a chat");
        Vec::new()
    });
    let kind = kind_of(&functions).unwrap_or("worker");
    Some(json!({ "kind": kind, "worker": worker }))
}

/// Who is behind a send: the chat whose agent made it, when that is known
/// (`sender`), else the worker that called ([`current`]), with its own words.
/// An agent has no say in how its chat is named.
pub(crate) async fn behind(
    deps: &Deps,
    sender: Option<&Sender>,
    init: Option<&SessionInit>,
) -> Option<Value> {
    let Some(session_id) = sender.and_then(Sender::session_id) else {
        return Some(in_its_words(current(deps, init).await?, init));
    };
    let mut starter = json!({ "kind": Sender::SESSION, "session_id": session_id });
    if let Some(title) = sender.and_then(|sender| sender.title.as_deref()) {
        starter["name"] = title.into();
    }
    Some(starter)
}

/// One line of at most `max` characters, `None` when nothing is left.
fn line(value: Option<&Value>, max: usize) -> Option<String> {
    let words: Vec<&str> = value?.as_str()?.split_whitespace().collect();
    let line: String = words.join(" ").chars().take(max).collect();
    (!line.is_empty()).then_some(line)
}

/// `starter` with the `name` and `id` the worker sent about itself.
fn in_its_words(starter: Value, init: Option<&SessionInit>) -> Value {
    let mut starter = starter;
    let metadata = init.and_then(|init| init.metadata.as_ref());
    let sent = metadata.and_then(|metadata| metadata.get(METADATA_KEY));
    for (key, max) in [("name", MAX_NAME_CHARS), ("id", MAX_ID_CHARS)] {
        if let Some(text) = line(sent.and_then(|sent| sent.get(key)), max) {
            starter[key] = text.into();
        }
    }
    starter
}

/// `init` with `starter` as its `metadata.started_by`, or without that key.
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
    metadata.remove(METADATA_KEY);
    if let Some(started_by) = starter {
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
        let starter = starter.map(|starter| in_its_words(starter, Some(&init)));
        let init = stamp(Some(init), starter).unwrap();
        init.metadata.unwrap_or(Value::Null)
    }

    // Prevents: an agent leaving a conversation that says a worker started it,
    // and a computer's name being kept.
    #[test]
    fn an_agent_an_observer_and_a_client_without_a_name_are_no_worker() {
        for worker in ["reports", "cron", "workflow"] {
            assert_eq!(sending_worker(&ctx(worker)), Some(worker));
        }
        for client in ["browser:854e5a72", "iii-cli:call", "<hostname>:<pid>", " "] {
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

    // Prevents: what a person wrote in a chat app saying that the app's worker
    // started the conversation.
    #[test]
    fn only_a_request_that_asks_is_named() {
        let init = |metadata: Value| SessionInit {
            metadata: Some(metadata),
            ..SessionInit::default()
        };
        assert!(asks(Some(&init(json!({ "started_by": {} })))));
        for silent in [
            json!({ "keep": 1 }),
            json!({ "started_by": null }),
            json!("text"),
        ] {
            assert!(!asks(Some(&init(silent.clone()))), "{silent}");
        }
        assert!(!asks(Some(&SessionInit::default())));
        assert!(!asks(None));
    }

    // Prevents: a worker's mistake leaving its message looking like a person's.
    #[test]
    fn a_started_by_that_is_no_object_is_refused() {
        let init = |metadata: Value| SessionInit {
            metadata: Some(metadata),
            ..SessionInit::default()
        };
        for wrong in [json!("reports"), json!(true), json!(["reports"]), json!(1)] {
            let error = check(Some(&init(json!({ "started_by": wrong.clone() })))).unwrap_err();
            assert_eq!(error.code(), "harness/invalid_request", "{wrong}");
            assert!(error.to_string().contains("{ name?, id? }"), "{error}");
        }
        for fine in [
            json!({ "started_by": {} }),
            json!({ "started_by": { "name": "Nightly" } }),
            json!({ "started_by": null }),
            json!({ "keep": 1 }),
            // Refused, or not, where the session is made.
            json!("text"),
        ] {
            assert!(check(Some(&init(fine.clone()))).is_ok(), "{fine}");
        }
        assert!(check(Some(&SessionInit::default())).is_ok());
        assert!(check(None).is_ok());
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
