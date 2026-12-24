//! Side chats of a conversation another harness runs (`foreign.rs`), with a
//! fake worker `acp-fake` on the fake engine of `tests.rs`.

use std::collections::BTreeSet;

use super::foreign::FIRST_NOTE;
use super::tests::{Fake, MAIN, assistant, code};
use super::*;
use crate::functions::ext_turn::{self, ExtTurnRecord};

const POINT: &str = "acp-fake::harness::fork-point";
const FORK: &str = "acp-fake::harness::fork";
const TURN: &str = "acp-fake::harness::turn";

fn describe(side_chats: bool) -> Value {
    json!({ "id": "acp-fake", "name": "Fake", "worker": "fake", "state": "ready",
            "capabilities": { "side_chats": side_chats, "effort": true } })
}

/// The conversation's last turn, running: a side chat opens in the middle of
/// its work.
fn running() -> ExtTurnRecord {
    serde_json::from_value(json!({
        "session_id": MAIN, "turn_id": "t_main", "harness": "acp-fake",
        "namespace": "acp-fake", "name": "Fake", "worker": "fake",
        "status": "running", "started_at": 1, "user_entry_id": "e_u2",
        "model": "fake-small", "provider": "acp-fake", "thinking_level": "low",
        "cwd": "/w/web", "account": { "id": "studio", "source": "project" },
        "context": { "used": 1200, "size": 200000 },
    }))
    .unwrap()
}

async fn conversation(side_chats: bool) -> Fake {
    let fake = Fake::with_conversation().await;
    {
        let mut data = fake.data.lock().unwrap();
        data.sessions.get_mut(MAIN).unwrap()["harness"] = json!("acp-fake");
        data.state
            .retain(|(_, key), _| key != MAIN && !key.starts_with("s_main"));
        data.foreign = BTreeMap::from([
            ("acp-fake::harness::describe".into(), describe(side_chats)),
            (
                POINT.into(),
                json!({ "found": true, "entry_id": "e_a1", "through_entry_id": "e_a1",
                        "point": "row-1" }),
            ),
            (FORK.into(), json!({ "forked": true })),
            (TURN.into(), json!({ "accepted": true })),
        ]);
    }
    crate::discovery::apply_with_internal(
        &fake.deps.functions,
        vec![],
        Some(BTreeSet::from(
            ["acp-fake::harness::describe", TURN, POINT, FORK].map(String::from),
        )),
    )
    .await;
    assert!(
        ext_turn::swap_record(&fake.deps, None, Some(&running()))
            .await
            .unwrap()
    );
    fake
}

async fn ask(fake: &Fake, entry_id: Option<&str>) -> Result<SideChatOpenResponse, HarnessError> {
    open(
        &fake.deps,
        SideChatOpenRequest {
            session_id: MAIN.into(),
            entry_id: entry_id.map(str::to_string),
            quote: None,
        },
    )
    .await
}

fn answers(fake: &Fake, function: &str, answer: Value) {
    let mut data = fake.data.lock().unwrap();
    data.foreign.insert(function.into(), answer);
}

/// The side chat's turn ended, its agent having said `reply`.
async fn ended(fake: &Fake, side_chat: &str, status: TurnStatus, reply: Option<&str>) {
    let running = ext_turn::get_record(&fake.deps, side_chat)
        .await
        .unwrap()
        .unwrap();
    if let Some(reply) = reply {
        let mut data = fake.data.lock().unwrap();
        data.entries.get_mut(side_chat).unwrap().push(
            json!({ "entry_id": format!("cc_{}", running.turn_id), "message": assistant(reply) }),
        );
    }
    let done = ExtTurnRecord {
        status,
        ended_at: Some(9),
        reason: (status == TurnStatus::Failed).then(|| "no credit".into()),
        ..running.clone()
    };
    foreign::record_summary(&fake.deps.session().await, &done).await;
    assert!(
        ext_turn::swap_record(&fake.deps, Some(&running), Some(&done))
            .await
            .unwrap()
    );
}

async fn until_running(fake: &Fake, side_chat: &str) -> ExtTurnRecord {
    for _ in 0..200 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let record = ext_turn::get_record(&fake.deps, side_chat).await.unwrap();
        if let Some(record) = record.filter(|r| r.status == TurnStatus::Running) {
            return record;
        }
    }
    panic!("no turn of {side_chat} runs");
}

// Prevents: a side chat of a Claude Code conversation refused as one with
// "no turn yet", or one that touches the conversation it is about.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_copies_the_agents_session_and_locks_what_the_conversation_runs_on() {
    let fake = conversation(true).await;
    let (main, record) = (fake.session(MAIN), json!(running()));
    let opened = ask(&fake, None).await.unwrap();
    let sid = opened.session_id.clone();

    assert_eq!(
        fake.calls_to(POINT)[0]["entry_id"],
        Value::Null,
        "the worker picks the newest finished reply"
    );
    let forked = &fake.calls_to(FORK)[0];
    assert_eq!(forked["session_id"], MAIN);
    assert_eq!(forked["side_session_id"], json!(sid));
    assert_eq!(forked["point"], "row-1");
    let meta = &opened.meta["metadata"];
    assert_eq!(meta[SIDE_CHAT_OF], MAIN);
    // e_u1, the runtime context and e_a1 were copied: two are messages.
    assert_eq!(
        meta[SIDE_CHAT_FORK_POINT],
        json!({ "entry_id": "e_a1", "message_count": 2 })
    );
    assert_eq!(meta[SIDE_CHAT_LOCK]["model"], "fake-small");
    assert_eq!(meta[SIDE_CHAT_LOCK]["account"], "studio");
    let lock = fake.state(LOCK_SCOPE, &sid);
    assert_eq!(lock["thinking_level"], "low");
    assert_eq!(lock["fs_scope"]["root"], "/w/web");
    assert_eq!(lock["account"]["id"], "studio");

    let own = ext_turn::get_record(&fake.deps, &sid)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(own.status, TurnStatus::Completed);
    assert_ne!(own.turn_id, "t_main");
    assert!(own.user_entry_id.is_none() && own.context.is_some());
    // The conversation, in the middle of its turn, is as it was.
    assert_eq!(fake.session(MAIN), main);
    let after = ext_turn::get_record(&fake.deps, MAIN).await.unwrap();
    assert_eq!(json!(after.unwrap()), record);
    for call in [
        "session::append",
        "session::patch-meta",
        "session::set-status",
    ] {
        assert!(fake.calls_to(call).iter().all(|p| p["session_id"] != MAIN));
    }

    // Nothing sent: closing deletes it.
    let closed = close(&fake.deps, SideChatRequest { session_id: sid })
        .await
        .unwrap();
    assert!(closed.deleted);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_at_a_message_of_the_person_starts_from_the_reply_before_it() {
    let fake = conversation(true).await;
    ask(&fake, Some("e_u2")).await.unwrap();
    assert_eq!(fake.calls_to(POINT)[0]["entry_id"], "e_a1");
    ask(&fake, Some("e_a2")).await.unwrap();
    assert_eq!(fake.calls_to(POINT)[1]["entry_id"], "e_a2");
    let before_all = ask(&fake, Some("e_u1")).await.unwrap_err();
    assert_eq!(code(&before_all).as_deref(), Some("nothing_to_fork"));
    let unknown = ask(&fake, Some("e_none")).await.unwrap_err();
    assert_eq!(code(&unknown).as_deref(), Some("not_found"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_cannot_copy_its_session_is_refused_by_name() {
    let fake = conversation(false).await;
    let error = ask(&fake, None).await.unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_unsupported"));
    assert!(
        error
            .to_string()
            .contains("Fake conversations cannot open side chats.")
    );
    assert!(fake.calls_to(POINT).is_empty() && fake.calls_to("session::fork").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_point_or_a_copy_that_fails_says_why_and_leaves_no_side_chat() {
    let fake = conversation(true).await;
    for (reason, refusal) in [
        ("still_writing", "side_chat_point_unavailable"),
        ("not_in_session", "side_chat_point_unavailable"),
        ("not_followed", "side_chat_point_unavailable"),
        ("no_reply", "nothing_to_fork"),
    ] {
        answers(&fake, POINT, json!({ "found": false, "reason": reason }));
        let error = ask(&fake, None).await.unwrap_err();
        assert_eq!(code(&error).as_deref(), Some(refusal), "{reason}");
    }
    assert!(fake.calls_to("session::fork").is_empty());

    answers(
        &fake,
        POINT,
        json!({ "found": true, "entry_id": "e_a1", "point": "row-1" }),
    );
    answers(
        &fake,
        FORK,
        json!({ "forked": false, "message": "disk full" }),
    );
    let error = ask(&fake, None).await.unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_copy_failed"));
    assert!(error.to_string().contains("disk full"), "{error}");
    let sessions: Vec<String> = fake.data.lock().unwrap().sessions.keys().cloned().collect();
    assert_eq!(sessions, [MAIN]);
    assert_eq!(fake.state(LOCK_SCOPE, "s_fork1"), Value::Null);
    assert!(
        ext_turn::get_record(&fake.deps, "s_fork1")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agents_conversation_opens_none() {
    let fake = conversation(true).await;
    let child = ExtTurnRecord {
        parent_session_id: Some("s_root".into()),
        ..running()
    };
    assert!(
        ext_turn::swap_record(&fake.deps, Some(&running()), Some(&child))
            .await
            .unwrap()
    );
    let error = ask(&fake, None).await.unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_point_unavailable"));
    assert!(fake.calls_to(POINT).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_runs_on_the_lock_and_tells_the_agent_once_where_it_is() {
    let fake = conversation(true).await;
    let sid = ask(&fake, None).await.unwrap().session_id;

    let other = fake
        .send(&sid, json!({ "message": "Hi", "model": "fake-large" }))
        .await
        .unwrap_err();
    assert_eq!(code(&other).as_deref(), Some("side_chat_locked"));
    let aloud = fake
        .send(
            &sid,
            json!({ "message": "Hi", "options": { "voice": { "returnable": true } } }),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&aloud).as_deref(), Some("unsupported_by_harness"));
    assert!(fake.calls_to(TURN).is_empty());

    fake.send(&sid, json!({ "message": "Why five tries?" }))
        .await
        .unwrap();
    let turn = &fake.calls_to(TURN)[0];
    assert_eq!(turn["session_id"], json!(sid));
    assert_eq!(turn["model"], "fake-small");
    assert_eq!(turn["thinking_level"], "low");
    assert_eq!(turn["cwd"], "/w/web");
    assert_eq!(turn["note"], FIRST_NOTE);
    assert_eq!(turn["message"]["content"][0]["text"], "Why five tries?");
    assert_eq!(fake.session(&sid)["title"], "Why five tries?");
    // The person reads their own words alone.
    let said = fake.calls_to("session::append");
    assert!(said.iter().all(|p| !p.to_string().contains(FIRST_NOTE)));

    ended(&fake, &sid, TurnStatus::Completed, Some("They back off.")).await;
    fake.send(&sid, json!({ "message": "And then?" }))
        .await
        .unwrap();
    assert!(fake.calls_to(TURN)[1]["note"].is_null());
    assert_eq!(fake.session(&sid)["title"], "Why five tries?");

    // Kept, it is a conversation of its own: any model, no lock.
    ended(&fake, &sid, TurnStatus::Completed, None).await;
    keep(
        &fake.deps,
        SideChatRequest {
            session_id: sid.clone(),
        },
    )
    .await
    .unwrap();
    fake.send(
        &sid,
        json!({ "message": "Go", "model": "fake-large", "provider": "acp-fake" }),
    )
    .await
    .unwrap();
    assert_eq!(fake.calls_to(TURN)[2]["model"], "fake-large");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_joins_the_side_chat_with_its_items() {
    let fake = conversation(true).await;
    let sid = ask(&fake, None).await.unwrap().session_id;
    fake.send(&sid, json!({ "message": "Why five tries?" }))
        .await
        .unwrap();
    let summary = |items: bool| {
        let (deps, session_id) = (fake.deps.clone(), sid.clone());
        tokio::spawn(async move {
            summarize(&deps, SideChatSummarizeRequest { session_id, items }).await
        })
    };
    let busy = summary(true).await.unwrap().unwrap_err();
    assert_eq!(code(&busy).as_deref(), Some("side_chat_busy"));
    ended(
        &fake,
        &sid,
        TurnStatus::Completed,
        Some("The wait doubles."),
    )
    .await;

    let asked = summary(true);
    let turn = until_running(&fake, &sid).await;
    let note = turn.note.clone().unwrap();
    assert!(
        note.ends_with("\n[1] person: Why five tries?\n[2] you: The wait doubles."),
        "{note}"
    );
    ended(
        &fake,
        &sid,
        TurnStatus::Completed,
        Some("Five tries stay. [1]"),
    )
    .await;
    let answer = asked.await.unwrap().unwrap();
    let reply = format!("cc_{}", turn.turn_id);
    assert_eq!(answer.entry_id.as_deref(), Some(reply.as_str()));
    let items = json!(answer.items);
    assert_eq!(items[0]["text"], "Five tries stay.");
    assert!(items[0]["entry_id"].is_string());
    let meta = fake.session(&sid)["metadata"].clone();
    assert_eq!(meta[SIDE_CHAT_SUMMARIES], json!([reply]));
    assert_eq!(
        meta[summary::SIDE_CHAT_SUMMARY_ITEMS][&reply]["items"],
        items
    );

    // One without items, and an ordinary reply, which is no summary.
    summary(false).await.unwrap().unwrap();
    until_running(&fake, &sid).await;
    ended(&fake, &sid, TurnStatus::Completed, Some("All good.")).await;
    fake.send(&sid, json!({ "message": "Thanks" }))
        .await
        .unwrap();
    ended(&fake, &sid, TurnStatus::Completed, Some("Welcome.")).await;
    let kept = fake.session(&sid)["metadata"][SIDE_CHAT_SUMMARIES].clone();
    assert_eq!(kept.as_array().unwrap().len(), 2);

    let asked = summary(true);
    until_running(&fake, &sid).await;
    ended(&fake, &sid, TurnStatus::Failed, None).await;
    let error = asked.await.unwrap().unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_summary_failed"));
    assert!(error.to_string().contains("no credit"));
}

// `items` numbers what was said in the side chat, never what was copied.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_nothing_was_said_in_concluded_nothing() {
    let fake = conversation(true).await;
    let sid = ask(&fake, None).await.unwrap().session_id;
    let answer = summarize(
        &fake.deps,
        SideChatSummarizeRequest {
            session_id: sid,
            items: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(json!(answer), json!({ "items": [] }));
    assert!(fake.calls_to(TURN).is_empty());
}

// Prevents: a lock that names no model after a send that named none (the
// agent stays on the one it had).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_whose_last_send_named_no_model_locks_the_one_it_spoke_with() {
    let fake = conversation(true).await;
    let before = running();
    let unnamed = ExtTurnRecord {
        model: None,
        provider: None,
        ..before.clone()
    };
    assert!(
        ext_turn::swap_record(&fake.deps, Some(&before), Some(&unnamed))
            .await
            .unwrap()
    );
    let spoke = assistant("x");
    let opened = ask(&fake, None).await.unwrap();
    let lock = load_lock(&fake.deps, &opened.session_id)
        .await
        .unwrap()
        .unwrap();
    assert!(!lock.model.is_empty());
    assert_eq!(json!(lock.model), spoke["model"]);
}
