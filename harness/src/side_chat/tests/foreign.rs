//! Side chats of a conversation another harness runs: `acp-codex`, whose
//! agent is told the messages up to the fork as text by its worker.

use super::*;
use crate::functions::ext_turn::{TurnReportRequest, report};

/// The turn of `acp-codex` that wrote `e_u2`'s reply.
const TURN: &str = "t_codex";

impl Fake {
    /// The conversation, run by Codex: its last turn is Codex's, and iii's
    /// own loop has none.
    async fn with_codex(status: TurnStatus) -> Self {
        let fake = Self::with_conversation().await;
        let last = json!({
            "session_id": MAIN, "turn_id": TURN, "harness": "acp-codex",
            "namespace": "acp-codex", "name": "Codex", "worker": "acp-client",
            "status": status, "started_at": 1, "model": "gpt-5.5", "provider": "openai",
            "thinking_level": "high", "cwd": "/w/web",
        });
        {
            let mut data = fake.data.lock().unwrap();
            data.state.clear();
            data.state.insert(
                (crate::functions::ext_turn::SCOPE.into(), MAIN.into()),
                last,
            );
            data.sessions.get_mut(MAIN).unwrap()["harness"] = json!("acp-codex");
            data.entries.get_mut(MAIN).unwrap()[4]["entry_id"] = json!(format!("e_{TURN}_0"));
            data.codex = json!({ "id": "acp-codex", "name": "Codex", "worker": "acp-client",
                "state": "ready", "capabilities": { "effort": true, "model": true, "fork": true } });
            data.codex_fork = json!({ "status": "forked" });
        }
        let ids = [
            "acp-codex::harness::describe",
            "acp-codex::harness::fork",
            "acp-codex::harness::turn",
        ];
        let ids = Some(ids.map(String::from).into());
        crate::discovery::apply_with_internal(&fake.deps.functions, vec![], ids).await;
        fake
    }

    async fn try_open(&self) -> Result<SideChatOpenResponse, HarnessError> {
        let request = json!({ "session_id": MAIN });
        open(&self.deps, serde_json::from_value(request).unwrap()).await
    }

    /// The agent writes `reply` in the running turn, and the turn ends.
    async fn codex_replies(&self, session_id: &str, turn_id: &str, reply: &str) -> String {
        let entry_id = format!("e_{turn_id}_0");
        self.data
            .lock()
            .unwrap()
            .entries
            .get_mut(session_id)
            .unwrap()
            .push(json!({ "entry_id": entry_id, "message": assistant(reply) }));
        let end = json!({ "session_id": session_id, "turn_id": turn_id, "kind": "completed" });
        let end: TurnReportRequest = serde_json::from_value(end).unwrap();
        assert!(report(&self.deps, end).await.unwrap().ok);
        entry_id
    }
}

// Prevents: "Side chat" refused in a Codex chat that has replies, because
// only a turn of iii's own loop counted as one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_opens_in_another_harness_and_runs_as_its_conversation_does() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    let opened = fake.try_open().await.unwrap();
    let sid = opened.session_id.clone();

    let reply = format!("e_{TURN}_0");
    assert_eq!(fake.calls_to("session::fork")[0]["entry_id"], json!(reply));
    assert_eq!(
        fake.calls_to("acp-codex::harness::fork"),
        [json!({ "session_id": sid, "from_session_id": MAIN })]
    );
    let metadata = &opened.meta["metadata"];
    assert_eq!(metadata[SIDE_CHAT_OF], MAIN);
    assert_eq!(
        metadata[SIDE_CHAT_LOCK],
        json!({ "model": "gpt-5.5", "provider": "openai", "thinking_level": "high" })
    );
    assert_eq!(
        metadata[SIDE_CHAT_FORK_POINT],
        json!({ "entry_id": reply, "message_count": 4 })
    );
    assert!(
        fake.turn(&sid).await.is_none(),
        "iii's loop runs none of it"
    );

    // The send names nothing, as the ADE's does.
    fake.send(&sid, json!({ "message": "Why 5   attempts?" }))
        .await
        .unwrap();
    let turn = &fake.calls_to("acp-codex::harness::turn")[0];
    assert_eq!(turn["session_id"], json!(sid));
    assert_eq!(
        [
            &turn["model"],
            &turn["provider"],
            &turn["thinking_level"],
            &turn["cwd"]
        ],
        ["gpt-5.5", "openai", "high", "/w/web"]
    );
    assert!(turn.get("summary").is_none(), "{turn}");
    assert_eq!(fake.session(&sid)["title"], "Why 5 attempts?");

    let other = fake
        .send(&sid, json!({ "message": "again", "model": "gpt-5.4" }))
        .await
        .unwrap_err();
    assert_eq!(code(&other).as_deref(), Some("side_chat_locked"));
    // Nothing was written into the conversation.
    for write in ["session::append", "session::patch-meta"] {
        let calls = fake.calls_to(write);
        assert!(calls.iter().all(|p| p["session_id"] != MAIN), "{write}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_opened_while_another_harness_answers_leaves_that_answer_out() {
    let fake = Fake::with_codex(TurnStatus::Running).await;
    fake.try_open().await.unwrap();
    assert_eq!(fake.calls_to("session::fork")[0]["entry_id"], "e_u2");

    // Nor a message sent into the running turn, which comes after half of it.
    let fake = Fake::with_codex(TurnStatus::Running).await;
    {
        let mut data = fake.data.lock().unwrap();
        let key = (
            crate::functions::ext_turn::SCOPE.to_string(),
            MAIN.to_string(),
        );
        data.state.get_mut(&key).unwrap()["user_entry_id"] = json!("e_u2");
        let steered = json!({ "entry_id": "e_u3", "message": user("Shorter, please") });
        data.entries.get_mut(MAIN).unwrap().push(steered);
    }
    fake.try_open().await.unwrap();
    assert_eq!(fake.calls_to("session::fork")[0]["entry_id"], "e_u2");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_continued_from_elsewhere_has_side_chats_before_its_first_turn() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    {
        let mut data = fake.data.lock().unwrap();
        data.state.clear();
        let metadata = &mut data.sessions.get_mut(MAIN).unwrap()["metadata"];
        metadata["model"] = json!("openai::gpt-5.5");
    }
    let sid = fake.try_open().await.unwrap().session_id;
    let lock = load_lock(&fake.deps, &sid).await.unwrap().unwrap();
    assert_eq!(
        (lock.model.as_str(), lock.provider.as_deref(), lock.root()),
        ("gpt-5.5", Some("openai"), Some("/w/web"))
    );
}

// Prevents: a dead side chat left open where the harness can't run a copy,
// or one that runs without the options picked in its conversation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_side_chat_stays_when_its_harness_can_not_copy_the_chat() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    fake.data.lock().unwrap().codex_fork = json!({ "status": "unknown" });
    let error = fake.try_open().await.unwrap_err();
    assert!(
        error.to_string().contains("Codex could not copy the chat"),
        "{error}"
    );
    let sessions: Vec<String> = {
        let data = fake.data.lock().unwrap();
        data.sessions.keys().cloned().collect()
    };
    assert_eq!(sessions, [MAIN], "the copy is gone");

    let fake = Fake::with_codex(TurnStatus::Completed).await;
    fake.data.lock().unwrap().codex["capabilities"]["fork"] = json!(false);
    let error = fake.try_open().await.unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_unsupported"));
    assert!(fake.calls_to("session::fork").is_empty());

    // The transcript of a sub-agent of Codex: a copy could not be written in.
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    {
        let mut data = fake.data.lock().unwrap();
        data.sessions.get_mut(MAIN).unwrap()["metadata"]["read_only"] = json!(true);
    }
    let error = fake.try_open().await.unwrap_err();
    assert!(error.to_string().contains("read-only"), "{error}");
    assert!(fake.calls_to("session::fork").is_empty());
}

// Prevents: a copy where the harness says what its conversations may do, so
// that a side chat can consult them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_declares_both_gets_the_side_chat_that_consults() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    fake.data.lock().unwrap().codex["capabilities"]["side_chats"] = json!(true);
    let opened = fake.try_open().await.unwrap();
    assert!(!opened.meta["metadata"][consult::SIDE_CHAT_CONSULTS].is_null());
    assert_eq!(fake.calls_to("session::create").len(), 1);
    for copy in ["session::fork", "acp-codex::harness::fork"] {
        assert!(fake.calls_to(copy).is_empty(), "{copy}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_another_harness_wrote_joins_the_summaries() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    let sid = fake.try_open().await.unwrap().session_id;
    let ask = |items: bool| SideChatSummarizeRequest {
        session_id: sid.clone(),
        items,
    };
    let items = summarize(&fake.deps, ask(true)).await.unwrap_err();
    assert_eq!(code(&items).as_deref(), Some("unsupported_by_harness"));

    let asked = summarize(&fake.deps, ask(false)).await.unwrap();
    let busy = summarize(&fake.deps, ask(false)).await.unwrap_err();
    assert_eq!(code(&busy).as_deref(), Some("side_chat_busy"));
    assert_eq!(fake.session(&sid)["title"], TITLE, "it names nothing");
    let turn_id = asked.turn_id.unwrap();
    let summary = fake.codex_replies(&sid, &turn_id, "Five attempts.").await;
    assert_eq!(
        fake.session(&sid)["metadata"][SIDE_CHAT_SUMMARIES],
        json!([summary])
    );

    // Any other turn is left alone.
    let sent = fake.send(&sid, json!({ "message": "And then?" })).await;
    let turn_id = sent.unwrap().turn_id;
    fake.codex_replies(&sid, &turn_id, "A dead letter.").await;
    assert_eq!(
        fake.session(&sid)["metadata"][SIDE_CHAT_SUMMARIES],
        json!([summary])
    );
}
