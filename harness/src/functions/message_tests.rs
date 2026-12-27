use super::*;
use crate::types::turn::FunctionPolicy;

fn entry(value: Value) -> LoadedEntry {
    serde_json::from_value(value).unwrap()
}

fn sent(id: &str, turn_id: &str, text: &str) -> LoadedEntry {
    entry(json!({
        "entry_id": id,
        "message": {
            "role": "assistant",
            "content": [{ "type": "text", "text": text }],
            "stop_reason": "function_call",
            "native_stop_reason": ID,
            "model": "m",
            "provider": "p",
            "timestamp": 1,
        },
        "origin": { "turn_id": turn_id },
    }))
}

fn reply(id: &str, turn_id: &str, text: &str) -> LoadedEntry {
    let mut entry = sent(id, turn_id, text);
    if let Some(AgentMessage::Assistant(message)) = &mut entry.message {
        message.native_stop_reason = None;
    }
    entry
}

fn policy(allow: &[&str], deny: &[&str]) -> CompiledPolicy {
    CompiledPolicy::from(Some(&FunctionPolicy {
        allow: allow.iter().map(|s| s.to_string()).collect(),
        deny: deny.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    }))
}

#[test]
fn a_message_is_one_to_4000_characters_whatever_their_bytes() {
    assert!(check("a").is_ok());
    assert!(check(&"é".repeat(MAX_CHARS)).is_ok());
    for refused in [String::new(), " \n\t".into(), "é".repeat(MAX_CHARS + 1)] {
        assert_eq!(
            check(&refused).unwrap_err().code(),
            "harness/invalid_request"
        );
    }
}

#[test]
fn the_same_text_in_one_turn_is_one_entry() {
    assert_eq!(entry_id("t_1", "draft"), entry_id("t_1", "draft"));
    assert_ne!(entry_id("t_1", "draft"), entry_id("t_1", "draft 2"));
    assert_ne!(entry_id("t_1", "draft"), entry_id("t_2", "draft"));
}

#[test]
fn only_a_turn_whose_policy_permits_it_is_offered_the_tool() {
    let offered = tool(&policy(&["*"], &[])).unwrap();
    assert_eq!(offered.name, ID);
    // The model never sees that a session can be named.
    assert!(offered.parameters["properties"]["session_id"].is_null());
    assert!(tool(&policy(&["session::get"], &[])).is_none());
    assert!(tool(&policy(&["*"], &[ID])).is_none());
}

#[test]
fn a_turn_that_asks_the_person_first_is_offered_the_tool_unless_denied() {
    let offered = |functions: Value| {
        let functions: FunctionPolicy = serde_json::from_value(functions).unwrap();
        tool(&CompiledPolicy::from(Some(&functions))).is_some()
    };
    assert!(offered(json!({ "ask": ["*"] })));
    assert!(offered(json!({ "allow": ["*"], "ask_each": [ID] })));
    assert!(!offered(json!({ "ask": ["*"], "deny": [ID] })));
    assert!(!offered(json!({ "ask": ["session::get"] })));
    // What `kanban` and `cron` send.
    assert!(!offered(json!({ "allow": ["*"], "deny": [ID] })));
}

// Prevents: every sub-agent's report reading its whole transcript.
#[test]
fn only_a_turn_that_called_it_is_read_for_messages() {
    let turn = |calls: Value| {
        let mut turn = crate::types::turn::tests::record();
        turn.calls = serde_json::from_value(calls).unwrap();
        turn
    };
    let done = |function: &str| json!({ "state": "done", "function_id": function });
    assert!(!called_in(&turn(json!({}))));
    assert!(!called_in(&turn(json!({ "c1": done("shell::exec") }))));
    assert!(called_in(&turn(
        json!({ "c1": done("shell::exec"), "c2": done(ID) })
    )));
    // Rebuilt after a restart: which function it was is lost.
    assert!(called_in(&turn(json!({ "c1": { "state": "dispatched" } }))));
}

#[test]
fn a_turns_messages_are_its_own_and_leave_out_its_replies() {
    let entries = [
        sent("e1", "t_1", "earlier"),
        reply("e2", "t_2", "thinking out loud"),
        sent("e3", "t_2", "draft one"),
        sent("e4", "t_2", "draft two"),
        reply("e5", "t_2", "done"),
    ];
    assert_eq!(sent_by(&entries, "t_2"), ["draft one", "draft two"]);
    assert!(sent_by(&entries, "t_3").is_empty());
}

#[test]
fn a_report_keeps_the_reply_first_and_says_what_was_shown() {
    let shown = ["draft".to_string()];
    let text = with_sent(Some("Done."), &shown);
    assert!(text.starts_with("Done.\n\n"), "{text}");
    assert!(text.ends_with("\n\ndraft"), "{text}");
    assert!(with_sent(None, &shown).starts_with("(no final text)"));
}

mod engine {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use std::sync::{Arc, Mutex};
    use tokio_tungstenite::tungstenite::Message;

    struct Fixture {
        deps: Deps,
        appends: Arc<Mutex<Vec<Value>>>,
        dispatched: Arc<Mutex<Vec<Value>>>,
        server: tokio::task::JoinHandle<()>,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.deps.iii.shutdown();
            self.server.abort();
        }
    }

    /// An engine whose state holds `turns`, by scope and session.
    async fn fixture(turns: Vec<(&'static str, &'static str, Value)>) -> Fixture {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let appends = Arc::new(Mutex::new(Vec::new()));
        let dispatched = Arc::new(Mutex::new(Vec::new()));
        let (writes, calls) = (appends.clone(), dispatched.clone());
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(msg) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                    continue;
                };
                if msg["type"] != "invokefunction" || msg["invocation_id"].is_null() {
                    continue;
                }
                let data = &msg["data"];
                let result = match msg["function_id"].as_str().unwrap() {
                    "session::append" => {
                        writes.lock().unwrap().push(data.clone());
                        json!({ "entry_id": data["entry_id"] })
                    }
                    ID => {
                        calls.lock().unwrap().push(data.clone());
                        json!({ "note": SHOWN })
                    }
                    "harness::state::compare-and-set" => json!({ "swapped": true }),
                    "engine::workers::list" => json!({ "workers": [] }),
                    // Any other read is of the state: a turn record or nothing.
                    _ => turns
                        .iter()
                        .find(|(scope, key, _)| data["scope"] == *scope && data["key"] == *key)
                        .map_or(Value::Null, |(_, _, record)| record.clone()),
                };
                let reply = json!({
                    "type": "invocationresult",
                    "function_id": msg["function_id"],
                    "invocation_id": msg["invocation_id"],
                    "result": result,
                });
                if socket
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        let deps = Deps::new(
            iii.clone(),
            Arc::new(tokio::sync::RwLock::new(Arc::new(
                crate::config::WorkerConfig::default(),
            ))),
            crate::discovery::new_cell(),
            crate::skills::new_cell(),
            crate::events::TurnEvents::register(&iii),
            crate::hooks::HookRegistry::register(&iii),
        );
        Fixture {
            deps,
            appends,
            dispatched,
            server,
        }
    }

    fn foreign_turn(status: &str) -> Value {
        json!({
            "session_id": "s", "turn_id": "t_cc", "harness": "claude-code",
            "namespace": "claude-code", "name": "Claude Code", "worker": "provider-claude-code",
            "status": status, "started_at": 1, "model": "opus", "provider": "claude-code",
        })
    }

    fn request(message: &str) -> MessageRequest {
        MessageRequest {
            session_id: "s".into(),
            message: message.into(),
            call_id: Some("call_1".into()),
        }
    }

    #[tokio::test]
    async fn a_message_is_stored_as_written_in_the_running_turn_of_any_harness() {
        let scope = crate::functions::ext_turn::SCOPE;
        let fixture = fixture(vec![(scope, "s", foreign_turn("running"))]).await;
        let draft = "# Draft\n\n```rust\nfn main() {}\n```\n";

        for _ in 0..2 {
            let answer = handle(&fixture.deps, request(draft)).await.unwrap();
            assert_eq!(answer.note, SHOWN);
        }

        let appends = fixture.appends.lock().unwrap();
        // The store keeps the first of two appends with the same id.
        assert_eq!(appends[0]["entry_id"], appends[1]["entry_id"]);
        let stored = &appends[0];
        assert_eq!(stored["session_id"], "s");
        assert_eq!(
            stored["origin"],
            json!({ "turn_id": "t_cc", "call_id": "call_1" })
        );
        assert_eq!(stored["message"]["content"][0]["text"], draft);
        assert_eq!(stored["message"]["agent"], "claude-code");
        let message: AgentMessage = serde_json::from_value(stored["message"].clone()).unwrap();
        assert!(is_sent(&message));
    }

    #[tokio::test]
    async fn no_running_turn_stores_nothing() {
        let scope = crate::functions::ext_turn::SCOPE;
        for turns in [vec![], vec![(scope, "s", foreign_turn("completed"))]] {
            let fixture = fixture(turns).await;
            let error = handle(&fixture.deps, request("draft")).await.unwrap_err();
            assert_eq!(error.code(), "harness/invalid_request");
            assert!(fixture.appends.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn an_agents_call_is_stamped_over_a_forged_session_and_call() {
        let fixture = fixture(vec![]).await;
        fixture
            .deps
            .liveness
            .remember_live("child", fixture.deps.liveness.stamp());
        let options: crate::types::turn::TurnOptions =
            serde_json::from_value(json!({ "model": "m", "max_turns": 1 })).unwrap();
        let result = crate::functions::observe::invoke(
            &fixture.deps,
            &fixture.deps.engine().await,
            &policy(&["*"], &[]),
            ID,
            None,
            &json!({ "session_id": "parent", "call_id": "forged", "message": "draft" }),
            "child",
            false,
            Some(crate::functions::observe::CallerModel::from_options(&options).calling("call_7")),
        )
        .await;
        assert!(!result.is_error, "{result:?}");
        assert_eq!(
            fixture.dispatched.lock().unwrap()[0],
            json!({ "session_id": "child", "call_id": "call_7", "message": "draft" })
        );
    }
}
