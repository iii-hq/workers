#![cfg(all(feature = "test-fixtures", unix))]
//! The real OpenCode, pi and fx, with a made-up model that does as it is told:
//! who is asked before something runs, and what runs. `real-agents.sh`
//! installs the programs and starts this.

mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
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
    async fn boot() -> Self {
        let agent = std::env::var("REAL_AGENT").expect("real-agents.sh names the program");
        let entry = match agent.as_str() {
            "pi" => json!({"command": "pi-acp", "args": [], "env": {"PI_SKIP_VERSION_CHECK": "1"}}),
            "fx" => json!({"command": "fx", "args": ["acp"], "env": {}}),
            _ => {
                json!({"command": "opencode", "args": ["acp"], "env": {"OPENCODE_DISABLE_AUTOUPDATE": "1"}})
            }
        };
        let follows = json!({"auto_allow": null});
        let s = boot_with_options(json!({}), entry, follows, Default::default()).await;
        ask_open_echo(&s.host);
        let folders = tempfile::tempdir().unwrap();
        Self { s, agent, folders }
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
        let (session, turn) = chat;
        let text = json!([{"type": "text", "text": words}]);
        let message = json!({"role": "user", "content": text, "timestamp": 0});
        let extra = json!({"cwd": folder, "message": message});
        let before = self.cards(session).len();
        self.s.turn(session, turn, extra).await.unwrap();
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
            match yes {
                true => label.contains("allow") && !label.contains("always"),
                false => label.contains("reject") || label.contains("deny"),
            }
        };
        let always = labels.iter().any(|l| l.to_lowercase().contains("always"));
        assert!(!(self.remembers() && always), "no yes for good: {labels:?}");
        let choice = labels.iter().find(|label| is(label));
        let choice = choice.unwrap_or_else(|| panic!("no such choice in {labels:?}"));
        let header = &question["header"];
        let answer = json!({"session_id": session, "turn_id": turn,
            "question_id": card["question_id"], "dismissed": false,
            "answers": [{"header": header, "choice": choice}],
            "answer_text": format!("{header}: {choice}"), "_caller_worker_id": "w"});
        let id = "acp-fake::harness::answer";
        self.s.host.invoke(id, answer).await.unwrap();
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

/// What a person's own settings and OpenCode's ways of handing work on make
/// of the rules it starts with.
#[tokio::test]
#[ignore = "needs a real program: tests/real-agents.sh"]
async fn nothing_of_opencodes_own_gets_past_the_rules() {
    let real = Real::boot().await;
    if !real.is_opencode() {
        return;
    }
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
