//! What a person decides from the thread: the approval of a held call, and
//! stopping a turn; and what the thread shows of a turn's steps. A fake engine
//! keeps the state and answers for the other workers.

#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;
mod support;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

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
    let Faults { fails, busy } = faults;
    let slack = standin::start(|r| {
        Response::json(match r.path.as_str() {
            "/api/auth.test" => json!({ "ok": true, "user_id": "UBOT", "team_id": "T1" }),
            "/api/conversations.info" => {
                json!({ "ok": true, "channel": { "id": "D9", "user": "U9" } })
            }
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
            "harness::send" => json!({ "session_id": "s1", "turn_id": "t2" }),
            "router::models::list" => {
                json!({ "models": [{ "id": "m", "provider": "p" }] })
            }
            _ => Value::Null,
        };
        // Where the channel posts is asked before every decision; nobody says here.
        let aside = ["state::", "engine::", "control-plane::"];
        if !aside.iter().any(|of| function.starts_with(of)) {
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

    /// The messages the harness was sent.
    fn sends(&self) -> Vec<Value> {
        let asked = self.asked().into_iter();
        let sends = asked.filter(|(function, _)| function == "harness::send");
        sends.map(|(_, sent)| sent).collect()
    }

    async fn state(&self, set: Value) {
        let request = iii_sdk::CallRequest {
            function_id: "state::set".into(),
            payload: set,
            action: None,
            timeout_ms: Some(1_000),
        };
        self.deps.iii.call(request).await.unwrap();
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

    /// A message in the thread 1.0 of a channel, without a mention. Each has a time
    /// of its own, which says whether it was handled already.
    async fn overheard(&self, text: &str) {
        static SAID: AtomicU32 = AtomicU32::new(1);
        let ts = format!("6.{}", SAID.fetch_add(1, Ordering::Relaxed));
        let event = json!({ "event_id": text, "team_id": "T1", "event": { "type": "message",
            "channel": "D1", "channel_type": "channel", "user": "U1", "text": text,
            "ts": ts, "thread_ts": "1.0" } });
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
        let shown = &card.1["blocks"][0]["elements"][1];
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
        assert_eq!(update.1["blocks"][0], card.1["blocks"][0], "the call stays");

        // The event of that decision, and a late second click, change nothing.
        let before = world.said().len();
        world.resolved(decision).await;
        world.click("slack_reject").await;
        assert_eq!((world.said().len(), world.asked().len()), (before, 1));
    }
}

#[tokio::test]
async fn a_late_click_on_an_old_card_decides_nothing() {
    let world = world("").await;
    world.hold("s1").await;
    world.click_on("1.1", "slack_approve").await;
    assert_eq!(world.times("approval::resolve"), 0);
    let (method, old) = world.said().pop().unwrap();
    assert_eq!(
        (method.as_str(), &old["ts"]),
        ("chat.update", &json!("1.1"))
    );
    assert_eq!(old["blocks"], json!([]), "it asks for nothing any more");
    world.click("slack_approve").await;
    assert_eq!(world.times("approval::resolve"), 1);
}

/// One posted by a version that did not keep what the card shows.
#[tokio::test]
async fn a_card_of_before_still_says_what_it_was_for() {
    let world = world("").await;
    let card = json!({ "session_id": "s1", "function_call_id": "c1",
        "function_id": "shell::exec", "channel": "D1", "message_ts": "2.0" });
    let card: ApprovalCallback = serde_json::from_value(card).unwrap();
    kv::store_approval_cb(&world.deps, "c1", &card)
        .await
        .unwrap();
    world.resolved("deny").await;
    let update = &world.said()[0].1;
    let call = &update["blocks"][0]["elements"];
    assert_eq!(call[0]["elements"][0]["text"], "Run shell::exec?");
    assert_eq!(call.as_array().unwrap().len(), 1, "it kept no arguments");
    let left = kv::load_approval_cb(&world.deps, "c1").await.unwrap();
    assert!(left.is_none());
}

/// The gate's line is the whole question; the arguments come under it only when
/// it does not tell all of the call.
#[tokio::test]
async fn the_card_is_the_gates_line_and_the_rest_only_when_it_is_cut() {
    let line = "Delete shop/<!channel>/dist, with everything in it";
    for (cut, every_time) in [(false, false), (true, true)] {
        let world = world("").await;
        let rec = json!({ "session_id": "s1", "function_call_id": "c1",
            "function_id": "shell::fs::rm", "arguments_excerpt": { "path": "dist" },
            "words": line, "words_cut": cut, "every_time": every_time });
        approvals::ask(&world.deps, &serde_json::from_value(rec).unwrap())
            .await
            .unwrap();
        let card = world.said().remove(0).1;
        let call = card["blocks"][0]["elements"].as_array().unwrap();
        assert_eq!(call[0]["elements"][0]["text"], line);
        // What "always" is for, which the line does not name.
        assert_eq!(call[0]["elements"][2]["text"], "shell::fs::rm");
        assert_eq!(call.len(), 1 + usize::from(cut), "{card}");
        if cut {
            assert_eq!(call[1]["elements"][0]["text"], "path: dist");
        }
        // The notification reads markup: nobody is called by a path.
        let told = card["text"].as_str().unwrap();
        assert!(told.contains("&lt;!channel&gt;"), "{told}");
        let buttons = foot(&card)["elements"].as_array().unwrap();
        assert_eq!(buttons.len(), 3 - usize::from(every_time));
    }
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
        "Approved by <@U2>, and every later `shell::exec` in this thread"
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

/// The message says who wrote it, for a thread has many voices; the words alone go
/// beside it, for whoever reads what the person asks.
#[tokio::test]
async fn a_message_goes_with_the_words_of_who_wrote_it_alone() {
    let world = world("").await;
    world.write("1.0", "<@UBOT> publish my commits").await;
    let sends = world.sends();
    let sent = &sends[0];
    let message = sent["message"].as_str().unwrap();
    assert!(message.starts_with("<@U1>: "), "{message}");
    assert!(message.contains("publish my commits"), "{message}");
    let words = sent["options"]["person_text"].as_str().unwrap();
    assert!(!words.contains("<@U1>") && words.ends_with("publish my commits"));
    assert!(sent["options"].get("worker_note").is_none());
    // The command goes bare, and is nobody's words.
    world.write("1.0", "/compact").await;
    let sends = world.sends();
    assert_eq!(sends[1]["message"], "/compact");
    assert!(sends[1]["options"].get("person_text").is_none());
}

/// It is this worker that asks for the answer: no word of the person's, which could
/// answer a question of the agent.
#[tokio::test]
async fn the_answer_a_turn_ended_without_is_asked_for_as_a_note() {
    let world = world("").await;
    let target = kv::session_target(&world.deps, "s1").await.unwrap();
    turn::ask_for_reply(&world.deps, "s1", "t1", &target).await;
    let sends = world.sends();
    let options = &sends[0]["options"];
    assert_eq!(options["person_text"], "");
    let note = options["worker_note"].as_str().unwrap();
    assert!(note.contains("without an answer"), "{note}");
}

/// Once somebody is known to be the person, a turn of theirs is not anybody's to stop.
#[tokio::test]
async fn only_who_may_talk_to_the_agent_stops_its_turn() {
    let world = world("").await;
    // The channel posts to the DM of U9.
    let posts_to = json!({ "scope": "slack", "key": "channel:sender", "value": "D9" });
    world.state(posts_to).await;
    running(&world, "s1");
    world.overheard("para").await;
    assert_eq!(world.times("harness::stop"), 0, "U1 is not that person");
    let cfg = WorkerConfig {
        bridge_users: vec!["U1".into()],
        ..(*world.deps.cfg().await).clone()
    };
    *world.deps.config.write().await = Arc::new(cfg);
    world.overheard("para!").await;
    assert_eq!(world.times("harness::stop"), 1);
}

/// Its thread shows nothing more: the step's status is not sent there again.
#[tokio::test]
async fn a_session_whose_thread_is_left_keeps_no_step() {
    let world = world("").await;
    running(&world, "s1");
    let step = [call(json!({ "description": "Reading" }))];
    progress::on_message(&world.deps, "s1", "e1", &message(json!(step), 200)).await;
    assert_eq!(world.deps.runtime.steps.len(), 1);
    slack::stream::forget(&world.deps, "s1").await;
    assert!(world.deps.runtime.steps.is_empty());
}
