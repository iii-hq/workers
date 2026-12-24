//! `items`: what an event is about, one entry for each change. An observer reads
//! them alike whatever its policy, and skips the ones it has seen.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::ends::StoppedBecause;
use super::notifications::{
    CiFailure, CompactEvent, DIGEST_KIND, DigestItem, NotificationPolicy, compact,
};
use super::types::PrEvent;

/// What the profile `all` gets.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FullEvent {
    #[serde(flatten)]
    pub event: PrEvent,
    /// The change this event is about, as every event lists its changes. A long
    /// text is cut here; `detail` has it whole.
    pub items: Vec<DigestItem>,
    /// On the last event: why the watch ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_because: Option<StoppedBecause>,
}
impl FullEvent {
    pub(super) fn new(event: &PrEvent, policy: &NotificationPolicy) -> Self {
        let mut listed = compact(event, policy);
        list(&mut listed);
        Self {
            event: event.clone(),
            items: listed.items,
            stopped_because: listed.stopped_because,
        }
    }
}

/// Lists what a compact event is about, and says of a last one why it is.
pub(super) fn list(event: &mut CompactEvent) {
    // A digest is its items already.
    if event.kind != DIGEST_KIND {
        event.items = one_each(event);
        event.omitted_items = event.omitted_failures;
    }
    let mut kinds = event.items.iter().map(|i| i.kind.as_str());
    event.stopped_because = kinds.find_map(StoppedBecause::told_as);
}
fn one_each(event: &CompactEvent) -> Vec<DigestItem> {
    let item = |event_id: &str, failure: Option<CiFailure>| DigestItem {
        event_id: event_id.to_owned(),
        category: event.category,
        kind: event.kind.clone(),
        head_sha: event.head_sha.clone(),
        detail: event.detail.clone(),
        failure,
        body_truncated: event.body_truncated,
    };
    let failed = event.failures.iter();
    let mut items: Vec<_> = failed.map(|f| item(&f.event_id, Some(f.clone()))).collect();
    if items.is_empty() {
        items.push(item(&event.event_id, None));
    }
    items
}
