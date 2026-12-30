//! Telegram as an attention channel (company view §1.7): the control plane hands
//! an item that needs the person to [`deliver`], takes it away with [`withdraw`],
//! and this worker brings the answer back with `control-plane::channels::reply`.
//!
//! The control plane decides when to deliver and what goes (only a
//! `ChannelItem`). This worker is the transport: a message in the chat it sends
//! to, an inline keyboard whose `callback_data` carries the item's opaque
//! `item_ref`, and the `from.id` Telegram sent with each callback or message
//! as who answered. Anybody in the chat it sends to may answer, and nobody
//! anywhere else, in an old message either (D-81).
//!
//! The first private message or `/start` links its chat. From then on only the
//! person changes it, in the Console: a `/start` from any other chat asks them.
//!
//! The channel id is `telegram` (what `started_from` and the Console say); its
//! functions keep this worker's prefix: `telegram-bot::attention::deliver` and
//! `withdraw`.
//!
//! With the webhook adapter the identity is only as good as the update, so the
//! webhook secret is mandatory for the channel: without it nothing is
//! delivered, and no destination or answer is read (see [`identity_proven`]).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use iii_activity::channel::{
    self, ChannelAction, ChannelItem, ChannelManifest, ChannelReply, ConnectRequest,
    ConnectResponse, DeliverRequest, DeliverResponse, InboundManifest, LinkRequest, LinkResponse,
    PairRequest, PairResponse, PairSender, PairedBy, ReplyInput, ReplySender, SendsAs,
    StatusResponse, WithdrawRequest, WithdrawResponse, unknown_destination,
};
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::{state, telegram};
use crate::config::{UpdatesAdapter, WorkerConfig};
use crate::deps::{Deps, STATE_SCOPE};
use crate::types::{TelegramCallbackQuery, TelegramMessage, TelegramUser};

/// The channel id.
pub const CHANNEL: &str = "telegram";
/// Prefix of the `callback_data` of this channel's buttons.
const DATA_PREFIX: &str = "i:";
/// Telegram's limit for `callback_data`.
const DATA_LIMIT: usize = 64;
/// Telegram's limit for a message is 4096 characters.
const TEXT_LIMIT: usize = 3500;

const NEEDS_SECRET: &str = "This bot cannot link until its webhook secret is set. \
Set updates.webhook.config.secret in the telegram-bot configuration, then send /start again.";

/// What is kept of a delivered item: where it is, and what to edit it to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Delivered {
    chat_id: i64,
    message_id: i64,
    /// The text of the message, kept when the keyboard goes away.
    title: String,
    /// The machine's name, for what the person is told to do there.
    #[serde(default)]
    machine: String,
}

/// What a session's `started_from_ref` stands for: the chat to link to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Origin {
    chat_id: i64,
}

/// Registers `telegram-bot::attention::deliver` and `withdraw`.
pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    let mut manifest = ChannelManifest::new(CHANNEL, "Telegram", "message");
    manifest.deliver = "telegram-bot::attention::deliver".to_string();
    manifest.withdraw = "telegram-bot::attention::withdraw".to_string();
    manifest.status = Some("telegram-bot::attention::status".to_string());
    manifest.link = Some("telegram-bot::origin::link".to_string());
    manifest.connect = Some("telegram-bot::attention::connect".to_string());
    // What other chats write to the bot is reported; the answer goes out from the bot.
    manifest.inbound = Some(InboundManifest::new("telegram-bot", SendsAs::Bot));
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

/// The bot's `@username`, from `getMe`.
async fn bot_username(deps: &Deps) -> Option<String> {
    telegram::get_me(deps)
        .await
        .ok()
        .and_then(|me| me["username"].as_str().map(str::to_string))
}

/// The first name in the paired chat: only a chat with one person has one.
async fn person_name(deps: &Deps) -> Option<String> {
    let timeout = deps.cfg().await.timeout_ms;
    let chat_id = state::get_string(&deps.iii, STATE_SCOPE, destination_key(), timeout)
        .await?
        .parse()
        .ok()?;
    let chat = telegram::get_chat(deps, chat_id).await.ok()?;
    chat["first_name"]
        .as_str()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// `telegram-bot::attention::status`: ready when the identity can be proven (see
/// [`identity_proven`]) and the bot answers; the account is the bot's `@name`.
pub async fn status(deps: &Deps) -> StatusResponse {
    let proven = identity_proven(&*deps.cfg().await);
    // At once: the Console waits 1 s for a status, and each is a call to Telegram.
    let (username, person) = tokio::join!(bot_username(deps), person_name(deps));
    StatusResponse {
        ready: proven && username.is_some(),
        account: username.map(|name| format!("@{name}")),
        window: None,
        person,
        read_since: Some(deps.runtime.read_since.load(Ordering::Relaxed)),
    }
}

fn origin_key(origin_ref: &str) -> String {
    format!("origin:{origin_ref}")
}

/// Remembers what a `started_from_ref` stands for, so its chat can be linked.
pub async fn remember_origin(deps: &Deps, origin_ref: &str, chat_id: i64) {
    let timeout = Some(deps.cfg().await.timeout_ms);
    let _ = state::set(
        &deps.iii,
        STATE_SCOPE,
        &origin_key(origin_ref),
        serde_json::to_value(Origin { chat_id }).unwrap_or(Value::Null),
        timeout,
    )
    .await;
}

/// `telegram-bot::origin::link`: `https://t.me/<username>` when the chat has a
/// public username, else the link to the chat with the bot; no url for an
/// unknown ref.
pub async fn link(deps: &Deps, req: LinkRequest) -> LinkResponse {
    let timeout = Some(deps.cfg().await.timeout_ms);
    let origin = state::get(
        &deps.iii,
        STATE_SCOPE,
        &origin_key(&req.origin_ref),
        timeout,
    )
    .await
    .ok()
    .and_then(|v| serde_json::from_value::<Origin>(v).ok());
    let Some(origin) = origin else {
        return LinkResponse { url: None };
    };
    let public = telegram::get_chat(deps, origin.chat_id)
        .await
        .ok()
        .and_then(|chat| chat["username"].as_str().map(str::to_string))
        .filter(|name| !name.is_empty());
    let name = match public {
        Some(name) => Some(name),
        None => bot_username(deps).await,
    };
    LinkResponse {
        url: name.map(|name| format!("https://t.me/{name}")),
    }
}

// ---------------------------------------------------------------------------
// Identity
// ---------------------------------------------------------------------------

/// Whether an update's `from.id` proves who wrote. Long polling asks Telegram
/// with the bot's token; a webhook proves it only with its secret.
pub fn identity_proven(cfg: &WorkerConfig) -> bool {
    match &cfg.updates {
        UpdatesAdapter::Webhook(webhook) => {
            webhook.secret.as_deref().is_some_and(|s| !s.is_empty())
        }
        _ => true,
    }
}

pub(crate) fn destination_key() -> &'static str {
    "channel:sender"
}

/// Kept as the destination once the person disconnected the channel: it is no
/// chat's id, so every chat is another one until they connect it.
const OFF: &str = "";

/// The chat the channel sends to; `None` when none is linked. `Err` when the
/// state does not answer, which says nothing about the link: a message then
/// waits, for a stranger's must neither take the link nor reach the agent.
pub(crate) async fn destination(deps: &Deps) -> Result<Option<String>, Error> {
    let timeout = deps.cfg().await.timeout_ms;
    let value = state::get(&deps.iii, STATE_SCOPE, destination_key(), Some(timeout))
        .await
        .map_err(not_taken)?;
    Ok(value.as_str().map(str::to_string))
}

/// Whether what a chat decides counts: only where the channel sends now, which
/// the control plane says. Without it, where this worker last sent. While the
/// person has the channel disconnected, none does; while no chat was ever
/// linked, every chat with the bot decides its own work, as before.
pub(crate) async fn may_decide(deps: &Deps, chat_id: i64) -> Result<bool, Error> {
    let linked = match channel::destination(&deps.iii, CHANNEL).await {
        Ok(answer) if answer.disconnected => return Ok(false),
        Ok(answer) => answer.sends_to,
        Err(_) => destination(deps).await?,
    };
    Ok(match linked {
        Some(linked) => linked == chat_id.to_string() && identity_proven(&*deps.cfg().await),
        None => true,
    })
}

/// Whether a chat runs the bot's commands: the linked one, those `bridge_users`
/// lists, and every one while none was ever linked.
pub(crate) async fn may_use(
    deps: &Deps,
    chat_id: i64,
    user_id: Option<i64>,
) -> Result<bool, Error> {
    let cfg = deps.cfg().await;
    if !identity_proven(&cfg) || crate::inbound::may_bridge(&cfg, chat_id, user_id) {
        return Ok(true);
    }
    let linked = destination(deps).await?;
    Ok(linked.is_none_or(|linked| linked == chat_id.to_string()))
}

/// The code of an update nobody took: what it needs is not up.
const NOT_TAKEN: &str = "not_taken";

/// Telegram keeps the update this is returned for, and it is handled again
/// (D-83). Only for what works when tried again: anything else is logged and
/// confirmed, or it would come back until Telegram drops it.
pub(crate) fn not_taken(error: Error) -> Error {
    Error::Remote {
        code: NOT_TAKEN.into(),
        message: error.to_string(),
        stacktrace: None,
    }
}

pub(crate) fn is_not_taken(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. } if code == NOT_TAKEN)
}

/// `telegram-bot::attention::connect`: after the person's Disconnect the bot
/// sends nowhere, and the next private message or `/start` links its chat. A
/// Connect has nothing to do (a message says which chat), unless the person says
/// where it sends.
pub async fn connect(deps: &Deps, request: ConnectRequest) -> Result<ConnectResponse, Error> {
    let timeout = Some(deps.cfg().await.timeout_ms);
    if !request.connected {
        let before = destination(deps).await?;
        state::set(
            &deps.iii,
            STATE_SCOPE,
            destination_key(),
            json!(OFF),
            timeout,
        )
        .await?;
        if let Some(before) = before.and_then(|before| before.parse().ok()) {
            leave(deps, before).await;
        }
        return Ok(ConnectResponse::default());
    }
    let Some(to) = request.sends_to else {
        state::delete(&deps.iii, STATE_SCOPE, destination_key(), timeout).await?;
        return Ok(ConnectResponse::default());
    };
    let place = match request.check {
        true => named(deps, to.trim()).await?,
        false => PairSender {
            id: to,
            label: None,
        },
    };
    let before = destination(deps).await?;
    if before.as_ref() != Some(&place.id) {
        if let (Some(machine), Ok(chat_id)) = (&request.machine_name, place.id.parse()) {
            let text = linked_text(Some(machine));
            let said = telegram::send_message(deps, chat_id, &text, None, None).await;
            // It says whether the bot may write there at all.
            if said.is_err() && request.check {
                return Err(no_such_chat());
            }
        }
        let key = destination_key();
        state::set(&deps.iii, STATE_SCOPE, key, json!(place.id), timeout).await?;
        if let Some(before) = before.and_then(|before| before.parse().ok()) {
            leave(deps, before).await;
        }
    }
    Ok(ConnectResponse {
        sends_to: Some(place),
    })
}

fn no_such_chat() -> Error {
    unknown_destination(
        "No chat with that id has written to the bot. Send it a message from there, then try again.",
    )
}

/// The chat an id the person wrote names.
async fn named(deps: &Deps, id: &str) -> Result<PairSender, Error> {
    let chat_id: i64 = id.parse().map_err(|_| no_such_chat())?;
    if !identity_proven(&*deps.cfg().await) {
        return Err(unknown_destination(
            "The bot's webhook has no secret. Set one in its configuration, then try again.",
        ));
    }
    let chat = telegram::get_chat(deps, chat_id).await;
    let chat = chat.map_err(|error| match reason_of(&error).as_str() {
        "telegram_unavailable" => {
            unknown_destination("Telegram did not answer. Try again in a minute.")
        }
        _ => no_such_chat(),
    })?;
    Ok(PairSender {
        id: chat_id.to_string(),
        label: label_of_chat(&chat),
    })
}

/// The chat the channel sent to until now: the agent's session there shows it
/// nothing more, unless `bridge_users` lets it talk to the agent.
async fn leave(deps: &Deps, chat_id: i64) {
    if crate::inbound::may_bridge(&*deps.cfg().await, chat_id, None) {
        return;
    }
    if let Err(error) = crate::kv::clear_chat_session(deps, chat_id).await {
        tracing::warn!(%error, "the chat of before kept its session");
    }
}

/// How `getChat` names a chat, as [`chat_label`] names one from a message.
fn label_of_chat(chat: &Value) -> Option<String> {
    let of = |key: &str| chat[key].as_str().filter(|text| !text.is_empty());
    match (of("title"), of("first_name"), of("username")) {
        (Some(title), _, _) => Some(title.to_owned()),
        (_, Some(name), Some(user)) => Some(format!("{name} (@{user})")),
        (_, Some(name), _) => Some(name.to_owned()),
        (_, _, Some(user)) => Some(format!("@{user}")),
        _ => None,
    }
}

fn linked_text(machine: Option<&str>) -> String {
    let machine = machine.unwrap_or("your machine");
    format!("Linked to {machine}. What needs you there will arrive in this chat.")
}

async fn remember_destination(deps: &Deps, chat_id: &str) {
    let timeout = deps.cfg().await.timeout_ms;
    let _ = state::set(
        &deps.iii,
        STATE_SCOPE,
        destination_key(),
        json!(chat_id),
        Some(timeout),
    )
    .await;
}

pub(crate) fn label_of(user: &TelegramUser) -> String {
    match (&user.username, &user.first_name) {
        (Some(name), _) if !name.is_empty() => format!("@{name}"),
        (_, Some(name)) if !name.is_empty() => name.clone(),
        _ => user.id.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Delivery and withdrawal
// ---------------------------------------------------------------------------

fn cut(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn data(action: &str, item_ref: &str) -> String {
    format!("{DATA_PREFIX}{action}:{item_ref}")
}

/// The message of an item (plain text) and its keyboard rows. Only what the
/// `ChannelItem` carries is shown.
fn compose(item: &ChannelItem) -> (String, Vec<Vec<(String, String)>>) {
    let project = item.project.as_deref().unwrap_or("Other work");
    // These only inform: no buttons, whatever the item lists.
    let informs = matches!(item.kind.as_str(), "terminal_wait" | "test");
    let mut lines = vec![match item.kind.as_str() {
        "approval" => match &item.asks {
            Some(asks) => format!("Approval needed: {}", asks.title),
            None => format!("Approval needed from {}", item.who),
        },
        "question" => format!("{} has a question", item.who),
        "failure" => format!("{} failed", item.who),
        "orphan" => format!("{} lost its process", item.who),
        "terminal_wait" => format!(
            "{} waits for you in a terminal on {}.",
            item.who, item.machine
        ),
        "test" => format!(
            "A test from {}. Answers you send here come back to it.",
            item.machine
        ),
        _ => format!("{} needs you", item.who),
    }];
    if let Some(function) = item
        .function_id
        .as_ref()
        .filter(|_| item.kind == "approval" && item.asks.is_none())
    {
        lines.push(function.clone());
    }
    let title = lines.join("\n");
    if informs {
        return (title, Vec::new());
    }
    let mut text = format!("{title}\n{} · {project}", item.machine);

    if let Some(asks) = item.asks.as_ref().filter(|asks| !asks.changes.is_empty()) {
        text.push_str(&format!(
            "\n\n{}",
            cut(&asks.changes.join("\n"), TEXT_LIMIT)
        ));
    }
    let mut options = Vec::new();
    if let Some(question) = &item.question {
        text.push_str(&format!("\n\n{}", cut(&question.text, TEXT_LIMIT)));
        options = question.options.clone();
    }

    let mut rows: Vec<Vec<(String, String)>> = Vec::new();
    let mut decide = Vec::new();
    let mut can_type = false;
    for ChannelAction { id, label } in &item.actions {
        match id.as_str() {
            "approve" => decide.push((label.clone(), data("a", &item.item_ref))),
            "deny" => decide.push((label.clone(), data("d", &item.item_ref))),
            "dismiss" => decide.push((label.clone(), data("x", &item.item_ref))),
            "answer" => {
                can_type = true;
                for (index, option) in options.iter().enumerate() {
                    rows.push(vec![(
                        cut(option, 60),
                        data(&format!("o{index}"), &item.item_ref),
                    )]);
                }
            }
            _ => {}
        }
    }
    if !decide.is_empty() {
        rows.insert(0, decide);
    }
    if can_type {
        text.push_str("\n\nReply to this message to answer in your own words.");
    }
    (text, rows)
}

fn reason_of(error: &Error) -> String {
    let text = error.to_string();
    let code = text
        .split("\"error_code\":")
        .nth(1)
        .map(|rest| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
        })
        .filter(|code| !code.is_empty());
    match code {
        Some(code) => format!("telegram_{code}"),
        None => "telegram_unavailable".to_string(),
    }
}

/// `telegram-bot::attention::deliver`: a message in the chat the channel sends to.
pub async fn deliver(deps: &Deps, req: DeliverRequest) -> DeliverResponse {
    let not = |reason: &str| DeliverResponse {
        delivered: false,
        reason: Some(reason.to_string()),
    };
    if !identity_proven(&*deps.cfg().await) {
        return not("webhook_secret_required");
    }
    let Ok(chat_id) = req.to.sender_id.parse::<i64>() else {
        return not("bad_sender");
    };
    // The conversation that opened the work asks there itself, when it is this one.
    if let Some(origin_ref) = &req.origin_ref
        && *origin_ref == crate::functions::webhook::origin_ref(chat_id)
        && crate::kv::chat_session(deps, chat_id).await.is_some()
    {
        return not("already_in_thread");
    }
    let (text, rows) = compose(&req.item);
    if rows
        .iter()
        .flatten()
        .any(|(_, callback)| callback.len() > DATA_LIMIT)
    {
        return not("item_ref_too_long");
    }
    let keyboard = (!rows.is_empty()).then(|| telegram::inline_keyboard(rows));
    let message_id = match telegram::send_message(deps, chat_id, &text, keyboard, None).await {
        Ok(id) => id,
        Err(error) => return not(&reason_of(&error)),
    };
    let record = Delivered {
        chat_id,
        message_id,
        title: text,
        machine: req.item.machine.clone(),
    };
    let timeout = Some(deps.cfg().await.timeout_ms);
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
            &format!("channel:msg:{chat_id}:{message_id}"),
            json!(req.item.item_ref),
            timeout,
        )
        .await,
    );
    if stored.is_err() {
        // Without the record the message could not be taken back: take it back now.
        let _ = telegram::delete_message(deps, chat_id, message_id).await;
        return not("state_unavailable");
    }
    DeliverResponse {
        delivered: true,
        reason: None,
    }
}

/// How the message ends: "Approved by @ana" and "@ana answered <answer>" where it
/// was answered, else "<Outcome> on <where>". Whoever is in the chat may
/// answer, so it is never "you".
fn resolved_line(req: &WithdrawRequest) -> String {
    let here = req.resolved_in == "telegram";
    let by = req.by.as_deref().filter(|_| here);
    if let Some(answer) = req.answer.as_deref().filter(|_| here) {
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

/// `telegram-bot::attention::withdraw`: the keyboard goes away and the message
/// says where and how the item was resolved.
pub async fn withdraw(deps: &Deps, req: WithdrawRequest) -> Result<WithdrawResponse, Error> {
    let timeout = Some(deps.cfg().await.timeout_ms);
    let key = format!("channel:item:{}", req.item_ref);
    let Ok(value) = state::get(&deps.iii, STATE_SCOPE, &key, timeout).await else {
        return Ok(WithdrawResponse {});
    };
    let Ok(record) = serde_json::from_value::<Delivered>(value) else {
        return Ok(WithdrawResponse {});
    };
    let first_line = record.title.lines().next().unwrap_or_default();
    let text = format!("{first_line}\n{}.", resolved_line(&req));
    let edited =
        telegram::edit_message_text(deps, record.chat_id, record.message_id, &text, None).await;
    let _ = telegram::edit_message_reply_markup(deps, record.chat_id, record.message_id).await;
    // Whatever Telegram said, the item is closed: nothing may answer it again.
    let _ = state::delete(&deps.iii, STATE_SCOPE, &key, timeout).await;
    let _ = state::delete(
        &deps.iii,
        STATE_SCOPE,
        &format!("channel:msg:{}:{}", record.chat_id, record.message_id),
        timeout,
    )
    .await;
    edited.map(|_| WithdrawResponse {})
}

// ---------------------------------------------------------------------------
// Where the channel sends, and answers
// ---------------------------------------------------------------------------

async fn say(deps: &Deps, chat_id: i64, text: &str) {
    let _ = telegram::send_message(deps, chat_id, text, None, None).await;
}

/// Calls `channels::reply` and gives what to tell the person: it never names
/// the item. `Err` while the control plane is not there: the answer waits.
async fn refusal(deps: &Deps, reply: &ChannelReply) -> Result<Answered, Error> {
    match channel::reply(&deps.iii, reply).await {
        Ok(answer) if answer.result == "applied" => Ok(Answered::Applied),
        Ok(answer) => Ok(match channel::decided_before(answer.standing.as_deref()) {
            Some(said) => Answered::Say(said.to_owned()),
            None => refusal_of(answer.reason.as_deref()),
        }),
        Err(error) if channel::unreachable(&error) => Err(not_taken(error)),
        Err(error) => {
            tracing::warn!(error = %error, "channels::reply failed");
            Ok(Answered::Say(
                "That did not go through. Try again.".to_string(),
            ))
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

/// How the chat shows to the person: the title of a group, else who it is,
/// `Ana (@ana)`.
fn chat_label(message: &TelegramMessage) -> String {
    match (&message.chat.title, &message.from) {
        (Some(title), _) if !title.is_empty() => title.clone(),
        (_, Some(from)) => {
            let label = label_of(from);
            match &from.first_name {
                Some(name) if !name.is_empty() && *name != label => format!("{name} ({label})"),
                _ => label,
            }
        }
        _ => message.chat.id.to_string(),
    }
}

/// A message in a chat with the bot. Returns whether it was taken here: a
/// reply to a delivered item. Anything else is for the harness as before; a
/// `/start`, and the first message while the bot sends nowhere, also tell the
/// control plane where it could send. A `/start` that waits for the person is
/// taken here too: it opens nothing.
pub async fn on_message(deps: &Deps, message: &TelegramMessage) -> Result<bool, Error> {
    let chat_id = message.chat.id;
    let private = message.chat.kind.as_deref() == Some("private");
    let text = message.text.as_deref();
    let starts = text.is_some_and(|t| {
        let command = t.split_whitespace().next().unwrap_or_default();
        command == "/start" || command.starts_with("/start@")
    });
    if starts || (private && destination(deps).await?.is_none()) {
        let by = if starts {
            PairedBy::Request
        } else {
            PairedBy::Message
        };
        let waits = link_chat(deps, message, by).await?;
        let user_id = message.from.as_ref().map(|from| from.id);
        if waits && !crate::inbound::may_bridge(&*deps.cfg().await, chat_id, user_id) {
            return Ok(true);
        }
    }
    let Some(text) = text else {
        return Ok(false);
    };
    let (Some(replied), Some(from)) = (message.reply_to_message.as_ref(), message.from.as_ref())
    else {
        return Ok(false);
    };
    if !identity_proven(&*deps.cfg().await) {
        return Ok(false);
    }
    let timeout = deps.cfg().await.timeout_ms;
    let key = format!("channel:msg:{chat_id}:{}", replied.message_id);
    let item = state::get(&deps.iii, STATE_SCOPE, &key, Some(timeout))
        .await
        .map_err(not_taken)?;
    let Some(item_ref) = item.as_str().map(str::to_string) else {
        return Ok(false);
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
            id: from.id.to_string(),
            verified: true,
            label: Some(label_of(from)),
        },
        given_in: Some(chat_id.to_string()),
    };
    if let Answered::Say(text) = refusal(deps, &reply).await? {
        say(deps, chat_id, &text).await;
    }
    Ok(true)
}

/// Tells the control plane this chat is where the channel could send, and
/// confirms in the chat with the machine's name. Whether it waits for the
/// person instead, and the chat was told so.
async fn link_chat(deps: &Deps, message: &TelegramMessage, by: PairedBy) -> Result<bool, Error> {
    let chat_id = message.chat.id;
    if !identity_proven(&*deps.cfg().await) {
        say(deps, chat_id, NEEDS_SECRET).await;
        return Ok(false);
    }
    let request = PairRequest {
        channel: CHANNEL.to_string(),
        sender: PairSender {
            id: chat_id.to_string(),
            label: Some(chat_label(message)),
        },
        by: Some(by),
        text: None,
    };
    match channel::pair(&deps.iii, &request).await {
        Ok(answer) if answer.paired => {
            remember_destination(deps, &request.sender.id).await;
            let text = linked_text(answer.machine_name.as_deref());
            say(deps, chat_id, &text).await;
        }
        // It sends somewhere else, which this worker may have lost.
        Ok(PairResponse {
            sends_to: Some(chat),
            pending,
            ..
        }) => {
            remember_destination(deps, &chat).await;
            if pending {
                say(deps, chat_id, channel::ACCEPT_FIRST).await;
            }
            return Ok(pending);
        }
        // The person disconnected it, which this worker may have lost.
        Ok(_) => {
            remember_destination(deps, OFF).await;
            if by == PairedBy::Request {
                say(deps, chat_id, channel::ACCEPT_FIRST).await;
                return Ok(true);
            }
        }
        // It would ask the person: asked again when the control plane is back.
        Err(error)
            if channel::unreachable(&error)
                && destination(deps)
                    .await?
                    .is_some_and(|linked| linked != request.sender.id) =>
        {
            return Err(not_taken(error));
        }
        Err(error) => tracing::warn!(error = %error, "channels::pair failed"),
    }
    Ok(false)
}

/// Whether a callback belongs to this channel's buttons.
pub fn is_channel_callback(data: &str) -> bool {
    data.starts_with(DATA_PREFIX)
}

/// A press on an item's button. The identity is the callback's own `from.id`.
pub async fn on_callback(deps: &Deps, cb: &TelegramCallbackQuery) -> Result<(), Error> {
    let answer = |text: String| async move {
        let _ = telegram::answer_callback_query(deps, &cb.id, Some(&text)).await;
        Ok(())
    };
    if !identity_proven(&*deps.cfg().await) {
        return answer("Not available: the bot's webhook has no secret.".to_string()).await;
    }
    let rest = cb
        .data
        .as_deref()
        .and_then(|d| d.strip_prefix(DATA_PREFIX))
        .and_then(|d| d.split_once(':'));
    let Some((code, item_ref)) = rest else {
        return answer("That button is not valid.".to_string()).await;
    };
    let (action, option_index) = match code {
        "a" => ("approve", None),
        "d" => ("deny", None),
        "x" => ("dismiss", None),
        other => match other
            .strip_prefix('o')
            .and_then(|n| n.parse::<usize>().ok())
        {
            Some(index) => ("answer", Some(index)),
            None => return answer("That button is not valid.".to_string()).await,
        },
    };
    let input = option_index.map(|index| ReplyInput {
        option: None,
        option_index: Some(index as u32),
        text: None,
    });
    let reply = ChannelReply {
        channel: CHANNEL.to_string(),
        item_ref: item_ref.to_string(),
        action_id: action.to_string(),
        input,
        sender: ReplySender {
            verified: cb.from.is_some(),
            id: cb
                .from
                .as_ref()
                .map(|u| u.id.to_string())
                .unwrap_or_default(),
            label: cb.from.as_ref().map(label_of),
        },
        // Without its message there is no telling where it was pressed.
        given_in: Some(
            cb.message
                .as_ref()
                .map(|message| message.chat.id.to_string())
                .unwrap_or_default(),
        ),
    };
    match refusal(deps, &reply).await? {
        Answered::Applied => answer("Sent".to_string()).await,
        Answered::Say(text) => answer(text).await,
        // Another machine's item: the spinner stops, with no word.
        Answered::Silent => {
            let _ = telegram::answer_callback_query(deps, &cb.id, None).await;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WebhookConfig;
    use iii_activity::channel::{CHANNEL_CONTRACT, ChannelQuestion};

    fn item(kind: &str) -> ChannelItem {
        ChannelItem {
            contract: CHANNEL_CONTRACT,
            item_ref: "r_0123456789abcdef0123456789abcdef".into(),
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
    fn an_approval_has_two_buttons_whose_data_fits_telegrams_limit() {
        let mut approval = item("approval");
        approval.function_id = Some("github::pr::create".into());
        approval.actions = vec![action("approve", "Approve"), action("deny", "Deny")];
        let (text, rows) = compose(&approval);
        assert!(text.contains("github::pr::create") && text.contains("Other work"));
        assert_eq!(rows.len(), 1);
        let data: Vec<_> = rows[0].iter().map(|(_, d)| d.as_str()).collect();
        assert_eq!(
            data,
            [
                "i:a:r_0123456789abcdef0123456789abcdef",
                "i:d:r_0123456789abcdef0123456789abcdef"
            ]
        );
        assert!(data.iter().all(|d| d.len() <= DATA_LIMIT));
    }

    /// D-201: whoever decides reads what the fix sends, and not the name of a function.
    #[test]
    fn a_fix_that_asks_to_be_sent_says_what_it_changes() {
        let mut approval = item("approval");
        approval.function_id = Some("iii-cloud::handoff::push".into());
        approval.asks = Some(channel::ChannelAsks {
            title: "Send Fix #10 to GitHub".into(),
            changes: vec!["Adds the comma · brindes.py · Not tested".into()],
        });
        assert_eq!(
            compose(&approval).0,
            "Approval needed: Send Fix #10 to GitHub\nWork laptop · Other work\n\n\
             Adds the comma · brindes.py · Not tested"
        );
    }

    #[test]
    fn a_question_with_options_has_a_row_each_and_asks_for_a_reply() {
        let mut question = item("question");
        question.question = Some(ChannelQuestion {
            text: "Which branch?".into(),
            options: vec!["main".into(), "dev".into()],
            multiple: false,
        });
        question.actions = vec![action("answer", "Answer"), action("dismiss", "Dismiss")];
        let (text, rows) = compose(&question);
        assert!(text.contains("Which branch?") && text.contains("Reply to this message"));
        let flat: Vec<_> = rows.iter().flatten().map(|(l, _)| l.as_str()).collect();
        assert_eq!(flat, ["Dismiss", "main", "dev"]);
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
        let (text, rows) = compose(&question);
        assert!(text.ends_with("Answer them in the Console or in iii cloud."));
        let flat: Vec<_> = rows.iter().flatten().map(|(l, _)| l.as_str()).collect();
        assert_eq!(flat, ["Dismiss"]);
    }

    #[test]
    fn a_question_always_shows_its_text() {
        let mut question = item("question");
        question.question = Some(ChannelQuestion {
            text: "Which branch?".into(),
            options: vec![],
            multiple: false,
        });
        question.actions = vec![action("answer", "Answer")];
        let (text, _) = compose(&question);
        assert!(text.contains("Which branch?"));
    }

    #[test]
    fn a_telegram_failure_becomes_its_error_code() {
        let error = Error::Handler(
            "telegram sendMessage failed: {\"ok\":false,\"error_code\":403,\"description\":\"x\"}"
                .into(),
        );
        assert_eq!(reason_of(&error), "telegram_403");
        assert_eq!(
            reason_of(&Error::Handler("http".into())),
            "telegram_unavailable"
        );
    }

    #[test]
    fn a_webhook_without_a_secret_proves_no_one() {
        let mut cfg = WorkerConfig::default();
        assert!(identity_proven(&cfg), "polling proves the sender");
        let webhook = |secret: Option<&str>| {
            UpdatesAdapter::Webhook(WebhookConfig {
                base_url: "https://x".into(),
                secret: secret.map(str::to_string),
            })
        };
        cfg.updates = webhook(None);
        assert!(!identity_proven(&cfg));
        cfg.updates = webhook(Some(""));
        assert!(!identity_proven(&cfg));
        cfg.updates = webhook(Some("s"));
        assert!(identity_proven(&cfg));
    }

    #[test]
    fn another_machines_item_is_met_with_silence_and_a_closed_one_is_said() {
        assert_eq!(refusal_of(Some("unknown_item")), Answered::Silent);
        assert_eq!(
            refusal_of(Some("item_closed")),
            Answered::Say("That one is already closed.".into())
        );
        // One that may have counted is said to be neither.
        assert_eq!(
            refusal_of(Some(channel::NO_ANSWER)),
            Answered::Say(channel::MAYBE_DECIDED.into())
        );
    }

    #[test]
    fn an_item_that_closed_on_its_own_says_only_closed() {
        let line = |outcome: &str, place: &str| {
            resolved_line(&WithdrawRequest {
                item_ref: "r_1".into(),
                outcome: outcome.into(),
                resolved_in: place.into(),
                by: None,
                answer: None,
            })
        };
        assert_eq!(line("resolved", ""), "Closed");
        assert_eq!(line("dismissed", ""), "Dismissed");
    }

    #[test]
    fn the_resolved_line_names_who_answered_here_and_where_elsewhere() {
        let line = |outcome: &str, place: &str, answer: Option<&str>| {
            resolved_line(&WithdrawRequest {
                item_ref: "r_1".into(),
                outcome: outcome.into(),
                resolved_in: place.into(),
                by: (place == "telegram").then(|| "@bob".to_string()),
                answer: answer.map(str::to_string),
            })
        };
        assert_eq!(line("approved", "telegram", None), "Approved by @bob");
        assert_eq!(line("denied", "telegram", None), "Denied by @bob");
        assert_eq!(
            line("answered", "telegram", Some("dev")),
            "@bob answered dev"
        );
        assert_eq!(line("answered", "console", None), "Answered on the Console");
        assert_eq!(line("approved", "slack", None), "Approved on Slack");
    }

    #[test]
    fn a_terminal_wait_and_a_test_have_their_words_and_no_buttons() {
        let mut wait = item("terminal_wait");
        wait.who = "Claude Code".into();
        wait.actions = vec![action("dismiss", "Dismiss")];
        let (text, rows) = compose(&wait);
        assert_eq!(
            text,
            "Claude Code waits for you in a terminal on Work laptop."
        );
        assert!(rows.is_empty());
        let (text, rows) = compose(&item("test"));
        assert_eq!(
            text,
            "A test from Work laptop. Answers you send here come back to it."
        );
        assert!(rows.is_empty());
    }

    #[test]
    fn a_label_prefers_the_username() {
        let user = |username: Option<&str>, first: Option<&str>| TelegramUser {
            id: 7,
            username: username.map(str::to_string),
            first_name: first.map(str::to_string),
        };
        assert_eq!(label_of(&user(Some("ana"), Some("Ana"))), "@ana");
        assert_eq!(label_of(&user(None, Some("Ana"))), "Ana");
        assert_eq!(label_of(&user(None, None)), "7");
    }
}
