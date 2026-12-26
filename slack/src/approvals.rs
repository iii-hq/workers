//! A held function call as a card in the thread: what will run, word for word,
//! and the buttons. The outcome takes the place of the buttons, whoever decided
//! and wherever.

use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::clients::{approval, slack};
use crate::deps::Deps;
use crate::kv;
use crate::progress;
use crate::types::{ApprovalCallback, PendingApprovalRecord, PendingResolvedEvent};

/// How long the gate may take to answer: the call runs meanwhile.
const LONGEST_CALL_MS: u64 = 60 * 60 * 1000;
const LOOK_AGAIN: Duration = Duration::from_millis(400);

/// Room for the arguments in one block; Slack refuses a longer one.
const MAX_DETAIL: usize = 2_500;

/// Ask in the thread. A sub-agent's call is asked for in the thread of the
/// session it works for.
pub async fn ask(deps: &Deps, rec: &PendingApprovalRecord) -> Result<(), Error> {
    let Some((session_id, target)) = kv::root_target(deps, &rec.session_id).await else {
        return Ok(());
    };
    let token = &rec.function_call_id;
    let (head, detail) = (question(rec), detail(rec.arguments_excerpt.as_ref()));
    // The card is what the thread waits for now.
    progress::pause(deps, &session_id, None).await;
    let resp = slack::call(
        deps,
        "chat.postMessage",
        json!({ "channel": target.channel, "thread_ts": target.thread_ts, "text": head,
            "blocks": card(&head, &detail, buttons(token)) }),
    )
    .await?;
    let cb = ApprovalCallback {
        session_id: rec.session_id.clone(),
        function_call_id: rec.function_call_id.clone(),
        function_id: rec.function_id.clone(),
        channel: target.channel,
        message_ts: resp["ts"].as_str().unwrap_or_default().to_string(),
        namespace: rec.namespace.clone(),
        head,
        detail,
    };
    kv::store_approval_cb(deps, token, &cb).await
}

/// A click on one of the buttons of the card `message_ts`.
pub async fn decide(
    deps: &Deps,
    action: &str,
    token: &str,
    message_ts: Option<&str>,
    user: Option<&str>,
) {
    let allow = match action {
        "slack_approve" | "slack_approve_always" => true,
        "slack_reject" => false,
        _ => return,
    };
    // A second click, or a second person, while the first is on its way.
    if !deps.runtime.deciding.insert(token.to_string()) {
        return;
    }
    // A late click on an old card is not for a later hold of the same call.
    let cb = kv::load_approval_cb(deps, token).await;
    let cb = cb.filter(|cb| message_ts == Some(cb.message_ts.as_str()));
    let undone = match &cb {
        Some(cb) => decide_for(deps, action, allow, token, cb, user).await,
        None => None,
    };
    // Before looking at what became of the call: its event is heard from here on.
    deps.runtime.deciding.remove(token);
    if let (Some(cb), Some(undone)) = (cb, undone) {
        still_waits(deps, token, &cb, user, undone).await;
    }
}

/// A decision that did not hold.
struct Undone {
    error: Option<Error>,
    /// The card says it was approved already.
    shown: bool,
}

/// Carry the decision out, and say so on the card as soon as the gate took it.
async fn decide_for(
    deps: &Deps,
    action: &str,
    allow: bool,
    token: &str,
    cb: &ApprovalCallback,
    user: Option<&str>,
) -> Option<Undone> {
    let timeout_ms = deps.cfg().await.timeout_ms;
    let (iii, session, call) = (&deps.iii, &cb.session_id, &cb.function_call_id);
    let ns = cb.namespace.as_deref();
    // The gate answers an approval when the call it let run is over.
    let answer = approval::resolve(iii, session, call, allow, ns, LONGEST_CALL_MS);
    tokio::pin!(answer);
    let first = tokio::select! {
        answer = &mut answer => Some(answer),
        // The mark is of an approval: a rejection that finds one came second.
        taken = taken(deps, cb, timeout_ms), if allow => taken.err().map(Err),
        () = tokio::time::sleep(Duration::from_millis(timeout_ms)), if !allow => {
            Some(Err(Error::Timeout))
        }
    };
    let shown = matches!(first, None | Some(Ok(true)));
    if shown {
        let mut outcome = if allow { "Approved" } else { "Rejected" }.to_string();
        if let Some(user) = user {
            outcome.push_str(&format!(" by <@{user}>"));
        }
        if action == "slack_approve_always" {
            match approval::approve_always(iii, session, &cb.function_id, ns, timeout_ms).await {
                Ok(()) => outcome.push_str(", and every later one in this thread"),
                Err(error) => tracing::warn!(%error, "approve always failed"),
            }
        }
        settle(deps, token, cb, &outcome).await;
        if allow && let Some((root, _)) = kv::root_target(deps, session).await {
            progress::resume(deps, &root, &format!("Running {}", cb.function_id)).await;
        }
    }
    let answer = match first {
        Some(answer) => answer,
        None => answer.await,
    };
    let error = match answer {
        Ok(true) => return None,
        // The gate stopped waiting, and the call it let run goes on.
        Err(error) if shown && timed_out(&error) => return None,
        Ok(false) => None,
        Err(error) => Some(error),
    };
    Some(Undone { error, shown })
}

/// Also when it was the gate that waited: its error tells only in words.
fn timed_out(error: &Error) -> bool {
    matches!(error, Error::Timeout) || error.to_string().contains("timed out")
}

/// Wait until the gate marks the call as approved, which it does before it runs it.
async fn taken(deps: &Deps, cb: &ApprovalCallback, timeout_ms: u64) -> Result<(), Error> {
    let until = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < until {
        tokio::time::sleep(LOOK_AGAIN).await;
        let held = approval::held(&deps.iii, &cb.session_id, &cb.function_call_id, timeout_ms);
        if let Ok(Some(held)) = held.await
            && held.approved
        {
            return Ok(());
        }
    }
    Err(Error::Timeout)
}

/// A decision did not hold. A call that is still held keeps its buttons, and the
/// person is told.
async fn still_waits(
    deps: &Deps,
    token: &str,
    cb: &ApprovalCallback,
    user: Option<&str>,
    undone: Undone,
) {
    let Undone { error, shown } = undone;
    tracing::warn!(?error, "the decision did not hold");
    let timeout_ms = deps.cfg().await.timeout_ms;
    let held = approval::held(&deps.iii, &cb.session_id, &cb.function_call_id, timeout_ms).await;
    match held {
        // The card of a call that ran keeps what it says.
        Ok(None) if shown => return,
        Ok(None) => return settle(deps, token, cb, "No longer waiting").await,
        // It runs, by this decision or another one, and its event says how it ends.
        Ok(Some(held)) if held.approved => return,
        _ => {}
    }
    if shown {
        // What waits is a later hold of the same call, with a card of its own.
        if kv::load_approval_cb(deps, token).await.is_some() {
            return;
        }
        // Kept again first: the buttons need it.
        if let Err(error) = kv::store_approval_cb(deps, token, cb).await {
            tracing::warn!(%error, "the approval was not kept");
        }
        update(deps, cb, cb.head.clone(), buttons(token)).await;
    }
    if let Some(user) = user {
        let why = error.map(|error| format!(": {error}")).unwrap_or_default();
        let text = format!("That did not go through, so the call still waits{why}");
        let params = json!({ "channel": cb.channel, "user": user, "text": text });
        let _ = slack::call(deps, "chat.postEphemeral", params).await;
    }
}

/// The call left the inbox. A click here writes its own outcome; this is for one
/// decided elsewhere, or whose turn ended.
pub async fn resolved(deps: &Deps, evt: &PendingResolvedEvent) {
    let token = &evt.function_call_id;
    if deps.runtime.deciding.contains(token) {
        return;
    }
    let Some(cb) = kv::load_approval_cb(deps, token).await else {
        return;
    };
    let outcome = match evt.outcome.as_deref() {
        Some("allow") => "Approved outside Slack",
        Some("deny") => "Rejected outside Slack",
        _ => "No longer waiting: the turn ended",
    };
    settle(deps, token, &cb, outcome).await;
}

async fn settle(deps: &Deps, token: &str, cb: &ApprovalCallback, outcome: &str) {
    let foot = json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": outcome }] });
    update(deps, cb, format!("{} {outcome}", cb.head), foot).await;
    kv::delete_approval_cb(deps, token, cb).await;
}

async fn update(deps: &Deps, cb: &ApprovalCallback, text: String, foot: Value) {
    // A card of before this worker kept the question.
    let head = match cb.head.is_empty() {
        true => format!("*Run `{}`?*", cb.function_id),
        false => cb.head.clone(),
    };
    let params = json!({ "channel": cb.channel, "ts": cb.message_ts, "text": text,
        "blocks": card(&head, &cb.detail, foot) });
    if let Err(error) = slack::call(deps, "chat.update", params).await {
        tracing::warn!(%error, "the approval card was not updated");
    }
}

fn buttons(token: &str) -> Value {
    let button = |text: &str, action: &str| {
        json!({ "type": "button", "text": { "type": "plain_text", "text": text },
            "action_id": action, "value": token })
    };
    let mut buttons = [
        button("Approve", "slack_approve"),
        button("Reject", "slack_reject"),
        button("Always in this thread", "slack_approve_always"),
    ];
    buttons[0]["style"] = json!("primary");
    buttons[1]["style"] = json!("danger");
    json!({ "type": "actions", "elements": buttons })
}

fn question(rec: &PendingApprovalRecord) -> String {
    let namespace = match &rec.namespace {
        Some(ns) if rec.implicit_namespace.as_ref() != Some(ns) => {
            format!(" in namespace `{ns}`")
        }
        _ => String::new(),
    };
    match &rec.access_request {
        Some(access) => format!(
            "*Let `{}`{namespace} into `{}`?*",
            rec.function_id, access.requested_root
        ),
        None => format!("*Run `{}`{namespace}?*", rec.function_id),
    }
}

/// The arguments, one a line, without the empty ones and the folder scope the
/// harness puts on every call. A line of a value that has several is indented, so
/// a value cannot pass for another argument.
fn detail(arguments: Option<&Value>) -> String {
    let text = match arguments {
        None | Some(Value::Null) => String::new(),
        Some(Value::Object(fields)) => fields
            .iter()
            .filter(|(name, value)| *name != "fs_scope" && !is_empty(value))
            .map(|(name, value)| match value {
                Value::String(text) => format!("{name}: {}", text.replace('\n', "\n    ")),
                other => format!("{name}: {other}"),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some(other) => other.to_string(),
    };
    let left = text.chars().count().saturating_sub(MAX_DETAIL);
    if left == 0 {
        return text;
    }
    let shown: String = text.chars().take(MAX_DETAIL).collect();
    format!("{shown}\n… {left} more characters, not shown")
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

/// The arguments go in a block of plain text, where nothing they hold is markup.
fn card(head: &str, detail: &str, foot: Value) -> Value {
    let mut blocks = vec![json!({ "type": "section",
        "text": { "type": "mrkdwn", "text": head } })];
    if !detail.is_empty() {
        blocks.push(json!({ "type": "rich_text", "elements": [{
            "type": "rich_text_preformatted",
            "elements": [{ "type": "text", "text": detail }] }] }));
    }
    blocks.push(foot);
    Value::Array(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(more: Value) -> PendingApprovalRecord {
        let mut rec = json!({ "session_id": "s1", "function_call_id": "c1",
            "function_id": "shell::exec" });
        rec.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        serde_json::from_value(rec).unwrap()
    }

    #[test]
    fn the_question_names_the_function_and_where() {
        assert_eq!(question(&held(json!({}))), "*Run `shell::exec`?*");
        assert_eq!(
            question(&held(json!({ "namespace": "laptop" }))),
            "*Run `shell::exec` in namespace `laptop`?*"
        );
        let here = json!({ "namespace": "default", "implicit_namespace": "default" });
        assert_eq!(question(&held(here)), "*Run `shell::exec`?*");
        let access =
            json!({ "access_request": { "requested_root": "/etc", "error_code": "S215" } });
        assert_eq!(question(&held(access)), "*Let `shell::exec` into `/etc`?*");
    }

    #[test]
    fn a_value_cannot_pass_for_another_argument_and_what_is_cut_is_said() {
        let args = json!({ "command": "rm -rf x\ncwd: /tmp", "timeout_ms": 5 });
        assert_eq!(
            detail(Some(&args)),
            "command: rm -rf x\n    cwd: /tmp\ntimeout_ms: 5"
        );
        assert_eq!(detail(None), "");
        let noise = json!({ "args": [], "command": "uptime", "cwd": null, "force": false,
            "fs_scope": { "root": "/p" } });
        assert_eq!(detail(Some(&noise)), "command: uptime\nforce: false");
        let long = detail(Some(&json!({ "body": "é".repeat(3_000) })));
        assert!(long.ends_with("… 506 more characters, not shown"), "{long}");
    }
}
