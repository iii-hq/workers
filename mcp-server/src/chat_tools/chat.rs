//! Opening one chat, and the chats above it.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::ask;
use super::may::{Access, Answer, May, asked};
use crate::bus::Bus;

const GET_FN: &str = "session::get";
/// How far up a chat's parents are followed, as in the harness.
const MAX_DEPTH: usize = 64;

/// A chat these tools may show.
pub struct Chat {
    pub id: String,
    pub title: String,
    /// The chat at the top of its tree, itself when nothing started it.
    pub root: String,
    /// Whether another harness than iii's own loop runs it.
    pub foreign: bool,
}

/// A non-empty string of a session's metadata; an empty one is no link.
fn link<'a>(meta: &'a Value, key: &str) -> Option<&'a str> {
    meta["metadata"][key].as_str().filter(|id| !id.is_empty())
}

/// Whether a record is one a person sees as a chat of its own: no automation's
/// or test's, no side chat.
fn is_chat(meta: &Value) -> bool {
    meta["kind"].as_str().unwrap_or("user") == "user"
        && link(meta, "side_chat_of").is_none()
        && meta["metadata"]["side_chat_question"].is_null()
}

/// Reads session records, each once.
pub struct Records<'a, B> {
    bus: &'a B,
    seen: HashMap<String, Option<Value>>,
}

impl<'a, B: Bus> Records<'a, B> {
    pub fn new(bus: &'a B) -> Self {
        Self {
            bus,
            seen: HashMap::new(),
        }
    }

    async fn get(&mut self, id: &str) -> Result<Option<Value>, String> {
        if let Some(meta) = self.seen.get(id) {
            return Ok(meta.clone());
        }
        let answer = ask(
            self.bus,
            "session-manager",
            GET_FN,
            json!({ "session_id": id }),
        )
        .await?;
        let meta = Some(answer["meta"].clone()).filter(Value::is_object);
        self.seen.insert(id.to_string(), meta.clone());
        Ok(meta)
    }

    /// The ids above `meta`, nearest first. `None` when one of them, or `meta`
    /// itself, is not for these tools: what a side chat starts belongs to it. Nor
    /// is a chat whose parents go round or up further than [`MAX_DEPTH`]: nobody
    /// can say what it belongs to.
    pub async fn above(&mut self, meta: &Value) -> Result<Option<Vec<String>>, String> {
        let own = meta["session_id"].as_str().unwrap_or_default().to_string();
        let mut above: Vec<String> = Vec::new();
        let mut meta = meta.clone();
        loop {
            if !is_chat(&meta) {
                return Ok(None);
            }
            let Some(parent) = link(&meta, "parent_session_id").map(str::to_string) else {
                return Ok(Some(above));
            };
            if above.len() >= MAX_DEPTH || parent == own || above.contains(&parent) {
                return Ok(None);
            }
            // One that is gone still is the top, as for the harness.
            let next = self.get(&parent).await?;
            above.push(parent);
            match next {
                Some(next) => meta = next,
                None => return Ok(Some(above)),
            }
        }
    }

    /// Whether the session `id` is somewhere below `chat`.
    pub async fn is_below(&mut self, id: &str, chat: &str) -> Result<bool, String> {
        let Some(meta) = self.get(id).await? else {
            return Ok(false);
        };
        let above = self.above(&meta).await?;
        Ok(above.is_some_and(|above| above.iter().any(|id| id == chat)))
    }

    /// The chat with this id, if the caller may have this `access` to it. One
    /// that does not exist and one that is not for these tools get the same
    /// answer.
    pub async fn open<M: May>(
        &mut self,
        may: &M,
        id: &str,
        access: Access,
    ) -> Result<Chat, String> {
        let id = id.trim();
        if id.is_empty() {
            return Err("chat_id is required".into());
        }
        let unknown = || format!("no chat has the id `{id}`");
        let meta = self.get(id).await?.ok_or_else(unknown)?;
        let above = self.above(&meta).await?.ok_or_else(unknown)?;
        match asked(may, id, access).await {
            Answer::Yes => {}
            Answer::No(reason) => return Err(format!("not allowed: {reason}")),
            Answer::Hidden => return Err(unknown()),
        }
        Ok(Chat {
            id: id.to_string(),
            title: meta["title"].as_str().unwrap_or_default().to_string(),
            foreign: meta["harness"]
                .as_str()
                .or(meta["metadata"]["agent"].as_str())
                .is_some_and(|harness| harness != "iii"),
            root: above.last().cloned().unwrap_or_else(|| id.to_string()),
        })
    }
}
