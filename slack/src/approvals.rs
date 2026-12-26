//! A held function call as a card in the thread: what it does and to what, and
//! the buttons. The outcome takes the place of the buttons, whoever decided and
//! wherever; only a decision the gate took is ever said to be one.

use iii_activity::channel as said;
use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::channel;
use crate::clients::{approval, slack};
use crate::deps::Deps;
use crate::kv;
use crate::progress;
use crate::types::{
    ApprovalCallback, InteractionPayload, PendingApprovalRecord, PendingResolvedEvent,
};

/// Room for the arguments in one block; Slack refuses a longer one.
const MAX_DETAIL: usize = 2_500;

/// Ask in the thread. A sub-agent's call is asked for in the thread of the
/// session it works for.
pub async fn ask(deps: &Deps, rec: &PendingApprovalRecord) -> Result<(), Error> {
    let Some((session_id, target)) = kv::root_target(deps, &rec.session_id).await else {
        return Ok(());
    };
    // The answer is what the thread waits for now.
    progress::pause(deps, &session_id, None).await;
    let mut message = json!({ "channel": target.channel, "thread_ts": target.thread_ts });
    // Somebody `bridge_users` lets talk to the agent does not decide for the
    // person, who is asked where the channel posts.
    let asked = target.recipient_user_id.as_deref();
    if !channel::may_decide(deps, &target.channel, asked).await {
        message["text"] =
            json!("This needs the owner of this machine. It goes on when they answer.");
        slack::call(deps, "chat.postMessage", message).await?;
        return Ok(());
    }
    let mut cb = ApprovalCallback {
        session_id: rec.session_id.clone(),
        function_call_id: rec.function_call_id.clone(),
        function_id: rec.function_id.clone(),
        channel: target.channel,
        message_ts: String::new(),
        namespace: rec.namespace.clone(),
        head: rec.words.clone().unwrap_or_else(|| question(rec)),
        // The gate's line says when it does not tell all of the call.
        detail: match rec.words.is_none() || rec.words_cut {
            true => detail(rec.arguments_excerpt.as_ref()),
            false => String::new(),
        },
        pending_at: rec.pending_at,
        unanswered: false,
    };
    message["text"] = json!(channel::escape(&head(&cb)));
    message["blocks"] = card(&cb, buttons(rec));
    let posted = slack::call(deps, "chat.postMessage", message).await?;
    cb.message_ts = posted["ts"].as_str().unwrap_or_default().to_string();
    let store = kv::store_approval_cb(deps, &rec.function_call_id, &cb);
    kv::alone_with_card(deps, &rec.function_call_id, store).await
}

/// A click on one of the buttons of a card, which carries `token`.
pub async fn decide(deps: &Deps, payload: &InteractionPayload, action: &str, token: &str) {
    let (allow, always) = match action {
        "slack_approve" => (true, false),
        "slack_approve_always" => (true, true),
        "slack_reject" => (false, false),
        _ => return,
    };
    let (call, hold) = ApprovalCallback::read(token);
    let answer = answer(deps, payload, (allow, always), call, hold);
    kv::alone_with_card(deps, call, answer).await;
}

/// The click was on the card of the hold since `hold`.
async fn answer(
    deps: &Deps,
    payload: &InteractionPayload,
    (allow, always): (bool, bool),
    call: &str,
    hold: Option<i64>,
) {
    let mut cb = match kv::load_approval_cb(deps, call).await {
        Ok(Some(cb)) => cb,
        Ok(None) => return,
        Err(error) => {
            tracing::warn!(%error, "approval card not read");
            return channel::ephemeral(deps, payload, said::NOT_DECIDED).await;
        }
    };
    // On an old card too: only whoever the channel posts to now decides.
    let place = payload.channel.as_ref().map(|c| c.id.as_str());
    let user = payload.user.as_ref().map(|user| user.id.as_str());
    if !channel::may_decide(deps, place.unwrap_or_default(), user).await {
        return channel::ephemeral(deps, payload, said::CANNOT_ANSWER).await;
    }
    // The call is held again, for something else, and a newer card asks for it:
    // this click was on what the older one showed.
    let on = payload.message.as_ref().and_then(|m| m.ts.as_deref());
    if hold != cb.pending_at || on != Some(cb.message_ts.as_str()) {
        if let (Some(channel), Some(ts)) = (place, on) {
            let text = "Nothing was decided: this request changed. Answer the newer one.";
            let old = json!({ "channel": channel, "ts": ts, "text": text, "blocks": [] });
            let _ = slack::call(deps, "chat.update", old).await;
        }
        return;
    }
    let timeout_ms = deps.cfg().await.timeout_ms;
    let answer = match approval::resolve(&deps.iii, &cb, allow, timeout_ms).await {
        Ok(answer) => answer,
        // The card stays as it is: to try again, and for the end of its hold to
        // close it if the answer counted.
        Err(error) => {
            tracing::warn!(%error, "approval resolve failed");
            if said::may_have_counted(&error) && !cb.unanswered {
                cb.unanswered = true;
                let _ = kv::store_approval_cb(deps, call, &cb).await;
            }
            return channel::ephemeral(deps, payload, said::unanswered(&error)).await;
        }
    };
    if !answer.counted {
        let outcome = said::decided_before(answer.standing.as_deref())
            .unwrap_or("Nothing was decided: this request was already answered, or changed.");
        return settle(deps, &cb, outcome).await;
    }
    let mut outcome = if allow { "Approved" } else { "Rejected" }.to_string();
    if let Some(user) = user {
        outcome.push_str(&format!(" by <@{user}>"));
    }
    // Only an answer that counted makes the rule, which is for the function.
    if always {
        let (session, function) = (&cb.session_id, &cb.function_id);
        let namespace = cb.namespace.as_deref();
        match approval::approve_always(&deps.iii, session, function, namespace, timeout_ms).await {
            Ok(()) => outcome.push_str(&format!(", and every later `{function}` in this thread")),
            Err(error) => {
                tracing::warn!(%error, "approve always failed");
                outcome.push_str(&format!(". {}", said::rule_not_saved(&error)));
            }
        }
    }
    settle(deps, &cb, &outcome).await;
    // What was approved may still run.
    if allow && let Some((root, _)) = kv::root_target(deps, &cb.session_id).await {
        progress::resume(deps, &root, &format!("Running {}", cb.function_id)).await;
    }
}

/// A hold ended. A click here writes its own outcome; this is for a call decided
/// elsewhere, or whose turn ended. Only the card of that hold: the call can be
/// held again already.
pub async fn resolved(deps: &Deps, evt: &PendingResolvedEvent) {
    let close = async {
        let Ok(Some(cb)) = kv::load_approval_cb(deps, &evt.function_call_id).await else {
            return;
        };
        if !evt.ends(cb.pending_at) {
            return;
        }
        let outcome = match (evt.outcome.as_deref(), cb.unanswered) {
            // It may be the click here that got no answer.
            (Some("allow"), true) => "Approved",
            (Some("deny"), true) => "Rejected",
            (Some("allow"), false) => "Approved outside Slack",
            (Some("deny"), false) => "Rejected outside Slack",
            _ => "No longer waiting: the turn ended",
        };
        settle(deps, &cb, outcome).await;
    };
    kv::alone_with_card(deps, &evt.function_call_id, close).await;
}

/// The outcome takes the place of the buttons, and the card is over.
async fn settle(deps: &Deps, cb: &ApprovalCallback, outcome: &str) {
    kv::delete_approval_cb(deps, &cb.function_call_id).await;
    let foot = json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": outcome }] });
    let params = json!({ "channel": cb.channel, "ts": cb.message_ts,
        "text": format!("{outcome}: {}", channel::escape(&head(cb))), "blocks": card(cb, foot) });
    if let Err(error) = slack::call(deps, "chat.update", params).await {
        tracing::warn!(%error, "the approval card was not updated");
    }
}

fn buttons(rec: &PendingApprovalRecord) -> Value {
    let token = ApprovalCallback::token(&rec.function_call_id, rec.pending_at);
    let button = |text: &str, action: &str| {
        json!({ "type": "button", "text": { "type": "plain_text", "text": text },
            "action_id": action, "value": token })
    };
    let mut buttons = vec![
        button("Approve", "slack_approve"),
        button("Reject", "slack_reject"),
    ];
    buttons[0]["style"] = json!("primary");
    buttons[1]["style"] = json!("danger");
    // No rule spares the person a call they are asked about every time.
    if !rec.every_time {
        buttons.push(button("Always in this thread", "slack_approve_always"));
    }
    json!({ "type": "actions", "elements": buttons })
}

/// What to ask when the gate does not say what the call does.
fn question(rec: &PendingApprovalRecord) -> String {
    let namespace = match &rec.namespace {
        Some(ns) if rec.implicit_namespace.as_ref() != Some(ns) => format!(" in namespace {ns}"),
        _ => String::new(),
    };
    match &rec.access_request {
        Some(access) => format!(
            "Let {}{namespace} into {}?",
            rec.function_id, access.requested_root
        ),
        None => format!("Run {}{namespace}?", rec.function_id),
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

/// A card of before this worker kept the question has none.
fn head(cb: &ApprovalCallback) -> String {
    match cb.head.is_empty() {
        true => format!("Run {}?", cb.function_id),
        false => cb.head.clone(),
    }
}

/// What the call does, then its arguments: as plain text, where nothing they hold
/// is markup. "Always" is for the function, which the gate's line may not name.
fn card(cb: &ApprovalCallback, foot: Value) -> Value {
    let head = head(cb);
    let text =
        |text: &str, style: &str| json!({ "type": "text", "text": text, "style": { style: true } });
    let mut line = vec![text(&head, "bold")];
    if !head.contains(&cb.function_id) {
        line.push(json!({ "type": "text", "text": "\n" }));
        line.push(text(&cb.function_id, "code"));
    }
    let mut call = vec![json!({ "type": "rich_text_section", "elements": line })];
    if !cb.detail.is_empty() {
        call.push(json!({ "type": "rich_text_preformatted",
            "elements": [{ "type": "text", "text": cb.detail }] }));
    }
    json!([{ "type": "rich_text", "elements": call }, foot])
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
        assert_eq!(question(&held(json!({}))), "Run shell::exec?");
        assert_eq!(
            question(&held(json!({ "namespace": "laptop" }))),
            "Run shell::exec in namespace laptop?"
        );
        let here = json!({ "namespace": "default", "implicit_namespace": "default" });
        assert_eq!(question(&held(here)), "Run shell::exec?");
        let access =
            json!({ "access_request": { "requested_root": "/etc", "error_code": "S215" } });
        assert_eq!(question(&held(access)), "Let shell::exec into /etc?");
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
