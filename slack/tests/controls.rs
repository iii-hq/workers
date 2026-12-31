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
use slack::types::{AgentMessage, ApprovalCallback, InteractionPayload};
use slack::{approvals, dispatch, kv, progress, turn};
use support::standin::{self, Response, StandIn, fetch};

struct World {
    deps: Deps,
    slack: StandIn,
    /// What the other workers were asked, as `(function, payload)`.
    asked: Arc<Mutex<Vec<(String, Value)>>>,
    _engine: fake_engine::FakeEngine,
}

/// What goes wrong in the engine.
#[derive(Default, Clone, Copy)]
struct Faults {
    /// A function that answers with an error.
    fails: &'static str,
    /// One that takes what it is asked and does not answer.
    busy: &'static str,
    /// The gate takes an approval, and answers this error once the card says so.
    fails_late: &'static str,
    /// By then the call is held again, with a card of its own.
    held_again: bool,
    /// The gate no longer holds the call.
    gone: bool,
    /// What it holds is a later hold of the same call.
    later: bool,
}

async fn world(fails: &'static str) -> World {
    world_where(Faults {
        fails,
        ..Faults::default()
    })
    .await
}

/// `s1` answers in the thread 1.0 of D1; `child` works for it, and `deep-1` too,
/// nine sub-agents down.
async fn world_where(faults: Faults) -> World {
    let Faults {
        fails,
        busy,
        fails_late,
        gone,
        held_again,
        later,
    } = faults;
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
    let mut taken: Option<Value> = None;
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
            "session::get" if data["session_id"].as_str().unwrap().starts_with("deep-") => {
                let depth: u32 = data["session_id"].as_str().unwrap()[5..].parse().unwrap();
                let parent = match depth {
                    9 => "s1".to_string(),
                    _ => format!("deep-{}", depth + 1),
                };
                json!({ "meta": { "metadata": { "parent_session_id": parent } } })
            }
            "session::get" if data["session_id"] == "child" => {
                json!({ "meta": { "metadata": { "parent_session_id": "s1" } } })
            }
            "harness::stop" => json!({ "stopping": true }),
            "approval::get-pending" if gone => json!({ "pending": null }),
            "approval::get-pending" => json!({ "pending": {
                "approved": !busy.is_empty() || taken.is_some(),
                "pending_at": if later { 2 } else { 1 } } }),
            "approval::resolve" if later => json!({ "resolved": false }),
            _ => Value::Null,
        };
        if !function.starts_with("state::") && !function.starts_with("engine::") {
            seen.lock().unwrap().push((function.clone(), data));
        }
        if function == busy {
            return Vec::new();
        }
        let mut answers = Vec::new();
        if !fails_late.is_empty() && function == "approval::resolve" {
            taken = Some(message["invocation_id"].clone());
            return answers;
        }
        // The card was settled: now the approval fails.
        if function == "state::delete"
            && let Some(id) = taken.take()
        {
            if held_again {
                let later = json!({ "session_id": "s1", "function_call_id": "c1",
                    "function_id": "shell::exec", "channel": "D1", "message_ts": "10.0" });
                state.insert("cb:c1".into(), later);
            }
            answers.push(json!({ "type": "invocationresult", "invocation_id": id,
                "function_id": "approval::resolve",
                "error": { "code": "E", "message": fails_late } }));
        }
        let mut answer = json!({ "type": "invocationresult",
            "invocation_id": message["invocation_id"], "function_id": function });
        if function == fails {
            answer["error"] = json!({ "code": "E", "message": "not pending" });
        } else {
            answer["result"] = result;
        }
        answers.push(answer);
        answers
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
            "function_id": "shell::exec", "pending_at": 1,
            "arguments_excerpt": { "command": "echo `hi` <!channel>" } });
        approvals::ask(&self.deps, &serde_json::from_value(rec).unwrap())
            .await
            .unwrap();
    }

    async fn click(&self, action: &str) {
        self.click_on("9.9", action).await;
    }

    async fn click_on(&self, message_ts: &str, action: &str) {
        let payload: InteractionPayload = serde_json::from_value(json!({
            "type": "block_actions", "user": { "id": "U2" }, "channel": { "id": "D1" },
            "message": { "ts": message_ts },
            "actions": [{ "action_id": action, "value": "c1" }] }))
        .unwrap();
        dispatch::process_interaction(&self.deps, payload).await;
    }

    /// How often `function` was called.
    fn times(&self, function: &str) -> usize {
        self.asked().iter().filter(|(f, _)| f == function).count()
    }

    /// The words of each status the thread showed; `Null` for a cleared one.
    fn shown(&self) -> Vec<Value> {
        let said = self.said().into_iter();
        said.filter(|(method, _)| method == "assistant.threads.setStatus")
            .map(|(_, sent)| sent["loading_messages"][0].clone())
            .collect()
    }

    /// A message in the thread 1.0 of a channel, without a mention.
    async fn overheard(&self, text: &str) {
        let event = json!({ "event_id": text, "team_id": "T1", "event": { "type": "message",
            "channel": "D1", "channel_type": "channel", "user": "U1", "text": text,
            "ts": "5.0", "thread_ts": "1.0" } });
        dispatch::process_event(&self.deps, serde_json::from_value(event).unwrap()).await;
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
        assert_eq!(asked[0].1["pending_at"], 1, "the hold on the card");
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
    let busy = "approval::resolve";
    let world = world_where(Faults {
        busy,
        ..Faults::default()
    })
    .await;
    world.hold("s1").await;
    let clicked = tokio::time::timeout(Duration::from_secs(2), world.click("slack_approve"));
    assert!(
        clicked.await.is_err(),
        "the decision is followed to its end"
    );
    let said = world.said();
    let update = said.iter().find(|(m, _)| m == "chat.update").unwrap();
    assert_eq!(foot(&update.1)["elements"][0]["text"], "Approved by <@U2>");
    assert!(said.iter().all(|(m, _)| m != "chat.postEphemeral"));
    // Stopped later, the call did run: the card keeps what it says.
    world.resolved("aborted").await;
    assert_eq!(world.said().len(), said.len());
}

#[tokio::test]
async fn an_approval_that_fails_later_gives_the_buttons_back() {
    let world = world_where(Faults {
        fails_late: "the harness is away",
        ..Faults::default()
    })
    .await;
    world.hold("s1").await;
    world.click("slack_approve").await;
    let said = world.said();
    let said: Vec<_> = said.iter().map(|(m, sent)| (m.as_str(), sent)).collect();
    let [_, (_, approved), (_, back), (told, _)] = said[..] else {
        panic!("{said:?}");
    };
    assert_eq!(foot(approved)["elements"][0]["text"], "Approved by <@U2>");
    assert_eq!(foot(back)["type"], "actions");
    assert_eq!(told, "chat.postEphemeral");
    world.click("slack_reject").await;
    assert_eq!(world.times("approval::resolve"), 2, "the buttons work");
}

#[tokio::test]
async fn an_approval_that_fails_later_leaves_the_card_of_a_later_hold() {
    let world = world_where(Faults {
        fails_late: "the harness is away",
        held_again: true,
        ..Faults::default()
    })
    .await;
    world.hold("s1").await;
    world.click("slack_approve").await;
    assert_eq!(
        world.said().len(),
        2,
        "the old card stays as it was settled"
    );
    world.click_on("10.0", "slack_reject").await;
    assert_eq!(world.times("approval::resolve"), 2, "the new one decides");
}

/// The gate gives up waiting before a long call is over.
#[tokio::test]
async fn an_approved_call_the_gate_stops_waiting_for_stays_approved() {
    let world = world_where(Faults {
        fails_late: "harness::function::resolve failed: invocation timed out",
        ..Faults::default()
    })
    .await;
    world.hold("s1").await;
    world.click("slack_approve").await;
    // The gate lets go of the call only when the turn ends.
    world.resolved("aborted").await;
    let said = world.said();
    assert_eq!((said.len(), said[1].0.as_str()), (2, "chat.update"));
    let text = &foot(&said[1].1)["elements"][0]["text"];
    assert_eq!(text, "Approved by <@U2>");
}

/// Its turn ended while the decision was on its way, so no event comes for it.
#[tokio::test]
async fn a_decision_on_a_call_that_is_gone_takes_the_buttons_away() {
    let fails = "approval::resolve";
    let world = world_where(Faults {
        fails,
        gone: true,
        ..Faults::default()
    })
    .await;
    world.hold("s1").await;
    world.click("slack_approve").await;
    let said = world.said();
    assert_eq!((said.len(), said[1].0.as_str()), (2, "chat.update"));
    let text = &foot(&said[1].1)["elements"][0]["text"];
    assert_eq!(text, "No longer waiting");
}

/// Somebody approved it elsewhere, and it runs.
#[tokio::test]
async fn a_rejection_that_comes_second_does_not_say_rejected() {
    let world = world_where(Faults {
        busy: "approval::resolve",
        ..Faults::default()
    })
    .await;
    world.hold("s1").await;
    let clicked = tokio::time::timeout(Duration::from_secs(2), world.click("slack_reject"));
    assert!(clicked.await.is_err());
    assert_eq!(world.said().len(), 1, "only the card");
}

#[tokio::test]
async fn a_late_click_on_an_old_card_decides_nothing() {
    let world = world("").await;
    world.hold("s1").await;
    world.click_on("1.1", "slack_approve").await;
    assert_eq!(
        (world.times("approval::resolve"), world.said().len()),
        (0, 1)
    );
    world.click("slack_approve").await;
    assert_eq!(world.times("approval::resolve"), 1);
}

/// The gate answers that the click counted for nothing, or not in time.
#[tokio::test]
async fn a_click_for_an_earlier_hold_allows_nothing_for_later() {
    for busy in ["approval::resolve", ""] {
        let world = world_where(Faults {
            busy,
            later: true,
            ..Faults::default()
        })
        .await;
        world.hold("s1").await;
        let click = world.click("slack_approve_always");
        let _ = tokio::time::timeout(Duration::from_secs(2), click).await;
        assert_eq!(world.times("approval::resolve"), 1);
        assert_eq!(world.times("approval::approve-always"), 0);
        let said: Vec<_> = world.said().into_iter().skip(1).collect();
        match &said[..] {
            [] => assert_eq!(busy, "approval::resolve", "nothing to say yet"),
            [(method, card)] if method == "chat.update" => {
                assert_eq!(foot(card)["elements"][0]["text"], "No longer waiting");
            }
            other => panic!("{busy}: {other:?}"),
        }
    }
}

/// A call can be held again, for a folder, under the same id.
#[tokio::test]
async fn a_settled_card_leaves_the_buttons_of_a_later_one() {
    let world = world("").await;
    let card = |ts: &str| -> ApprovalCallback {
        let card = json!({ "session_id": "s1", "function_call_id": "c1",
            "function_id": "shell::exec", "channel": "D1", "message_ts": ts });
        serde_json::from_value(card).unwrap()
    };
    kv::store_approval_cb(&world.deps, "c1", &card("2.0"))
        .await
        .unwrap();
    kv::delete_approval_cb(&world.deps, "c1", &card("1.0")).await;
    assert!(kv::load_approval_cb(&world.deps, "c1").await.is_some());
    // This one was kept by a version that did not keep the question.
    world.resolved("deny").await;
    let update = &world.said()[0].1;
    assert_eq!(update["blocks"][0]["text"]["text"], "*Run `shell::exec`?*");
    assert!(kv::load_approval_cb(&world.deps, "c1").await.is_none());
}

#[tokio::test]
async fn a_stop_that_waits_for_the_call_is_a_stop() {
    let busy = "harness::stop";
    let world = world_where(Faults {
        busy,
        ..Faults::default()
    })
    .await;
    running(&world, "s1");
    world.write("1.0", "stop").await;
    assert_eq!(world.said()[0].0, "reactions.add");
}

#[tokio::test]
async fn a_stop_that_fails_says_so() {
    let world = world("harness::stop").await;
    running(&world, "s1");
    world.write("1.0", "stop").await;
    let text = world.said()[0].1["text"].clone();
    assert_eq!(text, "The stop did not go through. Please try again.");
}

/// In a channel: only the word, and only in a thread where a turn runs.
#[tokio::test]
async fn a_running_turn_is_stopped_without_a_mention() {
    let world = world("").await;
    world.overheard("para").await;
    assert_eq!(world.said().len(), 0, "a word for the people of the thread");
    running(&world, "child");
    world.overheard("para tudo").await;
    assert_eq!(world.times("harness::stop"), 0);
    world.overheard("Para!").await;
    let stop = world.asked().pop().unwrap();
    assert_eq!(
        stop,
        ("harness::stop".into(), json!({ "session_id": "s1" }))
    );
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
    let always = world.times("approval::approve-always");
    assert_eq!(always, 0, "and nothing is allowed for later");
    world.click("slack_reject").await;
    assert_eq!(
        world.times("approval::resolve"),
        2,
        "the buttons still work"
    );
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
    for session in ["child", "deep-1"] {
        let world = world("").await;
        running(&world, "s1");
        let step = [call(json!({ "description": "Asking a sub-agent" }))];
        progress::on_message(&world.deps, "s1", "e1", &message(json!(step), 200)).await;
        world.hold(session).await;
        assert_eq!(world.said()[1].1["thread_ts"], "1.0");
        world.click("slack_approve").await;
        let resolve = world
            .asked()
            .into_iter()
            .find(|(f, _)| f == "approval::resolve");
        assert_eq!(resolve.unwrap().1["session_id"], session);
        // The step the card interrupted goes on.
        assert_eq!(world.shown(), ["Asking a sub-agent", "Asking a sub-agent"]);
    }
    let world = world("").await;

    world.hold("somebody-else").await;
    let cards = world
        .said()
        .into_iter()
        .filter(|(m, _)| m == "chat.postMessage");
    assert_eq!(cards.count(), 0, "a session of no thread is not Slack's");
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
    let says = async |entry: &str, content: &Value, at: i64| {
        progress::on_message(&world.deps, "s1", entry, &message(content.clone(), at)).await;
    };
    let step = |words: &str| json!([call(json!({ "description": words, "payload": {} }))]);
    let reading = step("Reading the pull requests");
    // No turn runs, or the message is older than it: a replay.
    says("e1", &reading, 200).await;
    running(&world, "s1");
    says("e0", &reading, 99).await;
    assert_eq!(world.said().len(), 0);

    // Words still being written, then whole, then the same again.
    let partial = json!([call(json!({ "description": "Read", "_partial": true }))]);
    for content in [&partial, &reading, &reading] {
        says("e1", content, 200).await;
    }
    assert_eq!(world.shown(), ["Reading the pull requests"]);
    // The bot's own bookkeeping is no step.
    let title = json!([{ "type": "function_call", "id": "f",
        "function_id": "harness::set-description", "arguments": { "description": "PRs" } }]);
    says("e2", &title, 210).await;
    // The same words for another call are another step; an old one does not come back.
    says("e3", &reading, 220).await;
    says("e4", &step("Counting them"), 230).await;
    says("e3", &reading, 220).await;
    let all = [
        "Reading the pull requests",
        "Reading the pull requests",
        "Counting them",
    ];
    assert_eq!(world.shown(), all);

    // Words to the person end a step, but not one that began after them.
    let words = json!([{ "type": "text", "text": "There are three." }]);
    let paused = || world.deps.runtime.steps.get("s1").unwrap().paused;
    says("e2", &words, 210).await;
    assert!(!paused());
    says("e5", &words, 240).await;
    assert!(paused());

    progress::clear(&world.deps, "s1").await;
    let last = world.said().pop().unwrap().1;
    assert_eq!(
        (&last["status"], &last["thread_ts"]),
        (&json!(""), &json!("1.0"))
    );
    assert!(world.deps.runtime.steps.is_empty());
    assert!(
        world.deps.runtime.stream_locks.is_empty(),
        "no lock is left behind"
    );
}
