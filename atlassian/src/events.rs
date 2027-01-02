//! `atlassian::jira::on-changed`: the private function this worker calls once Jira has confirmed a change it made.
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const ON_CHANGED: &str = "atlassian::jira::on-changed";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Created,
    Updated,
    Moved,
    Commented,
    CommentChanged,
    AddedToSprint,
}

/// What an observer gets. Issues are other people's words and can be confidential, so it has names and ids and nothing
/// that stands in them.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    /// This change's own id.
    pub event_id: String,
    /// The site's name in the settings.
    pub site: String,
    /// The issue's key.
    pub issue: String,
    pub kind: Kind,
    /// With `updated` and `moved`: what was changed, by its name or, for the site's own fields, its id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    /// With `commented` and `comment_changed`: the comment's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// With `added_to_sprint`: the sprint's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sprint: Option<u64>,
}

impl Changed {
    pub fn new(site: &str, issue: &str, kind: Kind) -> Self {
        Self {
            event_id: String::new(),
            site: site.to_owned(),
            issue: issue.to_owned(),
            kind,
            fields: Vec::new(),
            comment: None,
            sprint: None,
        }
    }
}

pub fn register(iii: &IIIClient) {
    iii.register_function(
        ON_CHANGED,
        RegisterFunction::new(|event: Changed| Ok::<_, Error>(event))
            .description(
                "Called after Jira has confirmed a change made through this worker: an issue created, changed or moved, a comment written or changed, an issue put into a sprint (one call for each issue). It says which issue and what kind of change, not what stands there now: read that with atlassian::jira::issues::get. It knows nothing of changes made in Jira itself. A change that ended in OUTCOME_UNKNOWN has no call, though it may have been made. Filter on input.site, input.issue or input.kind. Nothing is replayed: observe first, then read once. A function that changes an issue here is called again for its own change.",
            )
            .metadata(json!({ "title": "Jira confirmed a change" }))
            .private(),
    );
}

/// Calls [`ON_CHANGED`] while somebody observes it.
pub struct Events {
    iii: Arc<IIIClient>,
    /// Jira gives a change no number. This one differs across restarts too.
    started: u128,
    told: AtomicU64,
}

impl Events {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        let started = SystemTime::now().duration_since(UNIX_EPOCH);
        Self {
            iii,
            started: started.map_or(0, |since| since.as_millis()),
            told: AtomicU64::new(0),
        }
    }

    /// The change is made, whatever happens here: a failure only goes to the log.
    pub async fn tell(&self, mut event: Changed) {
        if !self.iii.is_observed(ON_CHANGED) {
            return;
        }
        event.fields.sort();
        let number = self.told.fetch_add(1, Ordering::Relaxed);
        event.event_id = format!("{}/{}@{}-{number}", event.site, event.issue, self.started);
        let request = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(ON_CHANGED, json!(event))
        };
        if let Err(error) = self.iii.call(request).await {
            tracing::warn!(%error, "nobody was told of a change in Jira");
        }
    }
}
