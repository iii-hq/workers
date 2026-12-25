//! What a person decides from the thread: the approval of a held call, and
//! stopping a turn; and what the thread shows of a turn's steps. A fake engine
//! keeps the state and answers for the other workers.

#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;
mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use slack::WorkerConfig;
use slack::deps::{Deps, RunningTurn};
use slack::types::{AgentMessage, InteractionPayload};
use slack::{approvals, dispatch, progress, turn};
use support::standin::{self, Response, StandIn, fetch};

struct World {
    deps: Deps,
    slack: StandIn,
    /// What the other workers were asked, as `(function, payload)`.
    asked: Arc<Mutex<Vec<(String, Value)>>>,
    _engine: fake_engine::FakeEngine,
}

/// `s1` answers in the thread 1.0 of D1; `child` works for it. `fails` is a
/// function that answers with an error.
async fn world(fails: &'static str) -> World {
    world_where(fails, "").await
}

/// `busy` is a function that takes what it is asked and does not answer.
async fn world_where(fails: &'static str, busy: &'static str) -> World {
    let slack = standin::start(|r| {
        Response::json(match r.path.as_str() {
            "/api/auth.test" => json!({ "ok": true, "user_id": "UBOT", "team_id": "T1" }),
            _ => json!({ "ok": true, "ts": "9.9" }),
        })
    })
    .await;
    let asked: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let seen = asked.clone();
    let target = json!({ "team": "T1", "channel": "D1", "thread_ts": "1.0",
        "recipient_user_id": "U1" });
    let mut state = HashMap::from([
        ("session:s1:target".to_string(), target),
        ("thread:T1:D1:1.0:session".to_string(), json!("s1")),
    ]);
    let engine = fake_engine::start(move |message| {
        if message["type"] != "invokefunction" {
            return Vec::new();
        }
        let function = message["function_id"].as_str().unwrap().to_string();
        let data = message["data"].clone();
        let key = data["key"].as_str().unwrap_or_default().to_string();
        let result = match function.as_str() {
            "state::get" => state.get(&key).cloned().unwrap_or(Value::Null),
            "state::set" => state.insert(key, data["value"].clone()).unwrap_or_default(),
            "state::delete" => state.remove(&key).unwrap_or_default(),
            "session::get" if data["session_id"] == "child" => {
                json!({ "meta": { "metadata": { "parent_session_id": "s1" } } })
            }
            "harness::stop" => json!({ "stopping": true }),
            "approval::get-pending" => json!({ "pending": { "approved": !busy.is_empty() } }),
            _ => Value::Null,
        };
        if !function.starts_with("state::") && !function.starts_with("engine::") {
            seen.lock().unwrap().push((function.clone(), data));
        }
        if function == busy {
            return Vec::new();
        }
        let mut answer = json!({ "type": "invocationresult",
            "invocation_id": message["invocation_id"], "function_id": function });
        if function == fails {
            answer["error"] = json!({ "code": "E", "message": "not pending" });
        } else {
            answer["result"] = result;
        }
        vec![answer]
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let cfg = WorkerConfig {
        bot_token: "xoxb-bot".into(),
        api_base_url: format!("{}/api", slack.origin),
        ..WorkerConfig::default()
    };
    let deps = Deps::with_secret_fetch(
        iii,
        Arc::new(RwLock::new(Arc::new(cfg))),
        fetch(Arc::default()),
    );
    World {
        deps,
        slack,
        asked,
        _engine: engine,
    }
}

impl World {
    /// The calls Slack got, as `(method, arguments)`, but for who the bot is.
    fn said(&self) -> Vec<(String, Value)> {
        self.slack
            .requests()
            .iter()
            .filter(|r| !r.path.ends_with("auth.test"))
            .map(|r| {
                let method = r.path.trim_start_matches("/api/").to_string();
                let sent = serde_json::from_slice(&r.body).unwrap_or_else(|_| r.form());
                (method, sent)
            })
            .collect()
    }

    fn asked(&self) -> Vec<(String, Value)> {
        self.asked.lock().unwrap().clone()
    }

    async fn hold(&self, session: &str) {
        let rec = json!({ "session_id": session, "function_call_id": "c1",
            "function_id": "shell::exec",
            "arguments_excerpt": { "command": "echo `hi` <!channel>" } });
        approvals::ask(&self.deps, &serde_json::from_value(rec).unwrap())
            .await
            .unwrap();
    }

    async fn click(&self, action: &str) {
        let payload: InteractionPayload = serde_json::from_value(json!({
            "type": "block_actions", "user": { "id": "U2" }, "channel": { "id": "D1" },
            "message": { "ts": "9.9" },
            "actions": [{ "action_id": action, "value": "c1" }] }))
        .unwrap();
        dispatch::process_interaction(&self.deps, payload).await;
    }

    async fn resolved(&self, outcome: &str) {
        let event = json!({ "session_id": "s1", "function_call_id": "c1", "outcome": outcome });
        approvals::resolved(&self.deps, &serde_json::from_value(event).unwrap()).await;
    }

    async fn write(&self, thread_ts: &str, text: &str) {
        turn::handle_addressed(
            &self.deps,
            Some("T1"),
            "D1",
            thread_ts,
            Some("U1"),
            text,
            &[],
            "5.0",
        )
        .await
        .unwrap();
    }
}

fn foot(sent: &Value) -> &Value {
    sent["blocks"].as_array().unwrap().last().unwrap()
}

#[tokio::test]
async fn the_card_shows_what_will_run_and_then_who_let_it() {
    for (action, decision, outcome) in [
        ("slack_approve", "allow", "Approved by <@U2>"),
        ("slack_reject", "deny", "Rejected by <@U2>"),
    ] {
        let world = world("").await;
        world.hold("s1").await;
        let card = world.said().remove(0);
        assert_eq!(card.0, "chat.postMessage");
        assert_eq!(
            (&card.1["channel"], &card.1["thread_ts"]),
            (&json!("D1"), &json!("1.0"))
        );
        assert_eq!(foot(&card.1)["type"], "actions");
        // Plain text: nothing in it is markup, and nobody is notified.
        let shown = &card.1["blocks"][1]["elements"][0];
        assert_eq!(shown["type"], "rich_text_preformatted");
        assert_eq!(
            shown["elements"][0]["text"],
            "command: echo `hi` <!channel>"
        );

        world.click(action).await;
        let asked = world.asked();
        assert_eq!(asked[0].0, "approval::resolve");
        assert_eq!(asked[0].1["decision"], decision);
        assert_eq!(asked.len(), 1);
        let update = &world.said()[1];
        assert_eq!(
            (update.0.as_str(), &update.1["ts"]),
            ("chat.update", &json!("9.9"))
        );
        assert_eq!(foot(&update.1)["elements"][0]["text"], outcome);
        assert_eq!(update.1["blocks"][1], card.1["blocks"][1], "the call stays");

        // The event of that decision, and a late second click, change nothing.
        let before = world.said().len();
        world.resolved(decision).await;
        world.click("slack_reject").await;
        assert_eq!((world.said().len(), world.asked().len()), (before, 1));
    }
}

/// The gate answers when the call it let run is over.
#[tokio::test]
async fn an_approval_shows_at_once_however_long_the_call_takes() {
    let world = world_where("", "approval::resolve").await;
    world.hold("s1").await;
    let clicked = tokio::time::timeout(Duration::from_secs(3), world.click("slack_approve"));
    clicked.await.expect("the click does not wait for the call");
    let said = world.said();
    let update = said.iter().find(|(m, _)| m == "chat.update").unwrap();
    assert_eq!(foot(&update.1)["elements"][0]["text"], "Approved by <@U2>");
    assert!(said.iter().all(|(m, _)| m != "chat.postEphemeral"));
    // Stopped later, the call did run: the card keeps what it says.
    world.resolved("aborted").await;
    assert_eq!(world.said().len(), said.len());
}

#[tokio::test]
async fn a_stop_that_waits_for_the_call_is_a_stop() {
    let world = world_where("", "harness::stop").await;
    running(&world, "s1");
    world.write("1.0", "stop").await;
    assert_eq!(world.said()[0].0, "reactions.add");
}

#[tokio::test]
async fn always_covers_the_function_in_this_session() {
    let world = world("").await;
    world.hold("s1").await;
    world.click("slack_approve_always").await;
    let asked: Vec<String> = world.asked().into_iter().map(|(f, _)| f).collect();
    assert_eq!(asked, ["approval::resolve", "approval::approve-always"]);
    let text = foot(&world.said()[1].1)["elements"][0]["text"].clone();
    assert_eq!(
        text,
        "Approved by <@U2>, and every later one in this thread"
    );
}

#[tokio::test]
async fn a_decision_that_fails_keeps_the_buttons_and_tells_the_person() {
    let world = world("approval::resolve").await;
    world.hold("s1").await;
    world.click("slack_approve_always").await;
    let said = world.said();
    assert_eq!(said.len(), 2);
    assert_eq!(
        (said[1].0.as_str(), &said[1].1["user"]),
        ("chat.postEphemeral", &json!("U2"))
    );
    assert_eq!(world.asked().len(), 1, "and nothing is allowed for later");
    world.click("slack_reject").await;
    assert_eq!(world.asked().len(), 2, "the buttons still work");
}

#[tokio::test]
async fn a_call_decided_elsewhere_or_never_loses_its_buttons() {
    for (outcome, text) in [
        ("allow", "Approved outside Slack"),
        ("deny", "Rejected outside Slack"),
        ("aborted", "No longer waiting: the turn ended"),
    ] {
        let world = world("").await;
        world.hold("s1").await;
        world.resolved(outcome).await;
        let said = world.said();
        assert_eq!(said[1].0, "chat.update");
        assert_eq!(foot(&said[1].1)["elements"][0]["text"], text);
    }
}

#[tokio::test]
async fn a_sub_agents_call_is_asked_for_in_the_thread_it_works_for() {
    let world = world("").await;
    world.hold("child").await;
    assert_eq!(world.said()[0].1["thread_ts"], "1.0");
    world.click("slack_approve").await;
    let asked = world.asked();
    assert_eq!(asked.last().unwrap().1["session_id"], "child");

    world.hold("somebody-else").await;
    let cards = world
        .said()
        .into_iter()
        .filter(|(m, _)| m == "chat.postMessage");
    assert_eq!(cards.count(), 1, "a session of no thread is not Slack's");
}

fn running(world: &World, session: &str) {
    let turn = RunningTurn {
        turn_id: "t1".into(),
        started_at: 100,
    };
    world.deps.runtime.turns.insert(session.into(), turn);
}

#[tokio::test]
async fn the_word_stop_stops_the_thread_or_what_the_person_has_running() {
    // In the thread; and on its own, where it is a thread without a session.
    for thread_ts in ["1.0", "5.0"] {
        let world = world("").await;
        running(&world, "s1");
        running(&world, "somebody-else");
        world.write(thread_ts, "Para!").await;
        let stop = ("harness::stop".to_string(), json!({ "session_id": "s1" }));
        let stops: Vec<_> = world
            .asked()
            .into_iter()
            .filter(|(f, _)| f.starts_with("harness::"))
            .collect();
        assert_eq!(stops, [stop]);
        let said = world.said();
        assert_eq!((said.len(), said[0].0.as_str()), (1, "reactions.add"));
        assert_eq!(said[0].1["timestamp"], "5.0");
    }
    // Another thread of the same conversation is not this one's to stop.
    let world = world("").await;
    running(&world, "s1");
    world.write("4.0", "stop").await;
    assert!(world.asked().iter().all(|(f, _)| f != "harness::stop"));
    assert_eq!(world.said()[0].1["text"], "Nothing is running here.");
}

fn message(content: Value, timestamp: i64) -> AgentMessage {
    serde_json::from_value(json!({ "role": "assistant", "timestamp": timestamp,
        "content": content }))
    .unwrap()
}

fn call(arguments: Value) -> Value {
    json!({ "type": "function_call", "id": "f", "function_id": "agent_call",
        "arguments": arguments })
}

#[tokio::test]
async fn the_thread_shows_the_step_a_turn_is_at() {
    let world = world("").await;
    let shown = || -> Vec<Value> {
        let said = world.said().into_iter();
        said.map(|(method, sent)| {
            assert_eq!(method, "assistant.threads.setStatus");
            sent["loading_messages"][0].clone()
        })
        .collect()
    };
    let reading = json!([call(json!({ "description": "Reading the pull requests",
        "function": "github::api", "payload": {} }))]);
    // No turn runs, or the message is older than it: a replay.
    progress::on_message(&world.deps, "s1", &message(reading.clone(), 200)).await;
    running(&world, "s1");
    progress::on_message(&world.deps, "s1", &message(reading.clone(), 99)).await;
    assert!(shown().is_empty());

    // Words still being written, then whole, then the same again.
    let partial = json!([call(json!({ "description": "Read", "_partial": true }))]);
    for content in [partial, reading.clone(), reading.clone()] {
        progress::on_message(&world.deps, "s1", &message(content, 200)).await;
    }
    assert_eq!(shown(), ["Reading the pull requests"]);

    // The bot's own bookkeeping is no step; its words to the person end one.
    let title = json!([{ "type": "function_call", "id": "f",
        "function_id": "harness::set-description", "arguments": { "description": "PRs" } }]);
    progress::on_message(&world.deps, "s1", &message(title, 200)).await;
    assert_eq!(world.deps.runtime.steps.len(), 1);
    let words = json!([{ "type": "text", "text": "There are three." }]);
    progress::on_message(&world.deps, "s1", &message(words, 200)).await;
    assert!(world.deps.runtime.steps.is_empty());
    assert_eq!(shown().len(), 1);

    progress::on_message(&world.deps, "s1", &message(reading, 200)).await;
    progress::clear(&world.deps, "s1").await;
    let last = world.said().pop().unwrap().1;
    assert_eq!(
        (&last["status"], &last["thread_ts"]),
        (&json!(""), &json!("1.0"))
    );
    assert!(world.deps.runtime.steps.is_empty());
}
