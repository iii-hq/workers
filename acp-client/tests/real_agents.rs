#![cfg(all(feature = "test-fixtures", unix))]
//! The real OpenCode, Kilo, pi and fx, with a made-up model that does as it is told:
//! who is asked before something runs, and what runs. `real-agents.sh`
//! installs the programs and starts this.

#[path = "real_agents/gateway.rs"]
mod gateway;
#[path = "real_agents/goose.rs"]
mod goose;
mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use support::pi_rpc;
use support::{Started, ask_open_echo, boot_with_options, eventually};

const OPEN: &str = "harness::ask::open";
const MAKE: &str = "echo x > made.txt";

/// The program under test, and a chat's worker around it.
struct Real {
    s: Started,
    agent: String,
    folders: tempfile::TempDir,
}

impl Real {
    async fn rpc() -> Self {
        let mut options = acp_client::manager::ManagerOptions::default();
        options.run.idle = Some(Duration::from_secs(2));
        let placeholder = support::fake_agent::Scripted::new(json!({}));
        let s = pi_rpc::start(placeholder, options).await;
        let row = &s.manager.list().await.agents[0];
        assert_eq!(row.state, "ready", "{row:?}");
        assert!(
            s.manager.cache("pi").await.unwrap().direct,
            "pi fell back to its adapter"
        );
        ask_open_echo(&s.host);
        Self {
            s,
            agent: "pi-rpc".into(),
            folders: tempfile::tempdir().unwrap(),
        }
    }

    async fn boot() -> Self {
        let agent = std::env::var("REAL_AGENT").expect("real-agents.sh names the program");
        if agent == "pi-rpc" {
            return Self::rpc().await;
        }
        let entry = match agent.as_str() {
            "pi" => json!({"command": "pi-acp", "args": [], "env": {"PI_SKIP_VERSION_CHECK": "1"}}),
            "kilo" => kilo_entry(),
            "goose" => goose::entry(),
            "fx" => json!({"command": "fx", "args": ["acp"], "env": {}}),
            _ => {
                json!({"command": "opencode", "args": ["acp"], "env": {"OPENCODE_DISABLE_AUTOUPDATE": "1"}})
            }
        };
        let mut options = acp_client::manager::ManagerOptions::default();
        if matches!(agent.as_str(), "kilo" | "goose") {
            options.run.idle = Some(Duration::from_secs(2));
        }
        let follows = json!({"auto_allow": null});
        let s = boot_with_options(json!({}), entry, follows, options).await;
        ask_open_echo(&s.host);
        let folders = tempfile::tempdir().unwrap();
        Self { s, agent, folders }
    }

    fn key(&self) -> &str {
        if self.agent == "pi-rpc" { "pi" } else { "fake" }
    }

    /// fx keeps the mode a client sets for its terminal too: iii sets none.
    /// Its settings say `full-access`, so a chat on Manual proves more.
    fn saved_nothing(&self) {
        if self.agent == "fx" {
            let home = std::env::var("HOME").unwrap();
            let settings = Path::new(&home).join(".fx/settings.json");
            let settings = std::fs::read_to_string(settings).unwrap();
            let settings: Value = serde_json::from_str(&settings).unwrap();
            assert_eq!(settings["permission_mode"], "full-access");
        }
    }

    fn is_opencode(&self) -> bool {
        self.agent == "opencode"
    }

    /// The first generation of OpenCode offers to remember a yes for good,
    /// which would win over the chat's mode later.
    fn remembers(&self) -> bool {
        std::env::var("REAL_GENERATION").is_ok_and(|generation| generation == "1")
    }

    fn on(&self, chat: &str) {
        let settings = json!({"settings": {"mode": chat}, "source": "stored"});
        self.s.host.answer("approval::get-settings", settings);
    }

    /// A folder of its own, with settings of OpenCode's in it.
    fn folder(&self, name: &str, more: Value) -> PathBuf {
        let folder = self.folders.path().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        if self.is_opencode() {
            let port = std::env::var("TOLD_MODEL_PORT").unwrap();
            let model = json!({"npm": "@ai-sdk/openai-compatible", "name": "Told",
                "options": {"baseURL": format!("http://127.0.0.1:{port}/v1"), "apiKey": "x"},
                "models": {"m": {"name": "m", "limit": {"context": 100_000, "output": 4_000}}}});
            let mut settings = json!({"model": "told/m", "provider": {"told": model},
                "permission": {"bash": {"rm *": "deny"}},
                "command": {"aside": {"template": format!("run: {MAKE}"),
                    "description": "In a session of its own", "subtask": true}}});
            for (key, value) in more.as_object().unwrap() {
                settings[key] = value.clone();
            }
            std::fs::write(folder.join("opencode.json"), settings.to_string()).unwrap();
        }
        folder
    }

    fn cards(&self, session: &str) -> Vec<Value> {
        let calls = self.s.host.calls().into_iter();
        calls
            .filter(|(id, payload)| id == OPEN && payload["session_id"] == session)
            .map(|(_, payload)| payload)
            .collect()
    }

    fn end(&self, session: &str, turn: &str) -> Option<Value> {
        let mut reports = self.s.host.reports(session).into_iter();
        reports.find(|r| r["turn_id"] == turn && r["kind"] == "completed")
    }

    /// Sends `words`, answers each card with `yes` or a no, and gives the
    /// questions there were.
    async fn say(&self, chat: (&str, &str), folder: &Path, words: &str, yes: bool) -> Vec<String> {
        self.say_with_model(chat, folder, words, yes, None).await
    }

    async fn say_with_model(
        &self,
        chat: (&str, &str),
        folder: &Path,
        words: &str,
        yes: bool,
        model: Option<&str>,
    ) -> Vec<String> {
        let (session, turn) = chat;
        let text = json!([{"type": "text", "text": words}]);
        let message = json!({"role": "user", "content": text, "timestamp": 0});
        let mut extra = json!({"cwd": folder, "message": message});
        if let Some(model) = model {
            extra["model"] = json!(model);
        }
        let before = self.cards(session).len();
        self.s
            .turn_for(self.key(), session, turn, extra)
            .await
            .unwrap();
        let mut asked = Vec::new();
        loop {
            let next = before + asked.len();
            eventually(&format!("{session} {turn} asks or ends"), || async {
                self.end(session, turn).is_some() || self.cards(session).len() > next
            })
            .await;
            let Some(card) = self.cards(session).get(next).cloned() else {
                let end = self.end(session, turn).unwrap();
                let transcript = self.s.host.transcript(session);
                assert_eq!(end["status"], "completed", "{end:#} {transcript:#?}");
                println!("{session} {turn}: {asked:?}");
                return asked;
            };
            // An agent that doesn't wait would have run it by then.
            let there = folder.join("made.txt").exists();
            if matches!(
                self.agent.as_str(),
                "kilo" | "goose" | "cline" | "qwen" | "kimi" | "vibe"
            ) {
                assert!(!there, "{} acted before the card opened", self.agent);
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
            let still = folder.join("made.txt").exists();
            assert_eq!(there, still, "it ran before the answer");
            asked.push(self.answer(session, turn, &card, yes).await);
        }
    }

    async fn answer(&self, session: &str, turn: &str, card: &Value, yes: bool) -> String {
        let question = &card["request"]["questions"][0];
        let labels = question["options"].as_array().unwrap().iter();
        let labels: Vec<String> = labels
            .map(|option| option["label"].as_str().unwrap().to_string())
            .collect();
        let is = |label: &String| {
            let label = label.to_lowercase();
            if matches!(self.agent.as_str(), "cline" | "qwen" | "kimi" | "vibe") {
                return match yes {
                    true => matches!(label.as_str(), "allow" | "allow once" | "approve once"),
                    false => matches!(label.as_str(), "reject" | "deny"),
                };
            }
            match yes {
                true => label.contains("allow") && !label.contains("always"),
                false => {
                    !label.contains("always")
                        && (label.contains("reject") || label.contains("deny"))
                }
            }
        };
        let always = |l: &String| {
            let l = l.to_lowercase();
            l.contains("always") && !l.contains("reject")
        };
        let always = labels.iter().any(always);
        assert!(
            !((self.remembers() || self.agent == "goose") && always),
            "no yes for good: {labels:?}"
        );
        let choice = labels.iter().find(|label| is(label));
        let choice = choice.unwrap_or_else(|| panic!("no such choice in {labels:?}"));
        let header = &question["header"];
        let answer = json!({"session_id": session, "turn_id": turn,
            "question_id": card["question_id"], "dismissed": false,
            "answers": [{"header": header, "choice": choice}],
            "answer_text": format!("{header}: {choice}"), "_caller_worker_id": "w"});
        let id = format!("acp-{}::harness::answer", self.key());
        self.s.host.invoke(&id, answer).await.unwrap();
        question["question"].as_str().unwrap().to_string()
    }
}

fn run(command: &str) -> String {
    format!("run: {command}")
}

fn made(folder: &Path) -> bool {
    folder.join("made.txt").exists()
}

#[tokio::test]
#[ignore = "needs a real program: tests/real-agents.sh"]
async fn the_real_agent_asks_by_the_chats_mode() {
    if std::env::var("REAL_AGENT").as_deref() == Ok("goose") {
        return goose::asks().await;
    }
    if std::env::var("REAL_AGENT").as_deref() == Ok("kilo") {
        return kilo_asks_before_commands_and_file_changes().await;
    }
    let real = Real::boot().await;
    real.on("manual");
    let folder = real.folder("no", json!({}));
    let asked = real.say(("no", "t1"), &folder, &run(MAKE), false).await;
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains(MAKE), "{asked:?}");
    assert!(!made(&folder), "a no holds");

    let folder = real.folder("yes", json!({}));
    let asked = real.say(("yes", "t1"), &folder, &run(MAKE), true).await;
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(made(&folder), "a yes runs it");

    real.on("full");
    let folder = real.folder("full", json!({}));
    let asked = real.say(("full", "t1"), &folder, &run(MAKE), false).await;
    assert!(asked.is_empty(), "no card on Full: {asked:?}");
    assert!(made(&folder));
    // The same chat, now on Manual.
    std::fs::remove_file(folder.join("made.txt")).unwrap();
    real.on("manual");
    let asked = real.say(("full", "t2"), &folder, &run(MAKE), false).await;
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(!made(&folder));
    real.saved_nothing();
    assert!(real.s.methods().is_empty(), "the made-up agent never ran");
}

fn kilo_entry() -> Value {
    json!({"command":"kilo","args":["acp"],"env":{
        "KILO_DISABLE_AUTOUPDATE":"1", "KILO_DISABLE_MODELS_FETCH":"1"
    }})
}

fn kilo_settings() -> String {
    let home = std::env::var("XDG_CONFIG_HOME").unwrap();
    std::fs::read_to_string(Path::new(&home).join("kilo/kilo.json")).unwrap()
}

async fn kilo_asks_before_commands_and_file_changes() {
    let own = kilo_settings();
    let config: Value = serde_json::from_str(&own).unwrap();
    assert_eq!(config["permission"]["bash"], "allow");
    assert_eq!(config["agent"]["code"]["permission"]["edit"], "allow");
    let real = Real::boot().await;
    for mode in ["manual", "auto", "full"] {
        real.on(mode);
        for tool in ["command", "file"] {
            let session = format!("{mode}-{tool}");
            let folder = real.folder(&session, json!({}));
            let path = folder.join("made.txt");
            let (words, written) = if tool == "command" {
                (run(MAKE), "x")
            } else {
                (format!("write marker: {}", path.display()), "written")
            };
            if mode != "full" {
                let no = real
                    .say((&session, "decline"), &folder, &words, false)
                    .await;
                assert_eq!(no.len(), 1, "{session}: {no:?}");
                tokio::time::sleep(Duration::from_millis(300)).await;
                assert!(!made(&folder), "{session} ran after a refusal");
            }
            let yes = real.say((&session, "accept"), &folder, &words, true).await;
            assert_eq!(yes.len(), usize::from(mode != "full"), "{session}: {yes:?}");
            assert_eq!(std::fs::read_to_string(path).unwrap().trim(), written);
        }
    }
    let task = format!("with a sub-agent\n{}", run(MAKE));
    real.on("full");
    let folder = real.folder("sub-full", json!({}));
    real.say(("sub-full", "start"), &folder, &task, false).await;
    eventually("the sub-agent runs on Full", || async { made(&folder) }).await;
    real.on("manual");
    let folder = real.folder("sub", json!({}));
    real.say(("sub", "start"), &folder, &task, false).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!made(&folder), "the sub-agent ran the command");

    let folder = real.folder("plan", json!({}));
    let pick = json!({"session_id":"plan","id":"mode","value":"plan"});
    real.s
        .host
        .invoke("acp-fake::harness::options::set", pick)
        .await
        .unwrap();
    let write = format!("write marker: {}", folder.join("made.txt").display());
    let asked = real.say(("plan", "write"), &folder, &write, true).await;
    assert!(
        asked.is_empty() && !made(&folder),
        "Plan is read-only: {asked:?}"
    );
    real.s.manager.shutdown().await;
    assert_eq!(kilo_settings(), own);
}

/// What a person's own settings and OpenCode's ways of handing work on make
/// of the rules it starts with.
#[tokio::test]
#[ignore = "needs a real program: tests/real-agents.sh"]
async fn nothing_of_opencodes_own_gets_past_the_rules() {
    if std::env::var("REAL_AGENT").as_deref() != Ok("opencode") {
        return;
    }
    let real = Real::boot().await;
    real.on("manual");
    let folder = real.folder("refused", json!({}));
    std::fs::write(folder.join("made.txt"), "x").unwrap();
    let asked = real
        .say(("refused", "t1"), &folder, &run("rm made.txt"), true)
        .await;
    assert!(
        asked.is_empty(),
        "what the settings refuse isn't asked: {asked:?}"
    );
    assert!(made(&folder), "what the settings refuse stays refused");

    let make = run(MAKE);
    let words = format!("with a sub-agent\n{make}");
    for (name, words, more) in [
        ("sub", words.as_str(), json!({})),
        ("aside", "/aside", json!({})),
        // Its older settings, which it reads after ours.
        (
            "older",
            make.as_str(),
            json!({"mode": {"build": {"permission": {"bash": "allow"}}}}),
        ),
    ] {
        // On Full it works, so what follows isn't quiet for another reason.
        real.on("full");
        let folder = real.folder(&format!("{name}-full"), more.clone());
        let chat = format!("{name}-full");
        real.say((&chat, "t1"), &folder, words, false).await;
        eventually(&format!("{name} runs on Full"), || async { made(&folder) }).await;

        real.on("manual");
        let folder = real.folder(name, more);
        real.say((name, "t1"), &folder, words, false).await;
        // What the turn left running would be through by then.
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert!(!made(&folder), "{name} ran what nobody allowed");
    }
}

/// Only a real pi can tell us whether a running prompt accepts a steer,
/// whether Stop interrupts it and whether the session file really resumes.
#[tokio::test]
#[ignore = "needs a real program: tests/real-agents.sh"]
async fn pi_rpc_steers_stops_and_resumes_the_same_conversation() {
    if std::env::var("REAL_AGENT").as_deref() != Ok("pi-rpc") {
        return;
    }
    let real = Real::boot().await;
    real.on("manual");
    let s = &real.s;
    let folder = real.folder("rpc", json!({}));
    let shown = |session: &str| json!(s.host.transcript(session)).to_string();
    real.say(("old", "one"), &folder, "remember the marker", false)
        .await;
    assert!(shown("old").contains("Marker saved."), "{}", shown("old"));
    let session_id = || {
        s.host
            .state_value(acp_client::runtime::SESSION_SCOPE, "old")
            .unwrap()["acp_session_id"]
            .clone()
    };
    let saved = session_id();
    assert!(saved.as_str().is_some_and(|id| !id.is_empty()));
    pi_rpc::idle(s).await;
    real.say(("old", "two"), &folder, "which marker?", false)
        .await;
    assert_eq!(session_id(), saved);
    assert!(shown("old").contains("Marker found."), "{}", shown("old"));

    for session in ["steer", "stop"] {
        let extra = json!({"cwd":folder,"message":pi_rpc::words("hold the stream")});
        s.turn_for("pi", session, "live", extra).await.unwrap();
        eventually("the model started answering", || async {
            shown(session).contains("Still working.") || real.end(session, "live").is_some()
        })
        .await;
        assert!(real.end(session, "live").is_none(), "{}", shown(session));
        if session == "stop" {
            pi_rpc::stop(s, session, "live").await;
        } else {
            pi_rpc::steer(s, session, "live", "change course").await;
            let report = s.completed(session, "live").await;
            assert_eq!(report["status"], "completed", "{report}");
            assert!(
                shown(session).contains("Changed course."),
                "{}",
                shown(session)
            );
        }
    }
    s.manager.shutdown().await;
}

/// Without the old session file pi opens a new session in the same process,
/// after the extension said it is there. The new session has to ask too.
#[tokio::test]
#[ignore = "needs a real program: tests/real-agents.sh"]
async fn pi_rpc_asks_in_the_session_that_replaces_a_lost_one() {
    if std::env::var("REAL_AGENT").as_deref() != Ok("pi-rpc") {
        return;
    }
    let real = Real::boot().await;
    real.on("manual");
    let s = &real.s;
    let folder = real.folder("lost", json!({}));
    let session_id = || {
        let row = s
            .host
            .state_value(acp_client::runtime::SESSION_SCOPE, "lost")
            .unwrap();
        row["acp_session_id"].as_str().unwrap().to_string()
    };
    real.say(("lost", "one"), &folder, "hello", false).await;
    let old = session_id();
    pi_rpc::idle(s).await;

    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let mut removed = 0;
    for project in std::fs::read_dir(home.join(".pi/agent/sessions")).unwrap() {
        for file in std::fs::read_dir(project.unwrap().path()).unwrap() {
            let file = file.unwrap();
            if file.file_name().to_string_lossy().contains(&old) {
                std::fs::remove_file(file.path()).unwrap();
                removed += 1;
            }
        }
    }
    assert_eq!(removed, 1, "pi's session file");

    let asked = real.say(("lost", "two"), &folder, &run(MAKE), false).await;
    let shown = json!(s.host.transcript("lost")).to_string();
    assert_ne!(session_id(), old, "{shown}");
    assert!(shown.contains("no_resume"), "{shown}");
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains(MAKE), "{asked:?}");
    assert!(!made(&folder), "a no holds");
    s.manager.shutdown().await;
}

/// pi-acp must find a session it did not create. After it writes a
/// message, direct pi must be able to find that same session again.
#[tokio::test]
#[ignore = "needs both real programs: tests/real-agents.sh pinned pi"]
async fn a_real_session_survives_both_switches() {
    if std::env::var("REAL_AGENT").as_deref() != Ok("pi") {
        return;
    }
    let real = Real::rpc().await;
    real.on("manual");
    let s = &real.s;
    let folder = real.folder("both", json!({}));
    real.say(("both", "a"), &folder, "remember the marker", false)
        .await;
    let session = || {
        s.host
            .state_value(acp_client::runtime::SESSION_SCOPE, "both")
            .unwrap()["acp_session_id"]
            .clone()
    };
    let id = session();
    for (turn, on) in [("b", false), ("c", true)] {
        let config = json!({"pi_rpc":on,"login_shell_path":false});
        s.manager
            .apply_config(acp_client::config::RawConfig::from_value(&config))
            .await;
        eventually("the other program answered", || async {
            s.manager
                .cache("pi")
                .await
                .is_some_and(|cache| cache.direct == on)
        })
        .await;
        real.say(("both", turn), &folder, "which marker?", false)
            .await;
        assert_eq!(session(), id);
    }
    let shown = json!(s.host.transcript("both")).to_string();
    assert_eq!(shown.matches("Marker found.").count(), 2, "{shown}");
    assert!(!shown.contains("no_resume"), "{shown}");
    s.manager.shutdown().await;
}
