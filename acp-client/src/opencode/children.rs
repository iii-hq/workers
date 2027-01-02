//! An execution ends, but the parent can start the same child again.
use super::acp::{Out, Refusal, too_much};
use super::server::{Server, id, lost};
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio::task::JoinSet;

/// The most sub-agents of a chat that are followed, and of a parent in one
/// answer.
const MOST: usize = 128;

#[derive(Default)]
pub(super) struct Children(HashMap<String, Child>);

struct Child {
    parent: String,
    title: String,
    running: bool,
}

impl Children {
    /// On resume no creation event is replayed. Follow only links rooted
    /// in this chat, checking each result against the parent we asked for.
    pub(super) async fn restore(server: &Server, root: &str) -> Result<Self, Refusal> {
        let mut known = Self::default();
        let mut parents = vec![root.to_string()];
        while let Some(parent) = parents.pop() {
            let page = server
                .get(&format!("session?parentID={parent}&limit={MOST}"))
                .await?;
            let list = page["data"].as_array().ok_or_else(lost)?;
            // Not by `cursor.next`: OpenCode names one after any list that
            // isn't empty, the last one too.
            if list.len() >= MOST {
                return Err(too_much());
            }
            for info in list {
                if info["parentID"] != parent {
                    continue;
                }
                let key = id(&info["id"])?;
                if key == root || known.0.contains_key(key) {
                    continue;
                }
                known.remember(key, &parent, info)?;
                parents.push(key.into());
            }
        }
        Ok(known)
    }

    fn remember(&mut self, key: &str, parent: &str, info: &Value) -> Result<(), Refusal> {
        if self.0.len() >= MOST && !self.0.contains_key(key) {
            return Err(too_much());
        }
        self.0.entry(key.into()).or_insert_with(|| Child {
            parent: parent.into(),
            title: info["title"]
                .as_str()
                .or(info["agent"].as_str())
                .unwrap_or("OpenCode")
                .into(),
            running: false,
        });
        Ok(())
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub(super) fn parent(&self, session: &str) -> Option<&str> {
        self.0.get(session).map(|child| child.parent.as_str())
    }

    pub(super) async fn observe(
        &mut self,
        out: &mut Out,
        root: &str,
        session: &str,
        name: &str,
        data: &Value,
    ) -> Result<bool, Refusal> {
        if name == "session.created"
            && let Some(parent) = data["parentID"].as_str()
            && (parent == root || self.0.contains_key(parent))
        {
            self.remember(id(&data["sessionID"])?, parent, data)?;
        }
        let Some(child) = self.0.get_mut(session) else {
            return Ok(false);
        };
        if !child.running
            && matches!(
                name,
                "session.created"
                    | "session.execution.started"
                    | "permission.asked"
                    | "form.created"
            )
        {
            child.running = true;
            out.update(
                &child.parent,
                json!({"sessionUpdate":"subagent_update","sessionId":session,
                "title":child.title,"state":{"state":"running"}}),
            )
            .await;
        }
        Ok(true)
    }

    pub(super) async fn ended(&mut self, out: &mut Out, session: &str, state: Value) {
        if let Some(child) = self.0.get_mut(session)
            && child.running
        {
            child.running = false;
            out.update(
                &child.parent,
                json!({"sessionUpdate":"subagent_update","sessionId":session,"state":state}),
            )
            .await;
        }
    }

    /// Start all the interrupts before waiting for any one. On any doubt the
    /// bridge exits, so the worker stops the process instead of reusing it.
    pub(super) async fn interrupt(&self, server: &Server, root: &str) -> Result<(), Refusal> {
        let sessions: Vec<_> = self
            .0
            .iter()
            .filter(|(_, c)| c.running)
            .map(|(key, _)| key.as_str())
            .chain(std::iter::once(root))
            .collect();
        let mut jobs = JoinSet::new();
        for session in &sessions {
            let server = server.clone();
            let path = format!("session/{session}/interrupt");
            jobs.spawn(async move {
                let result = server.call(reqwest::Method::POST, &path, None).await?;
                Ok::<_, Refusal>(result["interrupted"] == true)
            });
        }
        let mut confirmed = true;
        while let Some(result) = jobs.join_next().await {
            confirmed &= matches!(result, Ok(Ok(true)));
        }
        if !confirmed {
            return Err(lost());
        }
        let active = server.get("session/active").await?;
        let active = active["data"].as_object().ok_or_else(lost)?;
        if sessions.iter().any(|key| active.contains_key(*key)) {
            return Err(lost());
        }
        Ok(())
    }
}
