//! Claude Code's own name for a conversation (the `ai-title` lines of its
//! transcript) and its one-line summary of the work (`detail` in the
//! background session's job record), passed on to the harness
//! (`harness::agent-named`), which decides whether the conversation takes
//! them.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::cli::worker::Worker;

const AGENT_NAMED: &str = "harness::agent-named";
/// Claude Code writes the summary of a turn a while after its end.
const AFTER_END: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(50)];

/// What the harness was last given, so only a change goes out. Not saved: a
/// worker that starts again gives them once more, and the harness writes
/// nothing for the same ones.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Named {
    title: Option<String>,
    summary: Option<String>,
    /// The title of a call that failed, for the next one.
    owed: Option<String>,
    /// The person's last prompt, which Claude Code writes as the summary of a
    /// turn until it has one.
    prompt: Option<String>,
}

/// Whether `summary` only repeats `prompt`, either of them cut short.
fn repeats(summary: &str, prompt: &str) -> bool {
    let words = |t: &str| {
        let t = t.trim().trim_end_matches(['…', '.']);
        t.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let (summary, prompt) = (words(summary), words(prompt));
    !summary.is_empty()
        && (prompt.starts_with(&summary) || (prompt.len() >= 40 && summary.starts_with(&prompt)))
}

/// The summary in the job record of the background session `bg`, of the
/// Claude session `claude`. None when the record can't be read or is another
/// session's, and when it says how the job ended or failed, not its work.
fn summary(config_dir: &Path, bg: &str, claude: &str) -> Option<String> {
    if bg.is_empty() || bg.contains(['/', '\\']) || bg.starts_with('.') {
        return None;
    }
    let raw = std::fs::read(config_dir.join("jobs").join(bg).join("state.json")).ok()?;
    let job: Value = serde_json::from_slice(&raw).ok()?;
    let detail = job["detail"].as_str()?.trim();
    let about_work =
        !detail.is_empty() && job["state"] != detail && !detail.starts_with("API Error");
    (job["sessionId"] == claude && about_work).then(|| detail.to_string())
}

impl Worker {
    pub(crate) fn note_prompt(&self, id: &str, prompt: Option<&str>) {
        self.with(id, |s| s.named.prompt = prompt.map(str::to_string));
    }

    /// [`Worker::pass_name`] after the conversation's earlier ones.
    pub(crate) fn queue_name(self: &Arc<Self>, id: &str, title: Option<&str>) {
        let (me, session, title) = (self.clone(), id.to_string(), title.map(str::to_string));
        self.with(id, |s| {
            s.naming.push(Box::pin(async move {
                me.pass_name(&session, title.as_deref()).await;
            }))
        });
    }

    /// Gives the harness the name `title` and the current summary, when
    /// either changed.
    async fn pass_name(&self, id: &str, title: Option<&str>) {
        let config_dir = self.claude_config(id).config_dir;
        let title = title.map(str::trim).filter(|t| !t.is_empty());
        // A sub-agent keeps the name of its task.
        let job = self.with(id, |s| {
            (s.parent.is_none() && !s.delegated)
                .then(|| (s.bg.clone(), s.claude_session_id.clone()))
        });
        let Some(Some((bg, claude))) = job else {
            return;
        };
        let summary = (bg.as_deref())
            .zip(claude.as_deref())
            .and_then(|(bg, claude)| summary(&config_dir, bg, claude));
        let payload = self.with(id, |s| {
            let mut payload = json!({ "session_id": id });
            let owed = s.named.owed.take();
            let title = title.map(str::to_string).or(owed);
            if let Some(title) = title.filter(|t| s.named.title.as_ref() != Some(t)) {
                payload["title"] = json!(title);
                s.named.title = Some(title);
            }
            let prompt = s.named.prompt.as_deref();
            let summary = summary
                .filter(|t| s.named.summary.as_ref() != Some(t))
                .filter(|t| !prompt.is_some_and(|p| repeats(t, p)));
            if let Some(summary) = summary {
                payload["description"] = json!(summary);
                s.named.summary = Some(summary);
            }
            (payload.as_object().is_some_and(|p| p.len() > 1)).then_some(payload)
        });
        let Some(Some(payload)) = payload else {
            return;
        };
        if let Err(error) = self.call(AGENT_NAMED, payload.clone(), 5_000).await {
            // Given again at the next one; a harness from before the function
            // keeps the title it has.
            tracing::debug!(session = %id, %error, "the harness did not take Claude Code's name for the conversation");
            self.with(id, |s| {
                s.named.title = None;
                s.named.summary = None;
                s.named.owed = payload["title"].as_str().map(str::to_string);
            });
        }
    }

    /// The summary of a turn that ended, once Claude Code has written it.
    pub(crate) fn pass_summary_later(self: &Arc<Self>, id: &str) {
        let (me, id) = (Arc::downgrade(self), id.to_string());
        tokio::spawn(async move {
            for wait in AFTER_END {
                tokio::time::sleep(wait).await;
                let Some(me) = me.upgrade() else {
                    return;
                };
                me.queue_name(&id, None);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::sess::Sess;
    use crate::cli::worker::tests_support;

    fn job(w: &Worker, state: Value) {
        let folder = w.config.config_dir.join("jobs").join("ab12");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("state.json"), state.to_string()).unwrap();
    }

    fn sess() -> Sess {
        let mut s = Sess::new("s1", "/tmp");
        s.bg = Some("ab12".into());
        s.claude_session_id = Some("c1".into());
        s
    }

    fn worker(root: &Path) -> Arc<Worker> {
        let w = tests_support::worker(root);
        tests_support::record_calls(&w);
        w.world().sessions.insert("s1".into(), sess());
        w
    }

    // Prevents: a call for each of the many times Claude Code writes the
    // same title, and a changed one that never reaches the Chat.
    #[tokio::test]
    async fn a_name_and_a_summary_go_out_when_they_change() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        job(
            &w,
            json!({"sessionId": "c1", "state": "working", "detail": "reading retry.ts"}),
        );
        w.pass_name("s1", Some("Retry delays")).await;
        w.pass_name("s1", Some("Retry delays")).await;
        w.pass_name("s1", Some("Retry caps")).await;
        assert_eq!(
            tests_support::calls(&w),
            [
                (
                    AGENT_NAMED.to_string(),
                    json!({"session_id": "s1", "title": "Retry delays", "description": "reading retry.ts"})
                ),
                (
                    AGENT_NAMED.to_string(),
                    json!({"session_id": "s1", "title": "Retry caps"})
                ),
            ]
        );
    }

    // Prevents: the person's own message shown as the description until Claude
    // Code writes its summary (seen with 2.1.357).
    #[tokio::test]
    async fn the_prompt_is_no_summary() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let prompt = "In two short sentences, how do lighthouses tell ships apart?\nNo tools.";
        w.note_prompt("s1", Some(prompt));
        let detail = |d: &str| {
            job(
                &w,
                json!({"sessionId": "c1", "state": "working", "detail": d}),
            )
        };
        for repeated in [
            "In two short sentences, how do lighthouses tell ships apart? No tools.",
            "In two short sentences, how do light…",
        ] {
            detail(repeated);
            w.pass_name("s1", None).await;
        }
        assert!(tests_support::calls(&w).is_empty());
        detail("answered: by the rhythm of their light");
        w.pass_name("s1", None).await;
        assert_eq!(
            tests_support::calls(&w),
            [(
                AGENT_NAMED.to_string(),
                json!({"session_id": "s1", "description": "answered: by the rhythm of their light"})
            )]
        );
    }

    // Prevents: a provisional title for good when the harness was away for the
    // last one, as the calls after a turn's end give no title.
    #[tokio::test]
    async fn one_the_harness_did_not_take_goes_out_again() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        tests_support::reply(&w, AGENT_NAMED, |_| json!({"__error": "not found"}));
        let named = (
            AGENT_NAMED.to_string(),
            json!({"session_id": "s1", "title": "Retry delays"}),
        );
        w.pass_name("s1", Some("Retry delays")).await;
        w.pass_name("s1", None).await;
        assert_eq!(tests_support::calls(&w), [named.clone(), named.clone()]);
        tests_support::reply(&w, AGENT_NAMED, |_| json!({}));
        w.pass_name("s1", None).await;
        w.pass_name("s1", None).await;
        assert_eq!(tests_support::calls(&w).len(), 3);
    }

    #[tokio::test]
    async fn a_sub_agent_keeps_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        w.with("s1", |s| s.delegated = true);
        w.pass_name("s1", Some("Retry delays")).await;
        w.with("s1", |s| {
            s.delegated = false;
            s.parent = Some("s0".into());
        });
        w.pass_name("s1", Some("Retry delays")).await;
        assert!(tests_support::calls(&w).is_empty());
    }

    #[test]
    fn a_record_that_says_nothing_of_the_work_gives_no_summary() {
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        let read = || summary(&w.config.config_dir, "ab12", "c1");
        assert_eq!(read(), None);
        for (state, detail, session) in [
            ("stopped", "stopped", "c1"),
            ("blocked", "API Error: Connection lost", "c1"),
            ("working", " ", "c1"),
            ("working", "reading retry.ts", "c2"),
        ] {
            job(
                &w,
                json!({"sessionId": session, "state": state, "detail": detail}),
            );
            assert_eq!(read(), None, "{detail}");
        }
        job(
            &w,
            json!({"sessionId": "c1", "state": "done", "detail": "fixed"}),
        );
        assert_eq!(read(), Some("fixed".into()));
        assert_eq!(summary(&w.config.config_dir, "../ab12", "c1"), None);
    }
}
