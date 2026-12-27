//! What `slack::message::*` takes, answers and tells.

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::messages::MessageArrived;

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WatchRequest {
    /// Chosen by the caller: 1 to 128 letters, digits, `-`, `_`, `.` or `:`.
    /// Observe slack::message::on-event with it before calling watch.
    #[schemars(length(min = 1, max = 128), regex(pattern = "^[A-Za-z0-9_.:-]+$"))]
    pub watch_id: String,
    /// Slack's link to a channel, to a message (its thread is watched) or to a
    /// person's profile. Instead of `channel`, `thread_ts` and `user`.
    #[serde(default)]
    pub link: Option<String>,
    /// The configured Slack workspace. Absent means the one the link belongs
    /// to, or the default one.
    #[serde(default)]
    pub workspace: Option<String>,
    /// A conversation's id: a channel, a DM or a group DM.
    #[serde(default)]
    pub channel: Option<String>,
    /// With `channel`: only the thread of this message (its `ts`).
    #[serde(default)]
    pub thread_ts: Option<String>,
    /// A user id: only what this person writes, in `channel`, or without one
    /// everywhere the user token can read.
    #[serde(default)]
    pub user: Option<String>,
    /// Also read as the person whose user token is configured, for a
    /// conversation the bot is not in. Following a person without a channel
    /// needs it. With no bot token, everything is read as that person. For a
    /// running watch the last call counts: without it, the bot reads again.
    #[serde(default)]
    pub use_user_token: bool,
    /// When the watch ends by itself (RFC 3339), at most 30 days from now; a
    /// later time counts as 30 days.
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WatchId {
    /// The id `watch` was called with.
    pub watch_id: String,
}

/// What is watched. With both `channel` and `user`: that person there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Thing {
    /// The workspace's configured name.
    pub workspace: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_ts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

impl Thing {
    /// What a page calls it. By its ids: the names are not kept.
    pub fn title(&self) -> String {
        let channel = self.channel.as_deref();
        match (self.user.as_deref(), channel, &self.thread_ts) {
            (Some(user), Some(channel), _) => format!("{user} in {channel}"),
            (Some(user), None, _) => user.to_string(),
            (None, Some(channel), Some(_)) => format!("a thread in {channel}"),
            (None, channel, _) => channel.unwrap_or(&self.workspace).to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Not read for the first time yet.
    Preparing,
    Active,
    /// The channel was archived, or the thread deleted.
    Completed,
    Expired,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StoppedBecause {
    /// The channel was archived, or the thread's first message deleted. What a
    /// person writes is never done.
    Done,
    Expired,
    Unwatched,
    /// Nobody observed the watch for an hour.
    NoObserver,
    /// Slack refused to let it be read 8 times in a row. A service that is down
    /// does not count.
    Unreadable,
    /// Ten times in a row nothing but an app's quick answer to this worker's own
    /// message came.
    NoProgress,
}

/// The newest message seen in the thing, whoever wrote it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Snapshot {
    /// The channel's name, when the token may read it. Only in the first answer
    /// of `watch`: it is not kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_name: Option<String>,
    /// Absent until a message arrives after the watch began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message: Option<MessageArrived>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Health {
    /// Why the last read failed, or why `watch` did not start an ended watch
    /// again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// Messages that wait to be told: for an observer, or for the rest of a burst.
    pub held_messages: u32,
    /// Whether somebody observes slack::message::on-event for this watch.
    pub observed: bool,
}

/// A watch as it stands.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WatchResponse {
    pub watch_id: String,
    /// What a page calls the thing, such as `a thread in C0123`.
    pub title: String,
    #[serde(flatten)]
    pub thing: Thing,
    /// Whether it is also read as the person whose user token is configured.
    pub use_user_token: bool,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_because: Option<StoppedBecause>,
    pub expires_at: DateTime<Utc>,
    pub snapshot: Snapshot,
    pub health: Health,
    /// Only for a watch that has ended, or when `watch` starts it again: the
    /// messages it found and nobody was told of, the oldest first, without
    /// their text. No event follows for these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub untold: Vec<MessageArrived>,
    /// Older ones that `untold` leaves out, when there were more than 50.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub untold_omitted: u32,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// Something new in a watched channel, thread or by a watched person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WatchEvent {
    /// This event. The same when it is told again unchanged.
    pub event_id: String,
    pub watch_id: String,
    #[serde(flatten)]
    pub thing: Thing,
    /// The new messages, the oldest first, without their text. Each keeps its
    /// `event_id`, the one slack::on-message gives it, in whichever event or
    /// answer it comes again: skip one you have seen. Empty when only the watch
    /// ended.
    pub items: Vec<MessageArrived>,
    /// Older new messages that `items` leaves out, when there were more than 50.
    pub omitted: u32,
    /// The last event of this watch.
    pub final_event: bool,
    /// On the last event: why the watch ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_because: Option<StoppedBecause>,
}
