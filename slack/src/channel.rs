//! Slack as an attention channel (company view §1.7): the control plane hands an
//! item that needs the person to [`deliver`], takes it away with [`withdraw`],
//! and this worker brings the answer back with `control-plane::channels::reply`.
//!
//! The control plane decides when to deliver, what goes (only a `ChannelItem`)
//! and who may answer. This worker is the transport: a DM from the bot to the
//! paired person, Block Kit buttons whose value is the item's opaque `item_ref`,
//! and the identity Slack proved (`team_id:user_id` of a signed payload or a
//! Socket Mode frame) on every answer.

use std::sync::Arc;

use iii_activity::channel::{
    self, ChannelAction, ChannelItem, ChannelManifest, ChannelReply, DeliverRequest,
    DeliverResponse, LinkRequest, LinkResponse, PairRequest, PairSender, ReplyInput, ReplySender,
    StatusResponse, WithdrawRequest, WithdrawResponse,
};
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::{slack, state};
use crate::deps::{Deps, STATE_SCOPE};
use crate::types::InteractionPayload;

/// The channel id; it prefixes `slack::attention::deliver` and `withdraw`.
pub const CHANNEL: &str = "slack";
/// Prefix of the action ids of this channel's buttons.
const ACTION_PREFIX: &str = "iii_";
/// Slack's limit for a section's text is 3000 characters.
const TEXT_LIMIT: usize = 2800;
/// Slack's limit for a button's label is 75 characters.
const LABEL_LIMIT: usize = 70;

const PAIR_FAILED: &str = "That code did not work. A code works once and lasts ten minutes: \
get a new one in the Console under Activity > Sharing > Channels.";
/// Every refusal of someone else (or of an answer that does not count).
pub const OWNER_ONLY: &str = "Only the owner of this machine can answer. Nothing was approved.";

/// What is kept of a delivered item: where it is, and what to edit it to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Delivered {
    channel: String,
    ts: String,
    /// The first line of the message, kept when the buttons go away.
    title: String,
    /// The machine's name, for what the person is told to do there.
    #[serde(default)]
    machine: String,
}

/// What a session's `started_from_ref` stands for: the thread to link to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Origin {
    pub channel: String,
    pub thread_ts: String,
}

/// Registers `slack::attention::deliver` and `withdraw`.
pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    let mut manifest = ChannelManifest::new(CHANNEL, "Slack", "dm");
    manifest.status = Some("slack::attention::status".to_string());
    manifest.link = Some("slack::origin::link".to_string());
    let (for_deliver, for_withdraw) = (deps.clone(), deps.clone());
    channel::register(
        iii,
        &manifest,
        move |req| {
            let deps = for_deliver.clone();
            async move { Ok(deliver(&deps, req).await) }
        },
        move |req| {
            let deps = for_withdraw.clone();
            async move { withdraw(&deps, req).await }
        },
    );
    let for_status = deps.clone();
    channel::register_status(iii, &manifest, move |_| {
        let deps = for_status.clone();
        async move { Ok(status(&deps).await) }
    });
    let for_link = deps.clone();
    channel::register_link(iii, &manifest, move |req| {
        let deps = for_link.clone();
        async move { Ok(link(&deps, req).await) }
    });
}

/// `slack::attention::status`: ready with a bot token; the account is the workspace's name.
pub async fn status(deps: &Deps) -> StatusResponse {
    let ready = deps.cfg().await.has_bot();
    let account = deps
        .identity
        .read()
        .await
        .as_ref()
        .and_then(|identity| identity.team.clone());
    StatusResponse {
        ready,
        account,
        window: None,
    }
}

fn origin_key(origin_ref: &str) -> String {
    format!("origin:{origin_ref}")
}

/// Remembers what a `started_from_ref` stands for, so its thread can be linked.
pub async fn remember_origin(deps: &Deps, origin_ref: &str, channel: &str, thread_ts: &str) {
    let timeout = deps.cfg().await.timeout_ms;
    let origin = Origin {
        channel: channel.to_string(),
        thread_ts: thread_ts.to_string(),
    };
    let _ = state::set(
        &deps.iii,
        STATE_SCOPE,
        &origin_key(origin_ref),
        serde_json::to_value(origin).unwrap_or(Value::Null),
        timeout,
    )
    .await;
}

/// `slack::origin::link`: the permalink of the thread; no url for an unknown ref.
pub async fn link(deps: &Deps, req: LinkRequest) -> LinkResponse {
    let timeout = deps.cfg().await.timeout_ms;
    let origin = state::get_value(
        &deps.iii,
        STATE_SCOPE,
        &origin_key(&req.origin_ref),
        timeout,
    )
    .await
    .and_then(|v| serde_json::from_value::<Origin>(v).ok());
    let Some(origin) = origin else {
        return LinkResponse { url: None };
    };
    let url = slack::call(
        deps,
        "chat.getPermalink",
        json!({ "channel": origin.channel, "message_ts": origin.thread_ts }),
    )
    .await
    .ok()
    .and_then(|v| v["permalink"].as_str().map(str::to_string));
    LinkResponse { url }
}

// ---------------------------------------------------------------------------
// Identity
// ---------------------------------------------------------------------------

/// A Slack person as the control plane knows them: `<team_id>:<user_id>`.
pub fn sender_id(team: &str, user: &str) -> String {
    format!("{team}:{user}")
}

/// The sender of a click: the payload's own user and team, as Slack signed them.
fn click_sender(payload: &InteractionPayload) -> Option<String> {
    let user = payload.user.as_ref()?;
    let team = payload
        .team
        .as_ref()
        .map(|t| t.id.as_str())
        .or(user.team_id.as_deref())?;
    Some(sender_id(team, &user.id))
}

fn sender_key() -> &'static str {
    "channel:sender"
}

/// The sender of the last accepted pairing (kept from `pair` and each `deliver`).
/// `Err` when the state cannot be read: callers refuse then, never open.
pub async fn paired_sender(deps: &Deps) -> Result<Option<String>, Error> {
    let timeout = deps.cfg().await.timeout_ms;
    let value = state::get(&deps.iii, STATE_SCOPE, sender_key(), timeout).await?;
    Ok(value.as_str().map(str::to_string))
}

async fn remember_sender(deps: &Deps, sender: &str) -> Result<(), Error> {
    let timeout = deps.cfg().await.timeout_ms;
    state::set(&deps.iii, STATE_SCOPE, sender_key(), json!(sender), timeout).await
}

/// Whether the button of a thread's approval accepts this click: when the
/// channel is paired, only the paired person; unpaired, anyone, as before.
pub async fn thread_button_allowed(deps: &Deps, payload: &InteractionPayload) -> bool {
    match paired_sender(deps).await {
        Ok(None) => true,
        Ok(Some(paired)) => click_sender(payload).as_deref() == Some(paired.as_str()),
        Err(_) => false,
    }
}

/// Tells the person, without anyone else seeing it, that their click did not count.
pub async fn tell_not_paired(deps: &Deps, payload: &InteractionPayload) {
    ephemeral(deps, payload, OWNER_ONLY).await;
}

async fn ephemeral(deps: &Deps, payload: &InteractionPayload, text: &str) {
    let (Some(channel), Some(user)) = (payload.channel.as_ref(), payload.user.as_ref()) else {
        return;
    };
    let _ = slack::call(
        deps,
        "chat.postEphemeral",
        json!({ "channel": channel.id, "user": user.id, "text": text }),
    )
    .await;
}

// ---------------------------------------------------------------------------
// Delivery and withdrawal
// ---------------------------------------------------------------------------

/// Escapes what Slack reads as markup in `mrkdwn`.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn cut(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn button(text: &str, action_id: &str, value: &str, style: Option<&str>) -> Value {
    let mut button = json!({
        "type": "button",
        "text": { "type": "plain_text", "text": cut(text, LABEL_LIMIT) },
        "action_id": action_id,
        "value": value,
    });
    if let Some(style) = style {
        button["style"] = json!(style);
    }
    button
}

/// The message of an item: its first line (kept after the buttons go), the
/// fallback text and the blocks. Only what the `ChannelItem` carries is shown.
fn compose(item: &ChannelItem) -> (String, String, Vec<Value>) {
    let who = escape(&item.who);
    let machine = escape(&item.machine);
    let project = item.project.as_deref().unwrap_or("Other work");
    // A question whose text this channel may not carry (level `notify`).
    let hidden_question = item.kind == "question" && item.question.is_none();
    let title = match item.kind.as_str() {
        "approval" => match &item.function_id {
            Some(function) => format!("*Approval needed* from {who}: `{}`", escape(function)),
            None => format!("*Approval needed* from {who}"),
        },
        "question" if hidden_question => format!(
            "*{who}* in {} asks you something. Answer it on {machine} or in iii cloud.",
            escape(project)
        ),
        "question" => format!("*{who} has a question*"),
        "failure" => format!("*{who} failed*"),
        "orphan" => format!("*{who} lost its process*"),
        "terminal_wait" => format!("*{who}* waits for you in a terminal on {machine}."),
        "test" => format!("*A test from {machine}.* Answers you send here come back to it."),
        _ => format!("*{who} needs you*"),
    };
    let context = format!("{machine} · {}", escape(project));
    // These only inform: no buttons, whatever the item lists.
    let informs = hidden_question || matches!(item.kind.as_str(), "terminal_wait" | "test");

    let mut blocks = vec![json!({ "type": "section",
        "text": { "type": "mrkdwn", "text": title } })];
    let mut options = Vec::new();
    if informs {
        blocks.push(
            json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": context }] }),
        );
        return (title.clone(), title.replace('*', ""), blocks);
    }
    if let Some(question) = &item.question {
        blocks.push(json!({ "type": "section",
            "text": { "type": "mrkdwn", "text": cut(&escape(&question.text), TEXT_LIMIT) } }));
        options = question.options.clone();
    }
    blocks.push(json!({ "type": "context",
        "elements": [{ "type": "mrkdwn", "text": context }] }));

    let mut buttons = Vec::new();
    let mut can_type = false;
    for ChannelAction { id, label } in &item.actions {
        match id.as_str() {
            "approve" => buttons.push(button(
                label,
                "iii_approve",
                &item.item_ref,
                Some("primary"),
            )),
            "deny" => buttons.push(button(label, "iii_deny", &item.item_ref, Some("danger"))),
            "dismiss" => buttons.push(button(label, "iii_dismiss", &item.item_ref, None)),
            "answer" => {
                can_type = true;
                for (index, option) in options.iter().enumerate() {
                    buttons.push(button(
                        option,
                        &format!("iii_option_{index}"),
                        &item.item_ref,
                        None,
                    ));
                }
            }
            _ => {}
        }
    }
    // Slack allows 25 elements in an actions block.
    buttons.truncate(25);
    if !buttons.is_empty() {
        blocks.push(json!({ "type": "actions", "elements": buttons }));
    }
    if can_type {
        blocks.push(json!({ "type": "context", "elements": [{ "type": "mrkdwn",
            "text": "Reply in this thread to answer in your own words." }] }));
    }
    let text = format!("{} ({})", title.replace('*', ""), context);
    (title, text, blocks)
}

fn reason_of(error: &Error) -> String {
    let text = error.to_string();
    match text.rsplit_once("failed: ") {
        Some((_, reason)) if !reason.is_empty() && reason.len() < 64 => reason.to_string(),
        _ => "slack_unavailable".to_string(),
    }
}

/// `slack::attention::deliver`: a DM from the bot to the paired person.
pub async fn deliver(deps: &Deps, req: DeliverRequest) -> DeliverResponse {
    let not = |reason: &str| DeliverResponse {
        delivered: false,
        reason: Some(reason.to_string()),
    };
    let Some((_, user)) = req.to.sender_id.split_once(':') else {
        return not("bad_sender");
    };
    if !deps.cfg().await.has_bot() {
        return not("no_bot_token");
    }
    // The buttons of the session threads follow the person the control plane
    // delivers to (Q9, addendum A4).
    if remember_sender(deps, &req.to.sender_id).await.is_err() {
        return not("state_unavailable");
    }
    let opened = match slack::call(deps, "conversations.open", json!({ "users": user })).await {
        Ok(opened) => opened,
        Err(error) => return not(&reason_of(&error)),
    };
    let Some(dm) = opened["channel"]["id"].as_str() else {
        return not("no_dm");
    };
    let (title, text, blocks) = compose(&req.item);
    let posted = match slack::call(
        deps,
        "chat.postMessage",
        json!({ "channel": dm, "text": text, "blocks": blocks }),
    )
    .await
    {
        Ok(posted) => posted,
        Err(error) => return not(&reason_of(&error)),
    };
    let Some(ts) = posted["ts"].as_str() else {
        return not("no_ts");
    };
    let record = Delivered {
        channel: dm.to_string(),
        ts: ts.to_string(),
        title,
        machine: req.item.machine.clone(),
    };
    let timeout = deps.cfg().await.timeout_ms;
    let stored = state::set(
        &deps.iii,
        STATE_SCOPE,
        &format!("channel:item:{}", req.item.item_ref),
        serde_json::to_value(&record).unwrap_or(Value::Null),
        timeout,
    )
    .await
    .and(
        state::set(
            &deps.iii,
            STATE_SCOPE,
            &format!("channel:ts:{dm}:{ts}"),
            json!(req.item.item_ref),
            timeout,
        )
        .await,
    );
    if stored.is_err() {
        // Without the record the message could not be taken back: take it back now.
        let _ = slack::call(deps, "chat.delete", json!({ "channel": dm, "ts": ts })).await;
        return not("state_unavailable");
    }
    DeliverResponse {
        delivered: true,
        reason: None,
    }
}

/// How the message ends: "Approved by you" where the person answered, "You
/// answered <answer>" when the channel was told the answer, else "<Outcome> on <where>".
fn resolved_line(req: &WithdrawRequest) -> String {
    let here = req.resolved_in == CHANNEL;
    if let Some(answer) = req.answer.as_deref().filter(|_| here) {
        return format!("You answered {}", escape(answer));
    }
    let outcome = match req.outcome.as_str() {
        "approved" => "Approved",
        "denied" => "Denied",
        "answered" => "Answered",
        "dismissed" => "Dismissed",
        _ => "Closed",
    };
    if here && matches!(req.outcome.as_str(), "approved" | "denied") {
        return format!("{outcome} by you");
    }
    format!("{outcome} on {}", place_text(&req.resolved_in))
}

fn place_text(place: &str) -> String {
    match place {
        "console" => "the Console".to_string(),
        "iii_cloud" => "iii cloud".to_string(),
        "slack" => "Slack".to_string(),
        "telegram" => "Telegram".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => "another place".to_string(),
            }
        }
    }
}

/// `slack::attention::withdraw`: the buttons go away and the message says where
/// and how the item was resolved.
pub async fn withdraw(deps: &Deps, req: WithdrawRequest) -> Result<WithdrawResponse, Error> {
    let timeout = deps.cfg().await.timeout_ms;
    let key = format!("channel:item:{}", req.item_ref);
    let Some(value) = state::get_value(&deps.iii, STATE_SCOPE, &key, timeout).await else {
        return Ok(WithdrawResponse {});
    };
    let Ok(record) = serde_json::from_value::<Delivered>(value) else {
        return Ok(WithdrawResponse {});
    };
    let resolved = format!("{}.", resolved_line(&req));
    let updated = slack::call(
        deps,
        "chat.update",
        json!({
            "channel": record.channel,
            "ts": record.ts,
            "text": format!("{} {resolved}", record.title.replace('*', "")),
            "blocks": [
                { "type": "section", "text": { "type": "mrkdwn", "text": record.title } },
                { "type": "context", "elements": [{ "type": "mrkdwn", "text": resolved }] },
            ],
        }),
    )
    .await;
    // Whatever Slack said, the item is closed: nothing may answer it again.
    let _ = state::delete(&deps.iii, STATE_SCOPE, &key, timeout).await;
    let _ = state::delete(
        &deps.iii,
        STATE_SCOPE,
        &format!("channel:ts:{}:{}", record.channel, record.ts),
        timeout,
    )
    .await;
    updated.map(|_| WithdrawResponse {})
}

// ---------------------------------------------------------------------------
// Pairing and answers
// ---------------------------------------------------------------------------

async fn say(deps: &Deps, channel: &str, thread_ts: Option<&str>, text: &str) {
    let mut params = json!({ "channel": channel, "text": text });
    if let Some(thread) = thread_ts {
        params["thread_ts"] = json!(thread);
    }
    let _ = slack::call(deps, "chat.postMessage", params).await;
}

/// `@display name`, else `@user name`, else the user id.
async fn label_of(deps: &Deps, user: &str) -> String {
    let info = slack::call(deps, "users.info", json!({ "user": user })).await;
    let name = info.ok().and_then(|info| {
        let person = &info["user"];
        [
            &person["profile"]["display_name"],
            &person["profile"]["real_name"],
            &person["name"],
        ]
        .iter()
        .find_map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_string))
    });
    format!("@{}", name.unwrap_or_else(|| user.to_string()))
}

/// A direct message to the bot. Returns whether it was taken here: a pairing
/// code, or a thread reply to a delivered item. Anything else is for the
/// harness as before.
pub async fn on_direct_message(
    deps: &Deps,
    team: Option<&str>,
    user: Option<&str>,
    channel: &str,
    text: &str,
    ts: &str,
    thread_ts: Option<&str>,
) -> bool {
    let (Some(user), Some(team)) = (user, team) else {
        return false;
    };
    if let Some(code) = channel::find_pairing_code(text) {
        pair(deps, team, user, channel, &code).await;
        return true;
    }
    let Some(thread) = thread_ts.filter(|thread| *thread != ts) else {
        return false;
    };
    let timeout = deps.cfg().await.timeout_ms;
    let Some(item_ref) = state::get_string(
        &deps.iii,
        STATE_SCOPE,
        &format!("channel:ts:{channel}:{thread}"),
        timeout,
    )
    .await
    else {
        return false;
    };
    let reply = ChannelReply {
        channel: CHANNEL.to_string(),
        item_ref,
        action_id: "answer".to_string(),
        input: Some(ReplyInput {
            option: None,
            option_index: None,
            text: Some(text.trim().to_string()),
        }),
        sender: ReplySender {
            id: sender_id(team, user),
            verified: true,
        },
    };
    if let Some(refusal) = refusal(deps, &reply).await {
        say(deps, channel, Some(thread), &refusal).await;
    }
    true
}

async fn pair(deps: &Deps, team: &str, user: &str, channel: &str, code: &str) {
    let label = label_of(deps, user).await;
    let request = PairRequest {
        channel: CHANNEL.to_string(),
        code: code.to_string(),
        sender: PairSender {
            id: sender_id(team, user),
            label: Some(label),
        },
    };
    match channel::pair(&deps.iii, &request).await {
        Ok(answer) if answer.paired => {
            let _ = remember_sender(deps, &request.sender.id).await;
            let machine = answer.machine_name.unwrap_or_else(|| "your machine".into());
            say(
                deps,
                channel,
                None,
                &format!("Paired with {machine}. What needs you there will arrive in this chat."),
            )
            .await;
        }
        _ => say(deps, channel, None, PAIR_FAILED).await,
    }
}

/// Calls `channels::reply`. `None` when the control plane applied the answer,
/// else what to tell the person: it never names the item.
async fn refusal(deps: &Deps, reply: &ChannelReply) -> Option<String> {
    match channel::reply(&deps.iii, reply).await {
        Ok(answer) if answer.result == "applied" => None,
        Ok(answer) if answer.reason.as_deref() == Some("level") => {
            let timeout = deps.cfg().await.timeout_ms;
            let machine = state::get_value(
                &deps.iii,
                STATE_SCOPE,
                &format!("channel:item:{}", reply.item_ref),
                timeout,
            )
            .await
            .and_then(|v| serde_json::from_value::<Delivered>(v).ok())
            .map(|r| r.machine)
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "your machine".to_string());
            Some(format!(
                "Turn on answers for this channel on {machine}: Activity › Sharing › Channels."
            ))
        }
        Ok(_) => Some(OWNER_ONLY.to_string()),
        Err(error) => {
            tracing::warn!(error = %error, "channels::reply failed");
            Some(OWNER_ONLY.to_string())
        }
    }
}

/// Whether a block action belongs to this channel's buttons.
pub fn is_channel_action(action_id: &str) -> bool {
    action_id.starts_with(ACTION_PREFIX)
}

/// A click on an item's button. The identity is the payload's own user and team,
/// which Slack signed (HMAC) or sent over Socket Mode.
pub async fn on_click(deps: &Deps, payload: &InteractionPayload, action_id: &str, item_ref: &str) {
    let (action, option_index) = match action_id {
        "iii_approve" => ("approve", None),
        "iii_deny" => ("deny", None),
        "iii_dismiss" => ("dismiss", None),
        other => match other
            .strip_prefix("iii_option_")
            .and_then(|n| n.parse::<usize>().ok())
        {
            Some(index) => ("answer", Some(index)),
            None => return,
        },
    };
    let input = option_index.map(|index| ReplyInput {
        option: None,
        option_index: Some(index as u32),
        text: None,
    });
    let sender = click_sender(payload);
    let reply = ChannelReply {
        channel: CHANNEL.to_string(),
        item_ref: item_ref.to_string(),
        action_id: action.to_string(),
        input,
        sender: ReplySender {
            verified: sender.is_some(),
            id: sender.unwrap_or_default(),
        },
    };
    if let Some(refusal) = refusal(deps, &reply).await {
        ephemeral(deps, payload, &refusal).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_activity::channel::{CHANNEL_CONTRACT, ChannelQuestion};

    fn item(kind: &str) -> ChannelItem {
        ChannelItem {
            contract: CHANNEL_CONTRACT,
            item_ref: "r_1".into(),
            machine: "Work laptop".into(),
            project: None,
            kind: kind.into(),
            severity: "warning".into(),
            who: "Agent session".into(),
            function_id: None,
            question: None,
            actions: vec![],
            created_at: 1,
        }
    }

    fn action(id: &str, label: &str) -> ChannelAction {
        ChannelAction {
            id: id.into(),
            label: label.into(),
        }
    }

    #[test]
    fn an_approval_shows_the_function_and_two_buttons_carrying_the_item_ref() {
        let mut approval = item("approval");
        approval.function_id = Some("github::pr::create".into());
        approval.actions = vec![action("approve", "Approve"), action("deny", "Deny")];
        let (title, _, blocks) = compose(&approval);
        assert!(title.contains("`github::pr::create`"));
        let buttons = blocks
            .iter()
            .find(|b| b["type"] == "actions")
            .expect("an actions block")["elements"]
            .as_array()
            .unwrap()
            .clone();
        let ids: Vec<_> = buttons
            .iter()
            .map(|b| b["action_id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["iii_approve", "iii_deny"]);
        assert!(buttons.iter().all(|b| b["value"] == "r_1"));
        let shown = serde_json::to_string(&blocks).unwrap();
        assert!(shown.contains("Work laptop") && shown.contains("Other work"));
    }

    #[test]
    fn a_question_without_its_text_sends_the_person_to_the_console() {
        let mut question = item("question");
        question.actions = vec![action("dismiss", "Dismiss")];
        let (_, _, blocks) = compose(&question);
        let shown = serde_json::to_string(&blocks).unwrap();
        assert!(shown.contains("asks you something"));
        assert!(shown.contains("Answer it on Work laptop or in iii cloud."));
        assert!(!shown.contains("Reply in this thread"));
    }

    #[test]
    fn a_question_with_options_gets_a_button_each_and_a_thread_hint() {
        let mut question = item("question");
        question.project = Some("my-app".into());
        question.question = Some(ChannelQuestion {
            text: "Which <branch>?".into(),
            options: vec!["main".into(), "dev".into()],
            multiple: false,
        });
        question.actions = vec![action("answer", "Answer"), action("dismiss", "Dismiss")];
        let (_, _, blocks) = compose(&question);
        let shown = serde_json::to_string(&blocks).unwrap();
        assert!(shown.contains("Which &lt;branch&gt;?"), "markup is escaped");
        assert!(shown.contains("iii_option_0") && shown.contains("iii_option_1"));
        assert!(shown.contains("iii_dismiss"));
        assert!(shown.contains("Reply in this thread"));
        assert!(shown.contains("my-app"));
    }

    #[test]
    fn a_terminal_wait_and_a_test_have_their_words_and_no_buttons() {
        let mut wait = item("terminal_wait");
        wait.who = "Claude Code".into();
        wait.actions = vec![action("dismiss", "Dismiss")];
        let (title, _, blocks) = compose(&wait);
        assert!(
            title.contains("Claude Code")
                && title.contains("waits for you in a terminal on Work laptop")
        );
        assert!(blocks.iter().all(|b| b["type"] != "actions"));
        let (title, _, blocks) = compose(&item("test"));
        assert!(title.contains("A test from Work laptop.") && title.contains("come back to it"));
        assert!(blocks.iter().all(|b| b["type"] != "actions"));
    }

    #[test]
    fn a_warning_with_no_actions_has_no_buttons() {
        let (_, _, blocks) = compose(&item("failure"));
        assert!(blocks.iter().all(|b| b["type"] != "actions"));
    }

    fn withdraw_of(outcome: &str, place: &str, answer: Option<&str>) -> WithdrawRequest {
        WithdrawRequest {
            item_ref: "r_1".into(),
            outcome: outcome.into(),
            resolved_in: place.into(),
            answer: answer.map(str::to_string),
        }
    }

    #[test]
    fn the_resolved_line_says_you_here_and_where_elsewhere() {
        let line = |o, p, a| resolved_line(&withdraw_of(o, p, a));
        assert_eq!(line("approved", "slack", None), "Approved by you");
        assert_eq!(line("denied", "slack", None), "Denied by you");
        assert_eq!(line("answered", "slack", Some("dev")), "You answered dev");
        assert_eq!(line("answered", "console", None), "Answered on the Console");
        assert_eq!(line("approved", "iii_cloud", None), "Approved on iii cloud");
        assert_eq!(line("answered", "whatsapp", None), "Answered on Whatsapp");
    }

    #[test]
    fn a_slack_failure_becomes_its_short_code() {
        let error = Error::Handler("slack conversations.open failed: user_not_found".into());
        assert_eq!(reason_of(&error), "user_not_found");
        assert_eq!(
            reason_of(&Error::Handler("no bot token".into())),
            "slack_unavailable"
        );
    }
}
