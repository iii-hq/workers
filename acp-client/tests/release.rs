#![cfg(feature = "test-fixtures")]
//! `acp-<key>::harness::release`, which `harness::switch` calls between
//! turns, and a turn for another agent than the one that ran the
//! conversation.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use acp_client::config::check_agent;
use acp_client::options::SCOPE as OPTIONS_SCOPE;
use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use serde_json::{Value, json};
use support::{Started, ask_open_echo, boot, eventually, fast_run};

const RELEASE: &str = "acp-fake::harness::release";

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn says(text: &str) -> Value {
    json!({"prompts": [{"updates": [msg(text)]}]})
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    let frames = s.log().into_iter().filter(|f| f["method"] == method);
    frames.map(|f| f["params"].clone()).collect()
}

/// Of `fake`: the list is sorted by key.
async fn live_sessions(s: &Started) -> usize {
    s.manager.list().await.agents[0].live_sessions
}

async fn release_as(s: &Started, id: &str, session: &str) -> Value {
    let payload = json!({"session_id": session, "_caller_worker_id": "w"});
    s.host.invoke(id, payload).await.unwrap()
}

async fn release(s: &Started, session: &str) -> Value {
    release_as(s, RELEASE, session).await
}

/// The agent says "between" 200 ms after its first answer; with 30 s of
/// quiet that message stays open until its process stops.
fn talks_after(run: RunTimings) -> (Value, RunTimings) {
    let script = json!({"prompts": [{
        "updates": [msg("first")], "later_delay_ms": 200, "later": [msg("between")],
    }]});
    (
        script,
        RunTimings {
            quiet: Duration::from_secs(30),
            ..run
        },
    )
}

/// A transcript entry whose id contains `part` was appended.
fn appended(s: &Started, part: &str) -> bool {
    s.host.calls().into_iter().any(|(f, p)| {
        f == "session::append" && p["entry_id"].as_str().unwrap_or_default().contains(part)
    })
}

/// A transcript entry whose id contains `part` was closed.
fn closed(s: &Started, part: &str) -> bool {
    s.host.calls().into_iter().any(|(f, p)| {
        f == "session::update-message"
            && p.get("stop_reason").is_some()
            && p["entry_id"].as_str().unwrap_or_default().contains(part)
    })
}

/// `completed` returns once the report is sent; the turn frees its slot
/// right after it clears the row's turn.
async fn turn_over(s: &Started, session: &str) {
    eventually("the turn is over", || async {
        let row = s.host.state_value(SESSION_SCOPE, session);
        row.is_some_and(|r| r.get("turn_id").is_none())
    })
    .await;
}

#[tokio::test]
async fn release_is_busy_while_a_turn_runs() {
    let s = boot(
        json!({"prompts": [{"then": "stall"}]}),
        json!({}),
        fast_run(),
    )
    .await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the turn prompts", || async {
        !logged(&s, "session/prompt").is_empty()
    })
    .await;

    assert_eq!(
        release(&s, "s1").await,
        json!({"status": "busy", "reason": "turn"})
    );
    assert_eq!(live_sessions(&s).await, 1);
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(row["acp_session_id"], "fake-1");
}

#[tokio::test]
async fn release_is_busy_while_the_turn_reports() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let away = Arc::new(AtomicBool::new(true));
    let gate = away.clone();
    s.host.answer_with("harness::turn::report", move |_| {
        match gate.load(Ordering::SeqCst) {
            true => Err("harness::turn::report is not registered".into()),
            false => Ok(json!({"ok": true})),
        }
    });
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the report is tried", || async {
        !s.host.reports("s1").is_empty()
    })
    .await;

    assert_eq!(
        release(&s, "s1").await,
        json!({"status": "busy", "reason": "turn"})
    );
    away.store(false, Ordering::SeqCst);
    eventually("release goes through once the turn is over", || async {
        release(&s, "s1").await == json!({"status": "released", "asks": false})
    })
    .await;
}

#[tokio::test]
async fn release_stops_the_parked_process_before_it_answers_and_clears_the_row() {
    let (script, run) = talks_after(fast_run());
    let s = boot(script, json!({}), run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the agent talks between turns", || async {
        appended(&s, "t1_after")
    })
    .await;
    assert!(!closed(&s, "t1_after"));
    let n = s.host.calls().len();

    assert_eq!(
        release(&s, "s1").await,
        json!({"status": "released", "asks": false})
    );
    assert!(
        closed(&s, "t1_after"),
        "the process's last writes came after the answer"
    );
    // The switch holds the session lock: release calls nothing of the harness.
    let after: Vec<String> = s
        .host
        .calls()
        .split_off(n)
        .into_iter()
        .map(|(f, _)| f)
        .collect();
    assert!(
        !after.iter().any(|f| f.starts_with("harness::")),
        "{after:?}"
    );
    assert_eq!(live_sessions(&s).await, 0);
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(row["agent"], "fake");
    assert!(row.get("acp_session_id").is_none(), "{row}");
    assert_eq!((&row["fingerprint"], &row["cwd"]), (&json!(""), &json!("")));

    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert!(logged(&s, "session/resume").is_empty());
    assert_eq!(logged(&s, "session/new").len(), 2);
}

#[tokio::test]
async fn release_waits_for_a_process_still_stopping() {
    let idle = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let (mut script, run) = talks_after(idle);
    // The idle stop then sits in `session/close` for its whole 5 s timeout.
    script["answers"] = json!({"session/close": {"hang": true}});
    let s = boot(script, json!({}), run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the idle stop began", || async {
        !logged(&s, "session/close").is_empty()
    })
    .await;
    // The next turn leaves that process to finish its stop.
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    turn_over(&s, "s1").await;
    assert!(!closed(&s, "t1_after"));

    assert_eq!(
        release(&s, "s1").await,
        json!({"status": "released", "asks": false})
    );
    assert!(
        closed(&s, "t1_after"),
        "release answered before the stopping process ended"
    );
}

#[tokio::test]
async fn release_with_no_conversation_clears_the_row_and_keeps_its_turn() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let report =
        json!({"session_id": "s9", "turn_id": "t9", "kind": "completed", "status": "completed"});
    s.host.set_state_value(
        SESSION_SCOPE,
        "s9",
        json!({
            "session_id": "s9", "agent": "fake", "fingerprint": "f", "cwd": "/tmp",
            "acp_session_id": "fake-1", "turn_id": "t9", "report": report,
        }),
    );

    assert_eq!(
        release(&s, "s9").await,
        json!({"status": "released", "asks": false})
    );
    let row = s.host.state_value(SESSION_SCOPE, "s9").unwrap();
    assert!(row.get("acp_session_id").is_none(), "{row}");
    assert_eq!((&row["fingerprint"], &row["cwd"]), (&json!(""), &json!("")));
    assert_eq!(row["turn_id"], "t9");
    assert_eq!(row["report"], report);
    assert_eq!(
        release(&s, "s-unknown").await,
        json!({"status": "released", "asks": false})
    );
    assert!(s.host.state_value(SESSION_SCOPE, "s-unknown").is_none());
}

#[tokio::test]
async fn any_agents_release_frees_the_session() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.add_agent("other").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    turn_over(&s, "s1").await;
    assert_eq!(live_sessions(&s).await, 1);

    let answer = release_as(&s, "acp-other::harness::release", "s1").await;
    assert_eq!(answer, json!({"status": "released", "asks": false}));
    assert_eq!(live_sessions(&s).await, 0);
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert!(row.get("acp_session_id").is_none(), "{row}");
}

fn methods_since(s: &Started, mark: usize) -> Vec<String> {
    let since = s.log().split_off(mark);
    since
        .iter()
        .filter_map(|f| f["method"].as_str().map(str::to_string))
        .collect()
}

fn has_entry(s: &Started, id: &str) -> bool {
    s.host.transcript("s1").iter().any(|e| e["id"] == id)
}

/// The harness of each process started for a turn of s1, in order.
fn turn_harnesses(s: &Started) -> Vec<Value> {
    let envs = s
        .agent
        .envs()
        .into_iter()
        .filter(|e| e["III_SESSION_ID"] == "s1");
    envs.map(|e| e["III_HARNESS_ID"].clone()).collect()
}

#[tokio::test]
async fn a_turn_for_another_agent_opens_its_own_session_and_stops_the_old_process() {
    let (script, run) = talks_after(fast_run());
    let s = boot(script, json!({}), run).await;
    s.add_agent("other").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the agent talks between turns", || async {
        appended(&s, "t1_after")
    })
    .await;
    let mark = s.log().len();

    s.turn_for("other", "s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert!(
        closed(&s, "t1_after"),
        "the old process was not stopped first"
    );
    assert_eq!(
        methods_since(&s, mark),
        ["initialize", "session/new", "session/prompt"]
    );
    assert_eq!(turn_harnesses(&s), ["acp-fake", "acp-other"]);
    assert!(!has_entry(&s, "e_t2_no_resume"));
    assert_eq!(
        s.host.state_value(SESSION_SCOPE, "s1").unwrap()["agent"],
        "other"
    );
}

#[tokio::test]
async fn a_turn_for_another_agent_supersedes_the_running_turn() {
    let script = json!({"prompts": [{"updates": [msg("partial")], "then": "stall"}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.add_agent("other").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the turn prompts", || async {
        !logged(&s, "session/prompt").is_empty()
    })
    .await;
    s.agent.rewrite(says("ok"));

    s.turn_for("other", "s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert_eq!(
        logged(&s, "session/cancel"),
        [json!({"sessionId": "fake-1"})]
    );
    let reports = s.host.reports("s1");
    assert!(
        !reports
            .iter()
            .any(|r| r["turn_id"] == "t1" && r["kind"] == "completed")
    );
    // The stale turn cancelled its prompt before the new agent's process started.
    let methods = s.methods();
    let cancelled = methods.iter().position(|m| m == "session/cancel").unwrap();
    let started = methods.iter().rposition(|m| m == "initialize").unwrap();
    assert!(cancelled < started, "{methods:?}");
    assert_eq!(turn_harnesses(&s), ["acp-fake", "acp-other"]);
    assert_eq!(live_sessions(&s).await, 0);
}

#[tokio::test]
async fn a_refused_turn_for_another_agent_still_stops_the_old_process() {
    let (script, run) = talks_after(fast_run());
    let s = boot(script, json!({}), run).await;
    s.add_agent("other").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the agent talks between turns", || async {
        appended(&s, "t1_after")
    })
    .await;
    s.host
        .answer_with("state::set", |p| match p["scope"] == SESSION_SCOPE {
            true => Err("refused".into()),
            false => Ok(json!({})),
        });

    let refused = s
        .turn_for("other", "s1", "t2", json!({}))
        .await
        .unwrap_err();
    assert!(
        refused.contains("Could not save the conversation's state"),
        "{refused}"
    );
    eventually("the old process closed what it said", || async {
        closed(&s, "t1_after")
    })
    .await;
}

#[tokio::test]
async fn a_row_another_agent_left_is_not_resumed() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.add_agent("other").await;
    let fingerprint = check_agent("fake", &s.config["agents"]["fake"])
        .unwrap()
        .fingerprint();
    // A worker restart keeps the row and forgets the conversation.
    s.host.set_state_value(
        SESSION_SCOPE,
        "s1",
        json!({
            "session_id": "s1", "agent": "fake", "fingerprint": fingerprint,
            "cwd": s.folder.path(), "acp_session_id": "fake-7",
        }),
    );
    let mark = s.log().len();

    s.turn_for("other", "s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        methods_since(&s, mark),
        ["initialize", "session/new", "session/prompt"]
    );
    assert!(!has_entry(&s, "e_t1_no_resume"));
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(
        (&row["agent"], &row["acp_session_id"]),
        (&json!("other"), &json!("fake-1"))
    );
}

#[tokio::test]
async fn stop_and_card_answers_reach_the_other_agents_turn() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.add_agent("other").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let ask = json!({"toolCall": {"toolCallId": "c1", "title": "Run ls"}, "options": [
        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
    ]});
    s.agent
        .rewrite(json!({"prompts": [{"permission": ask, "then": "stall"}]}));

    s.turn_for("other", "s1", "t2", json!({})).await.unwrap();
    eventually("the card is written", || async {
        has_entry(&s, "e_t2_q_t2_1")
    })
    .await;
    let answer = json!({
        "session_id": "s1", "turn_id": "t2", "question_id": "q_t2_1",
        "answers": [{"header": "Permission", "choice": "Allow"}],
        "answer_text": "Permission: Allow", "dismissed": false,
    });
    let delivered = s
        .host
        .invoke("acp-other::harness::answer", answer)
        .await
        .unwrap();
    assert_eq!(delivered, json!({"delivered": true}));
    eventually("the agent got the answer", || async {
        s.log()
            .iter()
            .any(|f| f["id"] == "perm-1" && f["result"]["outcome"]["optionId"] == "allow")
    })
    .await;
    let cancel = json!({"session_id": "s1", "turn_id": "t2"});
    let cancelling = s
        .host
        .invoke("acp-other::harness::cancel", cancel)
        .await
        .unwrap();
    assert_eq!(cancelling, json!({"cancelling": true}));
    assert_eq!(s.completed("s1", "t2").await["status"], "cancelled");
}

#[tokio::test]
async fn a_release_that_is_late_or_cannot_tell_leaves_the_chat_as_it_is() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.add_agent("other").await;
    let set = json!({"session_id": "s1", "id": "mode", "value": "auto"});
    s.host
        .invoke("acp-fake::harness::options::set", set)
        .await
        .unwrap();
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    turn_over(&s, "s1").await;
    let picked = s.host.state_value(OPTIONS_SCOPE, "s1").unwrap();
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();

    type Harness = fn(&Value) -> Result<Value, String>;
    // The other agent's release, asked before the chat moved here, arrives
    // now. Then one that cannot read which harness the chat runs in.
    let late: Harness = |_| Ok(json!({"meta": {"harness": "acp-fake"}}));
    let away: Harness = |_| Err("session-manager is away".into());
    for (harness, through, why) in [
        (late, "acp-other::harness::release", "another harness"),
        (away, RELEASE, "session-manager is away"),
    ] {
        s.host.answer_with("session::get", harness);
        let asked = s.host.invoke(through, json!({"session_id": "s1"}));
        let refused = asked.await.unwrap_err();
        assert!(refused.contains(why), "{refused}");
        assert_eq!(live_sessions(&s).await, 1);
        assert_eq!(s.host.state_value(SESSION_SCOPE, "s1").unwrap(), row);
        assert_eq!(s.host.state_value(OPTIONS_SCOPE, "s1").unwrap(), picked);
    }
}

#[tokio::test]
async fn a_release_keeps_what_the_chat_picked_after_it_began() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let pick = |value: &str| {
        let set = json!({"session_id": "s1", "id": "mode", "value": value});
        s.host.invoke("acp-fake::harness::options::set", set)
    };
    pick("auto").await.unwrap();

    // One that outlived its caller gets to the options after the chat, back
    // with this agent, picked again.
    let slow = Duration::from_millis(600);
    s.host.delay_state("state::get", SESSION_SCOPE, slow, 1);
    let release = s.host.invoke(RELEASE, json!({"session_id": "s1"}));
    let (released, _) = tokio::join!(release, async {
        tokio::time::sleep(slow / 3).await;
        pick("default").await.unwrap()
    });
    assert_eq!(
        released.unwrap(),
        json!({"status": "released", "asks": true})
    );
    let stored = s.host.state_value(OPTIONS_SCOPE, "s1").unwrap();
    assert_eq!(stored["values"], json!({"mode": "default"}), "{stored}");
}

#[tokio::test]
async fn a_release_that_stalled_leaves_what_the_chat_picked_in_its_next_harness() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.add_agent("other").await;

    // It was let in while the chat ran here, and reads the chat's options
    // only after the chat moved to the other agent and picked there.
    let slow = Duration::from_millis(600);
    (s.host).delay_state("acp-client::state::get", OPTIONS_SCOPE, slow, 1);
    let release = s.host.invoke(RELEASE, json!({"session_id": "s1"}));
    let (released, _) = tokio::join!(release, async {
        tokio::time::sleep(slow / 3).await;
        let there = json!({"meta": {"harness": "acp-other"}});
        s.host.answer("session::get", there);
        let set = json!({"session_id": "s1", "id": "mode", "value": "auto"});
        let picked = s.host.invoke("acp-other::harness::options::set", set);
        picked.await.unwrap()
    });
    assert_eq!(
        released.unwrap(),
        json!({"status": "released", "asks": true})
    );
    let stored = s.host.state_value(OPTIONS_SCOPE, "s1").unwrap();
    assert_eq!(stored["values"], json!({"mode": "auto"}), "{stored}");
}

#[tokio::test]
async fn a_release_that_cannot_read_the_harness_again_empties_only_its_own_agents_options() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.add_agent("other").await;
    // Another agent's record may be what the chat picked in its next
    // harness; this agent's own cannot be.
    for (agent, left) in [("fake", json!({})), ("other", json!({"mode": "auto"}))] {
        s.host.answer_with("session::get", |_| Ok(json!({})));
        let set = json!({"session_id": agent, "id": "mode", "value": "auto"});
        let id = format!("acp-{agent}::harness::options::set");
        s.host.invoke(&id, set).await.unwrap();

        // Read once to let the release in; the agent session has ended by
        // the second read, so the release is not refused there.
        let reads = AtomicU32::new(0);
        s.host.answer_with("session::get", move |_| {
            match reads.fetch_add(1, Ordering::SeqCst) {
                0 => Ok(json!({})),
                _ => Err("session-manager is away".into()),
            }
        });
        assert_eq!(
            release(&s, agent).await,
            json!({"status": "released", "asks": true})
        );
        let stored = s.host.state_value(OPTIONS_SCOPE, agent).unwrap();
        assert_eq!(stored["values"], left, "{stored}");
    }
}

#[tokio::test]
async fn release_clears_the_options_and_keeps_the_chat_asking() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let set = json!({"session_id": "s1", "id": "mode", "value": "auto"});
    s.host
        .invoke("acp-fake::harness::options::set", set)
        .await
        .unwrap();

    assert_eq!(
        release(&s, "s1").await,
        json!({"status": "released", "asks": true})
    );
    let stored = s.host.state_value(OPTIONS_SCOPE, "s1").unwrap();
    assert_eq!(
        stored,
        json!({"session_id": "s1", "agent": "fake", "rev": 2, "values": {}, "waiting": [], "picks": [], "asks": true,
            "asks_on_full": true})
    );
    let get = json!({"session_id": "s1"});
    let view = s
        .host
        .invoke("acp-fake::harness::options::get", get)
        .await
        .unwrap();
    assert_eq!(
        (&view["chosen"], &view["asks"], &view["rev"]),
        (&json!(true), &json!(true), &json!(2))
    );
    assert_eq!(view["options"][0]["value"], "default");
    let told = || {
        let calls = s.host.calls().into_iter();
        let told = calls.filter(|(id, _)| id == "acp-fake::harness::options::on-changed");
        told.map(|(_, view)| view).collect::<Vec<Value>>()
    };
    eventually("on-changed told the release", || async {
        told()
            .iter()
            .any(|v| v["rev"] == 2 && v["session_id"] == "s1")
    })
    .await;

    // Back on the same agent, the chat starts from the settings, and asks.
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(logged(&s, "session/set_config_option").is_empty());

    // An agent no longer configured is not told; a chat with none gets none.
    let gone = json!({"session_id": "s2", "agent": "gone", "rev": 3, "values": {"mode": "plan"},
        "waiting": [], "picks": ["mode"]});
    s.host.set_state_value(OPTIONS_SCOPE, "s2", gone);
    assert_eq!(
        release(&s, "s2").await,
        json!({"status": "released", "asks": true})
    );
    let stored = s.host.state_value(OPTIONS_SCOPE, "s2").unwrap();
    assert_eq!((&stored["rev"], &stored["values"]), (&json!(4), &json!({})));
    assert_eq!(
        release(&s, "s3").await,
        json!({"status": "released", "asks": false})
    );
    assert_eq!(s.host.state_value(OPTIONS_SCOPE, "s3"), None);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let calls = s.host.calls();
    assert!(!calls.iter().any(|(id, _)| id.starts_with("acp-gone::")));
}

/// For the harness: whether something picked here is stricter than the
/// chat's permission mode.
#[tokio::test]
async fn release_says_whether_the_chat_asked_more_than_its_mode() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let mode = |mode: &str| {
        let settings = json!({"settings": {"mode": mode}, "source": "stored"});
        s.host.answer("approval::get-settings", settings);
    };
    let record = |session: &str, more: Value| {
        let mut record = json!({"session_id": session, "agent": "fake", "rev": 1, "values": {},
            "waiting": [], "picks": []});
        for (key, value) in more.as_object().unwrap() {
            record[key] = value.clone();
        }
        s.host.set_state_value(OPTIONS_SCOPE, session, record);
    };
    record("none", json!({}));
    record(
        "read",
        json!({"values": {"mode": "read-only"}, "picks": ["mode"]}),
    );
    record(
        "full",
        json!({"values": {"mode": "agent-full-access"}, "picks": ["mode"]}),
    );
    record("kept", json!({"asks": true}));
    record("lifted", json!({"asks": true, "follow_chat_mode": true}));
    record("held", json!({"asks": true, "follow_chat_mode": true}));
    mode("full");
    for (session, asks) in [
        ("none", false),
        ("read", true),
        ("full", false),
        ("kept", true),
        ("lifted", false),
    ] {
        let answer = release(&s, session).await;
        assert_eq!(
            answer,
            json!({"status": "released", "asks": asks}),
            "{session}"
        );
    }
    mode("manual");
    assert_eq!(release(&s, "held").await["asks"], true);
    // What a handover left goes on to the chat's next agent.
    let stored = s.host.state_value(OPTIONS_SCOPE, "held").unwrap();
    assert_eq!(
        (&stored["asks"], &stored["follow_chat_mode"]),
        (&json!(true), &json!(true))
    );
}
