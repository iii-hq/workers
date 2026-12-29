//! What people and bots wrote, or did, and which of it is news.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::read::{id, lower, nodes, string, user};
use crate::webhooks::types::Progress;

/// Something a person or a bot wrote.
pub(super) struct Remark {
    /// The webhook event it comes as, and the field of its body.
    pub event: &'static str,
    pub field: &'static str,
    pub id: String,
    /// When others could first read it, and when it last changed.
    pub first: String,
    pub at: String,
    pub item: Value,
}

impl Remark {
    /// Comments and reviews count their ids apart.
    fn key(&self) -> String {
        format!("{}:{}", self.event, self.id)
    }
    /// What a change of it is told by: its last one.
    pub fn source(&self) -> String {
        format!("{}:{}:{}", self.event, self.id, self.at)
    }
    /// What happened to it since `progress`, or nothing.
    pub fn news(&self, progress: &Progress) -> Option<&'static str> {
        let through = progress.remarks_through.as_ref()?;
        // GitHub's times are whole seconds: at the boundary the ids tell.
        let new = |at: &String| {
            at > through || (at == through && !progress.remark_ids.contains(&self.key()))
        };
        if !new(&self.at) {
            return None;
        }
        Some(match (self.field, new(&self.first)) {
            ("review", _) if self.item["state"] == "dismissed" => "dismissed",
            ("review", true) => "submitted",
            (_, true) => "created",
            (_, false) => "edited",
        })
    }
    /// The body of the webhook that says so.
    pub fn body(&self, action: &str) -> Value {
        let mut body = json!({ "action": action });
        body[self.field] = self.item.clone();
        if self.field == "comment" {
            // As a webhook has it: also a text that the comment had before is an edit.
            body[self.field]["updated_at"] = json!(self.at);
        }
        body
    }
}

/// Keeps how far a look got, so that the next one, also after a restart, brings
/// only what came later. `remarks` is sorted by time.
pub(super) fn remember(progress: &mut Progress, remarks: &[Remark]) {
    let through = progress.remarks_through.get_or_insert_default();
    for r in remarks {
        if r.at > *through {
            through.clone_from(&r.at);
            progress.remark_ids.clear();
        }
        if r.at == *through {
            progress.remark_ids.insert(r.key());
        }
    }
}

/// How many comments the queries ask for: those that changed last.
const COMMENTS: usize = 50;

/// The ids of all comments of a pull request or an issue, unless there can be more
/// of them than this look has.
pub(super) fn all_comments(thing: &Value) -> Option<BTreeSet<String>> {
    let found = thing["comments"]["nodes"].as_array()?;
    if found.len() >= COMMENTS {
        return None;
    }
    let ids = found.iter().map(|c| id(&c["fullDatabaseId"]));
    ids.map(|id| id.map(|id| id.to_string())).collect()
}

/// Something written, with the fields its kind has beside.
fn remark(
    (event, field): (&'static str, &'static str),
    first: String,
    changed: &Value,
    node: &Value,
    more: Value,
) -> Option<Remark> {
    let id = id(&node["fullDatabaseId"])?;
    let mut item = json!({
        "id": id, "html_url": node["url"], "body": node["body"], "user": user(&node["author"]),
    });
    for (key, value) in more.as_object().into_iter().flatten() {
        item[key] = value.clone();
    }
    Some(Remark {
        event,
        field,
        id: id.to_string(),
        at: string(changed).max(first.clone()),
        first,
        item,
    })
}

/// A comment on a pull request or an issue.
pub(super) fn written(c: &Value) -> Option<Remark> {
    let first = string(&c["createdAt"]);
    let kind = ("issue_comment", "comment");
    remark(kind, first, &c["lastEditedAt"], c, json!({}))
}

/// What was written on the pull request, the oldest first.
pub(super) fn remarks(node: &Value) -> Vec<Remark> {
    let mut all: Vec<_> = nodes(&node["comments"]).filter_map(written).collect();
    for r in nodes(&node["reviews"]) {
        // One that is still being written is nobody else's to read.
        if r["state"] == "PENDING" {
            continue;
        }
        let first = string(if r["submittedAt"].is_string() {
            &r["submittedAt"]
        } else {
            &r["createdAt"]
        });
        // Taking a review back is no edit of its text.
        let changed = if r["state"] == "DISMISSED" {
            &r["updatedAt"]
        } else {
            &r["lastEditedAt"]
        };
        let state = json!({ "state": lower(&r["state"]) });
        let kind = ("pull_request_review", "review");
        all.extend(remark(kind, first.clone(), changed, r, state));
        for c in nodes(&r["comments"]) {
            // Written while the review was, and readable since it was sent.
            let shown = string(&c["createdAt"]).max(first.clone());
            let place = json!({
                "path": c["path"], "line": c["line"], "original_line": c["originalLine"],
            });
            let kind = ("pull_request_review_comment", "comment");
            all.extend(remark(kind, shown, &c["lastEditedAt"], c, place));
        }
    }
    all.sort_by(|a, b| a.at.cmp(&b.at));
    all
}
