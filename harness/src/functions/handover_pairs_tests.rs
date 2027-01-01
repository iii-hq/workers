//! A chat moves from each agent to each of the others.
use super::III;
use super::tests::two_goes_its_own_way;
use crate::functions::ext_turn::tests::{SWITCH_REGISTRY, Stack, project_with, request, start};
use crate::functions::send::handle_call as send;
use crate::functions::switch::handle as switch;
use crate::functions::switch::tests::{finished_turn, iii_stack, moved_line, switch_stack};
use crate::skip_permissions::HARNESS as CLAUDE;
use serde_json::{Value, json};

const FOLLOWS: &str = "acp-fake";
const OWN: &str = "acp-two";

async fn chat(from: &str, mode: &str) -> Stack {
    let stack = if from == III {
        iii_stack(json!({})).await
    } else {
        switch_stack().await
    };
    let mut ids = SWITCH_REGISTRY.to_vec();
    ids.extend([
        "approval::get-settings",
        "approval::clear-grants",
        "approval::confirmed-move",
        "claude-code::harness::describe",
        "claude-code::harness::turn",
        "claude-code::harness::release",
        "other::harness::describe",
        "other::harness::turn",
    ]);
    let stack = stack.with_registry(&ids).await;
    two_goes_its_own_way(&stack);
    {
        let mut data = stack.data.lock().unwrap();
        data.harness = json!(from);
        data.approvals = json!({"mode": mode, "always_allow": [], "approved_always": []});
        data.release = json!({"status": "released", "asks": false});
        for (id, name) in [(CLAUDE, "Claude Code"), ("other", "Other")] {
            data.describe.insert(
                id.into(),
                json!({"id": id, "name": name, "state": "ready", "follows_chat_mode": true,
                    "capabilities": {"switch_from": true, "switch_to": true}}),
            );
        }
    }
    stack
}

async fn move_to(stack: &Stack, to: &str, yes: Value) -> Result<(), Value> {
    if !yes.is_null() {
        stack.confirm_move(to, &yes);
    }
    let req = json!({"session_id":"s1", "harness":to});
    switch(&stack.deps, serde_json::from_value(req).unwrap())
        .await
        .map(drop)
        .map_err(|error| {
            let text = error.to_string();
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        })
}

/// With the person's yes, where there is a question.
async fn leave_iii(stack: &Stack, to: &str) {
    if let Err(refused) = move_to(stack, to, Value::Null).await {
        move_to(stack, to, question(Err(refused))).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn leaving_iii_says_that_the_next_agent_asks_about_less() {
    for (mode, says) in [("manual", "Manual"), ("auto", "Auto")] {
        let stack = chat(III, mode).await;
        let refused = move_to(&stack, CLAUDE, Value::Null).await.unwrap_err();
        assert_eq!(
            refused["needs_yes"]["sentence"],
            format!("Claude Code asks you on {says} too, but not about everything iii asks about.")
        );
        assert_eq!(stack.data.lock().unwrap().harness, III);
    }
}

fn question(answer: Result<(), Value>) -> Value {
    let refused = answer.unwrap_err();
    assert_eq!(refused["reason"], "needs_yes", "{refused}");
    let id = refused["needs_yes"]["id"].clone();
    assert!(id.is_string(), "{refused}");
    refused["needs_yes"].clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_move_asks_only_when_the_new_agent_may_ask_less() {
    // Whether the switch needs a yes on Manual, Auto and Full. Claude Code tells
    // at release what it asked, and nobody is asked before it has.
    for (from, to, answers) in [
        (III, CLAUDE, [true, true, false]),
        (III, FOLLOWS, [true, true, false]),
        (III, OWN, [true, true, false]),
        (CLAUDE, III, [false, false, false]),
        (CLAUDE, FOLLOWS, [false, false, false]),
        (CLAUDE, OWN, [true, true, false]),
        (FOLLOWS, III, [false, false, false]),
        (FOLLOWS, CLAUDE, [false, false, false]),
        (FOLLOWS, OWN, [true, true, false]),
        (OWN, III, [false, false, false]),
        (OWN, CLAUDE, [false, false, false]),
        (OWN, FOLLOWS, [false, false, false]),
    ] {
        for (mode, asks) in ["manual", "auto", "full"].into_iter().zip(answers) {
            let stack = chat(from, mode).await;
            let case = format!("{from} to {to} on {mode}");
            let mut answer = move_to(&stack, to, Value::Null).await;
            let release = format!("{from}::harness::release");
            assert_eq!(answer.is_err(), asks, "{case}: {answer:?}");
            if asks {
                let yes = question(answer);
                assert_eq!(stack.data.lock().unwrap().harness, from, "{case}");
                assert!(stack.calls(&release).is_empty(), "{case}");
                answer = move_to(&stack, to, yes).await;
            }
            assert_eq!(answer, Ok(()), "{case}");
            let reads = stack.calls("approval::confirmed-move");
            if asks {
                let read = json!({"session_id":"s1", "to":to});
                let take = json!({"session_id":"s1", "to":to, "end":true});
                assert_eq!(reads, [read.clone(), read, take], "{case}");
                assert!(stack.data.lock().unwrap().move_answer.is_null());
            } else {
                assert!(reads.is_empty(), "{case}");
            }
            assert_eq!(stack.data.lock().unwrap().harness, to, "{case}");
            assert_eq!(stack.data.lock().unwrap().approvals["mode"], mode, "{case}");
            if from != III {
                assert_eq!(stack.calls(&release)[0]["moves"], true, "{case}");
            }
            if to != III {
                start(&stack, "go on").await;
                let turns = stack.calls(&format!("{to}::harness::turn"));
                let turn = &turns[0];
                assert_eq!(turn["follow_chat_mode"] == true, to != OWN, "{case}");
                assert_eq!(turn["handed_over_at"].is_number(), to == CLAUDE, "{case}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_set_to_ask_keeps_asking_when_the_chat_leaves_claude_code() {
    for to in [III, FOLLOWS, OWN] {
        for mode in ["manual", "auto", "full"] {
            let stack = chat(III, mode).await;
            let dir = tempfile::tempdir().unwrap();
            let mut cfg = (*stack.deps.cfg().await).clone();
            cfg.projects_file_path = dir.path().join("projects.json").to_string_lossy().into();
            crate::configuration::apply_config(&stack.deps.config, cfg).await;
            let project = project_with(&stack, "demo", "off").await;
            stack.data.lock().unwrap().metadata["project_id"] = json!(project);
            leave_iii(&stack, CLAUDE).await;
            finished_turn(&stack).await;
            let turns = stack.calls("claude-code::harness::turn");
            assert_eq!(
                turns[0]["skip_permissions"],
                json!({"on": false, "source": "project"})
            );
            // What provider-claude-code reports for this project at release.
            stack.data.lock().unwrap().release =
                json!({"status":"released", "asks":mode != "manual"});
            let mut answer = move_to(&stack, to, Value::Null).await;
            // One that follows the mode gets the chat on Manual. The other one
            // needs a yes, and on Auto and Full it is the one that names Manual.
            if to == OWN {
                let mut yes = question(answer);
                if mode == "auto" {
                    assert!(stack.calls("claude-code::harness::release").is_empty());
                    let again = question(move_to(&stack, to, yes.clone()).await);
                    assert_ne!(again, yes);
                    yes = again;
                }
                assert_eq!(stack.data.lock().unwrap().harness, CLAUDE);
                if mode != "manual" {
                    stack.data.lock().unwrap().release = json!({"status":"released"});
                }
                answer = move_to(&stack, to, yes).await;
            }
            assert_eq!(answer, Ok(()), "{to} on {mode}");
            assert_eq!(stack.data.lock().unwrap().harness, to);
            assert_eq!(stack.data.lock().unwrap().approvals["mode"], "manual");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stricter_pick_goes_to_iii_and_claude_code_as_manual() {
    for from in [FOLLOWS, OWN] {
        for to in [III, CLAUDE] {
            for mode in ["auto", "full"] {
                let stack = chat(from, mode).await;
                stack.data.lock().unwrap().options_view = json!({"asks_more":true});
                move_to(&stack, to, Value::Null).await.unwrap();
                assert_eq!(stack.data.lock().unwrap().approvals["mode"], "manual");
                assert!(
                    moved_line(&stack)["permissions"]
                        .as_str()
                        .unwrap()
                        .contains("Manual")
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_says_nothing_about_what_it_asked_needs_a_yes_on_full() {
    let stack = chat(FOLLOWS, "full").await;
    {
        let mut data = stack.data.lock().unwrap();
        data.options_view = json!({});
        data.release = json!({"status":"released"});
    }
    let yes = question(move_to(&stack, III, Value::Null).await);
    move_to(&stack, III, yes).await.unwrap();
    assert_eq!(stack.data.lock().unwrap().approvals["mode"], "full");

    // One that says it at release is asked there first, and then the person.
    for mode in ["auto", "full"] {
        let stack = chat(CLAUDE, mode).await;
        stack.data.lock().unwrap().release = json!({"status":"released"});
        let yes = question(move_to(&stack, III, Value::Null).await);
        assert_eq!(stack.calls("claude-code::harness::release").len(), 1);
        assert_eq!(stack.data.lock().unwrap().harness, CLAUDE);
        move_to(&stack, III, yes).await.unwrap();
        assert_eq!(stack.data.lock().unwrap().harness, III);
        assert_eq!(stack.data.lock().unwrap().approvals["mode"], mode);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_of_any_name_that_follows_the_mode_hears_it_in_copies_too() {
    let stack = chat(III, "manual").await;
    leave_iii(&stack, "other").await;
    {
        let mut data = stack.data.lock().unwrap();
        let copy = json!({"session_id":"copy", "forked_from":"s1", "harness":"other",
            "metadata":data.metadata});
        data.sessions.insert("copy".into(), copy);
    }
    finished_turn(&stack).await;
    assert_eq!(
        stack.calls("other::harness::turn")[0]["follow_chat_mode"],
        true
    );
    assert!(crate::handover::owes_mode_until_completed(&stack.deps, "copy", "other").await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pick_checks_the_destination_again_when_the_message_comes() {
    for mode in ["manual", "auto", "full"] {
        let stack = chat(III, mode).await;
        stack.data.lock().unwrap().describe.remove(OWN);
        let pick = json!({"session_id":"s1", "harness":OWN, "when":"next_message"});
        let answer = switch(&stack.deps, serde_json::from_value(pick).unwrap())
            .await
            .unwrap();
        let asked = answer.pending.unwrap().needs_yes;
        assert_eq!(asked.is_some(), mode != "full");
        two_goes_its_own_way(&stack);
        let message = request(json!({"session_id":"s1", "message":"go on", "idempotency_key":"k"}));
        let answer = send(&stack.deps, message).await;
        if mode == "full" {
            answer.unwrap();
            assert_eq!(stack.data.lock().unwrap().harness, OWN);
        } else {
            let body: Value = serde_json::from_str(&answer.unwrap_err().to_string()).unwrap();
            assert_eq!(body["reason"], "needs_yes");
            // Another agent than the one that was picked then: a question of its own.
            assert_ne!(body["needs_yes"]["id"], asked.unwrap().id);
            assert_eq!(stack.data.lock().unwrap().harness, III);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pick_for_iii_takes_the_release_into_account() {
    let message = || request(json!({"session_id":"s1", "message":"go on", "idempotency_key":"k"}));
    let pick = json!({"session_id":"s1", "harness":III, "when":"next_message",
        "model":"anthropic::opus-5"});
    let picked = async |stack: &Stack, pick: Value| {
        let answer = switch(&stack.deps, serde_json::from_value(pick).unwrap()).await;
        answer.unwrap().pending.unwrap()
    };
    // It asked for more: the chat goes to Manual with the message.
    let stack = chat(CLAUDE, "full").await;
    assert!(picked(&stack, pick.clone()).await.needs_yes.is_none());
    stack.data.lock().unwrap().release = json!({"status":"released", "asks":true});
    send(&stack.deps, message()).await.unwrap();
    assert_eq!(stack.data.lock().unwrap().harness, III);
    assert_eq!(stack.data.lock().unwrap().approvals["mode"], "manual");

    // It says nothing: the message waits for the person's yes.
    let stack = chat(CLAUDE, "full").await;
    assert!(picked(&stack, pick.clone()).await.needs_yes.is_none());
    stack.data.lock().unwrap().release = json!({"status":"released"});
    let refused = send(&stack.deps, message()).await.unwrap_err();
    let body: Value = serde_json::from_str(&refused.to_string()).unwrap();
    assert_eq!(body["reason"], "needs_yes");
    assert_eq!(stack.data.lock().unwrap().harness, CLAUDE);
    stack.confirm_move(III, &body["needs_yes"]);
    assert!(picked(&stack, pick).await.needs_yes.is_none());
    send(&stack.deps, message()).await.unwrap();
    assert_eq!(stack.data.lock().unwrap().harness, III);
    assert_eq!(stack.data.lock().unwrap().approvals["mode"], "full");
}
