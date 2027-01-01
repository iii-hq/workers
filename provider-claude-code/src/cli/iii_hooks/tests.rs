//! iii's hooks at the PreToolUse gate, with the harness's answers made up.

use super::*;
use crate::cli::hooks::GATE;
use crate::cli::message::Owed;
use crate::cli::sess::Sess;
use crate::cli::worker::tests_support::{self, calls, reply};

/// A worker following `c1` (Claude session `u1`), its engine calls recorded.
fn worker(root: &Path) -> Arc<Worker> {
    let w = tests_support::worker(&root.join("state"));
    std::fs::create_dir_all(w.config.hook_socket().parent().unwrap()).unwrap();
    let mut session = Sess::new("c1", &root.to_string_lossy());
    session.claude_session_id = Some("u1".into());
    session.started = true;
    w.world().sessions.insert("c1".into(), session);
    w.mark_resumed();
    tests_support::record_calls(&w);
    w
}

fn event(tool: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse", "session_id": "u1", "cwd": "/w",
        "tool_name": tool, "tool_use_id": "toolu_1",
        "tool_input": { "command": "git push" },
        GATE: true, WAITS: true,
    })
}

async fn gate(w: &Arc<Worker>, event: Value) -> Option<Value> {
    w.on_hook(event, Abort::default()).await
}

fn decision(answer: &Option<Value>) -> &str {
    let answer = answer.as_ref().map(|a| &a["hookSpecificOutput"]);
    answer
        .and_then(|a| a["permissionDecision"].as_str())
        .unwrap_or("none")
}

#[tokio::test]
async fn a_hook_is_asked_with_the_transcripts_names_and_its_refusal_stands() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    reply(
        &w,
        REPORT_FN,
        |_| json!({ "observed": true, "must_answer": true, "decision": "deny", "reason": "Run the tests first." }),
    );
    let mut call = event("Bash");
    call["agent_id"] = json!("a1");
    call["agent_type"] = json!("Explore");
    let answer = gate(&w, call).await.unwrap();
    assert_eq!(
        answer,
        json!({ "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "Run the tests first.",
        } })
    );
    let mut asked: Vec<Value> = calls(&w)
        .into_iter()
        .filter_map(|(f, p)| (f == REPORT_FN).then_some(p))
        .collect();
    let wait = asked[0].as_object_mut().unwrap().remove("wait_ms").unwrap();
    assert!(
        (51_000..=51_600).contains(&wait.as_u64().unwrap()),
        "{wait}"
    );
    assert_eq!(
        asked,
        [json!({
            "session_id": "c1",
            "moment": "call_starting",
            "call": { "id": "toolu_1", "function_id": "claude-code::Bash", "arguments": { "command": "git push" } },
            "subagent": { "id": "a1", "name": "Explore" },
        })]
    );
}

// Prevents: an answer that is no refusal approving a call.
#[tokio::test]
async fn no_objection_and_claudes_own_question_leave_the_call_alone() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    reply(
        &w,
        REPORT_FN,
        |_| json!({ "observed": true, "decision": "allow" }),
    );
    assert_eq!(gate(&w, event("Bash")).await, None);
    let asked = calls(&w).len();
    assert_eq!(gate(&w, event("AskUserQuestion")).await, None);
    assert_eq!(
        calls(&w).len(),
        asked,
        "a question to the person is no call"
    );
}

/// The engine as it answers while the harness is there or not, and has the
/// question or not.
fn harness(w: &Worker, there: bool, answers: Option<Value>) {
    let missing = || json!({ "__error": "function_not_found: gone" });
    let listed = if there { json!({}) } else { missing() };
    let answer = answers.filter(|_| there).unwrap_or_else(missing);
    reply(w, "engine::functions::info", move |asked| {
        assert_eq!(asked["namespace"], "default");
        listed.clone()
    });
    reply(w, REPORT_FN, move |_| answer.clone());
}

fn offline_in(w: &Worker, chat: Option<&str>) -> Option<Value> {
    offline(&known_file(&w.config.hook_socket()), chat, &event("Bash"))
}

// Prevents: a call past a check that must agree because the harness was
// stopped before it had said that there is one.
#[tokio::test]
async fn a_chat_the_harness_has_not_answered_for_is_refused_while_it_is_away() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    harness(&w, false, None);
    let answer = gate(&w, event("Bash")).await;
    assert_eq!(decision(&answer), "deny");
    let why = &answer.unwrap()["hookSpecificOutput"]["permissionDecisionReason"];
    assert_eq!(*why, UNKNOWN);
    assert_eq!(gate(&w, event("AskUserQuestion")).await, None);
}

// Prevents: a harness that restarts being taken for one that knows no hooks,
// and a chat without any standing still meanwhile.
#[tokio::test]
async fn between_two_calls_the_last_word_of_the_harness_counts() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    for (must_agree, then) in [(false, "none"), (true, "deny")] {
        let said = json!({ "observed": must_agree, "must_answer": must_agree });
        harness(&w, true, Some(said));
        assert_eq!(gate(&w, event("Bash")).await, None);
        harness(&w, false, None);
        assert_eq!(decision(&gate(&w, event("Bash")).await), then);
        // The hook command says the same with the worker away, and so does
        // the next worker.
        assert_eq!(decision(&offline_in(&w, Some("c1"))), then);
        let next = Known::load(&w.config.hook_socket());
        assert_eq!(next.refuses("c1").is_some(), must_agree);
    }
}

// Prevents: an older harness refusing every call, and one that was updated
// not being asked.
#[tokio::test]
async fn a_harness_that_runs_and_knows_no_hooks_lets_only_this_call_go_on() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    harness(&w, true, None);
    assert_eq!(gate(&w, event("Bash")).await, None);
    // Nothing is kept of it: gone, it is as unknown as before.
    assert_eq!(w.known.refuses("c1"), Some(UNKNOWN));
    harness(&w, false, None);
    assert_eq!(decision(&gate(&w, event("Bash")).await), "deny");
    let updated = json!({ "observed": true, "must_answer": true, "decision": "deny" });
    harness(&w, true, Some(updated));
    assert_eq!(decision(&gate(&w, event("Bash")).await), "deny");
    assert_eq!(w.known.refuses("c1"), Some(UNREACHABLE));
    // Back to the older one: it can't know the hook that had to agree.
    harness(&w, true, None);
    assert_eq!(decision(&gate(&w, event("Bash")).await), "ask");
    assert_eq!(w.known.refuses("c1"), Some(UNREACHABLE));
}

// Prevents: a harness still registering its functions being taken for an
// older one.
#[tokio::test]
async fn a_harness_that_is_just_starting_is_asked_again() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    harness(&w, true, None);
    let tries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let asked = tries.clone();
    reply(&w, REPORT_FN, move |_| {
        match asked.fetch_add(1, Ordering::SeqCst) {
            0 => json!({ "__error": "function_not_found: gone" }),
            _ => json!({ "observed": true, "must_answer": true, "decision": "deny" }),
        }
    });
    assert_eq!(decision(&gate(&w, event("Bash")).await), "deny");
    assert_eq!(tries.load(Ordering::SeqCst), 2);
}

// Prevents: a call refused because the harness restarts at that moment, one that
// goes on before it is complete, and a chat that waits for nothing.
#[tokio::test]
async fn a_call_waits_for_a_harness_that_restarts() {
    let gone = || json!({ "__error": "function_not_found: gone" });
    let stopped = || json!({ "__error": "invocation_stopped: gone" });
    let none = || json!({ "observed": false, "must_answer": false });
    let agrees = || json!({ "observed": true, "must_answer": true });
    let mut denies = agrees();
    denies["decision"] = json!("deny");
    for (must_agree, answers, then, asked) in [
        (true, vec![stopped(), gone(), gone(), agrees()], "none", 4),
        (
            true,
            vec![gone(), none(), none(), denies.clone()],
            "deny",
            4,
        ),
        // It was away before the call, and is not complete at the first look.
        (true, vec![none(), none(), denies.clone()], "deny", 3),
        // It has none any more: the person decides.
        (true, vec![gone(), none()], "ask", 0),
        (true, vec![none()], "ask", 0),
        (false, vec![none()], "none", 1),
        // Nobody has to agree: it goes on at once.
        (false, vec![gone()], "none", 1),
    ] {
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        w.known.set("c1", must_agree);
        reply(&w, "engine::functions::info", move |_| gone());
        let tries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = tries.clone();
        reply(&w, REPORT_FN, move |_| {
            let at = n.fetch_add(1, Ordering::SeqCst);
            answers[at.min(answers.len() - 1)].clone()
        });
        assert_eq!(decision(&gate(&w, event("Bash")).await), then);
        if asked > 0 {
            assert_eq!(tries.load(Ordering::SeqCst), asked);
        }
    }
}

/// The event of a permission Claude Code asks for `call`, as it sends it: no
/// gate, and no id of its call.
fn permission_for(call: &Value) -> Value {
    let mut asks = call.clone();
    asks["hook_event_name"] = json!("PermissionRequest");
    for key in [GATE, WAITS, "tool_use_id"] {
        asks.as_object_mut().unwrap().remove(key);
    }
    asks["permission_suggestions"] = json!([{ "type": "addRules", "behavior": "allow",
        "destination": "localSettings",
        "rules": [{ "toolName": "Bash", "ruleContent": "git push" }] }]);
    asks
}

/// The request of the card the permission for `call` opens, and the hook's
/// answer once the person chose `label`.
async fn card(w: &Arc<Worker>, call: &Value, label: &str) -> (Value, Value) {
    let opened = |w: &Worker| {
        let open = |(function, _): &(String, Value)| function == "harness::ask::open";
        calls(w).into_iter().filter(open).collect::<Vec<_>>()
    };
    let before = opened(w).len();
    w.with("c1", |s| {
        s.turn = Some(crate::cli::sess::Turn::new("t1", 1))
    });
    let asks = permission_for(call);
    let hook = {
        let w = w.clone();
        tokio::spawn(async move { w.on_hook(asks, Abort::default()).await })
    };
    for _ in 0..200 {
        if opened(w).len() > before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (_, asked) = opened(w).pop().unwrap();
    let answer = json!({ "session_id": "c1", "question_id": asked["question_id"],
        "answers": [{ "choice": label }] });
    w.on_answer(answer).await;
    let given = hook.await.unwrap().unwrap();
    (asked["request"].clone(), given)
}

/// The call `id` of `command`, at the gate.
fn bash(id: &str, command: &str) -> Value {
    let mut call = event("Bash");
    call["tool_use_id"] = json!(id);
    call["tool_input"]["command"] = json!(command);
    call
}

fn behavior(given: &Value) -> &str {
    let decision = &given["hookSpecificOutput"]["decision"];
    decision["behavior"].as_str().unwrap()
}

fn asks_without(request: &Value) -> bool {
    let question = request["questions"][0]["question"].as_str().unwrap();
    question.starts_with(GONE)
}

fn no_hook() -> Value {
    json!({ "observed": false, "must_answer": false })
}

fn a_hook(decision: &str) -> Value {
    json!({ "observed": true, "must_answer": true, "decision": decision, "reason": "Not now." })
}

/// The person allowed calls like `call` for the rest of the chat.
fn allow_in_chat(w: &Worker, call: &Value) {
    let updates = permission_for(call)["permission_suggestions"].clone();
    let decision = crate::cli::permission::Decision::Always {
        scope: "session".into(),
        label: "Always allow in this chat".into(),
        updates: updates.as_array().unwrap().clone(),
        text: "Bash(git push)".into(),
        plain: "git push".into(),
    };
    w.record_rule("c1", &decision, None, "cc_p_rule", "Bash");
}

const ONCE: &str = "Allow once";
const STAYS: &str = "Go on without the hook";

// Prevents: a chat going on without the hook that had to agree because it was
// taken out, with nobody told; a yes for one call taken for all; and a hook
// that is back passed over because the person said yes meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_hook_that_had_to_agree_the_person_decides() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.known.set("c1", true);
    let gone = |id: &'static str| {
        let w = w.clone();
        async move {
            harness(&w, true, Some(no_hook()));
            let call = bash(id, "git push");
            let asks = gate(&w, call.clone()).await;
            assert_eq!(decision(&asks), "ask");
            let why = &asks.unwrap()["hookSpecificOutput"]["permissionDecisionReason"];
            assert_eq!(*why, GONE);
            call
        }
    };

    let call = gone("toolu_1").await;
    let (request, given) = card(&w, &call, ONCE).await;
    assert!(asks_without(&request));
    let options = request["questions"][0]["options"].as_array().unwrap();
    let labels = options.iter().map(|o| o["label"].as_str().unwrap());
    assert_eq!(labels.collect::<Vec<_>>(), [ONCE, STAYS, "Deny"]);
    assert_eq!(request["permission"]["risk"]["marks"][0]["text"], GONE);
    assert_eq!(behavior(&given), "allow");
    assert_eq!(w.known.refuses("c1"), Some(UNREACHABLE), "that call alone");
    w.call_ended("c1", "toolu_1");

    let call = gone("toolu_2").await;
    let (_, given) = card(&w, &call, "Deny").await;
    assert_eq!(behavior(&given), "deny");
    assert_eq!(w.known.refuses("c1"), Some(UNREACHABLE));
    w.call_ended("c1", "toolu_2");

    // Nobody can be asked any more once the person answers.
    let call = gone("toolu_3").await;
    harness(&w, false, None);
    let (_, given) = card(&w, &call, STAYS).await;
    assert_eq!(behavior(&given), "deny");
    assert_eq!(w.known.refuses("c1"), Some(UNREACHABLE));
    w.call_ended("c1", "toolu_3");

    let call = gone("toolu_4").await;
    let (_, given) = card(&w, &call, STAYS).await;
    assert_eq!(behavior(&given), "allow");
    assert_eq!(w.known.refuses("c1"), None);
    assert_eq!(gate(&w, bash("toolu_5", "git push")).await, None);
    harness(&w, true, Some(a_hook("deny")));
    let next = gate(&w, bash("toolu_6", "git push")).await;
    assert_eq!(decision(&next), "deny");
}

// Prevents: of two calls at once the second one running unseen by the hook,
// which came back while the person answered the first, also where a rule of the
// chat allows it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_that_is_back_decides_on_every_call_it_missed() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.known.set("c1", true);
    harness(&w, true, Some(no_hook()));
    let (first, second) = (bash("toolu_1", "git push"), bash("toolu_2", "git push -f"));
    allow_in_chat(&w, &second);
    for call in [&first, &second] {
        assert_eq!(decision(&gate(&w, call.clone()).await), "ask");
    }
    harness(&w, true, Some(a_hook("deny")));
    let (_, given) = card(&w, &first, STAYS).await;
    assert_eq!(behavior(&given), "deny");
    assert!(given.to_string().contains("Not now."));
    assert_eq!(w.heard("c1", &permission_for(&second)), Heard::Missing);
    let (request, given) = card(&w, &second, ONCE).await;
    assert!(asks_without(&request));
    assert_eq!(behavior(&given), "deny");
}

// Prevents: a rule of the chat allowing a call this worker never saw at the
// gate with no hook asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rule_of_the_chat_allows_no_call_a_hook_refuses() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let call = bash("toolu_1", "git push");
    allow_in_chat(&w, &call);
    for (known, hook, then) in [
        (false, a_hook("deny"), "allow"),
        (true, a_hook("allow"), "allow"),
        (true, a_hook("deny"), "deny"),
        (true, no_hook(), "deny"),
    ] {
        w.known.set("c1", known);
        harness(&w, true, Some(hook));
        let given = w.on_hook(permission_for(&call), Abort::default()).await;
        assert_eq!(behavior(&given.unwrap()), then, "{known}");
    }
    let opened = calls(&w).into_iter();
    assert_eq!(opened.filter(|(f, _)| f == "harness::ask::open").count(), 0);
}

// Prevents: a call taken for an equal one the hooks agreed to, and one this
// worker never saw at the gate, or that Claude Code changed since, going on by
// the person's yes or their rule with no hook asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_call_the_hooks_agreed_to_is_not_asked_about_again() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let call = bash("toolu_1", "git push");
    let asks = permission_for(&call);
    assert_eq!(w.heard("c1", &asks), Heard::Yes, "no hook has to agree");
    w.known.set("c1", true);
    assert_eq!(w.heard("c1", &asks), Heard::Unsure, "not seen");

    harness(&w, true, Some(a_hook("allow")));
    assert_eq!(gate(&w, call.clone()).await, None);
    assert_eq!(w.heard("c1", &asks), Heard::Yes);
    let (request, given) = card(&w, &call, ONCE).await;
    assert!(!asks_without(&request));
    assert_eq!(behavior(&given), "allow");

    let changed = bash("toolu_1", "git push -f");
    assert_eq!(w.heard("c1", &permission_for(&changed)), Heard::Unsure);
    let mut sub_agents = asks.clone();
    sub_agents["agent_id"] = json!("a1");
    assert_eq!(w.heard("c1", &sub_agents), Heard::Unsure);
    harness(&w, true, Some(a_hook("deny")));
    let (request, given) = card(&w, &changed, ONCE).await;
    assert!(!asks_without(&request));
    assert_eq!(behavior(&given), "deny");
    // Gone by now, and the card did not say so.
    harness(&w, true, Some(no_hook()));
    let (_, given) = card(&w, &changed, ONCE).await;
    assert_eq!(behavior(&given), "deny");
    assert!(given.to_string().contains(ASKED_NEXT));

    assert_eq!(
        decision(&gate(&w, bash("toolu_2", "git push")).await),
        "ask"
    );
    assert_eq!(w.heard("c1", &asks), Heard::Missing, "of equal ones");
    w.call_ended("c1", "toolu_2");
    assert_eq!(w.heard("c1", &asks), Heard::Yes);
}

// Prevents: another hook's refusal clearing what is known of the one that is
// gone.
#[tokio::test]
async fn a_refusal_of_another_hook_leaves_the_missing_one_missing() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.known.set("c1", true);
    let other = json!({ "observed": true, "must_answer": false, "decision": "deny" });
    harness(&w, true, Some(other));
    assert_eq!(decision(&gate(&w, event("Bash")).await), "deny");
    assert_eq!(w.known.refuses("c1"), Some(UNREACHABLE));
}

// Prevents: a chat of iii's going on with nobody to ask because its entry is
// missing, its file is broken, or its session is on the file all shared before.
#[tokio::test]
async fn with_the_worker_away_only_the_harnesss_word_lets_a_chat_go_on() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let file = known_file(&w.config.hook_socket());
    assert_eq!(decision(&offline_in(&w, Some("c1"))), "deny", "no file");
    w.known.set("c1", false);
    assert_eq!(offline_in(&w, Some("c1")), None);
    assert_eq!(decision(&offline_in(&w, Some("c2"))), "deny", "no entry");
    std::fs::write(&file, "half a fi").unwrap();
    assert_eq!(decision(&offline_in(&w, Some("c1"))), "deny", "broken");
    assert_eq!(decision(&offline_in(&w, None)), "deny", "it says no chat");
    // The next worker writes it anew with what it hears.
    let next = Known::load(&w.config.hook_socket());
    next.set("c1", false);
    assert_eq!(offline_in(&w, Some("c1")), None);
    next.retain(|chat| chat != "c1");
    assert_eq!(decision(&offline_in(&w, Some("c1"))), "deny");
}

// Prevents: a chat whose session has another id since (`/clear` in the
// terminal) going on with no hook asked, or refused for good.
#[tokio::test]
async fn a_session_with_another_id_is_asked_about_as_its_chat() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let mut other = event("Bash");
    other["session_id"] = json!("u2");
    other[CHAT] = json!("c1");
    harness(
        &w,
        true,
        Some(json!({ "observed": true, "must_answer": true, "decision": "deny" })),
    );
    assert_eq!(decision(&gate(&w, other.clone()).await), "deny");
    let asked = calls(&w)
        .into_iter()
        .find(|(f, _)| f == REPORT_FN)
        .unwrap()
        .1;
    assert_eq!(asked["session_id"], "c1");
    harness(
        &w,
        true,
        Some(json!({ "observed": false, "must_answer": false })),
    );
    assert_eq!(
        decision(&gate(&w, other.clone()).await),
        "ask",
        "its hook is gone"
    );
    // A chat this worker does not have: nobody can ask for it.
    other[CHAT] = json!("c9");
    assert_eq!(decision(&gate(&w, other).await), "deny");
}

// Prevents: a call judged by the hooks of another chat in the same folder,
// whose copy is on its way and would take any session it does not know.
#[tokio::test]
async fn the_chat_a_session_names_wins_over_a_copy_on_its_way() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let mut copy = Sess::new("c2", "/w");
    copy.copy_pending = true;
    w.world().sessions.insert("c2".into(), copy);
    let mut cleared = event("Bash");
    cleared["session_id"] = json!("u2");
    cleared[CHAT] = json!("c1");
    gate(&w, cleared.clone()).await;
    let ids = || -> Vec<Value> {
        let asked = calls(&w).into_iter().filter(|(f, _)| f == REPORT_FN);
        asked.map(|(_, p)| p["session_id"].clone()).collect()
    };
    assert_eq!(ids(), ["c1"]);
    assert_eq!(w.with("c2", |s| s.copy_pending), Some(true));
    // The copy's own first call names it.
    cleared["session_id"] = json!("u3");
    cleared[CHAT] = json!("c2");
    gate(&w, cleared).await;
    assert_eq!(ids(), ["c1", "c2"]);
    let named = w.with("c2", |s| s.claude_session_id.clone()).flatten();
    assert_eq!(named.as_deref(), Some("u3"));
}

// Prevents: a session that names no chat going on unasked while the worker is
// there, and refused while it is not.
#[tokio::test]
async fn a_session_nobody_can_place_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let mut lost = event("Bash");
    lost["session_id"] = json!("u9");
    assert_eq!(decision(&gate(&w, lost.clone()).await), "deny");
    lost["tool_name"] = json!("AskUserQuestion");
    assert_eq!(gate(&w, lost).await, None);
}

// Prevents: a harness asked a second time being given more time than the
// worker has left, and its answer lost.
#[tokio::test]
async fn the_second_question_has_only_the_time_that_is_left() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    harness(&w, true, None);
    gate(&w, event("Bash")).await;
    let waits: Vec<u64> = calls(&w)
        .into_iter()
        .filter(|(f, _)| f == REPORT_FN)
        .map(|(_, p)| p["wait_ms"].as_u64().unwrap())
        .collect();
    assert_eq!(waits.len(), 2);
    assert!(waits[0] - waits[1] >= REST.as_millis() as u64, "{waits:?}");
}

// Prevents: the hook command going by an old file for as long as the worker
// runs, after one write that failed.
#[test]
fn a_file_that_could_not_be_written_is_written_with_the_next_call() {
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("hook.sock");
    let known = Known::load(&socket);
    // A folder where the file goes: it cannot be written.
    std::fs::create_dir_all(known_file(&socket)).unwrap();
    known.set("c1", true);
    std::fs::remove_dir(known_file(&socket)).unwrap();
    known.set("c1", true);
    assert_eq!(Known::load(&socket).refuses("c1"), Some(UNREACHABLE));
}

// Prevents: the hook command letting a chat go on by an old word, where a hook
// has to agree since and that could not be written.
#[cfg(unix)]
#[test]
fn an_old_word_does_not_stay_when_the_new_one_cannot_be_written() {
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("hook.sock");
    let known = Known::load(&socket);
    known.set("c1", false);
    let event = event("Bash");
    let offline = || offline(&known_file(&socket), Some("c1"), &event);
    assert_eq!(offline(), None);
    // A name as long as a name may be: the temporary file beside it has none.
    let long = root.path().join(format!("{}.sock", "k".repeat(240)));
    std::fs::write(known_file(&long), r#"{"c1":false}"#).unwrap();
    let known = Known::load(&long);
    known.set("c1", true);
    assert!(!known_file(&long).exists());
    assert_eq!(known.refuses("c1"), Some(UNREACHABLE));
}

// Prevents: a Stop that comes while a hook thinks being forgotten, and the
// call it was for running.
#[tokio::test]
async fn a_stop_while_the_hook_thinks_wins() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    reply(&w, REPORT_FN, |_| json!({ "__wait_ms": 200 }));
    let stopping = w.clone();
    let stop = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        stopping.with("c1", |s| s.stop_owed = Some(Owed::now(s)));
    });
    let answer = gate(&w, event("Bash")).await.unwrap();
    stop.await.unwrap();
    assert_eq!(answer["continue"], false);
    assert_eq!(answer["stopReason"], "Stopped from the Chat.");
}

// Prevents: every tool call of every chat waiting out the whole deadline
// while the engine restarts.
#[tokio::test]
async fn without_the_engine_the_gate_does_not_wait() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    *w.calls.lock().unwrap() = None;
    w.known.set("c1", false);
    let answer = tokio::time::timeout(Duration::from_secs(1), gate(&w, event("Bash"))).await;
    assert_eq!(answer.expect("no wait"), None);
    w.known.set("c1", true);
    let answer = tokio::time::timeout(Duration::from_secs(1), gate(&w, event("Bash"))).await;
    assert_eq!(decision(&answer.expect("no wait")), "deny");
}

// Prevents: a question about a call that a hook refuses anyway, and a hook's
// silence letting a call past the limits.
#[tokio::test]
async fn the_limits_are_asked_after_the_hooks() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.with("c1", |s| s.limited = true);
    let limits = "harness::limits::check";
    reply(
        &w,
        limits,
        |_| json!({ "calls_iii": true, "decision": "ask", "reason": "Ask first." }),
    );
    reply(&w, REPORT_FN, |_| json!({ "decision": "deny" }));
    assert_eq!(decision(&gate(&w, event("Bash")).await), "deny");
    assert!(calls(&w).iter().all(|(function, _)| function != limits));
    reply(&w, REPORT_FN, |_| json!({ "observed": true }));
    assert_eq!(decision(&gate(&w, event("Bash")).await), "ask");
}

#[tokio::test]
async fn a_call_taken_back_is_not_answered() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    reply(
        &w,
        REPORT_FN,
        |_| json!({ "__wait_ms": 5_000, "decision": "deny" }),
    );
    let abort = Abort::default();
    let fired = abort.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        fired.fire();
    });
    let answer = w.on_hook(event("Bash"), abort);
    let answer = tokio::time::timeout(Duration::from_secs(2), answer).await;
    assert_eq!(answer.expect("no wait for the hook"), None);
}

/// What the harness was told of calls that ended, once there are `n`.
async fn told(w: &Arc<Worker>, n: usize) -> Vec<Value> {
    for _ in 0..200 {
        let told: Vec<Value> = calls(w)
            .into_iter()
            .filter_map(|(f, p)| (f == REPORT_FN && p["moment"] == "call_ended").then_some(p))
            .collect();
        if told.len() >= n {
            return told;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("not told of {n} calls");
}

fn made(call: &str, tool: &str) -> Value {
    json!({ "type": "assistant", "uuid": format!("a_{call}"), "message": {
        "id": format!("m_{call}"), "model": "made-up", "role": "assistant", "stop_reason": "tool_use",
        "content": [{ "type": "tool_use", "id": call, "name": tool, "input": { "command": call } }] } })
}

fn result(call: &str, text: &str, is_error: bool) -> Value {
    json!([{ "type": "tool_result", "tool_use_id": call, "content": text, "is_error": is_error }])
}

// Prevents: a hook that hears of nothing after a call, or of another call's
// arguments; and a call that a hook refused told as one that ran.
#[tokio::test]
async fn a_hook_hears_of_a_call_that_ended() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let run = |call: &'static str, tool: &'static str| {
        let w = w.clone();
        async move {
            w.on_assistant("c1", &made(call, tool)).await;
            w.on_tool_results("c1", &result(call, "done", call == "toolu_b"))
                .await;
        }
    };
    // Nobody listens yet.
    run("toolu_quiet", "Bash").await;
    assert!(w.take_reports("c1", &json!({ "reports": ["call_ended"] })));
    assert!(!w.take_reports("c1", &json!({ "reports": ["call_ended"] })));

    w.on_assistant("c1", &made("toolu_1", "Bash")).await;
    reply(&w, REPORT_FN, |_| json!({ "decision": "deny" }));
    assert_eq!(decision(&gate(&w, event("Bash")).await), "deny");
    w.on_tool_results("c1", &result("toolu_1", "refused", true))
        .await;
    run("toolu_ask", "AskUserQuestion").await;
    run("toolu_a", "Edit").await;
    run("toolu_b", "mcp__github__create_issue").await;
    // It ran while the worker started again.
    w.on_tool_results("c1", &result("toolu_c", "late", false))
        .await;

    let mut told = told(&w, 3).await;
    told.sort_by_key(|p| p["call"]["id"].to_string());
    let ended = |id: &str, function: &str, arguments: Value, text: &str, is_error: bool| {
        json!({ "session_id": "c1", "moment": "call_ended",
            "call": { "id": id, "function_id": function, "arguments": arguments },
            "result": { "content": [{ "type": "text", "text": text }], "is_error": is_error } })
    };
    assert_eq!(
        told,
        [
            ended(
                "toolu_a",
                "claude-code::Edit",
                json!({ "command": "toolu_a" }),
                "done",
                false
            ),
            ended(
                "toolu_b",
                "github::create_issue",
                json!({ "command": "toolu_b" }),
                "done",
                true
            ),
            ended("toolu_c", "claude-code::tool", json!({}), "late", false),
        ]
    );
    // A turn nobody listens to.
    assert!(w.take_reports("c1", &json!({})));
    run("toolu_later", "Bash").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let told = calls(&w)
        .into_iter()
        .filter(|(_, p)| p["moment"] == "call_ended");
    assert_eq!(told.count(), 3);
}

// Prevents: a sub-agent's call told under its own conversation, which no turn
// of iii's runs, so that the harness turns it away.
#[tokio::test]
async fn a_sub_agents_call_ends_in_the_chat_it_works_for() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.take_reports("c1", &json!({ "reports": ["call_ended"] }));
    let mut child = Sess::new("s_child", &root.path().to_string_lossy());
    child.parent = Some("c1".into());
    child.agent_id = Some("a1".into());
    w.world().sessions.insert("s_child".into(), child);
    w.on_assistant("s_child", &made("toolu_s", "Read")).await;
    w.on_tool_results("s_child", &result("toolu_s", "text", false))
        .await;
    let told = &told(&w, 1).await[0];
    assert_eq!(told["session_id"], "c1");
    assert_eq!(told["subagent"], json!({ "id": "a1" }));
    assert_eq!(told["call"]["arguments"], json!({ "command": "toolu_s" }));
}
