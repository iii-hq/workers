//! A notification as the consoles and the functions have it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Urgency {
    /// Shown without a sound.
    Low,
    /// One sound; it goes once the person saw it.
    #[default]
    Normal,
    /// One sound; it stays on every console until it is closed or withdrawn.
    Urgent,
}

/// What iii itself tells of, in the harness's words. An agent, and an observer
/// it made, names its own topic: under one of these its words would pass for
/// iii's.
pub const OWN_TOPICS: [&str; 4] = ["needs-you", "failed", "limit", DONE];
/// The one of them that asks nothing of the person.
pub const DONE: &str = "done";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Notification {
    /// This worker's own name for it.
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The chat it is about, which a click opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// iii made the call for an agent of `session_id`. Without it, that it is
    /// from this chat is only what the caller says.
    #[serde(default)]
    pub by_agent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    #[serde(default)]
    pub urgency: Urgency,
    /// An https address, shown with its host in a console and nowhere else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Rises with every change, also over a restart.
    pub revision: u64,
    /// The revision that last brought something to ring for.
    pub news: u64,
    /// When it was sent, by this worker's clock.
    pub at_ms: i64,
}

impl Notification {
    /// Whoever has the chat on screen sees it there. Anything else that is sent
    /// stands nowhere but in the notification.
    pub fn stands_in_the_chat(&self) -> bool {
        let topic = self.topic.as_deref();
        !self.by_agent && topic.is_some_and(|topic| OWN_TOPICS.contains(&topic))
    }
}

/// What a device does, as its person set it there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Shows {
    #[serde(default)]
    pub sound: bool,
    /// The system's own notifications.
    #[serde(default)]
    pub system: bool,
}

impl Default for Shows {
    /// What a console does for a person who set nothing there.
    fn default() -> Self {
        Self {
            sound: true,
            system: false,
        }
    }
}
