//! Claude Code's own name for a conversation (the `ai-title` lines of its
//! transcript), passed on to the harness (`harness::agent-named`), which
//! decides whether the conversation takes it.

use std::sync::Arc;

use serde_json::json;

use crate::cli::worker::Worker;

const AGENT_NAMED: &str = "harness::agent-named";

/// What the harness was last given, so only a change goes out. Not saved: a
/// worker that starts again gives the name once more, and the harness writes
/// nothing for the same one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Named {
    title: Option<String>,
    /// The title of a call that failed, for the next one.
    owed: Option<String>,
}

impl Worker {
    /// [`Worker::pass_name`] after the conversation's earlier ones.
    pub(crate) fn queue_name(self: &Arc<Self>, id: &str, title: Option<&str>) {
        let (me, session, title) = (self.clone(), id.to_string(), title.map(str::to_string));
        self.with(id, |s| {
            s.naming.push(Box::pin(async move {
                me.pass_name(&session, title.as_deref()).await;
            }))
        });
    }

    /// Gives the harness the name `title` when it changed; without one, the
    /// name a failed call still owes.
    async fn pass_name(&self, id: &str, title: Option<&str>) {
        let title = title.map(str::trim).filter(|t| !t.is_empty());
        let title = self.with(id, |s| {
            // A sub-agent keeps the name of its task.
            if s.parent.is_some() || s.delegated {
                return None;
            }
            let owed = s.named.owed.take();
            let title = (title.map(str::to_string).or(owed))
                .filter(|title| s.named.title.as_ref() != Some(title))?;
            s.named.title = Some(title.clone());
            Some(title)
        });
        let Some(Some(title)) = title else {
            return;
        };
        let payload = json!({ "session_id": id, "title": title });
        if let Err(error) = self.call(AGENT_NAMED, payload, 5_000).await {
            // Given again at the next one, or when a turn's end is reported;
            // a harness from before the function keeps the title it has.
            tracing::debug!(session = %id, %error, "the harness did not take Claude Code's name for the conversation");
            self.with(id, |s| {
                s.named.title = None;
                s.named.owed = Some(title);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::Value;

    use super::*;
    use crate::cli::sess::{Sess, Turn};
    use crate::cli::util::now_ms;
    use crate::cli::worker::tests_support;

    fn worker(root: &Path) -> Arc<Worker> {
        let w = tests_support::worker(root);
        tests_support::record_calls(&w);
        w.world()
            .sessions
            .insert("s1".into(), Sess::new("s1", "/tmp"));
        w
    }

    fn named(title: &str) -> (String, Value) {
        (
            AGENT_NAMED.to_string(),
            json!({"session_id": "s1", "title": title}),
        )
    }

    // Prevents: a call for each of the many times Claude Code writes the
    // same title, and a changed one that never reaches the Chat.
    #[tokio::test]
    async fn a_name_goes_out_when_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        w.pass_name("s1", Some("Retry delays")).await;
        w.pass_name("s1", Some("Retry delays")).await;
        w.pass_name("s1", None).await;
        w.pass_name("s1", Some("Retry caps")).await;
        assert_eq!(
            tests_support::calls(&w),
            [named("Retry delays"), named("Retry caps")]
        );
    }

    // Prevents: an older name over a newer one, when two follow each other
    // while the harness is slow to answer the first.
    #[tokio::test]
    async fn names_go_out_in_the_order_they_came() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        tests_support::reply(
            &w,
            AGENT_NAMED,
            |p| json!({"__wait_ms": if p["title"] == "First" { 50 } else { 0 }}),
        );
        w.queue_name("s1", Some("First"));
        w.queue_name("s1", Some("Second"));
        w.with("s1", |s| s.naming.push(Box::pin(async {})))
            .unwrap()
            .await
            .unwrap();
        let sent: Vec<_> = tests_support::calls(&w)
            .into_iter()
            .map(|(function, payload)| (function, payload["title"].clone()))
            .collect();
        let answered = format!("{AGENT_NAMED}#answered");
        assert_eq!(
            sent.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>(),
            [AGENT_NAMED, &answered, AGENT_NAMED, &answered]
        );
        assert_eq!(sent[0].1, "First");
        assert_eq!(sent[2].1, "Second");
    }

    // Prevents: a provisional title for good when the harness was away for the
    // last one, as the calls after a turn's end give no title.
    #[tokio::test]
    async fn one_the_harness_did_not_take_goes_out_again() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        tests_support::reply(&w, AGENT_NAMED, |_| json!({"__error": "not found"}));
        let named = named("Retry delays");
        w.pass_name("s1", Some("Retry delays")).await;
        w.pass_name("s1", None).await;
        assert_eq!(tests_support::calls(&w), [named.clone(), named.clone()]);
        tests_support::reply(&w, AGENT_NAMED, |_| json!({}));
        w.pass_name("s1", None).await;
        w.pass_name("s1", None).await;
        assert_eq!(tests_support::calls(&w).len(), 3);
    }

    // Prevents: a missed name that waits for Claude Code's next title, which
    // may never come: the end of a turn gives it again.
    #[tokio::test]
    async fn a_missed_name_goes_out_again_when_a_turn_ends() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        tests_support::reply(&w, AGENT_NAMED, |_| json!({"__error": "not found"}));
        w.pass_name("s1", Some("Retry delays")).await;
        tests_support::reply(&w, AGENT_NAMED, |_| json!({}));
        w.with("s1", |s| s.turn = Some(Turn::new("t1", now_ms())));
        w.end_turn("s1", "completed", json!({}), false).await;
        w.with("s1", |s| s.naming.push(Box::pin(async {})))
            .unwrap()
            .await
            .unwrap();
        let sent: Vec<_> = tests_support::calls(&w)
            .into_iter()
            .filter(|(function, _)| function == AGENT_NAMED)
            .collect();
        assert_eq!(sent, [named("Retry delays"), named("Retry delays")]);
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
}
