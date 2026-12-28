//! Whether the caller may see a chat. The endpoint that offers the tools says
//! so; this module only asks, at every place a chat is shown.
//!
//! `iii_project_list` is not asked about: it names projects and no chat. An
//! endpoint whose callers may not see every project does not offer it.

use std::future::Future;
use std::time::Duration;

/// Longest an answer may take. None in time is a no, in the words for a chat
/// that does not exist: only an answer may say that there is one.
const PATIENCE: Duration = Duration::from_secs(4);

/// What the caller wants to do with a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// See it in a list, or named as another chat's parent.
    List,
    Read,
    /// Hear where it stands, and what it asks a person.
    Wait,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Yes,
    /// No, and the caller is told so, with the reason.
    No(String),
    /// No, in the words for a chat that does not exist.
    Hidden,
}

/// An endpoint's own rule. It knows its caller; there is no default, so an
/// endpoint cannot forget to have one.
pub trait May: Send + Sync {
    fn may(&self, chat_id: &str, access: Access) -> impl Future<Output = Answer> + Send;
}

/// For an endpoint whose callers reach the same chats without these tools:
/// `/mcp`, where the operator's rules already decide what `iii_call` calls.
pub struct Everything;

impl May for Everything {
    async fn may(&self, _: &str, _: Access) -> Answer {
        Answer::Yes
    }
}

/// `may`'s answer, or a no when it does not come.
pub async fn asked<M: May>(may: &M, chat_id: &str, access: Access) -> Answer {
    tokio::time::timeout(PATIENCE, may.may(chat_id, access))
        .await
        .unwrap_or(Answer::Hidden)
}
