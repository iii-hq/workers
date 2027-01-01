//! The Claude Code sessions a person started in a terminal and no
//! conversation continues (`claude-code::terminals::*`): the ADE asks whether
//! to continue each one in the Chat (`adopt.rs`).
//!
//! Claude Code keeps a record of each process it runs in its folder's
//! `sessions/`. One is asked about when it is a person's terminal
//! (`claude -p` and the SDK say `interactive` too, with another
//! `entrypoint`), its process runs, and something was said in it: before
//! that there is nothing to continue. "Not now" is kept for that session, and
//! so is a session that a conversation took over, or left for a copy: the
//! terminal still has the original.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, MutexGuard};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::surface::{
    TERMINALS_ON_CHANGED_ID, TerminalSession, TerminalSessions, TerminalsSetRequest,
};
use crate::cli::worker::{Worker, transcript_file};
use crate::cli::{adopt, history, peer};

/// The answers kept, the latest: a session is asked about while it is open.
const ANSWERED: usize = 500;

/// What the person answered. Saved with the conversations.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Terminals {
    /// The person asked not to be asked.
    #[serde(default)]
    pub quiet: bool,
    /// Sessions not to ask about again, oldest first.
    #[serde(default)]
    pub answered: Vec<String>,
    /// The first prompt of the sessions seen, read once.
    #[serde(skip)]
    prompts: HashMap<String, String>,
    /// What the observers were last given.
    #[serde(skip)]
    told: Option<TerminalSessions>,
}

impl Terminals {
    pub fn is_default(&self) -> bool {
        !self.quiet && self.answered.is_empty()
    }

    pub(crate) fn answer(&mut self, session: &str) {
        self.answered.retain(|id| id != session);
        self.answered.push(session.to_string());
        let over = self.answered.len().saturating_sub(ANSWERED);
        self.answered.drain(..over);
    }
}

/// The records of the terminals open now, in the Claude Code folder `folder`.
fn open(folder: &Path) -> Vec<Value> {
    let Ok(records) = std::fs::read_dir(folder.join("sessions")) else {
        return Vec::new();
    };
    records
        .flatten()
        .filter_map(|entry| peer::session_file(&entry.path()))
        .filter(|said| {
            said["kind"] == "interactive"
                && said["entrypoint"] == "cli"
                && said["pid"]
                    .as_u64()
                    .and_then(|pid| u32::try_from(pid).ok())
                    .is_some_and(|pid| peer::runs(pid, said["procStart"].as_str()))
        })
        .collect()
}

impl Worker {
    pub(crate) fn terminals(&self) -> MutexGuard<'_, Terminals> {
        self.terminals.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// `claude-code::terminals::list`, newest first. Reads files.
    pub(crate) fn terminals_list(&self) -> TerminalSessions {
        if self.terminals().quiet {
            return TerminalSessions::default();
        }
        let folder = &self.config.config_dir;
        let mut sessions: Vec<TerminalSession> = Vec::new();
        for said in open(folder) {
            let (Some(id), Some(cwd)) = (said["sessionId"].as_str(), said["cwd"].as_str()) else {
                continue;
            };
            if !adopt::is_uuid(id)
                || sessions.iter().any(|s| s.agent_session_id == id)
                || self.terminals().answered.iter().any(|a| a == id)
                || self.world().sessions.values().any(|s| s.holds(id))
            {
                continue;
            }
            let known = self.terminals().prompts.get(id).cloned();
            let prompt = known.or_else(|| {
                let prompt = history::first_prompt(&transcript_file(folder, cwd, id)?)?;
                let mut terminals = self.terminals();
                terminals.prompts.insert(id.to_string(), prompt.clone());
                Some(prompt)
            });
            let Some(prompt) = prompt else { continue };
            // Until Claude Code names it, `name` is the folder's.
            let title = said["name"]
                .as_str()
                .filter(|name| said["nameSource"] != "derived" && !name.trim().is_empty())
                .map_or(prompt, str::to_string);
            sessions.push(TerminalSession {
                agent_session_id: id.to_string(),
                title,
                cwd: cwd.to_string(),
                started_at_ms: said["startedAt"].as_u64().unwrap_or_default(),
            });
        }
        sessions.sort_by(|a, b| {
            (b.started_at_ms, &a.agent_session_id).cmp(&(a.started_at_ms, &b.agent_session_id))
        });
        TerminalSessions {
            ask: true,
            sessions,
        }
    }

    /// `claude-code::terminals::set`: what the person answered.
    pub(crate) async fn terminals_set(
        self: &Arc<Self>,
        request: TerminalsSetRequest,
    ) -> anyhow::Result<TerminalSessions> {
        if let Some(id) = request.dismiss.iter().find(|id| !adopt::is_uuid(id)) {
            anyhow::bail!(
                "`dismiss` has {id:?}, which is no session: each is a UUID, the `agent_session_id` \
                 that claude-code::terminals::list answers. Nothing was changed"
            );
        }
        {
            let mut terminals = self.terminals();
            for id in &request.dismiss {
                terminals.answer(id);
            }
            if let Some(ask) = request.ask {
                terminals.quiet = !ask;
            }
        }
        // It holds from here on, and a save that failed is tried again.
        if let Err(error) = self.save_now().await {
            tracing::warn!(%error, "an answer about a terminal is not on disk yet");
        }
        self.terminals_tell().await
    }

    /// A conversation goes on in a copy of the session `left`. A terminal may
    /// still have that one, which is not new to the person.
    pub(crate) fn left_for_a_copy(&self, left: Option<String>) {
        if let Some(left) = left {
            self.terminals().answer(&left);
        }
    }

    /// Answers the list as it is now, and tells the observers if it changed.
    pub(crate) async fn terminals_tell(self: &Arc<Self>) -> anyhow::Result<TerminalSessions> {
        let me = self.clone();
        let now = tokio::task::spawn_blocking(move || me.terminals_list()).await?;
        let changed = {
            let mut terminals = self.terminals();
            let changed = terminals.told.as_ref() != Some(&now);
            terminals.told = Some(now.clone());
            changed
        };
        if changed {
            self.call_void(TERMINALS_ON_CHANGED_ID, json!({}));
        }
        Ok(now)
    }

    /// A look at the terminals, while an app observes them.
    pub(crate) async fn terminals_tick(self: &Arc<Self>) {
        if !self.iii.is_observed(TERMINALS_ON_CHANGED_ID) || self.terminals().quiet {
            return;
        }
        if let Err(error) = self.terminals_tell().await {
            tracing::debug!(%error, "looking for Claude Code's terminals failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::sess::Sess;
    use crate::cli::worker::tests_support::{calls, record_calls, worker};

    const ONE: &str = "11111111-0000-4000-8000-000000000000";
    const TWO: &str = "22222222-0000-4000-8000-000000000000";

    struct Fixture {
        dir: tempfile::TempDir,
        w: Arc<Worker>,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(dir.path().join("claude-config/sessions")).unwrap();
            let w = worker(dir.path());
            record_calls(&w);
            Self { dir, w }
        }

        /// The record of a process, `more` over what a terminal's says. The
        /// live process is this test's own.
        fn record(&self, id: &str, more: Value) {
            let mut said = json!({
                "pid": std::process::id(), "sessionId": id, "cwd": "/w/acme-web", "startedAt": 5,
                "kind": "interactive", "entrypoint": "cli", "status": "idle",
                "name": "acme-web-a1", "nameSource": "derived",
            });
            for (key, value) in more.as_object().unwrap() {
                said[key] = value.clone();
            }
            let file = self.dir.path().join("claude-config/sessions");
            std::fs::write(file.join(format!("{id}.json")), said.to_string()).unwrap();
        }

        /// The first prompt of the session `id`.
        fn prompt(&self, id: &str, text: &str) {
            let folder = self.dir.path().join("claude-config/projects/-w-acme-web");
            std::fs::create_dir_all(&folder).unwrap();
            let line = json!({
                "type": "user", "uuid": "u1", "timestamp": "2026-12-31T04:00:01.000Z",
                "message": { "role": "user", "content": text },
            });
            std::fs::write(folder.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
        }

        fn ids(&self) -> Vec<String> {
            let list = self.w.terminals_list();
            list.sessions
                .into_iter()
                .map(|s| s.agent_session_id)
                .collect()
        }

        fn told(&self) -> usize {
            calls(&self.w)
                .iter()
                .filter(|(function, _)| function == TERMINALS_ON_CHANGED_ID)
                .count()
        }
    }

    // Prevents: a question about a session with nothing to continue, or one
    // named after its folder once Claude Code has a name for it.
    #[test]
    fn a_terminal_is_asked_about_once_something_was_said_there() {
        let f = Fixture::new();
        f.record(ONE, json!({}));
        assert_eq!(f.ids(), Vec::<String>::new());
        f.prompt(ONE, "Fix the login\nredirect");
        let expected = |title: &str| TerminalSessions {
            ask: true,
            sessions: vec![TerminalSession {
                agent_session_id: ONE.into(),
                title: title.into(),
                cwd: "/w/acme-web".into(),
                started_at_ms: 5,
            }],
        };
        assert_eq!(f.w.terminals_list(), expected("Fix the login\nredirect"));
        f.record(
            ONE,
            json!({ "name": "Login redirect", "nameSource": "auto" }),
        );
        assert_eq!(f.w.terminals_list(), expected("Login redirect"));
        // A newer one comes first.
        f.record(TWO, json!({ "startedAt": 9 }));
        f.prompt(TWO, "Hi");
        assert_eq!(f.ids(), [TWO, ONE]);
    }

    // Prevents: a session that began with a command left out, however long
    // Claude worked on it, or one asked about for a command it only printed.
    #[test]
    fn a_session_that_began_with_a_command_is_named_after_it() {
        let f = Fixture::new();
        f.record(ONE, json!({}));
        f.prompt(
            ONE,
            "<command-name>/code-review</command-name>\n<command-args>123</command-args>",
        );
        assert_eq!(f.ids(), Vec::<String>::new());
        let replies = |content: Value| {
            let reply = json!({
                "type": "assistant", "uuid": "a1", "parentUuid": "u1",
                "message": { "id": "m1", "model": "claude-opus-5-6", "content": [content] },
            });
            let file = transcript_file(&f.w.config.config_dir, "/w/acme-web", ONE).unwrap();
            let said = std::fs::read_to_string(&file).unwrap();
            std::fs::write(&file, format!("{said}{reply}\n")).unwrap();
        };
        // Until Claude says something `adopt` finds no messages to continue.
        replies(json!({ "type": "tool_use", "id": "t1", "name": "Bash", "input": {} }));
        assert_eq!(f.ids(), Vec::<String>::new());
        replies(json!({ "type": "text", "text": "On it." }));
        assert_eq!(f.w.terminals_list().sessions[0].title, "/code-review 123");
    }

    // Prevents: an answer said to have failed that holds all the same: it
    // does, and the save is tried again.
    #[tokio::test]
    async fn an_answer_holds_when_the_disk_does_not_take_it() {
        let f = Fixture::new();
        f.record(ONE, json!({}));
        f.prompt(ONE, "Hi");
        let state = &f.w.config.state_dir;
        let _ = std::fs::remove_dir_all(state);
        std::fs::write(state, "not a folder").unwrap();
        let off = f.w.terminals_set(TerminalsSetRequest {
            dismiss: vec![ONE.into()],
            ask: None,
        });
        assert_eq!(off.await.unwrap().sessions, []);
    }

    // Prevents: a question about a script's run, an app's, the daemon's, a
    // process that ended, or a session a chat has.
    #[tokio::test]
    async fn what_is_no_open_terminal_of_the_persons_is_left_out() {
        let f = Fixture::new();
        f.prompt(ONE, "Hi");
        for not_one in [
            json!({ "entrypoint": "sdk-cli" }),
            json!({ "entrypoint": "sdk-ts" }),
            json!({ "entrypoint": null }),
            json!({ "kind": "bg" }),
            json!({ "pid": u32::MAX }),
            json!({ "sessionId": "../../secrets" }),
        ] {
            f.record(ONE, not_one.clone());
            assert_eq!(f.ids(), Vec::<String>::new(), "{not_one}");
        }
        f.record(ONE, json!({}));
        assert_eq!(f.ids(), [ONE]);
        let mut s = Sess::new("c1", "/w/acme-web");
        s.claude_session_id = Some(ONE.into());
        f.w.world().sessions.insert("c1".into(), s);
        assert_eq!(f.ids(), Vec::<String>::new());
    }

    // Prevents: "Not now" that asks again, here or after a restart of the
    // worker, or that silences the other sessions too.
    #[tokio::test]
    async fn not_now_is_kept_for_that_session() {
        let f = Fixture::new();
        for id in [ONE, TWO] {
            f.record(id, json!({}));
            f.prompt(id, "Hi");
        }
        let dismiss = TerminalsSetRequest {
            dismiss: vec![ONE.into()],
            ask: None,
        };
        let left = f.w.terminals_set(dismiss).await.unwrap();
        assert_eq!(left.sessions.len(), 1);
        assert_eq!(f.ids(), [TWO]);
        let again = worker(f.dir.path());
        again.load_state().await;
        assert_eq!(again.terminals().answered, [ONE]);
        assert_eq!(again.terminals_list(), left);
    }

    // Prevents: an answer that was not kept said to be, or half of one kept.
    #[tokio::test]
    async fn an_answer_about_no_session_is_refused_whole() {
        let f = Fixture::new();
        f.record(ONE, json!({}));
        f.prompt(ONE, "Hi");
        let answer = f.w.terminals_set(TerminalsSetRequest {
            dismiss: vec![ONE.into(), "no id".into()],
            ask: Some(false),
        });
        let refused = answer.await.unwrap_err().to_string();
        assert!(
            refused.contains("no id") && refused.contains("UUID"),
            "{refused}"
        );
        assert_eq!(f.ids(), [ONE]);
    }

    // Prevents: a person who turned the question off asked again, or one who
    // turned it back on left without it.
    #[tokio::test]
    async fn the_question_can_be_turned_off_and_on() {
        let f = Fixture::new();
        f.record(ONE, json!({}));
        f.prompt(ONE, "Hi");
        let ask = |ask| TerminalsSetRequest {
            dismiss: Vec::new(),
            ask: Some(ask),
        };
        let off = f.w.terminals_set(ask(false)).await.unwrap();
        assert_eq!((off.ask, off.sessions.len()), (false, 0));
        let again = worker(f.dir.path());
        again.load_state().await;
        assert!(!again.terminals_list().ask);
        let on = f.w.terminals_set(ask(true)).await.unwrap();
        assert_eq!((on.ask, on.sessions.len()), (true, 1));
    }

    // Prevents: every open app reading the list again at each look, with
    // nothing new to show.
    #[tokio::test]
    async fn observers_are_told_of_a_change_once() {
        let f = Fixture::new();
        f.w.terminals_tell().await.unwrap();
        let first = f.told();
        f.w.terminals_tell().await.unwrap();
        assert_eq!(f.told(), first);
        f.record(ONE, json!({}));
        f.prompt(ONE, "Hi");
        f.w.terminals_tell().await.unwrap();
        f.w.terminals_tell().await.unwrap();
        assert_eq!(f.told(), first + 1);
    }

    #[test]
    fn only_the_latest_answers_are_kept() {
        let mut terminals = Terminals::default();
        for n in 0..=ANSWERED {
            terminals.answer(&n.to_string());
        }
        terminals.answer("1");
        assert_eq!(terminals.answered.len(), ANSWERED);
        assert_eq!(terminals.answered.first().map(String::as_str), Some("2"));
        assert_eq!(terminals.answered.last().map(String::as_str), Some("1"));
    }
}
