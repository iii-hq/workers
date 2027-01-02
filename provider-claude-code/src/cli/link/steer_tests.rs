use super::*;
use crate::cli::hooks::{Abort, GATE};
use crate::cli::link::open::Open;
use crate::cli::link::watch::{GRACE, SKIPPED};
use crate::cli::worker::tests_support::reply;

async fn until(done: impl Fn() -> bool) {
    for _ in 0..400 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("Claude Code did not get there");
}

async fn running(root: &Path, words: &str) -> (Arc<Worker>, Arc<Open>) {
    let w = worker(root);
    w.mark_resumed();
    send(&w, "t1", words).await;
    written(&w, words).await;
    let open = w.links.get("c1").unwrap();
    until(|| {
        !open.calls().is_empty()
            && w.with("c1", |s| s.turn.as_ref().is_some_and(|t| t.prompt_seen)) == Some(true)
    })
    .await;
    (w, open)
}

async fn steer(w: &Arc<Worker>, root: &Path, person: Option<bool>) -> String {
    let mut request = json!({
        "session_id":"c1", "turn_id":"t1", "user_entry_id":"e2",
        "message":{"role":"user","content":"Add rye"}
    });
    if let Some(person) = person {
        request["person"] = json!(person);
    }
    let answer = w.on_steer(request).await;
    assert_eq!(answer["accepted"], true, "{answer}");
    let file = root.join("steered");
    until(|| std::fs::read_to_string(&file).is_ok_and(|s| s.ends_with('\n'))).await;
    std::fs::read_to_string(file).unwrap().trim().into()
}

fn call(reply: &str, id: &str, tool: &str) -> Value {
    json!({"type":"assistant","message":{"id":reply,"content":[
        {"type":"tool_use","id":id,"name":tool,"input":{}}
    ]}})
}

fn hook(id: &str, tool: &str) -> Value {
    json!({GATE:true, "hook_event_name":"PreToolUse", "session_id":"u1",
        "tool_use_id":id, "tool_name":tool, "tool_input":{"command":id}})
}

async fn gate(w: &Arc<Worker>, event: Value) -> Value {
    w.on_hook(event, Abort::default()).await.unwrap_or_default()["hookSpecificOutput"].clone()
}

fn skipped() -> Value {
    json!({"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":SKIPPED})
}

#[tokio::test]
async fn a_persons_message_moves_the_command_and_stops_only_its_waiting_calls() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (w, open) = running(&root, "long-batch").await;
    assert!(gate(&w, hook("toolu_1", "Bash")).await.is_null());
    let uuid = steer(&w, &root, Some(true)).await;
    assert!(open.blocker().is_none());
    until(|| open.calls().len() == 2).await;
    let ask = json!({"subtype":"background_tasks","tool_use_id":"toolu_1"});
    assert_eq!(asked(&root), [ask.clone(), ask]);

    let mut child = hook("second", "Bash");
    child["agent_id"] = json!("child");
    assert!(gate(&w, child).await.is_null());
    assert_eq!(gate(&w, hook("second", "Bash")).await, skipped());
    assert_eq!(gate(&w, hook("third", "Bash")).await, skipped());

    open.read(&call("m2", "next", "Bash"));
    assert!(gate(&w, hook("next", "Bash")).await.is_null());
    open.read(&json!({"type":"command_lifecycle","state":"started","command_uuid":uuid}));
    open.read(&call("m1", "read", "Bash"));
    assert!(gate(&w, hook("read", "Bash")).await.is_null());
    w.stop();
}

#[tokio::test]
async fn an_agents_message_and_one_of_unknown_origin_leave_the_batch_alone() {
    for person in [Some(false), None] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (w, open) = running(&root, "long-batch").await;
        assert!(gate(&w, hook("toolu_1", "Bash")).await.is_null());
        steer(&w, &root, person).await;
        tokio::time::sleep(GRACE).await;
        assert!(open.blocker().is_none());
        assert!(asked(&root).is_empty());
        assert!(gate(&w, hook("second", "Bash")).await.is_null());
        w.stop();
    }
}

#[tokio::test]
async fn a_call_behind_an_mcp_call_waits_for_the_reply_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (w, open) = running(&root, "long").await;
    open.read(&json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_1"}]}}));
    open.read(
        &json!({"type":"stream_event","event":{"type":"message_start","message":{"id":"m"}}}),
    );
    for id in ["ahead", "running", "parallel", "writing", "late"] {
        open.read(&call("m", id, "mcp__oven__bake"));
    }
    let before = |id| hook(id, "mcp__oven__bake");
    assert!(gate(&w, before("running")).await.is_null());
    steer(&w, &root, Some(true)).await;
    assert!(gate(&w, before("parallel")).await.is_null());
    tokio::time::sleep(GRACE).await;
    open.read(&json!({"type":"stream_event","parent_tool_use_id":"agent","event":{"type":"message_stop"}}));
    assert!(gate(&w, before("writing")).await.is_null());
    open.read(&json!({"type":"stream_event","event":{"type":"message_stop"}}));
    assert!(gate(&w, before("parallel")).await.is_null());
    for id in ["running", "parallel", "writing"] {
        open.read(
            &json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id}]}}),
        );
    }
    assert!(gate(&w, before("ahead")).await.is_null());
    assert!(open.blocker().is_none());
    assert_eq!(gate(&w, before("late")).await, skipped());
    assert!(asked(&root).is_empty());
    w.stop();
}

#[tokio::test]
async fn a_waiting_message_leaves_the_gate_and_cards_their_say() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (w, open) = running(&root, "long-batch").await;
    steer(&w, &root, Some(true)).await;
    w.with("c1", |s| s.limited = true);
    reply(&w, "harness::limits::check", |p| {
        match p["command"].as_str().unwrap() {
            "second" => json!({"calls_iii":true,"decision":"ask","reason":"Ask first."}),
            "third" => json!({"calls_iii":true,"decision":"deny","reason":"Refused."}),
            _ => json!({"calls_iii":false}),
        }
    });
    tokio::time::sleep(GRACE).await;
    for (id, decision, why) in [
        ("second", "ask", "Ask first."),
        ("third", "deny", "Refused."),
    ] {
        let out = gate(&w, hook(id, "Bash")).await;
        assert_eq!(out["permissionDecision"], decision);
        assert_eq!(out["permissionDecisionReason"], why);
    }
    for tool in ["AskUserQuestion", "ExitPlanMode"] {
        open.read(&call("m1", tool, tool));
        assert!(gate(&w, hook(tool, tool)).await.is_null());
    }
    open.read(&call("m1", "last", "Bash"));
    assert_eq!(gate(&w, hook("last", "Bash")).await, skipped());

    // The ask comes back as a separate stream request. Only the card answers it.
    let mut waiting = crate::cli::link::asked::Waiting::default();
    w.ask_person(
        "c1",
        &open,
        &mut waiting,
        "r2".into(),
        json!({
            "subtype":"can_use_tool", "tool_use_id":"second", "tool_name":"Bash",
            "input":{"command":"second"}
        }),
    );
    until(|| {
        calls(&w)
            .iter()
            .any(|(name, p)| name == "harness::ask::open" && p["question_id"] == "cc_p_second")
    })
    .await;
    assert!(!root.join("replies").exists());
    waiting.withdraw_all();
    w.stop();
}

#[tokio::test]
async fn only_the_hooks_own_reason_shows_as_a_cancelled_call() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let w = worker(&root);
    let lead = "PreToolUse:Bash hook error: ";
    let mut entry = json!({
        "type":"user", "entrypoint":"sdk-cli", "toolDenialKind":"permission-rule",
        "permissionDecision":{"decision":"reject","source":"hook","reasonCode":"hook:PreToolUse",
            "hookFraming":{"lead":lead}},
        "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"skipped",
            "content":format!("{lead}{SKIPPED}"), "is_error":true}]}
    });
    w.on_user("c1", &entry).await;
    let shown = |id: &str| {
        calls(&w)
            .into_iter()
            .find(|(name, p)| name == "session::append" && p["message"]["function_call_id"] == id)
            .unwrap()
            .1["message"]
            .clone()
    };
    let row = shown("skipped");
    let text = "This call did not run because you sent a message while it waited.";
    assert_eq!(row["content"][0]["text"], text);
    assert_eq!(
        row["details"],
        json!({"error":"cancelled","cancelled_by":"user","message":text})
    );
    entry["message"]["content"][0]["tool_use_id"] = json!("refused");
    entry["toolDenialByPerson"] = json!(true);
    w.on_user("c1", &entry).await;
    assert!(shown("refused").get("details").is_none());
    entry["message"]["content"][0]["tool_use_id"] = json!("other");
    entry["toolDenialByPerson"] = json!(false);
    entry["message"]["content"][0]["content"] = json!(format!("{lead}Refused."));
    w.on_user("c1", &entry).await;
    assert_eq!(
        shown("other")["content"][0]["text"],
        format!("{lead}Refused.")
    );
    assert!(shown("other").get("details").is_none());
    w.stop();
}

// Prevents: Claude at work again right after a Stop, on what the person had sent
// into the turn they stopped, or such a message gone without a word.
#[tokio::test]
async fn a_stop_runs_no_message_sent_into_the_turn_and_says_so_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (w, _) = running(&root, "long-batch").await;
    let first = steer(&w, &root, Some(true)).await;
    let second = json!({
        "session_id":"c1", "turn_id":"t1", "user_entry_id":"e3", "person":true,
        "message":{"role":"user","content":"Add spelt"}
    });
    assert_eq!(w.on_steer(second).await["accepted"], true);
    let sent = || std::fs::read_to_string(root.join("steered")).unwrap_or_default();
    until(|| sent().ends_with('\n') && sent().trim() != first).await;

    let stop = json!({ "session_id":"c1", "turn_id":"t1" });
    assert_eq!(w.on_cancel(stop).await["cancelling"], true);
    assert_eq!(end_of(&w, "t1").await["status"], "cancelled");
    let notices = || crate::cli::worker::tests_support::notices(&w);
    until(|| !notices().is_empty()).await;
    assert!(
        w.with("c1", |s| s.steers.is_empty() && s.turn.is_none())
            .unwrap()
    );

    send(&w, "t2", "bake").await;
    assert_eq!(end_of(&w, "t2").await["status"], "completed");
    let lines = written(&w, "bake").await;
    assert!(
        !lines.contains("Add rye") && !lines.contains("Add spelt"),
        "{lines}"
    );
    assert_eq!(starts(&root).len(), 1);
    assert_eq!(notices(), [crate::cli::steer::LOST]);
    w.stop();
}
