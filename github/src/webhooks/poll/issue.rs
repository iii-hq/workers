//! One issue, as a look found it, and what of it is news.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::News;
use super::glance::Stamp;
use super::read::{delivery, lower, nodes, said, string, user};
use super::remarks::{Remark, all_comments, remember, written};
use crate::reads::gh::Problem;
use crate::webhooks::issues::{IssueSnapshot, LinkedPullRequest};
use crate::webhooks::normalize;
use crate::webhooks::types::{Category, EventDetail, PrEvent, Snapshot, StopOn, Watch, WatchState};

pub(super) const ISSUE: &str = "fragment WatchedIssue on Issue {
  title url state stateReason updatedAt
  assignees(first: 20) { nodes { login } }
  comments(last: 50, orderBy: { field: UPDATED_AT, direction: ASC }) { nodes {
    fullDatabaseId url body createdAt lastEditedAt author { ...By }
  } }
  acts: timelineItems(last: 20, itemTypes: [ASSIGNED_EVENT, CLOSED_EVENT, REOPENED_EVENT]) { nodes {
    __typename
    ... on AssignedEvent { id createdAt actor { ...By } assignee { ... on User { login } ... on Bot { login } } }
    ... on ClosedEvent { id createdAt actor { ...By } }
    ... on ReopenedEvent { id createdAt actor { ...By } }
  } }
  closers: closedByPullRequestsReferences(first: 10, includeClosedPrs: true) { nodes {
    number title url merged mergedAt mergedBy { ...By } repository { nameWithOwner }
  } }
}";

pub(crate) struct IssueLook {
    state: IssueSnapshot,
    /// Comments, and what was done to the issue, the oldest first.
    remarks: Vec<Remark>,
    /// The ids of all its comments, when this look can say so.
    pub(super) comments: Option<BTreeSet<String>>,
    /// What the login may not read of it, as `health` says it.
    kept_back: Option<String>,
    pub(super) stamp: Stamp,
}

/// Something done to the issue, as a remark with the event it is told as.
fn act(event: &'static str, id: String, at: &Value, actor: &Value, url: &Value) -> Remark {
    Remark {
        event,
        field: "act",
        id,
        first: string(at),
        at: string(at),
        item: json!({ "actor": user(actor)["login"], "html_url": url }),
    }
}

impl IssueLook {
    /// `me`: the signed-in login. Somebody else's assignment is no news.
    pub(super) fn read(node: &Value, me: &Value, kept: &[Problem]) -> Self {
        let linked = |pr: &Value| {
            Some(LinkedPullRequest {
                repo: string(&pr["repository"]["nameWithOwner"]),
                number: pr["number"].as_u64()?,
                title: string(&pr["title"]),
                html_url: string(&pr["url"]),
                merged: pr["merged"] == true,
            })
        };
        let mut remarks: Vec<Remark> = nodes(&node["comments"]).filter_map(written).collect();
        for done in nodes(&node["acts"]) {
            let event = match done["__typename"].as_str() {
                Some("ClosedEvent") => "issues:closed",
                Some("ReopenedEvent") => "issues:reopened",
                Some("AssignedEvent") if done["assignee"]["login"] == *me => "issues:assigned",
                _ => continue,
            };
            let (id, at) = (string(&done["id"]), &done["createdAt"]);
            remarks.push(act(event, id, at, &done["actor"], &node["url"]));
        }
        for pr in nodes(&node["closers"]).filter(|pr| pr["merged"] == true) {
            let id = string(&pr["url"]);
            let event = "linked_pull_request:merged";
            remarks.push(act(event, id, &pr["mergedAt"], &pr["mergedBy"], &pr["url"]));
        }
        remarks.sort_by(|a, b| a.at.cmp(&b.at));
        Self {
            state: IssueSnapshot {
                title: string(&node["title"]),
                html_url: string(&node["url"]),
                state: lower(&node["state"]).unwrap_or_default(),
                state_reason: lower(&node["stateReason"]),
                assignees: nodes(&node["assignees"])
                    .map(|a| string(&a["login"]))
                    .collect(),
                linked_pull_requests: nodes(&node["closers"]).filter_map(linked).collect(),
                updated_at: node["updatedAt"].as_str().map(str::to_owned),
            },
            remarks,
            comments: all_comments(node),
            kept_back: said(kept),
            stamp: Stamp::of(node),
        }
    }

    fn event(&self, w: &mut Watch, r: &Remark) -> Option<(PrEvent, String)> {
        let action = r.news(&w.progress)?;
        if r.field != "act" {
            // A comment is one on a pull request too: one path for both.
            let inbox = delivery(&w.spec.repo, r.event, &r.source(), r.body(action));
            return normalize::written(w, &inbox).map(|event| (event, inbox.delivery));
        }
        let mut event = normalize::make_event(w, Category::Issue, r.event, &r.id, 0, false);
        event.detail = self.detail(r);
        Some((event, format!("poll:{}", r.source())))
    }

    fn detail(&self, r: &Remark) -> EventDetail {
        EventDetail {
            actor: r.item["actor"].as_str().map(str::to_owned),
            html_url: r.item["html_url"].as_str().map(str::to_owned),
            name: Some(self.state.title.clone()),
            state: self.state.state_reason.clone(),
            ..Default::default()
        }
    }

    /// As [`Found::done`](super::read::Found::done). A closed issue is done unless
    /// the call asks to go on through closing and reopening.
    pub(super) fn done(&self, w: &mut Watch, stop_on: StopOn) -> Option<Snapshot> {
        if stop_on != StopOn::Closed || self.state.state != "closed" {
            return None;
        }
        w.issue = Some(self.state.clone());
        Some(Snapshot {
            state: Some(self.state.state.clone()),
            updated_at: self.state.updated_at.clone(),
            ..w.snapshot.clone()
        })
    }

    /// Brings this look into `w`: the events with the source of each.
    pub(super) fn take_in(&self, w: &mut Watch) -> News {
        let first = w.progress.remarks_through.is_none();
        w.snapshot.state = Some(self.state.state.clone());
        w.snapshot.updated_at.clone_from(&self.state.updated_at);
        let mut events = Vec::new();
        if !first {
            events.extend(self.remarks.iter().filter_map(|r| self.event(w, r)));
        }
        w.issue = Some(self.state.clone());
        w.error.clone_from(&self.kept_back);
        w.limits.read();
        remember(&mut w.progress, &self.remarks);
        w.status = WatchState::Active;
        let mut state = normalize::state_event(w);
        if state.final_event {
            // It says what the last "closed" would, which it stands for.
            events.retain(|(event, _)| event.kind != "issues:closed");
            let closed = self.remarks.iter().rfind(|r| r.event == "issues:closed");
            state.detail = closed.map(|r| self.detail(r)).unwrap_or_default();
        }
        if first || state.final_event {
            events.push((state, "state".into()));
        }
        (events, vec![])
    }
}
