//! `harness::on-session-finished` and `waits_for` over the mock of
//! `ext_turn_tests.rs`: `s1` ended its turn and waits for one thing, `watcher`
//! observes its end. Each end has to be told when that thing ends, long before
//! [`LOOK_AGAIN_MS`].
use super::*;
use crate::bindings::Binding;
use crate::functions::ext_turn::tests::{Stack, foreign_session, report_req, start};
use crate::functions::ext_turn::{self, ExtTurnRecord, swap_record};
use crate::types::turn::TurnStatus;
use std::sync::atomic::{AtomicUsize, Ordering};

/// One look or status write, from before it is spawned until it is over.
pub(crate) struct UnderWay(Arc<AtomicUsize>);

impl UnderWay {
    pub(crate) fn of(deps: &Deps) -> Self {
        let looking = deps.finished.looking.clone();
        looking.fetch_add(1, Ordering::SeqCst);
        Self(looking)
    }
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Until every one of them that was set going is over.
pub(crate) async fn looked(deps: &Deps) {
    for _ in 0..1_000 {
        if deps.finished.looking.load(Ordering::SeqCst) == 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("a look or a status write does not end");
}

/// `s1` with its turn over, and that turn.
async fn ended() -> (Stack, String) {
    let stack = Stack::new().await.with_switch_workers().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    let report = json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" });
    ext_turn::report(&stack.deps, report_req(report))
        .await
        .unwrap();
    (stack, turn)
}

/// `s1` waits for `what`, and its watcher, there from now on, hears nothing.
async fn waits(stack: &Stack, what: WaitsFor) {
    follow_observers(&stack.deps);
    stack.deps.finished.add("s1", "watcher");
    tell(&stack.deps, "s1", None).await;
    assert_eq!(waits_for(&stack.deps, "s1").await.unwrap(), Some(what));
    assert_eq!(stack.calls(ON_SESSION_FINISHED_FN), Vec::<Value>::new());
}

/// The watcher was told, once, that `s1` finished with `turn`.
async fn told_at_once(stack: &Stack, turn: &str) {
    for _ in 0..300 {
        if !stack.calls(ON_SESSION_FINISHED_FN).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(
        stack.calls(ON_SESSION_FINISHED_FN).len(),
        1,
        "nothing told it"
    );
    // Whatever else looks now finds that it was told.
    tell(&stack.deps, "s1", None).await;
    let told = stack.calls(ON_SESSION_FINISHED_FN);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["turn_id"], turn);
    assert_eq!(told[0]["event_id"], format!("s1/{turn}"));
    assert_eq!(told[0]["outcome"], "finished");
    assert_eq!(waits_for(&stack.deps, "s1").await.unwrap(), None);
}

async fn store(stack: &Stack, binding: &Binding) {
    crate::state::cas_binding(&stack.deps.iii, None, binding, 1000)
        .await
        .unwrap();
}

/// Prevents: a list that says `done` of a session that still waits, so that an
/// agent takes it for finished.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_lists_say_what_a_done_session_still_waits_for() {
    let (stack, _) = ended().await;
    // What the turn's end set going finds no `done` yet.
    looked(&stack.deps).await;
    store(&stack, &tests::binding(true, 0)).await;
    let shown = async |status: &str, reason: Option<&str>| {
        let before = stack.calls("session::set-status").len();
        {
            let mut data = stack.data.lock().unwrap();
            let listed = json!({ "session_id": "s1", "status": status, "status_reason": reason,
                "harness": data.harness.clone(), "metadata": {} });
            data.sessions.insert("s1".into(), listed);
        }
        show_wait(&stack.deps, "s1").await.unwrap();
        let written = stack.calls("session::set-status").split_off(before);
        assert!(written.len() <= 1, "{written:?}");
        written.into_iter().next()
    };
    let waits = "not finished: it waits for an event or a timer";
    assert_eq!(
        shown("done", None).await,
        Some(json!({ "session_id": "s1", "status": "done", "reason": waits }))
    );
    for (status, reason) in [
        ("done", Some(waits)),
        ("done", Some("stopped")),
        ("done", Some(crate::session_status::AWAITING_ANSWER_REASON)),
        ("working", None),
        ("error", Some("model unavailable")),
    ] {
        assert_eq!(shown(status, reason).await, None, "{status} {reason:?}");
    }
    // Where there is nothing to say it stays away from the lock, or a wait for
    // a usage limit takes the chat for one whose turn runs.
    let step = stack.deps.locks.guard("s1").await;
    let limited = shown("error", Some("usage limit"));
    let limited = tokio::time::timeout(std::time::Duration::from_secs(5), limited).await;
    assert_eq!(limited.expect("no lock for it"), None);
    drop(step);
    let bindings = stack.deps.bindings().await;
    bindings.delete("sub_1").await.unwrap();
    assert_eq!(
        shown("done", Some(waits)).await,
        Some(json!({ "session_id": "s1", "status": "done" }))
    );
    assert_eq!(shown("done", None).await, None);

    // What `harness::peers` reads from it.
    let peer = |status, reason| shown_wait(Some(status), reason);
    assert_eq!(peer("done", Some(waits)), Some("an event or a timer"));
    assert_eq!(peer("working", Some(waits)), None);
    assert_eq!(peer("done", Some("stopped")), None);
    let others = "not finished: it waits for you to paste your key";
    assert_eq!(peer("done", Some(others)), None);
}

/// Prevents: whoever asks `harness::status` of a session that waits taking the
/// word about it out of the lists for everybody else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn asking_for_the_status_leaves_what_the_lists_say() {
    let stack = Stack::new().await;
    let mut turn = crate::types::turn::tests::record();
    turn.session_id = "s1".into();
    turn.status = TurnStatus::Completed;
    crate::state::put_turn(&stack.deps.iii, &turn, 1000)
        .await
        .unwrap();
    store(&stack, &tests::binding(true, 0)).await;
    let asked = async |status: &str, reason: Option<&str>| {
        let listed = json!({ "session_id": "s1", "status": status, "status_reason": reason,
            "metadata": {} });
        {
            let mut data = stack.data.lock().unwrap();
            data.sessions.insert("s1".into(), listed);
        }
        let request = json!({ "session_id": "s1" });
        let request = serde_json::from_value(request).unwrap();
        let answer = crate::functions::status::answer(&stack.deps, request).await;
        let waits = answer.unwrap().unwrap().waits_for;
        assert_eq!(waits, Some(WaitsFor::Observer));
        looked(&stack.deps).await;
    };
    let waits = Some("not finished: it waits for an event or a timer");
    asked("done", waits).await;
    assert_eq!(stack.calls("session::set-status"), Vec::<Value>::new());
    // A status that fell behind its turn is still put right.
    asked("working", Some("running tools")).await;
    assert_eq!(
        stack.calls("session::set-status"),
        [json!({ "session_id": "s1", "status": "done" })]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dismissed_question_ends_the_wait() {
    let (stack, turn) = ended().await;
    let ask = json!({ "questions": [{ "header": "Builds", "question": "How?",
        "options": [{ "label": "Isolate" }, { "label": "Allow-list" }] }] });
    let ask = serde_json::from_value(ask).unwrap();
    crate::ask_store::accept(&stack.deps, "s1", &turn, "q1", &ask)
        .await
        .unwrap();
    waits(&stack, WaitsFor::Answer).await;
    let dismiss = json!({ "session_id": "s1", "question_id": "q1", "by": { "channel": "chat" } });
    crate::ask_store::dismiss(&stack.deps, serde_json::from_value(dismiss).unwrap())
        .await
        .unwrap();
    told_at_once(&stack, &turn).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_taken_back_ends_the_wait() {
    let (stack, turn) = ended().await;
    let row = json!({ "id": "row", "session_id": "s1", "entry_id": "e_later", "queued_at": 1,
        "message": AgentMessage::user_text("later") });
    let row = serde_json::from_value(row).unwrap();
    crate::state::enqueue_message(&stack.deps.iii, &row, 1000)
        .await
        .unwrap();
    waits(&stack, WaitsFor::Queue).await;
    let unqueue = json!({ "session_id": "s1", "entry_id": "e_later" });
    let unqueue = serde_json::from_value(unqueue).unwrap();
    let done = crate::functions::send::unqueue(&stack.deps, unqueue).await;
    assert!(done.unwrap().removed);
    told_at_once(&stack, &turn).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_removed_observer_ends_the_wait() {
    let (stack, turn) = ended().await;
    store(&stack, &tests::binding(true, 0)).await;
    waits(&stack, WaitsFor::Observer).await;
    let bindings = stack.deps.bindings().await;
    bindings.delete("sub_1").await.unwrap();
    told_at_once(&stack, &turn).await;
}

/// Its report comes only when it fails, so its good end says nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_silent_sub_agent_ends_the_wait() {
    use crate::child_report::{Mode, tests::report_binding};
    let (stack, turn) = ended().await;
    let running = ExtTurnRecord {
        session_id: "child".into(),
        turn_id: "t_child".into(),
        parent_session_id: Some("s1".into()),
        status: TurnStatus::Running,
        ..stack.record("s1").await
    };
    assert!(
        swap_record(&stack.deps, None, Some(&running))
            .await
            .unwrap()
    );
    store(
        &stack,
        &report_binding("cr_1", "s1", "child", Mode::Failures),
    )
    .await;
    waits(&stack, WaitsFor::Subagent).await;
    let over = ExtTurnRecord {
        status: TurnStatus::Completed,
        ..running.clone()
    };
    let swapped = swap_record(&stack.deps, Some(&running), Some(&over)).await;
    assert!(swapped.unwrap());
    crate::child_report::on_foreign_completed(&stack.deps, &over, true);
    told_at_once(&stack, &turn).await;
}

const OTHER: &str = "s_other";

/// The iii session `me` with its last turn over, which could call `functions`.
async fn may_call(stack: &Stack, functions: &[&str]) {
    let mut turn = crate::types::turn::tests::record();
    turn.session_id = "me".into();
    turn.status = TurnStatus::Completed;
    turn.options.functions = Some(serde_json::from_value(json!({ "allow": functions })).unwrap());
    crate::state::put_turn(&stack.deps.iii, &turn, 1000)
        .await
        .unwrap();
}

fn gate_says(stack: &Stack, verdict: &'static str) {
    let gate = [("harness::status".to_string(), verdict)].into();
    stack.data.lock().unwrap().gate = Some(gate);
}

async fn observe_end(stack: &Stack, me: &str, other: &str, once: bool) -> Result<String, String> {
    let request = json!({ "session_id": me, "function_id": ON_SESSION_FINISHED_FN,
        "namespace": "default", "args": { "session_id": other }, "once": once,
        "target": { "function_id": "notes::add" } });
    let request = serde_json::from_value(request).unwrap();
    let observed = crate::functions::observe::direct_observe(&stack.deps, request).await;
    observed.map(|o| o.observer_id).map_err(|e| e.to_string())
}

/// Prevents: an agent that may not read another session getting its last
/// answer by waiting for its end, or learning which sessions there are.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waiting_for_a_session_needs_the_right_to_read_it() {
    let stack = Stack::new().await;
    let all = ["*"];
    for (functions, gate, why) in [
        (
            &["harness::on-*", "notes::*"][..],
            "allow",
            "dispatch policy",
        ),
        (&all[..], "needs_approval", "`needs_approval`"),
        (&all[..], "deny", "`deny`"),
        (&all[..], "down", "timed out"),
    ] {
        may_call(&stack, functions).await;
        gate_says(&stack, gate);
        stack.data.lock().unwrap().calls.clear();
        let refused = observe_end(&stack, "me", OTHER, true).await.unwrap_err();
        assert!(refused.contains("the right to read it"), "{refused}");
        assert!(refused.contains(why), "{refused}");
        assert!(refused.contains("`harness::send`"), "{refused}");
        let looked = stack.calls("session::get");
        assert!(
            looked.iter().all(|c| c["session_id"] != OTHER),
            "{looked:?}"
        );
    }
    gate_says(&stack, "allow");
    observe_end(&stack, "me", OTHER, true).await.unwrap();
    let asked = stack.calls("approval::evaluate");
    let read = json!({ "session_id": OTHER, "verbose": true });
    assert!(asked.iter().any(|p| p["arguments"] == read), "{asked:?}");
}

/// Prevents: an answer that reaches a session whose right to read it was taken
/// away while it waited, or a session that then waits for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_end_comes_without_its_words_once_the_right_is_gone() {
    let end = json!({ "event_id": "o/t", "session_id": OTHER, "turn_id": "t", "title": "Plan",
        "outcome": "finished", "result": "a word", "finished_at": 3, "already": false });
    let bare =
        json!({ "session_id": OTHER, "outcome": "finished", "finished_at": 3, "already": false });
    for (functions, gate, told) in [
        (["*"], "allow", &end),
        (["notes::*"], "allow", &bare),
        (["*"], "needs_approval", &bare),
        (["*"], "down", &bare),
    ] {
        let stack = Stack::new().await;
        gate_says(&stack, "allow");
        may_call(&stack, &["*"]).await;
        let id = observe_end(&stack, "me", OTHER, false).await.unwrap();
        may_call(&stack, &functions).await;
        gate_says(&stack, gate);
        deliver(&stack, &id, &end).await;
        let calls = stack.calls("notes::add");
        assert_eq!(calls.len(), 1, "{functions:?}, {gate}");
        assert_eq!(calls[0]["event"], *told, "{functions:?}, {gate}");
    }
}

/// The same for one that is notified: here a session another harness runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notification_leaves_the_words_out_once_the_right_is_gone() {
    for (gate, says) in [("allow", true), ("needs_approval", false)] {
        let ids = ["acp-fake::harness::turn", "approval::evaluate"];
        let stack = Stack::new().await.with_registry(&ids).await;
        foreign_session(&stack);
        gate_says(&stack, gate);
        let mut binding = tests::binding(true, 0);
        binding.capability = crate::config::WorkerConfig::default().default_functions;
        binding.source = Some(crate::bindings::SourceSpec {
            function_id: ON_SESSION_FINISHED_FN.into(),
            namespace: None,
            args: Some(json!({ "session_id": OTHER })),
            filters: None,
        });
        store(&stack, &binding).await;
        let end = json!({ "session_id": OTHER, "outcome": "finished", "result": "a word",
            "title": "Plan", "finished_at": 3, "already": false });
        deliver(&stack, &binding.id, &end).await;
        let told = json!(stack.appended("s1")).to_string();
        assert!(told.contains("finished"), "{told}");
        assert_eq!(told.contains("a word"), says, "{gate}: {told}");
        assert_eq!(told.contains("Plan"), says, "{gate}: {told}");
    }
}

async fn deliver(stack: &Stack, binding: &str, event: &Value) {
    let metadata = Some(json!({ "__binding": binding }));
    crate::functions::observer_deliver::handle(&stack.deps, event.clone(), metadata, None)
        .await
        .unwrap();
}

/// Prevents: two sessions that wake each other after every turn, for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_standing_observers_cannot_wake_each_other() {
    let stack = Stack::new().await;
    may_call(&stack, &["*"]).await;
    let mut back = tests::binding(false, 0);
    back.owner.session_id = OTHER.into();
    back.source = Some(crate::bindings::SourceSpec {
        function_id: ON_SESSION_FINISHED_FN.into(),
        namespace: None,
        args: Some(json!({ "session_id": "me" })),
        filters: None,
    });
    store(&stack, &back).await;
    let refused = observe_end(&stack, "me", OTHER, false).await.unwrap_err();
    assert!(refused.contains("without end"), "{refused}");
    observe_end(&stack, "me", "s_third", false).await.unwrap();
}

/// Prevents: "it is done" in the moment in which a turn that ends has taken the
/// last message out of the queue and its answer has not begun.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_end_is_told_while_a_turn_is_ending() {
    let (stack, turn) = ended().await;
    stack.deps.finished.add("s1", "watcher");
    let ending = stack.deps.locks.guard("s1").await;
    let deps = stack.deps.clone();
    let mut telling = tokio::spawn(async move { tell(&deps, "s1", None).await });
    // It has seen the session finished, and waits for the turn that ends.
    let waits = async {
        while stack.deps.locks.users("s1") < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };
    tokio::select! {
        () = waits => {}
        _ = &mut telling => panic!("it did not wait for the turn that ends"),
    }
    assert_eq!(stack.calls(ON_SESSION_FINISHED_FN), Vec::<Value>::new());
    // The turn that answers the message begins.
    let last = stack.record("s1").await;
    let next = ExtTurnRecord {
        turn_id: "t_next".into(),
        status: TurnStatus::Running,
        ..last.clone()
    };
    let swapped = swap_record(&stack.deps, Some(&last), Some(&next)).await;
    assert!(swapped.unwrap());
    drop(ending);
    telling.await.unwrap();
    assert_eq!(stack.calls(ON_SESSION_FINISHED_FN), Vec::<Value>::new());
    assert_ne!(next.turn_id, turn);
}

/// Prevents: an end from before the observer coming a second time as news.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_end_stays_old_when_it_is_told_again() {
    let (stack, _) = ended().await;
    // An agent's one-time observer that does not take it.
    store(&stack, &tests::binding(true, 0)).await;
    let end = SessionFinishedEvent {
        event_id: "s1/t".into(),
        session_id: "s1".into(),
        turn_id: Some("t".into()),
        title: None,
        outcome: Outcome::Finished,
        reason: None,
        result: None,
        cut: false,
        finished_at: 1,
        already: false,
    };
    assert!(!told(&stack.deps, "sub_1", &end, true).await);
    assert!(!told(&stack.deps, "sub_1", &end, false).await);
    let calls = stack.calls(ON_SESSION_FINISHED_FN);
    let already: Vec<_> = calls.iter().map(|call| &call["already"]).collect();
    assert_eq!(already, [true, true]);
    assert!(
        calls.iter().all(|call| call["event_id"] == "s1/t"),
        "{calls:?}"
    );
}

/// Prevents: the words of a session from a turn that would have to ask before
/// it reads one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_asks_first_waits_for_no_other_session() {
    let stack = Stack::new().await;
    may_call(&stack, &["*"]).await;
    let turn = crate::state::get_turn(&stack.deps.iii, "me", 1000).await;
    let mut turn = turn.unwrap().unwrap();
    turn.at_most = Some(crate::types::turn::AtMost::Ask);
    crate::state::put_turn(&stack.deps.iii, &turn, 1000)
        .await
        .unwrap();
    let refused = observe_end(&stack, "me", OTHER, true).await.unwrap_err();
    assert!(refused.contains("a message of their own"), "{refused}");
    may_call(&stack, &["*"]).await;
    observe_end(&stack, "me", OTHER, true).await.unwrap();
}

/// Prevents: the right to read a session here opening one of the same id in
/// another harness.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_end_in_another_namespace_is_refused() {
    let stack = Stack::new().await;
    may_call(&stack, &["*"]).await;
    let request = json!({ "session_id": "me", "function_id": ON_SESSION_FINISHED_FN,
        "namespace": "laptop", "args": { "session_id": OTHER },
        "target": { "function_id": "notes::add" } });
    let request = serde_json::from_value(request).unwrap();
    let refused = crate::functions::observe::direct_observe(&stack.deps, request).await;
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("`laptop`"), "{refused}");
    assert_eq!(stack.calls("approval::evaluate"), Vec::<Value>::new());
}
