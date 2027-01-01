//! `harness::fork`, over the same fake engine: a chat copied into a chat of
//! its own.

use super::*;
use crate::fork::{ForkResponse, handle};
use crate::functions::delete_session_tree;

type Sending = tokio::task::JoinHandle<Result<String, HarnessError>>;
type Seen = Arc<Mutex<Option<(bool, Sending)>>>;

impl Fake {
    async fn fork(&self, request: Value) -> Result<ForkResponse, HarnessError> {
        handle(&self.deps, serde_json::from_value(request).unwrap()).await
    }

    fn sessions(&self) -> usize {
        self.data.lock().unwrap().sessions.len()
    }

    fn set_metadata(&self, key: &str, value: Value) {
        let mut data = self.data.lock().unwrap();
        data.sessions.get_mut(MAIN).unwrap()["metadata"][key] = value;
    }

    /// Send `message` into the next copy the moment `session::fork` makes it.
    /// Tells whether the copy was held by then, and what came of the send.
    fn send_when_seen(self: &Arc<Self>, message: &'static str) -> Seen {
        let (seen, fake) = (Seen::default(), self.clone());
        let (notes, runtime) = (seen.clone(), tokio::runtime::Handle::current());
        self.data.lock().unwrap().on_fork = Some(Box::new(move |id: &str| {
            let (fake, id) = (fake.clone(), id.to_string());
            let held = is_unready(&fake.deps, &id);
            let sending = runtime.spawn(async move {
                let sent = fake.send(&id, json!({ "message": message })).await;
                sent.map(|_| id)
            });
            *notes.lock().unwrap() = Some((held, sending));
        }));
        seen
    }

    fn cut_at(&self) -> Value {
        self.calls_to("session::fork").last().unwrap()["entry_id"].clone()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_is_a_chat_of_its_own_that_goes_on_where_the_original_was() {
    let fake = Fake::with_conversation().await;
    // The original is a sub-agent, and was a side chat once.
    for key in SPAWN_LINK_KEYS {
        fake.set_metadata(key, json!("x"));
    }
    fake.set_metadata(SIDE_CHAT_QUOTES, json!([]));
    for key in [
        "context_autofix",
        "kanban_ticket",
        "agent_title",
        "subagent_display",
    ] {
        fake.set_metadata(key, json!("x"));
    }
    fake.set_metadata("linked", json!(["acme/shop#7"]));
    let mut below = main_record();
    below.depth = 2;
    fake.put_turn(&below).await;
    let before = fake.session(MAIN);

    let forked = fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    let copy = fake.session(&forked.session_id);
    assert_eq!(forked.meta, copy);
    assert_eq!(copy["forked_from"], MAIN);
    assert_eq!(copy["title"], "Webhook retries (fork)");
    assert_eq!(copy["description"], "");
    assert_eq!(
        copy["metadata"],
        json!({ "project_id": "prj_1", "fs_scope": { "root": "/w/web" },
                "linked": ["acme/shop#7"] }),
        "the project, the folder and the links, and nothing of whose it was"
    );
    assert_eq!(fake.cut_at(), "e_a2");
    assert_eq!(fake.session(MAIN), before, "the original stays as it was");
    assert!(
        fake.calls_to("session::append").is_empty(),
        "nothing is sent"
    );

    // Its first message runs as the original's next one would have.
    let sid = &forked.session_id;
    fake.send(sid, json!({ "message": "And with Postgres?" }))
        .await
        .unwrap();
    let (turn, original) = (fake.turn(sid).await.unwrap(), main_record().options);
    assert_eq!(turn.options.system_prompt, original.system_prompt);
    assert_eq!(turn.options.model, original.model);
    assert_eq!(turn.options.thinking_level, original.thinking_level);
    assert!(turn.parent.is_none());
    assert_eq!(turn.depth, 0, "no level below a parent");
    assert!(load_lock(&fake.deps, sid).await.unwrap().is_none());
    // And may pick another model, which a side chat may not.
    let other = json!({ "message": "again", "model": "claude-opus-5-6", "provider": "anthropic" });
    let other = fake.send(sid, other).await.err();
    assert_ne!(
        other.as_ref().and_then(code).as_deref(),
        Some("side_chat_locked")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_ends_with_a_finished_reply() {
    let fake = Fake::with_conversation().await;
    let at = |entry: &str| json!({ "session_id": MAIN, "entry_id": entry });
    fake.fork(at("e_a1")).await.unwrap();
    assert_eq!(fake.cut_at(), "e_a1");

    // A turn runs: its question, half its reply, a message sent into it.
    let mut running = main_record();
    running.status = TurnStatus::Running;
    running.turn_id = "t_run".into();
    fake.put_turn(&running).await;
    {
        let mut data = fake.data.lock().unwrap();
        let entries = data.entries.get_mut(MAIN).unwrap();
        for (id, message) in [
            ("e_u3", user("And the jitter?")),
            ("e_t_run_0_assistant", assistant("Let me look.")),
            ("e_u4", user("Shorter, please")),
        ] {
            entries.push(json!({ "entry_id": id, "message": message }));
        }
    }
    fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    assert_eq!(fake.cut_at(), "e_a2");
    let half = fake.fork(at("e_t_run_0_assistant")).await.unwrap_err();
    assert_eq!(code(&half).as_deref(), Some("still_answering"));
    for message in ["e_u2", "e_u4"] {
        let message = fake.fork(at(message)).await.unwrap_err();
        assert_eq!(code(&message).as_deref(), Some("cannot_fork"));
    }

    // The turn was stopped after a call: what the call answered comes along.
    running.status = TurnStatus::Cancelled;
    fake.put_turn(&running).await;
    {
        let mut data = fake.data.lock().unwrap();
        let entries = data.entries.get_mut(MAIN).unwrap();
        entries.pop();
        let result = json!({ "role": "function_result" });
        entries.push(json!({ "entry_id": "e_t_run_call_1", "message": result }));
        entries.push(json!({ "entry_id": "e_u5", "message": user("Never mind") }));
    }
    fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    assert_eq!(fake.cut_at(), "e_t_run_call_1");
}

// Prevents: a copy that ends with a card that shows another chat's message, which its
// agent never hears of.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_does_not_end_with_what_only_the_person_sees() {
    let fake = Fake::with_conversation().await;
    {
        let mut data = fake.data.lock().unwrap();
        let entries = data.entries.get_mut(MAIN).unwrap();
        for (id, message) in [
            ("e_am_1_card", assistant("a card")),
            ("e_am_1_waits", json!({ "role": "function_result" })),
        ] {
            entries.push(json!({ "entry_id": id, "message": message,
                                 "origin": { "person_only": true } }));
        }
    }
    fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    assert_eq!(fake.cut_at(), "e_a2");
    let card = json!({ "session_id": MAIN, "entry_id": "e_am_1_card" });
    let card = fake.fork(card).await.unwrap_err();
    assert_eq!(code(&card).as_deref(), Some("cannot_fork"));
    // Nor with a result of theirs that comes right after the reply.
    fake.data
        .lock()
        .unwrap()
        .entries
        .get_mut(MAIN)
        .unwrap()
        .retain(|e| e["entry_id"] != "e_am_1_card");
    fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    assert_eq!(fake.cut_at(), "e_a2");
}

// Prevents: calls without their answers in the copy, where a reply made more of them
// than one page holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_ends_with_the_last_of_many_results() {
    let fake = Fake::with_conversation().await;
    {
        let mut data = fake.data.lock().unwrap();
        let entries = data.entries.get_mut(MAIN).unwrap();
        for at in 1..=45 {
            entries.push(json!({ "entry_id": format!("e_r{at}"),
                                 "message": { "role": "function_result" } }));
        }
    }
    fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    assert_eq!(fake.cut_at(), "e_r45");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_has_the_stricter_of_the_originals_mode_and_the_default() {
    for (original, default, copy) in [
        ("manual", "full", "manual"),
        ("auto", "full", "auto"),
        ("full", "manual", "manual"),
        ("full", "auto", "auto"),
        ("full", "full", "full"),
        // One the harness doesn't know.
        ("something", "full", "manual"),
    ] {
        let fake = Fake::with_conversation().await;
        let modes = [(MAIN, original), ("default", default)];
        let modes = modes.map(|(chat, mode)| (chat.to_string(), mode.to_string()));
        fake.data.lock().unwrap().modes = Some(modes.into());
        let made = fake.fork(json!({ "session_id": MAIN })).await.unwrap();
        let now = fake.data.lock().unwrap().modes.clone().unwrap();
        let of_copy = now.get(&made.session_id).unwrap_or(&now["default"]);
        assert_eq!(of_copy, copy, "{original}, by default {default}");
        assert_eq!(now[MAIN], original, "the original keeps its own");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_asks_about_everything_when_no_mode_can_be_read() {
    let fake = Fake::with_conversation().await;
    {
        let mut data = fake.data.lock().unwrap();
        data.modes = Some([("default".to_string(), "full".to_string())].into());
        data.broken = vec!["approval::get-settings".into()];
    }
    let made = fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    let now = fake.data.lock().unwrap().modes.clone().unwrap();
    assert_eq!(now[&made.session_id], "manual");

    // And there is none when it can't be set either.
    fake.data
        .lock()
        .unwrap()
        .broken
        .push("approval::set-mode".into());
    let before = fake.sessions();
    fake.fork(json!({ "session_id": MAIN })).await.unwrap_err();
    assert_eq!(fake.sessions(), before);
}

// Prevents: one question in two chats, and an answer given in the copy that
// goes to the original.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_that_waits_stays_in_its_chat() {
    let fake = Fake::with_conversation().await;
    let store = |state: &str| {
        let card = json!({ "session_id": MAIN, "question_id": "q1", "turn_id": "t_ask",
            "questions": [{ "header": "Database", "question": "Which?", "options": [] }],
            "about": {}, "asked_at": 0, "on_expiry": "block", "state": state });
        let key = (crate::ask_store::SCOPE.to_string(), format!("{MAIN}/q1"));
        fake.data.lock().unwrap().state.insert(key, card);
    };
    {
        let mut data = fake.data.lock().unwrap();
        let entries = data.entries.get_mut(MAIN).unwrap();
        entries.push(json!({ "entry_id": "e_u3", "message": user("Plan it") }));
        let ask = assistant("Which database?");
        entries.push(json!({ "entry_id": "e_t_ask_0_assistant", "message": ask }));
        let shown = json!({ "role": "function_result" });
        entries.push(json!({ "entry_id": "e_t_ask_call_1", "message": shown }));
        entries.push(json!({ "entry_id": "e_u4", "message": user("First the tests") }));
        entries.push(json!({ "entry_id": "e_a4", "message": assistant("Done.") }));
    }
    let main = json!({ "session_id": MAIN });
    for state in ["open", "expired", "answering"] {
        store(state);
        // Also when the chat went on since: the card would come along.
        fake.fork(main.clone()).await.unwrap();
        assert_eq!(fake.cut_at(), "e_a2", "{state}");
        for entry in ["e_t_ask_0_assistant", "e_a4"] {
            let after = json!({ "session_id": MAIN, "entry_id": entry });
            let after = fake.fork(after).await.unwrap_err();
            assert_eq!(code(&after).as_deref(), Some("question_waits"));
        }
    }
    // However much was said since: the card is several pages up.
    {
        let mut data = fake.data.lock().unwrap();
        let entries = data.entries.get_mut(MAIN).unwrap();
        for n in 0..120 {
            entries.push(json!({ "entry_id": format!("e_b{n}"), "message": assistant("More.") }));
        }
    }
    fake.fork(main.clone()).await.unwrap();
    assert_eq!(fake.cut_at(), "e_a2");
    // A card of a turn that isn't in the chat any more holds nothing back.
    let gone = |entry: &Value| !entry["entry_id"].as_str().unwrap().starts_with("e_t_ask");
    fake.data
        .lock()
        .unwrap()
        .entries
        .get_mut(MAIN)
        .unwrap()
        .retain(gone);
    fake.fork(main.clone()).await.unwrap();
    assert_eq!(fake.cut_at(), "e_b119");
    store("answered");
    let early = json!({ "session_id": MAIN, "entry_id": "e_a4" });
    fake.fork(early).await.unwrap();
    assert_eq!(fake.cut_at(), "e_a4");
}

// Prevents: a copy that ends with the first words of a turn that began and
// ended while the reply was looked for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_ran_meanwhile_comes_along_whole() {
    let fake = Fake::with_conversation().await;
    let before = fake.data.lock().unwrap().state.clone();
    let mut ran = main_record();
    ran.turn_id = "t_new".into();
    fake.put_turn(&ran).await;
    {
        let mut data = fake.data.lock().unwrap();
        let after = std::mem::replace(&mut data.state, before);
        let half = json!({ "entry_id": "e_t_new_0_assistant", "message": assistant("Let me") });
        data.entries.get_mut(MAIN).unwrap().push(half);
        data.after_tail = Some(Box::new(move |data| {
            data.state = after;
            let done = json!({ "entry_id": "e_t_new_1_assistant", "message": assistant("Done.") });
            data.entries.get_mut(MAIN).unwrap().push(done);
        }));
    }
    fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    assert_eq!(fake.cut_at(), "e_t_new_1_assistant");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_forks_into_an_ordinary_chat() {
    let fake = Fake::with_conversation().await;
    let side = fake.open().await.session_id;
    let forked = fake.fork(json!({ "session_id": side })).await.unwrap();
    let metadata = &forked.meta["metadata"];
    for key in [
        SIDE_CHAT_OF,
        SIDE_CHAT_FROM,
        SIDE_CHAT_LOCK,
        SIDE_CHAT_FORK_POINT,
    ] {
        assert!(metadata.get(key).is_none(), "{key}");
    }
    assert_eq!(forked.meta["forked_from"], json!(side));
}

// Prevents: a chat that does what another conversation may do, with nothing
// left to judge it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_that_consults_its_conversation_is_not_forked() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    fake.data.lock().unwrap().codex["capabilities"]["side_chats"] = json!(true);
    let side = fake.open().await.session_id;
    let fork = json!({ "session_id": side });
    let error = fake.fork(fork.clone()).await.unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("cannot_fork"));
    // Nor when only its record still says what it is.
    {
        let mut data = fake.data.lock().unwrap();
        let metadata = &mut data.sessions.get_mut(&side).unwrap()["metadata"];
        let mark = metadata.as_object_mut().unwrap();
        mark.remove(consult::SIDE_CHAT_CONSULTS).unwrap();
    }
    let error = fake.fork(fork).await.unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("cannot_fork"));
    assert!(fake.calls_to("session::fork").is_empty());
    // Its conversation can be.
    fake.fork(json!({ "session_id": MAIN })).await.unwrap();
}

// Prevents: a copy that is there before its words are, so that what is typed
// into it meanwhile and the words replace each other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_copy_is_created_with_its_words() {
    let fake = Fake::with_conversation().await;
    let request = json!({ "session_id": MAIN, "draft": "With Postgres" });
    let forked = fake.fork(request).await.unwrap();
    assert_eq!(forked.meta["draft"], "With Postgres");
    fake.fork(json!({ "session_id": MAIN, "draft": " " }))
        .await
        .unwrap();
    let drafts: Vec<Value> = fake
        .calls_to("session::fork")
        .iter()
        .map(|call| call["draft"].clone())
        .collect();
    assert_eq!(drafts, [json!("With Postgres"), Value::Null]);
    assert!(fake.calls_to("session::set-draft").is_empty());
}

// Prevents: a copy without the words that were meant for it, or one that takes a
// message before it is ready, as nobody knew its id.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_session_manager_makes_no_copy() {
    let fake = Fake::with_conversation().await;
    fake.data.lock().unwrap().old_store = true;
    for draft in [Value::Null, json!("With Postgres")] {
        let request = json!({ "session_id": MAIN, "draft": draft });
        let error = fake.fork(request).await.unwrap_err();
        assert_eq!(code(&error).as_deref(), Some("cannot_fork"));
    }
    assert!(fake.calls_to("session::fork").is_empty());
    // Asked about the one the call would reach, not another namespace's.
    let own = crate::clients::engine::own_namespace();
    assert_eq!(
        fake.calls_to("engine::functions::info")[0]["namespace"],
        json!(own)
    );
    // Side chats go on as they did.
    fake.open().await;
    assert_eq!(fake.sessions(), 2);

    // An engine that doesn't answer is no session-manager that is too old.
    let fake = Fake::with_conversation().await;
    fake.data.lock().unwrap().broken = vec!["engine::functions::info".into()];
    let error = fake.fork(json!({ "session_id": MAIN })).await.unwrap_err();
    assert_eq!(code(&error), None, "{error}");
    assert!(fake.calls_to("session::fork").is_empty());
}

// Prevents: a message sent into the copy before it is ready, whose turn the
// copied one would replace.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_into_the_copy_waits_until_it_is_ready() {
    let fake = Fake::with_conversation().await;
    let sending = fake.deps.locks.guard("s_fork1").await;
    let fork = fake.fork(json!({ "session_id": MAIN }));
    tokio::pin!(fork);
    let early = tokio::time::timeout(std::time::Duration::from_millis(300), &mut fork).await;
    assert!(early.is_err(), "it went on beside a send");
    drop(sending);
    assert_eq!(fork.await.unwrap().session_id, "s_fork1");
}

// Prevents: a message sent the moment the copy shows up, whose turn runs without
// the original's instructions, model and policy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_sent_as_soon_as_the_copy_is_seen_runs_as_the_original_does() {
    for side_chat in [false, true] {
        let fake = Arc::new(Fake::with_conversation().await);
        let seen = fake.send_when_seen("And with Postgres?");
        let copy = match side_chat {
            true => fake.open().await.session_id,
            false => {
                let main = json!({ "session_id": MAIN });
                fake.fork(main).await.unwrap().session_id
            }
        };
        let (held, sending) = seen.lock().unwrap().take().unwrap();
        assert!(held, "the copy was announced before it was held");
        assert_eq!(sending.await.unwrap().unwrap(), copy);
        let (turn, original) = (fake.turn(&copy).await.unwrap(), main_record().options);
        assert_eq!(turn.options.system_prompt, original.system_prompt);
        assert_eq!(turn.options.model, original.model);
        assert_eq!(turn.options.thinking_level, original.thinking_level);
        // It holds the fake, which holds it.
        fake.data.lock().unwrap().on_fork = None;
    }
}

// Prevents: the same in another harness, whose worker takes the picked mode and
// options over with its own fork: a turn before that would run without them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_sent_as_soon_as_the_copy_is_seen_comes_after_the_workers_fork() {
    for side_chat in [false, true] {
        let fake = Arc::new(Fake::with_codex(TurnStatus::Completed).await);
        let seen = fake.send_when_seen("And with Postgres?");
        let copy = match side_chat {
            true => fake.try_open().await.unwrap().session_id,
            false => {
                let main = json!({ "session_id": MAIN });
                fake.fork(main).await.unwrap().session_id
            }
        };
        let (held, sending) = seen.lock().unwrap().take().unwrap();
        assert!(held, "the copy was announced before it was held");
        assert_eq!(sending.await.unwrap().unwrap(), copy);
        if side_chat {
            let turn = &fake.calls_to("acp-codex::harness::turn")[0];
            let runs_on = [&turn["model"], &turn["thinking_level"]];
            assert_eq!(runs_on, ["gpt-5.5", "high"]);
        }
        let mut data = fake.data.lock().unwrap();
        let in_order = ["acp-codex::harness::fork", "acp-codex::harness::turn"];
        let mut asked: Vec<&str> = data
            .calls
            .iter()
            .map(|(called, _)| called.as_str())
            .collect();
        asked.retain(|called| in_order.contains(called));
        assert_eq!(asked, in_order);
        data.on_fork = None;
    }
}

// Prevents: a message that runs in a copy without the original's mode, because
// the copy could be neither made ready nor deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_that_can_not_be_deleted_takes_no_message() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    {
        let mut data = fake.data.lock().unwrap();
        data.codex_fork = json!({ "status": "unknown" });
        data.broken = vec!["session::delete".into()];
        data.on_fork = Some(Box::new(|_: &str| {}));
    }
    let error = fake.fork(json!({ "session_id": MAIN })).await.unwrap_err();
    assert!(error.to_string().contains("Codex could not copy the chat"));
    assert_eq!(fake.sessions(), 2, "it is still there");
    let copy = &fake.calls_to("session::fork")[0]["new_session_id"];
    let copy = copy.as_str().unwrap();
    let error = fake.send(copy, json!({ "message": "Go on" })).await;
    let error = error.expect_err("the copy took a message");
    assert!(error.to_string().contains("tombstoned"), "{error}");
    assert!(fake.calls_to("acp-codex::harness::turn").is_empty());

    // Tried once more, and again at the next start, until it is gone.
    let run = async || {
        let asked = fake.calls_to(delete_session_tree::RUN_ID).pop().unwrap();
        let request = serde_json::from_value(asked).unwrap();
        let ran = delete_session_tree::run(&fake.deps, request).await;
        ran.unwrap().unwrap()
    };
    let failed = run().await;
    assert!(failed.deleted_session_ids.is_empty(), "{failed:?}");
    fake.data.lock().unwrap().broken.clear();
    delete_session_tree::recover(&fake.deps).await.unwrap();
    let ran = run().await;
    assert_eq!(ran.deleted_session_ids, [copy], "{ran:?}");
    assert_eq!(fake.sessions(), 1);
}

// Prevents: the same after the harness stopped halfway, when nothing else tells
// that the copy was never ready; and a ready one deleted at the next start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_nobody_finished_goes_at_the_next_start() {
    let fake = Fake::with_conversation().await;
    let ready = fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    delete_session_tree::recover(&fake.deps).await.unwrap();
    assert!(fake.calls_to(delete_session_tree::RUN_ID).is_empty());
    let on = json!({ "message": "Go on" });
    fake.send(&ready.session_id, on.clone()).await.unwrap();

    let halfway = copy_session(&fake.deps, MAIN, III, "e_a2", "Fork", None).await;
    let (copy, _, unready) = halfway.unwrap();
    // While it is being made, neither a start nor a person deletes it.
    delete_session_tree::recover(&fake.deps).await.unwrap();
    let delete = json!({ "session_id": copy });
    let delete = serde_json::from_value(delete).unwrap();
    let deleting = delete_session_tree::handle(&fake.deps, delete);
    let soon = std::time::Duration::from_millis(300);
    let early = tokio::time::timeout(soon, deleting).await;
    assert!(early.is_err(), "it did not wait");
    assert!(fake.calls_to(delete_session_tree::RUN_ID).is_empty());
    drop(unready);
    let error = fake.send(&copy, on).await.unwrap_err();
    assert!(error.to_string().contains("tombstoned"), "{error}");
    delete_session_tree::recover(&fake.deps).await.unwrap();
    let asked = fake.calls_to(delete_session_tree::RUN_ID).pop().unwrap();
    let request = serde_json::from_value(asked).unwrap();
    let ran = delete_session_tree::run(&fake.deps, request).await.unwrap();
    assert_eq!(ran.unwrap().deleted_session_ids, [copy]);
}

// Prevents: a chat that can't be deleted, as a copy that hangs on it was never
// finished.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_nobody_finished_goes_with_the_chat_it_hangs_on() {
    let fake = Fake::with_conversation().await;
    let halfway = copy_session(&fake.deps, MAIN, III, "e_a2", "Fork", None).await;
    let (copy, _, unready) = halfway.unwrap();
    drop(unready);
    {
        let mut data = fake.data.lock().unwrap();
        let metadata = &mut data.sessions.get_mut(&copy).unwrap()["metadata"];
        metadata["parent_session_id"] = json!(MAIN);
    }
    let mut idle = main_record();
    idle.calls.clear();
    fake.put_turn(&idle).await;
    let main = serde_json::from_value(json!({ "session_id": MAIN })).unwrap();
    let accepted = delete_session_tree::handle(&fake.deps, main).await.unwrap();
    assert!(accepted.error.is_none(), "{accepted:?}");
    let asked = fake.calls_to(delete_session_tree::RUN_ID).pop().unwrap();
    let request = serde_json::from_value(asked).unwrap();
    let ran = delete_session_tree::run(&fake.deps, request).await.unwrap();
    let ran = ran.unwrap();
    assert_eq!(ran.deleted_session_ids, [copy.as_str(), MAIN], "{ran:?}");
    // Its own deletion is done with.
    let before = fake.calls_to(delete_session_tree::RUN_ID).len();
    delete_session_tree::recover(&fake.deps).await.unwrap();
    assert_eq!(fake.calls_to(delete_session_tree::RUN_ID).len(), before);
}

// Prevents: a copy that runs in one harness and was made ready for another.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_moves_to_another_harness_meanwhile_is_not_copied() {
    let fake = Fake::with_conversation().await;
    fake.data.lock().unwrap().after_tail = Some(Box::new(|data| {
        data.sessions.get_mut(MAIN).unwrap()["harness"] = json!("acp-codex");
    }));
    let error = fake.try_open().await.unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("cannot_fork"));
    assert_eq!(fake.sessions(), 1);
}

// Prevents: a click that failed on the way back and makes a second fork when it
// is tried again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_whose_key_could_not_be_stored_is_none() {
    let fake = Fake::with_conversation().await;
    let scope = crate::state::IDEM_SCOPE;
    fake.data.lock().unwrap().broken = vec![format!("harness::state::compare-and-set {scope}")];
    let click = json!({ "session_id": MAIN, "idempotency_key": "click-1" });
    fake.fork(click.clone()).await.unwrap_err();
    assert_eq!(fake.sessions(), 1);
    fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    fake.data.lock().unwrap().broken.clear();
    fake.fork(click).await.unwrap();
    assert_eq!(fake.sessions(), 3);
}

// Prevents: a chat that gets another chat's copy, as their ids and keys read
// the same in a row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_is_of_one_chat() {
    let fake = Fake::with_conversation().await;
    let other = format!("{MAIN}:b");
    {
        let mut data = fake.data.lock().unwrap();
        let mut session = data.sessions[MAIN].clone();
        session["session_id"] = json!(other);
        data.sessions.insert(other.clone(), session);
        let entries = data.entries[MAIN].clone();
        data.entries.insert(other.clone(), entries);
    }
    let one = json!({ "session_id": MAIN, "idempotency_key": "b:c" });
    let two = json!({ "session_id": other, "idempotency_key": "c" });
    let one = fake.fork(one).await.unwrap();
    let two = fake.fork(two).await.unwrap();
    assert_ne!(one.session_id, two.session_id);
    assert_eq!(two.meta["forked_from"], json!(other));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_click_twice_makes_one_fork() {
    let fake = Fake::with_conversation().await;
    let click = json!({ "session_id": MAIN, "idempotency_key": "click-1" });
    let (one, two) = tokio::join!(fake.fork(click.clone()), fake.fork(click.clone()));
    let (one, two) = (one.unwrap(), two.unwrap());
    assert_eq!(one.session_id, two.session_id);
    assert_eq!(one.meta, two.meta);
    assert_eq!(fake.sessions(), 2);
    // A fork deleted since is made again, and another click makes another.
    fake.data.lock().unwrap().sessions.remove(&one.session_id);
    let again = fake.fork(click).await.unwrap();
    assert_ne!(again.session_id, one.session_id);
    let other = json!({ "session_id": MAIN, "idempotency_key": "click-2" });
    assert_ne!(fake.fork(other).await.unwrap().session_id, again.session_id);
}

// Prevents: a fork reported as made that takes no message, as the harness stopped
// between writing the click down and letting the copy go.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_click_never_answers_a_copy_that_is_still_held() {
    let fake = Fake::with_conversation().await;
    let click = json!({ "session_id": MAIN, "idempotency_key": "click-1" });
    let made = fake.fork(click.clone()).await.unwrap();
    delete_session_tree::give_up(&fake.deps, &made.session_id)
        .await
        .unwrap();
    let again = fake.fork(click).await.unwrap();
    assert_ne!(again.session_id, made.session_id);
    let on = json!({ "message": "Go on" });
    fake.send(&again.session_id, on).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_can_not_go_on_in_a_copy_is_refused_in_words() {
    let fake = Fake::with_conversation().await;
    let main = json!({ "session_id": MAIN });
    for key in ["read_only", DECISION_KEY] {
        fake.set_metadata(key, json!(true));
        let error = fake.fork(main.clone()).await.unwrap_err();
        assert_eq!(code(&error).as_deref(), Some("cannot_fork"), "{key}");
        fake.set_metadata(key, Value::Null);
        let mut data = fake.data.lock().unwrap();
        let metadata = &mut data.sessions.get_mut(MAIN).unwrap()["metadata"];
        metadata.as_object_mut().unwrap().remove(key);
    }
    let gone = fake.fork(json!({ "session_id": "s_gone" })).await;
    assert_eq!(code(&gone.unwrap_err()).as_deref(), Some("not_found"));
    let entry = json!({ "session_id": MAIN, "entry_id": "e_gone" });
    let entry = fake.fork(entry).await.unwrap_err();
    assert_eq!(code(&entry).as_deref(), Some("not_found"));

    fake.data
        .lock()
        .unwrap()
        .entries
        .get_mut(MAIN)
        .unwrap()
        .truncate(1);
    let empty = fake.fork(main).await.unwrap_err();
    assert_eq!(code(&empty).as_deref(), Some("nothing_to_fork"));
    assert_eq!(fake.sessions(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_in_another_harness_is_made_by_its_worker_or_not_at_all() {
    let main = json!({ "session_id": MAIN });
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    let forked = fake.fork(main.clone()).await.unwrap();
    assert_eq!(
        fake.calls_to("acp-codex::harness::fork"),
        // The copy holds the whole chat, so Codex may copy its own session.
        [
            json!({ "session_id": forked.session_id, "from_session_id": MAIN,
                    "last_turn_id": "t_codex", "entry_id": "e_t_codex_0" })
        ]
    );
    assert_eq!(forked.meta["harness"], "acp-codex");
    // The agent may give it a better name, but not where a person named it.
    assert_eq!(forked.meta["metadata"]["title_by"], "client");
    let named = json!({ "session_id": MAIN, "title": "With Postgres" });
    let named = fake.fork(named).await.unwrap().meta;
    assert_eq!(named["title"], "With Postgres");
    assert!(named["metadata"].get("title_by").is_none());

    fake.data.lock().unwrap().codex_fork = json!({ "status": "unknown" });
    let error = fake.fork(main.clone()).await.unwrap_err();
    assert!(error.to_string().contains("Codex could not copy the chat"));
    assert_eq!(fake.sessions(), 3, "no half a fork stays");

    let fake = Fake::with_codex(TurnStatus::Completed).await;
    fake.data.lock().unwrap().codex["capabilities"]["fork"] = json!(false);
    let error = fake.fork(main).await.unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("unsupported_by_harness"));
    let wire: Value = serde_json::from_str(&error.to_string()).unwrap();
    assert_eq!(
        wire["message"],
        "Codex can't go on from an earlier message, so its chats can't be forked yet."
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_leaves_out_what_another_harness_is_writing() {
    let fake = Fake::with_codex(TurnStatus::Running).await;
    let half = json!({ "session_id": MAIN, "entry_id": "e_t_codex_0" });
    let half = fake.fork(half).await.unwrap_err();
    assert_eq!(code(&half).as_deref(), Some("still_answering"));
    fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    assert_eq!(fake.cut_at(), "e_a1");
}

// A worker that names its entries otherwise says on them whose they are.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_being_written_is_known_by_its_origin_too() {
    let fake = Fake::with_codex(TurnStatus::Running).await;
    {
        let mut data = fake.data.lock().unwrap();
        let half = &mut data.entries.get_mut(MAIN).unwrap()[4];
        half["entry_id"] = json!("cc_1");
        half["origin"] = json!({ "turn_id": "t_codex" });
    }
    fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    assert_eq!(fake.cut_at(), "e_a1");
}

// Prevents: a copy whose agent knows what the copy doesn't show, because it got the
// agent's whole session: a cut further up, words nobody answered yet or that are still
// being written, a running turn,
// or a side chat, which starts from what its conversation shows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_copy_of_the_whole_chat_may_get_the_agents_own_session() {
    let whole = |fake: &Fake| {
        let asked = fake.calls_to("acp-codex::harness::fork");
        asked.last().unwrap().get("last_turn_id").cloned()
    };
    let main = || json!({ "session_id": MAIN });
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    let earlier = json!({ "session_id": MAIN, "entry_id": "e_a1" });
    fake.fork(earlier).await.unwrap();
    assert_eq!(whole(&fake), None, "a cut further up");
    fake.try_open().await.unwrap();
    assert_eq!(whole(&fake), None, "a side chat");
    fake.fork(main()).await.unwrap();
    assert_eq!(whole(&fake), Some(json!("t_codex")));

    // What it says by itself after its turn is still being written.
    let streaming = |on: bool| {
        let mut data = fake.data.lock().unwrap();
        let entry = data.entries.get_mut(MAIN).unwrap().last_mut().unwrap();
        entry["message"]["streaming"] = json!(on);
    };
    streaming(true);
    fake.fork(main()).await.unwrap();
    assert_eq!(whole(&fake), None, "half a message");
    streaming(false);

    let unanswered = json!({ "entry_id": "e_u9", "message": { "role": "user",
        "content": [{ "type": "text", "text": "And?" }], "timestamp": 9 } });
    let push = |fake: &Fake| {
        let mut data = fake.data.lock().unwrap();
        data.entries.get_mut(MAIN).unwrap().push(unanswered.clone());
    };
    push(&fake);
    fake.fork(main()).await.unwrap();
    assert_eq!(whole(&fake), None, "words nobody answered");

    let fake = Fake::with_codex(TurnStatus::Running).await;
    fake.fork(main()).await.unwrap();
    assert_eq!(whole(&fake), None, "a running turn");
}

// Prevents: a fork whose agent does without a question what its original has to ask the
// person about, and one that reports to the original's parent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_asks_the_person_as_its_original_does() {
    let fake = Fake::with_codex(TurnStatus::Completed).await;
    {
        let mut data = fake.data.lock().unwrap();
        for capability in ["limits", "instructions"] {
            data.codex["capabilities"][capability] = json!(true);
        }
        let key = (crate::functions::ext_turn::SCOPE.into(), MAIN.into());
        let last = data.state.get_mut(&key).unwrap();
        last["limits"] = json!({ "ask": ["*"] });
        last["instructions"] = json!("You run the person's Home.");
        last["parent_session_id"] = json!("s_parent");
    }
    let forked = fake.fork(json!({ "session_id": MAIN })).await.unwrap();
    // What another client sends takes nothing of it away.
    let all = json!({ "message": "Go on", "options": { "functions": { "allow": ["*"] } } });
    fake.send(&forked.session_id, all).await.unwrap();
    let turn = fake.calls_to("acp-codex::harness::turn").pop().unwrap();
    assert_eq!(turn["limited"], true, "{turn}");
    assert_eq!(turn["instructions"], "You run the person's Home.");
    assert!(turn.get("parent_session_id").is_none(), "{turn}");
}
