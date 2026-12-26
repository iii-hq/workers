//! Slack as an attention channel (company view §1.7): the control plane hands an
//! item that needs the person to [`deliver`], takes it away with [`withdraw`],
//! and this worker brings the answer back with `control-plane::channels::reply`.
//!
//! The control plane decides when to deliver and what goes (only a
//! `ChannelItem`). This worker is the transport: a message from the bot in the
//! channel it posts to (its configured channel, else the DM of the person who
//! installed the app), Block Kit buttons whose value is the item's opaque
//! `item_ref`, and who answered (`team_id:user_id` of a signed payload or a
//! Socket Mode frame, with their name) on every answer. Anybody in the channel
//! it posts to may answer, and nobody anywhere else, on an old message either
//! (D-81). The app being installed is enough: the worker says where it could post
//! with `control-plane::channels::pair` at start and whenever that changes.
//!
//! The first one says where it posts. From then on only the person changes it,
//! in the Console: a changed configuration, or `start` in another DM, asks them.

use std::sync::Arc;

use iii_activity::channel::{
    self, ChannelAction, ChannelItem, ChannelManifest, ChannelReply, ConnectRequest,
    ConnectResponse, DeliverRequest, DeliverResponse, InboundManifest, LinkRequest, LinkResponse,
    PairRequest, PairResponse, PairSender, PairedBy, ReplyInput, ReplyResponse, ReplySender,
    SendsAs, StatusResponse, WithdrawRequest, WithdrawResponse, unknown_destination,
};
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::access;
use crate::catch_up;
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

/// What is kept of a delivered item: where it is, and what to edit it to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Delivered {
    channel: String,
    /// The destination it went to, when that is not the channel's id: a name,
    /// or a person's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to: Option<String>,
    ts: String,
    /// The first line of the message, kept when the buttons go away.
    title: String,
    /// The machine's name, for what the person is told to do there.
    #[serde(default)]
    machine: String,
    /// What was asked, as the message said it: it stays once answered (D-29).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    question: Option<String>,
}

/// What a session's `started_from_ref` stands for: the thread to link to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Origin {
    pub channel: String,
    pub thread_ts: String,
    /// Who wrote to the agent there last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

/// Registers `slack::attention::deliver` and `withdraw`.
pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    let mut manifest = ChannelManifest::new(CHANNEL, "Slack", "config");
    manifest.status = Some("slack::attention::status".to_string());
    manifest.link = Some("slack::origin::link".to_string());
    manifest.connect = Some("slack::attention::connect".to_string());
    // With the person's user token an answer goes out as the person, else as
    // the bot; the manifest says which as the worker starts.
    let sends_as = match deps.config.try_read() {
        Ok(cfg) if cfg.has_user() => SendsAs::Person,
        _ => SendsAs::Bot,
    };
    manifest.inbound = Some(InboundManifest::new("slack", sends_as));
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
    let for_connect = deps.clone();
    channel::register_connect(iii, &manifest, move |req| {
        let deps = for_connect.clone();
        async move { connect(&deps, req).await }
    });
    let for_link = deps.clone();
    channel::register_link(iii, &manifest, move |req| {
        let deps = for_link.clone();
        async move { Ok(link(&deps, req).await) }
    });
    let for_reply = deps.clone();
    channel::register_inbound_reply(iii, &manifest, move |req| {
        let deps = for_reply.clone();
        async move { crate::inbound::reply(&deps, req).await }
    });
}

/// `slack::attention::status`: ready with a bot token; the account is the
/// workspace's name and the person is who Slack shows them as.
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
        person: crate::inbound::person_name(deps).await,
        read_since: catch_up::read_since(deps),
    }
}

fn origin_key(origin_ref: &str) -> String {
    format!("origin:{origin_ref}")
}

/// Remembers what a `started_from_ref` stands for, so its thread can be linked.
pub async fn remember_origin(deps: &Deps, origin_ref: &str, origin: Origin) {
    let timeout = deps.cfg().await.timeout_ms;
    let _ = state::set(
        &deps.iii,
        STATE_SCOPE,
        &origin_key(origin_ref),
        serde_json::to_value(origin).unwrap_or(Value::Null),
        timeout,
    )
    .await;
}

async fn origin(deps: &Deps, origin_ref: &str) -> Option<Origin> {
    let timeout = deps.cfg().await.timeout_ms;
    let kept = state::get_value(&deps.iii, STATE_SCOPE, &origin_key(origin_ref), timeout).await?;
    serde_json::from_value(kept).ok()
}

/// `slack::origin::link`: the permalink of the thread; no url for an unknown ref.
pub async fn link(deps: &Deps, req: LinkRequest) -> LinkResponse {
    let Some(origin) = origin(deps, &req.origin_ref).await else {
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

fn destination_key() -> &'static str {
    "channel:sender"
}

/// Kept as the destination once the person disconnected Slack: it is no place's
/// id, so nobody is who the channel posts to until they connect it.
const OFF: &str = "";

/// Whether the person disconnected Slack.
pub(crate) async fn is_off(deps: &Deps) -> Result<bool, Error> {
    let timeout = deps.cfg().await.timeout_ms;
    let known = state::get(&deps.iii, STATE_SCOPE, destination_key(), timeout).await?;
    Ok(known == OFF)
}

/// Whether what somebody decides counts: only where the channel posts now, which
/// the control plane says; without it, where this worker last posted. While the
/// person has Slack disconnected, nobody's does; while it never had where to
/// post, everybody decides in the agent's threads, as before.
pub(crate) async fn may_decide(deps: &Deps, channel: &str, user: Option<&str>) -> bool {
    let linked = match channel::destination(&deps.iii, CHANNEL).await {
        Ok(answer) if answer.disconnected => return false,
        Ok(answer) => answer.sends_to,
        Err(_) => {
            let timeout = deps.cfg().await.timeout_ms;
            match state::get(&deps.iii, STATE_SCOPE, destination_key(), timeout).await {
                Ok(linked) => linked.as_str().map(str::to_string),
                Err(_) => return false,
            }
        }
    };
    match linked.as_deref() {
        Some(OFF) => false,
        Some(linked) => is_theirs(deps, linked, channel, user).await,
        None => true,
    }
}

/// Whether `channel` is the destination `linked`, or `user` is who that DM is
/// with: one person answers for themselves in any thread.
async fn is_theirs(deps: &Deps, linked: &str, channel: &str, user: Option<&str>) -> bool {
    linked == channel
        || user.is_some_and(|user| user == linked)
        || (linked.starts_with('D')
            && user.is_some()
            && crate::inbound::other_side(deps, linked).await.as_deref() == user)
}

/// `slack::attention::connect`: the person's Connect says where the app posts,
/// or they do (`sends_to`); their Disconnect makes the worker forget it at once.
pub async fn connect(deps: &Deps, request: ConnectRequest) -> Result<ConnectResponse, Error> {
    if !request.connected {
        posts_at(deps, OFF).await?;
        return Ok(ConnectResponse::default());
    }
    let Some(to) = request.sends_to else {
        let timeout = deps.cfg().await.timeout_ms;
        state::delete(&deps.iii, STATE_SCOPE, destination_key(), timeout).await?;
        crate::inbound::forget_person(deps);
        announce_by(deps, true, PairedBy::Request).await;
        return Ok(ConnectResponse::default());
    };
    let place = match request.check {
        true => named(deps, to.trim()).await?,
        false => PairSender {
            id: to,
            label: None,
        },
    };
    let timeout = deps.cfg().await.timeout_ms;
    let known = state::get(&deps.iii, STATE_SCOPE, destination_key(), timeout).await?;
    if known != place.id {
        if let Some(machine) = &request.machine_name {
            let text = linked_text(Some(machine), &place.id);
            let posted = json!({ "channel": place.id, "text": text });
            let said = slack::call(deps, "chat.postMessage", posted).await;
            if let (Err(error), true) = (said, request.check) {
                return Err(unknown_destination(match reason_of(&error).as_str() {
                    "slack_unavailable" => "Slack did not answer. Try again in a minute.",
                    _ => "The app cannot write there. Add it to that channel, then try again.",
                }));
            }
        }
        posts_at(deps, &place.id).await?;
        catch_up::begin(deps).await;
    }
    Ok(ConnectResponse {
        sends_to: Some(place),
    })
}

/// The place an id the person wrote names: a member's is their DM.
async fn named(deps: &Deps, id: &str) -> Result<PairSender, Error> {
    let unknown = |error: Option<Error>| {
        unknown_destination(match error.map(|error| reason_of(&error)).as_deref() {
            Some("slack_unavailable") => "Slack did not answer. Try again in a minute.",
            _ => {
                "Slack knows no channel or member by that id. In Slack, open the channel's or \
                 the person's details and copy the id (it starts with C or U). Add the app to a \
                 private channel first."
            }
        })
    };
    let asks = |method, params| slack::call(deps, method, params);
    if id.starts_with(['U', 'W']) {
        let dm = asks("conversations.open", json!({ "users": id })).await;
        let dm = dm.map_err(|error| unknown(Some(error)))?;
        let dm = dm["channel"]["id"].as_str().ok_or_else(|| unknown(None))?;
        return Ok(PairSender {
            id: dm.to_string(),
            label: Some(label_of(deps, id).await),
        });
    }
    if !id.starts_with(['C', 'D', 'G']) {
        return Err(unknown(None));
    }
    let info = asks("conversations.info", json!({ "channel": id })).await;
    let info = info.map_err(|error| unknown(Some(error)))?;
    let info = &info["channel"];
    let label = match (info["name"].as_str(), info["user"].as_str()) {
        (Some(name), _) => Some(format!("#{name}")),
        (_, Some(user)) => Some(label_of(deps, user).await),
        _ => None,
    };
    Ok(PairSender {
        id: id.to_string(),
        label,
    })
}

/// Keeps where the channel posts now. The agent's threads in the DM of before
/// show nothing more, unless whoever it is with may still talk to the agent.
async fn posts_at(deps: &Deps, place: &str) -> Result<(), Error> {
    let timeout = deps.cfg().await.timeout_ms;
    let key = destination_key();
    let before = state::get(&deps.iii, STATE_SCOPE, key, timeout).await?;
    if before == place {
        return Ok(());
    }
    state::set(&deps.iii, STATE_SCOPE, key, json!(place), timeout).await?;
    crate::inbound::forget_person(deps);
    let Some(before) = before.as_str().filter(|before| before.starts_with('D')) else {
        return Ok(());
    };
    let who = crate::inbound::other_side(deps, before).await;
    if crate::inbound::talks_to_the_agent(deps, who.as_deref()).await {
        return Ok(());
    }
    for (key, target) in catch_up::entries(deps, "session:").await {
        let session = key
            .strip_prefix("session:")
            .and_then(|key| key.strip_suffix(":target"));
        if let Some(session) = session.filter(|_| target["channel"] == before) {
            let _ = state::delete(&deps.iii, STATE_SCOPE, &key, timeout).await;
            crate::stream::forget(deps, session).await;
        }
    }
    Ok(())
}

fn linked_text(machine: Option<&str>, place: &str) -> String {
    let machine = machine.unwrap_or("your machine");
    let here = match place.starts_with('D') {
        true => "chat",
        false => "channel",
    };
    format!("Linked to {machine}. What needs you there will arrive in this {here}.")
}

pub(crate) async fn ephemeral(deps: &Deps, payload: &InteractionPayload, text: &str) {
    let (Some(channel), Some(user)) = (payload.channel.as_ref(), payload.user.as_ref()) else {
        return;
    };
    let mut params = json!({ "channel": channel.id, "user": user.id, "text": text });
    if let Some(thread) = payload.message.as_ref().and_then(|m| m.thread_ts.as_ref()) {
        params["thread_ts"] = json!(thread);
    }
    let _ = slack::call(deps, "chat.postEphemeral", params).await;
}

// ---------------------------------------------------------------------------
// Delivery and withdrawal
// ---------------------------------------------------------------------------

/// Escapes what Slack reads as markup in `mrkdwn`.
pub(crate) fn escape(text: &str) -> String {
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

/// What the item says under its first line: the text of a question, or what a
/// fix that asks to be sent changes.
fn says(item: &ChannelItem) -> Option<String> {
    let text = match (&item.question, &item.asks) {
        (Some(question), _) => question.text.clone(),
        (None, Some(asks)) => asks.changes.join("\n"),
        (None, None) => return None,
    };
    (!text.is_empty()).then(|| cut(&escape(&text), TEXT_LIMIT))
}

/// The message of an item: its first line (kept after the buttons go), the
/// fallback text and the blocks. Only what the `ChannelItem` carries is shown.
fn compose(item: &ChannelItem) -> (String, String, Vec<Value>) {
    let who = escape(&item.who);
    let machine = escape(&item.machine);
    let project = item.project.as_deref().unwrap_or("Other work");
    let title = match item.kind.as_str() {
        "approval" => match (&item.asks, &item.function_id) {
            (Some(asks), _) => format!("*Approval needed:* {}", escape(&asks.title)),
            (None, Some(function)) => {
                format!("*Approval needed* from {who}: `{}`", escape(function))
            }
            (None, None) => format!("*Approval needed* from {who}"),
        },
        "question" => format!("*{who} has a question*"),
        "failure" => format!("*{who} failed*"),
        "orphan" => format!("*{who} lost its process*"),
        "terminal_wait" => format!("*{who}* waits for you in a terminal on {machine}."),
        "test" => format!("*A test from {machine}.* Answers you send here come back to it."),
        _ => format!("*{who} needs you*"),
    };
    let context = format!("{machine} · {}", escape(project));
    // These only inform: no buttons, whatever the item lists.
    let informs = matches!(item.kind.as_str(), "terminal_wait" | "test");

    let mut blocks = vec![json!({ "type": "section",
        "text": { "type": "mrkdwn", "text": title } })];
    let mut options = Vec::new();
    if informs {
        blocks.push(
            json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": context }] }),
        );
        return (title.clone(), title.replace('*', ""), blocks);
    }
    if let Some(says) = says(item) {
        blocks.push(json!({ "type": "section", "text": { "type": "mrkdwn", "text": says } }));
    }
    if let Some(question) = &item.question {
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

/// `slack::attention::deliver`: a message from the bot in the channel it posts to.
pub async fn deliver(deps: &Deps, req: DeliverRequest) -> DeliverResponse {
    let not = |reason: &str| DeliverResponse {
        delivered: false,
        reason: Some(reason.to_string()),
    };
    let dm = req.to.sender_id.trim();
    if dm.is_empty() {
        return not("bad_sender");
    }
    if !deps.cfg().await.has_bot() {
        return not("no_bot_token");
    }
    // The thread that opened the work asks there itself, when whoever this goes
    // to may answer there.
    if let Some(origin_ref) = &req.origin_ref
        && let Some(origin) = origin(deps, origin_ref).await
        && is_theirs(deps, dm, &origin.channel, origin.user.as_deref()).await
    {
        return not("already_in_thread");
    }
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
    // Slack says the id of where it went.
    let posted_in = posted["channel"].as_str().unwrap_or(dm);
    let record = Delivered {
        channel: posted_in.to_string(),
        to: (posted_in != dm).then(|| dm.to_string()),
        ts: ts.to_string(),
        title,
        machine: req.item.machine.clone(),
        question: says(&req.item),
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
            &format!("channel:ts:{posted_in}:{ts}"),
            json!(req.item.item_ref),
            timeout,
        )
        .await,
    );
    if stored.is_err() {
        // Without the record the message could not be taken back: take it back now.
        let gone = json!({ "channel": posted_in, "ts": ts });
        let _ = slack::call(deps, "chat.delete", gone).await;
        return not("state_unavailable");
    }
    DeliverResponse {
        delivered: true,
        reason: None,
    }
}

/// How the message ends: "Approved by @ana" and "@ana answered <answer>" where it
/// was answered, else "<Outcome> on <where>". Whoever is in the channel may
/// answer, so it is never "you".
fn resolved_line(req: &WithdrawRequest) -> String {
    let here = req.resolved_in == CHANNEL;
    let by = req.by.as_deref().filter(|_| here).map(escape);
    if let Some(answer) = req.answer.as_deref().filter(|_| here) {
        let answer = escape(answer);
        return match by {
            Some(by) => format!("{by} answered {answer}"),
            None => format!("Answered {answer}"),
        };
    }
    let outcome = match req.outcome.as_str() {
        "approved" => "Approved",
        "denied" => "Denied",
        "answered" => "Answered",
        "dismissed" => "Dismissed",
        _ => "Closed",
    };
    if let Some(by) = by {
        return format!("{outcome} by {by}");
    }
    // The control plane sends no place when nobody answered (the item closed on its own).
    if req.resolved_in.trim().is_empty() {
        return outcome.to_string();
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

/// The message once its item closed: its first line, what was asked, and how
/// it ended; no buttons. The question stays, so the channel's history says
/// what was answered (D-29).
fn closed(record: &Delivered, resolved: &str) -> Value {
    let mut blocks =
        vec![json!({ "type": "section", "text": { "type": "mrkdwn", "text": record.title } })];
    if let Some(question) = &record.question {
        blocks.push(json!({ "type": "section", "text": { "type": "mrkdwn", "text": question } }));
    }
    blocks.push(json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": resolved }] }));
    json!({
        "text": format!("{} {resolved}", record.title.replace('*', "")),
        "blocks": blocks,
    })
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
    let mut update = closed(&record, &resolved);
    update["channel"] = json!(record.channel);
    update["ts"] = json!(record.ts);
    let updated = slack::call(deps, "chat.update", update).await;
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
// Where the channel posts, and answers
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

/// Where the installed app posts: a channel id and how to show it.
struct Target {
    channel: String,
    label: String,
}

/// The configured channel, else the DM of the person who installed the app
/// (the owner of the user token). `None` when neither is known.
async fn target(deps: &Deps) -> Option<Target> {
    let cfg = deps.cfg().await;
    if !cfg.has_bot() {
        return None;
    }
    if let Some(channel) = cfg.default_channel.as_deref().filter(|c| !c.is_empty()) {
        let name = slack::call(deps, "conversations.info", json!({ "channel": channel }))
            .await
            .ok()
            .and_then(|info| info["channel"]["name"].as_str().map(str::to_string));
        return Some(Target {
            channel: channel.to_string(),
            label: name.map_or_else(|| channel.to_string(), |name| format!("#{name}")),
        });
    }
    if !cfg.has_user() {
        return None;
    }
    let installer = slack::auth_test_with(deps, None, slack::TokenKind::User)
        .await
        .ok()?
        .user_id?;
    let opened = slack::call(deps, "conversations.open", json!({ "users": installer }))
        .await
        .ok()?;
    Some(Target {
        channel: opened["channel"]["id"].as_str()?.to_string(),
        label: label_of(deps, &installer).await,
    })
}

/// What one try at saying where the channel posts came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Announced {
    /// The control plane knows where the channel posts.
    Said,
    /// The app has no channel to post to yet (none configured, no installer known).
    NoTarget,
    /// The control plane did not take it (not connected yet): try again.
    Retry,
}

/// Says where the channel posts with `control-plane::channels::pair`. With
/// `force` (at start) it always says it; otherwise only when the target is not
/// the one already said. The first time a target is said, the channel gets a
/// short confirmation that names the machine.
pub async fn announce(deps: &Deps, force: bool) -> Announced {
    announce_by(deps, force, PairedBy::Config).await
}

async fn announce_by(deps: &Deps, force: bool, by: PairedBy) -> Announced {
    let Some(target) = target(deps).await else {
        return Announced::NoTarget;
    };
    let timeout = deps.cfg().await.timeout_ms;
    let known = state::get_string(&deps.iii, STATE_SCOPE, destination_key(), timeout).await;
    let changed = known.as_deref() != Some(target.channel.as_str());
    if !changed && !force {
        return Announced::Said;
    }
    let request = PairRequest {
        channel: CHANNEL.to_string(),
        sender: PairSender {
            id: target.channel.clone(),
            label: Some(target.label),
        },
        by: Some(by),
        text: None,
    };
    match channel::pair(&deps.iii, &request).await {
        Ok(answer) if answer.paired => {
            let _ = posts_at(deps, &target.channel).await;
            catch_up::begin(deps).await;
            if changed {
                let text = linked_text(answer.machine_name.as_deref(), &target.channel);
                say(deps, &target.channel, None, &text).await;
            }
            Announced::Said
        }
        // It posts somewhere else until the person accepts this one.
        Ok(PairResponse {
            sends_to: Some(place),
            ..
        }) => {
            let _ = posts_at(deps, &place).await;
            catch_up::begin(deps).await;
            Announced::Said
        }
        Ok(_) => {
            // The person disconnected Slack while this worker was off.
            let _ = posts_at(deps, OFF).await;
            Announced::NoTarget
        }
        Err(error) => {
            tracing::warn!(error = %error, "channels::pair failed");
            Announced::Retry
        }
    }
}

/// [`announce`], trying again while the control plane is not there yet.
pub async fn announce_until_said(deps: Arc<Deps>, force: bool) {
    for attempt in 0..ANNOUNCE_TRIES {
        if attempt > 0 {
            tokio::time::sleep(ANNOUNCE_WAIT).await;
        }
        // Only the first try forces: once said, a later one has nothing to add.
        if announce(&deps, force && attempt == 0).await != Announced::Retry {
            return;
        }
    }
}

/// How many times, and how far apart, a worker that starts before the control
/// plane tries to say where it posts.
const ANNOUNCE_TRIES: u32 = 40;
const ANNOUNCE_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// A bot token alone does not say who installed the app. While the channel
/// posts nowhere, the first person who writes to the bot in a DM makes that DM
/// the place it posts to. Returns whether the control plane was asked: it may
/// have said that Slack posts somewhere else, or that the person disconnected it.
pub async fn link_first_dm(deps: &Deps, user: &str, dm: &str) -> bool {
    let timeout = deps.cfg().await.timeout_ms;
    let Ok(known) = state::get(&deps.iii, STATE_SCOPE, destination_key(), timeout).await else {
        return false;
    };
    if !known.is_null() || target(deps).await.is_some() {
        return false;
    }
    // Who may not use the app is told so where the agent is asked ([`crate::turn`]).
    if deps.cfg().await.internal_only && access::check(deps, Some(user), dm).await.is_err() {
        return false;
    }
    let _ = link_dm(deps, user, dm, PairedBy::Message).await;
    true
}

/// `start` in a DM with the bot, while the channel posts somewhere else, asks
/// the person to make it post here. Returns whether it was that. `ts` is the
/// message's.
pub async fn on_start(
    deps: &Deps,
    user: &str,
    dm: &str,
    text: &str,
    ts: &str,
) -> Result<bool, Error> {
    let word = text.trim().trim_start_matches('/');
    if !word.eq_ignore_ascii_case("start") {
        return Ok(false);
    }
    let timeout = deps.cfg().await.timeout_ms;
    let known = state::get(&deps.iii, STATE_SCOPE, destination_key(), timeout).await?;
    // A DM between the person and somebody else is not the bot's.
    if known.is_null() || known == dm || !crate::inbound::bot_in(deps, dm).await {
        return Ok(false);
    }
    if !access::refused(deps, Some(user), dm, ts).await {
        link_dm(deps, user, dm, PairedBy::Request).await?;
    }
    Ok(true)
}

async fn link_dm(deps: &Deps, user: &str, dm: &str, by: PairedBy) -> Result<(), Error> {
    let request = PairRequest {
        channel: CHANNEL.to_string(),
        sender: PairSender {
            id: dm.to_string(),
            label: Some(label_of(deps, user).await),
        },
        by: Some(by),
        text: None,
    };
    match channel::pair(&deps.iii, &request).await {
        Ok(answer) if answer.paired => {
            let _ = posts_at(deps, dm).await;
            catch_up::begin(deps).await;
            let text = linked_text(answer.machine_name.as_deref(), dm);
            say(deps, dm, None, &text).await;
        }
        // It posts somewhere else, which this worker may have lost.
        Ok(PairResponse {
            sends_to: Some(place),
            pending,
            ..
        }) => {
            let _ = posts_at(deps, &place).await;
            if pending {
                say(deps, dm, None, channel::ACCEPT_FIRST).await;
            }
        }
        // The person disconnected Slack.
        Ok(_) => {
            let _ = posts_at(deps, OFF).await;
            if by == PairedBy::Request {
                say(deps, dm, None, channel::ACCEPT_FIRST).await;
            }
        }
        // Asked again when the control plane is back.
        Err(error) if channel::unreachable(&error) => return Err(error),
        Err(error) => tracing::warn!(error = %error, "channels::pair failed"),
    }
    Ok(())
}

/// A message in a thread. Returns whether it was taken here: a reply in the
/// thread of an item it was sent. Anything else is for the harness as before.
pub async fn on_thread_reply(
    deps: &Deps,
    team: Option<&str>,
    user: Option<&str>,
    channel: &str,
    text: &str,
    ts: &str,
    thread_ts: Option<&str>,
) -> Result<bool, Error> {
    let (Some(user), Some(team)) = (user, team) else {
        return Ok(false);
    };
    let Some(thread) = thread_ts.filter(|thread| *thread != ts) else {
        return Ok(false);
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
        return Ok(false);
    };
    if access::refused(deps, Some(user), channel, thread).await {
        return Ok(true);
    }
    let given_in = given_in(deps, &item_ref, channel).await;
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
            label: Some(label_of(deps, user).await),
        },
        given_in: Some(given_in),
    };
    match channel::reply(&deps.iii, &reply).await {
        // The answer is given when the control plane is back.
        Err(error) if channel::unreachable(&error) => return Err(error),
        answer => {
            if let Answered::Say(text) = answered(answer) {
                say(deps, channel, Some(thread), &text).await;
            }
        }
    }
    Ok(true)
}

/// The destination an answer about an item was given in, as the control plane
/// knows it: the channel it was written in, or how that one was written.
async fn given_in(deps: &Deps, item_ref: &str, channel: &str) -> String {
    let timeout = deps.cfg().await.timeout_ms;
    let key = format!("channel:item:{item_ref}");
    let kept = state::get_value(&deps.iii, STATE_SCOPE, &key, timeout).await;
    kept.and_then(|kept| serde_json::from_value::<Delivered>(kept).ok())
        .filter(|record| record.channel == channel)
        .and_then(|record| record.to)
        .unwrap_or_else(|| channel.to_string())
}

/// What to tell the person about what `channels::reply` answered: it never
/// names the item.
fn answered(answer: Result<ReplyResponse, Error>) -> Answered {
    match answer {
        Ok(answer) if answer.result == "applied" => Answered::Applied,
        Ok(answer) => match channel::decided_before(answer.standing.as_deref()) {
            Some(said) => Answered::Say(said.to_owned()),
            None => refusal_of(answer.reason.as_deref()),
        },
        Err(error) => {
            tracing::warn!(error = %error, "channels::reply failed");
            refusal_of(channel::may_have_counted(&error).then_some(channel::NO_ANSWER))
        }
    }
}

/// What the person is told about an answer.
#[derive(Debug, PartialEq, Eq)]
enum Answered {
    Applied,
    /// The item belongs to another machine (the same app serves several):
    /// nobody here answers it.
    Silent,
    Say(String),
}

/// What a refusal's reason becomes. An `unknown_item` is another machine's
/// item: no word, only a debug line.
fn refusal_of(reason: Option<&str>) -> Answered {
    let text = match reason {
        Some("unknown_item") => {
            tracing::debug!("channels::reply: the item is another machine's; staying silent");
            return Answered::Silent;
        }
        Some("not_destination") => channel::CANNOT_ANSWER,
        Some("item_closed") => "That one is already closed.",
        Some("invalid_input") => "That option does not exist.",
        Some("action_not_allowed") => "That answer is not available for this item.",
        Some(channel::NO_ANSWER) => channel::MAYBE_DECIDED,
        _ => "That did not go through. Try again.",
    };
    Answered::Say(text.to_string())
}

/// Whether a block action belongs to this channel's buttons.
pub fn is_channel_action(action_id: &str) -> bool {
    action_id.starts_with(ACTION_PREFIX)
}

/// A click on an item's button. The identity is the payload's own user and team,
/// which Slack signed (HMAC) or sent over Socket Mode.
pub async fn on_click(deps: &Deps, payload: &InteractionPayload, action_id: &str, item_ref: &str) {
    let label = match payload.user.as_ref() {
        Some(user) => Some(label_of(deps, &user.id).await),
        None => None,
    };
    let Some(mut reply) = click_reply(payload, action_id, item_ref, label) else {
        return;
    };
    // Without its channel there is no telling where it was pressed.
    reply.given_in = Some(match payload.channel.as_ref() {
        Some(channel) => given_in(deps, item_ref, &channel.id).await,
        None => String::new(),
    });
    if let Answered::Say(text) = answered(channel::reply(&deps.iii, &reply).await) {
        ephemeral(deps, payload, &text).await;
    }
}

/// What a click says to the control plane, `None` for a button this channel
/// did not make.
fn click_reply(
    payload: &InteractionPayload,
    action_id: &str,
    item_ref: &str,
    label: Option<String>,
) -> Option<ChannelReply> {
    let (action, option_index) = match action_id {
        "iii_approve" => ("approve", None),
        "iii_deny" => ("deny", None),
        "iii_dismiss" => ("dismiss", None),
        other => {
            let index = other
                .strip_prefix("iii_option_")
                .and_then(|n| n.parse::<usize>().ok())?;
            ("answer", Some(index))
        }
    };
    let input = option_index.map(|index| ReplyInput {
        option: None,
        option_index: Some(index as u32),
        text: None,
    });
    let sender = click_sender(payload);
    Some(ChannelReply {
        channel: CHANNEL.to_string(),
        item_ref: item_ref.to_string(),
        action_id: action.to_string(),
        input,
        sender: ReplySender {
            verified: sender.is_some(),
            id: sender.unwrap_or_default(),
            label,
        },
        given_in: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_activity::channel::{CHANNEL_CONTRACT, ChannelAsks, ChannelQuestion};

    fn item(kind: &str) -> ChannelItem {
        ChannelItem {
            contract: CHANNEL_CONTRACT,
            item_ref: "r_1".into(),
            machine: "Work laptop".into(),
            project: None,
            kind: kind.into(),
            severity: "warning".into(),
            who: "Agent session".into(),
            asks: None,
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

    /// D-201: whoever decides reads what the fix sends, and not the name of a function.
    #[test]
    fn a_fix_that_asks_to_be_sent_says_what_it_changes_and_keeps_it_once_closed() {
        let mut approval = item("approval");
        approval.function_id = Some("iii-cloud::handoff::push".into());
        approval.asks = Some(ChannelAsks {
            title: "Send Fix #10 to GitHub".into(),
            changes: vec!["Adds <the> comma · brindes.py · Not tested".into()],
        });
        let (title, fallback, blocks) = compose(&approval);
        assert_eq!(title, "*Approval needed:* Send Fix #10 to GitHub");
        assert!(fallback.starts_with("Approval needed: Send Fix #10 to GitHub ("));
        let changes = "Adds &lt;the&gt; comma · brindes.py · Not tested";
        assert_eq!(blocks[1]["text"]["text"], changes);
        assert!(!serde_json::to_string(&blocks).unwrap().contains("::"));
        assert_eq!(says(&approval).as_deref(), Some(changes));
    }

    #[test]
    fn a_question_always_shows_its_text_and_its_buttons() {
        let mut question = item("question");
        question.question = Some(ChannelQuestion {
            text: "Which branch?".into(),
            options: vec![],
            multiple: false,
        });
        question.actions = vec![action("answer", "Answer"), action("dismiss", "Dismiss")];
        let (_, _, blocks) = compose(&question);
        let shown = serde_json::to_string(&blocks).unwrap();
        assert!(shown.contains("Which branch?") && shown.contains("iii_dismiss"));
        assert!(!shown.contains("asks you something"));
    }

    /// Several asked at once: the text says where they are answered, and only Dismiss is a button.
    #[test]
    fn several_questions_at_once_have_no_button_that_answers() {
        let mut question = item("question");
        question.question = Some(ChannelQuestion {
            text: "2 questions: Runner, Name\n\nAnswer them in the Console or in iii cloud.".into(),
            options: vec![],
            multiple: false,
        });
        question.actions = vec![action("dismiss", "Dismiss")];
        let (_, _, blocks) = compose(&question);
        let shown = serde_json::to_string(&blocks).unwrap();
        assert!(shown.contains("Answer them in the Console or in iii cloud."));
        assert!(!shown.contains("iii_option") && !shown.contains("Reply in this thread"));
        let buttons = blocks.iter().find(|b| b["type"] == "actions").unwrap();
        assert_eq!(buttons["elements"].as_array().unwrap().len(), 1);
        assert_eq!(buttons["elements"][0]["action_id"], "iii_dismiss");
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
        let by = (place == "slack").then(|| "@Bob".to_string());
        WithdrawRequest {
            item_ref: "r_1".into(),
            outcome: outcome.into(),
            resolved_in: place.into(),
            by,
            answer: answer.map(str::to_string),
        }
    }

    #[test]
    fn the_resolved_line_names_who_answered_here_and_where_elsewhere() {
        let line = |o, p, a| resolved_line(&withdraw_of(o, p, a));
        assert_eq!(line("approved", "slack", None), "Approved by @Bob");
        assert_eq!(line("denied", "slack", None), "Denied by @Bob");
        assert_eq!(line("answered", "slack", Some("dev")), "@Bob answered dev");
        // A control plane that does not say who.
        let unnamed = WithdrawRequest {
            by: None,
            ..withdraw_of("approved", "slack", None)
        };
        assert_eq!(resolved_line(&unnamed), "Approved on Slack");
        assert_eq!(line("answered", "console", None), "Answered on the Console");
        assert_eq!(line("approved", "iii_cloud", None), "Approved on iii cloud");
        assert_eq!(line("answered", "whatsapp", None), "Answered on Whatsapp");
    }

    /// D-29: once answered, the message kept only "Agent session has a
    /// question" and "You answered Hoje.": the question was gone.
    #[test]
    fn a_closed_question_keeps_what_was_asked() {
        let record = Delivered {
            channel: "D1".into(),
            to: None,
            ts: "1.2".into(),
            title: "*Agent session has a question*".into(),
            machine: "Work laptop".into(),
            question: Some("Which day goes in the report?".into()),
        };
        let message = closed(&record, "@Ada answered Hoje.");
        let texts: Vec<&str> = message["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                b["text"]["text"]
                    .as_str()
                    .or(b["elements"][0]["text"].as_str())
                    .unwrap()
            })
            .collect();
        assert_eq!(
            texts,
            [
                "*Agent session has a question*",
                "Which day goes in the report?",
                "@Ada answered Hoje."
            ]
        );
        assert!(
            message["blocks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|b| b["type"] != "actions")
        );
        // An approval has no question: its title and how it ended.
        let approval = Delivered {
            question: None,
            ..record
        };
        assert_eq!(
            closed(&approval, "Approved by @Bob.")["blocks"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        // A record kept before this change still reads.
        let old: Delivered = serde_json::from_value(
            json!({ "channel": "D1", "ts": "1.2", "title": "t", "machine": "m" }),
        )
        .unwrap();
        assert_eq!(old.question, None);
    }

    #[test]
    fn an_option_button_the_worker_made_comes_back_as_an_answer_by_its_place() {
        let mut asked = item("question");
        asked.question = Some(ChannelQuestion {
            text: "Which environment?".into(),
            options: vec!["Staging".into(), "Production".into()],
            multiple: false,
        });
        asked.actions = vec![action("answer", "Answer"), action("dismiss", "Dismiss")];
        let (_, _, blocks) = compose(&asked);
        let buttons = blocks.iter().find(|b| b["type"] == "actions").unwrap()["elements"].clone();
        let production = &buttons[1];
        assert_eq!(production["action_id"], "iii_option_1");
        let payload: InteractionPayload = serde_json::from_value(json!({
            "type": "block_actions",
            "team": { "id": "T1", "domain": "demo" },
            "user": { "id": "U1", "team_id": "T1", "username": "ada" },
            "channel": { "id": "C1", "name": "avisos" },
            "message": { "ts": "1.2" },
            "actions": [{ "type": "button", "action_id": production["action_id"],
                          "block_id": "b", "value": production["value"] }],
        }))
        .unwrap();
        let clicked = &payload.actions[0];
        assert!(is_channel_action(&clicked.action_id));
        let reply = click_reply(
            &payload,
            &clicked.action_id,
            clicked.value.as_deref().unwrap(),
            Some("@ada".into()),
        )
        .unwrap();
        assert_eq!(reply.action_id, "answer");
        assert_eq!(reply.item_ref, "r_1");
        assert_eq!(reply.input.unwrap().option_index, Some(1));
        assert_eq!(reply.sender.id, "T1:U1");
    }

    #[test]
    fn another_machines_item_is_met_with_silence_and_a_closed_one_is_said() {
        assert_eq!(refusal_of(Some("unknown_item")), Answered::Silent);
        assert_eq!(
            refusal_of(Some("item_closed")),
            Answered::Say("That one is already closed.".into())
        );
        assert_eq!(
            refusal_of(Some("invalid_input")),
            Answered::Say("That option does not exist.".into())
        );
    }

    #[test]
    fn an_answer_that_may_have_counted_is_said_to_be_neither() {
        let maybe = Answered::Say(channel::MAYBE_DECIDED.into());
        assert_eq!(refusal_of(Some(channel::NO_ANSWER)), maybe);
        assert_eq!(answered(Err(Error::Timeout)), maybe);
        assert_eq!(
            answered(Err(Error::Handler("database is locked".into()))),
            Answered::Say("That did not go through. Try again.".into())
        );
    }

    #[test]
    fn an_item_that_closed_on_its_own_says_only_closed() {
        let line = |o, p, a| resolved_line(&withdraw_of(o, p, a));
        assert_eq!(line("dismissed", "", None), "Dismissed");
        assert_eq!(line("resolved", "", None), "Closed");
        assert_eq!(line("closed", "  ", None), "Closed");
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
