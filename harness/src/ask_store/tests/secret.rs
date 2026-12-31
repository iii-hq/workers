//! The card of `harness::ask::secret`, with a stand-in for the `secrets`
//! worker. Every value in here is made up.

use super::*;
use crate::ask_secret::{CLOSED_TEXT, DECLINED_TEXT, Quiet, TIMED_OUT_TEXT};
use crate::ask_store::secret::{Closing, close_later, open as open_card};
use std::time::Duration;

type Db = Arc<Mutex<Store>>;

const ONCE: &str = "secret://once.0123456789abcdef0123456789abcdef";

/// Turn `t` of `s` asks for the token of `npm publish`, with `extra` arguments.
async fn asks(deps: &Deps, question: &str, extra: Value) -> Result<Entry, String> {
    let mut args = json!({"label": "npm token", "reason": "To publish the package.",
        "command": {"command": "npm", "args": ["publish"], "cwd": "/w"},
        "fields": [{"name": "NPM_TOKEN", "label": "npm token"}]});
    for (field, value) in extra.as_object().unwrap() {
        args[field] = value.clone();
    }
    let req = crate::ask_secret::decide(0, false, false, &args)?;
    let mut turn = crate::types::turn::tests::record();
    turn.session_id = "s".into();
    turn.turn_id = "t".into();
    open_card(deps, &turn, question, req).await.unwrap()
}

/// The fixture, with a `shell::exec` that takes a secret.
async fn with_shell() -> (Deps, Db, tokio::task::JoinHandle<()>) {
    let (deps, db, server) = fixture().await;
    db.lock().unwrap().shell = shell("ide", true);
    (deps, db, server)
}

/// `shell::exec` as `worker` registers it, with or without `secret_env`.
fn shell(worker: &str, takes_secrets: bool) -> Value {
    let mut properties = json!({"command": {"type": "string"}});
    if takes_secrets {
        properties["secret_env"] = json!({"type": "object"});
    }
    json!({"function_id": "shell::exec", "namespace": "default", "worker_name": worker,
        "request_schema": {"type": "object", "properties": properties}})
}

/// A call of `harness::ask::answer` for card `q`, read as the function does.
fn given(fields: Value) -> Result<AnswerRequest, serde_json::Error> {
    let mut req = json!({"session_id": "s", "question_id": "q", "by": {"channel": "chat"}});
    for (field, value) in fields.as_object().unwrap() {
        req[field] = value.clone();
    }
    serde_json::from_value(req).map(|Quiet(req)| req)
}

async fn answered(deps: &Deps, fields: Value) -> Result<Entry, HarnessError> {
    answer(deps, given(fields).unwrap()).await
}

fn request_id(entry: &Entry) -> String {
    let card = entry.secret.as_ref().unwrap();
    card.call.as_ref().unwrap().request_id.clone()
}

/// The page saved `refs` for the card of `entry`.
fn saved(db: &Db, entry: &Entry, refs: Value) {
    let status = json!({"state": "saved", "refs": refs, "expires_at": "2026-12-24T12:00:00Z"});
    db.lock().unwrap().once.insert(request_id(entry), status);
}

async fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    while !done() {
        assert!(tokio::time::Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn forgets(db: &Db, entry: &Entry) {
    let id = request_id(entry);
    until("the value is forgotten", || {
        db.lock().unwrap().forgotten.contains(&id)
    })
    .await;
}

fn told(db: &Db) -> Option<String> {
    db.lock().unwrap().sends.get("ask:s/q").cloned()
}

// Prevents: a card a client without it would offer a text field for, and a
// call run again after a crash that shows a second card.
#[tokio::test]
async fn a_request_opens_one_card_that_no_other_client_can_answer() {
    let (deps, db, server) = with_shell().await;
    let entry = asks(&deps, "q", json!({"timeout_min": 5})).await.unwrap();
    // Its answer is a value that no message carries, so it takes no files.
    assert!(!get(&deps, "s", "q").await.unwrap().takes_files);
    let id = request_id(&entry);
    assert!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    let due = entry.asked_at + 5 * 60_000;
    assert_eq!(entry.expires_at, Some(due));
    assert_eq!(entry.secret.as_ref().unwrap().expires_at, due);
    assert!(!entry.takes_files);
    let [question] = entry.questions.as_slice() else {
        panic!("one question: {entry:?}");
    };
    assert!(question.options.is_empty() && !question.free_text);
    assert!(
        question
            .question
            .starts_with("Open this chat in the console"),
        "{}",
        question.question
    );
    let items = needs_you(&deps);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].summary, "Needs a secret from you: npm token");
    assert_eq!(items[0].risk, crate::needs_you::Risk::High);
    assert_eq!(items[0].quick, None);
    // The session waits for its person, as on any question the turn ended on.
    let awaited = waits_for_answer(&deps, "s").await.unwrap();
    assert_eq!(awaited, Some(Awaited::Person));

    let again = asks(&deps, "q", json!({"timeout_min": 5})).await.unwrap();
    assert_eq!(again, entry, "the same call keeps its card");
    assert_eq!(db.lock().unwrap().ask_events.len(), 1);
    server.abort();
}

// Prevents: a card where nobody can fill it in, a second one beside it, or one
// that no value can be saved from.
#[tokio::test]
async fn a_card_is_refused_where_it_could_not_be_answered() {
    let (deps, db, server) = with_shell().await;
    let refused = async |why: &str| {
        let error = asks(&deps, "q", json!({})).await.unwrap_err();
        assert!(error.contains(why), "{error}");
        assert!(error.contains("in the chat"), "{error}");
        assert!(db.lock().unwrap().rows.is_empty(), "{why}: no card");
    };
    for meta in [
        json!({"session_id": "s", "metadata": {"side_chat_of": "other"}}),
        json!({"session_id": "s", "metadata": {"parent_session_id": "other"}}),
        json!({"session_id": "s", "kind": "automation"}),
    ] {
        db.lock().unwrap().sessions.insert("s".into(), meta);
        refused("needs a person").await;
    }
    db.lock().unwrap().sessions.clear();
    db.lock().unwrap().secrets_down = true;
    refused("cannot be asked for here").await;
    db.lock().unwrap().secrets_down = false;

    asks(&deps, "q", json!({})).await.unwrap();
    let error = asks(&deps, "q2", json!({})).await.unwrap_err();
    assert!(error.contains("already open"), "{error}");
    // An ordinary question does not stand in its way, nor a closed card.
    accept(&deps, "s", "t", "plain", &request(json!({})))
        .await
        .unwrap();
    answered(&deps, json!({"dismissed": true})).await.unwrap();
    asks(&deps, "q2", json!({})).await.unwrap();
    server.abort();
}

// Prevents: the agent told that a secret is there because a client said so.
#[tokio::test]
async fn a_saved_secret_is_taken_from_the_secrets_worker_not_from_the_client() {
    let (deps, db, server) = with_shell().await;
    let entry = asks(&deps, "q", json!({})).await.unwrap();
    let done = json!({"secret": {"saved": true}});
    let code = |error: HarnessError| error.rejected_code().unwrap_or_default();
    let error = answered(&deps, done.clone()).await.unwrap_err();
    assert_eq!(code(error), "ask.secret_not_saved");
    for state in ["used", "expired", "forgotten"] {
        let status = json!({"state": state, "refs": {"NPM_TOKEN": ONCE}});
        db.lock().unwrap().once.insert(request_id(&entry), status);
        let error = answered(&deps, done.clone()).await.unwrap_err();
        assert_eq!(code(error), "ask.secret_not_saved", "{state}");
    }
    // References that are none, or not of this card's fields.
    for refs in [
        json!({}),
        json!({"NPM_TOKEN": "made-up-value"}),
        json!({"NPM_TOKEN": "secret://once.short"}),
        json!({"OTHER": ONCE}),
        Value::Null,
    ] {
        saved(&db, &entry, refs.clone());
        assert!(answered(&deps, done.clone()).await.is_err(), "{refs}");
    }
    db.lock().unwrap().secrets_down = true;
    assert!(answered(&deps, done.clone()).await.is_err());
    db.lock().unwrap().secrets_down = false;
    assert_eq!(state_of(&db, "s", "q"), "open");
    assert_eq!(told(&db), None);

    saved(&db, &entry, json!({"NPM_TOKEN": ONCE}));
    let closed = answered(&deps, done.clone()).await.unwrap();
    assert_eq!(closed.state, AskState::Answered);
    assert_eq!(closed.answers, None);
    let told = told(&db).unwrap();
    assert!(told.starts_with("The user saved it. "), "{told}");
    assert!(told.contains(ONCE), "{told}");
    // A second window comes too late, and the value stays for its command.
    let error = answered(&deps, done).await.unwrap_err().to_string();
    assert!(error.contains("already answered by chat"), "{error}");
    assert!(db.lock().unwrap().forgotten.is_empty());
    server.abort();
}

// Prevents: a value saved for a worker that does not run the command, or for a
// shell that has nowhere to put it.
#[tokio::test]
async fn a_command_is_read_by_the_worker_that_runs_shell_exec_now() {
    let (deps, db, server) = fixture().await;
    for shell in [Value::Null, shell("ide", false)] {
        db.lock().unwrap().shell = shell;
        let error = asks(&deps, "q", json!({})).await.unwrap_err();
        assert!(error.contains("no worker runs shell::exec"), "{error}");
        assert!(error.contains("in the chat"), "{error}");
    }
    assert!(db.lock().unwrap().rows.is_empty(), "no card");

    db.lock().unwrap().shell = shell("another-shell", true);
    let entry = asks(&deps, "q", json!({})).await.unwrap();
    assert_eq!(entry.secret.as_ref().unwrap().reader, "another-shell");
    let mut expected = json!({"command": "npm", "args": ["publish"], "cwd": "/w"});
    saved(&db, &entry, json!({"NPM_TOKEN": ONCE}));
    answered(&deps, json!({"secret": {"saved": true}}))
        .await
        .unwrap();
    let told = told(&db).unwrap();
    let (_, call) = told.split_once("`shell::exec ").unwrap();
    let (call, _) = call.split_once('`').unwrap();
    expected["secret_env"] = json!({"NPM_TOKEN": ONCE});
    assert_eq!(serde_json::from_str::<Value>(call).unwrap(), expected);
    server.abort();
}

#[tokio::test]
async fn an_optional_field_may_stay_empty_and_no_other() {
    let (deps, db, server) = with_shell().await;
    let fields = json!({"fields": [
        {"name": "NPM_USER", "label": "User", "secret": false},
        {"name": "NPM_OTP", "label": "Code", "optional": true}]});
    let entry = asks(&deps, "q", fields).await.unwrap();
    let done = json!({"secret": {"saved": true}});
    saved(&db, &entry, json!({"NPM_OTP": ONCE}));
    assert!(answered(&deps, done.clone()).await.is_err());
    saved(&db, &entry, json!({"NPM_USER": ONCE}));
    answered(&deps, done).await.unwrap();
    let told = told(&db).unwrap();
    assert!(told.contains(&format!(r#""NPM_USER":"{ONCE}""#)), "{told}");
    assert!(told.ends_with("Left empty: `NPM_OTP`."), "{told}");
    server.abort();
}

/// The agent is told the reference; the entry says that the secret is saved.
#[tokio::test]
async fn the_entry_holds_no_reference() {
    let (deps, db, server) = with_shell().await;
    let entry = asks(&deps, "q", json!({})).await.unwrap();
    saved(&db, &entry, json!({"NPM_TOKEN": ONCE}));
    // The first delivery fails: the answer is still on its way.
    db.lock().unwrap().fail_send = true;
    let done = json!({"secret": {"saved": true}});
    assert!(answered(&deps, done).await.is_err());
    let listed = async || json!(list(&deps, ListRequest::default()).await.unwrap()).to_string();
    let text = listed().await;
    assert!(text.contains("answering"), "{text}");
    assert!(!text.contains(ONCE) && !text.contains("cwd"), "{text}");

    settles_to(&db, "s", "q", "answered").await;
    assert!(told(&db).unwrap().contains(ONCE), "the agent is told");
    let text = listed().await;
    assert!(text.contains("The user saved the secret."), "{text}");
    assert!(!text.contains(ONCE), "{text}");
    until("the event is out", || !db.lock().unwrap().events.is_empty()).await;
    let db = db.lock().unwrap();
    assert!(!db.rows["s/q"].to_string().contains(ONCE));
    assert!(!json!(db.events).to_string().contains(ONCE));
    server.abort();
}

/// Every copy of a card's entry is without its command and request id; the
/// stored row has them.
#[tokio::test]
async fn no_copy_of_a_card_has_its_command_or_request_id() {
    for how in ["answered", "declined", "withdrawn", "dismissed"] {
        let (deps, db, server) = with_shell().await;
        let entry = asks(&deps, "q", json!({})).await.unwrap();
        let id = request_id(&entry);
        let listed = async || json!(list(&deps, ListRequest::default()).await.unwrap());
        let open = listed().await;
        let card = json!({"session_id": "s", "question_id": "q", "by": {"channel": "chat"}});
        let closed = match how {
            "answered" => {
                saved(&db, &entry, json!({"NPM_TOKEN": ONCE}));
                answered(&deps, json!({"secret": {"saved": true}})).await
            }
            "declined" => answered(&deps, json!({"dismissed": true})).await,
            "withdrawn" => withdraw(&deps, serde_json::from_value(card).unwrap()).await,
            _ => dismiss(&deps, serde_json::from_value(card).unwrap()).await,
        };
        let closed = json!(closed.unwrap());
        let still_listed = listed().await;
        until("both events are out", || {
            let db = db.lock().unwrap();
            db.ask_events.len() == 1 && db.events.len() == 1
        })
        .await;
        let db = db.lock().unwrap();
        for (copy, what) in [
            (open, "listed open"),
            (closed, "result"),
            (still_listed, "listed closed"),
            (json!(db.ask_events), "on-ask"),
            (json!(db.events), "on-ask-settled"),
            (json!(db.needs_you_events), "on-needs-you"),
            (json!(needs_you(&deps)), "needs-you"),
        ] {
            let copy = copy.to_string();
            assert!(!copy.contains(&id), "{how}, {what}: {copy}");
            assert!(!copy.contains("cwd"), "{how}, {what}: {copy}");
        }
        let kept = &db.rows["s/q"]["secret"]["call"];
        assert_eq!(kept["request_id"], id, "{how}");
        assert_eq!(kept["command"]["cwd"], "/w", "{how}");
        server.abort();
    }
}

/// What the console saves with: the open card's id and command, and the worker
/// that runs the command now.
#[tokio::test]
async fn the_console_asks_for_an_open_card() {
    let (deps, db, server) = with_shell().await;
    let entry = asks(&deps, "q", json!({})).await.unwrap();
    accept(&deps, "s", "t", "plain", &request(json!({})))
        .await
        .unwrap();
    let card = async |question: &str| {
        let req = json!({"session_id": "s", "question_id": question});
        crate::ask_store::secret::card(&deps, serde_json::from_value(req).unwrap()).await
    };
    let refused = async |question: &str, why: &str| {
        let error = card(question).await.unwrap_err();
        assert!(error.to_string().contains(why), "{error}");
        error.rejected_code()
    };
    let expected = |reader: Option<&str>| {
        json!({"request_id": request_id(&entry), "reader": reader,
            "command": {"command": "npm", "args": ["publish"], "cwd": "/w"},
            "expires_at": entry.expires_at})
    };
    assert_eq!(json!(card("q").await.unwrap()), expected(Some("ide")));
    // Another worker took over `shell::exec` since the card was opened.
    db.lock().unwrap().shell = shell("another-shell", true);
    assert_eq!(
        json!(card("q").await.unwrap()),
        expected(Some("another-shell"))
    );
    for gone in [Value::Null, shell("ide", false)] {
        db.lock().unwrap().shell = gone;
        assert_eq!(json!(card("q").await.unwrap()), expected(None));
    }
    db.lock().unwrap().shell = shell("ide", true);
    refused("plain", "does not ask for a secret").await;
    refused("missing", "not found").await;

    let due = db.lock().unwrap().rows["s/q"]["expires_at"].clone();
    let past = json!(AgentMessage::now_ms() - 1);
    db.lock().unwrap().rows.get_mut("s/q").unwrap()["expires_at"] = past;
    let code = refused("q", "time for this secret is up").await;
    assert_eq!(code.as_deref(), Some("ask.secret_timed_out"));
    db.lock().unwrap().rows.get_mut("s/q").unwrap()["expires_at"] = due;
    answered(&deps, json!({"dismissed": true})).await.unwrap();
    refused("q", "already answered by chat").await;
    server.abort();
}

/// A turn of the chat itself withdraws its card for a secret, and no other
/// caller.
#[tokio::test]
async fn only_the_chats_own_turn_withdraws_its_secret_card() {
    use crate::clients::engine::session_stamp;
    let (deps, db, server) = with_shell().await;
    {
        let mut db = db.lock().unwrap();
        // This harness's connection, and another worker's.
        for worker in [crate::engine_worker_name(), "acp-x".to_owned()] {
            db.registrants.insert(format!("{worker}::fn"), worker);
        }
    }
    asks(&deps, "q", json!({})).await.unwrap();
    accept(&deps, "s", "t", "plain", &request(json!({})))
        .await
        .unwrap();
    let called = |worker: &str, session: Option<&str>, activation: bool| {
        let mut call = invocation(session.map(session_stamp), activation, Some(worker));
        call.caller.as_mut().unwrap().worker_id = Some(format!("conn-{worker}"));
        call
    };
    let withdraws = async |call: Option<iii_sdk::InvocationCtx>, question: &str| {
        let req = json!({"session_id": "s", "question_id": question});
        let withdrawal = withdraw_called(&deps, serde_json::from_value(req).unwrap());
        match call {
            Some(call) => iii_sdk::scope(call, Box::pin(withdrawal)).await,
            None => withdrawal.await,
        }
    };
    let own = crate::engine_worker_name();
    for call in [
        None,
        Some(called("acp-x", None, false)),
        Some(called("acp-x", Some("s"), false)),
        Some(called(&own, None, false)),
        Some(called(&own, Some("other"), false)),
        Some(called(&own, Some("s"), true)),
    ] {
        let error = withdraws(call, "q").await.unwrap_err();
        let code = error.rejected_code();
        assert_eq!(code.as_deref(), Some("ask.secret_not_withdrawn"), "{error}");
        assert!(error.to_string().contains("closes by itself"), "{error}");
    }
    assert_eq!(state_of(&db, "s", "q"), "open");
    withdraws(Some(called("acp-x", None, false)), "plain")
        .await
        .unwrap();
    let turn = called(&own, Some("s"), false);
    withdraws(Some(turn), "q").await.unwrap();
    assert_eq!(state_of(&db, "s", "q"), "withdrawn");
    server.abort();
}

// SAFETY RULE: what a person typed into the wrong place goes no further. An
// older client answers this card as it answers a question; whatever it sends
// is refused, and is in no entry, message, event, engine call or error.
#[tokio::test]
async fn a_typed_answer_is_refused_and_found_nowhere() {
    const MARKER: &str = "Zebra-marker-word";
    let (deps, db, server) = with_shell().await;
    asks(&deps, "q", json!({})).await.unwrap();
    let row = |fields: Value| {
        let mut row = json!({"header": "npm token"});
        for (field, value) in fields.as_object().unwrap() {
            row[field] = value.clone();
        }
        json!({"answers": [row]})
    };
    let mut answers = vec![
        row(json!({"other": MARKER})),
        row(json!({"choice": MARKER})),
        row(json!({"choices": [MARKER]})),
        row(json!({"attachments": [{"type": "image", "mime": "image/png", "data": MARKER}]})),
        row(json!({"attachments": [{"type": MARKER}]})),
        row(json!({"skipped": MARKER})),
        row(json!({"value": MARKER})),
        json!({"answers": MARKER}),
        json!({"answers": [{"header": MARKER}]}),
        json!({"dismissed": MARKER}),
        json!({"secret": MARKER}),
        json!({"secret": {"saved": MARKER}}),
        json!({"secret": {"value": MARKER}}),
        json!({"secret": {"saved": false}}),
        json!({"secret": {"saved": true, "refs": {"value": MARKER}}}),
        json!({"secret": {"saved": true, "kept_as": MARKER}}),
        json!({"secret": {}}),
    ];
    let with_both = row(json!({"other": MARKER}));
    answers.push(json!({"secret": {"saved": true}, "answers": with_both["answers"]}));
    for channel in ["chat", "control-plane", "kanban", "notification", "message"] {
        for fields in &answers {
            let mut fields = fields.clone();
            fields["by"] = json!({ "channel": channel });
            let error = match given(fields.clone()) {
                Ok(req) => answer(&deps, req).await.unwrap_err().to_string(),
                Err(error) => error.to_string(),
            };
            assert!(!error.contains(MARKER), "{fields}: {error}");
        }
    }
    let db = db.lock().unwrap();
    assert_eq!(db.rows["s/q"]["state"], "open");
    let found: Vec<&String> = db.frames.iter().filter(|f| f.contains(MARKER)).collect();
    assert!(found.is_empty(), "{found:?}");
    assert!(!json!(db.rows).to_string().contains(MARKER));
    assert!(db.sends.is_empty());
    server.abort();
}

// Prevents: a question answered with a secret's answer.
#[tokio::test]
async fn an_ordinary_question_takes_no_secret() {
    let (deps, _db, server) = with_shell().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    let error = answered(&deps, json!({"secret": {"saved": true}})).await;
    let error = error.unwrap_err().to_string();
    assert!(error.contains("does not ask for a secret"), "{error}");
    server.abort();
}

// SAFETY RULE: what the person writes in the chat is never taken for the
// secret: not when it is sent, not when that is tried again, not after a
// restart, and not through the console's old record.
#[tokio::test]
async fn a_message_never_answers_the_card() {
    let (deps, db, server) = with_shell().await;
    asks(&deps, "q", json!({"timeout_min": 60})).await.unwrap();
    let asked = asked_ago(&db, "s", "q", 60_000);
    let text = "npm token: made-up-value";
    send_settled(&deps, person_send("s", text)).await;
    let settled = settle_by_message(&deps, "s", asked + 1_000, text).await;
    assert!(settled.unwrap().is_empty());

    let typed = sent_with_key(&db, "msg-typed", "s", true);
    let rows = vec![
        card_result("t", "q"),
        user_row(&typed, text, asked + 1_000, None),
    ];
    db.lock().unwrap().transcripts.insert("s".into(), rows);
    assert_eq!(heal_answered(&deps, None).await.unwrap().settled, 0);

    use crate::ask_settlement::AskOutcome;
    for outcome in [AskOutcome::Answered, AskOutcome::Dismissed] {
        let settled = settle_legacy(&deps, "s", "q", outcome).await.unwrap();
        assert!(settled.is_none());
    }
    assert_eq!(state_of(&db, "s", "q"), "open");
    server.abort();
}

// Prevents: a card that ends without a value and leaves one behind, or an
// agent that then asks for it in the chat.
#[tokio::test]
async fn a_card_that_ends_without_a_value_lets_go_of_it() {
    for (how, state, text) in [
        ("declined", "dismissed", DECLINED_TEXT),
        ("timed out", "withdrawn", TIMED_OUT_TEXT),
        ("taken back", "withdrawn", CLOSED_TEXT),
        ("cleared", "dismissed", CLOSED_TEXT),
        ("stopped", "withdrawn", CLOSED_TEXT),
        ("archived", "withdrawn", CLOSED_TEXT),
    ] {
        let (deps, db, server) = with_shell().await;
        let entry = asks(&deps, "q", json!({})).await.unwrap();
        // The page saved it, and the harness has not heard yet.
        saved(&db, &entry, json!({"NPM_TOKEN": ONCE}));
        let card = json!({"session_id": "s", "question_id": "q", "by": {"channel": "chat"}});
        match how {
            "declined" => {
                answered(&deps, json!({"dismissed": true})).await.unwrap();
            }
            "timed out" => {
                let due = entry.expires_at.unwrap();
                expire(&deps, "s", "q", due).await.unwrap();
            }
            "taken back" => {
                let req = serde_json::from_value(card).unwrap();
                let closed = withdraw(&deps, req).await.unwrap();
                // This is what the agent reads.
                assert_eq!(closed.answer_text.as_deref(), Some(CLOSED_TEXT));
            }
            "cleared" => {
                let req = serde_json::from_value(card).unwrap();
                dismiss(&deps, req).await.unwrap();
            }
            "stopped" => {
                let asked_at = deps.cancels.tick(None);
                close_later(&deps, "s", Closing::Stopped { asked_at });
            }
            _ => close_later(
                &deps,
                "s",
                Closing::Archived {
                    heard_at: AgentMessage::now_ms(),
                },
            ),
        }
        settles_to(&db, "s", "q", state).await;
        forgets(&db, &entry).await;
        let row = db.lock().unwrap().rows["s/q"].clone();
        assert_eq!(row["answer_text"], text, "{how}");
        assert_eq!(row["secret"].get("refs"), None, "{how}");
        // Only an end that nobody caused by hand elsewhere is told.
        let hears = ["declined", "timed out"].contains(&how);
        assert_eq!(told(&db), hears.then(|| text.to_owned()), "{how}");
        // The page comes too late.
        let late = answered(&deps, json!({"secret": {"saved": true}})).await;
        let late = late.unwrap_err();
        let code = late.rejected_code();
        let expected = (how == "timed out").then_some("ask.secret_timed_out");
        assert_eq!(code.as_deref(), expected, "{how}: {late}");
        until("it waits for nobody", || needs_you(&deps).is_empty()).await;
        server.abort();
    }
}

// Prevents: a stop that waits for the secrets worker, or a value that stays
// because that worker was away when its card closed.
#[tokio::test]
async fn a_value_is_forgotten_once_the_secrets_worker_is_back() {
    let (deps, db, server) = with_shell().await;
    let entry = asks(&deps, "q", json!({})).await.unwrap();
    db.lock().unwrap().secrets_down = true;
    let req = json!({"session_id": "s", "question_id": "q"});
    withdraw(&deps, serde_json::from_value(req).unwrap())
        .await
        .unwrap();
    let tried = || {
        let db = db.lock().unwrap();
        db.calls.iter().any(|f| f == "secrets::once::forget")
    };
    until("it is tried", tried).await;
    db.lock().unwrap().secrets_down = false;
    forgets(&db, &entry).await;

    // A restart in between: the closed card lets go of it again.
    db.lock().unwrap().forgotten.clear();
    recover(&deps).await.unwrap();
    forgets(&db, &entry).await;
    server.abort();
}

// Prevents: a value that outlives the card's time because the chat can't be told
// that the time is up.
#[tokio::test]
async fn a_value_is_forgotten_also_when_the_agent_cannot_be_told() {
    for how in ["timed out", "declined"] {
        let (deps, db, server) = with_shell().await;
        let entry = asks(&deps, "q", json!({})).await.unwrap();
        saved(&db, &entry, json!({"NPM_TOKEN": ONCE}));
        db.lock().unwrap().fail_sends = 1_000;
        if how == "declined" {
            answered(&deps, json!({"dismissed": true}))
                .await
                .unwrap_err();
        } else {
            let due = entry.expires_at.unwrap();
            expire(&deps, "s", "q", due).await.unwrap_err();
        }
        forgets(&db, &entry).await;
        assert_eq!(state_of(&db, "s", "q"), "answering", "{how}");
        // A restart meanwhile: it is forgotten again, and still not told.
        db.lock().unwrap().forgotten.clear();
        recover(&deps).await.unwrap();
        forgets(&db, &entry).await;
        assert_eq!(state_of(&db, "s", "q"), "answering", "{how}");
        server.abort();
    }
}

// Prevents: a stop that closes ordinary questions, or the card of what the
// person started after it.
#[tokio::test]
async fn a_stop_closes_only_the_stopped_chats_secret_card() {
    let (deps, db, server) = with_shell().await;
    asks(&deps, "q", json!({})).await.unwrap();
    accept(&deps, "s", "t", "plain", &request(json!({})))
        .await
        .unwrap();
    let asked_at = deps.cancels.tick(None);
    let mut turn = crate::state::get_turn_unhydrated(&deps.iii, "s", 1000)
        .await
        .unwrap()
        .unwrap();
    turn.turn_id = "t".into();
    turn.opened_at = Some(deps.cancels.tick(None));
    crate::state::put_turn(&deps.iii, &turn, 1000)
        .await
        .unwrap();
    crate::ask_store::secret::close(&deps, "s", Closing::Stopped { asked_at })
        .await
        .unwrap();
    assert_eq!(state_of(&db, "s", "q"), "open", "its turn began since");

    turn.opened_at = Some(asked_at - 1);
    crate::state::put_turn(&deps.iii, &turn, 1000)
        .await
        .unwrap();
    crate::ask_store::secret::close(&deps, "s", Closing::Stopped { asked_at })
        .await
        .unwrap();
    assert_eq!(state_of(&db, "s", "q"), "withdrawn");
    assert_eq!(
        db.lock().unwrap().rows["s/q"]["withdraw"]["reason"],
        "turn_stopped"
    );
    assert_eq!(state_of(&db, "s", "plain"), "open");
    server.abort();
}

// Prevents: a stop that a restart undoes, when the saved answer had not reached
// the agent: it was delivered then, with a value that still worked.
#[tokio::test]
async fn a_stop_lets_go_of_a_saved_value_whose_answer_is_on_its_way() {
    for stopped_after in [true, false] {
        let (deps, db, server) = with_shell().await;
        let entry = asks(&deps, "q", json!({})).await.unwrap();
        saved(&db, &entry, json!({"NPM_TOKEN": ONCE}));
        let before = deps.cancels.tick(None);
        db.lock().unwrap().fail_close = true;
        let undelivered = answered(&deps, json!({"secret": {"saved": true}})).await;
        assert!(undelivered.is_err());
        assert_eq!(state_of(&db, "s", "q"), "answering");
        let asked_at = if stopped_after {
            deps.cancels.tick(None)
        } else {
            before
        };
        crate::ask_store::secret::close(&deps, "s", Closing::Stopped { asked_at })
            .await
            .unwrap();
        if stopped_after {
            forgets(&db, &entry).await;
        } else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(db.lock().unwrap().forgotten.is_empty(), "given since");
        }
        server.abort();
    }
}

// Prevents: an archive that is worked off late closing the card a chat asked
// after it was brought back.
#[tokio::test]
async fn an_archive_leaves_a_card_that_was_asked_since() {
    let (deps, db, server) = with_shell().await;
    let entry = asks(&deps, "q", json!({})).await.unwrap();
    let archived = |heard_at: i64| Closing::Archived { heard_at };
    crate::ask_store::secret::close(&deps, "s", archived(entry.asked_at - 1))
        .await
        .unwrap();
    assert_eq!(state_of(&db, "s", "q"), "open");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(db.lock().unwrap().forgotten.is_empty(), "asked since");
    crate::ask_store::secret::close(&deps, "s", archived(entry.asked_at))
        .await
        .unwrap();
    assert_eq!(state_of(&db, "s", "q"), "withdrawn");
    forgets(&db, &entry).await;
    server.abort();
}

// Prevents: a value for one use that outlives its chat. It belongs to the
// chat, also when the agent has been told of it.
#[tokio::test]
async fn an_archived_or_deleted_chat_forgets_what_it_saved_for_one_use() {
    for how in [
        "archived",
        "deleted",
        "archived while the harness was off",
        "answered, then archived while the harness was off",
    ] {
        let (deps, db, server) = with_shell().await;
        let entry = asks(&deps, "q", json!({})).await.unwrap();
        if how != "archived while the harness was off" {
            saved(&db, &entry, json!({"NPM_TOKEN": ONCE}));
            answered(&deps, json!({"secret": {"saved": true}}))
                .await
                .unwrap();
            assert!(db.lock().unwrap().forgotten.is_empty());
        }
        match how {
            "archived" => close_later(
                &deps,
                "s",
                Closing::Archived {
                    heard_at: AgentMessage::now_ms(),
                },
            ),
            "deleted" => purge(&deps, "s").await.unwrap(),
            "archived while the harness was off" => {
                db.lock().unwrap().metadata = Some(json!({"archived_at": 1}));
                recover(&deps).await.unwrap();
                settles_to(&db, "s", "q", "withdrawn").await;
            }
            _ => {
                // The chat goes on: a restart leaves the value to the agent.
                recover(&deps).await.unwrap();
                tokio::time::sleep(Duration::from_millis(100)).await;
                assert!(db.lock().unwrap().forgotten.is_empty());
                db.lock().unwrap().metadata = Some(json!({"archived_at": 1}));
                recover(&deps).await.unwrap();
            }
        }
        forgets(&db, &entry).await;
        server.abort();
    }
}

// Prevents: a restart that gives a card its whole time again, or none.
#[tokio::test]
async fn the_deadline_survives_a_restart() {
    let (deps, db, server) = with_shell().await;
    asks(&deps, "q", json!({})).await.unwrap();
    // As a new process finds it: no timer, and a second left.
    deps.ask_timers.cancel("ask-expiry:s/q");
    let due = AgentMessage::now_ms() + 1_000;
    db.lock().unwrap().rows.get_mut("s/q").unwrap()["expires_at"] = json!(due);
    recover(&deps).await.unwrap();
    assert_eq!(state_of(&db, "s", "q"), "open");
    settles_to(&db, "s", "q", "withdrawn").await;
    assert!(AgentMessage::now_ms() >= due);
    assert_eq!(told(&db).as_deref(), Some(TIMED_OUT_TEXT));
    server.abort();
}

// Prevents: a computer that slept past the deadline still taking the answer
// before the timer has run.
#[tokio::test]
async fn an_answer_after_the_deadline_is_refused() {
    let (deps, db, server) = with_shell().await;
    let entry = asks(&deps, "q", json!({})).await.unwrap();
    deps.ask_timers.cancel("ask-expiry:s/q");
    saved(&db, &entry, json!({"NPM_TOKEN": ONCE}));
    let past = json!(AgentMessage::now_ms() - 1);
    db.lock().unwrap().rows.get_mut("s/q").unwrap()["expires_at"] = past;
    let error = answered(&deps, json!({"secret": {"saved": true}})).await;
    let code = error.unwrap_err().rejected_code();
    assert_eq!(code.as_deref(), Some("ask.secret_timed_out"));
    assert_eq!(told(&db), None);
    server.abort();
}

// Prevents: a harness worker posing as this card: `harness::ask::open` keeps
// no such object, so its card stays the question it is.
#[test]
fn a_workers_card_carries_no_secret_object() {
    let card: crate::ask::CardRequest = serde_json::from_value(json!({
        "questions": [{"header": "H", "question": "Q?",
            "options": [{"label": "a"}, {"label": "b"}]}],
        "secret": {"request_id": "x", "label": "npm token"}
    }))
    .unwrap();
    assert!(card.card.is_empty());
    assert!(!json!(card).to_string().contains("npm token"));
}

/// An open card the person opened for a call of `turn`, as the store keeps it.
pub(crate) async fn store_users_card(deps: &Deps, session: &str, turn: &str) {
    let ask = request(json!({}));
    let card = CardObjects::default();
    let asker = Asking {
        session_id: session,
        turn_id: turn,
        question_id: "secret_for_c1_1",
        parent_session_id: None,
        waits_on: None,
    };
    let entry = new_entry(deps, asker, &ask, &card, None).await.unwrap();
    let secret = json!({"label": "SHOP_TOKEN", "reason": "made up", "reader": "ide", "for_call": "c1",
        "expires_at": i64::MAX, "fields": [{"name": "SHOP_TOKEN", "label": "SHOP_TOKEN"}]});
    let entry = Entry {
        secret: serde_json::from_value(secret).unwrap(),
        ..entry
    };
    assert!(cas(deps, None, &entry).await.unwrap());
}

mod for_a_failed_call {
    use super::*;
    use crate::ask_secret::failed_call::FailedCallRequest;
    use crate::ask_secret::failed_call::tests::{lacks, publish, ran};
    use crate::ask_store::secret::{close, open_for};

    /// Call `c1` of the chat `s` lacked SHOP_TOKEN.
    async fn failed() -> (Deps, Db, tokio::task::JoinHandle<()>) {
        let (deps, db, server) = with_shell().await;
        let path = ran("shell::exec", publish(), lacks(&["SHOP_TOKEN"]));
        db.lock().unwrap().transcripts.insert("s".into(), path);
        (deps, db, server)
    }

    async fn click(deps: &Deps) -> Result<Entry, HarnessError> {
        let request = json!({"session_id": "s", "function_call_id": "c1",
            // What a client says beside the ids counts for nothing.
            "command": {"command": "made-up"}, "names": ["PATH"]});
        let request: FailedCallRequest = serde_json::from_value(request).unwrap();
        let opened = open_for(deps, request).await?;
        get(deps, "s", &opened.question_id).await
    }

    fn rows(db: &Db) -> Vec<Value> {
        let db = db.lock().unwrap();
        let path = &db.transcripts["s"];
        path.iter()
            .filter(|row| row.to_string().contains("secret_card"))
            .cloned()
            .collect()
    }

    fn sent(db: &Db) -> Vec<String> {
        db.lock().unwrap().sends.values().cloned().collect()
    }

    async fn answers(deps: &Deps, entry: &Entry, how: Value) -> Entry {
        let mut fields = json!({"question_id": entry.question_id});
        fields
            .as_object_mut()
            .unwrap()
            .extend(how.as_object().unwrap().clone());
        answered(deps, fields).await.unwrap()
    }

    // Prevents: a card for anything but the call that failed, words of the
    // client on it, and a row in the chat that says more than which card.
    #[tokio::test]
    async fn a_click_opens_the_card_of_exactly_that_call() {
        let (deps, db, server) = failed().await;
        let entry = click(&deps).await.unwrap();
        let card = entry.secret.as_ref().unwrap();
        assert_eq!(json!(card.call.as_ref().unwrap().command), publish());
        assert_eq!(card.for_call.as_deref(), Some("c1"));
        assert_eq!(card.fields[0].name, "SHOP_TOKEN");
        assert_eq!(entry.turn_id, "t", "the turn that made the call");
        assert!(sent(&db).is_empty(), "the agent hears nothing yet");
        let [row] = rows(&db).try_into().unwrap();
        assert_eq!(
            row["custom"],
            json!({"custom_type": "secret_card",
                "data": {"session_id": "s", "question_id": entry.question_id}})
        );
        // Again while it is open: the same card, and no second row.
        assert_eq!(click(&deps).await.unwrap().question_id, entry.question_id);
        assert_eq!(rows(&db).len(), 1);
        server.abort();
    }

    // Prevents: "Not now" and a card left alone telling an agent about a card it
    // never asked for, or closing the way for another click.
    #[tokio::test]
    async fn the_agent_hears_only_of_a_saved_secret() {
        let (deps, db, server) = failed().await;
        let first = click(&deps).await.unwrap();
        let closed = answers(&deps, &first, json!({"dismissed": true})).await;
        assert_eq!(closed.state, AskState::Dismissed);
        forgets(&db, &first).await;
        assert!(sent(&db).is_empty());

        let second = click(&deps).await.unwrap();
        assert_ne!(second.question_id, first.question_id);
        assert_ne!(request_id(&second), request_id(&first));
        saved(&db, &second, json!({"SHOP_TOKEN": ONCE}));
        let closed = answers(&deps, &second, json!({"secret": {"saved": true}})).await;
        assert_eq!(closed.state, AskState::Answered);
        let [told] = sent(&db).try_into().unwrap();
        assert!(told.contains("said that SHOP_TOKEN isn't set"), "{told}");
        assert!(told.contains(ONCE) && told.contains("publish.sh"), "{told}");
        assert!(!told.contains("made-up output"), "{told}");
        server.abort();
    }

    #[tokio::test]
    async fn a_card_whose_time_is_up_tells_the_agent_nothing() {
        let (deps, db, server) = failed().await;
        let entry = click(&deps).await.unwrap();
        let due = entry.expires_at.unwrap();
        expire(&deps, "s", &entry.question_id, due).await.unwrap();
        let entry = get(&deps, "s", &entry.question_id).await.unwrap();
        assert_eq!(entry.state, AskState::Withdrawn);
        assert!(sent(&db).is_empty());
        server.abort();
    }

    // Prevents: a card for a call that doesn't fit, and one where the agent
    // couldn't get one either.
    #[tokio::test]
    async fn what_does_not_fit_opens_no_card_and_says_why() {
        let (deps, db, server) = failed().await;
        let refused = async |why: &str| {
            let error = click(&deps).await.unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
            assert!(rows(&db).is_empty() && db.lock().unwrap().rows.is_empty());
        };
        let is = |path: Vec<Value>| {
            db.lock().unwrap().transcripts.insert("s".into(), path);
        };
        let other = json!({"command": "sh", "args": ["other.sh"], "cwd": "/w"});
        is(ran("shell::exec", other, lacks(&["SHOP_TOKEN"])));
        refused("doesn't fit the call").await;
        is(ran("made-up::exec", publish(), lacks(&["SHOP_TOKEN"])));
        refused("no such call").await;
        is(ran("shell::exec", publish(), lacks(&["PATH"])));
        refused("can't take a secret").await;
        // A row without a card behind it.
        is(vec![
            json!({"entry_id": "e_none", "custom": {"custom_type": "made-up",
            "data": {"session_id": "s", "question_id": "none"}}}),
        ]);
        assert!(find(&deps, "s", "none").await.unwrap().is_none());

        is(ran("shell::exec", publish(), lacks(&["SHOP_TOKEN"])));
        db.lock().unwrap().shell = shell("ide", false);
        refused("No worker here").await;
        server.abort();
    }

    // Prevents: two clicks, or the agent and the person at once, with a card each.
    #[tokio::test]
    async fn a_chat_has_one_open_card_whoever_asked() {
        let (deps, db, server) = failed().await;
        // At once: whoever comes second is told, and gets no card of its own.
        let (clicked, asked) = tokio::join!(click(&deps), asks(&deps, "q0", json!({})));
        assert!(clicked.is_ok() != asked.is_ok(), "{clicked:?} {asked:?}");
        let open = all(&deps).await.unwrap().into_iter().filter(Entry::is_open);
        for entry in open.collect::<Vec<_>>() {
            let q = entry.question_id.clone();
            answered(&deps, json!({"question_id": q, "dismissed": true}))
                .await
                .unwrap();
        }
        let (one, two) = tokio::join!(click(&deps), click(&deps));
        let (one, two) = (one.unwrap(), two.unwrap());
        assert_eq!(one.question_id, two.question_id);
        let mine = |row: &Value| row.to_string().contains(&one.question_id);
        assert_eq!(rows(&db).iter().filter(|row| mine(row)).count(), 1);
        // The agent isn't told to wait for a card it will hear nothing of.
        let refused = asks(&deps, "q", json!({})).await.unwrap_err();
        assert!(refused.contains("Do not wait for it"), "{refused}");
        answers(&deps, &one, json!({"dismissed": true})).await;
        asks(&deps, "q", json!({})).await.unwrap();
        let error = click(&deps).await.unwrap_err().to_string();
        assert!(
            error.contains("Another card for a secret is open"),
            "{error}"
        );
        server.abort();
    }

    // Prevents: a chat that reads "awaiting answer" for a card no turn ended on,
    // which nothing would clear once the card closes without a word.
    #[tokio::test]
    async fn no_agent_waits_for_the_persons_own_card() {
        let (deps, _db, server) = failed().await;
        let entry = click(&deps).await.unwrap();
        assert!(entry.is_open());
        assert_eq!(waits_for_answer(&deps, "s").await.unwrap(), None);
        assert_eq!(open_count(&deps, "s").await.unwrap(), 0);
        server.abort();
    }

    // Prevents: a card that is open and nowhere to be seen, after a restart
    // between the two writes.
    #[tokio::test]
    async fn a_second_click_brings_back_a_lost_row() {
        let (deps, db, server) = failed().await;
        let entry = click(&deps).await.unwrap();
        let path = ran("shell::exec", publish(), lacks(&["SHOP_TOKEN"]));
        db.lock().unwrap().transcripts.insert("s".into(), path);
        assert!(rows(&db).is_empty());
        assert_eq!(click(&deps).await.unwrap().question_id, entry.question_id);
        assert_eq!(rows(&db).len(), 1);
        server.abort();
    }

    // Prevents: a reference for iii's agent sent to another one that runs the
    // chat since.
    #[tokio::test]
    async fn a_chat_another_agent_runs_gets_no_card() {
        let (deps, db, server) = failed().await;
        let meta = json!({"session_id": "s", "harness": "claude-code", "metadata": {}});
        db.lock().unwrap().sessions.insert("s".into(), meta);
        let error = click(&deps).await.unwrap_err().to_string();
        assert!(error.contains("Another agent runs this chat"), "{error}");
        // A person reads it: no code of the harness's before it.
        assert!(!error.contains("harness/"), "{error}");
        assert!(rows(&db).is_empty());
        // Moved between the click and Save.
        db.lock().unwrap().sessions.clear();
        let entry = click(&deps).await.unwrap();
        saved(&db, &entry, json!({"SHOP_TOKEN": ONCE}));
        let meta = json!({"session_id": "s", "harness": "claude-code", "metadata": {}});
        db.lock().unwrap().sessions.insert("s".into(), meta);
        let how = json!({"question_id": entry.question_id, "secret": {"saved": true}});
        let code = answered(&deps, how).await.unwrap_err().rejected_code();
        assert_eq!(code.as_deref(), Some("ask.secret_other_agent"));
        assert!(sent(&db).is_empty());
        server.abort();
    }

    #[tokio::test]
    async fn an_archived_chat_gets_no_card() {
        let (deps, db, server) = failed().await;
        let meta = json!({"session_id": "s", "metadata": {"archived_at": 5}});
        db.lock().unwrap().sessions.insert("s".into(), meta);
        let error = click(&deps).await.unwrap_err().to_string();
        assert!(error.contains("is archived"), "{error}");
        server.abort();
    }

    // Prevents: the agent closing the card while the person types.
    #[tokio::test]
    async fn the_chats_own_turn_does_not_withdraw_the_persons_card() {
        let (deps, db, server) = failed().await;
        let own = crate::engine_worker_name();
        db.lock()
            .unwrap()
            .registrants
            .insert(format!("{own}::fn"), own.clone());
        let entry = click(&deps).await.unwrap();
        let stamp = crate::clients::engine::session_stamp("s");
        let mut call = invocation(Some(stamp), false, Some(&own));
        call.caller.as_mut().unwrap().worker_id = Some(format!("conn-{own}"));
        let req = json!({"session_id": "s", "question_id": entry.question_id});
        let withdrawal = withdraw_called(&deps, serde_json::from_value(req).unwrap());
        let error = iii_sdk::scope(call, Box::pin(withdrawal))
            .await
            .unwrap_err();
        assert_eq!(
            error.rejected_code().as_deref(),
            Some("ask.secret_not_withdrawn")
        );
        assert_eq!(state_of(&db, "s", &entry.question_id), "open");
        server.abort();
    }

    // Prevents: a card opened right after Stop that closes by itself.
    #[tokio::test]
    async fn a_stop_closes_the_persons_card_only_if_it_was_open_before() {
        let (deps, db, server) = failed().await;
        let entry = click(&deps).await.unwrap();
        for (asked_at, state) in [
            (entry.asked_at - 1, "open"),
            (entry.asked_at + 1, "withdrawn"),
        ] {
            close(&deps, "s", Closing::Stopped { asked_at })
                .await
                .unwrap();
            assert_eq!(state_of(&db, "s", &entry.question_id), state);
        }
        assert!(sent(&db).is_empty());
        server.abort();
    }
}
