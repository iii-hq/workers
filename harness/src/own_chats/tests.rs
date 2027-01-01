//! Over the side chat's fake engine: no live engine, no model.

use std::path::Path;

use super::*;
use crate::functions::observe::{agents_never_call, invoke};
use crate::functions::{SEND_ID, STOP_ID, chat_settings};
use crate::hooks::runner::PreCallOutcome;
use crate::limits::persons_only;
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

/// What the harness does with a chat's name that is nothing to another one: it
/// reads it, is the calling chat's own whatever it names, or checks for itself.
const NOTHING_TO_ANOTHER: &[&str] = &[
    "harness::ask::list",
    "harness::ask::withdraw",
    "harness::context-items",
    "harness::context-policy",
    "harness::link-card",
    "harness::metrics",
    "harness::observe",
    "harness::observers::dispose",
    "harness::observers::list",
    // It lists the chats the calling one can write to.
    "harness::peers",
    "harness::session-tree",
    "harness::side-chat::source::read",
    "harness::side-chat::source::search",
    // Only a sub-agent of its own.
    "harness::spawn",
    "harness::status",
    "harness::system-prompt::get",
    "harness::unobserve",
];

/// What the message rule judges ([`crate::tell`]): it only writes to the agent of
/// another chat.
const MESSAGES: &[&str] = &[crate::tell::TELL_ID];

#[test]
fn every_function_that_names_a_chat_is_held_or_known_to_do_nothing_to_it() {
    let some = json!({ "session_id": "s_1", "session_ids": ["s_1"] });
    let mut open = Vec::new();
    for (id, schema) in requests("harness") {
        let known = NOTHING_TO_ANOTHER.contains(&id.as_str()) || MESSAGES.contains(&id.as_str());
        let held = change(&id, &some) != Change::Nothing || persons_only(&id, &some).is_some();
        assert!(!(known && held), "{id} is on the list and held");
        if names_a_chat(&schema) && !agents_never_call(&id) && !known && !held {
            open.push(id);
        }
    }
    assert_eq!(
        open,
        Vec::<String>::new(),
        "hold each, or put it on the list it belongs to"
    );
}

#[test]
fn a_call_names_the_chat_it_does_something_to() {
    let of = |id: &str, args: Value| change(id, &args);
    let chat = Change::Chat("a".into());
    for id in [
        SEND_ID,
        STOP_ID,
        "harness::retry",
        "session::archive",
        "session::unarchive",
        "laptop::session::archive",
        "laptop::harness::stop",
    ] {
        assert_eq!(of(id, json!({ "session_id": "a" })), chat, "{id}");
        assert_eq!(of(id, json!({ "session_id": 7 })), Change::Unnamed, "{id}");
    }
    assert_eq!(of(STOP_ID, json!({})), Change::Unnamed);
    for new in [
        json!({ "message": "hi" }),
        json!({ "session_id": "" }),
        json!({ "session_id": null }),
    ] {
        assert_eq!(of(SEND_ID, new), Change::Starts);
    }
    for id in [
        "mail::send",
        "session::messages-tail",
        "laptop::session::get",
        "devin::session::archive",
    ] {
        assert_eq!(
            of(id, json!({ "session_id": "a" })),
            Change::Nothing,
            "{id}"
        );
    }
}

/// The person's switch.
pub(crate) async fn let_agents(fake: &Fake, on: bool) {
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
    refusal(&fake.deps, STOP_ID, None, &args, caller)
        .await
        .is_none()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_reaches_its_own_chat_and_its_sub_agents() {
    let fake = family().await;
    for chat in [MAIN, "child", "grandchild"] {
        assert!(stops(&fake, MAIN, chat).await, "{chat}");
    }
    assert!(stops(&fake, "child", "grandchild").await);
    // Not the one that started it, not that one's other sub-agents, and nobody's.
    for chat in [MAIN, "sibling", "s_other"] {
        assert!(!stops(&fake, "child", chat).await, "{chat}");
    }
    let archive = json!({ "session_id": "s_other" });
    let refused = refusal(&fake.deps, "session::archive", None, &archive, MAIN).await;
    assert!(refused.unwrap().contains("s_other is another chat"));
}

/// Neither a chat's metadata nor its turn record makes it an agent's own.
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
    assert!(crate::state::is_binding_scope(SCOPE));
}

/// As deep as sub-agents may be set to go.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_deepest_sub_agent_is_its_root_s() {
    let fake = Fake::with_conversation().await;
    let mut parent = MAIN.to_string();
    for depth in 1..=MOST_STEPS {
        let child = format!("deep_{depth}");
        started(&fake.deps, &parent, &child).await.unwrap();
        parent = child;
    }
    assert!(stops(&fake, MAIN, &parent).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ring_of_sub_agents_ends() {
    let fake = Fake::with_conversation().await;
    started(&fake.deps, "a", "b").await.unwrap();
    started(&fake.deps, "b", "a").await.unwrap();
    assert!(!stops(&fake, MAIN, "a").await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_an_agent_reaches_any_chat() {
    let fake = family().await;
    let_agents(&fake, true).await;
    assert!(stops(&fake, "child", MAIN).await);
    assert!(stops(&fake, MAIN, "s_other").await);
    let new = json!({ "message": "hi" });
    assert_eq!(refusal(&fake.deps, SEND_ID, None, &new, MAIN).await, None);
    // It holds from the next call on.
    let_agents(&fake, false).await;
    assert!(!stops(&fake, MAIN, "s_other").await);
    let refused = refusal(&fake.deps, SEND_ID, None, &new, MAIN)
        .await
        .unwrap();
    assert!(refused.contains("harness::spawn"), "{refused}");
}

/// Messages between agents have a rule of their own, which the refusal of a send
/// names and no other one does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_to_another_agent_is_not_covered() {
    use crate::tell::TELL_ID;
    let fake = Fake::with_conversation().await;
    let tell = json!({ "to": "s_other", "message": "hi" });
    assert_eq!(refusal(&fake.deps, TELL_ID, None, &tell, MAIN).await, None);
    let other = json!({ "session_id": "s_other", "message": "hi" });
    for (id, named) in [(SEND_ID, true), (STOP_ID, false)] {
        let why = refusal(&fake.deps, id, None, &other, MAIN).await.unwrap();
        assert!(why.contains("s_other is another chat"), "{why}");
        assert_eq!(why.contains(TELL_ID), named, "{why}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reading_is_not_covered() {
    let fake = Fake::with_conversation().await;
    let args = json!({ "session_id": "s_other" });
    for id in ["session::messages-tail", "harness::status"] {
        assert_eq!(
            refusal(&fake.deps, id, None, &args, MAIN).await,
            None,
            "{id}"
        );
    }
}

/// The Chat settings are the person's, and so is the entry they are kept in.
#[test]
fn no_agent_switches_it_on() {
    let entry = json!({ "id": "harness-chat", "value": { SETTING: true } });
    let patch = json!({ "patch": { SETTING: true } });
    for (id, args) in [
        (chat_settings::SET_ID, patch),
        ("configuration::set", entry.clone()),
        ("configuration::ensure", entry),
    ] {
        let why = persons_only(id, &args).expect(id);
        assert!(why.contains("only a person"), "{id}: {why}");
    }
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

/// A call inside another one is held like one of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_inside_another_reaches_no_other_chat_either() {
    let fake = family().await;
    let step = |chat: &str| json!({ "function": STOP_ID, "payload": { "session_id": chat } });
    let first = json!({ "function": "state::get", "payload": { "scope": "s", "key": "k" } });
    let shell = |command: &str| ("shell::exec", json!({ "command": command }));
    for ((id, args), refused) in [
        (("fp::batch", json!({ "calls": [step("child")] })), false),
        (
            (
                "fp::batch",
                json!({ "calls": [step("child"), step("s_other")] }),
            ),
            true,
        ),
        (("fp::pipe", json!({ "through": [step("child")] })), false),
        // What the step before it returns lands in what this one is given.
        (
            ("fp::pipe", json!({ "through": [first, step("child")] })),
            true,
        ),
        // Or in what the call it makes is given.
        (
            (
                "fp::pipe",
                json!({ "through": [first, { "function": "queue::enqueue",
                    "into": "/data/session_id",
                    "payload": { "function_id": STOP_ID, "data": { "session_id": "child" } } }] }),
            ),
            true,
        ),
        (
            (
                "queue::enqueue",
                json!({ "function_id": STOP_ID, "data": { "session_id": "child" } }),
            ),
            false,
        ),
        (shell("iii call harness::stop session_id=s_other"), true),
        (shell("iii call harness::stop session_id=child"), false),
        (
            shell("cd /tmp && iii call harness::stop session_id=s_other"),
            true,
        ),
        (shell("iii call session::get session_id=s_other"), false),
        (
            (
                "queue::enqueue",
                json!({ "function_id": SEND_ID, "data": { "message": "hi" } }),
            ),
            true,
        ),
    ] {
        let why = refusal(&fake.deps, id, None, &args, MAIN).await;
        assert_eq!(why.is_some(), refused, "{id} {args}: {why:?}");
    }
    // Each counts for the chat it names.
    let queued = |id: &str, data: Value| json!({ "function_id": id, "data": data });
    for (id, data, refused) in [
        (
            "harness::spawn",
            json!({ "task": "t", "session_id": "s_other" }),
            true,
        ),
        ("harness::spawn", json!({ "task": "t" }), true),
        (
            "harness::spawn",
            json!({ "task": "t", "session_id": "child" }),
            false,
        ),
        (
            "harness::spawn",
            json!({ "task": "t", "session_id": "child", "parent_session_id": "s_other" }),
            true,
        ),
        ("harness::observe", json!({ "session_id": "s_other" }), true),
        ("harness::observe", json!({ "session_id": MAIN }), false),
        (
            "harness::unobserve",
            json!({ "id": "o_1", "session_id": "s_other" }),
            true,
        ),
        (
            "harness::ask::withdraw",
            json!({ "question_id": "q_1" }),
            true,
        ),
        ("harness::status", json!({ "session_id": "s_other" }), false),
    ] {
        let args = queued(id, data);
        let why = refusal(&fake.deps, "engine::queue::enqueue", None, &args, MAIN).await;
        assert_eq!(why.is_some(), refused, "{args}: {why:?}");
        // A direct call of it isn't held here.
        let own = refusal(&fake.deps, id, None, &args["data"], MAIN).await;
        assert_eq!(own, None, "{id}");
    }
    let_agents(&fake, true).await;
    let batch = json!({ "calls": [step("s_other")] });
    assert_eq!(
        refusal(&fake.deps, "fp::batch", None, &batch, MAIN).await,
        None
    );
}

/// A schedule with a prompt writes to a chat too: to the one it names, or to one
/// of its own, which is the chat's whose agent made it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_schedule_writes_to_no_other_chat() {
    let fake = family().await;
    let agents = |by: &str| json!({ "owner": { "kind": "agent", "session_id": by } });
    fake.data.lock().unwrap().schedules.extend([
        ("mine".to_string(), agents(MAIN)),
        ("childs".to_string(), agents("child")),
        ("others".to_string(), agents("s_other")),
        (
            "persons".to_string(),
            json!({ "owner": { "kind": "person" } }),
        ),
    ]);
    let to = |chat: Value| json!({ "agent": { "prompt": "Read the mail", "session_id": chat } });
    let own = json!({ "agent": { "prompt": "Read the mail" } });
    let (create, update) = ("cron::schedules::create", "cron::schedules::update");
    for (id, args, refused) in [
        (create, json!({ "target": own }), false),
        (create, json!({ "target": to(Value::Null) }), false),
        (create, json!({ "id": null, "target": own }), false),
        (create, json!({ "id": "chosen", "target": own }), true),
        (create, json!({ "id": 7, "target": own }), true),
        (
            create,
            json!({ "id": "chosen", "target": to(json!(MAIN)) }),
            true,
        ),
        (
            create,
            json!({ "id": "chosen", "target": { "function_id": "mail::sync" } }),
            true,
        ),
        (
            create,
            json!({ "target": { "function_id": "mail::sync" } }),
            false,
        ),
        (create, json!({ "target": to(json!(MAIN)) }), false),
        (create, json!({ "target": to(json!("child")) }), false),
        (create, json!({ "target": to(json!("s_other")) }), true),
        (create, json!({ "target": to(json!(7)) }), true),
        (
            update,
            json!({ "id": "mine", "target": to(json!(MAIN)) }),
            false,
        ),
        (
            update,
            json!({ "id": "mine", "target": to(json!("s_other")) }),
            true,
        ),
        // Another prompt for the chat the schedule has.
        (update, json!({ "id": "mine", "target": own }), false),
        (update, json!({ "id": "childs", "target": own }), false),
        (update, json!({ "id": "others", "target": own }), true),
        (update, json!({ "id": "persons", "target": own }), true),
        (update, json!({ "id": "gone", "target": own }), true),
        (update, json!({ "target": own }), true),
        // Nothing about its chat.
        (update, json!({ "id": "others", "enabled": false }), false),
        (
            create,
            json!({ "target": { "function_id": "mail::sync", "input": { "session_id": "s_other" } } }),
            false,
        ),
        (
            create,
            json!({ "target": { "function_id": SEND_ID, "input": { "session_id": "s_other" } } }),
            true,
        ),
        (
            "engine::queue::enqueue",
            json!({ "function_id": update, "data": { "id": "others", "target": own } }),
            true,
        ),
    ] {
        let why = refusal(&fake.deps, id, None, &args, MAIN).await;
        assert_eq!(why.is_some(), refused, "{id} {args}: {why:?}");
        // Whose it is stays with cron.
        assert!(!why.unwrap_or_default().contains("schedule s_"));
    }
    let_agents(&fake, true).await;
    let args = json!({ "id": "others", "target": to(json!("s_other")) });
    assert_eq!(refusal(&fake.deps, update, None, &args, MAIN).await, None);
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

/// The same id is another chat in another namespace.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_makes_no_chat_of_another_namespace_its_parent_s() {
    let fake = family().await;
    let mine = json!({ "owner": { "kind": "agent", "session_id": MAIN } });
    let schedules = [("mine".to_string(), mine)];
    fake.data.lock().unwrap().schedules.extend(schedules);
    let child = json!({ "session_id": "child" });
    let prompt = json!({ "agent": { "prompt": "Read the mail" } });
    let to_child = json!({ "agent": { "prompt": "Read the mail", "session_id": "child" } });
    let why = async |id: &str, there: Option<&str>, args: &Value| {
        refusal(&fake.deps, id, there, args, MAIN).await
    };
    for (id, args) in [
        ("session::archive", child.clone()),
        ("session::unarchive", child.clone()),
        (STOP_ID, child.clone()),
        ("cron::schedules::create", json!({ "target": to_child })),
        (
            "cron::schedules::update",
            json!({ "id": "mine", "target": prompt }),
        ),
        (
            "fp::batch",
            json!({ "calls": [{ "function": STOP_ID, "payload": child }] }),
        ),
    ] {
        assert_eq!(why(id, None, &args).await, None, "{id}");
        assert_eq!(why(id, Some("default"), &args).await, None, "{id}");
        let there = why(id, Some("laptop"), &args).await;
        assert!(there.unwrap().contains("another namespace"), "{id}");
        // An id with its machine before it.
        let there = why(&format!("laptop::{id}"), None, &args).await;
        assert!(there.is_some(), "laptop::{id}");
    }
    // A call inside another one says where it runs too.
    let step = |more: Value| {
        let mut step = json!({ "function": "session::archive", "payload": child });
        step.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        json!({ "calls": [step] })
    };
    let shell = |command: &str| json!({ "command": command });
    let there = json!({ "namespace": "laptop" });
    for (id, args, refused) in [
        ("fp::batch", step(json!({})), false),
        ("fp::batch", step(json!({ "namespace": "default" })), false),
        ("fp::batch", step(there), true),
        (
            "shell::exec",
            shell("iii call -n laptop session::archive session_id=child"),
            true,
        ),
        (
            "shell::exec",
            shell("iii call session::archive session_id=child"),
            false,
        ),
        // It may go to another engine.
        (
            "shell::exec",
            shell("iii call session::archive session_id=child --address 10.0.0.2"),
            true,
        ),
        (
            "shell::exec",
            shell("III_URL=ws://10.0.0.2:1 iii call session::archive session_id=child"),
            true,
        ),
    ] {
        let why = why(id, None, &args).await;
        assert_eq!(why.is_some(), refused, "{id} {args}: {why:?}");
    }
    let_agents(&fake, true).await;
    assert_eq!(why("session::archive", Some("laptop"), &child).await, None);
}
