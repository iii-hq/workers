//! Over the side chat's fake engine: no live engine, no model.

use std::collections::BTreeSet;
use std::path::Path;

use super::*;
use crate::functions::observe::{agents_never_call, invoke};
use crate::hooks::runner::PreCallOutcome;
use crate::policy::CompiledPolicy;
use crate::side_chat::tests::{Fake, MAIN, main_record};
use crate::types::turn::FunctionPolicy;

/// The published request schema of every function of a worker.
fn requests(worker: &str) -> Vec<(String, Value)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(worker)
        .join("tests/golden/schemas");
    let mut found: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|file| {
            let file = file.unwrap().path();
            let id = file
                .file_stem()
                .unwrap()
                .to_str()
                .unwrap()
                .replace('.', "::");
            let schema = std::fs::read_to_string(&file).unwrap();
            (id, serde_json::from_str(&schema).unwrap())
        })
        .collect();
    found.sort_by(|(a, _), (b, _)| a.cmp(b));
    assert!(found.len() > 20, "{worker}: {}", found.len());
    found
}

/// Whether a request names a chat, by the text of its schema.
fn names_a_chat(schema: &Value) -> bool {
    let text = schema["request_schema"].to_string() + &schema["request_format"].to_string();
    text.contains("\"session_id\"") || text.contains("\"session_ids\"")
}

/// What the harness does with a chat's name that is no change of another one:
/// it reads it, is the calling chat's own whatever it names, or checks for
/// itself.
const CHANGES_NONE: &[&str] = &[
    "harness::ask::list",
    "harness::ask::withdraw",
    "harness::context-items",
    "harness::context-policy",
    "harness::link-card",
    "harness::metrics",
    "harness::observe",
    "harness::observers::dispose",
    "harness::observers::list",
    "harness::session-tree",
    "harness::side-chat::consult",
    "harness::side-chat::digest",
    "harness::side-chat::source::read",
    "harness::side-chat::source::search",
    // Only a sub-agent of its own.
    "harness::spawn",
    "harness::status",
    "harness::system-prompt::get",
    "harness::unobserve",
];

#[test]
fn every_function_that_names_a_chat_is_a_change_or_known_to_be_none() {
    let some = json!({ "session_id": "s_1", "session_ids": ["s_1"] });
    let mut open = Vec::new();
    for (id, schema) in requests("harness") {
        let known = CHANGES_NONE.contains(&id.as_str());
        let changes = change(&id, &some) != Change::Nothing;
        assert!(!(known && changes), "{id} is on both lists");
        if names_a_chat(&schema) && !agents_never_call(&id) && !known && !changes {
            open.push(id);
        }
    }
    assert_eq!(open, Vec::<String>::new(), "put each on one of the lists");
}

#[test]
fn a_session_function_changes_a_chat_unless_it_is_known_to_read() {
    let ids: BTreeSet<String> = requests("session-manager")
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    for id in READS {
        assert!(ids.contains(*id), "{id} is no function of session-manager");
    }
    for id in ["session::archive", "session::patch-meta", "session::new"] {
        let args = json!({ "session_id": "s_1" });
        assert_eq!(change(id, &args), Change::Chats(vec!["s_1"]), "{id}");
        assert_eq!(change(id, &json!({})), Change::Unnamed, "{id}");
    }
}

#[test]
fn a_call_names_every_chat_it_changes() {
    let of = |id: &str, args: Value| match change(id, &args) {
        Change::Chats(chats) => chats.join(" "),
        other => format!("{other:?}"),
    };
    let assign = |ids: Value| of(ASSIGN_ID, json!({ "session_ids": ids }));
    assert_eq!(assign(json!(["a", "b"])), "a b");
    for unclear in [json!(["a", 1]), json!(["a", ""]), json!("a"), Value::Null] {
        assert_eq!(assign(unclear.clone()), "Unnamed", "{unclear}");
    }
    assert_eq!(of(SEND_ID, json!({ "message": "hi" })), "Starts");
    assert_eq!(of(SEND_ID, json!({ "session_id": "" })), "Starts");
    assert_eq!(of(SEND_ID, json!({ "session_id": 7 })), "Unnamed");
    assert_eq!(of(SEND_ID, json!({ "session_id": "a" })), "a");
    assert_eq!(of("session::create", json!({})), "Starts");
    assert_eq!(of("mail::send", json!({ "session_id": "a" })), "Nothing");
    // On another machine, whatever chat it names.
    for id in ["laptop::session::archive", "laptop::harness::stop"] {
        assert_eq!(of(id, json!({ "session_id": "a" })), "Unnamed", "{id}");
    }
    let read = "laptop::session::messages-tail";
    assert_eq!(of(read, json!({ "session_id": "a" })), "Nothing");
}

async fn let_agents(fake: &Fake, on: bool) {
    let mut cfg = (*fake.deps.cfg().await).clone();
    cfg.agents_manage_chats = on;
    *fake.deps.config.write().await = std::sync::Arc::new(cfg);
}

/// `s_main` started `child`, and that one `grandchild`.
async fn family() -> Fake {
    let fake = Fake::with_conversation().await;
    started(&fake.deps, MAIN, "child").await.unwrap();
    started(&fake.deps, "child", "grandchild").await.unwrap();
    started(&fake.deps, MAIN, "sibling").await.unwrap();
    fake
}

async fn stops(fake: &Fake, caller: &str, chat: &str) -> bool {
    let args = json!({ "session_id": chat });
    refusal(&fake.deps, STOP_ID, &args, caller).await.is_none()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_changes_its_own_chat_and_its_sub_agents() {
    let fake = family().await;
    for chat in [MAIN, "child", "grandchild"] {
        assert!(stops(&fake, MAIN, chat).await, "{chat}");
    }
    assert!(stops(&fake, "child", "grandchild").await);
    // Not the one that started it, not that one's other sub-agents, and nobody's.
    for chat in [MAIN, "sibling", "s_other"] {
        assert!(!stops(&fake, "child", chat).await, "{chat}");
    }
    let assign = json!({ "session_ids": ["child", "s_other"] });
    let refused = refusal(&fake.deps, ASSIGN_ID, &assign, MAIN).await;
    assert!(refused.unwrap().contains("s_other is another chat"));
}

/// Any caller can patch a chat's metadata, and the turn record is an ordinary
/// row: neither makes a chat an agent's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_an_agent_can_write_makes_no_chat_its_own() {
    let fake = Fake::with_conversation().await;
    let mut record = main_record();
    record.session_id = "s_other".into();
    record.parent.as_mut().unwrap().session_id = MAIN.into();
    fake.put_turn(&record).await;
    let mut session = fake.session(MAIN);
    session["session_id"] = json!("s_other");
    session["metadata"]["parent_session_id"] = json!(MAIN);
    let data = fake.data.clone();
    data.lock()
        .unwrap()
        .sessions
        .insert("s_other".into(), session);
    assert!(!stops(&fake, MAIN, "s_other").await);
    // The state worker keeps the row it goes by from everybody else.
    assert!(crate::state::is_binding_scope(SCOPE));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ring_of_sub_agents_ends() {
    let fake = Fake::with_conversation().await;
    started(&fake.deps, "a", "b").await.unwrap();
    started(&fake.deps, "b", "a").await.unwrap();
    assert!(!stops(&fake, MAIN, "a").await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_an_agent_changes_any_chat() {
    let fake = family().await;
    let_agents(&fake, true).await;
    assert!(stops(&fake, "child", MAIN).await);
    assert!(stops(&fake, MAIN, "s_other").await);
    let new = json!({ "message": "hi" });
    assert_eq!(refusal(&fake.deps, SEND_ID, &new, MAIN).await, None);
    // It holds from the next call on.
    let_agents(&fake, false).await;
    assert!(!stops(&fake, MAIN, "s_other").await);
    let refused = refusal(&fake.deps, SEND_ID, &new, MAIN).await.unwrap();
    assert!(refused.contains("harness::spawn"), "{refused}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reading_is_not_covered() {
    let fake = Fake::with_conversation().await;
    let args = json!({ "session_id": "s_other" });
    for id in ["session::messages-tail", "harness::status"] {
        assert_eq!(refusal(&fake.deps, id, &args, MAIN).await, None, "{id}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_agent_switches_it_on() {
    let fake = Fake::with_conversation().await;
    let set = chat_settings::SET_ID;
    let refused = async |id: &str, args: Value| {
        refusal(&fake.deps, id, &args, MAIN)
            .await
            .is_some_and(|why| why.contains("Only the person"))
    };
    let patch = |value: Value| json!({ "patch": { SETTING: value } });
    assert!(refused(set, patch(json!(true))).await);
    assert!(refused(set, patch(json!("true"))).await);
    let entry = json!({ "id": "harness-chat", "value": { SETTING: true } });
    assert!(refused("configuration::set", entry).await);
    let first = json!({ "id": "harness-chat", "initial_value": { SETTING: true } });
    assert!(refused("configuration::ensure", first).await);
    // Off, and every other setting, is decided as before.
    assert!(!refused(set, patch(json!(false))).await);
    let other = json!({ "patch": { "descriptions": { "agent_writes": true } } });
    assert!(!refused(set, other).await);
}

/// Refused without a question: nothing asks the person about it, and nothing
/// reaches the chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_is_a_refusal_before_anybody_is_asked() {
    let fake = Fake::with_conversation().await;
    let args = json!({ "session_id": "s_other" });
    let outcome = crate::limits::pre_call(
        &fake.deps,
        &main_record(),
        1,
        "fc_1",
        STOP_ID,
        "default",
        &args,
        None,
        true,
    )
    .await;
    let PreCallOutcome::Deny(why) = outcome else {
        panic!("not refused");
    };
    assert!(why.contains("Let agents manage chats"), "{why}");

    let all = FunctionPolicy {
        allow: vec!["*".into()],
        ..FunctionPolicy::default()
    };
    let result = invoke(
        &fake.deps,
        &fake.deps.engine().await,
        &CompiledPolicy::from(Some(&all)),
        STOP_ID,
        None,
        &args,
        MAIN,
        false,
        None,
    )
    .await;
    assert!(result.is_error);
    assert_eq!(result.details["error"]["code"], "other_chat");
    assert_eq!(fake.calls_to(STOP_ID), Vec::<Value>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_chat_is_nobodys_sub_agent() {
    let fake = family().await;
    forget(&fake.deps, "child").await.unwrap();
    forget(&fake.deps, "never").await.unwrap();
    assert!(!stops(&fake, MAIN, "child").await);
    // A later chat of its id has none of its sub-agents either.
    started(&fake.deps, MAIN, "child").await.unwrap();
    assert!(!stops(&fake, "child", "grandchild").await);
    assert!(!stops(&fake, MAIN, "grandchild").await);
    assert!(stops(&fake, MAIN, "sibling").await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_damaged_record_makes_no_chat_its_own() {
    let fake = family().await;
    for damaged in [
        json!({}),
        json!({ "session_id": 7 }),
        json!("s_main"),
        json!([MAIN]),
    ] {
        let deps = &fake.deps;
        crate::state::state_set(&deps.iii, SCOPE, "child", damaged.clone(), 2_000)
            .await
            .unwrap();
        assert!(!stops(&fake, MAIN, "child").await, "{damaged}");
        assert!(!stops(&fake, MAIN, "grandchild").await, "{damaged}");
    }
}

/// A fork, a side chat and an import are chats of their own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_is_not_a_sub_agent() {
    let fake = Fake::with_conversation().await;
    let side = fake.open().await.session_id;
    assert!(fake.state(SCOPE, &side).is_null());
    assert!(!stops(&fake, MAIN, &side).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_step_of_a_pipe_or_a_batch_changes_a_chat() {
    // Where fp's own requests have their steps, and what a step calls.
    for (source, steps) in [
        (
            include_str!("../../../fp/src/pipe.rs"),
            "pub through: Vec<PipeStep>",
        ),
        (
            include_str!("../../../fp/src/batch.rs"),
            "pub calls: Vec<BatchCall>",
        ),
    ] {
        assert!(source.contains(steps), "{steps}");
        assert!(source.contains("pub function: String"));
        assert!(source.contains("pub payload: Option<Value>"));
    }
    let fake = family().await;
    let steps = |function: &str| {
        json!([{ "function": "state::get", "payload": {} },
               { "function": function, "payload": { "session_id": MAIN } }])
    };
    let refused = async |function: &str| {
        let pipe = json!({ "through": steps(function) });
        let batch = json!({ "calls": steps(function) });
        let pipe = refusal(&fake.deps, "fp::pipe", &pipe, MAIN).await;
        assert_eq!(
            pipe.is_some(),
            refusal(&fake.deps, "fp::batch", &batch, MAIN)
                .await
                .is_some()
        );
        pipe.is_some()
    };
    assert!(refused("session::append").await);
    assert!(refused(STOP_ID).await);
    assert!(!refused("session::messages-tail").await);
    let_agents(&fake, true).await;
    assert!(!refused("session::append").await);
}

/// No send can say in which permission mode its chat runs.
#[test]
fn a_send_carries_no_permission_mode() {
    let schemas = requests("harness");
    let (_, send) = schemas.iter().find(|(id, _)| id == SEND_ID).unwrap();
    let text = send.to_string();
    for word in ["permission_mode", "default_mode", "approval_mode"] {
        assert!(!text.contains(word), "{word}");
    }
}
