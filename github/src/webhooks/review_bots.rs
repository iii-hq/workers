//! What review bots write about their own work: which of it only says that a
//! review is running, and which of it is a result.
//!
//! `is_acknowledgement`, `codex_runs` and `failed_checks` are adapted from T3
//! Code's `pullRequestWatch.ts`, Copyright (c) 2026 T3 Tools Inc., MIT License
//! (see `THIRD_PARTY_NOTICES.md`).

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::types::PrEvent;

pub(super) const SUMMARY: &str =
    "<!-- This is an auto-generated comment: summarize by coderabbit.ai -->";
/// Before the part of a CodeRabbit summary that lists its failed checks.
const FAILED: &str = "Failed checks";
const LIMITED: &str = "<!-- This is an auto-generated comment: rate limited by coderabbit.ai -->";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    /// "A review is running", or "not now": nothing to act on.
    Acknowledgement,
    /// The failed checks of a CodeRabbit summary: what identifies them, and
    /// their part of the text.
    FailedChecks { digest: String, text: String },
    /// Another notice that needs somebody, such as "Too many files!".
    News,
}

fn login(event: &PrEvent) -> String {
    let actor = event.detail.actor.as_deref().unwrap_or("");
    let login = actor.to_ascii_lowercase();
    login.strip_suffix("[bot]").unwrap_or(&login).to_owned()
}

/// What `event` is when it is a notice of a bot known here, or nothing.
pub(crate) fn notice(event: &PrEvent) -> Option<Notice> {
    // A finding on the code is never a notice.
    if event.detail.path.is_some() {
        return None;
    }
    let body = event.detail.body.as_deref()?;
    match login(event).as_str() {
        "chatgpt-codex-connector" if event.kind.starts_with("issue_comment:") => {
            codex_runs(body).then_some(Notice::Acknowledgement)
        }
        "coderabbitai" => {
            if is_acknowledgement(body) {
                return Some(Notice::Acknowledgement);
            }
            // A limit notice sits above the last summary, whose failed checks
            // may not have been told yet. A remark that has the words too is
            // told whole.
            let summary = event.kind.starts_with("issue_comment:")
                && (body.contains(SUMMARY) || body.contains(LIMITED));
            if summary && let Some((digest, text)) = failed_checks(body) {
                return Some(Notice::FailedChecks { digest, text });
            }
            limit_reached(body).map(|reached| match reached {
                true => Notice::Acknowledgement,
                false => Notice::News,
            })
        }
        _ => None,
    }
}

/// Whether an edit by this bot is a new result: it keeps one comment for all.
pub(crate) fn reports_in_place(event: &PrEvent, notice: Option<&Notice>) -> bool {
    match login(event).as_str() {
        "chatgpt-codex-connector" => true,
        "coderabbitai" => notice.is_some(),
        _ => false,
    }
}

/// A CodeRabbit summary in which no check fails any more: the same ones
/// failing later are news again.
pub(crate) fn checks_settled(event: &PrEvent) -> bool {
    let body = event.detail.body.as_deref().unwrap_or("");
    login(event) == "coderabbitai"
        && event.kind.starts_with("issue_comment:")
        && !body.contains(FAILED)
        && limit_reached(body) != Some(true)
        && !is_acknowledgement(body)
}

fn start(text: &str, chars: usize) -> &str {
    text.char_indices()
        .nth(chars)
        .map_or(text, |(end, _)| &text[..end])
}

/// CodeRabbit's answer to a command: "Review triggered."
fn is_acknowledgement(body: &str) -> bool {
    let head = start(body, 1000);
    let Some((_, reply)) =
        head.split_once("<!-- This is an auto-generated reply by CodeRabbit -->")
    else {
        return false;
    };
    reply.split("<summary>").skip(1).any(|rest| {
        let Some((summary, rest)) = rest.split_once("</summary>") else {
            return false;
        };
        let summary = summary.trim_start_matches(|c: char| !c.is_alphabetic() && c != '<');
        if !matches!(summary, "Action performed" | "Actions performed") {
            return false;
        }
        let mut said = rest.trim_start();
        for tag in ["<dl>", "<dd>", "<br>"] {
            said = said.strip_prefix(tag).unwrap_or(said).trim_start();
        }
        said.starts_with("Full review triggered.") || said.starts_with("Review triggered.")
    })
}

/// Whether CodeRabbit says that its limit is reached. `Some(false)`: the notice
/// says something else.
fn limit_reached(body: &str) -> Option<bool> {
    let (_, notice) = start(body, 2000).split_once(LIMITED)?;
    let reached = notice
        .trim_start()
        .strip_prefix("> [!WARNING]")
        .and_then(|rest| rest.trim_start().strip_prefix("> ## Review limit reached"))
        .is_some_and(|rest| rest.starts_with(char::is_whitespace));
    Some(reached)
}

fn failed_checks(body: &str) -> Option<(String, String)> {
    let failed = &body[body.find(FAILED)?..];
    let text = failed
        .split_once("<!-- pre_merge_checks_walkthrough_end -->")
        .map_or(failed, |(text, _)| text)
        .trim_end();
    Some((hex::encode(Sha256::digest(text)), text.into()))
}

/// Codex keeps one summary comment and says in its first lines, for programs,
/// how far it is. Running with findings already is worth telling.
fn codex_runs(body: &str) -> bool {
    let head = start(body, 2000);
    if !head.contains("<summary><strong>Codex Review Summary</strong>: 🔄 Running</summary>") {
        return false;
    }
    let state = head
        .strip_prefix("<!-- codex-pull-request-review-summary -->")
        .and_then(|rest| {
            rest.trim_start()
                .strip_prefix("<!-- codex-review-state:v1 ")
        })
        .and_then(|rest| rest.lines().next()?.rsplit_once(" -->"));
    let Some(state) = state.and_then(|(json, _)| serde_json::from_str::<Value>(json).ok()) else {
        return false;
    };
    let is = |review: &Value, field: &str, wanted: &[Value]| {
        review
            .get(field)
            .is_some_and(|value| wanted.contains(value))
    };
    let nothing_yet = [Value::Null, Value::Bool(false)];
    let running = |review: &Value| {
        review["status"] == "running"
            && is(review, "has_any_findings", &nothing_yet)
            && is(review, "has_unresolved_findings", &nothing_yet)
    };
    // All null when only the code review runs.
    let inactive = |review: &Value| {
        [
            "commit_sha",
            "status",
            "has_any_findings",
            "has_unresolved_findings",
        ]
        .iter()
        .all(|field| is(review, field, &[Value::Null]))
    };
    let security = &state["security_review"];
    running(&state["code_review"])
        && (security.is_null() || inactive(security) || running(security))
}
