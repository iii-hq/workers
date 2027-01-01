#![cfg(all(unix, feature = "test-fixtures"))]
//! A Codex chat in a folder with a `.codex` of its own follows the person's
//! decision in Codex. The agent is scripted: these tests show what the worker
//! tells it and when it opens no session, not what Codex does with it.

mod support;

use std::path::PathBuf;

use acp_client::history::Loaded;
use serde_json::{Value, json};
use support::{Started, boot, fast_run};

/// A repository with a `.codex`, a folder without one, and a home folder.
struct Lab {
    dir: tempfile::TempDir,
}

impl Lab {
    fn new() -> Lab {
        let lab = Lab {
            dir: tempfile::tempdir().unwrap(),
        };
        for dir in ["home/.codex", "repo/.git", "repo/.codex", "repo/a/b"] {
            std::fs::create_dir_all(lab.at(dir)).unwrap();
        }
        std::fs::create_dir_all(lab.at("plain")).unwrap();
        std::fs::write(lab.at("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        lab
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(path)
    }

    /// What Codex's `config.toml` says about `repo`; `None`: nothing.
    fn decide(&self, level: Option<&str>) {
        let repo = self.at("repo");
        let text = level.map_or(String::new(), |level| {
            format!(
                "[projects.\"{}\"]\ntrust_level = \"{level}\"\n",
                repo.display()
            )
        });
        std::fs::write(self.at("home/.codex/config.toml"), text).unwrap();
    }

    /// The adapter at `version`, which exits after each turn, so the next one
    /// starts it again. `HOME` is the lab's; `CODEX_HOME` is never inherited.
    async fn boot(&self, version: Option<&str>) -> Started {
        let init = json!({"result": {
            "protocolVersion": 1,
            "agentInfo": {"name": "@agentclientprotocol/codex-acp", "version": version},
            "agentCapabilities": {
                "loadSession": true, "sessionCapabilities": {"resume": {}, "list": {}}},
        }});
        let says = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "ok"}});
        let script = json!({
            "answers": {"initialize": init, "session/list": {"result": {"sessions": []}}},
            "prompts": [{"updates": [says], "exit_after_end": 0}],
        });
        let env = json!({"env": {"HOME": self.at("home")}});
        boot(script, env, fast_run()).await
    }
}

/// Runs one turn in `cwd` and returns its report.
async fn turn(s: &Started, session: &str, turn: &str, cwd: PathBuf) -> Value {
    s.turn(session, turn, json!({"cwd": cwd})).await.unwrap();
    s.completed(session, turn).await
}

/// The folders the last process was told are untrusted.
fn told(s: &Started) -> Vec<PathBuf> {
    let env = s.agent.envs().pop().unwrap();
    let config = env["CODEX_CONFIG"].as_str().unwrap_or("{}");
    let config: Value = serde_json::from_str(config).unwrap();
    let projects = config["projects"].as_object().into_iter().flatten();
    let folders = projects.map(|(folder, project)| {
        assert_eq!(*project, json!({"trust_level": "untrusted"}));
        PathBuf::from(folder)
    });
    folders.collect()
}

/// The messages of the notices about the folder in `session`.
fn notices(s: &Started, session: &str) -> Vec<String> {
    let entries = s.host.transcript(session).into_iter();
    entries
        .map(|entry| entry["custom"]["data"].clone())
        .filter(|data| data["reason"] == "folder_not_trusted")
        .map(|data| data["message"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_chat_in_an_undecided_folder_tells_the_adapter_untrusted_and_says_so_once() {
    let lab = Lab::new();
    let s = lab.boot(Some("2.18.0")).await;
    for id in ["t1", "t2"] {
        let report = turn(&s, "s1", id, lab.at("repo/a/b")).await;
        assert_eq!(report["status"], "completed", "{report}");
        // Every folder from the project's root down to the chat's.
        assert_eq!(
            told(&s),
            [lab.at("repo"), lab.at("repo/a"), lab.at("repo/a/b")]
        );
        let notices = notices(&s, "s1");
        assert_eq!(notices.len(), 1, "{id}: {notices:?}");
        assert!(notices[0].contains("`AGENTS.md`"), "{notices:?}");
    }
    assert_eq!(
        s.methods(),
        [
            "initialize",
            "session/new",
            "session/prompt",
            "initialize",
            "session/resume",
            "session/prompt"
        ]
    );
}

#[tokio::test]
async fn a_chat_that_goes_on_says_it_once_too() {
    let lab = Lab::new();
    let s = lab.boot(Some("2.18.0")).await;
    lab.decide(Some("trusted"));
    turn(&s, "s1", "t1", lab.at("repo")).await;
    assert_eq!(notices(&s, "s1"), Vec::<String>::new());
    lab.decide(None);
    for id in ["t2", "t3"] {
        turn(&s, "s1", id, lab.at("repo")).await;
        assert_eq!(told(&s), [lab.at("repo")]);
        assert_eq!(notices(&s, "s1").len(), 1, "{id}");
    }
    assert_eq!(
        s.methods().iter().filter(|m| *m == "session/new").count(),
        1
    );
}

#[tokio::test]
async fn a_folder_marked_untrusted_gets_no_notice() {
    let lab = Lab::new();
    lab.decide(Some("untrusted"));
    let s = lab.boot(Some("2.18.0")).await;
    turn(&s, "s1", "t1", lab.at("repo")).await;
    assert_eq!(told(&s), [lab.at("repo")]);
    assert_eq!(notices(&s, "s1"), Vec::<String>::new());
}

#[tokio::test]
async fn an_older_adapter_opens_no_session_there() {
    let lab = Lab::new();
    for version in [Some("2.13.0"), None] {
        let s = lab.boot(version).await;
        for (n, level) in [None, Some("untrusted")].into_iter().enumerate() {
            lab.decide(level);
            let session = format!("s{n}");
            let report = turn(&s, &session, "t1", lab.at("repo")).await;
            assert_eq!(report["status"], "failed", "{version:?} {level:?}");
            let reason = report["reason"].as_str().unwrap();
            assert!(reason.contains("2.18.0"), "{reason}");
        }
        assert_eq!(s.methods(), ["initialize", "initialize"], "{version:?}");
    }
}

#[tokio::test]
async fn copying_earlier_messages_follows_the_same_decision() {
    let lab = Lab::new();
    let repo = lab.at("repo");
    for (version, opens) in [("2.13.0", false), ("2.18.0", true)] {
        let s = lab.boot(Some(version)).await;
        let entry = s.manager.entry("fake").await.unwrap();
        let loaded = s
            .manager
            .load_history(&entry, "ses_7", repo.to_str().unwrap())
            .await;
        assert_eq!(told(&s), [lab.at("repo")], "{version}");
        if opens {
            assert!(matches!(loaded, Loaded::Replayed(_)), "{version}");
            assert_eq!(s.methods(), ["initialize", "session/load"]);
        } else {
            let Loaded::Failed(why) = loaded else {
                panic!("{version} loaded the session");
            };
            assert!(why.contains("2.18.0"), "{why}");
            assert_eq!(s.methods(), ["initialize"]);
        }
    }
}

#[tokio::test]
async fn the_session_list_and_a_chat_through_a_symlink_are_told_too() {
    let lab = Lab::new();
    let s = lab.boot(Some("2.18.0")).await;
    let asked = json!({"cwd": lab.at("repo")});
    let listed = s.host.invoke("acp-fake::harness::sessions", asked).await;
    assert_eq!(listed.unwrap()["status"], "ok");
    assert_eq!(told(&s), [lab.at("repo")]);

    let link = lab.at("link");
    std::os::unix::fs::symlink(lab.at("repo"), &link).unwrap();
    turn(&s, "s1", "t1", link).await;
    assert!(told(&s).contains(&lab.at("repo")), "{:?}", told(&s));
}

/// A guard: this held before the worker read the decision, and still does.
#[tokio::test]
async fn a_trusted_folder_and_one_without_codex_settings_work_as_before() {
    let lab = Lab::new();
    lab.decide(Some("trusted"));
    let s = lab.boot(Some("2.13.0")).await;
    for (session, folder) in [("s1", "repo/a/b"), ("s2", "plain")] {
        let report = turn(&s, session, "t1", lab.at(folder)).await;
        assert_eq!(report["status"], "completed", "{folder}: {report}");
        assert_eq!(told(&s), Vec::<PathBuf>::new(), "{folder}");
        assert_eq!(notices(&s, session), Vec::<String>::new(), "{folder}");
    }
}
