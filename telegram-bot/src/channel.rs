//! Telegram as an attention channel (company view §1.7): the control plane hands
//! an item that needs the person to [`deliver`], takes it away with [`withdraw`],
//! and this worker brings the answer back with `control-plane::channels::reply`.
//!
//! The control plane decides when to deliver, what goes (only a `ChannelItem`)
//! and who may answer. This worker is the transport: a message in the private
//! chat with the paired person, an inline keyboard whose `callback_data` carries
//! the item's opaque `item_ref`, and the `from.id` Telegram sent with each
//! callback or message as the identity.
//!
//! The channel id is `telegram` (what `started_from` and the Console say); its
//! functions keep this worker's prefix: `telegram-bot::attention::deliver` and
//! `withdraw`.
//!
//! With the webhook adapter the identity is only as good as the update, so the
//! webhook secret is mandatory for the channel: without it nothing is
//! delivered, and no pairing code or answer is read (see [`identity_proven`]).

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

const PAIR_FAILED: &str = "That code did not work. A code works once and lasts ten minutes: \
get a new one in the Console under Activity > Sharing > Channels.";
const NEEDS_SECRET: &str = "This bot cannot pair until its webhook secret is set. \
Set updates.webhook.config.secret in the telegram-bot configuration, then ask for a new code.";
/// Every refusal of someone else (or of an answer that does not count).
pub const OWNER_ONLY: &str = "Only the owner of this machine can answer. Nothing was approved.";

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
    let mut manifest = ChannelManifest::new(CHANNEL, "Telegram", "dm");
    manifest.deliver = "telegram-bot::attention::deliver".to_string();
    manifest.withdraw = "telegram-bot::attention::withdraw".to_string();
    manifest.status = Some("telegram-bot::attention::status".to_string());
    manifest.link = Some("telegram-bot::origin::link".to_string());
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

/// The bot's `@username`, from `getMe`.
async fn bot_username(deps: &Deps) -> Option<String> {
    telegram::get_me(deps)
        .await
        .ok()
        .and_then(|me| me["username"].as_str().map(str::to_string))
}

/// `telegram-bot::attention::status`: ready when the identity can be proven (see
/// [`identity_proven`]) and the bot answers; the account is the bot's `@name`.
pub async fn status(deps: &Deps) -> StatusResponse {
    let proven = identity_proven(&*deps.cfg().await);
    let username = bot_username(deps).await;
    StatusResponse {
        ready: proven && username.is_some(),
        account: username.map(|name| format!("@{name}")),
        window: None,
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

fn sender_key() -> &'static str {
    "channel:sender"
}

/// The sender of the last accepted pairing (kept from `pair` and each `deliver`).
/// `Err` when the state cannot be read: callers refuse then, never open.
pub async fn paired_sender(deps: &Deps) -> Result<Option<String>, Error> {
    let timeout = deps.cfg().await.timeout_ms;
    let value = state::get(&deps.iii, STATE_SCOPE, sender_key(), Some(timeout)).await?;
    Ok(value.as_str().map(str::to_string))
}

async fn remember_sender(deps: &Deps, sender: &str) -> Result<(), Error> {
    let timeout = deps.cfg().await.timeout_ms;
    state::set(
        &deps.iii,
        STATE_SCOPE,
        sender_key(),
        json!(sender),
        Some(timeout),
    )
    .await
    .map(|_| ())
}

/// Whether the approval buttons of a session chat accept this person: once the
/// channel is paired, only the paired person; unpaired, anyone, as before.
pub async fn thread_button_allowed(deps: &Deps, from: Option<&TelegramUser>) -> bool {
    match paired_sender(deps).await {
        Ok(None) => true,
        Ok(Some(paired)) => from.is_some_and(|user| user.id.to_string() == paired),
        Err(_) => false,
    }
}

/// Said to whoever pressed an approval button that is not theirs.
pub fn only_paired_text() -> &'static str {
    OWNER_ONLY
}

fn label_of(user: &TelegramUser) -> String {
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
    let hidden_question = item.kind == "question" && item.question.is_none();
    // These only inform: no buttons, whatever the item lists.
    let informs = hidden_question || matches!(item.kind.as_str(), "terminal_wait" | "test");
    let mut lines = vec![match item.kind.as_str() {
        "approval" => format!("Approval needed from {}", item.who),
        "question" if hidden_question => format!(
            "{} in {project} asks you something. Answer it on {} or in iii cloud.",
            item.who, item.machine
        ),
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
        .filter(|_| item.kind == "approval")
    {
        lines.push(function.clone());
    }
    let title = lines.join("\n");
    if informs {
        return (title, Vec::new());
    }
    let mut text = format!("{title}\n{} · {project}", item.machine);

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

/// `telegram-bot::attention::deliver`: a message in the private chat with the
/// paired person.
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
    let (text, rows) = compose(&req.item);
    if rows
        .iter()
        .flatten()
        .any(|(_, callback)| callback.len() > DATA_LIMIT)
    {
        return not("item_ref_too_long");
    }
    // The approval buttons of the session chats follow the person the control
    // plane delivers to (Q9, addendum A4).
    if remember_sender(deps, &req.to.sender_id).await.is_err() {
        return not("state_unavailable");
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

/// How the message ends: "Approved by you" where the person answered, "You
/// answered <answer>" when the channel was told the answer, else "<Outcome> on <where>".
fn resolved_line(req: &WithdrawRequest) -> String {
    let here = req.resolved_in == "telegram";
    if let Some(answer) = req.answer.as_deref().filter(|_| here) {
        return format!("You answered {answer}");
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
// Pairing and answers
// ---------------------------------------------------------------------------

async fn say(deps: &Deps, chat_id: i64, text: &str) {
    let _ = telegram::send_message(deps, chat_id, text, None, None).await;
}

/// Calls `channels::reply`. `None` when the control plane applied the answer,
/// else what to tell the person: it never names the item.
async fn refusal(deps: &Deps, reply: &ChannelReply) -> Option<String> {
    match channel::reply(&deps.iii, reply).await {
        Ok(answer) if answer.result == "applied" => None,
        Ok(answer) if answer.reason.as_deref() == Some("level") => {
            let timeout = Some(deps.cfg().await.timeout_ms);
            let machine = state::get(
                &deps.iii,
                STATE_SCOPE,
                &format!("channel:item:{}", reply.item_ref),
                timeout,
            )
            .await
            .ok()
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

/// A message in a chat with the bot. Returns whether it was taken here: a
/// pairing code in a private chat, or a reply to a delivered item. Anything
/// else is for the harness as before.
pub async fn on_message(deps: &Deps, message: &TelegramMessage) -> bool {
    let Some(text) = message.text.as_deref() else {
        return false;
    };
    let chat_id = message.chat.id;
    let private = message.chat.kind.as_deref() == Some("private");
    if private && let Some(code) = channel::find_pairing_code(text) {
        let cfg = deps.cfg().await;
        let Some(from) = message.from.as_ref().filter(|_| identity_proven(&cfg)) else {
            say(deps, chat_id, NEEDS_SECRET).await;
            return true;
        };
        pair(deps, from, chat_id, &code).await;
        return true;
    }
    let (Some(replied), Some(from)) = (message.reply_to_message.as_ref(), message.from.as_ref())
    else {
        return false;
    };
    if !identity_proven(&*deps.cfg().await) {
        return false;
    }
    let timeout = deps.cfg().await.timeout_ms;
    let Some(item_ref) = state::get_string(
        &deps.iii,
        STATE_SCOPE,
        &format!("channel:msg:{chat_id}:{}", replied.message_id),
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
            id: from.id.to_string(),
            verified: true,
        },
    };
    if let Some(refusal) = refusal(deps, &reply).await {
        say(deps, chat_id, &refusal).await;
    }
    true
}

async fn pair(deps: &Deps, from: &TelegramUser, chat_id: i64, code: &str) {
    let request = PairRequest {
        channel: CHANNEL.to_string(),
        code: code.to_string(),
        sender: PairSender {
            id: from.id.to_string(),
            label: Some(label_of(from)),
        },
    };
    match channel::pair(&deps.iii, &request).await {
        Ok(answer) if answer.paired => {
            let _ = remember_sender(deps, &request.sender.id).await;
            let machine = answer.machine_name.unwrap_or_else(|| "your machine".into());
            say(
                deps,
                chat_id,
                &format!("Paired with {machine}. What needs you there will arrive in this chat."),
            )
            .await;
        }
        _ => say(deps, chat_id, PAIR_FAILED).await,
    }
}

/// Whether a callback belongs to this channel's buttons.
pub fn is_channel_callback(data: &str) -> bool {
    data.starts_with(DATA_PREFIX)
}

/// A press on an item's button. The identity is the callback's own `from.id`.
pub async fn on_callback(deps: &Deps, cb: &TelegramCallbackQuery) {
    let answer = |text: String| async move {
        let _ = telegram::answer_callback_query(deps, &cb.id, Some(&text)).await;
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
    let sender = cb.from.as_ref().map(|user| user.id.to_string());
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
    match refusal(deps, &reply).await {
        None => answer("Sent".to_string()).await,
        Some(text) => answer(text).await,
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

    #[test]
    fn a_question_without_its_text_sends_the_person_to_the_console() {
        let (text, rows) = compose(&item("question"));
        assert!(text.contains("asks you something"));
        assert!(rows.is_empty());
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
    fn the_resolved_line_says_you_here_and_where_elsewhere() {
        let line = |outcome: &str, place: &str, answer: Option<&str>| {
            resolved_line(&WithdrawRequest {
                item_ref: "r_1".into(),
                outcome: outcome.into(),
                resolved_in: place.into(),
                answer: answer.map(str::to_string),
            })
        };
        assert_eq!(line("approved", "telegram", None), "Approved by you");
        assert_eq!(line("denied", "telegram", None), "Denied by you");
        assert_eq!(
            line("answered", "telegram", Some("dev")),
            "You answered dev"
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
