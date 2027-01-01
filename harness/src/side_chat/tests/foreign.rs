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
            let last: ExtTurnRecord = serde_json::from_value(last).unwrap();
            data.state.insert(
                (ext_turn::SCOPE.into(), MAIN.into()),
                serde_json::to_value(last).unwrap(),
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
            "acp-codex::harness::steer",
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
    assert!(turn.get("instructions").is_none(), "{turn}");
    assert!(turn.get("side_chat").is_none(), "{turn}");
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

// Prevents: a side chat whose agent does without a question what its conversation has
// to ask the person about.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_asks_the_person_as_its_conversation_does() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    let limits = json!({ "allow": ["home::*"], "ask": ["*"] });
    {
        let mut data = fake.data.lock().unwrap();
        for capability in ["limits", "instructions"] {
            data.codex["capabilities"][capability] = json!(true);
        }
        let key = (crate::functions::ext_turn::SCOPE.into(), MAIN.into());
        let last = data.state.get_mut(&key).unwrap();
        last["limits"] = limits.clone();
        last["instructions"] = json!("You run the person's Home.");
        last["parent_session_id"] = json!("s_parent");
    }
    let sid = fake.try_open().await.unwrap().session_id;
    // As the client of the conversation sends it, with its policy, and without.
    let with = json!({ "message": "Why?", "options": { "functions": limits } });
    for (at, send) in [with, json!({ "message": "And?" })].into_iter().enumerate() {
        fake.send(&sid, send).await.unwrap();
        let turn = fake.calls_to("acp-codex::harness::turn").pop().unwrap();
        assert_eq!(turn["limited"], true, "{turn}");
        assert_eq!(
            turn["instructions"],
            format!("You run the person's Home.\n\n{}", place::PLACE_NOTICE)
        );
        assert_eq!(
            fake.state(ext_turn::SCOPE, &sid)["instructions"],
            "You run the person's Home."
        );
        assert!(turn.get("parent_session_id").is_none(), "{turn}");
        let turn_id = turn["turn_id"].as_str().unwrap();
        fake.codex_replies(&sid, turn_id, &format!("Reply {at}"))
            .await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_side_chat_is_told_and_keep_reaches_the_next_turn() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    fake.data.lock().unwrap().codex["capabilities"]["instructions"] = json!(true);
    let sid = fake.try_open().await.unwrap().session_id;
    let turn = || fake.calls_to("acp-codex::harness::turn").pop().unwrap();
    let ask = json!({ "message": "Why?" });
    let first = fake.send(&sid, ask.clone()).await.unwrap();
    assert_eq!(turn()["side_chat"], true);
    assert_eq!(turn()["instructions"], place::PLACE_NOTICE);
    assert!(
        fake.state(ext_turn::SCOPE, &sid)
            .get("instructions")
            .is_none()
    );

    // The message waits in the side chat, but runs in the kept conversation.
    assert_eq!(
        fake.send(&sid, ask.clone()).await.unwrap().queued,
        Some(true)
    );
    let req = SideChatRequest {
        session_id: sid.clone(),
    };
    keep(&fake.deps, req).await.unwrap();
    fake.codex_replies(&sid, &first.turn_id, "Five attempts.")
        .await;
    assert_eq!(turn()["side_chat"], false);
    assert_eq!(turn()["instructions"], place::KEPT_NOTICE);
    assert!(
        fake.state(ext_turn::SCOPE, &sid)
            .get("instructions")
            .is_none()
    );
    fake.codex_replies(&sid, turn()["turn_id"].as_str().unwrap(), "Backoff.")
        .await;

    for id in [sid.as_str(), MAIN] {
        fake.send(id, ask.clone()).await.unwrap();
        assert!(turn().get("instructions").is_none());
        assert!(turn().get("side_chat").is_none());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn neither_a_steer_nor_a_slash_command_takes_the_kept_notice() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    for capability in ["instructions", "steer"] {
        fake.data.lock().unwrap().codex["capabilities"][capability] = json!(true);
    }
    let sid = fake.try_open().await.unwrap().session_id;
    let first = fake.send(&sid, json!({ "message": "Why?" })).await.unwrap();
    let req = SideChatRequest {
        session_id: sid.clone(),
    };
    keep(&fake.deps, req).await.unwrap();
    let command = fake
        .send(&sid, json!({ "message": "/review" }))
        .await
        .unwrap();
    assert_eq!(command.queued, Some(true));
    fake.codex_replies(&sid, &first.turn_id, "Backoff.").await;
    let turn = || fake.calls_to("acp-codex::harness::turn").pop().unwrap();
    assert!(turn().get("instructions").is_none());
    fake.codex_replies(&sid, turn()["turn_id"].as_str().unwrap(), "Done.")
        .await;
    fake.send(&sid, json!({ "message": "And?" })).await.unwrap();
    assert_eq!(turn()["instructions"], place::KEPT_NOTICE);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_keeps_the_full_client_prompt_without_the_side_chats_notice() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    fake.data.lock().unwrap().codex["capabilities"]["instructions"] = json!(true);
    let client = "x".repeat(32 * 1024);
    let ask = json!({ "message": "Why?", "options": { "system_prompt": client } });
    let sent = fake.send(MAIN, ask).await.unwrap();
    fake.codex_replies(MAIN, &sent.turn_id, "Backoff.").await;
    let sid = fake.try_open().await.unwrap().session_id;
    let sent = fake
        .send(&sid, json!({ "message": "How long?" }))
        .await
        .unwrap();
    let turn = || fake.calls_to("acp-codex::harness::turn").pop().unwrap();
    assert_eq!(
        turn()["instructions"],
        format!("{client}\n\n{}", place::PLACE_NOTICE)
    );
    let entry = fake.codex_replies(&sid, &sent.turn_id, "A minute.").await;
    let last = ext_turn::get_record(&fake.deps, &sid)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(last.instructions.as_deref(), Some(client.as_str()));

    let session = fake.deps.session().await;
    let from = json!({ "session_id": sid, "entry_id": entry });
    let fork = session.call_raw("session::fork", from).await.unwrap();
    let copy = fork["session_id"].as_str().unwrap();
    ext_turn::seed_copy(&fake.deps, &last, copy).await.unwrap();
    fake.send(copy, json!({ "message": "And?" })).await.unwrap();
    assert_eq!(turn()["instructions"], client);
    assert!(turn().get("side_chat").is_none());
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

// Prevents: a side chat on the agent's default model after a message that
// named none (the CLI, the mobile app).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_runs_on_the_chats_model_when_its_last_message_named_none() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    {
        let mut data = fake.data.lock().unwrap();
        let key = (crate::functions::ext_turn::SCOPE.into(), MAIN.into());
        let last = data.state.get_mut(&key).unwrap().as_object_mut().unwrap();
        for named in ["model", "provider", "thinking_level"] {
            last.remove(named).unwrap();
        }
        let metadata = &mut data.sessions.get_mut(MAIN).unwrap()["metadata"];
        metadata["model"] = json!("openai::gpt-5.5");
        metadata["thinking_level"] = json!("low");
    }
    let sid = fake.try_open().await.unwrap().session_id;
    let lock = load_lock(&fake.deps, &sid).await.unwrap().unwrap();
    assert_eq!(
        (lock.model.as_str(), lock.provider.as_deref()),
        ("gpt-5.5", Some("openai"))
    );
    assert_eq!(json!(lock.thinking_level), json!("low"));

    // The effort of another model, picked since and not sent yet, stays out.
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    {
        let mut data = fake.data.lock().unwrap();
        let key = (crate::functions::ext_turn::SCOPE.into(), MAIN.into());
        let last = data.state.get_mut(&key).unwrap().as_object_mut().unwrap();
        last.remove("thinking_level").unwrap();
        let metadata = &mut data.sessions.get_mut(MAIN).unwrap()["metadata"];
        metadata["model"] = json!("openai::gpt-5.4");
        metadata["thinking_level"] = json!("xhigh");
    }
    let sid = fake.try_open().await.unwrap().session_id;
    let lock = load_lock(&fake.deps, &sid).await.unwrap().unwrap();
    assert_eq!(
        (lock.model.as_str(), lock.thinking_level),
        ("gpt-5.5", None)
    );
}

// Prevents: a message sent into the copy before it is ready running without
// what its conversation runs on, or bringing back a copy that could not be made.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_into_a_new_side_chat_waits_and_runs_as_its_conversation_does() {
    for ready in [true, false] {
        let fake = Fake::with_codex(TurnStatus::Completed).await;
        if !ready {
            fake.data.lock().unwrap().codex_fork = json!({ "status": "unknown" });
        }
        let held = fake.deps.locks.guard("s_fork1").await;
        let opening = fake.try_open();
        let sending = fake.send("s_fork1", json!({ "message": "Why?" }));
        tokio::pin!(opening, sending);
        // The side chat is there and not ready; then the message comes.
        let soon = std::time::Duration::from_millis(300);
        while fake.calls_to("session::fork").is_empty() {
            let early = tokio::time::timeout(soon, &mut opening).await;
            assert!(early.is_err(), "it was made ready beside a send");
        }
        let early = tokio::time::timeout(soon, &mut opening).await;
        assert!(early.is_err(), "it was made ready beside a send");
        let early = tokio::time::timeout(soon, &mut sending).await;
        assert!(early.is_err(), "it did not wait");
        drop(held);
        let (opened, sent) = tokio::join!(opening, sending);
        let turns = fake.calls_to("acp-codex::harness::turn");
        if ready {
            assert_eq!(opened.unwrap().session_id, "s_fork1");
            sent.unwrap();
            assert_eq!(
                [&turns[0]["model"], &turns[0]["thinking_level"]],
                ["gpt-5.5", "high"]
            );
            assert_eq!(fake.session("s_fork1")["title"], "Why?");
        } else {
            opened.unwrap_err();
            assert_eq!(code(&sent.unwrap_err()).as_deref(), Some("not_found"));
            assert!(turns.is_empty() && fake.calls_to("session::ensure").is_empty());
        }
    }
}

// Prevents: a summary that had to wait in the queue listed as any other reply.
#[test]
fn a_queued_summary_stays_one() {
    let opts = crate::functions::ext_turn::TurnOpts {
        summary: true,
        ..Default::default()
    };
    let stored = serde_json::to_value(&opts).unwrap();
    assert_eq!(stored, json!({ "summary": true }));
    let read: crate::functions::ext_turn::TurnOpts = serde_json::from_value(stored).unwrap();
    assert!(read.summary);
}

// Prevents: a summary asked for in the moment another message starts a turn, taken
// into that turn: its reply is then no summary.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_is_never_taken_into_a_running_turn() {
    let steer = "acp-codex::harness::steer";
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    fake.data.lock().unwrap().codex["capabilities"]["steer"] = json!(true);
    let sid = fake.try_open().await.unwrap().session_id;
    let send = |message: &str| fake.send(&sid, json!({ "message": message }));
    send("And then?").await.unwrap();
    assert_eq!(send("In one line.").await.unwrap().merged, Some(true));
    assert_eq!(fake.calls_to(steer).len(), 1);

    let metadata = json!({ SUMMARY_TURN_KEY: true });
    let summary = json!({ "message": "Sum up.", "options": { "metadata": metadata } });
    let asked = fake.send(&sid, summary).await.unwrap();
    assert_eq!((asked.queued, asked.merged), (Some(true), None));
    assert_eq!(fake.calls_to(steer).len(), 1);
    let waits = crate::state::list_queued(&fake.deps.iii, &sid, 1_000).await;
    assert!(waits.unwrap()[0].turn_opts.as_ref().unwrap().summary);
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
    {
        let mut data = fake.data.lock().unwrap();
        data.codex["capabilities"]["side_chats"] = json!(true);
        data.codex["capabilities"]["instructions"] = json!(true);
        data.models = vec!["openai/gpt-6-luna".into()];
    }
    let opened = fake.try_open().await.unwrap();
    let ask = json!({ "message": "Why?", "options": { "consult": { "agreed": "openai" } } });
    fake.send(&opened.session_id, ask).await.unwrap();
    let turn = fake.turn(&opened.session_id).await.unwrap();
    assert_eq!(
        turn.options.system_prompt.unwrap(),
        consult::system_prompt("Codex")
    );
    assert!(fake.calls_to("acp-codex::harness::turn").is_empty());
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
    let told = fake.calls_to("acp-codex::harness::turn");
    assert!(told[0].get("summary").is_none(), "{told:?}");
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
