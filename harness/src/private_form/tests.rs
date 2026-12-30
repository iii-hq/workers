use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::ask::CardRequest;
use crate::clients::engine::FunctionDescriptor;
use crate::functions::observe::agents_never_call;
use crate::types::turn::FunctionPolicy;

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
    let cut = json!({ "value": { "content": [
        { "type": "text", "text": "the key is [private]" },
        { "type": "image", "mime": "image/png", "data": "" } ], "details": { "key": "[private]" } },
        "cut": 2, "any": true });
    let (deps, sent) = deps(Some(Ok(cut))).await;
    let clean = clean(&deps, "s1", answer()).await;
    assert_eq!(clean.content[0], ContentBlock::text("the key is [private]"));
    assert_eq!(clean.content[1], answer().content[1]);
    assert_eq!(clean.details, json!({ "key": "[private]" }));
    // A picture is not sent to be read.
    assert!(!sent.lock().unwrap()[0].to_string().contains("cGljdHVyZQ"));
}

#[tokio::test]
async fn secrets_is_asked_again_only_once_it_may_have_something() {
    let nothing = json!({ "value": { "content": [
        { "type": "text", "text": "the key is qy_live_made_up" },
        { "type": "image", "mime": "image/png", "data": "" } ], "details": null }, "cut": 0, "any": false });
    let (deps, sent) = deps(Some(Ok(nothing))).await;
    for _ in 0..3 {
        clean(&deps, "s1", answer()).await;
    }
    assert_eq!(sent.lock().unwrap().len(), 1);
    scrub::filled(&deps, "s1");
    clean(&deps, "s2", answer()).await;
    assert_eq!(sent.lock().unwrap().len(), 2, "a form was filled");
}

#[tokio::test]
async fn an_answer_nobody_checked_is_held_back_only_where_a_form_was_filled() {
    for broken in [None, Some(Err("VAULT_ERROR"))] {
        let (deps, _) = deps(broken).await;
        assert_eq!(clean(&deps, "s1", answer()).await, answer(), "no form yet");
        scrub::filled(&deps, "s1");
        let held = clean(&deps, "s1", answer()).await;
        assert!(held.is_error);
        assert_eq!(
            held.details,
            json!({ "error": "private_value_check_failed" })
        );
        assert!(!format!("{held:?}").contains("made_up"));
        let event = clean_event(&deps, "s1", json!({ "key": "qy_live_made_up" })).await;
        assert!(event["held_back"].is_string() && !event.to_string().contains("made_up"));
    }
}
