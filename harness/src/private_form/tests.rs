use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::ask::CardRequest;
use crate::clients::engine::FunctionDescriptor;
use crate::functions::observe::agents_never_call;
use crate::types::turn::FunctionPolicy;

/// A key a person gave, for the stand-ins of `secrets`.
pub(crate) const KEY: &str = "qy_live_canary_7f3a91c2";

/// What `secrets::form::scrub` answers when it keeps `value`.
pub(crate) fn scrubbed(asked: &Value, value: Option<&str>) -> Value {
    let Some(value) = value else {
        return json!({ "value": asked["value"], "cut": 0, "any": false });
    };
    let text = asked["value"].to_string();
    let places = text.matches(value).count();
    let clean: Value = serde_json::from_str(&text.replace(value, "[private]")).unwrap();
    // A number among numbers as long as it is.
    let number = |word: &&str| word.len() == value.len() && word.parse::<u64>().is_ok();
    let alike: BTreeSet<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(number)
        .collect();
    let list = number(&value) && alike.len() >= 10;
    json!({ "value": clean, "cut": places, "secrets": places, "many": list && places > 0,
        "list": list, "any": true })
}

fn form(state: &str) -> Form {
    serde_json::from_value(json!({
        "form_id": "f1", "session_id": "s1", "title": "Connect Quay", "why": "to take payments",
        "for": "payments", "name": "quay", "ref": "secret://quay",
        "fields": [{ "id": "key", "label": "Secret key", "kind": "secret", "suggested": "never sent" }],
        "keep": "until-removed", "state": state, "kept": state == "filled", "checked": true,
        "told": "Secret key is there, and payments accepts it.",
    }))
    .unwrap()
}

#[test]
fn an_agent_asks_and_does_nothing_else_with_a_form() {
    for id in [
        "secrets::form::fill",
        "secrets::form::add",
        "secrets::form::not-now",
        "secrets::form::remove",
        "secrets::form::scrub",
        "secrets::form::forget",
        "secrets::form::get",
        "secrets::form::list",
        "secrets::form::on-changed",
        "laptop::secrets::form::fill",
        ON_FORM_ID,
        crate::ask_store::ANSWER_ID,
        crate::ask_store::DISMISS_ID,
    ] {
        assert!(agents_never_call(id), "{id}");
    }
    for id in [ASK_ID, READERS_ID] {
        assert!(!agents_never_call(id), "{id}");
    }
}

#[test]
fn a_worker_cannot_open_a_card_that_looks_like_a_form() {
    let card: CardRequest = serde_json::from_value(json!({
        "questions": [{ "header": "Private", "question": "Your key?", "options": [] }],
        "form": { "form_id": "f1", "title": "Connect Quay" },
    }))
    .unwrap();
    let refused = card.validate().unwrap_err();
    assert!(refused.contains("secrets::form::ask"), "{refused}");
}

#[test]
fn the_step_has_one_question_or_form_and_a_person_to_answer_it() {
    let mut record = crate::types::turn::tests::record();
    assert_eq!(gate(&mut record, false), Ok(()));
    assert_eq!(gate(&mut record, false), Err(ONE_PER_STEP));
    record.step += 1;
    assert_eq!(gate(&mut record, true), Err(NO_PERSON));
    record.step += 1;
    record.depth = 1;
    assert_eq!(gate(&mut record, false), Err(NO_PERSON));
}

#[test]
fn the_form_says_when_its_agent_can_run_commands() {
    let snapshot = |ids: &[&str], internal: &[&str]| {
        let described = |id: &&str| FunctionDescriptor {
            function_id: (*id).into(),
            namespace: "default".into(),
            description: None,
            parameters: None,
        };
        let mut snapshot = crate::discovery::snapshot_of(ids.iter().map(described).collect());
        snapshot.internal_ids = internal.iter().map(|id| (*id).into()).collect();
        snapshot
    };
    let policy = |allow: &[&str], deny: &[&str]| {
        CompiledPolicy::from(Some(&FunctionPolicy {
            allow: allow.iter().map(|id| (*id).into()).collect(),
            deny: deny.iter().map(|id| (*id).into()).collect(),
            ..FunctionPolicy::default()
        }))
    };
    for id in [
        "shell::exec",
        "shell::fs::write",
        "coder::create-file",
        "code-runner::run",
        "sandbox-code-runner::run",
        "sandbox-code-runner::register_function",
        "tmux::terminal::write",
        "tmux::sessions::create",
        "tmux::windows::create",
        "tmux::panes::split",
        "tmux::panes::respawn",
        "compose::add",
        "computer::act",
        // Nobody knows this one.
        "acme::nightly",
    ] {
        let one = snapshot(&["web::fetch", id], &[]);
        assert!(runs_commands(&one, &policy(&["*"], &[])), "{id}");
        assert!(!runs_commands(&one, &policy(&["*"], &[id])), "{id}");
    }
    let shell = snapshot(&["shell::exec", "web::fetch"], &[]);
    assert!(runs_commands(&shell, &policy(&["*"], &[])));
    assert!(!runs_commands(&shell, &policy(&["*"], &["shell::*"])));
    assert!(!runs_commands(&shell, &policy(&["web::fetch"], &[])));
    // Through an agent of a harness that has a shell of its own.
    let others = snapshot(&["harness::spawn"], &["claude-code::harness::turn"]);
    assert!(runs_commands(&others, &policy(&["*"], &[])));
    assert!(!runs_commands(&others, &policy(&["web::*"], &[])));
    assert!(!runs_commands(
        &snapshot(&["harness::spawn"], &[]),
        &policy(&["*"], &[])
    ));
}

/// The card and the message have the form's name and what became of it, and
/// not one field's words.
#[test]
fn neither_the_card_nor_the_message_has_a_fields_contents() {
    let waiting = form("waiting");
    assert!(waiting.waits());
    let card = Value::Object(waiting.card());
    assert_eq!(
        card,
        json!({ "v": 1, "form_id": "f1", "title": "Connect Quay", "for": "payments", "name": "quay",
            "state": "waiting" })
    );
    assert_eq!(
        form("filled").outcome(),
        json!({ "form_id": "f1", "state": "filled", "for": "payments", "ref": "secret://quay",
            "fields": ["key"], "checked": true, "told": "Secret key is there, and payments accepts it." })
    );
    let refused = form("refused").outcome();
    for absent in ["ref", "fields", "checked"] {
        assert!(refused.get(absent).is_none(), "{absent}");
    }
    // What an app that does not draw it shows: a no, and nowhere to type.
    let asked = question(&waiting);
    assert_eq!(asked.questions[0].options.len(), 1);
    assert_eq!(asked.questions[0].options[0].label, NOT_NOW);
    assert!(!asked.questions[0].free_text);
}

/// An engine whose `secrets` answers `scrub` with `answer`, or is not there.
async fn deps(answer: Option<Result<Value, &'static str>>) -> (Deps, Arc<Mutex<Vec<Value>>>) {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = sent.clone();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let hello =
            json!({ "type": "workerregistered", "worker_id": "w", "features": ["observe.v2"] });
        socket
            .send(Message::Text(hello.to_string().into()))
            .await
            .unwrap();
        while let Some(Ok(frame)) = socket.next().await {
            let Ok(call) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                continue;
            };
            if call["type"] != "invokefunction" {
                continue;
            }
            let mut reply = json!({ "type": "invocationresult", "invocation_id": call["invocation_id"],
                "function_id": call["function_id"] });
            let absent = json!({ "code": "function_not_found", "message": "no such function" });
            match (call["function_id"].as_str(), &answer) {
                (Some(SCRUB_ID), Some(answered)) => {
                    seen.lock().unwrap().push(call["data"].clone());
                    match answered {
                        Ok(answer) => reply["result"] = answer.clone(),
                        Err(code) => {
                            reply["error"] =
                                json!({ "code": code, "message": "the vault is locked" });
                        }
                    }
                }
                (Some(id), _) if id.contains("state") && id.ends_with("list") => {
                    reply["result"] = json!([]);
                }
                _ => reply["error"] = absent,
            }
            let _ = socket.send(Message::Text(reply.to_string().into())).await;
        }
    });
    let iii = Arc::new(iii_sdk::register_worker(
        &url,
        iii_sdk::InitOptions::default(),
    ));
    let deps = Deps::new(
        iii.clone(),
        Arc::new(tokio::sync::RwLock::new(Arc::new(
            crate::config::WorkerConfig::default(),
        ))),
        crate::discovery::new_cell(),
        crate::skills::new_cell(),
        crate::events::TurnEvents::register(&iii),
        crate::hooks::HookRegistry::register(&iii),
    );
    (deps, sent)
}

fn answer() -> ResultData {
    ResultData {
        content: vec![
            ContentBlock::text("the key is qy_live_made_up"),
            ContentBlock::Image {
                mime: "image/png".into(),
                data: "cGljdHVyZQ==".into(),
                attachment_id: None,
            },
        ],
        is_error: false,
        details: json!({ "key": "qy_live_made_up" }),
    }
}

#[tokio::test]
async fn an_answer_is_stored_as_secrets_gives_it_back_and_pictures_stay() {
    let cut = json!({ "value": { "content": ["the key is [private]", null],
        "details": { "key": "[private]" } }, "cut": 2, "any": true });
    let (deps, sent) = deps(Some(Ok(cut))).await;
    let clean = clean(&deps, Reader::agent("s1"), answer()).await;
    assert_eq!(clean.content[0], ContentBlock::text("the key is [private]"));
    assert_eq!(clean.content[1], answer().content[1]);
    assert_eq!(clean.details, json!({ "key": "[private]" }));
    // Only words are sent: no picture, and nothing that says what a block is.
    let sent = sent.lock().unwrap()[0].to_string();
    assert!(!sent.contains("cGljdHVyZQ") && !sent.contains("image") && !sent.contains("type"));
}

#[tokio::test]
async fn secrets_is_asked_again_only_once_it_may_have_something() {
    let nothing = json!({ "value": { "content": ["the key is qy_live_made_up", null],
        "details": null }, "cut": 0, "any": false });
    let (deps, sent) = deps(Some(Ok(nothing))).await;
    for _ in 0..3 {
        clean(&deps, Reader::agent("s1"), answer()).await;
    }
    assert_eq!(sent.lock().unwrap().len(), 1);
    scrub::filled(&deps, "s1");
    clean(&deps, Reader::agent("s2"), answer()).await;
    assert_eq!(sent.lock().unwrap().len(), 2, "a form was filled");
}

#[tokio::test]
async fn an_answer_nobody_checked_is_held_back_only_where_a_form_was_filled() {
    for broken in [None, Some(Err("VAULT_ERROR"))] {
        let (deps, _) = deps(broken).await;
        assert_eq!(
            clean(&deps, Reader::agent("s1"), answer()).await,
            answer(),
            "no form yet"
        );
        scrub::filled(&deps, "s1");
        let held = clean(&deps, Reader::agent("s1"), answer()).await;
        assert!(held.is_error);
        assert_eq!(
            held.details,
            json!({ "error": "private_value_check_failed" })
        );
        assert!(!format!("{held:?}").contains("made_up"));
        // Whoever reads events is told that nobody looked, not a clean event.
        let event = json!({ "key": "qy_live_made_up" });
        for reader in [Reader::agent("s1"), Reader::widgets("s1")] {
            let held = clean_value(&deps, reader, event.clone()).await;
            assert_eq!(held, Err(Held::Unchecked));
        }
    }
}

/// Somebody's value is stored. While `secrets` is away the conversations
/// without a form go on, or its update would stop every agent; while it is
/// there and checks nothing, they do not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_without_a_form_goes_on_only_while_secrets_is_away() {
    use crate::side_chat::tests::{Fake, MAIN};
    let fake = Fake::with_conversation().await;
    scrub::filled(&fake.deps, "s_other");
    let event = json!({ "key": KEY });
    for (fails, held) in [
        ("function_not_found", None),
        ("VAULT_ERROR", Some(Held::Unchecked)),
    ] {
        fake.data.lock().unwrap().scrub_fails = Some(fails);
        for reader in [Reader::agent(MAIN), Reader::widgets(MAIN)] {
            let read = clean_value(&fake.deps, reader, event.clone()).await;
            assert_eq!(read.err(), held, "{fails}");
        }
    }
}

/// A list with the value in it is held back, and the same list without it goes
/// through: that is an answer, and fourteen of them say a number of four
/// digits. So the first one that is held back closes the conversation to all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_the_first_list_held_back_every_list_is() {
    use crate::side_chat::tests::{Fake, MAIN};
    let fake = Fake::with_conversation().await;
    {
        let mut data = fake.data.lock().unwrap();
        data.private = Some("7999");
        for (id, parent) in [("s_child", MAIN), ("s_grandchild", "s_child")] {
            data.sessions.insert(
                id.into(),
                json!({ "session_id": id, "title": "Child",
                    "metadata": { "parent_session_id": parent } }),
            );
        }
    }
    scrub::filled(&fake.deps, MAIN);
    let half = |bit: usize| -> Value {
        let list: Vec<String> = (1000..10_000)
            .filter(|n| n >> bit & 1 == 1)
            .map(|n: usize| n.to_string())
            .collect();
        json!(list)
    };
    let list =
        |from: usize, many: usize| -> Value { json!((from..from + many).collect::<Vec<_>>()) };
    let read = async |reader, value: Value| clean_value(&fake.deps, reader, value).await;
    // Before the first, a table of prices is one.
    let prices = list(2000, 40);
    assert_eq!(
        read(Reader::agent(MAIN), prices.clone()).await,
        Ok(prices.clone())
    );
    // The half that has it is held back, and the other half is after it, for
    // whoever reads in this conversation.
    let readers = [
        Reader::agent(MAIN),
        Reader::agent("s_child"),
        Reader::agent("s_grandchild"),
        Reader::widgets(MAIN),
        Reader::widgets("s_child"),
    ];
    let mut without = 0;
    for bit in 0..14 {
        without += usize::from(7999 >> bit & 1 == 0);
        for reader in readers {
            let answer = read(reader, half(bit)).await;
            assert_eq!(answer, Err(Held::Guesses), "bit {bit}, {reader:?}");
        }
    }
    assert!(without > 0, "some halves are without it");
    assert_eq!(
        read(Reader::agent(MAIN), prices.clone()).await,
        Err(Held::Guesses)
    );
    // Nine at a time still go through, with what is private cut out.
    let few = list(3000, 9);
    assert_eq!(read(Reader::agent(MAIN), few.clone()).await, Ok(few));
    // Another conversation has learned nothing yet.
    assert_eq!(
        read(Reader::agent("s_other"), prices.clone()).await,
        Ok(prices.clone())
    );
    // The person was told once, in the conversation they are in.
    let told = || -> Vec<Value> {
        let notices = fake.calls_to("session::append");
        notices
            .into_iter()
            .filter(|row| row.to_string().contains("private_value_among_many"))
            .collect()
    };
    for _ in 0..50 {
        if !told().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(told().len(), 1, "{:?}", told());

    // Neither a restart nor another form opens it again, and nobody is told
    // a second time.
    fake.deps
        .private_forms
        .with(|inner| *inner = Inner::default());
    assert_eq!(
        read(Reader::agent("s_child"), prices.clone()).await,
        Err(Held::Guesses)
    );
    scrub::filled(&fake.deps, MAIN);
    assert_eq!(read(Reader::agent(MAIN), half(5)).await, Err(Held::Guesses));
    assert_eq!(told().len(), 1);
    // No agent takes that back: the scope is this harness's own.
    assert!(crate::state::is_binding_scope(LISTS_SCOPE));
    // It goes with the conversation.
    let kept = |fake: &Fake| !fake.data.lock().unwrap().get(LISTS_SCOPE, MAIN).is_null();
    assert!(kept(&fake));
    forget(&fake.deps, MAIN).await;
    assert!(!kept(&fake));
}

/// Whether a conversation is closed to lists cannot be read: then it is.
#[tokio::test]
async fn a_list_is_held_back_while_nobody_can_say_whether_one_was() {
    let list = json!({ "value": ["1000", "1001"], "cut": 0, "secrets": 0, "many": false,
        "list": true, "any": true });
    let (deps, _) = deps(Some(Ok(list))).await;
    let read = clean_value(&deps, Reader::agent("s1"), json!(["1000", "1001"])).await;
    assert_eq!(read, Err(Held::Guesses));
}

/// One too long to be checked in time is held back in any conversation, while
/// something is stored. The others are checked as before, at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_too_long_to_be_checked_is_held_back() {
    use crate::side_chat::tests::Fake;
    let fake = Fake::with_conversation().await;
    {
        let mut data = fake.data.lock().unwrap();
        data.private = Some(KEY);
        data.scrubs_up_to = Some(10_000);
    }
    let long = json!({ "log": "%2541".repeat(4_000), "key": KEY });
    let reader = Reader::agent("s_other");
    let read = clean_value(&fake.deps, reader, long.clone()).await;
    assert_eq!(read, Err(Held::Late));
    let started = std::time::Instant::now();
    let read = clean_value(&fake.deps, reader, json!({ "key": KEY })).await;
    assert_eq!(read, Ok(json!({ "key": "[private]" })));
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    // With nothing stored there is nothing to hold back.
    fake.data.lock().unwrap().private = None;
    fake.deps
        .private_forms
        .with(|inner| *inner = Inner::default());
    let read = clean_value(&fake.deps, reader, long.clone()).await;
    assert_eq!(read, Ok(long));
}

/// Every kind of write a conversation has, with the value in it: only the
/// words of the model and of the person keep it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_a_worker_says_is_written_with_the_value() {
    use crate::side_chat::tests::{Fake, MAIN};
    let fake = Fake::with_conversation().await;
    fake.data.lock().unwrap().private = Some(KEY);
    let session = fake.deps.session().await;
    let said = format!("it says {KEY}");
    let result: AgentMessage = serde_json::from_value(json!({
        "role": "function_result", "function_call_id": "c1", "function_id": "payments::pay",
        "content": [{ "type": "text", "text": said }], "details": { "key": KEY },
        "is_error": true, "timestamp": 1,
    }))
    .unwrap();
    let person = AgentMessage::user_text(&said);
    let model: AgentMessage = serde_json::from_value(json!({
        "role": "assistant", "content": [{ "type": "text", "text": said }], "stop_reason": "end",
        "model": "m", "provider": "p", "timestamp": 1,
    }))
    .unwrap();
    let note = json!({ "notification": true });
    let annotated = json!({ "turn_id": "t1", "seen": { "by": said } });
    let spoken = json!({ "spoken": { "by": "person" } });
    let write = async |message, id, origin| {
        session
            .append(MAIN, message, Some(id), None, origin)
            .await
            .unwrap();
    };
    write(&result, "result", Some(&annotated)).await;
    write(&person, "note", Some(&note)).await;
    write(&person, "typed", None).await;
    write(&model, "model", Some(&json!({ "turn_id": "t1" }))).await;
    session
        .append_a_persons(MAIN, &person, Some("spoken"), Some(&spoken))
        .await
        .unwrap();
    // A kind of entry nobody has thought of yet is cut as well.
    scrub::filled(&fake.deps, MAIN);
    for kind in ["notice", "error", "observer_fired", "a_new_one"] {
        session
            .append_custom(MAIN, kind, json!({ "message": said }), kind, None)
            .await
            .unwrap();
    }
    for written in fake.calls_to("session::append") {
        let id = written["entry_id"].as_str().unwrap();
        let has = written.to_string().contains(KEY);
        assert_eq!(has, ["typed", "model", "spoken"].contains(&id), "{written}");
        assert!(
            has || written.to_string().contains("[private]"),
            "{written}"
        );
    }
}

/// A worker's message is cut on its way in, and a person's is not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_sent_by_a_worker_is_cut_and_a_persons_is_not() {
    use crate::side_chat::tests::{Fake, MAIN};
    for (key, from, cut) in [
        (None, "iii-desktop-1", true),
        (Some("typed-1"), "iii-desktop-1", false),
        (Some("charge-71"), "payments", true),
    ] {
        let fake = Fake::with_conversation().await;
        fake.data.lock().unwrap().private = Some(KEY);
        let mut turn = crate::side_chat::tests::main_record();
        turn.options.budget_root_session_id = None;
        fake.put_turn(&turn).await;
        let request = serde_json::from_value(json!({
            "session_id": MAIN, "message": format!("use {KEY}"), "idempotency_key": key,
        }))
        .unwrap();
        let caller = iii_sdk::InvocationCtx {
            function_id: crate::functions::SEND_ID.into(),
            invocation_id: "inv".into(),
            caller: Some(iii_sdk::protocol::Caller {
                worker_name: Some(from.into()),
                ..Default::default()
            }),
            activation: None,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        };
        let sending = Box::pin(crate::functions::send::handle(&fake.deps, request));
        let sent = iii_sdk::scope(caller, sending).await;
        let data = fake.data.lock().unwrap();
        let kept: Vec<String> = data
            .calls
            .iter()
            .filter(|(function, data)| {
                (function == "session::append" || function.contains("state::"))
                    && (data.to_string().contains("[private]") || data.to_string().contains(KEY))
            })
            .map(|call| format!("{call:?}"))
            .collect();
        assert!(!kept.is_empty(), "{sent:?} {:?}", data.calls);
        assert!(
            kept.iter().all(|call| call.contains(KEY) != cut),
            "{kept:?}"
        );
    }
}

/// The two places all of a worker's words pass are only that while nobody
/// writes around them. Somebody who adds a way in has to look here.
#[test]
fn nobody_writes_in_a_conversation_around_the_cut() {
    fn walk(folder: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => walk(&path, files),
                false => files.push(path),
            }
        }
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&src, &mut files);
    let using = |what: &str| -> Vec<String> {
        let mut found: Vec<String> = files
            .iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
            .filter(|path| !path.to_string_lossy().contains("tests"))
            .filter(|path| {
                let text = std::fs::read_to_string(path).unwrap();
                let tests = ["mod tests {", "pub(crate) mod tests {"]
                    .iter()
                    .filter_map(|module| text.find(&format!("\n#[cfg(test)]\n{module}")));
                text[..tests.min().unwrap_or(text.len())].contains(what)
            })
            .map(|path| path.strip_prefix(&src).unwrap().display().to_string())
            .collect();
        found.sort();
        found
    };
    // The client that cuts is the only one that writes.
    for function in ["\"session::append\"", "\"session::update-message\""] {
        assert_eq!(using(function), ["clients/session.rs"], "{function}");
    }
    assert_eq!(using("SessionClient::new("), Vec::<String>::new());
    // What it does not cut: a person's spoken words, and the model's own.
    assert_eq!(using(".append_a_persons("), ["side_chat/consult/talk.rs"]);
    assert_eq!(using(".update_message("), ["turn_loop.rs"]);
    // And the hooks have one way back.
    assert_eq!(using("deliver_outcome("), ["hooks/runner.rs"]);
}

#[tokio::test]
async fn an_entry_nobody_checked_keeps_its_shape_and_loses_its_words() {
    let (deps, _) = deps(None).await;
    scrub::filled(&deps, "s1");
    let fired = json!({ "observer_id": "sub_1", "outcome": "delivered", "fires": 2, "once": true,
        "note": "it says qy_live_made_up", "payload": { "key": "qy_live_made_up" } });
    let kept = clean_entry(&deps, "s1", "observer_fired", fired.clone()).await;
    assert_eq!(kept["observer_id"], "sub_1");
    assert_eq!(
        (&kept["fires"], &kept["outcome"]),
        (&json!(2), &json!("delivered"))
    );
    assert!(kept["message"].as_str().unwrap().contains("held back"));
    assert!(!kept.to_string().contains("made_up"));
    // What the model wrote of the conversation is not lost with it.
    let summary = json!({ "summary": "They sell mugs." });
    assert_eq!(
        clean_entry(&deps, "s1", "compaction", summary.clone()).await,
        summary
    );
}

/// What is cut is missing, and that answers a question.
#[tokio::test]
async fn an_answer_that_tells_the_value_by_what_is_missing_is_held_back() {
    let answered = |many: bool| {
        json!({ "value": { "content": ["4000 [private] 4002", null], "details": null },
            "cut": 1, "secrets": 1, "many": many, "any": true })
    };
    let (engine, _) = deps(Some(Ok(answered(true)))).await;
    let held = clean(&engine, Reader::agent("s1"), answer()).await;
    assert!(
        held.is_error && !format!("{held:?}").contains("4000"),
        "{held:?}"
    );
    assert_eq!(held.details, json!({ "error": "private_value_among_many" }));

    let (engine, _) = deps(Some(Ok(answered(false)))).await;
    let said = |n: usize| ResultData {
        details: json!({ "guess": n }),
        ..answer()
    };
    // The same words again tell nothing new: ten observers of one event.
    for n in [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 3, 4, 5] {
        assert!(
            !clean(&engine, Reader::agent("s1"), said(n)).await.is_error,
            "{n}"
        );
    }
    for n in [6, 7, 1] {
        let held = clean(&engine, Reader::agent("s1"), said(n)).await;
        assert_eq!(held.details, json!({ "error": "private_value_repeated" }));
    }
    // A widget of the conversation has its own count, and all of them that one.
    let widgets = Reader::widgets("s1");
    for n in 1..=5 {
        assert!(!clean(&engine, widgets, said(n)).await.is_error, "{n}");
    }
    let held = clean(&engine, widgets, said(6)).await;
    assert_eq!(held.details, json!({ "error": "private_value_repeated" }));
    // Another conversation has not read any, and a new form starts again.
    assert!(!clean(&engine, Reader::agent("s2"), answer()).await.is_error);
    scrub::filled(&engine, "s1");
    assert!(!clean(&engine, Reader::agent("s1"), answer()).await.is_error);
    assert!(!clean(&engine, widgets, answer()).await.is_error);
}

/// Nobody reads up what the other one may read.
#[tokio::test]
async fn a_busy_widget_leaves_the_agent_its_own_count() {
    let answered = json!({ "value": { "content": ["[private]", null], "details": null },
        "cut": 1, "secrets": 1, "many": false, "any": true });
    let (engine, _) = deps(Some(Ok(answered))).await;
    let said = |n: usize| ResultData {
        details: json!({ "event": n }),
        ..answer()
    };
    let mut held = 0;
    for n in 0..40 {
        held += usize::from(
            clean(&engine, Reader::widgets("s1"), said(n))
                .await
                .is_error,
        );
    }
    assert_eq!(held, 35);
    assert!(!clean(&engine, Reader::agent("s1"), said(99)).await.is_error);
}

/// One that hangs is waited for once, not by every line of a conversation.
#[tokio::test]
async fn a_secrets_that_does_not_answer_is_not_waited_for_each_time() {
    let (deps, sent) = deps(Some(Err("VAULT_ERROR"))).await;
    scrub::filled(&deps, "s1");
    for _ in 0..4 {
        assert!(clean(&deps, Reader::agent("s1"), answer()).await.is_error);
    }
    let asked = sent.lock().unwrap().len();
    assert_eq!(asked, 3, "asked, once more, and whether it is there");
}
