//! `harness::restart::preview` over the foreign-turn mock of
//! `ext_turn_tests.rs`: `s1` runs in iii's own loop, `f1` in another harness.
use super::*;
use crate::functions::ext_turn;
use crate::functions::ext_turn::tests::Stack;
use serde_json::Value;

/// `s1` at work in iii's own loop with `calls`, `f1` at work in `acp-x` of the
/// worker `acp-client`.
async fn stack(calls: Value, outlives_restart: bool) -> Stack {
    let stack = Stack::new().await;
    {
        let mut data = stack.data.lock().unwrap();
        data.working = true;
        data.describe.insert(
            "acp-x".into(),
            json!({ "id": "acp-x", "name": "Codex", "worker": "acp-client", "state": "ready",
                "capabilities": { "outlives_restart": outlives_restart } }),
        );
        for (id, title) in [("s1", "Fix the login form"), ("f1", "Read the logs")] {
            data.sessions
                .insert(id.into(), json!({ "session_id": id, "title": title }));
        }
        data.state.insert(
            (crate::state::TURN_SCOPE.into(), "s1".into()),
            json!({ "session_id": "s1", "turn_id": "t1", "status": "running", "step": 1,
                "turn_count": 1, "depth": 0, "calls": calls, "created_at": 1, "updated_at": 1,
                "options": { "model": "m", "provider": "anthropic", "max_turns": 16 } }),
        );
        data.state.insert(
            (ext_turn::SCOPE.into(), "f1".into()),
            json!({ "session_id": "f1", "turn_id": "t2", "harness": "acp-x", "namespace": "acp-x",
                "name": "Codex", "worker": "acp-client", "status": "running", "started_at": 1 }),
        );
        data.owners.insert("shell::exec".into(), "ide".into());
        data.terminals = vec![json!({}), json!({})];
        data.jobs = json!([
            { "id": "j1", "status": "running" },
            { "id": "j2", "status": "finished" },
        ]);
    }
    stack
        .with_registry(&["acp-x::harness::describe", "acp-x::harness::turn"])
        .await
}

fn running_command() -> Value {
    json!({ "c1": { "state": "dispatched", "function_id": "shell::exec" },
        "c0": { "state": "done", "function_id": "shell::exec" } })
}

/// Changes the stored turn of `s1`.
fn own_turn(stack: &Stack, change: impl FnOnce(&mut Value)) {
    let key = (crate::state::TURN_SCOPE.to_string(), "s1".to_string());
    change(stack.data.lock().unwrap().state.get_mut(&key).unwrap());
}

async fn preview(stack: &Stack, workers: &[&str], stop: bool) -> PreviewResponse {
    let workers = workers.iter().map(|w| w.to_string()).collect();
    handle(&stack.deps, PreviewRequest { workers, stop })
        .await
        .unwrap()
}

/// (title, harness, effect) of each chat.
fn rows(answer: &PreviewResponse) -> Vec<(&str, &str, Effect)> {
    let row = |c| -> (&str, &str, Effect) {
        let c: &Chat = c;
        (&c.title, &c.harness, c.effect)
    };
    answer.chats.iter().map(row).collect()
}

// Prevents: an update of acp-client that ends running Codex turns without a
// word, or one that warns about chats it doesn't touch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_workers_restart_ends_its_turns_and_no_others() {
    let stack = stack(json!({}), false).await;
    let answer = preview(&stack, &["acp-client"], false).await;
    assert_eq!(rows(&answer), [("Read the logs", "Codex", Effect::Ends)]);
    assert_eq!((answer.commands, answer.unread), (0, vec![]));

    let other = preview(&stack, &["canvas"], false).await;
    assert_eq!(other, PreviewResponse::default());
    assert_eq!(
        preview(&stack, &[], false).await,
        PreviewResponse::default()
    );
}

// Prevents: a warning that Claude Code's turns end with a restart they
// survive, and a promise that they survive a stop: the harness ends the turn
// of a worker that stays away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_outlives_a_restart_does_not_outlive_a_stop() {
    let stack = stack(json!({}), true).await;
    let restart = preview(&stack, &["acp-client"], false).await;
    assert_eq!(rows(&restart), [("Read the logs", "Codex", Effect::GoesOn)]);
    let stop = preview(&stack, &["acp-client"], true).await;
    assert_eq!(rows(&stop), [("Read the logs", "Codex", Effect::Ends)]);
}

// Prevents: an update of the ide that ends commands unsaid. A command the
// agent waits for is that chat's; the finished one counts for nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_ides_restart_cuts_the_call_under_way_and_ends_background_commands() {
    let busy = stack(running_command(), false).await;
    let answer = preview(&busy, &["ide"], false).await;
    assert_eq!(
        rows(&answer),
        [("Fix the login form", "iii", Effect::CallCut)]
    );
    assert_eq!((answer.commands, answer.terminals), (1, 2));
    assert_eq!(answer.unread, []);

    // The same turn with no call under way is not reached.
    let idle = stack(
        json!({ "c0": { "state": "done", "function_id": "shell::exec" } }),
        false,
    )
    .await;
    assert_eq!(rows(&preview(&idle, &["ide"], false).await), []);
}

// Prevents: iii's own turns shown as lost with the harness, which goes on with
// them, or as safe while a worker each step needs is away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iiis_own_turns_go_on_after_the_harness_and_may_end_without_what_a_step_needs() {
    let stack = stack(json!({}), false).await;
    let own = "Fix the login form";
    let harness = preview(&stack, &["harness"], false).await;
    assert_eq!(rows(&harness), [(own, "iii", Effect::GoesOn)]);
    for worker in ["llm-router", "provider-anthropic"] {
        let answer = preview(&stack, &[worker], false).await;
        assert_eq!(rows(&answer), [(own, "iii", Effect::MayEnd)], "{worker}");
    }
    let other_provider = preview(&stack, &["provider-openai"], false).await;
    assert_eq!(rows(&other_provider), []);
    // A provider's id is not always its worker's, and a turn without one runs
    // on whichever the router picked.
    for (provider, worker) in [
        (json!("opencode_go"), "provider-opencode-go"),
        (json!(null), "provider-openai"),
    ] {
        own_turn(&stack, |turn| turn["options"]["provider"] = provider);
        let answer = preview(&stack, &[worker], false).await;
        assert_eq!(rows(&answer), [(own, "iii", Effect::MayEnd)], "{worker}");
    }
    // Everything at once: what ends comes first.
    let all = ["harness", "llm-router", "acp-client", "ide"];
    let answer = preview(&stack, &all, false).await;
    assert_eq!(
        rows(&answer),
        [
            ("Read the logs", "Codex", Effect::Ends),
            (own, "iii", Effect::GoesOn)
        ]
    );
}

// Prevents: no question before a restart of `cursor` while a chat streams one of
// its models, because the worker is not called `provider-cursor`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_providers_worker_is_the_one_that_registered_it() {
    let stack = stack(json!({}), false).await;
    let own = [("Fix the login form", "iii", Effect::MayEnd)];
    {
        let mut data = stack.data.lock().unwrap();
        for (provider, worker) in [("cursor", "cursor"), ("anthropic", "provider-anthropic")] {
            let stream = format!("provider::{provider}::stream");
            data.owners.insert(stream, worker.into());
        }
    }
    // By its own provider only, or by any when the turn does not name it.
    for (provider, reached) in [
        (json!("cursor"), vec!["cursor"]),
        (json!("anthropic"), vec!["provider-anthropic"]),
        (json!(null), vec!["cursor", "provider-anthropic"]),
        // Not registered now: its name says it.
        (json!("openai"), vec!["provider-openai"]),
    ] {
        let named = provider.clone();
        own_turn(&stack, |turn| turn["options"]["provider"] = named);
        for worker in ["cursor", "provider-anthropic", "provider-openai", "ide"] {
            let answer = preview(&stack, &[worker], false).await;
            let expected = if reached.contains(&worker) {
                &own[..]
            } else {
                &[]
            };
            assert_eq!(rows(&answer), expected, "{provider} {worker}");
        }
    }
}

// Prevents: "it goes on by itself" for a chat whose command is cut: after the
// harness's restart nobody knows how it ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_harness_restart_cuts_a_call_under_way() {
    let stack = stack(running_command(), false).await;
    let answer = preview(&stack, &["harness"], false).await;
    let own = "Fix the login form";
    assert_eq!(rows(&answer), [(own, "iii", Effect::CallCut)]);
}

// Prevents: a chat that waits on the person shown as interrupted, though its
// card and its turn are stored; its released command is one under way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_waits_is_reached_only_by_a_released_call() {
    let held = json!({ "c1": { "state": "pending", "function_id": "shell::exec" } });
    let stack = stack(held, false).await;
    own_turn(&stack, |turn| turn["status"] = json!("awaiting_functions"));
    for worker in ["harness", "session-manager", "ide"] {
        let answer = preview(&stack, &[worker], false).await;
        assert_eq!(rows(&answer), [], "{worker}");
    }
    own_turn(&stack, |turn| turn["calls"] = running_command());
    let answer = preview(&stack, &["ide"], false).await;
    let own = "Fix the login form";
    assert_eq!(rows(&answer), [(own, "iii", Effect::CallCut)]);
}

// Prevents: "nothing is interrupted" said by an answer that could not look, and
// one unreadable part that hides the others.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_could_not_be_read_is_named_and_hides_nothing_else() {
    let stack = stack(json!({}), false).await;
    stack.data.lock().unwrap().jobs = Value::Null;
    let answer = preview(&stack, &["ide", "acp-client"], false).await;
    assert_eq!(answer.unread, [Unread::Commands]);
    assert_eq!(rows(&answer), [("Read the logs", "Codex", Effect::Ends)]);

    // A turn record that doesn't parse here, in either loop.
    own_turn(&stack, |turn| *turn = json!({ "status": "running" }));
    let answer = preview(&stack, &["llm-router", "acp-client"], false).await;
    assert_eq!(answer.unread, [Unread::Chats]);
    assert_eq!(rows(&answer), [("Read the logs", "Codex", Effect::Ends)]);

    own_turn(&stack, |turn| *turn = Value::Null);
    let broken = (ext_turn::SCOPE.to_string(), "f2".to_string());
    let row = json!({ "session_id": "f2", "status": "running" });
    stack.data.lock().unwrap().state.insert(broken, row);
    let answer = preview(&stack, &["acp-client"], false).await;
    assert_eq!(answer.unread, [Unread::Chats]);
    assert_eq!(rows(&answer), [("Read the logs", "Codex", Effect::Ends)]);
}

// Prevents stopping the gate unnoticed while the next agent call needs it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_outlasts_the_approval_gates_grace_period() {
    let stack = stack(json!({}), false).await;
    let gate = ["approval-gate"];
    assert!(preview(&stack, &gate, false).await.chats.is_empty());
    assert_eq!(
        rows(&preview(&stack, &gate, true).await),
        [("Fix the login form", "iii", Effect::MayEnd)]
    );
    own_turn(&stack, |turn| turn["status"] = json!("awaiting_functions"));
    assert!(preview(&stack, &gate, true).await.chats.is_empty());
}

// Prevents losing a dev server's output and Stop button without warning.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn counts_what_a_finished_job_left_running_once() {
    let stack = stack(json!({}), false).await;
    stack.data.lock().unwrap().jobs = json!([
        {"id":"dev", "started_at_ms":1, "status":"finished"},
        {"id":"still", "started_at_ms":1, "status":"running"},
        {"id":"reused", "started_at_ms":2, "status":"finished"}
    ]);
    let record = |id, state, rev| {
        let job = json!({"id":id, "session_id":"s1", "started_at_ms":1, "state":state, "rev":rev});
        stack
            .deps
            .background
            .record_job(serde_json::from_value(job).unwrap());
    };
    for id in ["dev@1", "still", "reused"] {
        record(id, "running", 1);
    }
    assert_eq!(preview(&stack, &["ide"], false).await.commands, 2);
    record("dev@1", "exited", 2);
    assert_eq!(preview(&stack, &["ide"], true).await.commands, 1);
}
