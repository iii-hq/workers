//! What an observer of `github::on-notification` gets.

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The most `items` of an event.
const MOST: usize = 30;

/// Something new in one pull request or issue that concerns the signed-in account. It says where to read, never what stands there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AccountNotification {
    /// This event, the same when it is delivered again: `thread_id` and `updated_at`.
    pub event_id: String,
    /// GitHub's id of the notification thread: one for each pull request or issue.
    pub thread_id: String,
    /// "owner/name".
    pub repo: String,
    #[serde(rename = "type")]
    pub subject: NotificationType,
    /// The number of the pull request or issue.
    pub number: u64,
    /// Why it concerns the account, as GitHub says it: mention, team_mention, review_requested, assign, author, comment, state_change, manual and others. It is one reason for the whole thread, not what happened last.
    pub reason: String,
    /// When the thread last changed.
    pub updated_at: DateTime<Utc>,
    /// What changed, the oldest first, one entry each. Never empty.
    pub items: Vec<NotificationItem>,
    /// Older changes left out of `items`, which has at most 30.
    pub omitted_items: usize,
}

/// One change. Who made it and what it says is on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NotificationItem {
    /// This change, the same in whichever event it comes: skip one you have seen.
    pub event_id: String,
    /// What somebody else did, as the timeline of GitHub's REST API calls it: commented, reviewed, closed, merged, review_requested, assigned and others; `line-commented` for a comment in a review thread that is new or was changed; `opened` for a new pull request or issue. Three can be the account's own doing: `committed`, since GitHub names nobody for a push, `line-commented`, when its own reply or push changed somebody else's comment, and `changed`, when the worker did not read what it was, as after a pause.
    pub kind: String,
    /// When it was done; for `changed`, when the thread changed.
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotificationType {
    PullRequest,
    Issue,
}

impl AccountNotification {
    /// Lists these too: each change once, the oldest first, and only the newest
    /// when there are too many.
    pub(super) fn add(&mut self, items: Vec<NotificationItem>) {
        for item in items {
            if self
                .items
                .iter()
                .all(|known| known.event_id != item.event_id)
            {
                self.items.push(item);
            }
        }
        self.items.sort_by_key(|item| item.at);
        let too_many = self.items.len().saturating_sub(MOST);
        self.items.drain(..too_many);
        self.omitted_items += too_many;
    }
}
