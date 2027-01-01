//! The real Claude Code speaks to this worker and a local Messages API.
//! No engine, account or model is needed.

mod api;

use super::args::{Options, Session};
use super::connection::Event;
use super::open::{News, Open, Said};
use super::process::{Launch, start};
use super::turns::End;
use crate::cli::worker::transcript_file;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{Instant, timeout, timeout_at};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(30);

struct Conversation {
    open: Open,
    events: UnboundedReceiver<Event>,
    said: Said,
    session: String,
    folder: PathBuf,
    config: PathBuf,
    _api: api::Api,
    _home: tempfile::TempDir,
}

impl Conversation {
    async fn start() -> Self {
        let bin = std::env::var_os("CLAUDE_CODE_REAL_BIN")
            .expect("set CLAUDE_CODE_REAL_BIN to the claude executable");
        let claude = fs::canonicalize(bin).expect("cannot find claude");
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap();
        let folder = root.join("project");
        let config = root.join("config");
        fs::create_dir(&folder).unwrap();
        fs::create_dir(&config).unwrap();
        let state = config.join(".claude.json");
        let approved = &api::KEY[api::KEY.len() - 20..];
        let account = json!({
            "hasCompletedOnboarding": true, "theme": "dark",
            "customApiKeyResponses": {"approved": [approved], "rejected": []},
            "projects": {folder.to_str().unwrap(): {"hasTrustDialogAccepted": true}}
        });
        fs::write(&state, account.to_string()).unwrap();

        let api = api::Api::start().await;
        // process::start clears the environment before setting these.
        let env = [
            ("PATH", "/usr/bin:/bin"),
            ("HOME", root.to_str().unwrap()),
            ("TMPDIR", root.to_str().unwrap()),
            ("CLAUDE_CONFIG_DIR", config.to_str().unwrap()),
            ("ANTHROPIC_API_KEY", api::KEY),
            ("ANTHROPIC_BASE_URL", api.url.as_str()),
            ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
            ("DISABLE_AUTOUPDATER", "1"),
            ("DISABLE_TELEMETRY", "1"),
            ("DISABLE_ERROR_REPORTING", "1"),
            ("III_ENGINE_WS_URL", "ws://127.0.0.1:9"),
            ("III_URL", "ws://127.0.0.1:9"),
            ("TERM", "xterm-256color"),
            ("LANG", "en_US.UTF-8"),
        ];
        let session = Uuid::new_v4().to_string();
        let launch = Launch {
            claude,
            env: env.into_iter().map(|(k, v)| (k.into(), v.into())).collect(),
            folder: folder.clone(),
            state,
            options: Options {
                session: Session::New(session.clone()),
                flags: [
                    "--permission-mode",
                    "default",
                    "--setting-sources",
                    "user",
                    "--strict-mcp-config",
                ]
                .map(String::from)
                .into(),
            },
            limit: WAIT,
        };
        let mut running = start(&launch).await.expect("Claude Code did not start");
        for field in ["models", "commands"] {
            assert!(running.about[field].is_array(), "no {field} in initialize");
        }
        let events = running.events.take().unwrap();
        let said = Said::default();
        Self {
            open: Open::new(running, said.clone()),
            events,
            said,
            session,
            folder,
            config,
            _api: api,
            _home: home,
        }
    }

    fn say(&self, turn: &str, words: &str) -> String {
        assert_eq!(self.open.say(Some(turn), words, || true), Ok(true));
        self.said.waiting(turn).pop().unwrap()
    }

    /// Feed every message into the worker's turn tracker, including those
    /// between a tool call and its answer.
    async fn until(&mut self, what: &str, wanted: impl Fn(&Event) -> bool) -> (Event, Vec<News>) {
        let until = Instant::now() + WAIT;
        loop {
            let event = timeout_at(until, self.events.recv())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
                .expect("the stream closed");
            let news = match &event {
                Event::Message(line) => self.open.read(line),
                _ => vec![],
            };
            self.open.told();
            if wanted(&event) {
                return (event, news);
            }
            let message = matches!(event, Event::Message(_));
            assert!(
                message && news.iter().all(|n| matches!(n, News::Mode(_))),
                "waiting for {what}, got {event:?} and {news:?}"
            );
        }
    }

    async fn result(&mut self, turn: &str, end: End) -> Value {
        let result = |e: &Event| matches!(e, Event::Message(m) if m["type"] == "result");
        let (event, news) = self.until("result", result).await;
        let Event::Message(line) = event else {
            unreachable!()
        };
        let expected = News::Ended(Some(turn.into()), end);
        assert!(news.contains(&expected), "{line} gave {news:?}");
        assert_eq!(line["session_id"], self.session);
        assert!(self.open.free());
        line
    }

    async fn permission(&mut self) -> (String, Value) {
        let asked = |e: &Event| matches!(e, Event::Asked { .. });
        let (event, _) = self.until("a permission request", asked).await;
        let Event::Asked { id, request } = event else {
            unreachable!()
        };
        assert_eq!(request["tool_name"], "Bash");
        assert_eq!(request["input"]["command"], api::COMMAND);
        (id, request["input"].clone())
    }

    fn answer(&self, id: &str, input: Value, allow: bool) {
        let reply = if allow {
            json!({"behavior": "allow", "updatedInput": input})
        } else {
            json!({"behavior": "deny", "message": "Leave the folder alone."})
        };
        self.open.link.answer(id, Ok(reply)).unwrap();
    }

    async fn close(mut self) -> Vec<Value> {
        self.open.link.close();
        self.until("end of output", |e| *e == Event::Ended).await;
        // Open::end sends TERM after five seconds. It must not need it.
        timeout(Duration::from_secs(4), self.open.end())
            .await
            .expect("Claude Code did not exit on EOF");
        let file = transcript_file(&self.config, self.folder.to_str().unwrap(), &self.session)
            .expect("no transcript for the session");
        fs::read_to_string(file)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

#[tokio::test]
#[ignore = "needs CLAUDE_CODE_REAL_BIN and the real Claude Code"]
async fn a_turn_keeps_its_id_and_closing_the_input_ends_claude() {
    let mut chat = Conversation::start().await;
    let id = chat.say("first", "Hello");
    let result = chat.result("first", End::Done).await;
    assert_eq!(result["result"], "Hello back");
    assert_eq!(result["user_message_uuids"], json!([id]));
    let lines = chat.close().await;
    let user = lines.iter().find(|line| line["uuid"] == id).unwrap();
    assert_eq!(user["type"], "user");
    assert_eq!(user["message"]["content"], "Hello");
    let assistant = |line: &&Value| line["type"] == "assistant";
    let reply = lines.iter().find(assistant).unwrap();
    assert_eq!(reply["message"]["content"][0]["text"], "Hello back");
    assert_eq!(reply["message"]["stop_reason"], "end_turn");
}

#[tokio::test]
#[ignore = "needs CLAUDE_CODE_REAL_BIN and the real Claude Code"]
async fn stop_cuts_the_answer_and_the_same_process_goes_on() {
    let mut chat = Conversation::start().await;
    let pid = chat.open.pid().unwrap();
    chat.say("first", "Count slowly");
    chat.until("the first word", |e| {
        matches!(e, Event::Message(m)
            if m["type"] == "stream_event" && m["event"]["delta"]["text"] == "One")
    })
    .await;
    chat.open.stop().await.unwrap();
    let stopped = End::Stopped { by_person: true };
    let result = chat.result("first", stopped).await;
    assert_eq!(result["terminal_reason"], "aborted_streaming");
    chat.say("second", "Hello");
    let next = chat.result("second", End::Done).await;
    assert_eq!(next["result"], "Hello back");
    assert_eq!(chat.open.pid(), Some(pid));
    chat.close().await;
}

#[tokio::test]
#[ignore = "needs CLAUDE_CODE_REAL_BIN and the real Claude Code"]
async fn only_a_yes_runs_the_command() {
    for allow in [false, true] {
        let mut chat = Conversation::start().await;
        chat.say("first", "Bake a loaf");
        let (id, input) = chat.permission().await;
        let file = chat.folder.join("loaf");
        assert!(!file.exists());
        chat.answer(&id, input, allow);
        let result = chat.result("first", End::Done).await;
        assert_eq!(result["result"], "Tool finished");
        let denials = result["permission_denials"].as_array().unwrap();
        assert_eq!(denials.is_empty(), allow);
        assert_eq!(file.is_file(), allow);
        chat.close().await;
    }
}

#[tokio::test]
#[ignore = "needs CLAUDE_CODE_REAL_BIN and the real Claude Code"]
async fn a_message_during_a_tool_call_joins_the_answer() {
    let mut chat = Conversation::start().await;
    let first = chat.say("first", "Bake a loaf");
    let (id, input) = chat.permission().await;
    // Hold the tool at its question until Claude has the second message.
    assert_eq!(chat.open.say(None, api::STEER, || true), Ok(true));
    let waiting = |e: &Event| {
        matches!(e, Event::Message(m) if m["type"] == "command_lifecycle"
            && m["state"] == "queued" && m["command_uuid"] != first)
    };
    let (queued, _) = chat.until("the queued message", waiting).await;
    let Event::Message(queued) = queued else {
        unreachable!()
    };
    let second = queued["command_uuid"].as_str().unwrap();
    chat.answer(&id, input, true);
    let result = chat.result("first", End::Done).await;
    assert_eq!(result["result"], "Rye added");
    assert_eq!(result["user_message_uuids"], json!([first, second]));
    let lines = chat.close().await;
    let attachments = lines.iter().filter(|line| line["type"] == "attachment");
    let mut ids = attachments.map(|line| &line["attachment"]["source_uuid"]);
    assert!(ids.any(|id| id == second));
}
