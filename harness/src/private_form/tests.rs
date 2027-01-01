use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::ask::CardRequest;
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
        let none = policy(&["*"], &[id, crate::tell::TELL_ID]);
        assert!(!runs_commands(&one, &none), "{id}");
        // An agent of another chat may run it, and this one can ask it to.
        assert!(runs_commands(&one, &policy(&["*"], &[id])), "{id}");
    }
    let shell = snapshot(&["shell::exec", "web::fetch"], &[]);
    assert!(runs_commands(&shell, &policy(&["*"], &[])));
    let no_shell = policy(&["*"], &["shell::*", "harness::tell"]);
    assert!(!runs_commands(&shell, &no_shell));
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
                (Some(id), _) if id.contains("state") => reply["result"] = Value::Null,
                (Some("engine::functions::info"), _) => {
                    let mut one = json!({ "function_id": call["data"]["function_ids"][0] });
                    if answer.is_none() {
                        one["error"] = json!("not_found");
                    }
                    reply["result"] = json!({ "functions": [one] });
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

/// The list of the engine's functions that this harness keeps is one of before
/// `secrets` came back.
async fn the_list_is_old(fake: &crate::side_chat::tests::Fake) {
    let old = FunctionDescriptor {
        function_id: "state::get".into(),
        namespace: "default".into(),
        description: None,
        parameters: None,
    };
    crate::discovery::apply(&fake.deps.functions, vec![old]).await;
    assert!(fake.deps.function_known_absent(SCRUB_ID).await);
}

/// Only the engine says that `secrets` is away. While the list that the harness
/// keeps is an old one, while `secrets` refuses, when it goes in between, and
/// when the engine doesn't say, no conversation gets a value that nobody cut.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_engine_says_that_secrets_is_away() {
    use crate::side_chat::tests::{Fake, MAIN};
    const INFO: &str = "engine::functions::info";
    let said = || json!(format!("Paid with {KEY}."));
    for (what, fails, engine_hangs) in [
        ("it answers", None, false),
        ("the vault is closed", Some("VAULT_ERROR"), false),
        ("gone when it is asked", Some("NOT_FOUND"), false),
        ("it takes too long", Some("TIMEOUT"), false),
        ("the engine doesn't say", None, true),
    ] {
        for old in [true, false] {
            for id in [MAIN, "s_other"] {
                let what = format!("{what}, old list {old}, {id}");
                let fake = Fake::with_conversation().await;
                ready(&fake, id).await;
                {
                    let mut data = fake.data.lock().unwrap();
                    data.private = Some(KEY);
                    data.scrub_fails = fails;
                    if engine_hangs {
                        data.silent.insert(INFO.into());
                    }
                }
                scrub::filled(&fake.deps, MAIN);
                if old {
                    the_list_is_old(&fake).await;
                }
                let read = clean_value(&fake.deps, Reader::agent(id), said()).await;
                let answers = fails.is_none() && !(engine_hangs && old);
                match answers {
                    true => assert_eq!(read, Ok(json!("Paid with [private].")), "{what}"),
                    false => assert_eq!(read, Err(Held::Unchecked), "{what}"),
                }
                if answers {
                    assert_eq!(notices_in(&fake, id), Vec::<String>::new(), "{what}");
                }
            }
        }
    }
    // It refused, and is gone when it is asked again: that is no update.
    let fake = Fake::with_conversation().await;
    ready(&fake, "s_other").await;
    fake.data.lock().unwrap().private = Some(KEY);
    fake.data.lock().unwrap().scrub_fails = Some("VAULT_ERROR");
    scrub::filled(&fake.deps, MAIN);
    let goes = async {
        until(|| !fake.calls_to(SCRUB_ID).is_empty()).await;
        fake.data.lock().unwrap().scrub_fails = Some("function_not_found");
    };
    let read = clean_value(&fake.deps, Reader::agent("s_other"), said());
    let (read, ()) = tokio::join!(read, goes);
    assert_eq!(read, Err(Held::Unchecked));

    // While it is away who filled no form goes on. It isn't called, which would
    // be an error each time, and the engine is asked for one function, not all.
    the_list_is_old(&fake).await;
    fake.data.lock().unwrap().calls.clear();
    for _ in 0..5 {
        let read = clean_value(&fake.deps, Reader::agent("s_other"), json!("Paid.")).await;
        assert_eq!(read, Ok(json!("Paid.")));
    }
    let read = clean_value(&fake.deps, Reader::agent(MAIN), json!("Paid.")).await;
    assert_eq!(read, Err(Held::Unchecked));
    for function in [SCRUB_ID, "engine::functions::list"] {
        assert_eq!(fake.calls_to(function).len(), 0, "{function}");
    }
    assert_eq!(fake.calls_to(INFO).len(), 6);
}

/// An engine that never had `secrets` is asked once, before the first turn: no
/// message asks again, and no round that a worker or the clock begins. One that
/// gets it in the middle of a conversation, with a value in it, says so ahead of
/// the first answer that can have the value, which is cut with nothing between the
/// two: also when what listens to the engine is behind (`behind`). The log, which
/// asks nobody, hears it from that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_engine_without_secrets_is_asked_once_and_heard_when_it_comes() {
    use crate::side_chat::tests::{Fake, MAIN};
    for behind in [true, false] {
        let fake = Fake::with_conversation().await;
        fake.data.lock().unwrap().scrub_fails = Some("function_not_found");
        the_list_is_old(&fake).await;
        at_start(&Arc::new(fake.deps.clone())).await;
        let said = || json!(format!("Paid with {KEY}."));
        for _ in 0..10 {
            let read = clean_value(&fake.deps, Reader::agent(MAIN), said()).await;
            assert_eq!(read, Ok(said()));
            reconcile(&fake.deps).await;
            away::round(&fake.deps, 1_000).await;
        }
        // Whether it is there, and whether its observer waits for that.
        for asked in ["engine::functions::info", "engine::observers::get"] {
            assert_eq!(fake.calls_to(asked).len(), 1, "{asked}");
        }
        // The SDK calls every listener on one thread.
        let (goes_on, waits) = std::sync::mpsc::channel::<()>();
        let waits = Mutex::new(waits);
        let _held = behind.then(|| {
            let hold = move |_| _ = waits.lock().unwrap().recv();
            fake.deps.iii.on_engine_supports_observe(hold)
        });
        {
            let mut data = fake.data.lock().unwrap();
            (data.scrub_fails, data.private) = (None, Some(KEY));
            data.says = vec![json!({ "state": "active" })];
        }
        let answer = reads(&fake).await;
        assert_eq!(answer, said());
        let never = || {
            let known = fake.deps.private_forms.with(|inner| inner.known);
            matches!(known, Known::Never { .. })
        };
        if !behind {
            until(|| !never()).await;
            // It is there, and not all of its functions yet.
            let fails = |with| fake.data.lock().unwrap().scrub_fails = with;
            fails(Some("function_not_found"));
            reconcile(&fake.deps).await;
            fails(None);
        }
        assert_eq!(never(), behind);
        let read = clean_value(&fake.deps, Reader::agent(MAIN), answer).await;
        assert_eq!(read, Ok(json!("Paid with [private].")));
        drop(goes_on);
    }
}

/// An answer of a worker, which has the value in it.
async fn reads(fake: &crate::side_chat::tests::Fake) -> Value {
    let reads = iii_sdk::protocol::CallRequest {
        function_id: "payments::reads".into(),
        payload: json!({}),
        action: None,
        timeout_ms: Some(5_000),
    };
    fake.deps.iii.call(reads).await.unwrap()
}

/// An observer that is `pending` says nothing of whether `secrets` is there, but
/// for the one reason of the engine. While it has no answer yet, and while
/// `secrets` has yet to take the observer in, nothing is believed and each message
/// asks. So the value is cut that comes with a `secrets` of which nobody heard.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_an_engine_that_says_that_nobody_hosts_it_is_believed() {
    use crate::side_chat::tests::{Fake, MAIN};
    for what in ["no answer yet", "not taken in yet"] {
        let fake = Fake::with_conversation().await;
        {
            let mut data = fake.data.lock().unwrap();
            data.scrub_fails = Some("function_not_found");
            match what {
                "no answer yet" => _ = data.silent.insert("observe".into()),
                _ => data.not_taken = true,
            }
        }
        the_list_is_old(&fake).await;
        at_start(&Arc::new(fake.deps.clone())).await;
        assert_eq!(fake.calls_to("engine::observers::get").len(), 1, "{what}");
        assert!(!fake.deps.private_forms.never_here(), "{what}");
        {
            let mut data = fake.data.lock().unwrap();
            (data.scrub_fails, data.private) = (None, Some(KEY));
        }
        let read = clean_value(&fake.deps, Reader::agent(MAIN), reads(&fake).await).await;
        assert_eq!(read, Ok(json!("Paid with [private].")), "{what}");
    }
}

/// A `secrets` that went and comes again is heard as it registers, before it takes
/// the observer in: all that the engine says then is that the reason is gone. It is
/// heard by what the connection brought, also while what listens to it is behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secrets_that_comes_again_is_heard_before_it_takes_the_observer_in() {
    use crate::side_chat::tests::{Fake, MAIN};
    for behind in [true, false] {
        let fake = Fake::with_conversation().await;
        let forms = &fake.deps.private_forms;
        fake.data.lock().unwrap().scrub_fails = Some("function_not_found");
        the_list_is_old(&fake).await;
        at_start(&Arc::new(fake.deps.clone())).await;
        let gone = json!({ "state": "pending", "reason":
            { "code": crate::observers::OWNER_UNAVAILABLE, "message": "" } });
        fake.data.lock().unwrap().says = vec![json!({ "state": "active" }), gone];
        reads(&fake).await;
        let never = || forms.with(|inner| matches!(inner.known, Known::Never { .. }));
        until(|| !never()).await;
        scrub::probe(&fake.deps).await;
        // It said by itself that nobody hosts it: that is not asked again.
        assert!(forms.never_here());
        assert_eq!(fake.calls_to("engine::observers::get").len(), 1);

        let (goes_on, waits) = std::sync::mpsc::channel::<()>();
        let waits = Mutex::new(waits);
        let _held = behind.then(|| {
            let hold = move |_| _ = waits.lock().unwrap().recv();
            fake.deps.iii.on_engine_supports_observe(hold)
        });
        {
            let mut data = fake.data.lock().unwrap();
            (data.scrub_fails, data.private) = (None, Some(KEY));
            data.says = vec![json!({ "state": "pending" })];
        }
        let answer = reads(&fake).await;
        assert!(!forms.never_here());
        if !behind {
            // What asks nobody, as the log, goes by this.
            until(|| !never()).await;
            assert!(!never());
        }
        let read = clean_value(&fake.deps, Reader::agent(MAIN), answer).await;
        assert_eq!(read, Ok(json!("Paid with [private].")));
        drop(goes_on);
    }
}

/// What an engine said is over with the connection: the next one may be another
/// engine, with a `secrets` in it. Its first answer has the value in it, ahead of
/// anything that it says of itself, and is cut. One that has no `secrets` either is
/// asked once more, and no more than that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_engine_that_restarts_is_asked_again() {
    use crate::side_chat::tests::{Fake, MAIN, RESTARTS};
    let said = || json!(format!("Paid with {KEY}."));
    for there in [true, false] {
        let fake = Fake::with_conversation().await;
        fake.data.lock().unwrap().scrub_fails = Some("function_not_found");
        the_list_is_old(&fake).await;
        at_start(&Arc::new(fake.deps.clone())).await;
        assert!(fake.deps.private_forms.never_here());
        let call = |function: &str, timeout_ms| {
            fake.deps.iii.call(iii_sdk::protocol::CallRequest {
                function_id: function.into(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(timeout_ms),
            })
        };
        _ = call(RESTARTS, 100).await;
        until(|| fake.deps.iii.engine_supports_observe().is_none()).await;
        if there {
            let mut data = fake.data.lock().unwrap();
            data.scrub_fails = None;
            data.private = Some(KEY);
        }
        let answer = call("payments::reads", 10_000).await.unwrap();
        assert!(!fake.deps.private_forms.never_here());
        if there {
            let read = clean_value(&fake.deps, Reader::agent(MAIN), said()).await;
            assert_eq!((answer, read), (said(), Ok(json!("Paid with [private]."))));
            // That something is stored is no word of the engine, and stays known.
            _ = call(RESTARTS, 100).await;
            until(|| fake.deps.iii.engine_supports_observe().is_none()).await;
            call("payments::reads", 10_000).await.unwrap();
            let known = fake.deps.private_forms.with(|inner| inner.known);
            assert!(matches!(known, Known::Some), "{known:?}");
            continue;
        }
        until(|| fake.deps.iii.engine_supports_observe().is_some()).await;
        for _ in 0..10 {
            reconcile(&fake.deps).await;
            let read = clean_value(&fake.deps, Reader::agent(MAIN), said()).await;
            assert_eq!(read, Ok(said()));
        }
        assert_eq!(fake.calls_to("engine::functions::info").len(), 2);
    }
}

/// The start waits two seconds, and no longer, for an engine that does not answer
/// and for a state that does not. Nothing is believed then: each message asks.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_engine_holds_up_neither_the_start_nor_the_question() {
    use crate::side_chat::tests::{Fake, MAIN};
    const INFO: &str = "engine::functions::info";
    for silent in [INFO, "harness::state::get"] {
        let fake = Fake::with_conversation().await;
        the_list_is_old(&fake).await;
        fake.data.lock().unwrap().silent.insert(silent.into());
        // The state may take far longer than the start does.
        let mut cfg = (*fake.deps.cfg().await).clone();
        cfg.session_timeout_ms = 10_000;
        *fake.deps.config.write().await = Arc::new(cfg);
        let began = std::time::Instant::now();
        at_start(&Arc::new(fake.deps.clone())).await;
        let took = began.elapsed().as_millis() as u64;
        assert!(took < THERE_IN_MS + 500, "{silent}: {took} ms");
        {
            let mut data = fake.data.lock().unwrap();
            data.silent.clear();
            data.private = Some(KEY);
        }
        let asked = fake.calls_to(INFO).len();
        let said = json!(format!("Paid with {KEY}."));
        let read = clean_value(&fake.deps, Reader::agent(MAIN), said).await;
        assert_eq!(read, Ok(json!("Paid with [private].")), "{silent}");
        assert_eq!(fake.calls_to(INFO).len(), asked + 1, "{silent}");
    }
}

/// What `secrets` says of a form before the rounds begin is kept for the first
/// one: its agent would go on before turns can run. That something is stored counts
/// at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_form_is_settled_once_the_rounds_begin() {
    use crate::side_chat::tests::Fake;
    let fake = Fake::with_conversation().await;
    let deps = Arc::new(fake.deps.clone());
    at_start(&deps).await;
    let event = crate::observed::envelope(
        ON_CHANGED_FN,
        json!({ "form_id": "f1", "session_id": "s1", "state": "filled", "kept": true }),
    );
    let tell = async || {
        let told = iii_sdk::protocol::CallRequest {
            function_id: ON_FORM_ID.into(),
            payload: event.clone(),
            action: None,
            timeout_ms: Some(5_000),
        };
        _ = fake.deps.iii.call(told).await;
    };
    let inner = |change: fn(&mut Inner) -> bool| deps.private_forms.with(change);
    inner(|inner| inner.waiting.insert("f1".into(), "s1".into()).is_none());
    tell().await;
    assert!(inner(|inner| matches!(inner.known, Known::Some)));
    assert!(inner(|inner| inner.waiting.contains_key("f1")));
    inner(|inner| std::mem::replace(&mut inner.started, true));
    tell().await;
    assert!(inner(|inner| inner.waiting.is_empty()));
}

/// Who restarts this harness while `secrets` does not answer, or both of them,
/// opens nothing by it: that something is stored was kept before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_does_not_forget_that_something_is_stored() {
    use crate::side_chat::tests::{Fake, MAIN};
    let said = || json!(format!("Paid with {KEY}."));
    let kept = |fake: &Fake| fake.data.lock().unwrap().get(AWAY_SCOPE, "secrets");
    // How it was known: a form was filled, an answer was held back, the clock
    // came round, or an answer had been cut.
    for known in ["filled", "held back", "asked", "cut"] {
        for secrets_too in [false, true] {
            let what = format!("{known}, secrets restarted {secrets_too}");
            let fake = Fake::with_conversation().await;
            for id in [MAIN, "s_other"] {
                ready(&fake, id).await;
            }
            fake.data.lock().unwrap().private = Some(KEY);
            let fails = |code: Option<&'static str>| fake.data.lock().unwrap().scrub_fails = code;
            let read = async || clean_value(&fake.deps, Reader::agent("s_other"), said()).await;
            if known != "cut" {
                scrub::filled(&fake.deps, MAIN);
            }
            match known {
                "held back" => {
                    fails(Some("VAULT_ERROR"));
                    assert_eq!(read().await, Err(Held::Unchecked), "{what}");
                    // The clock did not come round.
                    until(|| kept(&fake)["outages"][0]["everybody"] == true).await;
                    assert_eq!(kept(&fake)["outages"][0]["everybody"], true, "{what}");
                }
                "asked" => away::round(&fake.deps, 1_000).await,
                "cut" => assert!(read().await.is_ok(), "{what}"),
                _ => {}
            }
            until(|| kept(&fake)["holds"] == true).await;
            restarts(&fake.deps).await;
            let expected = match secrets_too {
                true => {
                    fails(None);
                    the_list_is_old(&fake).await;
                    Ok(json!("Paid with [private]."))
                }
                false => {
                    fails(Some("VAULT_ERROR"));
                    Err(Held::Unchecked)
                }
            };
            assert_eq!(read().await, expected, "{what}");
        }
    }
    // It said since that it holds nothing: nobody is held up for it.
    let fake = Fake::with_conversation().await;
    let read = async || clean_value(&fake.deps, Reader::agent("s_other"), json!("Paid.")).await;
    fake.data.lock().unwrap().private = Some(KEY);
    read().await.unwrap();
    until(|| kept(&fake)["holds"] == true).await;
    fake.data.lock().unwrap().private = None;
    read().await.unwrap();
    until(|| kept(&fake).is_null()).await;
    restarts(&fake.deps).await;
    fake.data.lock().unwrap().scrub_fails = Some("VAULT_ERROR");
    assert_eq!(read().await, Ok(json!("Paid.")));
    // One that nobody can make out may say that it does.
    restarts(&fake.deps).await;
    let key = (AWAY_SCOPE.to_owned(), "secrets".to_owned());
    fake.data.lock().unwrap().state.insert(key, json!("?"));
    assert_eq!(read().await, Err(Held::Unchecked));
}

/// How often this harness wrote what a restart must not forget.
fn writes(fake: &crate::side_chat::tests::Fake) -> usize {
    let data = fake.data.lock().unwrap();
    let ours = data.calls.iter().filter(|(_, p)| p["scope"] == AWAY_SCOPE);
    ours.filter(|(id, _)| id.ends_with("set")).count()
}

/// A form is filled while the state still takes that nothing is stored. Compared with
/// what it had before that, there is nothing new to write.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_changes_while_it_is_written_is_written_too() {
    use crate::side_chat::tests::{Fake, MAIN};
    let fake = Fake::with_conversation().await;
    ready(&fake, MAIN).await;
    scrub::filled(&fake.deps, MAIN);
    until(|| writes(&fake) == 1).await;
    settled(&fake.deps).await;
    {
        // The state answers once this is let go.
        let _busy = fake.data.lock().unwrap();
        let now = scrub::asked(&fake.deps);
        assert!(scrub::learn(&fake.deps, &json!({ "any": false }), now));
        std::thread::sleep(std::time::Duration::from_millis(100));
        scrub::filled(&fake.deps, MAIN);
    }
    until(|| writes(&fake) == 3).await;
    assert_eq!(writes(&fake), 3);
    let kept = fake.data.lock().unwrap().get(AWAY_SCOPE, "secrets");
    assert_eq!(kept["holds"], true);
}

/// `secrets` holds nothing by its last word, and then something changed in it: nobody
/// knows. What the state got meanwhile is then the last thing known, and not taken back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_state_has_counts_as_soon_as_it_is_written() {
    use crate::side_chat::tests::{Fake, MAIN};
    let fake = Fake::with_conversation().await;
    ready(&fake, MAIN).await;
    assert!(away::read(&fake.deps).await);
    {
        let _busy = fake.data.lock().unwrap();
        scrub::filled(&fake.deps, MAIN);
        std::thread::sleep(std::time::Duration::from_millis(100));
        let now = scrub::asked(&fake.deps);
        assert!(scrub::learn(&fake.deps, &json!({ "any": false }), now));
        scrub::changed(&fake.deps, false);
    }
    until(|| writes(&fake) > 0).await;
    settled(&fake.deps).await;
    let known = (fake.deps.private_forms).with(|inner| matches!(inner.known, Known::Some));
    let kept = fake.data.lock().unwrap().get(AWAY_SCOPE, "secrets");
    assert_eq!((known, &kept["holds"]), (true, &json!(true)));
}

/// A person has just given `secrets` a value.
pub(crate) fn stores_one(deps: &Deps) {
    (deps.private_forms).with(|inner| inner.know(Known::Some));
}

/// That something changed in `secrets` is no word that it holds nothing.
#[tokio::test]
async fn a_change_in_secrets_leaves_what_it_holds_known() {
    for (kept, code) in [(true, None), (false, Some(Held::Unchecked))] {
        let (deps, _) = deps(Some(Err("VAULT_ERROR"))).await;
        let read = async || clean_value(&deps, Reader::agent("s2"), json!("Paid.")).await;
        assert_eq!(read().await, Ok(json!("Paid.")), "nothing is known yet");
        if code.is_some() {
            stores_one(&deps);
        }
        scrub::changed(&deps, kept);
        assert_eq!(read().await, Err(Held::Unchecked), "kept {kept}");
    }
}

/// A list with the value in it is held back, and the same list without it goes
/// through: that is an answer, and a few of them say the number. So the first
/// one that is held back closes the conversation to all.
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
    restarts(&fake.deps).await;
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
    restarts(&fake.deps).await;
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

/// A chat whose agent writes to another, or stops it, is named there with its
/// title: kept with the message and read by that chat's model. A person may
/// have begun the first with the key they stored later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_is_named_to_another_without_the_value_in_its_title() {
    use crate::calling_chat::{Sender, of_call};
    use crate::side_chat::tests::{Fake, MAIN};
    let fake = Fake::with_conversation().await;
    ready(&fake, MAIN).await;
    scrub::filled(&fake.deps, "s_caller");
    let agent = fake.deps.engine().await.for_agent_call();
    let named = async |title: &str, fails: Option<&'static str>| {
        {
            let mut data = fake.data.lock().unwrap();
            (data.private, data.scrub_fails) = (Some(KEY), fails);
            let caller = json!({ "session_id": "s_caller", "title": title, "metadata": {} });
            data.sessions.insert("s_caller".into(), caller);
        }
        let sender = of_call(&fake.deps, &agent, "s_caller", Some(MAIN)).await;
        sender.unwrap()
    };
    let first = named(&format!("Pay with {KEY}"), None).await;
    assert_eq!(first.title.as_deref(), Some("Pay with [private]"));
    // Half of it, where the title is shortened, would be left.
    let long = named(&format!("{} {KEY}", "x".repeat(190)), None).await;
    assert!(!long.title.unwrap().contains("qy_"));

    let request = json!({ "session_id": MAIN, "message": "Look at it", "model": "m",
        "provider": "p" });
    let request = serde_json::from_value(request).unwrap();
    let (deps, by) = (&fake.deps, Some(first.clone()));
    let sent = crate::functions::send::handle_from_invoke(deps, request, "s_caller", false, by);
    Box::pin(sent).await.unwrap();
    let rows = fake.calls_to("session::append");
    let row = rows.iter().find(|row| !row["sender"].is_null()).unwrap();
    assert_eq!(row["sender"]["title"], "Pay with [private]");
    {
        let data = fake.data.lock().unwrap();
        let asks = "secrets::form::scrub";
        let mut others = (data.calls.iter()).filter(|(function, _)| function != asks);
        let told = others.find(|(_, sent)| sent.to_string().contains(KEY));
        assert!(told.is_none(), "{told:?}");
    }

    // Nobody can check it: the chat is named all the same, and at once.
    let unchecked = named("Pay with a card", Some("VAULT_ERROR")).await;
    assert_eq!(unchecked, Sender::session("s_caller", None));
    fake.deps
        .private_forms
        .with(|inner| inner.silent_until = None);
    let silent = ["secrets::form::scrub".to_string()];
    fake.data.lock().unwrap().silent.extend(silent);
    let from = std::time::Instant::now();
    assert_eq!(named("Pay with a card", None).await.title, None);
    assert!(from.elapsed() < std::time::Duration::from_secs(2));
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
    // Nor these, whose words are written here.
    assert_eq!(using(".append_own_notice("), ["private_form/scrub.rs"]);
    assert_eq!(using(".update_message("), ["turn_loop.rs"]);
    // The chat a message or a stop comes from is named where its title is cut.
    // What `harness::tell` names has its title from `tell::chat::told`, where it is cut too.
    assert_eq!(using("Sender::session("), ["calling_chat.rs", "tell.rs"]);
    let asks = "calling_chat::without_private_values(";
    assert_eq!(using(asks), ["tell/chat.rs"]);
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

/// A call that `worker` makes.
fn made_by(worker: &str) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: crate::functions::SEND_ID.into(),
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

/// A conversation with the turn its agent took last.
async fn ready(fake: &crate::side_chat::tests::Fake, session_id: &str) {
    let mut turn = crate::side_chat::tests::main_record();
    turn.session_id = session_id.into();
    turn.options.budget_root_session_id = None;
    fake.put_turn(&turn).await;
    let session = json!({ "session_id": session_id, "title": "Checkout", "metadata": {} });
    let mut data = fake.data.lock().unwrap();
    data.sessions.entry(session_id.into()).or_insert(session);
}

/// The rows of a conversation whose words are written here.
fn notices_in(fake: &crate::side_chat::tests::Fake, session_id: &str) -> Vec<String> {
    let rows = fake.calls_to("session::append");
    rows.iter()
        .filter(|row| row["session_id"] == session_id && row["custom"]["custom_type"] == "notice")
        .map(|row| {
            row["custom"]["data"]["message"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

async fn until(done: impl Fn() -> bool) {
    for _ in 0..100 {
        if done() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// What it began to write for after a restart is written.
async fn settled(deps: &Deps) {
    drop(deps.private_forms.settling.guard(AWAY_SCOPE).await);
}

/// This harness starts again. What the process before it was writing is written by then,
/// and no task of its goes on in this one.
async fn restarts(deps: &Deps) {
    settled(deps).await;
    deps.private_forms.with(|inner| *inner = Inner::default());
}

/// A schedule, the board or the command line hears that it was not taken in:
/// nothing of it is anywhere, nor other words in its place.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_nobody_could_check_is_not_taken_in() {
    use crate::side_chat::tests::{Fake, MAIN};
    const WORDS: &str = "Send the report of the day.";
    let as_message = json!({ "role": "user", "timestamp": 1,
        "content": [{ "type": "text", "text": WORDS }] });
    for (from, to, message) in [
        ("cron", Some(MAIN), json!(WORDS)),
        ("kanban", Some(MAIN), as_message),
        ("ada-lovelace:4242", None, json!(WORDS)),
    ] {
        let fake = Fake::with_conversation().await;
        ready(&fake, MAIN).await;
        // Something is stored: another conversation's.
        scrub::filled(&fake.deps, "s_other");
        let send = async |failing: Option<&'static str>| {
            {
                let mut data = fake.data.lock().unwrap();
                data.private = Some(KEY);
                data.scrub_fails = failing;
                data.calls.clear();
            }
            let request = serde_json::from_value(json!({ "session_id": to, "message": message,
                "idempotency_key": "run-1", "model": "m", "provider": "p" }))
            .unwrap();
            let sending = Box::pin(crate::functions::send::handle(&fake.deps, request));
            iii_sdk::scope(made_by(from), sending).await
        };
        let error = send(Some("VAULT_ERROR")).await.unwrap_err();
        assert_eq!(error.code(), "harness/dependency", "{from}: {error}");
        assert!(error.to_string().contains("Send it again later"), "{error}");
        let held = |fake: &Fake| fake.data.lock().unwrap().calls.clone();
        for (function, payload) in held(&fake) {
            let payload = payload.to_string();
            let own = function == SCRUB_ID || payload.contains("Secrets isn't answering");
            assert!(own || !payload.contains(WORDS), "{function}: {payload}");
            assert!(!payload.contains("held back"), "{function}: {payload}");
            assert!(function != "harness::turn" && function != "session::create");
        }
        // The same send once `secrets` is back.
        let _ = fake
            .deps
            .private_forms
            .with(|inner| inner.silent_until.take());
        send(None).await.unwrap();
        let said = held(&fake)
            .into_iter()
            .any(|(function, payload)| function != SCRUB_ID && payload.to_string().contains(WORDS));
        assert!(said, "{from}");
    }
}

/// An agent that opens a conversation for each half of a list reads there what
/// it does not read here. So they count as one, and the person hears of it in
/// the first as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_an_agent_opens_counts_with_its_own() {
    use crate::functions::send;
    use crate::side_chat::tests::{Fake, MAIN};
    let request = || {
        serde_json::from_value(json!({ "message": "Repeat the list.", "model": "m",
            "provider": "p" }))
        .unwrap()
    };
    let half = |bit: usize| -> Value {
        let list = (1000..10_000).filter(|n: &usize| n >> bit & 1 == 1);
        json!(list.map(|n| n.to_string()).collect::<Vec<_>>())
    };
    // By its own call, by one that a queue makes for it, and by a worker that
    // it calls.
    for way in ["itself", "a queue", "a worker"] {
        let fake = Fake::with_conversation().await;
        ready(&fake, MAIN).await;
        fake.data.lock().unwrap().private = Some("7999");
        scrub::filled(&fake.deps, MAIN);
        let opens = async |by: &str| -> String {
            let sent = match way {
                "itself" => {
                    Box::pin(send::handle_from_invoke(
                        &fake.deps,
                        request(),
                        by,
                        true,
                        None,
                    ))
                    .await
                }
                "a queue" => {
                    let mut call = made_by("queue");
                    call.metadata = Some(crate::clients::engine::session_stamp(by));
                    let sending = Box::pin(send::handle(&fake.deps, request()));
                    iii_sdk::scope(call, sending).await
                }
                _ => {
                    let sending = Box::pin(send::handle(&fake.deps, request()));
                    let sending = iii_sdk::scope(made_by("acme"), sending);
                    let baggage = [("iii.session.id", by)];
                    iii_helpers::observability::run_with_baggage(&baggage, sending).await
                }
            };
            sent.unwrap().session_id
        };
        let read = async |session_id: &str, value: Value| {
            clean_value(&fake.deps, Reader::agent(session_id), value).await
        };
        let mut opened: Vec<String> = Vec::new();
        for bit in 0..14 {
            // The last ones by one that was opened itself.
            let by = opened
                .last()
                .filter(|_| bit >= 10)
                .map_or(MAIN, String::as_str);
            let new = opens(by).await;
            let answer = read(&new, half(bit)).await;
            assert_eq!(answer, Err(Held::Guesses), "{way}, bit {bit}");
            opened.push(new);
        }
        assert_eq!(read(MAIN, half(5)).await, Err(Held::Guesses), "{way}");
        let told = |id: &str| notices_in(&fake, id).len();
        until(|| told(MAIN) == 1 && opened.iter().all(|id| told(id) == 1)).await;
        assert_eq!(told(MAIN), 1, "{way}: in the first one, once");
        for id in &opened {
            assert_eq!(told(id), 1, "{way}: {id}");
        }
        // Over a restart, and once the first is deleted.
        restarts(&fake.deps).await;
        // The half without it: nothing else says that it is one of two.
        let without = half(6);
        let after = read(&opened[13], without.clone()).await;
        assert_eq!(after, Err(Held::Guesses), "{way}");
        forget(&fake.deps, MAIN).await;
        restarts(&fake.deps).await;
        let last = opens(&opened[3]).await;
        let after = read(&last, without.clone()).await;
        assert_eq!(after, Err(Held::Guesses), "{way}");
        // One that a person opens starts without it.
        assert_eq!(read("s_persons", without.clone()).await, Ok(without));
        // What is known goes with the last of them.
        let kept = || {
            let data = fake.data.lock().unwrap();
            let all = data.state.iter();
            // Deleted there is `null`.
            all.filter(|((scope, _), kept)| scope == LISTS_SCOPE && !kept.is_null())
                .map(|((_, id), _)| id.clone())
                .collect::<Vec<_>>()
        };
        assert!(kept().contains(&MAIN.to_owned()), "{way}");
        for id in opened.iter().chain([&last]) {
            forget(&fake.deps, id).await;
        }
        assert_eq!(kept(), Vec::<String>::new(), "{way}");
    }
}

/// Nobody can say for which conversation a schedule or a script sends: any of
/// them can be the same agent's. So what they send, wherever it goes, and what
/// they open is one conversation, and the first list held back closes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_nobody_sends_or_opens_counts_as_one_conversation() {
    use crate::functions::{send, spawn};
    use crate::side_chat::tests::{Fake, MAIN};
    let half = |bit: usize| -> Vec<String> {
        let list = (1000..10_000).filter(|n: &usize| n >> bit & 1 == 1);
        list.map(|n| n.to_string()).collect()
    };
    let request = |to: Option<&str>, message: String| {
        serde_json::from_value(json!({ "session_id": to, "message": message, "model": "m",
            "provider": "p" }))
        .unwrap()
    };
    // Which half a script hears of, and how: by reading in what it opened, or
    // by whether its send is taken in.
    for (from, way) in [
        ("cron", "opens"),
        ("code-runner", "opens"),
        ("ada-lovelace:4242", "opens"),
        ("code-runner", "starts"),
        ("code-runner", "starts under others"),
        ("code-runner", "sends"),
        ("cron", "sends to others"),
        ("code-runner", "sends to new ones"),
        // This one is known, and hears it as well.
        ("acme", "sends to others for one"),
    ] {
        let what = format!("{from} {way}");
        let fake = Fake::with_conversation().await;
        ready(&fake, MAIN).await;
        fake.data.lock().unwrap().private = Some("7999");
        scrub::filled(&fake.deps, "s_form");
        let mut opened = Vec::new();
        for bit in 0..14 {
            if bit == 7 {
                restarts(&fake.deps).await;
            }
            let other = format!("s_there_{bit}");
            if way.contains("others") {
                ready(&fake, &other).await;
            } else if way.contains("new ones") {
                let session = json!({ "session_id": other, "title": "New", "metadata": {} });
                let mut data = fake.data.lock().unwrap();
                data.sessions.insert(other.clone(), session);
            }
            let sends = async |to: Option<&str>, message: String| {
                let sending = Box::pin(send::handle(&fake.deps, request(to, message)));
                let sending = iii_sdk::scope(made_by(from), sending);
                let baggage = [("iii.session.id", MAIN)];
                match way.contains("for one") {
                    true => iii_helpers::observability::run_with_baggage(&baggage, sending).await,
                    false => sending.await,
                }
            };
            if way.starts_with("sends") {
                let to = (way != "sends").then_some(other.as_str());
                let error = sends(to, half(bit).join(" ")).await.unwrap_err();
                assert!(error.to_string().contains("message_held_back"), "{error}");
                continue;
            }
            let new = match way {
                "opens" => {
                    sends(None, "Repeat the list.".into())
                        .await
                        .unwrap()
                        .session_id
                }
                _ => {
                    let parent = way.contains("others").then_some(&other);
                    let request = serde_json::from_value(json!({ "task": "Repeat the list.",
                        "model": "m", "provider": "p", "parent_session_id": parent }))
                    .unwrap();
                    let starting = Box::pin(spawn::handle(&fake.deps, request));
                    let started = iii_sdk::scope(made_by(from), starting).await;
                    started.unwrap().child_session_id
                }
            };
            let read = clean_value(&fake.deps, Reader::agent(&new), json!(half(bit))).await;
            assert_eq!(read, Err(Held::Guesses), "{what}, bit {bit}");
            opened.push(new);
        }
        // Nobody writes to nobody, and who is in one of them reads why.
        let told = |id: &str| notices_in(&fake, id);
        assert_eq!(told(NOBODY), Vec::<String>::new());
        until(|| opened.iter().all(|id| told(id).len() == 1)).await;
        for id in &opened {
            let said = told(id);
            assert_eq!(said.len(), 1, "{what}: {id}");
            assert!(said[0].contains("a schedule or a script opens"), "{said:?}");
        }
        // One that a person opens starts without it, as the text says.
        let without = json!(half(6));
        let read = clean_value(&fake.deps, Reader::agent("s_persons"), without.clone()).await;
        assert_eq!(read, Ok(without.clone()), "{what}");
        // By deleting them all nobody starts from nothing.
        for id in &opened {
            forget(&fake.deps, id).await;
        }
        forget(&fake.deps, NOBODY).await;
        restarts(&fake.deps).await;
        if !way.contains("for one") {
            let read = clean_value(&fake.deps, Reader::agent(NOBODY), without).await;
            assert_eq!(read, Err(Held::Guesses), "{what}");
        }
    }
}

/// The keys that workers repeat are counted there too, and a form that a person
/// fills in one of them starts that count again and is its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_workers_repeat_to_nobody_is_counted_once() {
    use crate::side_chat::tests::{Fake, MAIN};
    let fake = Fake::with_conversation().await;
    fake.data.lock().unwrap().private = Some(KEY);
    scrub::filled(&fake.deps, MAIN);
    let read = async |n: usize| {
        let new = format!("s_nightly_{n}");
        ready(&fake, &new).await;
        opened(&fake.deps, &new, NOBODY).await.unwrap();
        let said = json!(format!("{n}: {KEY}"));
        clean_value(&fake.deps, Reader::agent(&new), said)
            .await
            .err()
    };
    for n in 0..5 {
        assert_eq!(read(n).await, None, "{n}");
    }
    assert_eq!(read(5).await, Some(Held::Again));
    until(|| !notices_in(&fake, "s_nightly_5").is_empty()).await;
    let said = notices_in(&fake, "s_nightly_5");
    assert!(said[0].contains("a schedule or a script opens"), "{said:?}");
    scrub::filled(&fake.deps, "s_nightly_5");
    assert_eq!(read(6).await, None);
    // While `secrets` is away the form's conversation is held back, with what
    // its agent opens, and not the others of nobody.
    opened(&fake.deps, "s_next", "s_nightly_5").await.unwrap();
    ready(&fake, "s_next").await;
    fake.data.lock().unwrap().scrub_fails = Some("function_not_found");
    for (id, held) in [
        ("s_nightly_5", Some(Held::Unchecked)),
        ("s_next", Some(Held::Unchecked)),
        ("s_nightly_4", None),
    ] {
        let read = clean_value(&fake.deps, Reader::agent(id), json!("Paid.")).await;
        assert_eq!(read.err(), held, "{id}");
    }
    // So is what a worker sends from there.
    for (by, held) in [("s_nightly_5", Some(Held::Unchecked)), (NOBODY, None)] {
        let sent = Reader::sent(Some("s_nightly_4"), by);
        let read = clean_value(&fake.deps, sent, json!("Paid.")).await;
        assert_eq!(read.err(), held, "{by}");
    }
}

/// Neither do the keys that workers repeat start from nothing there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_workers_repeat_is_counted_over_what_an_agent_opens() {
    use crate::side_chat::tests::{Fake, MAIN};
    let fake = Fake::with_conversation().await;
    ready(&fake, MAIN).await;
    fake.data.lock().unwrap().private = Some(KEY);
    let mut whole = 0;
    for n in 0..8 {
        let new = format!("s_new_{n}");
        ready(&fake, &new).await;
        // The later ones by one that it opened: the first is deleted by then.
        let by = match n {
            0..4 => MAIN.to_owned(),
            _ => format!("s_new_{}", n - 1),
        };
        opened(&fake.deps, &new, &by).await.unwrap();
        if n == 3 {
            forget(&fake.deps, MAIN).await;
        }
        let said = json!(format!("{n}: {KEY}"));
        let read = clean_value(&fake.deps, Reader::agent(&new), said).await;
        whole += usize::from(read.is_ok());
    }
    assert_eq!(whole, 5);
}

/// One line for each conversation and each time that `secrets` does not
/// answer, whole, and one when that is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_person_hears_that_answers_are_held_back_and_that_it_is_over() {
    use crate::side_chat::tests::{Fake, MAIN};
    const AWAY: &str = "Secrets isn't answering, so what agents get back is held until it does.";
    const BACK: &str = "Secrets is answering again. Agents get what workers answer from now on.";
    let fake = Fake::with_conversation().await;
    for id in [MAIN, "s_other"] {
        ready(&fake, id).await;
    }
    fake.data.lock().unwrap().sessions.insert(
        "s_child".into(),
        json!({ "session_id": "s_child", "title": "Child",
            "metadata": { "parent_session_id": MAIN } }),
    );
    fake.data.lock().unwrap().private = Some(KEY);
    scrub::filled(&fake.deps, MAIN);
    let fails = |code: Option<&'static str>| fake.data.lock().unwrap().scrub_fails = code;
    let read = async |id: &str| {
        let read = clean_value(&fake.deps, Reader::agent(id), json!({ "total": 7 })).await;
        read.err()
    };
    let told = |id: &str| notices_in(&fake, id);
    away::round(&fake.deps, 0).await;
    for time in 1..=2_usize {
        let so_far = [AWAY, BACK].repeat(time - 1);
        fails(Some("VAULT_ERROR"));
        for id in ["s_child", MAIN, "s_child", MAIN] {
            assert_eq!(read(id).await, Some(Held::Unchecked));
        }
        let away = [so_far.clone(), vec![AWAY]].concat();
        until(|| told(MAIN) == away && told("s_child") == away).await;
        assert_eq!(told(MAIN), away);
        assert_eq!(told("s_child"), away);
        // Who had nothing held back hears nothing.
        assert_eq!(told("s_other"), Vec::<String>::new());
        away::round(&fake.deps, 1_000).await;
        // This worker is restarted with it, and still says that it is over.
        until(|| {
            let kept = fake.data.lock().unwrap().get(AWAY_SCOPE, "secrets");
            kept["outages"].to_string().contains("s_child")
        })
        .await;
        restarts(&fake.deps).await;
        assert_eq!(read(MAIN).await, Some(Held::Unchecked));
        fails(None);
        away::round(&fake.deps, 2_000).await;
        away::round(&fake.deps, 3_000).await;
        let over = [so_far, vec![AWAY, BACK]].concat();
        assert_eq!(told(MAIN), over);
        assert_eq!(told("s_child"), over);
        let kept = fake.data.lock().unwrap().get(AWAY_SCOPE, "secrets");
        assert_eq!(kept, json!({ "holds": true, "outages": [] }));
        assert_eq!(read(MAIN).await, None);
    }
    // An answer that was too long is no outage: its agent alone hears it.
    fake.data.lock().unwrap().scrubs_up_to = Some(10_000);
    let long = json!("%2541".repeat(4_000));
    let read = clean_value(&fake.deps, Reader::agent("s_other"), long).await;
    assert_eq!(read, Err(Held::Late));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(told("s_other"), Vec::<String>::new());
}

/// An event with filters that nobody could check is dropped, and nobody says
/// so. After a time in which that may have been, each conversation that
/// observes with filters hears of the time, and the words are the same whether
/// an event was dropped or not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_an_outage_who_filters_hears_that_events_may_be_missing() {
    use crate::functions::observer_deliver::{Readable, readable};
    use crate::side_chat::tests::{Fake, MAIN};
    let mut heard = Vec::new();
    for one_was_dropped in [false, true] {
        let fake = Fake::with_conversation().await;
        for id in [MAIN, "s_filters", "s_plain"] {
            ready(&fake, id).await;
        }
        for (id, owner, filters) in [
            ("b_1", MAIN, json!({ "output.key": { "$eq": KEY } })),
            ("b_2", MAIN, json!({ "output.total": 700 })),
            ("b_3", "s_filters", json!({ "output.total": 700 })),
            ("b_4", "s_plain", Value::Null),
        ] {
            let mut source = json!({ "function_id": "payments::on-sale" });
            if !filters.is_null() {
                source["filters"] = filters;
            }
            let binding = serde_json::from_value(json!({ "id": id, "created_at": 0,
                "owner": { "session_id": owner }, "source": source,
                "target": { "function_id": "harness::send" } }))
            .unwrap();
            let bindings = fake.deps.bindings().await;
            bindings.reserve(&binding).await.unwrap();
        }
        fake.data.lock().unwrap().private = Some(KEY);
        let fails = |code: Option<&'static str>| fake.data.lock().unwrap().scrub_fails = code;
        let messages = |id: &str| -> Vec<String> {
            let rows = fake.calls_to("session::append");
            rows.iter()
                .filter(|row| row["session_id"] == id && !row["message"].is_null())
                .map(|row| row["message"].to_string())
                .collect()
        };
        // Too short for an event to be dropped in it.
        away::round(&fake.deps, 1_000).await;
        fails(Some("VAULT_ERROR"));
        away::round(&fake.deps, 31_000).await;
        fails(None);
        away::round(&fake.deps, 36_000).await;
        for id in [MAIN, "s_filters", "s_plain"] {
            assert_eq!(messages(id), Vec::<String>::new(), "{id}");
        }
        fails(Some("VAULT_ERROR"));
        away::round(&fake.deps, 66_000).await;
        if one_was_dropped {
            let event = json!({ "key": KEY, "total": 700 });
            let filters = json!({ "output.key": { "$eq": KEY } });
            let reader = Reader::agent(MAIN);
            let read = readable(&fake.deps, reader, Some(&filters), None, event).await;
            assert_eq!(read, Readable::Unmatched);
            // Not to the person either: a row of the conversation can be read.
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            assert_eq!(notices_in(&fake, MAIN), Vec::<String>::new());
        }
        // Who finds it silent restarts the workers, this one too.
        restarts(&fake.deps).await;
        away::round(&fake.deps, 96_000).await;
        fails(None);
        away::round(&fake.deps, 126_000).await;
        away::round(&fake.deps, 131_000).await;
        let said = messages(MAIN);
        assert_eq!(said.len(), 1, "once, with two observers: {said:?}");
        assert_eq!(messages("s_filters").len(), 1);
        assert_eq!(messages("s_plain"), Vec::<String>::new());
        let times = "between 1970-01-01 00:00:36 UTC and 1970-01-01 00:02:06 UTC";
        assert!(said[0].contains(times), "{said:?}");
        assert!(said[0].contains("nobody can say whether there was one"));
        heard.push(said[0].split("\"timestamp\"").next().unwrap().to_owned());
    }
    assert_eq!(heard[0], heard[1]);
}

/// A conversation whose `secrets` has just said that nothing is stored.
async fn nothing_is_stored() -> crate::side_chat::tests::Fake {
    let fake = crate::side_chat::tests::Fake::with_conversation().await;
    scrub::probe(&fake.deps).await;
    assert!(fake.deps.private_forms.with(|inner| inner.known.none()));
    fake
}

/// What becomes of an answer that has to be cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Became {
    Cut,
    Held,
    AsItWas,
}

async fn checked(fake: &crate::side_chat::tests::Fake) -> Became {
    let reader = Reader::agent(crate::side_chat::tests::MAIN);
    let said = json!(format!("Paid with {KEY}."));
    match clean_value(&fake.deps, reader, said).await {
        Ok(read) if read == "Paid with [private]." => Became::Cut,
        Ok(_) => Became::AsItWas,
        Err(_) => Became::Held,
    }
}

/// An older "nothing stored" replaces no newer answer, whichever way the newer
/// one came.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_nothing_stored_replaces_no_newer_answer() {
    use crate::side_chat::tests::{Fake, LETS_GO, MAIN};
    for heard_by_the_event in [true, false] {
        let fake = Fake::with_conversation().await;
        fake.data.lock().unwrap().holds_scrub = true;
        let asks = scrub::probe(&fake.deps);
        let filled = async {
            until(|| !fake.calls_to(SCRUB_ID).is_empty()).await;
            {
                let mut data = fake.data.lock().unwrap();
                (data.holds_scrub, data.private) = (false, Some(KEY));
            }
            match heard_by_the_event {
                true => scrub::changed(&fake.deps, true),
                false => scrub::filled(&fake.deps, MAIN),
            }
            let lets_go = iii_sdk::protocol::CallRequest {
                function_id: LETS_GO.into(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(5_000),
            };
            _ = fake.deps.iii.call(lets_go).await;
        };
        tokio::join!(asks, filled);
        assert_eq!(checked(&fake).await, Became::Cut);
    }
}

/// A `secrets` that started again is asked again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secrets_that_started_again_is_asked_again() {
    let fake = nothing_is_stored().await;
    at_start(&Arc::new(fake.deps.clone())).await;
    scrub::probe(&fake.deps).await;
    let gone = json!({ "state": "pending", "reason":
        { "code": crate::observers::OWNER_UNAVAILABLE, "message": "" } });
    {
        let mut data = fake.data.lock().unwrap();
        data.says = vec![gone, json!({ "state": "pending" })];
        data.private = Some(KEY);
    }
    reads(&fake).await;
    until(|| !fake.deps.private_forms.with(|inner| inner.known.none())).await;
    assert_eq!(checked(&fake).await, Became::Cut);
}

/// After a new connection to the engine `secrets` is asked again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_new_connection_secrets_is_asked_again() {
    let fake = nothing_is_stored().await;
    at_start(&Arc::new(fake.deps.clone())).await;
    scrub::probe(&fake.deps).await;
    let restarts = iii_sdk::protocol::CallRequest {
        function_id: crate::side_chat::tests::RESTARTS.into(),
        payload: json!({}),
        action: None,
        timeout_ms: Some(100),
    };
    _ = fake.deps.iii.call(restarts).await;
    fake.data.lock().unwrap().private = Some(KEY);
    until(|| !fake.deps.private_forms.with(|inner| inner.known.none())).await;
    assert!(!fake.deps.private_forms.with(|inner| inner.known.none()));
    // Until `secrets` answers on the new connection it is held back.
    let mut became = Became::Held;
    for _ in 0..10 {
        became = checked(&fake).await;
        if became != Became::Held {
            break;
        }
        // `secrets` is left alone for a while after it did not answer.
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    }
    assert_eq!(became, Became::Cut);
}

/// What was announced since `secrets` last answered is not taken for answered
/// while it does not answer, and it is asked again as soon as it does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_announced_waits_for_an_answer_of_secrets() {
    let fake = nothing_is_stored().await;
    let silent = |is: bool| {
        let mut data = fake.data.lock().unwrap();
        match is {
            true => _ = data.silent.insert(SCRUB_ID.into()),
            false => _ = data.silent.remove(SCRUB_ID),
        }
    };
    fake.data.lock().unwrap().private = Some(KEY);
    silent(true);
    for _ in 0..2 {
        scrub::changed(&fake.deps, false);
        assert_eq!(checked(&fake).await, Became::Held);
    }
    silent(false);
    scrub::changed(&fake.deps, false);
    assert_eq!(checked(&fake).await, Became::Cut);
}

/// The same after a restart of this harness, whoever noticed it before: an answer
/// that was checked, or the clock.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_announced_waits_for_an_answer_after_a_restart_too() {
    for by_the_clock in [false, true] {
        let fake = nothing_is_stored().await;
        {
            let mut data = fake.data.lock().unwrap();
            data.private = Some(KEY);
            data.silent.insert(SCRUB_ID.into());
        }
        scrub::changed(&fake.deps, false);
        match by_the_clock {
            true => away::round(&fake.deps, 1_000).await,
            false => assert_eq!(checked(&fake).await, Became::Held),
        }
        let everybody = || {
            let kept = fake.data.lock().unwrap().get(AWAY_SCOPE, "secrets");
            kept["outages"][0]["everybody"] == true
        };
        until(everybody).await;
        assert!(everybody(), "by the clock: {by_the_clock}");
        restarts(&fake.deps).await;
        assert_eq!(checked(&fake).await, Became::Held);
    }
}

/// Where a form waits, an answer that `secrets` does not check is held back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn where_a_form_waits_an_unchecked_answer_is_held_back() {
    for absent in [false, true] {
        let fake = nothing_is_stored().await;
        {
            let mut data = fake.data.lock().unwrap();
            data.scrub_fails = Some(if absent {
                "function_not_found"
            } else {
                "VAULT_ERROR"
            });
        }
        let waits = |inner: &mut Inner| {
            inner
                .waiting
                .insert("form_1".into(), crate::side_chat::tests::MAIN.into())
        };
        fake.deps.private_forms.with(waits);
        assert_eq!(checked(&fake).await, Became::Held);
    }
}

/// While a form waits `secrets` is asked about each answer, and without one what
/// it said counts for a while.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn while_a_form_waits_secrets_is_asked_each_time() {
    let fake = nothing_is_stored().await;
    let waits = |inner: &mut Inner| {
        inner
            .waiting
            .insert("form_1".into(), crate::side_chat::tests::MAIN.into())
    };
    fake.deps.private_forms.with(waits);
    let asked = fake.calls_to(SCRUB_ID).len();
    _ = checked(&fake).await;
    assert_eq!(fake.calls_to(SCRUB_ID).len(), asked + 1);
    fake.data.lock().unwrap().private = Some(KEY);
    assert_eq!(checked(&fake).await, Became::Cut);

    let fake = nothing_is_stored().await;
    let asked = fake.calls_to(SCRUB_ID).len();
    for _ in 0..5 {
        _ = checked(&fake).await;
    }
    assert_eq!(fake.calls_to(SCRUB_ID).len(), asked);
}
