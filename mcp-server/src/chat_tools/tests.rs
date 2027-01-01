use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::bus::fake::FakeBus;
use crate::testkit::Engine;

const SINK: &str = "mcp-server::observed";

async fn run(engine: &Engine, waits: &Waits, name: &str, args: Value) -> Result<Value, String> {
    let env = Env {
        bus: engine,
        waits,
        pages: &Pages::default(),
        sink: SINK,
        may: &Everything,
        max_wait_ms: MAX_WAIT_MS,
    };
    call(&env, name, &args).await.expect("a chat tool")
}

async fn once(bus: FakeBus, name: &str, args: Value) -> (Result<Value, String>, Engine) {
    let engine = Engine::new(bus);
    let answer = run(&engine, &Waits::default(), name, args).await;
    (answer, engine)
}

fn with_chat(metadata: Value) -> FakeBus {
    FakeBus::new().on("session::get", move |p| {
        Ok(json!({ "meta": {
            "session_id": p["session_id"], "title": "Watering plan", "kind": "user",
            "draft": "not sent yet", "metadata": metadata
        } }))
    })
}

#[test]
fn the_listed_tools_are_the_named_ones_and_only_read() {
    let tools = tools(MAX_WAIT_MS);
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, TOOL_NAMES);
    for tool in &tools {
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
    }
}

#[tokio::test]
async fn projects_show_folder_names_without_their_paths() {
    let bus = FakeBus::new().on("harness::projects::list", |p| {
        assert_eq!(p, json!({ "version": 2 }));
        Ok(json!({ "projects": [{
            "id": "prj_1", "name": "Garden", "color": "green",
            "folders": ["/home/ana/work/garden/", "C:\\work\\beds"], "account": { "mode": "global" }
        }] }))
    });
    let (answer, _) = once(bus, "iii_project_list", json!({})).await;
    assert_eq!(
        answer.unwrap(),
        json!({ "projects": [{ "project_id": "prj_1", "name": "Garden", "folders": ["garden", "beds"] }] })
    );
}

/// One list of three pages: `s_1`, `s_2` with `s_3`, `s_4`.
fn three_pages() -> FakeBus {
    FakeBus::new().on("session::list", |p| {
        let (ids, next): (&[&str], _) = match p["cursor"].as_str() {
            None => (&["s_1"], json!("after-s_1")),
            Some("after-s_1") => (&["s_2", "s_3"], json!("after-s_3")),
            Some("after-s_3") => (&["s_4"], Value::Null),
            other => panic!("{other:?}"),
        };
        let row = |id: &&str| {
            json!({ "session_id": id, "kind": "user", "draft": "not sent yet",
            "metadata": { "project_id": "prj_1", "fs_scope": { "root": "/home/ana" } } })
        };
        let rows: Vec<Value> = ids.iter().map(row).collect();
        Ok(json!({ "sessions": rows, "next_cursor": next }))
    })
}

#[tokio::test]
async fn a_list_asks_for_chats_of_people_only_and_shows_no_draft() {
    let args = json!({ "project_id": "prj_1", "status": "working", "limit": 1 });
    let (answer, engine) = once(three_pages(), "iii_chat_list", args).await;
    let answer = answer.unwrap();
    assert_eq!(
        answer["chats"],
        json!([{ "chat_id": "s_1", "project_id": "prj_1" }])
    );
    assert_eq!(
        engine.bus.calls()[..1],
        [(
            "session::list".to_string(),
            json!({
                "kinds": ["user"], "side_chats": false, "roots": true, "archived": "exclude",
                "limit": 1, "metadata": { "project_id": "prj_1" }, "status": "working"
            })
        )]
    );
}

#[tokio::test]
async fn a_page_is_full_and_its_cursor_names_no_chat() {
    let (engine, waits, pages) = (
        Engine::new(three_pages()),
        Waits::default(),
        Pages::default(),
    );
    // `s_3` ends the second page of the three and is not to be seen.
    let rule = Rule::new(vec![("s_3", Access::List, Answer::Hidden)]);
    let env = Env {
        bus: &engine,
        waits: &waits,
        pages: &pages,
        sink: SINK,
        may: &rule,
        max_wait_ms: MAX_WAIT_MS,
    };
    let list = async |args: Value| call(&env, "iii_chat_list", &args).await.unwrap();
    let first = list(json!({ "limit": 2 })).await.unwrap();
    let ids = |page: &Value| -> Vec<String> {
        let chats = page["chats"].as_array().unwrap().iter();
        chats
            .map(|c| c["chat_id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(ids(&first), ["s_1", "s_2"]);
    assert!(!first.to_string().contains("s_3"), "{first}");
    let next = list(json!({ "limit": 2, "cursor": first["next_cursor"] }))
        .await
        .unwrap();
    assert_eq!(ids(&next), ["s_4"]);
    assert!(next.get("next_cursor").is_none());
    // `session-manager`'s own is no cursor here.
    assert!(list(json!({ "cursor": "after-s_1" })).await.is_err());
}

#[tokio::test]
async fn a_cursor_leads_to_a_chat() {
    let list = async |hidden: &[&'static str], limit: u64| {
        let no = hidden.iter().map(|id| (*id, Access::List, Answer::Hidden));
        let rule = Rule::new(no.collect());
        let args = json!({ "limit": limit });
        let page = under(&rule, three_pages(), "iii_chat_list", args).await;
        let page = page.unwrap();
        assert!(page.get("note").is_none(), "{page}");
        let shown = page["chats"].as_array().unwrap().len();
        (shown, page["next_cursor"].is_string())
    };
    assert_eq!(list(&[], 3).await, (3, true));
    assert_eq!(list(&["s_3"], 2).await, (2, true));
    // What is left is not to be seen, so nothing is left.
    assert_eq!(list(&["s_3", "s_4"], 2).await, (2, false));
    assert_eq!(list(&["s_2", "s_3", "s_4"], 1).await, (1, false));
    assert_eq!(list(&["s_1", "s_2", "s_3", "s_4"], 1).await, (0, false));
}

#[tokio::test]
async fn wrong_arguments_are_refused_before_any_call() {
    for (name, args) in [
        ("iii_chat_list", json!({ "limit": 0 })),
        ("iii_chat_list", json!({ "limit": 51 })),
        ("iii_chat_list", json!({ "status": "busy" })),
        ("iii_chat_list", json!({ "kinds": ["automation"] })),
        ("iii_chat_read", json!({})),
        (
            "iii_chat_read",
            json!({ "chat_id": "s_1", "max_chars": 10 }),
        ),
        (
            "iii_chat_read",
            json!({ "chat_id": "s_1", "text_offset": 5 }),
        ),
        (
            "iii_chat_read",
            json!({ "chat_id": "s_1", "entry_id": "e", "before": "f" }),
        ),
        (
            "iii_chat_wait",
            json!({ "chat_id": "s_1", "wait_ms": 25_001 }),
        ),
        ("iii_chat_wait", json!({ "chat_id": " " })),
    ] {
        let (answer, engine) = once(FakeBus::new(), name, args.clone()).await;
        assert!(answer.is_err(), "{name} {args}");
        assert!(engine.bus.calls().is_empty(), "{name} {args}");
    }
}

#[tokio::test]
async fn a_side_chat_an_automation_and_a_missing_chat_answer_the_same() {
    let get = |meta: Value| FakeBus::new().on("session::get", move |_| Ok(json!({ "meta": meta })));
    let missing = FakeBus::new().on("session::get", |_| Ok(Value::Null));
    for bus in [
        missing,
        get(json!({ "kind": "automation", "metadata": {} })),
        get(json!({ "kind": "e2e", "metadata": {} })),
        get(json!({ "kind": "user", "metadata": { "side_chat_of": "s_0" } })),
        get(json!({ "kind": "user", "metadata": { "side_chat_question": "why" } })),
    ] {
        for name in ["iii_chat_read", "iii_chat_wait"] {
            // Clones of a bus share its log.
            let before = bus.calls().len();
            let (answer, engine) = once(bus.clone(), name, json!({ "chat_id": "s_1" })).await;
            assert_eq!(answer.unwrap_err(), "no chat has the id `s_1`");
            assert_eq!(
                engine.bus.calls().len(),
                before + 1,
                "nothing of it is read"
            );
        }
    }
}

#[tokio::test]
async fn a_missing_worker_is_named() {
    let (answer, _) = once(FakeBus::new(), "iii_project_list", json!({})).await;
    assert!(
        answer
            .unwrap_err()
            .contains("is the harness worker running?")
    );
    let (answer, _) = once(FakeBus::new(), "iii_chat_list", json!({})).await;
    assert!(
        answer
            .unwrap_err()
            .contains("is the session-manager worker running?")
    );
}

fn call_block(id: &str) -> Value {
    json!({ "type": "function_call", "id": id, "function_id": "agent_call", "arguments": {
        "function": "coder::update-file", "description": "Write the plan", "payload": { "key": "SECRET-ARG" }
    } })
}

fn page() -> Value {
    json!({ "messages": [
        { "entry_id": "e1", "message": { "role": "user", "timestamp": 1, "content": [
            { "type": "text", "text": "Add a plan" }, { "type": "file", "name": "beds.csv", "attachment_id": "a" }
        ] } },
        { "entry_id": "e2", "message": { "role": "assistant", "timestamp": 2, "content": [
            { "type": "thinking", "text": "SECRET-THOUGHT" }, call_block("c1")
        ] } },
        { "entry_id": "e3", "message": { "role": "function_result", "function_call_id": "c1",
            "function_id": "coder::update-file", "content": [{ "type": "text", "text": "SECRET-RESULT" }] } },
        { "entry_id": "e4", "message": { "role": "assistant", "timestamp": 3, "content": [call_block("c2"), call_block("c3")] } },
        { "entry_id": "e5", "message": { "role": "function_result", "function_call_id": "c2", "is_error": true, "content": [] } },
        { "entry_id": "e6", "message": { "role": "assistant", "timestamp": 4, "content": [{ "type": "text", "text": "Done." }] } }
    ], "has_more": true, "oldest_entry_id": "e1" })
}

#[tokio::test]
async fn reading_leaves_out_thinking_arguments_and_results() {
    let bus = with_chat(json!({})).on("session::messages-tail", |_| Ok(page()));
    let (answer, engine) = once(
        bus,
        "iii_chat_read",
        json!({ "chat_id": "s_1", "before": "e9" }),
    )
    .await;
    let answer = answer.unwrap();
    assert!(!answer.to_string().contains("SECRET"), "{answer}");
    let call = |worked: Option<bool>| {
        let mut call = json!({ "function": "coder::update-file", "description": "Write the plan" });
        if let Some(worked) = worked {
            call["worked"] = json!(worked);
        }
        call
    };
    assert_eq!(
        answer,
        json!({ "chat_id": "s_1", "title": "Watering plan", "older": "e1", "messages": [
            { "entry_id": "e1", "role": "user", "timestamp": 1, "text": "Add a plan", "files": ["beds.csv"] },
            { "entry_id": "e2", "role": "assistant", "timestamp": 2,
              "calls": [call(Some(true)), call(Some(false)), call(None)] },
            { "entry_id": "e6", "role": "assistant", "timestamp": 4, "text": "Done." }
        ] })
    );
    assert_eq!(
        engine.bus.calls()[1].1,
        json!({ "session_id": "s_1", "limit": 20, "include_custom": false,
                "include_image_data": false, "before_entry_id": "e9" })
    );
}

#[tokio::test]
async fn a_long_text_goes_on_where_it_was_cut() {
    let message = json!({ "messages": [{ "entry_id": "e1", "message": {
        "role": "assistant", "timestamp": 1, "content": [{ "type": "text", "text": "ä".repeat(450) }]
    } }] });
    let mut offset = 0;
    let mut lengths = Vec::new();
    loop {
        let message = message.clone();
        let bus = with_chat(json!({})).on("session::messages-range", move |_| Ok(message.clone()));
        let args =
            json!({ "chat_id": "s_1", "entry_id": "e1", "text_offset": offset, "max_chars": 200 });
        let (answer, _) = once(bus, "iii_chat_read", args).await;
        let row = answer.unwrap()["messages"][0].clone();
        lengths.push(row["text"].as_str().unwrap().chars().count());
        match row["next_text_offset"].as_u64() {
            Some(next) => offset = next,
            None => break,
        }
    }
    assert_eq!(lengths, [200, 200, 50]);
}

#[tokio::test]
async fn many_calls_in_a_row_are_counted() {
    let messages: Vec<Value> = (0..30)
        .map(|n| {
            json!({ "entry_id": format!("e{n}"), "message": {
            "role": "assistant", "timestamp": n, "content": [call_block(&format!("c{n}"))] } })
        })
        .collect();
    let bus = with_chat(json!({})).on("session::messages-tail", move |_| {
        Ok(json!({ "messages": messages, "has_more": false }))
    });
    let (answer, _) = once(bus, "iii_chat_read", json!({ "chat_id": "s_1" })).await;
    let rows = answer.unwrap()["messages"].clone();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["calls"].as_array().unwrap().len(), 20);
    assert_eq!(rows[0]["more_calls"], 10);
}

/// A chat whose status and waiting cards a test changes while it runs.
#[derive(Clone)]
struct Live {
    status: Arc<Mutex<Value>>,
    needs: Arc<Mutex<Value>>,
}

impl Live {
    fn new(status: Value) -> Self {
        Self {
            status: Arc::new(Mutex::new(status)),
            needs: Arc::new(Mutex::new(json!([]))),
        }
    }

    fn engine(&self, metadata: Value) -> Engine {
        let (status, needs) = (self.status.clone(), self.needs.clone());
        Engine::new(
            with_chat(metadata)
                .on("harness::status", move |p| {
                    assert_eq!(p, json!({ "session_id": "s_1", "verbose": true }));
                    Ok(status.lock().unwrap().clone())
                })
                .on("harness::needs-you::list", move |_| {
                    Ok(json!({ "items": *needs.lock().unwrap(), "revision": 1 }))
                }),
        )
    }
}

async fn state_of(status: Value) -> Value {
    let engine = Live::new(status).engine(json!({}));
    let args = json!({ "chat_id": "s_1", "wait_ms": 0 });
    let answer = run(&engine, &Waits::default(), "iii_chat_wait", args).await;
    assert!(engine.observed.lock().unwrap().is_empty());
    answer.unwrap()
}

#[tokio::test]
async fn each_end_has_its_name() {
    assert_eq!(
        state_of(json!({ "status": "completed", "result": "All beds are in." })).await,
        json!({ "state": "done", "reply": "All beds are in.", "chat_id": "s_1" })
    );
    let steps =
        json!({ "status": "completed", "result": { "beds": 3 }, "stop_reason": "max_turns" });
    assert_eq!(
        state_of(steps).await,
        json!({ "state": "done", "reply": "{\"beds\":3}", "stop_reason": "max_turns", "chat_id": "s_1" })
    );
    assert_eq!(
        state_of(json!({ "status": "cancelled" })).await["state"],
        "stopped"
    );
    let failed = state_of(json!({ "status": "failed", "result_error": "no credit" })).await;
    assert_eq!(
        failed,
        json!({ "state": "failed", "error": "no credit", "chat_id": "s_1" })
    );
    assert_eq!(state_of(Value::Null).await["state"], "idle");
    assert_eq!(
        state_of(json!({ "status": "awaiting_functions" })).await["state"],
        "still_working"
    );
}

#[tokio::test]
async fn a_turn_the_next_one_follows_is_not_the_end() {
    for status in ["completed", "cancelled", "failed"] {
        // In line, then taken from it by the turn that just ended.
        let queued = json!({ "status": status, "queued": [{ "entry_id": "q" }] });
        assert_eq!(state_of(queued).await["state"], "still_working", "{status}");
        let taken = json!({ "status": status, "observing": true });
        assert_eq!(state_of(taken).await["state"], "still_working", "{status}");
    }
    // Out of time while it waits for a sub-agent, say.
    let observes = json!({
        "status": "completed", "result": "Watching.", "observing": true, "observers": [{ "id": "o" }]
    });
    assert_eq!(
        state_of(observes).await,
        json!({ "state": "done", "reply": "Watching.", "goes_on_by_itself": true, "chat_id": "s_1" })
    );
}

#[tokio::test(start_paused = true)]
async fn a_chat_that_goes_on_by_itself_is_waited_for() {
    let live = Live::new(json!({
        "status": "completed", "result": "Watching.", "observing": true, "observers": [{ "id": "o" }]
    }));
    let status = live.status.clone();
    let (answer, took, _) = while_waiting(live.engine(json!({})), |waits| {
        *status.lock().unwrap() = json!({ "status": "completed", "result": "All in." });
        assert!(delivered(waits, "obs-1", "harness::on-turn-completed"));
    })
    .await;
    assert_eq!(
        answer,
        json!({ "state": "done", "reply": "All in.", "chat_id": "s_1" })
    );
    assert_eq!(took, Duration::from_secs(3));
}

/// Answers a chat of another harness: each `harness::status` the next of
/// `reports`, then the last again.
async fn foreign(reports: Vec<Value>, wait_ms: u64) -> Value {
    let asked = Mutex::new(0);
    let bus = FakeBus::new()
        .on("session::get", |p| {
            Ok(
                json!({ "meta": { "session_id": p["session_id"], "kind": "user",
                "harness": "claude-code", "metadata": {} } }),
            )
        })
        .on("harness::status", move |_| {
            let mut asked = asked.lock().unwrap();
            *asked += 1;
            Ok(reports[(*asked - 1).min(reports.len() - 1)].clone())
        })
        .on("harness::needs-you::list", |_| Ok(json!({ "items": [] })));
    let args = json!({ "chat_id": "s_1", "wait_ms": wait_ms });
    once(bus, "iii_chat_wait", args).await.0.unwrap()
}

#[tokio::test(start_paused = true)]
async fn another_harnesses_end_is_one_when_nothing_follows_it() {
    let ended = json!({ "status": "completed" });
    assert_eq!(foreign(vec![ended], 0).await["state"], "done");
    // The next message has left the line, however long its turn takes to start.
    let between = json!({ "status": "completed", "observing": true });
    assert_eq!(foreign(vec![between], 0).await["state"], "still_working");
}

#[tokio::test(start_paused = true)]
async fn a_failed_turn_that_holds_the_queue_is_told() {
    let held = json!({ "status": "failed", "failure": { "code": "limit" },
        "result_error": "no credit", "queued": [{ "entry_id": "q" }] });
    assert_eq!(
        foreign(vec![held], 20_000).await,
        json!({ "state": "failed", "error": "no credit", "chat_id": "s_1" })
    );
}

#[tokio::test(start_paused = true)]
async fn a_look_that_fails_in_the_middle_is_tried_again() {
    // `None`: it never answers again.
    for (back_at, state) in [(Some(4), "done"), (None, "still_working")] {
        let asked = Mutex::new(0);
        let bus = with_chat(json!({}))
            .on("harness::status", move |_| {
                let mut asked = asked.lock().unwrap();
                *asked += 1;
                match *asked {
                    1 => Ok(json!({ "status": "running" })),
                    n if back_at.is_some_and(|at| n >= at) => {
                        Ok(json!({ "status": "completed", "result": "ok" }))
                    }
                    _ => Err(BusError::new("TIMEOUT", "no answer")),
                }
            })
            .on("harness::needs-you::list", |_| Ok(json!({ "items": [] })));
        let args = json!({ "chat_id": "s_1", "wait_ms": 20_000 });
        let started = tokio::time::Instant::now();
        let (answer, _) = once(bus, "iii_chat_wait", args).await;
        assert_eq!(answer.unwrap()["state"], state);
        let early = started.elapsed() < Duration::from_secs(5);
        assert_eq!(early, back_at.is_some());
    }
}

/// An engine that refuses every observer.
struct Refusing(Engine);

impl Bus for Refusing {
    async fn call(&self, id: &str, payload: Value, t: Option<u64>) -> Result<Value, BusError> {
        self.0.call(id, payload, t).await
    }
    async fn call_void(&self, id: &str, payload: Value) -> Result<(), BusError> {
        self.0.call_void(id, payload).await
    }
}

impl Observe for Refusing {
    fn observe(
        &self,
        req: &crate::sessions::ObserveRequest,
        target: &str,
    ) -> Box<dyn crate::sessions::ObserverLike> {
        let mut req = req.clone();
        req.capture = Some(vec!["caller".into()]);
        self.0.observe(&req, target)
    }
}

#[tokio::test(start_paused = true)]
async fn a_wait_that_could_not_watch_says_so() {
    let live = Live::new(json!({ "status": "running" }));
    let engine = Refusing(live.engine(json!({})));
    let waits = Waits::default();
    let env = Env {
        bus: &engine,
        waits: &waits,
        pages: &Pages::default(),
        sink: SINK,
        may: &Everything,
        max_wait_ms: MAX_WAIT_MS,
    };
    let args = json!({ "chat_id": "s_1", "wait_ms": 1_000 });
    let answer = call(&env, "iii_chat_wait", &args).await.unwrap().unwrap();
    assert_eq!(answer["state"], "still_working");
    assert!(
        answer["note"]
            .as_str()
            .unwrap()
            .contains("watching was refused")
    );
}

#[test]
fn a_card_names_no_command_and_no_path() {
    for (kind, line, shown) in [
        ("permission", "Run cat /etc/hosts", "Asks for a permission"),
        (
            "trust",
            "Trust /home/ana/garden",
            "Asks whether to trust a folder",
        ),
        (
            "approval",
            "Allow access to /home/ana",
            "Asks for access to a folder",
        ),
        ("approval", "Call mail::send", "Call mail::send"),
        ("question", "Which tree?", "Which tree?"),
        (
            "message",
            "Message from Tax letters",
            "Holds a message from another chat",
        ),
        ("not known yet", "Run cat /etc/hosts", "Needs the person"),
    ] {
        assert_eq!(
            wait::summary(&json!({ "kind": kind, "summary": line })),
            shown
        );
    }
    assert_eq!(
        wait::summary(&json!({ "summary": "Run cat /etc/hosts" })),
        "Needs the person"
    );
}

#[tokio::test]
async fn another_harnesses_reply_is_its_last_message() {
    let text = |id: &str, role: &str, text: &str| {
        json!({ "entry_id": id, "message": {
        "role": role, "timestamp": 1, "content": [{ "type": "text", "text": text }] } })
    };
    for (last, reply) in [
        (
            text("e3", "assistant", "All beds are in."),
            json!("All beds are in."),
        ),
        (text("e3", "user", "And now?"), Value::Null),
        // One without a text counts as well.
        (text("e3", "user", ""), Value::Null),
    ] {
        let messages = json!([
            text("e1", "user", "Go"),
            text("e2", "assistant", "Old."),
            last
        ]);
        let bus = with_chat(json!({}))
            .on("harness::status", |_| Ok(json!({ "status": "completed" })))
            .on("harness::needs-you::list", |_| Ok(json!({ "items": [] })))
            .on("session::messages-tail", move |_| {
                Ok(json!({ "messages": messages }))
            });
        let (answer, _) = once(bus, "iii_chat_wait", json!({ "chat_id": "s_1" })).await;
        let answer = answer.unwrap();
        assert_eq!(
            (&answer["state"], &answer["reply"]),
            (&json!("done"), &reply)
        );
    }
}

#[tokio::test]
async fn a_long_reply_says_that_it_was_cut() {
    let answer = state_of(json!({ "status": "completed", "result": "x".repeat(20_001) })).await;
    assert_eq!(answer["reply"].as_str().unwrap().len(), 20_000);
    assert_eq!(answer["reply_truncated"], true);
}

#[tokio::test]
async fn without_the_needs_you_list_it_says_so() {
    let bus = with_chat(json!({})).on("harness::status", |_| Ok(json!({ "status": "running" })));
    let (answer, _) = once(
        bus,
        "iii_chat_wait",
        json!({ "chat_id": "s_1", "wait_ms": 0 }),
    )
    .await;
    let answer = answer.unwrap();
    assert_eq!(answer["state"], "still_working");
    assert!(answer["note"].as_str().unwrap().contains("could not ask"));
}

#[tokio::test(start_paused = true)]
async fn an_end_is_not_told_before_it_is_known_that_no_card_is_open() {
    let asked = Mutex::new(0);
    let bus = with_chat(json!({}))
        .on("harness::status", |_| Ok(json!({ "status": "completed", "result": "Done." })))
        .on("harness::needs-you::list", move |_| {
            let mut asked = asked.lock().unwrap();
            *asked += 1;
            match *asked {
                1 => Err(BusError::new("TIMEOUT", "no answer")),
                _ => Ok(json!({ "items": [{ "session_id": "s_1", "kind": "question", "summary": "Which bed?" }] })),
            }
        });
    let args = json!({ "chat_id": "s_1", "wait_ms": 0 });
    let (answer, _) = once(bus, "iii_chat_wait", args).await;
    let answer = answer.unwrap();
    assert_eq!(answer["state"], "needs_person");
    assert!(answer.get("note").is_none(), "{answer}");
}

/// An engine that takes its time.
struct Slow(Engine);

impl Bus for Slow {
    async fn call(&self, id: &str, payload: Value, t: Option<u64>) -> Result<Value, BusError> {
        tokio::time::sleep(Duration::from_secs(3)).await;
        self.0.call(id, payload, t).await
    }
    async fn call_void(&self, id: &str, payload: Value) -> Result<(), BusError> {
        self.0.call_void(id, payload).await
    }
}

impl Observe for Slow {
    fn observe(
        &self,
        req: &crate::sessions::ObserveRequest,
        target: &str,
    ) -> Box<dyn crate::sessions::ObserverLike> {
        self.0.observe(req, target)
    }
}

#[tokio::test(start_paused = true)]
async fn a_chat_far_down_that_is_found_slowly_is_refused_in_time() {
    // Twenty chats above it, three seconds each.
    let bus = parents(|id| {
        let n: u32 = id.strip_prefix("s_")?.parse().ok()?;
        (n < 20).then(|| format!("s_{}", n + 1))
    });
    let engine = Slow(Engine::new(bus));
    let waits = Waits::default();
    let env = Env {
        bus: &engine,
        waits: &waits,
        pages: &Pages::default(),
        sink: SINK,
        may: &Everything,
        max_wait_ms: MAX_WAIT_MS,
    };
    let began = tokio::time::Instant::now();
    let answer = call(&env, "iii_chat_wait", &json!({ "chat_id": "s_1" })).await;
    assert!(answer.unwrap().unwrap_err().contains("ask again"));
    assert_eq!(began.elapsed(), Duration::from_millis(wait::MAX_WAIT_MS));
}

fn delivered(waits: &Waits, observer_id: &str, function_id: &str) -> bool {
    waits.deliver(&json!({ "observer_id": observer_id, "function_id": function_id }))
}

/// Let the tasks a dropped wait left finish.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

/// Run a wait and, once its observers are in place, `then`.
async fn while_waiting(engine: Engine, then: impl FnOnce(&Waits)) -> (Value, Duration, Engine) {
    let waits = Waits::default();
    let started = tokio::time::Instant::now();
    let args = json!({ "chat_id": "s_1", "wait_ms": 20_000 });
    let (answer, ()) = tokio::join!(run(&engine, &waits, "iii_chat_wait", args), async {
        tokio::time::sleep(Duration::from_secs(3)).await;
        then(&waits);
    });
    assert_eq!(waits.running(), (0, 0), "a wait leaves nothing behind");
    let took = started.elapsed();
    settle().await;
    (answer.unwrap(), took, engine)
}

#[tokio::test(start_paused = true)]
async fn the_end_of_the_turn_ends_the_wait() {
    let live = Live::new(json!({ "status": "running" }));
    let status = live.status.clone();
    let (answer, took, engine) = while_waiting(live.engine(json!({})), |waits| {
        *status.lock().unwrap() = json!({ "status": "completed", "result": "ok" });
        assert!(delivered(waits, "obs-1", "harness::on-turn-completed"));
    })
    .await;
    assert_eq!(answer["state"], "done");
    assert_eq!(took, Duration::from_secs(3));
    let observed = engine.observed.lock().unwrap();
    // Nothing of the calls comes along, and the engine takes no `caller` alone.
    assert!(observed.iter().all(|(req, _)| req.capture == Some(vec![])));
    let sources: Vec<_> = observed
        .iter()
        .map(|(req, target)| {
            (
                req.function_id.as_str(),
                req.filters.clone().unwrap(),
                target.as_str(),
            )
        })
        .collect();
    assert_eq!(
        sources,
        [
            (
                "harness::on-turn-completed",
                json!({ "input.session_id": { "$eq": "s_1" } }),
                SINK
            ),
            (
                "harness::on-needs-you",
                json!({ "input.root_session_id": { "$eq": "s_1" } }),
                SINK
            ),
        ]
    );
    assert_eq!(engine.disposed.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn a_card_for_the_person_ends_the_wait() {
    let live = Live::new(json!({ "status": "awaiting_functions" }));
    let needs = live.needs.clone();
    let (answer, took, _) = while_waiting(live.engine(json!({})), |waits| {
        *needs.lock().unwrap() =
            json!([{ "id": "ny_a_1", "kind": "approval", "summary": "Call mail::send", "quick": { "allow": {} } }]);
        assert!(delivered(waits, "obs-2", "harness::on-needs-you"));
    })
    .await;
    assert_eq!(
        answer,
        json!({ "state": "needs_person", "chat_id": "s_1",
                "waiting_for": [{ "kind": "approval", "summary": "Call mail::send" }] })
    );
    assert_eq!(took, Duration::from_secs(3));
}

#[tokio::test(start_paused = true)]
async fn a_stranger_wakes_no_wait_and_time_runs_out() {
    let live = Live::new(json!({ "status": "running" }));
    let (answer, took, _) = while_waiting(live.engine(json!({})), |waits| {
        assert!(!delivered(waits, "obs-9", "harness::on-turn-completed"));
        assert!(!delivered(waits, "obs-1", "state::set"));
    })
    .await;
    assert_eq!(answer["state"], "still_working");
    assert_eq!(took, Duration::from_secs(20));
}

/// `s_1` works for `s_0`, `s_2` for `s_1`, `s_3` for `s_0`; `s_9` for the side
/// chat `s_8`.
fn family() -> FakeBus {
    FakeBus::new().on("session::get", |p| {
        let id = p["session_id"].as_str().unwrap();
        let metadata = match id {
            "s_0" => json!({ "parent_session_id": "" }),
            "s_1" | "s_3" => json!({ "parent_session_id": "s_0" }),
            "s_2" => json!({ "parent_session_id": "s_1" }),
            "s_8" => json!({ "side_chat_of": "s_0" }),
            "s_9" => json!({ "parent_session_id": "s_8" }),
            _ => return Ok(Value::Null),
        };
        Ok(json!({ "meta": { "session_id": id, "kind": "user", "metadata": metadata } }))
    })
}

#[tokio::test]
async fn a_chat_waits_for_its_own_cards_and_those_below_it() {
    let bus = family()
        .on("harness::status", |_| {
            Ok(json!({ "status": "awaiting_functions" }))
        })
        .on("harness::needs-you::list", |p| {
            assert_eq!(p, json!({ "root_session_id": "s_0" }));
            let card = |id: &str| json!({ "session_id": id, "kind": "question", "summary": id });
            Ok(json!({ "items": [card("s_0"), card("s_1"), card("s_2"), card("s_3")] }))
        });
    for (chat, cards) in [
        ("s_0", vec!["s_0", "s_1", "s_2", "s_3"]),
        ("s_1", vec!["s_1", "s_2"]),
        ("s_2", vec!["s_2"]),
    ] {
        let args = json!({ "chat_id": chat, "wait_ms": 0 });
        let (answer, _) = once(bus.clone(), "iii_chat_wait", args).await;
        let answer = answer.unwrap();
        let shown: Vec<_> = answer["waiting_for"]
            .as_array()
            .unwrap()
            .iter()
            .map(|card| card["summary"].as_str().unwrap())
            .collect();
        assert_eq!(shown, cards, "{chat}");
    }
}

#[tokio::test]
async fn what_a_side_chat_starts_is_neither_listed_nor_read() {
    let (answer, _) = once(family(), "iii_chat_read", json!({ "chat_id": "s_9" })).await;
    assert_eq!(answer.unwrap_err(), "no chat has the id `s_9`");
    let bus = family().on("session::list", |_| {
        let row = |id: &str, parent: &str| {
            json!({
            "session_id": id, "kind": "user", "metadata": { "parent_session_id": parent } })
        };
        Ok(json!({ "sessions": [row("s_9", "s_8"), row("s_1", "s_0")] }))
    });
    let (answer, _) = once(bus, "iii_chat_list", json!({ "include_sub_agents": true })).await;
    let answer = answer.unwrap();
    assert!(!answer.to_string().contains("s_8"), "{answer}");
    assert_eq!(answer["chats"].as_array().unwrap().len(), 1);
}

/// Session records whose parent is what `parent` says; `None`: no such chat.
fn parents(parent: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> FakeBus {
    FakeBus::new()
        .on("session::get", move |p| {
            let Some(parent) = parent(p["session_id"].as_str().unwrap()) else {
                return Ok(Value::Null);
            };
            Ok(
                json!({ "meta": { "session_id": p["session_id"], "kind": "user",
                "metadata": { "parent_session_id": parent } } }),
            )
        })
        .on("harness::status", |_| Ok(Value::Null))
        .on("harness::needs-you::list", |p| {
            assert_eq!(p["root_session_id"], "s_0");
            Ok(json!({ "items": [] }))
        })
}

#[tokio::test]
async fn a_chat_whose_top_is_gone_still_opens() {
    let bus = parents(|id| (id == "s_1").then(|| "s_0".into()));
    let args = json!({ "chat_id": "s_1", "wait_ms": 0 });
    let (answer, _) = once(bus, "iii_chat_wait", args).await;
    assert_eq!(answer.unwrap()["state"], "idle");
}

#[tokio::test]
async fn parents_that_go_round_or_never_end_hide_a_chat() {
    let round = parents(|id| Some(if id == "s_1" { "s_0" } else { "s_1" }.into()));
    let own = parents(|id| Some(id.into()));
    let endless = parents(|id| Some(format!("{id}x")));
    for bus in [round, own, endless] {
        let (answer, _) = once(bus, "iii_chat_read", json!({ "chat_id": "s_1" })).await;
        assert_eq!(answer.unwrap_err(), "no chat has the id `s_1`");
    }
}

#[tokio::test]
async fn a_notification_shows_without_its_text() {
    let page = json!({ "messages": [
        { "entry_id": "e1", "origin": { "notification": true }, "message": { "role": "user",
          "timestamp": 1, "content": [{ "type": "text", "text": "SECRET-EVENT" }] } },
        { "entry_id": "e2", "message": { "role": "assistant", "timestamp": 2, "content": [],
          "error_message": "overloaded" } },
        { "entry_id": "e3", "message": { "role": "assistant", "timestamp": 3, "content": [],
          "streaming": true } }
    ] });
    let bus = with_chat(json!({})).on("session::messages-tail", move |_| Ok(page.clone()));
    let (answer, _) = once(bus, "iii_chat_read", json!({ "chat_id": "s_1" })).await;
    assert_eq!(
        answer.unwrap()["messages"],
        json!([
            { "entry_id": "e1", "role": "notification", "timestamp": 1 },
            { "entry_id": "e2", "role": "assistant", "timestamp": 2, "error": "overloaded" },
            { "entry_id": "e3", "role": "assistant", "timestamp": 3, "still_writing": true }
        ])
    );
}

#[tokio::test]
async fn only_a_known_senders_words_are_shown() {
    let of = |origin: Value| async move {
        let page = json!({ "messages": [{ "entry_id": "e1", "origin": origin, "message": {
            "role": "user", "timestamp": 1, "content": [{ "type": "text", "text": "WORDS" }] } }] });
        let bus = with_chat(json!({})).on("session::messages-tail", move |_| Ok(page.clone()));
        let (answer, _) = once(bus, "iii_chat_read", json!({ "chat_id": "s_1" })).await;
        let row = answer.unwrap()["messages"][0].clone();
        (row["role"].clone(), row["text"].clone())
    };
    let shown = |role: &str, text: Value| (json!(role), text);
    // A person typed it, a sub-agent's task, and said aloud.
    for origin in [
        Value::Null,
        json!({ "spawn": true }),
        json!({ "spoken": { "settles": false } }),
    ] {
        assert_eq!(
            of(origin.clone()).await,
            shown("user", json!("WORDS")),
            "{origin}"
        );
    }
    // The harness's own, whatever they say.
    for mark in ["skill_update", "validation", "resume"] {
        let mut origin = json!({ "turn_id": "t_1" });
        origin[mark] = json!(true);
        assert_eq!(
            of(origin).await,
            shown("notification", Value::Null),
            "{mark}"
        );
    }
    for origin in [
        json!({ "turn_id": "t_1" }),
        json!({ "new": true }),
        json!({}),
    ] {
        assert_eq!(
            of(origin.clone()).await,
            shown("iii", Value::Null),
            "{origin}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_wait_whose_client_left_is_forgotten() {
    let engine = Live::new(json!({ "status": "running" })).engine(json!({}));
    let waits = Waits::default();
    {
        let args = json!({ "chat_id": "s_1", "wait_ms": 20_000 });
        let wait = run(&engine, &waits, "iii_chat_wait", args);
        assert!(
            tokio::time::timeout(Duration::from_secs(1), wait)
                .await
                .is_err()
        );
    }
    assert_eq!(waits.running(), (0, 0));
    settle().await;
    assert_eq!(engine.disposed.load(Ordering::SeqCst), 2);
    let observed = engine.observed.lock().unwrap();
    assert!(
        observed
            .iter()
            .all(|(req, _)| req.expires_in_ms == Some(30_000))
    );
}

#[test]
fn old_notifications_are_known_too() {
    for item in [
        json!({ "entry_id": "e1", "origin": { "observer_fired": true } }),
        json!({ "entry_id": "e1", "origin": { "trigger_fired": true } }),
        json!({ "entry_id": "e_fire_1" }),
    ] {
        assert!(read::is_notification(&item), "{item}");
    }
    assert!(!read::is_notification(
        &json!({ "entry_id": "e_1", "origin": { "turn_id": "t" } })
    ));
}

#[tokio::test]
async fn a_list_asks_no_further_after_a_failed_lookup() {
    let bus = FakeBus::new()
        .on("session::get", |_| {
            Err(BusError::new("TIMEOUT", "no answer"))
        })
        .on("session::list", |_| {
            let row = |id: &str, parent: &str| {
                json!({
                "session_id": id, "kind": "user", "metadata": { "parent_session_id": parent } })
            };
            Ok(json!({ "sessions": [row("s_1", "s_0"), row("s_2", "s_0"), row("s_3", "")] }))
        });
    let (answer, engine) = once(bus, "iii_chat_list", json!({ "include_sub_agents": true })).await;
    let answer = answer.unwrap();
    assert_eq!(answer["chats"], json!([{ "chat_id": "s_3" }]));
    let note = answer["note"].as_str().unwrap();
    assert!(note.contains("incomplete") && !note.contains(char::is_numeric));
    assert!(engine.bus.calls().len() <= 3);
}

#[tokio::test]
async fn a_very_long_step_is_read_to_its_start() {
    let messages: Vec<Value> = (0..205)
        .map(|n| {
            json!({ "entry_id": format!("e{n}"), "message": {
            "role": "assistant", "timestamp": n, "content": [{ "type": "text", "text": "x" }] } })
        })
        .collect();
    let bus = with_chat(json!({})).on("session::messages-tail", move |_| {
        Ok(json!({ "messages": messages, "has_more": true, "oldest_entry_id": "e0" }))
    });
    for (before, end) in [(None, None), (Some("u9"), Some("u9"))] {
        let mut args = json!({ "chat_id": "s_1" });
        if let Some(before) = before {
            args["before"] = json!(before);
        }
        let (answer, _) = once(bus.clone(), "iii_chat_read", args.clone()).await;
        let answer = answer.unwrap();
        assert_eq!(answer["messages"].as_array().unwrap().len(), 200);
        assert_eq!(answer["messages"][0]["entry_id"], "e5");
        assert_eq!(answer["left_out"], 5);

        args["before"] = answer["older"].clone();
        let (rest, engine) = once(bus.clone(), "iii_chat_read", args).await;
        let rest = rest.unwrap();
        let ids = rest["messages"].as_array().unwrap().iter();
        let ids: Vec<&str> = ids.filter_map(|m| m["entry_id"].as_str()).collect();
        assert_eq!(ids, ["e0", "e1", "e2", "e3", "e4"]);
        // From there on by whole steps again.
        assert_eq!(
            (&rest["left_out"], &rest["older"]),
            (&Value::Null, &json!("e0"))
        );
        let (_, query) = engine.bus.calls().pop().unwrap();
        assert_eq!(query["until_entry_id"], "e5");
        assert_eq!(
            query.get("before_entry_id"),
            end.map(|end| json!(end)).as_ref()
        );
    }
    let gone = json!({ "chat_id": "s_1", "before": "gone|" });
    let (answer, _) = once(bus, "iii_chat_read", gone).await;
    assert!(answer.unwrap_err().contains("read it again"));
}

/// Allows what is not listed for it, and notes what it was asked.
struct Rule {
    no: Vec<(&'static str, Access, Answer)>,
    asked: Mutex<Vec<(String, Access)>>,
}

impl Rule {
    fn new(no: Vec<(&'static str, Access, Answer)>) -> Self {
        Self {
            no,
            asked: Mutex::default(),
        }
    }
}

impl May for Rule {
    async fn may(&self, chat_id: &str, access: Access) -> Answer {
        self.asked.lock().unwrap().push((chat_id.into(), access));
        let no = self.no.iter().find(|no| no.0 == chat_id && no.1 == access);
        no.map_or(Answer::Yes, |no| no.2.clone())
    }
}

async fn under<M: May>(may: &M, bus: FakeBus, name: &str, args: Value) -> Result<Value, String> {
    let (engine, waits) = (Engine::new(bus), Waits::default());
    let env = Env {
        bus: &engine,
        waits: &waits,
        pages: &Pages::default(),
        sink: SINK,
        may,
        max_wait_ms: 45_000,
    };
    call(&env, name, &args).await.expect("a chat tool")
}

#[tokio::test]
async fn a_refused_chat_says_why_and_a_hidden_one_does_not_exist() {
    for (name, access) in [
        ("iii_chat_read", Access::Read),
        ("iii_chat_wait", Access::Wait),
    ] {
        for (answer, said) in [
            (
                Answer::No("ask in iii first".into()),
                "not allowed: ask in iii first",
            ),
            (Answer::Hidden, "no chat has the id `s_1`"),
        ] {
            let bus = with_chat(json!({}));
            let rule = Rule::new(vec![("s_1", access, answer)]);
            let got = under(&rule, bus.clone(), name, json!({ "chat_id": "s_1" })).await;
            assert_eq!(got.unwrap_err(), said);
            assert_eq!(*rule.asked.lock().unwrap(), [("s_1".to_string(), access)]);
            assert_eq!(bus.calls().len(), 1, "nothing of it is read");
        }
    }
}

#[tokio::test]
async fn a_list_shows_only_what_the_caller_may_see() {
    let bus = family().on("session::list", |_| {
        let row = |id: &str, parent: &str| {
            json!({
            "session_id": id, "kind": "user", "metadata": { "parent_session_id": parent } })
        };
        Ok(json!({ "sessions": [row("s_1", "s_0"), row("s_2", "s_1"), row("s_3", "s_0")] }))
    });
    let rule = Rule::new(vec![
        ("s_0", Access::List, Answer::Hidden),
        ("s_3", Access::List, Answer::No("no".into())),
    ]);
    let args = json!({ "include_sub_agents": true });
    let got = under(&rule, bus, "iii_chat_list", args).await.unwrap();
    // Nor is a parent named that is not shown, or anything counted.
    assert_eq!(
        got,
        json!({ "chats": [{ "chat_id": "s_1" }, { "chat_id": "s_2", "parent_chat_id": "s_1" }] })
    );
}

#[tokio::test]
async fn a_card_of_a_chat_below_needs_that_chats_yes() {
    let bus = family()
        .on("harness::status", |_| {
            Ok(json!({ "status": "awaiting_functions" }))
        })
        .on("harness::needs-you::list", |_| {
            let card = |id: &str| json!({ "session_id": id, "kind": "question", "summary": id });
            Ok(json!({ "items": [card("s_1"), card("s_2")] }))
        });
    let rule = Rule::new(vec![("s_2", Access::Wait, Answer::Hidden)]);
    let args = json!({ "chat_id": "s_1", "wait_ms": 0 });
    let got = under(&rule, bus, "iii_chat_wait", args).await.unwrap();
    assert_eq!(
        got["waiting_for"],
        json!([{ "kind": "question", "summary": "s_1" }])
    );
}

/// Allows once.
struct Once(Mutex<bool>);

impl May for Once {
    async fn may(&self, _: &str, _: Access) -> Answer {
        match std::mem::replace(&mut *self.0.lock().unwrap(), true) {
            false => Answer::Yes,
            true => Answer::Hidden,
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_yes_that_ends_during_the_wait_ends_its_answer() {
    let bus = with_chat(json!({}))
        .on("harness::status", |_| Ok(json!({ "status": "running" })))
        .on("harness::needs-you::list", |_| Ok(json!({ "items": [] })));
    // Longer than `/mcp` waits: the endpoint sets the limit.
    let args = json!({ "chat_id": "s_1", "wait_ms": 45_000 });
    let got = under(&Once(Mutex::new(false)), bus, "iii_chat_wait", args).await;
    assert_eq!(got.unwrap_err(), "no chat has the id `s_1`");
}

/// Never answers.
struct Silent;

impl May for Silent {
    async fn may(&self, _: &str, _: Access) -> Answer {
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn no_answer_is_a_no() {
    let args = json!({ "chat_id": "s_1" });
    let got = under(&Silent, with_chat(json!({})), "iii_chat_read", args).await;
    assert_eq!(got.unwrap_err(), "no chat has the id `s_1`");
}
