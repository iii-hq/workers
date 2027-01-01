//! The device a message was written on ([`crate::sent_from`]), told to an agent
//! that keeps a conversation of its own.
use super::*;

const MAC: &str = "[This message was sent from \"Studio Mac\" (computer, macOS). \"Here\" and \
     \"this device\" in the person's words mean that device. Your tools may run on another \
     machine.]";

fn mac() -> Value {
    json!({ "device": { "name": "Studio Mac", "form": "computer" }, "system": "macOS" })
}

fn phone() -> Value {
    json!({ "device": { "form": "phone" } })
}

/// A harness that takes what goes beside a message apart from it, or not.
async fn stack(apart: bool) -> Stack {
    let functions = ["describe", "turn"].map(|name| format!("acp-fake::harness::{name}"));
    let functions: Vec<_> = functions.iter().map(String::as_str).collect();
    let stack = Stack::new().await.with_registry(&functions).await;
    foreign_session(&stack);
    let describe = json!({ "id": "acp-fake", "name": "Fake", "worker": "fake", "state": "ready",
        "capabilities": { "stop": true, "compact": true, "said": apart } });
    let mut data = stack.data.lock().unwrap();
    data.describe.insert("acp-fake".into(), describe);
    drop(data);
    stack
}

async fn send(stack: &Stack, text: &str, from: Value) -> SendResponse {
    let sent = json!({ "session_id": "s1", "message": text, "options": { "from": from } });
    handle(&stack.deps, request(sent)).await.unwrap()
}

async fn end(stack: &Stack, used: u64) {
    let turn_id = stack.record("s1").await.turn_id;
    let done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed",
        "context": { "used": used, "size": 200_000 } });
    assert!(report(&stack.deps, report_req(done)).await.unwrap().ok);
}

/// What the last turn got: its message's texts, and what goes beside it.
fn got(stack: &Stack) -> (Vec<String>, Option<String>) {
    let turn = stack.calls("acp-fake::harness::turn").pop().unwrap();
    let content = turn["message"]["content"].as_array().unwrap();
    let texts = content.iter().map(|b| b["text"].as_str().unwrap().into());
    (texts.collect(), turn["said"].as_str().map(Into::into))
}

/// Prevents: the line with every message, in the person's words, or never
/// again after the agent compacted it away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn its_agent_is_told_beside_the_message_when_the_device_changes() {
    let stack = stack(true).await;
    for (text, from, used, beside) in [
        ("/compact now", mac(), 10_000, None),
        ("one", mac(), 40_000, Some(MAC)),
        ("two", mac(), 90_000, None),
        // Its agent compacts in this turn.
        ("three", mac(), 20_000, None),
        ("four", mac(), 30_000, Some(MAC)),
    ] {
        send(&stack, text, from).await;
        let (texts, said) = got(&stack);
        assert_eq!(texts, [text], "the message is as it was written");
        assert_eq!(said.as_deref(), beside, "{text}");
        end(&stack, used).await;
    }
    send(&stack, "five", phone()).await;
    let line = got(&stack).1.unwrap();
    assert!(
        line.starts_with("[This message was sent from phone."),
        "{line}"
    );
    end(&stack, 31_000).await;
    send(&stack, "six", Value::Null).await;
    assert!(got(&stack).1.unwrap().contains("not known"));

    let entries = stack.appended("s1");
    let one = entries
        .iter()
        .find(|e| e["message"]["content"][0]["text"] == "one");
    assert_eq!(one.unwrap()["from"], mac());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_takes_nothing_beside_it_gets_it_before_the_words() {
    let stack = stack(false).await;
    send(&stack, "one", mac()).await;
    assert_eq!(got(&stack), (vec![MAC.to_string(), "one".into()], None));
    let entry = stack.appended("s1").remove(0);
    assert_eq!(entry["message"]["content"][0]["text"], "one", "not stored");
}

/// Two messages wait, from two devices.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_message_keeps_its_own_device() {
    let stack = stack(true).await;
    send(&stack, "one", mac()).await;
    assert_eq!(send(&stack, "two", phone()).await.queued, Some(true));
    assert_eq!(send(&stack, "three", mac()).await.queued, Some(true));
    end(&stack, 10).await;
    assert!(got(&stack).1.unwrap().contains("sent from phone"));
    end(&stack, 20).await;
    assert_eq!(got(&stack).1.as_deref(), Some(MAC));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_taken_into_a_running_turn_says_its_device_once() {
    let stack = super::steer::steering_harness().await;
    start(&stack, "first").await;
    let texts = || {
        let call = stack.calls("cc-steer::harness::steer").pop().unwrap();
        let content = call["message"]["content"].as_array().unwrap().clone();
        content.len()
    };
    assert_eq!(send(&stack, "second", mac()).await.merged, Some(true));
    assert_eq!(texts(), 2, "the line and the words");
    assert_eq!(send(&stack, "third", mac()).await.merged, Some(true));
    assert_eq!(texts(), 1);
}

/// Prevents: a device that was told to nobody counted as told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_never_arrived_says_it_again() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    let first = send(&stack, "one", mac()).await;
    let failed = json!({ "session_id": "s1", "turn_id": first.turn_id, "kind": "completed",
        "status": "failed", "reason": "no proxy", "undelivered": true,
        "failure": { "code": "harness.accounts_unavailable", "retryable": true } });
    report(&stack.deps, report_req(failed)).await.unwrap();
    let again = crate::accounts::RetryRequest {
        session_id: "s1".into(),
        report_to_parent: None,
    };
    crate::accounts::retry(&stack.deps, again).await.unwrap();
    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns.len(), 2);
    for turn in turns {
        assert_eq!(turn["message"]["content"][0]["text"], MAC);
        assert_eq!(turn["message"]["content"][1]["text"], "one");
    }
}

/// Prevents: an agent stopped before it read the message never told, one that
/// starts over in another folder not told either, and a line for a message its
/// own worker only reports.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_an_agent_may_not_have_read_is_said_again() {
    let stack = stack(true).await;
    send(&stack, "one", mac()).await;
    let turn_id = stack.record("s1").await.turn_id;
    let stopped = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed",
        "status": "cancelled" });
    report(&stack.deps, report_req(stopped)).await.unwrap();
    send(&stack, "two", mac()).await;
    assert_eq!(got(&stack).1.as_deref(), Some(MAC));
    end(&stack, 10).await;

    let sent = json!({ "session_id": "s1", "message": "three", "options": { "from": mac(),
        "metadata": { "fs_scope": { "root": "/elsewhere" } } } });
    handle(&stack.deps, request(sent)).await.unwrap();
    assert_eq!(got(&stack).1.as_deref(), Some(MAC));
    end(&stack, 20).await;

    let own = iii_sdk::InvocationCtx {
        function_id: "harness::send".into(),
        invocation_id: "i".into(),
        caller: Some(iii_sdk::Caller {
            worker_name: Some("fake".into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    iii_sdk::scope(own, send(&stack, "typed in its terminal", Value::Null)).await;
    assert_eq!(got(&stack).1, None);
}

/// Prevents: a device after the person said no.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switched_off_nothing_is_kept_or_told() {
    let stack = stack(true).await;
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.tell_device = false;
    crate::configuration::apply_config(&stack.deps.config, cfg).await;
    send(&stack, "one", mac()).await;
    assert_eq!(got(&stack), (vec!["one".into()], None));
    assert!(stack.appended("s1")[0].get("from").is_none());
}
